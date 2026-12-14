#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""固定 Phase 0 门禁入口；只委托独立 checks，不写验收或更新 STATUS。"""

from __future__ import annotations

import argparse
import importlib.util
import json
import os
from pathlib import Path
import sys
import time

sys.dont_write_bytecode = True
TOOLS = Path(__file__).resolve().parent
ITEMS = ("P0-SETUP", "P0-M1", "P0-M2", "P0-M3a", "P0-M3b", "P0-B5", "P0-B1", "P0-B4")
EXIT_CODES = {"Pass": 0, "Blocked": 10, "Fail": 20, "Pivot": 30}
PIVOT_CRITERIA = ("linux-ime", "linux-webkit-dnd-package", "linux-2-3-day-window")


def load_receipt():
    key = "_gridyard_phase0_receipt"
    if key not in sys.modules:
        spec = importlib.util.spec_from_file_location(key, TOOLS / "receipt.py")
        if spec is None or spec.loader is None:
            raise RuntimeError("公共 receipt 源码不存在")
        module = importlib.util.module_from_spec(spec)
        sys.modules[key] = module
        try:
            source = TOOLS / "receipt.py"
            exec(compile(source.read_bytes(), str(source), "exec"), module.__dict__)
        except BaseException:
            del sys.modules[key]
            raise
    return sys.modules[key]


def validate(value: object, item: str, code: int, root: Path) -> dict:
    if not isinstance(value, dict) or value.get("item") != item:
        raise ValueError("check 必须给出对应 item 的 JSON object")
    state = value.get("state")
    if state not in EXIT_CODES or EXIT_CODES[state] != code:
        raise ValueError("check 的状态与真实退出码不符；未知失败不得标 Blocked")
    if not isinstance(value.get("platform"), str) or not value["platform"]:
        raise ValueError("platform 必须为非空字符串")
    if not isinstance(value.get("metrics"), dict):
        raise ValueError("metrics 必须为 object")
    for field in ("evidencePaths", "notCovered"):
        if not isinstance(value.get(field), list) or not all(isinstance(v, str) for v in value[field]):
            raise ValueError(f"{field} 必须为字符串数组")
    if not value["evidencePaths"]:
        raise ValueError("check 必须给出真实证据")
    for path in value["evidencePaths"]:
        evidence = Path(path)
        if not evidence.is_absolute() or not evidence.resolve().is_relative_to(root) or not evidence.exists():
            raise ValueError("证据必须是本新仓内真实存在的绝对路径")
    if state == "Pivot":
        if item != "P0-B1" or "linux" not in value["platform"].lower():
            raise ValueError("仅真实 Linux 宿主硬阈值可报告 Pivot")
        if value["metrics"].get("pivotCriterion") not in PIVOT_CRITERIA or not value["metrics"].get("pivotEvidence"):
            raise ValueError("Pivot 缺少约定阈值标识或实测证据")
    json.dumps(value, allow_nan=False)
    return value


def gate_body(receipt, args, root: Path, run=None, serial_busy=False) -> int:
    workspace = root / "docs/phase0/workspace"
    output = receipt.new_directory(root, f"{args.item}-attempt-{args.attempt}")
    started, clock = receipt.now(), time.monotonic()
    check = workspace / "checks" / f"{args.item}.py"
    receipt.write_json(output / "invocation.json", {
        "schemaVersion": 2, "argv": list(sys.orig_argv), "cwd": str(Path.cwd()),
        "environment": {key: "[PRESENT; UNVALIDATED VALUE NOT RECORDED]" for key in sorted(os.environ)},
        "startedAt": started,
        "item": args.item, "attempt": args.attempt, "checkPath": str(check),
        "outputDirectory": str(output),
    })
    result = {"item": args.item, "state": "Fail", "platform": sys.platform, "metrics": {},
              "evidencePaths": [str(output / "invocation.json")],
              "notCovered": ["check 未完成；不构成任何门禁通过"]}
    try:
        if not check.is_file():
            raise FileNotFoundError(f"独立复核源码不存在：{check}；不是假缺环境")
        if not check.resolve().is_relative_to(workspace / "checks"):
            raise ValueError("check 不得通过符号链接越出 checks")
        if serial_busy:
            result["state"] = "Blocked"
            result["metrics"] = {"reason": "serial-slot-busy"}
            result["notCovered"] = ["公共串行槽已占用；未运行 check，不终止其他会话"]
        else:
            # 与 with_env/receipt 同一调度；scope 保持到 wrapper 收据全部落盘。
            command = ["/usr/bin/python3", "-I", str(check), "--root", str(root), "--output-dir", str(output)]
            raw = receipt.run_command(root=root, argv=command, cwd=workspace,
                                      label="independent-check", parent=output, timeout=7200)
            result["evidencePaths"].extend([
                str(Path(raw["receiptDirectory"]) / "command.json"),
                str(Path(raw["receiptDirectory"]) / "exit.json"), raw["stdoutPath"], raw["stderrPath"],
            ])
            if raw["timedOut"] or raw["interrupted"] or raw["launchError"] or raw["captureErrors"]:
                raise RuntimeError(f"check 执行或排空失败，见 {raw['receiptDirectory']}")
            code = raw["exitCode"]
            if code not in EXIT_CODES.values():
                raise RuntimeError(f"check 返回未约定退出码：{code}")
            result_file = output / "result.json"
            if result_file.is_file():
                value = json.loads(result_file.read_text(encoding="utf-8"))
            else:
                lines = Path(raw["stdoutPath"]).read_text(encoding="utf-8").splitlines()
                nonempty = [line for line in lines if line.strip()]
                if not nonempty:
                    raise ValueError("check 没有结构化结果")
                value = json.loads(nonempty[-1])
            value = validate(value, args.item, code, root)
            extra = result["evidencePaths"]
            result = {key: value[key] for key in
                      ("item", "state", "platform", "metrics", "evidencePaths", "notCovered")}
            result["evidencePaths"] = list(dict.fromkeys([*result["evidencePaths"], *extra]))
        if run is not None and run.cancel_at is not None:
            raise RuntimeError(f"包装器运行树已取消：{run.cancel_reason}")
    except Exception as error:
        result["state"] = "Fail"
        result["metrics"] = {"wrapperError": f"{type(error).__name__}: {error}"}
        result["notCovered"] = ["调用/生命周期/协议失败；不得升级为 Blocked/Pivot/Pass"]
    result["evidencePaths"].extend(str(output / name) for name in
                                    ("gate.json", "wrapper-exit.json", "wrapper-stdout.log", "wrapper-stderr.log"))
    code = EXIT_CODES[result["state"]]
    receipt.write_json(output / "gate.json", result)
    receipt.write_json(output / "wrapper-exit.json", {
        "startedAt": started, "endedAt": receipt.now(), "durationSeconds": round(time.monotonic() - clock, 6),
        "exitCode": code, "lifecycle": run.snapshot() if run else None,
    })
    compact = json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    receipt.write_text(output / "wrapper-stdout.log", compact + "\n")
    receipt.write_text(output / "wrapper-stderr.log", "")
    print(compact)
    return code


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--item", choices=ITEMS, required=True)
    parser.add_argument("--attempt", type=int, choices=(1, 2, 3), required=True)
    args = parser.parse_args()
    receipt = load_receipt()
    root = receipt.checked_root(args.root)
    runtime = receipt.load("runtime")
    try:
        with runtime.scope(root) as run:
            return gate_body(receipt, args, root, run)
    except runtime.SerialBusy:
        return gate_body(receipt, args, root, serial_busy=True)


if __name__ == "__main__":
    raise SystemExit(main())
