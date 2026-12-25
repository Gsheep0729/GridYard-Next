#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# End-to-end macOS build & packaging script (bash 3.2+ compatible).
# Produces under target/dist/macos/:
#   - gridyard-server (release headless coordinator / blind relay)
#   - GridYard_<version>_<arch>.dmg (unsigned pilot bundle unless CODESIGN_IDENTITY is set)
#   - sbom.json + SHA256SUMS.txt

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${GY_DIST_DIR:-${REPO_ROOT}/target/dist/macos}"
ARCH="arm64"
DRY_RUN=0
SKIP_TESTS=0

usage() {
  cat <<'EOF'
Usage: scripts/package_macos.sh [--arch arm64|x64|universal] [--out-dir <path>] [--skip-tests] [--dry-run] [--help]

Optional signing environment variables:
  CODESIGN_IDENTITY   Apple Developer ID Application identity (ad-hoc unsigned if omitted)
  GY_TAURI_TARGET_DIR Override desktop shell target dir (default: target/p1-tauri)
  CARGO_TARGET_DIR    Override core workspace target dir (default: target/p1)
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --arch)
      [ $# -ge 2 ] || { echo "error: --arch requires a value" >&2; exit 2; }
      ARCH="$2"
      shift 2
      ;;
    --out-dir)
      [ $# -ge 2 ] || { echo "error: --out-dir requires a value" >&2; exit 2; }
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

case "${ARCH}" in
  arm64)
    RUST_TARGETS="aarch64-apple-darwin"
    ;;
  x64)
    RUST_TARGETS="x86_64-apple-darwin"
    ;;
  universal)
    RUST_TARGETS="aarch64-apple-darwin x86_64-apple-darwin"
    ;;
  *)
    echo "error: unsupported --arch '${ARCH}' (expected arm64|x64|universal)" >&2
    exit 2
    ;;
esac

TAURI_DIR="${REPO_ROOT}/apps/desktop-tauri/src-tauri"
CORE_TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target/p1}"
TAURI_TARGET_DIR="${GY_TAURI_TARGET_DIR:-${REPO_ROOT}/target/p1-tauri}"
VERSION="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' "${TAURI_DIR}/tauri.conf.json")"
SBOM_PATH="${OUT_DIR}/sbom.json"
DMG_PATH="${OUT_DIR}/GridYard_${VERSION}_${ARCH}.dmg"
SERVER_OUT="${OUT_DIR}/gridyard-server"
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-false}"

echo "==> GridYard macOS packaging pipeline"
echo "    VERSION     = ${VERSION}"
echo "    ARCH        = ${ARCH} (${RUST_TARGETS})"
echo "    OUT_DIR     = ${OUT_DIR}"
echo "    SIGNING     = ${CODESIGN_IDENTITY:-<unsigned pilot build>}"
echo "    SKIP_TESTS  = ${SKIP_TESTS}"

if [ "${DRY_RUN}" -eq 1 ]; then
  echo "[dry-run] (cd ${REPO_ROOT}/apps/web-ui && npm ci && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal)"
  echo "[dry-run] python3 ${REPO_ROOT}/scripts/render_brand_icons.py --check"
  echo "[dry-run] python3 ${REPO_ROOT}/scripts/generate_sbom.py --online --output ${SBOM_PATH} --check-licenses"
  echo "[dry-run] build gridyard-server & gridyard-desktop-tauri for: ${RUST_TARGETS}"
  echo "[dry-run] assemble GridYard.app + Contents/Resources/{sbom.json,THIRD_PARTY_NOTICES.md,LICENSE-MIT,LICENSE-APACHE} -> ${DMG_PATH}"
  exit 0
fi

if [ "$(uname -s)" != "Darwin" ]; then
  echo "error: scripts/package_macos.sh must run on macOS (detected $(uname -s)). Use GitHub Actions release.yml or --dry-run." >&2
  exit 1
fi

mkdir -p "${OUT_DIR}"

echo "==> [1/6] Frontend check, build, and tests"
(
  cd "${REPO_ROOT}/apps/web-ui"
  npm ci
  node scripts/typecheck.mjs
  node scripts/build.mjs --check-portal
  if [ "${SKIP_TESTS}" -eq 0 ]; then
    node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs
  fi
)

echo "==> [2/6] Verify cross-platform brand icons (PNG/SVG/ICO/ICNS)"
python3 "${REPO_ROOT}/scripts/render_brand_icons.py" --check

echo "==> [3/6] Unified SBOM generation and license checks"
python3 "${REPO_ROOT}/scripts/generate_sbom.py" --online --output "${SBOM_PATH}" --check-licenses

echo "==> [4/6] Build gridyard-server (release)"
if [ "${ARCH}" = "universal" ]; then
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  (cd "${REPO_ROOT}" && CARGO_TARGET_DIR="${CORE_TARGET_DIR}" cargo build --release -p gridyard-server --locked --target aarch64-apple-darwin)
  (cd "${REPO_ROOT}" && CARGO_TARGET_DIR="${CORE_TARGET_DIR}" cargo build --release -p gridyard-server --locked --target x86_64-apple-darwin)
  lipo -create -output "${SERVER_OUT}" \
    "${CORE_TARGET_DIR}/aarch64-apple-darwin/release/gridyard-server" \
    "${CORE_TARGET_DIR}/x86_64-apple-darwin/release/gridyard-server"
else
  rustup target add "${RUST_TARGETS}"
  (cd "${REPO_ROOT}" && CARGO_TARGET_DIR="${CORE_TARGET_DIR}" cargo build --release -p gridyard-server --locked --target "${RUST_TARGETS}")
  cp -f "${CORE_TARGET_DIR}/${RUST_TARGETS}/release/gridyard-server" "${SERVER_OUT}"
fi
chmod 0755 "${SERVER_OUT}"

echo "==> [5/6] Build GridYard.app (release)"
APP_STAGE="${OUT_DIR}/dmg-stage"
APP_DIR="${APP_STAGE}/GridYard.app"
rm -rf "${APP_STAGE}"
mkdir -p "${APP_DIR}/Contents/MacOS" "${APP_DIR}/Contents/Resources"

if [ "${ARCH}" = "universal" ]; then
  (cd "${TAURI_DIR}" && CARGO_TARGET_DIR="${TAURI_TARGET_DIR}" cargo build --release --locked --target aarch64-apple-darwin)
  (cd "${TAURI_DIR}" && CARGO_TARGET_DIR="${TAURI_TARGET_DIR}" cargo build --release --locked --target x86_64-apple-darwin)
  lipo -create -output "${APP_DIR}/Contents/MacOS/gridyard-desktop" \
    "${TAURI_TARGET_DIR}/aarch64-apple-darwin/release/gridyard-desktop-tauri" \
    "${TAURI_TARGET_DIR}/x86_64-apple-darwin/release/gridyard-desktop-tauri"
else
  (cd "${TAURI_DIR}" && CARGO_TARGET_DIR="${TAURI_TARGET_DIR}" cargo build --release --locked --target "${RUST_TARGETS}")
  cp -f "${TAURI_TARGET_DIR}/${RUST_TARGETS}/release/gridyard-desktop-tauri" "${APP_DIR}/Contents/MacOS/gridyard-desktop"
fi
chmod 0755 "${APP_DIR}/Contents/MacOS/gridyard-desktop"

cp -f "${TAURI_DIR}/icons/icon.icns" "${APP_DIR}/Contents/Resources/icon.icns"
cp -f "${SBOM_PATH}" "${APP_DIR}/Contents/Resources/sbom.json"
cp -f "${REPO_ROOT}/THIRD_PARTY_NOTICES.md" "${APP_DIR}/Contents/Resources/THIRD_PARTY_NOTICES.md"
cp -f "${REPO_ROOT}/LICENSE-MIT" "${APP_DIR}/Contents/Resources/LICENSE-MIT"
cp -f "${REPO_ROOT}/LICENSE-APACHE" "${APP_DIR}/Contents/Resources/LICENSE-APACHE"

cat > "${APP_DIR}/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>GridYard</string>
  <key>CFBundleDisplayName</key><string>GridYard</string>
  <key>CFBundleIdentifier</key><string>com.gridyard.desktop</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleExecutable</key><string>gridyard-desktop</string>
  <key>CFBundleIconFile</key><string>icon</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocalNetworkUsageDescription</key><string>GridYard discovers and transfers files directly with devices on your local network.</string>
</dict>
</plist>
EOF

if [ -n "${CODESIGN_IDENTITY:-}" ]; then
  echo "==> Signing GridYard.app with Developer ID"
  codesign --force --options runtime --deep --sign "${CODESIGN_IDENTITY}" "${APP_DIR}"
else
  echo "==> Ad-hoc signing (unsigned pilot build — local testing only)"
  codesign --force --deep --sign - "${APP_DIR}" || true
fi

echo "==> [6/6] Create DMG and SHA256SUMS.txt"
ln -s /Applications "${APP_STAGE}/Applications"
rm -f "${DMG_PATH}"
hdiutil create -volname "GridYard ${VERSION}" -srcfolder "${APP_STAGE}" -ov -format UDZO "${DMG_PATH}"
rm -rf "${APP_STAGE}"

(
  cd "${OUT_DIR}"
  shasum -a 256 "gridyard-server" "$(basename "${DMG_PATH}")" "sbom.json" > SHA256SUMS.txt
  cat SHA256SUMS.txt
)
