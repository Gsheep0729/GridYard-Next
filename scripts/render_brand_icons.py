#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Offline rasterizer and verifier for GridYard desktop brand icons.

Reads docs/design/brand/gridyard-dark.svg and generates:
  - 32x32.png (32x32 RGBA)
  - 128x128.png (128x128 RGBA)
  - 128x128@2x.png (256x256 RGBA)
  - icon.png (256x256 RGBA)
  - gridyard-desktop.svg (exact copy of source SVG)

All generated files are set to mode 0o644 (required by build_deb.py).
"""

import argparse
import hashlib
import json
import shutil
import stat
import sys
from pathlib import Path

ICON_TARGETS: tuple[tuple[str, int], ...] = (
    ("32x32.png", 32),
    ("128x128.png", 128),
    ("128x128@2x.png", 256),
    ("icon.png", 256),
)
SVG_TARGET_NAME = "gridyard-desktop.svg"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_png_ihdr(path: Path) -> dict[str, int]:
    data = path.read_bytes()
    if len(data) < 29 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError(f"invalid PNG IHDR header: {path}")
    return {
        "width": int.from_bytes(data[16:20], "big"),
        "height": int.from_bytes(data[20:24], "big"),
        "bitDepth": data[24],
        "colorType": data[25],
    }


def file_mode(path: Path) -> int:
    return stat.S_IMODE(path.stat().st_mode)


def render_icons(source: Path, out_dir: Path) -> dict[str, object]:
    try:
        import gi

        gi.require_version("GdkPixbuf", "2.0")
        from gi.repository import GdkPixbuf
    except Exception as exc:  # pragma: no cover - host runtime check
        raise RuntimeError(
            "GdkPixbuf GI bindings are required to rasterize SVG icons "
            "(Ubuntu/Debian: sudo apt install python3-gi gir1.2-gdkpixbuf-2.0 librsvg2-common)"
        ) from exc

    if not source.is_file():
        raise FileNotFoundError(f"source SVG not found: {source}")

    out_dir.mkdir(parents=True, exist_ok=True)
    svg_target = out_dir / SVG_TARGET_NAME
    shutil.copyfile(source, svg_target)
    svg_target.chmod(0o644)

    for filename, size in ICON_TARGETS:
        pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(source), size, size, True)
        if pixbuf is None or pixbuf.get_width() != size or pixbuf.get_height() != size:
            raise RuntimeError(f"unexpected raster dimensions for {filename}")
        output = out_dir / filename
        pixbuf.savev(str(output), "png", [], [])
        output.chmod(0o644)

    return check_icons(source, out_dir)


def check_icons(source: Path, out_dir: Path) -> dict[str, object]:
    if not source.is_file():
        raise FileNotFoundError(f"source SVG not found: {source}")

    source_sha = sha256_file(source)
    errors: list[str] = []
    entries: dict[str, dict[str, object]] = {}

    svg_path = out_dir / SVG_TARGET_NAME
    if not svg_path.is_file():
        errors.append(f"missing {svg_path}")
        entries[SVG_TARGET_NAME] = {"present": False, "status": "Fail"}
    else:
        svg_sha = sha256_file(svg_path)
        svg_mode = file_mode(svg_path)
        ok = svg_sha == source_sha and svg_mode == 0o644
        if svg_sha != source_sha:
            errors.append(f"{SVG_TARGET_NAME} SHA-256 mismatch with {source}")
        if svg_mode != 0o644:
            errors.append(f"{SVG_TARGET_NAME} mode is 0o{svg_mode:03o}, expected 0o644")
        entries[SVG_TARGET_NAME] = {
            "present": True,
            "mode": f"0o{svg_mode:03o}",
            "sizeBytes": svg_path.stat().st_size,
            "sha256": svg_sha,
            "shaMatchesSource": svg_sha == source_sha,
            "status": "Pass" if ok else "Fail",
        }

    for filename, size in ICON_TARGETS:
        path = out_dir / filename
        if not path.is_file():
            errors.append(f"missing {path}")
            entries[filename] = {"present": False, "status": "Fail"}
            continue
        ihdr = parse_png_ihdr(path)
        mode = file_mode(path)
        sha = sha256_file(path)
        dims_ok = ihdr["width"] == size and ihdr["height"] == size
        rgba_ok = ihdr["colorType"] == 6 and ihdr["bitDepth"] == 8
        mode_ok = mode == 0o644
        if not dims_ok:
            errors.append(
                f"{filename} dimensions {ihdr['width']}x{ihdr['height']} != {size}x{size}"
            )
        if not rgba_ok:
            errors.append(
                f"{filename} colorType={ihdr['colorType']} bitDepth={ihdr['bitDepth']}, expected RGBA 8-bit"
            )
        if not mode_ok:
            errors.append(f"{filename} mode is 0o{mode:03o}, expected 0o644")
        entries[filename] = {
            "present": True,
            "mode": f"0o{mode:03o}",
            "sizeBytes": path.stat().st_size,
            "dimensions": [ihdr["width"], ihdr["height"]],
            "bitDepth": ihdr["bitDepth"],
            "colorType": ihdr["colorType"],
            "sha256": sha,
            "status": "Pass" if (dims_ok and rgba_ok and mode_ok) else "Fail",
        }

    return {
        "sourceSvg": str(source),
        "sourceSha256": source_sha,
        "outDir": str(out_dir),
        "icons": entries,
        "errors": errors,
        "status": "Pass" if not errors else "Fail",
    }


def main() -> int:
    repo_root = Path(__file__).resolve().parents[1]
    ap = argparse.ArgumentParser(
        description="Render or verify GridYard desktop brand icons from gridyard-dark.svg."
    )
    ap.add_argument(
        "--source",
        type=Path,
        default=repo_root / "docs/design/brand/gridyard-dark.svg",
        help="Source brand SVG (default: docs/design/brand/gridyard-dark.svg).",
    )
    ap.add_argument(
        "--out-dir",
        type=Path,
        default=repo_root / "apps/desktop-tauri/src-tauri/icons",
        help="Output icon directory (default: apps/desktop-tauri/src-tauri/icons).",
    )
    ap.add_argument(
        "--check",
        action="store_true",
        help="Verify existing icons (presence, mode 0o644, RGBA dimensions, SVG SHA-256) without overwriting.",
    )
    args = ap.parse_args()

    source = args.source.resolve()
    out_dir = args.out_dir.resolve()
    report = check_icons(source, out_dir) if args.check else render_icons(source, out_dir)
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["status"] == "Pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
