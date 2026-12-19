#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M10 cross-prototype negative drill orchestrating m4/m5/m6/m8/m3a binaries.

Pure Python 3 standard library (safe under `python3 -I`). Zero Cargo calls and
zero new dependencies. Verifies end-to-end invariants across the existing Phase 0
release binaries without mutating any prototype source (TE+CL check is covered by `P0-M9`;
`M3A-HTTP-TE-CL-001` was resolved in `T-005`).
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import re
import signal
import socket
import ssl
import subprocess
import sys
import time
from typing import Any
import uuid


ITEM = "P0-M10"
EXIT_PASS = 0
EXIT_FAIL = 20
CORRUPT_BACKUP_RE = re.compile(r"^history\.wal\.corrupt\.\d{13,}\.\d+$")


def default_repo_root() -> Path:
    return Path(__file__).resolve().parents[4]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def write_json_atomic(path: Path, payload: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    data = (json.dumps(payload, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode("utf-8")
    with tmp.open("wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(tmp, path)


def validate_output_dir(root: Path, output_dir: Path) -> Path:
    root_res = root.resolve(strict=True)
    if output_dir.is_symlink():
        raise ValueError(f"output_dir must not be a symlink: {output_dir}")
    out_res = output_dir.resolve()
    allowed = (root_res / "target/phase0").resolve(strict=True)
    if not out_res.is_relative_to(allowed) or out_res == allowed:
        raise ValueError(f"output_dir must be a subdirectory of {allowed}: {out_res}")
    out_res.mkdir(parents=True, exist_ok=True)
    return out_res


def free_loopback_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def pid_alive(pid: int) -> bool:
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def require(cond: bool, msg: str) -> None:
    if not cond:
        raise AssertionError(msg)


def parse_last_json(text: str) -> dict[str, Any]:
    for line in reversed(text.splitlines()):
        stripped = line.strip()
        if stripped.startswith("{") and stripped.endswith("}"):
            parsed = json.loads(stripped)
            if isinstance(parsed, dict):
                return parsed
    raise ValueError(f"no JSON object found in output: {text[-400:]!r}")


def run_cmd(
    argv: list[str],
    *,
    cwd: Path,
    timeout: float = 30.0,
) -> dict[str, Any]:
    t0 = time.monotonic()
    proc = subprocess.run(
        argv,
        cwd=cwd,
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        check=False,
    )
    return {
        "argv": argv,
        "exitCode": proc.returncode,
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "stdout": proc.stdout.decode("utf-8", errors="replace"),
        "stderr": proc.stderr.decode("utf-8", errors="replace"),
    }


def wait_for_json_line(
    proc: subprocess.Popen[str],
    predicate: Any,
    timeout: float = 10.0,
) -> tuple[dict[str, Any], list[str]]:
    deadline = time.monotonic() + timeout
    seen: list[str] = []
    assert proc.stdout is not None
    while time.monotonic() < deadline:
        line = proc.stdout.readline()
        if not line:
            if proc.poll() is not None:
                break
            time.sleep(0.01)
            continue
        stripped = line.strip()
        seen.append(stripped)
        if stripped.startswith("{") and stripped.endswith("}"):
            try:
                obj = json.loads(stripped)
            except json.JSONDecodeError:
                continue
            if isinstance(obj, dict) and predicate(obj):
                return obj, seen
    raise TimeoutError(f"timed out waiting for expected JSON line; seen={seen}")


def terminate_and_reap(proc: subprocess.Popen[str] | None, spawned_pids: list[int], timeout: float = 5.0) -> None:
    if proc is None:
        return
    if proc.pid not in spawned_pids:
        spawned_pids.append(proc.pid)
    if proc.poll() is None:
        try:
            proc.send_signal(signal.SIGTERM)
        except ProcessLookupError:
            return
        try:
            proc.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=timeout)


def control_call(addr: str, req: dict[str, Any], timeout: float = 5.0) -> dict[str, Any]:
    host, port_s = addr.rsplit(":", 1)
    with socket.create_connection((host, int(port_s)), timeout=timeout) as sock:
        sock.settimeout(timeout)
        sock.sendall((json.dumps(req) + "\n").encode("utf-8"))
        buf = b""
        while b"\n" not in buf:
            chunk = sock.recv(4096)
            if not chunk:
                break
            buf += chunk
    return json.loads(buf.decode("utf-8").strip())


def decode_proc_ipv4(hex_addr: str) -> tuple[str, int]:
    ip_hex, port_hex = hex_addr.split(":", 1)
    raw = bytes.fromhex(ip_hex)
    return str(ipaddress.IPv4Address(raw[::-1])), int(port_hex, 16)


def decode_proc_ipv6(hex_addr: str) -> tuple[str, int]:
    ip_hex, port_hex = hex_addr.split(":", 1)
    raw = bytes.fromhex(ip_hex)
    swapped = bytearray()
    for off in range(0, 16, 4):
        swapped.extend(reversed(raw[off : off + 4]))
    return str(ipaddress.IPv6Address(bytes(swapped))), int(port_hex, 16)


def is_loopback_or_unspecified(ip_str: str) -> bool:
    addr = ipaddress.ip_address(ip_str)
    return addr.is_loopback or addr.is_unspecified


def inspect_pid_sockets(pid: int) -> list[dict[str, Any]]:
    fd_dir = Path(f"/proc/{pid}/fd")
    inodes: set[str] = set()
    for entry in fd_dir.iterdir():
        try:
            target = os.readlink(entry)
        except OSError:
            continue
        if target.startswith("socket:[") and target.endswith("]"):
            inodes.add(target[8:-1])

    observed: list[dict[str, Any]] = []
    tables = (
        ("tcp", Path("/proc/net/tcp"), decode_proc_ipv4),
        ("tcp6", Path("/proc/net/tcp6"), decode_proc_ipv6),
        ("udp", Path("/proc/net/udp"), decode_proc_ipv4),
        ("udp6", Path("/proc/net/udp6"), decode_proc_ipv6),
    )
    for table_name, table_path, decoder in tables:
        if not table_path.is_file():
            continue
        lines = table_path.read_text(encoding="utf-8").splitlines()[1:]
        for line in lines:
            parts = line.split()
            if len(parts) < 10:
                continue
            inode = parts[9]
            if inode not in inodes:
                continue
            local_ip, local_port = decoder(parts[1])
            remote_ip, remote_port = decoder(parts[2])
            observed.append(
                {
                    "table": table_name,
                    "inode": inode,
                    "localIp": local_ip,
                    "localPort": local_port,
                    "remoteIp": remote_ip,
                    "remotePort": remote_port,
                    "state": parts[3],
                }
            )
    return observed


def https_health_pinned(address: str, expected_fp_hex: str, timeout: float = 5.0) -> dict[str, Any]:
    host, port_s = address.rsplit(":", 1)
    ctx = ssl.create_default_context()
    ctx.check_hostname = False
    ctx.verify_mode = ssl.CERT_NONE
    with socket.create_connection((host, int(port_s)), timeout=timeout) as raw_sock:
        raw_sock.settimeout(timeout)
        with ctx.wrap_socket(raw_sock, server_hostname=host) as tls_sock:
            cert_der = tls_sock.getpeercert(binary_form=True)
            require(cert_der is not None, "missing server TLS DER certificate")
            actual_fp = hashlib.sha256(cert_der).hexdigest()
            require(actual_fp == expected_fp_hex, f"DER fingerprint mismatch: {actual_fp} != {expected_fp_hex}")
            tls_version = tls_sock.version()
            req = (
                f"GET /health HTTP/1.1\r\n"
                f"Host: {address}\r\n"
                f"Connection: close\r\n\r\n"
            ).encode("ascii")
            tls_sock.sendall(req)
            chunks: list[bytes] = []
            while True:
                chunk = tls_sock.recv(4096)
                if not chunk:
                    break
                chunks.append(chunk)
    raw_resp = b"".join(chunks).decode("utf-8", errors="replace")
    head, _, body = raw_resp.partition("\r\n\r\n")
    lines = head.splitlines()
    require(len(lines) >= 1, "empty HTTP response")
    status_parts = lines[0].split()
    status_code = int(status_parts[1])
    headers: dict[str, str] = {}
    for line in lines[1:]:
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()
    return {
        "tlsVersion": tls_version,
        "derSha256Matched": True,
        "status": status_code,
        "cacheControl": headers.get("cache-control"),
        "xContentTypeOptions": headers.get("x-content-type-options"),
        "body": body.strip(),
    }


def step_trust_four_states(root: Path, work: Path, m6_bin: Path) -> dict[str, Any]:
    t0 = time.monotonic()
    rec = run_cmd([str(m6_bin), "--work-dir", str(work / "m6-trust"), "--scenario", "trust_four_states_zero_privilege"], cwd=root)
    require(rec["exitCode"] == 0, f"m6 trust_four_states exit={rec['exitCode']} stderr={rec['stderr']}")
    data = parse_last_json(rec["stdout"])
    require(data.get("state") == "Pass", f"m6 state != Pass: {data}")
    before = data["beforeApproval"]
    after = data["afterApproval"]
    require(before == {"delivered": 0, "notifications": 0, "historyWrites": 0}, f"unexpected beforeApproval: {before}")
    require(after == {"delivered": 2, "notifications": 2, "historyWrites": 2}, f"unexpected afterApproval: {after}")
    states_seen = {entry.get("state") for entry in data.get("deniedResults", [])}
    require(states_seen == {"Untrusted", "Pending", "Revoked", "MismatchLocked"}, f"missing denied states: {states_seen}")
    return {
        "name": "trust_four_states_untrusted_deny",
        "state": "Pass",
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "exitCodes": {"m6_trust_four_states": rec["exitCode"]},
        "evidence": {
            "beforeApproval": before,
            "afterApproval": after,
            "deniedStates": sorted(states_seen),
        },
    }


def step_dec016_direct_vs_relay(
    root: Path,
    work: Path,
    m4_bin: Path,
    m5_bin: Path,
    m8_bin: Path,
    spawned_pids: list[int],
) -> dict[str, Any]:
    t0 = time.monotonic()
    # 1. m4 protocol-layer direct vs relay
    m4_rec = run_cmd([str(m4_bin), "--work-dir", str(work / "m4-dec016"), "--scenario", "dec016_chat_direct_only"], cwd=root)
    require(m4_rec["exitCode"] == 0, f"m4 dec016 exit={m4_rec['exitCode']} stderr={m4_rec['stderr']}")
    m4_data = parse_last_json(m4_rec["stdout"])
    require(m4_data.get("state") == "Pass", f"m4 dec016 state != Pass: {m4_data}")
    require(m4_data["direct"]["ackReceived"] is True, "m4 direct chat ack missing")
    require(m4_data["relay"]["deliveredCount"] == 0 and m4_data["relay"]["deliveredBytes"] == 0, "m4 relay chat leaked")
    require(
        m4_data["relay"]["senderErrorCode"] == "ChatRelayForbidden"
        and m4_data["relay"]["receiverErrorCode"] == "ChatRelayForbidden"
        and m4_data["relay"]["streamHeaderErrorCode"] == "ChatRelayForbidden",
        f"m4 relay error codes unexpected: {m4_data['relay']}",
    )

    # 2. m5 3-OS-process live Peer Relay chat rejection
    m5_dir = work / "m5-dec016"
    m5_dir.mkdir(parents=True, exist_ok=True)
    kg_s = run_cmd([str(m5_bin), "--role", "keygen", "--key", str(m5_dir / "s.key"), "--spki-out", str(m5_dir / "s.spki")], cwd=root)
    kg_r = run_cmd([str(m5_bin), "--role", "keygen", "--key", str(m5_dir / "r.key"), "--spki-out", str(m5_dir / "r.spki")], cwd=root)
    require(kg_s["exitCode"] == 0 and kg_r["exitCode"] == 0, "m5 keygen failed")

    relay_proc: subprocess.Popen[str] | None = None
    recv_proc: subprocess.Popen[str] | None = None
    send_proc: subprocess.Popen[str] | None = None
    try:
        relay_proc = subprocess.Popen(
            [str(m5_bin), "--role", "relay"],
            cwd=m5_dir,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(relay_proc.pid)
        ready, _ = wait_for_json_line(relay_proc, lambda o: o.get("event") == "ready", timeout=10.0)
        relay_addr = ready["relayAddr"]
        ctrl_addr = ready["controlAddr"]
        issued = control_call(ctrl_addr, {"cmd": "issue", "session_id": "m10-dec016", "ttl_ms": 10000, "tamper_once": False})
        s_ticket = json.dumps(issued["sender_ticket"])
        r_ticket = json.dumps(issued["receiver_ticket"])

        recv_proc = subprocess.Popen(
            [
                str(m5_bin), "--role", "receiver",
                "--relay-addr", relay_addr,
                "--ticket", r_ticket,
                "--key", str(m5_dir / "r.key"),
                "--peer-spki", str(m5_dir / "s.spki"),
                "--out-file", str(m5_dir / "out.bin"),
            ],
            cwd=m5_dir,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(recv_proc.pid)
        send_proc = subprocess.Popen(
            [
                str(m5_bin), "--role", "sender",
                "--relay-addr", relay_addr,
                "--ticket", s_ticket,
                "--key", str(m5_dir / "s.key"),
                "--peer-spki", str(m5_dir / "r.spki"),
                "--send-chat",
            ],
            cwd=m5_dir,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(send_proc.pid)
        r_out, r_err = recv_proc.communicate(timeout=15)
        s_out, s_err = send_proc.communicate(timeout=15)
        require(recv_proc.returncode == 0, f"m5 receiver exit={recv_proc.returncode} err={r_err}")
        require(send_proc.returncode == 0, f"m5 sender exit={send_proc.returncode} err={s_err}")
        r_json = parse_last_json(r_out)
        s_json = parse_last_json(s_out)
        require(r_json.get("errorCode") == "ChatRelayForbidden" and r_json.get("deliveredChatBytes") == 0 and r_json.get("appBytesCommitted") == 0, f"m5 receiver unexpected: {r_json}")
        require(s_json.get("errorCode") == "ChatRelayForbidden" and s_json.get("replyKind") == 4, f"m5 sender unexpected: {s_json}")
        require(not (m5_dir / "out.bin").exists(), "m5 out.bin must not exist on chat reject")

        stats = control_call(ctrl_addr, {"cmd": "stats"})
        control_call(ctrl_addr, {"cmd": "shutdown"})
        rel_out, rel_err = relay_proc.communicate(timeout=10)
        require(relay_proc.returncode == 0, f"m5 relay exit={relay_proc.returncode} err={rel_err}")
        rel_json = parse_last_json(rel_out)
        require(rel_json.get("orphanTasks") == 0 and rel_json.get("activeSockets") == 0, f"m5 relay dirty stop: {rel_json}")
    finally:
        terminate_and_reap(send_proc, spawned_pids)
        terminate_and_reap(recv_proc, spawned_pids)
        terminate_and_reap(relay_proc, spawned_pids)

    # 3. m8 Tier 3 framed Server Relay vs Tier 0 direct chat contrast
    m8_rec = run_cmd([str(m8_bin), "--work-dir", str(work / "m8-t3"), "--scenario", "tier3_server_relay_framed_and_dec016"], cwd=root)
    require(m8_rec["exitCode"] == 0, f"m8 tier3 exit={m8_rec['exitCode']} stderr={m8_rec['stderr']}")
    m8_data = parse_last_json(m8_rec["stdout"])
    require(m8_data.get("state") == "Pass", f"m8 tier3 state != Pass: {m8_data}")
    require(m8_data["selectedTier"] == "Tier3ServerRelay" and m8_data["hashMatched"] is True, f"m8 tier3 failed: {m8_data}")
    require(m8_data["relayStats"]["diskWrites"] == 0 and m8_data["relayDirEntries"] == 0, "m8 tier3 relay touched disk")
    require(
        m8_data["dec016"]["deliveredChatBytes"] == 0
        and m8_data["dec016"]["relayChatError"] == "ChatRelayForbidden"
        and m8_data["dec016"]["receiverChatError"] == "ChatRelayForbidden"
        and m8_data["dec016"]["policyChatError"] == "ChatRelayForbidden",
        f"m8 tier3 dec016 unexpected: {m8_data['dec016']}",
    )
    require(
        m8_data["directChatControl"]["tier"] == "Tier0Direct"
        and m8_data["directChatControl"]["ackReceived"] is True
        and m8_data["directChatControl"]["hashMatched"] is True,
        f"m8 tier0 direct chat control failed: {m8_data['directChatControl']}",
    )
    require(m8_data["activeTasksAfter"] == 0, "m8 tier3 leaked tasks")

    return {
        "name": "dec016_direct_vs_relay",
        "state": "Pass",
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "exitCodes": {
            "m4_dec016": m4_rec["exitCode"],
            "m5_keygen_sender": kg_s["exitCode"],
            "m5_keygen_receiver": kg_r["exitCode"],
            "m5_relay": relay_proc.returncode if relay_proc else None,
            "m5_receiver": recv_proc.returncode if recv_proc else None,
            "m5_sender": send_proc.returncode if send_proc else None,
            "m8_tier3_and_direct": m8_rec["exitCode"],
        },
        "evidence": {
            "m4DirectAck": m4_data["direct"]["ackReceived"],
            "m4DirectBytes": m4_data["direct"]["deliveredBytes"],
            "m4RelayErrors": {
                "sender": m4_data["relay"]["senderErrorCode"],
                "receiver": m4_data["relay"]["receiverErrorCode"],
                "streamHeader": m4_data["relay"]["streamHeaderErrorCode"],
            },
            "m5ReceiverError": r_json["errorCode"],
            "m5SenderError": s_json["errorCode"],
            "m5DeliveredChatBytes": r_json["deliveredChatBytes"],
            "m5RelayActiveSocketsAfter": stats["activeSockets"],
            "m5RelayOrphanTasks": rel_json["orphanTasks"],
            "m8Tier3HashMatched": m8_data["hashMatched"],
            "m8Tier3DiskWrites": m8_data["relayStats"]["diskWrites"],
            "m8Tier3DeliveredChatBytes": m8_data["dec016"]["deliveredChatBytes"],
            "m8Tier0DirectChatAck": m8_data["directChatControl"]["ackReceived"],
            "m8Tier0DirectChatBytes": m8_data["directChatControl"]["deliveredChatBytes"],
        },
    }


def step_zero_public_egress(root: Path, m8_bin: Path, spawned_pids: list[int]) -> dict[str, Any]:
    t0 = time.monotonic()
    proc: subprocess.Popen[str] | None = None
    try:
        proc = subprocess.Popen(
            [str(m8_bin), "--scenario", "loopback_socket_probe", "--hold-ms", "800"],
            cwd=root,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(proc.pid)
        held, _ = wait_for_json_line(proc, lambda o: o.get("phase") == "held", timeout=10.0)
        sockets = inspect_pid_sockets(int(held["pid"]))
        non_loopback = [
            s for s in sockets
            if not is_loopback_or_unspecified(s["localIp"]) or not is_loopback_or_unspecified(s["remoteIp"])
        ]
        out, err = proc.communicate(timeout=10)
        require(proc.returncode == 0, f"m8 loopback probe exit={proc.returncode} err={err}")
        final = parse_last_json(out)
        require(final.get("state") == "Pass" and final.get("activeTasksAfter") == 0, f"m8 probe failed: {final}")
        require(len(sockets) >= 2, f"expected >=2 observed kernel sockets, got {len(sockets)}")
        require(len(non_loopback) == 0, f"non-loopback sockets detected: {non_loopback}")
    finally:
        terminate_and_reap(proc, spawned_pids)

    return {
        "name": "zero_public_egress_runtime",
        "state": "Pass",
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "exitCodes": {"m8_loopback_socket_probe": proc.returncode if proc else None},
        "evidence": {
            "ipv6LoopbackAvailable": held.get("ipv6Tcp") is not None,
            "observedKernelSocketCount": len(sockets),
            "nonLoopbackCount": len(non_loopback),
            "sampleTables": sorted({s["table"] for s in sockets}),
        },
    }


def step_wal_recovery_and_backup(root: Path, work: Path, m6_bin: Path) -> dict[str, Any]:
    t0 = time.monotonic()
    wal_work = work / "m6-wal"
    bkp_work = work / "m6-backup"
    wal_rec = run_cmd([str(m6_bin), "--work-dir", str(wal_work), "--scenario", "corrupt_history_recovery_and_isolation"], cwd=root)
    require(wal_rec["exitCode"] == 0, f"m6 wal exit={wal_rec['exitCode']} stderr={wal_rec['stderr']}")
    wal_data = parse_last_json(wal_rec["stdout"])
    require(wal_data.get("state") == "Pass", f"m6 wal state != Pass: {wal_data}")

    b1 = Path(wal_data["backupPath"])
    b2 = Path(wal_data["secondBackupPath"])
    require(b1.is_file() and b2.is_file() and b1 != b2, "corrupt WAL backups missing or collided")
    require(CORRUPT_BACKUP_RE.match(b1.name) is not None, f"bad backup name 1: {b1.name}")
    require(CORRUPT_BACKUP_RE.match(b2.name) is not None, f"bad backup name 2: {b2.name}")
    pins_file = wal_work / "corrupt_wal/trust_pins.json"
    actual_pins_sha = sha256_file(pins_file)
    require(
        wal_data["pinsSha256Before"] == wal_data["pinsSha256After"] == actual_pins_sha,
        "trust_pins.json SHA-256 drifted across WAL corrupt recovery",
    )
    require(wal_data["pinsModeOctal"] == "0600", f"unexpected trust_pins mode: {wal_data['pinsModeOctal']}")

    bkp_rec = run_cmd([str(m6_bin), "--work-dir", str(bkp_work), "--scenario", "backup_export_isolation"], cwd=root)
    require(bkp_rec["exitCode"] == 0, f"m6 backup exit={bkp_rec['exitCode']} stderr={bkp_rec['stderr']}")
    bkp_data = parse_last_json(bkp_rec["stdout"])
    require(bkp_data.get("state") == "Pass", f"m6 backup state != Pass: {bkp_data}")

    export_dir = Path(bkp_data["exportDir"])
    exported_names = sorted(p.name for p in export_dir.iterdir())
    require(exported_names == ["business_backup.json"], f"unexpected exported files: {exported_names}")
    content = (export_dir / "business_backup.json").read_text(encoding="utf-8")
    for token in ("PRIVATE KEY", "PKCS8", "SECRET_KEY_MATERIAL", "trust_pins"):
        require(token not in content, f"forbidden token {token!r} leaked into business_backup.json")
    parsed_bkp = json.loads(content)
    require(parsed_bkp.get("recordCount") == 12 and len(parsed_bkp.get("records", [])) == 12, "backup record count mismatch")

    return {
        "name": "wal_corrupt_recovery_and_backup_isolation",
        "state": "Pass",
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "exitCodes": {
            "m6_corrupt_wal": wal_rec["exitCode"],
            "m6_backup_export": bkp_rec["exitCode"],
        },
        "evidence": {
            "backup1Name": b1.name,
            "backup2Name": b2.name,
            "distinctBackups": True,
            "pinsSha256Unchanged": True,
            "pinsSha256": actual_pins_sha,
            "pinsModeOctal": wal_data["pinsModeOctal"],
            "exportedFiles": exported_names,
            "verifiedRecords": 12,
            "secretsFound": 0,
        },
    }


def step_web_portal_and_clean_stop(
    root: Path,
    work: Path,
    m3a_bin: Path,
    m6_bin: Path,
    spawned_pids: list[int],
) -> dict[str, Any]:
    t0 = time.monotonic()
    # 1. m3a-https default HTTP off + pinned HTTPS health + clean stop (no TE+CL; tracked by P0-M9).
    m3a_dir = work / "m3a-server"
    http_port = free_loopback_port()
    m3a_proc: subprocess.Popen[str] | None = None
    try:
        m3a_proc = subprocess.Popen(
            [str(m3a_bin), "--work-dir", str(m3a_dir), "--http-address", f"127.0.0.1:{http_port}"],
            cwd=root,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(m3a_proc.pid)
        ready_evt, _ = wait_for_json_line(m3a_proc, lambda o: o.get("event") == "ready", timeout=10.0)
        require(ready_evt.get("http_enabled") is False, f"m3a http_enabled not false: {ready_evt}")
        ready_path = Path(ready_evt["ready_file"])
        ready_data = json.loads(ready_path.read_text(encoding="utf-8"))
        require(ready_data.get("http_enabled") is False and ready_data.get("http_address") is None, f"ready.json HTTP enabled: {ready_data}")

        http_refused = False
        try:
            with socket.create_connection(("127.0.0.1", http_port), timeout=1.0):
                pass
        except ConnectionRefusedError:
            http_refused = True
        require(http_refused, f"HTTP compat port {http_port} unexpectedly accepted connection")

        health = https_health_pinned(ready_data["host"], ready_data["fingerprint_sha256_der"])
        require(health["status"] == 200, f"HTTPS /health status={health['status']}")
        require(health["cacheControl"] == "no-store", f"unexpected Cache-Control: {health['cacheControl']}")
        require(health["xContentTypeOptions"] == "nosniff", f"unexpected X-Content-Type-Options: {health['xContentTypeOptions']}")

        stop_t0 = time.monotonic()
        m3a_proc.send_signal(signal.SIGTERM)
        m3a_out, m3a_err = m3a_proc.communicate(timeout=10)
        m3a_stop_ms = round((time.monotonic() - stop_t0) * 1000.0, 3)
        require(m3a_proc.returncode == 0, f"m3a exit={m3a_proc.returncode} err={m3a_err}")
        stop_evt = parse_last_json(m3a_out)
        require(stop_evt.get("event") == "stopped" and stop_evt.get("tasks") == 0, f"m3a stop event unexpected: {stop_evt}")
        stopped_ready = json.loads(ready_path.read_text(encoding="utf-8"))
        require(stopped_ready.get("stopped") is True and stopped_ready.get("tasks") == 0, f"m3a ready after stop unexpected: {stopped_ready}")
        require(not pid_alive(m3a_proc.pid), "m3a PID still alive after stop")
    finally:
        terminate_and_reap(m3a_proc, spawned_pids)

    # 2. m6 4-stage ordered shutdown under active yamux + 500 FIFO queue.
    m6_proc: subprocess.Popen[str] | None = None
    try:
        m6_proc = subprocess.Popen(
            [str(m6_bin), "--work-dir", str(work / "m6-shutdown"), "--scenario", "ordered_4_stage_shutdown"],
            cwd=root,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        spawned_pids.append(m6_proc.pid)
        ready_sd, _ = wait_for_json_line(m6_proc, lambda o: o.get("event") == "ready_for_sigterm", timeout=10.0)
        m6_proc.send_signal(signal.SIGTERM)
        m6_out, m6_err = m6_proc.communicate(timeout=15)
        require(m6_proc.returncode == 0, f"m6 shutdown exit={m6_proc.returncode} err={m6_err}")
        sd = parse_last_json(m6_out)
        tl = sd["timelineNs"]
        require(
            tl["stop_accept"] < tl["net_drain"] < tl["storage_fifo_drain"] < tl["exit"],
            f"m6 shutdown stage order violated: {tl}",
        )
        require(sd["netDrainMs"] <= 2000.0, f"m6 netDrainMs={sd['netDrainMs']} > 2000")
        require(sd["drainedCount"] == 500 and sd["persistedCount"] == 500, f"m6 FIFO lost records: {sd}")
        require(sd["orphanNetTasks"] == 0 and sd["orphanStorageTasks"] == 0, f"m6 orphan tasks: {sd}")
        require(Path(sd["walPath"]).is_file(), "m6 shutdown WAL missing")
    finally:
        terminate_and_reap(m6_proc, spawned_pids)

    return {
        "name": "web_portal_compat_and_clean_stop",
        "state": "Pass",
        "durationMs": round((time.monotonic() - t0) * 1000.0, 3),
        "exitCodes": {
            "m3a_server": m3a_proc.returncode if m3a_proc else None,
            "m6_ordered_shutdown": m6_proc.returncode if m6_proc else None,
        },
        "evidence": {
            "m3aDefaultHttpRefused": True,
            "m3aHttpsHealthStatus": health["status"],
            "m3aTlsVersion": health["tlsVersion"],
            "m3aDerSha256Matched": True,
            "m3aStopped": stopped_ready["stopped"],
            "m3aTasksAfterStop": stopped_ready["tasks"],
            "m3aStopElapsedMs": m3a_stop_ms,
            "m3aTeClNote": "Not probed in M10; M3A-HTTP-TE-CL-001 fixed in T-005 and verified Pass in P0-M9 (securityFindings=[]).",
            "m6CommittedAtSigterm": ready_sd.get("committedAtSignalReady"),
            "m6NetDrainMs": sd["netDrainMs"],
            "m6StorageDrainMs": sd["storageDrainMs"],
            "m6DrainedCount": sd["drainedCount"],
            "m6PersistedCount": sd["persistedCount"],
            "m6TimelineNs": tl,
            "m6OrphanTasks": 0,
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="P0-M10 cross-prototype negative drill.")
    parser.add_argument("--root", type=Path, default=None, help="Repository root directory.")
    parser.add_argument("--output-dir", type=Path, default=None, help="Output directory under target/phase0/.")
    args = parser.parse_args(sys.argv[1:] if argv is None else argv)

    root = (args.root if args.root is not None else default_repo_root()).resolve(strict=True)
    raw_out = args.output_dir if args.output_dir is not None else (root / "target/phase0/t004-runs/m10")
    if not raw_out.is_absolute():
        raw_out = root / raw_out
    output_dir = validate_output_dir(root, raw_out)
    work = output_dir / f"work-{uuid.uuid4().hex[:10]}"
    work.mkdir(parents=True, exist_ok=False)

    binary_rel_map = {
        "m4": "target/phase0/m4-build/release/p0-m4-proto-v2-state-machine",
        "m5": "target/phase0/m5-build/release/p0-m5-peer-relay-e2e",
        "m6": "target/phase0/m6-build/release/p0-m6-trust-pins-and-storage-resilience",
        "m8": "target/phase0/targets/m8/release/p0-m8-five-tier-conn-engine",
        "m3a": "target/phase0/b4-m3a-build/release/p0-m3a-server",
    }
    binaries_meta: dict[str, Any] = {}
    bins: dict[str, Path] = {}
    missing_bins: list[str] = []
    for key, rel in binary_rel_map.items():
        path = root / rel
        if not path.is_file() or not os.access(path, os.X_OK):
            missing_bins.append(rel)
            binaries_meta[key] = {"path": rel, "exists": False, "sha256": None}
        else:
            bins[key] = path
            binaries_meta[key] = {"path": rel, "exists": True, "sha256": sha256_file(path)}

    steps: list[dict[str, Any]] = []
    spawned_pids: list[int] = []
    fatal_error: str | None = None
    started_at = datetime.now(timezone.utc).isoformat()
    wall_t0 = time.monotonic()

    if missing_bins:
        fatal_error = f"missing required release binaries: {missing_bins}"
    else:
        plan = [
            ("trust_four_states_untrusted_deny", lambda: step_trust_four_states(root, work, bins["m6"])),
            ("dec016_direct_vs_relay", lambda: step_dec016_direct_vs_relay(root, work, bins["m4"], bins["m5"], bins["m8"], spawned_pids)),
            ("zero_public_egress_runtime", lambda: step_zero_public_egress(root, bins["m8"], spawned_pids)),
            ("wal_corrupt_recovery_and_backup_isolation", lambda: step_wal_recovery_and_backup(root, work, bins["m6"])),
            ("web_portal_compat_and_clean_stop", lambda: step_web_portal_and_clean_stop(root, work, bins["m3a"], bins["m6"], spawned_pids)),
        ]
        for step_name, fn in plan:
            try:
                steps.append(fn())
            except Exception as exc:  # noqa: BLE001
                steps.append(
                    {
                        "name": step_name,
                        "state": "Fail",
                        "error": f"{type(exc).__name__}: {exc}",
                    }
                )

    lingering = sorted({pid for pid in spawned_pids if pid_alive(pid)})
    all_steps_pass = (
        fatal_error is None
        and len(steps) == 5
        and all(step.get("state") == "Pass" for step in steps)
        and not lingering
    )
    overall_state = "Pass" if all_steps_pass else "Fail"
    exit_code = EXIT_PASS if all_steps_pass else EXIT_FAIL

    result = {
        "gate": ITEM,
        "item": ITEM,
        "state": overall_state,
        "exitCode": exit_code,
        "platform": "linux/x86_64",
        "startedAt": started_at,
        "durationMs": round((time.monotonic() - wall_t0) * 1000.0, 3),
        "workDir": str(work),
        "binaries": binaries_meta,
        "steps": steps,
        "lingeringPids": lingering,
        "fatalError": fatal_error,
        "notCovered": [
            "跨主机校园实网/AP 隔离与多级 NAT（待 P0-A）",
            "m3a-https RFC 9112 §6.3 TE+CL 缺陷 M3A-HTTP-TE-CL-001 已在 T-005 修复闭环（P0-M3a tlsHolCheck=Pass，见 docs/phase0/results/20261218T194235769013Z-P0-M3a-attempt-3-e9d428c7ed0d/gate.json；P0-M9 复验 Pass / exit 0、securityFindings=[]，见 target/phase0/t005-runs/m9/result.json）；本演练不重复探测 TE+CL",
            "Windows/macOS 实机与真实 rusqlite SQLite 引擎（Phase 1）",
        ],
    }
    write_json_atomic(output_dir / "result.json", result)
    print(json.dumps({"gate": ITEM, "state": overall_state, "exitCode": exit_code, "steps": [(s["name"], s["state"]) for s in steps], "lingeringPids": lingering}, ensure_ascii=False))
    return exit_code


if __name__ == "__main__":
    raise SystemExit(main())
