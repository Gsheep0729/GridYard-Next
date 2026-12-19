// SPDX-License-Identifier: MIT OR Apache-2.0
// Entry point for GridYard-Next offline UI design system & motion lab.

import {
  closeModal,
  createModalState,
  openModal,
  type ModalState,
} from "./components/modal_sheet.js";
import { getPinRemainingSeconds, isPinLocked } from "./components/pin_input.js";
import { NAV_ITEMS, type MaterialTier, type ViewId } from "./data.js";
import {
  applyCountdownRingAngles,
  clearNode,
  clearTransientToasts,
  el,
  handleFocusTrapKeydown,
  showToast,
  syncToastView,
} from "./dom.js";
import { createIcon } from "./icons.js";
import {
  PIN_LOCK_MS,
  createImeGuard,
  createInitialState,
  type LabState,
} from "./state.js";
import {
  renderDiagView,
  renderDropOverlay,
  renderHttpRiskDialog,
  renderMismatchDialog,
  renderQueueView,
  renderRadarView,
  renderSettingsView,
  renderTrustView,
  renderWebView,
  type ViewCallbacks,
} from "./views.js";

const MATERIAL_ORDER: readonly MaterialTier[] = ["glass", "balanced", "solid"];
const MATERIAL_LABELS: Readonly<Record<MaterialTier, string>> = {
  glass: "玻璃",
  balanced: "均衡",
  solid: "实色",
};

const state: LabState = createInitialState();
const radarImeGuard = createImeGuard();
const settingsImeGuard = createImeGuard();
const pinImeGuard = createImeGuard();

let lastTriggerEl: HTMLElement | null = null;
let modalState: ModalState = createModalState();
let countdownTimerId: number | null = null;
let tabEnterPending = false;
let tabEnterTimerId: number | null = null;
let lastRenderedView: ViewId = state.activeView;
let wasNarrowViewport = false;

const H_SCROLL_SELECTOR = ".nav-tablist, .topbar-controls, .segmented-strip, .segmented-inline";

function isMotionAllowed(): boolean {
  return !state.reducedMotion && !window.matchMedia("(prefers-reduced-motion: reduce)").matches;
}

function getViewportLabel(): string {
  if (state.viewport === "mobile") {
    return "模拟 390";
  }
  const w = Math.round(window.innerWidth);
  return w <= 760 ? `当前 ${w}px` : `桌面 ${w}`;
}

function isNarrowViewport(): boolean {
  return state.viewport === "mobile" || window.innerWidth <= 760;
}

function syncHorizontalScrollHints(container: HTMLElement): void {
  const maxScroll = Math.max(0, container.scrollWidth - container.clientWidth);
  const hasLeft = maxScroll > 2 && container.scrollLeft > 2;
  const hasRight = maxScroll > 2 && container.scrollLeft < maxScroll - 2;
  container.setAttribute("data-scroll-left", hasLeft ? "true" : "false");
  container.setAttribute("data-scroll-right", hasRight ? "true" : "false");
}

function syncAllHorizontalScrollHints(): void {
  for (const node of document.querySelectorAll(H_SCROLL_SELECTOR)) {
    if (node instanceof HTMLElement) {
      syncHorizontalScrollHints(node);
    }
  }
}

function bindHorizontalScrollStrip(container: HTMLElement): void {
  container.addEventListener(
    "scroll",
    () => {
      syncHorizontalScrollHints(container);
    },
    { passive: true },
  );
  container.addEventListener("focusin", (ev) => {
    if (!isNarrowViewport() || !(ev.target instanceof HTMLElement)) {
      return;
    }
    const maxScroll = container.scrollWidth - container.clientWidth;
    if (maxScroll <= 2) {
      return;
    }
    const cRect = container.getBoundingClientRect();
    const tRect = ev.target.getBoundingClientRect();
    const fadeMargin = 24;
    if (tRect.left < cRect.left + fadeMargin || tRect.right > cRect.right - fadeMargin) {
      if (typeof ev.target.scrollIntoView === "function") {
        ev.target.scrollIntoView({
          behavior: isMotionAllowed() ? "smooth" : "auto",
          block: "nearest",
          inline: "center",
        });
      }
    }
  });
  syncHorizontalScrollHints(container);
}

function centerActiveNavTab(behavior?: ScrollBehavior): void {
  if (!isNarrowViewport()) {
    return;
  }
  const activeTab = document.querySelector(".nav-tablist .nav-tab.is-selected");
  if (activeTab instanceof HTMLElement && typeof activeTab.scrollIntoView === "function") {
    activeTab.scrollIntoView({
      behavior: behavior ?? (isMotionAllowed() ? "smooth" : "auto"),
      block: "nearest",
      inline: "center",
    });
    window.requestAnimationFrame(syncAllHorizontalScrollHints);
  }
}

function centerActiveSegmentButtons(behavior: ScrollBehavior = "auto"): void {
  if (!isNarrowViewport()) {
    return;
  }
  const fadeMargin = 24;
  for (const strip of document.querySelectorAll(".segmented-strip, .segmented-inline")) {
    if (!(strip instanceof HTMLElement)) {
      continue;
    }
    const maxScroll = Math.max(0, strip.scrollWidth - strip.clientWidth);
    if (maxScroll <= 2) {
      continue;
    }
    const activeBtn = strip.querySelector(".seg-btn.is-active");
    if (!(activeBtn instanceof HTMLElement)) {
      continue;
    }
    const sRect = strip.getBoundingClientRect();
    const bRect = activeBtn.getBoundingClientRect();
    if (sRect.width === 0 || bRect.width === 0) {
      continue;
    }
    const clippedLeft = bRect.left < sRect.left + fadeMargin;
    const clippedRight = bRect.right > sRect.right - fadeMargin;
    if (!clippedLeft && !clippedRight) {
      continue;
    }
    const delta = bRect.left - sRect.left - (sRect.width - bRect.width) / 2;
    const targetLeft = Math.max(0, Math.min(maxScroll, strip.scrollLeft + delta));
    if (Math.abs(targetLeft - strip.scrollLeft) > 1) {
      if (behavior === "auto" || typeof strip.scrollTo !== "function") {
        strip.scrollLeft = targetLeft;
      } else {
        strip.scrollTo({ left: targetLeft, behavior });
      }
      syncHorizontalScrollHints(strip);
    }
  }
}

function applyRootAttrs(): void {
  const root = document.documentElement;
  root.setAttribute("data-theme", state.theme);
  root.setAttribute("data-material", state.material);
  root.setAttribute("data-reduced-motion", state.reducedMotion ? "true" : "false");
  root.setAttribute("data-viewport", state.viewport);
  if (state.highContrast) {
    root.setAttribute("data-contrast", "more");
  } else {
    root.removeAttribute("data-contrast");
  }
}

function stopCountdownTimer(): void {
  if (countdownTimerId !== null) {
    window.clearInterval(countdownTimerId);
    countdownTimerId = null;
  }
}

function syncCountdownTick(): void {
  if (state.pinLockedUntilMs === null) {
    stopCountdownTimer();
    return;
  }
  const nowMs = performance.now();
  const pinSnapshot = {
    digits: state.pinDigits,
    failedAttempts: state.pinAttemptsUsed,
    lockedUntilMs: state.pinLockedUntilMs,
    lockNonce: state.pinShakeNonce,
    lastError: "locked" as const,
    verified: false,
  };
  if (!isPinLocked(pinSnapshot, nowMs)) {
    state.pinLockedUntilMs = null;
    state.pinAttemptsUsed = 0;
    state.pinUnlockWallTime = "";
    state.pinMessage = "锁定已到期，请在桌面端查看新生成的 6 位 PIN 后重新输入。";
    state.pinMessageKind = "neutral";
    stopCountdownTimer();
    rerender();
    return;
  }
  const remainingMs = Math.max(0, state.pinLockedUntilMs - nowMs);
  const sec = getPinRemainingSeconds(pinSnapshot, nowMs);
  const ring = document.getElementById("pin-countdown-ring");
  const secEl = document.getElementById("pin-lock-seconds");
  const copyEl = document.getElementById("pin-lock-copy");
  if (secEl) {
    secEl.textContent = `${sec}s`;
  }
  if (copyEl) {
    copyEl.textContent = `请在 ${sec} 秒后重试（${state.pinUnlockWallTime} 可重试）`;
  }
  if (ring) {
    const arcs = ring.querySelectorAll(".ring-arc");
    const rightArc = arcs[0];
    const leftArc = arcs[1];
    if (rightArc instanceof HTMLElement && leftArc instanceof HTMLElement) {
      applyCountdownRingAngles(rightArc, leftArc, remainingMs / PIN_LOCK_MS);
    }
  }
  if (countdownTimerId === null) {
    countdownTimerId = window.setInterval(syncCountdownTick, 250);
  }
}

function restoreFocusAfterModal(): void {
  const elToFocus = lastTriggerEl;
  lastTriggerEl = null;
  if (elToFocus && elToFocus.isConnected) {
    elToFocus.focus();
  }
}

const callbacks: ViewCallbacks = {
  rerender,
  applyRootAttrs,
  switchView(view: ViewId, focusTab = false): void {
    const changed = state.activeView !== view;
    syncToastView(view);
    clearTransientToasts();
    state.activeView = view;
    if (tabEnterTimerId !== null) {
      window.clearTimeout(tabEnterTimerId);
      tabEnterTimerId = null;
    }
    tabEnterPending = changed && isMotionAllowed();
    rerender();
    const activeTab = document.querySelector(`[data-nav-tab="${view}"]`);
    if (activeTab instanceof HTMLElement) {
      if (isNarrowViewport() && typeof activeTab.scrollIntoView === "function") {
        activeTab.scrollIntoView({
          behavior: isMotionAllowed() ? "smooth" : "auto",
          block: "nearest",
          inline: "center",
        });
        window.requestAnimationFrame(syncAllHorizontalScrollHints);
      }
      if (focusTab) {
        activeTab.focus({ preventScroll: isNarrowViewport() });
      }
    }
  },
  openHttpDialog(triggerEl: HTMLElement | null): void {
    lastTriggerEl = triggerEl;
    modalState = openModal(
      modalState,
      {
        modalId: "http-risk-dialog",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ["http-stay-safe", "http-risk-checkbox", "http-confirm-danger"],
        safeButtonId: "http-stay-safe",
        destructiveButtonId: "http-confirm-danger",
      },
      triggerEl?.id || null,
    );
    state.httpRiskChecked = false;
    state.httpDialogOpen = true;
    rerender();
    const openDialog = document.querySelector('[role="alertdialog"][data-open="true"]');
    const safeBtn = openDialog?.querySelector('[data-action="http-stay-safe"]');
    if (safeBtn instanceof HTMLElement) {
      safeBtn.focus();
    }
  },
  closeHttpDialog(): void {
    modalState = closeModal(modalState, "safe_action").state;
    clearTransientToasts();
    state.httpDialogOpen = false;
    state.httpRiskChecked = false;
    rerender();
    restoreFocusAfterModal();
  },
  openMismatchDialog(triggerEl: HTMLElement | null): void {
    lastTriggerEl = triggerEl;
    modalState = openModal(
      modalState,
      {
        modalId: "mismatch-dialog",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ["mismatch-keep-lock", "mismatch-confirm-checkbox", "mismatch-confirm-revoke"],
        safeButtonId: "mismatch-keep-lock",
        destructiveButtonId: "mismatch-confirm-revoke",
      },
      triggerEl?.id || null,
    );
    state.mismatchConfirmChecked = false;
    state.mismatchDialogOpen = true;
    rerender();
    const openDialog = document.querySelector('[role="alertdialog"][data-open="true"]');
    const keepBtn = openDialog?.querySelector('[data-initial-focus="true"]');
    if (keepBtn instanceof HTMLElement) {
      keepBtn.focus();
    }
  },
  closeMismatchDialog(): void {
    modalState = closeModal(modalState, "safe_action").state;
    clearTransientToasts();
    state.mismatchDialogOpen = false;
    state.mismatchConfirmChecked = false;
    rerender();
    restoreFocusAfterModal();
  },
  tryBackdropCloseModal(): boolean {
    const res = closeModal(modalState, "backdrop");
    modalState = res.state;
    return res.closed;
  },
  closeDropOverlay(): void {
    clearTransientToasts();
    state.dragDepth = 0;
    state.dropOverlayOpen = false;
    rerender();
  },
  syncCountdownTick,
  radarImeGuard,
  settingsImeGuard,
  pinImeGuard,
};

function buildTopbar(): HTMLElement {
  const themeBtn = el(
    "button",
    {
      className: "capsule-btn",
      attrs: {
        type: "button",
        "aria-pressed": state.theme === "dark" ? "true" : "false",
        "aria-label": state.theme === "dark" ? "切换到浅色主题" : "切换到深色主题",
        "data-action": "toggle-theme",
      },
    },
    [
      createIcon(state.theme === "dark" ? "sun" : "moon", 15),
      el("span", { text: state.theme === "dark" ? "浅色" : "深色" }),
    ],
  );
  themeBtn.addEventListener("click", () => {
    state.theme = state.theme === "dark" ? "light" : "dark";
    state.appearancePref = state.theme;
    applyRootAttrs();
    rerender();
  });

  const nextMaterial = (): MaterialTier => {
    const idx = MATERIAL_ORDER.indexOf(state.material);
    return MATERIAL_ORDER[(idx + 1) % MATERIAL_ORDER.length] ?? "glass";
  };

  const materialBtn = el(
    "button",
    {
      className: "capsule-btn",
      attrs: {
        type: "button",
        "aria-label": `切换材质模式（当前：${MATERIAL_LABELS[state.material]}）`,
        "data-action": "cycle-material",
      },
    },
    [createIcon("layers", 15), el("span", { text: `材质：${MATERIAL_LABELS[state.material]}` })],
  );
  materialBtn.addEventListener("click", () => {
    state.material = nextMaterial();
    applyRootAttrs();
    rerender();
  });

  const motionBtn = el(
    "button",
    {
      className: `capsule-btn${state.reducedMotion ? " is-active" : ""}`,
      attrs: {
        type: "button",
        "aria-pressed": state.reducedMotion ? "true" : "false",
        "data-action": "toggle-reduced-motion",
      },
    },
    [createIcon("motion", 15), el("span", { text: state.reducedMotion ? "动态：已减少" : "减少动态" })],
  );
  motionBtn.addEventListener("click", () => {
    state.reducedMotion = !state.reducedMotion;
    applyRootAttrs();
    rerender();
  });

  const viewportBtn = el(
    "button",
    {
      className: `capsule-btn${state.viewport === "mobile" ? " is-active" : ""}`,
      attrs: {
        type: "button",
        "aria-pressed": state.viewport === "mobile" ? "true" : "false",
        "data-action": "toggle-viewport",
      },
    },
    [
      createIcon(state.viewport === "mobile" ? "phone" : "monitor", 15),
      el("span", { id: "viewport-toggle-label", text: getViewportLabel() }),
    ],
  );
  viewportBtn.addEventListener("click", () => {
    state.viewport = state.viewport === "mobile" ? "desktop" : "mobile";
    applyRootAttrs();
    rerender();
    if (state.viewport === "mobile") {
      centerActiveNavTab();
      centerActiveSegmentButtons("auto");
    }
  });

  const dropBtn = el(
    "button",
    {
      className: "capsule-btn capsule-btn--accent",
      attrs: { type: "button", "data-action": "simulate-drop" },
    },
    [createIcon("upload", 15), el("span", { text: "模拟文件拖入" })],
  );
  dropBtn.addEventListener("click", () => {
    state.dropOverlayOpen = true;
    rerender();
  });

  return el("header", { className: "lab-topbar", attrs: { "aria-label": "实验室全局控制栏" } }, [
    el("div", { className: "brand-mark" }, [
      el("span", { className: "brand-icon-wrap" }, [createIcon("brand", 18)]),
      el("span", { className: "brand-text" }, [
        el("strong", { text: "GridYard-Next" }),
        el("span", { className: "brand-sub", text: "离线设计实验室" }),
      ]),
    ]),
    el("div", { className: "topbar-controls", attrs: { role: "group", "aria-label": "显示与交互控制" } }, [
      themeBtn,
      materialBtn,
      motionBtn,
      viewportBtn,
      dropBtn,
    ]),
  ]);
}

function buildNavTablist(): HTMLElement {
  const list = el("div", {
    className: "nav-tablist",
    attrs: {
      role: "tablist",
      "aria-label": "核心界面导航",
      "aria-orientation": isNarrowViewport() ? "horizontal" : "vertical",
    },
  });

  NAV_ITEMS.forEach((item, index) => {
    const selected = state.activeView === item.id;
    const tab = el(
      "button",
      {
        id: `tab-${item.id}`,
        className: `nav-tab${selected ? " is-selected" : ""}`,
        attrs: {
          type: "button",
          role: "tab",
          "aria-selected": selected ? "true" : "false",
          "aria-controls": `panel-${item.id}`,
          tabindex: selected ? 0 : -1,
          "data-nav-tab": item.id,
        },
      },
      [createIcon(item.icon, 18), el("span", { text: item.label })],
    );
    tab.addEventListener("click", () => {
      callbacks.switchView(item.id, false);
    });
    tab.addEventListener("keydown", (ev) => {
      let nextIdx = -1;
      if (ev.key === "ArrowDown" || ev.key === "ArrowRight") {
        nextIdx = (index + 1) % NAV_ITEMS.length;
      } else if (ev.key === "ArrowUp" || ev.key === "ArrowLeft") {
        nextIdx = (index - 1 + NAV_ITEMS.length) % NAV_ITEMS.length;
      } else if (ev.key === "Home") {
        nextIdx = 0;
      } else if (ev.key === "End") {
        nextIdx = NAV_ITEMS.length - 1;
      }
      if (nextIdx >= 0) {
        ev.preventDefault();
        const nextItem = NAV_ITEMS[nextIdx];
        if (nextItem) {
          callbacks.switchView(nextItem.id, true);
        }
      }
    });
    list.appendChild(tab);
  });

  return el("nav", { className: "app-sidebar", attrs: { "aria-label": "主导航" } }, [
    list,
    el("div", { className: "sidebar-meta" }, [
      el("span", { className: "sidebar-meta-line", text: "纯内网 · 零外链" }),
      el("span", { className: "sidebar-meta-line mono-num", text: `tokens.css · ${state.material}` }),
    ]),
  ]);
}

function renderActivePanel(): HTMLElement {
  let content: HTMLElement;
  switch (state.activeView) {
    case "radar":
      content = renderRadarView(state, callbacks);
      break;
    case "queue":
      content = renderQueueView(state, callbacks);
      break;
    case "trust":
      content = renderTrustView(state, callbacks);
      break;
    case "web":
      content = renderWebView(state, callbacks);
      break;
    case "diag":
      content = renderDiagView(state, callbacks);
      break;
    case "settings":
      content = renderSettingsView(state, callbacks);
      break;
  }

  const shouldAnimateEnter = tabEnterPending;
  tabEnterPending = false;
  const panelHost = el(
    "div",
    {
      id: `panel-${state.activeView}`,
      className: `tabpanel-host${shouldAnimateEnter ? " is-tab-entering" : ""}`,
      attrs: {
        role: "tabpanel",
        "aria-labelledby": `tab-${state.activeView}`,
      },
    },
    [content],
  );
  if (shouldAnimateEnter) {
    panelHost.addEventListener(
      "animationend",
      () => {
        panelHost.classList.remove("is-tab-entering");
      },
      { once: true },
    );
    tabEnterTimerId = window.setTimeout(() => {
      panelHost.classList.remove("is-tab-entering");
      tabEnterTimerId = null;
    }, 300);
  }

  return el(
    "main",
    {
      id: "lab-main",
      className: "app-main",
      attrs: { tabindex: -1 },
    },
    [panelHost],
  );
}

function rerender(): void {
  const rootApp = document.getElementById("app");
  if (!rootApp) {
    return;
  }
  const hasModal = state.httpDialogOpen || state.mismatchDialogOpen;
  const prevTopbarScroll = rootApp.querySelector(".topbar-controls")?.scrollLeft ?? 0;
  const prevNavScroll = rootApp.querySelector(".nav-tablist")?.scrollLeft ?? 0;
  const prevSegmentScrolls: number[] = [];
  if (lastRenderedView === state.activeView) {
    for (const seg of rootApp.querySelectorAll(".segmented-strip, .segmented-inline")) {
      prevSegmentScrolls.push(seg.scrollLeft);
    }
  }

  clearNode(rootApp);

  const frame = el(
    "div",
    {
      className: `app-frame${state.viewport === "mobile" ? " is-mobile-preview" : ""}`,
      attrs: {
        "aria-hidden": hasModal ? "true" : undefined,
        inert: hasModal ? "" : undefined,
      },
    },
    [buildNavTablist(), renderActivePanel()],
  );

  const topbar = buildTopbar();
  if (hasModal) {
    topbar.setAttribute("aria-hidden", "true");
    topbar.setAttribute("inert", "");
  }

  rootApp.appendChild(topbar);
  rootApp.appendChild(el("div", { className: "frame-stage" }, [frame]));
  rootApp.appendChild(renderDropOverlay(state, callbacks));
  rootApp.appendChild(renderHttpRiskDialog(state, callbacks));
  rootApp.appendChild(renderMismatchDialog(state, callbacks));

  lastRenderedView = state.activeView;
  const nextTopbar = rootApp.querySelector(".topbar-controls");
  if (nextTopbar instanceof HTMLElement) {
    nextTopbar.scrollLeft = prevTopbarScroll;
  }
  const nextNav = rootApp.querySelector(".nav-tablist");
  if (nextNav instanceof HTMLElement) {
    nextNav.scrollLeft = prevNavScroll;
  }
  let segIdx = 0;
  for (const seg of rootApp.querySelectorAll(".segmented-strip, .segmented-inline")) {
    const saved = prevSegmentScrolls[segIdx];
    if (seg instanceof HTMLElement && saved !== undefined) {
      seg.scrollLeft = saved;
    }
    segIdx += 1;
  }
  for (const strip of rootApp.querySelectorAll(H_SCROLL_SELECTOR)) {
    if (strip instanceof HTMLElement) {
      bindHorizontalScrollStrip(strip);
    }
  }
  centerActiveSegmentButtons("auto");
  window.requestAnimationFrame(() => {
    centerActiveSegmentButtons("auto");
    syncAllHorizontalScrollHints();
  });
}

function initGlobalListeners(): void {
  // Respect OS reduced-motion preference on first load.
  const rmQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  if (rmQuery.matches) {
    state.reducedMotion = true;
  }

  // Layered Escape exit stack + modal focus trap.
  document.addEventListener("keydown", (ev) => {
    if (state.httpDialogOpen || state.mismatchDialogOpen) {
      const openDialog = document.querySelector('[role="alertdialog"][data-open="true"]');
      if (openDialog instanceof HTMLElement) {
        handleFocusTrapKeydown(ev, openDialog);
      }
      if (ev.key === "Escape") {
        if (
          radarImeGuard.isComposing() ||
          settingsImeGuard.isComposing() ||
          pinImeGuard.isComposing() ||
          ev.isComposing ||
          ev.keyCode === 229
        ) {
          return;
        }
        ev.preventDefault();
        if (state.httpDialogOpen) {
          callbacks.closeHttpDialog();
          showToast("已安全保持 HTTPS 模式");
        } else if (state.mismatchDialogOpen) {
          callbacks.closeMismatchDialog();
        }
      }
      return;
    }

    if (ev.key === "Escape") {
      if (
        radarImeGuard.isComposing() ||
        settingsImeGuard.isComposing() ||
        pinImeGuard.isComposing() ||
        ev.isComposing ||
        ev.keyCode === 229
      ) {
        return;
      }
      if (state.dropOverlayOpen) {
        ev.preventDefault();
        callbacks.closeDropOverlay();
      }
    }
  });

  // WebKitGTK-safe global drag-drop anti-navigation guard with dragDepth counter.
  const hasFiles = (ev: DragEvent): boolean =>
    ev.dataTransfer !== null && Array.from(ev.dataTransfer.types).includes("Files");

  window.addEventListener("dragenter", (ev) => {
    if (!hasFiles(ev)) {
      return;
    }
    ev.preventDefault();
    ev.stopPropagation();
    state.dragDepth += 1;
    if (state.dragDepth === 1 && !state.dropOverlayOpen) {
      state.dropOverlayOpen = true;
      rerender();
    }
  });
  window.addEventListener("dragover", (ev) => {
    if (!hasFiles(ev)) {
      return;
    }
    ev.preventDefault();
    ev.stopPropagation();
  });
  window.addEventListener("dragleave", (ev) => {
    if (!hasFiles(ev)) {
      return;
    }
    ev.preventDefault();
    state.dragDepth = Math.max(0, state.dragDepth - 1);
    if (state.dragDepth === 0 && state.dropOverlayOpen) {
      state.dropOverlayOpen = false;
      rerender();
    }
  });
  window.addEventListener("drop", (ev) => {
    ev.preventDefault();
    ev.stopPropagation();
    state.dragDepth = 0;
    if (state.dropOverlayOpen) {
      state.dropOverlayOpen = false;
      showToast("已拦截浏览器默认文件跳页（桌面端等待原生路径事件）");
      rerender();
    }
  });
  window.addEventListener("blur", () => {
    if (state.dragDepth !== 0) {
      state.dragDepth = 0;
      state.dropOverlayOpen = false;
      rerender();
    }
  });

  // Keep 60s countdown honest across background tab throttling.
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible" && state.pinLockedUntilMs !== null) {
      syncCountdownTick();
    }
  });

  // Keep viewport label, tablist orientation, and horizontal scroll hints honest on resize.
  window.addEventListener("resize", () => {
    const labelEl = document.getElementById("viewport-toggle-label");
    if (labelEl) {
      labelEl.textContent = getViewportLabel();
    }
    const narrow = isNarrowViewport();
    const tablist = document.querySelector(".nav-tablist");
    if (tablist instanceof HTMLElement) {
      tablist.setAttribute("aria-orientation", narrow ? "horizontal" : "vertical");
    }
    if (narrow && !wasNarrowViewport) {
      centerActiveNavTab("auto");
    }
    if (narrow) {
      centerActiveSegmentButtons("auto");
    }
    wasNarrowViewport = narrow;
    syncAllHorizontalScrollHints();
  });
}

applyRootAttrs();
initGlobalListeners();
wasNarrowViewport = isNarrowViewport();
rerender();
centerActiveNavTab();
centerActiveSegmentButtons("auto");
