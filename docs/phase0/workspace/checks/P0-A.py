#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Independent P0-A checker.

This checker validates the fixed-endpoint prototype, runs only loopback and
TEST-NET negative probes, and consumes an operator supplied six-scenario report
when one is provided. It never changes git state and never writes formal
results directories on its own.
"""
from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import time
import threading
from typing import Any

ITEM = "P0-A"
PROTOTYPE_REL = "docs/phase0/workspace/prototypes/p0-a-net-probe"
PROTOTYPE_FILES = (
    "Cargo.toml",
    "Cargo.lock",
    "DEPENDENCIES.json",
    "README.md",
    "src/lib.rs",
    "src/bin/responder.rs",
    "src/bin/prober.rs",
)
RUST_PATH = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"
CARGO = "/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo"
GIT = "/usr/bin/git"


def utc_now() -> str:
    return datetime.now(timezone.utc).isoformat(timespec="microseconds")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def safe_output_path(path: Path) -> Path:
    if path.exists() or path.is_symlink():
        raise ValueError(f"refusing to overwrite existing output or symlink: {path}")
    if path.parent.is_symlink():
        raise ValueError(f"output parent is symlink: {path.parent}")
    return path


def write_bytes(path: Path, data: bytes) -> None:
    safe_output_path(path)
    with path.open("xb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())


def write_json(path: Path, value: Any) -> None:
    write_bytes(path, (json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True) + "\n").encode("utf-8"))


def root_path(value: str) -> Path:
    root = Path(value).resolve(strict=True)
    expected = Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next").resolve()
    if root != expected:
        raise ValueError(f"--root must be the authorized repository: {expected}")
    if not (root / ".git").exists():
        raise ValueError("--root is not a git repository")
    return root


def output_path(root: Path, value: str) -> Path:
    requested = Path(value)
    if not requested.is_absolute():
        requested = root / requested
    if requested.is_symlink():
        raise ValueError("--output-dir must not be a symlink")
    output = requested.resolve()
    target = (root / "target/phase0").resolve(strict=True)
    results = (root / "docs/phase0/results").resolve(strict=True)
    if output == target or output == results:
        raise ValueError("--output-dir must be a private child directory")
    under_target = output.is_relative_to(target)
    under_results = output.is_relative_to(results)
    if not under_target and not under_results:
        raise ValueError("--output-dir must be under target/phase0 or docs/phase0/results")
    if under_results and not output.exists():
        output.mkdir(parents=True, exist_ok=False, mode=0o700)
    if under_target:
        output.mkdir(parents=True, exist_ok=True, mode=0o700)
    if not output.is_dir():
        raise ValueError("--output-dir is not a directory")
    children = list(output.iterdir())
    for child in children:
        if child.is_symlink():
            raise ValueError(f"output directory contains a symlink and is rejected: {child}")
    if children:
        raise ValueError(f"output directory must be empty; refusing to overwrite existing output: {output}")
    if not output.is_dir():
        raise ValueError("--output-dir is not a directory")
    if output.stat().st_uid != os.getuid():
        raise ValueError("--output-dir is not owned by the current user")
    output.chmod(0o700)
    return output


def env(root: Path) -> dict[str, str]:
    phase = root / "target/phase0"
    values = dict(os.environ)
    values.update({
        "PATH": RUST_PATH,
        "CARGO_HOME": str(phase / "cargo-home"),
        "CARGO_NET_OFFLINE": "true",
        "CARGO_TARGET_DIR": str(phase / "p0-a-cargo-target"),
        "HOME": str(phase / "home"),
        "TMPDIR": str(phase / "tmp"),
        "RUSTUP_HOME": str(phase / "rustup-home"),
        "RUSTUP_NO_UPDATE_CHECK": "1",
        "CARGO_BUILD_JOBS": "1",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": "/dev/null",
        "PYTHONDONTWRITEBYTECODE": "1",
    })
    for name in ("http_proxy", "https_proxy", "all_proxy", "no_proxy", "HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"):
        if name not in os.environ:
            values.pop(name, None)
    return values


def lo_counters() -> tuple[int, int]:
    fields = {}
    for line in Path("/proc/net/dev").read_text(encoding="ascii").splitlines():
        if ":" not in line:
            continue
        name, values = line.split(":", 1)
        if name.strip() == "lo":
            numbers = [int(item) for item in values.split()]
            fields = {"rxPackets": numbers[1], "txPackets": numbers[9]}
            break
    if not fields:
        raise RuntimeError("Linux lo counters are unavailable for local rate measurement")
    return fields["rxPackets"], fields["txPackets"]


def command_record(argv: list[str], cwd: Path, environment: dict[str, str], stdout_path: Path, stderr_path: Path, timeout: float = 30.0) -> dict[str, Any]:
    started = time.monotonic()
    started_at = utc_now()
    try:
        completed = subprocess.run(argv, cwd=cwd, env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=timeout, check=False)
        stdout = completed.stdout
        stderr = completed.stderr
        exit_code: int | None = completed.returncode
        launch_error = None
    except subprocess.TimeoutExpired as error:
        stdout = error.stdout or b""
        stderr = error.stderr or b""
        exit_code = None
        launch_error = f"TimeoutExpired after {timeout}s"
    except OSError as error:
        stdout = b""
        stderr = b""
        exit_code = None
        launch_error = f"{type(error).__name__}: {error}"
    if isinstance(stdout, str):
        stdout = stdout.encode()
    if isinstance(stderr, str):
        stderr = stderr.encode()
    write_bytes(stdout_path, stdout)
    write_bytes(stderr_path, stderr)
    return {
        "argv": argv,
        "cwd": str(cwd),
        "startedAt": started_at,
        "endedAt": utc_now(),
        "durationSeconds": round(time.monotonic() - started, 6),
        "exitCode": exit_code,
        "launchError": launch_error,
        "stdoutPath": str(stdout_path),
        "stderrPath": str(stderr_path),
        "stdout": stdout.decode("utf-8", errors="replace"),
        "stderr": stderr.decode("utf-8", errors="replace"),
    }


def git_snapshot(root: Path) -> dict[str, Any]:
    values: dict[str, Any] = {}
    for label, args in (("head", ["rev-parse", "HEAD"]), ("branch", ["branch", "--show-current"])):
        record = subprocess.run([GIT, "--no-optional-locks", "-C", str(root), *args], cwd=root, env=env(root), stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=False, timeout=10)
        values[label] = record.stdout.decode().strip() if record.returncode == 0 else None
        values[f"{label}Command"] = [GIT, "--no-optional-locks", "-C", str(root), *args]
        values[f"{label}ExitCode"] = record.returncode
        values[f"{label}Stderr"] = record.stderr.decode(errors="replace")
    return values


def parse_last_json(stdout: str) -> dict[str, Any]:
    lines = [line.strip() for line in stdout.splitlines() if line.strip()]
    if not lines:
        raise ValueError("stdout has no JSON line")
    value = json.loads(lines[-1])
    if not isinstance(value, dict):
        raise ValueError("stdout last line is not an object")
    return value


def choose_ports() -> list[int]:
    sockets: list[socket.socket] = []
    try:
        for _ in range(6):
            sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            sock.bind(("127.0.0.1", 0))
            sockets.append(sock)
        values = [sock.getsockname()[1] for sock in sockets]
        return values
    finally:
        for sock in sockets:
            sock.close()


def static_contract(root: Path) -> tuple[dict[str, str], list[str]]:
    prototype = root / PROTOTYPE_REL
    fingerprints: dict[str, str] = {}
    failures: list[str] = []
    expected = {prototype / name for name in PROTOTYPE_FILES}
    actual = {path for path in prototype.rglob("*") if path.is_file()}
    if actual != expected:
        failures.append(f"prototype file set differs: expected {sorted(map(str, expected))}, actual {sorted(map(str, actual))}")
    for relative in PROTOTYPE_FILES:
        path = prototype / relative
        if not path.is_file():
            failures.append(f"missing prototype file: {relative}")
            continue
        fingerprints[relative] = sha256(path)
    rust_sources = [prototype / relative for relative in PROTOTYPE_FILES if relative.endswith(".rs")]
    sources = "\n".join(path.read_text(encoding="utf-8") for path in rust_sources)
    if not all("#![forbid(unsafe_code)]" in path.read_text(encoding="utf-8") for path in rust_sources):
        failures.append("each Rust crate target must declare crate-level forbid(unsafe_code)")
    if "is_unspecified()" not in (prototype / "src/bin/responder.rs").read_text(encoding="utf-8"):
        failures.append("responder must reject unspecified bind addresses")
    executable_text = "\n".join(
        "\n".join(line for line in path.read_text(encoding="utf-8").splitlines() if not line.lstrip().startswith("//"))
        for path in rust_sources
    )
    for token in (".unwrap(", ".expect(", "panic!", "std::fs::rename("):
        if token in executable_text:
            failures.append(f"forbidden executable source token: {token}")
    for token in ("std::process::Command", "command::", "Command::new", "std::fs::rename("):
        if token in executable_text:
            failures.append(f"forbidden system command/operation in executable Rust source: {token}")
    cargo = (prototype / "Cargo.toml").read_text(encoding="utf-8")
    for token in ('unwrap_used = "deny"', 'expect_used = "deny"', 'panic = "deny"'):
        if token not in cargo:
            failures.append(f"missing clippy deny: {token}")
    dependencies = json.loads((prototype / "DEPENDENCIES.json").read_text(encoding="utf-8"))
    expected_crates = {"libc": "0.2.191", "socket2": "0.6.7", "windows-link": "0.2.1", "windows-sys": "0.61.2"}
    records = dependencies.get("cargoGraph", {}).get("registryPackages", [])
    declared = {item.get("name"): item.get("version") for item in records if isinstance(item, dict)}
    if declared != expected_crates:
        failures.append(f"DEPENDENCIES.json crate inventory mismatch: {declared}")
    if dependencies.get("cargoGraph", {}).get("directDependencies") != ["socket2 = 0.6.7"]:
        failures.append("DEPENDENCIES.json direct dependency declaration mismatch")
    return fingerprints, failures


def spawn_responder(root: Path, output: Path, tcp_ports: list[int], udp_ports: list[int], environment: dict[str, str]) -> tuple[subprocess.Popen[bytes], Path]:
    binary = root / "target/phase0/p0-a-cargo-target/release/responder"
    index = len(list(output.glob("responder-live-*.stdout.log")))
    ready_path = output / f"responder-live-{index}.stdout.log"
    stderr_path = output / f"responder-live-{index}.stderr.log"
    safe_output_path(ready_path)
    safe_output_path(stderr_path)
    stdout_fd = os.open(ready_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    stderr_fd = os.open(stderr_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    stdout = os.fdopen(stdout_fd, "wb")
    stderr = os.fdopen(stderr_fd, "wb")
    process = subprocess.Popen([str(binary), "--bind", "127.0.0.1", "--tcp-ports", ",".join(map(str, tcp_ports)), "--udp-ports", ",".join(map(str, udp_ports)), "--timeout-ms", "200"], cwd=root, env=environment, stdin=subprocess.DEVNULL, stdout=stdout, stderr=stderr)
    stdout.close()
    stderr.close()
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if ready_path.exists() and ready_path.stat().st_size > 0:
            return process, ready_path
        if process.poll() is not None:
            break
        time.sleep(0.02)
    if process.poll() is None:
        process.terminate()
        process.wait(timeout=2)
    raise RuntimeError("responder did not publish ready JSON")


def stop_process(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is None:
        process.send_signal(signal.SIGTERM)
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=2)


def udp_burst_regression(root: Path, output: Path, environment: dict[str, str]) -> dict[str, Any]:
    """Send a local burst; verify each responder reply is paced at the configured 16/s bound."""
    ports = choose_ports()
    tcp_port = ports[0]
    live, _ready = spawn_responder(root, output, [tcp_port], [0], environment)
    ready_data = json.loads(_ready.read_text(encoding="utf-8"))
    if not isinstance(ready_data.get("udp"), list) or len(ready_data["udp"]) != 1:
        stop_process(live)
        raise RuntimeError(f"burst regression responder returned unexpected UDP binding: {ready_data}")
    udp_host, udp_port_text = ready_data["udp"][0].rsplit(":", 1)
    if udp_host != "127.0.0.1":
        stop_process(live)
        raise RuntimeError(f"burst regression responder escaped loopback scope: {ready_data}")
    udp_port = int(udp_port_text)
    client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    client.settimeout(0.25)
    payload = b"GY-P0A-v1"
    packets = 64
    try:
        started = time.monotonic()
        for _ in range(packets):
            client.sendto(payload, ("127.0.0.1", udp_port))
        sent_elapsed = time.monotonic() - started
        receive_started = time.monotonic()
        reply_times: list[float] = []
        while time.monotonic() - receive_started < 2.2:
            try:
                data, _peer = client.recvfrom(128)
            except socket.timeout:
                break
            if data == payload:
                reply_times.append(time.monotonic())
        total_elapsed = time.monotonic() - started
        replies = len(reply_times)
        measured_rate = replies / total_elapsed if total_elapsed > 0 else float("inf")
        minimum_gap = min((later - earlier for earlier, later in zip(reply_times, reply_times[1:])), default=None)
        record = {
            "scope": "127.0.0.1 only",
            "sentPackets": packets,
            "sendElapsedSeconds": round(sent_elapsed, 6),
            "senderBurstPps": round(packets / sent_elapsed, 2) if sent_elapsed > 0 else None,
            "echoedPackets": replies,
            "totalElapsedSeconds": round(total_elapsed, 6),
            "responderEchoPps": round(measured_rate, 2),
            "minimumReplyGapMs": round(minimum_gap * 1000, 3) if minimum_gap is not None else None,
            "minimumRequiredGapMs": 62.5,
        }
        write_json(output / "udp-rate-regression.json", record)
        if sent_elapsed > 0.25:
            raise RuntimeError("localhost test sender unexpectedly paced; cannot verify responder against a burst")
        if replies < 2 or minimum_gap is None or minimum_gap < 0.055:
            raise RuntimeError(f"responder replies were not separated by the configured 16/s pacing interval: {record}")
        return record
    finally:
        client.close()
        stop_process(live)


def make_synthetic_complete_survey(path: Path) -> None:
    """Create a marked synthetic fixture solely to exercise the report parser."""
    scenarios = []
    for number in range(1, 7):
        scenario = f"NET-{number:02d}"
        item: dict[str, Any] = {"scenario": scenario, "evidence": [f"synthetic-only:{scenario}"]}
        for field in ("ipv4Unicast", "ipv6Unicast", "udpBroadcastDiscovery", "mdns5353", "tcp35100", "tcp443", "udpEchoNat"):
            item[field] = {"reachable": False, "rttMs": None}
        for field in ("ipv4RttMs", "ipv6RttMs", "broadcastRttMs", "mdnsRttMs", "tcp35100RttMs", "tcp443RttMs", "udpEchoRttMs"):
            item[field] = None
        item["traceroute"] = {"state": "synthetic_not_run", "hops": []}
        item["r3"] = {"classification": "unknown_no_reachable_observed", "facts": "synthetic fixture only", "possibleCauses": "synthetic fixture only", "unknown": "synthetic fixture only"}
        scenarios.append(item)
    report = {"operator": "synthetic parser fixture; not field evidence", "testedAt": "2026-12-18T00:00:00Z", "evidence": ["synthetic-only:not-campus-evidence"], "scenarios": scenarios}
    write_json(path, report)


def validate_survey(path: Path, *, allow_synthetic: bool = False) -> tuple[str, list[str]]:
    try:
        raw = path.read_text(encoding="utf-8")
        try:
            value = json.loads(raw)
        except json.JSONDecodeError:
            value = {"scenarios": [json.loads(line) for line in raw.splitlines() if line.strip()]}
    except (OSError, json.JSONDecodeError) as error:
        return "Blocked", [f"survey report cannot be parsed: {error}"]
    if isinstance(value, dict) and value.get("kind") == "p0a_survey":
        value = {"operator": value.get("operator"), "testedAt": value.get("testedAt"), "evidence": value.get("evidence"), "scenarios": [value]}
    if not isinstance(value, dict):
        return "Blocked", ["survey report root must be an object"]
    scenarios = value.get("scenarios")
    if not isinstance(scenarios, list):
        return "Blocked", ["survey report must contain scenarios array"]
    by_id: dict[str, dict[str, Any]] = {}
    for item in scenarios:
        if isinstance(item, dict) and isinstance(item.get("scenario"), str):
            by_id[item["scenario"]] = item
    missing = [f"NET-{number:02d}" for number in range(1, 7) if f"NET-{number:02d}" not in by_id]
    if missing:
        return "Blocked", [f"survey report missing complete scenario set: {', '.join(missing)}"]
    problems: list[str] = []
    measured_fields = ("ipv4Unicast", "ipv6Unicast", "udpBroadcastDiscovery", "mdns5353", "tcp35100", "tcp443", "udpEchoNat", "ipv4RttMs", "ipv6RttMs", "broadcastRttMs", "mdnsRttMs", "tcp35100RttMs", "tcp443RttMs", "udpEchoRttMs", "traceroute")
    for key in ("operator", "testedAt"):
        if not isinstance(value.get(key), str) or not value[key].strip():
            problems.append(f"survey report missing non-empty {key}")
    if isinstance(value.get("testedAt"), str):
        if not re.match(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:", value["testedAt"]):
            problems.append("testedAt must be an ISO-8601 timestamp with a time component")
        try:
            datetime.fromisoformat(value["testedAt"].replace("Z", "+00:00"))
        except (ValueError, AttributeError):
            problems.append("testedAt is not a valid ISO-8601 timestamp")
    evidence = value.get("evidence")
    if not isinstance(evidence, list) or not evidence or not all(isinstance(item, str) and item.strip() for item in evidence):
        problems.append("survey report needs evidence paths or identifiers")
    for scenario, item in by_id.items():
        if item.get("scenario") != scenario:
            problems.append(f"{scenario} scenario identifier mismatch")
        missing_fields = [field for field in measured_fields if field not in item]
        if missing_fields:
            problems.append(f"{scenario} missing measurement fields: {', '.join(missing_fields)}")
        scenario_evidence = item.get("evidence")
        if not isinstance(scenario_evidence, list) or not scenario_evidence or not all(isinstance(entry, str) and entry.strip() for entry in scenario_evidence):
            problems.append(f"{scenario} needs per-scenario evidence entries")
        if any(item.get(field) is not None and (type(item.get(field)) not in (int, float) or item[field] < 0) for field in measured_fields if field.endswith("RttMs")):
            problems.append(f"{scenario} has invalid RTT value")
        for field in ("ipv4Unicast", "ipv6Unicast", "udpBroadcastDiscovery", "mdns5353", "tcp35100", "tcp443", "udpEchoNat"):
            measurement = item.get(field)
            if not isinstance(measurement, dict) or type(measurement.get("reachable")) is not bool:
                problems.append(f"{scenario}.{field} must report reachable true/false")
        r3 = item.get("r3")
        if not isinstance(r3, dict) or not all(isinstance(r3.get(key), str) and r3[key].strip() for key in ("classification", "facts", "possibleCauses", "unknown")):
            problems.append(f"{scenario} lacks R3 classification/facts/possibleCauses/unknown text")
        text = json.dumps(item, ensure_ascii=False).lower()
        r3_text = json.dumps(r3, ensure_ascii=False).lower() if isinstance(r3, dict) else text
        forbidden = ("证明物理留域", "确定是ap隔离", "超时证明隔离", "timeout proves ap")
        if any(token in text for token in forbidden):
            problems.append(f"{scenario} makes an unsupported topology inference")
        if isinstance(r3, dict) and r3.get("classification") == "unknown_no_reachable_observed" and ("ap隔离" in r3_text or "物理留域" in r3_text):
            problems.append(f"{scenario} labels O5 no-reachability as AP isolation or physical containment")
    if not allow_synthetic:
        full_text = json.dumps(value, ensure_ascii=False).lower()
        if "synthetic-only" in full_text or "synthetic parser fixture" in full_text:
            problems.append("synthetic parser fixture cannot be accepted as real campus survey evidence")
    if problems:
        return "Fail", problems
    return "Pass", []


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", required=True)
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--survey-report")
    args = parser.parse_args()
    output: Path | None = None
    records: list[dict[str, Any]] = []
    try:
        root = root_path(args.root)
        output = output_path(root, args.output_dir)
        if args.survey_report:
            survey_input = Path(args.survey_report).resolve(strict=True)
            if not survey_input.is_file() or survey_input.is_symlink():
                raise ValueError("--survey-report must be a regular non-symlink file")
        else:
            survey_input = None
        before = git_snapshot(root)
        write_json(output / "git-before.json", before)
        fingerprints, static_failures = static_contract(root)
        environment = env(root)
        build = command_record([CARGO, "build", "--release", "--offline", "--locked", "--bins"], root / PROTOTYPE_REL, environment, output / "cargo-build.stdout.log", output / "cargo-build.stderr.log", 120)
        records.append(build)
        if build["exitCode"] != 0 or build["launchError"]:
            raise RuntimeError(f"offline locked build failed: exit={build['exitCode']} error={build['launchError']}")
        prober = root / "target/phase0/p0-a-cargo-target/release/prober"
        responder = root / "target/phase0/p0-a-cargo-target/release/responder"
        if not prober.is_file() or not responder.is_file():
            raise RuntimeError("offline build did not produce both CLI binaries")

        # Local feature self-test. Its lo traffic includes its private echo responders;
        # packet-rate enforcement is measured separately with no responder process.
        loopback = command_record([str(prober), "--loopback-test", "--rate", "32", "--timeout-ms", "100", "--json-out", str(output / "loopback.json"), "--markdown-out", str(output / "loopback.md")], root, environment, output / "loopback.stdout.log", output / "loopback.stderr.log", 15)
        records.append(loopback)
        loopback_json = parse_last_json(loopback["stdout"])
        rate_port = choose_ports()[0]
        lo_before = lo_counters()
        prober_rate = command_record([str(prober), "--target", "127.0.0.1", "--scenario", "NET-06", "--rate", "99", "--timeout-ms", "40", "--tcp-high-port", str(rate_port), "--tcp-443-port", str(rate_port), "--discovery-port", str(rate_port), "--mdns-port", str(rate_port), "--echo-port", str(rate_port), "--loopback-peer"], root, environment, output / "prober-rate.stdout.log", output / "prober-rate.stderr.log", 20)
        records.append(prober_rate)
        lo_after = lo_counters()
        rate_elapsed = prober_rate["durationSeconds"]
        rate_rx_delta = lo_after[0] - lo_before[0]
        rate_tx_delta = lo_after[1] - lo_before[1]
        rate_packet_rate = (rate_rx_delta + rate_tx_delta) / 2 / rate_elapsed if rate_elapsed > 0 else float("inf")
        prober_rate_json = parse_last_json(prober_rate["stdout"])
        prober_loopback_rate_record = {"scope": "local lo interface only, no responder", "elapsedSeconds": rate_elapsed, "rxPacketDelta": rate_rx_delta, "txPacketDelta": rate_tx_delta, "rxTxAdjustedPacketsPerSecond": round(rate_packet_rate, 3), "configuredCapPps": 32, "reportedRateCap": prober_rate_json.get("rateLimitPacketsPerSecond")}
        write_json(output / "prober-loopback-rate.json", prober_loopback_rate_record)
        if prober_rate["exitCode"] != 0 or prober_rate_json.get("rateLimitPacketsPerSecond") != 32 or rate_packet_rate > 32.5:
            raise RuntimeError(f"isolated prober observed over 32 packets/s: {prober_loopback_rate_record}")
        loopback_keys = ("udpBroadcastDiscovery", "mdns5353", "tcp35100", "tcp443", "udpEchoNat")
        loopback_results_ok = all(isinstance(loopback_json.get(key), dict) and loopback_json[key].get("reachable") is True for key in loopback_keys)
        ipv4_ok = loopback_json.get("ipv4Unicast", {}).get("reachable") is True and loopback_json.get("ipv4Unicast", {}).get("tcp", {}).get("reachable") is True
        loopback_json_path = json.loads((output / "loopback.json").read_text(encoding="utf-8")) if (output / "loopback.json").is_file() else {}
        if loopback["exitCode"] != 0 or loopback_json.get("selfTest") is not True or not loopback_results_ok or not ipv4_ok or loopback_json_path != loopback_json or not (output / "loopback.md").is_file():
            raise RuntimeError("loopback self-test did not produce a successful JSON/Markdown pair")

        # Independent responder + prober loopback test using explicit ports.
        ports = choose_ports()
        tcp_ports = ports[:2]
        discovery_port, mdns_port, echo_port, _unused = ports[2:]
        live_responder: subprocess.Popen[bytes] | None = None
        try:
            live_responder, _ready = spawn_responder(root, output, [tcp_ports[0]], [discovery_port, mdns_port, echo_port], environment)
            positive = command_record([str(prober), "--target", "127.0.0.1", "--scenario", "NET-01", "--rate", "99", "--timeout-ms", "1000", "--tcp-high-port", str(tcp_ports[0]), "--tcp-443-port", str(tcp_ports[0]), "--discovery-port", str(discovery_port), "--mdns-port", str(mdns_port), "--echo-port", str(echo_port), "--loopback-peer", "--json-out", str(output / "responder-prober.json"), "--markdown-out", str(output / "responder-prober.md")], root, environment, output / "responder-prober.stdout.log", output / "responder-prober.stderr.log", 15)
            records.append(positive)
            positive_json = parse_last_json(positive["stdout"])
            positive_saved = json.loads((output / "responder-prober.json").read_text(encoding="utf-8"))
            positive_tcp = (positive_json.get("tcp35100", {}).get("reachable") is True and positive_json.get("tcp443", {}).get("reachable") is True)
            ports_match = (
                positive_json.get("tcp35100", {}).get("port") == tcp_ports[0]
                and positive_json.get("tcp443", {}).get("port") == tcp_ports[0]
                and positive_json.get("udpBroadcastDiscovery", {}).get("port") == discovery_port
                and positive_json.get("mdns5353", {}).get("port") == mdns_port
                and positive_json.get("udpEchoNat", {}).get("port") == echo_port
            )
            if positive["exitCode"] != 0 or positive_json != positive_saved or positive_json.get("rateLimitPacketsPerSecond") != 32 or not positive_tcp or not ports_match or any(positive_json.get(key, {}).get("reachable") is not True for key in ("udpBroadcastDiscovery", "mdns5353", "udpEchoNat")):
                raise RuntimeError("responder/prober positive loopback did not verify all fixed probes, explicit ports, and rate clamp")
            if positive.get("durationSeconds", 0) < 0.35:
                raise RuntimeError("positive probe failed packet-time budget")
            md_text = (output / "responder-prober.md").read_text(encoding="utf-8") if (output / "responder-prober.md").is_file() else ""
            if not md_text.startswith("| **NET-01** |") or md_text.count("|") != 13:
                raise RuntimeError("responder/prober Markdown row export is missing or malformed")
        finally:
            if live_responder is not None:
                stop_process(live_responder)
        burst = udp_burst_regression(root, output, environment)

        rejected_rate = command_record([str(prober), "--loopback-test", "--rate", "0", "--timeout-ms", "50"], root, environment, output / "rate-rejected.stdout.log", output / "rate-rejected.stderr.log", 10)
        records.append(rejected_rate)
        if rejected_rate["exitCode"] != 2 or "rate" not in rejected_rate["stderr"].lower():
            raise RuntimeError("rate zero was not rejected")

        # A dynamically selected loopback-only port with no listener verifies bounded timeout and O5 wording.
        negative_port = choose_ports()[0]
        negative = command_record([str(prober), "--target", "127.0.0.1", "--ipv4-target", "127.0.0.1", "--scenario", "NET-06", "--rate", "64", "--timeout-ms", "40", "--tcp-high-port", str(negative_port), "--tcp-443-port", str(negative_port), "--discovery-port", str(negative_port), "--mdns-port", str(negative_port), "--echo-port", str(negative_port), "--loopback-peer"], root, environment, output / "negative.stdout.log", output / "negative.stderr.log", 10)
        records.append(negative)
        negative_json = parse_last_json(negative["stdout"])
        if negative["exitCode"] != 0:
            raise RuntimeError("negative loopback no-responder probe failed to converge")
        if negative.get("durationSeconds", 0) < 0.30:
            raise RuntimeError("negative probe returned too quickly to demonstrate packet pacing")
        negative_data = json.dumps(negative_json, ensure_ascii=False)
        if negative_json.get("rateLimitPacketsPerSecond") != 32:
            raise RuntimeError("rate request above cap was not clamped in report")
        tcp_false = negative_json.get("ipv4Unicast", {}).get("tcp", {}).get("reachable") is False and all(negative_json.get(key, {}).get("reachable") is False for key in ("tcp35100", "tcp443"))
        udp_false = all(negative_json.get(key, {}).get("reachable") is False for key in ("udpBroadcastDiscovery", "mdns5353", "udpEchoNat"))
        if not tcp_false or not udp_false or negative_json.get("r3", {}).get("classification") != "unknown_no_reachable_observed":
            raise RuntimeError("no-reachable negative probe failed to report O5 unknown/no reachable")
        if not negative_json.get("r3", {}).get("facts") or not negative_json.get("r3", {}).get("possibleCauses") or not negative_json.get("r3", {}).get("unknown"):
            raise RuntimeError("negative report lacks separated R3 facts/possible causes/unknown")
        saved_negative = json.loads((output / "negative.stdout.log").read_text(encoding="utf-8").splitlines()[-1])
        negative_report = json.loads((output / "negative.json").read_text(encoding="utf-8")) if (output / "negative.json").is_file() else negative_json
        if negative_json != saved_negative or negative_json != negative_report:
            raise RuntimeError("negative stdout JSON and persisted report differ")
        if "已证AP隔离" in negative_data or "已证物理留域" in negative_data or "timeout proves ap" in negative_data.lower():
            raise RuntimeError("negative report inferred AP isolation or physical containment")

        survey_state = "Blocked"
        survey_problems = ["no --survey-report supplied; real authorized NET-01..NET-06 campus evidence is absent"]
        if args.survey_report:
            survey_state, survey_problems = validate_survey(survey_input, allow_synthetic=False)
        synthetic_report = output / "synthetic-complete-survey.json"
        make_synthetic_complete_survey(synthetic_report)
        synthetic_state, synthetic_problems = validate_survey(synthetic_report, allow_synthetic=True)
        if synthetic_state != "Pass":
            raise RuntimeError(f"complete synthetic report parser regression: {synthetic_state}: {synthetic_problems}")
        static_state = "Pass" if not static_failures else "Fail"
        local_state = "Pass"
        if static_state != "Pass":
            local_state = "Fail"
        state = survey_state if local_state == "Pass" else "Fail"
        if state == "Pass" and args.survey_report is None:
            state = "Blocked"
        after = git_snapshot(root)
        write_json(output / "git-after.json", after)
        invariance = {
            "headBefore": before.get("head"),
            "headAfter": after.get("head"),
            "branchBefore": before.get("branch"),
            "branchAfter": after.get("branch"),
            "headUnchanged": before.get("head") is not None and before.get("head") == after.get("head"),
            "branchUnchanged": before.get("branch") is not None and before.get("branch") == after.get("branch"),
        }
        if not invariance["headUnchanged"] or not invariance["branchUnchanged"]:
            state = "Fail"
        stdout_last = {}
        for record in records:
            stdout = record.get("stdout", "")
            lines = [line.strip() for line in stdout.splitlines() if line.strip()]
            stdout_last[" ".join(record["argv"][:2])] = lines[-1] if lines else None
        responder_logs = sorted(output.glob("responder-live-*.log"))
        evidence_paths = [
            str(path)
            for path in (
                output / "git-before.json",
                output / "cargo-build.stdout.log",
                output / "cargo-build.stderr.log",
                output / "loopback.json",
                output / "loopback.md",
                output / "loopback.stdout.log",
                output / "loopback.stderr.log",
                output / "prober-rate.stdout.log",
                output / "prober-rate.stderr.log",
                output / "prober-loopback-rate.json",
                *responder_logs,
                output / "responder-prober.json",
                output / "responder-prober.md",
                output / "responder-prober.stdout.log",
                output / "responder-prober.stderr.log",
                output / "udp-rate-regression.json",
                output / "rate-rejected.stdout.log",
                output / "rate-rejected.stderr.log",
                output / "negative.stdout.log",
                output / "negative.stderr.log",
                synthetic_report,
                output / "git-after.json",
            )
            if path.exists()
        ]
        result = {
            "item": ITEM,
            "state": state,
            "platform": f"{sys.platform}/{os.uname().machine}",
            "startedAt": before.get("startedAt", utc_now()),
            "endedAt": utc_now(),
            "gitInvariance": invariance,
            "commands": [{key: value for key, value in record.items() if key not in ("stdout", "stderr")} for record in records],
            "stdoutJsonLastLine": stdout_last,
            "sourceFingerprints": fingerprints,
            "staticContractFailures": static_failures,
            "survey": {"state": survey_state, "problems": survey_problems, "path": str(survey_input) if survey_input else None},
            "syntheticParserRegression": {"state": synthetic_state, "problems": synthetic_problems, "path": str(synthetic_report), "isCampusEvidence": False},
            "evidencePaths": evidence_paths,
            "stdoutJsonLastLines": {name: (path.read_text(encoding="utf-8", errors="replace").splitlines()[-1] if path.is_file() and path.read_text(encoding="utf-8", errors="replace").splitlines() else None) for name, path in (("loopback", output / "loopback.stdout.log"), ("responderProber", output / "responder-prober.stdout.log"), ("negative", output / "negative.stdout.log"))},
            "responderUdpBurstRegression": burst,
            "proberLoopbackRateRegression": prober_loopback_rate_record,
            "blockers": survey_problems if state == "Blocked" else [],
            "failures": static_failures if state == "Fail" else [],
        }
        write_json(output / "result.json", result)
        return {"Pass": 0, "Blocked": 10, "Fail": 20}.get(state, 20)
    except Exception as error:
        if output is None:
            raise
        after = git_snapshot(root_path(args.root))
        write_json(output / "git-after.json", after)
        result = {"item": ITEM, "state": "Fail", "error": f"{type(error).__name__}: {error}", "commands": [{key: value for key, value in record.items() if key not in ("stdout", "stderr")} for record in records], "evidencePaths": [str(path) for path in (output / "git-before.json", output / "git-after.json") if path.exists()]}
        write_json(output / "result.json", result)
        return 20


if __name__ == "__main__":
    sys.exit(main())
