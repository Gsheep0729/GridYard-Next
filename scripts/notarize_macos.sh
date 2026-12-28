#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Submit, staple, and verify a finalized macOS DMG with App Store Connect API credentials.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/notarize_macos.sh --dmg <path> --key-id <id> --issuer-id <id> --key-p8-base64 <value>

The API key is decoded only into a temporary file and removed on exit.
EOF
}

DMG=""
KEY_ID=""
ISSUER_ID=""
KEY_P8_BASE64=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --dmg) DMG="$2"; shift 2 ;;
    --key-id) KEY_ID="$2"; shift 2 ;;
    --issuer-id) ISSUER_ID="$2"; shift 2 ;;
    --key-p8-base64) KEY_P8_BASE64="$2"; shift 2 ;;
    --help|-h) usage; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
done

[[ -n "$DMG" && -f "$DMG" ]] || { echo 'error: --dmg must point to a file' >&2; exit 2; }
[[ -n "$KEY_ID" && -n "$ISSUER_ID" && -n "$KEY_P8_BASE64" ]] || {
  echo 'error: key id, issuer id, and base64 API key are required' >&2
  exit 2
}

command -v xcrun >/dev/null || { echo 'error: xcrun is required' >&2; exit 2; }
TEMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/gridyard-notary.XXXXXXXX")"
KEY_FILE="$TEMP_DIR/AuthKey_${KEY_ID}.p8"
trap 'rm -rf "$TEMP_DIR"' EXIT
printf '%s' "$KEY_P8_BASE64" | base64 -D > "$KEY_FILE"
chmod 600 "$KEY_FILE"

xcrun notarytool submit "$DMG" \
  --key "$KEY_FILE" \
  --key-id "$KEY_ID" \
  --issuer "$ISSUER_ID" \
  --wait
xcrun stapler staple -v "$DMG"
xcrun stapler validate -v "$DMG"
codesign --verify --verbose=2 "$DMG"
spctl --assess --type open --context context:primary-signature --verbose=4 "$DMG"
echo "Notarized and verified: $DMG"
