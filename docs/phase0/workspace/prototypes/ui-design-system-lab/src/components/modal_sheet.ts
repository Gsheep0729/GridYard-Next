// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free modal focus state machine enforcing safe initial focus, Tab trap, and high-risk backdrop lock.

export type ModalRiskLevel = "standard" | "high_risk";

export interface ModalFocusConfig {
  readonly modalId: string;
  readonly riskLevel: ModalRiskLevel;
  readonly role: "dialog" | "alertdialog";
  readonly focusableIds: readonly string[];
  readonly safeButtonId: string;
  readonly destructiveButtonId?: string | null;
}

export interface ModalState {
  readonly open: boolean;
  readonly config: ModalFocusConfig | null;
  readonly activeFocusId: string | null;
  readonly returnFocusId: string | null;
}

export function createModalState(): ModalState {
  return {
    open: false,
    config: null,
    activeFocusId: null,
    returnFocusId: null,
  };
}

export function openModal(
  _state: ModalState,
  config: ModalFocusConfig,
  returnFocusId: string | null,
): ModalState {
  return {
    open: true,
    config,
    activeFocusId: config.safeButtonId,
    returnFocusId,
  };
}

export function closeModal(
  state: ModalState,
  reason: "esc" | "backdrop" | "safe_action" | "destructive_action",
): { readonly state: ModalState; readonly closed: boolean; readonly restoreFocusId: string | null } {
  if (!state.open || state.config === null) {
    return {
      state,
      closed: false,
      restoreFocusId: null,
    };
  }
  if (
    reason === "backdrop" &&
    (state.config.riskLevel === "high_risk" || state.config.role === "alertdialog")
  ) {
    return {
      state,
      closed: false,
      restoreFocusId: null,
    };
  }
  return {
    state: createModalState(),
    closed: true,
    restoreFocusId: state.returnFocusId,
  };
}

export function trapModalTab(state: ModalState, shiftKey: boolean): ModalState {
  if (!state.open || state.config === null || state.config.focusableIds.length === 0) {
    return state;
  }
  const ids = state.config.focusableIds;
  const currentIdx = state.activeFocusId !== null ? ids.indexOf(state.activeFocusId) : -1;
  let nextIdx: number;
  if (shiftKey) {
    nextIdx = currentIdx <= 0 ? ids.length - 1 : currentIdx - 1;
  } else {
    nextIdx = currentIdx < 0 || currentIdx >= ids.length - 1 ? 0 : currentIdx + 1;
  }
  const nextFocusId = ids[nextIdx] ?? null;
  return {
    ...state,
    activeFocusId: nextFocusId,
  };
}
