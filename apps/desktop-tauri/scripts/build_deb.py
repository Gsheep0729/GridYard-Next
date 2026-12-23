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
    ap = argparse.ArgumentParser()
    ap.add_argument("--binary", required=True, type=Path)
    ap.add_argument("--icon", required=True, type=Path)
    ap.add_argument("--out-deb", required=True, type=Path)
    ap.add_argument("--report", type=Path)
    ap.add_argument("--version", default="0.1.0")
    args = ap.parse_args()

    binary = args.binary.resolve()
    icon = args.icon.resolve()
    out_deb = args.out_deb.resolve()
    if not binary.is_file():
        raise FileNotFoundError(f"binary missing: {binary}")
    if not icon.is_file():
        raise FileNotFoundError(f"icon missing: {icon}")

    out_deb.parent.mkdir(parents=True, exist_ok=True)
    arch = run_checked(["dpkg", "--print-architecture"]).strip()

    with tempfile.TemporaryDirectory(prefix="gridyard-deb-") as td:
        stage = Path(td) / "pkg"
        (stage / "DEBIAN").mkdir(parents=True)
        (stage / "usr/bin").mkdir(parents=True)
        (stage / "usr/share/applications").mkdir(parents=True)
        (stage / "usr/share/icons/hicolor/32x32/apps").mkdir(parents=True)

        pkg_bin = stage / "usr/bin/gridyard-desktop"
        shutil.copy2(binary, pkg_bin)
        os.chmod(pkg_bin, 0o755)

        pkg_icon = stage / "usr/share/icons/hicolor/32x32/apps/gridyard-desktop.png"
        shutil.copy2(icon, pkg_icon)
        os.chmod(pkg_icon, 0o644)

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

        installed_kb = max(1, (binary.stat().st_size + icon.stat().st_size + 1023) // 1024)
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
        "infoLines": info.strip().splitlines(),
        "contentsLines": contents.strip().splitlines(),
        "status": "Pass" if sha_match and ldd_audit["status"] == "Pass" else "Fail",
    }
    text = json.dumps(report, indent=2, ensure_ascii=False)
    if args.report:
        args.report.parent.mkdir(parents=True, exist_ok=True)
        args.report.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0 if report["status"] == "Pass" else 1


if __name__ == "__main__":
    raise SystemExit(main())
