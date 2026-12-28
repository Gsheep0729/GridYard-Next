#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Check release tag/version consistency across the shipped package metadata."""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
VERSION_RE = re.compile(r'^version\s*=\s*"([^"]+)"\s*$', re.MULTILINE)
TAG_RE = re.compile(r"^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$")


def read_json_version(path: Path) -> str:
    value = json.loads(path.read_text(encoding="utf-8"))
    version = value.get("version")
    if not isinstance(version, str) or not version:
        raise ValueError(f"{path}: missing string version")
    return version


def read_cargo_version(path: Path) -> str:
    text = path.read_text(encoding="utf-8")
    match = VERSION_RE.search(text)
    if match is None:
        raise ValueError(f"{path}: missing package/workspace version")
    return match.group(1)


def collect_versions() -> dict[str, str]:
    return {
        "tauri": read_json_version(ROOT / "apps/desktop-tauri/src-tauri/tauri.conf.json"),
        "root-cargo": read_cargo_version(ROOT / "Cargo.toml"),
        "desktop-cargo": read_cargo_version(ROOT / "apps/desktop-tauri/src-tauri/Cargo.toml"),
        "web-ui": read_json_version(ROOT / "apps/web-ui/package.json"),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tag", help="release tag, for example v0.1.0")
    parser.add_argument(
        "--require-tag",
        action="store_true",
        help="require --tag and require the strict vX.Y.Z form",
    )
    args = parser.parse_args(argv)

    try:
        versions = collect_versions()
    except (OSError, ValueError, json.JSONDecodeError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2

    unique_versions = set(versions.values())
    if len(unique_versions) != 1:
        print("error: release metadata versions disagree:", file=sys.stderr)
        for name, version in versions.items():
            print(f"  {name}: {version}", file=sys.stderr)
        return 1

    version = next(iter(unique_versions))
    tag = args.tag or ""
    if args.require_tag and not tag:
        print("error: --require-tag needs --tag", file=sys.stderr)
        return 2
    if tag:
        match = TAG_RE.fullmatch(tag)
        if match is None:
            print(f"error: tag must use strict vX.Y.Z form, got {tag!r}", file=sys.stderr)
            return 1
        tag_version = tag[1:]
        if tag_version != version:
            print(
                f"error: tag version {tag_version} does not match package version {version}",
                file=sys.stderr,
            )
            return 1

    suffix = f" for {tag}" if tag else ""
    print(f"release version {version} is consistent{suffix}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
