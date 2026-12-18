#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Merge NET-01..06 P0-A fragments into a validated survey report and §1.2 Markdown rows."""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
from typing import Any

sys.dont_write_bytecode = True

SCENARIO_IDS = tuple(f"NET-{number:02d}" for number in range(1, 7))


def find_repo_root() -> Path:
    return Path(__file__).resolve().parents[3]


def load_p0a_module(repo_root: Path) -> Any:
    path = repo_root / "docs" / "phase0" / "workspace" / "checks" / "P0-A.py"
    if not path.is_file():
        raise FileNotFoundError(f"missing checker script: {path}")
    module_name = "_gridyard_fieldkit_p0a"
    if module_name in sys.modules:
        return sys.modules[module_name]
    spec = importlib.util.spec_from_file_location(module_name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    spec.loader.exec_module(module)
    return module


def md_cell(text: str) -> str:
    return text.replace("|", "\\|").replace("\r", " ").replace("\n", " ").strip()


def probe_cell(entry: Any, rtt_override: Any = None, *, with_nat: bool = False) -> str:
    if not isinstance(entry, dict):
        return "未测"
    reachable = entry.get("reachable")
    rtt = rtt_override if rtt_override is not None else entry.get("rttMs")
    if reachable is True:
        label = f"应答（{rtt} ms）" if isinstance(rtt, (int, float)) else "应答"
    else:
        label = "未观察到应答（原因未知）"
    if with_nat:
        nat = entry.get("natBehavior")
        suffix = f"NAT：{nat}" if isinstance(nat, str) and nat.strip() else "NAT 未知"
        return f"{label}；{suffix}"
    return label


def render_markdown_rows(scenarios: list[dict[str, Any]]) -> str:
    lines: list[str] = []
    for item in scenarios:
        sid = md_cell(str(item.get("scenario", "")))
        location = md_cell(str(item.get("location") or "待操作员填写"))
        ipv4 = item.get("ipv4Unicast") if isinstance(item.get("ipv4Unicast"), dict) else {}
        ipv4_type = md_cell(str(ipv4.get("addressType") or "未观测"))
        ipv6 = item.get("ipv6Unicast") if isinstance(item.get("ipv6Unicast"), dict) else {}
        trace = item.get("traceroute") if isinstance(item.get("traceroute"), dict) else {}
        ipv6_state = probe_cell(ipv6, item.get("ipv6RttMs"))
        trace_state = md_cell(str(trace.get("state") or "unknown"))
        ipv6_cell = f"{md_cell(str(ipv6.get('addressType') or 'none'))}（{ipv6_state}；traceroute={trace_state}；留域未知）"
        bcast = probe_cell(item.get("udpBroadcastDiscovery"), item.get("broadcastRttMs"))
        mdns = probe_cell(item.get("mdns5353"), item.get("mdnsRttMs"))
        tcp35100 = probe_cell(item.get("tcp35100"), item.get("tcp35100RttMs"))
        tcp443 = probe_cell(item.get("tcp443"), item.get("tcp443RttMs"))
        udp_nat = probe_cell(item.get("udpEchoNat"), item.get("udpEchoRttMs"), with_nat=True)
        r3 = item.get("r3") if isinstance(item.get("r3"), dict) else {}
        obs = (
            f"分类={r3.get('classification', '')}；"
            f"已证事实：{r3.get('facts', '')}；"
            f"可能原因：{r3.get('possibleCauses', '')}；"
            f"未知：{r3.get('unknown', '')}"
        )
        peer_relay = md_cell(str(item.get("peerRelayCandidate") or "未确认"))
        server_perm = md_cell(str(item.get("campusServerPermission") or "未确认"))
        cells = [
            f"**{sid}**",
            location,
            ipv4_type,
            md_cell(ipv6_cell),
            md_cell(bcast),
            md_cell(mdns),
            md_cell(tcp35100),
            md_cell(tcp443),
            md_cell(udp_nat),
            md_cell(obs),
            peer_relay,
            server_perm,
        ]
        lines.append("| " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def merge_fragments(
    input_dir: Path,
    *,
    operator: str | None = None,
    tested_at: str | None = None,
    extra_evidence: list[str] | None = None,
) -> dict[str, Any]:
    if not input_dir.is_dir():
        raise FileNotFoundError(f"input directory does not exist: {input_dir}")
    scenarios: list[dict[str, Any]] = []
    evidence: list[str] = [entry.strip() for entry in (extra_evidence or []) if entry.strip()]
    operators: list[str] = []
    missing: list[str] = []
    for sid in SCENARIO_IDS:
        fragment_path = input_dir / f"{sid}.json"
        if not fragment_path.is_file():
            missing.append(sid)
            continue
        item = json.loads(fragment_path.read_text(encoding="utf-8"))
        if not isinstance(item, dict):
            raise ValueError(f"{fragment_path} must contain a JSON object")
        if item.get("scenario") != sid:
            raise ValueError(f"{fragment_path} scenario mismatch: expected {sid}, got {item.get('scenario')!r}")
        scenarios.append(item)
        item_op = item.get("operator")
        if isinstance(item_op, str) and item_op.strip():
            operators.append(item_op.strip())
        item_ev = item.get("evidence")
        if isinstance(item_ev, list):
            for entry in item_ev:
                if isinstance(entry, str) and entry.strip():
                    evidence.append(entry.strip())
    if missing:
        raise ValueError(f"missing scenario fragment(s): {', '.join(missing)}")
    resolved_operator = operator.strip() if isinstance(operator, str) and operator.strip() else (operators[0] if operators else "")
    resolved_tested_at = tested_at.strip() if isinstance(tested_at, str) and tested_at.strip() else datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    unique_evidence = list(dict.fromkeys(evidence))
    return {
        "operator": resolved_operator,
        "testedAt": resolved_tested_at,
        "evidence": unique_evidence,
        "scenarios": scenarios,
    }


def run_self_test(repo_root: Path) -> int:
    p0a = load_p0a_module(repo_root)
    failures: list[str] = []
    checks: dict[str, Any] = {}

    with tempfile.TemporaryDirectory(prefix="fieldkit-p0a-") as tmp:
        tmp_dir = Path(tmp)
        synthetic_fixture = tmp_dir / "synthetic-source.json"
        p0a.make_synthetic_complete_survey(synthetic_fixture)
        fixture_data = json.loads(synthetic_fixture.read_text(encoding="utf-8"))

        frag_dir = tmp_dir / "fragments"
        frag_dir.mkdir()
        for scenario in fixture_data["scenarios"]:
            scenario["location"] = f"synthetic location {scenario['scenario']}"
            (frag_dir / f"{scenario['scenario']}.json").write_text(
                json.dumps(scenario, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
            )

        merged = merge_fragments(
            frag_dir,
            operator="synthetic parser fixture; not field evidence",
            tested_at="2026-12-19T00:00:00Z",
            extra_evidence=["synthetic-only:merge-selftest"],
        )
        merged_path = tmp_dir / "merged.json"
        merged_path.write_text(json.dumps(merged, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")

        state_syn, problems_syn = p0a.validate_survey(merged_path, allow_synthetic=True)
        checks["syntheticAllowedPass"] = {"state": state_syn, "problems": problems_syn}
        if state_syn != "Pass" or problems_syn:
            failures.append(f"validate_survey(allow_synthetic=True) failed: {state_syn} {problems_syn}")

        state_real, problems_real = p0a.validate_survey(merged_path, allow_synthetic=False)
        checks["syntheticRejectedAsReal"] = {"state": state_real, "problems": problems_real}
        if state_real == "Pass":
            failures.append("validate_survey(allow_synthetic=False) unexpectedly accepted synthetic report")

        markdown = render_markdown_rows(merged["scenarios"])
        md_lines = [line for line in markdown.splitlines() if line.strip()]
        checks["markdownRowCount"] = len(md_lines)
        checks["markdownColumnCounts"] = [line.count(" | ") + 1 for line in md_lines]
        r3_ok = all(all(token in line for token in ("已证事实：", "可能原因：", "未知：")) for line in md_lines)
        checks["markdownR3Separated"] = r3_ok
        if len(md_lines) != 6 or any(count != 12 for count in checks["markdownColumnCounts"]) or not r3_ok:
            failures.append("markdown table output failed 6x12 or R3 separation check")

        # Negative test: missing NET-06.json
        (frag_dir / "NET-06.json").unlink()
        try:
            merge_fragments(frag_dir, operator="synthetic parser fixture", tested_at="2026-12-19T00:00:00Z")
            failures.append("missing NET-06.json was not rejected")
            checks["missingScenarioRejected"] = False
        except ValueError as error:
            checks["missingScenarioRejected"] = True
            checks["missingScenarioError"] = str(error)

        # Negative test: forbidden R3 conclusion
        bad_merged = json.loads(merged_path.read_text(encoding="utf-8"))
        bad_merged["scenarios"][0]["r3"]["facts"] = "确定是AP隔离"
        bad_path = tmp_dir / "bad-r3.json"
        bad_path.write_text(json.dumps(bad_merged, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        bad_state, bad_problems = p0a.validate_survey(bad_path, allow_synthetic=True)
        checks["forbiddenR3Rejected"] = {"state": bad_state, "problems": bad_problems}
        if bad_state == "Pass":
            failures.append("forbidden R3 inference was unexpectedly accepted")

    print(json.dumps({
        "selfTest": "Pass" if not failures else "Fail",
        "checks": checks,
        "failures": failures,
    }, ensure_ascii=False, indent=2))
    return 0 if not failures else 1


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=None, help="Repository root path")
    parser.add_argument("--self-test", action="store_true", help="Run synthetic 6-scenario merge + negative validator tests")
    parser.add_argument("--input-dir", type=Path, default=None, help="Directory containing NET-01.json..NET-06.json")
    parser.add_argument("--operator", type=str, default=None, help="Operator name (defaults to fragment operator)")
    parser.add_argument("--tested-at", type=str, default=None, help="ISO-8601 UTC timestamp")
    parser.add_argument("--evidence", action="append", default=[], help="Top-level evidence entry (repeatable)")
    parser.add_argument("--output-json", type=Path, default=None, help="Destination path for merged JSON report")
    parser.add_argument("--output-md", type=Path, default=None, help="Destination path for §1.2 Markdown table rows")
    parser.add_argument("--allow-synthetic", action="store_true", help="Allow synthetic marker during validation (testing only)")
    args = parser.parse_args()
    repo_root = args.root.resolve() if args.root else find_repo_root()

    try:
        if args.self_test:
            return run_self_test(repo_root)
        if args.input_dir is None or args.output_json is None:
            raise ValueError("--input-dir and --output-json are required unless --self-test is used")
        merged = merge_fragments(
            args.input_dir,
            operator=args.operator,
            tested_at=args.tested_at,
            extra_evidence=args.evidence,
        )
        args.output_json.parent.mkdir(parents=True, exist_ok=True)
        args.output_json.write_text(json.dumps(merged, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        p0a = load_p0a_module(repo_root)
        state, problems = p0a.validate_survey(args.output_json, allow_synthetic=args.allow_synthetic)
        if args.output_md is not None:
            args.output_md.parent.mkdir(parents=True, exist_ok=True)
            args.output_md.write_text(render_markdown_rows(merged["scenarios"]), encoding="utf-8")
        print(json.dumps({
            "validationState": state,
            "problems": problems,
            "outputJson": str(args.output_json.resolve()),
            "outputMd": str(args.output_md.resolve()) if args.output_md else None,
        }, ensure_ascii=False, indent=2))
        return 0 if state == "Pass" and not problems else 2
    except Exception as error:
        print(f"ERROR: {type(error).__name__}: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
