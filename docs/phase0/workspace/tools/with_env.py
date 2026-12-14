#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""逐命令公共入口；receipt 统一负责环境、串行锁及进程树，不绕过调度。"""

from __future__ import annotations

import argparse
import importlib.util
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
TOOLS = Path(__file__).resolve().parent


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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--cwd")
    parser.add_argument("--label", required=True)
    parser.add_argument("--timeout", type=float, default=120)
    parser.add_argument("--parent")
    parser.add_argument("argv", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    receipt = load_receipt()
    root = receipt.checked_root(args.root)
    argv = args.argv[1:] if args.argv[:1] == ["--"] else args.argv
    result = receipt.run_command(root=root, argv=argv, cwd=args.cwd or root,
                                 label=args.label, timeout=args.timeout, parent=args.parent)
    print(json.dumps(result, ensure_ascii=False, separators=(",", ":"), allow_nan=False))
    return receipt.cli_code(result)


if __name__ == "__main__":
    raise SystemExit(main())
