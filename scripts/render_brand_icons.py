#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Offline rasterizer and verifier for GridYard desktop brand icons (Linux/Win/macOS).

Reads docs/design/brand/gridyard-dark.svg and generates:
  - 32x32.png (32x32 RGBA)
  - 128x128.png (128x128 RGBA)
  - 128x128@2x.png (256x256 RGBA)
  - icon.png (256x256 RGBA)
  - icon.ico (Windows ICO containing 16/32/48/64/128/256 RGBA PNG frames)
  - icon.icns (macOS ICNS containing icp4/icp5/icp6/ic07/ic08/ic09 PNG chunks)
  - gridyard-desktop.svg (exact copy of source SVG)

All generated files are set to mode 0o644 (required by build_deb.py).
"""

import argparse
import hashlib
import json
import os
import shutil
import stat
import struct
import tempfile
import unittest
from pathlib import Path

ICON_TARGETS: tuple[tuple[str, int], ...] = (
    ("32x32.png", 32),
    ("128x128.png", 128),
    ("128x128@2x.png", 256),
    ("icon.png", 256),
)
ICO_SIZES: tuple[int, ...] = (16, 32, 48, 64, 128, 256)
ICNS_CHUNKS: tuple[tuple[bytes, int], ...] = (
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
)
ICO_NAME = "icon.ico"
ICNS_NAME = "icon.icns"
SVG_TARGET_NAME = "gridyard-desktop.svg"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_png_ihdr_bytes(data: bytes, label: str) -> dict[str, int]:
    if len(data) < 29 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError(f"invalid PNG IHDR header: {label}")
    return {
        "width": int.from_bytes(data[16:20], "big"),
        "height": int.from_bytes(data[20:24], "big"),
        "bitDepth": data[24],
        "colorType": data[25],
    }


def parse_png_ihdr(path: Path) -> dict[str, int]:
    return parse_png_ihdr_bytes(path.read_bytes(), str(path))


def file_mode(path: Path) -> int:
    return stat.S_IMODE(path.stat().st_mode)


def should_check_posix_mode() -> bool:
    return os.name == "posix"


def encode_ico(frames: list[tuple[int, bytes]]) -> bytes:
    header = struct.pack("<HHH", 0, 1, len(frames))
    dir_entries: list[bytes] = []
    payloads: list[bytes] = []
    offset = 6 + 16 * len(frames)
    for size, png_bytes in frames:
        dim = 0 if size >= 256 else size
        dir_entries.append(
            struct.pack(
                "<BBBBHHII",
                dim,
                dim,
                0,
                0,
                1,
                32,
                len(png_bytes),
                offset,
            )
        )
        payloads.append(png_bytes)
        offset += len(png_bytes)
    return header + b"".join(dir_entries) + b"".join(payloads)


def verify_ico(path: Path, *, check_mode: bool | None = None) -> dict[str, object]:
    enforce_mode = should_check_posix_mode() if check_mode is None else check_mode
    data = path.read_bytes()
    mode = file_mode(path)
    if len(data) < 6:
        raise ValueError(f"ICO file truncated: {path}")
    reserved, img_type, count = struct.unpack_from("<HHH", data, 0)
    if reserved != 0 or img_type != 1:
        raise ValueError(f"invalid ICO header: {path}")
    if len(data) < 6 + 16 * count:
        raise ValueError(f"ICO directory truncated: {path}")
    sizes: list[int] = []
    for idx in range(count):
        width, height, _colors, _res, _planes, _bpp, length, offset = struct.unpack_from(
            "<BBBBHHII", data, 6 + idx * 16
        )
        expected_size = 256 if width == 0 else width
        if width != height or offset + length > len(data):
            raise ValueError(f"invalid ICO frame #{idx} in {path}")
        ihdr = parse_png_ihdr_bytes(data[offset : offset + length], f"{path}#frame{idx}")
        if ihdr["width"] != expected_size or ihdr["height"] != expected_size:
            raise ValueError(f"ICO frame #{idx} PNG mismatch in {path}")
        sizes.append(expected_size)
    mode_ok = (mode == 0o644) if enforce_mode else True
    ok = sizes == list(ICO_SIZES) and mode_ok
    return {
        "present": True,
        "mode": f"0o{mode:03o}",
        "modeCheckSkipped": not enforce_mode,
        "sizeBytes": len(data),
        "frameCount": count,
        "sizes": sizes,
        "sha256": sha256_file(path),
        "status": "Pass" if ok else "Fail",
    }


def encode_icns(chunks: list[tuple[bytes, bytes]]) -> bytes:
    body = b"".join(
        ctype + struct.pack(">I", 8 + len(png_bytes)) + png_bytes for ctype, png_bytes in chunks
    )
    return b"icns" + struct.pack(">I", 8 + len(body)) + body


def verify_icns(path: Path, *, check_mode: bool | None = None) -> dict[str, object]:
    enforce_mode = should_check_posix_mode() if check_mode is None else check_mode
    data = path.read_bytes()
    mode = file_mode(path)
    if len(data) < 8 or data[:4] != b"icns":
        raise ValueError(f"invalid ICNS magic: {path}")
    total_len = struct.unpack_from(">I", data, 4)[0]
    if total_len != len(data):
        raise ValueError(f"ICNS length mismatch: header={total_len}, actual={len(data)}")
    pos = 8
    found: list[str] = []
    expected_map = {ctype: size for ctype, size in ICNS_CHUNKS}
    while pos < len(data):
        if pos + 8 > len(data):
            raise ValueError(f"ICNS chunk header truncated at {pos}")
        ctype = data[pos : pos + 4]
        clen = struct.unpack_from(">I", data, pos + 4)[0]
        if clen < 8 or pos + clen > len(data):
            raise ValueError(f"invalid ICNS chunk {ctype!r} length {clen}")
        payload = data[pos + 8 : pos + clen]
        if ctype in expected_map:
            ihdr = parse_png_ihdr_bytes(payload, f"{path}#{ctype.decode('ascii', 'replace')}")
            want = expected_map[ctype]
            if ihdr["width"] != want or ihdr["height"] != want:
                raise ValueError(f"ICNS chunk {ctype!r} dimension mismatch")
        found.append(ctype.decode("ascii", "replace"))
        pos += clen
    expected_names = [ctype.decode("ascii") for ctype, _ in ICNS_CHUNKS]
    mode_ok = (mode == 0o644) if enforce_mode else True
    ok = found == expected_names and mode_ok
    return {
        "present": True,
        "mode": f"0o{mode:03o}",
        "modeCheckSkipped": not enforce_mode,
        "sizeBytes": len(data),
        "chunks": found,
        "sha256": sha256_file(path),
        "status": "Pass" if ok else "Fail",
    }


def _raster_png_bytes(GdkPixbuf: object, source: Path, size: int) -> bytes:
    pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_scale(str(source), size, size, True)  # type: ignore[attr-defined]
    if pixbuf is None or pixbuf.get_width() != size or pixbuf.get_height() != size:
        raise RuntimeError(f"unexpected raster dimensions for {size}x{size}")
    ok, buf = pixbuf.save_to_bufferv("png", [], [])
    if not ok:
        raise RuntimeError(f"failed to encode PNG buffer for {size}x{size}")
    return bytes(buf)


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

    cache: dict[int, bytes] = {}
    needed_sizes = sorted(
        {s for _, s in ICON_TARGETS} | set(ICO_SIZES) | {s for _, s in ICNS_CHUNKS}
    )
    for size in needed_sizes:
        cache[size] = _raster_png_bytes(GdkPixbuf, source, size)

    for filename, size in ICON_TARGETS:
        output = out_dir / filename
        output.write_bytes(cache[size])
        output.chmod(0o644)

    ico_path = out_dir / ICO_NAME
    ico_path.write_bytes(encode_ico([(size, cache[size]) for size in ICO_SIZES]))
    ico_path.chmod(0o644)

    icns_path = out_dir / ICNS_NAME
    icns_path.write_bytes(encode_icns([(ctype, cache[size]) for ctype, size in ICNS_CHUNKS]))
    icns_path.chmod(0o644)

    return check_icons(source, out_dir)


def check_icons(
    source: Path, out_dir: Path, *, check_mode: bool | None = None
) -> dict[str, object]:
    if not source.is_file():
        raise FileNotFoundError(f"source SVG not found: {source}")

    enforce_mode = should_check_posix_mode() if check_mode is None else check_mode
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
        svg_mode_ok = (svg_mode == 0o644) if enforce_mode else True
        ok = svg_sha == source_sha and svg_mode_ok
        if svg_sha != source_sha:
            errors.append(f"{SVG_TARGET_NAME} SHA-256 mismatch with {source}")
        if enforce_mode and not svg_mode_ok:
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
        mode_ok = (mode == 0o644) if enforce_mode else True
        if not dims_ok:
            errors.append(
                f"{filename} dimensions {ihdr['width']}x{ihdr['height']} != {size}x{size}"
            )
        if not rgba_ok:
            errors.append(
                f"{filename} colorType={ihdr['colorType']} bitDepth={ihdr['bitDepth']}, expected RGBA 8-bit"
            )
        if enforce_mode and not mode_ok:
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

    for name, verifier in ((ICO_NAME, verify_ico), (ICNS_NAME, verify_icns)):
        path = out_dir / name
        if not path.is_file():
            errors.append(f"missing {path}")
            entries[name] = {"present": False, "status": "Fail"}
            continue
        try:
            info = verifier(path, check_mode=enforce_mode)
            entries[name] = info
            if info["status"] != "Pass":
                errors.append(f"{name} failed verification: {info}")
        except ValueError as exc:
            errors.append(str(exc))
            entries[name] = {"present": True, "error": str(exc), "status": "Fail"}

    return {
        "sourceSvg": str(source),
        "sourceSha256": source_sha,
        "outDir": str(out_dir),
        "modeCheckSkipped": not enforce_mode,
        "icons": entries,
        "errors": errors,
        "status": "Pass" if not errors else "Fail",
    }


class _SelfTest(unittest.TestCase):
    def _copy_icons(self, dst: Path) -> tuple[Path, Path]:
        repo_root = Path(__file__).resolve().parents[1]
        source = repo_root / "docs/design/brand/gridyard-dark.svg"
        src_dir = repo_root / "apps/desktop-tauri/src-tauri/icons"
        names = [SVG_TARGET_NAME, *(name for name, _ in ICON_TARGETS), ICO_NAME, ICNS_NAME]
        for name in names:
            shutil.copyfile(src_dir / name, dst / name)
        return source, dst

    def test_posix_rejects_0666_and_non_posix_skips_mode_only(self) -> None:
        with tempfile.TemporaryDirectory(prefix="gy-icon-selftest-") as td:
            source, tmp = self._copy_icons(Path(td))
            for name in ("icon.png", SVG_TARGET_NAME, ICO_NAME, ICNS_NAME):
                (tmp / name).chmod(0o666)

            posix_report = check_icons(source, tmp, check_mode=True)
            self.assertEqual(posix_report["status"], "Fail")
            self.assertFalse(posix_report["modeCheckSkipped"])
            self.assertTrue(posix_report["errors"])

            win_report = check_icons(source, tmp, check_mode=False)
            self.assertEqual(win_report["status"], "Pass")
            self.assertTrue(win_report["modeCheckSkipped"])
            self.assertEqual(win_report["errors"], [])

    def test_non_posix_still_rejects_corrupt_svg_and_ico(self) -> None:
        with tempfile.TemporaryDirectory(prefix="gy-icon-selftest-") as td:
            source, tmp = self._copy_icons(Path(td))
            (tmp / SVG_TARGET_NAME).write_text("<svg>tampered</svg>", encoding="utf-8")
            (tmp / ICO_NAME).write_bytes(b"\x00\x00")
            report = check_icons(source, tmp, check_mode=False)
            self.assertEqual(report["status"], "Fail")
            self.assertTrue(report["modeCheckSkipped"])
            self.assertGreaterEqual(len(report["errors"]), 2)


def run_self_test() -> int:
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(_SelfTest)
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    return 0 if result.wasSuccessful() else 1


def main() -> int:
    repo_root = Path(__file__).resolve().parents[1]
    ap = argparse.ArgumentParser(
        description="Render or verify GridYard desktop brand icons (PNG/SVG/ICO/ICNS)."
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
        help="Verify existing icons (presence, POSIX mode 0o644, RGBA dimensions, ICO/ICNS, SVG SHA-256).",
    )
    ap.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in unit tests for POSIX and simulated Windows icon checks.",
    )
    args = ap.parse_args()

    if args.self_test:
        return run_self_test()

    source = args.source.resolve()
    out_dir = args.out_dir.resolve()
    report = check_icons(source, out_dir) if args.check else render_icons(source, out_dir)
    print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["status"] == "Pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
