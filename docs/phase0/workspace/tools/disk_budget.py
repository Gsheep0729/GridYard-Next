#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""逐项显式预算后续 3 GB 负载磁盘峰值；不生成负载，不裁定门禁。"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import shutil


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True)
    parser.add_argument("--payload-bytes", type=int, required=True)
    parser.add_argument("--full-files", type=int, required=True)
    parser.add_argument("--partial-files", type=int, required=True)
    parser.add_argument("--partial-bytes", type=int, required=True)
    parser.add_argument("--build-reserve-bytes", type=int, required=True)
    parser.add_argument("--safety-reserve-bytes", type=int, required=True)
    args = parser.parse_args()
    root = Path(args.root).resolve(strict=True)
    if root != Path("/home/gy_ubuntu/QT_Code_gy/GridYard-Next"):
        parser.error("仅允许授权的新仓")
    values = [args.full_files, args.partial_files, args.partial_bytes,
              args.build_reserve_bytes, args.safety_reserve_bytes]
    if args.payload_bytes < 3_000_000_000 or any(value < 0 for value in values):
        parser.error("禁止缩小 3 GB 负载或使用负预算")
    if args.partial_bytes > args.payload_bytes:
        parser.error("partial-bytes 不可大于 payload-bytes")
    required = (args.payload_bytes * args.full_files
                + args.partial_bytes * args.partial_files
                + args.build_reserve_bytes + args.safety_reserve_bytes)
    free = shutil.disk_usage(root).free
    print(json.dumps({
        "payloadBytes": args.payload_bytes, "fullFiles": args.full_files,
        "partialFiles": args.partial_files, "partialBytes": args.partial_bytes,
        "buildReserveBytes": args.build_reserve_bytes,
        "safetyReserveBytes": args.safety_reserve_bytes,
        "requiredFreeBytes": required, "observedFreeBytes": free,
        "budgetFitsAtObservation": free >= required,
        "notCovered": ["预算不是预分配，不证明运行峰值；专项执行前须按真实文件生命周期重算"],
    }, ensure_ascii=False, separators=(",", ":")))
    return 0 if free >= required else 1


if __name__ == "__main__":
    raise SystemExit(main())
