#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M5 checker: 3-process Peer Relay E2E with RFC 7250 Ed25519 RPK."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import select
import shutil
import signal
import socket
import subprocess
import time
import traceback
from typing import Any

CARGO_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
PROTO_REL = "docs/phase0/workspace/prototypes/m5-peer-relay-e2e"
SENTINEL = b"GRIDYARD_E2E_SECRET_SENTINEL_20261219"
BYTES_200MIB = 200 * 1024 * 1024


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
    need(manifest.is_file() and lock.is_file(), "m5 Cargo.toml or Cargo.lock missing")
    target_dir = root / "target/phase0/m5-build"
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
    need(proc.returncode == 0, f"m5 build failed (rc={proc.returncode})")
    need("warning:" not in log_path.read_text(encoding="utf-8", errors="replace"), "m5 build emitted warnings")
    binary = target_dir / "release/p0-m5-peer-relay-e2e"
    need(binary.is_file(), "m5 binary missing")
    return binary, {"argv": cmd, "exitCode": proc.returncode, "logPath": str(log_path)}


def ctrl_cmd(addr: str, payload: dict[str, Any]) -> dict[str, Any]:
    host, port_s = addr.rsplit(":", 1)
    with socket.create_connection((host, int(port_s)), timeout=5) as sock:
        sock.sendall((json.dumps(payload) + "\n").encode())
        buf = b""
        while b"\n" not in buf:
            chunk = sock.recv(4096)
            if not chunk:
                break
            buf += chunk
    return json.loads(buf.decode("utf-8").strip())


def ctrl_wire_sample(addr: str) -> bytes:
    host, port_s = addr.rsplit(":", 1)
    with socket.create_connection((host, int(port_s)), timeout=5) as sock:
        sock.sendall(b'{"cmd":"wire_sample"}\n')
        hdr = b""
        while b"\n" not in hdr:
            c = sock.recv(1024)
            if not c:
                break
            hdr += c
        line, rest = hdr.split(b"\n", 1)
        expected = json.loads(line.decode("utf-8"))["len"]
        data = bytearray(rest)
        while len(data) < expected:
            c = sock.recv(65536)
            if not c:
                break
            data.extend(c)
    return bytes(data[:expected])


def raw_ticket_attempt(relay_addr: str, ticket: dict[str, Any], claimed_role: str) -> dict[str, Any]:
    host, port_s = relay_addr.rsplit(":", 1)
    with socket.create_connection((host, int(port_s)), timeout=5) as sock:
        msg = json.dumps({"ticket": ticket, "claimed_role": claimed_role}) + "\n"
        sock.sendall(msg.encode())
        resp = sock.recv(4096)
    return json.loads(resp.decode("utf-8").strip())


def start_relay(binary: Path, env: dict[str, str], cwd: Path) -> tuple[subprocess.Popen[str], dict[str, Any]]:
    proc = subprocess.Popen(
        [str(binary), "--role", "relay"],
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    assert proc.stdout is not None
    need(bool(select.select([proc.stdout], [], [], 5)[0]), "relay ready timeout")
    ready = json.loads(proc.stdout.readline().strip())
    need(ready.get("event") == "ready", f"unexpected relay ready: {ready}")
    return proc, ready


def stop_relay_clean(proc: subprocess.Popen[str], ctrl_addr: str) -> dict[str, Any]:
    try:
        ctrl_cmd(ctrl_addr, {"cmd": "shutdown"})
    except OSError:
        proc.terminate()
    out, err = proc.communicate(timeout=5)
    need(proc.returncode == 0, f"relay exited {proc.returncode}: {err}")
    return json.loads(out.strip().splitlines()[-1])


def inspect_relay_fds(pid: int) -> tuple[list[str], list[str]]:
    """Return (all_targets, unexpected_regular_files)."""
    targets: list[str] = []
    regular: list[str] = []
    fd_dir = Path(f"/proc/{pid}/fd")
    for entry in sorted(fd_dir.iterdir(), key=lambda p: int(p.name)):
        try:
            target = os.readlink(entry)
        except OSError:
            continue
        targets.append(f"{entry.name}->{target}")
        # Allowed: socket:, anon_inode:, pipe:, /dev/null
        if target.startswith("/") and not target.startswith("/dev/"):
            regular.append(f"{entry.name}->{target}")
    return targets, regular


def read_last_json(text: str) -> dict[str, Any]:
    lines = [ln.strip() for ln in text.splitlines() if ln.strip()]
    return json.loads(lines[-1]) if lines else {}


def wait_active_sockets_zero(ctrl_addr: str, timeout_s: float = 2.0) -> dict[str, Any]:
    deadline = time.monotonic() + timeout_s
    last: dict[str, Any] = {}
    while time.monotonic() < deadline:
        last = ctrl_cmd(ctrl_addr, {"cmd": "stats"})
        if last.get("activeSockets") == 0:
            return last
        time.sleep(0.02)
    return last


def find_staging_leftovers(work: Path) -> list[str]:
    leftovers: list[str] = []
    for p in work.rglob("*"):
        if p.name.startswith(".gy-stage-") or p.name.endswith(".part"):
            leftovers.append(str(p))
    return leftovers


def run(root: Path, out: Path) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    env = isolated_env(root)
    binary, build_info = build(root, out, env)
    work = out / "work"
    if work.exists():
        shutil.rmtree(work)
    keys_dir = work / "keys"
    relay_cwd = work / "relay_cwd"
    keys_dir.mkdir(parents=True)
    relay_cwd.mkdir(parents=True)

    # Generate independent Ed25519 RPK identities for sender and receiver (relay never sees keys).
    s_key, s_spki = keys_dir / "sender.pkcs8", keys_dir / "sender.spki"
    r_key, r_spki = keys_dir / "receiver.pkcs8", keys_dir / "receiver.spki"
    for k, sp in ((s_key, s_spki), (r_key, r_spki)):
        rc = subprocess.call([str(binary), "--role", "keygen", "--key", str(k), "--spki-out", str(sp)],
                             cwd=root, env=env)
        need(rc == 0, "keygen failed")

    scenarios: dict[str, Any] = {}

    # 1. ticket_negative: expired, wrong role, and replay rejected before RelayReady.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        exp_pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "exp-1", "ttl_ms": 40})
        time.sleep(0.12)
        exp_resp = raw_ticket_attempt(r_ready["relayAddr"], exp_pair["sender_ticket"], "sender")
        need(exp_resp.get("status") == "Rejected" and exp_resp.get("code") == "TicketExpired",
             f"expired ticket not rejected: {exp_resp}")

        role_pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "role-1", "ttl_ms": 5000})
        role_resp = raw_ticket_attempt(r_ready["relayAddr"], role_pair["receiver_ticket"], "sender")
        need(role_resp.get("status") == "Rejected" and role_resp.get("code") == "TicketRoleMismatch",
             f"wrong-role ticket not rejected: {role_resp}")

        rep_pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "rep-1", "ttl_ms": 5000})
        # First use consumes the ticket (blocks waiting for receiver until we connect/close).
        host, port_s = r_ready["relayAddr"].rsplit(":", 1)
        first_sock = socket.create_connection((host, int(port_s)), timeout=5)
        first_sock.sendall((json.dumps({"ticket": rep_pair["sender_ticket"], "claimed_role": "sender"}) + "\n").encode())
        time.sleep(0.05)
        rep_resp = raw_ticket_attempt(r_ready["relayAddr"], rep_pair["sender_ticket"], "sender")
        first_sock.close()
        need(rep_resp.get("status") == "Rejected" and rep_resp.get("code") == "TicketReplayed",
             f"replayed ticket not rejected: {rep_resp}")
        scenarios["ticket_negative"] = {
            "state": "Pass",
            "expired": exp_resp,
            "wrongRole": role_resp,
            "replay": rep_resp,
        }
    finally:
        stop_relay_clean(r_proc, r_ready["controlAddr"])

    # 2. relay_zero_disk_and_zero_plaintext: sentinel injected, zero disk files, zero plaintext on wire.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "sent-1", "ttl_ms": 10000})
        dst = work / "sentinel.bin"
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(dst)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--bytes", str(16 * 1024 * 1024),
             "--inject-sentinel", "--pace-ms", "1"],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        regular_fds_seen: list[str] = []
        last_fd_snapshot: list[str] = []
        while send_p.poll() is None or recv_p.poll() is None:
            fds, reg = inspect_relay_fds(r_ready["pid"])
            last_fd_snapshot = fds
            regular_fds_seen.extend(reg)
            time.sleep(0.01)
        s_out, s_err = send_p.communicate(timeout=10)
        r_out, r_err = recv_p.communicate(timeout=10)
        need(send_p.returncode == 0 and recv_p.returncode == 0, f"sentinel transfer failed: {s_err} | {r_err}")
        wire_sample = ctrl_wire_sample(r_ready["controlAddr"])
        sample_log = out / "relay_wire_sample.bin"
        sample_log.write_bytes(wire_sample)
        relay_cwd_files = [str(p) for p in relay_cwd.rglob("*")]
        sentinel_in_wire = SENTINEL in wire_sample
        sentinel_in_dst = SENTINEL in dst.read_bytes()
        need(sentinel_in_dst, "sanity check failed: receiver decrypted file lacks sentinel")
        need(not sentinel_in_wire, "SECURITY VIOLATION: plaintext sentinel appeared in relay wire sample")
        need(not relay_cwd_files, f"relay created files in cwd: {relay_cwd_files}")
        need(not regular_fds_seen, f"relay opened regular files: {regular_fds_seen}")
        need(len(wire_sample) >= 64 * 1024, "wire sample too small")
        after_stats = wait_active_sockets_zero(r_ready["controlAddr"])
        need(after_stats.get("activeSockets") == 0, f"active_sockets leaked after sentinel transfer: {after_stats}")
        leftovers = find_staging_leftovers(work)
        need(not leftovers, f"staging leftovers after sentinel transfer: {leftovers}")
        scenarios["relay_zero_disk_and_zero_plaintext"] = {
            "state": "Pass",
            "relayPid": r_ready["pid"],
            "wireSampleBytes": len(wire_sample),
            "sentinelInReceiverPlaintext": sentinel_in_dst,
            "sentinelInRelayWire": sentinel_in_wire,
            "relayCwdFiles": relay_cwd_files,
            "relayRegularFdsObserved": regular_fds_seen,
            "relayFdSnapshotSample": last_fd_snapshot,
            "activeSocketsAfter": after_stats["activeSockets"],
            "stagingLeftovers": leftovers,
        }
    finally:
        sentinel_shutdown = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(sentinel_shutdown.get("activeSockets") == 0, f"active_sockets non-zero at shutdown: {sentinel_shutdown}")

    # 3. relay_tamper_abort: flip 1 bit in-flight after RelayReady -> AEAD aborts, 0 committed bytes.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "tamp-1", "ttl_ms": 10000, "tamper_once": True})
        dst = work / "tampered.bin"
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(dst)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--bytes", str(4 * 1024 * 1024)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        _, s_err = send_p.communicate(timeout=15)
        _, r_err = recv_p.communicate(timeout=15)
        stats = ctrl_cmd(r_ready["controlAddr"], {"cmd": "stats"})
        need(stats.get("tamperedBit") is True, "relay did not inject 1-bit tamper")
        need(recv_p.returncode != 0, "receiver unexpectedly succeeded despite tampered ciphertext")
        need(not dst.exists() and not dst.with_suffix(".part").exists(), "receiver retained corrupted data")
        r_err_json = read_last_json(r_err)
        need(r_err_json.get("appBytesCommitted") == 0, "receiver committed corrupted bytes")
        after_stats = wait_active_sockets_zero(r_ready["controlAddr"])
        need(after_stats.get("activeSockets") == 0, f"active_sockets leaked after tamper abort: {after_stats}")
        leftovers = find_staging_leftovers(work)
        need(not leftovers, f"staging leftovers after tamper abort: {leftovers}")
        scenarios["relay_tamper_abort"] = {
            "state": "Pass",
            "tamperedBitInjected": stats["tamperedBit"],
            "receiverExitCode": recv_p.returncode,
            "receiverError": r_err_json.get("error"),
            "senderExitCode": send_p.returncode,
            "senderError": read_last_json(s_err).get("error"),
            "finalFileExists": dst.exists(),
            "partFileExists": dst.with_suffix(".part").exists(),
            "activeSocketsAfter": after_stats["activeSockets"],
            "stagingLeftovers": leftovers,
        }
    finally:
        tamper_shutdown = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(tamper_shutdown.get("activeSockets") == 0, f"active_sockets non-zero after tamper shutdown: {tamper_shutdown}")

    # 4a. transfer_200mib: full 200 MiB end-to-end encrypted transfer + RSS <= 32 MiB delta.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "big-200m", "ttl_ms": 60000})
        dst = work / "big200.bin"
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(dst)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--bytes", str(BYTES_200MIB)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        s_out, s_err = send_p.communicate(timeout=120)
        r_out, r_err = recv_p.communicate(timeout=120)
        need(send_p.returncode == 0 and recv_p.returncode == 0, f"200MiB failed: {s_err} | {r_err}")
        s_json = read_last_json(s_out)
        r_json = read_last_json(r_out)
        stats = wait_active_sockets_zero(r_ready["controlAddr"])
        need(stats.get("activeSockets") == 0, f"active_sockets leaked after 200MiB transfer: {stats}")
        need(s_json["bytesSent"] == BYTES_200MIB and r_json["bytesReceived"] == BYTES_200MIB, "200MiB size mismatch")
        need(s_json["blake3"] == r_json["blake3"], "200MiB blake3 mismatch")
        need(dst.stat().st_size == BYTES_200MIB, "200MiB disk size mismatch")
        delta_hwm_mib = stats["deltaHwmKib"] / 1024.0
        need(delta_hwm_mib <= 32.0, f"relay RSS delta {delta_hwm_mib:.2f} MiB > 32 MiB")
        need(not find_staging_leftovers(work), "staging leftovers after 200MiB transfer")
        dst.unlink()
    finally:
        relay_shutdown_big = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(relay_shutdown_big.get("activeSockets") == 0, f"active_sockets non-zero at 200MiB shutdown: {relay_shutdown_big}")

    # 4b. cancel_drain: SIGTERM all 3 active processes mid-transfer -> <=500ms exit & 0 orphans.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "cancel-1", "ttl_ms": 60000})
        dst_c = work / "cancel200.bin"
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(dst_c)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--bytes", str(BYTES_200MIB), "--pace-ms", "5"],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        assert send_p.stdout is not None and recv_p.stdout is not None
        need(bool(select.select([recv_p.stdout], [], [], 15)[0]), "cancel test receiver progress timeout")
        prog_line = recv_p.stdout.readline().strip()
        need(json.loads(prog_line).get("event") == "progress", f"unexpected progress line: {prog_line}")
        t0 = time.monotonic()
        for p in (send_p, recv_p, r_proc):
            p.send_signal(signal.SIGTERM)
        s_out_c, s_err_c = send_p.communicate(timeout=5)
        r_out_c, r_err_c = recv_p.communicate(timeout=5)
        rel_out_c, rel_err_c = r_proc.communicate(timeout=5)
        wall_drain_ms = (time.monotonic() - t0) * 1000.0
        need(send_p.returncode == 0 and recv_p.returncode == 0 and r_proc.returncode == 0,
             f"SIGTERM non-zero exit: s={send_p.returncode}({s_err_c}) r={recv_p.returncode}({r_err_c}) rel={r_proc.returncode}({rel_err_c})")
        sj, rj, relj = read_last_json(s_out_c), read_last_json(r_out_c), read_last_json(rel_out_c)
        need(wall_drain_ms <= 500.0, f"3-process SIGTERM drain {wall_drain_ms:.2f}ms > 500ms")
        for node_j in (sj, rj, relj):
            need(node_j.get("event") == "shutdown" and node_j.get("within500ms") is True and node_j.get("orphanTasks") == 0,
                 f"bad shutdown report: {node_j}")
        need(not dst_c.exists() and not dst_c.with_suffix(".part").exists(), "cancel left partial file")
        need(relj.get("activeSockets") == 0 and relj.get("pendingCount") == 0, f"cancel shutdown leaked maps: {relj}")
        need(not find_staging_leftovers(work), "staging leftovers after cancel drain")
    finally:
        if r_proc.poll() is None:
            r_proc.kill()
            r_proc.wait(timeout=5)

    scenarios["transfer_200mib_and_cancel_drain"] = {
        "state": "Pass",
        "transferBytes": BYTES_200MIB,
        "blake3": s_json["blake3"],
        "senderElapsedMs": s_json["elapsedMs"],
        "throughputMibPerSec": s_json["mibPerSec"],
        "relayBaselineRssKib": stats["baselineRssKib"],
        "relayPeakHwmKib": stats["peakHwmKib"],
        "relayDeltaHwmMib": delta_hwm_mib,
        "relayActiveSocketsAfter": stats["activeSockets"],
        "relayShutdown": relay_shutdown_big,
        "cancelDrainWallMs": wall_drain_ms,
        "cancelNodes": {"sender": sj, "receiver": rj, "relay": relj},
    }

    # 5. dec016_relay_chat_rejected: chat frame inside E2E relay tunnel must fail-closed.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "chat-1", "ttl_ms": 10000})
        dst_chat = work / "chat_unused.bin"
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(dst_chat)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--send-chat"],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        s_out_ch, s_err_ch = send_p.communicate(timeout=10)
        r_out_ch, r_err_ch = recv_p.communicate(timeout=10)
        need(send_p.returncode == 0 and recv_p.returncode == 0, f"chat reject process failed: {s_err_ch} | {r_err_ch}")
        sc = read_last_json(s_out_ch)
        rc_j = read_last_json(r_out_ch)
        need(sc.get("errorCode") == "ChatRelayForbidden" and rc_j.get("errorCode") == "ChatRelayForbidden",
             f"DEC-016 mismatch: sender={sc} receiver={rc_j}")
        need(rc_j.get("deliveredChatCount") == 0 and rc_j.get("deliveredChatBytes") == 0 and not dst_chat.exists(),
             "DEC-016 delivered chat or file bytes over relay")
        chat_after = wait_active_sockets_zero(r_ready["controlAddr"])
        need(chat_after.get("activeSockets") == 0, f"active_sockets leaked after chat reject: {chat_after}")
        scenarios["dec016_relay_chat_rejected"] = {
            "state": "Pass",
            "sender": sc,
            "receiver": rc_j,
            "activeSocketsAfter": chat_after["activeSockets"],
        }
    finally:
        chat_shutdown = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(chat_shutdown.get("activeSockets") == 0, f"active_sockets non-zero after chat shutdown: {chat_shutdown}")

    # 6. ttl_eviction_and_socket_cleanup: unpaired pending peer, used_tickets, tamper_sessions all expire cleanly.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        ttl_pair = ctrl_cmd(
            r_ready["controlAddr"],
            {"cmd": "issue", "session_id": "ttl-1", "ttl_ms": 300, "tamper_once": True},
        )
        host, port_s = r_ready["relayAddr"].rsplit(":", 1)
        lonely_sock = socket.create_connection((host, int(port_s)), timeout=5)
        try:
            lonely_sock.sendall(
                (json.dumps({"ticket": ttl_pair["sender_ticket"], "claimed_role": "sender"}) + "\n").encode()
            )
            before_exp: dict[str, Any] = {}
            deadline = time.monotonic() + 0.2
            while time.monotonic() < deadline:
                before_exp = ctrl_cmd(r_ready["controlAddr"], {"cmd": "stats"})
                if before_exp.get("pendingCount") == 1:
                    break
                time.sleep(0.01)
            need(
                before_exp.get("usedTicketsCount") == 1
                and before_exp.get("pendingCount") == 1
                and before_exp.get("activeSockets") == 1
                and before_exp.get("tamperSessionsCount") == 1,
                f"expected active TTL entries before expiry: {before_exp}",
            )
            time.sleep(0.65)
            after_exp: dict[str, Any] = {}
            deadline = time.monotonic() + 1.0
            while time.monotonic() < deadline:
                after_exp = ctrl_cmd(r_ready["controlAddr"], {"cmd": "stats"})
                if (
                    after_exp.get("usedTicketsCount") == 0
                    and after_exp.get("pendingCount") == 0
                    and after_exp.get("activeSockets") == 0
                    and after_exp.get("tamperSessionsCount") == 0
                ):
                    break
                time.sleep(0.02)
            need(
                after_exp.get("usedTicketsCount") == 0
                and after_exp.get("pendingCount") == 0
                and after_exp.get("activeSockets") == 0
                and after_exp.get("tamperSessionsCount") == 0
                and after_exp.get("evictedUsedTickets", 0) >= 1
                and after_exp.get("evictedPendingPeers", 0) >= 1
                and after_exp.get("evictedTamperSessions", 0) >= 1,
                f"TTL eviction incomplete: {after_exp}",
            )
            lonely_sock.settimeout(1.0)
            eof = lonely_sock.recv(16)
            need(eof == b"", f"expired pending socket was not closed by relay: {eof!r}")
            scenarios["ttl_eviction_and_socket_cleanup"] = {
                "state": "Pass",
                "beforeExpiry": {
                    "usedTicketsCount": before_exp["usedTicketsCount"],
                    "pendingCount": before_exp["pendingCount"],
                    "activeSockets": before_exp["activeSockets"],
                    "tamperSessionsCount": before_exp["tamperSessionsCount"],
                },
                "afterExpiry": {
                    "usedTicketsCount": after_exp["usedTicketsCount"],
                    "pendingCount": after_exp["pendingCount"],
                    "activeSockets": after_exp["activeSockets"],
                    "tamperSessionsCount": after_exp["tamperSessionsCount"],
                    "evictedUsedTickets": after_exp["evictedUsedTickets"],
                    "evictedPendingPeers": after_exp["evictedPendingPeers"],
                    "evictedTamperSessions": after_exp["evictedTamperSessions"],
                },
                "pendingSocketClosedEof": eof == b"",
            }
        finally:
            lonely_sock.close()
    finally:
        ttl_shutdown = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(ttl_shutdown.get("activeSockets") == 0, f"active_sockets non-zero after TTL shutdown: {ttl_shutdown}")

    # 7. receiver_collision_no_overwrite: fs-atomic publish_once refuses overwrite and leaves 0 staging dirs.
    r_proc, r_ready = start_relay(binary, env, relay_cwd)
    try:
        pair = ctrl_cmd(r_ready["controlAddr"], {"cmd": "issue", "session_id": "coll-1", "ttl_ms": 10000})
        col_dst = work / "collision.bin"
        original = b"ORIGINAL_KEEP_INTACT"
        col_dst.write_bytes(original)
        recv_p = subprocess.Popen(
            [str(binary), "--role", "receiver", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["receiver_ticket"]), "--key", str(r_key),
             "--peer-spki", str(s_spki), "--out-file", str(col_dst)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        send_p = subprocess.Popen(
            [str(binary), "--role", "sender", "--relay-addr", r_ready["relayAddr"],
             "--ticket", json.dumps(pair["sender_ticket"]), "--key", str(s_key),
             "--peer-spki", str(r_spki), "--bytes", str(64 * 1024)],
            cwd=work, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        _, _s_err_col = send_p.communicate(timeout=15)
        _, r_err_col = recv_p.communicate(timeout=15)
        r_err_json = read_last_json(r_err_col)
        need(recv_p.returncode != 0 and "Collision" in str(r_err_json.get("error", "")),
             f"receiver did not fail with Collision: rc={recv_p.returncode} err={r_err_json}")
        need(col_dst.read_bytes() == original, "existing destination file was overwritten")
        leftovers = find_staging_leftovers(work)
        need(not leftovers, f"staging leftovers after collision: {leftovers}")
        col_after = wait_active_sockets_zero(r_ready["controlAddr"])
        need(col_after.get("activeSockets") == 0, f"active_sockets leaked after collision: {col_after}")
        scenarios["receiver_collision_no_overwrite"] = {
            "state": "Pass",
            "receiverExitCode": recv_p.returncode,
            "receiverError": r_err_json.get("error"),
            "originalPreserved": True,
            "stagingLeftovers": leftovers,
            "activeSocketsAfter": col_after["activeSockets"],
        }
    finally:
        col_shutdown = stop_relay_clean(r_proc, r_ready["controlAddr"])
    need(col_shutdown.get("activeSockets") == 0, f"active_sockets non-zero after collision shutdown: {col_shutdown}")

    return {
        "item": "P0-M5",
        "state": "Pass",
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "build": build_info,
        "scenarios": scenarios,
        "notCovered": ["跨主机真实校园隔离 AP 转发", "QUIC/WSS 443 Tier 3 服务器中继"],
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
            "item": "P0-M5",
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
