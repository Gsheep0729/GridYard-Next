#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Turnkey macOS bootstrap, verification, and packaging script for GridYard-Next.
# Compatible with macOS stock bash 3.2+ and newer bash.
#
# Usage examples:
#   bash ./scripts/setup_macos.sh --check-only
#   bash ./scripts/setup_macos.sh --install-tools
#   bash ./scripts/setup_macos.sh --install-tools --arch universal

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
DIST_DIR="${REPO_ROOT}/target/dist/macos"
REPORT_PATH="${DIST_DIR}/macos-verify-report.txt"

CHECK_ONLY=0
INSTALL_TOOLS=0
SKIP_TESTS=0
SKIP_PACKAGE=0

# Default arch matches host Mac CPU
HOST_ARCH="$(uname -m)"
if [ "${HOST_ARCH}" = "arm64" ]; then
  ARCH="arm64"
else
  ARCH="x64"
fi

usage() {
  cat <<'EOF'
Usage: scripts/setup_macos.sh [--check-only] [--install-tools] [--arch arm64|x64|universal] [--skip-tests] [--skip-package] [--help]

Environment variables:
  CODESIGN_IDENTITY   Optional Apple Developer ID Application identity (ad-hoc unsigned pilot build if omitted)
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --check-only)
      CHECK_ONLY=1
      shift
      ;;
    --install-tools)
      INSTALL_TOOLS=1
      shift
      ;;
    --arch)
      [ $# -ge 2 ] || { echo "error: --arch requires a value" >&2; exit 2; }
      ARCH="$2"
      shift 2
      ;;
    --skip-tests)
      SKIP_TESTS=1
      shift
      ;;
    --skip-package)
      SKIP_PACKAGE=1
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
  arm64|x64|universal) ;;
  *)
    echo "error: unsupported --arch '${ARCH}' (expected arm64|x64|universal)" >&2
    exit 2
    ;;
esac

mkdir -p "${DIST_DIR}"
: > "${REPORT_PATH}"

log_report() {
  printf '%s\n' "$1" | tee -a "${REPORT_PATH}"
}

has_cmd() {
  command -v "$1" >/dev/null 2>&1
}

MISSING_HARD=""
MISSING_TOOLS=""
HAD_FAILURE=0

add_missing_hard() {
  MISSING_HARD="${MISSING_HARD} $1"
}

add_missing_tool() {
  MISSING_TOOLS="${MISSING_TOOLS} $1"
}

run_step() {
  STEP_NAME="$1"
  STEP_DIR="$2"
  shift 2
  log_report ""
  echo "==> ${STEP_NAME}"
  if (cd "${STEP_DIR}" && "$@"); then
    log_report "[PASS] ${STEP_NAME}"
  else
    RC=$?
    log_report "[FAIL] ${STEP_NAME} (exit ${RC})"
    HAD_FAILURE=1
  fi
}

log_report "GridYard-Next macOS Verification Report ($(date -u '+%Y-%m-%dT%H:%M:%SZ'))"
log_report "RepoRoot: ${REPO_ROOT}"
log_report "OS: $(uname -srm)"
log_report "Arch target: ${ARCH}"
if has_cmd sw_vers; then
  log_report "macOS: $(sw_vers -productName) $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
fi
log_report ""
log_report "--- Environment Check ---"

if [ "$(uname -s)" != "Darwin" ]; then
  log_report "[WARN] Not running on macOS (detected $(uname -s)); full build/packaging requires Darwin."
fi

if has_cmd git; then
  log_report "[OK] git: $(git --version) (branch=$(git -C "${REPO_ROOT}" branch --show-current), HEAD=$(git -C "${REPO_ROOT}" rev-parse --short HEAD))"
else
  log_report "[MISSING] git -> xcode-select --install"
  add_missing_hard "git"
fi

if [ "$(uname -s)" = "Darwin" ]; then
  if xcode-select -p >/dev/null 2>&1; then
    log_report "[OK] Xcode Command Line Tools: $(xcode-select -p)"
  else
    log_report "[MISSING] Xcode Command Line Tools -> xcode-select --install"
    add_missing_hard "xcode-clt"
  fi
  for tool in hdiutil codesign lipo; do
    if has_cmd "${tool}"; then
      log_report "[OK] macOS tool: ${tool}"
    else
      log_report "[MISSING] macOS tool: ${tool}"
      add_missing_hard "${tool}"
    fi
  done
fi

if has_cmd rustc && has_cmd cargo; then
  RUSTC_VER="$(rustc --version)"
  log_report "[OK] Rust: ${RUSTC_VER} / $(cargo --version)"
  RUSTC_MAJ="$(printf '%s' "${RUSTC_VER}" | sed -n 's/^rustc \([0-9]*\)\.\([0-9]*\).*/\1/p')"
  RUSTC_MIN="$(printf '%s' "${RUSTC_VER}" | sed -n 's/^rustc \([0-9]*\)\.\([0-9]*\).*/\2/p')"
  if [ -n "${RUSTC_MAJ}" ] && [ -n "${RUSTC_MIN}" ]; then
    if [ "${RUSTC_MAJ}" -lt 1 ] || { [ "${RUSTC_MAJ}" -eq 1 ] && [ "${RUSTC_MIN}" -lt 100 ]; }; then
      log_report "[WARN] Rust < 1.100 detected (root workspace requires edition 2024 / rust-version 1.100); run: rustup update stable"
      add_missing_tool "rust-update"
    fi
  fi
  if has_cmd rustup; then
    COMPS="$(rustup component list --installed)"
    if printf '%s\n' "${COMPS}" | grep -q 'clippy'; then
      log_report "[OK] rustup component: clippy"
    else
      log_report "[MISSING] clippy -> rustup component add clippy"
      add_missing_tool "clippy"
    fi
    if printf '%s\n' "${COMPS}" | grep -q 'rustfmt'; then
      log_report "[OK] rustup component: rustfmt"
    else
      log_report "[MISSING] rustfmt -> rustup component add rustfmt"
      add_missing_tool "rustfmt"
    fi
  fi
else
  log_report "[MISSING] rustc/cargo -> curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
  add_missing_hard "rust"
fi

if has_cmd node && has_cmd npm; then
  log_report "[OK] Node.js: $(node --version) / npm $(npm --version)"
else
  log_report "[MISSING] node/npm -> brew install node@22"
  add_missing_hard "node"
fi

if has_cmd python3; then
  log_report "[OK] Python: $(python3 --version)"
else
  log_report "[MISSING] python3 -> xcode-select --install or brew install python@3.12"
  add_missing_hard "python3"
fi

if has_cmd cargo-deny; then
  log_report "[OK] cargo-deny found"
else
  log_report "[MISSING] cargo-deny -> cargo install cargo-deny --locked"
  add_missing_tool "cargo-deny"
fi

if has_cmd tsc || [ -x "${REPO_ROOT}/apps/web-ui/node_modules/.bin/tsc" ]; then
  log_report "[OK] tsc (TypeScript) found"
else
  log_report "[MISSING] tsc -> npm install -g typescript@5"
  add_missing_tool "typescript"
fi

if has_cmd license-checker || has_cmd license-checker-rseidelsohn; then
  log_report "[OK] license-checker(-rseidelsohn) found"
else
  log_report "[MISSING] license-checker-rseidelsohn -> npm install -g license-checker-rseidelsohn"
  add_missing_tool "license-checker-rseidelsohn"
fi

if [ "${INSTALL_TOOLS}" -eq 1 ] && [ -z "${MISSING_HARD}" ]; then
  log_report ""
  log_report "--- Installing missing Rust/npm CLI tools ---"
  case " ${MISSING_TOOLS} " in
    *" rust-update "*) run_step "rustup update stable" "${REPO_ROOT}" rustup update stable ;;
  esac
  case " ${MISSING_TOOLS} " in
    *" clippy "*|*" rustfmt "*) run_step "rustup component add clippy rustfmt" "${REPO_ROOT}" rustup component add clippy rustfmt ;;
  esac
  case " ${MISSING_TOOLS} " in
    *" cargo-deny "*) run_step "cargo install cargo-deny --locked" "${REPO_ROOT}" cargo install cargo-deny --locked ;;
  esac
  case " ${MISSING_TOOLS} " in
    *" typescript "*|*" license-checker-rseidelsohn "*) run_step "npm install -g typescript@5 license-checker-rseidelsohn" "${REPO_ROOT}" npm install -g typescript@5 license-checker-rseidelsohn ;;
  esac
fi

if [ "${CHECK_ONLY}" -eq 1 ]; then
  log_report ""
  log_report "CheckOnly completed; no build or packaging steps executed."
  echo "Report saved to: ${REPORT_PATH}"
  if [ -n "${MISSING_HARD}" ]; then
    exit 2
  fi
  exit 0
fi

if [ -n "${MISSING_HARD}" ]; then
  log_report ""
  log_report "[BLOCKED] Install missing core prerequisites first:${MISSING_HARD}"
  echo "Report saved to: ${REPORT_PATH}"
  exit 2
fi

if [ "$(uname -s)" != "Darwin" ]; then
  log_report ""
  log_report "[BLOCKED] Full macOS build/package requires Darwin host."
  echo "Report saved to: ${REPORT_PATH}"
  exit 2
fi

log_report ""
log_report "--- Verification & Build ---"

CORE_TARGET="${CARGO_TARGET_DIR:-${REPO_ROOT}/target/p1}"
TAURI_TARGET="${GY_TAURI_TARGET_DIR:-${REPO_ROOT}/target/p1-tauri}"

run_step "Verify brand icons (PNG/SVG/ICO/ICNS)" "${REPO_ROOT}" python3 scripts/render_brand_icons.py --check
run_step "SBOM script self-test" "${REPO_ROOT}" python3 scripts/generate_sbom.py --self-test
run_step "apps/web-ui npm ci" "${REPO_ROOT}/apps/web-ui" npm ci
run_step "apps/web-ui typecheck" "${REPO_ROOT}/apps/web-ui" node scripts/typecheck.mjs
run_step "apps/web-ui build --check-portal" "${REPO_ROOT}/apps/web-ui" node scripts/build.mjs --check-portal
if [ "${SKIP_TESTS}" -eq 0 ]; then
  run_step "apps/web-ui node --test" "${REPO_ROOT}/apps/web-ui" sh -c 'node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs'
fi

run_step "Root workspace cargo fmt --check" "${REPO_ROOT}" cargo fmt --all -- --check
run_step "Root workspace clippy (-D warnings)" "${REPO_ROOT}" env CARGO_TARGET_DIR="${CORE_TARGET}" cargo clippy --workspace --all-targets -- -D warnings
run_step "gridyard-fs-atomic audit-guard clippy" "${REPO_ROOT}" env CARGO_TARGET_DIR="${CORE_TARGET}" cargo clippy -p gridyard-fs-atomic --features audit-guard --all-targets -- -D warnings
run_step "gridyard-net audit-guard clippy" "${REPO_ROOT}" env CARGO_TARGET_DIR="${CORE_TARGET}" cargo clippy -p gridyard-net --features audit-guard --all-targets -- -D warnings
run_step "gridyard-web-portal test-util clippy" "${REPO_ROOT}" env CARGO_TARGET_DIR="${CORE_TARGET}" cargo clippy -p gridyard-web-portal --features test-util --all-targets -- -D warnings
if [ "${SKIP_TESTS}" -eq 0 ]; then
  run_step "Root workspace cargo test (incl. macos.rs BASE-005 & F_FULLFSYNC)" "${REPO_ROOT}" env CARGO_TARGET_DIR="${CORE_TARGET}" cargo test --workspace
fi
run_step "Root workspace cargo-deny licenses" "${REPO_ROOT}" cargo deny --locked check licenses

TAURI_DIR="${REPO_ROOT}/apps/desktop-tauri/src-tauri"
run_step "Desktop Tauri cargo fmt --check" "${TAURI_DIR}" cargo fmt -- --check
run_step "Desktop Tauri clippy (-D warnings)" "${TAURI_DIR}" env CARGO_TARGET_DIR="${TAURI_TARGET}" cargo clippy --all-targets -- -D warnings
if [ "${SKIP_TESTS}" -eq 0 ]; then
  run_step "Desktop Tauri cargo test" "${TAURI_DIR}" env CARGO_TARGET_DIR="${TAURI_TARGET}" cargo test
fi
run_step "Desktop Tauri cargo-deny licenses" "${TAURI_DIR}" cargo deny --locked check licenses

if [ "${SKIP_PACKAGE}" -eq 1 ]; then
  log_report "[SKIP] scripts/package_macos.sh (skipped by --skip-package)"
elif [ "${HAD_FAILURE}" -ne 0 ]; then
  log_report "[SKIP] scripts/package_macos.sh (skipped due to earlier test/check failures)"
else
  if [ "${SKIP_TESTS}" -eq 1 ]; then
    run_step "Package macOS artifacts (scripts/package_macos.sh --arch ${ARCH} --skip-tests)" "${REPO_ROOT}" bash scripts/package_macos.sh --arch "${ARCH}" --skip-tests
  else
    run_step "Package macOS artifacts (scripts/package_macos.sh --arch ${ARCH})" "${REPO_ROOT}" bash scripts/package_macos.sh --arch "${ARCH}"
  fi
fi

log_report ""
log_report "--- Next Steps (P0-B3 & P0-M2 Field Verification, 1.x track) ---"
log_report "1. Check outputs in: target/dist/macos/"
log_report "2. Run P0-M2 (macOS fs_atomic) per docs/phase0/workspace/prototypes/m2-fs-atomic/README.md -> save macos.json"
log_report "3. For universal builds, run: lipo -info target/dist/macos/gridyard-server"
log_report "4. Run P0-B3 manual GUI checklist using docs/phase0/field-kit/b3-macos-manual.template.json"
log_report "5. Attach target/dist/macos/macos-verify-report.txt when reporting results back"

echo ""
echo "==> Full report written to: ${REPORT_PATH}"
if [ "${HAD_FAILURE}" -ne 0 ]; then
  exit 1
fi
exit 0
