// SPDX-License-Identifier: MIT OR Apache-2.0
// Centralized lab state, pure transition helpers, generation guard, IME guard and clipboard utility.

import {
  createImeGuardState,
  handleCompositionEnd,
  handleCompositionStart,
  shouldBlockSubmit,
  type ImeBlockReason,
  type ImeGuardState,
} from "./components/ime_guard.js";
import {
  PIN_LOCK_DURATION_MS,
  PIN_MAX_ATTEMPTS,
  createPinState,
} from "./components/pin_input.js";
import {
  PEER_DEVICES,
  type AppearancePref,
  type DiagScenarioId,
  type DiskStateId,
  type EgressPolicy,
  type MaterialTier,
  type PathPresetId,
  type QueueScenarioId,
  type ThemeMode,
  type TrustState,
  type ViewId,
  type ViewportMode,
} from "./data.js";

export interface ChatMessage {
  readonly id: number;
  readonly sender: "me" | "peer" | "system";
  readonly text: string;
  readonly meta: string;
  readonly generation: number;
}

export interface StaleEventLog {
  readonly id: number;
  readonly eventGen: number;
  readonly activeGen: number;
  readonly label: string;
  readonly time: string;
}

export interface ImeLogEntry {
  readonly id: number;
  readonly time: string;
  readonly action: string;
  readonly blocked: boolean;
  readonly detail: string;
}

export interface LabState {
  activeView: ViewId;
  theme: ThemeMode;
  appearancePref: AppearancePref;
  material: MaterialTier;
  reducedMotion: boolean;
  highContrast: boolean;
  viewport: ViewportMode;

  // Global drag-drop overlay state
  dropOverlayOpen: boolean;
  dropOverlayMode: "valid" | "blocked";
  dragDepth: number;

  // View 1: Radar
  selectedPeerId: string;
  activePathId: PathPresetId;
  generation: number;
  chatDraft: string;
  chatMessages: ChatMessage[];
  staleEventLogs: StaleEventLog[];
  probing: boolean;
  probeNote: string;
  radarImeLogs: ImeLogEntry[];
  nextLogId: number;

  // View 2: Queue
  queueScenario: QueueScenarioId;
  batchExpanded: boolean;
  batchCleared: boolean;
  batchStatusNote: string;
  normalStage: 1 | 2 | 3 | 4;
  normalProgress: number;

  // View 3: Trust
  trustState: TrustState;
  storeCorrupt: boolean;
  fpVerifiedChecked: boolean;
  fpFocusedGroup: number;
  trustStatusNote: string;
  mismatchDialogOpen: boolean;
  mismatchConfirmChecked: boolean;

  // View 4: Web portal
  pinDigits: string[];
  pinAttemptsUsed: number;
  pinLockedUntilMs: number | null;
  pinUnlockWallTime: string;
  pinMessage: string;
  pinMessageKind: "neutral" | "error" | "success";
  pinShakeNonce: number;
  pinShakePlayedForNonce: number;
  httpCompatEnabled: boolean;
  httpDialogOpen: boolean;
  httpRiskChecked: boolean;

  // View 5: R3 Diagnostic
  diagScenario: DiagScenarioId;
  diagSummaryNote: string;

  // View 6: Settings & IME
  diskState: DiskStateId;
  egressPolicy: EgressPolicy;
  settingsImeLogs: ImeLogEntry[];
}

export { PIN_MAX_ATTEMPTS };
export const PIN_LOCK_MS = PIN_LOCK_DURATION_MS;
export const IME_END_GUARD_MS = 80;

export function nowTimeLabel(): string {
  const d = new Date();
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export function formatUnlockWallTime(offsetMs: number): string {
  const target = new Date(Date.now() + offsetMs);
  const hh = String(target.getHours()).padStart(2, "0");
  const mm = String(target.getMinutes()).padStart(2, "0");
  const ss = String(target.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

export function createInitialState(): LabState {
  const firstPeer = PEER_DEVICES[0];
  return {
    activeView: "radar",
    theme: "light",
    appearancePref: "light",
    material: "glass",
    reducedMotion: false,
    highContrast: false,
    viewport: "desktop",

    dropOverlayOpen: false,
    dropOverlayMode: "valid",
    dragDepth: 0,

    selectedPeerId: firstPeer ? firstPeer.id : "lab-pc-04",
    activePathId: firstPeer ? firstPeer.defaultPath : "t0-lan",
    generation: 12,
    chatDraft: "",
    chatMessages: [
      {
        id: 1,
        sender: "peer",
        text: "实验数据已整理完，稍后发你一份 10 文件目录。",
        meta: "14:20 · 直连 · 已收到",
        generation: 12,
      },
      {
        id: 2,
        sender: "me",
        text: "收到，保持在当前局域网窗口等待接收确认。",
        meta: "14:21 · 直连 · 已发送",
        generation: 12,
      },
    ],
    staleEventLogs: [],
    probing: false,
    probeNote: "就绪 · 仅向同网段或获准对端发送有界探测",
    radarImeLogs: [],
    nextLogId: 10,

    queueScenario: "partial-fail",
    batchExpanded: false,
    batchCleared: false,
    batchStatusNote: "",
    normalStage: 2,
    normalProgress: 0.642,

    trustState: "Pending",
    storeCorrupt: false,
    fpVerifiedChecked: false,
    fpFocusedGroup: 0,
    trustStatusNote: "",
    mismatchDialogOpen: false,
    mismatchConfirmChecked: false,

    ...(() => {
      const initialPin = createPinState();
      return {
        pinDigits: [...initialPin.digits],
        pinAttemptsUsed: initialPin.failedAttempts,
        pinLockedUntilMs: initialPin.lockedUntilMs,
        pinUnlockWallTime: "",
        pinMessage: "输入桌面端显示的 6 位一次性 PIN（支持直接粘贴）",
        pinMessageKind: "neutral" as const,
        pinShakeNonce: initialPin.lockNonce,
        pinShakePlayedForNonce: 0,
      };
    })(),
    httpCompatEnabled: false,
    httpDialogOpen: false,
    httpRiskChecked: false,

    diagScenario: "O3",
    diagSummaryNote: "",

    diskState: "atomic-ok",
    egressPolicy: "block",
    settingsImeLogs: [],
  };
}

export interface ImeGuardController {
  readonly isComposing: () => boolean;
  readonly onCompositionStart: () => void;
  readonly onCompositionEnd: () => void;
  readonly onBlur: () => void;
  readonly triggerSimulatedStart: () => void;
  readonly triggerSimulatedEnd: () => void;
  readonly evaluateKeydown: (event: {
    readonly key: string;
    readonly isComposing: boolean;
    readonly keyCode: number;
    readonly shiftKey?: boolean;
  }) => { readonly blocked: boolean; readonly reason: string };
}

function describeImeReason(
  reason: ImeBlockReason | null,
  guardState: ImeGuardState,
  nowMs: number,
): string {
  switch (reason) {
    case "composing":
      return "composing === true（预编辑中）";
    case "isComposing":
      return "event.isComposing === true";
    case "keyCode229":
      return "event.keyCode === 229（IME 组合键）";
    case "graceWindow": {
      const elapsed =
        guardState.lastCompositionEndMs !== null ? nowMs - guardState.lastCompositionEndMs : 0;
      return `compositionend 后保护窗内（${Math.max(0, Math.round(elapsed))}ms < ${IME_END_GUARD_MS}ms）`;
    }
    case "multiline":
      return "Shift+Enter 换行，不触发发送";
    case "notEnter":
      return "非 Enter 键，不触发发送";
    case null:
      return "非预编辑态，允许正常触发动作";
  }
}

export function createImeGuard(): ImeGuardController {
  let guardState: ImeGuardState = createImeGuardState();

  return {
    isComposing: () => guardState.composing,
    onCompositionStart: () => {
      guardState = handleCompositionStart(guardState);
    },
    onCompositionEnd: () => {
      guardState = handleCompositionEnd(guardState, performance.now());
    },
    onBlur: () => {
      guardState = { ...guardState, composing: false };
    },
    triggerSimulatedStart: () => {
      guardState = handleCompositionStart(guardState);
    },
    triggerSimulatedEnd: () => {
      guardState = handleCompositionEnd(guardState, performance.now());
    },
    evaluateKeydown: (event) => {
      const nowMs = performance.now();
      const checkEvent =
        event.key === "Enter"
          ? event
          : { key: "Enter", isComposing: event.isComposing, keyCode: event.keyCode };
      const res = shouldBlockSubmit(guardState, checkEvent, nowMs, {
        graceWindowMs: IME_END_GUARD_MS,
      });
      return {
        blocked: res.blocked,
        reason: describeImeReason(res.reason, guardState, nowMs),
      };
    },
  };
}

export async function copyTextSafely(text: string): Promise<"copied" | "fallback"> {
  if (typeof navigator !== "undefined" && navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
    try {
      await navigator.clipboard.writeText(text);
      return "copied";
    } catch {
      // Fallback below when clipboard permission is unavailable (e.g. headless / local file context).
    }
  }
  try {
    const area = document.createElement("textarea");
    area.value = text;
    area.setAttribute("readonly", "true");
    area.className = "sr-only";
    document.body.appendChild(area);
    area.select();
    const ok = document.execCommand("copy");
    area.remove();
    return ok ? "copied" : "fallback";
  } catch {
    return "fallback";
  }
}

export function acceptEventForGeneration(eventGen: number, activeGen: number): boolean {
  return eventGen >= activeGen;
}
