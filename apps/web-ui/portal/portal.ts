// SPDX-License-Identifier: MIT OR Apache-2.0
// Zero-framework strict TypeScript LAN Web Portal client (WP-08).
// All path validation, ticket/PIN adjudication, lockouts, and atomic publish happen in Rust.

import { resolveErrorCatalogEntry } from "../shared/error_catalog.js";
import { isValidFingerprintHex } from "../shared/fingerprint_grid.js";
import {
  encodeUploadFileName,
  formatBytes,
  formatCountdownMs,
  formatFingerprintMatrix,
  ratioFromDecimalStrings,
} from "../shared/format.js";
import { PIN_LENGTH, PIN_LOCK_DURATION_MS } from "../shared/pin_input.js";
import {
  portalBootSchema,
  portalErrorBodySchema,
  portalMiniWsEventSchema,
  portalPinInputSchema,
  portalPinSuccessSchema,
  portalUploadSuccessSchema,
  type PortalBoot,
  type PortalErrorBody,
  type PortalMiniWsEvent,
} from "../shared/schemas_mini.js";
import { setSlotIcon, type IconName } from "./icons.js";

const MAX_UPLOAD_BYTES_HINT = 4_000_000_000;
const WS_SUBPROTOCOL = "gridyard-portal.v1";
const WS_TOKEN_PREFIX = "gridyard-portal-token.v1.";
const WS_HEARTBEAT_MS = 60_000;
const WS_MAX_RECONNECT_ATTEMPTS = 6;
const WS_BASE_RECONNECT_MS = 1_000;
const WS_MAX_RECONNECT_MS = 15_000;

const TOKEN_KEY = "gridyard.portal.token.v1";
const VERIFIED_FP_KEY = "gridyard.portal.verified.fp.v1";
const VERIFIED_FIRST16_KEY = "gridyard.portal.verified.first16.v1";
const VERIFIED_LAST16_KEY = "gridyard.portal.verified.last16.v1";
const LOCK_UNTIL_KEY = "gridyard.portal.pin_locked_until_ms.v1";
const IME_GRACE_WINDOW_MS = 80;

const HEX16_RE = /^[0-9a-f]{16}$/;
const BANNED_SAFETY_RE = /\u5b89\u5168/g;
const PORTAL_ERROR_OVERRIDES: Readonly<Record<string, string>> = {
  HostOriginForbidden403: "请求来源未通过本地来源校验，已拒绝访问。",
  UnsafePath: "文件名不合规，已拒收。",
  DiskPublishUnsupportedFs: "当前接收目录不支持无覆盖原子写入，已阻止保存。",
  ProtocolViolation: "传输数据不符合协议规则，连接已关闭。",
  PublishedButSourceRetained: "文件已写入目标目录，但临时文件仍保留，请人工核查。",
  TrustPinsCorrupted: "本地信任库损坏或无法可靠写入，已停用自动信任与传输。",
  TrustMismatchPersistFailed: "本地信任库无法可靠写入，已停用自动信任与传输。",
};

type VerifyState = "unverified" | "verified" | "mismatch";
type PortalMode = "https" | "http_compat" | "preview";

interface StorageLike {
  get(key: string): string | null;
  set(key: string, value: string): void;
  remove(key: string): void;
}

interface PortalState {
  mode: PortalMode;
  boot: PortalBoot | null;
  verifyState: VerifyState;
  token: string | null;
  lockedUntilMs: number | null;
  compatExpiresAtMs: number | null;
  compatPort: string | null;
  idleTimeoutMs: string;
  absoluteTimeoutMs: string;
  pinSubmitting: boolean;
  selectedFile: File | null;
  lastCompatUploadKey: string | null;
  activeXhr: XMLHttpRequest | null;
  socket: WebSocket | null;
  heartbeatTimer: ReturnType<typeof setInterval> | null;
  reconnectTimer: ReturnType<typeof setTimeout> | null;
  reconnectAttempts: number;
  lockTimer: ReturnType<typeof setInterval> | null;
  compatTimer: ReturnType<typeof setInterval> | null;
  serverStopping: boolean;
  restorePending: boolean;
  certChangedAlert: boolean;
  imeComposing: boolean;
  lastCompositionEndMs: number | null;
}

function makeStorage(getter: () => Storage | undefined): StorageLike {
  return {
    get(key: string): string | null {
      try {
        return getter()?.getItem(key) ?? null;
      } catch {
        return null;
      }
    },
    set(key: string, value: string): void {
      try {
        getter()?.setItem(key, value);
      } catch {
        // Ignore restricted storage errors (e.g., private browsing modes).
      }
    },
    remove(key: string): void {
      try {
        getter()?.removeItem(key);
      } catch {
        // Ignore restricted storage errors.
      }
    },
  };
}

const sessionStore = makeStorage(() => window.sessionStorage);
const localStore = makeStorage(() => window.localStorage);

function byId(id: string): HTMLElement | null {
  const node = document.getElementById(id);
  return node instanceof HTMLElement ? node : null;
}

function byIdInput(id: string): HTMLInputElement | null {
  const node = document.getElementById(id);
  return node instanceof HTMLInputElement ? node : null;
}

function byIdButton(id: string): HTMLButtonElement | null {
  const node = document.getElementById(id);
  return node instanceof HTMLButtonElement ? node : null;
}

function setText(id: string, text: string): void {
  const el = byId(id);
  if (el && el.textContent !== text) {
    el.textContent = text;
  }
}

function setHidden(id: string, hidden: boolean): void {
  const el = byId(id);
  if (el && el.hidden !== hidden) {
    el.hidden = hidden;
  }
}

function focusWarning(id: string): void {
  const banner = byId(id);
  if (banner && !banner.hidden) {
    banner.focus({ preventScroll: true });
    banner.scrollIntoView({ block: "center", behavior: "auto" });
  }
}

function setDisabled(el: HTMLInputElement | HTMLButtonElement | null, disabled: boolean): void {
  if (!el) {
    return;
  }
  el.disabled = disabled;
  el.setAttribute("aria-disabled", disabled ? "true" : "false");
}

function scrubCopy(raw: string): string {
  return raw.replace(BANNED_SAFETY_RE, "校验");
}

function getLocalizedErrorMessage(errorCode: string | undefined, fallback: string): string {
  if (errorCode) {
    const override = PORTAL_ERROR_OVERRIDES[errorCode];
    if (override) {
      return override;
    }
    const entry = resolveErrorCatalogEntry(errorCode);
    if (entry?.zhMessage) {
      return scrubCopy(entry.zhMessage);
    }
  }
  return scrubCopy(fallback);
}

function parseErrorBody(raw: unknown): PortalErrorBody | null {
  const parsed = portalErrorBodySchema.safeParse(raw);
  return parsed.success ? parsed.data : null;
}

function normalizeHexSegment(raw: string): string {
  return raw.replace(/[\s:-]+/g, "").toLowerCase();
}

function sanitizeDigits(raw: string): string {
  return raw.replace(/[^0-9]/g, "");
}

function parseDecimalMs(raw: string | undefined): number | null {
  if (!raw || !/^(?:0|[1-9][0-9]{0,19})$/.test(raw)) {
    return null;
  }
  try {
    const ms = Number(BigInt(raw));
    return Number.isFinite(ms) && ms > 0 ? ms : null;
  } catch {
    return null;
  }
}

function formatLocalClock(unixMs: number): string {
  const date = new Date(unixMs);
  if (!Number.isFinite(date.getTime())) {
    return "--:--:--";
  }
  return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}:${String(date.getSeconds()).padStart(2, "0")}`;
}

function formatMinutesLabel(msRaw: string): string {
  const ms = parseDecimalMs(msRaw);
  if (ms === null) {
    return "-";
  }
  if (ms >= 3_600_000) {
    const hours = Math.round(ms / 3_600_000);
    return `${hours} 小时`;
  }
  const mins = Math.max(1, Math.round(ms / 60_000));
  return `${mins} 分钟`;
}

function safeHttpsUrl(raw: string): string | null {
  try {
    const parsed = new URL(raw);
    return parsed.protocol === "https:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

function isIconName(value: string): value is IconName {
  return (
    value === "monitor" ||
    value === "brand" ||
    value === "alert" ||
    value === "info" ||
    value === "shield-alert" ||
    value === "shield-off" ||
    value === "shield-check" ||
    value === "lock" ||
    value === "refresh" ||
    value === "copy" ||
    value === "upload" ||
    value === "check"
  );
}

function hydrateStaticIcons(): void {
  document.querySelectorAll<HTMLElement>("[data-icon]").forEach((slot) => {
    const iconName = slot.dataset.icon;
    if (!iconName || !isIconName(iconName)) {
      return;
    }
    const rawSize = Number(slot.dataset.iconSize);
    const size = rawSize === 20 || rawSize === 24 ? rawSize : 16;
    setSlotIcon(slot, iconName, size);
  });
}

function readPersistedLockUntilMs(nowMs: number): number | null {
  const candidates = [localStore.get(LOCK_UNTIL_KEY), sessionStore.get(LOCK_UNTIL_KEY)];
  let latest: number | null = null;
  for (const raw of candidates) {
    if (!raw) {
      continue;
    }
    const trimmed = raw.trim();
    if (!/^[0-9]+$/.test(trimmed)) {
      continue;
    }
    const parsed = Number(trimmed);
    if (!Number.isFinite(parsed) || parsed <= nowMs) {
      continue;
    }
    const bounded = Math.min(parsed, nowMs + PIN_LOCK_DURATION_MS + 10_000);
    if (latest === null || bounded > latest) {
      latest = bounded;
    }
  }
  if (latest === null) {
    localStore.remove(LOCK_UNTIL_KEY);
    sessionStore.remove(LOCK_UNTIL_KEY);
  }
  return latest;
}

function persistLockUntilMs(untilMs: number): void {
  const raw = String(Math.ceil(untilMs));
  localStore.set(LOCK_UNTIL_KEY, raw);
  sessionStore.set(LOCK_UNTIL_KEY, raw);
}

function clearPersistedLock(): void {
  localStore.remove(LOCK_UNTIL_KEY);
  sessionStore.remove(LOCK_UNTIL_KEY);
}

function clearPersistedVerification(): void {
  sessionStore.remove(VERIFIED_FP_KEY);
  sessionStore.remove(VERIFIED_FIRST16_KEY);
  sessionStore.remove(VERIFIED_LAST16_KEY);
}

function persistVerification(fingerprint: string, first16: string, last16: string): void {
  sessionStore.set(VERIFIED_FP_KEY, fingerprint);
  sessionStore.set(VERIFIED_FIRST16_KEY, first16);
  sessionStore.set(VERIFIED_LAST16_KEY, last16);
}

function parseBootConfig(): { mode: PortalMode; boot: PortalBoot | null; parseError: string | null } {
  const bootEl = byId("gy-boot");
  const raw = bootEl?.textContent?.trim() ?? "";
  if (raw.length === 0 || raw === "__BOOT__") {
    return { mode: "preview", boot: null, parseError: null };
  }
  let parsedJson: unknown;
  try {
    parsedJson = JSON.parse(raw);
  } catch {
    return {
      mode: "preview",
      boot: null,
      parseError: "启动参数解析失败，请重新从桌面端打开门户链接。",
    };
  }
  const normalized: Record<string, unknown> =
    typeof parsedJson === "object" && parsedJson !== null && !Array.isArray(parsedJson)
      ? { ...(parsedJson as Record<string, unknown>) }
      : {};
  if (normalized.mode === "http") {
    normalized.mode = "http_compat";
  }
  const result = portalBootSchema.safeParse(normalized);
  if (!result.success) {
    return {
      mode: "preview",
      boot: null,
      parseError: "启动参数未通过格式校验，请重新从桌面端打开门户链接。",
    };
  }
  const boot = result.data;
  const resolvedMode: PortalMode = boot.mode === "https" ? "https" : "http_compat";
  return { mode: resolvedMode, boot, parseError: null };
}

function getBootFingerprintParts(boot: PortalBoot | null): {
  fingerprint: string | null;
  first16: string | null;
  last16: string | null;
} {
  if (!boot?.fingerprint || !isValidFingerprintHex(boot.fingerprint)) {
    return { fingerprint: null, first16: null, last16: null };
  }
  const fp = boot.fingerprint;
  const first16 = boot.first16 && HEX16_RE.test(boot.first16) ? boot.first16 : fp.slice(0, 16);
  const last16 = boot.last16 && HEX16_RE.test(boot.last16) ? boot.last16 : fp.slice(48, 64);
  return { fingerprint: fp, first16, last16 };
}

function createInitialState(): PortalState {
  const { mode, boot, parseError } = parseBootConfig();
  const state: PortalState = {
    mode,
    boot,
    verifyState: "unverified",
    token: null,
    lockedUntilMs: readPersistedLockUntilMs(Date.now()),
    compatExpiresAtMs: parseDecimalMs(boot?.compatExpiresAtMs),
    compatPort: null,
    idleTimeoutMs: boot?.idleTimeoutMs ?? "900000",
    absoluteTimeoutMs: "43200000",
    pinSubmitting: false,
    selectedFile: null,
    lastCompatUploadKey: null,
    activeXhr: null,
    socket: null,
    heartbeatTimer: null,
    reconnectTimer: null,
    reconnectAttempts: 0,
    lockTimer: null,
    compatTimer: null,
    serverStopping: false,
    restorePending: false,
    certChangedAlert: false,
    imeComposing: false,
    lastCompositionEndMs: null,
  };

  if (parseError) {
    setText("preview-title", "门户启动参数异常");
    setText("preview-text", parseError);
    setHidden("preview-banner", false);
  } else if (mode === "preview") {
    setHidden("preview-banner", false);
  }

  return state;
}

const state = createInitialState();

function getPinInputs(): HTMLInputElement[] {
  const list: HTMLInputElement[] = [];
  for (let i = 0; i < PIN_LENGTH; i += 1) {
    const input = byIdInput(`pin-${i}`);
    if (input) {
      list.push(input);
    }
  }
  return list;
}

function isPinLocked(nowMs = Date.now()): boolean {
  return state.lockedUntilMs !== null && state.lockedUntilMs > nowMs;
}

function clearServerCompatSlot(): void {
  const slot = byId("server-compat-slot");
  if (!slot) {
    return;
  }
  // Strip raw __COMPAT_BAR__ template token and hide legacy injected aside (which may contain a loopback-only button).
  slot.replaceChildren();
  slot.hidden = true;
}

function renderBadge(): void {
  const badge = byId("badge");
  const iconSlot = byId("badge-icon");
  const textEl = byId("badge-text");
  if (!badge || !textEl) {
    return;
  }
  let className = "gy-badge gy-badge-unverified";
  let label = "加密·未核验";
  let icon: IconName = "shield-alert";

  if (state.mode === "preview") {
    className = "gy-badge";
    label = "等待服务端状态";
    icon = "info";
  } else if (state.verifyState === "mismatch") {
    className = "gy-badge gy-badge-mismatch";
    label = "校验不一致";
    icon = "shield-off";
  } else if (state.mode === "http_compat") {
    className = "gy-badge gy-badge-plaintext";
    label = "明文 HTTP 未加密";
    icon = "alert";
  } else if (state.verifyState === "verified") {
    className = "gy-badge gy-badge-verified";
    label = "已核验";
    icon = "shield-check";
  }

  if (badge.className !== className || !iconSlot?.firstChild) {
    badge.className = className;
    setSlotIcon(iconSlot, icon, 16);
  }
  setText("badge-text", label);
}

function renderFingerprintGrid(): void {
  const container = byId("fingerprint");
  if (!container) {
    return;
  }
  const { fingerprint } = getBootFingerprintParts(state.boot);
  container.replaceChildren();
  if (!fingerprint) {
    const p = document.createElement("p");
    p.className = "gy-fp-placeholder";
    p.textContent =
      state.mode === "preview"
        ? "等待服务端注入完整 64 位证书指纹"
        : "当前模式未提供 HTTPS 证书指纹";
    container.appendChild(p);
    return;
  }
  const matrix = formatFingerprintMatrix(fingerprint);
  for (const row of matrix) {
    const rowEl = document.createElement("div");
    rowEl.className = "gy-fp-row";
    for (const cell of row) {
      const span = document.createElement("span");
      span.className =
        cell.highlight === "first16"
          ? "gy-fp-cell gy-fp-first"
          : cell.highlight === "last16"
            ? "gy-fp-cell gy-fp-last"
            : "gy-fp-cell";
      span.textContent = cell.text;
      rowEl.appendChild(span);
    }
    container.appendChild(rowEl);
  }
}

function renderCompatHttpsLinks(): void {
  const container = byId("compat-https-links");
  if (!container) {
    return;
  }
  container.replaceChildren();
  const urls = state.boot?.httpsUrls ?? [];
  let added = 0;
  for (const rawUrl of urls) {
    const safeUrl = safeHttpsUrl(rawUrl);
    if (!safeUrl) {
      continue;
    }
    const link = document.createElement("a");
    link.className = "gy-link-btn";
    link.href = safeUrl;
    link.rel = "noopener noreferrer";
    const iconSlot = document.createElement("span");
    iconSlot.className = "gy-icon-slot";
    setSlotIcon(iconSlot, "shield-check", 16);
    const label = document.createElement("span");
    label.textContent = `前往 HTTPS 地址：${safeUrl}`;
    link.append(iconSlot, label);
    container.appendChild(link);
    added += 1;
  }
  container.hidden = added === 0;
}

function stopCompatTimer(): void {
  if (state.compatTimer !== null) {
    clearInterval(state.compatTimer);
    state.compatTimer = null;
  }
}

function updateCompatCountdown(): void {
  if (state.compatExpiresAtMs === null) {
    setHidden("compat-countdown-line", true);
    stopCompatTimer();
    return;
  }
  const remaining = state.compatExpiresAtMs - Date.now();
  setHidden("compat-countdown-line", false);
  setText("compat-port", state.compatPort || location.port || "-");
  setText("compat-countdown", formatCountdownMs(remaining));
  if (remaining <= 0) {
    stopCompatTimer();
    if (state.mode === "http_compat") {
      setText("compat-countdown", "0s");
    } else {
      setHidden("compat-banner", true);
    }
  }
}

function showCompatBanner(port: string | null, expiresAtMs: number | null): void {
  state.compatPort = port;
  state.compatExpiresAtMs = expiresAtMs;
  if (state.mode === "https") {
    setText("compat-title", "警告：电脑还开启了明文 HTTP 兼容模式（未加密）");
  }
  renderCompatHttpsLinks();
  setHidden("compat-banner", false);
  stopCompatTimer();
  updateCompatCountdown();
  if (expiresAtMs !== null && expiresAtMs > Date.now()) {
    state.compatTimer = setInterval(updateCompatCountdown, 1_000);
  }
}

function hideCompatBanner(): void {
  stopCompatTimer();
  state.compatExpiresAtMs = null;
  state.compatPort = null;
  setHidden("compat-banner", true);
}

function stopLockTimer(): void {
  if (state.lockTimer !== null) {
    clearInterval(state.lockTimer);
    state.lockTimer = null;
  }
}

function formatLockRemainingLabel(remainingMs: number): string {
  const secs = Math.max(0, Math.ceil(remainingMs / 1000));
  return `剩余 ${secs} 秒`;
}

function updateLockCountdown(): void {
  if (state.lockedUntilMs === null) {
    stopLockTimer();
    return;
  }
  const remaining = state.lockedUntilMs - Date.now();
  if (remaining <= 0) {
    clearPinLock();
    return;
  }
  setText("lock-countdown", formatLockRemainingLabel(remaining));
}

function applyPinLock(untilMs: number): void {
  const now = Date.now();
  // If the two devices' clocks disagree, never turn a fresh lock into a one-second wait.
  state.lockedUntilMs = untilMs > now && untilMs <= now + PIN_LOCK_DURATION_MS
    ? untilMs : now + PIN_LOCK_DURATION_MS;
  persistLockUntilMs(state.lockedUntilMs);
  clearPinInputs();
  clearSession("");
  triggerPinShake();
  startLockCountdown(state.lockedUntilMs);
  focusWarning("lock-banner");
}

function startLockCountdown(untilMs: number): void {
  stopLockTimer();
  setText("lock-until", formatLocalClock(untilMs));
  state.lockTimer = setInterval(updateLockCountdown, 1_000);
  updateLockCountdown();
}

function clearPinLock(): void {
  const returnFocus = document.activeElement === byId("lock-banner");
  stopLockTimer();
  state.lockedUntilMs = null;
  clearPersistedLock();
  clearPinErrorVisual();
  if (state.verifyState !== "mismatch") {
    setText("pin-status", "现在可重试，请输入电脑上的新 PIN。");
  }
  renderControls();
  const first = byIdInput("pin-0");
  if (returnFocus && first && !first.disabled) {
    first.focus();
  }
}

function renderSessionMeta(): void {
  const verifyLabel = byId("session-verify-label");
  if (verifyLabel) {
    if (state.mode === "http_compat") {
      verifyLabel.className = "gy-meta-chip gy-meta-chip-warn";
      verifyLabel.textContent = "明文 HTTP 未加密";
    } else if (state.verifyState === "verified") {
      verifyLabel.className = "gy-meta-chip gy-meta-chip-ok";
      verifyLabel.textContent = "指纹已核验";
    } else {
      verifyLabel.className = "gy-meta-chip gy-meta-chip-warn";
      verifyLabel.textContent = "加密·未核验";
    }
  }
  setText("session-idle-label", `闲置上限 ${formatMinutesLabel(state.idleTimeoutMs)}`);
  setText("session-abs-label", `最长 ${formatMinutesLabel(state.absoluteTimeoutMs)}`);
}

function setWsStatus(text: string, tone: "neutral" | "ok" | "warn" = "neutral"): void {
  const el = byId("ws-status");
  if (!el) {
    return;
  }
  el.textContent = text;
  el.className =
    tone === "ok"
      ? "gy-meta-chip gy-meta-chip-ok"
      : tone === "warn"
        ? "gy-meta-chip gy-meta-chip-warn"
        : "gy-meta-chip";
}

function renderControls(): void {
  const preview = state.mode === "preview";
  const mismatch = state.verifyState === "mismatch";
  const locked = isPinLocked();
  const stopBlocked = state.serverStopping;

  const verifySection = byId("verify");
  if (verifySection) {
    verifySection.hidden = state.mode === "http_compat";
  }
  const verifyLocked = preview || mismatch || state.mode !== "https";
  setHidden("verify-empty-hint", mismatch);
  setDisabled(byIdInput("fp-first"), verifyLocked);
  setDisabled(byIdInput("fp-last"), verifyLocked);
  setDisabled(byIdButton("verify-btn"), verifyLocked);
  setDisabled(byIdButton("copy-fp-btn"), !getBootFingerprintParts(state.boot).fingerprint);
  const clearVerifyBtn = byIdButton("verify-clear-btn");
  if (clearVerifyBtn) {
    clearVerifyBtn.hidden = state.verifyState !== "verified" || mismatch || state.mode !== "https";
    setDisabled(clearVerifyBtn, verifyLocked);
  }

  const pinBlocked = preview || mismatch || locked || stopBlocked ||
    state.pinSubmitting || state.restorePending || state.token !== null;
  for (const input of getPinInputs()) {
    setDisabled(input, pinBlocked);
  }
  setDisabled(byIdButton("pin-btn"), pinBlocked);
  setDisabled(byIdButton("retry-restore-btn"), pinBlocked);

  const canShowUpload = !preview && !mismatch && state.token !== null && !locked && !state.restorePending;
  setHidden("upload-panel", !canShowUpload);
  setHidden("pin-panel", canShowUpload || (state.mode === "http_compat" && stopBlocked));
  setHidden("pin-heading", mismatch || locked);

  const uploadBusy = state.activeXhr !== null;
  const uploadBlocked = preview || mismatch || locked || stopBlocked || state.token === null;
  const fileInput = byIdInput("file");
  setDisabled(fileInput, uploadBlocked || uploadBusy);
  const dropzone = byId("dropzone");
  if (dropzone) {
    dropzone.classList.toggle("gy-dropzone-disabled", uploadBlocked || uploadBusy);
  }
  const uploadBtn = byIdButton("upload-btn");
  setDisabled(uploadBtn, uploadBlocked || uploadBusy || state.selectedFile === null);
  const cancelBtn = byIdButton("upload-cancel-btn");
  if (cancelBtn) {
    cancelBtn.hidden = !uploadBusy;
    setDisabled(cancelBtn, !uploadBusy);
  }

  setHidden("cert-alert-banner", !state.certChangedAlert || mismatch);
  setHidden("mismatch-banner", !mismatch);
  setHidden("lock-banner", !locked || mismatch);
  setHidden("pin-attempts", mismatch || locked || Boolean(byId("pin-status")?.textContent));
  renderSessionMeta();
  renderBadge();
}

function clearPinInputs(): void {
  for (const input of getPinInputs()) {
    input.value = "";
  }
}

function readPinValue(): string {
  return getPinInputs()
    .map((input) => sanitizeDigits(input.value).slice(0, 1))
    .join("");
}

function triggerPinShake(): void {
  const grid = byId("pin-cells");
  if (!grid) {
    return;
  }
  grid.classList.add("gy-pin-grid-error");
  grid.classList.remove("gy-shake");
  void grid.offsetWidth;
  grid.classList.add("gy-shake");
}

function clearPinErrorVisual(): void {
  const grid = byId("pin-cells");
  if (grid) {
    grid.classList.remove("gy-pin-grid-error", "gy-shake");
  }
}

function setProgress(ratio: number, doneLabel: string, totalLabel: string, isError = false): void {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(ratio) ? ratio : 0));
  const fill = byId("upload-progress-fill");
  if (fill) {
    fill.style.transform = `scaleX(${clamped})`;
    fill.classList.toggle("gy-progress-fill-error", isError);
  }
  const pct = Math.round(clamped * 100);
  setText("upload-progress-text", `${pct}%`);
  setText("upload-progress-bytes", `${doneLabel} / ${totalLabel}`);
  const bar = byId("upload-progress-bar");
  if (bar) {
    bar.setAttribute("aria-valuenow", String(pct));
  }
  setHidden("upload-progress-wrap", false);
}

function showUploadErrorBanner(title: string, message: string): void {
  setText("upload-error-title", title);
  setText("upload-error-text", message);
  setHidden("upload-error-banner", false);
}

function hideUploadErrorBanner(): void {
  setHidden("upload-error-banner", true);
}

function showReceipt(fileName: string, bytesDec: string, sha256Hex: string, originalName?: string): void {
  setText("receipt-file", fileName);
  setText("receipt-bytes", `${formatBytes(bytesDec)}（${bytesDec} 字节）`);
  setText("receipt-sha256", sha256Hex);
  const renamed = originalName !== undefined && originalName.length > 0 && originalName !== fileName;
  setHidden("receipt-rename-note", !renamed);
  setHidden("upload-receipt", false);
}

function enterMismatch(): void {
  state.verifyState = "mismatch";
  state.certChangedAlert = false;
  clearPersistedVerification();
  setText("verify-status", "");
  clearPinInputs();
  clearPinErrorVisual();
  clearSession("");
  focusWarning("mismatch-banner");
}

function cancelReconnectTimer(): void {
  if (state.reconnectTimer !== null) {
    clearTimeout(state.reconnectTimer);
    state.reconnectTimer = null;
  }
}

function closeSocket(): void {
  cancelReconnectTimer();
  if (state.heartbeatTimer !== null) {
    clearInterval(state.heartbeatTimer);
    state.heartbeatTimer = null;
  }
  if (state.socket) {
    const socket = state.socket;
    state.socket = null;
    socket.onopen = null;
    socket.onmessage = null;
    socket.onclose = null;
    socket.onerror = null;
    try {
      socket.close(1000, "client close");
    } catch {
      // Ignore already-closed sockets.
    }
  }
}

function clearSession(message: string): void {
  state.token = null;
  state.pinSubmitting = false;
  state.restorePending = false;
  state.reconnectAttempts = 0;
  sessionStore.remove(TOKEN_KEY);
  closeSocket();
  if (state.activeXhr) {
    const xhr = state.activeXhr;
    state.activeXhr = null;
    xhr.abort();
  }
  setWsStatus("未连接", "neutral");
  setHidden("transient-banner", true);
  setText("pin-status", message);
  renderControls();
}

function scheduleReconnect(): void {
  if (!state.token || state.verifyState === "mismatch" || isPinLocked() || state.serverStopping) {
    return;
  }
  if (state.reconnectAttempts >= WS_MAX_RECONNECT_ATTEMPTS) {
    setWsStatus("实时通道已断开", "warn");
    return;
  }
  cancelReconnectTimer();
  const delay = Math.min(
    WS_BASE_RECONNECT_MS * 2 ** state.reconnectAttempts,
    WS_MAX_RECONNECT_MS,
  );
  state.reconnectAttempts += 1;
  setWsStatus(`正在重连（${state.reconnectAttempts}/${WS_MAX_RECONNECT_ATTEMPTS}）`, "warn");
  state.reconnectTimer = setTimeout(() => {
    state.reconnectTimer = null;
    connectSocket();
  }, delay);
}

function handleWsEvent(event: PortalMiniWsEvent): void {
  switch (event.type) {
    case "session": {
      if (state.verifyState === "mismatch") {
        return;
      }
      state.idleTimeoutMs = event.session_idle_timeout_ms;
      state.absoluteTimeoutMs = event.session_absolute_timeout_ms;
      // Never upgrade an unverified client badge purely from server/WS session state.
      if (!event.verified && state.verifyState === "verified") {
        state.verifyState = "unverified";
        clearPersistedVerification();
      }
      renderControls();
      return;
    }
    case "certificate_changed": {
      if (state.mode !== "https") {
        return;
      }
      const nextFp = event.fingerprint;
      if (state.boot) {
        state.boot = {
          ...state.boot,
          fingerprint: nextFp,
          first16: nextFp.slice(0, 16),
          last16: nextFp.slice(48, 64),
        };
      }
      state.verifyState = "unverified";
      state.certChangedAlert = true;
      clearPersistedVerification();
      const firstInput = byIdInput("fp-first");
      const lastInput = byIdInput("fp-last");
      if (firstInput) {
        firstInput.value = "";
      }
      if (lastInput) {
        lastInput.value = "";
      }
      renderFingerprintGrid();
      setText(
        "cert-alert-text",
        "桌面端证书已重签，完整 64 位指纹已更新，核验状态已重置为「加密·未核验」。请重新核对后再继续。",
      );
      setText("verify-status", "证书已变更，请重新输入新指纹的前 16 位与末 16 位并核对。");
      renderControls();
      return;
    }
    case "pin_locked": {
      const untilMs = parseDecimalMs(event.locked_until_ms) ?? Date.now() + PIN_LOCK_DURATION_MS;
      applyPinLock(untilMs);
      return;
    }
    case "pin_unlocked": {
      updateLockCountdown();
      return;
    }
    case "compat_enabled": {
      showCompatBanner(event.port, parseDecimalMs(event.expires_at_ms));
      return;
    }
    case "compat_disabled": {
      if (state.mode === "https") {
        hideCompatBanner();
      } else {
        stopCompatTimer();
        state.serverStopping = true;
        setHidden("compat-countdown-line", true);
        setText("compat-title", "电脑已关闭明文 HTTP 兼容模式");
        setText("compat-action", "请切回电脑上的 HTTPS 地址继续。");
        clearSession("");
      }
      return;
    }
    case "upload_progress": {
      const ratio = ratioFromDecimalStrings(event.bytes, event.total);
      setProgress(ratio, formatBytes(event.bytes), formatBytes(event.total), false);
      return;
    }
    case "upload_completed": {
      setProgress(1, formatBytes(event.bytes), formatBytes(event.bytes), false);
      showReceipt(event.file, event.bytes, event.sha256, state.selectedFile?.name);
      const key = `${event.file}:${event.sha256}`;
      if (state.lastCompatUploadKey !== key) {
        setText("upload-status", `已保存到桌面端：${event.file}`);
      }
      return;
    }
  }
}

function connectSocket(): void {
  closeSocket();
  if (!state.token || state.verifyState === "mismatch" || isPinLocked() || state.serverStopping) {
    return;
  }
  const scheme = location.protocol === "https:" ? "wss://" : "ws://";
  const url = `${scheme}${location.host}/ws`;
  let socket: WebSocket;
  try {
    socket = new WebSocket(url, [WS_SUBPROTOCOL, `${WS_TOKEN_PREFIX}${state.token}`]);
  } catch {
    scheduleReconnect();
    return;
  }
  state.socket = socket;
  setWsStatus("实时通道连接中", "neutral");

  socket.onopen = () => {
    if (state.socket !== socket) {
      return;
    }
    state.reconnectAttempts = 0;
    setWsStatus("实时通道已连接", "ok");
    state.heartbeatTimer = setInterval(() => {
      if (socket.readyState === WebSocket.OPEN) {
        try {
          socket.send(JSON.stringify({ type: "ping" }));
        } catch {
          // Close handler will handle disconnect.
        }
      }
    }, WS_HEARTBEAT_MS);
  };

  socket.onmessage = (msgEvent) => {
    if (state.socket !== socket || typeof msgEvent.data !== "string") {
      return;
    }
    let json: unknown;
    try {
      json = JSON.parse(msgEvent.data);
    } catch {
      return;
    }
    const parsed = portalMiniWsEventSchema.safeParse(json);
    if (!parsed.success) {
      return;
    }
    handleWsEvent(parsed.data);
  };

  socket.onclose = (closeEvent) => {
    if (state.socket !== socket) {
      return;
    }
    state.socket = null;
    if (state.heartbeatTimer !== null) {
      clearInterval(state.heartbeatTimer);
      state.heartbeatTimer = null;
    }
    if (closeEvent.code === 1008) {
      clearSession("会话已过期、被撤销或未通过校验，请重新输入 PIN。");
      showUploadErrorBanner(
        "会话已失效，临时文件已清理",
        "会话已过期或被桌面端撤销。若有进行中的上传，服务端已自动清理未完成的 .part 临时文件（当前版本不支持浏览器断点续传）。",
      );
      return;
    }
    if (closeEvent.code === 1001) {
      state.serverStopping = true;
      setWsStatus("桌面端已停止门户", "warn");
      showUploadErrorBanner(
        "桌面端服务已停止",
        "本地桌面端正在停止或已关闭 Web 门户。未完成的 .part 临时文件会被自动清理（当前版本不支持浏览器断点续传）。",
      );
      renderControls();
      return;
    }
    scheduleReconnect();
  };

  socket.onerror = () => {
    if (state.socket === socket) {
      setWsStatus("实时通道异常", "warn");
    }
  };
}

// Only a completely blank pair opts into an unverified connection. Both actions
// check current inputs so editing a verified value cannot reuse an old match.
function checkFingerprintInputs(): { fingerprint: string; first: string; last: string } | "empty" | null {
  const firstInput = byIdInput("fp-first");
  const lastInput = byIdInput("fp-last");
  const first = normalizeHexSegment(firstInput?.value ?? "");
  const last = normalizeHexSegment(lastInput?.value ?? "");
  if (!firstInput?.value.trim() && !lastInput?.value.trim()) {
    return "empty";
  }
  if (!HEX16_RE.test(first) || !HEX16_RE.test(last)) {
    setText("verify-status", "请填全两栏，每栏 16 位（0–9、a–f），或全部留空。");
    (HEX16_RE.test(first) ? lastInput : firstInput)?.focus();
    return null;
  }

  const parts = getBootFingerprintParts(state.boot);
  if (!parts.fingerprint || !parts.first16 || !parts.last16) {
    setText("verify-status", "缺少证书指纹，请从电脑重新打开链接。");
    firstInput?.focus();
    return null;
  }
  if (first !== parts.first16 || last !== parts.last16) {
    enterMismatch();
    return null;
  }
  return { fingerprint: parts.fingerprint, first, last };
}

function handleVerifyFingerprint(): void {
  if (state.mode !== "https" || state.verifyState === "mismatch") {
    return;
  }
  const inputs = checkFingerprintInputs();
  if (!inputs) {
    return;
  }
  if (inputs === "empty") {
    setText("verify-status", "请填写电脑上显示的前 16 位和末 16 位。");
    byIdInput("fp-first")?.focus();
    return;
  }
  state.verifyState = "verified";
  state.certChangedAlert = false;
  persistVerification(inputs.fingerprint, inputs.first, inputs.last);
  setText("verify-status", "首尾两行一致，请确认浏览器证书详情也与电脑一致。");
  renderControls();
}

function invalidateVerification(): void {
  if (state.verifyState === "mismatch" || state.mode !== "https") {
    return;
  }
  setText("verify-status", "");
  if (state.verifyState !== "verified") {
    return;
  }
  state.verifyState = "unverified";
  clearPersistedVerification();
  renderControls();
}

function handleResetVerification(): void {
  if (state.verifyState === "mismatch" || state.mode !== "https") {
    return;
  }
  invalidateVerification();
  const firstInput = byIdInput("fp-first");
  const lastInput = byIdInput("fp-last");
  if (firstInput) {
    firstInput.value = "";
  }
  if (lastInput) {
    lastInput.value = "";
  }
  setText("verify-status", "已重置为「加密·未核验」。");
  firstInput?.focus();
}

async function handleCopyFingerprint(): Promise<void> {
  const { fingerprint } = getBootFingerprintParts(state.boot);
  if (!fingerprint) {
    return;
  }
  try {
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(fingerprint);
    } else {
      const textarea = document.createElement("textarea");
      textarea.value = fingerprint;
      textarea.setAttribute("readonly", "readonly");
      textarea.style.position = "fixed";
      textarea.style.opacity = "0";
      document.body.appendChild(textarea);
      textarea.select();
      document.execCommand("copy");
      textarea.remove();
    }
    setText("copy-fp-label", "已复制");
    setText("verify-status", "已复制完整 64 位无空格指纹。");
    setTimeout(() => setText("copy-fp-label", "复制指纹"), 1_800);
  } catch {
    setText("verify-status", "浏览器拒绝剪贴板写入，请长按指纹区域手动复制。");
  }
}

function parseLockedUntilFromResponse(response: Response, body: PortalErrorBody | null): number {
  const now = Date.now();
  const deadline = parseDecimalMs(body?.locked_until_ms);
  const retrySeconds = parseDecimalMs(body?.retry_after_seconds) ??
    parseDecimalMs(response.headers.get("Retry-After")?.trim());
  const relative = retrySeconds === null ? null : now + retrySeconds * 1_000;
  if (deadline !== null && deadline > now && deadline <= now + PIN_LOCK_DURATION_MS) {
    return Math.max(deadline, relative ?? deadline);
  }
  return relative ?? now + PIN_LOCK_DURATION_MS;
}

async function submitPin(): Promise<void> {
  if (
    state.mode === "preview" || state.verifyState === "mismatch" || isPinLocked() ||
    state.pinSubmitting || state.restorePending || state.serverStopping || state.token !== null
  ) {
    return;
  }
  const inputs = state.mode === "https" ? checkFingerprintInputs() : "empty";
  if (!inputs) {
    return;
  }
  clearPinErrorVisual();
  const pin = readPinValue();
  const pinCheck = portalPinInputSchema.safeParse(pin);
  if (!pinCheck.success) {
    triggerPinShake();
    setText("pin-status", "请输入完整的 6 位数字 PIN。");
    setHidden("pin-attempts", true);
    const cells = getPinInputs();
    const firstEmpty = cells.find((input) => sanitizeDigits(input.value).length === 0) ?? cells[0];
    firstEmpty?.focus();
    return;
  }

  const payload: { pin: string; fingerprint_first16?: string; fingerprint_last16?: string } = {
    pin: pinCheck.data,
  };
  if (inputs !== "empty") {
    payload.fingerprint_first16 = inputs.first;
    payload.fingerprint_last16 = inputs.last;
  }

  state.pinSubmitting = true;
  setText("pin-status", "正在向桌面端校验 PIN…");
  renderControls();

  let response: Response;
  try {
    response = await fetch("/pin", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
  } catch {
    if (!state.pinSubmitting) {
      return;
    }
    state.pinSubmitting = false;
    setText("pin-status", "无法连接本地桌面端，请确认桌面端门户仍在运行。");
    renderControls();
    return;
  }

  const rawJson: unknown = await response.json().catch(() => null);
  // A mismatch can end the session while the request or its body is still pending.
  if (!state.pinSubmitting) {
    return;
  }
  state.pinSubmitting = false;
  clearPinInputs();

  const errorBody = parseErrorBody(rawJson);

  if (response.status === 403) {
    if (errorBody?.error_code === "CertificateFingerprintMismatch") {
      enterMismatch();
      return;
    }
    setText(
      "pin-status",
      getLocalizedErrorMessage(
        errorBody?.error_code ?? "HostOriginForbidden403",
        "请求来源未通过本地来源校验，已拒绝访问。",
      ),
    );
    renderControls();
    return;
  }

  if (response.status === 423) {
    applyPinLock(parseLockedUntilFromResponse(response, errorBody));
    return;
  }

  if (response.status === 401) {
    triggerPinShake();
    const remaining =
      typeof errorBody?.remaining_attempts === "number" && Number.isFinite(errorBody.remaining_attempts)
        ? Math.max(0, Math.trunc(errorBody.remaining_attempts))
        : null;
    if (remaining !== null) {
      setText("pin-status", `PIN 不正确，还可以尝试 ${remaining} 次。`);
    } else {
      setText("pin-status", getLocalizedErrorMessage("PinInvalidOrWrong", "PIN 不正确，请重新输入。"));
    }
    renderControls();
    getPinInputs()[0]?.focus();
    return;
  }

  if (response.status === 408 || response.status === 413 || response.status === 400) {
    const fallbackCode =
      response.status === 408
        ? "BodyTimeout408"
        : response.status === 413
          ? "BodyTooLarge413"
          : "PinInvalidOrWrong";
    const fallbackMsg =
      response.status === 408
        ? "请求超时，连接已关闭。"
        : response.status === 413
          ? "请求内容超过大小限制，已拒绝。"
          : "PIN 格式不正确，请输入 6 位数字。";
    setText("pin-status", getLocalizedErrorMessage(errorBody?.error_code ?? fallbackCode, fallbackMsg));
    renderControls();
    return;
  }

  if (!response.ok) {
    setText(
      "pin-status",
      getLocalizedErrorMessage(errorBody?.error_code, "本地服务暂时不可用，请稍后重试。"),
    );
    renderControls();
    return;
  }

  const parsedSuccess = portalPinSuccessSchema.safeParse(rawJson);
  if (!parsedSuccess.success) {
    setText("pin-status", "本地服务响应格式异常，已拒绝建立会话。");
    renderControls();
    return;
  }

  state.token = parsedSuccess.data.token;
  state.idleTimeoutMs = parsedSuccess.data.session_idle_timeout_ms;
  state.absoluteTimeoutMs = parsedSuccess.data.session_absolute_timeout_ms;
  state.serverStopping = false;
  state.restorePending = false;
  sessionStore.set(TOKEN_KEY, state.token);

  // Never auto-upgrade unverified HTTPS solely from PIN success; respect server downgrade if false.
  if (!parsedSuccess.data.verified && state.verifyState === "verified") {
    state.verifyState = "unverified";
    clearPersistedVerification();
  }

  setHidden("transient-banner", true);
  hideUploadErrorBanner();
  setText("pin-status", "");
  setText("upload-status", "PIN 已验证，电脑已换发新 PIN。");
  renderControls();
  byIdInput("file")?.focus();
  connectSocket();
}

function handleSelectedFile(file: File | null): void {
  state.selectedFile = file;
  hideUploadErrorBanner();
  setHidden("upload-receipt", true);
  setHidden("upload-progress-wrap", true);
  if (!file) {
    setText("file-label", "点击选择文件，或拖拽文件到此");
    setText("file-meta", "未选择文件");
    setText("upload-status", "");
    renderControls();
    return;
  }
  setText("file-label", file.name);
  setText("file-meta", `${formatBytes(file.size)}（${file.size} 字节）`);
  if (file.size === 0) {
    setText("upload-status", "不支持上传 0 字节空文件，请重新选择。");
  } else if (file.size > MAX_UPLOAD_BYTES_HINT) {
    setText("upload-status", "文件超过 4 GB 上限，请选择更小的文件。");
  } else {
    setText("upload-status", "已就绪，点击「发送到桌面端」开始传输。");
  }
  renderControls();
}

function uploadSelectedFile(): void {
  if (
    state.mode === "preview" ||
    state.verifyState === "mismatch" ||
    isPinLocked() ||
    state.serverStopping ||
    !state.token ||
    !state.selectedFile ||
    state.activeXhr !== null
  ) {
    return;
  }
  if (state.mode === "https" && !checkFingerprintInputs()) {
    return;
  }
  const file = state.selectedFile;
  if (file.size === 0) {
    showUploadErrorBanner("文件不可上传", "不能上传 0 字节空文件，请选择有效文件。");
    return;
  }
  if (file.size > MAX_UPLOAD_BYTES_HINT) {
    showUploadErrorBanner("文件超过上限", "单文件大小不能超过 4,000,000,000 字节（约 3.73 GiB）。");
    return;
  }

  hideUploadErrorBanner();
  state.lastCompatUploadKey = null;
  setHidden("upload-receipt", true);
  setProgress(0, "0 B", formatBytes(file.size), false);
  setText("upload-status", "正在发送文件到桌面端…");

  const xhr = new XMLHttpRequest();
  state.activeXhr = xhr;
  renderControls();

  xhr.open("POST", "/upload", true);
  xhr.setRequestHeader("Authorization", `Bearer ${state.token}`);
  xhr.setRequestHeader("Content-Type", "application/octet-stream");
  xhr.setRequestHeader("X-GridYard-File-Name", encodeUploadFileName(file.name));

  xhr.upload.onprogress = (progressEvent) => {
    if (state.activeXhr !== xhr) {
      return;
    }
    const total = progressEvent.lengthComputable && progressEvent.total > 0 ? progressEvent.total : file.size;
    const ratio = total > 0 ? progressEvent.loaded / total : 0;
    setProgress(ratio, formatBytes(progressEvent.loaded), formatBytes(total), false);
  };

  const finishXhr = (): boolean => {
    if (state.activeXhr !== xhr) {
      return false;
    }
    state.activeXhr = null;
    renderControls();
    return true;
  };

  xhr.onabort = () => {
    if (!finishXhr()) return;
    setProgress(0, "0 B", formatBytes(file.size), true);
    showUploadErrorBanner(
      "上传已取消，结果待确认",
      "已中止发送，但浏览器未收到服务端清理回执，请在桌面端核查正式文件与 .part 临时文件（当前版本不支持浏览器断点续传，如需发送请重新开始）。",
    );
    setText("upload-status", "上传已取消。");
  };

  xhr.onerror = () => {
    if (!finishXhr()) return;
    setProgress(0, "0 B", formatBytes(file.size), true);
    showUploadErrorBanner(
      "连接中断，结果待确认",
      "与本地桌面端的连接已断开，浏览器未收到服务端终态回执，无法确认正式文件或 .part 临时文件状态，请在桌面端核查后再决定是否重发。",
    );
    setText("upload-status", "上传中断：连接已断开。");
  };

  xhr.ontimeout = () => {
    if (!finishXhr()) return;
    setProgress(0, "0 B", formatBytes(file.size), true);
    showUploadErrorBanner(
      "上传超时，结果待确认",
      "上传响应超时，浏览器未收到服务端终态回执，无法确认正式文件或 .part 临时文件状态，请在桌面端核查后再决定是否重发。",
    );
    setText("upload-status", "上传超时。");
  };

  xhr.onload = () => {
    if (!finishXhr()) return;
    let parsedJson: unknown = null;
    try {
      parsedJson = xhr.responseText ? JSON.parse(xhr.responseText) : null;
    } catch {
      parsedJson = null;
    }
    const errBody = parseErrorBody(parsedJson);

    if (xhr.status === 200) {
      const parsedSuccess = portalUploadSuccessSchema.safeParse(parsedJson);
      if (!parsedSuccess.success) {
        showUploadErrorBanner(
          "回执格式异常",
          "桌面端返回了无法校验的回执内容，请在桌面端确认文件是否已落盘。",
        );
        return;
      }
      const data = parsedSuccess.data;
      setProgress(1, formatBytes(data.bytes), formatBytes(data.bytes), false);
      showReceipt(data.file, data.bytes, data.sha256, file.name);
      if (data.non_atomic_warning) {
        state.lastCompatUploadKey = `${data.file}:${data.sha256}`;
        setText("upload-status", `发送完成：${data.file}（${scrubCopy(data.non_atomic_warning)}）`);
      } else {
        state.lastCompatUploadKey = null;
        setText("upload-status", `发送完成：${data.file}`);
      }
      return;
    }

    if (xhr.status === 401) {
      clearSession("会话已过期或已被撤销，请重新输入 PIN。");
      showUploadErrorBanner(
        "会话已过期，结果待确认",
        "当前登录已失效，浏览器未收到服务端终态回执，请在桌面端核查正式文件与 .part 临时文件后重新输入 PIN。",
      );
      return;
    }

    if (xhr.status === 403 && errBody?.error_code === "CertificateFingerprintMismatch") {
      enterMismatch();
      return;
    }

    const fallbackCode =
      xhr.status === 411
        ? "LengthRequired411"
        : xhr.status === 429
          ? "UploadBusy429"
          : xhr.status === 403
            ? "HostOriginForbidden403"
            : errBody?.error_code;
    const baseMsg = getLocalizedErrorMessage(
      fallbackCode,
      errBody?.message || "上传未能完成，服务端终态待桌面端确认。",
    );
    setProgress(0, "0 B", formatBytes(file.size), true);
    if (fallbackCode === "PublishedButSourceRetained") {
      showUploadErrorBanner(
        "文件已发布，临时文件仍保留",
        `${baseMsg} 请在桌面端核查并处理保留的 .part 文件。`,
      );
    } else {
      showUploadErrorBanner(
        "上传未完成，结果待确认",
        `${baseMsg} 请求未收到可证明落盘终态的回执，请在桌面端核查文件与临时文件。`,
      );
    }
    setText("upload-status", baseMsg);
  };

  try {
    xhr.send(file);
  } catch {
    if (!finishXhr()) return;
    showUploadErrorBanner(
      "发送失败，结果待确认",
      "浏览器无法读取或发送所选文件，未收到服务端终态回执；请在桌面端核查正式文件与 .part 临时文件。",
    );
  }
}

function handleCancelUpload(): void {
  if (state.activeXhr) {
    state.activeXhr.abort();
  }
}

async function restoreSession(): Promise<void> {
  if (
    state.mode === "preview" || state.verifyState === "mismatch" || state.restorePending ||
    state.pinSubmitting || state.token !== null || state.serverStopping
  ) {
    renderControls();
    return;
  }

  if (state.mode === "https") {
    const parts = getBootFingerprintParts(state.boot);
    const savedFp = sessionStore.get(VERIFIED_FP_KEY);
    const savedFirst = sessionStore.get(VERIFIED_FIRST16_KEY);
    const savedLast = sessionStore.get(VERIFIED_LAST16_KEY);
    if (
      parts.fingerprint &&
      parts.first16 &&
      parts.last16 &&
      savedFp === parts.fingerprint &&
      savedFirst === parts.first16 &&
      savedLast === parts.last16
    ) {
      state.verifyState = "verified";
      const firstInput = byIdInput("fp-first");
      const lastInput = byIdInput("fp-last");
      if (firstInput) {
        firstInput.value = savedFirst;
      }
      if (lastInput) {
        lastInput.value = savedLast;
      }
    } else if (savedFp !== null || savedFirst !== null || savedLast !== null) {
      clearPersistedVerification();
    }
  }

  if (state.lockedUntilMs !== null && isPinLocked()) {
    clearSession("");
    byId("pin-cells")?.classList.add("gy-pin-grid-error");
    startLockCountdown(state.lockedUntilMs);
    return;
  }

  // Keep the cached credential out of the active upload path until /authorized succeeds.
  const token = sessionStore.get(TOKEN_KEY);
  if (!token) {
    renderControls();
    return;
  }

  state.restorePending = true;
  setText("pin-status", "正在恢复连接…");
  renderControls();
  let response: Response;
  try {
    response = await fetch("/authorized", {
      method: "GET",
      headers: { Authorization: `Bearer ${token}` },
    });
  } catch {
    if (!state.restorePending) {
      return;
    }
    // Transient network error: preserve sessionStorage token and allow retry.
    state.restorePending = false;
    setText("pin-status", "");
    setText("transient-title", "暂时无法连接到桌面端");
    setText("transient-text", "网络抖动或桌面端暂未响应，已保留当前登录状态，请稍后重试。");
    setHidden("transient-banner", false);
    renderControls();
    return;
  }

  if (!state.restorePending) {
    return;
  }
  state.restorePending = false;
  setText("pin-status", "");
  if (response.status === 204) {
    state.token = token;
    setHidden("transient-banner", true);
    renderControls();
    connectSocket();
    return;
  }
  if (response.status === 401 || response.status === 403) {
    setHidden("transient-banner", true);
    clearSession("会话已过期或已被撤销，请重新输入 PIN。");
    return;
  }
  // 500 / 503 / other transient server errors: do NOT wipe session!
  setText("transient-title", `桌面端暂时不可用（HTTP ${response.status}）`);
  setText("transient-text", "已保留当前登录状态，请稍后点击「重试连接」。");
  setHidden("transient-banner", false);
  renderControls();
}

function distributePinDigits(inputs: HTMLInputElement[], startIndex: number, raw: string): void {
  const digits = sanitizeDigits(raw);
  if (digits.length === 0) {
    return;
  }
  const actualStart = digits.length >= PIN_LENGTH ? 0 : startIndex;
  let lastIndex = actualStart;
  for (let offset = 0; offset < digits.length && actualStart + offset < inputs.length; offset += 1) {
    const target = inputs[actualStart + offset];
    if (target) {
      target.value = digits.charAt(offset);
      lastIndex = actualStart + offset;
    }
  }
  const nextFocus = Math.min(inputs.length - 1, lastIndex + 1);
  inputs[nextFocus]?.focus();
}

function pinImeGraceWindowActive(): boolean {
  return (
    state.lastCompositionEndMs !== null &&
    Date.now() - state.lastCompositionEndMs < IME_GRACE_WINDOW_MS
  );
}

function pinImeBlocked(event: KeyboardEvent): boolean {
  return state.imeComposing || event.isComposing || event.keyCode === 229 || pinImeGraceWindowActive();
}

function bindPinInputs(): void {
  const inputs = getPinInputs();
  inputs.forEach((input, index) => {
    input.addEventListener("compositionstart", () => {
      state.imeComposing = true;
    });
    input.addEventListener("compositionend", () => {
      state.imeComposing = false;
      state.lastCompositionEndMs = Date.now();
    });
    input.addEventListener("blur", () => {
      state.imeComposing = false;
      state.lastCompositionEndMs = null;
    });
    input.addEventListener("input", (event) => {
      if (
        state.imeComposing ||
        (event instanceof InputEvent && event.isComposing) ||
        pinImeGraceWindowActive()
      ) {
        return;
      }
      clearPinErrorVisual();
      const digits = sanitizeDigits(input.value);
      if (digits.length > 1) {
        input.value = "";
        distributePinDigits(inputs, index, digits);
        return;
      }
      input.value = digits;
      if (digits.length === 1 && index < inputs.length - 1) {
        inputs[index + 1]?.focus();
      }
    });

    input.addEventListener("keydown", (event) => {
      if (pinImeBlocked(event)) {
        return;
      }
      if (event.key === "Backspace") {
        clearPinErrorVisual();
        if (input.value.length > 0) {
          input.value = "";
          event.preventDefault();
          return;
        }
        if (index > 0) {
          const prev = inputs[index - 1];
          if (prev) {
            prev.value = "";
            prev.focus();
          }
          event.preventDefault();
        }
        return;
      }
      if (event.key === "ArrowLeft" && index > 0) {
        inputs[index - 1]?.focus();
        event.preventDefault();
        return;
      }
      if (event.key === "ArrowRight" && index < inputs.length - 1) {
        inputs[index + 1]?.focus();
        event.preventDefault();
        return;
      }
      if (event.key === "Enter") {
        event.preventDefault();
        void submitPin();
      }
    });

    input.addEventListener("paste", (event) => {
      const pasted = event.clipboardData?.getData("text") ?? "";
      const digits = sanitizeDigits(pasted);
      if (digits.length === 0) {
        return;
      }
      event.preventDefault();
      clearPinErrorVisual();
      distributePinDigits(inputs, index, digits);
    });
  });
}

function bindEvents(): void {
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && state.lockedUntilMs !== null) {
      updateLockCountdown();
    }
  });
  byIdInput("fp-first")?.addEventListener("input", invalidateVerification);
  byIdInput("fp-last")?.addEventListener("input", invalidateVerification);
  byIdButton("verify-btn")?.addEventListener("click", handleVerifyFingerprint);
  byIdButton("verify-clear-btn")?.addEventListener("click", handleResetVerification);
  byIdButton("copy-fp-btn")?.addEventListener("click", () => {
    void handleCopyFingerprint();
  });
  byIdButton("pin-btn")?.addEventListener("click", () => {
    void submitPin();
  });
  byIdButton("upload-btn")?.addEventListener("click", uploadSelectedFile);
  byIdButton("upload-cancel-btn")?.addEventListener("click", handleCancelUpload);
  byIdButton("logout-btn")?.addEventListener("click", () => {
    clearSession("已退出本页会话。如需重新上传，请在桌面端查看新 PIN。");
    handleSelectedFile(null);
    byIdInput("pin-0")?.focus();
  });
  byIdButton("retry-restore-btn")?.addEventListener("click", () => {
    void restoreSession();
  });

  const fileInput = byIdInput("file");
  fileInput?.addEventListener("change", () => {
    handleSelectedFile(fileInput.files?.[0] ?? null);
  });

  const dropzone = byId("dropzone");
  if (dropzone) {
    dropzone.addEventListener("dragover", (event) => {
      event.preventDefault();
      if (!fileInput?.disabled) {
        dropzone.classList.add("gy-dropzone-active");
      }
    });
    dropzone.addEventListener("dragleave", () => {
      dropzone.classList.remove("gy-dropzone-active");
    });
    dropzone.addEventListener("drop", (event) => {
      event.preventDefault();
      dropzone.classList.remove("gy-dropzone-active");
      if (fileInput?.disabled) {
        return;
      }
      const dropped = event.dataTransfer?.files?.[0] ?? null;
      handleSelectedFile(dropped);
    });
  }

  bindPinInputs();
}

function init(): void {
  hydrateStaticIcons();
  clearServerCompatSlot();
  renderFingerprintGrid();

  if (state.mode === "http_compat") {
    setHidden("pin-step", true);
    setText("pin-title", "输入明文 HTTP 专用的 6 位 PIN");
    showCompatBanner(location.port || null, state.compatExpiresAtMs);
  } else {
    hideCompatBanner();
  }

  bindEvents();
  void restoreSession();
}

init();
