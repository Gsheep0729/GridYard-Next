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
  export function submitPinAttempt(
    state: PinState,
    expectedPin: string,
    nowMs: number,
  ): PinActionResult;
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

  export interface R3DiagnosticModel {
    readonly observedFacts: readonly string[];
    readonly unknownItems: readonly string[];
    readonly guessesAllowed: false;
  }

  export function getConnTierMeta(tier: ConnTier): ConnTierMeta;
  export function isChatAllowedForTier(tier: ConnTier): boolean;
  export function buildR3Diagnostic(
    facts: readonly string[],
    unknowns: readonly string[],
  ): R3DiagnosticModel;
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

declare module "@gy-kit/ipc_schemas.js" {
  import type { ConnTier } from "@gy-kit/conn_tier_badge.js";
  import type { TransferItemStatus } from "@gy-kit/transfer_reducer.js";
  import type { TrustBackendState } from "@gy-kit/trust_state_view.js";

  export interface SchemaIssue {
    readonly path: string;
    readonly code: string;
    readonly message: string;
  }

  export interface SafeParseSuccess<T> {
    readonly ok: true;
    readonly data: T;
  }

  export interface SafeParseFailure {
    readonly ok: false;
    readonly issues: readonly SchemaIssue[];
  }

  export type SafeParseResult<T> = SafeParseSuccess<T> | SafeParseFailure;

  export interface MonotonicGenerationOptions {
    readonly strict?: boolean;
  }

  export interface GenerationGate {
    current(): number;
    droppedCount(): number;
    accept(candidate: number, options?: MonotonicGenerationOptions): SafeParseResult<number>;
  }

  export type MaterialMode = "glass" | "balanced" | "solid";
  export type ConnTierName =
    | "Tier0Direct"
    | "Tier1HolePunch"
    | "Tier2PeerRelay"
    | "Tier3ServerRelay"
    | "Tier4Unreachable";
  export type TransferSessionStatus =
    | "Idle"
    | "Accepted"
    | "Receiving"
    | "Syncing"
    | "PeerSaved"
    | "Cancelled"
    | "Rejected"
    | "Failed";

  export const HTTP_COMPAT_CONFIRM_PHRASE: "I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT";
  export const PIN_MAX_ATTEMPTS: number;
  export const PIN_LOCK_DURATION_MS: number;

  export type IpcCommand =
    | {
        readonly cmd: "send_transfer";
        readonly peerId: string;
        readonly generation: number;
        readonly items: readonly {
          readonly relPath: string;
          readonly sizeBytes: number;
          readonly sha256Hex?: string;
        }[];
      }
    | {
        readonly cmd: "accept_transfer";
        readonly sessionId: string;
        readonly generation: number;
        readonly receiveDirLabel?: string;
      }
    | {
        readonly cmd: "reject_transfer";
        readonly sessionId: string;
        readonly generation: number;
        readonly reason?: string;
      }
    | {
        readonly cmd: "cancel_transfer";
        readonly sessionId: string;
        readonly generation: number;
      }
    | {
        readonly cmd: "send_chat";
        readonly peerId: string;
        readonly generation: number;
        readonly text: string;
      }
    | {
        readonly cmd: "set_connection_tier";
        readonly peerId: string;
        readonly tier: ConnTier;
        readonly generation?: number;
      }
    | {
        readonly cmd: "set_material_mode";
        readonly mode: MaterialMode;
      }
    | {
        readonly cmd: "verify_trust_pin";
        readonly peerId: string;
        readonly fingerprintSha256: string;
        readonly outOfBandConfirmed: true;
        readonly action: "trust" | "revoke";
      }
    | {
        readonly cmd: "set_http_compat_mode";
        readonly enabled: boolean;
        readonly riskAccepted: boolean;
        readonly confirmPhrase?: string;
      }
    | {
        readonly cmd: "select_receive_dir";
        readonly dirToken: string;
      }
    | {
        readonly cmd: "rotate_portal_pin";
        readonly reason?: string;
      }
    | {
        readonly cmd: "export_backup";
        readonly targetPath: string;
        readonly excludeSecrets: true;
        readonly includeChat?: boolean;
        readonly includePreferences?: boolean;
      }
    | {
        readonly cmd: "set_portal_enabled";
        readonly enabled: boolean;
        readonly revokeExistingSessions?: boolean;
      }
    | {
        readonly cmd: "trigger_peer_probe";
        readonly peerId?: string;
        readonly maxPktPerSec?: number;
        readonly timeoutMs?: number;
      };

  export type IpcEvent =
    | {
        readonly event: "transfer_snapshot";
        readonly sessionId: string;
        readonly generation: number;
        readonly state: TransferSessionStatus;
        readonly tier: ConnTier;
        readonly items: readonly {
          readonly id: string;
          readonly relPath: string;
          readonly progressRatio: number;
          readonly status: TransferItemStatus;
          readonly errorCode: string | null;
          readonly forceOverwriteAllowed: false;
        }[];
        readonly savedCount: number;
        readonly failedCount: number;
        readonly incompleteCount: number;
        readonly rollbackPerformed: false;
        readonly allowForceOverwrite: false;
        readonly lastError: string | null;
      }
    | {
        readonly event: "peer_updated";
        readonly peerId: string;
        readonly displayName: string;
        readonly generation: number;
        readonly tier: ConnTier;
        readonly trustState: TrustBackendState;
        readonly chatAllowed: boolean;
        readonly lastSeenMs: number;
      }
    | {
        readonly event: "chat_status";
        readonly msgId: string;
        readonly peerId: string;
        readonly generation: number;
        readonly tier: ConnTier;
        readonly status: "sent" | "received" | "blocked" | "failed";
        readonly blockedReason?: "ChatRelayForbidden" | "ChatRelayDisallowed" | "TrustRequired" | "NoReachablePath";
        readonly note?: string;
      }
    | {
        readonly event: "fs_publish_blocked";
        readonly sessionId: string;
        readonly generation: number;
        readonly errorCode: "DiskPublishUnsupportedFs";
        readonly allowForceOverwrite: false;
        readonly partCleaned: boolean;
        readonly remainingPartFiles: number;
        readonly dirLabel: string;
      }
    | {
        readonly event: "trust_changed";
        readonly peerId: string;
        readonly generation: number;
        readonly state: TrustBackendState;
        readonly previousState?: TrustBackendState;
        readonly fingerprintSha256: string | null;
        readonly errorCode?: string;
        readonly requiresOutOfBandConfirm: boolean;
      }
    | {
        readonly event: "portal_state";
        readonly generation: number;
        readonly enabled: boolean;
        readonly protocol: "https" | "http_compat";
        readonly httpCompatEnabled: boolean;
        readonly tlsCertSha256: string;
        readonly activePinExpiresAtMs: number | null;
        readonly lockedUntilMs: number | null;
        readonly failedPinAttempts: number;
        readonly activeSessions: number;
      }
    | {
        readonly event: "shutdown_phase";
        readonly generation: number;
        readonly phase: "stop_accept" | "net_drain" | "storage_fifo_drain" | "ui_destroy";
        readonly elapsedMs: number;
        readonly drainedItems?: number;
        readonly orphanTasks: number;
      }
    | {
        readonly event: "error";
        readonly generation: number;
        readonly code: string;
        readonly category: "retryable" | "manual_action" | "policy_blocked";
        readonly message: string;
        readonly retryable: boolean;
        readonly sessionId?: string;
      };

  export interface PortalPinRequest {
    readonly pin: string;
  }

  export type PortalPinResponse =
    | {
        readonly status: 200;
        readonly ok: true;
        readonly sessionActive: true;
        readonly generation: number;
        readonly idleTimeoutSeconds: number;
      }
    | {
        readonly status: 401;
        readonly ok: false;
        readonly code: "PinInvalidOrWrong";
        readonly remainingAttempts: number;
        readonly message: string;
      }
    | {
        readonly status: 423;
        readonly ok: false;
        readonly code: "PinLocked60s";
        readonly remainingAttempts: 0;
        readonly lockedUntilMs: number;
        readonly retryAfterSeconds: number;
        readonly tokenRotated: true;
        readonly message: string;
      };

  export interface BackupManifest {
    readonly schemaVersion: 1;
    readonly exportedAtMs: number;
    readonly excludeSecrets: true;
    readonly requiresRepairingOnImport: true;
    readonly transferSessions: readonly {
      readonly sessionId: string;
      readonly peerId: string;
      readonly direction: "send" | "recv" | "web_recv";
      readonly generation: number;
      readonly transportTier: ConnTierName;
      readonly terminalState: TransferSessionStatus;
      readonly totalFiles: number;
      readonly savedFiles: number;
      readonly failedFiles: number;
      readonly createdAtMs: number;
      readonly finishedAtMs: number | null;
    }[];
    readonly transferItems: readonly {
      readonly sessionId: string;
      readonly fileIndex: number;
      readonly relPath: string;
      readonly finalName: string | null;
      readonly sizeBytes: number;
      readonly sha256Hex: string | null;
      readonly itemState: "saved" | "failed" | "incomplete";
      readonly errorCode: string | null;
    }[];
    readonly chatMessages: readonly {
      readonly msgId: string;
      readonly peerId: string;
      readonly direction: "send" | "recv";
      readonly pathTier: "Tier0Direct" | "Tier1HolePunch";
      readonly deliveryState: "sent";
      readonly body: string;
      readonly utcMs: number;
    }[];
    readonly appPreferences: {
      readonly theme?: "system" | "light" | "dark";
      readonly materialMode?: MaterialMode;
      readonly reducedMotion?: boolean;
      readonly highContrast?: boolean;
      readonly receiveDirLabel?: string;
    };
    readonly recordCount: number;
  }

  export function createGenerationGate(initial?: number): GenerationGate;
  export function validateIpcCommand(input: unknown): SafeParseResult<IpcCommand>;
  export function validateIpcEvent(
    input: unknown,
    lastGeneration?: number,
    options?: MonotonicGenerationOptions,
  ): SafeParseResult<IpcEvent>;
  export function validatePortalPinRequest(input: unknown): SafeParseResult<PortalPinRequest>;
  export function validatePortalPinResponse(input: unknown): SafeParseResult<PortalPinResponse>;
  export function validateBackupManifest(input: unknown): SafeParseResult<BackupManifest>;
}
