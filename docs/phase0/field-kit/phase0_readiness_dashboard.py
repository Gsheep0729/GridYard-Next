#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Aggregate Phase 0 gate receipts and evaluate Batch 2 readiness decision.

Pure Python 3 standard library (safe under `python3 -I`). Reads the latest
formal `gate.json` / `result.json` per gate under `docs/phase0/results/` and
applies the decision rules from `docs/phase0/phase0-verification-and-survey.md` §4.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import re
import sys
import tempfile
from typing import Any

ALL_GATES: tuple[str, ...] = (
    "P0-SETUP",
    "P0-A",
    "P0-B1",
    "P0-B2",
    "P0-B3",
    "P0-B-ALT",
    "P0-B4",
    "P0-B5",
    "P0-M1",
    "P0-M2",
    "P0-M3a",
    "P0-M3b",
)
CORE_REQUIRED: tuple[str, ...] = ("P0-SETUP", "P0-A", "P0-B4", "P0-B5", "P0-M1", "P0-M2", "P0-M3a", "P0-M3b")
TAURI_HOST_GATES: tuple[str, ...] = ("P0-B1", "P0-B2", "P0-B3")
VALID_STATES = frozenset({"Pass", "Pivot", "Fail", "Blocked", "NotRun"})

FORMAL_DIR_RE = re.compile(
    r"^(?P<ts>\d{8}T\d{6}(?:\d+)?Z)-(?P<item>P0-(?:SETUP|A|B-ALT|B[1-5]|M1|M2|M3a|M3b))-(?P<kind>full|independent|attempt-\d+|direct-\d+)(?:-[0-9a-f]+)?$"
)

NEXT_COMMANDS: dict[str, str] = {
    "P0-SETUP": "/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only",
    "P0-A": "python3 -I docs/phase0/workspace/checks/P0-A.py --root \"$PWD\" --output-dir target/phase0/p0a-survey-run --survey-report target/phase0/field-reports/p0-a-survey.json",
    "P0-B1": "python3 -I docs/phase0/workspace/checks/P0-B1.py --root \"$PWD\" --output-dir target/phase0/b1-manual-run --manual-report target/phase0/field-reports/b1-linux-manual.json",
    "P0-B2": "python3 -I docs/phase0/workspace/checks/P0-B2.py --root \"$PWD\" --output-dir target/phase0/b2-manual-run --manual-report target/phase0/field-reports/b2-windows-manual.json",
    "P0-B3": "python3 -I docs/phase0/workspace/checks/P0-B3.py --root \"$PWD\" --output-dir target/phase0/b3-manual-run --manual-report target/phase0/field-reports/b3-macos-manual.json",
    "P0-B-ALT": "仅在 P0-B1/B2/B3 触发 Pivot 时启用：按 §2.5 执行 Electron 等效全套复验（E-LIN/E-WIN/E-MAC/E-BRG/E-RES/E-LIC）",
    "P0-B4": "python3 -I docs/phase0/field-kit/phone_b4_launcher.py --bind-ip <LAN-IPv4> --port 0",
    "P0-B5": "/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root \"$PWD\" --item P0-B5 --attempt 3",
    "P0-M1": "/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root \"$PWD\" --item P0-M1 --attempt 1",
    "P0-M2": "python3 -I docs/phase0/workspace/checks/P0-M2.py --root \"$PWD\" --output-dir target/phase0/m2-three-platform --platform-reports target/phase0/m2-platform-reports",
    "P0-M3a": "/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root \"$PWD\" --item P0-M3a --attempt 3",
    "P0-M3b": "/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root \"$PWD\" --item P0-M3b --attempt 3",
}


def normalize_stamp(raw: str) -> str:
    # Normalize "20261218T142102Z" and "20261218T142157980022Z" for chronological sort.
    stem = raw.rstrip("Z")
    if len(stem) == 15:
        return stem + "000000"
    return stem[:21].ljust(21, "0")


def extract_remaining_subitems(item: str, data: dict[str, Any]) -> list[str]:
    metrics = data.get("metrics") if isinstance(data.get("metrics"), dict) else {}
    pending: list[str] = []
    if item == "P0-B1":
        for entry in metrics.get("manualOrRealMachine", []) or []:
            if isinstance(entry, dict) and entry.get("status") != "Pass":
                pending.append(f"{entry.get('id')}={entry.get('status')}")
    elif item in {"P0-B2", "P0-B3"}:
        for entry in metrics.get("manualCases", []) or []:
            if isinstance(entry, dict) and entry.get("status") != "Pass":
                pending.append(f"{entry.get('id')}={entry.get('status')}")
    elif item == "P0-B4":
        top_subitems = metrics.get("subitems") if isinstance(metrics.get("subitems"), dict) else {}
        if top_subitems:
            for key, val in top_subitems.items():
                if val != "Pass":
                    pending.append(f"{key}={val}")
        else:
            manual = metrics.get("manual", {}) if isinstance(metrics.get("manual"), dict) else {}
            subitems = manual.get("subitems") if isinstance(manual.get("subitems"), dict) else {}
            if subitems:
                for key, val in subitems.items():
                    if val != "Pass":
                        pending.append(f"{key}={val}")
            else:
                browsers = metrics.get("browsers", {}) if isinstance(metrics.get("browsers"), dict) else {}
                for key in ("androidChrome", "iosSafari"):
                    entry = browsers.get(key)
                    if isinstance(entry, dict) and entry.get("status") != "Pass":
                        pending.append(f"{key}={entry.get('status')}")
    elif item == "P0-A":
        pending.append("campus NET-01..06 real-network survey")
    elif item == "P0-M2":
        pending.append("real-device windows.json and macos.json")
    if not pending and data.get("state") != "Pass":
        not_cov = data.get("notCovered", [])
        if isinstance(not_cov, list):
            pending = [str(x) for x in not_cov[:3]]
    return pending


def scan_results(results_dir: Path) -> dict[str, dict[str, Any]]:
    latest: dict[str, tuple[str, dict[str, Any]]] = {}
    if not results_dir.is_dir():
        return {}
    for entry in sorted(results_dir.iterdir()):
        if not entry.is_dir():
            continue
        match = FORMAL_DIR_RE.match(entry.name)
        if not match:
            continue
        ts_norm = normalize_stamp(match.group("ts"))
        item_from_dir = match.group("item")
        # Prefer gate.json over result.json inside the same formal directory.
        receipt_path = entry / "gate.json"
        if not receipt_path.is_file():
            receipt_path = entry / "result.json"
        if not receipt_path.is_file():
            continue
        try:
            data = json.loads(receipt_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError):
            continue
        if not isinstance(data, dict):
            continue
        item = data.get("item")
        state = data.get("state")
        if item != item_from_dir or item not in ALL_GATES or state not in VALID_STATES:
            continue
        # Never let a safety-only P0-SETUP receipt or a skipped serial-slot-busy wrapper supersede real execution receipts.
        metrics = data.get("metrics") if isinstance(data.get("metrics"), dict) else {}
        if item == "P0-SETUP" and metrics.get("mode") == "safety-only":
            continue
        if state == "Blocked" and metrics.get("reason") == "serial-slot-busy":
            continue
        prev = latest.get(item)
        if prev is None or ts_norm >= prev[0]:
            latest[item] = (ts_norm, {
                "item": item,
                "state": state,
                "timestamp": match.group("ts"),
                "receiptPath": str(receipt_path),
                "platform": data.get("platform"),
                "remainingSubitems": extract_remaining_subitems(item, data),
            })
    return {k: v[1] for k, v in latest.items()}


def scan_reports_dir(reports_dir: Path | None) -> dict[str, list[str]]:
    if reports_dir is None or not reports_dir.is_dir():
        return {}
    mapping: dict[str, list[str]] = {}
    hints = {
        "P0-A": ("p0-a", "p0a", "survey"),
        "P0-B1": ("b1", "linux"),
        "P0-B2": ("b2", "windows"),
        "P0-B3": ("b3", "macos"),
        "P0-B4": ("b4", "phone"),
        "P0-M2": ("windows.json", "macos.json"),
    }
    for path in sorted(reports_dir.rglob("*.json")):
        name = path.name.lower()
        for gate, tokens in hints.items():
            if gate == "P0-M2" and name in tokens:
                mapping.setdefault(gate, []).append(str(path))
            elif gate != "P0-M2" and all(t in name for t in tokens[:2] if len(tokens) >= 2):
                mapping.setdefault(gate, []).append(str(path))
            elif gate == "P0-A" and any(t in name for t in tokens):
                mapping.setdefault(gate, []).append(str(path))
    return {k: sorted(set(v)) for k, v in mapping.items()}


def evaluate_readiness(gate_states: dict[str, str]) -> dict[str, Any]:
    states = {gate: gate_states.get(gate, "NotRun") for gate in ALL_GATES}
    pivot_hosts = [g for g in TAURI_HOST_GATES if states[g] == "Pivot"]
    core_incomplete = [g for g in CORE_REQUIRED if states[g] != "Pass"]
    host_incomplete = [g for g in TAURI_HOST_GATES if states[g] != "Pass"]
    alt_state = states["P0-B-ALT"]

    if pivot_hosts:
        if alt_state == "Pass" and not core_incomplete:
            decision = "READY_FOR_BATCH2"
            reason = f"Host Pivot triggered ({', '.join(pivot_hosts)}), P0-B-ALT=Pass and all core gates Pass."
        else:
            decision = "PIVOT_REQUIRED"
            reason = f"Host Pivot triggered ({', '.join(pivot_hosts)}); must complete P0-B-ALT (current={alt_state}) and core gates ({core_incomplete or 'all Pass'})."
    elif not core_incomplete and not host_incomplete:
        decision = "READY_FOR_BATCH2"
        reason = "All 11 Tauri Plan A gates Pass; Batch 2 spec freeze and Phase 1 sign-off unblocked."
    else:
        decision = "BLOCKED"
        blocking = sorted(set(core_incomplete + host_incomplete))
        reason = f"Blocked by {len(blocking)} incomplete gate(s): {', '.join(blocking)}."

    return {
        "decision": decision,
        "reason": reason,
        "pivotHosts": pivot_hosts,
        "blockingGates": (
            sorted(set(core_incomplete + ([] if alt_state == "Pass" else ["P0-B-ALT"])))
            if pivot_hosts
            else sorted(set(core_incomplete + host_incomplete))
        ),
        "states": states,
    }


def build_dashboard(repo_root: Path, results_dir: Path, reports_dir: Path | None = None) -> dict[str, Any]:
    found = scan_results(results_dir)
    reports = scan_reports_dir(reports_dir)
    gate_states = {g: (found[g]["state"] if g in found else "NotRun") for g in ALL_GATES}
    verdict = evaluate_readiness(gate_states)
    rows: list[dict[str, Any]] = []
    for gate in ALL_GATES:
        info = found.get(gate, {})
        state = gate_states[gate]
        rows.append({
            "gate": gate,
            "state": state,
            "timestamp": info.get("timestamp"),
            "receiptPath": info.get("receiptPath"),
            "remainingSubitems": [] if state == "Pass" else (info.get("remainingSubitems") or ([] if gate == "P0-B-ALT" and not verdict["pivotHosts"] else ["receipt missing"])),
            "stagedReports": reports.get(gate, []),
            "nextCommand": None if state == "Pass" else NEXT_COMMANDS[gate],
        })
    return {
        "repoRoot": str(repo_root),
        "resultsDir": str(results_dir),
        "reportsDir": str(reports_dir) if reports_dir else None,
        "decision": verdict["decision"],
        "reason": verdict["reason"],
        "pivotHosts": verdict["pivotHosts"],
        "blockingGates": verdict["blockingGates"],
        "passCount": sum(1 for r in rows if r["state"] == "Pass"),
        "totalGates": len(ALL_GATES),
        "gates": rows,
    }


def format_markdown(dashboard: dict[str, Any]) -> str:
    lines = [
        f"# Phase 0 Readiness Dashboard — `{dashboard['decision']}`",
        "",
        f"- **Verdict**: `{dashboard['decision']}` — {dashboard['reason']}",
        f"- **Pass count**: `{dashboard['passCount']}/{dashboard['totalGates']}` (11 active gates when no Pivot)",
        "",
        "| Gate | State | Receipt | Remaining |",
        "| :--- | :--- | :--- | :--- |",
    ]
    for row in dashboard["gates"]:
        receipt = Path(row["receiptPath"]).parent.name if row["receiptPath"] else "-"
        rem = "; ".join(row["remainingSubitems"][:3]) if row["remainingSubitems"] else "-"
        lines.append(f"| `{row['gate']}` | `{row['state']}` | `{receipt}` | {rem} |")
    pending = [r for r in dashboard["gates"] if r["state"] != "Pass" and not (r["gate"] == "P0-B-ALT" and not dashboard["pivotHosts"])]
    if pending:
        lines.extend(["", "## Next operator commands", ""])
        for row in pending:
            lines.append(f"- **`{row['gate']}`** (`{row['state']}`): `{row['nextCommand']}`")
    return "\n".join(lines) + "\n"


def run_self_test(repo_root: Path) -> int:
    # Scenario 1: Real repository must be BLOCKED with exact 6 remaining gates.
    real_dash = build_dashboard(repo_root, repo_root / "docs/phase0/results")
    expected_blocking = ["P0-A", "P0-B1", "P0-B2", "P0-B3", "P0-B4", "P0-M2"]
    if real_dash["decision"] != "BLOCKED" or real_dash["blockingGates"] != expected_blocking:
        print(f"FAIL real scenario: decision={real_dash['decision']} blocking={real_dash['blockingGates']} expected={expected_blocking}", file=sys.stderr)
        return 20

    # Scenario 2: Synthetic all-green (11 Plan A gates Pass, P0-B-ALT NotRun) -> READY_FOR_BATCH2.
    with tempfile.TemporaryDirectory() as tmpdir:
        green_dir = Path(tmpdir) / "green"
        green_dir.mkdir()
        for gate in (*CORE_REQUIRED, *TAURI_HOST_GATES):
            d = green_dir / f"20261220T000000Z-{gate}-attempt-1-deadbeef"
            d.mkdir()
            (d / "result.json").write_text(
                json.dumps({"item": gate, "state": "Pass", "platform": "linux/x86_64", "metrics": {}, "notCovered": []}),
                encoding="utf-8",
            )
        green_dash = build_dashboard(repo_root, green_dir)
        if green_dash["decision"] != "READY_FOR_BATCH2" or green_dash["blockingGates"]:
            print(f"FAIL green scenario: {green_dash}", file=sys.stderr)
            return 20

        # Scenario 3: Pivot triggered on P0-B1 -> PIVOT_REQUIRED until P0-B-ALT=Pass.
        pivot_dir = Path(tmpdir) / "pivot"
        pivot_dir.mkdir()
        for gate in CORE_REQUIRED:
            d = pivot_dir / f"20261220T000000Z-{gate}-attempt-1-deadbeef"
            d.mkdir()
            (d / "result.json").write_text(json.dumps({"item": gate, "state": "Pass", "metrics": {}}), encoding="utf-8")
        for gate, st in (("P0-B1", "Pivot"), ("P0-B2", "Pass"), ("P0-B3", "Pass")):
            d = pivot_dir / f"20261220T000000Z-{gate}-attempt-1-deadbeef"
            d.mkdir()
            (d / "result.json").write_text(json.dumps({"item": gate, "state": st, "metrics": {}}), encoding="utf-8")
        pivot_dash = build_dashboard(repo_root, pivot_dir)
        if pivot_dash["decision"] != "PIVOT_REQUIRED" or pivot_dash["pivotHosts"] != ["P0-B1"]:
            print(f"FAIL pivot scenario: {pivot_dash}", file=sys.stderr)
            return 20

        # Scenario 3b: Adding P0-B-ALT=Pass completes pivot -> READY_FOR_BATCH2.
        alt_d = pivot_dir / "20261221T000000Z-P0-B-ALT-attempt-1-deadbeef"
        alt_d.mkdir()
        (alt_d / "result.json").write_text(json.dumps({"item": "P0-B-ALT", "state": "Pass", "metrics": {}}), encoding="utf-8")
        alt_pass_dash = build_dashboard(repo_root, pivot_dir)
        if alt_pass_dash["decision"] != "READY_FOR_BATCH2":
            print(f"FAIL pivot-resolved scenario: {alt_pass_dash}", file=sys.stderr)
            return 20

    print(json.dumps({
        "selfTest": "Pass",
        "scenarios": {
            "realRepo": {"decision": real_dash["decision"], "blockingGates": real_dash["blockingGates"]},
            "allGreen": {"decision": green_dash["decision"]},
            "pivotRequired": {"decision": pivot_dash["decision"], "pivotHosts": pivot_dash["pivotHosts"]},
            "pivotResolved": {"decision": alt_pass_dash["decision"]},
        },
    }, ensure_ascii=False))
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--results-dir", type=Path, default=None)
    parser.add_argument("--reports-dir", type=Path, default=None)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    repo_root = args.root.resolve(strict=True)
    if args.self_test:
        return run_self_test(repo_root)

    results_dir = (args.results_dir or (repo_root / "docs/phase0/results")).resolve()
    reports_dir = args.reports_dir.resolve() if args.reports_dir else None
    dashboard = build_dashboard(repo_root, results_dir, reports_dir=reports_dir)
    if args.json:
        print(json.dumps(dashboard, ensure_ascii=False, indent=2))
    else:
        print(format_markdown(dashboard), end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
