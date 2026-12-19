// SPDX-License-Identifier: MIT OR Apache-2.0
// Deterministic unit tests for pin_input (6-digit PIN input, 5-try 60s lock, refresh persistence).

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import {
  PIN_LENGTH,
  PIN_MAX_ATTEMPTS,
  PIN_LOCK_DURATION_MS,
  createPinState,
  sanitizePinDigits,
  isPinLocked,
  getPinRemainingSeconds,
  applyPinDigit,
  applyPinPaste,
  applyPinBackspace,
  submitPinAttempt,
  persistPinLock,
  restorePinLock,
} from "../dist/components/pin_input.js";

const LOCK_KEY = "gridyard_pin_lock_until_ms";

function createMemoryStorage() {
  const map = new Map();
  return {
    getItem(key) {
      return map.has(key) ? map.get(key) : null;
    },
    setItem(key, value) {
      map.set(key, String(value));
    },
    removeItem(key) {
      map.delete(key);
    },
  };
}

describe("pin_input", () => {
  it("exports canonical security constants", () => {
    assert.equal(PIN_LENGTH, 6);
    assert.equal(PIN_MAX_ATTEMPTS, 5);
    assert.equal(PIN_LOCK_DURATION_MS, 60_000);
  });

  it("sanitizes noisy pasted strings and clamps pasted digits to 6 slots", () => {
    assert.equal(sanitizePinDigits("12a-34 5678"), "12345678");
    assert.equal(sanitizePinDigits("ab-cd"), "");
    assert.equal(sanitizePinDigits("007-9"), "0079");
    assert.equal(sanitizePinDigits("１２３456"), "456");

    const pasted = applyPinPaste(createPinState(null, 1000), 0, "12a-34 5678", 1000);
    assert.equal(pasted.state.digits.join(""), "123456");
    assert.equal(pasted.focusIndex, 5);
  });

  it("handles digit entry, full paste, and backspace semantics", () => {
    let state = createPinState(null, 1000);
    assert.deepEqual(state.digits, ["", "", "", "", "", ""]);

    const digitRes = applyPinDigit(state, 0, "4", 1000);
    state = digitRes.state;
    assert.equal(state.digits[0], "4");
    assert.equal(digitRes.focusIndex, 1);

    const pasted = applyPinPaste(state, 0, "12a-34 5678", 1000).state;
    assert.deepEqual(pasted.digits, ["1", "2", "3", "4", "5", "6"]);

    // Backspace on filled cell clears in place and stays at same index.
    const bsFilled = applyPinBackspace(pasted, 3, 1000);
    assert.equal(bsFilled.state.digits[3], "");
    assert.equal(bsFilled.focusIndex, 3);

    // Backspace on empty cell jumps back and clears the previous cell.
    const bsEmpty = applyPinBackspace(bsFilled.state, 3, 1000);
    assert.equal(bsEmpty.state.digits[2], "");
    assert.equal(bsEmpty.focusIndex, 2);

    // Backspace on index 0 stays at 0 without throwing.
    const emptyState = createPinState(null, 1000);
    const bsZero = applyPinBackspace(emptyState, 0, 1000);
    assert.equal(bsZero.focusIndex, 0);
    assert.deepEqual(bsZero.state.digits, ["", "", "", "", "", ""]);
  });

  it("rejects incomplete PIN as invalid_format without consuming lock", () => {
    const state = applyPinPaste(createPinState(null, 1000), 0, "1234", 1000).state;
    const result = submitPinAttempt(state, "482910", 1000);
    assert.equal(result.state.lastError, "invalid_format");
    assert.equal(result.state.verified, false);
    assert.equal(result.state.failedAttempts, 0);
    assert.equal(isPinLocked(result.state, 1000), false);
    assert.equal(result.state.lockNonce, 0);
  });

  it("does not lock on 4 wrong attempts and locks for 60s on the 5th with shake and digit clear", () => {
    let state = createPinState(null, 10_000);

    for (let i = 1; i <= 4; i += 1) {
      const now = 10_000 + i * 100;
      state = applyPinPaste(state, 0, "111111", now).state;
      const attempt = submitPinAttempt(state, "482910", now);
      state = attempt.state;
      assert.equal(isPinLocked(state, now), false);
      assert.equal(state.failedAttempts, i);
      assert.equal(state.lastError, "wrong_pin");
      assert.equal(state.lockNonce, 0);
      assert.equal(attempt.shouldShake, true);
    }

    const lockAt = 11_000;
    state = applyPinPaste(state, 0, "222222", lockAt).state;
    const fifth = submitPinAttempt(state, "482910", lockAt);
    assert.equal(fifth.shouldShake, true);
    assert.equal(fifth.state.lastError, "locked");
    assert.equal(fifth.state.lockNonce, 1);
    assert.deepEqual(fifth.state.digits, ["", "", "", "", "", ""]);
    assert.equal(isPinLocked(fifth.state, lockAt), true);
    assert.equal(fifth.state.lockedUntilMs, lockAt + PIN_LOCK_DURATION_MS);
    assert.equal(getPinRemainingSeconds(fifth.state, lockAt), 60);
    assert.equal(getPinRemainingSeconds(fifth.state, lockAt + 30_001), 30);

    // Further submissions while locked must neither increment lockNonce nor mutate digits.
    const lockedAttempt = submitPinAttempt(fifth.state, "482910", lockAt + 5_000);
    assert.equal(lockedAttempt.state.lastError, "locked");
    assert.equal(lockedAttempt.state.lockNonce, 1);
    assert.equal(lockedAttempt.shouldShake, false);
    assert.deepEqual(lockedAttempt.state.digits, ["", "", "", "", "", ""]);
    assert.equal(isPinLocked(lockedAttempt.state, lockAt + 5_000), true);
  });

  it("persists and restores lock across simulated reload so 60s lock cannot be bypassed", () => {
    const storage = createMemoryStorage();
    const lockAt = 50_000;
    let state = createPinState(null, lockAt);

    for (let i = 0; i < 5; i += 1) {
      state = applyPinPaste(state, 0, "000000", lockAt).state;
      state = submitPinAttempt(state, "482910", lockAt).state;
    }

    persistPinLock(storage, LOCK_KEY, state, lockAt);

    // Simulate page reload 15s later.
    const reloadAt = lockAt + 15_000;
    const restored = restorePinLock(storage, LOCK_KEY, reloadAt);
    assert.equal(restored, lockAt + PIN_LOCK_DURATION_MS);

    const reloadedState = createPinState(restored, reloadAt);
    assert.equal(isPinLocked(reloadedState, reloadAt), true);
    assert.equal(getPinRemainingSeconds(reloadedState, reloadAt), 45);

    const pastedWhileLocked = applyPinPaste(reloadedState, 0, "482910", reloadAt).state;
    assert.deepEqual(pastedWhileLocked.digits, ["", "", "", "", "", ""]);
    const blockedAfterReload = submitPinAttempt(pastedWhileLocked, "482910", reloadAt);
    assert.equal(blockedAfterReload.state.lastError, "locked");
    assert.equal(blockedAfterReload.state.verified, false);

    // At exactly 60s elapsed, lock expires and correct PIN succeeds.
    const unlockAt = lockAt + PIN_LOCK_DURATION_MS;
    assert.equal(isPinLocked(reloadedState, unlockAt), false);
    assert.equal(getPinRemainingSeconds(reloadedState, unlockAt), 0);

    const unlockedDigits = applyPinPaste(reloadedState, 0, "482910", unlockAt).state;
    const successAfterUnlock = submitPinAttempt(unlockedDigits, "482910", unlockAt);
    assert.equal(successAfterUnlock.state.verified, true);
    assert.equal(successAfterUnlock.state.lastError, null);
    assert.equal(successAfterUnlock.shouldShake, false);
  });

  it("clears expired/corrupted/non-numeric timestamps and clamps tampered future timestamps to 60s", () => {
    const storage = createMemoryStorage();
    const nowMs = 100_000;

    // Expired lock returns null and removes the entry.
    storage.setItem(LOCK_KEY, String(nowMs - 1));
    assert.equal(restorePinLock(storage, LOCK_KEY, nowMs), null);
    assert.equal(storage.getItem(LOCK_KEY), null);

    // Corrupted / non-numeric values return null safely and clear storage.
    for (const bad of ["not-a-number", "NaN", "Infinity", "-500", "0", ""]) {
      storage.setItem(LOCK_KEY, bad);
      assert.equal(restorePinLock(storage, LOCK_KEY, nowMs), null, `expected null for ${JSON.stringify(bad)}`);
      assert.equal(storage.getItem(LOCK_KEY), null, `expected key cleared for ${JSON.stringify(bad)}`);
    }

    // Tampered far-future timestamp is clamped to nowMs + 60_000.
    storage.setItem(LOCK_KEY, String(nowMs + 999_999_999));
    assert.equal(restorePinLock(storage, LOCK_KEY, nowMs), nowMs + PIN_LOCK_DURATION_MS);
  });
});
