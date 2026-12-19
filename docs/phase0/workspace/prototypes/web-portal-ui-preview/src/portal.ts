// SPDX-License-Identifier: MIT OR Apache-2.0
// Interactive mobile-first Web Portal preview controller reusing all 8 UI lab components directly.

import {
  getConnTierMeta,
  isChatAllowedForTier,
  type ConnTier,
} from "@gy-kit/conn_tier_badge.js";
import { diffFingerprints } from "@gy-kit/fingerprint_grid.js";
import {
  createImeGuardState,
  handleCompositionEnd,
  handleCompositionStart,
  shouldBlockSubmit,
  type ImeGuardState,
} from "@gy-kit/ime_guard.js";
import {
  closeModal,
  createModalState,
  openModal,
  trapModalTab,
  type ModalState,
} from "@gy-kit/modal_sheet.js";
import {
  PIN_LENGTH,
  PIN_LOCK_DURATION_MS,
  PIN_MAX_ATTEMPTS,
  applyPinBackspace,
  applyPinDigit,
  applyPinPaste,
  createPinState,
  getPinRemainingSeconds,
  isPinLocked,
  persistPinLock,
  restorePinLock,
  type PinState,
} from "@gy-kit/pin_input.js";
import {
  TOAST_AUTO_DISMISS_MS,
  TOAST_MAX_VISIBLE,
  createToastQueue,
  dismissToast,
  pushToast,
  switchToastView,
  type ToastQueueState,
} from "@gy-kit/toast_queue.js";
import {
  createInitialTransferState,
  quantizeProgress,
  reduceTransfer,
  type TransferSessionState,
} from "@gy-kit/transfer_reducer.js";
import {
  canTransitionToTrusted,
  getTrustStatePresentation,
  type TrustBackendState,
} from "@gy-kit/trust_state_view.js";
import { createIcon, type PortalIconName } from "./icons.js";

type StepId = "fingerprint" | "pin" | "upload" | "ws";
type ThemeMode = "light" | "dark";
type MaterialMode = "solid" | "glass";

interface MetaResponse {
  readonly previewOnly: boolean;
  readonly mockPin: string;
  readonly certFingerprintSha256: string;
  readonly mismatchSampleFingerprint: string;
  readonly maxChunkBytes: number;
  readonly maxUploadBytes: number;
  readonly locked: boolean;
  readonly failedAttempts: number;
  readonly remainingAttempts: number;
  readonly unlockAtMs: number | null;
  readonly serverNowMs: number;
  readonly verified: boolean;
}

interface PinStatusResponse {
  readonly locked: boolean;
  readonly failedAttempts: number;
  readonly remainingAttempts: number;
  readonly unlockAtMs: number | null;
  readonly serverNowMs: number;
  readonly verified: boolean;
  readonly mockPin?: string;
}

interface PinVerifyResponse {
  readonly ok: boolean;
  readonly locked: boolean;
  readonly failedAttempts: number;
  readonly remainingAttempts: number;
  readonly unlockAtMs: number | null;
  readonly serverNowMs: number;
  readonly sessionToken?: string | null;
  readonly rotated?: boolean;
  readonly mockPin?: string;
  readonly error?: string;
}

interface UploadChunkResponse {
  readonly ok: boolean;
  readonly uploadId: string;
  readonly chunkIndex: number;
  readonly totalChunks: number;
  readonly bytesWritten: number;
  readonly totalBytes: number;
  readonly ratio: number;
  readonly completed: boolean;
  readonly partCleaned?: boolean;
  readonly remainingPartFiles?: number;
  readonly error?: string;
}

interface UploadAbortResponse {
  readonly aborted: boolean;
  readonly partCleaned: boolean;
  readonly bytesWritten: number;
  readonly remainingPartFiles: number;
}

interface ChatMessage {
  readonly id: string;
  readonly role: "sent" | "echo" | "system";
  readonly text: string;
  readonly timestamp: string;
}

interface ToastEntry {
  readonly id: string;
  readonly message: string;
  readonly tone: "info" | "success" | "danger";
  readonly node: HTMLDivElement;
  timerId: number;
}

interface ElementProps {
  readonly className?: string;
  readonly id?: string;
  readonly text?: string;
  readonly title?: string;
  readonly attrs?: Readonly<Record<string, string | number | boolean | undefined>>;
}

const PIN_LOCK_STORAGE_KEY = "gridyard.portal.preview.pinLockUntilMs";
const HTTP_MODE_STORAGE_KEY = "gridyard.portal.preview.httpCompat";
const DEFAULT_UPLOAD_TOTAL_BYTES = 640 * 1024;
const DEFAULT_UPLOAD_CHUNK_BYTES = 64 * 1024;
const CHUNK_PACE_MS = 160;
const FALLBACK_FINGERPRINT = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const FALLBACK_MISMATCH = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f0cafe";
const STEP_ORDER: readonly StepId[] = ["fingerprint", "pin", "upload", "ws"];
const STEP_LABELS: Readonly<Record<StepId, string>> = {
  fingerprint: "指纹核验",
  pin: "PIN 解锁",
  upload: "分块上传",
  ws: "实时回声",
};
const ALLOWED_WS_TIERS: readonly ConnTier[] = [0, 2, 3];

// App state
let activeStep: StepId = "fingerprint";
let themeMode: ThemeMode = "light";
let materialMode: MaterialMode = "solid";
let reducedMotion = false;
let httpCompatMode = false;
let httpConfirmChecked = false;
let modalState: ModalState = createModalState();
let modalKeydownAttached = false;
let lastModalTriggerEl: HTMLElement | null = null;

// Step 1: Certificate fingerprint + trust state
let certFingerprint = FALLBACK_FINGERPRINT;
let mismatchFingerprint = FALLBACK_MISMATCH;
let showMismatchDemo = false;
let fpOutOfBandConfirmed = false;
let trustState: TrustBackendState = "Pending";
let focusedFpGroup: number | null = null;

// Step 2: PIN state
let mockPinPreview = "";
let pinState: PinState = createPinState();
let pinImeGuard: ImeGuardState = createImeGuardState();
let serverClockOffsetMs = 0;
let sessionToken: string | null = null;
let lastRenderedShakeNonce = 0;
let pinErrorStatus = "";
let pinSubmitting = false;
let countdownTimerId: number | null = null;
let pinCells: HTMLInputElement[] = [];

// Step 3: Chunk upload state
let maxUploadBytes = 16 * 1024 * 1024;
let maxChunkBytes = 256 * 1024;
let selectedFile: File | null = null;
let uploadSessionId: string | null = null;
let uploadGeneration = 0;
let uploadAbortCtrl: AbortController | null = null;
let transferState: TransferSessionState = createInitialTransferState();
let uploadBusy = false;
let uploadBytesWritten = 0;
let uploadTotalBytes = DEFAULT_UPLOAD_TOTAL_BYTES;
let uploadLastAbort: UploadAbortResponse | null = null;
let uploadErrorText = "";
let uploadCompletedClean = false;

// Step 4: WebSocket & DEC-016
let activeTier: ConnTier = 0;
let wsConn: WebSocket | null = null;
let wsStatus: "idle" | "connecting" | "open" | "closed" | "error" = "idle";
let wsDraft = "";
let wsMessages: ChatMessage[] = [];
let chatImeGuard: ImeGuardState = createImeGuardState();
let lastImeNotice = "";
let msgSeq = 0;

// Toast state
let toastQueue: ToastQueueState = createToastQueue("fingerprint");
let toastSeq = 0;
const activeToasts: ToastEntry[] = [];
const pendingToastCleanups = new Set<number>();

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: ElementProps = {},
  children: readonly (Node | string | null | undefined | false)[] = [],
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (props.className) {
    node.className = props.className;
  }
  if (props.id) {
    node.id = props.id;
  }
  if (props.title) {
    node.title = props.title;
  }
  if (props.text !== undefined) {
    node.textContent = props.text;
  }
  if (props.attrs) {
    for (const [k, v] of Object.entries(props.attrs)) {
      if (v === undefined || v === false) {
        continue;
      }
      node.setAttribute(k, v === true ? "" : String(v));
    }
  }
  for (const child of children) {
    if (!child) {
      continue;
    }
    node.appendChild(typeof child === "string" ? document.createTextNode(child) : child);
  }
  return node;
}

function clearNode(node: Element): void {
  while (node.firstChild) {
    node.removeChild(node.firstChild);
  }
}

function badge(icon: PortalIconName, label: string, tone: string, extraAttrs?: Readonly<Record<string, string>>): HTMLSpanElement {
  return el(
    "span",
    {
      className: `badge badge--${tone}`,
      ...(extraAttrs ? { attrs: extraAttrs } : {}),
    },
    [createIcon(icon, 14), el("span", { text: label })],
  );
}

function nowClockMs(): number {
  return Date.now() + serverClockOffsetMs;
}

function formatClockTime(epochMs: number): string {
  const d = new Date(epochMs);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) {
    return `${bytes} B`;
  }
  if (bytes < 1024 * 1024) {
    return `${(bytes / 1024).toFixed(1)} KiB`;
  }
  return `${(bytes / (1024 * 1024)).toFixed(2)} MiB`;
}

function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    const slice = bytes.subarray(i, i + step);
    let chunk = "";
    for (let j = 0; j < slice.length; j += 1) {
      chunk += String.fromCharCode(slice[j] ?? 0);
    }
    binary += chunk;
  }
  return btoa(binary);
}

function sleepMs(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new DOMException("aborted", "AbortError"));
      return;
    }
    const timer = window.setTimeout(() => {
      if (signal) {
        signal.removeEventListener("abort", onAbort);
      }
      resolve();
    }, ms);
    const onAbort = (): void => {
      window.clearTimeout(timer);
      reject(new DOMException("aborted", "AbortError"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

function applyRootPreferences(): void {
  const root = document.documentElement;
  root.setAttribute("data-theme", themeMode);
  root.setAttribute("data-material", materialMode);
  root.setAttribute("data-reduced-motion", reducedMotion ? "true" : "false");
}

function evictToast(entry: ToastEntry, immediate: boolean): void {
  window.clearTimeout(entry.timerId);
  toastQueue = dismissToast(toastQueue, entry.id);
  const idx = activeToasts.indexOf(entry);
  if (idx >= 0) {
    activeToasts.splice(idx, 1);
  }
  if (immediate) {
    entry.node.remove();
    return;
  }
  entry.node.removeAttribute("data-open");
  const cleanupId = window.setTimeout(() => {
    pendingToastCleanups.delete(cleanupId);
    entry.node.remove();
  }, 180);
  pendingToastCleanups.add(cleanupId);
}

function clearAllToasts(): void {
  toastQueue = createToastQueue(activeStep);
  while (activeToasts.length > 0) {
    const entry = activeToasts.shift();
    if (entry) {
      window.clearTimeout(entry.timerId);
      entry.node.remove();
    }
  }
  for (const tid of pendingToastCleanups) {
    window.clearTimeout(tid);
  }
  pendingToastCleanups.clear();
  const region = document.getElementById("toast-region");
  if (region) {
    clearNode(region);
  }
}

function showToast(message: string, tone: "info" | "success" | "danger" = "info"): void {
  const region = document.getElementById("toast-region");
  if (!region) {
    return;
  }
  for (const existing of [...activeToasts]) {
    if (existing.message === message && existing.tone === tone) {
      evictToast(existing, true);
    }
  }
  toastSeq += 1;
  const id = `portal-toast-${toastSeq}`;
  toastQueue = pushToast(
    toastQueue,
    { id, message, tone },
    Date.now(),
    { maxVisible: TOAST_MAX_VISIBLE, ttlMs: TOAST_AUTO_DISMISS_MS },
  );
  const keptIds = new Set(toastQueue.items.map((item) => item.id));
  for (const existing of [...activeToasts]) {
    if (!keptIds.has(existing.id)) {
      evictToast(existing, true);
    }
  }
  const iconName: PortalIconName =
    tone === "success" ? "check" : tone === "danger" ? "alert" : "info";
  const node = el(
    "div",
    {
      className: `toast-item toast-item--${tone}`,
      attrs: { role: "status", "data-toast-id": id },
    },
    [createIcon(iconName, 14), el("span", { text: message })],
  );
  region.appendChild(node);
  requestAnimationFrame(() => {
    if (node.isConnected) {
      node.setAttribute("data-open", "true");
    }
  });
  const entry: ToastEntry = { id, message, tone, node, timerId: 0 };
  entry.timerId = window.setTimeout(() => {
    evictToast(entry, false);
  }, TOAST_AUTO_DISMISS_MS);
  activeToasts.push(entry);
}

function setStep(next: StepId): void {
  if (activeStep === next) {
    return;
  }
  activeStep = next;
  clearAllToasts();
  toastQueue = switchToastView(toastQueue, next);
  if (next === "ws") {
    ensureWsConnected();
  }
  renderApp();
}

function applyCountdownAngles(rightArc: HTMLElement, leftArc: HTMLElement, remainingSec: number): void {
  const frac = Math.max(0, Math.min(1, remainingSec / (PIN_LOCK_DURATION_MS / 1000)));
  const rightDeg = frac > 0.5 ? (1 - frac) * 360 : 180;
  const leftDeg = frac > 0.5 ? 0 : (0.5 - frac) * 360;
  rightArc.style.transform = `rotate(${rightDeg.toFixed(2)}deg)`;
  leftArc.style.transform = `rotate(${leftDeg.toFixed(2)}deg)`;
  rightArc.style.opacity = frac > 0.5 ? "1" : "0";
  leftArc.style.opacity = frac > 0 ? "1" : "0";
}

function stopCountdownTimer(): void {
  if (countdownTimerId !== null) {
    window.clearInterval(countdownTimerId);
    countdownTimerId = null;
  }
}

function updateLiveCountdownDom(): void {
  const now = nowClockMs();
  const locked = isPinLocked(pinState, now);
  if (!locked) {
    stopCountdownTimer();
    persistPinLock(window.localStorage, PIN_LOCK_STORAGE_KEY, createPinState(), now);
    if (pinState.lockedUntilMs !== null) {
      pinState = {
        ...pinState,
        failedAttempts: 0,
        lockedUntilMs: null,
        lastError: null,
      };
      pinErrorStatus = "锁定期已结束，请重新输入最新 6 位 PIN。";
      renderApp();
    }
    return;
  }
  const rem = getPinRemainingSeconds(pinState, now);
  const secNode = document.querySelector("[data-pin-countdown-sec]");
  if (secNode instanceof HTMLElement) {
    secNode.textContent = `${rem}s`;
    secNode.setAttribute("data-seconds", String(rem));
  }
  const ringNode = document.querySelector("[data-pin-countdown-ring]");
  if (ringNode instanceof HTMLElement) {
    ringNode.setAttribute("aria-label", `剩余锁定 ${rem} 秒`);
  }
  const textNode = document.querySelector("[data-pin-countdown-text]");
  if (textNode instanceof HTMLElement) {
    textNode.textContent = `请在 ${rem} 秒后重试`;
  }
  const rightArc = document.querySelector("[data-ring-arc='right']");
  const leftArc = document.querySelector("[data-ring-arc='left']");
  if (rightArc instanceof HTMLElement && leftArc instanceof HTMLElement) {
    applyCountdownAngles(rightArc, leftArc, rem);
  }
}

function ensureCountdownTimer(): void {
  if (!isPinLocked(pinState, nowClockMs())) {
    stopCountdownTimer();
    return;
  }
  if (countdownTimerId === null) {
    countdownTimerId = window.setInterval(() => {
      updateLiveCountdownDom();
    }, 250);
  }
}

function syncServerPinSnapshot(data: {
  readonly locked: boolean;
  readonly failedAttempts: number;
  readonly remainingAttempts: number;
  readonly unlockAtMs: number | null;
  readonly serverNowMs: number;
  readonly verified: boolean;
  readonly mockPin?: string;
}, triggerShakeNonce: boolean): void {
  serverClockOffsetMs = data.serverNowMs - Date.now();
  if (data.mockPin && /^[0-9]{6}$/.test(data.mockPin)) {
    mockPinPreview = data.mockPin;
  }
  const now = nowClockMs();
  if (data.locked && data.unlockAtMs !== null && data.unlockAtMs > data.serverNowMs) {
    const nextNonce = triggerShakeNonce ? pinState.lockNonce + 1 : pinState.lockNonce;
    pinState = {
      ...pinState,
      digits: Array.from({ length: PIN_LENGTH }, () => ""),
      failedAttempts: data.failedAttempts,
      lockedUntilMs: data.unlockAtMs,
      lockNonce: nextNonce,
      lastError: "locked",
      verified: false,
    };
    sessionToken = null;
    persistPinLock(window.localStorage, PIN_LOCK_STORAGE_KEY, pinState, now);
    ensureCountdownTimer();
    return;
  }
  stopCountdownTimer();
  const nextVerified = data.verified || pinState.verified;
  pinState = {
    ...pinState,
    failedAttempts: data.failedAttempts,
    lockedUntilMs: null,
    lockNonce: triggerShakeNonce ? pinState.lockNonce + 1 : pinState.lockNonce,
    lastError: data.failedAttempts > 0 && !nextVerified ? "wrong_pin" : null,
    verified: nextVerified,
  };
  persistPinLock(window.localStorage, PIN_LOCK_STORAGE_KEY, createPinState(), now);
}

async function fetchMetaAndSync(): Promise<void> {
  // Restore persisted monotonic lock before network round-trip so initial frame is fail-closed.
  const localLockUntil = restorePinLock(window.localStorage, PIN_LOCK_STORAGE_KEY, Date.now());
  if (localLockUntil !== null) {
    pinState = createPinState(localLockUntil, Date.now());
    ensureCountdownTimer();
  }
  try {
    const resp = await fetch("/api/mock/meta", { cache: "no-store" });
    if (!resp.ok) {
      return;
    }
    const data = (await resp.json()) as MetaResponse;
    certFingerprint = data.certFingerprintSha256;
    mismatchFingerprint = data.mismatchSampleFingerprint;
    maxChunkBytes = data.maxChunkBytes;
    maxUploadBytes = data.maxUploadBytes;
    syncServerPinSnapshot(data, false);
    if (isPinLocked(pinState, nowClockMs())) {
      const rem = getPinRemainingSeconds(pinState, nowClockMs());
      pinErrorStatus = `连续错误 ${PIN_MAX_ATTEMPTS} 次，已锁定 ${rem} 秒`;
    }
  } catch {
    showToast("模拟后端暂不可达，已保持本地安全状态", "danger");
  }
  renderApp();
}

async function rotateMockPin(): Promise<void> {
  try {
    const resp = await fetch("/api/mock/pin/rotate", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({}),
    });
    if (!resp.ok) {
      showToast("轮换 PIN 失败，已保持当前状态", "danger");
      return;
    }
    const data = (await resp.json()) as PinStatusResponse;
    const wasLocked = isPinLocked(pinState, nowClockMs());
    syncServerPinSnapshot(data, false);
    clearAllToasts();
    if (wasLocked || data.locked) {
      showToast("已轮换预览 PIN，但 60 秒锁态仍保留", "info");
    } else {
      pinState = { ...pinState, digits: Array.from({ length: PIN_LENGTH }, () => ""), verified: false };
      pinErrorStatus = "已生成新的预览一次性 PIN。";
      showToast("已轮换预览 PIN", "success");
    }
    renderApp();
  } catch {
    clearAllToasts();
    showToast("网络异常，无法轮换 PIN", "danger");
  }
}

async function submitPin(): Promise<void> {
  if (pinSubmitting) {
    return;
  }
  const now = nowClockMs();
  if (isPinLocked(pinState, now)) {
    pinErrorStatus = `PIN 已锁定，请在 ${getPinRemainingSeconds(pinState, now)} 秒后重试`;
    renderApp();
    return;
  }
  if (trustState !== "Trusted") {
    pinErrorStatus = "请先在步骤 1 勾选并确认完整 64 位证书指纹后再解锁 PIN。";
    clearAllToasts();
    showToast("请先完成步骤 1 带外指纹确认", "danger");
    renderApp();
    return;
  }
  const entered = pinState.digits.join("");
  if (!/^[0-9]{6}$/.test(entered)) {
    pinState = { ...pinState, lockNonce: pinState.lockNonce + 1, lastError: "invalid_format" };
    pinErrorStatus = "请输入完整的 6 位数字 PIN。";
    renderApp();
    pinCells[Math.min(PIN_LENGTH - 1, entered.length)]?.focus();
    return;
  }
  pinSubmitting = true;
  try {
    const resp = await fetch("/api/pin/verify", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ pin: entered }),
    });
    const rawBody = (await resp.json().catch(() => ({}))) as Partial<PinVerifyResponse>;
    if (resp.ok && rawBody.ok) {
      sessionToken = rawBody.sessionToken ?? null;
      syncServerPinSnapshot(
        {
          locked: false,
          failedAttempts: 0,
          remainingAttempts: PIN_MAX_ATTEMPTS,
          unlockAtMs: null,
          serverNowMs: typeof rawBody.serverNowMs === "number" ? rawBody.serverNowMs : Date.now(),
          verified: true,
        },
        false,
      );
      pinErrorStatus = "";
      clearAllToasts();
      showToast("PIN 校验通过，已解锁本地分块上传", "success");
    } else if (resp.status === 423 || rawBody.locked) {
      const serverNow = typeof rawBody.serverNowMs === "number" ? rawBody.serverNowMs : Date.now();
      const unlockAt =
        typeof rawBody.unlockAtMs === "number" && rawBody.unlockAtMs > serverNow
          ? rawBody.unlockAtMs
          : serverNow + PIN_LOCK_DURATION_MS;
      syncServerPinSnapshot(
        {
          locked: true,
          failedAttempts: typeof rawBody.failedAttempts === "number" ? rawBody.failedAttempts : PIN_MAX_ATTEMPTS,
          remainingAttempts: 0,
          unlockAtMs: unlockAt,
          serverNowMs: serverNow,
          verified: false,
          ...(rawBody.mockPin ? { mockPin: rawBody.mockPin } : {}),
        },
        true,
      );
      const rem = getPinRemainingSeconds(pinState, nowClockMs());
      clearAllToasts();
      pinErrorStatus = `PIN 连续错误 ${PIN_MAX_ATTEMPTS} 次，已锁定 ${rem} 秒（HTTP 423 Locked），令牌已轮换。`;
      showToast("连续错 5 次，已锁定 60 秒", "danger");
    } else {
      const failedAttempts = typeof rawBody.failedAttempts === "number" ? rawBody.failedAttempts : pinState.failedAttempts + 1;
      const remainingAttempts =
        typeof rawBody.remainingAttempts === "number"
          ? rawBody.remainingAttempts
          : Math.max(0, PIN_MAX_ATTEMPTS - failedAttempts);
      syncServerPinSnapshot(
        {
          locked: false,
          failedAttempts,
          remainingAttempts,
          unlockAtMs: null,
          serverNowMs: typeof rawBody.serverNowMs === "number" ? rawBody.serverNowMs : Date.now(),
          verified: false,
        },
        true,
      );
      pinErrorStatus = `PIN 不正确，还可以尝试 ${remainingAttempts} 次。`;
    }
  } catch {
    pinErrorStatus = "请求未完成，请确认本地预览后端正在运行。";
    clearAllToasts();
    showToast("PIN 请求失败", "danger");
  } finally {
    pinSubmitting = false;
    renderApp();
    if (!pinState.verified && !isPinLocked(pinState, nowClockMs())) {
      pinCells[0]?.focus();
    }
  }
}

function appendByteRange(target: HTMLElement, written: number, total: number): void {
  clearNode(target);
  target.appendChild(el("span", { className: "byte-unit", text: formatBytes(written) }));
  target.appendChild(document.createTextNode(" / "));
  target.appendChild(el("span", { className: "byte-unit", text: formatBytes(total) }));
}

function formatAbortCleanupCopy(abort: UploadAbortResponse): {
  readonly cleaned: boolean;
  readonly badgeLabel: string;
  readonly message: string;
  readonly toast: string;
  readonly toastTone: "info" | "danger";
} {
  const cleaned = abort.partCleaned && abort.remainingPartFiles === 0;
  if (cleaned) {
    return {
      cleaned: true,
      badgeLabel: "已断流清理",
      message: `.part 临时文件已清理，绝不残留半成品（aborted=${String(abort.aborted)}，partCleaned=${String(abort.partCleaned)}，bytesWritten=${abort.bytesWritten}，remainingPartFiles=${abort.remainingPartFiles}）。`,
      toast: ".part 临时文件已清理，绝不残留半成品",
      toastTone: "info",
    };
  }
  return {
    cleaned: false,
    badgeLabel: "断流待清理",
    message: `断流后仍有待清理的 .part 临时文件（残留 ${abort.remainingPartFiles} 个；aborted=${String(abort.aborted)}，partCleaned=${String(abort.partCleaned)}，bytesWritten=${abort.bytesWritten}）。`,
    toast: `断流后仍有 ${abort.remainingPartFiles} 个 .part 临时文件待清理`,
    toastTone: "danger",
  };
}

function updateProgressDom(ratio: number, statusTone: "normal" | "error" | "success"): void {
  const q = quantizeProgress(ratio);
  const track = document.querySelector("[data-upload-progressbar]");
  const fill = document.querySelector("[data-upload-progress-fill]");
  const pct = document.querySelector("[data-upload-percent]");
  const bytesEl = document.querySelector("[data-upload-bytes]");
  if (track instanceof HTMLElement) {
    track.setAttribute("aria-valuenow", String(Math.round(q.ariaValueNow)));
  }
  if (fill instanceof HTMLElement) {
    fill.style.transform = q.cssTransform;
    fill.className =
      statusTone === "error"
        ? "progress-fill progress-fill--error"
        : statusTone === "success"
          ? "progress-fill progress-fill--success"
          : "progress-fill";
  }
  if (pct instanceof HTMLElement) {
    pct.textContent = `${Math.round(q.ariaValueNow)}%`;
  }
  if (bytesEl instanceof HTMLElement) {
    appendByteRange(bytesEl, uploadBytesWritten, uploadTotalBytes);
  }
}

async function startUpload(): Promise<void> {
  if (uploadBusy) {
    return;
  }
  clearAllToasts();
  if (!pinState.verified) {
    uploadErrorText = "请先在步骤 2 完成一次性 6 位 PIN 解锁。";
    showToast("请先完成 PIN 解锁", "danger");
    renderApp();
    return;
  }
  const fileName = selectedFile ? selectedFile.name : "preview-sample-report.bin";
  const totalBytes = selectedFile ? selectedFile.size : DEFAULT_UPLOAD_TOTAL_BYTES;
  if (totalBytes <= 0 || totalBytes > maxUploadBytes) {
    uploadErrorText = `文件大小超出安全上限（需在 1 B ~ ${formatBytes(maxUploadBytes)} 之间）。`;
    renderApp();
    return;
  }
  const chunkSize = Math.min(maxChunkBytes, DEFAULT_UPLOAD_CHUNK_BYTES);
  const totalChunks = Math.max(1, Math.ceil(totalBytes / chunkSize));
  uploadGeneration += 1;
  const currentGen = uploadGeneration;
  const uploadId = `up-${Date.now()}-${currentGen}`;
  uploadSessionId = uploadId;
  uploadTotalBytes = totalBytes;
  uploadBytesWritten = 0;
  uploadLastAbort = null;
  uploadErrorText = "";
  uploadCompletedClean = false;
  uploadBusy = true;

  const ctrl = new AbortController();
  uploadAbortCtrl = ctrl;

  transferState = reduceTransfer(transferState, {
    type: "START_SESSION",
    generation: currentGen,
    items: [{ id: uploadId, name: fileName }],
  });
  renderApp();

  try {
    for (let idx = 0; idx < totalChunks; idx += 1) {
      if (ctrl.signal.aborted || uploadGeneration !== currentGen) {
        return;
      }
      const start = idx * chunkSize;
      const end = Math.min(totalBytes, start + chunkSize);
      let chunkBytes: Uint8Array;
      if (selectedFile) {
        const buf = await selectedFile.slice(start, end).arrayBuffer();
        chunkBytes = new Uint8Array(buf);
      } else {
        chunkBytes = new Uint8Array(end - start);
        chunkBytes.fill((idx * 31 + 17) & 0xff);
      }
      const headers: Record<string, string> = { "Content-Type": "application/json" };
      if (sessionToken) {
        headers["X-GridYard-Session"] = sessionToken;
      }
      const resp = await fetch("/api/upload/chunk", {
        method: "POST",
        headers,
        body: JSON.stringify({
          uploadId,
          fileName,
          chunkIndex: idx,
          totalChunks,
          totalBytes,
          dataBase64: bytesToBase64(chunkBytes),
        }),
        signal: ctrl.signal,
      });
      if (!resp.ok) {
        const errBody = (await resp.json().catch(() => ({}))) as { readonly error?: string };
        throw new Error(errBody.error ?? `HTTP ${resp.status}`);
      }
      const data = (await resp.json()) as UploadChunkResponse;
      if (uploadGeneration !== currentGen) {
        return;
      }
      uploadBytesWritten = data.bytesWritten;
      transferState = reduceTransfer(transferState, {
        type: "ITEM_PROGRESS",
        generation: currentGen,
        itemId: uploadId,
        ratio: data.ratio,
      });
      updateProgressDom(data.ratio, data.completed ? "success" : "normal");
      if (data.completed) {
        transferState = reduceTransfer(transferState, {
          type: "ITEM_COMPLETE",
          generation: currentGen,
          itemId: uploadId,
        });
        transferState = reduceTransfer(transferState, {
          type: "SESSION_PARTIAL_SUMMARY",
          generation: currentGen,
        });
        const cleanDone = data.partCleaned === true && data.remainingPartFiles === 0;
        uploadCompletedClean = cleanDone;
        uploadBusy = false;
        uploadAbortCtrl = null;
        clearAllToasts();
        if (cleanDone) {
          showToast("分块上传完成，临时文件已清理", "success");
        } else {
          const remText = typeof data.remainingPartFiles === "number" ? String(data.remainingPartFiles) : "未知数量";
          uploadErrorText = `分块上传已完成，但仍有 ${remText} 个 .part 临时文件待清理。`;
          showToast(uploadErrorText, "danger");
        }
        renderApp();
        return;
      }
      await sleepMs(CHUNK_PACE_MS, ctrl.signal);
    }
  } catch (err: unknown) {
    if (err instanceof DOMException && err.name === "AbortError") {
      return;
    }
    if (uploadGeneration !== currentGen) {
      return;
    }
    uploadBusy = false;
    uploadAbortCtrl = null;
    uploadErrorText = err instanceof Error ? err.message : "上传失败";
    transferState = reduceTransfer(transferState, {
      type: "ITEM_FAIL",
      generation: currentGen,
      itemId: uploadId,
      errorCode: "PeerDisconnected",
    });
    renderApp();
  }
}

async function abortUpload(): Promise<void> {
  const targetId = uploadSessionId;
  if (!targetId) {
    return;
  }
  const currentGen = uploadGeneration;
  uploadAbortCtrl?.abort();
  uploadAbortCtrl = null;
  uploadBusy = false;
  clearAllToasts();
  try {
    const headers: Record<string, string> = { "Content-Type": "application/json" };
    if (sessionToken) {
      headers["X-GridYard-Session"] = sessionToken;
    }
    const resp = await fetch("/api/upload/abort", {
      method: "POST",
      headers,
      body: JSON.stringify({ uploadId: targetId }),
    });
    const data = (await resp.json()) as UploadAbortResponse;
    uploadLastAbort = data;
    uploadBytesWritten = data.bytesWritten;
    transferState = reduceTransfer(transferState, {
      type: "CANCEL_SESSION",
      generation: currentGen,
    });
    const copy = formatAbortCleanupCopy(data);
    if (activeStep !== "upload") {
      showToast(copy.toast, copy.toastTone);
    }
  } catch {
    uploadErrorText = "断流清理请求失败，请检查预览后端状态。";
    showToast("断流清理请求失败", "danger");
  }
  renderApp();
}

function resetUploadDemo(): void {
  uploadAbortCtrl?.abort();
  uploadAbortCtrl = null;
  uploadBusy = false;
  uploadSessionId = null;
  uploadBytesWritten = 0;
  uploadLastAbort = null;
  uploadErrorText = "";
  uploadCompletedClean = false;
  selectedFile = null;
  clearAllToasts();
  renderApp();
}

function appendChatMessage(role: ChatMessage["role"], text: string): void {
  msgSeq += 1;
  wsMessages = [
    ...wsMessages,
    { id: `msg-${msgSeq}`, role, text, timestamp: formatClockTime(Date.now()) },
  ].slice(-12);
}

function ensureWsConnected(): void {
  if (wsConn && (wsConn.readyState === WebSocket.OPEN || wsConn.readyState === WebSocket.CONNECTING)) {
    return;
  }
  const scheme = window.location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${scheme}//${window.location.host}/ws/echo`;
  wsStatus = "connecting";
  try {
    const sock = new WebSocket(wsUrl);
    wsConn = sock;
    sock.addEventListener("open", () => {
      if (wsConn !== sock) {
        return;
      }
      wsStatus = "open";
      appendChatMessage("system", "本地 RFC 6455 WebSocket 回声通道已就绪");
      if (activeStep === "ws") {
        renderApp();
      }
    });
    sock.addEventListener("message", (ev) => {
      if (wsConn !== sock) {
        return;
      }
      const raw = typeof ev.data === "string" ? ev.data : "";
      try {
        const parsed = JSON.parse(raw) as { readonly type?: string; readonly payload?: string };
        appendChatMessage("echo", parsed.payload ?? raw);
      } catch {
        appendChatMessage("echo", raw);
      }
      if (activeStep === "ws") {
        renderApp();
      }
    });
    sock.addEventListener("error", () => {
      if (wsConn !== sock) {
        return;
      }
      wsStatus = "error";
      if (activeStep === "ws") {
        renderApp();
      }
    });
    sock.addEventListener("close", () => {
      if (wsConn !== sock) {
        return;
      }
      wsStatus = "closed";
      if (activeStep === "ws") {
        renderApp();
      }
    });
  } catch {
    wsStatus = "error";
  }
}

function sendWsChat(): void {
  if (!isChatAllowedForTier(activeTier)) {
    showToast("DEC-016：中继路径禁止发送在线聊天", "danger");
    return;
  }
  const trimmed = wsDraft.trim();
  if (!trimmed) {
    return;
  }
  if (!wsConn || wsConn.readyState !== WebSocket.OPEN) {
    ensureWsConnected();
    showToast("WebSocket 正在连接，请稍候重试", "info");
    return;
  }
  appendChatMessage("sent", trimmed);
  wsConn.send(JSON.stringify({ text: trimmed, tier: activeTier, ts: Date.now() }));
  wsDraft = "";
  renderApp();
  const ta = document.getElementById("portal-chat-input");
  if (ta instanceof HTMLTextAreaElement && !ta.disabled) {
    ta.focus();
  }
}

function attachModalKeydownListener(): void {
  if (modalKeydownAttached) {
    return;
  }
  document.addEventListener("keydown", onModalDocumentKeydown, true);
  modalKeydownAttached = true;
}

function detachModalKeydownListener(): void {
  if (!modalKeydownAttached) {
    return;
  }
  document.removeEventListener("keydown", onModalDocumentKeydown, true);
  modalKeydownAttached = false;
}

function onModalDocumentKeydown(ev: KeyboardEvent): void {
  if (!modalState.open) {
    detachModalKeydownListener();
    return;
  }
  if (ev.key === "Escape") {
    ev.preventDefault();
    closeHttpCompatDialog("esc");
    return;
  }
  if (ev.key === "Tab") {
    ev.preventDefault();
    const ids = ["http-safe-btn", "http-risk-check", "http-confirm-btn"].filter((id) => {
      const node = document.getElementById(id);
      return node instanceof HTMLElement && node.isConnected && !node.hasAttribute("disabled");
    });
    if (ids.length === 0) {
      return;
    }
    const active = document.activeElement;
    const activeId = active instanceof HTMLElement ? active.id : null;
    if (!activeId || !ids.includes(activeId)) {
      const targetId = ev.shiftKey ? ids[ids.length - 1] : ids[0];
      if (targetId) {
        document.getElementById(targetId)?.focus();
      }
      return;
    }
    const seeded = openModal(
      createModalState(),
      {
        modalId: "http-compat-alertdialog",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ids,
        safeButtonId: activeId,
      },
      lastModalTriggerEl?.id ?? null,
    );
    const next = trapModalTab(seeded, ev.shiftKey);
    if (next.activeFocusId) {
      const nextEl = document.getElementById(next.activeFocusId);
      if (nextEl instanceof HTMLElement) {
        nextEl.focus();
      }
    }
  }
}

function openHttpCompatDialog(trigger: HTMLElement): void {
  clearAllToasts();
  lastModalTriggerEl = trigger;
  httpConfirmChecked = false;
  modalState = openModal(
    createModalState(),
    {
      modalId: "http-compat-alertdialog",
      riskLevel: "high_risk",
      role: "alertdialog",
      focusableIds: ["http-safe-btn", "http-risk-check", "http-confirm-btn"],
      safeButtonId: "http-safe-btn",
      destructiveButtonId: "http-confirm-btn",
    },
    trigger.id || null,
  );
  attachModalKeydownListener();
  renderModal();
  const safeBtn = document.getElementById("http-safe-btn");
  if (safeBtn instanceof HTMLElement) {
    safeBtn.focus();
  }
}

function closeHttpCompatDialog(reason: "esc" | "backdrop" | "safe_action" | "destructive_action"): void {
  const res = closeModal(modalState, reason);
  if (!res.closed) {
    return;
  }
  modalState = res.state;
  detachModalKeydownListener();
  renderModal();
  const restoreEl =
    lastModalTriggerEl && lastModalTriggerEl.isConnected
      ? lastModalTriggerEl
      : res.restoreFocusId
        ? document.getElementById(res.restoreFocusId)
        : null;
  lastModalTriggerEl = null;
  if (restoreEl instanceof HTMLElement) {
    restoreEl.focus();
  }
}

function renderModal(): void {
  const root = document.getElementById("modal-root");
  if (!root) {
    return;
  }
  clearNode(root);
  if (!modalState.open) {
    detachModalKeydownListener();
    return;
  }
  const backdrop = el("div", {
    className: "modal-backdrop",
    attrs: { "data-modal-backdrop": "true" },
  });
  backdrop.addEventListener("click", (ev) => {
    if (ev.target === backdrop) {
      closeHttpCompatDialog("backdrop");
    }
  });

  const confirmBtn = el(
    "button",
    {
      id: "http-confirm-btn",
      className: "btn btn--danger",
      text: "确认开启明文 HTTP",
      attrs: {
        type: "button",
        disabled: !httpConfirmChecked,
        "aria-disabled": !httpConfirmChecked ? "true" : "false",
      },
    },
  );
  confirmBtn.addEventListener("click", () => {
    if (!httpConfirmChecked) {
      return;
    }
    httpCompatMode = true;
    window.sessionStorage.setItem(HTTP_MODE_STORAGE_KEY, "1");
    closeHttpCompatDialog("destructive_action");
    clearAllToasts();
    showToast("已开启 HTTP 兼容档（明文风险）", "danger");
    renderApp();
  });

  const checkbox = el("input", {
    id: "http-risk-check",
    attrs: { type: "checkbox", checked: httpConfirmChecked },
  });
  checkbox.addEventListener("change", () => {
    httpConfirmChecked = checkbox.checked;
    confirmBtn.disabled = !httpConfirmChecked;
    confirmBtn.setAttribute("aria-disabled", httpConfirmChecked ? "false" : "true");
  });

  const safeBtn = el(
    "button",
    {
      id: "http-safe-btn",
      className: "btn btn--secondary",
      text: "保持 HTTPS",
      attrs: { type: "button" },
    },
  );
  safeBtn.addEventListener("click", () => {
    closeHttpCompatDialog("safe_action");
    clearAllToasts();
    showToast("已保持 HTTPS 安全模式", "success");
  });

  const dialog = el(
    "div",
    {
      id: "http-compat-alertdialog",
      className: "modal-sheet",
      attrs: {
        role: "alertdialog",
        "aria-modal": "true",
        "aria-labelledby": "http-dialog-title",
        "aria-describedby": "http-dialog-desc",
        "data-focus-trap": "document",
      },
    },
    [
      el("h2", { id: "http-dialog-title", className: "modal-title" }, [
        createIcon("alert", 20),
        el("span", { text: "警告：开启明文 HTTP 兼容档风险" }),
      ]),
      el(
        "p",
        {
          id: "http-dialog-desc",
          className: "card-desc",
          text: "HTTP 兼容档出厂默认关闭。仅当访客浏览器无法通过局域网自签 HTTPS 时才建议临时使用：",
        },
      ),
      el("ul", { className: "risk-list" }, [
        el("li", { text: "非 Secure Context：浏览器安全上下文失效，Web 加密原语不可用。" }),
        el("li", { text: "明文局域网传输，无防篡改加密：PIN、消息与文件内容均可被监听。" }),
        el("li", { text: "存在中间人（MITM）与窃听风险：仅限可信近距离环境临时互传。" }),
      ]),
      el("label", { className: "confirm-check", attrs: { for: "http-risk-check" } }, [
        checkbox,
        el("span", { text: "我已了解上述明文传输与中间人风险，仅在可信近距离环境临时开启。" }),
      ]),
      el("div", { className: "btn-row" }, [safeBtn, confirmBtn]),
    ],
  );

  backdrop.appendChild(dialog);
  root.appendChild(backdrop);
}

function renderFingerprintMatrix(primaryHex: string, compareHex?: string | null): HTMLDivElement {
  const diff = diffFingerprints(primaryHex, compareHex ?? null);
  const matrix = el("div", {
    className: diff.diffCount > 0 ? "fp-matrix fp-matrix--danger" : "fp-matrix",
    attrs: {
      "data-fingerprint-raw": primaryHex,
      "data-fingerprint-groups": String(diff.cells.length),
      "data-fingerprint-diff-count": String(diff.diffCount),
    },
  });
  for (let row = 0; row < 4; row += 1) {
    const rowEl = el("div", { className: "fp-row", attrs: { "data-fp-row": String(row) } });
    for (const cell of diff.cells) {
      if (cell.row !== row) {
        continue;
      }
      const btn = el(
        "button",
        {
          className: "fp-group",
          attrs: {
            type: "button",
            "data-fp-index": String(cell.index),
            "data-focused": focusedFpGroup === cell.index ? "true" : "false",
            "data-diff": cell.isDiff ? "true" : "false",
            "aria-label": `指纹第 ${cell.index + 1} 组 ${cell.value}${cell.isDiff ? "，与预期不一致" : ""}`,
          },
        },
        [
          el("span", { text: cell.value }),
          cell.isDiff ? el("span", { className: "fp-diff-tag", text: "[≠]" }) : null,
        ],
      );
      btn.addEventListener("click", () => {
        focusedFpGroup = focusedFpGroup === cell.index ? null : cell.index;
        renderApp();
      });
      rowEl.appendChild(btn);
    }
    matrix.appendChild(rowEl);
  }
  return matrix;
}

function renderFingerprintStep(): HTMLElement {
  const effectiveTrust: TrustBackendState = showMismatchDemo ? "MismatchLocked" : trustState;
  const trustPres = getTrustStatePresentation(effectiveTrust);
  const trustIcon: PortalIconName =
    effectiveTrust === "Trusted"
      ? "shield-check"
      : effectiveTrust === "MismatchLocked"
        ? "shield-alert"
        : "shield-clock";

  const copyBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: { type: "button", "aria-label": "复制 64 位完整 SHA-256 指纹" },
    },
    [createIcon("copy", 16), el("span", { text: "复制完整指纹" })],
  );
  copyBtn.addEventListener("click", () => {
    void navigator.clipboard?.writeText(certFingerprint).catch(() => {});
    showToast("已复制 64 位完整指纹", "success");
  });

  const mismatchBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: { type: "button", "aria-pressed": showMismatchDemo ? "true" : "false" },
    },
    [
      createIcon(showMismatchDemo ? "check" : "shield-alert", 16),
      el("span", { text: showMismatchDemo ? "返回正常核验" : "预览错配对比" }),
    ],
  );
  mismatchBtn.addEventListener("click", () => {
    showMismatchDemo = !showMismatchDemo;
    if (showMismatchDemo) {
      fpOutOfBandConfirmed = false;
    }
    renderApp();
  });

  const oobCheckbox = el("input", {
    id: "fp-oob-check",
    attrs: {
      type: "checkbox",
      checked: fpOutOfBandConfirmed && !showMismatchDemo,
      disabled: showMismatchDemo,
      "aria-disabled": showMismatchDemo ? "true" : "false",
    },
  });
  oobCheckbox.addEventListener("change", () => {
    fpOutOfBandConfirmed = !showMismatchDemo && oobCheckbox.checked;
    renderApp();
  });

  const canConfirm = fpOutOfBandConfirmed && !showMismatchDemo;
  const confirmBtn = el(
    "button",
    {
      id: "fp-confirm-btn",
      className: "btn btn--primary",
      attrs: {
        type: "button",
        disabled: !canConfirm,
        "aria-disabled": canConfirm ? "false" : "true",
      },
    },
    [createIcon("shield-check", 16), el("span", { text: "核对一致" })],
  );
  confirmBtn.addEventListener("click", () => {
    const confirmed = fpOutOfBandConfirmed && !showMismatchDemo;
    const trans = canTransitionToTrusted(showMismatchDemo ? "MismatchLocked" : trustState, confirmed);
    if (!trans.allowed) {
      clearAllToasts();
      showToast(trans.reason, "danger");
      return;
    }
    trustState = trans.nextState;
    clearAllToasts();
    showToast("指纹已确认，进入 PIN 解锁", "success");
    setStep("pin");
  });

  const matrixSection = showMismatchDemo
    ? el("div", { className: "fp-compare-stack" }, [
        el("div", { className: "card-title-group" }, [
          el("span", { className: "section-heading", text: "桌面端已钉扎指纹" }),
          renderFingerprintMatrix(certFingerprint),
        ]),
        el("div", { className: "card-title-group" }, [
          el("span", { className: "section-heading", text: "模拟异常收到指纹（差异已标 [≠]）" }),
          renderFingerprintMatrix(mismatchFingerprint, certFingerprint),
        ]),
      ])
    : renderFingerprintMatrix(certFingerprint);

  return el(
    "section",
    {
      className: "card step-panel",
      attrs: {
        id: "panel-fingerprint",
        role: "tabpanel",
        "data-step": "fingerprint",
        "aria-labelledby": "tab-fingerprint",
      },
    },
    [
      el("div", { className: "card-header" }, [
        el("div", { className: "card-title-group" }, [
          el("h2", { className: "card-title", text: "步骤 1：HTTPS 自签证书指纹核验" }),
          el("p", {
            className: "card-desc",
            text: "输入一次性 PIN 前，请逐行核对本机 DER SHA-256 完整 64 位小写 hex 指纹（4 行 × 4 组 × 4 字符，绝不截断）。",
          }),
        ]),
        badge(trustIcon, trustPres.badgeLabel, trustPres.tone, {
          "data-trust-state": effectiveTrust,
        }),
      ]),
      matrixSection,
      showMismatchDemo
        ? el("div", { className: "callout callout--danger", attrs: { role: "alert" } }, [
            createIcon("shield-alert", 16),
            el("span", {
              text: "错配锁定演练：检测到指纹不一致，已阻止直接确认信任。必须关闭页面并在桌面端核查。",
            }),
          ])
        : null,
      el("ol", { className: "guide-list" }, [
        el("li", { text: "该证书由局域网内的 GridYard 桌面端本地生成，未向公网 CA 登记。" }),
        el("li", { text: "点击任一 4 字符组可高亮聚焦逐段核对；若任何一位不符，立即中止操作。" }),
      ]),
      el("label", { className: "confirm-check", attrs: { for: "fp-oob-check" } }, [
        oobCheckbox,
        el("span", {
          text: "我已在浏览器证书详情或桌面端弹窗逐行核对上述完整 64 位 SHA-256 指纹，确认一致。",
        }),
      ]),
      el("div", { className: "btn-row" }, [confirmBtn, copyBtn, mismatchBtn]),
    ],
  );
}

function renderPinStep(): HTMLElement {
  const now = nowClockMs();
  const locked = isPinLocked(pinState, now);
  const remSec = getPinRemainingSeconds(pinState, now);
  const shouldPlayShake = !locked && pinState.lockNonce > lastRenderedShakeNonce;
  const shouldPlayLockShake = locked && pinState.lockNonce > lastRenderedShakeNonce;
  if (pinState.lockNonce > lastRenderedShakeNonce) {
    lastRenderedShakeNonce = pinState.lockNonce;
  }

  pinCells = [];
  const pinGroup = el("div", {
    className: shouldPlayShake || shouldPlayLockShake ? "pin-group is-shake" : "pin-group",
    attrs: {
      role: "group",
      "aria-label": "一次性 6 位数字 PIN 输入",
      "data-pin-lock-nonce": String(pinState.lockNonce),
    },
  });

  for (let i = 0; i < PIN_LENGTH; i += 1) {
    const cell = el("input", {
      id: `pin-cell-${i}`,
      className: pinState.lastError ? "pin-cell is-error" : "pin-cell",
      attrs: {
        type: "text",
        inputmode: "numeric",
        pattern: "[0-9]*",
        maxlength: "1",
        autocomplete: i === 0 ? "one-time-code" : "off",
        value: pinState.digits[i] ?? "",
        disabled: locked,
        "aria-disabled": locked ? "true" : "false",
        "aria-label": `PIN 第 ${i + 1} 位，共 ${PIN_LENGTH} 位`,
        "data-pin-index": String(i),
      },
    });
    cell.value = pinState.digits[i] ?? "";

    cell.addEventListener("compositionstart", () => {
      pinImeGuard = handleCompositionStart(pinImeGuard);
    });
    cell.addEventListener("compositionend", () => {
      pinImeGuard = handleCompositionEnd(pinImeGuard, performance.now());
    });
    cell.addEventListener("blur", () => {
      pinImeGuard = { ...pinImeGuard, composing: false };
    });
    cell.addEventListener("paste", (ev) => {
      ev.preventDefault();
      if (isPinLocked(pinState, nowClockMs())) {
        return;
      }
      const pasted = ev.clipboardData?.getData("text") ?? "";
      const res = applyPinPaste(pinState, i, pasted, nowClockMs());
      pinState = res.state;
      renderApp();
      pinCells[res.focusIndex]?.focus();
    });
    cell.addEventListener("keydown", (ev) => {
      if (pinImeGuard.composing || ev.isComposing || ev.keyCode === 229) {
        return;
      }
      if (ev.key === "Backspace") {
        ev.preventDefault();
        const res = applyPinBackspace(pinState, i, nowClockMs());
        pinState = res.state;
        renderApp();
        pinCells[res.focusIndex]?.focus();
        return;
      }
      if (ev.key === "ArrowLeft" && i > 0) {
        ev.preventDefault();
        pinCells[i - 1]?.focus();
        return;
      }
      if (ev.key === "ArrowRight" && i < PIN_LENGTH - 1) {
        ev.preventDefault();
        pinCells[i + 1]?.focus();
        return;
      }
      if (ev.key === "Enter") {
        const blk = shouldBlockSubmit(pinImeGuard, ev, performance.now());
        if (!blk.blocked) {
          ev.preventDefault();
          void submitPin();
        }
      }
    });
    cell.addEventListener("input", () => {
      if (pinImeGuard.composing) {
        return;
      }
      const res = applyPinDigit(pinState, i, cell.value, nowClockMs());
      pinState = res.state;
      renderApp();
      pinCells[res.focusIndex]?.focus();
    });

    pinCells.push(cell);
    pinGroup.appendChild(cell);
  }

  const pinBlockedByFp = trustState !== "Trusted";
  const verifyBtn = el(
    "button",
    {
      className: "btn btn--primary",
      attrs: {
        type: "button",
        id: "pin-submit-btn",
        disabled: locked || pinSubmitting || pinBlockedByFp,
        "aria-disabled": locked || pinSubmitting || pinBlockedByFp ? "true" : "false",
      },
    },
    [createIcon("unlock", 16), el("span", { text: locked ? "已锁定" : "验证 PIN" })],
  );
  verifyBtn.addEventListener("click", () => {
    void submitPin();
  });

  const fillPreviewBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: {
        type: "button",
        disabled: locked || mockPinPreview.length !== PIN_LENGTH,
      },
    },
    [createIcon("copy", 16), el("span", { text: "填入预览 PIN" })],
  );
  fillPreviewBtn.addEventListener("click", () => {
    if (!mockPinPreview) {
      return;
    }
    const res = applyPinPaste(pinState, 0, mockPinPreview, nowClockMs());
    pinState = res.state;
    renderApp();
    pinCells[res.focusIndex]?.focus();
  });

  const rotateBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: { type: "button", id: "pin-rotate-btn" },
    },
    [createIcon("refresh", 16), el("span", { text: "轮换 PIN" })],
  );
  rotateBtn.addEventListener("click", () => {
    void rotateMockPin();
  });

  let lockPanel: HTMLElement | null = null;
  if (locked && pinState.lockedUntilMs !== null) {
    const rightArc = el("div", { className: "ring-arc", attrs: { "data-ring-arc": "right" } });
    const leftArc = el("div", { className: "ring-arc", attrs: { "data-ring-arc": "left" } });
    applyCountdownAngles(rightArc, leftArc, remSec);
    const unlockTimeLabel = formatClockTime(Date.now() + remSec * 1000);
    lockPanel = el(
      "div",
      {
        className: "pin-lock-panel",
        attrs: { role: "alert", "data-pin-locked": "true" },
      },
      [
        el(
          "div",
          {
            className: "countdown-ring",
            attrs: {
              role: "timer",
              "aria-label": `剩余锁定 ${remSec} 秒`,
              "data-pin-countdown-ring": "true",
            },
          },
          [
            el("div", { className: "ring-track", attrs: { "aria-hidden": "true" } }),
            el("div", { className: "ring-half ring-half--right", attrs: { "aria-hidden": "true" } }, [rightArc]),
            el("div", { className: "ring-half ring-half--left", attrs: { "aria-hidden": "true" } }, [leftArc]),
            el("span", {
              className: "ring-label",
              text: `${remSec}s`,
              attrs: {
                "aria-hidden": "true",
                "data-pin-countdown-sec": String(remSec),
                "data-seconds": String(remSec),
              },
            }),
          ],
        ),
        el("div", { className: "lock-copy" }, [
          el("strong", {
            text: `请在 ${remSec} 秒后重试`,
            attrs: { "data-pin-countdown-text": "true" },
          }),
          el("span", {
            text: `连续错误 ${PIN_MAX_ATTEMPTS} 次，锁定至约 ${unlockTimeLabel}。当前令牌已轮换，刷新页面绝不绕过锁态。`,
          }),
        ]),
      ],
    );
  }

  const nextUploadBtn = pinState.verified
    ? el(
        "button",
        {
          id: "btn-goto-upload",
          className: "btn btn--secondary",
          attrs: { type: "button" },
        },
        [el("span", { text: "进入分块上传" })],
      )
    : null;
  if (nextUploadBtn) {
    nextUploadBtn.addEventListener("click", () => {
      setStep("upload");
    });
  }

  return el(
    "section",
    {
      className: "card step-panel",
      attrs: {
        id: "panel-pin",
        role: "tabpanel",
        "data-step": "pin",
        "aria-labelledby": "tab-pin",
      },
    },
    [
      el("div", { className: "card-header" }, [
        el("div", { className: "card-title-group" }, [
          el("h2", { className: "card-title", text: "步骤 2：一次性 6 位 PIN 门" }),
          el("p", {
            className: "card-desc",
            text: "支持粘贴清洗（如 482-910）、退格回跳、四重 IME 预编辑守卫；连续错误 5 次锁定 60 秒。",
          }),
        ]),
        badge(
          locked ? "lock" : pinState.verified ? "unlock" : "shield-clock",
          locked ? "已锁定 60s" : pinState.verified ? "已解锁" : "待验证",
          locked ? "danger" : pinState.verified ? "success" : "info",
          { "data-pin-state": locked ? "locked" : pinState.verified ? "verified" : "idle" },
        ),
      ]),
      pinBlockedByFp && !locked
        ? el("div", { className: "callout callout--warning", attrs: { role: "status", "data-pin-fp-gate": "blocked" } }, [
            createIcon("shield-clock", 16),
            el("span", { text: "请先在步骤 1 勾选带外指纹确认并点击“核对一致”，再提交 PIN 解锁。" }),
          ])
        : null,
      el("div", { className: "pin-meta-bar" }, [
        el("span", {
          text: "预览模拟后端一次性 PIN（可由 /api/mock/meta 下发仅用于本机预览验证，生产环境绝不下发）",
        }),
        el("span", {
          className: "pin-preview-code",
          text: mockPinPreview || "------",
          attrs: { "data-mock-pin": mockPinPreview },
        }),
      ]),
      pinGroup,
      lockPanel,
      pinErrorStatus
        ? el("p", {
            className: locked || pinState.lastError ? "status-line status-line--error" : "status-line",
            text: pinErrorStatus,
            attrs: { role: "status", "aria-live": "polite" },
          })
        : null,
      pinState.verified
        ? el("div", { className: "callout callout--success", attrs: { role: "status" } }, [
            createIcon("check", 16),
            el("span", { text: "PIN 已验证通过，可前往步骤 3 测试真实分块上传与断流清理。" }),
          ])
        : null,
      el("div", { className: "btn-row" }, [
        verifyBtn,
        fillPreviewBtn,
        rotateBtn,
        nextUploadBtn,
      ]),
    ],
  );
}

function renderUploadStep(): HTMLElement {
  const ratio = uploadTotalBytes > 0 ? uploadBytesWritten / uploadTotalBytes : 0;
  const q = quantizeProgress(ratio);
  const abortCopy = uploadLastAbort ? formatAbortCleanupCopy(uploadLastAbort) : null;
  const abortCleaned = abortCopy?.cleaned ?? false;
  const fileLabelNodes: (Node | string)[] = selectedFile
    ? [selectedFile.name]
    : [
        el("span", { text: "preview-sample-report.bin（模拟 " }),
        el("span", { className: "byte-unit", text: "640 KiB" }),
        el("span", { text: "）" }),
      ];
  const statusTone = uploadLastAbort ? "error" : uploadCompletedClean ? "success" : "normal";
  const barFillClass =
    statusTone === "error"
      ? "progress-fill progress-fill--error"
      : statusTone === "success"
        ? "progress-fill progress-fill--success"
        : "progress-fill";

  const fileInput = el("input", {
    id: "portal-file-input",
    className: "sr-only",
    attrs: { type: "file" },
  });
  fileInput.addEventListener("change", () => {
    const picked = fileInput.files?.[0] ?? null;
    selectedFile = picked;
    if (picked) {
      uploadTotalBytes = picked.size;
      uploadBytesWritten = 0;
      uploadLastAbort = null;
      uploadCompletedClean = false;
      uploadErrorText = "";
    }
    renderApp();
  });

  const startBtn = el(
    "button",
    {
      id: "btn-start-upload",
      className: "btn btn--primary",
      attrs: {
        type: "button",
        disabled: uploadBusy || !pinState.verified,
        "aria-disabled": uploadBusy || !pinState.verified ? "true" : "false",
      },
    },
    [createIcon("upload", 16), el("span", { text: uploadBusy ? "正在分块上传…" : "模拟上传" })],
  );
  startBtn.addEventListener("click", () => {
    void startUpload();
  });

  const abortBtn = el(
    "button",
    {
      id: "btn-abort-upload",
      className: "btn btn--danger-outline",
      attrs: {
        type: "button",
        disabled: !uploadSessionId || uploadCompletedClean,
        "aria-disabled": !uploadSessionId || uploadCompletedClean ? "true" : "false",
      },
    },
    [createIcon("x", 16), el("span", { text: "模拟中途断流" })],
  );
  abortBtn.addEventListener("click", () => {
    void abortUpload();
  });

  const resetBtn = el(
    "button",
    {
      id: "btn-reset-upload",
      className: "btn btn--secondary",
      attrs: { type: "button" },
    },
    [createIcon("refresh", 16), el("span", { text: "重置" })],
  );
  resetBtn.addEventListener("click", () => {
    resetUploadDemo();
  });

  const fillEl = el("div", {
    className: barFillClass,
    attrs: { "data-upload-progress-fill": "true" },
  });
  fillEl.style.transform = q.cssTransform;

  return el(
    "section",
    {
      className: "card step-panel",
      attrs: {
        id: "panel-upload",
        role: "tabpanel",
        "data-step": "upload",
        "aria-labelledby": "tab-upload",
      },
    },
    [
      el("div", { className: "card-header" }, [
        el("div", { className: "card-title-group" }, [
          el("h2", { className: "card-title", text: "步骤 3：分块文件上传与断流清理" }),
          el("p", {
            className: "card-desc",
            text: "接入真实 POST /api/upload/chunk 与 POST /api/upload/abort，仅使用 transform: scaleX(...) 合成层进度条（误差 0，零 width/height 动画）。",
          }),
        ]),
        badge(
          uploadCompletedClean ? "check" : uploadLastAbort ? (abortCleaned ? "check" : "alert") : "upload",
          uploadCompletedClean
            ? "上传完成"
            : abortCopy
              ? abortCopy.badgeLabel
              : uploadBusy
                ? "分块传输中"
                : "就绪",
          uploadCompletedClean ? "success" : uploadLastAbort ? "danger" : uploadBusy ? "info" : "neutral",
          { "data-upload-state": transferState.status },
        ),
      ]),
      !pinState.verified
        ? el("div", { className: "callout callout--warning", attrs: { role: "status" } }, [
            createIcon("lock", 16),
            el("span", { text: "请先在步骤 2 完成 6 位 PIN 验证，再执行真实分块上传。" }),
          ])
        : null,
      el("div", { className: "upload-box" }, [
        el("div", { className: "upload-header" }, [
          el("span", { className: "upload-file-meta" }, [
            createIcon("file", 16),
            el("span", {}, fileLabelNodes),
          ]),
          el("span", {
            className: "metric-value",
            text: `${Math.round(q.ariaValueNow)}%`,
            attrs: { "data-upload-percent": "true" },
          }),
        ]),
        el(
          "div",
          {
            className: "progress-track",
            attrs: {
              role: "progressbar",
              "aria-label": "文件分块上传进度",
              "aria-valuemin": "0",
              "aria-valuemax": "100",
              "aria-valuenow": String(Math.round(q.ariaValueNow)),
              "data-upload-progressbar": "true",
            },
          },
          [fillEl],
        ),
        el("div", { className: "metrics-grid" }, [
          el("div", { className: "metric-cell" }, [
            el("span", { className: "metric-label", text: "会话代次" }),
            el("span", {
              className: "metric-value",
              text: `#${transferState.generation}`,
            }),
          ]),
          el("div", { className: "metric-cell" }, [
            el("span", { className: "metric-label", text: "已保存 / 失败" }),
            el("span", {
              className: "metric-value",
              text: `${transferState.savedCount} / ${transferState.failedCount}`,
            }),
          ]),
          el("div", { className: "metric-cell" }, [
            el("span", { className: "metric-label", text: "已写入字节" }),
            el(
              "span",
              {
                className: "metric-value",
                attrs: { "data-upload-bytes": "true" },
              },
              [
                el("span", { className: "byte-unit", text: formatBytes(uploadBytesWritten) }),
                " / ",
                el("span", { className: "byte-unit", text: formatBytes(uploadTotalBytes) }),
              ],
            ),
          ]),
        ]),
      ]),
      uploadLastAbort && abortCopy
        ? el(
            "div",
            {
              className: "callout callout--danger",
              attrs: {
                role: "alert",
                "data-abort-cleaned": abortCleaned ? "true" : "false",
                "data-raw-part-cleaned": uploadLastAbort.partCleaned ? "true" : "false",
                "data-remaining-part-files": String(uploadLastAbort.remainingPartFiles),
              },
            },
            [
              createIcon(abortCleaned ? "check" : "alert", 16),
              el("span", {
                text: abortCopy.message,
              }),
            ],
          )
        : null,
      uploadCompletedClean
        ? el("div", { className: "callout callout--success", attrs: { role: "status" } }, [
            createIcon("check", 16),
            el("span", {
              text: "模拟分块已全部写入并完成收尾，磁盘残留 .part 临时文件数为 0（不执行整单回滚）。",
            }),
          ])
        : null,
      uploadErrorText
        ? el("p", { className: "status-line status-line--error", text: uploadErrorText })
        : null,
      el("div", { className: "btn-row" }, [
        startBtn,
        abortBtn,
        el("label", { className: "file-picker-label", attrs: { for: "portal-file-input" } }, [
          createIcon("file", 16),
          el("span", {}, [
            "选择本地文件（≤",
            el("span", { className: "byte-unit", text: formatBytes(maxUploadBytes) }),
            "）",
          ]),
        ]),
        fileInput,
        resetBtn,
      ]),
    ],
  );
}

function renderWsStep(): HTMLElement {
  const tierMeta = getConnTierMeta(activeTier);
  const chatAllowed = isChatAllowedForTier(activeTier);
  const tierTone = activeTier === 0 ? "direct" : activeTier === 2 ? "relay" : "server-relay";
  const tierIcon: PortalIconName =
    activeTier === 0 ? "tier-direct" : activeTier === 2 ? "tier-relay" : "tier-server";

  const tierRow = el("div", { className: "tier-group", attrs: { role: "group", "aria-label": "连接路径档位切换" } });
  for (const t of ALLOWED_WS_TIERS) {
    const meta = getConnTierMeta(t);
    const tIcon: PortalIconName = t === 0 ? "tier-direct" : t === 2 ? "tier-relay" : "tier-server";
    const btn = el(
      "button",
      {
        className: "tier-btn",
        attrs: {
          type: "button",
          "data-tier": String(t),
          "aria-pressed": activeTier === t ? "true" : "false",
        },
      },
      [createIcon(tIcon, 15), el("span", { text: `${meta.shortCode} ${meta.label}` })],
    );
    btn.addEventListener("click", () => {
      activeTier = t;
      renderApp();
    });
    tierRow.appendChild(btn);
  }

  const chatLog = el("div", {
    className: "chat-log",
    attrs: { role: "log", "aria-label": "WebSocket 回声消息记录", "data-ws-log": "true" },
  });
  if (wsMessages.length === 0) {
    chatLog.appendChild(
      el("span", { className: "chat-meta", text: "暂无消息，连接就绪后可发送直连回声测试。" }),
    );
  } else {
    for (const msg of wsMessages) {
      const prefix = msg.role === "sent" ? "已发送" : msg.role === "echo" ? "服务端回声" : "状态";
      chatLog.appendChild(
        el(
          "div",
          {
            className: msg.role === "sent" ? "chat-bubble chat-bubble--sent" : "chat-bubble",
            attrs: { "data-msg-role": msg.role },
          },
          [
            el("span", { className: "chat-meta", text: `${prefix} · ${msg.timestamp}` }),
            el("span", { text: msg.text }),
          ],
        ),
      );
    }
  }

  const textarea = el("textarea", {
    id: "portal-chat-input",
    className: "chat-textarea",
    attrs: {
      placeholder: "输入测试消息（Enter 发送，Shift+Enter 换行，受四重 IME 预编辑守卫保护）",
      disabled: !chatAllowed,
      "aria-disabled": !chatAllowed ? "true" : "false",
      "aria-describedby": !chatAllowed ? "dec016-reason" : undefined,
    },
  });
  textarea.value = wsDraft;
  textarea.addEventListener("input", () => {
    wsDraft = textarea.value;
  });
  textarea.addEventListener("compositionstart", () => {
    chatImeGuard = handleCompositionStart(chatImeGuard);
    lastImeNotice = "检测到 IME 预编辑开始，Enter 暂不发送。";
  });
  textarea.addEventListener("compositionend", () => {
    chatImeGuard = handleCompositionEnd(chatImeGuard, performance.now());
    lastImeNotice = "IME 预编辑结束，80ms 保护窗生效中。";
  });
  textarea.addEventListener("blur", () => {
    chatImeGuard = { ...chatImeGuard, composing: false };
  });
  textarea.addEventListener("keydown", (ev) => {
    if (ev.key === "Enter") {
      const block = shouldBlockSubmit(chatImeGuard, ev, performance.now());
      if (block.blocked) {
        if (block.reason !== "multiline") {
          lastImeNotice = `IME 守卫拦截回车发送（原因：${block.reason ?? "unknown"}）。`;
        }
        return;
      }
      ev.preventDefault();
      sendWsChat();
    }
  });

  const sendBtn = el(
    "button",
    {
      id: "btn-ws-send",
      className: "btn btn--primary",
      attrs: {
        type: "button",
        disabled: !chatAllowed,
        "aria-disabled": !chatAllowed ? "true" : "false",
      },
    },
    [createIcon("send", 16), el("span", { text: "发送回声" })],
  );
  sendBtn.addEventListener("click", () => {
    sendWsChat();
  });

  const reconnectBtn = el(
    "button",
    {
      id: "btn-ws-reconnect",
      className: "btn btn--secondary",
      attrs: { type: "button" },
    },
    [createIcon("refresh", 16), el("span", { text: "重连 WS" })],
  );
  reconnectBtn.addEventListener("click", () => {
    wsConn?.close();
    wsConn = null;
    ensureWsConnected();
    renderApp();
  });

  return el(
    "section",
    {
      className: "card step-panel",
      attrs: {
        id: "panel-ws",
        role: "tabpanel",
        "data-step": "ws",
        "aria-labelledby": "tab-ws",
      },
    },
    [
      el("div", { className: "card-header" }, [
        el("div", { className: "card-title-group" }, [
          el("h2", { className: "card-title", text: "步骤 4：WebSocket 回声与 DEC-016 策略" }),
          el("p", {
            className: "card-desc",
            text: "通过纯 stdlib RFC 6455 /ws/echo 演示实时回声；切至中继档位时强制禁用聊天输入框并保留草稿。",
          }),
        ]),
        badge(tierIcon, `${tierMeta.shortCode} ${tierMeta.label}`, tierTone, {
          "data-active-tier": String(activeTier),
        }),
      ]),
      el("div", { className: "rail-row" }, [
        el("span", { className: "rail-label", text: "WebSocket 通道状态" }),
        badge(
          wsStatus === "open" ? "wifi" : "ban",
          wsStatus === "open" ? "已连接 /ws/echo" : wsStatus === "connecting" ? "连接中…" : "未连接",
          wsStatus === "open" ? "success" : wsStatus === "connecting" ? "info" : "neutral",
          { "data-ws-state": wsStatus },
        ),
      ]),
      tierRow,
      !chatAllowed
        ? el(
            "div",
            {
              id: "dec016-reason",
              className: activeTier === 3 ? "callout callout--server-relay" : "callout callout--warning",
              attrs: { role: "alert", "data-dec016-blocked": "true" },
            },
            [
              createIcon("ban", 16),
              el("span", {
                text: `${tierMeta.disabledReason ?? "当前路径禁止聊天"}（DEC-016：已保留你的草稿，文件传输不受此限制）。`,
              }),
            ],
          )
        : null,
      chatLog,
      textarea,
      lastImeNotice
        ? el("p", { className: "status-line", text: lastImeNotice, attrs: { role: "status" } })
        : null,
      el("div", { className: "btn-row" }, [sendBtn, reconnectBtn]),
    ],
  );
}

function renderSideRail(): HTMLElement {
  const effectiveTrust: TrustBackendState = showMismatchDemo ? "MismatchLocked" : trustState;
  const trustPres = getTrustStatePresentation(effectiveTrust);
  const locked = isPinLocked(pinState, nowClockMs());
  const tierMeta = getConnTierMeta(activeTier);

  const httpBtn = el(
    "button",
    {
      id: "btn-open-http-compat",
      className: httpCompatMode ? "btn btn--danger-outline btn--full" : "btn btn--secondary btn--full",
      attrs: { type: "button" },
    },
    [
      createIcon(httpCompatMode ? "shield-check" : "alert", 16),
      el("span", { text: httpCompatMode ? "立即切回 HTTPS" : "开启 HTTP 兼容档" }),
    ],
  );
  httpBtn.addEventListener("click", () => {
    if (httpCompatMode) {
      httpCompatMode = false;
      window.sessionStorage.removeItem(HTTP_MODE_STORAGE_KEY);
      clearAllToasts();
      showToast("已切回 HTTPS 安全模式", "success");
      renderApp();
      return;
    }
    openHttpCompatDialog(httpBtn);
  });

  return el("aside", { className: "side-rail", attrs: { "aria-label": "连接与安全状态摘要" } }, [
    el("div", { className: "card" }, [
      el("h3", { className: "section-heading", text: "安全状态摘要" }),
      el("div", { className: "rail-row" }, [
        el("span", { className: "rail-label", text: "证书核验" }),
        badge(effectiveTrust === "Trusted" ? "shield-check" : "shield-clock", trustPres.badgeLabel, trustPres.tone),
      ]),
      el("div", { className: "rail-row" }, [
        el("span", { className: "rail-label", text: "PIN 门禁" }),
        badge(
          locked ? "lock" : pinState.verified ? "unlock" : "info",
          locked ? "锁定中" : pinState.verified ? "已解锁" : "未验证",
          locked ? "danger" : pinState.verified ? "success" : "neutral",
        ),
      ]),
      el("div", { className: "rail-row" }, [
        el("span", { className: "rail-label", text: "传输路径" }),
        badge(
          activeTier === 0 ? "tier-direct" : activeTier === 2 ? "tier-relay" : "tier-server",
          tierMeta.shortCode,
          activeTier === 0 ? "direct" : activeTier === 2 ? "relay" : "server-relay",
        ),
      ]),
      el("hr", { className: "divider" }),
      el("p", {
        className: "rail-note",
        text: "默认运行于本地自签 HTTPS 模式。HTTP 兼容档出厂默认关闭，开启前须经实底高危弹窗双门槛确认。",
      }),
      httpBtn,
    ]),
  ]);
}

function renderApp(): void {
  const root = document.getElementById("portal-root");
  if (!root) {
    return;
  }
  const activeElId = document.activeElement instanceof HTMLElement ? document.activeElement.id : "";

  const themeBtn = el(
    "button",
    {
      className: "ctrl-btn",
      attrs: {
        type: "button",
        "aria-pressed": themeMode === "dark" ? "true" : "false",
        "aria-label": themeMode === "dark" ? "切换到浅色主题" : "切换到深色主题",
        "data-toggle": "theme",
      },
    },
    [createIcon(themeMode === "dark" ? "sun" : "moon", 15), el("span", { text: themeMode === "dark" ? "浅色" : "深色" })],
  );
  themeBtn.addEventListener("click", () => {
    themeMode = themeMode === "dark" ? "light" : "dark";
    applyRootPreferences();
    renderApp();
  });

  const materialBtn = el(
    "button",
    {
      className: "ctrl-btn",
      attrs: {
        type: "button",
        "aria-pressed": materialMode === "glass" ? "true" : "false",
        "aria-label": materialMode === "glass" ? "切换到实色材质" : "切换到玻璃材质",
        "data-toggle": "material",
      },
    },
    [createIcon("layers", 15), el("span", { text: materialMode === "glass" ? "玻璃" : "实色" })],
  );
  materialBtn.addEventListener("click", () => {
    materialMode = materialMode === "glass" ? "solid" : "glass";
    applyRootPreferences();
    renderApp();
  });

  const motionBtn = el(
    "button",
    {
      className: "ctrl-btn",
      attrs: {
        type: "button",
        "aria-pressed": reducedMotion ? "true" : "false",
        "aria-label": reducedMotion ? "恢复标准动效" : "开启减弱动效",
        "data-toggle": "reduced-motion",
      },
    },
    [createIcon("motion", 15), el("span", { text: reducedMotion ? "减弱" : "动效" })],
  );
  motionBtn.addEventListener("click", () => {
    reducedMotion = !reducedMotion;
    applyRootPreferences();
    renderApp();
  });

  const header = el("header", { className: "portal-topbar" }, [
    el("div", { className: "topbar-inner" }, [
      el("div", { className: "brand-group" }, [
        el("span", { className: "brand-mark" }, [createIcon("brand", 18)]),
        el("div", { className: "brand-copy" }, [
          el("h1", { className: "brand-title", text: "GridYard Web 门户" }),
          el("span", { className: "brand-sub", text: "本地免安装互传预览 · 零公网依赖" }),
        ]),
      ]),
      el("div", { className: "topbar-actions" }, [
        badge(
          httpCompatMode ? "alert" : "lock",
          httpCompatMode ? "HTTP 明文" : "HTTPS 模拟",
          httpCompatMode ? "danger" : "success",
        ),
        themeBtn,
        materialBtn,
        motionBtn,
      ]),
    ]),
  ]);

  let httpBanner: HTMLElement | null = null;
  if (httpCompatMode) {
    const revertBtn = el(
      "button",
      {
        className: "btn btn--secondary",
        text: "立即切回 HTTPS",
        attrs: { type: "button" },
      },
    );
    revertBtn.addEventListener("click", () => {
      httpCompatMode = false;
      window.sessionStorage.removeItem(HTTP_MODE_STORAGE_KEY);
      clearAllToasts();
      showToast("已切回 HTTPS 安全模式", "success");
      renderApp();
    });
    httpBanner = el("div", { className: "http-banner", attrs: { role: "alert", "data-http-banner": "true" } }, [
      el("div", { className: "http-banner-inner" }, [
        el("span", { className: "http-banner-text" }, [
          createIcon("alert", 16),
          el("span", { text: "当前处于 HTTP 兼容档（明文风险）" }),
        ]),
        revertBtn,
      ]),
    ]);
  }

  const tablist = el("div", {
    className: "step-tablist",
    attrs: { role: "tablist", "aria-label": "Web 门户验证流程" },
  });
  STEP_ORDER.forEach((stepId, idx) => {
    const done =
      (stepId === "fingerprint" && trustState === "Trusted") ||
      (stepId === "pin" && pinState.verified) ||
      (stepId === "upload" && uploadCompletedClean);
    const btn = el(
      "button",
      {
        id: `tab-${stepId}`,
        className: "step-tab",
        attrs: {
          type: "button",
          role: "tab",
          "aria-selected": activeStep === stepId ? "true" : "false",
          "aria-controls": `panel-${stepId}`,
          "data-tab-step": stepId,
          "data-done": done ? "true" : "false",
        },
      },
      [
        el("span", { className: "step-num", text: String(idx + 1) }),
        el("span", { text: STEP_LABELS[stepId] }),
      ],
    );
    btn.addEventListener("click", () => {
      setStep(stepId);
    });
    tablist.appendChild(btn);
  });

  const panel =
    activeStep === "fingerprint"
      ? renderFingerprintStep()
      : activeStep === "pin"
        ? renderPinStep()
        : activeStep === "upload"
          ? renderUploadStep()
          : renderWsStep();

  const main = el("main", { id: "portal-main", className: "portal-main" }, [
    el("div", { className: "honesty-strip" }, [
      createIcon("info", 16),
      el("span", {
        text: "桌面端即 Web 互传终点。本页面为独立离线 UI 预览，直接复用 /design/tokens.css 与 /kit/*.js 唯一权威组件源码；未接入真实 TLS 证书或生产文件落盘。",
      }),
    ]),
    tablist,
    el("div", { className: "workspace-grid" }, [panel, renderSideRail()]),
  ]);

  const shell = el("div", { className: "portal-shell" }, [header, httpBanner, main]);
  clearNode(root);
  root.appendChild(shell);

  if (activeElId) {
    const restored = document.getElementById(activeElId);
    if (restored instanceof HTMLElement && !restored.hasAttribute("disabled")) {
      restored.focus();
    }
  }
}

function bootstrap(): void {
  httpCompatMode = window.sessionStorage.getItem(HTTP_MODE_STORAGE_KEY) === "1";
  applyRootPreferences();
  renderApp();
  renderModal();
  void fetchMetaAndSync();
}

bootstrap();
