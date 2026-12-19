// SPDX-License-Identifier: MIT OR Apache-2.0
// Renderers for all 6 GridYard-Next views (LAB-V1..V6), HTTP alertdialog, mismatch alertdialog, and drop overlay.

import { buildR3Diagnostic } from "./components/conn_tier_badge.js";
import {
  FINGERPRINT_GROUP_COUNT,
  FINGERPRINT_GROUP_SIZE,
  diffFingerprints,
} from "./components/fingerprint_grid.js";
import {
  PIN_LENGTH,
  applyPinBackspace,
  applyPinDigit,
  applyPinPaste,
  getPinRemainingSeconds,
  isPinLocked,
  submitPinAttempt,
  type PinState,
} from "./components/pin_input.js";
import {
  createInitialTransferState,
  quantizeProgress,
  reduceTransfer,
} from "./components/transfer_reducer.js";
import {
  canTransitionToTrusted,
  getTrustStatePresentation,
} from "./components/trust_state_view.js";
import {
  BATCH_10_FILES,
  DEMO_WEB_PIN,
  DIAG_ORDER,
  DIAG_SCENARIOS,
  FOUR_STAGE_STEPS,
  FP_MISMATCH_HEX,
  FP_PINNED_HEX,
  FP_WEB_CERT_HEX,
  PATH_ORDER,
  PATH_PRESETS,
  PEER_DEVICES,
  TRUST_META,
  TRUST_STATES,
  type DiagScenarioId,
  type DiskStateId,
  type EgressPolicy,
  type MaterialTier,
  type PathPresetId,
  type PeerDevice,
  type QueueScenarioId,
  type TrustState,
} from "./data.js";
import {
  applyCountdownRingAngles,
  el,
  formatBytesApprox,
  iconBadge,
  setProgressBarScale,
  showToast,
} from "./dom.js";
import { createIcon } from "./icons.js";
import {
  PIN_LOCK_MS,
  PIN_MAX_ATTEMPTS,
  acceptEventForGeneration,
  copyTextSafely,
  formatUnlockWallTime,
  nowTimeLabel,
  type ImeGuardController,
  type LabState,
} from "./state.js";

export interface ViewCallbacks {
  readonly rerender: () => void;
  readonly applyRootAttrs: () => void;
  readonly switchView: (view: LabState["activeView"], focusTab?: boolean) => void;
  readonly openHttpDialog: (triggerEl: HTMLElement | null) => void;
  readonly closeHttpDialog: () => void;
  readonly openMismatchDialog: (triggerEl: HTMLElement | null) => void;
  readonly closeMismatchDialog: () => void;
  readonly tryBackdropCloseModal: () => boolean;
  readonly closeDropOverlay: () => void;
  readonly syncCountdownTick: () => void;
  readonly radarImeGuard: ImeGuardController;
  readonly settingsImeGuard: ImeGuardController;
  readonly pinImeGuard: ImeGuardController;
}

let batchExpandAnimPending = false;

function getSelectedPeer(state: LabState): PeerDevice {
  for (const p of PEER_DEVICES) {
    if (p.id === state.selectedPeerId) {
      return p;
    }
  }
  const fallback = PEER_DEVICES[0];
  if (!fallback) {
    return {
      id: "lab-pc-04",
      name: "实验室台式机-04",
      roleLabel: "有线 · 实验室 302",
      address: "10.24.18.42:49200",
      deviceIcon: "monitor",
      defaultPath: "t0-lan",
      trustState: "Trusted",
      dropAllowed: true,
    };
  }
  return fallback;
}

function buildFingerprintMatrix(
  rawHex: string,
  opts: {
    readonly idPrefix: string;
    readonly compareHex?: string;
    readonly diffStyle?: "pinned" | "received";
    readonly focusedGroup?: number;
    readonly interactive?: boolean;
    readonly onFocusGroup?: (index: number) => void;
    readonly label?: string;
  },
): HTMLElement {
  const diffResult = diffFingerprints(rawHex, opts.compareHex ?? null);
  const diffStyle = opts.diffStyle ?? "received";
  const grid = el("div", {
    className: "fp-matrix",
    attrs: {
      "data-fingerprint-raw": rawHex,
      role: "group",
      "aria-label": opts.label ?? "完整 64 位小写 hex DER SHA-256 指纹（4 行 × 4 组 × 4 字符）",
    },
  });

  if (!diffResult.valid) {
    grid.appendChild(el("p", { className: "helper-line", text: diffResult.error ?? "指纹格式无效" }));
    return grid;
  }

  for (let row = 0; row < FINGERPRINT_GROUP_SIZE; row += 1) {
    const rowEl = el("div", { className: "fp-row" });
    for (let col = 0; col < FINGERPRINT_GROUP_SIZE; col += 1) {
      const idx = row * FINGERPRINT_GROUP_SIZE + col;
      const cellData = diffResult.cells[idx];
      const chunk = cellData?.value ?? "";
      const isDiff = cellData?.isDiff ?? false;
      const diffClass = isDiff ? (diffStyle === "pinned" ? " is-diff-peer" : " is-diff") : "";
      const showDiffMark = isDiff && diffStyle === "received";
      const diffAriaSuffix = isDiff
        ? diffStyle === "pinned"
          ? "，与本次收到指纹存在差异"
          : "，与已钉扎记录存在差异"
        : "";
      const isFocused = opts.focusedGroup === idx;

      if (opts.interactive) {
        const btn = el(
          "button",
          {
            className: `fp-group fp-group--btn${isFocused ? " is-focused" : ""}${diffClass}`,
            attrs: {
              type: "button",
              "data-fp-group": idx,
              "data-fp-diff": isDiff ? "true" : undefined,
              "aria-pressed": isFocused ? "true" : "false",
              "aria-label": `第 ${row + 1} 行第 ${col + 1} 组 ${chunk}${diffAriaSuffix}`,
            },
          },
          [
            el("span", { className: "fp-chars", text: chunk }),
            showDiffMark ? el("span", { className: "fp-diff-mark", text: "[≠]" }) : null,
          ],
        );
        btn.addEventListener("click", () => {
          opts.onFocusGroup?.(idx);
        });
        btn.addEventListener("keydown", (ev) => {
          if (ev.key === "ArrowRight") {
            ev.preventDefault();
            opts.onFocusGroup?.((idx + 1) % FINGERPRINT_GROUP_COUNT);
          } else if (ev.key === "ArrowLeft") {
            ev.preventDefault();
            opts.onFocusGroup?.((idx + FINGERPRINT_GROUP_COUNT - 1) % FINGERPRINT_GROUP_COUNT);
          } else if (ev.key === "ArrowDown") {
            ev.preventDefault();
            opts.onFocusGroup?.((idx + FINGERPRINT_GROUP_SIZE) % FINGERPRINT_GROUP_COUNT);
          } else if (ev.key === "ArrowUp") {
            ev.preventDefault();
            opts.onFocusGroup?.((idx + FINGERPRINT_GROUP_COUNT - FINGERPRINT_GROUP_SIZE) % FINGERPRINT_GROUP_COUNT);
          }
        });
        rowEl.appendChild(btn);
      } else {
        const cell = el(
          "span",
          {
            className: `fp-group${isFocused ? " is-focused" : ""}${diffClass}`,
            attrs: {
              "data-fp-group": idx,
              "data-fp-diff": isDiff ? "true" : undefined,
              "aria-label": isDiff ? `第 ${row + 1} 行第 ${col + 1} 组 ${chunk}${diffAriaSuffix}` : undefined,
            },
            ...(isDiff ? { title: `第 ${row + 1} 行第 ${col + 1} 组 ${chunk}${diffAriaSuffix}` } : {}),
          },
          [
            el("span", { className: "fp-chars", text: chunk }),
            showDiffMark ? el("span", { className: "fp-diff-mark", text: "[≠]" }) : null,
          ],
        );
        rowEl.appendChild(cell);
      }
    }
    grid.appendChild(rowEl);
  }
  return grid;
}

function buildProgressTrack(
  ratio: number,
  label: string,
  opts: { readonly trackClass?: string; readonly fillClass?: string } = {},
): HTMLElement {
  const quantized = quantizeProgress(ratio);
  const fill = el("div", {
    className: opts.fillClass ? `progress-fill ${opts.fillClass}` : "progress-fill",
  });
  setProgressBarScale(fill, quantized.scaleX);
  return el(
    "div",
    {
      className: opts.trackClass ? `progress-track ${opts.trackClass}` : "progress-track",
      attrs: {
        role: "progressbar",
        "aria-label": label,
        "aria-valuemin": 0,
        "aria-valuemax": 100,
        "aria-valuenow": quantized.ariaValueNow,
      },
    },
    [fill],
  );
}

function buildCopyFingerprintButton(rawHex: string, label = "复制完整指纹"): HTMLButtonElement {
  const btn = el(
    "button",
    {
      className: "btn btn--secondary btn--sm",
      attrs: {
        type: "button",
        "aria-label": "复制 64 位完整 SHA-256 指纹",
      },
    },
    [createIcon("copy", 14), el("span", { text: label })],
  );
  btn.addEventListener("click", async () => {
    const result = await copyTextSafely(rawHex);
    showToast(
      result === "copied"
        ? "已复制 64 位完整指纹（无空格小写 hex）"
        : "剪贴板权限受限：请直接全选上方 64 位指纹复制",
      result === "copied" ? "success" : "neutral",
    );
  });
  return btn;
}

function buildSectionHeader(
  title: string,
  subtitle: string,
  actions: readonly (Node | null | false)[] = [],
): HTMLElement {
  return el("div", { className: "view-header" }, [
    el("div", { className: "view-header-text" }, [
      el("h1", { className: "view-title", text: title }),
      el("p", { className: "view-subtitle", text: subtitle }),
    ]),
    actions.length > 0 ? el("div", { className: "view-actions" }, actions) : null,
  ]);
}

// =========================================================================
// View 1: 设备雷达 (LAB-V1)
// =========================================================================

export function renderRadarView(state: LabState, cb: ViewCallbacks): HTMLElement {
  const peer = getSelectedPeer(state);
  const pathMeta = PATH_PRESETS[state.activePathId];
  const trustMeta = TRUST_META[peer.trustState];

  const probeBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: { type: "button" },
    },
    [createIcon("radar", 15), el("span", { text: state.probing ? "探测中…" : "重新探测" })],
  );
  probeBtn.addEventListener("click", () => {
    state.probing = true;
    state.probeNote = "正在向同网段发送有界发现脉冲（UDP + mDNS，3s 窗口收敛）…";
    cb.rerender();
    window.setTimeout(() => {
      state.probing = false;
      state.probeNote = `已完成探测（${nowTimeLabel()}）· 发现 ${PEER_DEVICES.length} 台校园内网节点（零公网包）`;
      cb.rerender();
    }, 900);
  });

  const reconnectBtn = el(
    "button",
    {
      className: "btn btn--secondary",
      attrs: { type: "button", "data-action": "simulate-reconnect" },
    },
    [createIcon("refresh", 15), el("span", { text: "模拟代次重连" })],
  );
  reconnectBtn.addEventListener("click", () => {
    const staleGen = state.generation;
    state.generation += 1;
    const accepted = acceptEventForGeneration(staleGen, state.generation);
    state.chatMessages.push({
      id: state.nextLogId++,
      sender: "system",
      text: `会话已重连重建：代次 #${staleGen} → 代次 #${state.generation}（路径：${pathMeta.badgeLabel}）`,
      meta: nowTimeLabel(),
      generation: state.generation,
    });
    if (!accepted) {
      state.staleEventLogs.unshift({
        id: state.nextLogId++,
        eventGen: staleGen,
        activeGen: state.generation,
        label: "迟到回执 FileVerifyAck（已按代次丢弃，未污染界面）",
        time: nowTimeLabel(),
      });
      if (state.staleEventLogs.length > 4) {
        state.staleEventLogs.pop();
      }
    }
    showToast(`已切换至代次 #${state.generation}，旧代次 #${staleGen} 迟到事件已丢弃`);
    cb.rerender();
  });

  // Path tier switcher strip
  const pathSwitcher = el("div", {
    className: "segmented-strip",
    attrs: { role: "group", "aria-label": "模拟连接路径层级" },
  });
  for (const pid of PATH_ORDER) {
    const meta = PATH_PRESETS[pid];
    const active = state.activePathId === pid;
    const pill = el(
      "button",
      {
        className: `seg-btn${active ? " is-active" : ""}`,
        attrs: {
          type: "button",
          "aria-pressed": active ? "true" : "false",
          "data-path-preset": pid,
        },
      },
      [createIcon(meta.icon, 14), el("span", { text: meta.shortTab })],
    );
    pill.addEventListener("click", () => {
      if (state.activePathId === pid) {
        return;
      }
      const prevMeta = PATH_PRESETS[state.activePathId];
      state.activePathId = pid;
      state.generation += 1;
      state.chatMessages.push({
        id: state.nextLogId++,
        sender: "system",
        text: `路径已切换：${prevMeta.badgeLabel} → ${meta.badgeLabel}（代次 #${state.generation}）`,
        meta: nowTimeLabel(),
        generation: state.generation,
      });
      cb.rerender();
    });
    pathSwitcher.appendChild(pill);
  }

  // Left column: peer list
  const peerList = el("div", { className: "card peer-list-card" }, [
    el("div", { className: "card-head" }, [
      el("h2", { className: "card-title", text: "附近设备" }),
      el("span", { className: "meta-chip mono-num", text: `${PEER_DEVICES.length} 在线` }),
    ]),
    el("p", { className: "helper-line", text: state.probeNote }),
    el(
      "div",
      { className: "peer-rows", attrs: { role: "list", "aria-label": "在线设备列表" } },
      PEER_DEVICES.map((device) => {
        const isSelected = device.id === state.selectedPeerId;
        const devicePath = PATH_PRESETS[isSelected ? state.activePathId : device.defaultPath];
        const devTrust = TRUST_META[device.trustState];
        const rowBtn = el(
          "button",
          {
            className: `peer-row${isSelected ? " is-selected" : ""}`,
            attrs: {
              type: "button",
              role: "listitem",
              "aria-current": isSelected ? "true" : undefined,
              "data-peer-id": device.id,
            },
          },
          [
            el("span", { className: "peer-avatar" }, [createIcon(device.deviceIcon, 18)]),
            el("span", { className: "peer-row-body" }, [
              el("span", { className: "peer-name", text: device.name }),
              el("span", { className: "peer-role", text: device.roleLabel }),
              el("span", { className: "peer-badges" }, [
                iconBadge(devicePath.icon, `T${devicePath.tier}`, devicePath.toneClass),
                devicePath.egressUnknown
                  ? iconBadge("info", "留域未知", "warning")
                  : null,
                iconBadge(devTrust.icon, devTrust.label === "指纹错配 · 已锁定" ? "错配锁定" : devTrust.label, devTrust.toneClass),
              ]),
            ]),
          ],
        );
        rowBtn.addEventListener("click", () => {
          state.selectedPeerId = device.id;
          state.activePathId = device.defaultPath;
          cb.rerender();
        });
        return rowBtn;
      }),
    ),
    el("div", { className: "offline-honesty-note" }, [
      createIcon("info", 14),
      el("span", { text: "纯内网自治：零公网控制面、零 STUN、零遥测。" }),
    ]),
  ]);

  // Right column: active peer session + DEC-016 composer + generation telemetry
  const chatHistory = el(
    "div",
    { className: "chat-history", attrs: { role: "log", "aria-label": "会话历史（只读）" } },
    state.chatMessages.map((msg) => {
      if (msg.sender === "system") {
        return el("div", { className: "chat-divider" }, [el("span", { text: msg.text })]);
      }
      return el("div", { className: `chat-bubble chat-bubble--${msg.sender}` }, [
        el("p", { className: "chat-text", text: msg.text }),
        el("span", { className: "chat-meta mono-num", text: `${msg.meta} · #${msg.generation}` }),
      ]);
    }),
  );

  // DEC-016 composer
  const isBlocked = !pathMeta.chatAllowed;
  const textarea = el("textarea", {
    id: "radar-chat-input",
    className: "textarea chat-textarea",
    attrs: {
      rows: 2,
      placeholder: isBlocked
        ? "当前路径已停用在线聊天（已保留你的草稿）"
        : "输入消息，Enter 发送（Shift+Enter 换行，已启用 IME 守卫）",
      disabled: isBlocked,
      "aria-disabled": isBlocked ? "true" : "false",
      "aria-describedby": isBlocked ? "chat-lock-reason" : undefined,
      "data-testid": "chat-textarea",
    },
  });
  textarea.value = state.chatDraft;
  textarea.addEventListener("input", () => {
    state.chatDraft = textarea.value;
  });

  const sendBtn = el(
    "button",
    {
      className: "btn btn--primary",
      attrs: {
        type: "button",
        disabled: isBlocked,
        "aria-disabled": isBlocked ? "true" : "false",
        "data-testid": "chat-send-btn",
      },
    },
    [createIcon("send", 15), el("span", { text: "发送" })],
  );

  const imeLogStrip = el("div", { className: "ime-mini-log" });
  const renderRadarImeHint = (): void => {
    const latest = state.radarImeLogs[0];
    if (!latest) {
      imeLogStrip.textContent = "IME 守卫就绪：compositionstart / isComposing / keyCode === 229 / 80ms 保护窗";
      imeLogStrip.className = "ime-mini-log";
      return;
    }
    imeLogStrip.textContent = `${latest.time} · ${latest.blocked ? "已拦截误发" : "正常放行"}：${latest.detail}`;
    imeLogStrip.className = `ime-mini-log${latest.blocked ? " is-warn" : " is-ok"}`;
  };
  renderRadarImeHint();

  const submitChatMessage = (): void => {
    if (!pathMeta.chatAllowed) {
      return;
    }
    const trimmed = state.chatDraft.trim();
    if (!trimmed) {
      return;
    }
    state.chatMessages.push({
      id: state.nextLogId++,
      sender: "me",
      text: trimmed,
      meta: `${nowTimeLabel()} · ${pathMeta.tier === 1 ? "打洞直连" : "直连"} · 已发送`,
      generation: state.generation,
    });
    state.chatDraft = "";
    textarea.value = "";
    cb.rerender();
    const nextInput = document.getElementById("radar-chat-input");
    if (nextInput instanceof HTMLTextAreaElement && !nextInput.disabled) {
      nextInput.focus();
    }
  };

  sendBtn.addEventListener("click", submitChatMessage);
  textarea.addEventListener("compositionstart", () => {
    cb.radarImeGuard.onCompositionStart();
  });
  textarea.addEventListener("compositionend", () => {
    cb.radarImeGuard.onCompositionEnd();
  });
  textarea.addEventListener("blur", () => {
    cb.radarImeGuard.onBlur();
  });
  textarea.addEventListener("keydown", (ev) => {
    if (ev.key !== "Enter" || ev.shiftKey) {
      return;
    }
    const res = cb.radarImeGuard.evaluateKeydown({
      key: ev.key,
      isComposing: ev.isComposing,
      keyCode: ev.keyCode,
      shiftKey: ev.shiftKey,
    });
    state.radarImeLogs.unshift({
      id: state.nextLogId++,
      time: nowTimeLabel(),
      action: "Enter",
      blocked: res.blocked,
      detail: res.reason,
    });
    if (state.radarImeLogs.length > 3) {
      state.radarImeLogs.pop();
    }
    renderRadarImeHint();
    if (res.blocked) {
      return; // Do not preventDefault during IME composition.
    }
    ev.preventDefault();
    submitChatMessage();
  });

  const lockBanner = isBlocked
    ? el(
        "div",
        {
          id: "chat-lock-reason",
          className: `inline-banner inline-banner--${pathMeta.tier === 4 ? "neutral" : "relay"}`,
          attrs: { role: "status", "aria-live": "polite" },
        },
        [
          createIcon(pathMeta.tier === 4 ? "info" : "lock", 16),
          el("div", { className: "inline-banner-body" }, [
            el("strong", { text: pathMeta.chatLockCopy }),
            el("span", {
              className: "inline-banner-sub",
              text:
                pathMeta.tier === 4
                  ? "可先保留草稿，或打开 R3 诊断卡片核查已观测事实与未知项。"
                  : "已输入的草稿完整保留，切回直连后立即可发。文件传输不受此限制。",
            }),
          ]),
          pathMeta.tier === 4
            ? (() => {
                const goDiag = el("button", {
                  className: "btn btn--secondary btn--sm",
                  attrs: { type: "button" },
                  text: "打开 R3 诊断",
                });
                goDiag.addEventListener("click", () => cb.switchView("diag", false));
                return goDiag;
              })()
            : null,
        ],
      )
    : null;

  const sessionCard = el(
    "div",
    {
      className: "card session-card",
      attrs: { "data-tier": String(pathMeta.tier), "data-path-id": pathMeta.id },
    },
    [
      el("div", { className: "session-head" }, [
        el("div", { className: "session-peer-id" }, [
          el("h2", { className: "session-peer-name", text: peer.name }),
          el("div", { className: "session-badge-row" }, [
            iconBadge(pathMeta.icon, `T${pathMeta.tier} ${pathMeta.badgeLabel}`, pathMeta.toneClass, {
              "data-tier": String(pathMeta.tier),
            }),
            pathMeta.egressUnknown ? iconBadge("alert", "留域未知", "warning") : null,
            iconBadge(trustMeta.icon, trustMeta.label, trustMeta.toneClass),
          ]),
        ]),
        el("div", { className: "session-head-actions" }, [
          (() => {
            const goQueue = el(
              "button",
              { className: "btn btn--secondary btn--sm", attrs: { type: "button" } },
              [createIcon("upload", 14), el("span", { text: "发送文件" })],
            );
            goQueue.addEventListener("click", () => cb.switchView("queue", false));
            return goQueue;
          })(),
          (() => {
            const goTrust = el(
              "button",
              { className: "btn btn--secondary btn--sm", attrs: { type: "button" } },
              [createIcon("shield", 14), el("span", { text: "查看指纹" })],
            );
            goTrust.addEventListener("click", () => cb.switchView("trust", false));
            return goTrust;
          })(),
        ]),
      ]),

      // Telemetry metadata strip (compact inspector)
      el("div", { className: "meta-grid" }, [
        el("div", { className: "meta-cell" }, [
          el("span", { className: "meta-label", text: "传输层" }),
          el("span", { className: "meta-value", text: pathMeta.transportDesc }),
        ]),
        el("div", { className: "meta-cell" }, [
          el("span", { className: "meta-label", text: "会话代次" }),
          el("span", { className: "meta-value mono-num", text: `代次 #${state.generation}` }),
        ]),
        el("div", { className: "meta-cell" }, [
          el("span", { className: "meta-label", text: "留域与路径" }),
          el("span", { className: "meta-value", text: pathMeta.egressLabel }),
        ]),
        el("div", { className: "meta-cell" }, [
          el("span", { className: "meta-label", text: "中继配额" }),
          el("span", { className: "meta-value mono-num", text: pathMeta.relayQuota }),
        ]),
      ]),

      pathMeta.peerNote
        ? el("p", { className: "note-box", text: `前提说明：${pathMeta.peerNote}` })
        : null,

      chatHistory,

      // Composer
      el(
        "div",
        {
          className: "chat-composer",
          attrs: { "data-relay-blocked": isBlocked ? "true" : "false" },
        },
        [
          lockBanner,
          el("div", { className: "composer-row" }, [textarea, sendBtn]),
          el("div", { className: "composer-footer" }, [
            el("span", { className: "helper-line", text: pathMeta.fileHint }),
            !isBlocked ? imeLogStrip : null,
          ]),
        ],
      ),

      state.staleEventLogs.length > 0
        ? el("div", { className: "stale-log-box" }, [
            el("div", { className: "stale-log-title" }, [
              createIcon("shield-check", 14),
              el("span", { text: "代次守卫日志（迟到旧事件已丢弃）" }),
            ]),
            el(
              "ul",
              { className: "stale-log-list" },
              state.staleEventLogs.map((entry) =>
                el("li", {
                  className: "mono-num",
                  text: `${entry.time} · [evGen #${entry.eventGen} < active #${entry.activeGen}] ${entry.label}`,
                }),
              ),
            ),
          ])
        : null,
    ],
  );

  return el("section", { className: "view-section", attrs: { "data-view": "radar" } }, [
    buildSectionHeader(
      "设备雷达与连接路径",
      "按 DEC-004 展示 Tier 0–4 实际连接层级；DEC-016 下中继与不可达路径强制置灰禁用在线聊天。",
      [probeBtn, reconnectBtn],
    ),
    pathSwitcher,
    el("div", { className: "radar-layout" }, [peerList, sessionCard]),
  ]);
}

// =========================================================================
// View 2: 传输队列 (LAB-V2)
// =========================================================================

const QUEUE_SCENARIOS: readonly { readonly id: QueueScenarioId; readonly label: string }[] = [
  { id: "normal", label: "正常四级进度" },
  { id: "partial-fail", label: "10 文件部分失败" },
  { id: "same-mtime", label: "same_mtime_content" },
  { id: "corrupted-meta", label: "corrupted_meta" },
  { id: "unsupported-fs", label: "DiskPublishUnsupportedFs" },
];

export function renderQueueView(state: LabState, cb: ViewCallbacks): HTMLElement {
  const switcher = el("div", {
    className: "segmented-strip",
    attrs: { role: "group", "aria-label": "切换传输队列演示场景" },
  });
  for (const s of QUEUE_SCENARIOS) {
    const active = state.queueScenario === s.id;
    const btn = el(
      "button",
      {
        className: `seg-btn${active ? " is-active" : ""}`,
        attrs: { type: "button", "aria-pressed": active ? "true" : "false", "data-queue-scenario": s.id },
        text: s.label,
      },
    );
    btn.addEventListener("click", () => {
      state.queueScenario = s.id;
      state.batchStatusNote = "";
      if (s.id === "partial-fail") {
        state.batchCleared = false;
      }
      cb.rerender();
    });
    switcher.appendChild(btn);
  }

  const contentNodes: HTMLElement[] = [];

  if (state.queueScenario === "normal") {
    const stageInfo = FOUR_STAGE_STEPS[state.normalStage - 1] ?? FOUR_STAGE_STEPS[0];

    const stepBtns = el(
      "div",
      { className: "stage-stepper", attrs: { role: "group", "aria-label": "四级完成确认演示" } },
      FOUR_STAGE_STEPS.map((st) => {
        const isCurrent = st.stage === state.normalStage;
        const isDone = st.stage < state.normalStage || state.normalStage === 4;
        const b = el(
          "button",
          {
            className: `stage-btn${isCurrent ? " is-active" : ""}${isDone && !isCurrent ? " is-done" : ""}`,
            attrs: { type: "button", "aria-pressed": isCurrent ? "true" : "false" },
            text: st.label,
          },
        );
        b.addEventListener("click", () => {
          state.normalStage = st.stage;
          state.normalProgress = st.progress;
          cb.rerender();
        });
        return b;
      }),
    );

    contentNodes.push(
      el("div", { className: "card queue-card" }, [
        el("div", { className: "queue-row-head" }, [
          el("div", { className: "queue-file-id" }, [
            createIcon("file", 20),
            el("div", {}, [
              el("h2", { className: "card-title", text: "课程实验报告-终稿.pdf" }),
              el("p", { className: "helper-line mono-num", text: "248.4 MiB · 实验室台式机-04" }),
            ]),
          ]),
          el("div", { className: "queue-badges" }, [
            iconBadge("tier-direct", "T0 直连", "direct"),
            iconBadge(
              state.normalStage === 4 ? "check" : "info",
              stageInfo ? stageInfo.label : "① 请求受理",
              state.normalStage === 4 ? "success" : "accent",
            ),
          ]),
        ]),
        buildProgressTrack(state.normalProgress, "课程实验报告-终稿.pdf 传输进度"),
        el("div", { className: "queue-metrics mono-num" }, [
          el("span", { text: `${(state.normalProgress * 100).toFixed(1)}%` }),
          el("span", { text: `已校验 ${formatBytesApprox(state.normalProgress, 248.4)} / 248.4 MiB` }),
          el("span", { text: state.normalStage === 4 ? "整单已确认" : "18.2 MiB/s" }),
        ]),
        el("p", {
          className: `queue-honest-line${state.normalStage === 4 ? " is-complete" : ""}`,
          text: `发送端状态：${stageInfo ? stageInfo.senderCopy : ""}`,
        }),
        stepBtns,
        el("p", {
          className: "note-box",
          text: "未收到对端第 ④ 级整单确认帧前，界面不会显示“对方已完整保存”。已尽力执行 sync_all / F_FULLFSYNC，但目录可见性不等同于任意磁盘缓存的无条件断电耐久保证。",
        }),
      ]),
    );
  }

  if (state.queueScenario === "partial-fail") {
    if (state.batchCleared) {
      contentNodes.push(
        el("div", { className: "card empty-card" }, [
          createIcon("queue", 28),
          el("h2", { className: "card-title", text: "已完成视图记录已清除" }),
          el("p", { className: "helper-line", text: "仅从队列视图移出记录，目标目录中已保存的 5 个文件未被删除。" }),
          (() => {
            const restore = el("button", {
              className: "btn btn--secondary",
              attrs: { type: "button" },
              text: "恢复 10 文件批次演示",
            });
            restore.addEventListener("click", () => {
              state.batchCleared = false;
              cb.rerender();
            });
            return restore;
          })(),
        ]),
      );
    } else {
      let batchSummary = reduceTransfer(createInitialTransferState(), {
        type: "START_SESSION",
        generation: 1,
        items: BATCH_10_FILES.map((f) => ({ id: f.id, name: f.name })),
      });
      for (const f of BATCH_10_FILES) {
        if (f.status === "saved") {
          batchSummary = reduceTransfer(batchSummary, {
            type: "ITEM_COMPLETE",
            generation: 1,
            itemId: f.id,
          });
        } else if (f.status === "failed") {
          batchSummary = reduceTransfer(batchSummary, {
            type: "ITEM_FAIL",
            generation: 1,
            itemId: f.id,
            errorCode: "SourceChanged",
          });
        } else if (f.progress > 0) {
          batchSummary = reduceTransfer(batchSummary, {
            type: "ITEM_PROGRESS",
            generation: 1,
            itemId: f.id,
            ratio: f.progress,
          });
        }
      }
      batchSummary = reduceTransfer(batchSummary, {
        type: "SESSION_PARTIAL_SUMMARY",
        generation: 1,
      });
      const savedCount = batchSummary.savedCount;
      const failedCount = batchSummary.failedCount;
      const incompleteCount = batchSummary.incompleteCount;

      const expandBtn = el(
        "button",
        {
          className: "batch-toggle-btn",
          attrs: {
            type: "button",
            "aria-expanded": state.batchExpanded ? "true" : "false",
            "aria-controls": "batch-10-items",
            "data-action": "toggle-batch",
          },
        },
        [
          el("span", { className: `batch-chevron${state.batchExpanded ? " is-expanded" : ""}` }, [
            createIcon("chevron-right", 16),
          ]),
          el("span", { className: "batch-heading-group" }, [
            el("strong", { text: `实验室数据集_20261219（共 ${BATCH_10_FILES.length} 个文件 · 3.21 GiB）` }),
            el("span", {
              className: "batch-count-pill mono-num",
              text: `${savedCount} 已保存 / ${failedCount} 失败 / ${incompleteCount} 未完成`,
            }),
          ]),
          iconBadge("alert", "部分失败", "danger"),
        ],
      );
      expandBtn.addEventListener("click", () => {
        const nextExpanded = !state.batchExpanded;
        state.batchExpanded = nextExpanded;
        batchExpandAnimPending =
          nextExpanded &&
          !state.reducedMotion &&
          !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
        cb.rerender();
      });

      const segBar = el(
        "div",
        { className: "batch-seg-grid", attrs: { "aria-label": "10 文件状态分布：5 已保存、1 失败、4 未完成" } },
        BATCH_10_FILES.map((item) =>
          el("span", { className: `batch-seg-cell batch-seg-cell--${item.status}`, title: `${item.name} · ${item.status}` }),
        ),
      );

      const shouldAnimateExpand = state.batchExpanded && batchExpandAnimPending;
      batchExpandAnimPending = false;
      const itemsList = el(
        "div",
        {
          id: "batch-10-items",
          className: `batch-items${shouldAnimateExpand ? " is-expanding" : ""}`,
          attrs: { hidden: !state.batchExpanded },
        },
        BATCH_10_FILES.map((item) =>
          el("div", { className: "batch-item-row" }, [
            el("div", { className: "batch-item-main" }, [
              createIcon(
                item.status === "saved" ? "check" : item.status === "failed" ? "x" : "file",
                15,
              ),
              el("span", { className: "batch-item-name mono-num", text: item.name }),
              el("span", { className: "batch-item-size mono-num", text: item.sizeLabel }),
              iconBadge(
                item.status === "saved" ? "check" : item.status === "failed" ? "x" : "info",
                item.status === "saved" ? "已保存" : item.status === "failed" ? "失败" : "未完成",
                item.status === "saved" ? "success" : item.status === "failed" ? "danger" : "unknown",
              ),
            ]),
            buildProgressTrack(item.progress, `${item.name} 传输进度`, {
              trackClass: "progress-track--thin",
              fillClass: `progress-fill--${item.status}`,
            }),
            el("p", { className: "helper-line", text: item.detail }),
          ]),
        ),
      );
      if (shouldAnimateExpand) {
        itemsList.addEventListener(
          "animationend",
          () => {
            itemsList.classList.remove("is-expanding");
          },
          { once: true },
        );
      }

      const retryBtn = el("button", { className: "btn btn--primary btn--sm", attrs: { type: "button" }, text: "重试失败项" });
      retryBtn.addEventListener("click", () => {
        state.batchStatusNote = "仅重发 1 个失败项与 4 个未完成项；已保存的 5 个文件自动跳过不覆写。";
        showToast("已加入重试：仅处理失败与未完成项");
        cb.rerender();
      });
      const openDirBtn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "打开所在目录" });
      openDirBtn.addEventListener("click", () => {
        state.batchStatusNote = "已请求系统文件管理器定位接收目录（绝不自动运行收到的可执行文件或脚本）。";
        showToast("已定位接收目录（离线演示）");
        cb.rerender();
      });
      const cancelBtn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "取消未完成项" });
      cancelBtn.addEventListener("click", () => {
        state.batchStatusNote = "已发出 Cancel 帧并在 ≤500ms 内清理未完成 .part / .part.meta；已保存的 5 个文件完整保留。";
        showToast("已取消未完成项并清理临时缓存");
        cb.rerender();
      });
      const clearBtn = el("button", { className: "btn btn--ghost btn--sm", attrs: { type: "button" }, text: "清除已完成视图记录" });
      clearBtn.addEventListener("click", () => {
        state.batchCleared = true;
        showToast("仅移出队列视图，不删除磁盘文件");
        cb.rerender();
      });

      contentNodes.push(
        el("div", { className: "card queue-card batch-card", attrs: { "data-expanded": state.batchExpanded ? "true" : "false" } }, [
          expandBtn,
          el("div", { className: "batch-summary-counts mono-num" }, [
            el("span", { className: "count-chip count-chip--success" }, [createIcon("check", 14), el("span", { text: "5 已保存" })]),
            el("span", { className: "count-chip count-chip--danger" }, [createIcon("x", 14), el("span", { text: "1 失败" })]),
            el("span", { className: "count-chip count-chip--unknown" }, [createIcon("info", 14), el("span", { text: "4 未完成" })]),
          ]),
          segBar,
          el("p", {
            className: "batch-honesty-note",
            text: "已完成并保存的文件会保留在目标目录，不会被取消或后续失败回滚。",
          }),
          el("div", { className: "button-row" }, [retryBtn, openDirBtn, cancelBtn, clearBtn]),
          el("p", {
            className: "helper-line",
            text: "提示：“清除已完成视图记录”仅从队列列表移除条目，不删除磁盘文件。",
          }),
          state.batchStatusNote ? el("div", { className: "note-box", text: state.batchStatusNote }) : null,
          itemsList,
        ]),
      );
    }
  }

  if (state.queueScenario === "same-mtime") {
    const restartBtn = el("button", { className: "btn btn--primary btn--sm", attrs: { type: "button" }, text: "从头重新发送" });
    restartBtn.addEventListener("click", () => {
      state.queueScenario = "normal";
      state.normalStage = 1;
      state.normalProgress = 0.08;
      showToast("已清理旧缓存并从偏移 0 重新发送");
      cb.rerender();
    });
    contentNodes.push(
      el("div", { className: "card queue-card alert-card alert-card--warning", attrs: { role: "alert" } }, [
        el("div", { className: "queue-row-head" }, [
          iconBadge("alert", "manifest_mismatch · 拒绝续传", "warning"),
          el("span", { className: "meta-chip mono-num", text: "06_weights.bin · 1.20 GiB" }),
        ]),
        el("h2", { className: "card-title", text: "源文件在中断后已发生变化（same_mtime_content）" }),
        el("p", {
          className: "body-copy",
          text: "即使文件大小与修改时间（mtime）完全相同，内容摘要也不一致。为防止拼接出损坏文件，已拒绝断点续传并清理旧 .part 与 .part.meta。",
        }),
        buildProgressTrack(0.42, "06_weights.bin 中断前进度（已拒绝续传）", {
          fillClass: "progress-fill--failed",
        }),
        el("div", { className: "button-row" }, [restartBtn]),
      ]),
    );
  }

  if (state.queueScenario === "corrupted-meta") {
    contentNodes.push(
      el("div", { className: "card queue-card", attrs: { role: "status" } }, [
        el("div", { className: "queue-row-head" }, [
          iconBadge("info", "corrupted_meta · 自动恢复", "accent"),
          el("span", { className: "meta-chip mono-num", text: "偏移 0 重启" }),
        ]),
        el("h2", { className: "card-title", text: "本地续传进度记录已损坏，已安全清理残留临时文件" }),
        el("p", {
          className: "body-copy",
          text: "解析 .part.meta 时检测到校验失败，客户端未崩溃：已静默安全删除损坏的 .part / .part.meta，并从偏移 0 重新传输该文件。",
        }),
        buildProgressTrack(0.04, "损坏元数据后重新发起进度"),
        el("p", { className: "helper-line mono-num", text: "已重新发起 · 4.0% · 缓存上限 10 GiB / 24h LRU" }),
      ]),
    );
  }

  if (state.queueScenario === "unsupported-fs") {
    const changeDirBtn = el("button", { className: "btn btn--primary btn--sm", attrs: { type: "button" }, text: "更换本地接收目录" });
    changeDirBtn.addEventListener("click", () => {
      cb.switchView("settings", false);
      showToast("请在设置中选择支持无覆盖原子发布的本地目录");
    });
    const cancelBtn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "取消未完成项" });
    cancelBtn.addEventListener("click", () => {
      showToast("已删除未发布 .part，原有目录文件零变动");
    });
    const unsupportedState = reduceTransfer(
      reduceTransfer(createInitialTransferState(), {
        type: "START_SESSION",
        generation: 1,
        items: [{ id: "probe-file", name: "sentinel.bin" }],
      }),
      {
        type: "ITEM_FAIL",
        generation: 1,
        itemId: "probe-file",
        errorCode: "DiskPublishUnsupportedFs",
      },
    );
    const blockedCode = unsupportedState.lastError ?? "DiskPublishUnsupportedFs";
    contentNodes.push(
      el("div", { className: "card queue-card alert-card alert-card--danger", attrs: { role: "alert", "aria-live": "assertive" } }, [
        el("div", { className: "queue-row-head" }, [
          iconBadge("shield-alert", `${blockedCode} · 已阻断`, "danger"),
        ]),
        el("h2", { className: "card-title", text: "当前接收目录不支持安全的无覆盖原子写入" }),
        el("p", {
          className: "body-copy",
          text: "当前挂载文件系统既不支持原子无覆盖改名也不支持硬链（常见于部分网络挂载或特殊虚拟文件系统），已阻止保存以防止覆盖现有文件。原目录哨兵文件零变动。",
        }),
        el("p", {
          className: "helper-line",
          text: "安全策略：本界面严格 fail-closed，不提供“强行覆盖”“跳过检查”或“应用锁继续”等降级选项。",
        }),
        el("div", { className: "button-row" }, [changeDirBtn, cancelBtn]),
      ]),
    );
  }

  return el("section", { className: "view-section", attrs: { "data-view": "queue" } }, [
    buildSectionHeader(
      "传输队列与部分失败保留",
      "全部进度条采用 fixed width + transform: scaleX(...) 零布局合成层推进；默认折叠 10 文件批次摘要。",
    ),
    switcher,
    ...contentNodes,
  ]);
}

// =========================================================================
// View 3: 信任配对 (LAB-V3)
// =========================================================================

export function renderTrustView(state: LabState, cb: ViewCallbacks): HTMLElement {
  const meta = TRUST_META[state.trustState];

  const stateSwitcher = el("div", {
    className: "segmented-strip",
    attrs: { role: "group", "aria-label": "切换五种信任视觉状态" },
  });
  for (const st of TRUST_STATES) {
    const active = state.trustState === st;
    const btn = el(
      "button",
      {
        className: `seg-btn${active ? " is-active" : ""}`,
        attrs: { type: "button", "aria-pressed": active ? "true" : "false", "data-trust-switch": st },
        text: st,
      },
    );
    btn.addEventListener("click", () => {
      state.trustState = st;
      state.fpVerifiedChecked = false;
      state.trustStatusNote = "";
      cb.rerender();
    });
    stateSwitcher.appendChild(btn);
  }

  const corruptToggle = el("button", {
    className: `btn btn--sm ${state.storeCorrupt ? "btn--danger" : "btn--secondary"}`,
    attrs: {
      type: "button",
      "aria-pressed": state.storeCorrupt ? "true" : "false",
      "data-action": "toggle-store-corrupt",
    },
    text: state.storeCorrupt ? "关闭损坏横幅模拟" : "模拟 StoreCorruptOrUnreadable",
  });
  corruptToggle.addEventListener("click", () => {
    state.storeCorrupt = !state.storeCorrupt;
    cb.rerender();
  });

  const corruptBanner = state.storeCorrupt
    ? el(
        "div",
        {
          className: "card alert-card alert-card--danger",
          attrs: { role: "alert", "aria-live": "assertive" },
        },
        [
          el("div", { className: "inline-banner-body" }, [
            el("div", { className: "queue-badges" }, [
              iconBadge("lock", "StoreCorruptOrUnreadable · 致命 fail-closed", "danger"),
            ]),
            el("strong", { text: "本地信任库损坏或无法安全写入，已停用所有自动信任与业务传输" }),
            el("span", {
              className: "body-copy",
              text: "严禁降级为“未配对”继续收发，也绝不自动以空表覆盖损坏文件。SQLite 历史记录仍可只读查看。",
            }),
          ]),
        ],
      )
    : null;

  const isMismatch = state.trustState === "MismatchLocked";

  const presentation = getTrustStatePresentation(
    state.storeCorrupt ? "StoreCorruptOrUnreadable" : state.trustState,
  );
  const mainCardChildren: (Node | null | false)[] = [
    el("div", { className: "trust-head" }, [
      el("div", {}, [
        el("div", { className: "queue-badges" }, [
          iconBadge(meta.icon, meta.label, meta.toneClass),
          el("span", { className: "meta-chip mono-num", text: `后端态：${meta.backendState}` }),
        ]),
        el("h2", { className: "card-title trust-title", text: "教学楼笔记本-A2 · DER SHA-256 公钥指纹" }),
        el("p", {
          className: "body-copy",
          attrs: {
            "data-fail-closed": presentation.isFailClosed ? "true" : "false",
            "data-auto-accept": presentation.allowsAutoAccept ? "true" : "false",
          },
          text: meta.summary,
        }),
      ]),
    ]),
  ];

  if (isMismatch) {
    const mismatchDiff = diffFingerprints(FP_PINNED_HEX, FP_MISMATCH_HEX);
    mainCardChildren.push(
      el("div", { className: "mismatch-banner", attrs: { role: "alert", "aria-live": "assertive" } }, [
        createIcon("shield-alert", 20),
        el("div", { className: "inline-banner-body" }, [
          el("strong", { text: "检测到密钥变更，已阻断全部传输与静默重连" }),
          el("span", {
            className: "inline-banner-sub",
            text: `以下两组指纹存在不一致（存在差异的 ${mismatchDiff.diffCount} 个 4 位字符组已加危险底色、下划线与 [≠] 标记）。严禁一键跳过直通 Trusted。`,
          }),
        ]),
      ]),
      el("div", { className: "fp-compare-grid" }, [
        el("div", { className: "fp-panel" }, [
          el("div", { className: "fp-panel-head" }, [
            el("span", { className: "fp-panel-label", text: "本地已钉扎指纹" }),
            buildCopyFingerprintButton(FP_PINNED_HEX, "复制已钉扎"),
          ]),
          buildFingerprintMatrix(FP_PINNED_HEX, {
            idPrefix: "pinned",
            compareHex: FP_MISMATCH_HEX,
            diffStyle: "pinned",
            label: "本地已钉扎 64 位 SHA-256 指纹",
          }),
        ]),
        el("div", { className: "fp-panel fp-panel--danger" }, [
          el("div", { className: "fp-panel-head" }, [
            el("span", { className: "fp-panel-label", text: "本次收到的指纹（存在差异）" }),
            buildCopyFingerprintButton(FP_MISMATCH_HEX, "复制收到值"),
          ]),
          buildFingerprintMatrix(FP_MISMATCH_HEX, {
            idPrefix: "received",
            compareHex: FP_PINNED_HEX,
            diffStyle: "received",
            label: "本次收到存在差异的 64 位 SHA-256 指纹",
          }),
        ]),
      ]),
      el("div", { className: "button-row" }, [
        (() => {
          const keepLock = el("button", {
            className: "btn btn--primary",
            attrs: { type: "button" },
            text: "保持锁定",
          });
          keepLock.addEventListener("click", () => {
            state.trustStatusNote = "已维持 MismatchLocked 锁定状态，所有业务传输与重连继续阻断。";
            cb.rerender();
          });
          return keepLock;
        })(),
        (() => {
          const unlockBtn = el("button", {
            className: "btn btn--danger",
            attrs: { type: "button", "data-action": "open-mismatch-dialog" },
            text: "通过可信带外核验后解除并吊销重配",
          });
          unlockBtn.addEventListener("click", () => {
            cb.openMismatchDialog(unlockBtn);
          });
          return unlockBtn;
        })(),
      ]),
    );
  } else {
    const focused = state.fpFocusedGroup;
    mainCardChildren.push(
      el("div", { className: "fp-panel" }, [
        el("div", { className: "fp-panel-head" }, [
          el("span", {
            className: "fp-panel-label",
            text: "完整 64 位小写 hex（4 行 × 4 组 × 4 字符，零截断）",
          }),
          buildCopyFingerprintButton(FP_PINNED_HEX),
        ]),
        buildFingerprintMatrix(FP_PINNED_HEX, {
          idPrefix: "single",
          focusedGroup: focused,
          interactive: true,
          onFocusGroup: (idx) => {
            state.fpFocusedGroup = idx;
            cb.rerender();
            const target = document.querySelector(`[data-fp-group="${idx}"]`);
            if (target instanceof HTMLElement) {
              target.focus();
            }
          },
        }),
        el("p", {
          className: "helper-line mono-num",
          text: `点击任意 4 字符组或使用方向键逐段核对 · 当前聚焦：第 ${focused + 1} / 16 组`,
        }),
      ]),
    );

    if (state.trustState === "Pending") {
      const checkId = "trust-verify-checkbox";
      const checkbox = el("input", {
        id: checkId,
        className: "check-input",
        attrs: { type: "checkbox", "data-testid": "trust-verify-checkbox" },
      });
      checkbox.checked = state.fpVerifiedChecked;

      const confirmBtn = el("button", {
        className: "btn btn--primary",
        attrs: {
          type: "button",
          disabled: !state.fpVerifiedChecked,
          "aria-disabled": !state.fpVerifiedChecked ? "true" : "false",
          "data-testid": "trust-confirm-btn",
        },
        text: "确认信任",
      });
      checkbox.addEventListener("change", () => {
        state.fpVerifiedChecked = checkbox.checked;
        confirmBtn.disabled = !checkbox.checked;
        confirmBtn.setAttribute("aria-disabled", checkbox.checked ? "false" : "true");
      });
      confirmBtn.addEventListener("click", () => {
        const check = canTransitionToTrusted(state.trustState, state.fpVerifiedChecked);
        if (!check.allowed || check.nextState !== "Trusted") {
          return;
        }
        state.trustState = check.nextState;
        state.trustStatusNote = "已完成 64 位指纹核对并钉扎公钥（TrustedMatch）。";
        showToast("已确认信任（TrustedMatch）", "success");
        cb.rerender();
      });

      const rejectBtn = el("button", {
        className: "btn btn--secondary",
        attrs: { type: "button" },
        text: "拒绝配对",
      });
      rejectBtn.addEventListener("click", () => {
        state.trustState = "Untrusted";
        state.fpVerifiedChecked = false;
        state.trustStatusNote = "已拒绝本次配对请求，退回未信任态（NotPaired）。";
        cb.rerender();
      });

      mainCardChildren.push(
        el("label", { className: "check-row", attrs: { for: checkId } }, [
          checkbox,
          el("span", { text: "我已在对方设备/浏览器证书详情中逐行核对 64 位指纹完全一致" }),
        ]),
        el("div", { className: "button-row" }, [confirmBtn, rejectBtn]),
      );
    } else if (state.trustState === "Trusted") {
      const revokeBtn = el("button", {
        className: "btn btn--secondary",
        attrs: { type: "button" },
        text: "吊销信任",
      });
      revokeBtn.addEventListener("click", () => {
        state.trustState = "Revoked";
        state.trustStatusNote = "已显式吊销信任（Revoked），自动重连与业务传输已停用。";
        cb.rerender();
      });
      mainCardChildren.push(el("div", { className: "button-row" }, [revokeBtn]));
    } else if (state.trustState === "Revoked") {
      const repairBtn = el("button", {
        className: "btn btn--primary",
        attrs: { type: "button" },
        text: "重新配对（须重新核验完整指纹）",
      });
      repairBtn.addEventListener("click", () => {
        state.trustState = "Pending";
        state.fpVerifiedChecked = false;
        state.trustStatusNote = "已进入 Pending，须重新逐行核对 64 位指纹后方可信任。";
        cb.rerender();
      });
      mainCardChildren.push(el("div", { className: "button-row" }, [repairBtn]));
    } else {
      const startBtn = el("button", {
        className: "btn btn--primary",
        attrs: { type: "button" },
        text: "发起配对并核对指纹",
      });
      startBtn.addEventListener("click", () => {
        state.trustState = "Pending";
        state.fpVerifiedChecked = false;
        cb.rerender();
      });
      mainCardChildren.push(el("div", { className: "button-row" }, [startBtn]));
    }
  }

  if (state.trustStatusNote) {
    mainCardChildren.push(el("div", { className: "note-box", text: state.trustStatusNote }));
  }

  return el("section", { className: "view-section", attrs: { "data-view": "trust" } }, [
    buildSectionHeader(
      "四态信任配对与完整指纹核验",
      "严格保留 trust_pins.json 四态 fail-closed 语义；64 位小写 hex DER SHA-256 指纹绝不截断。",
      [corruptToggle],
    ),
    corruptBanner,
    stateSwitcher,
    el(
      "div",
      {
        className: `card trust-card${isMismatch ? " is-mismatch" : ""}`,
        attrs: { "data-trust-state": state.trustState },
      },
      mainCardChildren,
    ),
  ]);
}

// =========================================================================
// View 4: Web 门户 (LAB-V4)
// =========================================================================

export function renderWebView(state: LabState, cb: ViewCallbacks): HTMLElement {
  const buildPinSnapshot = (): PinState => ({
    digits: [...state.pinDigits],
    failedAttempts: state.pinAttemptsUsed,
    lockedUntilMs: state.pinLockedUntilMs,
    lockNonce: state.pinShakeNonce,
    lastError:
      state.pinLockedUntilMs !== null && performance.now() < state.pinLockedUntilMs
        ? "locked"
        : state.pinMessageKind === "error"
          ? "wrong_pin"
          : null,
    verified: state.pinMessageKind === "success",
  });
  const syncPinSnapshot = (next: PinState): void => {
    state.pinDigits = [...next.digits];
    state.pinAttemptsUsed = next.failedAttempts;
    state.pinLockedUntilMs = next.lockedUntilMs;
    state.pinShakeNonce = next.lockNonce;
  };
  const nowRenderMs = performance.now();
  const initialPinSnapshot = buildPinSnapshot();
  const isLocked = isPinLocked(initialPinSnapshot, nowRenderMs);
  const remainingMs =
    isLocked && state.pinLockedUntilMs !== null
      ? Math.max(0, state.pinLockedUntilMs - nowRenderMs)
      : 0;
  const remainingSec = getPinRemainingSeconds(initialPinSnapshot, nowRenderMs);

  const httpActiveBanner = state.httpCompatEnabled
    ? el("div", { className: "card alert-card alert-card--danger", attrs: { role: "alert" } }, [
        el("div", { className: "inline-banner" }, [
          createIcon("unlock", 18),
          el("div", { className: "inline-banner-body" }, [
            el("strong", { text: "当前处于明文 HTTP 兼容模式（无加密、不防篡改）" }),
            el("span", {
              className: "inline-banner-sub",
              text: "非 Secure Context：PIN 与文件字节流明文可见，存在中间人风险。传输结束请立即关闭。",
            }),
          ]),
          (() => {
            const turnOff = el("button", {
              className: "btn btn--primary btn--sm",
              attrs: { type: "button" },
              text: "立即关闭并切回 HTTPS",
            });
            turnOff.addEventListener("click", () => {
              state.httpCompatEnabled = false;
              showToast("已切回默认 HTTPS 自签安全模式", "success");
              cb.rerender();
            });
            return turnOff;
          })(),
        ]),
      ])
    : null;

  // Dual-semicircle zero-paint countdown ring
  const rightArc = el("div", { className: "ring-arc" });
  const leftArc = el("div", { className: "ring-arc" });
  const ringSecEl = el("span", {
    className: "ring-label mono-num",
    attrs: { id: "pin-lock-seconds" },
    text: `${remainingSec}s`,
  });
  const ringWrap = el("div", { className: "countdown-ring", attrs: { id: "pin-countdown-ring" } }, [
    el("div", { className: "ring-track" }),
    el("div", { className: "ring-half ring-half--right" }, [rightArc]),
    el("div", { className: "ring-half ring-half--left" }, [leftArc]),
    ringSecEl,
  ]);
  applyCountdownRingAngles(rightArc, leftArc, isLocked ? remainingMs / PIN_LOCK_MS : 1);

  const shouldPlayPinShake =
    isLocked &&
    state.pinShakeNonce > 0 &&
    state.pinShakePlayedForNonce !== state.pinShakeNonce;
  const pinGroup = el("div", {
    className: `pin-group${shouldPlayPinShake ? " is-locked-shake" : ""}`,
    attrs: { role: "group", "aria-label": "6 位一次性 PIN 输入" },
  });
  if (shouldPlayPinShake) {
    state.pinShakePlayedForNonce = state.pinShakeNonce;
    pinGroup.addEventListener(
      "animationend",
      () => {
        pinGroup.classList.remove("is-locked-shake");
      },
      { once: true },
    );
  }

  const pinInputs: HTMLInputElement[] = [];

  const handlePinFailure = (count: number): void => {
    const nowMs = performance.now();
    const preservedDigits = [...state.pinDigits];
    let current: PinState = {
      ...buildPinSnapshot(),
      digits: Array.from({ length: PIN_LENGTH }, () => "0"),
    };
    const steps = Math.max(1, count);
    for (let s = 0; s < steps; s += 1) {
      if (isPinLocked(current, nowMs)) {
        break;
      }
      current = submitPinAttempt(current, "999999", nowMs).state;
    }
    syncPinSnapshot(current);
    if (current.lastError === "locked") {
      state.pinUnlockWallTime = formatUnlockWallTime(PIN_LOCK_MS);
      state.pinMessage = `连续错误 ${PIN_MAX_ATTEMPTS} 次，已锁定 60 秒并作废当前令牌（${state.pinUnlockWallTime} 可重试）`;
      state.pinMessageKind = "error";
    } else {
      state.pinDigits = preservedDigits;
      const left = PIN_MAX_ATTEMPTS - state.pinAttemptsUsed;
      state.pinMessage = `PIN 不正确，还可以尝试 ${left} 次`;
      state.pinMessageKind = "error";
    }
    cb.rerender();
    cb.syncCountdownTick();
  };

  const verifyPin = (): void => {
    const nowMs = performance.now();
    const res = submitPinAttempt(buildPinSnapshot(), DEMO_WEB_PIN, nowMs);
    if (res.state.lastError === "locked" && isLocked) {
      return;
    }
    syncPinSnapshot(res.state);
    if (res.state.lastError === "invalid_format") {
      state.pinMessage = "请输入完整 6 位数字 PIN";
      state.pinMessageKind = "error";
      cb.rerender();
      return;
    }
    if (res.state.verified) {
      state.pinMessage = "PIN 验证通过（演示）。请记住浏览器端传输中断后暂不支持断点续传（≤500ms 清理 .part）。";
      state.pinMessageKind = "success";
      showToast("Web 门户 PIN 验证通过", "success");
      cb.rerender();
    } else if (res.state.lastError === "locked") {
      state.pinUnlockWallTime = formatUnlockWallTime(PIN_LOCK_MS);
      state.pinMessage = `连续错误 ${PIN_MAX_ATTEMPTS} 次，已锁定 60 秒并作废当前令牌（${state.pinUnlockWallTime} 可重试）`;
      state.pinMessageKind = "error";
      cb.rerender();
      cb.syncCountdownTick();
    } else {
      const left = PIN_MAX_ATTEMPTS - state.pinAttemptsUsed;
      state.pinMessage = `PIN 不正确，还可以尝试 ${left} 次`;
      state.pinMessageKind = "error";
      cb.rerender();
      cb.syncCountdownTick();
    }
  };

  for (let i = 0; i < PIN_LENGTH; i += 1) {
    const input = el("input", {
      className: `pin-cell mono-num${state.pinMessageKind === "error" ? " is-error" : ""}`,
      attrs: {
        type: "text",
        inputmode: "numeric",
        pattern: "[0-9]*",
        maxlength: 1,
        autocomplete: "one-time-code",
        "aria-label": `PIN 第 ${i + 1} 位，共 ${PIN_LENGTH} 位`,
        "data-pin-index": i,
        disabled: isLocked,
        "aria-disabled": isLocked ? "true" : "false",
      },
    });
    input.value = state.pinDigits[i] ?? "";
    pinInputs.push(input);

    input.addEventListener("paste", (ev) => {
      if (isLocked) {
        return;
      }
      const raw = ev.clipboardData ? ev.clipboardData.getData("text") : "";
      const prev = buildPinSnapshot();
      const pasted = applyPinPaste(prev, 0, raw, performance.now());
      if (pasted.state === prev) {
        return;
      }
      ev.preventDefault();
      syncPinSnapshot(pasted.state);
      for (let k = 0; k < PIN_LENGTH; k += 1) {
        const cell = pinInputs[k];
        if (cell) {
          cell.value = pasted.state.digits[k] ?? "";
        }
      }
      pinInputs[pasted.focusIndex]?.focus();
    });

    input.addEventListener("compositionstart", () => {
      cb.pinImeGuard.onCompositionStart();
    });
    input.addEventListener("compositionend", () => {
      cb.pinImeGuard.onCompositionEnd();
    });
    input.addEventListener("blur", () => {
      cb.pinImeGuard.onBlur();
    });

    input.addEventListener("input", (ev) => {
      if (isLocked) {
        return;
      }
      if (cb.pinImeGuard.isComposing() || (ev instanceof InputEvent && ev.isComposing)) {
        return;
      }
      const res = applyPinDigit(buildPinSnapshot(), i, input.value, performance.now());
      syncPinSnapshot(res.state);
      for (let k = 0; k < PIN_LENGTH; k += 1) {
        const cell = pinInputs[k];
        if (cell) {
          cell.value = res.state.digits[k] ?? "";
        }
      }
      if (res.focusIndex !== i) {
        pinInputs[res.focusIndex]?.focus();
      }
    });

    input.addEventListener("keydown", (ev) => {
      const imeCheck = cb.pinImeGuard.evaluateKeydown({
        key: ev.key,
        isComposing: ev.isComposing,
        keyCode: ev.keyCode,
      });
      if (imeCheck.blocked) {
        return;
      }
      if (ev.key === "Backspace" && !input.value && i > 0) {
        ev.preventDefault();
        const res = applyPinBackspace(buildPinSnapshot(), i, performance.now());
        syncPinSnapshot(res.state);
        for (let k = 0; k < PIN_LENGTH; k += 1) {
          const cell = pinInputs[k];
          if (cell) {
            cell.value = res.state.digits[k] ?? "";
          }
        }
        pinInputs[res.focusIndex]?.focus();
      } else if (ev.key === "ArrowLeft" && i > 0) {
        ev.preventDefault();
        pinInputs[i - 1]?.focus();
      } else if (ev.key === "ArrowRight" && i < 5) {
        ev.preventDefault();
        pinInputs[i + 1]?.focus();
      } else if (ev.key === "Enter") {
        ev.preventDefault();
        verifyPin();
      }
    });

    pinGroup.appendChild(input);
  }

  const submitBtn = el("button", {
    className: "btn btn--primary btn--touch-full",
    attrs: {
      type: "button",
      disabled: isLocked,
      "aria-disabled": isLocked ? "true" : "false",
    },
    text: "验证并连接",
  });
  submitBtn.addEventListener("click", verifyPin);

  const wrong1Btn = el("button", {
    className: "btn btn--secondary btn--sm",
    attrs: { type: "button", disabled: isLocked, "data-action": "pin-wrong-1" },
    text: "模拟输错 1 次",
  });
  wrong1Btn.addEventListener("click", () => handlePinFailure(1));

  const lock5Btn = el("button", {
    className: "btn btn--danger btn--sm",
    attrs: {
      type: "button",
      disabled: isLocked,
      "aria-disabled": isLocked ? "true" : "false",
      "data-action": "pin-lock-5",
    },
    text: "触发错 5 次锁定",
  });
  lock5Btn.addEventListener("click", () => handlePinFailure(5));

  const resetPinBtn = el("button", {
    className: "btn btn--ghost btn--sm",
    attrs: { type: "button" },
    text: "重置演示",
  });
  resetPinBtn.addEventListener("click", () => {
    state.pinAttemptsUsed = 0;
    state.pinLockedUntilMs = null;
    state.pinUnlockWallTime = "";
    state.pinDigits = ["", "", "", "", "", ""];
    state.pinMessage = "已重置：输入桌面端显示的 6 位一次性 PIN（演示 PIN：482910）";
    state.pinMessageKind = "neutral";
    state.pinShakeNonce = 0;
    state.pinShakePlayedForNonce = 0;
    cb.rerender();
  });

  const httpSwitchBtn = el(
    "button",
    {
      className: `btn ${state.httpCompatEnabled ? "btn--secondary" : "btn--danger-outline"} btn--sm`,
      attrs: {
        type: "button",
        "data-action": "open-http-dialog",
      },
    },
    [
      createIcon(state.httpCompatEnabled ? "lock" : "unlock", 14),
      el("span", { text: state.httpCompatEnabled ? "切回 HTTPS 安全模式" : "开启 HTTP 兼容档" }),
    ],
  );
  httpSwitchBtn.addEventListener("click", () => {
    if (state.httpCompatEnabled) {
      state.httpCompatEnabled = false;
      showToast("已关闭明文 HTTP，恢复 HTTPS 自签模式", "success");
      cb.rerender();
    } else {
      cb.openHttpDialog(httpSwitchBtn);
    }
  });

  return el("section", { className: "view-section", attrs: { "data-view": "web" } }, [
    buildSectionHeader(
      "局域网免安装 Web 门户",
      "默认运行在本地自签 HTTPS + 一次性 6 位 PIN；手机 390×844 下全触控热区 ≥44×44px。",
    ),
    httpActiveBanner,
    el("div", { className: "inline-banner inline-banner--accent" }, [
      createIcon("monitor", 18),
      el("div", { className: "inline-banner-body" }, [
        el("strong", { text: "本地桌面端即本次 Web 互传终点" }),
        el("span", {
          className: "inline-banner-sub",
          text: "浏览器 ↔ 本地桌面直连，不经任何公网服务器或中继；桌面端关闭即断开。",
        }),
      ]),
    ]),
    el("div", { className: "web-grid" }, [
      // Step 1: HTTPS Fingerprint Guide
      el("div", { className: "card web-card" }, [
        el("div", { className: "card-head" }, [
          el("h2", { className: "card-title", text: "第 1 步：核对 HTTPS 自签证书指纹" }),
          iconBadge(
            state.httpCompatEnabled ? "unlock" : "lock",
            state.httpCompatEnabled ? "HTTP 明文" : "HTTPS 自签",
            state.httpCompatEnabled ? "danger" : "direct",
          ),
        ]),
        buildFingerprintMatrix(FP_WEB_CERT_HEX, {
          idPrefix: "web-cert",
          label: "Web 门户 HTTPS 证书完整 64 位 SHA-256 指纹",
        }),
        el("div", { className: "button-row" }, [buildCopyFingerprintButton(FP_WEB_CERT_HEX)]),
        el("ol", { className: "guide-steps" }, [
          el("li", { text: "浏览器首次提示“非私密连接”属正常现象，证书仅由本机桌面端生成并绑定局域网 IP。" }),
          el("li", { text: "输入 PIN 前，打开地址栏“证书详情”逐行核对上方 64 位 DER SHA-256 指纹。" }),
          el("li", { text: "任意一位不符立即关闭页面，切勿输入 PIN 或上传文件；不支持查看指纹的浏览器标记为 Blocked。" }),
        ]),
        el("div", { className: "card-footer-sep" }, [
          el("span", {
            className: "helper-line",
            text: state.httpCompatEnabled
              ? "当前已临时启用明文 HTTP 兼容模式，传输结束后请立即切回 HTTPS："
              : "仅在无法使用 HTTPS 自签的老旧浏览器环境下作为降级选项：",
          }),
          httpSwitchBtn,
        ]),
      ]),

      // Step 2: 6-digit PIN + 60s Lockout
      el("div", { className: "card web-card" }, [
        el("div", { className: "card-head" }, [
          el("h2", { className: "card-title", text: "第 2 步：输入 6 位一次性 PIN" }),
          el("span", { className: "meta-chip mono-num", text: "演示：482910" }),
        ]),
        pinGroup,
        el(
          "p",
          {
            className: `pin-status-msg pin-status-msg--${state.pinMessageKind}`,
            attrs: { role: isLocked ? "alert" : "status", "aria-live": isLocked ? "assertive" : "polite" },
            text: state.pinMessage,
          },
        ),
        isLocked
          ? el("div", { className: "pin-lock-panel", attrs: { "data-pin-locked": "true" } }, [
              ringWrap,
              el("div", { className: "inline-banner-body" }, [
                el("strong", {
                  id: "pin-lock-copy",
                  text: `请在 ${remainingSec} 秒后重试（${state.pinUnlockWallTime} 可重试）`,
                }),
                el("span", {
                  className: "inline-banner-sub",
                  text: "当前会话令牌已作废轮换。锁态由后端权威时间戳维护，刷新页面不可绕过。",
                }),
              ]),
            ])
          : null,
        submitBtn,
        el("div", { className: "button-row" }, [wrong1Btn, lock5Btn, resetPinBtn]),
        el("p", {
          className: "helper-line",
          text: "支持直接粘贴 6 位数字（含 482-910 格式）、空框退格回跳与方向键切换。",
        }),
      ]),
    ]),
  ]);
}

// =========================================================================
// View 5: R3 诊断卡片 (LAB-V5)
// =========================================================================

export function renderDiagView(state: LabState, cb: ViewCallbacks): HTMLElement {
  const scenario = DIAG_SCENARIOS[state.diagScenario];
  const diagModel = buildR3Diagnostic(scenario.facts, scenario.unknowns);

  const switcher = el("div", {
    className: "segmented-strip",
    attrs: { role: "group", "aria-label": "切换 R3 诊断场景" },
  });
  for (const id of DIAG_ORDER) {
    const active = state.diagScenario === id;
    const sc = DIAG_SCENARIOS[id];
    const btn = el(
      "button",
      {
        className: `seg-btn${active ? " is-active" : ""}`,
        attrs: { type: "button", "aria-pressed": active ? "true" : "false", "data-diag-scenario": id },
        text: sc.label,
      },
    );
    btn.addEventListener("click", () => {
      state.diagScenario = id;
      state.diagSummaryNote = "";
      cb.rerender();
    });
    switcher.appendChild(btn);
  }

  const copyBtn = el(
    "button",
    { className: "btn btn--primary btn--sm", attrs: { type: "button" } },
    [createIcon("copy", 14), el("span", { text: "复制脱敏诊断摘要" })],
  );
  copyBtn.addEventListener("click", async () => {
    const summary = [
      `[GridYard-Next R3 脱敏诊断摘要]`,
      `场景: ${scenario.id} (${scenario.errorCode})`,
      `采样时间: ${scenario.timestamp}`,
      `探测边界: 速率 <=32 pkt/s, 超时 3000ms, 零公网包`,
      `已观测事实:`,
      ...diagModel.observedFacts.map((f) => `- ${f}`),
      `未知（无法从本地判定）:`,
      ...diagModel.unknownItems.map((u) => `- ${u}`),
    ].join("\n");
    const res = await copyTextSafely(summary);
    state.diagSummaryNote =
      res === "copied"
        ? "已复制脱敏诊断摘要（已自动剔除私钥、PIN、Session Token 与本地主目录绝对路径）。"
        : "当前浏览器限制剪贴板写入，已生成下方脱敏摘要供手动复制。";
    showToast(res === "copied" ? "已复制脱敏诊断摘要" : "剪贴板受限，请手动复制", res === "copied" ? "success" : "neutral");
    cb.rerender();
  });

  return el("section", { className: "view-section", attrs: { "data-view": "diag" } }, [
    buildSectionHeader(
      "R3 连接诊断（事实与未知严格分离）",
      `目标：${scenario.targetName} · 采样 ${scenario.timestamp} · 速率 ≤32 pkt/s · 单次超时 3000 ms · 零公网包`,
      [copyBtn],
    ),
    switcher,
    el("div", { className: "diag-grid", attrs: { "data-diag-id": scenario.id } }, [
      el("div", { className: "card diag-col diag-col--facts" }, [
        el("div", { className: "card-head" }, [
          el("h2", { className: "card-title" }, [
            createIcon("check", 16),
            el("span", { text: "已观测事实" }),
          ]),
          el("span", { className: "meta-chip mono-num", text: scenario.errorCode }),
        ]),
        el(
          "ul",
          { className: "diag-list" },
          diagModel.observedFacts.map((fact) => el("li", { text: fact })),
        ),
      ]),
      el("div", { className: "card diag-col diag-col--unknown" }, [
        el("div", { className: "card-head" }, [
          el("h2", { className: "card-title" }, [
            createIcon("info", 16),
            el("span", { text: "未知（无法从本地判定）" }),
          ]),
          iconBadge("info", "不猜测根因", "unknown"),
        ]),
        el(
          "ul",
          { className: "diag-list" },
          diagModel.unknownItems.map((item) => el("li", { text: item })),
        ),
        el("p", {
          className: "helper-line",
          text: "以上项目超出本机观测权限，GridYard-Next 如实保留未知，不会臆测或尝试绕过网络策略。",
        }),
      ]),
    ]),
    el("div", { className: "card" }, [
      el("h2", { className: "card-title", text: "安全可执行的下一步核查建议" }),
      el(
        "ol",
        { className: "guide-steps" },
        scenario.nextSteps.map((step) => el("li", { text: step })),
      ),
      state.diagSummaryNote ? el("div", { className: "note-box", text: state.diagSummaryNote }) : null,
    ]),
  ]);
}

// =========================================================================
// View 6: 设置、数据隔离与 IME 防误发测试 (LAB-V6)
// =========================================================================

export function renderSettingsView(state: LabState, cb: ViewCallbacks): HTMLElement {
  // Appearance buttons
  const makeChoiceBtn = (label: string, active: boolean, onClick: () => void): HTMLButtonElement => {
    const b = el("button", {
      className: `seg-btn${active ? " is-active" : ""}`,
      attrs: { type: "button", "aria-pressed": active ? "true" : "false" },
      text: label,
    });
    b.addEventListener("click", onClick);
    return b;
  };

  const materialOptions: readonly { readonly id: MaterialTier; readonly label: string }[] = [
    { id: "glass", label: "玻璃（Tier A）" },
    { id: "balanced", label: "均衡（Tier B）" },
    { id: "solid", label: "实色（Tier C）" },
  ];

  const diskOptions: readonly { readonly id: DiskStateId; readonly label: string; readonly space: string; readonly badge: string; readonly tone: string }[] = [
    { id: "atomic-ok", label: "正常本地盘", space: "184.6 GiB 可用", badge: "支持原子无覆盖发布", tone: "success" },
    { id: "low-space", label: "空间紧张", space: "1.8 GiB 可用（低于推荐余量）", badge: "支持原子发布 · 余量偏低", tone: "warning" },
    { id: "unsupported-fs", label: "网络挂载/受限 FS", space: "420.0 GiB 可用", badge: "DiskPublishUnsupportedFs", tone: "danger" },
  ];
  const curDisk = diskOptions.find((d) => d.id === state.diskState) ?? diskOptions[0];

  const policyOptions: readonly { readonly id: EgressPolicy; readonly label: string }[] = [
    { id: "block", label: "阻止（默认严格）" },
    { id: "prompt", label: "连接前询问" },
    { id: "allow-marked", label: "允许试用（仍标“留域未知”）" },
  ];

  // IME Test box
  const imeInput = el("input", {
    id: "settings-ime-input",
    className: "input",
    attrs: {
      type: "text",
      placeholder: "在此输入中文或点击下方模拟按钮测试 IME 防误发守卫…",
      "data-testid": "ime-test-input",
    },
  });
  const imeLogContainer = el("div", { className: "ime-log-list", attrs: { role: "log", "aria-label": "IME 守卫判定日志" } });
  const pushImeLog = (action: string, blocked: boolean, detail: string): void => {
    state.settingsImeLogs.unshift({
      id: state.nextLogId++,
      time: nowTimeLabel(),
      action,
      blocked,
      detail,
    });
    if (state.settingsImeLogs.length > 5) {
      state.settingsImeLogs.pop();
    }
    renderImeLogList();
  };
  const renderImeLogList = (): void => {
    imeLogContainer.textContent = "";
    if (state.settingsImeLogs.length === 0) {
      imeLogContainer.appendChild(
        el("p", {
          className: "helper-line mono-num",
          text: "判定公式：composing || event.isComposing || event.keyCode === 229 || (now - lastCompositionEndMs < 80)",
        }),
      );
      return;
    }
    for (const entry of state.settingsImeLogs) {
      imeLogContainer.appendChild(
        el("div", { className: `ime-log-row${entry.blocked ? " is-blocked" : " is-allowed"}` }, [
          iconBadge(entry.blocked ? "shield-check" : "send", entry.blocked ? "已拦截" : "已放行", entry.blocked ? "warning" : "success"),
          el("span", { className: "mono-num", text: `${entry.time} · ${entry.action} — ${entry.detail}` }),
        ]),
      );
    }
  };
  renderImeLogList();

  imeInput.addEventListener("compositionstart", () => {
    cb.settingsImeGuard.onCompositionStart();
    pushImeLog("compositionstart", true, "进入预编辑态，composing = true");
  });
  imeInput.addEventListener("compositionend", () => {
    cb.settingsImeGuard.onCompositionEnd();
    pushImeLog("compositionend", true, "退出预编辑，启动 80ms 保护窗");
  });
  imeInput.addEventListener("blur", () => {
    cb.settingsImeGuard.onBlur();
  });
  imeInput.addEventListener("keydown", (ev) => {
    if (ev.key !== "Enter" && ev.key !== "Escape") {
      return;
    }
    const res = cb.settingsImeGuard.evaluateKeydown({
      key: ev.key,
      isComposing: ev.isComposing,
      keyCode: ev.keyCode,
    });
    pushImeLog(`keydown(${ev.key})`, res.blocked, res.reason);
  });

  const simStartBtn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "模拟 compositionstart" });
  simStartBtn.addEventListener("click", () => {
    cb.settingsImeGuard.triggerSimulatedStart();
    const res = cb.settingsImeGuard.evaluateKeydown({ key: "Enter", isComposing: true, keyCode: 229 });
    pushImeLog("模拟预编辑回车", res.blocked, res.reason);
  });
  const simEndBtn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "模拟 compositionend + 80ms 窗" });
  simEndBtn.addEventListener("click", () => {
    cb.settingsImeGuard.triggerSimulatedEnd();
    const res = cb.settingsImeGuard.evaluateKeydown({ key: "Enter", isComposing: false, keyCode: 13 });
    pushImeLog("模拟上屏瞬间回车", res.blocked, res.reason);
  });
  const sim229Btn = el("button", { className: "btn btn--secondary btn--sm", attrs: { type: "button" }, text: "模拟 keyCode 229 Enter" });
  sim229Btn.addEventListener("click", () => {
    cb.settingsImeGuard.onBlur();
    const res = cb.settingsImeGuard.evaluateKeydown({ key: "Enter", isComposing: false, keyCode: 229 });
    pushImeLog("模拟 keyCode 229", res.blocked, res.reason);
  });

  return el("section", { className: "view-section", attrs: { "data-view": "settings" } }, [
    buildSectionHeader(
      "设置、数据隔离与 IME 防误发",
      "集中管理外观/材质/动效降级、本地接收目录原子发布检测、信任库物理隔离与输入法保护验证。",
    ),

    el("div", { className: "settings-grid" }, [
      // Appearance / Material / Motion
      el("div", { className: "card" }, [
        el("h2", { className: "card-title", text: "外观、材质与无障碍" }),
        el("div", { className: "setting-row" }, [
          el("span", { className: "setting-label", text: "外观主题" }),
          el("div", { className: "segmented-inline" }, [
            makeChoiceBtn("跟随系统", state.appearancePref === "system", () => {
              state.appearancePref = "system";
              state.theme = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
              cb.applyRootAttrs();
              cb.rerender();
            }),
            makeChoiceBtn("浅色", state.appearancePref === "light", () => {
              state.appearancePref = "light";
              state.theme = "light";
              cb.applyRootAttrs();
              cb.rerender();
            }),
            makeChoiceBtn("深色", state.appearancePref === "dark", () => {
              state.appearancePref = "dark";
              state.theme = "dark";
              cb.applyRootAttrs();
              cb.rerender();
            }),
          ]),
        ]),
        el("div", { className: "setting-row" }, [
          el("span", { className: "setting-label", text: "材质模式" }),
          el(
            "div",
            { className: "segmented-inline" },
            materialOptions.map((m) =>
              makeChoiceBtn(m.label, state.material === m.id, () => {
                state.material = m.id;
                cb.applyRootAttrs();
                cb.rerender();
              }),
            ),
          ),
        ]),
        el("div", { className: "setting-row" }, [
          el("span", { className: "setting-label", text: "动态效果" }),
          el("div", { className: "segmented-inline" }, [
            makeChoiceBtn("自动（跟随系统）", !state.reducedMotion, () => {
              state.reducedMotion = false;
              cb.applyRootAttrs();
              cb.rerender();
            }),
            makeChoiceBtn("减少动态效果", state.reducedMotion, () => {
              state.reducedMotion = true;
              cb.applyRootAttrs();
              cb.rerender();
            }),
          ]),
        ]),
        el("div", { className: "setting-row" }, [
          el("span", { className: "setting-label", text: "对比度" }),
          el("div", { className: "segmented-inline" }, [
            makeChoiceBtn("标准", !state.highContrast, () => {
              state.highContrast = false;
              cb.applyRootAttrs();
              cb.rerender();
            }),
            makeChoiceBtn("增强对比度", state.highContrast, () => {
              state.highContrast = true;
              cb.applyRootAttrs();
              cb.rerender();
            }),
          ]),
        ]),
      ]),

      // Receive directory & quota
      el("div", { className: "card" }, [
        el("h2", { className: "card-title", text: "接收目录与原子写入探测" }),
        el(
          "div",
          { className: "segmented-inline" },
          diskOptions.map((d) =>
            makeChoiceBtn(d.label, state.diskState === d.id, () => {
              state.diskState = d.id;
              cb.rerender();
            }),
          ),
        ),
        curDisk
          ? el("div", { className: "disk-status-box" }, [
              el("div", { className: "queue-row-head" }, [
                el("span", { className: "mono-num setting-value", text: curDisk.space }),
                iconBadge(
                  curDisk.tone === "success" ? "check" : curDisk.tone === "warning" ? "alert" : "shield-alert",
                  curDisk.badge,
                  curDisk.tone,
                ),
              ]),
              el("p", {
                className: "helper-line",
                text: "目录：本地接收文件夹 · 断点续传暂存配额 10 GiB / 过期 24h 按 LRU 清理。",
              }),
            ])
          : null,
        el("div", { className: "setting-row" }, [
          el("span", { className: "setting-label", text: "未知留域路径策略" }),
          el(
            "div",
            { className: "segmented-inline" },
            policyOptions.map((p) =>
              makeChoiceBtn(p.label, state.egressPolicy === p.id, () => {
                state.egressPolicy = p.id;
                cb.rerender();
              }),
            ),
          ),
        ]),
      ]),
    ]),

    // Physical data isolation diagram + Backup notice
    el("div", { className: "card" }, [
      el("h2", { className: "card-title", text: "数据物理隔离与业务备份边界" }),
      el("div", { className: "isolation-grid" }, [
        el("div", { className: "iso-card" }, [
          el("div", { className: "iso-head" }, [
            createIcon("database", 18),
            el("strong", { text: "SQLite 历史库（可导出）" }),
          ]),
          el("p", {
            className: "body-copy",
            text: "存储聊天与传输历史（WAL + FIFO 单写 Actor）。损坏时可单独重建或降级，不影响已配对设备的安全收发。",
          }),
        ]),
        el("div", { className: "iso-card iso-card--isolated" }, [
          el("div", { className: "iso-head" }, [
            createIcon("key", 18),
            el("strong", { text: "信任库与本机密钥（物理隔离 · 不导出）" }),
          ]),
          el("p", {
            className: "body-copy",
            text: "trust_pins.json（原子写 + 严格四态 fail-closed）与系统钥匙串中的 Ed25519 私钥，与历史库完全分离。",
          }),
        ]),
      ]),
      el("div", { className: "inline-banner inline-banner--warning" }, [
        createIcon("alert", 18),
        el("div", { className: "inline-banner-body" }, [
          el("strong", { text: "业务备份导出不包含本机私钥、身份密钥与信任库（trust_pins.json）。" }),
          el("span", {
            className: "inline-banner-sub",
            text: "在新设备导入历史备份后，所有设备须重新核验完整 64 位 SHA-256 指纹并配对。",
          }),
        ]),
      ]),
    ]),

    // IME Guard Test Card
    el("div", { className: "card" }, [
      el("h2", { className: "card-title", text: "中文输入法（fcitx5 / IBus）防误发测试" }),
      imeInput,
      el("div", { className: "button-row" }, [simStartBtn, simEndBtn, sim229Btn]),
      imeLogContainer,
    ]),

    el("div", { className: "card license-card" }, [
      el("p", {
        className: "helper-line",
        text: "断外网纯内网可用；零公网控制面、零 STUN、零公网中继、零外部 DNS、零遥测。原创源码遵循 MIT OR Apache-2.0 双许可。",
      }),
    ]),
  ]);
}

// =========================================================================
// Global Modals & Overlays
// =========================================================================

export function renderHttpRiskDialog(state: LabState, cb: ViewCallbacks): HTMLElement {
  const backdrop = el("div", {
    className: "modal-backdrop",
    attrs: {
      "data-open": state.httpDialogOpen ? "true" : "false",
      "data-dialog-id": "http-risk-backdrop",
      hidden: !state.httpDialogOpen,
    },
  });
  // Clicking backdrop MUST NOT close or confirm HTTP risk dialog!
  backdrop.addEventListener("click", (ev) => {
    if (ev.target === backdrop) {
      if (cb.tryBackdropCloseModal()) {
        cb.closeHttpDialog();
      } else {
        showToast("请显式选择“保持 HTTPS 安全模式”或勾选风险后确认");
      }
    }
  });

  const safeBtn = el("button", {
    className: "btn btn--primary",
    attrs: {
      type: "button",
      "data-initial-focus": "true",
      "data-action": "http-stay-safe",
    },
    text: "保持 HTTPS 安全模式",
  });
  safeBtn.addEventListener("click", () => {
    cb.closeHttpDialog();
  });

  const riskCheckId = "http-risk-checkbox";
  const checkbox = el("input", {
    id: riskCheckId,
    className: "check-input",
    attrs: { type: "checkbox", "data-testid": "http-risk-checkbox" },
  });
  checkbox.checked = state.httpRiskChecked;

  const confirmBtn = el("button", {
    className: "btn btn--danger",
    attrs: {
      type: "button",
      disabled: !state.httpRiskChecked,
      "aria-disabled": !state.httpRiskChecked ? "true" : "false",
      "data-testid": "http-confirm-danger-btn",
    },
    text: "确认开启明文 HTTP",
  });

  checkbox.addEventListener("change", () => {
    state.httpRiskChecked = checkbox.checked;
    confirmBtn.disabled = !checkbox.checked;
    confirmBtn.setAttribute("aria-disabled", checkbox.checked ? "false" : "true");
  });

  confirmBtn.addEventListener("click", () => {
    if (!state.httpRiskChecked) {
      return;
    }
    state.httpCompatEnabled = true;
    cb.closeHttpDialog();
    showToast("已临时开启明文 HTTP 兼容模式（请注意顶部持续警告）");
  });

  const panel = el(
    "div",
    {
      className: "modal-panel modal-panel--danger",
      attrs: {
        role: "alertdialog",
        "aria-modal": "true",
        "aria-labelledby": "http-risk-title",
        "aria-describedby": "http-risk-desc",
        "data-open": state.httpDialogOpen ? "true" : "false",
      },
    },
    [
      el("div", { className: "modal-head" }, [
        createIcon("alert", 22, "modal-danger-icon"),
        el("h2", { id: "http-risk-title", className: "modal-title", text: "确认开启明文 HTTP 兼容档？" }),
      ]),
      el("div", { id: "http-risk-desc", className: "modal-risk-list" }, [
        el("p", { className: "risk-item", text: "1. 非 Secure Context：浏览器安全上下文失效，crypto.subtle 等安全能力不可用。" }),
        el("p", { className: "risk-item", text: "2. 无防篡改加密：PIN、文件字节流与消息在局域网内明文传输。" }),
        el("p", { className: "risk-item", text: "3. 中间人（MITM）与窃听风险：仅限可信近距离临时互传，传输结束后请立即关闭。" }),
      ]),
      el("label", { className: "check-row", attrs: { for: riskCheckId } }, [
        checkbox,
        el("span", { text: "我已了解上述明文传输与中间人风险，仅在可信近距离环境临时开启" }),
      ]),
      el("div", { className: "modal-actions" }, [safeBtn, confirmBtn]),
    ],
  );

  backdrop.appendChild(panel);
  return backdrop;
}

export function renderMismatchDialog(state: LabState, cb: ViewCallbacks): HTMLElement {
  const backdrop = el("div", {
    className: "modal-backdrop",
    attrs: {
      "data-open": state.mismatchDialogOpen ? "true" : "false",
      hidden: !state.mismatchDialogOpen,
    },
  });
  backdrop.addEventListener("click", (ev) => {
    if (ev.target === backdrop) {
      if (cb.tryBackdropCloseModal()) {
        cb.closeMismatchDialog();
      } else {
        showToast("请显式选择“保持锁定”或确认吊销重配");
      }
    }
  });

  const keepBtn = el("button", {
    className: "btn btn--primary",
    attrs: { type: "button", "data-initial-focus": "true" },
    text: "保持锁定",
  });
  keepBtn.addEventListener("click", () => cb.closeMismatchDialog());

  const checkId = "mismatch-confirm-checkbox";
  const checkbox = el("input", {
    id: checkId,
    className: "check-input",
    attrs: { type: "checkbox" },
  });
  checkbox.checked = state.mismatchConfirmChecked;

  const confirmBtn = el("button", {
    className: "btn btn--danger",
    attrs: {
      type: "button",
      disabled: !state.mismatchConfirmChecked,
      "aria-disabled": !state.mismatchConfirmChecked ? "true" : "false",
    },
    text: "解除锁定并转入已吊销（Revoked）",
  });
  checkbox.addEventListener("change", () => {
    state.mismatchConfirmChecked = checkbox.checked;
    confirmBtn.disabled = !checkbox.checked;
    confirmBtn.setAttribute("aria-disabled", checkbox.checked ? "false" : "true");
  });
  confirmBtn.addEventListener("click", () => {
    if (!state.mismatchConfirmChecked) {
      return;
    }
    state.trustState = "Revoked";
    state.trustStatusNote = "已解除 MismatchLocked 并落入 Revoked（严禁直通 Trusted）；如需恢复请重新配对并核对完整 64 位指纹。";
    cb.closeMismatchDialog();
    showToast("已转入已吊销（Revoked），请重新配对");
  });

  const panel = el(
    "div",
    {
      className: "modal-panel modal-panel--danger",
      attrs: {
        role: "alertdialog",
        "aria-modal": "true",
        "aria-labelledby": "mismatch-dialog-title",
        "data-open": state.mismatchDialogOpen ? "true" : "false",
      },
    },
    [
      el("div", { className: "modal-head" }, [
        createIcon("shield-alert", 22, "modal-danger-icon"),
        el("h2", { id: "mismatch-dialog-title", className: "modal-title", text: "解除指纹错配锁定并吊销重配" }),
      ]),
      el("p", {
        className: "body-copy",
        text: "解除锁定后设备将转入 Revoked（已吊销），不会直接恢复为 Trusted。必须重新发起配对并逐行核对 64 位指纹。",
      }),
      el("label", { className: "check-row", attrs: { for: checkId } }, [
        checkbox,
        el("span", { text: "我已通过可信带外方式核实对方设备身份变更原因" }),
      ]),
      el("div", { className: "modal-actions" }, [keepBtn, confirmBtn]),
    ],
  );

  backdrop.appendChild(panel);
  return backdrop;
}

export function renderDropOverlay(state: LabState, cb: ViewCallbacks): HTMLElement {
  const isBlocked = state.dropOverlayMode === "blocked";
  const targetName = isBlocked ? "教研归档机-03" : "实验室台式机-04";

  const modeBtn = el("button", {
    className: "btn btn--secondary btn--sm",
    attrs: { type: "button", "data-action": "toggle-drop-mode" },
    text: isBlocked ? "切换为合法投放目标" : "切换为禁止投放目标",
  });
  modeBtn.addEventListener("click", (ev) => {
    ev.stopPropagation();
    state.dropOverlayMode = isBlocked ? "valid" : "blocked";
    cb.rerender();
  });

  const closeBtn = el("button", {
    className: "btn btn--primary btn--sm",
    attrs: { type: "button", "data-action": "close-drop-overlay" },
    text: "关闭覆盖层（Esc）",
  });
  closeBtn.addEventListener("click", (ev) => {
    ev.stopPropagation();
    cb.closeDropOverlay();
  });

  const overlay = el(
    "div",
    {
      className: `drop-overlay${isBlocked ? " is-blocked" : ""}`,
      attrs: {
        "data-active": state.dropOverlayOpen ? "true" : "false",
        "data-drop-mode": state.dropOverlayMode,
        role: "dialog",
        "aria-label": "文件拖入覆盖层预览",
        hidden: !state.dropOverlayOpen,
      },
    },
    [
      el("div", { className: "drop-frame" }, [
        el("div", { className: "drop-card" }, [
          createIcon(isBlocked ? "ban" : "upload", 34),
          el("h2", {
            className: "drop-title",
            text: isBlocked ? `无法投放至 ${targetName}` : `松开以准备发送至 ${targetName}`,
          }),
          el("p", {
            className: "drop-desc",
            text: isBlocked
              ? "信任状态已锁定（MismatchLocked）/ 当前无可达路径，已阻止文件投放。"
              : "不会自动修改原文件，且须对方确认接收后才会原子落盘（模拟 2 项文件）。",
          }),
          el("div", { className: "button-row drop-actions" }, [modeBtn, closeBtn]),
        ]),
      ]),
    ],
  );

  overlay.addEventListener("click", () => {
    cb.closeDropOverlay();
  });

  return overlay;
}
