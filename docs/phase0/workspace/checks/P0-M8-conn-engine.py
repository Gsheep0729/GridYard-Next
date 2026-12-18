#!/usr/bin/python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""P0-M8 checker: DEC-004 five-tier connection engine, DEC-016 direct-only chat, R3 diagnostics, zero public egress."""

from __future__ import annotations

import argparse
import ipaddress
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import traceback
from typing import Any

CARGO_BIN = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin"
PROTO_REL = "docs/phase0/workspace/prototypes/m8-five-tier-conn-engine"
BINARY_NAME = "p0-m8-five-tier-conn-engine"
TARGET_REL = "target/phase0/targets/m8"
RUST_SCENARIOS = (
    "tier0_dual_stack_happy_eyeballs",
    "tier1_hole_punch_bounded_timeout",
    "tier2_peer_relay_and_dec016",
    "tier3_server_relay_framed_and_dec016",
    "tier4_honest_diagnostics_r3",
)
APPROVED_DIRECT_DEPS = frozenset({"blake3", "ring", "serde", "serde_json", "tokio", "tokio-util"})
FORBIDDEN_EGRESS_PATTERNS = (
    re.compile(r"\b(?:stun|turns?|coturn|ice[-_]?server)\b", re.IGNORECASE),
    re.compile(r"\b(?:https?|wss?|ftp)://", re.IGNORECASE),
    re.compile(
        r"\b(?:dns\.google|one\.one\.one\.one|cloudflare|pool\.ntp|googleapis|amazonaws|relay\.gridyard)\b",
        re.IGNORECASE,
    ),
)
IPV4_RE = re.compile(r"\b(?:\d{1,3}\.){3}\d{1,3}\b")
QUOTED_STR_RE = re.compile(r'"([^"\n]*)"')
ROOT_CAUSE_CLAIM_RE = re.compile(
    r"\b(?:confirmed|definitely|root\s*cause\s*is|caused\s+by\s+ap\s+isolation)\b",
    re.IGNORECASE,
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
        "CARGO_TARGET_DIR": str(root / TARGET_REL),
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
    need(manifest.is_file(), "m8 Cargo.toml missing")
    need(lock.is_file(), "m8 Cargo.lock missing (generate Cargo.lock offline before running checker)")
    target_dir = root / TARGET_REL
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
    build_info = {"argv": cmd, "exitCode": proc.returncode, "logPath": str(log_path), "targetDir": str(target_dir)}
    need(proc.returncode == 0, f"m8 cargo build failed (rc={proc.returncode})")
    log_text = log_path.read_text(encoding="utf-8", errors="replace")
    need("warning:" not in log_text, "m8 cargo build emitted compiler warnings")
    binary = target_dir / "release" / BINARY_NAME
    need(binary.is_file(), "m8 release binary missing")
    return binary, build_info


def _is_allowed_loopback_ip(ip_str: str) -> bool:
    try:
        addr = ipaddress.ip_address(ip_str)
    except ValueError:
        return False
    if addr.is_loopback:
        return True
    if isinstance(addr, ipaddress.IPv6Address) and addr.ipv4_mapped is not None:
        return addr.ipv4_mapped.is_loopback
    return False


def _audit_reported_sockets(scenario_name: str, data: dict[str, Any]) -> None:
    rs = data.get("runtimeSockets")
    need(isinstance(rs, dict), f"{scenario_name}: missing runtimeSockets")
    need(rs.get("nonLoopbackCount") == 0, f"{scenario_name}: nonLoopbackCount != 0")
    for bucket in ("bound", "connected"):
        addrs = rs.get(bucket, [])
        need(isinstance(addrs, list), f"{scenario_name}: runtimeSockets.{bucket} not list")
        for item in addrs:
            host = _extract_host(str(item))
            need(_is_allowed_loopback_ip(host), f"{scenario_name}: non-loopback {bucket} socket {item}")


def _extract_host(endpoint: str) -> str:
    if endpoint.startswith("[") and "]:" in endpoint:
        return endpoint[1 : endpoint.index("]:")]
    if endpoint.count(":") == 1:
        return endpoint.split(":", 1)[0]
    return endpoint


def _static_egress_scan(proto_dir: Path) -> dict[str, Any]:
    scanned_files: list[str] = []
    violations: list[str] = []
    approved_deps_ok = True
    declared_deps: list[str] = []

    cargo_toml = proto_dir / "Cargo.toml"
    need(cargo_toml.is_file(), "Cargo.toml missing")
    import tomllib

    manifest = tomllib.loads(cargo_toml.read_text(encoding="utf-8"))
    deps = manifest.get("dependencies", {})
    if isinstance(deps, dict):
        declared_deps = sorted(deps.keys())
        extra = set(declared_deps) - APPROVED_DIRECT_DEPS
        if extra:
            approved_deps_ok = False
            violations.append(f"unapproved direct dependencies: {sorted(extra)}")

    candidates = [cargo_toml] + sorted((proto_dir / "src").rglob("*.rs"))
    for path in candidates:
        rel = str(path.relative_to(proto_dir))
        scanned_files.append(rel)
        text = path.read_text(encoding="utf-8")
        if path.suffix == ".rs":
            first_lines = "\n".join(text.splitlines()[:5])
            if "#![forbid(unsafe_code)]" not in first_lines:
                violations.append(f"{rel}: missing #![forbid(unsafe_code)] at top")
            if "SPDX-License-Identifier: MIT OR Apache-2.0" not in first_lines:
                violations.append(f"{rel}: missing SPDX header")
        for pat in FORBIDDEN_EGRESS_PATTERNS:
            for m in pat.finditer(text):
                violations.append(f"{rel}: forbidden egress keyword '{m.group(0)}'")
        for m in IPV4_RE.finditer(text):
            ip_str = m.group(0)
            if not _is_allowed_loopback_ip(ip_str) and ip_str not in ("0.0.0.0",):
                violations.append(f"{rel}: non-loopback IPv4 literal '{ip_str}'")
            elif ip_str == "0.0.0.0":
                violations.append(f"{rel}: wildcard IPv4 bind '{ip_str}' disallowed in m8 loopback checks")
        for m in QUOTED_STR_RE.finditer(text):
            s = m.group(1)
            candidate_ip = s
            if s.startswith("[") and "]:" in s:
                candidate_ip = s[1 : s.index("]:")]
            elif s.startswith("[") and s.endswith("]"):
                candidate_ip = s[1:-1]
            elif ":" in s and not s.startswith("tcp/") and s.count(":") >= 2:
                # Could be bare IPv6 literal.
                candidate_ip = s.split("/", 1)[0]
            else:
                continue
            if candidate_ip in ("::1",):
                continue
            try:
                addr = ipaddress.IPv6Address(candidate_ip)
                if not addr.is_loopback:
                    violations.append(f"{rel}: non-loopback IPv6 literal '{candidate_ip}'")
            except ValueError:
                pass

    return {
        "scannedFiles": scanned_files,
        "declaredDirectDeps": declared_deps,
        "approvedDirectDepsOnly": approved_deps_ok,
        "violationCount": len(violations),
        "violations": violations,
    }


def _decode_proc_ipv4(hex_addr: str) -> tuple[str, int]:
    ip_hex, port_hex = hex_addr.split(":", 1)
    b = bytes.fromhex(ip_hex)
    ip = ".".join(str(x) for x in reversed(b))
    return ip, int(port_hex, 16)


def _decode_proc_ipv6(hex_addr: str) -> tuple[str, int]:
    ip_hex, port_hex = hex_addr.split(":", 1)
    raw = bytes.fromhex(ip_hex)
    # Linux /proc/net/tcp6 prints each 32-bit word in host (little-endian) byte order.
    swapped = bytearray()
    for off in range(0, 16, 4):
        swapped.extend(reversed(raw[off : off + 4]))
    return str(ipaddress.IPv6Address(bytes(swapped))), int(port_hex, 16)


def _inspect_proc_sockets(pid: int) -> list[dict[str, Any]]:
    fd_dir = Path(f"/proc/{pid}/fd")
    inodes: set[str] = set()
    if fd_dir.is_dir():
        for entry in fd_dir.iterdir():
            try:
                target = os.readlink(entry)
            except OSError:
                continue
            if target.startswith("socket:[") and target.endswith("]"):
                inodes.add(target[8:-1])

    observed: list[dict[str, Any]] = []
    tables = (
        ("tcp", False),
        ("tcp6", True),
        ("udp", False),
        ("udp6", True),
    )
    for name, is_v6 in tables:
        p = Path(f"/proc/{pid}/net/{name}")
        if not p.is_file():
            continue
        for line in p.read_text(encoding="utf-8", errors="replace").splitlines()[1:]:
            parts = line.split()
            if len(parts) < 10:
                continue
            inode = parts[9]
            if inode not in inodes:
                continue
            decoder = _decode_proc_ipv6 if is_v6 else _decode_proc_ipv4
            l_ip, l_port = decoder(parts[1])
            r_ip, r_port = decoder(parts[2])
            observed.append({
                "table": name,
                "inode": inode,
                "localIp": l_ip,
                "localPort": l_port,
                "remoteIp": r_ip,
                "remotePort": r_port,
                "state": parts[3],
            })
    return observed


def _runtime_socket_audit(binary: Path, root: Path, env: dict[str, str], out: Path) -> dict[str, Any]:
    cmd = [str(binary), "--scenario", "loopback_socket_probe", "--hold-ms", "600"]
    proc = subprocess.Popen(
        cmd,
        cwd=root,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    observed: list[dict[str, Any]] = []
    non_loopback: list[dict[str, Any]] = []
    held_info: dict[str, Any] = {}
    final_info: dict[str, Any] = {}
    try:
        assert proc.stdout is not None
        first_line = proc.stdout.readline().strip()
        need(bool(first_line), "loopback_socket_probe produced no held line")
        held_info = json.loads(first_line)
        pid = int(held_info["pid"])
        observed = _inspect_proc_sockets(pid)
        for sock in observed:
            l_ok = _is_allowed_loopback_ip(sock["localIp"])
            r_ip = sock["remoteIp"]
            r_port = sock["remotePort"]
            r_unspecified_listen = r_port == 0 and r_ip in ("0.0.0.0", "::")
            r_ok = _is_allowed_loopback_ip(r_ip) or r_unspecified_listen
            if not (l_ok and r_ok):
                non_loopback.append(sock)
        rest_out, rest_err = proc.communicate(timeout=10)
        (out / "loopback_socket_probe.stdout.log").write_text(first_line + "\n" + rest_out, encoding="utf-8")
        (out / "loopback_socket_probe.stderr.log").write_text(rest_err, encoding="utf-8")
        need(proc.returncode == 0, f"loopback_socket_probe exited {proc.returncode}: {rest_err.strip()}")
        last_line = rest_out.strip().splitlines()[-1]
        final_info = json.loads(last_line)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)

    need(len(observed) >= 3, f"expected >= 3 live kernel sockets in /proc audit, got {len(observed)}")
    need(not non_loopback, f"detected non-loopback kernel sockets: {non_loopback}")
    need(final_info.get("activeTasksAfter") == 0, "loopback_socket_probe leaked tasks")
    _audit_reported_sockets("loopback_socket_probe", final_info)
    return {
        "heldEndpoints": held_info,
        "observedKernelSocketCount": len(observed),
        "observedKernelSockets": observed,
        "nonLoopbackCount": len(non_loopback),
        "ipv6LoopbackAvailable": bool(final_info.get("ipv6LoopbackAvailable")),
    }


def run(root: Path, out: Path) -> dict[str, Any]:
    out.mkdir(parents=True, exist_ok=True)
    env = isolated_env(root)
    proto_dir = root / PROTO_REL
    binary, build_info = run_build(root, out, env)

    scenarios: dict[str, Any] = {}
    work_base = out / "work"
    if work_base.exists():
        shutil.rmtree(work_base)
    work_base.mkdir(parents=True, exist_ok=True)
    ipv6_available: bool | None = None

    for name in RUST_SCENARIOS:
        case_work = work_base / name
        case_work.mkdir(parents=True, exist_ok=True)
        cmd = [str(binary), "--scenario", name, "--work-dir", str(case_work)]
        if name == "tier1_hole_punch_bounded_timeout":
            cmd.extend(["--budget-ms", "300"])
        elif name == "tier4_honest_diagnostics_r3":
            cmd.extend(["--budget-ms", "200"])
        proc = subprocess.run(
            cmd,
            cwd=root,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            timeout=60,
            check=False,
        )
        (out / f"{name}.stdout.log").write_text(proc.stdout, encoding="utf-8")
        (out / f"{name}.stderr.log").write_text(proc.stderr, encoding="utf-8")
        need(proc.returncode == 0, f"scenario {name} exited {proc.returncode}: {proc.stderr.strip()}")
        data = json.loads(proc.stdout.strip().splitlines()[-1])
        need(data.get("state") == "Pass", f"scenario {name} state != Pass")
        need(data.get("activeTasksAfter") == 0, f"scenario {name} leaked background tasks")
        _audit_reported_sockets(name, data)

        if name == "tier0_dual_stack_happy_eyeballs":
            ipv6_available = bool(data.get("ipv6LoopbackAvailable"))
            bh = data.get("ipv6BlackholeTimeout", {})
            need(bh.get("outcome") == "Timeout" and float(bh.get("elapsedMs", 0.0)) >= 200.0,
                 "IPv6 blackhole >=200 ms timeout check failed")
            if ipv6_available:
                fb = data.get("blackholeFallback", {})
                pref = data.get("ipv6Preference", {})
                need(fb.get("selectedFamily") == "ipv4" and float(fb.get("elapsedMs", 9999.0)) <= 220.0,
                     "Happy Eyeballs IPv4 fallback failed")
                need(pref.get("selectedFamily") == "ipv6" and float(pref.get("elapsedMs", 9999.0)) < 100.0,
                     "Happy Eyeballs IPv6 preference failed")
        elif name == "tier1_hole_punch_bounded_timeout":
            need(data.get("connected") is False, "tier1 unexpectedly connected")
            need(data.get("fallbackTier") == "Tier2PeerRelay", "tier1 did not degrade to Tier2PeerRelay")
            need(float(data.get("elapsedMs", 9999.0)) <= 420.0, "tier1 exceeded bounded budget")
            need(float(data.get("observedRatePktPerSec", 9999.0)) <= 32.0, "tier1 exceeded 32 pkt/s rate cap")
        elif name == "tier2_peer_relay_and_dec016":
            need(data.get("selectedTier") == "Tier2PeerRelay", "tier2 wrong selectedTier")
            need(data.get("hashMatched") is True and data.get("senderBlake3") == data.get("receiverBlake3"),
                 "tier2 blake3 mismatch")
            dec = data.get("dec016", {})
            need(dec.get("policyChatError") == "ChatRelayForbidden"
                 and dec.get("relayChatError") == "ChatRelayForbidden"
                 and dec.get("receiverChatError") == "ChatRelayForbidden"
                 and dec.get("deliveredChatBytes") == 0
                 and int(dec.get("blockedChatFrames", 0)) >= 1,
                 "tier2 DEC-016 enforcement failed")
            need(data.get("relayStats", {}).get("diskWrites") == 0, "tier2 relay wrote to disk")
        elif name == "tier3_server_relay_framed_and_dec016":
            need(data.get("selectedTier") == "Tier3ServerRelay", "tier3 wrong selectedTier")
            need(data.get("hashMatched") is True and data.get("senderBlake3") == data.get("receiverBlake3"),
                 "tier3 blake3 mismatch")
            need(data.get("relayDirEntries") == 0 and data.get("relayStats", {}).get("diskWrites") == 0,
                 "tier3 server relay wrote to disk")
            dec = data.get("dec016", {})
            need(dec.get("policyChatError") == "ChatRelayForbidden"
                 and dec.get("relayChatError") == "ChatRelayForbidden"
                 and dec.get("receiverChatError") == "ChatRelayForbidden"
                 and dec.get("deliveredChatBytes") == 0
                 and int(dec.get("blockedChatFrames", 0)) >= 1,
                 "tier3 DEC-016 enforcement failed")
            dc = data.get("directChatControl", {})
            need(dc.get("tier") == "Tier0Direct" and dc.get("ackReceived") is True
                 and dc.get("hashMatched") is True and int(dc.get("deliveredChatBytes", 0)) > 0,
                 "tier3 direct ChatAck control check failed")
        elif name == "tier4_honest_diagnostics_r3":
            need(data.get("selectedTier") == "Tier4Unreachable", "tier4 wrong selectedTier")
            need(data.get("connectionEstablished") is False, "tier4 unexpectedly connected")
            need(data.get("claimedRootCause") is None, "tier4 fabricated claimedRootCause")
            facts = data.get("observedFacts", [])
            unknowns = data.get("unknowns", [])
            need(isinstance(facts, list) and len(facts) >= 4, "tier4 missing observedFacts")
            need(isinstance(unknowns, list) and len(unknowns) >= 2, "tier4 missing unknowns")
            for f in facts:
                need(not ROOT_CAUSE_CLAIM_RE.search(str(f.get("detail", ""))),
                     f"tier4 fact claims unobserved root cause: {f}")

        scenarios[name] = data

    # Scenario 6: zero_public_egress_audit (static + live kernel /proc socket audit).
    static_audit = _static_egress_scan(proto_dir)
    need(static_audit["violationCount"] == 0, f"static egress violations: {static_audit['violations']}")
    runtime_audit = _runtime_socket_audit(binary, root, env, out)
    scenarios["zero_public_egress_audit"] = {
        "scenario": "zero_public_egress_audit",
        "state": "Pass",
        "staticAudit": static_audit,
        "runtimeKernelAudit": runtime_audit,
    }

    return {
        "gate": "P0-M8",
        "item": "P0-M8",
        "state": "Pass",
        "exitCode": 0,
        "platform": f"{platform.system().lower()}/{platform.machine()}",
        "binaryPath": str(binary),
        "ipv6LoopbackAvailable": bool(ipv6_available),
        "build": build_info,
        "scenarios": scenarios,
        "notCovered": [
            "跨机真实校园网 AP 隔离/多级 NAT 打洞实测（待 P0-A）",
            "TLS 1.3 RFC 7250 RPK 与五级引擎联编（M5 已单测 RPK Relay，Phase 1 合入 gridyard-net）",
            "QUIC/quinn 并发竞速与 WSS 443 封装（Phase 1）",
        ],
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
            "gate": "P0-M8",
            "item": "P0-M8",
            "state": "Fail",
            "exitCode": 20,
            "platform": f"{platform.system().lower()}/{platform.machine()}",
            "error": f"{type(exc).__name__}: {exc}",
        }
        code = 20
    write_json(out / "result.json", result)
    print(json.dumps(result, ensure_ascii=False))
    return code


if __name__ == "__main__":
    raise SystemExit(main())
