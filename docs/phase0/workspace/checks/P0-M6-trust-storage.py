#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M6 checker: trust_pins 4-state isolation, WAL corrupt recovery, backup exclusion, 4-stage shutdown."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import re
import select
import shutil
import signal
import subprocess
import traceback
from typing import Any

CARGO_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
PROTO_REL = "docs/phase0/workspace/prototypes/m6-trust-pins-and-storage-resilience"


def need(cond: bool, msg: str) -> None:
    if not cond:
        raise ValueError(msg)


def isolated_env(root: Path) -> dict[str, str]:
    return {
        "PATH": f"{CARGO_BIN}:/usr/bin:/bin",
        "CARGO_HOME": str(root / "target/phase0/cargo-home"),
        "HOME": str(root / "target/phase0/home"),
        "TMPDIR": str(root / "target/phase0/tmp"),
        "CARGO_NET_OFFLINE": "true",
    }


def write_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def build(root: Path, out: Path, env: dict[str, str]) -> tuple[Path, dict[str, Any]]:
    manifest = root / PROTO_REL / "Cargo.toml"
    lock = root / PROTO_REL / "Cargo.lock"
    need(manifest.is_file() and lock.is_file(), "m6 Cargo.toml or Cargo.lock missing")
    target_dir = root / "target/phase0/m6-build"
    cmd = [
        f"{CARGO_BIN}/cargo",
        "build",
        "--release",
        "--offline",
        "--locked",
        "--manifest-path",
        str(manifest),
        "--target-dir",
        str(target_dir),
    ]
    log_path = out / "build.log"
    with log_path.open("w", encoding="utf-8") as log:
        proc = subprocess.run(cmd, cwd=root, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300, check=False)
    need(proc.returncode == 0, f"m6 build failed (rc={proc.returncode})")
    need("warning:" not in log_path.read_text(encoding="utf-8", errors="replace"), "m6 build emitted warnings")
    binary = target_dir / "release/p0-m6-trust-pins-and-storage-resilience"
    need(binary.is_file(), "m6 binary missing")
    return binary, {"argv": cmd, "exitCode": proc.returncode, "logPath": str(log_path)}


def audit_backup_export(result: dict[str, Any]) -> dict[str, Any]:
    export_dir = Path(result["exportDir"])
    files = [p for p in export_dir.rglob("*") if p.is_file()]
    names = [p.name for p in files]
    need(names == ["business_backup.json"], f"unexpected exported files: {names}")
    for forbidden_ext in (".pkcs8", ".pem", ".key"):
        need(not any(n.endswith(forbidden_ext) for n in names), f"forbidden key file exported: {names}")
    need("trust_pins.json" not in names, "trust_pins.json leaked into backup export")
    content = files[0].read_text(encoding="utf-8")
    for kw in ("PRIVATE KEY", "PKCS8", "SECRET_KEY_MATERIAL", "trust_pins"):
        need(kw not in content, f"forbidden keyword {kw} leaked into backup")
    obj = json.loads(content)
    need(obj["recordCount"] == 12 and len(obj["records"]) == 12, "backup record count mismatch")
    return {"exportedFiles": names, "verifiedRecords": 12, "secretsFound": 0}


def parse_wal_count(wal_path: Path) -> int:
    raw = wal_path.read_bytes()
    pos = 0
    count = 0
    while pos < len(raw):
        need(raw[pos : pos + 4] == b"GYW1", f"bad WAL magic at {pos}")
        length = int.from_bytes(raw[pos + 4 : pos + 8], "big")
        pos += 40 + length
        count += 1
    need(pos == len(raw), "WAL trailing bytes mismatch")
    return count


def run(root: Path, out: Path) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    env = isolated_env(root)
    binary, build_info = build(root, out, env)
    work = out / "work"
    if work.exists():
        shutil.rmtree(work)
    work.mkdir(parents=True)

    scenarios: dict[str, Any] = {}
    for name in (
        "trust_four_states_zero_privilege",
        "trust_pins_atomic_and_fail_closed",
        "corrupt_history_recovery_and_isolation",
        "backup_export_isolation",
    ):
        proc = subprocess.run(
            [str(binary), "--work-dir", str(work), "--scenario", name],
            cwd=root,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=30,
            check=False,
        )
        (out / f"{name}.stdout.log").write_text(proc.stdout, encoding="utf-8")
        (out / f"{name}.stderr.log").write_text(proc.stderr, encoding="utf-8")
        need(proc.returncode == 0, f"scenario {name} failed: {proc.stderr.strip()}")
        data = json.loads(proc.stdout.strip().splitlines()[-1])
        need(data.get("state") == "Pass", f"scenario {name} not Pass")

        if name == "trust_four_states_zero_privilege":
            b = data["beforeApproval"]
            a = data["afterApproval"]
            need(b["delivered"] == 0 and b["notifications"] == 0 and b["historyWrites"] == 0,
                 "non-trusted zero-privilege violated")
            need(a["delivered"] == 2 and a["notifications"] == 2 and a["historyWrites"] == 2,
                 "post-approval delivery mismatch")
        elif name == "trust_pins_atomic_and_fail_closed":
            need(data["finalPinCount"] == 20 and data["fileModeOctal"] == "0600", "atomic pins mismatch")
            need(data.get("singleWriterActorUsed") is True, "single-writer actor not used")
            need(data.get("leftoverTempFiles") == 0, "leftover temp files found")
            need(data.get("constantTimeCompareVerified") is True, "constant-time compare check failed")
            need(data.get("mismatchPersistErrorPropagated") is True, "mismatch persist error swallowed")
            need(data.get("mismatchMemoryLockPreserved") is True, "mismatch memory lock lost")
            need("TrustPinsCorrupted" in data["truncatedError"] and "TrustPinsCorrupted" in data["garbageError"],
                 "corrupt pins did not fail-closed")
        elif name == "corrupt_history_recovery_and_isolation":
            need(data["pinsSha256Before"] == data["pinsSha256After"], "trust_pins SHA-256 drifted")
            need(data["pinsModeOctal"] == "0600", "trust_pins mode drifted")
            b1 = Path(data["backupPath"])
            b2 = Path(data["secondBackupPath"])
            pat = re.compile(r"^history\.wal\.corrupt\.\d{13,}\.\d+$")
            need(b1.is_file() and b2.is_file(), "corrupt WAL backup missing")
            need(b1 != b2 and data.get("distinctBackups") is True, "same-second WAL backups collided")
            need(pat.match(b1.name) and pat.match(b2.name), f"bad WAL backup naming: {b1.name}, {b2.name}")
            need(data.get("firstBackupPreserved") is True and data.get("secondBackupPreserved") is True,
                 "corrupt WAL backup content not preserved")
        elif name == "backup_export_isolation":
            data["independentAudit"] = audit_backup_export(data)
        scenarios[name] = data

    # 5. ordered_4_stage_shutdown: send real OS SIGTERM mid-drain of 500 FIFO records + active yamux.
    proc = subprocess.Popen(
        [str(binary), "--work-dir", str(work), "--scenario", "ordered_4_stage_shutdown"],
        cwd=root,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None
    need(bool(select.select([proc.stdout], [], [], 10)[0]), "shutdown scenario ready timeout")
    ready_line = proc.stdout.readline().strip()
    ready = json.loads(ready_line)
    need(ready.get("event") == "ready_for_sigterm", f"unexpected ready event: {ready}")
    proc.send_signal(signal.SIGTERM)
    s_out, s_err = proc.communicate(timeout=15)
    (out / "ordered_4_stage_shutdown.stdout.log").write_text(ready_line + "\n" + s_out, encoding="utf-8")
    (out / "ordered_4_stage_shutdown.stderr.log").write_text(s_err, encoding="utf-8")
    need(proc.returncode == 0, f"ordered_4_stage_shutdown exited {proc.returncode}: {s_err.strip()}")
    sd = json.loads(s_out.strip().splitlines()[-1])
    tl = sd["timelineNs"]
    need(tl["stop_accept"] < tl["net_drain"] < tl["storage_fifo_drain"] < tl["exit"],
         f"bad 4-stage timeline ordering: {tl}")
    need(sd["netDrainMs"] <= 2000.0, f"netDrainMs {sd['netDrainMs']} > 2000ms")
    need(sd["orphanNetTasks"] == 0 and sd["orphanStorageTasks"] == 0, "orphan tasks remained")
    need(sd["drainedCount"] == 500 and sd["persistedCount"] == 500, "FIFO lost committed records")
    independent_count = parse_wal_count(Path(sd["walPath"]))
    need(independent_count == 500, f"independent WAL frame count {independent_count} != 500")
    sd["independentWalFrameCount"] = independent_count
    scenarios["ordered_4_stage_shutdown"] = sd

    return {
        "item": "P0-M6",
        "state": "Pass",
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "build": build_info,
        "scenarios": scenarios,
        "notCovered": ["SQLite rusqlite bundled 真实库引擎（Phase 1 引入）", "跨平台 Windows NTFS ACL 与 macOS Keychain"],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    out = args.output_dir.resolve()
    out.mkdir(parents=True, exist_ok=True)
    try:
        result = run(args.root.resolve(), out)
        code = 0
    except Exception as exc:
        traceback.print_exc()
        result = {
            "item": "P0-M6",
            "state": "Fail",
            "platform": f"{platform.system().lower()}/{platform.machine()}",
            "error": f"{type(exc).__name__}: {exc}",
        }
        code = 20
    write_json(out / "result.json", result)
    print(json.dumps(result, ensure_ascii=False))
    return code


if __name__ == "__main__":
    raise SystemExit(main())
