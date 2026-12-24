#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Build the standalone headless gridyard-server release binary (offline or online).

set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/.." && pwd)"
OUT_DIR="${GY_DIST_DIR:-${REPO_ROOT}/target/dist/linux}"
DRY_RUN=0

usage() {
  cat <<'EOF'
Usage: scripts/build_server_release.sh [--out-dir <path>] [--dry-run] [--help]

Environment overrides:
  CARGO_HOME         Cargo home directory (auto-detects target/phase0/cargo-home)
  CARGO_TARGET_DIR   Root workspace target directory (default: target/p1)
  GY_OFFLINE=1       Force cargo --offline
  GY_ONLINE=1        Disable auto --offline even if target/phase0/cargo-home exists
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out-dir)
      [[ $# -ge 2 ]] || { echo "error: --out-dir requires a value" >&2; exit 2; }
      OUT_DIR="$2"
      shift 2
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
if [[ -z "${CARGO_HOME:-}" && -d "${REPO_CARGO_HOME}" ]]; then
  export CARGO_HOME="${REPO_CARGO_HOME}"
  if [[ "${GY_ONLINE:-0}" != "1" ]]; then
    OFFLINE_FLAG="--offline"
  fi
elif [[ "${GY_OFFLINE:-0}" == "1" ]]; then
  OFFLINE_FLAG="--offline"
elif [[ "${GY_ONLINE:-0}" != "1" && "${CARGO_HOME:-}" == "${REPO_CARGO_HOME}" ]]; then
  OFFLINE_FLAG="--offline"
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target/p1}"
BIN_SRC="${CARGO_TARGET_DIR}/release/gridyard-server"
BIN_DST="${OUT_DIR}/gridyard-server"

BUILD_CMD=(cargo build --release -p gridyard-server --locked)
if [[ -n "${OFFLINE_FLAG}" ]]; then
  BUILD_CMD+=("${OFFLINE_FLAG}")
fi

echo "==> gridyard-server release build"
echo "    REPO_ROOT        = ${REPO_ROOT}"
echo "    CARGO_HOME       = ${CARGO_HOME:-<default>}"
echo "    CARGO_TARGET_DIR = ${CARGO_TARGET_DIR}"
echo "    OFFLINE_FLAG     = ${OFFLINE_FLAG:-<none>}"
echo "    OUT_DIR          = ${OUT_DIR}"

if [[ "${DRY_RUN}" == "1" ]]; then
  echo "[dry-run] (cd ${REPO_ROOT} && ${BUILD_CMD[*]})"
  echo "[dry-run] cp -f ${BIN_SRC} ${BIN_DST}"
  echo "[dry-run] sha256sum ${BIN_DST}"
  echo "[dry-run] ldd ${BIN_DST}"
  exit 0
fi

BUILD_LOG="$(mktemp -t gy-server-build-XXXXXX.log)"
trap 'rm -f "${BUILD_LOG}"' EXIT

(
  cd "${REPO_ROOT}"
  CARGO_TERM_COLOR=never "${BUILD_CMD[@]}" 2>&1 | tee "${BUILD_LOG}"
)

if grep -Eq '^warning(\[|:)' "${BUILD_LOG}"; then
  echo "error: compiler warnings detected in gridyard-server release build" >&2
  exit 1
fi

mkdir -p "${OUT_DIR}"
cp -f "${BIN_SRC}" "${BIN_DST}"
chmod 0755 "${BIN_DST}"

SIZE_BYTES="$(stat -c '%s' "${BIN_DST}")"
SHA256="$(sha256sum "${BIN_DST}" | awk '{print $1}')"
echo "==> Artifact summary"
echo "    path   : ${BIN_DST}"
echo "    size   : ${SIZE_BYTES} bytes"
echo "    sha256 : ${SHA256}"
echo "==> Shared libraries (ldd)"
ldd "${BIN_DST}"
