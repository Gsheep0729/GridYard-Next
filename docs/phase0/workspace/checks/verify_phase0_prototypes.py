#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Read-only aggregator for Phase 0 micro-prototype receipts (M1-M10).

Pure Python 3 standard library (safe under `python3 -I`). Reads:
- M1 / M2 / M3a / M3b: latest formal `gate.json` / `result.json` under
  `docs/phase0/results/` (preserving core gate five-state verdicts verbatim).
- M4 - M6: prefers `target/phase0/t004-runs/{m4,m5,m6}/result.json`, falling
  back to `target/phase0/t003-runs/{m4,m5,m6}/result.json` when absent.
- M7: `target/phase0/t003-runs/m7/result.json`.
- M8: `target/phase0/t004-runs/m8/result.json`.
- M9 - M10: prefers `target/phase0/t005-runs/{m9,m10}/result.json`, falling
  back to `target/phase0/t004-runs/{m9,m10}/result.json` when absent.

This tool never modifies any receipt and never mutates or supersedes the
12 core Phase 0 gate verdicts reported by `field-kit/phase0_readiness_dashboard.py`.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from datetime import datetime, timezone
import json
from pathlib import Path
import re
import sys
import tempfile
from typing import Any


EXIT_PASS = 0
EXIT_INCOMPLETE = 10
EXIT_FAIL = 20

VALID_STATES = frozenset({"Pass", "Pivot", "Fail", "Blocked", "NotRun"})
STATE_ORDER = ("Pass", "Pivot", "Fail", "Blocked", "NotRun")

FORMAL_DIR_RE = re.compile(
    r"^(?P<ts>\d{8}T\d{6}(?:\d+)?Z)-(?P<item>P0-(?:M1|M2|M3a|M3b))-(?P<kind>full|independent|attempt-\d+|direct-\d+)(?:-[0-9a-f]+)?$"
)


@dataclass(frozen=True)
class PrototypeSpec:
    proto_id: str
    item: str
    group: str  # "core-gate" | "prototype"
    primary_rel: str | None = None
    fallback_rel: str | None = None
    primary_kind: str = "formal-results"
    fallback_kind: str | None = None


SPECS: tuple[PrototypeSpec, ...] = (
    PrototypeSpec("M1", "P0-M1", "core-gate"),
    PrototypeSpec("M2", "P0-M2", "core-gate"),
    PrototypeSpec("M3a", "P0-M3a", "core-gate"),
    PrototypeSpec("M3b", "P0-M3b", "core-gate"),
    PrototypeSpec(
        "M4",
        "P0-M4",
        "prototype",
        primary_rel="target/phase0/t004-runs/m4/result.json",
        fallback_rel="target/phase0/t003-runs/m4/result.json",
        primary_kind="t004-runs",
        fallback_kind="t003-runs-fallback",
    ),
    PrototypeSpec(
        "M5",
        "P0-M5",
        "prototype",
        primary_rel="target/phase0/t004-runs/m5/result.json",
        fallback_rel="target/phase0/t003-runs/m5/result.json",
        primary_kind="t004-runs",
        fallback_kind="t003-runs-fallback",
    ),
    PrototypeSpec(
        "M6",
        "P0-M6",
        "prototype",
        primary_rel="target/phase0/t004-runs/m6/result.json",
        fallback_rel="target/phase0/t003-runs/m6/result.json",
        primary_kind="t004-runs",
        fallback_kind="t003-runs-fallback",
    ),
    PrototypeSpec(
        "M7",
        "P0-M7",
        "prototype",
        primary_rel="target/phase0/t003-runs/m7/result.json",
        primary_kind="t003-runs",
    ),
    PrototypeSpec(
        "M8",
        "P0-M8",
        "prototype",
        primary_rel="target/phase0/t004-runs/m8/result.json",
        primary_kind="t004-runs",
    ),
    PrototypeSpec(
        "M9",
        "P0-M9",
        "prototype",
        primary_rel="target/phase0/t005-runs/m9/result.json",
        fallback_rel="target/phase0/t004-runs/m9/result.json",
        primary_kind="t005-runs",
        fallback_kind="t004-runs-fallback",
    ),
    PrototypeSpec(
        "M10",
        "P0-M10",
        "prototype",
        primary_rel="target/phase0/t005-runs/m10/result.json",
        fallback_rel="target/phase0/t004-runs/m10/result.json",
        primary_kind="t005-runs",
        fallback_kind="t004-runs-fallback",
    ),
)

CORE_ITEMS: tuple[str, ...] = ("P0-M1", "P0-M2", "P0-M3a", "P0-M3b")


def default_repo_root() -> Path:
    # <repo>/docs/phase0/workspace/checks/verify_phase0_prototypes.py
    return Path(__file__).resolve().parents[4]


def normalize_stamp(raw: str) -> str:
    stem = raw.rstrip("Z")
    if len(stem) == 15:
        return stem + "000000"
    return stem[:21].ljust(21, "0")


def rel_posix(path: Path, root: Path) -> str:
    try:
        return path.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return str(path)


def is_linux_platform(value: Any) -> bool:
    return isinstance(value, str) and value.lower().startswith("linux")


def empty_counts() -> dict[str, int]:
    return {state: 0 for state in STATE_ORDER}


def load_json_object(path: Path, root: Path) -> tuple[dict[str, Any] | None, str | None]:
    try:
        resolved = path.resolve(strict=True)
    except OSError as exc:
        return None, f"unreadable path: {type(exc).__name__}: {exc}"
    if not resolved.is_relative_to(root.resolve()):
        return None, f"path escapes repository root: {path}"
    if not resolved.is_file():
        return None, f"not a regular file: {path}"
    try:
        data = json.loads(resolved.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return None, f"invalid JSON: {type(exc).__name__}: {exc}"
    if not isinstance(data, dict):
        return None, "receipt JSON top-level must be an object"
    return data, None


def scan_formal_results(results_dir: Path, root: Path) -> dict[str, dict[str, Any]]:
    """Return latest formal receipt candidate per core micro-prototype item."""
    latest: dict[str, tuple[tuple[str, str], dict[str, Any]]] = {}
    if not results_dir.is_dir():
        return {}
    for entry in sorted(results_dir.iterdir()):
        if not entry.is_dir():
            continue
        match = FORMAL_DIR_RE.match(entry.name)
        if not match:
            continue
        item_from_dir = match.group("item")
        receipt_path = entry / "gate.json"
        if not receipt_path.is_file() and not receipt_path.is_symlink():
            receipt_path = entry / "result.json"
        if not receipt_path.is_file() and not receipt_path.is_symlink():
            continue

        data, err = load_json_object(receipt_path, root)
        ts_key = (normalize_stamp(match.group("ts")), entry.name)
        if err is not None or data is None:
            candidate = {
                "timestamp": match.group("ts"),
                "path": receipt_path,
                "data": None,
                "parseError": err or "failed to parse receipt",
            }
        else:
            item = data.get("item")
            state = data.get("state")
            metrics = data.get("metrics") if isinstance(data.get("metrics"), dict) else {}
            if item != item_from_dir:
                candidate = {
                    "timestamp": match.group("ts"),
                    "path": receipt_path,
                    "data": data,
                    "parseError": f"item mismatch: expected {item_from_dir!r}, got {item!r}",
                }
            elif state not in VALID_STATES:
                candidate = {
                    "timestamp": match.group("ts"),
                    "path": receipt_path,
                    "data": data,
                    "parseError": f"invalid state: {state!r}",
                }
            elif state == "Blocked" and metrics.get("reason") == "serial-slot-busy":
                # Same rule as phase0_readiness_dashboard.py: never supersede real receipts.
                continue
            else:
                candidate = {
                    "timestamp": match.group("ts"),
                    "path": receipt_path,
                    "data": data,
                    "parseError": None,
                }

        prev = latest.get(item_from_dir)
        if prev is None or ts_key >= prev[0]:
            latest[item_from_dir] = (ts_key, candidate)

    return {item: record for item, (_, record) in latest.items()}


def summarize_subitems_from_mapping(
    mapping: dict[str, Any],
    kind: str,
    *,
    parent_state: str = "Pass",
) -> tuple[dict[str, Any], list[str]]:
    total = 0
    passed = 0
    non_pass: list[str] = []
    failed_subitems: list[str] = []
    invalid_subitems: list[str] = []
    for name, value in sorted(mapping.items()):
        if not isinstance(value, dict):
            continue
        state = value.get("state", value.get("status"))
        if state is None:
            continue
        total += 1
        if state == "Pass":
            passed += 1
        else:
            non_pass.append(f"{name}={state}")
            if state == "Fail":
                failed_subitems.append(f"{kind}.{name} has state='Fail'")
            elif state not in VALID_STATES:
                invalid_subitems.append(f"{kind}.{name} has invalid state={state!r}")
    consistency_errors = list(invalid_subitems)
    if parent_state == "Pass":
        consistency_errors.extend(failed_subitems)
    return {"kind": kind, "total": total, "pass": passed, "nonPass": non_pass}, consistency_errors


def summarize_subitems_from_list(
    items: list[Any],
    kind: str,
    *,
    parent_state: str = "Pass",
) -> tuple[dict[str, Any], list[str]]:
    total = 0
    passed = 0
    non_pass: list[str] = []
    failed_subitems: list[str] = []
    invalid_subitems: list[str] = []
    for idx, value in enumerate(items):
        if not isinstance(value, dict):
            continue
        state = value.get("state", value.get("status"))
        if state is None:
            continue
        label = value.get("name") or value.get("id") or value.get("scenario") or value.get("case") or value.get("step") or f"#{idx}"
        total += 1
        if state == "Pass":
            passed += 1
        else:
            non_pass.append(f"{label}={state}")
            if state == "Fail":
                failed_subitems.append(f"{kind}[{label}] has state='Fail'")
            elif state not in VALID_STATES:
                invalid_subitems.append(f"{kind}[{label}] has invalid state={state!r}")
    consistency_errors = list(invalid_subitems)
    if parent_state == "Pass":
        consistency_errors.extend(failed_subitems)
    return {"kind": kind, "total": total, "pass": passed, "nonPass": non_pass}, consistency_errors


def extract_details(spec: PrototypeSpec, data: dict[str, Any]) -> tuple[dict[str, Any] | None, list[str], dict[str, Any]]:
    """Extract subitem summary, internal consistency errors, and core metadata."""
    metrics = data.get("metrics") if isinstance(data.get("metrics"), dict) else {}
    consistency_errors: list[str] = []
    subitems: dict[str, Any] | None = None
    extra: dict[str, Any] = {}

    parent_state = str(data.get("state", ""))
    if spec.item in {"P0-M1", "P0-M2"}:
        failures = metrics.get("failures")
        if isinstance(failures, list) and failures:
            consistency_errors.append(f"metrics.failures non-empty ({len(failures)})")
        iv = metrics.get("independentValidation")
        if isinstance(iv, list):
            subitems, iv_errs = summarize_subitems_from_list(iv, "independentValidation", parent_state=parent_state)
            consistency_errors.extend(iv_errs)
        if spec.item == "P0-M2":
            three_plat = metrics.get("threePlatformGate")
            if isinstance(three_plat, str):
                extra["threePlatformGate"] = three_plat
            plat_results = metrics.get("platformResults")
            if isinstance(plat_results, dict):
                normalized_plat: dict[str, Any] = {}
                for plat_name, plat_info in sorted(plat_results.items()):
                    if isinstance(plat_info, dict):
                        plat_state = plat_info.get("state")
                        entry_info: dict[str, Any] = {"state": plat_state}
                        if "reason" in plat_info:
                            entry_info["reason"] = plat_info["reason"]
                        if "scope" in plat_info:
                            entry_info["scope"] = plat_info["scope"]
                        normalized_plat[plat_name] = entry_info
                        if plat_state not in VALID_STATES:
                            consistency_errors.append(f"platformResults.{plat_name} has invalid state={plat_state!r}")
                        elif plat_state == "Fail" and parent_state == "Pass":
                            consistency_errors.append(f"platformResults.{plat_name} has state='Fail'")
                extra["platformResults"] = normalized_plat
            counts = metrics.get("independentlyVerifiedCounts")
            if isinstance(counts, dict):
                extra["independentlyVerifiedCounts"] = counts

    elif spec.item == "P0-M3a":
        checks: dict[str, Any] = {}
        for key in ("tlsHolCheck", "defaultRefused", "rotated", "unconfirmedRefused", "closedRefused"):
            if key in metrics:
                checks[key] = metrics[key]
        if metrics.get("tlsHolCheck") == "Fail":
            consistency_errors.append("metrics.tlsHolCheck='Fail'")
        if isinstance(metrics.get("requests"), list):
            checks["requestCount"] = len(metrics["requests"])
        if isinstance(metrics.get("build"), dict):
            build_exit = metrics["build"].get("exitCode")
            checks["buildExitCode"] = build_exit
            if build_exit not in (None, 0):
                consistency_errors.append(f"metrics.build.exitCode={build_exit!r}")
        for phase in ("full", "cut"):
            phase_obj = metrics.get(phase)
            if isinstance(phase_obj, dict):
                phase_exit = phase_obj.get("exitCode")
                checks[f"{phase}ExitCode"] = phase_exit
                if phase_exit not in (None, 0):
                    consistency_errors.append(f"metrics.{phase}.exitCode={phase_exit!r}")
        if isinstance(metrics.get("cut"), dict) and "cleanupMs" in metrics["cut"]:
            checks["cutCleanupMs"] = metrics["cut"]["cleanupMs"]
        if checks:
            subitems = {"kind": "m3a-checks", "details": checks}

    elif spec.item == "P0-M3b":
        build_obj = metrics.get("build")
        if isinstance(build_obj, dict):
            build_exit = build_obj.get("exitCode")
            extra["buildExitCode"] = build_exit
            if build_exit not in (None, 0):
                consistency_errors.append(f"metrics.build.exitCode={build_exit!r}")
        total = 0
        passed = 0
        non_pass: list[str] = []
        for key, value in sorted(metrics.items()):
            if key == "build" or not isinstance(value, dict):
                continue
            if "exitCode" not in value and "byteEqual" not in value:
                continue
            total += 1
            exit_ok = value.get("exitCode") == 0
            byte_ok = value.get("byteEqual") is True
            if exit_ok and byte_ok:
                passed += 1
            else:
                reason = f"exit={value.get('exitCode')},byteEqual={value.get('byteEqual')}"
                non_pass.append(f"{key}({reason})")
                consistency_errors.append(f"metrics.{key} failed ({reason})")
        if total > 0:
            subitems = {"kind": "m3b-cases", "total": total, "pass": passed, "nonPass": non_pass}

    else:
        build_obj = data.get("build")
        if isinstance(build_obj, dict):
            build_exit = build_obj.get("exitCode")
            extra["buildExitCode"] = build_exit
            if build_exit not in (None, 0):
                consistency_errors.append(f"build.exitCode={build_exit!r}")
        for key in ("scenarios", "cases", "checks", "tests", "steps"):
            container = data.get(key)
            if isinstance(container, dict):
                cand, errs = summarize_subitems_from_mapping(container, key, parent_state=parent_state)
                if cand["total"] > 0:
                    subitems = cand
                    consistency_errors.extend(errs)
                    break
            elif isinstance(container, list):
                cand, errs = summarize_subitems_from_list(container, key, parent_state=parent_state)
                if cand["total"] > 0:
                    subitems = cand
                    consistency_errors.extend(errs)
                    break

    return subitems, consistency_errors, extra


def build_missing_entry(spec: PrototypeSpec, missing_reason: str, source_kind: str = "missing") -> dict[str, Any]:
    return {
        "id": spec.proto_id,
        "item": spec.item,
        "group": spec.group,
        "present": False,
        "sourceKind": source_kind,
        "sourcePath": None,
        "fallbackUsed": False,
        "timestamp": None,
        "platform": None,
        "state": "NotRun",
        "coreGateState": "NotRun" if spec.group == "core-gate" else None,
        "linuxPrototypeState": "NotRun",
        "effectiveStatus": "NotRun",
        "subitems": None,
        "notCovered": [],
        "parseError": None,
        "consistencyErrors": [],
        "missingReason": missing_reason,
    }


def build_parsed_entry(
    spec: PrototypeSpec,
    *,
    source_kind: str,
    source_path: Path,
    root: Path,
    fallback_used: bool,
    timestamp: str | None,
    data: dict[str, Any] | None,
    parse_error: str | None,
) -> dict[str, Any]:
    rel = rel_posix(source_path, root)
    if parse_error is not None or data is None:
        return {
            "id": spec.proto_id,
            "item": spec.item,
            "group": spec.group,
            "present": True,
            "sourceKind": source_kind,
            "sourcePath": rel,
            "fallbackUsed": fallback_used,
            "timestamp": timestamp,
            "platform": data.get("platform") if isinstance(data, dict) else None,
            "state": "Fail",
            "coreGateState": "Fail" if spec.group == "core-gate" else None,
            "linuxPrototypeState": "Fail",
            "effectiveStatus": "Fail",
            "subitems": None,
            "notCovered": [],
            "parseError": parse_error or "receipt could not be parsed",
            "consistencyErrors": [],
            "missingReason": None,
        }

    raw_state = data["state"]
    platform_val = data.get("platform")
    subitems, consistency_errors, extra = extract_details(spec, data)

    # Preserve exact core gate state for M1/M2/M3a/M3b.
    core_gate_state = raw_state if spec.group == "core-gate" else None

    # Derive Linux-local prototype state honestly from platformResults when present (M2).
    linux_state: str | None
    if spec.item == "P0-M2":
        plat_results = extra.get("platformResults")
        linux_info = plat_results.get("linux") if isinstance(plat_results, dict) else None
        cand_linux = linux_info.get("state") if isinstance(linux_info, dict) else None
        linux_state = cand_linux if cand_linux in VALID_STATES else None
    elif is_linux_platform(platform_val):
        linux_state = raw_state
    else:
        linux_state = None

    if consistency_errors or raw_state == "Fail" or linux_state == "Fail":
        effective = "Fail"
    elif raw_state == "Pass":
        effective = "Pass"
    elif spec.item == "P0-M2" and raw_state == "Blocked" and linux_state == "Pass":
        # M2 core gate remains honestly Blocked until Windows/macOS real-device reports arrive;
        # the Linux micro-prototype itself is verified Pass.
        effective = "Pass"
    else:
        effective = raw_state

    not_covered_raw = data.get("notCovered")
    not_covered = [str(item) for item in not_covered_raw] if isinstance(not_covered_raw, list) else []

    if timestamp is None:
        for ts_key in ("timestamp", "generatedAt", "endedAt"):
            ts_val = data.get(ts_key)
            if isinstance(ts_val, str) and ts_val:
                timestamp = ts_val
                break

    entry: dict[str, Any] = {
        "id": spec.proto_id,
        "item": spec.item,
        "group": spec.group,
        "present": True,
        "sourceKind": source_kind,
        "sourcePath": rel,
        "fallbackUsed": fallback_used,
        "timestamp": timestamp,
        "platform": platform_val,
        "state": raw_state,
        "coreGateState": core_gate_state,
        "linuxPrototypeState": linux_state,
        "effectiveStatus": effective,
        "subitems": subitems,
        "notCovered": not_covered,
        "parseError": None,
        "consistencyErrors": consistency_errors,
        "missingReason": None,
    }
    entry.update(extra)
    return entry


def evaluate_matrix(root: Path) -> dict[str, Any]:
    root = root.resolve()
    results_dir = root / "docs/phase0/results"
    formal_map = scan_formal_results(results_dir, root)

    entries: list[dict[str, Any]] = []
    for spec in SPECS:
        if spec.group == "core-gate":
            found = formal_map.get(spec.item)
            if found is None:
                entries.append(
                    build_missing_entry(
                        spec,
                        f"no formal receipt for {spec.item} under docs/phase0/results/",
                    )
                )
            else:
                entries.append(
                    build_parsed_entry(
                        spec,
                        source_kind=spec.primary_kind,
                        source_path=found["path"],
                        root=root,
                        fallback_used=False,
                        timestamp=found["timestamp"],
                        data=found["data"],
                        parse_error=found["parseError"],
                    )
                )
            continue

        assert spec.primary_rel is not None
        primary_path = root / spec.primary_rel
        fallback_path = (root / spec.fallback_rel) if spec.fallback_rel else None

        chosen_path: Path | None = None
        chosen_kind = "missing"
        fallback_used = False
        # Only fall back when the primary file does not exist (never mask a broken t004 receipt).
        if primary_path.is_file() or primary_path.is_symlink():
            chosen_path = primary_path
            chosen_kind = spec.primary_kind
        elif fallback_path is not None and (fallback_path.is_file() or fallback_path.is_symlink()):
            chosen_path = fallback_path
            chosen_kind = spec.fallback_kind or "fallback"
            fallback_used = True

        if chosen_path is None:
            reason = f"missing {spec.primary_rel}"
            if spec.fallback_rel:
                reason += f" (and fallback {spec.fallback_rel})"
            entries.append(build_missing_entry(spec, reason))
            continue

        data, err = load_json_object(chosen_path, root)
        if err is None and data is not None:
            if data.get("item") != spec.item:
                err = f"item mismatch: expected {spec.item!r}, got {data.get('item')!r}"
            elif data.get("state") not in VALID_STATES:
                err = f"invalid state: {data.get('state')!r}"

        entries.append(
            build_parsed_entry(
                spec,
                source_kind=chosen_kind,
                source_path=chosen_path,
                root=root,
                fallback_used=fallback_used,
                timestamp=None,
                data=data,
                parse_error=err,
            )
        )

    raw_counts = empty_counts()
    linux_counts = empty_counts()
    core_raw_counts = empty_counts()

    missing_items: list[str] = []
    fallback_items: list[str] = []
    failed_items: list[str] = []
    incomplete_items: list[str] = []
    parse_error_items: list[str] = []
    consistency_error_items: list[str] = []
    blocked_core_gates: list[str] = []
    core_notes: list[str] = []

    for entry in entries:
        item_id = entry["id"]
        raw_state = entry["state"]
        if raw_state in raw_counts:
            raw_counts[raw_state] += 1
        linux_state = entry["linuxPrototypeState"]
        if linux_state in linux_counts:
            linux_counts[linux_state] += 1
        if entry["group"] == "core-gate":
            if raw_state in core_raw_counts:
                core_raw_counts[raw_state] += 1
            if raw_state != "Pass":
                if raw_state == "Blocked":
                    blocked_core_gates.append(item_id)
                plat_results = entry.get("platformResults")
                if isinstance(plat_results, dict):
                    pending = [
                        f"{plat}={info.get('state')}"
                        for plat, info in plat_results.items()
                        if info.get("state") != "Pass"
                    ]
                    linux_label = plat_results.get("linux", {}).get("state")
                    core_notes.append(
                        f"{item_id} remains {raw_state} at core gate (linux={linux_label}; pending: {', '.join(pending) or 'none'})."
                    )
                else:
                    core_notes.append(f"{item_id} core gate state is {raw_state}.")

        if not entry["present"]:
            missing_items.append(item_id)
        if entry["fallbackUsed"]:
            fallback_items.append(item_id)
        if entry["parseError"] is not None:
            parse_error_items.append(item_id)
        if entry["consistencyErrors"]:
            consistency_error_items.append(item_id)

        eff = entry["effectiveStatus"]
        if eff == "Fail":
            failed_items.append(item_id)
        elif eff != "Pass":
            incomplete_items.append(item_id)

    if failed_items:
        matrix_verdict = "Fail"
        exit_code = EXIT_FAIL
    elif incomplete_items:
        matrix_verdict = "Incomplete"
        exit_code = EXIT_INCOMPLETE
    else:
        matrix_verdict = "Pass"
        exit_code = EXIT_PASS

    core_note = (
        " ".join(core_notes)
        if core_notes
        else "All 4 core micro-prototype gates (M1, M2, M3a, M3b) are Pass."
    )

    return {
        "schemaVersion": 1,
        "tool": "verify_phase0_prototypes.py",
        "generatedAt": datetime.now(timezone.utc).isoformat(),
        "root": str(root),
        "scope": (
            "Read-only aggregation of Phase 0 micro-prototype receipts "
            "(M1-M10; M3 split into M3a/M3b). Does not modify or supersede the "
            "12 core Phase 0 gate verdicts in field-kit/phase0_readiness_dashboard.py."
        ),
        "coreTwelveGatesMutated": False,
        "matrixVerdict": matrix_verdict,
        "exitCode": exit_code,
        "exitCodeContract": {
            str(EXIT_PASS): (
                "All 11 entries (M1-M10, M3a/M3b split) present with effective Linux prototype Pass "
                "and zero Fail/parse/consistency errors (M2 coreGateState may stay Blocked pending "
                "Windows/macOS real-device reports)."
            ),
            str(EXIT_INCOMPLETE): (
                "No Fail/parse/consistency errors, but at least one receipt is missing, NotRun, "
                "Pivot, or Blocked without verified Linux Pass."
            ),
            str(EXIT_FAIL): (
                "At least one receipt has Fail (raw or Linux), corrupt/invalid JSON or schema, "
                "or an internal consistency error."
            ),
        },
        "summary": {
            "totalEntries": len(entries),
            "presentCount": len(entries) - len(missing_items),
            "missingCount": len(missing_items),
            "missingItems": missing_items,
            "fallbackCount": len(fallback_items),
            "fallbackItems": fallback_items,
            "failedItems": failed_items,
            "incompleteItems": incomplete_items,
            "parseErrorItems": parse_error_items,
            "consistencyErrorItems": consistency_error_items,
            "blockedCoreGates": blocked_core_gates,
            "rawStateCounts": raw_counts,
            "linuxPrototypeStateCounts": linux_counts,
            "coreGateSubsetSummary": {
                "items": [spec.proto_id for spec in SPECS if spec.group == "core-gate"],
                "rawStateCounts": core_raw_counts,
                "note": core_note,
            },
        },
        "entries": entries,
    }


def format_text(report: dict[str, Any]) -> str:
    summary = report["summary"]
    lines = [
        f"Phase 0 Prototype Matrix: {report['matrixVerdict']} (exit={report['exitCode']})",
        (
            f"Present: {summary['presentCount']}/{summary['totalEntries']} | "
            f"Fallback: {summary['fallbackCount']} | "
            f"Missing: {summary['missingCount']} | "
            f"Failed: {len(summary['failedItems'])} | "
            f"BlockedCore: {', '.join(summary['blockedCoreGates']) or 'none'}"
        ),
        f"Core 12 gates mutated: {report['coreTwelveGatesMutated']} ({summary['coreGateSubsetSummary']['note']})",
        "",
        f"{'ID':<4} {'Item':<7} {'Raw':<8} {'Linux':<8} {'Eff':<8} {'Source':<20} {'Path / Reason'}",
        "-" * 96,
    ]
    for entry in report["entries"]:
        linux_str = entry["linuxPrototypeState"] or "-"
        detail = entry["sourcePath"] or entry["missingReason"] or ""
        if entry["parseError"]:
            detail = f"{detail} [parseError: {entry['parseError']}]"
        elif entry["consistencyErrors"]:
            detail = f"{detail} [consistency: {'; '.join(entry['consistencyErrors'])}]"
        lines.append(
            f"{entry['id']:<4} {entry['item']:<7} {entry['state']:<8} {linux_str:<8} "
            f"{entry['effectiveStatus']:<8} {entry['sourceKind']:<20} {detail}"
        )
    return "\n".join(lines) + "\n"


def _write_json(path: Path, payload: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def _seed_core_receipts(root: Path, *, m2_linux_state: str = "Pass") -> None:
    results = root / "docs/phase0/results"
    _write_json(
        results / "20261213T041027746969Z-P0-M1-independent-790f834a2c90/result.json",
        {
            "item": "P0-M1",
            "state": "Pass",
            "platform": "linux/x86_64",
            "metrics": {
                "independentValidation": [{"name": "check-1", "state": "Pass"}],
                "failures": [],
            },
            "notCovered": ["loopback-only"],
        },
    )
    # Older P0-M3a Fail that must be superseded by newer Pass, which must NOT be superseded by serial-slot-busy.
    _write_json(
        results / "20261217T010000Z-P0-M3a-attempt-1-aaaa/gate.json",
        {
            "item": "P0-M3a",
            "state": "Fail",
            "platform": "linux/x86_64",
            "metrics": {},
        },
    )
    _write_json(
        results / "20261218T170454817973Z-P0-M3a-attempt-3-a6f9c0115705/gate.json",
        {
            "item": "P0-M3a",
            "state": "Pass",
            "platform": "linux/x86_64",
            "metrics": {
                "tlsHolCheck": "Pass",
                "defaultRefused": True,
                "full": {"exitCode": 0},
                "cut": {"exitCode": 0, "cleanupMs": 1.28},
                "requests": [["health", 200, 1]],
            },
        },
    )
    _write_json(
        results / "20261219T000000Z-P0-M3a-attempt-4-bbbb/gate.json",
        {
            "item": "P0-M3a",
            "state": "Blocked",
            "platform": "linux/x86_64",
            "metrics": {"reason": "serial-slot-busy"},
        },
    )
    _write_json(
        results / "20261218T184051898835Z-P0-M3b-attempt-3-5a51a8f457c4/gate.json",
        {
            "item": "P0-M3b",
            "state": "Pass",
            "platform": "linux/x86_64",
            "metrics": {
                "build": {"exitCode": 0},
                "same": {"exitCode": 0, "byteEqual": True},
            },
        },
    )
    _write_json(
        results / "20261218T142157980022Z-P0-M2-attempt-3-d84ba3afa54a/gate.json",
        {
            "item": "P0-M2",
            "state": "Blocked",
            "platform": "linux/x86_64",
            "metrics": {
                "threePlatformGate": "Blocked",
                "failures": [],
                "independentValidation": [{"name": "linux-race", "state": "Pass"}],
                "platformResults": {
                    "linux": {"state": m2_linux_state, "scope": "full linux"},
                    "windows": {"state": "Blocked", "reason": "missing real-device report"},
                    "macos": {"state": "Blocked", "reason": "missing real-device report"},
                },
            },
            "notCovered": ["windows/macos real-device"],
        },
    )


def _seed_proto_receipt(root: Path, rel: str, item: str, state: str = "Pass", scenarios: dict[str, Any] | None = None) -> None:
    payload: dict[str, Any] = {
        "item": item,
        "state": state,
        "platform": "linux/x86_64",
        "build": {"exitCode": 0},
        "notCovered": [],
    }
    if item == "P0-M7":
        payload["cases"] = scenarios or {"same": {"state": "Pass"}}
    else:
        payload["scenarios"] = scenarios or {"s1": {"state": state if state != "NotRun" else "NotRun"}}
    _write_json(root / rel, payload)


def run_self_test() -> dict[str, Any]:
    cases_checked: list[str] = []

    def expect(cond: bool, msg: str) -> None:
        if not cond:
            raise AssertionError(msg)

    # Case 1: All green (t004 overrides t003 for M4-M6; M2 stays coreGateState=Blocked with linux=Pass).
    with tempfile.TemporaryDirectory(prefix="p0-matrix-green-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
            _seed_proto_receipt(root, f"target/phase0/t004-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        _seed_proto_receipt(root, "target/phase0/t003-runs/m7/result.json", "P0-M7", "Pass")
        for num in (8, 9, 10):
            _seed_proto_receipt(root, f"target/phase0/t004-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        for num in (9, 10):
            _seed_proto_receipt(root, f"target/phase0/t005-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        report = evaluate_matrix(root)
        by_id = {e["id"]: e for e in report["entries"]}
        expect(report["exitCode"] == EXIT_PASS, f"all_green exit={report['exitCode']}")
        expect(report["matrixVerdict"] == "Pass", f"all_green verdict={report['matrixVerdict']}")
        expect(report["coreTwelveGatesMutated"] is False, "coreTwelveGatesMutated must be False")
        expect(report["summary"]["presentCount"] == 11, "all_green presentCount != 11")
        expect(report["summary"]["fallbackCount"] == 0, "all_green fallbackCount != 0")
        expect(report["summary"]["blockedCoreGates"] == ["M2"], "all_green blockedCoreGates != ['M2']")
        expect(by_id["M2"]["state"] == "Blocked", "M2 raw state must remain Blocked")
        expect(by_id["M2"]["coreGateState"] == "Blocked", "M2 coreGateState must remain Blocked")
        expect(by_id["M2"]["linuxPrototypeState"] == "Pass", "M2 linuxPrototypeState must be Pass")
        expect(by_id["M3a"]["state"] == "Pass", "M3a must ignore older Fail and newer serial-slot-busy")
        expect(by_id["M4"]["sourceKind"] == "t004-runs", "M4 must prefer t004-runs")
        expect(by_id["M9"]["sourceKind"] == "t005-runs", "M9 must prefer t005-runs")
        expect(by_id["M10"]["sourceKind"] == "t005-runs", "M10 must prefer t005-runs")
        cases_checked.append("all_green_with_m2_blocked_linux_pass_and_serial_busy_skip")

    # Case 2: All green with M4-M6 fallback to t003-runs and M9-M10 fallback to t004-runs.
    with tempfile.TemporaryDirectory(prefix="p0-matrix-fb-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        for num in (8, 9, 10):
            _seed_proto_receipt(root, f"target/phase0/t004-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        report = evaluate_matrix(root)
        by_id = {e["id"]: e for e in report["entries"]}
        expect(report["exitCode"] == EXIT_PASS, f"fallback exit={report['exitCode']}")
        expect(report["summary"]["fallbackItems"] == ["M4", "M5", "M6", "M9", "M10"], f"fallbackItems={report['summary']['fallbackItems']}")
        expect(by_id["M4"]["sourceKind"] == "t003-runs-fallback", "M4 sourceKind mismatch")
        expect(by_id["M4"]["fallbackUsed"] is True, "M4 fallbackUsed must be True")
        expect(by_id["M9"]["sourceKind"] == "t004-runs-fallback", "M9 sourceKind mismatch")
        expect(by_id["M9"]["fallbackUsed"] is True, "M9 fallbackUsed must be True")
        cases_checked.append("all_green_with_m4_m6_and_m9_m10_fallback")

    # Case 3: Missing receipts (M8-M10 missing -> exit 10).
    with tempfile.TemporaryDirectory(prefix="p0-matrix-miss-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        report = evaluate_matrix(root)
        by_id = {e["id"]: e for e in report["entries"]}
        expect(report["exitCode"] == EXIT_INCOMPLETE, f"missing exit={report['exitCode']}")
        expect(report["matrixVerdict"] == "Incomplete", f"missing verdict={report['matrixVerdict']}")
        expect(report["summary"]["missingItems"] == ["M8", "M9", "M10"], f"missingItems={report['summary']['missingItems']}")
        expect(by_id["M8"]["state"] == "NotRun", "M8 must be NotRun when missing")
        cases_checked.append("missing_receipts_exit_10")

    # Case 4: Has Fail (M9 Fail -> exit 20).
    with tempfile.TemporaryDirectory(prefix="p0-matrix-fail-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m8/result.json", "P0-M8", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m9/result.json", "P0-M9", "Fail")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m10/result.json", "P0-M10", "Pass")
        report = evaluate_matrix(root)
        expect(report["exitCode"] == EXIT_FAIL, f"fail exit={report['exitCode']}")
        expect(report["matrixVerdict"] == "Fail", f"fail verdict={report['matrixVerdict']}")
        expect(report["summary"]["failedItems"] == ["M9"], f"failedItems={report['summary']['failedItems']}")
        expect(report["summary"]["rawStateCounts"]["Fail"] == 1, "raw Fail count != 1")
        expect(report["summary"]["consistencyErrorItems"] == [], f"honest Fail must not trigger consistency error: {report['summary']['consistencyErrorItems']}")
        cases_checked.append("has_fail_exit_20")

    # Case 5: Corrupt primary t004-runs/m4/result.json must NOT silently fall back to t003-runs.
    with tempfile.TemporaryDirectory(prefix="p0-matrix-corrupt-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        for num in (8, 9, 10):
            _seed_proto_receipt(root, f"target/phase0/t004-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        bad = root / "target/phase0/t004-runs/m4/result.json"
        bad.parent.mkdir(parents=True, exist_ok=True)
        bad.write_text("{corrupt", encoding="utf-8")
        report = evaluate_matrix(root)
        by_id = {e["id"]: e for e in report["entries"]}
        expect(report["exitCode"] == EXIT_FAIL, f"corrupt exit={report['exitCode']}")
        expect(by_id["M4"]["sourceKind"] == "t004-runs", "corrupt M4 must not fall back")
        expect(by_id["M4"]["parseError"] is not None, "corrupt M4 must record parseError")
        expect(report["summary"]["parseErrorItems"] == ["M4"], "parseErrorItems != ['M4']")
        cases_checked.append("corrupt_t004_no_silent_fallback")

    # Case 6: Subitem Fail contradicting top-level Pass must be caught.
    with tempfile.TemporaryDirectory(prefix="p0-matrix-consistency-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        _seed_proto_receipt(
            root,
            "target/phase0/t004-runs/m8/result.json",
            "P0-M8",
            "Pass",
            scenarios={"ok": {"state": "Pass"}, "bad": {"state": "Fail"}},
        )
        _seed_proto_receipt(root, "target/phase0/t004-runs/m9/result.json", "P0-M9", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m10/result.json", "P0-M10", "Pass")
        report = evaluate_matrix(root)
        expect(report["exitCode"] == EXIT_FAIL, f"consistency exit={report['exitCode']}")
        expect(report["summary"]["consistencyErrorItems"] == ["M8"], "consistencyErrorItems != ['M8']")
        cases_checked.append("subitem_fail_consistency_caught")

    # Case 7: M2 Blocked with Linux also Blocked must return Incomplete (10), not Pass (0).
    with tempfile.TemporaryDirectory(prefix="p0-matrix-m2blk-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Blocked")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        for num in (8, 9, 10):
            _seed_proto_receipt(root, f"target/phase0/t004-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        report = evaluate_matrix(root)
        expect(report["exitCode"] == EXIT_INCOMPLETE, f"m2_linux_blocked exit={report['exitCode']}")
        expect(report["summary"]["incompleteItems"] == ["M2"], f"incompleteItems={report['summary']['incompleteItems']}")
        cases_checked.append("m2_linux_blocked_not_masked")

    # Case 8: Parent Fail + subitem Fail (mapping) must NOT report consistencyErrorItems.
    with tempfile.TemporaryDirectory(prefix="p0-matrix-honest-fail-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m8/result.json", "P0-M8", "Pass")
        _write_json(
            root / "target/phase0/t004-runs/m9/result.json",
            {
                "item": "P0-M9",
                "state": "Fail",
                "platform": "linux/x86_64",
                "build": {"exitCode": 0},
                "cases": {"ok": {"state": "Pass"}, "bad": {"state": "Fail"}},
                "notCovered": [],
            },
        )
        _seed_proto_receipt(root, "target/phase0/t004-runs/m10/result.json", "P0-M10", "Pass")
        report = evaluate_matrix(root)
        expect(report["exitCode"] == EXIT_FAIL, f"honest_fail exit={report['exitCode']}")
        expect(report["summary"]["consistencyErrorItems"] == [], f"consistencyErrorItems={report['summary']['consistencyErrorItems']}")
        expect(report["summary"]["failedItems"] == ["M9"], f"failedItems={report['summary']['failedItems']}")
        expect(report["summary"]["rawStateCounts"]["Fail"] == 1, "raw Fail count != 1")
        cases_checked.append("parent_fail_subitem_fail_no_consistency_error")

    # Case 9: List subitems bidirectional (Fail+Fail clean; Pass+Fail flagged; invalid enum always flagged).
    with tempfile.TemporaryDirectory(prefix="p0-matrix-list-bidir-") as tmp:
        root = Path(tmp)
        _seed_core_receipts(root, m2_linux_state="Pass")
        for num in (4, 5, 6, 7):
            _seed_proto_receipt(root, f"target/phase0/t003-runs/m{num}/result.json", f"P0-M{num}", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m8/result.json", "P0-M8", "Pass")
        _seed_proto_receipt(root, "target/phase0/t004-runs/m9/result.json", "P0-M9", "Pass")
        _write_json(
            root / "target/phase0/t004-runs/m10/result.json",
            {
                "item": "P0-M10",
                "state": "Fail",
                "platform": "linux/x86_64",
                "steps": [{"step": "s1", "state": "Pass"}, {"step": "s2", "state": "Fail"}],
            },
        )
        rep_fail = evaluate_matrix(root)
        expect(rep_fail["exitCode"] == EXIT_FAIL and rep_fail["summary"]["consistencyErrorItems"] == [], "list Fail+Fail must not flag consistency")
        _write_json(
            root / "target/phase0/t004-runs/m10/result.json",
            {
                "item": "P0-M10",
                "state": "Pass",
                "platform": "linux/x86_64",
                "steps": [{"step": "s1", "state": "Pass"}, {"step": "s2", "state": "Fail"}],
            },
        )
        rep_conflict = evaluate_matrix(root)
        expect(rep_conflict["exitCode"] == EXIT_FAIL and rep_conflict["summary"]["consistencyErrorItems"] == ["M10"], "list Pass+Fail must flag consistency")
        _write_json(
            root / "target/phase0/t004-runs/m10/result.json",
            {
                "item": "P0-M10",
                "state": "Fail",
                "platform": "linux/x86_64",
                "steps": [{"step": "s1", "state": "Bogus"}],
            },
        )
        rep_invalid = evaluate_matrix(root)
        expect(rep_invalid["exitCode"] == EXIT_FAIL and rep_invalid["summary"]["consistencyErrorItems"] == ["M10"], "invalid subitem enum must always flag consistency")
        cases_checked.append("list_subitems_bidirectional_and_invalid_enum")

    return {"selfTest": "Pass", "cases": cases_checked, "caseCount": len(cases_checked)}


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Read-only aggregator for Phase 0 micro-prototype receipts (M1-M10; M3a/M3b split)."
    )
    parser.add_argument(
        "--root",
        type=Path,
        default=None,
        help="Repository root directory (default: inferred from script location).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Emit strictly valid JSON to stdout.",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run isolated synthetic tests (all-green, fallback, missing, fail, corrupt, consistency, M2-linux-blocked).",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.self_test:
        result = run_self_test()
        if args.json:
            print(json.dumps(result, ensure_ascii=False, indent=2, sort_keys=True))
        else:
            print(f"verify_phase0_prototypes self-test: {result['selfTest']} ({result['caseCount']} cases)")
            for name in result["cases"]:
                print(f"  - PASS {name}")
        return EXIT_PASS

    root = args.root if args.root is not None else default_repo_root()
    report = evaluate_matrix(root)
    if args.json:
        print(json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True))
    else:
        sys.stdout.write(format_text(report))
    return int(report["exitCode"])


if __name__ == "__main__":
    raise SystemExit(main())
