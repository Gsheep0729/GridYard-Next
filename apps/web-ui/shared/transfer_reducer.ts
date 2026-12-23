// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure, DOM-free transfer session reducer enforcing generation guard, no-rollback partial failure, and fail-closed FS block.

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

function isTerminalSessionStatus(status: TransferSessionState["status"]): boolean {
  return (
    status === "completed" ||
    status === "cancelled" ||
    status === "failed" ||
    status === "partial_failed" ||
    status === "blocked_unsupported_fs"
  );
}

function isTerminalItemStatus(status: TransferItemStatus): boolean {
  return status === "saved" || status === "failed" || status === "incomplete" || status === "cancelled";
}

function countItems(items: readonly TransferItem[]): {
  readonly savedCount: number;
  readonly failedCount: number;
  readonly incompleteCount: number;
} {
  let savedCount = 0;
  let failedCount = 0;
  let incompleteCount = 0;
  for (const item of items) {
    if (item.status === "saved") {
      savedCount += 1;
    } else if (item.status === "failed") {
      failedCount += 1;
    } else if (item.status === "incomplete") {
      incompleteCount += 1;
    }
  }
  return { savedCount, failedCount, incompleteCount };
}

function dropStale(state: TransferSessionState): TransferSessionState {
  return {
    ...state,
    droppedStaleEvents: state.droppedStaleEvents + 1,
    allowForceOverwrite: false,
    rollbackPerformed: false,
  };
}

export function createInitialTransferState(): TransferSessionState {
  return {
    generation: 0,
    status: "idle",
    items: [],
    savedCount: 0,
    failedCount: 0,
    incompleteCount: 0,
    droppedStaleEvents: 0,
    allowForceOverwrite: false,
    lastError: null,
    rollbackPerformed: false,
  };
}

export function quantizeProgress(ratio: number): {
  readonly scaleX: number;
  readonly ariaValueNow: number;
  readonly cssTransform: string;
} {
  const safe = Number.isFinite(ratio) ? ratio : 0;
  const clamped = Math.max(0, Math.min(1, safe));
  const scaleX = Number(clamped.toFixed(4));
  const ariaValueNow = Number((scaleX * 100).toFixed(2));
  const cssTransform = `scaleX(${scaleX.toFixed(4)})`;
  return { scaleX, ariaValueNow, cssTransform };
}

export function reduceTransfer(
  state: TransferSessionState,
  event: TransferEvent,
): TransferSessionState {
  if (event.type === "ATTEMPT_FORCE_OVERWRITE") {
    return {
      ...state,
      droppedStaleEvents: state.droppedStaleEvents + 1,
      allowForceOverwrite: false,
      rollbackPerformed: false,
      lastError:
        state.lastError === null && state.status === "blocked_unsupported_fs"
          ? "DiskPublishUnsupportedFs"
          : state.lastError,
    };
  }

  if (event.type === "START_SESSION") {
    if (!Number.isFinite(event.generation) || event.generation <= state.generation) {
      return dropStale(state);
    }
    const items: TransferItem[] = event.items.map((item) => ({
      id: item.id,
      name: item.name,
      progressRatio: 0,
      status: "queued",
      errorCode: null,
      forceOverwriteAllowed: false,
    }));
    return {
      generation: event.generation,
      status: "active",
      items,
      savedCount: 0,
      failedCount: 0,
      incompleteCount: 0,
      droppedStaleEvents: state.droppedStaleEvents,
      allowForceOverwrite: false,
      lastError: null,
      rollbackPerformed: false,
    };
  }

  if (event.generation !== state.generation || state.status === "idle" || isTerminalSessionStatus(state.status)) {
    return dropStale(state);
  }

  switch (event.type) {
    case "ITEM_PROGRESS": {
      const idx = state.items.findIndex((it) => it.id === event.itemId);
      const current = idx >= 0 ? state.items[idx] : undefined;
      if (!current || isTerminalItemStatus(current.status)) {
        return dropStale(state);
      }
      const nextRatio = quantizeProgress(event.ratio).scaleX;
      const items = state.items.map((it) =>
        it.id === event.itemId
          ? {
              ...it,
              progressRatio: nextRatio,
              status: "transferring" as const,
              forceOverwriteAllowed: false as const,
            }
          : it,
      );
      return {
        ...state,
        items,
        ...countItems(items),
        allowForceOverwrite: false,
        rollbackPerformed: false,
      };
    }

    case "ITEM_COMPLETE": {
      const idx = state.items.findIndex((it) => it.id === event.itemId);
      const current = idx >= 0 ? state.items[idx] : undefined;
      if (!current || isTerminalItemStatus(current.status)) {
        return dropStale(state);
      }
      const items = state.items.map((it) =>
        it.id === event.itemId
          ? {
              ...it,
              progressRatio: 1,
              status: "saved" as const,
              errorCode: null,
              forceOverwriteAllowed: false as const,
            }
          : it,
      );
      return {
        ...state,
        items,
        ...countItems(items),
        allowForceOverwrite: false,
        rollbackPerformed: false,
      };
    }

    case "ITEM_FAIL": {
      const idx = state.items.findIndex((it) => it.id === event.itemId);
      const current = idx >= 0 ? state.items[idx] : undefined;
      if (!current || isTerminalItemStatus(current.status)) {
        return dropStale(state);
      }
      const items = state.items.map((it) =>
        it.id === event.itemId
          ? {
              ...it,
              status: "failed" as const,
              errorCode: event.errorCode,
              forceOverwriteAllowed: false as const,
            }
          : it,
      );
      const isUnsupported = event.errorCode === "DiskPublishUnsupportedFs";
      return {
        ...state,
        status: isUnsupported ? "blocked_unsupported_fs" : state.status,
        items,
        ...countItems(items),
        allowForceOverwrite: false,
        lastError: event.errorCode,
        rollbackPerformed: false,
      };
    }

    case "SESSION_PARTIAL_SUMMARY": {
      const items = state.items.map((it) =>
        it.status === "queued" || it.status === "transferring"
          ? {
              ...it,
              status: "incomplete" as const,
              forceOverwriteAllowed: false as const,
            }
          : it,
      );
      const counts = countItems(items);
      const hasUnsupported = items.some((it) => it.errorCode === "DiskPublishUnsupportedFs");
      let nextStatus: TransferSessionState["status"];
      if (hasUnsupported) {
        nextStatus = "blocked_unsupported_fs";
      } else if (counts.savedCount > 0 && (counts.failedCount > 0 || counts.incompleteCount > 0)) {
        nextStatus = "partial_failed";
      } else if (items.length > 0 && counts.savedCount === items.length) {
        nextStatus = "completed";
      } else if (items.length > 0 && counts.failedCount === items.length) {
        nextStatus = "failed";
      } else {
        nextStatus = "partial_failed";
      }
      return {
        ...state,
        status: nextStatus,
        items,
        ...counts,
        allowForceOverwrite: false,
        lastError: hasUnsupported ? "DiskPublishUnsupportedFs" : state.lastError,
        rollbackPerformed: false,
      };
    }

    case "CANCEL_SESSION": {
      const items = state.items.map((it) =>
        it.status === "queued" || it.status === "transferring"
          ? {
              ...it,
              status: "cancelled" as const,
              forceOverwriteAllowed: false as const,
            }
          : it,
      );
      return {
        ...state,
        status: "cancelled",
        items,
        ...countItems(items),
        allowForceOverwrite: false,
        rollbackPerformed: false,
      };
    }
  }
}
