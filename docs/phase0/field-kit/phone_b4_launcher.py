#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Zero-guesswork LAN helper for P0-B4 real-phone HTTPS + PIN testing."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import importlib.util
import ipaddress
import json
import os
from pathlib import Path
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import time
from typing import Any

sys.dont_write_bytecode = True


def find_repo_root() -> Path:
    return Path(__file__).resolve().parents[3]


def validate_bind_ip(raw: str, *, allow_loopback: bool = False) -> str:
    try:
        addr = ipaddress.ip_address(raw.strip())
    except ValueError as error:
        raise ValueError(f"invalid IP address {raw!r}: {error}") from error
    if addr.is_unspecified:
        raise ValueError(f"wildcard bind address rejected: {addr}")
    if addr.is_multicast:
        raise ValueError(f"multicast bind address rejected: {addr}")
    if addr.is_loopback and not allow_loopback:
        raise ValueError(f"loopback address {addr} is unreachable from a phone; pass a LAN IPv4")
    return str(addr)


def enumerate_lan_ipv4() -> list[str]:
    found: list[str] = []
    ip_bin = shutil.which("ip") or ("/usr/sbin/ip" if Path("/usr/sbin/ip").is_file() else None)
    if ip_bin:
        try:
            proc = subprocess.run([ip_bin, "-j", "-4", "addr", "show", "up"], capture_output=True, text=True, timeout=5, check=False)
            if proc.returncode == 0 and proc.stdout.strip():
                interfaces = json.loads(proc.stdout)
                if isinstance(interfaces, list):
                    for iface in interfaces:
                        for info in iface.get("addr_info", []) if isinstance(iface, dict) else []:
                            local = info.get("local")
                            if isinstance(local, str):
                                try:
                                    addr = ipaddress.IPv4Address(local)
                                except ValueError:
                                    continue
                                if not (addr.is_loopback or addr.is_unspecified or addr.is_multicast or addr.is_link_local):
                                    found.append(str(addr))
        except (OSError, subprocess.SubprocessError, json.JSONDecodeError):
            pass
    if not found:
        try:
            for item in socket.getaddrinfo(socket.gethostname(), None, socket.AF_INET):
                raw_ip = item[4][0]
                addr = ipaddress.IPv4Address(raw_ip)
                if not (addr.is_loopback or addr.is_unspecified or addr.is_multicast or addr.is_link_local):
                    found.append(str(addr))
        except (OSError, ValueError):
            pass
    return list(dict.fromkeys(found))


def find_server_binary(repo_root: Path, explicit: Path | None) -> Path:
    candidates: list[Path] = []
    if explicit is not None:
        candidates.append(explicit if explicit.is_absolute() else (repo_root / explicit))
    candidates.extend([
        repo_root / "target" / "phase0" / "m3a-build-dev" / "release" / "p0-m3a-server",
        repo_root / "target" / "phase0" / "m3a-build" / "release" / "p0-m3a-server",
        repo_root / "target" / "phase0" / "b4-m3a-build" / "release" / "p0-m3a-server",
    ])
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate.resolve()
    raise FileNotFoundError(
        "p0-m3a-server release binary not found; build it first via P0-M3a or cargo build --release --locked --offline"
    )


def format_socket_addr(ip_text: str, port: int) -> str:
    addr = ipaddress.ip_address(ip_text)
    if addr.version == 6:
        return f"[{addr}]:{port}"
    return f"{addr}:{port}"


def load_b4_module(repo_root: Path) -> Any:
    path = repo_root / "docs" / "phase0" / "workspace" / "checks" / "P0-B4.py"
    spec = importlib.util.spec_from_file_location("_gridyard_fieldkit_b4_launcher", path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def write_draft(path: Path, origin: str, fingerprint: str) -> None:
    payload = {
        "operator": "TODO: 填写实测人姓名",
        "testedAt": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "subitems": {
            "androidChrome": {
                "status": "NotRun",
                "evidence": [
                    f"URL={origin}",
                    f"DER_SHA256={fingerprint}",
                    "TODO: 填写 Android Chrome 版本、证书详情指纹核对结果（无法查看须记 Blocked）及 PIN/上传/WS/剪贴板/锁定实测结果",
                ],
            },
            "iosSafari": {
                "status": "NotRun",
                "evidence": [
                    f"URL={origin}",
                    f"DER_SHA256={fingerprint}",
                    "TODO: 填写 iOS Safari 版本、证书详情指纹核对结果（无法查看须记 Blocked）及 PIN/上传/WS/剪贴板/锁定实测结果",
                ],
            },
        },
    }
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.chmod(path, 0o600)


def stop_server(proc: subprocess.Popen[bytes]) -> tuple[int, dict[str, Any]]:
    if proc.poll() is None:
        proc.send_signal(signal.SIGTERM)
    try:
        rest = proc.communicate(timeout=10)[0]
    except subprocess.TimeoutExpired:
        proc.kill()
        rest = proc.communicate()[0]
    stopped: dict[str, Any] = {}
    lines = [line.strip() for line in rest.decode("utf-8", errors="replace").splitlines() if line.strip()]
    if lines:
        try:
            parsed = json.loads(lines[-1])
            if isinstance(parsed, dict):
                stopped = parsed
        except json.JSONDecodeError:
            stopped = {"raw": lines[-1]}
    return proc.returncode, stopped


def make_session_dir(repo_root: Path, prefix: str) -> Path:
    parent = repo_root / "target" / "phase0" / "field-sessions"
    parent.mkdir(parents=True, exist_ok=True)
    os.chmod(parent, 0o700)
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    session = parent / f"{prefix}-{stamp}-{os.getpid()}"
    session.mkdir(mode=0o700, exist_ok=False)
    return session


def run_dry_run(repo_root: Path, explicit_bin: Path | None) -> int:
    rejected: dict[str, str] = {}
    for bad_ip, allow_loop in (("0.0.0.0", False), ("::", False), ("127.0.0.1", False)):
        try:
            validate_bind_ip(bad_ip, allow_loopback=allow_loop)
            raise RuntimeError(f"expected rejection for {bad_ip}")
        except ValueError as error:
            rejected[bad_ip] = str(error)

    lan_candidates = enumerate_lan_ipv4()
    binary = find_server_binary(repo_root, explicit_bin)
    session_dir = make_session_dir(repo_root, "b4-dry-run")
    work_dir = session_dir / "server"
    draft_path = session_dir / "b4-phone-manual.draft.json"
    cmd = [
        str(binary),
        "--work-dir",
        str(work_dir),
        "--address",
        "127.0.0.1:0",
        "--http-address",
        "127.0.0.1:0",
    ]
    proc: subprocess.Popen[bytes] | None = None
    try:
        proc = subprocess.Popen(cmd, cwd=repo_root, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        assert proc.stdout is not None
        ready_selected = select.select([proc.stdout], [], [], 10.0)[0]
        if not ready_selected:
            raise TimeoutError("p0-m3a-server did not emit ready event within 10s")
        ready_line = json.loads(proc.stdout.readline().decode("utf-8"))
        if ready_line.get("event") != "ready":
            raise RuntimeError(f"unexpected ready line: {ready_line!r}")

        ready = json.loads((work_dir / "ready.json").read_text(encoding="utf-8"))
        secrets = json.loads((work_dir / "secrets.json").read_text(encoding="utf-8"))
        fingerprint = ready["fingerprint_sha256_der"]
        pin = secrets["pin"]
        owner_panel = work_dir / "owner-panel.html"
        if not re.fullmatch(r"[0-9a-f]{64}", fingerprint):
            raise RuntimeError(f"invalid fingerprint format: {fingerprint!r}")
        if not re.fullmatch(r"[0-9]{6}", pin):
            raise RuntimeError("invalid PIN format")
        if not owner_panel.is_file():
            raise RuntimeError("owner-panel.html missing")

        write_draft(draft_path, ready["origin"], fingerprint)
        b4_mod = load_b4_module(repo_root)
        _statuses, meta, err = b4_mod.manual_report(repo_root, draft_path)
        if err is not None or not meta.get("valid"):
            raise RuntimeError(f"draft rejected by P0-B4.manual_report: {err}")

        exit_code, stopped = stop_server(proc)
        proc = None
        if exit_code != 0 or stopped != {"event": "stopped", "tasks": 0}:
            raise RuntimeError(f"server did not drain cleanly: rc={exit_code}, stopped={stopped!r}")

        summary = {
            "dryRun": "Pass",
            "wildcardRejected": rejected,
            "lanIpv4Candidates": lan_candidates,
            "serverBinary": str(binary),
            "loopbackOrigin": ready["origin"],
            "fingerprintFormatValid": True,
            "pinFormatValid": True,
            "ownerPanelPresent": True,
            "draftValidatedByP0B4": True,
            "httpDefaultDisabled": ready["http_enabled"] is False and ready["http_address"] is None,
            "serverExitCode": exit_code,
            "stoppedEvent": stopped,
        }
        print(json.dumps(summary, ensure_ascii=False, indent=2))
        return 0
    finally:
        if proc is not None and proc.poll() is None:
            stop_server(proc)
        shutil.rmtree(session_dir, ignore_errors=True)


def run_interactive(repo_root: Path, bind_ip: str, port: int, explicit_bin: Path | None) -> int:
    validated_ip = validate_bind_ip(bind_ip, allow_loopback=False)
    if not (0 <= port <= 65535):
        raise ValueError(f"port out of range: {port}")
    binary = find_server_binary(repo_root, explicit_bin)
    session_dir = make_session_dir(repo_root, "b4-phone")
    work_dir = session_dir / "server"
    draft_path = session_dir / "b4-phone-manual.draft.json"
    stderr_log_path = session_dir / "server.stderr.log"
    cmd = [
        str(binary),
        "--work-dir",
        str(work_dir),
        "--address",
        format_socket_addr(validated_ip, port),
        "--http-address",
        "127.0.0.1:0",
    ]
    stopping = False

    def handle_stop(_signum: int, _frame: Any) -> None:
        nonlocal stopping
        stopping = True

    signal.signal(signal.SIGINT, handle_stop)
    signal.signal(signal.SIGTERM, handle_stop)

    err_log = stderr_log_path.open("wb")
    os.chmod(stderr_log_path, 0o600)
    proc = subprocess.Popen(cmd, cwd=repo_root, stdout=subprocess.PIPE, stderr=err_log)
    try:
        assert proc.stdout is not None
        if not select.select([proc.stdout], [], [], 10.0)[0]:
            raise TimeoutError("p0-m3a-server did not emit ready event within 10s")
        ready_line = json.loads(proc.stdout.readline().decode("utf-8"))
        if ready_line.get("event") != "ready":
            raise RuntimeError(f"unexpected ready event: {ready_line!r}")
        ready = json.loads((work_dir / "ready.json").read_text(encoding="utf-8"))
        secrets = json.loads((work_dir / "secrets.json").read_text(encoding="utf-8"))
        fingerprint = ready["fingerprint_sha256_der"]
        owner_panel = work_dir / "owner-panel.html"
        write_draft(draft_path, ready["origin"], fingerprint)

        print("=== P0-B4 Phone Test Session Ready ===")
        print(f"Phone URL            : {ready['origin']}")
        print(f"DER SHA-256 (64-hex) : {fingerprint}")
        print(f"One-time 6-digit PIN : {secrets['pin']}")
        print(f"Owner panel HTML     : {owner_panel}")
        print(f"Draft manual report  : {draft_path}")
        print(f"Server stderr log    : {stderr_log_path}")
        print(f"HTTP compat default  : enabled={ready['http_enabled']} address={ready['http_address']}")
        print("Verify on phone cert details BEFORE entering PIN. Press Ctrl-C to stop cleanly.")
        sys.stdout.flush()

        while not stopping and proc.poll() is None:
            time.sleep(0.2)
    finally:
        exit_code, stopped = stop_server(proc)
        err_log.close()
        print(f"Server stopped: exitCode={exit_code}, event={json.dumps(stopped, ensure_ascii=False)}")
    return 0 if exit_code == 0 and stopped == {"event": "stopped", "tasks": 0} else 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=None, help="Repository root path")
    parser.add_argument("--server-bin", type=Path, default=None, help="Explicit path to p0-m3a-server")
    parser.add_argument("--list-ips", action="store_true", help="List local non-loopback IPv4 candidates and exit")
    parser.add_argument("--dry-run", action="store_true", help="Self-check IP guards, loopback lifecycle, and draft generation")
    parser.add_argument("--bind-ip", type=str, default=None, help="Explicit non-wildcard LAN IPv4/IPv6 to listen on")
    parser.add_argument("--port", type=int, default=0, help="TCP port for HTTPS listener (default: 0 ephemeral)")
    args = parser.parse_args()
    repo_root = args.root.resolve() if args.root else find_repo_root()

    try:
        if args.list_ips:
            print(json.dumps({"lanIpv4Candidates": enumerate_lan_ipv4()}, ensure_ascii=False, indent=2))
            return 0
        if args.dry_run:
            return run_dry_run(repo_root, args.server_bin)
        if not args.bind_ip:
            candidates = enumerate_lan_ipv4()
            raise ValueError(f"--bind-ip is required (detected LAN IPv4 candidates: {candidates})")
        return run_interactive(repo_root, args.bind_ip, args.port, args.server_bin)
    except Exception as error:
        print(f"ERROR: {type(error).__name__}: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
