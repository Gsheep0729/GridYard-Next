#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Bootstrap and verify on a native Mac. Supports the system Bash 3.2.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$root"
out="$root/target/dist/macos"
report="$out/macos-verify-report.txt"
check=0 install=0 skip_tests=0 skip_package=0
arch=x64
if [[ "$(uname -m)" == arm64 ]]; then arch=arm64; fi

usage() {
  echo "Usage: $0 [--check-only] [--install-tools] [--arch arm64|x64|universal] [--skip-tests] [--skip-package]"
}
while (($#)); do
  case "$1" in
    --check-only) check=1 ;;
    --install-tools) install=1 ;;
    --skip-package) skip_package=1 ;;
    --skip-tests) skip_tests=1 ;;
    --arch) [[ $# -ge 2 ]] || { usage >&2; exit 2; }; arch="$2"; shift ;;
    --help|-h) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
  shift
done
case "$arch" in arm64|x64|universal) ;; *) usage >&2; exit 2 ;; esac

mkdir -p "$out"
: > "$report"
export CARGO_NET_OFFLINE=false
log() { printf '%s\n' "$*" | tee -a "$report"; }
has() { command -v "$1" >/dev/null 2>&1; }
missing=0
need() { log "[MISSING] $1"; missing=1; }
step=prerequisites
finish() {
  local status=$?
  if ((status)); then log "[STOP] $step (exit $status)"; fi
  printf 'Report: %s\n' "$report"
}
trap finish EXIT
run() {
  step="$1"
  shift
  printf '==> %s\n' "$step"
  "$@"
  log "[PASS] $step"
}
log "GridYard $(date -u '+%Y-%m-%dT%H:%M:%SZ') / $(uname -srm) / target $arch"
if [[ "$(uname -s)" != Darwin ]]; then
  log '[BLOCKED] Native macOS required. For a build plan use package_macos.sh --dry-run.'
  exit 2
fi
for tool in git xcrun hdiutil codesign lipo plutil shasum rustup rustc cargo node npm python3; do
  if has "$tool"; then log "[OK] $tool"; else need "$tool"; fi
done
if ! xcode-select -p >/dev/null 2>&1 || ! xcrun --find clang >/dev/null 2>&1 ||
    ! xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1; then
  need 'Xcode Command Line Tools and macOS SDK (xcode-select --install)'
fi
if ((missing)); then exit 2; fi
revision="$(git rev-parse --short HEAD)"
log "Revision $revision / macOS $(sw_vers -productVersion) / $(rustc -V) / $(node -v) / $(python3 -I -V)"
if ! python3 -I -c 'import sys; sys.exit(sys.version_info < (3, 10))'; then need 'Python 3.10+'; fi
if ! node -e 'process.exit(Number(process.versions.node.split(".")[0]) < 22 ? 1 : 0)'; then need 'Node.js 22+'; fi
if ! rustc -V | awk -F '[ .]' '$2>1 || ($2==1 && $3>=100) {ok=1} END {exit !ok}'; then
  need 'Rust 1.100+ (rustup update stable)'
fi
if ((missing)); then exit 2; fi
if ((install && !check)); then
  run 'Rust components' rustup component add clippy rustfmt
  if ! has cargo-deny; then run cargo-deny cargo install cargo-deny --locked; fi
  if ! has tsc; then run TypeScript npm install -g typescript@5; fi
  if ! has license-checker && ! has license-checker-rseidelsohn; then
    run license-checker npm install -g license-checker-rseidelsohn
  fi
fi
components="$(rustup component list --installed)"
for tool in clippy rustfmt; do
  if ! grep -Eq "^$tool-" <<<"$components"; then need "$tool"; fi
done
if ! has cargo-deny; then need cargo-deny; fi
if ! has tsc; then need TypeScript; fi
if ! has license-checker && ! has license-checker-rseidelsohn; then need license-checker; fi
if ((missing)); then exit 2; fi
if ((check)); then log '[PASS] Prerequisites only. No install, tests or package.'; exit 0; fi
if ((skip_tests)); then log '[SKIP] Frontend and Rust tests'; fi

run 'Brand icons' python3 -I scripts/render_brand_icons.py --check
run 'Brand icon self-test' python3 -I scripts/render_brand_icons.py --self-test
run 'SBOM self-test' python3 -I scripts/generate_sbom.py --self-test
cd "$root/apps/web-ui"
run 'npm ci' npm ci
run 'TypeScript' node scripts/typecheck.mjs
run 'Embedded portal parity' node scripts/build.mjs --check-portal
if ((!skip_tests)); then
  run 'Frontend tests' node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs
fi
cd "$root"
step='Core dependency boundary'
tree="$(cargo tree --locked -e normal --prefix none)"
if [[ -z "$tree" ]] || grep -Eq '^(tauri|wry|tao|gtk|webkit2gtk|electron)(-| )' <<<"$tree"; then
  log '[FAIL] Missing tree or GUI dependency in root'
  exit 1
fi
log '[PASS] ROOT_TREE_ZERO_GUI_OK'
run 'Root rustfmt' cargo fmt --all -- --check
run 'Root clippy' cargo clippy --locked --workspace --all-targets -- -D warnings
for crate in gridyard-fs-atomic gridyard-net gridyard-web-portal; do
  feature=audit-guard
  if [[ "$crate" == gridyard-web-portal ]]; then feature=test-util; fi
  run "$crate $feature" cargo clippy --locked -p "$crate" --features "$feature" --all-targets -- -D warnings
done
if ((!skip_tests)); then run 'Core tests including renamex_np and F_FULLFSYNC' cargo test --locked --workspace; fi
run 'Core licenses' cargo deny --locked check licenses

step='Desktop dependencies'
cd "$root/apps/desktop-tauri/src-tauri"
tree="$(cargo tree --locked -e normal --depth 1 --prefix none)"
for plugin in tauri-plugin-dialog tauri-plugin-notification tauri-plugin-opener; do
  if ! grep -Eq "^$plugin v2\." <<<"$tree"; then log "[FAIL] Missing $plugin v2"; exit 1; fi
  log "[OK] $plugin v2"
done
target="${GY_TAURI_TARGET_DIR:-$root/target/p1-tauri}"
run 'Desktop rustfmt' cargo fmt -- --check
run 'Desktop clippy' env CARGO_TARGET_DIR="$target" cargo clippy --locked --all-targets -- -D warnings
if ((!skip_tests)); then run 'Desktop tests' env CARGO_TARGET_DIR="$target" cargo test --locked; fi
run 'Desktop licenses' cargo deny --locked check licenses
cd "$root"
if ((skip_package)); then
  log '[SKIP] Package'
  run 'Unified SBOM' python3 -I scripts/generate_sbom.py --online --output target/macos-verify-sbom.json --check-licenses
else
  # Tests were run above unless explicitly skipped by the operator.
  run "Package $arch" bash scripts/package_macos.sh --arch "$arch" --out-dir "$out" --skip-tests
fi
log 'Manual checks remain: Notification Center, Finder reveal, WKWebView glass/solid, P0-B3, P0-M2 and P0-A.'
log 'See MACOS-START-HERE.md. Packages are not notarized.'
