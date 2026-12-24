#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Assemble and verify the GridYard Linux .deb package (modeled on P0-B1.py)."""

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import tempfile
from pathlib import Path

DEB_DEPENDS = (
    "libwebkit2gtk-4.1-0, "
    "libgtk-3-0t64 | libgtk-3-0, "
    "libayatana-appindicator3-1 | libappindicator3-1"
)
REQUIRED_LIB_PREFIXES = (
    "libwebkit2gtk-4.1",
    "libgtk-3",
    "libgdk_pixbuf-2.0",
    "libglib-2.0",
    "libgio-2.0",
    "libsoup-3.0",
    "libjavascriptcoregtk-4.1",
    "libdbus-1",
    "libcairo",
    "libgdk-3",
)


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def png_dimensions(path: Path) -> tuple[int, int]:
    data = path.read_bytes()
    if len(data) < 24 or data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR":
        raise ValueError(f"not a PNG with an IHDR header: {path}")
    width = int.from_bytes(data[16:20], "big")
    height = int.from_bytes(data[20:24], "big")
    return width, height


def file_mode(path: Path) -> int:
    return stat.S_IMODE(path.stat().st_mode)


def validate_sbom_json(path: Path) -> bool:
    try:
        parsed = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError):
        return False
    return isinstance(parsed, dict) and bool(parsed)


def run_checked(cmd: list[str]) -> str:
    proc = subprocess.run(cmd, check=True, text=True, capture_output=True)
    return proc.stdout


def audit_ldd(binary: Path) -> dict:
    out = run_checked(["ldd", str(binary)])
    missing = []
    found_libs = {}
    for line in out.splitlines():
        s = line.strip()
        if "=> not found" in s:
            missing.append(s)
            continue
        m = re.match(r"^(\S+)\s+=>\s+(\S+)\s+\(0x", s)
        if m:
            found_libs[m.group(1)] = m.group(2)
    missing_required = [
        prefix for prefix in REQUIRED_LIB_PREFIXES
        if not any(name.startswith(prefix) for name in found_libs)
    ]
    return {
        "totalLinked": len(found_libs),
        "missingLibs": missing,
        "missingRequiredPrefixes": missing_required,
        "status": "Pass" if not missing and not missing_required else "Fail",
    }


def main() -> int:
    repo_root = Path(__file__).resolve().parents[3]
    ap = argparse.ArgumentParser(
        description="Assemble and verify the GridYard Linux .deb package with icons and compliance docs."
    )
    ap.add_argument("--binary", required=True, type=Path)
    ap.add_argument("--icon", required=True, type=Path)
    ap.add_argument("--out-deb", required=True, type=Path)
    ap.add_argument("--report", type=Path)
    ap.add_argument("--version", default="0.1.0")
    ap.add_argument(
        "--sbom",
        required=True,
        type=Path,
        help="Required offline-generated SBOM JSON bundled at /usr/share/doc/gridyard-desktop/sbom.json (fail-closed).",
    )
    ap.add_argument(
        "--notices",
        type=Path,
        default=repo_root / "THIRD_PARTY_NOTICES.md",
        help="Path to THIRD_PARTY_NOTICES.md (default: repo root).",
    )
    ap.add_argument(
        "--license-mit",
        type=Path,
        default=repo_root / "LICENSE-MIT",
        help="Path to LICENSE-MIT (default: repo root).",
    )
    ap.add_argument(
        "--license-apache",
        type=Path,
        default=repo_root / "LICENSE-APACHE",
        help="Path to LICENSE-APACHE (default: repo root).",
    )
    args = ap.parse_args()

    binary = args.binary.resolve()
    icon = args.icon.resolve()
    out_deb = args.out_deb.resolve()
    if not binary.is_file():
        raise FileNotFoundError(f"binary missing: {binary}")
    if not icon.is_file():
        raise FileNotFoundError(f"icon missing: {icon}")

    doc_sources = {
        "sbom.json": args.sbom.resolve(),
        "THIRD_PARTY_NOTICES.md": args.notices.resolve(),
        "LICENSE-MIT": args.license_mit.resolve(),
        "LICENSE-APACHE": args.license_apache.resolve(),
    }
    for name, source in doc_sources.items():
        if not source.is_file():
            raise FileNotFoundError(f"compliance doc missing ({name}): {source}")
        if source.stat().st_size == 0:
            raise ValueError(f"compliance doc is empty ({name}): {source}")
    if not validate_sbom_json(doc_sources["sbom.json"]):
        raise ValueError(f"SBOM file is not a valid non-empty JSON object: {doc_sources['sbom.json']}")

    icon_dir = icon.parent
    brand_svg = repo_root / "docs/design/brand/gridyard-dark.svg"
    icon_sources = {
        "32x32": icon_dir / "32x32.png",
        "128x128": icon_dir / "128x128.png",
        "256x256": icon_dir / "icon.png",
        "scalable": icon_dir / "gridyard-desktop.svg",
    }
    expected_sizes = {"32x32": (32, 32), "128x128": (128, 128), "256x256": (256, 256)}
    for name, source in icon_sources.items():
        if not source.is_file():
            raise FileNotFoundError(f"icon asset missing ({name}): {source}")
        if file_mode(source) != 0o644:
            raise PermissionError(f"icon asset must be mode 0644 ({name}): {source}")
        if name in expected_sizes and png_dimensions(source) != expected_sizes[name]:
            raise ValueError(f"icon asset has wrong dimensions ({name}): {source}")
    if sha256_file(icon_sources["scalable"]) != sha256_file(brand_svg):
        raise ValueError("scalable icon must be copied from docs/design/brand/gridyard-dark.svg")

    out_deb.parent.mkdir(parents=True, exist_ok=True)
    arch = run_checked(["dpkg", "--print-architecture"]).strip()
    icon_entries = {
        "32x32": "usr/share/icons/hicolor/32x32/apps/gridyard-desktop.png",
        "128x128": "usr/share/icons/hicolor/128x128/apps/gridyard-desktop.png",
        "256x256": "usr/share/icons/hicolor/256x256/apps/gridyard-desktop.png",
        "scalable": "usr/share/icons/hicolor/scalable/apps/gridyard-desktop.svg",
    }

    doc_dir_rel = "usr/share/doc/gridyard-desktop"
    doc_entries = {name: f"{doc_dir_rel}/{name}" for name in doc_sources}

    with tempfile.TemporaryDirectory(prefix="gridyard-deb-") as td:
        stage = Path(td) / "pkg"
        (stage / "DEBIAN").mkdir(parents=True)
        (stage / "usr/bin").mkdir(parents=True)
        (stage / "usr/share/applications").mkdir(parents=True)
        (stage / doc_dir_rel).mkdir(parents=True)
        for entry in icon_entries.values():
            (stage / Path(entry).parent).mkdir(parents=True, exist_ok=True)

        pkg_bin = stage / "usr/bin/gridyard-desktop"
        shutil.copy2(binary, pkg_bin)
        os.chmod(pkg_bin, 0o755)

        for name, relative_path in icon_entries.items():
            pkg_icon = stage / relative_path
            shutil.copy2(icon_sources[name], pkg_icon)
            os.chmod(pkg_icon, 0o644)

        for name, relative_path in doc_entries.items():
            pkg_doc = stage / relative_path
            shutil.copy2(doc_sources[name], pkg_doc)
            os.chmod(pkg_doc, 0o644)

        desktop_entry = (
            "[Desktop Entry]\n"
            "Type=Application\n"
            "Name=GridYard\n"
            "Comment=Offline-first LAN file transfer desktop client\n"
            "Exec=env WEBKIT_DISABLE_DMABUF_RENDERER=1 /usr/bin/gridyard-desktop\n"
            "Icon=gridyard-desktop\n"
            "Terminal=false\n"
            "Categories=Network;Utility;\n"
        )
        desktop_path = stage / "usr/share/applications/gridyard-desktop.desktop"
        desktop_path.write_text(desktop_entry, encoding="utf-8")
        os.chmod(desktop_path, 0o644)

        installed_kb = max(
            1,
            (
                binary.stat().st_size
                + sum(source.stat().st_size for source in icon_sources.values())
                + sum(source.stat().st_size for source in doc_sources.values())
                + desktop_path.stat().st_size
                + 1023
            )
            // 1024,
        )
        control = (
            "Package: gridyard-desktop\n"
            f"Version: {args.version}\n"
            "Section: net\n"
            "Priority: optional\n"
            f"Architecture: {arch}\n"
            f"Installed-Size: {installed_kb}\n"
            f"Depends: {DEB_DEPENDS}\n"
            "Maintainer: GridYard-Next <noreply@localhost>\n"
            "Description: GridYard offline-first LAN file transfer desktop client (Tauri 2)\n"
        )
        control_path = stage / "DEBIAN/control"
        control_path.write_text(control, encoding="utf-8")
        os.chmod(control_path, 0o644)

        for root, dirs, _ in os.walk(stage):
            for d in dirs:
                os.chmod(Path(root) / d, 0o755)

        run_checked(["dpkg-deb", "--build", "--root-owner-group", str(stage), str(out_deb)])

        info = run_checked(["dpkg-deb", "--info", str(out_deb)])
        contents = run_checked(["dpkg-deb", "--contents", str(out_deb)])

        extract_dir = Path(td) / "extract"
        extract_dir.mkdir()
        run_checked(["dpkg-deb", "-x", str(out_deb), str(extract_dir)])
        extracted_bin = extract_dir / "usr/bin/gridyard-desktop"
        src_sha = sha256_file(binary)
        ext_sha = sha256_file(extracted_bin)
        sha_match = src_sha == ext_sha
        ldd_audit = audit_ldd(extracted_bin)
        icon_audit = {}
        for name, relative_path in icon_entries.items():
            extracted_icon = extract_dir / relative_path
            exists = extracted_icon.is_file()
            mode = file_mode(extracted_icon) if exists else None
            expected_dimensions = expected_sizes.get(name)
            actual_dimensions = png_dimensions(extracted_icon) if exists and expected_dimensions else None
            icon_audit[name] = {
                "path": "/" + relative_path,
                "present": exists,
                "mode": f"0o{mode:03o}" if mode is not None else None,
                "dimensions": list(actual_dimensions) if actual_dimensions else None,
                "status": "Pass"
                if exists and mode == 0o644 and (expected_dimensions is None or actual_dimensions == expected_dimensions)
                else "Fail",
            }
        icons_pass = all(item["status"] == "Pass" for item in icon_audit.values())

        extracted_doc_dir = extract_dir / doc_dir_rel
        doc_dir_mode = file_mode(extracted_doc_dir) if extracted_doc_dir.is_dir() else None
        doc_audit = {}
        for name, relative_path in doc_entries.items():
            extracted_doc = extract_dir / relative_path
            exists = extracted_doc.is_file()
            mode = file_mode(extracted_doc) if exists else None
            sha_ok = exists and sha256_file(extracted_doc) == sha256_file(doc_sources[name])
            valid_json = validate_sbom_json(extracted_doc) if (exists and name == "sbom.json") else None
            item_ok = (
                exists
                and mode == 0o644
                and sha_ok
                and (valid_json is True if name == "sbom.json" else True)
            )
            entry = {
                "path": "/" + relative_path,
                "present": exists,
                "mode": f"0o{mode:03o}" if mode is not None else None,
                "sizeBytes": extracted_doc.stat().st_size if exists else None,
                "sha256Match": sha_ok,
                "status": "Pass" if item_ok else "Fail",
            }
            if name == "sbom.json":
                entry["validJson"] = bool(valid_json)
            doc_audit[name] = entry
        docs_pass = (doc_dir_mode == 0o755) and all(item["status"] == "Pass" for item in doc_audit.values())

    deb_size = out_deb.stat().st_size
    report = {
        "debPath": str(out_deb),
        "debSizeBytes": deb_size,
        "debSha256": sha256_file(out_deb),
        "binarySha256": src_sha,
        "extractedShaMatch": sha_match,
        "architecture": arch,
        "depends": DEB_DEPENDS,
        "lddAudit": ldd_audit,
        "iconAudit": icon_audit,
        "docDirMode": f"0o{doc_dir_mode:03o}" if doc_dir_mode is not None else None,
        "docAudit": doc_audit,
        "infoLines": info.strip().splitlines(),
        "contentsLines": contents.strip().splitlines(),
        "status": "Pass" if sha_match and ldd_audit["status"] == "Pass" and icons_pass and docs_pass else "Fail",
    }
    text = json.dumps(report, indent=2, ensure_ascii=False)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0 if report["status"] == "Pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
