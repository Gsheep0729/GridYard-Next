#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Validate Phase 0 field reports directly via workspace checker validators."""

from __future__ import annotations

import argparse
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
from typing import Any

sys.dont_write_bytecode = True

CHECKS = {
    "p0a": "P0-A.py",
    "b1": "P0-B1.py",
    "b2": "P0-B2.py",
    "b3": "P0-B3.py",
    "b4": "P0-B4.py",
}


def find_repo_root() -> Path:
    return Path(__file__).resolve().parents[3]


def load_check_module(repo_root: Path, key: str) -> Any:
    filename = CHECKS[key]
    path = repo_root / "docs" / "phase0" / "workspace" / "checks" / filename
    if not path.is_file():
        raise FileNotFoundError(f"missing checker script: {path}")
    module_name = f"_gridyard_fieldkit_{key}"
    if module_name in sys.modules:
        return sys.modules[module_name]
    spec = importlib.util.spec_from_file_location(module_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load checker module spec: {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    spec.loader.exec_module(module)
    return module


def load_all_modules(repo_root: Path) -> dict[str, Any]:
    return {key: load_check_module(repo_root, key) for key in CHECKS}


def classify_report(path: Path) -> str | None:
    name = path.name.lower()
    if "b1" in name and "linux" in name:
        return "b1"
    if "b2" in name and "windows" in name:
        return "b2"
    if "b3" in name and "macos" in name:
        return "b3"
    if ("b4" in name and "phone" in name) or name == "manual-verification.json":
        return "b4"
    if "p0-a" in name or "p0a" in name or "survey" in name:
        return "p0a"
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return None
    if not isinstance(data, dict):
        return None
    if "scenarios" in data:
        return "p0a"
    if "subitems" in data:
        return "b4"
    cases = data.get("cases")
    if isinstance(cases, dict):
        if "L-IME-01-X11-fcitx5" in cases:
            return "b1"
        if "W-WEB-01" in cases:
            return "b2"
        if "M-IME-01" in cases:
            return "b3"
    return None


def followup_command(repo_root: Path, kind: str, report_path: Path) -> str:
    resolved = report_path.resolve()
    if kind == "b1":
        return f"python3 -I docs/phase0/workspace/checks/P0-B1.py --root {repo_root} --output-dir target/phase0/b1-manual-run --manual-report {resolved}"
    if kind == "b2":
        return f"python3 -I docs/phase0/workspace/checks/P0-B2.py --root {repo_root} --output-dir target/phase0/b2-manual-run --manual-report {resolved}"
    if kind == "b3":
        return f"python3 -I docs/phase0/workspace/checks/P0-B3.py --root {repo_root} --output-dir target/phase0/b3-manual-run --manual-report {resolved}"
    if kind == "b4":
        return f"python3 -I docs/phase0/workspace/checks/P0-B4.py --root {repo_root} --output-dir target/phase0/b4-manual-run --manual-report {resolved}"
    return f"python3 -I docs/phase0/workspace/checks/P0-A.py --root {repo_root} --output-dir target/phase0/p0a-survey-run --survey-report {resolved}"


def validate_one(repo_root: Path, modules: dict[str, Any], kind: str, path: Path) -> dict[str, Any]:
    mod = modules[kind]
    if kind == "b1":
        parsed, meta, cold, rss, error = mod.load_manual_checks("Pass", path)
        valid = error is None and isinstance(meta, dict) and meta.get("valid") is True
        summary = {item["id"]: item["status"] for item in parsed} if valid else {}
        return {
            "kind": kind,
            "path": str(path),
            "valid": valid,
            "error": error,
            "statuses": summary,
            "coldStartMs": cold,
            "idleRssMiB": rss,
            "followupCommand": followup_command(repo_root, kind, path),
        }
    if kind == "b2":
        parsed, meta, cold, rss, error = mod.load_manual_report(path)
        valid = error is None and isinstance(meta, dict) and meta.get("valid") is True
        summary = {item["id"]: item["status"] for item in parsed} if valid else {}
        return {
            "kind": kind,
            "path": str(path),
            "valid": valid,
            "error": error,
            "statuses": summary,
            "coldStartMs": cold,
            "idleRssMiB": rss,
            "followupCommand": followup_command(repo_root, kind, path),
        }
    if kind == "b3":
        parsed, meta, cold, rss, error = mod.load_manual_report(path)
        valid = error is None and isinstance(meta, dict) and meta.get("valid") is True
        summary = {item["id"]: item["status"] for item in parsed} if valid else {}
        return {
            "kind": kind,
            "path": str(path),
            "valid": valid,
            "error": error,
            "statuses": summary,
            "coldStartMs": cold,
            "idleRssMiB": rss,
            "followupCommand": followup_command(repo_root, kind, path),
        }
    if kind == "b4":
        statuses, meta, error = mod.manual_report(repo_root, path)
        valid = error is None and meta.get("present") is True and meta.get("valid") is True
        return {
            "kind": kind,
            "path": str(path),
            "valid": valid,
            "error": error,
            "statuses": statuses if valid else {},
            "followupCommand": followup_command(repo_root, kind, path),
        }
    if kind == "p0a":
        state, problems = mod.validate_survey(path, allow_synthetic=False)
        valid = state == "Pass" and not problems
        return {
            "kind": kind,
            "path": str(path),
            "valid": valid,
            "state": state,
            "error": "; ".join(problems) if problems else None,
            "problems": problems,
            "followupCommand": followup_command(repo_root, kind, path),
        }
    raise ValueError(f"unsupported report kind: {kind}")


def write_json(path: Path, payload: Any) -> None:
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def build_valid_samples(directory: Path, modules: dict[str, Any]) -> dict[str, Path]:
    paths: dict[str, Path] = {}
    b1_path = directory / "b1-linux-manual.json"
    write_json(b1_path, {
        "operator": "self-test",
        "testedAt": "2026-12-19T00:00:00Z",
        "coldStartMs": 420.5,
        "idleRssMiB": 96.25,
        "cases": {cid: {"status": "Pass", "evidence": f"verified {cid}"} for cid in modules["b1"].MANUAL_CASE_IDS},
    })
    paths["b1"] = b1_path

    b2_path = directory / "b2-windows-manual.json"
    write_json(b2_path, {
        "operator": "self-test",
        "testedAt": "2026-12-19T00:00:00Z",
        "osVersion": "Windows 11 24H2 Build 26100",
        "coldStartMs": 380.0,
        "idleRssMiB": 88.5,
        "nsisVerified": True,
        "portableZipVerified": True,
        "cases": {cid: {"status": "Pass", "evidence": f"verified {cid}"} for cid in modules["b2"].CASE_IDS},
    })
    paths["b2"] = b2_path

    b3_path = directory / "b3-macos-manual.json"
    write_json(b3_path, {
        "operator": "self-test",
        "testedAt": "2026-12-19T00:00:00Z",
        "testedArchitectures": ["arm64", "x86_64"],
        "lipoInfo": "Architectures in the fat file: GridYard are: x86_64 arm64",
        "gatekeeperDocumented": True,
        "coldStartMs": 310.0,
        "idleRssMiB": 79.0,
        "cases": {cid: {"status": "Pass", "evidence": f"verified {cid}"} for cid in modules["b3"].CASE_IDS},
    })
    paths["b3"] = b3_path

    b4_path = directory / "b4-phone-manual.json"
    write_json(b4_path, {
        "operator": "self-test",
        "testedAt": "2026-12-19T00:00:00Z",
        "subitems": {
            "androidChrome": {"status": "Pass", "evidence": ["verified DER SHA-256 and PIN"]},
            "iosSafari": {"status": "Pass", "evidence": "verified DER SHA-256 and PIN"},
        },
    })
    paths["b4"] = b4_path

    p0a_path = directory / "p0-a-survey.json"
    scenarios = []
    for num in range(1, 7):
        sid = f"NET-{num:02d}"
        item: dict[str, Any] = {
            "scenario": sid,
            "evidence": [f"field-log/{sid}.log"],
            "traceroute": {"state": "not_run", "hops": []},
            "r3": {
                "classification": "not_applicable_observed_response",
                "facts": "TCP 443 echoed GY-P0A-v1 within 4 ms.",
                "possibleCauses": "Endpoint reachable on authorized segment.",
                "unknown": "Hidden hops and unmeasured ports remain unknown.",
            },
        }
        for key in ("ipv4Unicast", "ipv6Unicast", "udpBroadcastDiscovery", "mdns5353", "tcp35100", "tcp443", "udpEchoNat"):
            item[key] = {"reachable": key in ("ipv4Unicast", "tcp443"), "rttMs": 4.0 if key in ("ipv4Unicast", "tcp443") else None}
        for key in ("ipv4RttMs", "ipv6RttMs", "broadcastRttMs", "mdnsRttMs", "tcp35100RttMs", "tcp443RttMs", "udpEchoRttMs"):
            item[key] = 4.0 if key in ("ipv4RttMs", "tcp443RttMs") else None
        scenarios.append(item)
    write_json(p0a_path, {
        "operator": "self-test",
        "testedAt": "2026-12-19T00:00:00Z",
        "evidence": ["field-log/summary.txt"],
        "scenarios": scenarios,
    })
    paths["p0a"] = p0a_path
    return paths


def run_self_test(repo_root: Path) -> int:
    modules = load_all_modules(repo_root)
    results: dict[str, Any] = {"positive": {}, "negative": {}}
    failures: list[str] = []

    with tempfile.TemporaryDirectory(prefix="fieldkit-verify-") as tmp:
        tmp_dir = Path(tmp)
        valid_samples = build_valid_samples(tmp_dir, modules)
        for kind, path in valid_samples.items():
            outcome = validate_one(repo_root, modules, kind, path)
            results["positive"][kind] = {"valid": outcome["valid"], "error": outcome["error"]}
            if not outcome["valid"]:
                failures.append(f"positive {kind} unexpectedly rejected: {outcome['error']}")

        def expect_reject(label: str, kind: str, mutator: Any) -> None:
            payload = json.loads(valid_samples[kind].read_text(encoding="utf-8"))
            mutator(payload)
            bad_path = tmp_dir / f"bad-{label}.json"
            write_json(bad_path, payload)
            outcome = validate_one(repo_root, modules, kind, bad_path)
            results["negative"][label] = {"rejected": not outcome["valid"], "error": outcome["error"]}
            if outcome["valid"]:
                failures.append(f"negative {label} ({kind}) unexpectedly accepted")

        expect_reject("b1_missing_metrics", "b1", lambda d: d.update({"coldStartMs": None, "idleRssMiB": None}))
        expect_reject("b1_bad_enum", "b1", lambda d: d["cases"]["L-IME-01-X11-fcitx5"].update({"status": "Maybe"}))
        expect_reject("b2_unverified_nsis", "b2", lambda d: d.update({"nsisVerified": False}))
        expect_reject("b2_missing_case", "b2", lambda d: d["cases"].pop("W-FW-01"))
        expect_reject("b3_bad_lipo", "b3", lambda d: d.update({"lipoInfo": "Non-fat file: arm64"}))
        expect_reject("b3_missing_arch", "b3", lambda d: d.update({"testedArchitectures": ["arm64"]}))
        expect_reject("b4_bad_enum", "b4", lambda d: d["subitems"]["iosSafari"].update({"status": "MAYBE"}))
        expect_reject("b4_empty_evidence", "b4", lambda d: d["subitems"]["androidChrome"].update({"evidence": ""}))
        expect_reject("p0a_missing_net06", "p0a", lambda d: d.update({"scenarios": d["scenarios"][:5]}))
        expect_reject("p0a_forbidden_r3", "p0a", lambda d: d["scenarios"][0]["r3"].update({"facts": "确定是AP隔离"}))
        expect_reject("p0a_synthetic_marker", "p0a", lambda d: d["evidence"].append("synthetic-only:leak"))
        expect_reject("p0a_negative_rtt", "p0a", lambda d: d["scenarios"][0].update({"tcp443RttMs": -1}))

    summary = {
        "selfTest": "Pass" if not failures else "Fail",
        "positiveCount": len(results["positive"]),
        "negativeCount": len(results["negative"]),
        "results": results,
        "failures": failures,
    }
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0 if not failures else 1


def scan_reports_dir(repo_root: Path, reports_dir: Path) -> int:
    if not reports_dir.is_dir():
        print(json.dumps({"error": f"reports directory does not exist: {reports_dir}"}, ensure_ascii=False))
        return 2
    modules = load_all_modules(repo_root)
    files = sorted(p for p in reports_dir.iterdir() if p.is_file() and p.suffix.lower() == ".json")
    checked: list[dict[str, Any]] = []
    skipped: list[str] = []
    for path in files:
        kind = classify_report(path)
        if kind is None:
            skipped.append(str(path))
            continue
        checked.append(validate_one(repo_root, modules, kind, path))
    all_valid = bool(checked) and all(item["valid"] for item in checked)
    output = {
        "reportsDir": str(reports_dir.resolve()),
        "allValid": all_valid,
        "checkedCount": len(checked),
        "checked": checked,
        "skipped": skipped,
        "nextCommands": [item["followupCommand"] for item in checked if item["valid"]],
    }
    print(json.dumps(output, ensure_ascii=False, indent=2))
    return 0 if all_valid else 2


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--self-test", action="store_true", help="Run positive and negative checks against real validators")
    mode.add_argument("--reports-dir", type=Path, help="Validate filled field report JSON files in a directory")
    parser.add_argument("--root", type=Path, default=None, help="Repository root path (auto-detected by default)")
    args = parser.parse_args()
    repo_root = args.root.resolve() if args.root else find_repo_root()
    if args.self_test:
        return run_self_test(repo_root)
    return scan_reports_dir(repo_root, args.reports_dir)


if __name__ == "__main__":
    raise SystemExit(main())
