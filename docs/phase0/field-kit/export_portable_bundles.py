#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
"""Export clean, self-contained Phase 0 field-test bundles (Windows, macOS, campus P0-A).

Pure Python 3 standard library (safe under `python3 -I`). Copies only source
files, templates, optional prebuilt Linux P0-A binaries, and generated run
scripts into `target/phase0/field-bundles/`, stripping build caches and secrets,
and emitting `MANIFEST.sha256` plus `.zip` / `.tar.gz` archives.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
from typing import Any
import zipfile

EXCLUDED_DIRS = frozenset({"target", "dist", "gen", "node_modules", "__pycache__", ".git", "tmp"})
EXCLUDED_FILENAMES = frozenset({
    "secrets.json",
    ".env",
    ".DS_Store",
    "manual-verification.json",
    "manual-verification-windows.json",
    "manual-verification-macos.json",
})
EXCLUDED_SUFFIXES = (".der", ".key", ".pem", ".pfx", ".p12", ".crt")


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def is_forbidden_name(name: str) -> bool:
    if name in EXCLUDED_FILENAMES:
        return True
    lower = name.lower()
    return lower.endswith(EXCLUDED_SUFFIXES)


def copy_filtered_tree(src: Path, dst: Path) -> int:
    copied = 0
    for root_dir, dirnames, filenames in os.walk(src, followlinks=False):
        root_path = Path(root_dir)
        dirnames[:] = sorted(d for d in dirnames if d not in EXCLUDED_DIRS and not (root_path / d).is_symlink())
        rel_root = root_path.relative_to(src)
        target_root = dst / rel_root
        target_root.mkdir(parents=True, exist_ok=True)
        for filename in sorted(filenames):
            if is_forbidden_name(filename):
                continue
            src_file = root_path / filename
            if src_file.is_symlink() or not src_file.is_file():
                continue
            dst_file = target_root / filename
            shutil.copy2(src_file, dst_file)
            copied += 1
    return copied


def write_manifest(bundle_dir: Path) -> tuple[Path, int]:
    manifest_path = bundle_dir / "MANIFEST.sha256"
    lines: list[str] = []
    for path in sorted(p for p in bundle_dir.rglob("*") if p.is_file() and p != manifest_path):
        rel = path.relative_to(bundle_dir).as_posix()
        lines.append(f"{sha256_file(path)}  {rel}\n")
    manifest_path.write_text("".join(lines), encoding="utf-8", newline="\n")
    return manifest_path, len(lines)


def write_text_exec(path: Path, text: str, *, executable: bool = False) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8", newline="\n")
    os.chmod(path, 0o755 if executable else 0o644)


def render_windows_ps1() -> str:
    return """# SPDX-License-Identifier: MIT OR Apache-2.0
# GridYard-Next Phase 0 Windows field helper (P0-M2 + P0-B2)
# Run on a real Windows 10/11 machine inside the extracted bundle directory.
$ErrorActionPreference = 'Stop'
$bundle = (Get-Location).Path
$out = Join-Path $bundle 'field-outputs'
New-Item -ItemType Directory -Force -Path $out | Out-Null

Write-Host '[1/3] Building and running P0-M2 (m2-fs-atomic) full race suite...'
$m2Manifest = Join-Path $bundle 'm2-fs-atomic/Cargo.toml'
$m2Target = Join-Path $out 'm2-build-windows'
$m2Work = Join-Path $out ('m2-full-windows-' + (Get-Date -Format 'yyyyMMddTHHmmss'))
$m2Report = Join-Path $out 'windows.json'
if (Test-Path $m2Report) { throw "Output already exists: $m2Report" }
cargo build --offline --locked --release --manifest-path $m2Manifest --target-dir $m2Target
if ($LASTEXITCODE -ne 0) { throw "P0-M2 build failed: $LASTEXITCODE" }
& (Join-Path $m2Target 'release/p0-m2-fs-atomic.exe') full --work-dir $m2Work --report $m2Report
if ($LASTEXITCODE -ne 0) { throw "P0-M2 full failed: $LASTEXITCODE" }

Write-Host '[2/3] Building P0-B2 Tauri 2 NSIS & portable zip...'
Push-Location (Join-Path $bundle 'b1-tauri-linux')
try {
  cargo tauri build --config src-tauri/tauri.windows.conf.json
  if ($LASTEXITCODE -ne 0) { throw "cargo tauri build failed: $LASTEXITCODE" }
  $exe = 'src-tauri/target/release/gridyard-p0-b1-tauri-linux.exe'
  if (-not (Test-Path $exe)) { throw "Expected binary missing: $exe" }
  $zipOut = Join-Path $out 'gridyard-p0-b2-portable.zip'
  Compress-Archive -Path $exe -DestinationPath $zipOut -Force
} finally {
  Pop-Location
}

Write-Host '[3/3] Manual checks required (non-admin Windows account):'
Write-Host '  Copy reports/b2-windows-manual.template.json -> field-outputs/b2-windows-manual.json'
Write-Host '  Complete W-WEB-01, W-IME-01, W-TRAY-01, W-DND-01, W-FW-01, W-PKG-01.'
Write-Host '  Return field-outputs/windows.json and field-outputs/b2-windows-manual.json to Linux host.'
"""


def render_macos_sh() -> str:
    return """#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# GridYard-Next Phase 0 macOS field helper (P0-M2 + P0-B3)
set -euo pipefail

BUNDLE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OUT_DIR="${BUNDLE_DIR}/field-outputs"
DRY_RUN=0
if [[ "${1:-}" == "--dry-run" ]]; then
  DRY_RUN=1
fi

mkdir -p "${OUT_DIR}"
ARCH="$(uname -m)"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
M2_TARGET="${OUT_DIR}/m2-build-macos-${ARCH}"
M2_WORK="${OUT_DIR}/m2-full-macos-${ARCH}-${STAMP}"
M2_REPORT="${OUT_DIR}/macos.json"

echo "[1/3] P0-M2 build & full suite (arch=${ARCH})"
if [[ "${DRY_RUN}" -eq 1 ]]; then
  echo "DRY-RUN: cargo build --offline --locked --release --manifest-path ${BUNDLE_DIR}/m2-fs-atomic/Cargo.toml --target-dir ${M2_TARGET}"
  echo "DRY-RUN: ${M2_TARGET}/release/p0-m2-fs-atomic full --work-dir ${M2_WORK} --report ${M2_REPORT}"
else
  test ! -e "${M2_WORK}" && test ! -e "${M2_REPORT}"
  cargo build --offline --locked --release --manifest-path "${BUNDLE_DIR}/m2-fs-atomic/Cargo.toml" --target-dir "${M2_TARGET}"
  "${M2_TARGET}/release/p0-m2-fs-atomic" full --work-dir "${M2_WORK}" --report "${M2_REPORT}"
fi

echo "[2/3] P0-B3 Universal Binary build & lipo -info verification"
APP_BIN="${BUNDLE_DIR}/b1-tauri-linux/src-tauri/target/universal-apple-darwin/release/bundle/macos/GridYard P0-B3 macOS Probe.app/Contents/MacOS/gridyard-p0-b1-tauri-linux"
if [[ "${DRY_RUN}" -eq 1 ]]; then
  echo "DRY-RUN: (cd ${BUNDLE_DIR}/b1-tauri-linux && cargo tauri build --target universal-apple-darwin --config src-tauri/tauri.macos.conf.json)"
  echo "DRY-RUN: lipo -info \"${APP_BIN}\" (must contain arm64 and x86_64)"
else
  (
    cd "${BUNDLE_DIR}/b1-tauri-linux"
    cargo tauri build --target universal-apple-darwin --config src-tauri/tauri.macos.conf.json
  )
  LIPO_OUT="$(lipo -info "${APP_BIN}")"
  echo "${LIPO_OUT}"
  if [[ "${LIPO_OUT}" != *"arm64"* || "${LIPO_OUT}" != *"x86_64"* ]]; then
    echo "ERROR: Universal binary missing arm64 or x86_64 slice" >&2
    exit 20
  fi
fi

echo "[3/3] Copy reports/b3-macos-manual.template.json -> field-outputs/b3-macos-manual.json"
echo "Complete M-IME-01, M-TRAY-01, M-DND-01, M-PERM-01, M-PKG-01 (arm64 + x86_64)."
echo "Return field-outputs/macos.json and field-outputs/b3-macos-manual.json to Linux host."
"""


def render_campus_p0a_sh() -> str:
    return """#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# GridYard-Next Phase 0 campus P0-A authorized two-endpoint guide (NET-01..06)
set -euo pipefail

BUNDLE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MODE=""
BIND_IP=""
TARGET_IP=""
IPV6_TARGET=""
SCENARIO=""
LOCATION=""
OPERATOR=""
OUT_DIR="${BUNDLE_DIR}/field-p0a"

usage() {
  cat <<'EOF'
Usage:
  Responder (wired authorized host):
    ./run-campus-p0a.sh --mode responder --bind <LAN-IPv4>
  Prober (wireless authorized host, rate capped at <=32 pps):
    ./run-campus-p0a.sh --mode prober --target <LAN-IPv4> --scenario NET-01 --location "..." --operator "..." [--ipv6-target <IPv6>]
  Loopback self-test (no campus traffic):
    ./run-campus-p0a.sh --mode self-test
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --mode) MODE="${2:-}"; shift 2 ;;
    --bind) BIND_IP="${2:-}"; shift 2 ;;
    --target) TARGET_IP="${2:-}"; shift 2 ;;
    --ipv6-target) IPV6_TARGET="${2:-}"; shift 2 ;;
    --scenario) SCENARIO="${2:-}"; shift 2 ;;
    --location) LOCATION="${2:-}"; shift 2 ;;
    --operator) OPERATOR="${2:-}"; shift 2 ;;
    --out-dir) OUT_DIR="${2:-}"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown arg: $1" >&2; usage; exit 2 ;;
  esac
done

RESPONDER="${BUNDLE_DIR}/bin/linux-x86_64/responder"
PROBER="${BUNDLE_DIR}/bin/linux-x86_64/prober"
if [[ ! -x "${RESPONDER}" || ! -x "${PROBER}" ]]; then
  echo "Prebuilt Linux binaries missing; build from ${BUNDLE_DIR}/p0-a-net-probe with cargo build --offline --locked --release --bins" >&2
  exit 2
fi

case "${MODE}" in
  self-test)
    mkdir -p "${OUT_DIR}"
    exec "${PROBER}" --loopback-test --rate 32 --timeout-ms 300 \
      --json-out "${OUT_DIR}/loopback.json" --markdown-out "${OUT_DIR}/loopback.md"
    ;;
  responder)
    if [[ -z "${BIND_IP}" || "${BIND_IP}" == "0.0.0.0" || "${BIND_IP}" == "::" ]]; then
      echo "ERROR: --bind must be a specific unicast LAN address (not 0.0.0.0 / ::)" >&2
      exit 2
    fi
    exec "${RESPONDER}" --bind "${BIND_IP}" --tcp-ports 35100,443 --udp-ports 45678,5353,45679 --timeout-ms 800
    ;;
  prober)
    if [[ -z "${TARGET_IP}" || -z "${SCENARIO}" || -z "${LOCATION}" || -z "${OPERATOR}" ]]; then
      echo "ERROR: --target, --scenario (NET-01..06), --location, and --operator are required" >&2
      exit 2
    fi
    case "${SCENARIO}" in
      NET-01|NET-02|NET-03|NET-04|NET-05|NET-06) ;;
      *) echo "ERROR: invalid scenario ${SCENARIO}" >&2; exit 2 ;;
    esac
    mkdir -p "${OUT_DIR}"
    ARGS=(
      --target "${TARGET_IP}" --ipv4-target "${TARGET_IP}"
      --scenario "${SCENARIO}" --location "${LOCATION}"
      --rate 32 --timeout-ms 800 --operator "${OPERATOR}"
      --evidence "${OUT_DIR}/${SCENARIO}.json"
      --json-out "${OUT_DIR}/${SCENARIO}.json"
      --markdown-out "${OUT_DIR}/${SCENARIO}.md"
    )
    if [[ -n "${IPV6_TARGET}" ]]; then
      ARGS+=(--ipv6-target "${IPV6_TARGET}")
    fi
    exec "${PROBER}" "${ARGS[@]}"
    ;;
  *)
    usage
    exit 2
    ;;
esac
"""


def find_p0a_binaries(repo_root: Path) -> tuple[Path | None, Path | None]:
    candidates = (
        repo_root / "target/phase0/p0-a-release-recheck-20261218/release",
        repo_root / "target/phase0/p0-a-release-recheck/release",
        repo_root / "target/phase0/p0-a-cargo-target/release",
    )
    for directory in candidates:
        resp = directory / "responder"
        prob = directory / "prober"
        if resp.is_file() and prob.is_file():
            return resp, prob
    return None, None


def create_zip(bundle_dir: Path, archive_path: Path) -> None:
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    if archive_path.exists():
        archive_path.unlink()
    with zipfile.ZipFile(archive_path, mode="w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path in sorted(p for p in bundle_dir.rglob("*") if p.is_file()):
            arcname = f"{bundle_dir.name}/{path.relative_to(bundle_dir).as_posix()}"
            zf.write(path, arcname=arcname)


def create_targz(bundle_dir: Path, archive_path: Path) -> None:
    archive_path.parent.mkdir(parents=True, exist_ok=True)
    if archive_path.exists():
        archive_path.unlink()
    with tarfile.open(archive_path, mode="w:gz") as tf:
        for path in sorted(p for p in bundle_dir.rglob("*") if p.is_file()):
            arcname = f"{bundle_dir.name}/{path.relative_to(bundle_dir).as_posix()}"
            tf.add(path, arcname=arcname, recursive=False)


def audit_bundle_hygiene(bundle_dir: Path) -> list[str]:
    issues: list[str] = []
    manifest_path = bundle_dir / "MANIFEST.sha256"
    if not manifest_path.is_file():
        return [f"missing MANIFEST.sha256 in {bundle_dir}"]

    for current, dirnames, filenames in os.walk(bundle_dir, followlinks=False):
        rel_dir = Path(current).relative_to(bundle_dir)
        for d in dirnames:
            if d in EXCLUDED_DIRS:
                issues.append(f"forbidden directory leaked: {(rel_dir / d).as_posix()}")
        for f in filenames:
            if is_forbidden_name(f):
                issues.append(f"forbidden file leaked: {(rel_dir / f).as_posix()}")

    listed: dict[str, str] = {}
    for line in manifest_path.read_text(encoding="utf-8").splitlines():
        if not line.strip():
            continue
        parts = line.split("  ", 1)
        if len(parts) != 2:
            issues.append(f"malformed manifest line: {line}")
            continue
        expected_hash, rel = parts
        listed[rel] = expected_hash

    actual_files = {
        p.relative_to(bundle_dir).as_posix(): sha256_file(p)
        for p in sorted(bundle_dir.rglob("*"))
        if p.is_file() and p != manifest_path
    }
    for missing in sorted(set(listed) - set(actual_files)):
        issues.append(f"manifest file missing: {missing}")
    for extra in sorted(set(actual_files) - set(listed)):
        issues.append(f"unlisted file present: {extra}")
    for rel in sorted(set(listed) & set(actual_files)):
        if listed[rel] != actual_files[rel]:
            issues.append(f"SHA-256 mismatch: {rel}")
    return issues


def audit_archive_hygiene(archive_path: Path, bundle_name: str) -> list[str]:
    issues: list[str] = []
    names: list[str] = []
    if archive_path.suffix == ".zip":
        with zipfile.ZipFile(archive_path, "r") as zf:
            names = zf.namelist()
    else:
        with tarfile.open(archive_path, "r:gz") as tf:
            names = [m.name for m in tf.getmembers()]
    prefix = f"{bundle_name}/"
    for name in names:
        rel = name.removeprefix(prefix)
        parts = rel.split("/")
        if any(part in EXCLUDED_DIRS for part in parts[:-1]):
            issues.append(f"archive leaked forbidden dir: {name}")
        if parts and is_forbidden_name(parts[-1]):
            issues.append(f"archive leaked forbidden file: {name}")
    return issues


def export_bundles(repo_root: Path, out_dir: Path) -> dict[str, Any]:
    out_dir.mkdir(parents=True, exist_ok=True)
    protos = repo_root / "docs/phase0/workspace/prototypes"
    kit = repo_root / "docs/phase0/field-kit"
    summary: dict[str, Any] = {"outputDir": str(out_dir.resolve()), "bundles": {}}

    # 1. windows-field-bundle
    win_dir = out_dir / "windows-field-bundle"
    if win_dir.exists():
        shutil.rmtree(win_dir)
    copy_filtered_tree(protos / "m2-fs-atomic", win_dir / "m2-fs-atomic")
    copy_filtered_tree(protos / "b1-tauri-linux", win_dir / "b1-tauri-linux")
    (win_dir / "reports").mkdir(parents=True, exist_ok=True)
    shutil.copy2(kit / "b2-windows-manual.template.json", win_dir / "reports/b2-windows-manual.template.json")
    write_text_exec(win_dir / "run-windows-field.ps1", render_windows_ps1(), executable=False)
    _, win_count = write_manifest(win_dir)
    win_archive = out_dir / "windows-field-bundle.zip"
    create_zip(win_dir, win_archive)
    win_issues = audit_bundle_hygiene(win_dir) + audit_archive_hygiene(win_archive, win_dir.name)
    summary["bundles"]["windows-field-bundle"] = {
        "directory": str(win_dir.resolve()),
        "archive": str(win_archive.resolve()),
        "archiveBytes": win_archive.stat().st_size,
        "archiveSha256": sha256_file(win_archive),
        "manifestFileCount": win_count,
        "hygieneIssues": win_issues,
    }

    # 2. macos-field-bundle
    mac_dir = out_dir / "macos-field-bundle"
    if mac_dir.exists():
        shutil.rmtree(mac_dir)
    copy_filtered_tree(protos / "m2-fs-atomic", mac_dir / "m2-fs-atomic")
    copy_filtered_tree(protos / "b1-tauri-linux", mac_dir / "b1-tauri-linux")
    (mac_dir / "reports").mkdir(parents=True, exist_ok=True)
    shutil.copy2(kit / "b3-macos-manual.template.json", mac_dir / "reports/b3-macos-manual.template.json")
    write_text_exec(mac_dir / "run-macos-field.sh", render_macos_sh(), executable=True)
    _, mac_count = write_manifest(mac_dir)
    mac_archive = out_dir / "macos-field-bundle.tar.gz"
    create_targz(mac_dir, mac_archive)
    mac_issues = audit_bundle_hygiene(mac_dir) + audit_archive_hygiene(mac_archive, mac_dir.name)
    summary["bundles"]["macos-field-bundle"] = {
        "directory": str(mac_dir.resolve()),
        "archive": str(mac_archive.resolve()),
        "archiveBytes": mac_archive.stat().st_size,
        "archiveSha256": sha256_file(mac_archive),
        "manifestFileCount": mac_count,
        "hygieneIssues": mac_issues,
    }

    # 3. campus-p0a-bundle
    p0a_dir = out_dir / "campus-p0a-bundle"
    if p0a_dir.exists():
        shutil.rmtree(p0a_dir)
    copy_filtered_tree(protos / "p0-a-net-probe", p0a_dir / "p0-a-net-probe")
    resp_bin, prob_bin = find_p0a_binaries(repo_root)
    linux_bins_included = False
    if resp_bin is not None and prob_bin is not None:
        bin_dir = p0a_dir / "bin/linux-x86_64"
        bin_dir.mkdir(parents=True, exist_ok=True)
        shutil.copy2(resp_bin, bin_dir / "responder")
        shutil.copy2(prob_bin, bin_dir / "prober")
        os.chmod(bin_dir / "responder", 0o755)
        os.chmod(bin_dir / "prober", 0o755)
        linux_bins_included = True
    (p0a_dir / "reports").mkdir(parents=True, exist_ok=True)
    shutil.copy2(kit / "p0-a-survey.template.json", p0a_dir / "reports/p0-a-survey.template.json")
    write_text_exec(p0a_dir / "run-campus-p0a.sh", render_campus_p0a_sh(), executable=True)
    _, p0a_count = write_manifest(p0a_dir)
    p0a_archive = out_dir / "campus-p0a-bundle.tar.gz"
    create_targz(p0a_dir, p0a_archive)
    p0a_issues = audit_bundle_hygiene(p0a_dir) + audit_archive_hygiene(p0a_archive, p0a_dir.name)
    summary["bundles"]["campus-p0a-bundle"] = {
        "directory": str(p0a_dir.resolve()),
        "archive": str(p0a_archive.resolve()),
        "archiveBytes": p0a_archive.stat().st_size,
        "archiveSha256": sha256_file(p0a_archive),
        "manifestFileCount": p0a_count,
        "linuxBinariesIncluded": linux_bins_included,
        "binarySourceDir": str(resp_bin.parent.resolve()) if resp_bin else None,
        "hygieneIssues": p0a_issues,
    }

    all_issues = [iss for b in summary["bundles"].values() for iss in b["hygieneIssues"]]
    summary["state"] = "Pass" if not all_issues else "Fail"
    (out_dir / "export-summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2, sort_keys=True) + "\n",
        encoding="utf-8",
    )
    return summary


def run_self_test(repo_root: Path) -> int:
    with tempfile.TemporaryDirectory() as tmpdir:
        tmp = Path(tmpdir)
        out = tmp / "bundles"
        summary = export_bundles(repo_root, out)
        if summary["state"] != "Pass":
            print(f"FAIL export hygiene: {summary}", file=sys.stderr)
            return 20

        # Validate shell script syntax with bash -n.
        for rel in ("macos-field-bundle/run-macos-field.sh", "campus-p0a-bundle/run-campus-p0a.sh"):
            script = out / rel
            proc = subprocess.run(["bash", "-n", str(script)], capture_output=True, text=True, check=False)
            if proc.returncode != 0:
                print(f"FAIL bash -n {rel}: {proc.stderr}", file=sys.stderr)
                return 20

        # Validate PowerShell script required tokens.
        ps1 = (out / "windows-field-bundle/run-windows-field.ps1").read_text(encoding="utf-8")
        for token in ("$ErrorActionPreference = 'Stop'", "tauri.windows.conf.json", "Compress-Archive", "windows.json", "W-PKG-01"):
            if token not in ps1:
                print(f"FAIL ps1 missing token: {token}", file=sys.stderr)
                return 20

        # Negative filter test: secrets and build caches must be stripped.
        dirty_src = tmp / "dirty-src"
        (dirty_src / "target").mkdir(parents=True)
        (dirty_src / "target/blob").write_text("x", encoding="utf-8")
        (dirty_src / "gen/schemas").mkdir(parents=True)
        (dirty_src / "gen/schemas/a.json").write_text("{}", encoding="utf-8")
        (dirty_src / "dist").mkdir(parents=True)
        (dirty_src / "dist/app.js").write_text("", encoding="utf-8")
        (dirty_src / "node_modules/pkg").mkdir(parents=True)
        (dirty_src / "node_modules/pkg/index.js").write_text("", encoding="utf-8")
        (dirty_src / "secrets.json").write_text("{}", encoding="utf-8")
        (dirty_src / "cert.der").write_bytes(b"der")
        (dirty_src / "priv.key").write_text("key", encoding="utf-8")
        (dirty_src / "keep.txt").write_text("ok", encoding="utf-8")
        clean_dst = tmp / "clean-dst"
        copy_filtered_tree(dirty_src, clean_dst)
        remaining = sorted(p.relative_to(clean_dst).as_posix() for p in clean_dst.rglob("*") if p.is_file())
        if remaining != ["keep.txt"]:
            print(f"FAIL negative filter leaked: {remaining}", file=sys.stderr)
            return 20

        # Negative manifest audit test: planted secret must fail audit_bundle_hygiene.
        (out / "macos-field-bundle/secrets.json").write_text("{}", encoding="utf-8")
        neg_issues = audit_bundle_hygiene(out / "macos-field-bundle")
        if not neg_issues:
            print("FAIL audit_bundle_hygiene missed planted secrets.json", file=sys.stderr)
            return 20

        print(json.dumps({
            "selfTest": "Pass",
            "bundles": {k: {"files": v["manifestFileCount"], "bytes": v["archiveBytes"]} for k, v in summary["bundles"].items()},
            "bashSyntaxOk": True,
            "negativeFilterOk": True,
            "negativeAuditOk": True,
        }, ensure_ascii=False))
        return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--output-dir", type=Path, default=None)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()

    repo_root = args.root.resolve(strict=True)
    if args.self_test:
        return run_self_test(repo_root)

    out_dir = (args.output_dir or (repo_root / "target/phase0/field-bundles")).resolve()
    if not out_dir.is_relative_to((repo_root / "target/phase0").resolve()):
        print("ERROR: --output-dir must reside inside target/phase0/", file=sys.stderr)
        return 2
    summary = export_bundles(repo_root, out_dir)
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0 if summary["state"] == "Pass" else 20


if __name__ == "__main__":
    raise SystemExit(main())
