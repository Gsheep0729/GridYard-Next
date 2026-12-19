// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free IME composition guard preventing accidental Enter submission during CJK pre-edit.

export type ImeBlockReason =
  | "composing"
  | "isComposing"
  | "keyCode229"
  | "graceWindow"
  | "notEnter"
  | "multiline";

export interface ImeGuardConfig {
  readonly graceWindowMs?: number;
}

export interface ImeKeyEventLike {
  readonly key: string;
  readonly isComposing?: boolean;
  readonly keyCode?: number;
  readonly shiftKey?: boolean;
  readonly metaKey?: boolean;
  readonly ctrlKey?: boolean;
  readonly altKey?: boolean;
}

export interface ImeGuardState {
  readonly composing: boolean;
  readonly lastCompositionEndMs: number | null;
}

export interface ImeBlockResult {
  readonly blocked: boolean;
  readonly reason: ImeBlockReason | null;
}

const DEFAULT_GRACE_WINDOW_MS = 80;

export function createImeGuardState(): ImeGuardState {
  return {
    composing: false,
    lastCompositionEndMs: null,
  };
}

export function handleCompositionStart(state: ImeGuardState): ImeGuardState {
  return {
    composing: true,
    lastCompositionEndMs: state.lastCompositionEndMs,
  };
}

export function handleCompositionEnd(state: ImeGuardState, nowMs: number): ImeGuardState {
  return {
    composing: false,
    lastCompositionEndMs: Number.isFinite(nowMs) ? nowMs : state.lastCompositionEndMs,
  };
}

export function shouldBlockSubmit(
  state: ImeGuardState,
  event: ImeKeyEventLike,
  nowMs: number,
  config?: ImeGuardConfig,
): ImeBlockResult {
  if (event.key !== "Enter") {
    return { blocked: true, reason: "notEnter" };
  }
  if (event.shiftKey) {
    return { blocked: true, reason: "multiline" };
  }
  if (state.composing) {
    return { blocked: true, reason: "composing" };
  }
  if (event.isComposing === true) {
    return { blocked: true, reason: "isComposing" };
  }
  if (event.keyCode === 229) {
    return { blocked: true, reason: "keyCode229" };
  }
  const rawWindow = config?.graceWindowMs ?? DEFAULT_GRACE_WINDOW_MS;
  const graceWindowMs = Number.isFinite(rawWindow) && rawWindow > 0 ? rawWindow : 0;
  if (
    graceWindowMs > 0 &&
    state.lastCompositionEndMs !== null &&
    Number.isFinite(nowMs) &&
    Number.isFinite(state.lastCompositionEndMs)
  ) {
    const elapsed = nowMs - state.lastCompositionEndMs;
    if (elapsed >= 0 && elapsed < graceWindowMs) {
      return { blocked: true, reason: "graceWindow" };
    }
  }
  return { blocked: false, reason: null };
}

export function shouldSubmitOnKeydown(
  state: ImeGuardState,
  event: ImeKeyEventLike,
  nowMs: number,
  config?: ImeGuardConfig,
): boolean {
  return !shouldBlockSubmit(state, event, nowMs, config).blocked;
}
