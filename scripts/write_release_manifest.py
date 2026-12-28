#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Write a deterministic SHA-256 manifest for the files in a release directory."""

from __future__ import annotations

import argparse
import hashlib
from pathlib import Path


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    directory = args.directory.resolve()
    if not directory.is_dir():
        raise SystemExit(f"error: release directory does not exist: {directory}")

    files = sorted(
        (path for path in directory.iterdir() if path.is_file() and path.name != "SHA256SUMS.txt"),
        key=lambda path: path.name,
    )
    if not files:
        raise SystemExit(f"error: release directory is empty: {directory}")

    lines = []
    for path in files:
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        lines.append(f"{digest}  {path.name}")
    manifest = directory / "SHA256SUMS.txt"
    manifest.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {manifest} ({len(files)} files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
