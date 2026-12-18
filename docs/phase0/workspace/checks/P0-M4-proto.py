#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M4 checker: protocol v2 state machine, 4-stage ACK, partial failure, fanout isolation, DEC-016."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import traceback
from typing import Any

CARGO_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
PROTO_REL = "docs/phase0/workspace/prototypes/m4-proto-v2-state-machine"
SCENARIOS = (
    "generation_monotonic",
    "ack_4_stages_and_empty_dir",
    "partial_failure_preserve",
    "fanout_isolation_12_choose_10",
    "dec016_chat_direct_only",
)


def need(cond: bool, msg: str) -> None:
    if not cond:
        raise ValueError(msg)


def isolated_env(root: Path) -> dict[str, str]:
    cargo_home = root / "target/phase0/cargo-home"
    return {
        "PATH": f"{CARGO_BIN}:/usr/bin:/bin",
        "CARGO_HOME": str(cargo_home),
        "HOME": str(root / "target/phase0/home"),
        "TMPDIR": str(root / "target/phase0/tmp"),
        "CARGO_NET_OFFLINE": "true",
    }


def write_json(path: Path, data: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def run_build(root: Path, out: Path, env: dict[str, str]) -> tuple[Path, dict[str, Any]]:
    manifest = root / PROTO_REL / "Cargo.toml"
    lock = root / PROTO_REL / "Cargo.lock"
    need(manifest.is_file() and lock.is_file(), "m4 Cargo.toml or Cargo.lock missing")
    target_dir = root / "target/phase0/m4-build"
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
    build_info = {"argv": cmd, "exitCode": proc.returncode, "logPath": str(log_path)}
    need(proc.returncode == 0, f"m4 cargo build failed (rc={proc.returncode})")
    log_text = log_path.read_text(encoding="utf-8", errors="replace")
    need("warning:" not in log_text, "m4 cargo build emitted compiler warnings")
    binary = target_dir / "release/p0-m4-proto-v2-state-machine"
    need(binary.is_file(), "m4 binary missing")
    return binary, build_info


def reassemble_yamux_stream1(wire: bytes) -> bytes:
    """Parse real yamux v0 frames from raw TCP wire capture and return stream 1 data bytes."""
    out = bytearray()
    pos = 0
    while pos + 12 <= len(wire):
        ver = wire[pos]
        typ = wire[pos + 1]
        stream_id = int.from_bytes(wire[pos + 4 : pos + 8], "big")
        length = int.from_bytes(wire[pos + 8 : pos + 12], "big")
        need(ver == 0, f"unexpected yamux version {ver} at offset {pos}")
        pos += 12
        if typ == 0:  # Data frame
            need(pos + length <= len(wire), f"truncated yamux data frame at offset {pos}")
            if stream_id == 1:
                out.extend(wire[pos : pos + length])
            pos += length
        elif typ in (1, 2, 3):  # WindowUpdate, Ping, GoAway
            continue
        else:
            raise ValueError(f"unknown yamux frame type {typ} at offset {pos - 12}")
    return bytes(out)


def audit_fanout_wire(result: dict[str, Any]) -> dict[str, Any]:
    manifest_path = Path(result["manifestPath"])
    wire_path = Path(result["wireCapturePath"])
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    wire = wire_path.read_bytes()
    need(len(wire) > 0, "fanout wire capture is empty")
    need(manifest["candidateCount"] == 12 and manifest["selectedCount"] == 10 and manifest["deliveredCount"] == 10,
         "fanout counts mismatch")
    need(manifest["target1Id"].encode() in wire, "wire capture missing target1 own ID (sanity check)")

    leaked_ids: list[str] = []
    leaked_addrs: list[str] = []
    for peer in manifest["otherSelectedPeers"] + manifest["excludedPeers"]:
        pid = peer["id"]
        addr = peer["addr"]
        ip = addr.split(":", 1)[0]
        if pid.encode() in wire:
            leaked_ids.append(pid)
        if addr.encode() in wire or ip.encode() in wire:
            leaked_addrs.append(addr)

    # Verify protocol v2 FileOffer JSON body (reassembled from yamux stream 1) has zero total-count keys or "10".
    forbidden_keys = ("total_recipients", "recipient_count", "fanout", "batch_size", "selected_count", "peers")
    stream1 = reassemble_yamux_stream1(wire)
    leaked_keywords = [k for k in forbidden_keys if k.encode() in wire or k.encode() in stream1]
    need(stream1.startswith(b"GYS2\x02"), "reassembled yamux stream 1 missing GYS2 v2 header")
    marker = b"GYP2\x02\x03"
    idx = stream1.find(marker)
    need(idx >= 0, "GYP2 FileOffer frame not found in reassembled yamux stream 1")
    offer_len = int.from_bytes(stream1[idx + 14 : idx + 18], "big")
    offer_json_bytes = stream1[idx + 18 : idx + 18 + offer_len]
    offer_obj = json.loads(offer_json_bytes.decode("utf-8"))
    count_ten_in_offer = (b"10" in offer_json_bytes)
    # Remove blake3 hex (which is a random digest) and verify zero "10" in metadata fields.
    meta_without_digest = {k: v for k, v in offer_obj.items() if k != "blake3_hex"}
    meta_json = json.dumps(meta_without_digest, separators=(",", ":")).encode()
    count_ten_in_meta = (b"10" in meta_json)

    need(not leaked_ids, f"fanout wire leaked peer IDs: {leaked_ids}")
    need(not leaked_addrs, f"fanout wire leaked peer addresses: {leaked_addrs}")
    need(not leaked_keywords, f"fanout wire leaked forbidden keys: {leaked_keywords}")
    need(not count_ten_in_meta, f"fanout FileOffer metadata leaked '10': {meta_json!r}")
    return {
        "wireBytes": len(wire),
        "stream1ReassembledBytes": len(stream1),
        "otherSelectedChecked": len(manifest["otherSelectedPeers"]),
        "excludedChecked": len(manifest["excludedPeers"]),
        "leakedIds": leaked_ids,
        "leakedAddrs": leaked_addrs,
        "leakedKeywords": leaked_keywords,
        "countTenInOfferMetadata": count_ten_in_meta,
        "countTenInRawOfferJsonIncludingDigest": count_ten_in_offer,
    }


def audit_partial_hashes(result: dict[str, Any]) -> None:
    dst = Path(result["dstDir"])
    need(len(result["succeeded"]) == 5, "expected 5 succeeded files")
    need(len(result["failed"]) == 1 and result["failed"][0] == "file_06.bin", "expected file_06.bin failed")
    need(len(result["incomplete"]) == 4, "expected 4 incomplete files")
    need(result["partCleanupMs"] <= 500.0 and result["partExistsAfter"] is False, "part cleanup SLA violated")
    for idx in range(1, 6):
        name = f"file_{idx:02d}.bin"
        p = dst / name
        need(p.is_file() and p.stat().st_size == 64 * 1024, f"succeeded file missing/bad size: {name}")
        expected_bytes = bytes(((idx * 31 + pos * 17 + (pos >> 8) * 13) & 0xFF) for pos in range(64 * 1024))
        actual_bytes = p.read_bytes()
        need(actual_bytes == expected_bytes, f"succeeded file bytes corrupted: {name}")
    for idx in range(6, 11):
        name = f"file_{idx:02d}.bin"
        need(not (dst / name).exists(), f"failed/incomplete file exists: {name}")
        need(not (dst / f"{name}.part").exists(), f"dangling .part exists: {name}.part")


def run(root: Path, out: Path) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    env = isolated_env(root)
    binary, build_info = run_build(root, out, env)
    scenarios: dict[str, Any] = {}
    work_base = out / "work"
    if work_base.exists():
        shutil.rmtree(work_base)
    work_base.mkdir(parents=True, exist_ok=True)
    try:
        for name in SCENARIOS:
            case_work = work_base / name
            case_work.mkdir(parents=True, exist_ok=True)
            cmd = [str(binary), "--work-dir", str(case_work), "--scenario", name]
            proc = subprocess.run(cmd, cwd=root, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True, timeout=60, check=False)
            (out / f"{name}.stdout.log").write_text(proc.stdout, encoding="utf-8")
            (out / f"{name}.stderr.log").write_text(proc.stderr, encoding="utf-8")
            need(proc.returncode == 0, f"scenario {name} exited {proc.returncode}: {proc.stderr.strip()}")
            data = json.loads(proc.stdout.strip().splitlines()[-1])
            need(data.get("state") == "Pass", f"scenario {name} did not Pass")

            if name == "generation_monotonic":
                need(data["resurrectionCount"] == 0, "resurrectionCount != 0")
                need(data["droppedLateFrames"] == data["injectedLateFrames"] and data["injectedLateFrames"] > 0,
                     "not all stale/late frames dropped")
                need(data["dataBytesAcceptedAfterTerminal"] == 0, "accepted bytes after terminal")
                need(data["staleYamuxStreamHeaderRejected"] and data["terminalYamuxStreamHeaderRejected"],
                     "yamux stream header check failed")
            elif name == "ack_4_stages_and_empty_dir":
                need(len(data["stages"]) == 4, "expected 4 cut stages")
                for st in data["stages"]:
                    need(st["senderTerminalState"] != "PeerSaved", f"false PeerSaved at {st['stage']}")
                    need(st["partFileExists"] is False, f"dangling part at {st['stage']}")
                need(data.get("receivingDirectAckRejected") is True,
                     "Receiving direct TransferDoneAck negative check missing or failed")
                ed = data["emptyDir"]
                need(ed.get("intermediateState") == "Syncing",
                     "EmptyDirOffer did not explicitly transition through Syncing")
                need(ed["senderTerminalState"] == "PeerSaved" and ed["bytes"] == 0 and ed["entryCount"] == 1
                     and ed["dirExists"] is True and ed["childCount"] == 0, "empty dir check failed")
            elif name == "partial_failure_preserve":
                audit_partial_hashes(data)
            elif name == "fanout_isolation_12_choose_10":
                data["independentWireAudit"] = audit_fanout_wire(data)
            elif name == "dec016_chat_direct_only":
                need(data["direct"]["deliveredCount"] == 1 and data["direct"]["ackReceived"] is True,
                     "direct chat failed")
                rel = data["relay"]
                need(rel["senderErrorCode"] == "ChatRelayForbidden"
                     and rel["receiverErrorCode"] == "ChatRelayForbidden"
                     and rel["streamHeaderErrorCode"] == "ChatRelayForbidden"
                     and rel["deliveredCount"] == 0 and rel["deliveredBytes"] == 0,
                     "DEC-016 relay chat rejection failed")

            scenarios[name] = data
    finally:
        # Keep evidence logs & wire capture copy if present, remove temporary bulk dirs only on pass? Actually small (~1MB), keep work!
        pass

    return {
        "item": "P0-M4",
        "state": "Pass",
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "build": build_info,
        "scenarios": scenarios,
        "notCovered": ["跨机网络实测", "TLS RPK 与 Relay 组合（见 P0-M5）", "SQLite 持久化与 trust_pins（见 P0-M6）"],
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
            "item": "P0-M4",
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
