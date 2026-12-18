#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M7 checker: 16 Mbps weak-network rate-limited resume (50 MiB, SIGKILL at 50%)."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import select
import signal
import subprocess
import tempfile
import time
import traceback
from typing import Any

CARGO_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
RATE_MBPS = 16
FILE_SIZE = 50 * 1024 * 1024  # 50 MiB (52,428,800 bytes)
CHUNK = 1_000_000
HALF_OFFSET = ((FILE_SIZE // 2) // CHUNK) * CHUNK  # 26,000,000 bytes
CASES = ("same", "same_mtime_content", "corrupted_meta")
RATE_MIN_MBPS = 10.0
RATE_MAX_MBPS = 22.0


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


def build_m3b(root: Path, out: Path, env: dict[str, str]) -> tuple[Path, dict[str, Any]]:
    workspace = root / "docs/phase0/workspace"
    target = root / "target/phase0/m3b-build"
    cmd = [
        f"{CARGO_BIN}/cargo",
        "build",
        "--release",
        "--offline",
        "--locked",
        "--manifest-path",
        "prototypes/m3b-resume/Cargo.toml",
        "--target-dir",
        str(target),
    ]
    log_path = out / "build.log"
    with log_path.open("w", encoding="utf-8") as log:
        rc = subprocess.call(cmd, cwd=workspace, env=env, stdout=log, stderr=subprocess.STDOUT, timeout=300)
    need(rc == 0, f"m3b build failed (rc={rc})")
    binary = target / "release/p0-m3b-resume"
    need(binary.is_file(), "m3b binary missing")
    return binary, {"argv": cmd, "exitCode": rc, "logPath": str(log_path)}


def write_50mib_source(path: Path) -> None:
    """Write deterministic compressible 50 MiB file (0 < zstd < raw)."""
    block_count = FILE_SIZE // 1024 // 1024
    with path.open("xb") as f:
        for i in range(block_count):
            pattern = i.to_bytes(4, "little") * 262144
            f.write(pattern)


def compare_files(src: Path, dst: Path, size: int) -> None:
    need(dst.stat().st_size == size, f"size mismatch: {dst.stat().st_size} != {size}")
    with src.open("rb") as left, dst.open("rb") as right:
        while chunk := right.read(1024 * 1024):
            need(left.read(len(chunk)) == chunk, "file byte mismatch")


def run_case(binary: Path, root: Path, out: Path, env: dict[str, str], work: Path, case: str) -> dict[str, Any]:
    source = work / "source.bin"
    part = work / "data.part"
    meta = work / "data.part.meta"
    write_50mib_source(source)
    need(source.stat().st_size == FILE_SIZE, "source size mismatch")

    rec: dict[str, Any] = {"case": case, "rateLimitMbps": RATE_MBPS, "fileSize": FILE_SIZE}
    int_cmd = [str(binary), str(work), "interrupt", "--rate-limit-mbps", str(RATE_MBPS)]
    rec["interruptCmd"] = int_cmd
    t_int_start = time.monotonic()
    with (out / f"{case}.stderr.log").open("w", encoding="utf-8") as log, subprocess.Popen(
        int_cmd, cwd=root, env=env, stdout=subprocess.PIPE, stderr=log
    ) as proc:
        try:
            assert proc.stdout is not None
            need(bool(select.select([proc.stdout], [], [], 120)[0]), f"{case} checkpoint timeout")
            line = proc.stdout.readline()
            t_int_elapsed = time.monotonic() - t_int_start
            (out / f"{case}.checkpoint.log").write_bytes(line)
            ev = json.loads(line)
            need(ev["event"] == "checkpoint" and ev["offset"] == HALF_OFFSET, f"{case} bad checkpoint: {ev}")
            need(proc.poll() is None, f"{case} premature exit before SIGKILL")
        finally:
            proc.kill()
            rec["killExit"] = proc.wait(timeout=10)
    need(rec["killExit"] == -signal.SIGKILL, f"{case} expected SIGKILL")
    int_mbps = (HALF_OFFSET * 8.0) / t_int_elapsed / 1_000_000.0
    rec["interruptElapsedSec"] = t_int_elapsed
    rec["interruptMeasuredMbps"] = int_mbps
    need(RATE_MIN_MBPS <= int_mbps <= RATE_MAX_MBPS, f"{case} interrupt rate {int_mbps:.2f} Mbps out of range")
    compare_files(source, part, HALF_OFFSET)

    prior = json.loads(meta.read_bytes())
    old_manifest = prior["manifest"]
    stamp = source.stat().st_mtime_ns
    if case == "same_mtime_content":
        with source.open("r+b") as f:
            orig = f.read(7)
            f.seek(0)
            f.write(bytes(b ^ 0xFF for b in orig))
        os.utime(source, ns=(stamp, stamp))
    elif case == "corrupted_meta":
        raw_meta = meta.read_bytes()
        need(len(raw_meta) > 24, "meta too short")
        meta.write_bytes(raw_meta[:24])

    rec_cmd = [str(binary), str(work), "recover", "--rate-limit-mbps", str(RATE_MBPS)]
    rec["recoverCmd"] = rec_cmd
    t_rec_start = time.monotonic()
    with (out / f"{case}.stderr.log").open("a", encoding="utf-8") as log:
        proc_r = subprocess.run(rec_cmd, cwd=root, env=env, stdout=subprocess.PIPE, stderr=log, timeout=180, check=False)
    t_rec_elapsed = time.monotonic() - t_rec_start
    (out / f"{case}.complete.log").write_bytes(proc_r.stdout)
    need(proc_r.returncode == 0, f"{case} recover exited {proc_r.returncode}")
    data = json.loads(proc_r.stdout)
    cur_manifest = data["manifest"]
    expected_reason = {
        "same": "resume",
        "same_mtime_content": "manifest_mismatch",
        "corrupted_meta": "corrupted_meta",
    }[case]
    expected_start = HALF_OFFSET if case == "same" else 0
    sent_bytes = FILE_SIZE - expected_start
    rec_mbps = (sent_bytes * 8.0) / t_rec_elapsed / 1_000_000.0
    rec["recoverElapsedSec"] = t_rec_elapsed
    rec["recoverMeasuredMbps"] = rec_mbps
    rec["reason"] = data["reason"]
    rec["startOffset"] = data["start"]
    rec["bytesTransferred"] = sent_bytes
    rec["blake3Root"] = data["diskRoot"]
    rec["compressedBytes"] = data["compressed"]
    need(data["reason"] == expected_reason, f"{case} reason {data['reason']} != {expected_reason}")
    need(data["start"] == expected_start and data["bytes"] == FILE_SIZE, f"{case} start/bytes mismatch")
    need(RATE_MIN_MBPS <= rec_mbps <= RATE_MAX_MBPS, f"{case} recover rate {rec_mbps:.2f} Mbps out of range")
    if case == "same_mtime_content":
        need(old_manifest["mtime_ns"] == cur_manifest["mtime_ns"]
             and old_manifest["file_size"] == cur_manifest["file_size"]
             and old_manifest["blake3_root"] != cur_manifest["blake3_root"],
             "same_mtime_content boundary check failed")
    need(data["diskRoot"] == cur_manifest["blake3_root"] and not part.exists() and not meta.exists(),
         f"{case} publish/cleanup check failed")
    compare_files(source, work / "data.bin", FILE_SIZE)
    rec["byteEqual"] = True
    rec["state"] = "Pass"
    return rec


def run(root: Path, out: Path) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    env = isolated_env(root)
    binary, build_info = build_m3b(root, out, env)
    cases: dict[str, Any] = {}
    for case in CASES:
        with tempfile.TemporaryDirectory(dir=root / "target/phase0", prefix="m3b-case-m7-") as tmp:
            cases[case] = run_case(binary, root, out, env, Path(tmp), case)
    return {
        "item": "P0-M7",
        "state": "Pass",
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "rateLimitMbps": RATE_MBPS,
        "validRateRangeMbps": [RATE_MIN_MBPS, RATE_MAX_MBPS],
        "fileSizeBytes": FILE_SIZE,
        "halfCheckpointOffset": HALF_OFFSET,
        "build": build_info,
        "cases": cases,
        "notCovered": ["跨机真实无线丢包/RTT 抖动（tc netem 未在无 sudo 下启用）", "3 GB 全量弱网耗时（由 P0-M3b 全速覆盖）"],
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
            "item": "P0-M7",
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
