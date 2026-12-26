#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# End-to-end reproducible Linux desktop packaging pipeline:
#   1. apps/web-ui typecheck + build --check-portal (+ node --test unless --skip-tests)
#   2. Brand icon verification (regenerates icons first if missing or mode != 0644)
#   3. Unified SBOM generation with strict license checks
#   4. Standalone gridyard-desktop-tauri release build (fails on compiler warnings)
#   5. .deb assembly + extraction/ldd/icon/compliance-doc audit via build_deb.py

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${GY_DIST_DIR:-${REPO_ROOT}/target/dist/linux}"
DRY_RUN=0
SKIP_TESTS=0

usage() {
  cat <<'EOF'
Usage: scripts/package_linux.sh [--out-dir <path>] [--skip-tests] [--dry-run] [--help]

Environment overrides:
  CARGO_HOME            Cargo home directory (auto-detects target/phase0/cargo-home)
  GY_TAURI_TARGET_DIR   Desktop shell target directory (default: target/p1-tauri)
  GY_DIST_DIR           Output directory (default: target/dist/linux)
  GY_OFFLINE=1          Force offline cargo/npm mode
  GY_ONLINE=1           Disable auto --offline even if target/phase0/cargo-home exists
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out-dir)
      [[ $# -ge 2 ]] || { echo "error: --out-dir requires a value" >&2; exit 2; }
      OUT_DIR="$2"
      shift 2
      ;;
    --skip-tests)
      SKIP_TESTS=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --help|-h)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown flag: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

REPO_CARGO_HOME="${REPO_ROOT}/target/phase0/cargo-home"
OFFLINE_FLAG=""
SBOM_MODE_FLAG=""
if [[ -z "${CARGO_HOME:-}" && -d "${REPO_CARGO_HOME}" ]]; then
  export CARGO_HOME="${REPO_CARGO_HOME}"
  if [[ "${GY_ONLINE:-0}" == "1" ]]; then
    SBOM_MODE_FLAG="--online"
  else
    OFFLINE_FLAG="--offline"
    SBOM_MODE_FLAG="--offline"
  fi
elif [[ "${GY_OFFLINE:-0}" == "1" ]]; then
  OFFLINE_FLAG="--offline"
  SBOM_MODE_FLAG="--offline"
elif [[ "${GY_ONLINE:-0}" == "1" ]]; then
  SBOM_MODE_FLAG="--online"
elif [[ "${CARGO_HOME:-}" == "${REPO_CARGO_HOME}" ]]; then
  OFFLINE_FLAG="--offline"
  SBOM_MODE_FLAG="--offline"
fi

TAURI_MANIFEST_DIR="${REPO_ROOT}/apps/desktop-tauri/src-tauri"
TAURI_TARGET_DIR="${GY_TAURI_TARGET_DIR:-${REPO_ROOT}/target/p1-tauri}"
VERSION="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' "${TAURI_MANIFEST_DIR}/tauri.conf.json")"
ARCH="$(dpkg --print-architecture)"
SBOM_PATH="${OUT_DIR}/sbom.json"
DEB_PATH="${OUT_DIR}/gridyard-desktop_${VERSION}_${ARCH}.deb"
DEB_REPORT_PATH="${OUT_DIR}/deb-report.json"
TAURI_BIN="${TAURI_TARGET_DIR}/release/gridyard-desktop-tauri"
ICON_PATH="${TAURI_MANIFEST_DIR}/icons/icon.png"

CARGO_BUILD_CMD=(cargo build --release --locked --features tauri/custom-protocol)
if [[ -n "${OFFLINE_FLAG}" ]]; then
  CARGO_BUILD_CMD+=("${OFFLINE_FLAG}")
fi

SBOM_CMD=(python3 "${REPO_ROOT}/scripts/generate_sbom.py" --output "${SBOM_PATH}" --check-licenses)
if [[ -n "${SBOM_MODE_FLAG}" ]]; then
  SBOM_CMD+=("${SBOM_MODE_FLAG}")
fi

echo "==> GridYard Linux desktop packaging pipeline"
echo "    VERSION          = ${VERSION}"
echo "    ARCH             = ${ARCH}"
echo "    CARGO_HOME       = ${CARGO_HOME:-<default>}"
echo "    TAURI_TARGET_DIR = ${TAURI_TARGET_DIR}"
echo "    OFFLINE_FLAG     = ${OFFLINE_FLAG:-<none>}"
echo "    OUT_DIR          = ${OUT_DIR}"
echo "    SKIP_TESTS       = ${SKIP_TESTS}"

if [[ "${DRY_RUN}" == "1" ]]; then
  echo "[dry-run] (cd ${REPO_ROOT}/apps/web-ui && node scripts/typecheck.mjs)"
  echo "[dry-run] (cd ${REPO_ROOT}/apps/web-ui && node scripts/build.mjs --check-portal)"
  if [[ "${SKIP_TESTS}" == "0" ]]; then
    echo "[dry-run] (cd ${REPO_ROOT}/apps/web-ui && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs)"
  fi
  echo "[dry-run] python3 ${REPO_ROOT}/scripts/render_brand_icons.py --check (fallback render on missing/mode mismatch)"
  echo "[dry-run] ${SBOM_CMD[*]}"
  echo "[dry-run] (cd ${TAURI_MANIFEST_DIR} && CARGO_TARGET_DIR=${TAURI_TARGET_DIR} ${CARGO_BUILD_CMD[*]})"
  echo "[dry-run] python3 ${REPO_ROOT}/apps/desktop-tauri/scripts/build_deb.py --binary ${TAURI_BIN} --icon ${ICON_PATH} --out-deb ${DEB_PATH} --sbom ${SBOM_PATH} --report ${DEB_REPORT_PATH} --version ${VERSION}"
  exit 0
fi

mkdir -p "${OUT_DIR}"

echo "==> [1/5] Frontend typecheck, build, and portal byte-parity check"
(
  cd "${REPO_ROOT}/apps/web-ui"
  node scripts/typecheck.mjs
  node scripts/build.mjs --check-portal
  if [[ "${SKIP_TESTS}" == "0" ]]; then
    node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs
  fi
)

echo "==> [2/5] Brand icon check (docs/design/brand/gridyard-dark.svg)"
if ! python3 "${REPO_ROOT}/scripts/render_brand_icons.py" --check >/dev/null; then
  echo "    icons missing or mode drifted (e.g. fresh checkout umask); regenerating deterministically"
  python3 "${REPO_ROOT}/scripts/render_brand_icons.py" >/dev/null
  python3 "${REPO_ROOT}/scripts/render_brand_icons.py" --check
else
  python3 "${REPO_ROOT}/scripts/render_brand_icons.py" --check
fi

echo "==> [3/5] Unified SBOM generation and license checks"
"${SBOM_CMD[@]}"

echo "==> [4/5] Tauri 2 desktop shell release build (zero warnings)"
TAURI_LOG="$(mktemp -t gy-tauri-release-XXXXXX.log)"
trap 'rm -f "${TAURI_LOG}"' EXIT
(
  cd "${TAURI_MANIFEST_DIR}"
  CARGO_TERM_COLOR=never CARGO_TARGET_DIR="${TAURI_TARGET_DIR}" "${CARGO_BUILD_CMD[@]}" 2>&1 | tee "${TAURI_LOG}"
)
if grep -Eq '^warning(\[|:)' "${TAURI_LOG}"; then
  echo "error: compiler warnings detected in gridyard-desktop-tauri release build" >&2
  exit 1
fi

echo "==> [5/5] Assemble and audit .deb package"
python3 "${REPO_ROOT}/apps/desktop-tauri/scripts/build_deb.py" \
  --binary "${TAURI_BIN}" \
  --icon "${ICON_PATH}" \
  --out-deb "${DEB_PATH}" \
  --sbom "${SBOM_PATH}" \
  --report "${DEB_REPORT_PATH}" \
  --version "${VERSION}" >/dev/null

python3 - "${DEB_REPORT_PATH}" "${SBOM_PATH}" <<'PY'
import hashlib, json, sys
from pathlib import Path

deb_report = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
sbom_path = Path(sys.argv[2])
sbom_sha = hashlib.sha256(sbom_path.read_bytes()).hexdigest()

summary = {
    "debPath": deb_report["debPath"],
    "debSizeBytes": deb_report["debSizeBytes"],
    "debSha256": deb_report["debSha256"],
    "binarySha256": deb_report["binarySha256"],
    "extractedShaMatch": deb_report["extractedShaMatch"],
    "lddStatus": deb_report["lddAudit"]["status"],
    "lddTotalLinked": deb_report["lddAudit"]["totalLinked"],
    "lddMissing": len(deb_report["lddAudit"]["missingLibs"]),
    "icons": {k: v["status"] for k, v in deb_report["iconAudit"].items()},
    "docDirMode": deb_report["docDirMode"],
    "docs": {k: v["status"] for k, v in deb_report["docAudit"].items()},
    "sbomPath": str(sbom_path),
    "sbomSizeBytes": sbom_path.stat().st_size,
    "sbomSha256": sbom_sha,
    "status": deb_report["status"],
}
print(json.dumps(summary, indent=2, ensure_ascii=False))
if summary["status"] != "Pass":
    raise SystemExit(1)
PY
