// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free 6-digit PIN input state machine with 5-attempt / 60s fail-closed lockout.

export const PIN_LENGTH = 6;
export const PIN_MAX_ATTEMPTS = 5;
export const PIN_LOCK_DURATION_MS = 60_000;

export type PinErrorCode = "invalid_format" | "wrong_pin" | "locked";

export interface PinState {
  readonly digits: readonly string[];
  readonly failedAttempts: number;
  readonly lockedUntilMs: number | null;
  readonly lockNonce: number;
  readonly lastError: PinErrorCode | null;
  readonly verified: boolean;
}

export interface PinActionResult {
  readonly state: PinState;
  readonly focusIndex: number;
  readonly shouldShake: boolean;
}

export interface PinStorageLike {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

function emptyDigits(): string[] {
  return Array.from({ length: PIN_LENGTH }, () => "");
}

function clampPinIndex(index: number): number {
  const safe = Number.isFinite(index) ? Math.trunc(index) : 0;
  return Math.max(0, Math.min(PIN_LENGTH - 1, safe));
}

function normalizeDigits(digits: readonly string[]): string[] {
  return Array.from({ length: PIN_LENGTH }, (_, i) => sanitizePinDigits(digits[i] ?? "").slice(0, 1));
}

function clearExpiredLock(state: PinState, nowMs: number): PinState {
  if (state.lockedUntilMs === null || isPinLocked(state, nowMs)) {
    return state;
  }
  return {
    ...state,
    failedAttempts: 0,
    lockedUntilMs: null,
    lastError: state.lastError === "locked" ? null : state.lastError,
  };
}

export function createPinState(persistedLockedUntilMs?: number | null, nowMs?: number): PinState {
  if (
    persistedLockedUntilMs !== undefined &&
    persistedLockedUntilMs !== null &&
    Number.isFinite(persistedLockedUntilMs) &&
    nowMs !== undefined &&
    Number.isFinite(nowMs) &&
    persistedLockedUntilMs > nowMs
  ) {
    return {
      digits: emptyDigits(),
      failedAttempts: PIN_MAX_ATTEMPTS,
      lockedUntilMs: persistedLockedUntilMs,
      lockNonce: 0,
      lastError: "locked",
      verified: false,
    };
  }
  return {
    digits: emptyDigits(),
    failedAttempts: 0,
    lockedUntilMs: null,
    lockNonce: 0,
    lastError: null,
    verified: false,
  };
}

export function sanitizePinDigits(raw: string): string {
  return raw.replace(/[^0-9]/g, "");
}

export function isPinLocked(state: PinState, nowMs: number): boolean {
  return (
    state.lockedUntilMs !== null &&
    Number.isFinite(state.lockedUntilMs) &&
    Number.isFinite(nowMs) &&
    state.lockedUntilMs > nowMs
  );
}

export function getPinRemainingSeconds(state: PinState, nowMs: number): number {
  if (!isPinLocked(state, nowMs) || state.lockedUntilMs === null) {
    return 0;
  }
  return Math.max(0, Math.ceil((state.lockedUntilMs - nowMs) / 1000));
}

export function applyPinPaste(
  state: PinState,
  startIndex: number,
  pasted: string,
  nowMs: number,
): PinActionResult {
  const safeStart = clampPinIndex(startIndex);
  if (isPinLocked(state, nowMs)) {
    return {
      state: { ...state, lastError: "locked", verified: false },
      focusIndex: safeStart,
      shouldShake: false,
    };
  }
  const base = clearExpiredLock(state, nowMs);
  const cleaned = sanitizePinDigits(pasted);
  if (cleaned.length === 0) {
    return {
      state: base,
      focusIndex: safeStart,
      shouldShake: false,
    };
  }
  const next = normalizeDigits(base.digits);
  let lastWritten = safeStart;
  for (let k = 0; k < cleaned.length && safeStart + k < PIN_LENGTH; k += 1) {
    next[safeStart + k] = cleaned.charAt(k);
    lastWritten = safeStart + k;
  }
  return {
    state: {
      ...base,
      digits: next,
      lastError: null,
      verified: false,
    },
    focusIndex: lastWritten,
    shouldShake: false,
  };
}

export function applyPinDigit(
  state: PinState,
  index: number,
  raw: string,
  nowMs: number,
): PinActionResult {
  const safeIdx = clampPinIndex(index);
  if (isPinLocked(state, nowMs)) {
    return {
      state: { ...state, lastError: "locked", verified: false },
      focusIndex: safeIdx,
      shouldShake: false,
    };
  }
  const base = clearExpiredLock(state, nowMs);
  const cleaned = sanitizePinDigits(raw);
  if (raw.length > 0 && cleaned.length === 0) {
    return {
      state: base,
      focusIndex: safeIdx,
      shouldShake: false,
    };
  }
  if (cleaned.length > 1) {
    return applyPinPaste(base, safeIdx, cleaned, nowMs);
  }
  const next = normalizeDigits(base.digits);
  next[safeIdx] = cleaned;
  const focusIndex = cleaned.length === 1 ? Math.min(PIN_LENGTH - 1, safeIdx + 1) : safeIdx;
  return {
    state: {
      ...base,
      digits: next,
      lastError: null,
      verified: false,
    },
    focusIndex,
    shouldShake: false,
  };
}

export function applyPinBackspace(
  state: PinState,
  index: number,
  nowMs: number,
): PinActionResult {
  const safeIdx = clampPinIndex(index);
  if (isPinLocked(state, nowMs)) {
    return {
      state: { ...state, lastError: "locked", verified: false },
      focusIndex: safeIdx,
      shouldShake: false,
    };
  }
  const base = clearExpiredLock(state, nowMs);
  const next = normalizeDigits(base.digits);
  if ((next[safeIdx] ?? "").length > 0) {
    next[safeIdx] = "";
    return {
      state: { ...base, digits: next, lastError: null, verified: false },
      focusIndex: safeIdx,
      shouldShake: false,
    };
  }
  if (safeIdx > 0) {
    next[safeIdx - 1] = "";
    return {
      state: { ...base, digits: next, lastError: null, verified: false },
      focusIndex: safeIdx - 1,
      shouldShake: false,
    };
  }
  return {
    state: { ...base, digits: next },
    focusIndex: 0,
    shouldShake: false,
  };
}

export function submitPinAttempt(
  state: PinState,
  expectedPin: string,
  nowMs: number,
): PinActionResult {
  if (isPinLocked(state, nowMs)) {
    return {
      state: { ...state, lastError: "locked", verified: false },
      focusIndex: 0,
      shouldShake: false,
    };
  }
  const base = clearExpiredLock(state, nowMs);
  const digits = normalizeDigits(base.digits);
  const entered = digits.join("");
  if (entered.length !== PIN_LENGTH || !/^[0-9]{6}$/.test(entered)) {
    return {
      state: {
        ...base,
        digits,
        lastError: "invalid_format",
        verified: false,
      },
      focusIndex: Math.min(PIN_LENGTH - 1, entered.length),
      shouldShake: true,
    };
  }
  const expected = sanitizePinDigits(expectedPin);
  if (expected.length === PIN_LENGTH && entered === expected) {
    return {
      state: {
        ...base,
        digits,
        failedAttempts: 0,
        lockedUntilMs: null,
        lastError: null,
        verified: true,
      },
      focusIndex: PIN_LENGTH - 1,
      shouldShake: false,
    };
  }
  const nextAttempts = base.failedAttempts + 1;
  if (nextAttempts >= PIN_MAX_ATTEMPTS) {
    return {
      state: {
        digits: emptyDigits(),
        failedAttempts: PIN_MAX_ATTEMPTS,
        lockedUntilMs: nowMs + PIN_LOCK_DURATION_MS,
        lockNonce: base.lockNonce + 1,
        lastError: "locked",
        verified: false,
      },
      focusIndex: 0,
      shouldShake: true,
    };
  }
  return {
    state: {
      ...base,
      digits,
      failedAttempts: nextAttempts,
      lockedUntilMs: null,
      lastError: "wrong_pin",
      verified: false,
    },
    focusIndex: 0,
    shouldShake: true,
  };
}

export function persistPinLock(
  storage: PinStorageLike,
  key: string,
  state: PinState,
  nowMs: number,
): void {
  if (isPinLocked(state, nowMs) && state.lockedUntilMs !== null) {
    storage.setItem(key, String(state.lockedUntilMs));
  } else {
    storage.removeItem(key);
  }
}

export function restorePinLock(
  storage: PinStorageLike,
  key: string,
  nowMs: number,
): number | null {
  const raw = storage.getItem(key);
  if (raw === null) {
    return null;
  }
  const trimmed = raw.trim();
  if (!/^[0-9]+(?:\.[0-9]+)?$/.test(trimmed)) {
    storage.removeItem(key);
    return null;
  }
  const parsed = Number(trimmed);
  if (!Number.isFinite(parsed) || parsed <= 0 || !Number.isFinite(nowMs) || parsed <= nowMs) {
    storage.removeItem(key);
    return null;
  }
  return Math.min(parsed, nowMs + PIN_LOCK_DURATION_MS);
}
