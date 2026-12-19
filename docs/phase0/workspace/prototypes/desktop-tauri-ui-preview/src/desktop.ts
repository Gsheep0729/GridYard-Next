// SPDX-License-Identifier: MIT OR Apache-2.0
// GridYard-Next Desktop Shell Preview (Phase 0 in-memory simulation; zero real Tauri/Rust/network/disk).

import {
  buildR3Diagnostic,
  getConnTierMeta,
  isChatAllowedForTier,
  type ConnTier,
} from "@gy-kit/conn_tier_badge.js";
import {
  diffFingerprints,
  isValidFingerprintHex,
  splitFingerprintGroups,
} from "@gy-kit/fingerprint_grid.js";
import {
  createImeGuardState,
  handleCompositionEnd,
  handleCompositionStart,
  shouldBlockSubmit,
  shouldSubmitOnKeydown,
  type ImeBlockReason,
  type ImeGuardState,
} from "@gy-kit/ime_guard.js";
import {
  HTTP_COMPAT_CONFIRM_PHRASE,
  type BackupManifest,
  type ConnTierName,
  type IpcEvent,
  type MaterialMode,
  type TransferSessionStatus,
} from "@gy-kit/ipc_schemas.js";
import {
  closeModal,
  createModalState,
  openModal,
  trapModalTab,
  type ModalState,
} from "@gy-kit/modal_sheet.js";
import {
  PIN_LENGTH,
  PIN_MAX_ATTEMPTS,
  applyPinBackspace,
  applyPinDigit,
  applyPinPaste,
  createPinState,
  getPinRemainingSeconds,
  isPinLocked,
  submitPinAttempt,
  type PinState,
} from "@gy-kit/pin_input.js";
import {
  createToastQueue,
  dismissToast,
  pruneExpiredToasts,
  pushToast,
  switchToastView,
  type ToastItem,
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

import { DesktopMockBridge } from "./bridge.js";
import { createIcon, SVG_NS, type IconName } from "./icons.js";

type ViewId = "peers" | "transfers" | "chat" | "portal" | "backup" | "settings";
type ThemeMode = "light" | "dark";

interface NavItemDef {
  readonly id: ViewId;
  readonly label: string;
  readonly title: string;
  readonly subtitle: string;
  readonly icon: IconName;
}

interface PeerRecord {
  readonly id: string;
  readonly name: string;
  readonly osLabel: string;
  readonly address: string;
  readonly fingerprintHex: string;
  trustState: TrustBackendState;
  lastSeenMs: number;
}

interface ChatEntry {
  readonly id: string;
  readonly sender: "self" | "peer";
  readonly text: string;
  readonly tier: ConnTier;
  readonly timeLabel: string;
}

interface BatchFileMeta {
  readonly id: string;
  readonly relPath: string;
  readonly name: string;
  readonly sizeBytes: number;
}

const SAMPLE_FP_MAC = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const SAMPLE_FP_LINUX = "4a7c8b21f09e33d5118ab45c6de09f1288cc44112233aa556677889900bbcafe";
const SAMPLE_MISMATCH_FP = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f0cafe";
const SAMPLE_TLS_CERT_SHA = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

const FOLD_THRESHOLD = 10;
const COUNTDOWN_CIRCUMFERENCE = 2 * Math.PI * 22;
// Fingerprint grid layout: 8 groups x 4 hex chars per role="row" (2 rows = 16 groups = 64 hex).
const FP_GRID_COLUMNS = 8;

const NAV_ITEMS: readonly NavItemDef[] = [
  {
    id: "peers",
    label: "设备与信任",
    title: "设备与信任",
    subtitle: "显式带外指纹核验 · 4 态/6 态 fail-closed 信任门控",
    icon: "peers",
  },
  {
    id: "transfers",
    label: "传输队列",
    title: "传输队列",
    subtitle: "量化 scaleX 进度 · 12 选 10 批次折叠 · 无回滚诚实终态",
    icon: "transfers",
  },
  {
    id: "chat",
    label: "直连聊天",
    title: "直连聊天",
    subtitle: "DEC-016 仅限直连（Tier 0/1）· 4 重 IME 组合态防误发",
    icon: "chat",
  },
  {
    id: "portal",
    label: "Web 门户",
    title: "Web 门户",
    subtitle: "本地自签 HTTPS 默认开启 · 一次性 6 位 PIN · 423 Locked",
    icon: "portal",
  },
  {
    id: "backup",
    label: "历史与备份",
    title: "历史与备份",
    subtitle: "SQLite WAL 摘要 · 密钥与 trust_pins.json 物理隔离排除",
    icon: "backup",
  },
  {
    id: "settings",
    label: "设置与诊断",
    title: "设置与诊断",
    subtitle: "三级材质 / Linux 实底回退 · DiskPublishUnsupportedFs · IPC 桥接",
    icon: "settings",
  },
];

const BATCH_FILES_12: readonly BatchFileMeta[] = [
  { id: "f-01", relPath: "课程资料/操作系统实验报告-最终版.pdf", name: "操作系统实验报告-最终版.pdf", sizeBytes: 4_823_450 },
  { id: "f-02", relPath: "课程资料/编译原理-词法分析讲义.pdf", name: "编译原理-词法分析讲义.pdf", sizeBytes: 2_310_144 },
  { id: "f-03", relPath: "项目交付/架构拓扑图-v2.svg", name: "架构拓扑图-v2.svg", sizeBytes: 184_320 },
  { id: "f-04", relPath: "项目交付/实验数据汇总.csv", name: "实验数据汇总.csv", sizeBytes: 912_384 },
  { id: "f-05", relPath: "录制素材/校园实网摸底演示.mp4", name: "校园实网摸底演示.mp4", sizeBytes: 64_520_192 },
  { id: "f-06", relPath: "文档快照/设计Token基线.json", name: "设计Token基线.json", sizeBytes: 48_128 },
  { id: "f-07", relPath: "项目交付/压力测试日志-nodeA.log", name: "压力测试日志-nodeA.log", sizeBytes: 12_484_608 },
  { id: "f-08", relPath: "课程资料/数据库索引笔记.md", name: "数据库索引笔记.md", sizeBytes: 62_464 },
  { id: "f-09", relPath: "录制素材/界面动效参考.mov", name: "界面动效参考.mov", sizeBytes: 38_912_000 },
  { id: "f-10", relPath: "文档快照/协议状态机草案.md", name: "协议状态机草案.md", sizeBytes: 34_816 },
  { id: "f-11", relPath: "归档/历史基准对照表.csv", name: "历史基准对照表.csv", sizeBytes: 724_992 },
  { id: "f-12", relPath: "归档/校内网关路由快照.txt", name: "校内网关路由快照.txt", sizeBytes: 16_384 },
];

const FILE_META_MAP: ReadonlyMap<string, BatchFileMeta> = new Map(BATCH_FILES_12.map((f) => [f.id, f]));

const PRIMARY_TRUST_STATES: readonly TrustBackendState[] = [
  "Untrusted",
  "Pending",
  "Trusted",
  "MismatchLocked",
  "Revoked",
  "StoreCorruptOrUnreadable",
];

const TIER_LIST: readonly ConnTier[] = [0, 1, 2, 3, 4];

const MATERIAL_OPTIONS: readonly { readonly id: MaterialMode; readonly label: string; readonly hint: string }[] = [
  { id: "glass", label: "毛玻璃", hint: "macOS 高斯模糊" },
  { id: "balanced", label: "平衡", hint: "GPU 轻量模糊" },
  { id: "solid", label: "实底", hint: "无模糊 · 模拟 Linux 禁用 DMABUF" },
];

const RECEIVE_DIRS: readonly { readonly token: string; readonly label: string; readonly unsupported: boolean }[] = [
  { token: "dir_local_ext4", label: "~/Downloads/GridYard (ext4 / APFS)", unsupported: false },
  { token: "dir_usb_exfat", label: "/mnt/exfat-usb (模拟不支持原子无覆盖)", unsupported: true },
];

function tierToName(tier: ConnTier): ConnTierName {
  switch (tier) {
    case 0:
      return "Tier0Direct";
    case 1:
      return "Tier1HolePunch";
    case 2:
      return "Tier2PeerRelay";
    case 3:
      return "Tier3ServerRelay";
    case 4:
      return "Tier4Unreachable";
  }
}

function sessionStatusToIpc(status: TransferSessionState["status"]): TransferSessionStatus {
  switch (status) {
    case "idle":
      return "Idle";
    case "active":
      return "Receiving";
    case "completed":
      return "PeerSaved";
    case "cancelled":
      return "Cancelled";
    case "partial_failed":
    case "blocked_unsupported_fs":
    case "failed":
      return "Failed";
  }
}

function formatBytesParts(bytes: number): { readonly num: string; readonly unit: string } {
  if (bytes < 1024) {
    return { num: String(bytes), unit: "B" };
  }
  if (bytes < 1024 * 1024) {
    return { num: (bytes / 1024).toFixed(1), unit: "KiB" };
  }
  if (bytes < 1024 * 1024 * 1024) {
    return { num: (bytes / (1024 * 1024)).toFixed(1), unit: "MiB" };
  }
  return { num: (bytes / (1024 * 1024 * 1024)).toFixed(2), unit: "GiB" };
}

function makeByteSpan(bytes: number, className = "byte-value"): HTMLElement {
  const parts = formatBytesParts(bytes);
  const wrap = document.createElement("span");
  wrap.className = className;
  const numEl = document.createElement("span");
  numEl.textContent = `${parts.num} `;
  const unitEl = document.createElement("span");
  unitEl.className = "byte-unit";
  unitEl.textContent = parts.unit;
  wrap.append(numEl, unitEl);
  return wrap;
}

function makeEl<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== undefined && className.length > 0) {
    el.className = className;
  }
  if (text !== undefined) {
    el.textContent = text;
  }
  return el;
}

function generateRandomPin(): string {
  const bytes = new Uint32Array(PIN_LENGTH);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < PIN_LENGTH; i += 1) {
      bytes[i] = Math.floor(Math.random() * 10);
    }
  }
  let out = "";
  for (let i = 0; i < PIN_LENGTH; i += 1) {
    out += String((bytes[i] ?? 0) % 10);
  }
  return out;
}

class DesktopPreviewApp {
  private readonly rootEl: HTMLElement;
  private readonly modalRootEl: HTMLElement;
  private readonly toastRegionEl: HTMLElement;
  private readonly bridge = new DesktopMockBridge(0);

  private activeView: ViewId = "peers";
  private hasSwitchedView = false;
  private theme: ThemeMode = "light";
  private material: MaterialMode = "glass";
  private reducedMotion = false;
  private tier: ConnTier = 0;
  private eventGen = 1;

  private readonly peers: PeerRecord[] = [
    {
      id: "peer-mac-01",
      name: "林溪的 MacBook Pro",
      osLabel: "macOS 15 · LAN",
      address: "192.168.18.42",
      fingerprintHex: SAMPLE_FP_MAC,
      trustState: "Pending",
      lastSeenMs: Date.now() - 4_000,
    },
    {
      id: "peer-linux-02",
      name: "实验室 Linux 工作站",
      osLabel: "Ubuntu 24.04 · Lab",
      address: "10.20.4.18",
      fingerprintHex: SAMPLE_FP_LINUX,
      trustState: "Trusted",
      lastSeenMs: Date.now() - 12_000,
    },
  ];
  private activePeerId = "peer-mac-01";
  private showMismatchCompare = false;
  private oobConfirmed = false;
  private probeSummary = "尚未发起主动探测；有界包速率 <=32 pps，单次超时 <=3000 ms。";
  private probeFacts: readonly string[] = [
    "本地回环与局域网模拟网卡在线",
    "未调用任何公网 STUN / 中继 / DNS 服务",
  ];
  private probeUnknowns: readonly string[] = [
    "对端校园 AP 是否开启客户端隔离（需实网探测确认）",
  ];

  private transferState: TransferSessionState = createInitialTransferState();
  private transferExpanded = false;
  private transferCounter = 1;

  private chatMessages: ChatEntry[] = [
    {
      id: "msg-seed-1",
      sender: "peer",
      text: "实验报告和路由快照都整理好了，走局域网直连发你。",
      tier: 0,
      timeLabel: "14:02",
    },
    {
      id: "msg-seed-2",
      sender: "self",
      text: "收到，我这边已完成指纹核对。",
      tier: 0,
      timeLabel: "14:03",
    },
  ];
  private chatDraft = "";
  private imeState: ImeGuardState = createImeGuardState();
  private imeBlockedCount = 0;
  private imeLastReason: ImeBlockReason | null = null;
  private readonly imeReasonCounts: Record<"composing" | "isComposing" | "keyCode229" | "graceWindow", number> = {
    composing: 0,
    isComposing: 0,
    keyCode229: 0,
    graceWindow: 0,
  };
  private chatSeq = 2;

  private portalEnabled = true;
  private httpCompatEnabled = false;
  private httpCompatCheckbox = false;
  private activePortalPin = "482913";
  private pinState: PinState = createPinState(null, Date.now());
  private pinFeedback = "本地自签 HTTPS 默认开启，PIN 连续错 5 次锁定 60s（返回 HTTP 423）。";

  private backupSummaryText = "尚未导出备份。导出天然排除私钥、身份密钥与 trust_pins.json。";
  private backupStatusTone: "neutral" | "success" | "danger" = "neutral";
  private backupJsonPreview = "";

  private receiveDirToken = "dir_local_ext4";

  private modalState: ModalState = createModalState();
  private modalTrapListenerCount = 0;
  private modalKeydownHandler: ((ev: KeyboardEvent) => void) | null = null;

  private toastQueue: ToastQueueState = createToastQueue("peers");
  private toastTimerId: number | null = null;
  private lockTimerId: number | null = null;

  public constructor(rootEl: HTMLElement, modalRootEl: HTMLElement, toastRegionEl: HTMLElement) {
    this.rootEl = rootEl;
    this.modalRootEl = modalRootEl;
    this.toastRegionEl = toastRegionEl;
    document.documentElement.dataset.modalTrapCount = "0";
    this.syncDocumentThemeAttrs();
    this.seedInitialState();
    this.startLockTicker();
    this.render();
  }

  private getCurrentPeer(): PeerRecord {
    const found = this.peers.find((p) => p.id === this.activePeerId);
    if (found) {
      return found;
    }
    const fallback = this.peers[0];
    if (!fallback) {
      throw new Error("Expected at least one simulated peer.");
    }
    return fallback;
  }

  private getCurrentReceiveDir(): { readonly token: string; readonly label: string; readonly unsupported: boolean } {
    return (
      RECEIVE_DIRS.find((d) => d.token === this.receiveDirToken) ??
      RECEIVE_DIRS[0] ?? { token: "dir_local_ext4", label: "~/Downloads/GridYard", unsupported: false }
    );
  }

  private syncDocumentThemeAttrs(): void {
    const html = document.documentElement;
    html.setAttribute("data-theme", this.theme);
    html.setAttribute("data-material", this.material);
    html.setAttribute("data-reduced-motion", this.reducedMotion ? "true" : "false");
  }

  private seedInitialState(): void {
    this.eventGen = 2;
    let st = reduceTransfer(createInitialTransferState(), {
      type: "START_SESSION",
      generation: this.eventGen,
      items: BATCH_FILES_12.map((f) => ({ id: f.id, name: f.name })),
    });
    for (const doneId of ["f-01", "f-02", "f-03", "f-04"]) {
      st = reduceTransfer(st, { type: "ITEM_COMPLETE", generation: this.eventGen, itemId: doneId });
    }
    st = reduceTransfer(st, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-05", ratio: 0.78 });
    st = reduceTransfer(st, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-06", ratio: 0.46 });
    st = reduceTransfer(st, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-07", ratio: 0.22 });
    this.transferState = st;

    const peer = this.getCurrentPeer();
    this.emitPeerUpdated(peer);
    this.emitTransferSnapshot();
    this.emitPortalState();
  }

  private emitPeerUpdated(peer: PeerRecord): void {
    const chatAllowed = this.tier < 2 && peer.trustState === "Trusted";
    const ev: IpcEvent = {
      event: "peer_updated",
      peerId: peer.id,
      displayName: peer.name,
      generation: this.eventGen,
      tier: this.tier,
      trustState: peer.trustState,
      chatAllowed,
      lastSeenMs: peer.lastSeenMs,
    };
    this.bridge.emit(ev);
  }

  private emitTransferSnapshot(): void {
    const ev: IpcEvent = {
      event: "transfer_snapshot",
      sessionId: `sess-desktop-${this.transferCounter}`,
      generation: this.transferState.generation,
      state: sessionStatusToIpc(this.transferState.status),
      tier: this.tier,
      items: this.transferState.items.map((item) => {
        const meta = FILE_META_MAP.get(item.id);
        return {
          id: item.id,
          relPath: meta ? meta.relPath : item.name,
          progressRatio: item.progressRatio,
          status: item.status,
          errorCode: item.errorCode,
          forceOverwriteAllowed: false,
        };
      }),
      savedCount: this.transferState.savedCount,
      failedCount: this.transferState.failedCount,
      incompleteCount: this.transferState.incompleteCount,
      rollbackPerformed: false,
      allowForceOverwrite: false,
      lastError: this.transferState.lastError,
    };
    this.bridge.emit(ev);
  }

  private emitPortalState(): void {
    const locked = isPinLocked(this.pinState, Date.now());
    const ev: IpcEvent = {
      event: "portal_state",
      generation: this.eventGen,
      enabled: this.portalEnabled,
      protocol: this.httpCompatEnabled ? "http_compat" : "https",
      httpCompatEnabled: this.httpCompatEnabled,
      tlsCertSha256: SAMPLE_TLS_CERT_SHA,
      activePinExpiresAtMs: this.portalEnabled ? Date.now() + 300_000 : null,
      lockedUntilMs: locked ? this.pinState.lockedUntilMs : null,
      failedPinAttempts: this.pinState.failedAttempts,
      activeSessions: this.portalEnabled && this.pinState.verified ? 1 : 0,
    };
    this.bridge.emit(ev);
  }

  private notify(id: string, message: string, tone: ToastItem["tone"] = "info"): void {
    if (this.modalState.open) {
      return;
    }
    this.toastQueue = pushToast(this.toastQueue, { id, message, tone }, Date.now(), {
      maxVisible: 2,
      ttlMs: 2600,
    });
    this.renderToasts();
    if (this.toastTimerId !== null) {
      window.clearTimeout(this.toastTimerId);
    }
    this.toastTimerId = window.setTimeout(() => {
      this.toastQueue = pruneExpiredToasts(this.toastQueue, Date.now());
      this.renderToasts();
    }, 2650);
  }

  private clearToastsForModal(modalKey: string): void {
    this.toastQueue = switchToastView(this.toastQueue, `__modal_${modalKey}`);
    this.renderToasts();
  }

  private renderToasts(): void {
    this.toastRegionEl.replaceChildren();
    for (const item of this.toastQueue.items) {
      const box = makeEl("div", `toast-item tone-${item.tone}`);
      box.setAttribute("role", item.tone === "danger" ? "alert" : "status");
      const msg = makeEl("span", "toast-msg", item.message);
      const btn = makeEl("button", "toast-close", "×");
      btn.type = "button";
      btn.setAttribute("aria-label", "关闭提示");
      btn.addEventListener("click", () => {
        this.toastQueue = dismissToast(this.toastQueue, item.id);
        this.renderToasts();
      });
      box.append(msg, btn);
      this.toastRegionEl.appendChild(box);
    }
  }

  private startLockTicker(): void {
    if (this.lockTimerId !== null) {
      return;
    }
    this.lockTimerId = window.setInterval(() => {
      if (!this.modalState.open && isPinLocked(this.pinState, Date.now())) {
        if (this.activeView === "portal") {
          this.updatePortalCountdownOnly();
        }
      } else if (this.pinState.lockedUntilMs !== null && !isPinLocked(this.pinState, Date.now())) {
        this.pinState = createPinState(null, Date.now());
        this.pinFeedback = "60s 锁定期已结束，可重新输入 6 位 PIN。";
        if (this.activeView === "portal") {
          this.render();
        }
      }
    }, 250);
  }

  private updatePortalCountdownOnly(): void {
    const ringEl = document.getElementById("portal-lock-ring");
    const labelEl = document.getElementById("portal-lock-seconds");
    const arcEl = document.getElementById("portal-lock-arc");
    const remain = getPinRemainingSeconds(this.pinState, Date.now());
    if (ringEl) {
      ringEl.setAttribute("aria-label", `剩余锁定 ${remain} 秒`);
    }
    if (labelEl) {
      labelEl.textContent = `${remain}s`;
    }
    if (arcEl) {
      const ratio = Math.max(0, Math.min(1, remain / 60));
      arcEl.setAttribute("stroke-dashoffset", String((COUNTDOWN_CIRCUMFERENCE * (1 - ratio)).toFixed(2)));
    }
  }

  private switchView(nextView: ViewId): void {
    if (this.activeView === nextView) {
      return;
    }
    this.activeView = nextView;
    this.hasSwitchedView = true;
    this.toastQueue = switchToastView(this.toastQueue, nextView);
    this.renderToasts();
    this.render();
  }

  private setTier(nextTier: ConnTier): void {
    this.tier = nextTier;
    const peer = this.getCurrentPeer();
    this.bridge.invoke({
      cmd: "set_connection_tier",
      peerId: peer.id,
      tier: nextTier,
      generation: this.eventGen,
    });
    this.emitPeerUpdated(peer);
    const meta = getConnTierMeta(nextTier);
    this.notify("tier-change", `连接层级已切至 ${meta.shortCode} · ${meta.label}`, meta.chatAllowed ? "info" : "warning");
    this.render();
  }

  private setMaterial(mode: MaterialMode): void {
    this.material = mode;
    this.syncDocumentThemeAttrs();
    this.bridge.invoke({ cmd: "set_material_mode", mode });
    this.notify("mat-change", `材质已切至 ${mode}`, "info");
    this.render();
  }

  private toggleTheme(): void {
    this.theme = this.theme === "light" ? "dark" : "light";
    this.syncDocumentThemeAttrs();
    this.render();
  }

  private toggleReducedMotion(): void {
    this.reducedMotion = !this.reducedMotion;
    this.syncDocumentThemeAttrs();
    this.notify("motion-change", this.reducedMotion ? "已开启减弱动态效果" : "已恢复标准动效", "info");
    this.render();
  }

  // -------------------------------------------------------------------------
  // Modal Management (`modal_sheet.ts` + document-level focus trap 0->1->0)
  // -------------------------------------------------------------------------

  private attachDocTrap(): void {
    if (this.modalKeydownHandler !== null) {
      return;
    }
    const handler = (ev: KeyboardEvent): void => {
      if (!this.modalState.open || this.modalState.config === null) {
        return;
      }
      if (ev.key === "Escape") {
        ev.preventDefault();
        this.dismissActiveModal("esc");
        return;
      }
      if (ev.key === "Tab") {
        ev.preventDefault();
        const maxSteps = Math.max(1, this.modalState.config.focusableIds.length);
        for (let step = 0; step < maxSteps; step += 1) {
          this.modalState = trapModalTab(this.modalState, ev.shiftKey);
          const targetId = this.modalState.activeFocusId;
          if (targetId === null) {
            break;
          }
          const el = document.getElementById(targetId);
          if (
            el instanceof HTMLElement &&
            !(el instanceof HTMLButtonElement && el.disabled) &&
            !(el instanceof HTMLInputElement && el.disabled) &&
            !(el instanceof HTMLSelectElement && el.disabled) &&
            !(el instanceof HTMLTextAreaElement && el.disabled)
          ) {
            el.focus();
            break;
          }
        }
      }
    };
    this.modalKeydownHandler = handler;
    document.addEventListener("keydown", handler);
    this.modalTrapListenerCount += 1;
    document.documentElement.dataset.modalTrapCount = String(this.modalTrapListenerCount);
  }

  private detachDocTrap(): void {
    if (this.modalKeydownHandler === null) {
      return;
    }
    document.removeEventListener("keydown", this.modalKeydownHandler);
    this.modalKeydownHandler = null;
    this.modalTrapListenerCount = Math.max(0, this.modalTrapListenerCount - 1);
    document.documentElement.dataset.modalTrapCount = String(this.modalTrapListenerCount);
  }

  private openFsBlockedModal(returnFocusId: string): void {
    const dir = this.getCurrentReceiveDir();
    this.eventGen += 1;
    this.bridge.emit(
      {
        event: "fs_publish_blocked",
        sessionId: `sess-desktop-${this.transferCounter}`,
        generation: this.eventGen,
        errorCode: "DiskPublishUnsupportedFs",
        allowForceOverwrite: false,
        partCleaned: true,
        remainingPartFiles: 0,
        dirLabel: dir.label,
      },
      { strictGeneration: true },
    );

    if (this.transferState.status === "active") {
      this.transferState = reduceTransfer(this.transferState, {
        type: "ITEM_FAIL",
        generation: this.transferState.generation,
        itemId: "f-05",
        errorCode: "DiskPublishUnsupportedFs",
      });
      // Attempt force overwrite must remain denied (allowForceOverwrite === false).
      this.transferState = reduceTransfer(this.transferState, {
        type: "ATTEMPT_FORCE_OVERWRITE",
        generation: this.transferState.generation,
      });
    }

    this.clearToastsForModal("fs-blocked");
    this.modalState = openModal(
      this.modalState,
      {
        modalId: "modal-fs-blocked",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ["btn-fs-change-dir", "btn-fs-cancel"],
        safeButtonId: "btn-fs-change-dir",
      },
      returnFocusId,
    );
    this.attachDocTrap();
    this.renderModal();
    this.render();
    const firstBtn = document.getElementById("btn-fs-change-dir");
    if (firstBtn instanceof HTMLElement) {
      firstBtn.focus();
    }
  }

  private openHttpCompatModal(returnFocusId: string): void {
    this.httpCompatCheckbox = false;
    this.clearToastsForModal("http-compat");
    this.modalState = openModal(
      this.modalState,
      {
        modalId: "modal-http-compat",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ["chk-http-risk", "btn-http-cancel", "btn-http-confirm"],
        safeButtonId: "btn-http-cancel",
        destructiveButtonId: "btn-http-confirm",
      },
      returnFocusId,
    );
    this.attachDocTrap();
    this.renderModal();
    const safeBtn = document.getElementById("btn-http-cancel");
    if (safeBtn instanceof HTMLElement) {
      safeBtn.focus();
    }
  }

  private dismissActiveModal(reason: "esc" | "backdrop" | "safe_action" | "destructive_action"): void {
    const res = closeModal(this.modalState, reason);
    this.modalState = res.state;
    if (!res.closed) {
      return;
    }
    this.detachDocTrap();
    this.toastQueue = switchToastView(this.toastQueue, this.activeView);
    this.renderModal();
    const appShell = document.getElementById("app-shell");
    if (appShell) {
      appShell.removeAttribute("aria-hidden");
    }
    if (res.restoreFocusId !== null) {
      const target = document.getElementById(res.restoreFocusId);
      if (target instanceof HTMLElement) {
        target.focus();
      }
    }
  }

  private renderModal(): void {
    this.modalRootEl.replaceChildren();
    const appShell = document.getElementById("app-shell");
    if (!this.modalState.open || this.modalState.config === null) {
      if (appShell) {
        appShell.removeAttribute("aria-hidden");
      }
      return;
    }
    if (appShell) {
      appShell.setAttribute("aria-hidden", "true");
    }

    const cfg = this.modalState.config;
    const backdrop = makeEl("div", "modal-backdrop");
    backdrop.addEventListener("click", (ev) => {
      if (ev.target === backdrop) {
        this.dismissActiveModal("backdrop");
      }
    });

    const sheet = makeEl("div", "modal-sheet modal-solid-high-contrast");
    sheet.id = cfg.modalId;
    sheet.setAttribute("role", cfg.role);
    sheet.setAttribute("aria-modal", "true");

    if (cfg.modalId === "modal-fs-blocked") {
      sheet.setAttribute("aria-labelledby", "fs-modal-title");
      sheet.setAttribute("aria-describedby", "fs-modal-desc");

      const head = makeEl("div", "modal-head");
      const iconWrap = makeEl("span", "modal-icon tone-danger");
      iconWrap.appendChild(createIcon("alert", 20));
      const titleBox = makeEl("div", "modal-title-box");
      const badge = makeEl("span", "badge badge-danger mono-text", "DiskPublishUnsupportedFs");
      const title = makeEl("h2", "modal-title", "目标文件系统不支持原子无覆盖发布");
      title.id = "fs-modal-title";
      titleBox.append(badge, title);
      head.append(iconWrap, titleBox);

      const desc = makeEl(
        "p",
        "modal-desc",
        "当前目标目录既不支持原生无覆盖原子改名（RENAME_NOREPLACE / RENAME_EXCL / MoveFileExW），也不支持硬链回退。已安全清理未完成临时文件（剩余 .part: 0），未覆盖任何现有文件，也未回滚此前已保存的文件。",
      );
      desc.id = "fs-modal-desc";

      const detail = makeEl("div", "modal-callout");
      detail.textContent = "Fail-Closed 安全策略：本应用绝不降级使用覆写型 rename，请更换本地 ext4 / APFS / NTFS 目录后重试。";

      const actions = makeEl("div", "modal-actions");
      const changeBtn = makeEl("button", "btn btn-primary", "更换本地目录");
      changeBtn.id = "btn-fs-change-dir";
      changeBtn.type = "button";
      changeBtn.addEventListener("click", () => {
        this.receiveDirToken = "dir_local_ext4";
        this.bridge.invoke({ cmd: "select_receive_dir", dirToken: this.receiveDirToken });
        this.dismissActiveModal("safe_action");
        this.notify("dir-changed", "已切换至本地 ext4 / APFS 目录", "success");
        this.render();
      });

      const cancelBtn = makeEl("button", "btn btn-secondary", "取消");
      cancelBtn.id = "btn-fs-cancel";
      cancelBtn.type = "button";
      cancelBtn.addEventListener("click", () => {
        this.dismissActiveModal("safe_action");
      });

      actions.append(cancelBtn, changeBtn);
      sheet.append(head, desc, detail, actions);
    } else if (cfg.modalId === "modal-http-compat") {
      sheet.setAttribute("aria-labelledby", "http-modal-title");
      sheet.setAttribute("aria-describedby", "http-modal-desc");

      const head = makeEl("div", "modal-head");
      const iconWrap = makeEl("span", "modal-icon tone-danger");
      iconWrap.appendChild(createIcon("alert", 20));
      const titleBox = makeEl("div", "modal-title-box");
      const badge = makeEl("span", "badge badge-danger", "高危明文模式");
      const title = makeEl("h2", "modal-title", "确认开启 HTTP 兼容模式？");
      title.id = "http-modal-title";
      titleBox.append(badge, title);
      head.append(iconWrap, titleBox);

      const desc = makeEl(
        "p",
        "modal-desc",
        "明文 HTTP 无 TLS 加密且不具备浏览器 Secure Context，局域网内流量与 PIN 存在被窃听或篡改风险。仅建议在无法信任自签证书且隔离的临时测试网段短期开启。",
      );
      desc.id = "http-modal-desc";

      const riskLabel = makeEl("label", "checkbox-row risk-check-row");
      const chk = makeEl("input");
      chk.type = "checkbox";
      chk.id = "chk-http-risk";
      chk.checked = this.httpCompatCheckbox;
      const span = makeEl("span", "", "我已知晓明文 HTTP 无加密且无 Secure Context 风险");
      riskLabel.append(chk, span);

      const actions = makeEl("div", "modal-actions");
      const cancelBtn = makeEl("button", "btn btn-secondary", "保持 HTTPS 默认");
      cancelBtn.id = "btn-http-cancel";
      cancelBtn.type = "button";
      cancelBtn.addEventListener("click", () => {
        this.dismissActiveModal("safe_action");
      });

      const confirmBtn = makeEl("button", "btn btn-danger", "确认开启 HTTP 兼容");
      confirmBtn.id = "btn-http-confirm";
      confirmBtn.type = "button";
      confirmBtn.disabled = !this.httpCompatCheckbox;
      confirmBtn.addEventListener("click", () => {
        const res = this.bridge.invoke({
          cmd: "set_http_compat_mode",
          enabled: true,
          riskAccepted: true,
          confirmPhrase: HTTP_COMPAT_CONFIRM_PHRASE,
        });
        if (res.ok) {
          this.httpCompatEnabled = true;
          this.emitPortalState();
          this.dismissActiveModal("destructive_action");
          this.notify("http-enabled", "已模拟开启 HTTP 兼容模式（可随时切回 HTTPS）", "warning");
          this.render();
        }
      });

      chk.addEventListener("change", () => {
        this.httpCompatCheckbox = chk.checked;
        confirmBtn.disabled = !chk.checked;
      });

      actions.append(cancelBtn, confirmBtn);
      sheet.append(head, desc, riskLabel, actions);
    }

    backdrop.appendChild(sheet);
    this.modalRootEl.appendChild(backdrop);
  }

  // -------------------------------------------------------------------------
  // Shell Chrome (Sidebar + Topbar)
  // -------------------------------------------------------------------------

  private buildTierBadge(tier: ConnTier, compact = false): HTMLElement {
    const meta = getConnTierMeta(tier);
    const toneClass =
      tier === 0
        ? "tier-direct"
        : tier === 1
          ? "tier-holepunch"
          : tier === 2
            ? "tier-relay"
            : tier === 3
              ? "tier-server-relay"
              : "tier-unreachable";
    const badge = makeEl("span", `tier-badge ${toneClass}${compact ? " is-compact" : ""}`);
    badge.dataset.connTier = String(tier);
    const dot = makeEl("span", "tier-dot");
    dot.setAttribute("aria-hidden", "true");
    const text = makeEl("span", "tier-label", compact ? meta.shortCode : `${meta.shortCode} · ${meta.label}`);
    badge.append(dot, text);
    return badge;
  }

  private renderSidebar(): HTMLElement {
    const aside = makeEl("aside", "desktop-sidebar");
    aside.setAttribute("aria-label", "主导航");

    const brand = makeEl("div", "sidebar-brand");
    const mark = makeEl("span", "brand-mark");
    mark.appendChild(createIcon("brand", 18));
    const brandText = makeEl("div", "brand-copy");
    const brandTitle = makeEl("div", "brand-title", "GridYard");
    const brandSub = makeEl("div", "brand-sub", "桌面壳预览 · 内存模拟");
    brandText.append(brandTitle, brandSub);
    brand.append(mark, brandText);

    const nav = makeEl("nav", "sidebar-nav");
    for (const def of NAV_ITEMS) {
      const btn = makeEl("button", `nav-item${this.activeView === def.id ? " is-active" : ""}`);
      btn.type = "button";
      btn.id = `nav-${def.id}`;
      btn.dataset.viewNav = def.id;
      if (this.activeView === def.id) {
        btn.setAttribute("aria-current", "page");
      }
      const icon = createIcon(def.icon, 16, "nav-icon");
      const label = makeEl("span", "nav-label", def.label);
      btn.append(icon, label);

      if (def.id === "transfers") {
        const count = makeEl("span", "nav-count mono-text", String(this.transferState.items.length));
        btn.appendChild(count);
      } else if (def.id === "chat" && !isChatAllowedForTier(this.tier)) {
        const lockSpan = makeEl("span", "nav-indicator tone-warning");
        lockSpan.setAttribute("aria-label", "当前层级已禁聊");
        lockSpan.appendChild(createIcon("lock", 13));
        btn.appendChild(lockSpan);
      }

      btn.addEventListener("click", () => this.switchView(def.id));
      nav.appendChild(btn);
    }

    const footer = makeEl("div", "sidebar-footer");
    const statusRow = makeEl("div", "sidebar-status-row");
    statusRow.append(
      this.buildTierBadge(this.tier, true),
      makeEl("span", "sidebar-gen mono-text", `gen#${this.bridge.getStats().currentGeneration}`),
    );
    const offlinePill = makeEl("div", "offline-pill", "Phase 0 · 零联网纯内网模拟");
    footer.append(statusRow, offlinePill);

    aside.append(brand, nav, footer);
    return aside;
  }

  private renderTopbar(activeDef: NavItemDef): HTMLElement {
    const header = makeEl("header", "desktop-topbar");

    const heading = makeEl("div", "topbar-heading");
    const h1 = makeEl("h1", "topbar-title", activeDef.title);
    const sub = makeEl("p", "topbar-subtitle", activeDef.subtitle);
    heading.append(h1, sub);

    const controls = makeEl("div", "topbar-controls");

    const tierLabel = makeEl("label", "topbar-select-wrap");
    const sr = makeEl("span", "sr-only", "当前连接层级");
    const tierSelect = makeEl("select", "compact-select");
    tierSelect.id = "topbar-tier-select";
    tierSelect.setAttribute("aria-label", "当前连接层级");
    for (const t of TIER_LIST) {
      const m = getConnTierMeta(t);
      const opt = makeEl("option", "", `${m.shortCode} ${m.isDirect ? "直连" : m.tier === 4 ? "不可达" : "中继"}`);
      opt.value = String(t);
      opt.selected = t === this.tier;
      tierSelect.appendChild(opt);
    }
    tierSelect.addEventListener("change", () => {
      const num = Number(tierSelect.value);
      if (num === 0 || num === 1 || num === 2 || num === 3 || num === 4) {
        this.setTier(num);
      }
    });
    tierLabel.append(sr, tierSelect);

    const matSeg = makeEl("div", "segmented-ctrl");
    matSeg.setAttribute("role", "group");
    matSeg.setAttribute("aria-label", "材质模式");
    for (const opt of MATERIAL_OPTIONS) {
      const btn = makeEl("button", `seg-btn${this.material === opt.id ? " is-active" : ""}`, opt.label);
      btn.type = "button";
      btn.dataset.materialBtn = opt.id;
      btn.setAttribute("aria-pressed", this.material === opt.id ? "true" : "false");
      btn.addEventListener("click", () => this.setMaterial(opt.id));
      matSeg.appendChild(btn);
    }

    const themeBtn = makeEl("button", "ctrl-btn");
    themeBtn.id = "btn-theme-toggle";
    themeBtn.type = "button";
    themeBtn.setAttribute("aria-label", this.theme === "light" ? "切换到深色主题" : "切换到浅色主题");
    themeBtn.append(
      createIcon(this.theme === "light" ? "moon" : "sun", 15),
      makeEl("span", "", this.theme === "light" ? "深色" : "浅色"),
    );
    themeBtn.addEventListener("click", () => this.toggleTheme());

    controls.append(tierLabel, matSeg, themeBtn);
    header.append(heading, controls);
    return header;
  }

  // -------------------------------------------------------------------------
  // View 1: Peers & Trust
  // -------------------------------------------------------------------------

  private renderPeersView(): HTMLElement {
    const page = makeEl("div", "view-stack");
    const peer = this.getCurrentPeer();
    const trust = getTrustStatePresentation(peer.trustState);

    // Peer header strip
    const peerCard = makeEl("section", "card");
    const peerHead = makeEl("div", "card-head");
    const peerMeta = makeEl("div", "peer-meta");
    const nameRow = makeEl("div", "inline-row");
    nameRow.append(
      makeEl("h2", "card-title", peer.name),
      this.buildTierBadge(this.tier, false),
    );
    const addrRow = makeEl("p", "card-desc mono-text", `${peer.id} · ${peer.osLabel} · ${peer.address}`);
    peerMeta.append(nameRow, addrRow);

    const peerActions = makeEl("div", "inline-row");
    const switchGroup = makeEl("div", "segmented-ctrl");
    switchGroup.setAttribute("role", "group");
    switchGroup.setAttribute("aria-label", "切换模拟设备");
    for (const item of this.peers) {
      const btn = makeEl(
        "button",
        `seg-btn${item.id === peer.id ? " is-active" : ""}`,
        item.id === "peer-mac-01" ? "MacBook" : "Linux 站",
      );
      btn.type = "button";
      btn.setAttribute("aria-pressed", item.id === peer.id ? "true" : "false");
      btn.addEventListener("click", () => {
        this.activePeerId = item.id;
        this.oobConfirmed = false;
        this.emitPeerUpdated(this.getCurrentPeer());
        this.render();
      });
      switchGroup.appendChild(btn);
    }

    const probeBtn = makeEl("button", "btn btn-secondary");
    probeBtn.id = "btn-peer-probe";
    probeBtn.type = "button";
    probeBtn.append(createIcon("refresh", 14), makeEl("span", "", "探测路径"));
    probeBtn.addEventListener("click", () => {
      const res = this.bridge.invoke({
        cmd: "trigger_peer_probe",
        peerId: peer.id,
        maxPktPerSec: 32,
        timeoutMs: 2500,
      });
      if (res.ok) {
        const meta = getConnTierMeta(this.tier);
        this.probeSummary = `已完成有界模拟探测（<=32 pps / 2500 ms）：当前路径 ${meta.shortCode} (${meta.label})。`;
        this.probeFacts = [
          `目标 ${peer.id} · 模拟 RTT ${this.tier <= 1 ? "1.8 ms" : "18.4 ms"}`,
          "限速契约：maxPktPerSec=32，timeoutMs=2500",
          "未向任何公网地址发包",
        ];
        this.probeUnknowns = this.tier >= 2
          ? ["对端防火墙是否放行直连 UDP（需实网抓包确认）", "中继节点带宽余量未知"]
          : ["跨 VLAN AP 隔离策略在实网前未知"];
        this.notify("probe-done", `路径探测完成：${meta.shortCode}`, "success");
        this.render();
      }
    });

    peerActions.append(switchGroup, probeBtn);
    peerHead.append(peerMeta, peerActions);
    peerCard.appendChild(peerHead);

    // Trust state selector + summary
    const trustCard = makeEl("section", "card");
    const trustHead = makeEl("div", "card-head");
    const trustLeft = makeEl("div", "inline-row");
    trustLeft.append(
      createIcon("shield", 18),
      makeEl("h2", "card-title", "信任状态与 64-hex 指纹核验"),
      makeEl("span", `badge badge-${trust.tone}`, trust.badgeLabel),
    );

    const compareBtn = makeEl(
      "button",
      `btn btn-secondary${this.showMismatchCompare ? " is-toggled" : ""}`,
      this.showMismatchCompare ? "隐藏错配对比" : "对比错配样本",
    );
    compareBtn.id = "btn-toggle-fp-diff";
    compareBtn.type = "button";
    compareBtn.setAttribute("aria-pressed", this.showMismatchCompare ? "true" : "false");
    compareBtn.addEventListener("click", () => {
      this.showMismatchCompare = !this.showMismatchCompare;
      this.render();
    });
    trustHead.append(trustLeft, compareBtn);

    const stateBar = makeEl("div", "pill-row");
    stateBar.setAttribute("role", "group");
    stateBar.setAttribute("aria-label", "切换信任状态");
    for (const s of PRIMARY_TRUST_STATES) {
      const p = getTrustStatePresentation(s);
      const pill = makeEl("button", `pill-btn${peer.trustState === s ? " is-active" : ""}`, s);
      pill.type = "button";
      pill.dataset.trustState = s;
      pill.setAttribute("aria-pressed", peer.trustState === s ? "true" : "false");
      pill.addEventListener("click", () => {
        peer.trustState = s;
        this.oobConfirmed = false;
        this.eventGen += 1;
        this.bridge.emit(
          {
            event: "trust_changed",
            peerId: peer.id,
            generation: this.eventGen,
            state: s,
            fingerprintSha256: s === "StoreCorruptOrUnreadable" ? null : peer.fingerprintHex,
            ...(s === "MismatchLocked" ? { errorCode: "TrustMismatch" } : {}),
            ...(s === "StoreCorruptOrUnreadable" ? { errorCode: "TrustPinsCorrupted" } : {}),
            requiresOutOfBandConfirm: p.requiresOutOfBandConfirm,
          },
          { strictGeneration: true },
        );
        this.render();
      });
      stateBar.appendChild(pill);
    }

    // Fingerprint 8x4 (8 groups x 4 hex chars per row x 2 rows = 64 hex)
    const fpWrap = makeEl("div", "fp-container");
    const fpValid = isValidFingerprintHex(peer.fingerprintHex);
    const compareHex = this.showMismatchCompare ? SAMPLE_MISMATCH_FP : null;
    const diff = diffFingerprints(peer.fingerprintHex, compareHex);
    const rawGroups = splitFingerprintGroups(peer.fingerprintHex);

    const fpMeta = makeEl("div", "fp-meta-row");
    const fpCaption = makeEl(
      "span",
      "fp-caption",
      fpValid ? `DER SHA-256（${rawGroups.length} 组 × 4 hex，共 64 位）` : "指纹格式异常",
    );
    const fpDiffStatus = makeEl(
      "span",
      diff.diffCount > 0 ? "badge badge-danger" : "badge badge-neutral",
      diff.diffCount > 0 ? `错配 ${diff.diffCount} 组 [≠]` : this.showMismatchCompare ? "完全一致" : "未启用对比",
    );
    fpMeta.append(fpCaption, fpDiffStatus);

    const fpGrid = makeEl("div", "fp-grid-8x4");
    fpGrid.setAttribute("role", "grid");
    fpGrid.setAttribute("aria-label", "64 位 SHA-256 设备指纹网格");
    let fpRow: HTMLElement | null = null;
    for (const cell of diff.cells) {
      // Every 8 groups are wrapped in one role="row" (grid > row > gridcell).
      if (fpRow === null || cell.index % FP_GRID_COLUMNS === 0) {
        fpRow = makeEl("div", "fp-row");
        fpRow.setAttribute("role", "row");
        fpRow.setAttribute("aria-rowindex", String(Math.floor(cell.index / FP_GRID_COLUMNS) + 1));
        fpGrid.appendChild(fpRow);
      }
      const cellEl = makeEl("div", `fp-cell mono-text${cell.isDiff ? " is-diff" : ""}`);
      cellEl.setAttribute("role", "gridcell");
      cellEl.setAttribute("aria-colindex", String((cell.index % FP_GRID_COLUMNS) + 1));
      cellEl.setAttribute(
        "aria-label",
        cell.isDiff
          ? `第 ${cell.index + 1} 组 ${cell.value} 与对端 ${cell.comparedValue ?? ""} 不一致`
          : `第 ${cell.index + 1} 组 ${cell.value}`,
      );
      const idxSpan = makeEl("span", "fp-idx", String(cell.index + 1).padStart(2, "0"));
      const valSpan = makeEl("span", "fp-val", cell.value);
      cellEl.append(idxSpan, valSpan);
      if (cell.isDiff) {
        const marker = makeEl("span", "fp-diff-mark", "[≠]");
        cellEl.appendChild(marker);
      }
      fpRow.appendChild(cellEl);
    }
    fpWrap.append(fpMeta, fpGrid);

    const capRow = makeEl("div", "chip-row");
    capRow.append(
      makeEl("span", `badge ${trust.canSendFiles ? "badge-success" : "badge-neutral"}`, trust.canSendFiles ? "可发文件" : "禁发文件"),
      makeEl("span", `badge ${trust.canUseChatIfDirect ? "badge-success" : "badge-neutral"}`, trust.canUseChatIfDirect ? "直连可聊" : "禁聊（未信任）"),
      makeEl("span", "badge badge-neutral", "免确认自动接收: 禁止"),
      makeEl("span", `badge ${trust.isFailClosed ? "badge-warning" : "badge-success"}`, trust.isFailClosed ? "Fail-Closed 门控" : "已通过校验"),
    );

    const transition = canTransitionToTrusted(peer.trustState, this.oobConfirmed);
    const verifyRow = makeEl("div", "verify-bar");
    const chkLabel = makeEl("label", "checkbox-row");
    const chk = makeEl("input");
    chk.type = "checkbox";
    chk.id = "chk-oob-confirm";
    chk.checked = this.oobConfirmed;
    chk.addEventListener("change", () => {
      this.oobConfirmed = chk.checked;
      this.render();
    });
    chkLabel.append(chk, makeEl("span", "", "我已通过带外渠道逐组核对完整 64 位指纹"));

    const verifyBtns = makeEl("div", "inline-row");
    const revokeBtn = makeEl("button", "btn btn-secondary", "吊销信任");
    revokeBtn.id = "btn-revoke-trust";
    revokeBtn.type = "button";
    revokeBtn.addEventListener("click", () => {
      const cmdRes = this.bridge.invoke({
        cmd: "verify_trust_pin",
        peerId: peer.id,
        fingerprintSha256: peer.fingerprintHex,
        outOfBandConfirmed: true,
        action: "revoke",
      });
      if (cmdRes.ok) {
        peer.trustState = "Revoked";
        this.oobConfirmed = false;
        this.notify("trust-revoked", `已吊销 ${peer.name} 的信任记录`, "warning");
        this.render();
      }
    });

    const trustBtn = makeEl("button", "btn btn-primary", "确认信任");
    trustBtn.id = "btn-confirm-trust";
    trustBtn.type = "button";
    trustBtn.disabled = !transition.allowed || peer.trustState === "Trusted";
    trustBtn.addEventListener("click", () => {
      const check = canTransitionToTrusted(peer.trustState, this.oobConfirmed);
      if (!check.allowed) {
        this.notify("trust-deny", check.reason, "danger");
        return;
      }
      const cmdRes = this.bridge.invoke({
        cmd: "verify_trust_pin",
        peerId: peer.id,
        fingerprintSha256: peer.fingerprintHex,
        outOfBandConfirmed: true,
        action: "trust",
      });
      if (cmdRes.ok) {
        peer.trustState = "Trusted";
        this.eventGen += 1;
        this.bridge.emit(
          {
            event: "trust_changed",
            peerId: peer.id,
            generation: this.eventGen,
            state: "Trusted",
            previousState: "Pending",
            fingerprintSha256: peer.fingerprintHex,
            requiresOutOfBandConfirm: false,
          },
          { strictGeneration: true },
        );
        this.notify("trust-ok", `已确认信任 ${peer.name}`, "success");
        this.render();
      }
    });

    verifyBtns.append(revokeBtn, trustBtn);
    verifyRow.append(chkLabel, verifyBtns);

    const reasonText = makeEl("p", "helper-note", transition.reason);
    trustCard.append(trustHead, stateBar, fpWrap, capRow, verifyRow, reasonText);

    // R3 facts vs unknowns panel
    const r3 = buildR3Diagnostic(this.probeFacts, this.probeUnknowns);
    const diagCard = makeEl("section", "card");
    const diagHead = makeEl("div", "card-head");
    diagHead.append(
      makeEl("h2", "card-title", "R3 诊断摘要（facts vs unknowns）"),
      makeEl("span", "badge badge-neutral", "guessesAllowed: false"),
    );
    const diagNote = makeEl("p", "helper-note", this.probeSummary);
    const diagCols = makeEl("div", "two-col-grid");

    const factsBox = makeEl("div", "diag-col");
    factsBox.appendChild(makeEl("div", "diag-col-title", "已观测事实"));
    const factsList = makeEl("ul", "clean-list");
    for (const f of r3.observedFacts) {
      factsList.appendChild(makeEl("li", "", f));
    }
    factsBox.appendChild(factsList);

    const unkBox = makeEl("div", "diag-col");
    unkBox.appendChild(makeEl("div", "diag-col-title", "未知项（不猜填根因）"));
    const unkList = makeEl("ul", "clean-list");
    for (const u of r3.unknownItems) {
      unkList.appendChild(makeEl("li", "", u));
    }
    unkBox.appendChild(unkList);

    diagCols.append(factsBox, unkBox);
    diagCard.append(diagHead, diagNote, diagCols);

    page.append(peerCard, trustCard, diagCard);
    return page;
  }

  // -------------------------------------------------------------------------
  // View 2: Transfers (`12-choose-10` folding + `transfer_reducer`)
  // -------------------------------------------------------------------------

  private renderTransfersView(): HTMLElement {
    const page = makeEl("div", "view-stack");
    const st = this.transferState;

    const summaryCard = makeEl("section", "card");
    const head = makeEl("div", "card-head");
    const titleWrap = makeEl("div", "inline-row");
    const sessionGenBadge = makeEl("span", "badge badge-info mono-text", `会话 gen#${st.generation}`);
    sessionGenBadge.title = "当前批量传输会话代次（侧栏为全局 IPC 桥接代次）";
    titleWrap.append(
      makeEl("h2", "card-title", "批量传输会话"),
      sessionGenBadge,
      makeEl(
        "span",
        `badge ${st.status === "completed" ? "badge-success" : st.status === "active" ? "badge-info" : st.status === "cancelled" ? "badge-warning" : "badge-danger"}`,
        sessionStatusToIpc(st.status),
      ),
    );

    const btns = makeEl("div", "inline-row");
    const acceptBtn = makeEl("button", "btn btn-primary", "接受传输");
    acceptBtn.id = "btn-transfer-accept";
    acceptBtn.type = "button";
    acceptBtn.addEventListener("click", () => {
      const dir = this.getCurrentReceiveDir();
      this.bridge.invoke({
        cmd: "accept_transfer",
        sessionId: `sess-desktop-${this.transferCounter}`,
        generation: st.generation,
        receiveDirLabel: dir.label,
      });
      this.notify("tx-accept", "已提交 accept_transfer 命令", "success");
      this.render();
    });

    const stepBtn = makeEl("button", "btn btn-secondary", "推进进度");
    stepBtn.id = "btn-transfer-step";
    stepBtn.type = "button";
    stepBtn.disabled = st.status !== "active";
    stepBtn.addEventListener("click", () => {
      let next = st;
      for (const item of st.items) {
        if (item.status === "transferring") {
          const bumped = Math.min(1, item.progressRatio + 0.28);
          next = reduceTransfer(
            next,
            bumped >= 1
              ? { type: "ITEM_COMPLETE", generation: st.generation, itemId: item.id }
              : { type: "ITEM_PROGRESS", generation: st.generation, itemId: item.id, ratio: bumped },
          );
        } else if (item.status === "queued" && next.items.filter((x) => x.status === "transferring").length < 3) {
          next = reduceTransfer(next, { type: "ITEM_PROGRESS", generation: st.generation, itemId: item.id, ratio: 0.16 });
        }
      }
      if (next.items.every((i) => i.status === "saved")) {
        next = reduceTransfer(next, { type: "SESSION_PARTIAL_SUMMARY", generation: st.generation });
      }
      this.transferState = next;
      this.emitTransferSnapshot();
      this.render();
    });

    const cancelBtn = makeEl("button", "btn btn-secondary", "取消会话");
    cancelBtn.id = "btn-transfer-cancel";
    cancelBtn.type = "button";
    cancelBtn.disabled = st.status !== "active";
    cancelBtn.addEventListener("click", () => {
      this.bridge.invoke({
        cmd: "cancel_transfer",
        sessionId: `sess-desktop-${this.transferCounter}`,
        generation: st.generation,
      });
      this.transferState = reduceTransfer(this.transferState, {
        type: "CANCEL_SESSION",
        generation: this.transferState.generation,
      });
      this.emitTransferSnapshot();
      this.notify("tx-cancel", "会话已取消（已保存文件不回滚）", "warning");
      this.render();
    });

    const restartBtn = makeEl("button", "btn btn-secondary", "重开 12 项示例");
    restartBtn.id = "btn-transfer-restart";
    restartBtn.type = "button";
    restartBtn.addEventListener("click", () => {
      this.transferCounter += 1;
      this.eventGen = Math.max(this.eventGen, st.generation) + 1;
      this.bridge.invoke({
        cmd: "send_transfer",
        peerId: this.getCurrentPeer().id,
        generation: this.eventGen,
        items: BATCH_FILES_12.map((f) => ({ relPath: f.relPath, sizeBytes: f.sizeBytes })),
      });
      let fresh = reduceTransfer(this.transferState, {
        type: "START_SESSION",
        generation: this.eventGen,
        items: BATCH_FILES_12.map((f) => ({ id: f.id, name: f.name })),
      });
      for (const doneId of ["f-01", "f-02", "f-03", "f-04"]) {
        fresh = reduceTransfer(fresh, { type: "ITEM_COMPLETE", generation: this.eventGen, itemId: doneId });
      }
      fresh = reduceTransfer(fresh, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-05", ratio: 0.78 });
      fresh = reduceTransfer(fresh, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-06", ratio: 0.46 });
      fresh = reduceTransfer(fresh, { type: "ITEM_PROGRESS", generation: this.eventGen, itemId: "f-07", ratio: 0.22 });
      this.transferState = fresh;
      this.transferExpanded = false;
      this.emitTransferSnapshot();
      this.render();
    });

    btns.append(acceptBtn, stepBtn, cancelBtn, restartBtn);
    head.append(titleWrap, btns);

    const kpiRow = makeEl("div", "kpi-strip");
    const transferringCount = st.items.filter((i) => i.status === "transferring").length;
    const queuedCount = st.items.filter((i) => i.status === "queued").length;
    const cancelledCount = st.items.filter((i) => i.status === "cancelled").length;
    const kpis: readonly { readonly label: string; readonly value: string }[] = [
      { label: "已保存 PeerSaved", value: String(st.savedCount) },
      { label: "传输中", value: String(transferringCount) },
      { label: "排队 / 已取消", value: `${queuedCount} / ${cancelledCount}` },
      { label: "失败 / 丢弃迟到", value: `${st.failedCount} / ${st.droppedStaleEvents}` },
    ];
    for (const k of kpis) {
      const cell = makeEl("div", "kpi-cell");
      cell.append(
        makeEl("div", "kpi-label", k.label),
        makeEl("div", "kpi-value mono-text", k.value),
      );
      kpiRow.appendChild(cell);
    }

    const guardNote = makeEl(
      "p",
      "helper-note",
      `安全契约：rollbackPerformed=${String(st.rollbackPerformed)} · allowForceOverwrite=${String(st.allowForceOverwrite)} · 总计 ${st.items.length} 项（默认折叠仅展示前 ${FOLD_THRESHOLD} 项）`,
    );

    summaryCard.append(head, kpiRow, guardNote);

    // 12-choose-10 list card
    const listCard = makeEl("section", "card");
    const listHead = makeEl("div", "card-head");
    listHead.append(
      makeEl("h2", "card-title", `文件清单（${st.items.length} 项批次）`),
      makeEl("span", "badge badge-neutral mono-text", this.transferExpanded ? `已显示 ${st.items.length}/${st.items.length}` : `已显示 ${Math.min(FOLD_THRESHOLD, st.items.length)}/${st.items.length}`),
    );

    const listEl = makeEl("div", "transfer-list");
    listEl.id = "transfer-items-list";
    const visibleItems = this.transferExpanded ? st.items : st.items.slice(0, FOLD_THRESHOLD);
    const hiddenCount = Math.max(0, st.items.length - FOLD_THRESHOLD);

    for (const item of visibleItems) {
      const meta = FILE_META_MAP.get(item.id);
      const q = quantizeProgress(item.progressRatio);
      const row = makeEl("div", "transfer-row");
      row.dataset.transferItem = item.id;
      row.dataset.itemStatus = item.status;

      const info = makeEl("div", "transfer-info");
      const iconWrap = makeEl("span", "file-icon-box");
      iconWrap.appendChild(createIcon("file", 15));
      const textWrap = makeEl("div", "transfer-text");
      textWrap.append(
        makeEl("div", "transfer-name", item.name),
        makeEl("div", "transfer-sub mono-text", meta ? meta.relPath : item.id),
      );
      info.append(iconWrap, textWrap);

      const barWrap = makeEl("div", "transfer-progress-wrap");
      const track = makeEl("div", "progress-track");
      track.setAttribute("role", "progressbar");
      track.setAttribute("aria-valuemin", "0");
      track.setAttribute("aria-valuemax", "100");
      track.setAttribute("aria-valuenow", String(q.ariaValueNow));
      track.setAttribute("aria-label", `${item.name} 传输进度`);
      const fill = makeEl(
        "div",
        `progress-fill${item.status === "saved" ? " is-saved" : item.status === "failed" ? " is-failed" : item.status === "cancelled" ? " is-cancelled" : ""}`,
      );
      fill.style.transform = q.cssTransform;
      track.appendChild(fill);
      barWrap.appendChild(track);

      const right = makeEl("div", "transfer-right");
      if (meta) {
        right.appendChild(makeByteSpan(meta.sizeBytes, "transfer-size mono-text"));
      }
      const statusLabel =
        item.status === "saved"
          ? "PeerSaved"
          : item.status === "transferring"
            ? `${Math.round(q.ariaValueNow)}%`
            : item.status === "queued"
              ? "排队中"
              : item.status === "cancelled"
                ? "Cancelled"
                : item.status === "failed"
                  ? "Failed"
                  : "未完成";
      const badgeTone =
        item.status === "saved"
          ? "success"
          : item.status === "transferring"
            ? "info"
            : item.status === "failed"
              ? "danger"
              : item.status === "cancelled"
                ? "warning"
                : "neutral";
      right.appendChild(makeEl("span", `badge badge-${badgeTone} mono-text`, statusLabel));

      row.append(info, barWrap, right);
      listEl.appendChild(row);
    }

    listCard.append(listHead, listEl);

    if (hiddenCount > 0) {
      const foldBar = makeEl(
        "button",
        "fold-summary-bar",
        this.transferExpanded ? `收起至前 ${FOLD_THRESHOLD} 项` : `展开其余 ${hiddenCount} 项`,
      );
      foldBar.id = "btn-toggle-fold";
      foldBar.type = "button";
      foldBar.setAttribute("aria-expanded", this.transferExpanded ? "true" : "false");
      foldBar.setAttribute("aria-controls", "transfer-items-list");
      foldBar.addEventListener("click", () => {
        this.transferExpanded = !this.transferExpanded;
        this.render();
      });
      listCard.appendChild(foldBar);
    }

    page.append(summaryCard, listCard);
    return page;
  }

  // -------------------------------------------------------------------------
  // View 3: Direct Chat (`DEC-016` + 4-layer IME guard)
  // -------------------------------------------------------------------------

  private updateImeMetricsDom(): void {
    const totalEl = document.getElementById("ime-blocked-count");
    const lastEl = document.getElementById("ime-last-reason");
    const breakdownEl = document.getElementById("ime-reason-breakdown");
    if (totalEl) {
      totalEl.textContent = String(this.imeBlockedCount);
    }
    if (lastEl) {
      lastEl.textContent = this.imeLastReason ?? "无";
    }
    if (breakdownEl) {
      breakdownEl.textContent =
        `composing=${this.imeReasonCounts.composing} · isComposing=${this.imeReasonCounts.isComposing} · keyCode229=${this.imeReasonCounts.keyCode229} · graceWindow=${this.imeReasonCounts.graceWindow}`;
    }
  }

  private recordImeBlock(reason: ImeBlockReason): void {
    if (reason === "composing" || reason === "isComposing" || reason === "keyCode229" || reason === "graceWindow") {
      this.imeBlockedCount += 1;
      this.imeLastReason = reason;
      this.imeReasonCounts[reason] += 1;
      this.updateImeMetricsDom();
    }
  }

  private submitChatDraft(): void {
    const trimmed = this.chatDraft.trim();
    if (!trimmed) {
      return;
    }
    const peer = this.getCurrentPeer();
    this.chatSeq += 1;
    const msgId = `msg-chat-${this.chatSeq}`;

    if (!isChatAllowedForTier(this.tier)) {
      const reason = this.tier === 4 ? "NoReachablePath" : "ChatRelayForbidden";
      this.bridge.emit({
        event: "chat_status",
        msgId,
        peerId: peer.id,
        generation: this.eventGen,
        tier: this.tier,
        status: "blocked",
        blockedReason: reason,
        note: "DEC-016: draft preserved locally",
      });
      this.notify("chat-blocked", `DEC-016 已拦截发送（${reason}），草稿已保留`, "warning");
      return;
    }

    const cmdRes = this.bridge.invoke({
      cmd: "send_chat",
      peerId: peer.id,
      generation: this.eventGen,
      text: trimmed,
    });
    if (!cmdRes.ok) {
      return;
    }
    const now = new Date();
    const hh = String(now.getHours()).padStart(2, "0");
    const mm = String(now.getMinutes()).padStart(2, "0");
    this.chatMessages = [
      ...this.chatMessages,
      { id: msgId, sender: "self", text: trimmed, tier: this.tier, timeLabel: `${hh}:${mm}` },
    ];
    this.chatDraft = "";
    this.bridge.emit({
      event: "chat_status",
      msgId,
      peerId: peer.id,
      generation: this.eventGen,
      tier: this.tier,
      status: "sent",
    });
    this.render();
    const box = document.getElementById("chat-draft");
    if (box instanceof HTMLTextAreaElement) {
      box.focus();
    }
  }

  private runImeDrillOnTextarea(): void {
    const box = document.getElementById("chat-draft");
    if (!(box instanceof HTMLTextAreaElement)) {
      return;
    }
    // 1) compositionstart -> Enter while composing
    box.dispatchEvent(new Event("compositionstart", { bubbles: true }));
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    // 2) compositionend clears composing; test isComposing: true
    box.dispatchEvent(new Event("compositionend", { bubbles: true }));
    const ev2 = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    Object.defineProperty(ev2, "isComposing", { value: true });
    box.dispatchEvent(ev2);
    // 3) keyCode === 229
    const ev3 = new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true });
    Object.defineProperty(ev3, "keyCode", { value: 229 });
    box.dispatchEvent(ev3);
    // 4) graceWindow (immediately after compositionend)
    box.dispatchEvent(new Event("compositionend", { bubbles: true }));
    box.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    this.notify("ime-drill", "已演练 4 重 IME 组合态 Enter 拦截，消息未误发", "info");
  }

  private renderChatView(): HTMLElement {
    const page = makeEl("div", "view-stack");
    const tierMeta = getConnTierMeta(this.tier);
    const allowed = isChatAllowedForTier(this.tier);

    // Persistent Tier 0-4 bar
    const tierCard = makeEl("section", "card chat-tier-bar");
    const tierRow = makeEl("div", "card-head");
    const left = makeEl("div", "inline-row");
    left.append(makeEl("span", "field-label", "连接路径层级"), this.buildTierBadge(this.tier, false));
    const seg = makeEl("div", "segmented-ctrl");
    seg.setAttribute("role", "group");
    seg.setAttribute("aria-label", "聊天视图切换连接层级");
    for (const t of TIER_LIST) {
      const m = getConnTierMeta(t);
      const btn = makeEl("button", `seg-btn${this.tier === t ? " is-active" : ""}`, m.shortCode);
      btn.type = "button";
      btn.dataset.chatTierBtn = String(t);
      btn.setAttribute("aria-pressed", this.tier === t ? "true" : "false");
      btn.addEventListener("click", () => this.setTier(t));
      seg.appendChild(btn);
    }
    tierRow.append(left, seg);
    tierCard.appendChild(tierRow);

    // Chat workspace card
    const chatCard = makeEl("section", "card chat-card");

    if (!allowed) {
      const banner = makeEl("div", "dec016-banner");
      banner.dataset.dec016Banner = "true";
      banner.setAttribute("role", "status");
      const iconWrap = makeEl("span", "banner-icon");
      iconWrap.appendChild(createIcon("lock", 16));
      const copy = makeEl("div", "banner-copy");
      const code = this.tier === 4 ? "NoReachablePath" : "ChatRelayForbidden";
      copy.append(
        makeEl("strong", "", `DEC-016 · ${code}`),
        makeEl("span", "", `${tierMeta.disabledReason ?? "当前路径不支持聊天"}（草稿已本地保留，切回 T0/T1 即可发送）`),
      );
      banner.append(iconWrap, copy);
      chatCard.appendChild(banner);
    }

    const msgList = makeEl("div", "chat-messages");
    msgList.id = "chat-messages";
    msgList.setAttribute("aria-label", "聊天消息列表");
    for (const msg of this.chatMessages) {
      const bubble = makeEl("div", `chat-bubble ${msg.sender === "self" ? "is-self" : "is-peer"}`);
      bubble.dataset.chatMsgId = msg.id;
      const body = makeEl("div", "chat-bubble-text", msg.text);
      const meta = makeEl("div", "chat-bubble-meta mono-text", `${getConnTierMeta(msg.tier).shortCode} 直连 · ${msg.timeLabel}`);
      bubble.append(body, meta);
      msgList.appendChild(bubble);
    }

    const composer = makeEl("div", "chat-composer");
    const textarea = makeEl("textarea", "chat-textarea");
    textarea.id = "chat-draft";
    textarea.rows = 3;
    textarea.placeholder = "输入消息（Enter 发送，Shift+Enter 换行；已启用 4 重 IME 组合态守卫）";
    textarea.value = this.chatDraft;
    textarea.addEventListener("input", () => {
      this.chatDraft = textarea.value;
    });
    textarea.addEventListener("compositionstart", () => {
      this.imeState = handleCompositionStart(this.imeState);
    });
    textarea.addEventListener("compositionend", () => {
      this.imeState = handleCompositionEnd(this.imeState, performance.now());
    });
    textarea.addEventListener("keydown", (ev) => {
      const keyLike = {
        key: ev.key,
        isComposing: ev.isComposing,
        keyCode: ev.keyCode,
        shiftKey: ev.shiftKey,
        metaKey: ev.metaKey,
        ctrlKey: ev.ctrlKey,
        altKey: ev.altKey,
      };
      const now = performance.now();
      const decision = shouldBlockSubmit(this.imeState, keyLike, now);
      if (decision.blocked) {
        if (decision.reason !== null && decision.reason !== "notEnter" && decision.reason !== "multiline") {
          ev.preventDefault();
          this.recordImeBlock(decision.reason);
        }
        return;
      }
      if (shouldSubmitOnKeydown(this.imeState, keyLike, now)) {
        ev.preventDefault();
        this.submitChatDraft();
      }
    });

    const composerFooter = makeEl("div", "composer-footer");
    const imeStats = makeEl("div", "ime-stats");
    const badge = makeEl("span", "badge badge-neutral mono-text");
    badge.append("IME 拦截 ");
    const cnt = makeEl("strong", "", String(this.imeBlockedCount));
    cnt.id = "ime-blocked-count";
    badge.append(cnt, " 次");
    const lastSpan = makeEl("span", "helper-note mono-text");
    lastSpan.append("最近原因: ");
    const reasonStrong = makeEl("span", "", this.imeLastReason ?? "无");
    reasonStrong.id = "ime-last-reason";
    lastSpan.appendChild(reasonStrong);
    imeStats.append(badge, lastSpan);

    const actions = makeEl("div", "inline-row");
    const drillBtn = makeEl("button", "btn btn-secondary", "演练 4 重 IME 拦截");
    drillBtn.id = "btn-ime-drill";
    drillBtn.type = "button";
    drillBtn.addEventListener("click", () => this.runImeDrillOnTextarea());

    const sendBtn = makeEl("button", "btn btn-primary", allowed ? "发送消息" : "直连可用（已禁用）");
    sendBtn.id = "btn-chat-send";
    sendBtn.type = "button";
    sendBtn.disabled = !allowed;
    sendBtn.addEventListener("click", () => this.submitChatDraft());

    actions.append(drillBtn, sendBtn);
    composerFooter.append(imeStats, actions);

    const breakdown = makeEl(
      "div",
      "helper-note mono-text",
      `composing=${this.imeReasonCounts.composing} · isComposing=${this.imeReasonCounts.isComposing} · keyCode229=${this.imeReasonCounts.keyCode229} · graceWindow=${this.imeReasonCounts.graceWindow}`,
    );
    breakdown.id = "ime-reason-breakdown";

    composer.append(textarea, composerFooter, breakdown);
    chatCard.append(msgList, composer);
    page.append(tierCard, chatCard);
    return page;
  }

  // -------------------------------------------------------------------------
  // View 4: Web Portal (HTTPS default + 6-digit PIN + 423 Locked + HTTP modal)
  // -------------------------------------------------------------------------

  private createCountdownRingSvg(remainingSeconds: number): SVGSVGElement {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("width", "56");
    svg.setAttribute("height", "56");
    svg.setAttribute("viewBox", "0 0 56 56");
    svg.setAttribute("class", "countdown-ring");
    svg.setAttribute("aria-hidden", "true");

    const bg = document.createElementNS(SVG_NS, "circle");
    bg.setAttribute("cx", "28");
    bg.setAttribute("cy", "28");
    bg.setAttribute("r", "22");
    bg.setAttribute("fill", "none");
    bg.setAttribute("stroke", "var(--gy-surface-muted)");
    bg.setAttribute("stroke-width", "4");

    const arc = document.createElementNS(SVG_NS, "circle");
    arc.id = "portal-lock-arc";
    arc.setAttribute("cx", "28");
    arc.setAttribute("cy", "28");
    arc.setAttribute("r", "22");
    arc.setAttribute("fill", "none");
    arc.setAttribute("stroke", "var(--gy-status-danger-solid)");
    arc.setAttribute("stroke-width", "4");
    arc.setAttribute("stroke-linecap", "round");
    arc.setAttribute("stroke-dasharray", COUNTDOWN_CIRCUMFERENCE.toFixed(2));
    const ratio = Math.max(0, Math.min(1, remainingSeconds / 60));
    arc.setAttribute("stroke-dashoffset", (COUNTDOWN_CIRCUMFERENCE * (1 - ratio)).toFixed(2));
    arc.setAttribute("transform", "rotate(-90 28 28)");

    svg.append(bg, arc);
    return svg;
  }

  private renderPortalView(): HTMLElement {
    const page = makeEl("div", "view-stack");
    const nowMs = Date.now();
    const locked = isPinLocked(this.pinState, nowMs);
    const remainSec = getPinRemainingSeconds(this.pinState, nowMs);

    // HTTPS Status Card
    const topCard = makeEl("section", "card");
    const topHead = makeEl("div", "card-head");
    const left = makeEl("div", "inline-row");
    left.append(
      createIcon("portal", 18),
      makeEl("h2", "card-title", "本地 Web 门户服务"),
      makeEl("span", `badge ${this.portalEnabled ? "badge-success" : "badge-neutral"}`, this.portalEnabled ? "HTTPS 默认开启" : "已停用"),
      makeEl("span", `badge ${this.httpCompatEnabled ? "badge-danger" : "badge-neutral"}`, this.httpCompatEnabled ? "HTTP 兼容已开启" : "HTTP 兼容关闭"),
    );

    const togglePortalBtn = makeEl("button", "btn btn-secondary", this.portalEnabled ? "停用门户" : "启用门户");
    togglePortalBtn.id = "btn-toggle-portal";
    togglePortalBtn.type = "button";
    togglePortalBtn.addEventListener("click", () => {
      const nextEnabled = !this.portalEnabled;
      const res = this.bridge.invoke({
        cmd: "set_portal_enabled",
        enabled: nextEnabled,
        revokeExistingSessions: !nextEnabled,
      });
      if (res.ok) {
        this.portalEnabled = nextEnabled;
        this.emitPortalState();
        this.render();
      }
    });
    topHead.append(left, togglePortalBtn);
    const certLine = makeEl("p", "helper-note mono-text", `自签证书 SHA-256: ${SAMPLE_TLS_CERT_SHA.slice(0, 32)}…（桌面端即互传终点）`);
    topCard.append(topHead, certLine);

    // PIN card
    const pinCard = makeEl("section", "card");
    const pinHead = makeEl("div", "card-head");
    pinHead.append(
      makeEl("h2", "card-title", "一次性 6 位 PIN 授权"),
      makeEl("span", `badge ${locked ? "badge-danger" : this.pinState.verified ? "badge-success" : "badge-info"} mono-text`, locked ? "423 Locked" : this.pinState.verified ? "200 已授权" : `剩余 ${PIN_MAX_ATTEMPTS - this.pinState.failedAttempts} 次`),
    );

    const activePinBar = makeEl("div", "pin-display-bar");
    const pinShow = makeEl("div", "pin-display-code mono-text", `${this.activePortalPin.slice(0, 3)} ${this.activePortalPin.slice(3)}`);
    const pinBtns = makeEl("div", "inline-row");
    const rotateBtn = makeEl("button", "btn btn-secondary", "轮换 PIN");
    rotateBtn.id = "btn-rotate-pin";
    rotateBtn.type = "button";
    rotateBtn.addEventListener("click", () => {
      const res = this.bridge.invoke({ cmd: "rotate_portal_pin", reason: "manual_rotate" });
      if (res.ok) {
        this.activePortalPin = generateRandomPin();
        this.pinState = createPinState(null, Date.now());
        this.pinFeedback = "已轮换新 6 位一次性 PIN，旧会话已撤销。";
        this.emitPortalState();
        this.render();
      }
    });
    const lockPreviewBtn = makeEl("button", "btn btn-secondary", "预览 423 锁定态");
    lockPreviewBtn.id = "btn-preview-423";
    lockPreviewBtn.type = "button";
    lockPreviewBtn.addEventListener("click", () => {
      const lockedUntil = Date.now() + 60_000;
      this.pinState = createPinState(lockedUntil, Date.now());
      this.bridge.validatePinResponse({
        status: 423,
        ok: false,
        code: "PinLocked60s",
        remainingAttempts: 0,
        lockedUntilMs: lockedUntil,
        retryAfterSeconds: 60,
        tokenRotated: true,
        message: "PIN attempts exceeded; locked for 60s.",
      });
      this.pinFeedback = "已进入 423 Locked（PIN 锁态专用 423，不与上传忙态混用），会话 Token 已轮换。";
      this.emitPortalState();
      this.render();
    });
    pinBtns.append(rotateBtn, lockPreviewBtn);
    activePinBar.append(pinShow, pinBtns);

    const pinInputRow = makeEl("div", "pin-input-row");
    const group = makeEl("div", "pin-cells");
    group.setAttribute("role", "group");
    group.setAttribute("aria-label", "输入 6 位 PIN");
    for (let i = 0; i < PIN_LENGTH; i += 1) {
      const inp = makeEl("input", "pin-cell mono-text");
      inp.type = "text";
      inp.inputMode = "numeric";
      inp.maxLength = 1;
      inp.disabled = locked;
      inp.value = this.pinState.digits[i] ?? "";
      inp.id = `portal-pin-${i}`;
      inp.setAttribute("aria-label", `PIN 第 ${i + 1} 位`);
      inp.addEventListener("input", () => {
        const res = applyPinDigit(this.pinState, i, inp.value, Date.now());
        this.pinState = res.state;
        this.render();
        const next = document.getElementById(`portal-pin-${res.focusIndex}`);
        if (next instanceof HTMLInputElement && !next.disabled) {
          next.focus();
        }
      });
      inp.addEventListener("keydown", (ev) => {
        if (ev.key === "Backspace") {
          ev.preventDefault();
          const res = applyPinBackspace(this.pinState, i, Date.now());
          this.pinState = res.state;
          this.render();
          const prev = document.getElementById(`portal-pin-${res.focusIndex}`);
          if (prev instanceof HTMLInputElement) {
            prev.focus();
          }
        }
      });
      inp.addEventListener("paste", (ev) => {
        ev.preventDefault();
        const text = ev.clipboardData?.getData("text") ?? "";
        const res = applyPinPaste(this.pinState, i, text, Date.now());
        this.pinState = res.state;
        this.render();
      });
      group.appendChild(inp);
    }

    const submitPinBtn = makeEl("button", "btn btn-primary", "验证 PIN");
    submitPinBtn.id = "btn-submit-pin";
    submitPinBtn.type = "button";
    submitPinBtn.disabled = locked;
    submitPinBtn.addEventListener("click", () => {
      const rawPin = this.pinState.digits.join("");
      const reqCheck = this.bridge.validatePinRequest({ pin: rawPin });
      if (!reqCheck.ok) {
        this.pinFeedback = "PIN 格式非法：须为完整 6 位数字。";
        this.render();
        return;
      }
      const attempt = submitPinAttempt(this.pinState, this.activePortalPin, Date.now());
      this.pinState = attempt.state;
      if (attempt.state.verified) {
        this.bridge.validatePinResponse({
          status: 200,
          ok: true,
          sessionActive: true,
          generation: this.eventGen,
          idleTimeoutSeconds: 900,
        });
        this.pinFeedback = "200 OK：PIN 校验通过，本地临时会话已建立。";
      } else if (isPinLocked(attempt.state, Date.now())) {
        const lockedUntil = attempt.state.lockedUntilMs ?? Date.now() + 60_000;
        this.bridge.validatePinResponse({
          status: 423,
          ok: false,
          code: "PinLocked60s",
          remainingAttempts: 0,
          lockedUntilMs: lockedUntil,
          retryAfterSeconds: 60,
          tokenRotated: true,
          message: "PIN locked for 60s.",
        });
        this.pinFeedback = "423 Locked：连续错误 5 次，锁定 60s。";
      } else {
        this.bridge.validatePinResponse({
          status: 401,
          ok: false,
          code: "PinInvalidOrWrong",
          remainingAttempts: Math.max(1, PIN_MAX_ATTEMPTS - attempt.state.failedAttempts),
          message: "Incorrect PIN.",
        });
        this.pinFeedback = `401 Unauthorized：PIN 不正确，剩余 ${PIN_MAX_ATTEMPTS - attempt.state.failedAttempts} 次。`;
      }
      this.emitPortalState();
      this.render();
    });
    pinInputRow.append(group, submitPinBtn);

    if (locked) {
      const lockPanel = makeEl("div", "lock-ring-panel");
      lockPanel.setAttribute("role", "status");
      const ringWrap = makeEl("div", "ring-wrap");
      ringWrap.id = "portal-lock-ring";
      ringWrap.setAttribute("role", "timer");
      ringWrap.setAttribute("aria-label", `剩余锁定 ${remainSec} 秒`);
      ringWrap.appendChild(this.createCountdownRingSvg(remainSec));
      const secText = makeEl("span", "ring-label mono-text", `${remainSec}s`);
      secText.id = "portal-lock-seconds";
      secText.setAttribute("aria-hidden", "true");
      ringWrap.appendChild(secText);
      const copy = makeEl("div", "lock-copy");
      copy.append(
        makeEl("strong", "", "HTTP 423 Locked · 已触发 60s 冷却锁"),
        makeEl("span", "", "连续输错 5 次，旧 Session Token 已轮换；与上传槽忙态语义严格分离。"),
      );
      lockPanel.append(ringWrap, copy);
      pinCard.append(pinHead, activePinBar, lockPanel, pinInputRow, makeEl("p", "helper-note", this.pinFeedback));
    } else {
      pinCard.append(pinHead, activePinBar, pinInputRow, makeEl("p", "helper-note", this.pinFeedback));
    }

    // HTTP Compat risk card
    const compatCard = makeEl("section", "card");
    const compatHead = makeEl("div", "card-head");
    const compatInfo = makeEl("div", "");
    compatInfo.append(
      makeEl("h2", "card-title", "可选 HTTP 兼容模式（默认关闭）"),
      makeEl("p", "card-desc", "仅在无法信任自签证书时经显式风险确认开启；会降级失去 TLS 与 Secure Context。"),
    );
    const compatBtn = makeEl(
      "button",
      this.httpCompatEnabled ? "btn btn-secondary" : "btn btn-danger",
      this.httpCompatEnabled ? "关闭并恢复 HTTPS" : "开启 HTTP 兼容模式…",
    );
    compatBtn.id = "btn-open-http-compat";
    compatBtn.type = "button";
    compatBtn.addEventListener("click", () => {
      if (this.httpCompatEnabled) {
        this.bridge.invoke({ cmd: "set_http_compat_mode", enabled: false, riskAccepted: false });
        this.httpCompatEnabled = false;
        this.emitPortalState();
        this.notify("http-off", "已恢复默认自签 HTTPS 模式", "success");
        this.render();
      } else {
        this.openHttpCompatModal("btn-open-http-compat");
      }
    });
    compatHead.append(compatInfo, compatBtn);
    compatCard.appendChild(compatHead);

    page.append(topCard, pinCard, compatCard);
    return page;
  }

  // -------------------------------------------------------------------------
  // View 5: History & Backup (SQLite WAL + zero secrets manifest)
  // -------------------------------------------------------------------------

  private buildValidSampleManifest(): BackupManifest {
    const now = Date.now();
    return {
      schemaVersion: 1,
      exportedAtMs: now,
      excludeSecrets: true,
      requiresRepairingOnImport: true,
      transferSessions: [
        {
          sessionId: "sess-wal-01",
          peerId: "peer-mac-01",
          direction: "recv",
          generation: 2,
          transportTier: "Tier0Direct",
          terminalState: "PeerSaved",
          totalFiles: 12,
          savedFiles: 12,
          failedFiles: 0,
          createdAtMs: now - 120_000,
          finishedAtMs: now - 60_000,
        },
      ],
      transferItems: [
        {
          sessionId: "sess-wal-01",
          fileIndex: 0,
          relPath: "课程资料/操作系统实验报告-最终版.pdf",
          finalName: "操作系统实验报告-最终版.pdf",
          sizeBytes: 4_823_450,
          sha256Hex: SAMPLE_FP_MAC,
          itemState: "saved",
          errorCode: null,
        },
      ],
      chatMessages: [
        {
          msgId: "msg-seed-2",
          peerId: "peer-mac-01",
          direction: "send",
          pathTier: "Tier0Direct",
          deliveryState: "sent",
          body: "收到，我这边已完成指纹核对。",
          utcMs: now - 90_000,
        },
      ],
      appPreferences: {
        theme: this.theme,
        materialMode: this.material,
        reducedMotion: this.reducedMotion,
        receiveDirLabel: this.getCurrentReceiveDir().label,
      },
      recordCount: 3,
    };
  }

  private renderBackupView(): HTMLElement {
    const page = makeEl("div", "view-stack");

    const walCard = makeEl("section", "card");
    const walHead = makeEl("div", "card-head");
    walHead.append(
      makeEl("h2", "card-title", "SQLite 历史库摘要（WAL 示意数据）"),
      makeEl("span", "badge badge-success", "FIFO 单写队列 · 物理隔离"),
    );
    const kpiRow = makeEl("div", "kpi-strip");
    for (const item of [
      { label: "历史会话", value: "12" },
      { label: "文件记录", value: "28" },
      { label: "日志模式", value: "WAL" },
      { label: "磁盘体积", value: "1.4 MiB" },
    ]) {
      const cell = makeEl("div", "kpi-cell");
      cell.append(
        makeEl("div", "kpi-label", item.label),
        makeEl("div", "kpi-value mono-text byte-unit", item.value),
      );
      kpiRow.appendChild(cell);
    }
    walCard.append(walHead, kpiRow);

    const isoCard = makeEl("section", "card isolation-card");
    const isoHead = makeEl("div", "inline-row");
    isoHead.append(createIcon("shield", 18), makeEl("h2", "card-title", "密钥与信任记录物理隔离说明"));
    const isoText = makeEl(
      "p",
      "isolation-desc",
      "本机私钥、身份密钥与 trust_pins.json 与 SQLite 业务历史库物理隔离，备份导出天然排除；在新设备导入历史记录后，所有对端必须重新完成带外指纹核验配对。",
    );
    const excludedChips = makeEl("div", "chip-row");
    excludedChips.append(
      makeEl("span", "badge badge-danger", "本机私钥：天然排除"),
      makeEl("span", "badge badge-danger", "身份密钥：天然排除"),
      makeEl("span", "badge badge-danger", "trust_pins.json：天然排除"),
      makeEl("span", "badge badge-info", "requiresRepairingOnImport: true"),
    );
    isoCard.append(isoHead, isoText, excludedChips);

    const expCard = makeEl("section", "card");
    const expHead = makeEl("div", "card-head");
    expHead.append(makeEl("h2", "card-title", "备份清单导出与敏感键 Fail-Closed 校验"));
    const expBtns = makeEl("div", "inline-row");

    const exportBtn = makeEl("button", "btn btn-primary", "导出安全备份");
    exportBtn.id = "btn-export-backup";
    exportBtn.type = "button";
    exportBtn.addEventListener("click", () => {
      const cmdRes = this.bridge.invoke({
        cmd: "export_backup",
        targetPath: "backups/gridyard-history.json",
        excludeSecrets: true,
        includeChat: true,
        includePreferences: true,
      });
      if (!cmdRes.ok) {
        return;
      }
      const manifest = this.buildValidSampleManifest();
      const valid = this.bridge.validateBackup(manifest);
      if (valid.ok) {
        this.backupStatusTone = "success";
        this.backupSummaryText = `校验通过：已排除所有密钥与 trust_pins.json（recordCount=${valid.data.recordCount}）。`;
        this.backupJsonPreview = JSON.stringify(valid.data, null, 2);
        this.notify("backup-ok", "安全备份清单通过 ipc_schemas 校验", "success");
      }
      this.render();
    });

    const badBackupBtn = makeEl("button", "btn btn-secondary", "模拟夹带敏感键校验");
    badBackupBtn.id = "btn-test-bad-backup";
    badBackupBtn.type = "button";
    badBackupBtn.addEventListener("click", () => {
      const tainted: Record<string, unknown> = {
        ...this.buildValidSampleManifest(),
        identityPrivateKey: "REDACTED_TEST_FIXTURE",
        trust_pins: { peers: [] },
      };
      const res = this.bridge.validateBackup(tainted);
      if (!res.ok) {
        this.backupStatusTone = "danger";
        const codes = res.issues.map((x) => `${x.path || "<root>"}:${x.code}`).join(" · ");
        this.backupSummaryText = `Fail-Closed 已拦截敏感键夹带：${codes}`;
        this.backupJsonPreview = JSON.stringify({ rejected: true, issues: res.issues }, null, 2);
        this.notify("backup-reject", "已拦截夹带敏感键的备份清单", "danger");
      }
      this.render();
    });

    expBtns.append(badBackupBtn, exportBtn);
    expHead.appendChild(expBtns);

    const statusLine = makeEl(
      "div",
      `status-callout tone-${this.backupStatusTone}`,
      this.backupSummaryText,
    );
    statusLine.id = "backup-status-text";

    expCard.append(expHead, statusLine);
    if (this.backupJsonPreview.length > 0) {
      const pre = makeEl("pre", "code-preview mono-text", this.backupJsonPreview);
      expCard.appendChild(pre);
    }

    page.append(walCard, isoCard, expCard);
    return page;
  }

  // -------------------------------------------------------------------------
  // View 6: Settings & Diagnostics (3-tier material + UnsupportedFS + Bridge)
  // -------------------------------------------------------------------------

  private renderSettingsView(): HTMLElement {
    const page = makeEl("div", "view-stack");

    // Material & Theme card
    const appCard = makeEl("section", "card");
    const appHead = makeEl("div", "card-head");
    appHead.append(
      makeEl("h2", "card-title", "外观、材质与减弱动态"),
      makeEl("span", "badge badge-neutral mono-text", `material=${this.material} · theme=${this.theme}`),
    );

    const matGrid = makeEl("div", "three-col-grid");
    for (const opt of MATERIAL_OPTIONS) {
      const cardBtn = makeEl("button", `choice-card${this.material === opt.id ? " is-active" : ""}`);
      cardBtn.type = "button";
      cardBtn.dataset.settingsMaterial = opt.id;
      cardBtn.setAttribute("aria-pressed", this.material === opt.id ? "true" : "false");
      cardBtn.append(
        makeEl("span", "choice-title", `${opt.label} (${opt.id})`),
        makeEl("span", "choice-hint", opt.hint),
      );
      cardBtn.addEventListener("click", () => this.setMaterial(opt.id));
      matGrid.appendChild(cardBtn);
    }

    const dmabufNote = makeEl(
      "p",
      "helper-note",
      "solid 模式模拟 Linux WEBKIT_DISABLE_DMABUF_RENDERER=1 实底无模糊回退，全部表面 backdrop-filter: none。",
    );

    const toggleRow = makeEl("div", "inline-row");
    const themeSwitch = makeEl("button", "btn btn-secondary", this.theme === "light" ? "切换至深色主题" : "切换至浅色主题");
    themeSwitch.id = "btn-settings-theme";
    themeSwitch.type = "button";
    themeSwitch.addEventListener("click", () => this.toggleTheme());

    const motionSwitch = makeEl(
      "button",
      "btn btn-secondary",
      this.reducedMotion ? "关闭减弱动态效果" : "模拟减弱动态效果",
    );
    motionSwitch.id = "btn-settings-motion";
    motionSwitch.type = "button";
    motionSwitch.addEventListener("click", () => this.toggleReducedMotion());
    toggleRow.append(themeSwitch, motionSwitch);

    appCard.append(appHead, matGrid, dmabufNote, toggleRow);

    // Receive Directory & DiskPublishUnsupportedFs trigger
    const fsCard = makeEl("section", "card");
    const fsHead = makeEl("div", "card-head");
    fsHead.append(
      makeEl("h2", "card-title", "本地接收目录与无覆盖原子发布守卫"),
      makeEl("span", "badge badge-warning mono-text", "无强制覆盖逃生口"),
    );

    const dirRow = makeEl("div", "dir-row");
    const dirSelectWrap = makeEl("div", "inline-row");
    dirSelectWrap.appendChild(createIcon("folder", 16));
    const dirSelect = makeEl("select", "compact-select dir-select");
    dirSelect.id = "select-receive-dir";
    dirSelect.setAttribute("aria-label", "选择本地接收目录");
    for (const d of RECEIVE_DIRS) {
      const opt = makeEl("option", "", d.label);
      opt.value = d.token;
      opt.selected = d.token === this.receiveDirToken;
      dirSelect.appendChild(opt);
    }
    dirSelect.addEventListener("change", () => {
      this.receiveDirToken = dirSelect.value;
      this.bridge.invoke({ cmd: "select_receive_dir", dirToken: this.receiveDirToken });
      this.notify("dir-select", "已更新模拟接收目录", "info");
      this.render();
    });
    dirSelectWrap.appendChild(dirSelect);

    const triggerFsBtn = makeEl("button", "btn btn-danger", "模拟 DiskPublishUnsupportedFs 阻断");
    triggerFsBtn.id = "btn-trigger-fs-block";
    triggerFsBtn.type = "button";
    triggerFsBtn.addEventListener("click", () => this.openFsBlockedModal("btn-trigger-fs-block"));

    dirRow.append(dirSelectWrap, triggerFsBtn);
    fsCard.append(
      fsHead,
      dirRow,
      makeEl("p", "helper-note", "触发后弹出 role=\"alertdialog\" 实底高对比弹窗，仅提供「更换本地目录 / 取消」，含 document 级焦点陷阱。"),
    );

    // IPC Bridge stats & drill card
    const stats = this.bridge.getStats();
    const bridgeCard = makeEl("section", "card");
    const bHead = makeEl("div", "card-head");
    bHead.append(
      makeEl("h2", "card-title", "IPC Schema 桥接统计与故障演练"),
      makeEl("span", "badge badge-info mono-text", `当前世代 #${stats.currentGeneration}`),
    );

    const metrics = makeEl("div", "kpi-strip kpi-strip-5");
    for (const item of [
      { id: "stat-cmd-ok", label: "Command 通过", value: stats.commandsAccepted },
      { id: "stat-cmd-rej", label: "Command 被拒", value: stats.commandsRejected },
      { id: "stat-evt-ok", label: "Event 通过", value: stats.eventsAccepted },
      { id: "stat-evt-rej", label: "Event 结构拒", value: stats.eventsRejected },
      { id: "stat-stale-drop", label: "旧代次丢弃", value: stats.staleGenerationDropped },
    ]) {
      const cell = makeEl("div", "kpi-cell");
      const val = makeEl("div", "kpi-value mono-text", String(item.value));
      val.id = item.id;
      cell.append(makeEl("div", "kpi-label", item.label), val);
      metrics.appendChild(cell);
    }

    const drillRow = makeEl("div", "inline-row");
    const badCmdBtn = makeEl("button", "btn btn-secondary", "测试非法 Command 被拒");
    badCmdBtn.id = "btn-test-bad-cmd";
    badCmdBtn.type = "button";
    badCmdBtn.addEventListener("click", () => {
      const res = this.bridge.invoke({
        cmd: "export_backup",
        targetPath: "../etc/shadow",
        excludeSecrets: false,
        injectedField: true,
      });
      if (!res.ok) {
        this.notify("cmd-bad", `非法 Command 已拦截（${res.issues.length} 项错误）`, "danger");
      }
      this.render();
    });

    const staleEvtBtn = makeEl("button", "btn btn-secondary", "测试迟到旧代次 Event 被丢弃");
    staleEvtBtn.id = "btn-test-stale-evt";
    staleEvtBtn.type = "button";
    staleEvtBtn.addEventListener("click", () => {
      const staleGen = Math.max(0, stats.currentGeneration - 1);
      const res = this.bridge.emit({
        event: "error",
        generation: staleGen,
        code: "StaleGeneration",
        category: "policy_blocked",
        message: "Simulated late event from superseded session.",
        retryable: false,
      });
      if (!res.ok) {
        this.notify("evt-stale", `迟到 Event (gen#${staleGen}) 已被世代门丢弃`, "warning");
      }
      this.render();
    });
    drillRow.append(badCmdBtn, staleEvtBtn);

    const logList = makeEl("div", "diag-log-list");
    for (const entry of stats.logs.slice(0, 10)) {
      const row = makeEl("div", `diag-log-row kind-${entry.kind}`);
      row.append(
        makeEl("span", "mono-text log-seq", `#${entry.seq}`),
        makeEl("strong", "log-label", entry.label),
        makeEl("span", "badge badge-neutral mono-text", entry.code),
        makeEl("span", "log-detail", entry.detail),
      );
      logList.appendChild(row);
    }

    bridgeCard.append(bHead, metrics, drillRow, logList);

    page.append(appCard, fsCard, bridgeCard);
    return page;
  }

  private render(): void {
    const activeDef = NAV_ITEMS.find((n) => n.id === this.activeView) ?? NAV_ITEMS[0];
    if (!activeDef) {
      return;
    }
    const shell = makeEl("div", "desktop-shell");
    shell.id = "app-shell";
    shell.dataset.activeView = this.activeView;
    const sidebar = this.renderSidebar();
    const contentCol = makeEl("div", "desktop-content");
    const topbar = this.renderTopbar(activeDef);
    const main = makeEl("main", "desktop-main");
    main.id = "desktop-main";
    main.tabIndex = -1;

    let viewEl: HTMLElement;
    switch (this.activeView) {
      case "peers":
        viewEl = this.renderPeersView();
        break;
      case "transfers":
        viewEl = this.renderTransfersView();
        break;
      case "chat":
        viewEl = this.renderChatView();
        break;
      case "portal":
        viewEl = this.renderPortalView();
        break;
      case "backup":
        viewEl = this.renderBackupView();
        break;
      case "settings":
        viewEl = this.renderSettingsView();
        break;
    }
    if (this.hasSwitchedView) {
      viewEl.classList.add("is-entering");
    }
    main.appendChild(viewEl);

    contentCol.append(topbar, main);
    shell.append(sidebar, contentCol);
    this.rootEl.replaceChildren(shell);
    if (this.modalState.open) {
      shell.setAttribute("aria-hidden", "true");
    }
  }
}

const rootEl = document.getElementById("desktop-root");
const modalRootEl = document.getElementById("modal-root");
const toastRegionEl = document.getElementById("toast-region");
if (rootEl && modalRootEl && toastRegionEl) {
  new DesktopPreviewApp(rootEl, modalRootEl, toastRegionEl);
}
