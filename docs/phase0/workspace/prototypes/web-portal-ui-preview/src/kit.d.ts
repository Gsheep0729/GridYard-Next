// SPDX-License-Identifier: MIT OR Apache-2.0
// Ambient module declarations for runtime ESM imports mapped from ui-design-system-lab/dist/components/.

declare module "@gy-kit/fingerprint_grid.js" {
  export const FINGERPRINT_HEX_LENGTH: number;
  export const FINGERPRINT_GROUP_SIZE: number;
  export const FINGERPRINT_GROUP_COUNT: number;

  export interface FingerprintCell {
    readonly index: number;
    readonly row: number;
    readonly col: number;
    readonly value: string;
    readonly comparedValue: string | null;
    readonly isDiff: boolean;
  }

  export interface FingerprintDiffResult {
    readonly valid: boolean;
    readonly error: string | null;
    readonly primaryGroups: readonly string[];
    readonly compareGroups: readonly string[];
    readonly cells: readonly FingerprintCell[];
    readonly diffCount: number;
    readonly diffMask: readonly boolean[];
  }

  export function isValidFingerprintHex(hex: string): boolean;
  export function splitFingerprintGroups(hex: string): readonly string[];
  export function diffFingerprints(primaryHex: string, compareHex?: string | null): FingerprintDiffResult;
}

declare module "@gy-kit/trust_state_view.js" {
  export type TrustBackendState =
    | "Untrusted"
    | "Pending"
    | "Trusted"
    | "Revoked"
    | "MismatchLocked"
    | "StoreCorruptOrUnreadable";

  export interface TrustStatePresentation {
    readonly state: TrustBackendState;
    readonly badgeLabel: string;
    readonly tone: "neutral" | "info" | "success" | "danger" | "warning";
    readonly requiresOutOfBandConfirm: boolean;
    readonly canDirectTrust: boolean;
    readonly canSendFiles: boolean;
    readonly canUseChatIfDirect: boolean;
    readonly allowsAutoAccept: boolean;
    readonly isFailClosed: boolean;
  }

  export function getTrustStatePresentation(state: TrustBackendState): TrustStatePresentation;
  export function canTransitionToTrusted(
    current: TrustBackendState,
    outOfBandConfirmed: boolean,
  ): { readonly allowed: boolean; readonly nextState: TrustBackendState; readonly reason: string };
}

declare module "@gy-kit/pin_input.js" {
  export const PIN_LENGTH: number;
  export const PIN_MAX_ATTEMPTS: number;
  export const PIN_LOCK_DURATION_MS: number;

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

  export function createPinState(persistedLockedUntilMs?: number | null, nowMs?: number): PinState;
  export function sanitizePinDigits(raw: string): string;
  export function isPinLocked(state: PinState, nowMs: number): boolean;
  export function getPinRemainingSeconds(state: PinState, nowMs: number): number;
  export function applyPinPaste(
    state: PinState,
    startIndex: number,
    pasted: string,
    nowMs: number,
  ): PinActionResult;
  export function applyPinDigit(
    state: PinState,
    index: number,
    raw: string,
    nowMs: number,
  ): PinActionResult;
  export function applyPinBackspace(
    state: PinState,
    index: number,
    nowMs: number,
  ): PinActionResult;
  export function persistPinLock(
    storage: PinStorageLike,
    key: string,
    state: PinState,
    nowMs: number,
  ): void;
  export function restorePinLock(
    storage: PinStorageLike,
    key: string,
    nowMs: number,
  ): number | null;
}

declare module "@gy-kit/ime_guard.js" {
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

  export function createImeGuardState(): ImeGuardState;
  export function handleCompositionStart(state: ImeGuardState): ImeGuardState;
  export function handleCompositionEnd(state: ImeGuardState, nowMs: number): ImeGuardState;
  export function shouldBlockSubmit(
    state: ImeGuardState,
    event: ImeKeyEventLike,
    nowMs: number,
    config?: ImeGuardConfig,
  ): ImeBlockResult;
  export function shouldSubmitOnKeydown(
    state: ImeGuardState,
    event: ImeKeyEventLike,
    nowMs: number,
    config?: ImeGuardConfig,
  ): boolean;
}

declare module "@gy-kit/transfer_reducer.js" {
  export type TransferItemStatus =
    | "queued"
    | "transferring"
    | "saved"
    | "failed"
    | "incomplete"
    | "cancelled";

  export type TransferTerminalError =
    | "DiskPublishUnsupportedFs"
    | "DiskFull"
    | "SourceChanged"
    | "HashMismatch"
    | "PeerDisconnected"
    | "PermissionDenied"
    | null;

  export interface TransferItem {
    readonly id: string;
    readonly name: string;
    readonly progressRatio: number;
    readonly status: TransferItemStatus;
    readonly errorCode: TransferTerminalError;
    readonly forceOverwriteAllowed: false;
  }

  export interface TransferSessionState {
    readonly generation: number;
    readonly status:
      | "idle"
      | "active"
      | "partial_failed"
      | "blocked_unsupported_fs"
      | "completed"
      | "cancelled"
      | "failed";
    readonly items: readonly TransferItem[];
    readonly savedCount: number;
    readonly failedCount: number;
    readonly incompleteCount: number;
    readonly droppedStaleEvents: number;
    readonly allowForceOverwrite: false;
    readonly lastError: TransferTerminalError;
    readonly rollbackPerformed: false;
  }

  export type TransferEvent =
    | {
        readonly type: "START_SESSION";
        readonly generation: number;
        readonly items: readonly { readonly id: string; readonly name: string }[];
      }
    | {
        readonly type: "ITEM_PROGRESS";
        readonly generation: number;
        readonly itemId: string;
        readonly ratio: number;
      }
    | {
        readonly type: "ITEM_COMPLETE";
        readonly generation: number;
        readonly itemId: string;
      }
    | {
        readonly type: "ITEM_FAIL";
        readonly generation: number;
        readonly itemId: string;
        readonly errorCode: Exclude<TransferTerminalError, null>;
      }
    | {
        readonly type: "SESSION_PARTIAL_SUMMARY";
        readonly generation: number;
      }
    | {
        readonly type: "CANCEL_SESSION";
        readonly generation: number;
      }
    | {
        readonly type: "ATTEMPT_FORCE_OVERWRITE";
        readonly generation: number;
      };

  export function createInitialTransferState(): TransferSessionState;
  export function quantizeProgress(ratio: number): {
    readonly scaleX: number;
    readonly ariaValueNow: number;
    readonly cssTransform: string;
  };
  export function reduceTransfer(
    state: TransferSessionState,
    event: TransferEvent,
  ): TransferSessionState;
}

declare module "@gy-kit/conn_tier_badge.js" {
  export type ConnTier = 0 | 1 | 2 | 3 | 4;

  export interface ConnTierMeta {
    readonly tier: ConnTier;
    readonly shortCode: string;
    readonly label: string;
    readonly isDirect: boolean;
    readonly chatAllowed: boolean;
    readonly disabledReason: string | null;
  }

  export function getConnTierMeta(tier: ConnTier): ConnTierMeta;
  export function isChatAllowedForTier(tier: ConnTier): boolean;
}

declare module "@gy-kit/modal_sheet.js" {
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

  export function createModalState(): ModalState;
  export function openModal(
    state: ModalState,
    config: ModalFocusConfig,
    returnFocusId: string | null,
  ): ModalState;
  export function closeModal(
    state: ModalState,
    reason: "esc" | "backdrop" | "safe_action" | "destructive_action",
  ): { readonly state: ModalState; readonly closed: boolean; readonly restoreFocusId: string | null };
  export function trapModalTab(state: ModalState, shiftKey: boolean): ModalState;
}

declare module "@gy-kit/toast_queue.js" {
  export const TOAST_AUTO_DISMISS_MS: number;
  export const TOAST_MAX_VISIBLE: number;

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

  export function createToastQueue(viewKey?: string): ToastQueueState;
  export function pruneExpiredToasts(state: ToastQueueState, nowMs: number): ToastQueueState;
  export function pushToast(
    state: ToastQueueState,
    item: {
      readonly id: string;
      readonly message: string;
      readonly tone?: ToastItem["tone"];
    },
    nowMs: number,
    options?: { readonly maxVisible?: number; readonly ttlMs?: number },
  ): ToastQueueState;
  export function dismissToast(state: ToastQueueState, id: string): ToastQueueState;
  export function switchToastView(state: ToastQueueState, nextViewKey: string): ToastQueueState;
}
