#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Read-only unified aggregator for all Phase 0 assets and core gate readiness.

Pure Python 3 standard library (safe under `python3 -I`). Aggregates 8 items:
  Live read-only subprocess checks:
    1. core_gates               (field-kit/phase0_readiness_dashboard.py)
    2. micro_prototypes         (workspace/checks/verify_phase0_prototypes.py)
    3. design_tokens            (workspace/checks/sync_design_tokens.py --check)
    4. ui_kit_tests             (Node 22 --test on ui-design-system-lab/tests/*.test.mjs)
    8. phase1_offline_readiness (workspace/checks/check_phase1_offline_readiness.py
                                 into a temporary file deleted immediately; or
                                 reads receipt when --phase1-readiness is given)
  Latest browser verification receipts (explicitly tagged source="receipt"):
    5. ui_design_system         (ui-lab-w4/result.json -> ui-lab-w5/result.json)
    6. web_portal_preview       (portal-preview-w1/result.json)
    7. desktop_ui_preview       (desktop-preview/result.json)

This tool never modifies any existing receipt or source file, never mutates or
overrides the 12 core Phase 0 gate verdicts, and never reports overall Phase 0
readiness as Pass while required core gates remain incomplete.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any


SCHEMA_VERSION = 1
TOOL_NAME = "verify_all_phase0_assets.py"

EXIT_OK = 0
EXIT_FAIL = 1

DEFAULT_OUTPUT_REL = Path("target/phase0/t008-runs/all-phase0-assets.json")
DEFAULT_NODE_BIN = Path("/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node")

DASHBOARD_REL = Path("docs/phase0/field-kit/phase0_readiness_dashboard.py")
PROTOS_REL = Path("docs/phase0/workspace/checks/verify_phase0_prototypes.py")
TOKENS_REL = Path("docs/phase0/workspace/checks/sync_design_tokens.py")
PHASE1_REL = Path("docs/phase0/workspace/checks/check_phase1_offline_readiness.py")
UI_KIT_TESTS_REL = Path("docs/phase0/workspace/prototypes/ui-design-system-lab/tests")

DEFAULT_UI_LAB_CANDIDATES = (
    Path("target/phase0/t008-runs/ui-lab-w4/result.json"),
    Path("target/phase0/t007-runs/ui-lab-w5/result.json"),
)
DEFAULT_PORTAL_RESULT_REL = Path("target/phase0/t008-runs/portal-preview-w1/result.json")
DEFAULT_DESKTOP_RESULT_REL = Path("target/phase0/t008-runs/desktop-preview/result.json")

FORBIDDEN_OUTPUT_DIRS = (
    Path("crates"),
    Path("apps"),
    Path("docs"),
    Path("tests"),
)

ALL_CORE_GATES: tuple[str, ...] = (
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
CORE_REQUIRED_GATES: tuple[str, ...] = (
    "P0-SETUP",
    "P0-A",
    "P0-B4",
    "P0-B5",
    "P0-M1",
    "P0-M2",
    "P0-M3a",
    "P0-M3b",
)
TAURI_HOST_GATES: tuple[str, ...] = ("P0-B1", "P0-B2", "P0-B3")
VALID_GATE_STATES = frozenset({"Pass", "Pivot", "Fail", "Blocked", "NotRun"})
STATE_ORDER = ("Pass", "Pivot", "Fail", "Blocked", "NotRun")

SOFTWARE_ASSET_KEYS: tuple[str, ...] = (
    "micro_prototypes",
    "design_tokens",
    "ui_kit_tests",
    "ui_design_system",
    "web_portal_preview",
    "desktop_ui_preview",
    "phase1_offline_readiness",
)
ALL_ASSET_KEYS: tuple[str, ...] = ("core_gates",) + SOFTWARE_ASSET_KEYS

RUNTIME_ERROR_LIST_KEYS: tuple[str, ...] = (
    "consoleErrors",
    "consoleWarnings",
    "pageExceptions",
    "logErrors",
    "failedRequests",
    "externalRequests",
)
BRIDGE_STAT_KEYS: tuple[str, ...] = (
    "commandsAccepted",
    "commandsRejected",
    "eventsAccepted",
    "eventsRejected",
    "staleGenerationDropped",
)

_TAP_COUNT_RE = re.compile(r"^#\s+(tests|suites|pass|fail|cancelled|skipped|todo)\s+(\d+)\s*$")
_TAP_DURATION_RE = re.compile(r"^#\s+duration_ms\s+([0-9]+(?:\.[0-9]+)?)\s*$")
_TAP_NOT_OK_RE = re.compile(r"^\s*not ok\b")


def utc_now_iso() -> str:
    return datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def mtime_utc_iso(path: Path) -> str:
    ts = path.stat().st_mtime
    return datetime.fromtimestamp(ts, tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def default_repo_root() -> Path:
    # <repo>/docs/phase0/workspace/checks/verify_all_phase0_assets.py
    return Path(__file__).resolve().parents[4]


def is_non_bool_int(value: Any) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def rel_or_abs(path: Path, root: Path) -> str:
    try:
        return path.resolve(strict=False).relative_to(root.resolve(strict=False)).as_posix()
    except ValueError:
        return str(path)


def resolve_user_path(raw: Path, base: Path) -> Path:
    if raw.is_absolute():
        return raw
    return base / raw


def validate_output_path(repo_root: Path, output_path: Path) -> None:
    """Refuse symlink outputs, repo-root files, and writes under source/docs/results/tests."""
    if output_path.is_symlink():
        raise ValueError(f"refusing symlink output path: {output_path}")
    resolved_root = repo_root.resolve(strict=False)
    resolved_out = output_path.resolve(strict=False)
    if resolved_out == resolved_root:
        raise ValueError(f"refusing repository root as output path: {output_path}")
    for rel in FORBIDDEN_OUTPUT_DIRS:
        forbidden = (resolved_root / rel).resolve(strict=False)
        if resolved_out == forbidden or forbidden in resolved_out.parents:
            raise ValueError(f"refusing to write inside forbidden directory '{rel}': {output_path}")
    try:
        rel_out = resolved_out.relative_to(resolved_root)
    except ValueError:
        return
    if rel_out.parent == Path("."):
        raise ValueError(f"refusing to write directly into repository root: {output_path}")


def atomic_write_json(path: Path, payload: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(payload, ensure_ascii=False, indent=2) + "\n"
    fd, tmp_name = tempfile.mkstemp(prefix=f".{path.name}.", suffix=".tmp", dir=str(path.parent))
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as fh:
            fh.write(text)
            fh.flush()
            os.fsync(fh.fileno())
        os.replace(tmp_name, path)
    except Exception:
        try:
            os.unlink(tmp_name)
        except OSError:
            pass
        raise


def load_json_receipt(path: Path) -> tuple[dict[str, Any] | None, str | None, str | None]:
    if not path.exists():
        return None, None, f"receipt missing: {path}"
    if not path.is_file():
        return None, None, f"receipt is not a regular file: {path}"
    try:
        mtime = mtime_utc_iso(path)
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        return None, None, f"failed to read/parse receipt JSON: {type(exc).__name__}: {exc}"
    if not isinstance(data, dict):
        return None, mtime, "receipt top-level JSON must be an object"
    return data, mtime, None


def run_subprocess(cmd: list[str], cwd: Path, timeout_sec: int) -> tuple[int | None, str, str, int, str | None]:
    start = time.monotonic()
    try:
        proc = subprocess.run(
            cmd,
            cwd=str(cwd),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout_sec,
            check=False,
        )
        duration_ms = int((time.monotonic() - start) * 1000)
        return proc.returncode, proc.stdout, proc.stderr, duration_ms, None
    except subprocess.TimeoutExpired:
        duration_ms = int((time.monotonic() - start) * 1000)
        return None, "", "", duration_ms, f"command timed out after {timeout_sec}s"
    except OSError as exc:
        duration_ms = int((time.monotonic() - start) * 1000)
        return None, "", "", duration_ms, f"failed to launch command: {type(exc).__name__}: {exc}"


def parse_json_stdout(stdout: str, label: str) -> tuple[dict[str, Any] | None, str | None]:
    stripped = stdout.strip()
    if not stripped:
        return None, f"{label}: empty JSON stdout"
    try:
        data = json.loads(stripped)
    except json.JSONDecodeError as exc:
        return None, f"{label}: invalid JSON stdout: {exc}"
    if not isinstance(data, dict):
        return None, f"{label}: JSON stdout top-level must be an object"
    return data, None


def evaluate_core_gate_rules(gate_states: dict[str, str]) -> dict[str, Any]:
    pivot_hosts = [g for g in TAURI_HOST_GATES if gate_states[g] == "Pivot"]
    core_incomplete = [g for g in CORE_REQUIRED_GATES if gate_states[g] != "Pass"]
    host_incomplete = [g for g in TAURI_HOST_GATES if gate_states[g] != "Pass"]
    alt_state = gate_states["P0-B-ALT"]

    if pivot_hosts:
        blocking = sorted(set(core_incomplete + ([] if alt_state == "Pass" else ["P0-B-ALT"])))
        if alt_state == "Pass" and not core_incomplete:
            decision = "READY_FOR_BATCH2"
            ready = True
        else:
            decision = "PIVOT_REQUIRED"
            ready = False
    elif not core_incomplete and not host_incomplete:
        blocking = []
        decision = "READY_FOR_BATCH2"
        ready = True
    else:
        blocking = sorted(set(core_incomplete + host_incomplete))
        decision = "BLOCKED"
        ready = False

    return {
        "decision": decision,
        "pivotHosts": pivot_hosts,
        "blockingGates": blocking,
        "phase0OverallReady": ready,
    }


def validate_core_gates(
    payload: dict[str, Any] | None,
    exit_code: int | None,
    *,
    source: str = "live",
    command: list[str] | None = None,
    duration_ms: int | None = None,
    error: str | None = None,
) -> dict[str, Any]:
    base: dict[str, Any] = {
        "source": source,
        "status": "Fail",
        "exitCode": exit_code,
        "command": command,
        "durationMs": duration_ms,
        "gateDecision": None,
        "phase0OverallReady": False,
        "coreGatesMutated": False,
        "totalGates": 0,
        "passCount": 0,
        "stateCounts": {s: 0 for s in STATE_ORDER},
        "pivotHosts": [],
        "blockedCoreGates": [],
        "gates": {},
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if exit_code != 0:
        errors.append(f"core_gates exited with {exit_code}")
    if not isinstance(payload, dict):
        errors.append("core_gates payload must be a JSON object")
        base["errors"] = errors
        return base

    raw_gates = payload.get("gates")
    if not isinstance(raw_gates, list):
        errors.append("core_gates.gates must be a list")
        base["errors"] = errors
        return base

    seen_states: dict[str, str] = {}
    gate_rows: dict[str, dict[str, Any]] = {}
    for entry in raw_gates:
        if not isinstance(entry, dict):
            errors.append("core_gates.gates contains non-object entry")
            continue
        gate = entry.get("gate")
        state = entry.get("state")
        if gate not in ALL_CORE_GATES:
            errors.append(f"unexpected core gate id: {gate!r}")
            continue
        if gate in seen_states:
            errors.append(f"duplicate core gate id: {gate}")
            continue
        if state not in VALID_GATE_STATES:
            errors.append(f"invalid state for {gate}: {state!r}")
            continue
        seen_states[gate] = state
        gate_rows[gate] = {
            "state": state,
            "timestamp": entry.get("timestamp"),
            "receiptPath": entry.get("receiptPath"),
            "remainingSubitems": entry.get("remainingSubitems") if isinstance(entry.get("remainingSubitems"), list) else [],
        }

    missing = [g for g in ALL_CORE_GATES if g not in seen_states]
    if missing:
        errors.append(f"missing core gates: {missing}")

    if payload.get("totalGates") != len(ALL_CORE_GATES):
        errors.append(f"totalGates mismatch: got {payload.get('totalGates')!r}, expected {len(ALL_CORE_GATES)}")

    if not errors:
        state_counts = {s: sum(1 for st in seen_states.values() if st == s) for s in STATE_ORDER}
        actual_pass = state_counts["Pass"]
        if payload.get("passCount") != actual_pass:
            errors.append(f"passCount mismatch: got {payload.get('passCount')!r}, computed {actual_pass}")

        expected = evaluate_core_gate_rules(seen_states)
        reported_decision = payload.get("decision")
        reported_blocking = payload.get("blockingGates")
        reported_pivots = payload.get("pivotHosts")
        if reported_decision != expected["decision"]:
            errors.append(
                f"core gate decision tampering/mismatch: reported={reported_decision!r}, expected={expected['decision']!r}"
            )
        if not isinstance(reported_blocking, list) or sorted(reported_blocking) != expected["blockingGates"]:
            errors.append(
                f"blockingGates mismatch: reported={reported_blocking!r}, expected={expected['blockingGates']!r}"
            )
        if not isinstance(reported_pivots, list) or reported_pivots != expected["pivotHosts"]:
            errors.append(
                f"pivotHosts mismatch: reported={reported_pivots!r}, expected={expected['pivotHosts']!r}"
            )

        base.update(
            {
                "totalGates": len(ALL_CORE_GATES),
                "passCount": actual_pass,
                "stateCounts": state_counts,
                "pivotHosts": expected["pivotHosts"],
                "blockedCoreGates": expected["blockingGates"],
                "gates": {g: gate_rows[g] for g in ALL_CORE_GATES},
            }
        )
        if not errors:
            base["status"] = "Pass"
            base["gateDecision"] = expected["decision"]
            base["phase0OverallReady"] = expected["phase0OverallReady"]
            if not expected["phase0OverallReady"]:
                base["note"] = (
                    "Read-only core gate aggregation succeeded; overall Phase 0 remains NOT ready "
                    f"({expected['decision']}: {', '.join(expected['blockingGates'])})."
                )
        else:
            base["coreGatesMutated"] = True
            base["phase0OverallReady"] = False
    base["errors"] = errors
    return base


def validate_micro_prototypes(
    payload: dict[str, Any] | None,
    exit_code: int | None,
    *,
    command: list[str] | None = None,
    duration_ms: int | None = None,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": "live",
        "status": "Fail",
        "exitCode": exit_code,
        "command": command,
        "durationMs": duration_ms,
        "matrixVerdict": None,
        "totalEntries": 0,
        "presentCount": 0,
        "coreTwelveGatesMutated": None,
        "rawStateCounts": {},
        "linuxPrototypeStateCounts": {},
        "blockedCoreGates": [],
        "fallbackCount": 0,
        "fallbackItems": [],
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if exit_code != 0:
        errors.append(f"verify_phase0_prototypes exited with {exit_code}")
    if not isinstance(payload, dict):
        errors.append("micro_prototypes payload must be a JSON object")
        out["errors"] = errors
        return out

    summary = payload.get("summary")
    entries = payload.get("entries")
    if payload.get("coreTwelveGatesMutated") is not False:
        errors.append(f"coreTwelveGatesMutated must be False, got {payload.get('coreTwelveGatesMutated')!r}")
    if payload.get("matrixVerdict") != "Pass":
        errors.append(f"matrixVerdict must be 'Pass', got {payload.get('matrixVerdict')!r}")
    if payload.get("exitCode") != 0:
        errors.append(f"payload exitCode must be 0, got {payload.get('exitCode')!r}")
    if not isinstance(summary, dict):
        errors.append("micro_prototypes.summary must be an object")
    if not isinstance(entries, list):
        errors.append("micro_prototypes.entries must be a list")

    if isinstance(summary, dict) and isinstance(entries, list):
        total_entries = summary.get("totalEntries")
        present_count = summary.get("presentCount")
        if not is_non_bool_int(total_entries) or total_entries <= 0:
            errors.append(f"invalid totalEntries: {total_entries!r}")
        elif len(entries) != total_entries:
            errors.append(f"entries length {len(entries)} != totalEntries {total_entries}")
        if not is_non_bool_int(present_count) or present_count != total_entries:
            errors.append(f"presentCount {present_count!r} != totalEntries {total_entries!r}")
        if summary.get("missingCount") != 0:
            errors.append(f"missingCount must be 0, got {summary.get('missingCount')!r}")
        for key in ("failedItems", "incompleteItems", "parseErrorItems", "consistencyErrorItems"):
            val = summary.get(key)
            if not isinstance(val, list) or len(val) != 0:
                errors.append(f"summary.{key} must be empty list, got {val!r}")

        out.update(
            {
                "matrixVerdict": payload.get("matrixVerdict"),
                "totalEntries": total_entries if is_non_bool_int(total_entries) else 0,
                "presentCount": present_count if is_non_bool_int(present_count) else 0,
                "coreTwelveGatesMutated": payload.get("coreTwelveGatesMutated"),
                "rawStateCounts": summary.get("rawStateCounts") if isinstance(summary.get("rawStateCounts"), dict) else {},
                "linuxPrototypeStateCounts": summary.get("linuxPrototypeStateCounts")
                if isinstance(summary.get("linuxPrototypeStateCounts"), dict)
                else {},
                "blockedCoreGates": summary.get("blockedCoreGates")
                if isinstance(summary.get("blockedCoreGates"), list)
                else [],
                "fallbackCount": summary.get("fallbackCount", 0) if is_non_bool_int(summary.get("fallbackCount", 0)) else 0,
                "fallbackItems": summary.get("fallbackItems") if isinstance(summary.get("fallbackItems"), list) else [],
            }
        )

    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def validate_design_tokens(
    payload: dict[str, Any] | None,
    exit_code: int | None,
    *,
    command: list[str] | None = None,
    duration_ms: int | None = None,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": "live",
        "status": "Fail",
        "exitCode": exit_code,
        "command": command,
        "durationMs": duration_ms,
        "schemaVersion": None,
        "rootVarCount": None,
        "darkVarCount": None,
        "motionDurationCount": None,
        "darkBlocksVerbatimEqual": None,
        "cssSha256": None,
        "tsSha256": None,
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if exit_code != 0:
        errors.append(f"sync_design_tokens exited with {exit_code}")
    if not isinstance(payload, dict):
        errors.append("design_tokens payload must be a JSON object")
        out["errors"] = errors
        return out

    if payload.get("mode") != "check":
        errors.append(f"mode must be 'check', got {payload.get('mode')!r}")
    if payload.get("status") != "Pass":
        errors.append(f"status must be 'Pass', got {payload.get('status')!r}")
    if payload.get("darkBlocksVerbatimEqual") is not True:
        errors.append(f"darkBlocksVerbatimEqual must be True, got {payload.get('darkBlocksVerbatimEqual')!r}")
    payload_errors = payload.get("errors")
    if not isinstance(payload_errors, list) or len(payload_errors) != 0:
        errors.append(f"errors must be empty list, got {payload_errors!r}")

    for key in (
        "schemaVersion",
        "rootVarCount",
        "darkVarCount",
        "motionDurationCount",
        "darkBlocksVerbatimEqual",
        "cssSha256",
        "tsSha256",
    ):
        out[key] = payload.get(key)

    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def parse_node_test_output(
    stdout: str,
    stderr: str,
    exit_code: int | None,
    *,
    command: list[str] | None = None,
    duration_ms: int | None = None,
    error: str | None = None,
) -> dict[str, Any]:
    """Parse Node 22 `--test` output (TAP primary, JSON summary supported)."""
    out: dict[str, Any] = {
        "source": "live",
        "status": "Fail",
        "exitCode": exit_code,
        "command": command,
        "durationMs": duration_ms,
        "format": None,
        "suites": None,
        "tests": None,
        "pass": None,
        "fail": None,
        "cancelled": None,
        "skipped": None,
        "todo": None,
        "reporterDurationMs": None,
        "testFilesCount": None,
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if exit_code != 0:
        errors.append(f"node --test exited with {exit_code}")

    stripped = stdout.strip()
    if stripped.startswith("{"):
        out["format"] = "json"
        try:
            data = json.loads(stripped)
        except json.JSONDecodeError as exc:
            errors.append(f"invalid JSON test output: {exc}")
            out["errors"] = errors
            return out
        if not isinstance(data, dict):
            errors.append("JSON test output must be an object")
            out["errors"] = errors
            return out
        for key in ("suites", "tests", "pass", "fail", "cancelled", "skipped", "todo"):
            val = data.get(key, 0 if key in ("cancelled", "skipped", "todo") else None)
            if val is not None and not is_non_bool_int(val):
                errors.append(f"JSON test field {key} must be int, got {val!r}")
            else:
                out[key] = val
        dur = data.get("duration_ms")
        if isinstance(dur, (int, float)) and not isinstance(dur, bool):
            out["reporterDurationMs"] = dur
    else:
        out["format"] = "tap"
        counts: dict[str, int] = {}
        not_ok_lines: list[str] = []
        for line in stdout.splitlines():
            if _TAP_NOT_OK_RE.match(line):
                not_ok_lines.append(line.strip())
            m_count = _TAP_COUNT_RE.match(line)
            if m_count:
                counts[m_count.group(1)] = int(m_count.group(2))
                continue
            m_dur = _TAP_DURATION_RE.match(line)
            if m_dur:
                out["reporterDurationMs"] = float(m_dur.group(1))
        for key in ("suites", "tests", "pass", "fail", "cancelled", "skipped", "todo"):
            if key in counts:
                out[key] = counts[key]
        if not_ok_lines:
            errors.append(f"TAP reported not ok lines: {not_ok_lines[:3]}")

    tests = out["tests"]
    passed = out["pass"]
    failed = out["fail"]
    cancelled = out["cancelled"] if out["cancelled"] is not None else 0
    skipped = out["skipped"] if out["skipped"] is not None else 0
    todo = out["todo"] if out["todo"] is not None else 0

    if not is_non_bool_int(tests) or not is_non_bool_int(passed) or not is_non_bool_int(failed):
        errors.append("missing required test counts (tests/pass/fail)")
    else:
        if tests <= 0:
            errors.append(f"tests count must be > 0, got {tests}")
        if failed != 0:
            errors.append(f"test failures reported: {failed}")
        if cancelled != 0:
            errors.append(f"cancelled tests reported: {cancelled}")
        if skipped != 0:
            errors.append(f"skipped tests reported: {skipped}")
        if todo != 0:
            errors.append(f"todo tests reported: {todo}")
        if passed != tests:
            errors.append(f"pass count {passed} != tests count {tests}")

    if stderr.strip() and exit_code != 0:
        errors.append(f"stderr: {stderr.strip()[:240]}")

    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def validate_ui_design_system_receipt(
    data: dict[str, Any] | None,
    receipt_path: Path,
    mtime_iso: str | None,
    *,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": "receipt",
        "status": "Fail",
        "receiptPath": str(receipt_path),
        "receiptMtime": mtime_iso,
        "tool": None,
        "platform": None,
        "checkCount": 0,
        "checkStatuses": {},
        "screenshotCount": 0,
        "chromeVersion": None,
        "firefoxStatus": None,
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if not isinstance(data, dict):
        out["errors"] = errors or ["receipt JSON missing or not an object"]
        return out

    has_state = "state" in data
    has_status = "status" in data
    if has_state and has_status and data["state"] != data["status"]:
        errors.append(f"conflicting verdict fields: state={data['state']!r} vs status={data['status']!r}")
    verdict = data.get("state") if has_state else data.get("status")
    if verdict != "Pass":
        errors.append(f"ui_design_system verdict must be 'Pass', got {verdict!r}")
    if "exitCode" in data and data.get("exitCode") != 0:
        errors.append(f"ui_design_system exitCode must be 0, got {data.get('exitCode')!r}")

    checks = data.get("checks")
    check_statuses: dict[str, Any] = {}
    screenshot_count = 0
    chrome_version = None
    firefox_status = None
    if not isinstance(checks, list) or not checks:
        errors.append("ui_design_system.checks must be a non-empty list")
    else:
        for item in checks:
            if not isinstance(item, dict):
                errors.append("ui_design_system.checks contains non-object entry")
                continue
            cid = str(item.get("id", "<unnamed>"))
            cst = item.get("status")
            check_statuses[cid] = cst
            if cst != "Pass":
                errors.append(f"check {cid} status={cst!r}")
            c_errs = item.get("errors")
            if c_errs is not None and (not isinstance(c_errs, list) or len(c_errs) != 0):
                errors.append(f"check {cid} has errors: {c_errs!r}")
            if cid == "browser-dom-smoke":
                chrome_version = item.get("chromeVersion")
                ff = item.get("firefox")
                if isinstance(ff, dict):
                    firefox_status = ff.get("status")
                    if firefox_status != "Pass":
                        errors.append(f"firefox status={firefox_status!r}")
                shots = item.get("screenshots")
                if isinstance(shots, list):
                    screenshot_count = len(shots)

    out.update(
        {
            "tool": data.get("tool"),
            "platform": data.get("platform"),
            "checkCount": len(check_statuses),
            "checkStatuses": check_statuses,
            "screenshotCount": screenshot_count,
            "chromeVersion": chrome_version,
            "firefoxStatus": firefox_status,
        }
    )
    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def validate_web_portal_preview_receipt(
    data: dict[str, Any] | None,
    receipt_path: Path,
    mtime_iso: str | None,
    *,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": "receipt",
        "status": "Fail",
        "receiptPath": str(receipt_path),
        "receiptMtime": mtime_iso,
        "receiptTimestamp": None,
        "chromeVersion": None,
        "firefoxVersion": None,
        "expectedPinReject401_423Count": None,
        "pinLockHttpStatuses": [],
        "httpSecurityStatuses": {},
        "screenshotCount": 0,
        "uploadAbortCleaned": None,
        "uploadAbortRemainingPartFiles": None,
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if not isinstance(data, dict):
        out["errors"] = errors or ["receipt JSON missing or not an object"]
        return out

    if data.get("status") != "Pass":
        errors.append(f"web_portal_preview status must be 'Pass', got {data.get('status')!r}")

    static = data.get("staticChecks")
    http_probes = data.get("httpSecurityProbes")
    chrome = data.get("chromeE2E")
    firefox = data.get("firefoxSmoke")

    for name, section in (
        ("staticChecks", static),
        ("httpSecurityProbes", http_probes),
        ("chromeE2E", chrome),
        ("firefoxSmoke", firefox),
    ):
        if not isinstance(section, dict) or section.get("status") != "Pass":
            st = section.get("status") if isinstance(section, dict) else None
            errors.append(f"{name}.status must be 'Pass', got {st!r}")

    if isinstance(static, dict):
        for err_key in ("urlErrors", "tsErrors", "cssErrors"):
            val = static.get(err_key)
            if not isinstance(val, list) or len(val) != 0:
                errors.append(f"staticChecks.{err_key} must be empty list, got {val!r}")

    if isinstance(http_probes, dict) and isinstance(http_probes.get("statuses"), dict):
        out["httpSecurityStatuses"] = http_probes["statuses"]

    if isinstance(chrome, dict):
        pin_count = chrome.get("expectedPinReject401_423Count")
        pin_statuses = chrome.get("pinLockHttpStatuses")
        out["expectedPinReject401_423Count"] = pin_count
        out["pinLockHttpStatuses"] = pin_statuses if isinstance(pin_statuses, list) else []
        out["chromeVersion"] = chrome.get("chromeVersion")
        if not is_non_bool_int(pin_count) or pin_count != 5:
            errors.append(f"expectedPinReject401_423Count must be 5, got {pin_count!r}")
        if pin_statuses != [401, 401, 401, 401, 423]:
            errors.append(f"pinLockHttpStatuses must be [401, 401, 401, 401, 423], got {pin_statuses!r}")
        for err_key in RUNTIME_ERROR_LIST_KEYS:
            val = chrome.get(err_key)
            if not isinstance(val, list) or len(val) != 0:
                errors.append(f"chromeE2E.{err_key} must be empty list, got {val!r}")
        shots = chrome.get("screenshots")
        if isinstance(shots, dict):
            out["screenshotCount"] = len(shots)
        abort = chrome.get("uploadAbortCleanup")
        if isinstance(abort, dict):
            out["uploadAbortCleaned"] = abort.get("cleaned")
            out["uploadAbortRemainingPartFiles"] = abort.get("remaining")

    if isinstance(firefox, dict):
        out["firefoxVersion"] = firefox.get("version")
    out["receiptTimestamp"] = data.get("timestamp")

    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def validate_desktop_ui_preview_receipt(
    data: dict[str, Any] | None,
    receipt_path: Path,
    mtime_iso: str | None,
    *,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": "receipt",
        "status": "Fail",
        "receiptPath": str(receipt_path),
        "receiptMtime": mtime_iso,
        "browserVersion": None,
        "firefoxVersion": None,
        "bridgeStats": {},
        "saw429": None,
        "pageHas429": None,
        "pageHas423": None,
        "overflowChecksCount": 0,
        "screenshotCount": 0,
        "missingScreenshots": [],
        "solidFilters": None,
        "imeGuardBlockedTotal": None,
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if not isinstance(data, dict):
        out["errors"] = errors or ["receipt JSON missing or not an object"]
        return out

    if data.get("status") != "Pass":
        errors.append(f"desktop_ui_preview status must be 'Pass', got {data.get('status')!r}")

    static = data.get("staticChecks")
    http_probes = data.get("httpSecurityProbes")
    chrome = data.get("chromeE2E")
    firefox = data.get("firefoxSmoke")

    for name, section in (
        ("staticChecks", static),
        ("httpSecurityProbes", http_probes),
        ("chromeE2E", chrome),
        ("firefoxSmoke", firefox),
    ):
        if not isinstance(section, dict) or section.get("status") != "Pass":
            st = section.get("status") if isinstance(section, dict) else None
            errors.append(f"{name}.status must be 'Pass', got {st!r}")

    if isinstance(static, dict):
        for err_key in ("urlErrors", "tsErrors", "cssErrors"):
            val = static.get(err_key)
            if not isinstance(val, list) or len(val) != 0:
                errors.append(f"staticChecks.{err_key} must be empty list, got {val!r}")

    if isinstance(http_probes, dict):
        out["saw429"] = http_probes.get("saw429")
        if http_probes.get("saw429") is not False:
            errors.append(f"httpSecurityProbes.saw429 must be False, got {http_probes.get('saw429')!r}")

    missing_shots = data.get("missingScreenshots")
    if isinstance(missing_shots, list):
        out["missingScreenshots"] = missing_shots
    if not isinstance(missing_shots, list) or len(missing_shots) != 0:
        errors.append(f"missingScreenshots must be empty list, got {missing_shots!r}")

    if isinstance(chrome, dict):
        out["browserVersion"] = chrome.get("browserVersion")
        out["solidFilters"] = chrome.get("solidFilters")
        portal423 = chrome.get("portal423")
        if isinstance(portal423, dict):
            out["pageHas429"] = portal423.get("pageHas429")
            out["pageHas423"] = portal423.get("pageHas423")
            if portal423.get("pageHas429") is not False:
                errors.append(f"portal423.pageHas429 must be False, got {portal423.get('pageHas429')!r}")
            if portal423.get("pageHas423") is not True:
                errors.append(f"portal423.pageHas423 must be True, got {portal423.get('pageHas423')!r}")
        else:
            errors.append("chromeE2E.portal423 must be an object")

        bridge = chrome.get("bridgeStats")
        if isinstance(bridge, dict):
            out["bridgeStats"] = bridge
            for key in BRIDGE_STAT_KEYS:
                val = bridge.get(key)
                if not is_non_bool_int(val) or val < 0:
                    errors.append(f"bridgeStats.{key} must be non-negative int, got {val!r}")
        else:
            errors.append("chromeE2E.bridgeStats must be an object")

        runtime_errs = chrome.get("runtimeErrors")
        if not isinstance(runtime_errs, dict):
            errors.append("chromeE2E.runtimeErrors must be an object")
        else:
            for err_key in RUNTIME_ERROR_LIST_KEYS:
                val = runtime_errs.get(err_key)
                if not isinstance(val, list) or len(val) != 0:
                    errors.append(f"runtimeErrors.{err_key} must be empty list, got {val!r}")

        shot_fails = chrome.get("screenshotFailures")
        if not isinstance(shot_fails, list) or len(shot_fails) != 0:
            errors.append(f"screenshotFailures must be empty list, got {shot_fails!r}")

        shots = chrome.get("screenshots")
        if isinstance(shots, dict):
            out["screenshotCount"] = len(shots)
        overflow = chrome.get("overflowChecks")
        if isinstance(overflow, list):
            out["overflowChecksCount"] = len(overflow)
        ime = chrome.get("imeGuard")
        if isinstance(ime, dict):
            out["imeGuardBlockedTotal"] = ime.get("blockedTotal")

    if isinstance(firefox, dict):
        out["firefoxVersion"] = firefox.get("version")

    if not errors:
        out["status"] = "Pass"
    out["errors"] = errors
    return out


def _extract_phase1_summary(payload: dict[str, Any]) -> dict[str, Any]:
    """Normalize both compact `--json` summary and full `phase1-readiness.json`."""
    if "toolchainSummary" in payload or "dependencyCounts" in payload:
        return {
            "missingP0": payload.get("missingP0") if isinstance(payload.get("missingP0"), list) else [],
            "missingP1": payload.get("missingP1") if isinstance(payload.get("missingP1"), list) else [],
            "missingP2": payload.get("missingP2") if isinstance(payload.get("missingP2"), list) else [],
            "dependencyCounts": payload.get("dependencyCounts") if isinstance(payload.get("dependencyCounts"), dict) else {},
            "toolchainSummary": payload.get("toolchainSummary") if isinstance(payload.get("toolchainSummary"), dict) else {},
            "cargoCacheSummary": payload.get("cargoCacheSummary") if isinstance(payload.get("cargoCacheSummary"), dict) else {},
            "frontendSummary": payload.get("frontendSummary") if isinstance(payload.get("frontendSummary"), dict) else {},
            "diskSummary": payload.get("diskSummary") if isinstance(payload.get("diskSummary"), dict) else {},
            "sbomSummary": payload.get("sbomSummary") if isinstance(payload.get("sbomSummary"), dict) else {},
            "generatedAtUtc": payload.get("generatedAtUtc"),
        }

    deps = payload.get("dependencies") if isinstance(payload.get("dependencies"), dict) else {}
    missing = deps.get("missing") if isinstance(deps.get("missing"), list) else []
    rust_tc = payload.get("rustToolchain") if isinstance(payload.get("rustToolchain"), dict) else {}
    tools = rust_tc.get("tools") if isinstance(rust_tc.get("tools"), dict) else {}
    cargo_deny = rust_tc.get("cargoDeny") if isinstance(rust_tc.get("cargoDeny"), dict) else {}
    cargo_home = payload.get("cargoHome") if isinstance(payload.get("cargoHome"), dict) else {}
    frontend = payload.get("frontendAndNode") if isinstance(payload.get("frontendAndNode"), dict) else {}
    ts_info = frontend.get("typescript") if isinstance(frontend.get("typescript"), dict) else {}
    fe_app = frontend.get("frontend") if isinstance(frontend.get("frontend"), dict) else {}
    zero_alts = frontend.get("zeroDepAlternatives") if isinstance(frontend.get("zeroDepAlternatives"), dict) else {}
    ipc_info = zero_alts.get("ipc_schemas.ts") if isinstance(zero_alts.get("ipc_schemas.ts"), dict) else {}
    disk = payload.get("diskUsage") if isinstance(payload.get("diskUsage"), dict) else {}
    repo_fs = disk.get("repoFs") if isinstance(disk.get("repoFs"), dict) else {}
    sbom = payload.get("sbom") if isinstance(payload.get("sbom"), dict) else {}

    def _tool_ver(name: str) -> Any:
        t = tools.get(name)
        return t.get("version") if isinstance(t, dict) else None

    return {
        "missingP0": [x.get("name") for x in missing if isinstance(x, dict) and x.get("priority") == "P0"],
        "missingP1": [x.get("name") for x in missing if isinstance(x, dict) and x.get("priority") == "P1"],
        "missingP2": [x.get("name") for x in missing if isinstance(x, dict) and x.get("priority") == "P2"],
        "dependencyCounts": {
            "cached": len(deps.get("cached", [])) if isinstance(deps.get("cached"), list) else 0,
            "missing": len(missing),
            "zeroDepAlternative": len(deps.get("zeroDepAlternative", [])) if isinstance(deps.get("zeroDepAlternative"), list) else 0,
            "alternativeCached": len(deps.get("alternativeCached", [])) if isinstance(deps.get("alternativeCached"), list) else 0,
        },
        "toolchainSummary": {
            "rustc": _tool_ver("rustc"),
            "cargo": _tool_ver("cargo"),
            "clippyReady": rust_tc.get("clippyReady"),
            "rustfmtReady": rust_tc.get("rustfmtReady"),
            "rustAnalyzerRunnable": tools.get("rust-analyzer", {}).get("runnable")
            if isinstance(tools.get("rust-analyzer"), dict)
            else None,
            "cargoDenyPath": cargo_deny.get("path"),
            "cargoDenyVersion": cargo_deny.get("version"),
        },
        "cargoCacheSummary": {
            "crateCount": cargo_home.get("crateCount"),
            "uniqueCrateNames": cargo_home.get("uniqueCrateNames"),
            "srcDirCount": cargo_home.get("srcDirCount"),
            "totalMiB": cargo_home.get("totalMiB"),
            "hasVendorDir": cargo_home.get("hasVendorDir"),
            "hasConfigToml": cargo_home.get("hasConfigToml"),
            "multiVersionCount": len(cargo_home.get("multiVersionCrates", []))
            if isinstance(cargo_home.get("multiVersionCrates"), list)
            else 0,
        },
        "frontendSummary": {
            "nodeVersion": frontend.get("nodeVersion"),
            "npmVersion": frontend.get("npmVersion"),
            "tscVersion": ts_info.get("tscVersion"),
            "frontendNodeModulesExists": fe_app.get("nodeModulesExists"),
            "ipcSchemasExported": ipc_info.get("exportedSchemaCount"),
        },
        "diskSummary": {
            "freeGiB": repo_fs.get("freeGiB"),
            "totalGiB": repo_fs.get("totalGiB"),
            "status": repo_fs.get("status"),
            "targetPhase0GiB": disk.get("targetPhase0SizeGiB"),
        },
        "sbomSummary": {
            "path": sbom.get("path"),
            "sha256": sbom.get("sha256"),
            "sha256MatchesLatestB5Gate": sbom.get("sha256MatchesLatestB5Gate"),
            "cargoPrototypeCount": sbom.get("cargoPrototypeCount"),
            "uniqueExternalCargoCrates": sbom.get("uniqueExternalCargoCrates"),
            "uniqueLocalCargoPackages": sbom.get("uniqueLocalCargoPackages"),
            "externalNpmPackages": sbom.get("externalNpmPackages"),
            "unapprovedCargoCount": sbom.get("unapprovedCargoCount"),
            "unapprovedNpmCount": sbom.get("unapprovedNpmCount"),
            "dec014Mpl20Count": len(sbom.get("dec014Mpl20Crates", []))
            if isinstance(sbom.get("dec014Mpl20Crates"), list)
            else 0,
        },
        "generatedAtUtc": payload.get("generatedAtUtc"),
    }


def validate_phase1_readiness(
    payload: dict[str, Any] | None,
    *,
    source: str,
    exit_code: int | None = None,
    command: list[str] | None = None,
    receipt_path: Path | None = None,
    mtime_iso: str | None = None,
    duration_ms: int | None = None,
    temp_output_deleted: bool | None = None,
    error: str | None = None,
) -> dict[str, Any]:
    out: dict[str, Any] = {
        "source": source,
        "status": "Fail",
        "exitCode": exit_code,
        "command": command,
        "durationMs": duration_ms,
        "receiptPath": str(receipt_path) if receipt_path is not None else None,
        "receiptMtime": mtime_iso,
        "tempOutputDeleted": temp_output_deleted,
        "schemaVersion": None,
        "readyForPhase1Offline": None,
        "phase1Unlocked": None,
        "networkUsed": None,
        "blockers": [],
        "missingP0": [],
        "missingP1": [],
        "missingP2": [],
        "dependencyCounts": {},
        "toolchainSummary": {},
        "cargoCacheSummary": {},
        "frontendSummary": {},
        "diskSummary": {},
        "sbomSummary": {},
        "errors": [],
    }
    errors: list[str] = []
    if error:
        errors.append(error)
    if source == "live" and exit_code != 0:
        errors.append(f"check_phase1_offline_readiness exited with {exit_code}")
    if not isinstance(payload, dict):
        errors.append("phase1_offline_readiness payload must be a JSON object")
        out["errors"] = errors
        return out

    if payload.get("schemaVersion") != 1:
        errors.append(f"schemaVersion must be 1, got {payload.get('schemaVersion')!r}")
    ready = payload.get("readyForPhase1Offline")
    unlocked = payload.get("phase1Unlocked")
    net_used = payload.get("networkUsed")
    blockers = payload.get("blockers")
    if not isinstance(ready, bool):
        errors.append(f"readyForPhase1Offline must be bool, got {ready!r}")
    if not isinstance(unlocked, bool):
        errors.append(f"phase1Unlocked must be bool, got {unlocked!r}")
    if net_used is not False:
        errors.append(f"networkUsed must be False, got {net_used!r}")
    if not isinstance(blockers, list) or not all(isinstance(x, str) for x in blockers):
        errors.append(f"blockers must be list[str], got {blockers!r}")
    elif ready is True and len(blockers) > 0:
        errors.append(f"contradictory report: readyForPhase1Offline=True with blockers={blockers!r}")

    norm = _extract_phase1_summary(payload)
    out.update(
        {
            "schemaVersion": payload.get("schemaVersion"),
            "readyForPhase1Offline": ready if isinstance(ready, bool) else None,
            "phase1Unlocked": unlocked if isinstance(unlocked, bool) else None,
            "networkUsed": net_used,
            "blockers": blockers if isinstance(blockers, list) else [],
            "missingP0": norm["missingP0"],
            "missingP1": norm["missingP1"],
            "missingP2": norm["missingP2"],
            "dependencyCounts": norm["dependencyCounts"],
            "toolchainSummary": norm["toolchainSummary"],
            "cargoCacheSummary": norm["cargoCacheSummary"],
            "frontendSummary": norm["frontendSummary"],
            "diskSummary": norm["diskSummary"],
            "sbomSummary": norm["sbomSummary"],
        }
    )
    if norm["generatedAtUtc"] is not None:
        out["generatedAtUtc"] = norm["generatedAtUtc"]

    if not errors:
        out["status"] = "Pass"
        if out["readyForPhase1Offline"] is False:
            out["note"] = (
                "Offline readiness audit completed cleanly; Phase 1 offline readiness itself is FALSE "
                f"({len(out['blockers'])} blocker(s))."
            )
    out["errors"] = errors
    return out


def resolve_ui_lab_receipt_path(repo_root: Path, explicit: Path | None) -> Path:
    if explicit is not None:
        return resolve_user_path(explicit, Path.cwd())
    for rel in DEFAULT_UI_LAB_CANDIDATES:
        cand = repo_root / rel
        if cand.is_file():
            return cand
    return repo_root / DEFAULT_UI_LAB_CANDIDATES[-1]


def find_node_bin() -> Path | None:
    if DEFAULT_NODE_BIN.is_file():
        return DEFAULT_NODE_BIN
    found = shutil.which("node")
    return Path(found) if found else None


def assemble_report(
    repo_root: Path,
    output_path: Path,
    assets: dict[str, dict[str, Any]],
) -> dict[str, Any]:
    core = assets["core_gates"]
    core_read_ok = core.get("status") == "Pass" and core.get("coreGatesMutated") is not True
    phase0_overall_ready = bool(core_read_ok and core.get("phase0OverallReady") is True)
    software_pass_count = sum(1 for k in SOFTWARE_ASSET_KEYS if assets[k].get("status") == "Pass")
    software_assets_pass = software_pass_count == len(SOFTWARE_ASSET_KEYS)
    assets_all_pass = bool(software_assets_pass and core_read_ok)
    exit_code = EXIT_OK if assets_all_pass else EXIT_FAIL

    p1 = assets["phase1_offline_readiness"]
    p1_ready = p1.get("readyForPhase1Offline") if p1.get("status") == "Pass" else None
    p1_blockers = list(p1.get("blockers", [])) if p1.get("status") == "Pass" else []

    live_count = sum(1 for k in ALL_ASSET_KEYS if assets[k].get("source") == "live")
    receipt_count = sum(1 for k in ALL_ASSET_KEYS if assets[k].get("source") == "receipt")
    state_counts = core.get("stateCounts") if isinstance(core.get("stateCounts"), dict) else {}

    return {
        "schemaVersion": SCHEMA_VERSION,
        "tool": TOOL_NAME,
        "generatedAt": utc_now_iso(),
        "repoRoot": str(repo_root),
        "outputJson": str(output_path),
        "networkUsed": False,
        "coreGatesMutated": False,
        "phase0OverallReady": phase0_overall_ready,
        "coreGatesReadOk": core_read_ok,
        "coreDecision": core.get("gateDecision"),
        "blockedCoreGates": list(core.get("blockedCoreGates", [])),
        "softwareAssetsPass": software_assets_pass,
        "assetsAllPass": assets_all_pass,
        "phase1ReadyForOffline": p1_ready,
        "phase1OfflineBlockers": p1_blockers,
        "exitCode": exit_code,
        "summary": {
            "assetTotal": len(ALL_ASSET_KEYS),
            "softwareAssetTotal": len(SOFTWARE_ASSET_KEYS),
            "softwareAssetPassCount": software_pass_count,
            "softwareAssetFailCount": len(SOFTWARE_ASSET_KEYS) - software_pass_count,
            "liveCount": live_count,
            "receiptCount": receipt_count,
            "coreTotalGates": core.get("totalGates", 0),
            "corePassCount": core.get("passCount", 0),
            "coreStateCounts": state_counts,
            "coreBlockedCount": state_counts.get("Blocked", 0),
            "corePivotCount": state_counts.get("Pivot", 0),
            "coreFailCount": state_counts.get("Fail", 0),
            "coreNotRunCount": state_counts.get("NotRun", 0),
        },
        "assets": {k: assets[k] for k in ALL_ASSET_KEYS},
    }


def collect_all_assets(
    repo_root: Path,
    output_path: Path,
    *,
    ui_lab_result: Path | None = None,
    portal_result: Path | None = None,
    desktop_result: Path | None = None,
    phase1_readiness: Path | None = None,
) -> dict[str, Any]:
    assets: dict[str, dict[str, Any]] = {}

    # 1. core_gates (live)
    dash_cmd = [sys.executable, "-I", str(repo_root / DASHBOARD_REL), "--root", str(repo_root), "--json"]
    rc, stdout, stderr, dur_ms, err = run_subprocess(dash_cmd, repo_root, timeout_sec=30)
    payload = None
    if err is None and rc == 0:
        payload, err = parse_json_stdout(stdout, "core_gates")
    elif err is None and rc != 0 and stderr.strip():
        err = f"stderr: {stderr.strip()[:240]}"
    assets["core_gates"] = validate_core_gates(payload, rc, command=dash_cmd, duration_ms=dur_ms, error=err)

    # 2. micro_prototypes (live)
    proto_cmd = [sys.executable, "-I", str(repo_root / PROTOS_REL), "--root", str(repo_root), "--json"]
    rc, stdout, stderr, dur_ms, err = run_subprocess(proto_cmd, repo_root, timeout_sec=30)
    payload = None
    if err is None and rc == 0:
        payload, err = parse_json_stdout(stdout, "micro_prototypes")
    elif err is None and rc != 0 and stderr.strip():
        err = f"stderr: {stderr.strip()[:240]}"
    assets["micro_prototypes"] = validate_micro_prototypes(payload, rc, command=proto_cmd, duration_ms=dur_ms, error=err)

    # 3. design_tokens (live)
    tok_cmd = [sys.executable, "-I", str(repo_root / TOKENS_REL), "--root", str(repo_root), "--check"]
    rc, stdout, stderr, dur_ms, err = run_subprocess(tok_cmd, repo_root, timeout_sec=30)
    payload = None
    if err is None and rc == 0:
        payload, err = parse_json_stdout(stdout, "design_tokens")
    elif err is None and rc != 0 and stderr.strip():
        err = f"stderr: {stderr.strip()[:240]}"
    assets["design_tokens"] = validate_design_tokens(payload, rc, command=tok_cmd, duration_ms=dur_ms, error=err)

    # 4. ui_kit_tests (live)
    node_bin = find_node_bin()
    tests_dir = repo_root / UI_KIT_TESTS_REL
    test_files = sorted(tests_dir.glob("*.test.mjs")) if tests_dir.is_dir() else []
    if node_bin is None:
        assets["ui_kit_tests"] = parse_node_test_output(
            "", "", None, command=None, duration_ms=0, error="Node 22 binary not found"
        )
    elif not test_files:
        assets["ui_kit_tests"] = parse_node_test_output(
            "", "", None, command=None, duration_ms=0, error=f"no *.test.mjs files found under {tests_dir}"
        )
    else:
        node_cmd = [str(node_bin), "--test", "--test-reporter=tap", *[str(p) for p in test_files]]
        rc, stdout, stderr, dur_ms, err = run_subprocess(node_cmd, repo_root, timeout_sec=60)
        res = parse_node_test_output(stdout, stderr, rc, command=node_cmd, duration_ms=dur_ms, error=err)
        res["testFilesCount"] = len(test_files)
        assets["ui_kit_tests"] = res

    # 5. ui_design_system (receipt)
    ui_path = resolve_ui_lab_receipt_path(repo_root, ui_lab_result)
    data, mtime, err = load_json_receipt(ui_path)
    assets["ui_design_system"] = validate_ui_design_system_receipt(data, ui_path, mtime, error=err)

    # 6. web_portal_preview (receipt)
    portal_path = (
        resolve_user_path(portal_result, Path.cwd())
        if portal_result is not None
        else repo_root / DEFAULT_PORTAL_RESULT_REL
    )
    data, mtime, err = load_json_receipt(portal_path)
    assets["web_portal_preview"] = validate_web_portal_preview_receipt(data, portal_path, mtime, error=err)

    # 7. desktop_ui_preview (receipt)
    desktop_path = (
        resolve_user_path(desktop_result, Path.cwd())
        if desktop_result is not None
        else repo_root / DEFAULT_DESKTOP_RESULT_REL
    )
    data, mtime, err = load_json_receipt(desktop_path)
    assets["desktop_ui_preview"] = validate_desktop_ui_preview_receipt(data, desktop_path, mtime, error=err)

    # 8. phase1_offline_readiness (live to temp file deleted immediately, or receipt if explicitly given)
    if phase1_readiness is not None:
        p1_path = resolve_user_path(phase1_readiness, Path.cwd())
        data, mtime, err = load_json_receipt(p1_path)
        assets["phase1_offline_readiness"] = validate_phase1_readiness(
            data, source="receipt", receipt_path=p1_path, mtime_iso=mtime, error=err
        )
    else:
        with tempfile.TemporaryDirectory(prefix="gridyard-p1-audit-") as tmpdir:
            tmp_out = Path(tmpdir) / "phase1-readiness.json"
            p1_cmd = [
                sys.executable,
                "-I",
                str(repo_root / PHASE1_REL),
                "--root",
                str(repo_root),
                "--output-json",
                str(tmp_out),
                "--json",
            ]
            rc, stdout, stderr, dur_ms, err = run_subprocess(p1_cmd, repo_root, timeout_sec=90)
            payload = None
            if err is None and rc == 0:
                payload, err = parse_json_stdout(stdout, "phase1_offline_readiness")
            elif err is None and rc != 0 and stderr.strip():
                err = f"stderr: {stderr.strip()[:240]}"
            temp_deleted = True
        assets["phase1_offline_readiness"] = validate_phase1_readiness(
            payload,
            source="live",
            exit_code=rc,
            command=p1_cmd,
            duration_ms=dur_ms,
            temp_output_deleted=temp_deleted,
            error=err,
        )

    return assemble_report(repo_root, output_path, assets)


def format_human_summary(report: dict[str, Any]) -> str:
    s = report["summary"]
    lines = [
        f"Phase 0 Unified Asset Audit — phase0OverallReady={report['phase0OverallReady']} | "
        f"softwareAssetsPass={report['softwareAssetsPass']} | exitCode={report['exitCode']}",
        f"  coreDecision: {report['coreDecision']} ({s['corePassCount']}/{s['coreTotalGates']} Pass, "
        f"blocked={report['blockedCoreGates']})",
        f"  softwareAssets: {s['softwareAssetPassCount']}/{s['softwareAssetTotal']} Pass "
        f"(live={s['liveCount']}, receipt={s['receiptCount']})",
        f"  phase1ReadyForOffline: {report['phase1ReadyForOffline']} "
        f"(blockers={report['phase1OfflineBlockers']})",
        "",
    ]
    for key in ALL_ASSET_KEYS:
        a = report["assets"][key]
        src = a.get("source")
        st = a.get("status")
        extra = ""
        if key == "core_gates":
            extra = f" decision={a.get('gateDecision')} pass={a.get('passCount')}/{a.get('totalGates')}"
        elif key == "micro_prototypes":
            extra = f" entries={a.get('presentCount')}/{a.get('totalEntries')} blockedCore={a.get('blockedCoreGates')}"
        elif key == "design_tokens":
            extra = f" rootVars={a.get('rootVarCount')} darkVars={a.get('darkVarCount')}"
        elif key == "ui_kit_tests":
            extra = f" suites={a.get('suites')} tests={a.get('tests')} pass={a.get('pass')} fail={a.get('fail')}"
        elif key == "ui_design_system":
            extra = f" checks={a.get('checkCount')} shots={a.get('screenshotCount')}"
        elif key == "web_portal_preview":
            extra = f" pin401_423={a.get('expectedPinReject401_423Count')} shots={a.get('screenshotCount')}"
        elif key == "desktop_ui_preview":
            extra = f" pageHas429={a.get('pageHas429')} shots={a.get('screenshotCount')}"
        elif key == "phase1_offline_readiness":
            extra = f" readyForPhase1Offline={a.get('readyForPhase1Offline')} blockers={len(a.get('blockers', []))}"
        lines.append(f"  - {key:26s} [{src:7s}] {st}{extra}")
        if a.get("errors"):
            lines.append(f"      errors: {a['errors']}")
    lines.append(f"\n  outputJson: {report['outputJson']}")
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Pure-function synthetic self-tests (>= 18 cases)
# ---------------------------------------------------------------------------


def _make_dashboard_payload(states: dict[str, str], decision: str | None = None, blocking: list[str] | None = None) -> dict[str, Any]:
    rules = evaluate_core_gate_rules(states)
    return {
        "repoRoot": "/fake/repo",
        "decision": rules["decision"] if decision is None else decision,
        "pivotHosts": rules["pivotHosts"],
        "blockingGates": rules["blockingGates"] if blocking is None else blocking,
        "passCount": sum(1 for st in states.values() if st == "Pass"),
        "totalGates": len(ALL_CORE_GATES),
        "gates": [
            {"gate": g, "state": states[g], "timestamp": "20261219T000000Z", "receiptPath": f"/r/{g}.json", "remainingSubitems": []}
            for g in ALL_CORE_GATES
        ],
    }


def _make_blocked_6_states() -> dict[str, str]:
    states = {g: "Pass" for g in ALL_CORE_GATES}
    states["P0-B-ALT"] = "NotRun"
    for g in ("P0-A", "P0-B1", "P0-B2", "P0-B3", "P0-B4", "P0-M2"):
        states[g] = "Blocked"
    return states


def _make_all_pass_software_assets() -> dict[str, dict[str, Any]]:
    return {
        "micro_prototypes": validate_micro_prototypes(
            {
                "coreTwelveGatesMutated": False,
                "matrixVerdict": "Pass",
                "exitCode": 0,
                "entries": [{"id": f"M{i}"} for i in range(11)],
                "summary": {
                    "totalEntries": 11,
                    "presentCount": 11,
                    "missingCount": 0,
                    "failedItems": [],
                    "incompleteItems": [],
                    "parseErrorItems": [],
                    "consistencyErrorItems": [],
                    "rawStateCounts": {"Pass": 10, "Blocked": 1, "Fail": 0, "Pivot": 0, "NotRun": 0},
                    "linuxPrototypeStateCounts": {"Pass": 11, "Blocked": 0, "Fail": 0, "Pivot": 0, "NotRun": 0},
                    "blockedCoreGates": ["M2"],
                    "fallbackCount": 0,
                    "fallbackItems": [],
                },
            },
            0,
        ),
        "design_tokens": validate_design_tokens(
            {
                "mode": "check",
                "status": "Pass",
                "schemaVersion": "1.0.0",
                "rootVarCount": 311,
                "darkVarCount": 81,
                "motionDurationCount": 7,
                "darkBlocksVerbatimEqual": True,
                "cssSha256": "a" * 64,
                "tsSha256": "b" * 64,
                "errors": [],
            },
            0,
        ),
        "ui_kit_tests": parse_node_test_output(
            "1..15\n# tests 68\n# suites 15\n# pass 68\n# fail 0\n# cancelled 0\n# skipped 0\n# todo 0\n# duration_ms 111.5\n",
            "",
            0,
        ),
        "ui_design_system": validate_ui_design_system_receipt(
            {
                "tool": "verify_ui_design_system.py",
                "state": "Pass",
                "exitCode": 0,
                "platform": "linux/x86_64",
                "checks": [
                    {"id": "token-parity", "status": "Pass", "errors": []},
                    {
                        "id": "browser-dom-smoke",
                        "status": "Pass",
                        "chromeVersion": "Chrome 142",
                        "firefox": {"status": "Pass"},
                        "screenshots": [{"name": "a.png"}],
                        "errors": [],
                    },
                ],
            },
            Path("/fake/ui/result.json"),
            "2026-12-19T00:00:00Z",
        ),
        "web_portal_preview": validate_web_portal_preview_receipt(
            {
                "status": "Pass",
                "timestamp": "2026-12-19T04:05:25Z",
                "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
                "httpSecurityProbes": {"status": "Pass", "statuses": {"bad_host": 403}},
                "chromeE2E": {
                    "status": "Pass",
                    "chromeVersion": "Chrome 142",
                    "expectedPinReject401_423Count": 5,
                    "pinLockHttpStatuses": [401, 401, 401, 401, 423],
                    "screenshots": {"a.png": 123},
                    "uploadAbortCleanup": {"cleaned": "true", "remaining": 0},
                    "consoleErrors": [],
                    "consoleWarnings": [],
                    "pageExceptions": [],
                    "logErrors": [],
                    "failedRequests": [],
                    "externalRequests": [],
                },
                "firefoxSmoke": {"status": "Pass", "version": "Firefox 143"},
            },
            Path("/fake/portal/result.json"),
            "2026-12-19T04:05:25Z",
        ),
        "desktop_ui_preview": validate_desktop_ui_preview_receipt(
            {
                "status": "Pass",
                "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
                "httpSecurityProbes": {"status": "Pass", "saw429": False},
                "chromeE2E": {
                    "status": "Pass",
                    "browserVersion": "Chrome 142",
                    "portal423": {"lockLabel": "60s", "pageHas429": False, "pageHas423": True},
                    "bridgeStats": {
                        "commandsAccepted": 10,
                        "commandsRejected": 1,
                        "eventsAccepted": 9,
                        "eventsRejected": 0,
                        "staleGenerationDropped": 1,
                    },
                    "runtimeErrors": {k: [] for k in RUNTIME_ERROR_LIST_KEYS},
                    "screenshotFailures": [],
                    "screenshots": {"a.png": {}},
                    "overflowChecks": [{}],
                    "imeGuard": {"blockedTotal": 4},
                },
                "firefoxSmoke": {"status": "Pass", "version": "Firefox 143"},
                "missingScreenshots": [],
            },
            Path("/fake/desktop/result.json"),
            "2026-12-19T04:16:00Z",
        ),
        "phase1_offline_readiness": validate_phase1_readiness(
            {
                "schemaVersion": 1,
                "readyForPhase1Offline": False,
                "phase1Unlocked": False,
                "networkUsed": False,
                "blockers": ["toolchain_missing_clippy", "missing_p0_dep:rusqlite"],
                "missingP0": ["rusqlite"],
                "missingP1": [],
                "missingP2": [],
                "dependencyCounts": {"cached": 21, "missing": 10},
                "toolchainSummary": {"clippyReady": False},
                "cargoCacheSummary": {"crateCount": 514},
                "frontendSummary": {"ipcSchemasExported": 23},
                "diskSummary": {"status": "ok"},
                "sbomSummary": {"unapprovedCargoCount": 0},
            },
            source="live",
            exit_code=0,
            temp_output_deleted=True,
        ),
    }


def run_self_tests() -> tuple[int, int, list[str]]:
    results: list[tuple[str, bool, str]] = []

    def check(name: str, ok: bool, detail: str = "") -> None:
        results.append((name, bool(ok), detail))

    base_root = Path("/fake/repo")
    base_out = base_root / DEFAULT_OUTPUT_REL

    # 1. All software assets Pass + 6 core gates Blocked -> overall NOT ready, exit 0
    sw = _make_all_pass_software_assets()
    core_b = validate_core_gates(_make_dashboard_payload(_make_blocked_6_states()), 0)
    rep_b = assemble_report(base_root, base_out, {"core_gates": core_b, **sw})
    check(
        "all_software_pass_with_6_blocked_core_gates",
        rep_b["softwareAssetsPass"] is True
        and rep_b["assetsAllPass"] is True
        and rep_b["coreGatesReadOk"] is True
        and rep_b["phase0OverallReady"] is False
        and rep_b["coreDecision"] == "BLOCKED"
        and rep_b["blockedCoreGates"] == ["P0-A", "P0-B1", "P0-B2", "P0-B3", "P0-B4", "P0-M2"]
        and rep_b["phase1ReadyForOffline"] is False
        and rep_b["exitCode"] == 0,
        str((rep_b["phase0OverallReady"], rep_b["blockedCoreGates"], rep_b["exitCode"])),
    )

    # 2. All 11 Plan A gates Pass (P0-B-ALT NotRun) -> overall ready
    g11 = {g: "Pass" for g in ALL_CORE_GATES}
    g11["P0-B-ALT"] = "NotRun"
    rep_g = assemble_report(base_root, base_out, {"core_gates": validate_core_gates(_make_dashboard_payload(g11), 0), **sw})
    check(
        "all_11_plan_a_gates_pass_ready",
        rep_g["phase0OverallReady"] is True and rep_g["coreDecision"] == "READY_FOR_BATCH2" and rep_g["blockedCoreGates"] == [],
    )

    # 3. Pivot triggered, P0-B-ALT NotRun -> NOT ready
    piv = {g: "Pass" for g in ALL_CORE_GATES}
    piv["P0-B1"] = "Pivot"
    piv["P0-B-ALT"] = "NotRun"
    c_piv = validate_core_gates(_make_dashboard_payload(piv), 0)
    check(
        "pivot_triggered_alt_not_run",
        c_piv["status"] == "Pass" and c_piv["phase0OverallReady"] is False and c_piv["gateDecision"] == "PIVOT_REQUIRED" and c_piv["blockedCoreGates"] == ["P0-B-ALT"],
    )

    # 4. Pivot triggered, P0-B-ALT Pass -> ready
    piv["P0-B-ALT"] = "Pass"
    c_piv_ok = validate_core_gates(_make_dashboard_payload(piv), 0)
    check("pivot_resolved_alt_pass", c_piv_ok["phase0OverallReady"] is True and c_piv_ok["gateDecision"] == "READY_FOR_BATCH2")

    # 5. Tampered dashboard claiming READY_FOR_BATCH2 while gates Blocked -> Fail, exit 1
    tampered = _make_dashboard_payload(_make_blocked_6_states(), decision="READY_FOR_BATCH2", blocking=[])
    c_tamp = validate_core_gates(tampered, 0)
    rep_tamp = assemble_report(base_root, base_out, {"core_gates": c_tamp, **sw})
    check(
        "core_gate_tampering_rejected",
        c_tamp["status"] == "Fail"
        and c_tamp["coreGatesMutated"] is True
        and rep_tamp["phase0OverallReady"] is False
        and rep_tamp["assetsAllPass"] is False
        and rep_tamp["exitCode"] == 1,
    )

    # 6. Core gate wrong passCount / unknown state / missing gate -> Fail
    bad_dash = _make_dashboard_payload(g11)
    bad_dash["passCount"] = 12
    bad_dash2 = _make_dashboard_payload(g11)
    bad_dash2["gates"][0]["state"] = "Maybe"
    bad_dash3 = _make_dashboard_payload(g11)
    bad_dash3["gates"].pop()
    check(
        "core_gate_schema_integrity_guards",
        validate_core_gates(bad_dash, 0)["status"] == "Fail"
        and validate_core_gates(bad_dash2, 0)["status"] == "Fail"
        and validate_core_gates(bad_dash3, 0)["status"] == "Fail",
    )

    # 7. Core gate nonzero exit -> Fail, exit 1
    c_nz = validate_core_gates(_make_dashboard_payload(g11), 2)
    rep_nz = assemble_report(base_root, base_out, {"core_gates": c_nz, **sw})
    check("core_gate_nonzero_exit_rejected", c_nz["status"] == "Fail" and rep_nz["assetsAllPass"] is False and rep_nz["exitCode"] == 1)

    # 8. micro_prototypes valid 11 entries with M2 core blocked
    check(
        "micro_prototypes_pass_with_m2_blocked",
        sw["micro_prototypes"]["status"] == "Pass"
        and sw["micro_prototypes"]["totalEntries"] == 11
        and sw["micro_prototypes"]["blockedCoreGates"] == ["M2"],
    )

    # 9. micro_prototypes mutating coreTwelveGatesMutated=True rejected
    mp_mut = validate_micro_prototypes(
        {"coreTwelveGatesMutated": True, "matrixVerdict": "Pass", "exitCode": 0, "entries": [{}], "summary": {"totalEntries": 1, "presentCount": 1, "missingCount": 0, "failedItems": [], "incompleteItems": [], "parseErrorItems": [], "consistencyErrorItems": []}},
        0,
    )
    rep_mp = assemble_report(base_root, base_out, {"core_gates": core_b, **{**sw, "micro_prototypes": mp_mut}})
    check("micro_prototypes_core_mutation_rejected", mp_mut["status"] == "Fail" and rep_mp["softwareAssetsPass"] is False and rep_mp["exitCode"] == 1)

    # 10. micro_prototypes nonzero exit or failedItems rejected
    mp_fail = validate_micro_prototypes(
        {"coreTwelveGatesMutated": False, "matrixVerdict": "Fail", "exitCode": 20, "entries": [{}], "summary": {"totalEntries": 1, "presentCount": 1, "missingCount": 0, "failedItems": ["M4"], "incompleteItems": [], "parseErrorItems": [], "consistencyErrorItems": []}},
        20,
    )
    check("micro_prototypes_fail_exit_rejected", mp_fail["status"] == "Fail")

    # 11. design_tokens pass vs drift/exit 20 rejected
    tok_bad = validate_design_tokens({"mode": "check", "status": "Fail", "darkBlocksVerbatimEqual": False, "errors": ["drift"]}, 20)
    rep_tok = assemble_report(base_root, base_out, {"core_gates": core_b, **{**sw, "design_tokens": tok_bad}})
    check(
        "design_tokens_pass_and_drift_rejected",
        sw["design_tokens"]["status"] == "Pass" and tok_bad["status"] == "Fail" and rep_tok["assetsAllPass"] is False and rep_tok["exitCode"] == 1,
    )

    # 12. Node 22 TAP parse pass
    nt = sw["ui_kit_tests"]
    check(
        "node_tap_parse_pass",
        nt["status"] == "Pass" and nt["format"] == "tap" and nt["suites"] == 15 and nt["tests"] == 68 and nt["pass"] == 68 and nt["fail"] == 0,
    )

    # 13. Node 22 TAP failure, not ok line, skipped, and missing counts rejected
    nt_f1 = parse_node_test_output("# tests 5\n# pass 4\n# fail 1\n", "", 1)
    nt_f2 = parse_node_test_output("not ok 1 - boom\n# tests 1\n# pass 1\n# fail 0\n", "", 0)
    nt_f3 = parse_node_test_output("# tests 2\n# pass 1\n# fail 0\n# skipped 1\n", "", 0)
    nt_f4 = parse_node_test_output("random output without counts\n", "", 0)
    check(
        "node_tap_failure_variants_rejected",
        all(x["status"] == "Fail" for x in (nt_f1, nt_f2, nt_f3, nt_f4)),
    )

    # 14. Node JSON summary parse pass and fail
    nj_ok = parse_node_test_output('{"suites":2,"tests":4,"pass":4,"fail":0,"duration_ms":12.3}', "", 0)
    nj_bad = parse_node_test_output('{"suites":2,"tests":4,"pass":3,"fail":1}', "", 0)
    check("node_json_parse_pass_and_fail", nj_ok["status"] == "Pass" and nj_ok["tests"] == 4 and nj_bad["status"] == "Fail")

    # 15. ui_design_system state/status conflict and failing subcheck rejected
    ui_conf = validate_ui_design_system_receipt(
        {"state": "Pass", "status": "Fail", "exitCode": 0, "checks": [{"id": "a", "status": "Pass", "errors": []}]},
        Path("/x"),
        None,
    )
    ui_sub = validate_ui_design_system_receipt(
        {"state": "Pass", "exitCode": 0, "checks": [{"id": "wcag-contrast", "status": "Fail", "errors": ["ratio"]}]},
        Path("/x"),
        None,
    )
    ui_nz = validate_ui_design_system_receipt(
        {"state": "Pass", "exitCode": 1, "checks": [{"id": "a", "status": "Pass", "errors": []}]},
        Path("/x"),
        None,
    )
    check(
        "ui_design_system_receipt_guards",
        sw["ui_design_system"]["status"] == "Pass"
        and ui_conf["status"] == "Fail"
        and ui_sub["status"] == "Fail"
        and ui_nz["status"] == "Fail",
    )

    # 16. web_portal_preview pin reject guard and console error guard
    wp_bad_pin = validate_web_portal_preview_receipt(
        {
            "status": "Pass",
            "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
            "httpSecurityProbes": {"status": "Pass", "statuses": {}},
            "chromeE2E": {
                "status": "Pass",
                "expectedPinReject401_423Count": 4,
                "pinLockHttpStatuses": [401, 401, 401, 423],
                **{k: [] for k in RUNTIME_ERROR_LIST_KEYS},
            },
            "firefoxSmoke": {"status": "Pass"},
        },
        Path("/x"),
        None,
    )
    wp_bad_err = validate_web_portal_preview_receipt(
        {
            "status": "Pass",
            "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
            "httpSecurityProbes": {"status": "Pass", "statuses": {}},
            "chromeE2E": {
                "status": "Pass",
                "expectedPinReject401_423Count": 5,
                "pinLockHttpStatuses": [401, 401, 401, 401, 423],
                **{k: [] for k in RUNTIME_ERROR_LIST_KEYS},
                "consoleErrors": ["boom"],
            },
            "firefoxSmoke": {"status": "Pass"},
        },
        Path("/x"),
        None,
    )
    check(
        "web_portal_preview_guards",
        sw["web_portal_preview"]["status"] == "Pass"
        and sw["web_portal_preview"]["expectedPinReject401_423Count"] == 5
        and wp_bad_pin["status"] == "Fail"
        and wp_bad_err["status"] == "Fail",
    )

    # 17. desktop_ui_preview pageHas429 / saw429 / missingScreenshots guards
    dt_429 = validate_desktop_ui_preview_receipt(
        {
            "status": "Pass",
            "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
            "httpSecurityProbes": {"status": "Pass", "saw429": False},
            "chromeE2E": {
                "status": "Pass",
                "portal423": {"pageHas429": True, "pageHas423": True},
                "bridgeStats": {k: 1 for k in BRIDGE_STAT_KEYS},
                "runtimeErrors": {k: [] for k in RUNTIME_ERROR_LIST_KEYS},
                "screenshotFailures": [],
            },
            "firefoxSmoke": {"status": "Pass"},
            "missingScreenshots": [],
        },
        Path("/x"),
        None,
    )
    dt_miss = validate_desktop_ui_preview_receipt(
        {
            "status": "Pass",
            "staticChecks": {"status": "Pass", "urlErrors": [], "tsErrors": [], "cssErrors": []},
            "httpSecurityProbes": {"status": "Pass", "saw429": False},
            "chromeE2E": {
                "status": "Pass",
                "portal423": {"pageHas429": False, "pageHas423": True},
                "bridgeStats": {k: 1 for k in BRIDGE_STAT_KEYS},
                "runtimeErrors": {k: [] for k in RUNTIME_ERROR_LIST_KEYS},
                "screenshotFailures": [],
            },
            "firefoxSmoke": {"status": "Pass"},
            "missingScreenshots": ["missing.png"],
        },
        Path("/x"),
        None,
    )
    check(
        "desktop_ui_preview_guards",
        sw["desktop_ui_preview"]["status"] == "Pass"
        and sw["desktop_ui_preview"]["pageHas429"] is False
        and dt_429["status"] == "Fail"
        and dt_miss["status"] == "Fail",
    )

    # 18. phase1_offline_readiness live pass while readyForPhase1Offline=False
    p1 = sw["phase1_offline_readiness"]
    check(
        "phase1_readiness_honest_false_passthrough",
        p1["status"] == "Pass"
        and p1["readyForPhase1Offline"] is False
        and p1["blockers"] == ["toolchain_missing_clippy", "missing_p0_dep:rusqlite"],
    )

    # 19. phase1_offline_readiness contradictory True with blockers rejected
    p1_bad = validate_phase1_readiness(
        {"schemaVersion": 1, "readyForPhase1Offline": True, "phase1Unlocked": False, "networkUsed": False, "blockers": ["b1"]},
        source="live",
        exit_code=0,
    )
    check("phase1_readiness_contradiction_rejected", p1_bad["status"] == "Fail")

    # 20. phase1_offline_readiness full receipt format normalized cleanly
    p1_full = validate_phase1_readiness(
        {
            "schemaVersion": 1,
            "generatedAtUtc": "2026-12-19T04:20:53Z",
            "readyForPhase1Offline": False,
            "phase1Unlocked": False,
            "networkUsed": False,
            "blockers": ["missing_p0_dep:rusqlite"],
            "dependencies": {
                "cached": [{"name": "tokio"}],
                "missing": [{"name": "rusqlite", "priority": "P0"}, {"name": "quinn", "priority": "P1"}],
                "zeroDepAlternative": [{"name": "zod"}],
                "alternativeCached": [],
            },
            "rustToolchain": {"clippyReady": False, "rustfmtReady": False, "tools": {"rustc": {"version": "1.100"}, "cargo": {"version": "1.100"}, "rust-analyzer": {"runnable": False}}, "cargoDeny": {"path": "/d", "version": "0.22"}},
            "cargoHome": {"crateCount": 514, "multiVersionCrates": [1, 2]},
            "frontendAndNode": {"nodeVersion": "v22.18.0", "typescript": {"tscVersion": "7.0.2"}, "frontend": {"nodeModulesExists": False}, "zeroDepAlternatives": {"ipc_schemas.ts": {"exportedSchemaCount": 23}}},
            "diskUsage": {"repoFs": {"freeGiB": 22.1, "totalGiB": 318.8, "status": "ok"}, "targetPhase0SizeGiB": 9.2},
            "sbom": {"unapprovedCargoCount": 0, "dec014Mpl20Crates": [1, 2, 3, 4, 5]},
        },
        source="receipt",
        receipt_path=Path("/fake/phase1-readiness.json"),
    )
    check(
        "phase1_readiness_full_format_parsed",
        p1_full["status"] == "Pass"
        and p1_full["missingP0"] == ["rusqlite"]
        and p1_full["missingP1"] == ["quinn"]
        and p1_full["dependencyCounts"]["cached"] == 1
        and p1_full["sbomSummary"]["dec014Mpl20Count"] == 5,
    )

    with tempfile.TemporaryDirectory(prefix="gridyard-agg-selftest-") as tmpdir:
        tmp = Path(tmpdir)

        # 21. Missing, corrupt, and non-object JSON receipts fail cleanly
        missing_p = tmp / "nope.json"
        corrupt_p = tmp / "corrupt.json"
        corrupt_p.write_text("{not-json", encoding="utf-8")
        list_p = tmp / "list.json"
        list_p.write_text("[]", encoding="utf-8")
        d1, m1, e1 = load_json_receipt(missing_p)
        d2, m2, e2 = load_json_receipt(corrupt_p)
        d3, m3, e3 = load_json_receipt(list_p)
        r_miss = validate_web_portal_preview_receipt(d1, missing_p, m1, error=e1)
        rep_miss = assemble_report(base_root, base_out, {"core_gates": core_b, **{**sw, "web_portal_preview": r_miss}})
        check(
            "missing_corrupt_non_object_receipts_rejected",
            r_miss["status"] == "Fail"
            and validate_desktop_ui_preview_receipt(d2, corrupt_p, m2, error=e2)["status"] == "Fail"
            and validate_ui_design_system_receipt(d3, list_p, m3, error=e3)["status"] == "Fail"
            and rep_miss["assetsAllPass"] is False
            and rep_miss["exitCode"] == 1,
        )

        # 22. Refuse forbidden output paths and symlinks; allow target/ and external tmp
        fake_repo = tmp / "repo"
        fake_repo.mkdir()
        link_p = tmp / "link.json"
        target_p = tmp / "real.json"
        target_p.write_text("{}", encoding="utf-8")
        link_p.symlink_to(target_p)
        forbidden_cases = [
            fake_repo / "docs/phase0/results/out.json",
            fake_repo / "docs/phase0/workspace/checks/out.json",
            fake_repo / "crates/out.json",
            fake_repo / "apps/out.json",
            fake_repo / "tests/out.json",
            fake_repo / "AGENTS.md",
            link_p,
        ]
        rejected = 0
        for fp in forbidden_cases:
            try:
                validate_output_path(fake_repo, fp)
            except ValueError:
                rejected += 1
        allowed_ok = True
        try:
            validate_output_path(fake_repo, fake_repo / DEFAULT_OUTPUT_REL)
            validate_output_path(fake_repo, tmp / "external-out.json")
        except ValueError:
            allowed_ok = False
        check("refuse_forbidden_output_paths_and_symlinks", rejected == len(forbidden_cases) and allowed_ok, f"{rejected}/{len(forbidden_cases)}")

        # 23. ui-lab default precedence: t008 w4 beats t007 w5; falls back to t007 w5
        w5 = fake_repo / DEFAULT_UI_LAB_CANDIDATES[1]
        w5.parent.mkdir(parents=True)
        w5.write_text("{}", encoding="utf-8")
        pick1 = resolve_ui_lab_receipt_path(fake_repo, None)
        w4 = fake_repo / DEFAULT_UI_LAB_CANDIDATES[0]
        w4.parent.mkdir(parents=True)
        w4.write_text("{}", encoding="utf-8")
        pick2 = resolve_ui_lab_receipt_path(fake_repo, None)
        check("ui_lab_default_path_precedence", pick1 == w5 and pick2 == w4)

        # 24. Atomic write creates valid JSON and leaves no stray .tmp files
        out_atomic = tmp / "sub/out.json"
        atomic_write_json(out_atomic, rep_b)
        loaded = json.loads(out_atomic.read_text(encoding="utf-8"))
        leftovers = [p.name for p in out_atomic.parent.iterdir() if p.name != "out.json"]
        check(
            "atomic_write_clean_json",
            loaded["phase0OverallReady"] is False and loaded["softwareAssetsPass"] is True and leftovers == [],
            str(leftovers),
        )

    passed = sum(1 for _, ok, _ in results if ok)
    failures = [f"{name}: {detail}" for name, ok, detail in results if not ok]
    return passed, len(results), failures


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--self-test", action="store_true", help="Run pure-function self-tests.")
    parser.add_argument("--root", type=Path, default=None, help="Repository root path.")
    parser.add_argument("--output-json", type=Path, default=None, help="Output JSON report path.")
    parser.add_argument("--json", action="store_true", help="Print full JSON report to stdout.")
    parser.add_argument("--ui-lab-result", type=Path, default=None, help="Override ui-design-system result.json path.")
    parser.add_argument("--portal-result", type=Path, default=None, help="Override web-portal-ui-preview result.json path.")
    parser.add_argument("--desktop-result", type=Path, default=None, help="Override desktop-tauri-ui-preview result.json path.")
    parser.add_argument(
        "--phase1-readiness",
        type=Path,
        default=None,
        help="Read existing phase1-readiness.json receipt instead of running auditor live into a temp file.",
    )
    args = parser.parse_args(argv)

    if args.self_test:
        passed, total, failures = run_self_tests()
        print(
            json.dumps(
                {"selfTest": "Pass" if not failures else "Fail", "passed": passed, "total": total, "failures": failures},
                ensure_ascii=False,
            )
        )
        return EXIT_OK if not failures else EXIT_FAIL

    repo_root = (args.root if args.root is not None else default_repo_root()).resolve(strict=True)
    output_path = (
        resolve_user_path(args.output_json, Path.cwd())
        if args.output_json is not None
        else repo_root / DEFAULT_OUTPUT_REL
    )

    try:
        validate_output_path(repo_root, output_path)
    except ValueError as exc:
        print(json.dumps({"error": str(exc), "phase0OverallReady": False, "assetsAllPass": False}, ensure_ascii=False), file=sys.stderr)
        return EXIT_FAIL

    report = collect_all_assets(
        repo_root,
        output_path,
        ui_lab_result=args.ui_lab_result,
        portal_result=args.portal_result,
        desktop_result=args.desktop_result,
        phase1_readiness=args.phase1_readiness,
    )
    atomic_write_json(output_path, report)

    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2))
    else:
        print(format_human_summary(report), end="")
    return int(report["exitCode"])


if __name__ == "__main__":
    raise SystemExit(main())
