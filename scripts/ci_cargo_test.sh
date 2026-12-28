#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# Run `cargo test` for CI, retrying only the Windows antivirus sharing violation.
#
# Defender real-time protection on GitHub-hosted Windows runners can still hold a freshly linked
# test executable open for scanning when cargo launches it, so the process never starts:
#
#   could not execute process `...\gridyard_net-abc.exe` (never executed)
#   The process cannot access the file because it is being used by another process. (os error 32)
#
# That is an environment verdict, not a test verdict, so the same command is re-run a bounded
# number of times. Failing assertions, compile errors, and every other exit path stay final.

set -u -o pipefail

if [[ $# -lt 1 ]]; then
  echo "Usage: scripts/ci_cargo_test.sh <cargo test arguments...>" >&2
  echo "Environment: GY_CI_TEST_LOG  captured output (default target/ci-cargo-test.log)" >&2
  exit 2
fi

LOG="${GY_CI_TEST_LOG:-target/ci-cargo-test.log}"
mkdir -p "$(dirname "$LOG")" || exit 2

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*|Windows_NT) windows=1 ;;
  *) windows=0 ;;
esac

# Both signature fragments are locale-independent; the prose around them is localized.
locked_signature='(never executed)'
locked_cause='(os error 32)'
test_verdict='test result: FAILED|panicked at|^error\[E[0-9]+\]|^error: linking with|LNK[0-9]{4}'

status=0
for attempt in 1 2 3; do
  status=0
  cargo test "$@" 2>&1 | tee "$LOG" || status=$?
  if [[ "$status" -eq 0 ]]; then
    exit 0
  fi
  if [[ "$windows" -eq 1 && "$attempt" -lt 3 ]] \
    && grep -q -F "$locked_signature" "$LOG" \
    && grep -q -F "$locked_cause" "$LOG" \
    && ! grep -q -E "$test_verdict" "$LOG"; then
    note="cargo test: a fresh test executable was still locked by antivirus (attempt ${attempt}/3); retrying in 10s"
    if [[ -n "${GITHUB_ACTIONS:-}" ]]; then
      echo "::notice title=cargo test retry::${note}"
    else
      echo "scripts/ci_cargo_test.sh: ${note}"
    fi
    sleep 10
    continue
  fi
  break
done
exit "$status"
