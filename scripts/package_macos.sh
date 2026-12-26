#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# End-to-end macOS build & packaging script (bash 3.2+ compatible).
# Produces under target/dist/macos/:
#   - gridyard-server (release headless coordinator / blind relay)
#   - GridYard_<version>_<arch>.dmg (ad-hoc pilot bundle unless CODESIGN_IDENTITY is set)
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
  CODESIGN_IDENTITY   Apple Developer ID Application identity (ad-hoc if omitted, no notarization)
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

# Resolve relative overrides once, before entering either Cargo workspace.
absolute_path() { case "$1" in /*) printf '%s\n' "$1" ;; *) printf '%s/%s\n' "$PWD" "$1" ;; esac; }
[[ -n "$OUT_DIR" ]] || { echo 'error: empty output path' >&2; exit 2; }
OUT_DIR="$(absolute_path "$OUT_DIR")"
TAURI_DIR="$REPO_ROOT/apps/desktop-tauri/src-tauri"
CORE_TARGET_DIR="$(absolute_path "${CARGO_TARGET_DIR:-$REPO_ROOT/target/p1}")"
TAURI_TARGET_DIR="$(absolute_path "${GY_TAURI_TARGET_DIR:-$REPO_ROOT/target/p1-tauri}")"
VERSION="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["version"])' "$TAURI_DIR/tauri.conf.json")"
DMG="GridYard_${VERSION}_${ARCH}.dmg"
export CARGO_NET_OFFLINE="${CARGO_NET_OFFLINE:-false}"
SBOM_MODE=--online
if [[ "$CARGO_NET_OFFLINE" == true ]]; then SBOM_MODE=--offline; fi
echo "==> GridYard macOS $VERSION ($RUST_TARGETS) -> $OUT_DIR"
if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  echo 'Developer ID signing requested. This script does not notarize.'
else
  echo 'Local pilot only: ad-hoc code signing, no Developer ID or notarization.'
fi
if ((DRY_RUN)); then
  echo "[dry-run] npm ci, typecheck, portal parity, skip tests=$SKIP_TESTS"
  echo "[dry-run] python3 -I scripts/render_brand_icons.py --check"
  echo "[dry-run] python3 -I scripts/generate_sbom.py $SBOM_MODE --output sbom.json --check-licenses"
  echo "[dry-run] build and verify desktop (--features tauri/custom-protocol) and server: $RUST_TARGETS"
  echo "[dry-run] codesign and verify GridYard.app + gridyard-server, hdiutil create/verify $DMG, SHA256SUMS.txt"
  exit 0
fi
if [[ "$(uname -s)" != Darwin ]]; then echo 'error: macOS required (or use --dry-run)' >&2; exit 1; fi
xcode-select -p >/dev/null
xcrun --sdk macosx --show-sdk-path >/dev/null
for tool in hdiutil codesign lipo plutil shasum; do
  command -v "$tool" >/dev/null || { echo "Missing tool: $tool" >&2; exit 2; }
done
cd "$REPO_ROOT"
mkdir -p "$OUT_DIR"
stage="$(mktemp -d "$OUT_DIR/.package.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/image/GridYard.app"
binary="$app/Contents/MacOS/gridyard-desktop"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources"

echo '==> Verify frontend, icons and software inventory'
(
  cd apps/web-ui
  npm ci
  node scripts/typecheck.mjs
  node scripts/build.mjs --check-portal
  if ((!SKIP_TESTS)); then
    node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs
  fi
)
python3 -I scripts/render_brand_icons.py --check
python3 -I scripts/generate_sbom.py "$SBOM_MODE" --output "$stage/sbom.json" --check-licenses

server_slices=()
desktop_slices=()
cpus=()
for target in $RUST_TARGETS; do
  echo "==> Build $target"
  rustup target add "$target"
  CARGO_TARGET_DIR="$CORE_TARGET_DIR" cargo build --release --locked -p gridyard-server --target "$target"
  # Match the production mode selected by 'cargo tauri build' for each slice.
  (cd "$TAURI_DIR" && CARGO_TARGET_DIR="$TAURI_TARGET_DIR" cargo build --release --locked --features tauri/custom-protocol --target "$target")
  server_slices+=("$CORE_TARGET_DIR/$target/release/gridyard-server")
  desktop_slices+=("$TAURI_TARGET_DIR/$target/release/gridyard-desktop-tauri")
  if [[ "$target" == aarch64-* ]]; then cpus+=(arm64); else cpus+=(x86_64); fi
done
assemble() {
  local dest="$1"
  shift
  if [[ $# -eq 1 ]]; then cp "$1" "$dest"; else lipo -create "$@" -output "$dest"; fi
  chmod 0755 "$dest"
  lipo -info "$dest"
  lipo "$dest" -verify_arch "${cpus[@]}"
}
assemble "$stage/gridyard-server" "${server_slices[@]}"
assemble "$binary" "${desktop_slices[@]}"
cp "$TAURI_DIR/icons/icon.icns" "$stage/sbom.json" THIRD_PARTY_NOTICES.md LICENSE-MIT LICENSE-APACHE "$resources/"
python3 -I - "$TAURI_DIR/tauri.conf.json" "$app/Contents/Info.plist" <<'PY'
import json, plistlib, sys
from pathlib import Path
conf = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
info = dict(
    CFBundleName=conf["productName"], CFBundleDisplayName=conf["productName"],
    CFBundleIdentifier=conf["identifier"], CFBundleVersion=conf["version"],
    CFBundleShortVersionString=conf["version"], CFBundleExecutable="gridyard-desktop",
    CFBundleIconFile="icon", CFBundlePackageType="APPL", NSHighResolutionCapable=True,
    LSMinimumSystemVersion=conf["bundle"]["macOS"]["minimumSystemVersion"],
    NSLocalNetworkUsageDescription="GridYard 需要在本地网络查找设备、聊天和收发文件。",
)
Path(sys.argv[2]).write_bytes(plistlib.dumps(info))
PY
plutil -lint "$app/Contents/Info.plist"
# lipo changes executable bytes. Sign only after both slices and all resources are final.
for item in "$stage/gridyard-server" "$app"; do
  if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
    codesign --force --options runtime --timestamp --sign "$CODESIGN_IDENTITY" "$item"
  else
    codesign --force --sign - "$item"
  fi
  codesign --verify --strict --all-architectures --verbose=2 "$item"
done
ln -s /Applications "$stage/image/Applications"
hdiutil create -volname "GridYard $VERSION" -srcfolder "$stage/image" -format UDZO "$stage/$DMG"
if [[ -n "${CODESIGN_IDENTITY:-}" ]]; then
  codesign --force --timestamp --sign "$CODESIGN_IDENTITY" "$stage/$DMG"
  codesign --verify --verbose=2 "$stage/$DMG"
fi
hdiutil verify "$stage/$DMG"
(cd "$stage" && shasum -a 256 gridyard-server "$DMG" sbom.json > SHA256SUMS.txt)
for file in gridyard-server "$DMG" sbom.json SHA256SUMS.txt; do
  mv -f "$stage/$file" "$OUT_DIR/$file"
done
(cd "$OUT_DIR" && shasum -a 256 -c SHA256SUMS.txt)
