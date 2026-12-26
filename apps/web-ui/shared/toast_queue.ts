// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free bounded toast queue with deduplication, TTL expiry, and view-switch cleanup.

export const TOAST_AUTO_DISMISS_MS = 4000;
export const TOAST_MAX_VISIBLE = 2;

export interface ToastItem {
  readonly id: string;
  readonly message: string;
  readonly tone: "info" | "success" | "warning" | "danger";
  readonly createdAtMs: number;
  readonly expiresAtMs: number;
}

export interface ToastQueueState {
  readonly items: readonly ToastItem[];
  readonly viewKey: string;
}

export function createToastQueue(viewKey = "default"): ToastQueueState {
  return {
    items: [],
    viewKey,
  };
}

export function pruneExpiredToasts(state: ToastQueueState, nowMs: number): ToastQueueState {
  const safeNow = Number.isFinite(nowMs) ? nowMs : 0;
  const remaining = state.items.filter((item) => item.expiresAtMs > safeNow);
  if (remaining.length === state.items.length) {
    return state;
  }
  return {
    ...state,
    items: remaining,
  };
}

export function pushToast(
  state: ToastQueueState,
  item: {
    readonly id: string;
    readonly message: string;
    readonly tone?: ToastItem["tone"];
  },
  nowMs: number,
  options?: { readonly maxVisible?: number; readonly ttlMs?: number },
): ToastQueueState {
  const safeNow = Number.isFinite(nowMs) ? nowMs : 0;
  const pruned = pruneExpiredToasts(state, safeNow);
  const rawMax = options?.maxVisible ?? TOAST_MAX_VISIBLE;
  const maxVisible = Number.isFinite(rawMax) && rawMax >= 1 ? Math.trunc(rawMax) : TOAST_MAX_VISIBLE;
  const rawTtl = options?.ttlMs ?? TOAST_AUTO_DISMISS_MS;
  const ttlMs = Number.isFinite(rawTtl) && rawTtl > 0 ? rawTtl : TOAST_AUTO_DISMISS_MS;

  const deduped = pruned.items.filter((existing) => existing.id !== item.id);
  const entry: ToastItem = {
    id: item.id,
    message: item.message,
    tone: item.tone ?? "info",
    createdAtMs: safeNow,
    expiresAtMs: safeNow + ttlMs,
  };
  const appended = [...deduped, entry];
  const bounded =
    appended.length > maxVisible ? appended.slice(appended.length - maxVisible) : appended;
  return {
    ...pruned,
    items: bounded,
  };
}

export function dismissToast(state: ToastQueueState, id: string): ToastQueueState {
  const remaining = state.items.filter((item) => item.id !== id);
  if (remaining.length === state.items.length) {
    return state;
  }
  return {
    ...state,
    items: remaining,
  };
}

export function switchToastView(state: ToastQueueState, nextViewKey: string): ToastQueueState {
  if (state.viewKey === nextViewKey) {
    return state;
  }
  return {
    items: [],
    viewKey: nextViewKey,
  };
}

export function getVisibleToasts(
  state: ToastQueueState,
  alertDialogOpen: boolean,
): readonly ToastItem[] {
  return alertDialogOpen ? [] : state.items;
}
