// SPDX-License-Identifier: MIT OR Apache-2.0
// Strict, zero-`any`, zero-unsafe-cast DOM helpers, toast manager, and modal focus trap.

import { createModalState, openModal, trapModalTab } from "./components/modal_sheet.js";
import {
  TOAST_AUTO_DISMISS_MS,
  TOAST_MAX_VISIBLE,
  createToastQueue,
  dismissToast,
  pushToast,
  switchToastView,
  type ToastQueueState,
} from "./components/toast_queue.js";
import { quantizeProgress } from "./components/transfer_reducer.js";
import { createIcon, type IconName } from "./icons.js";

export type AttrValue = string | number | boolean | undefined;

export interface ElementProps {
  readonly className?: string;
  readonly id?: string;
  readonly text?: string;
  readonly attrs?: Readonly<Record<string, AttrValue>>;
  readonly title?: string;
}

export function el<K extends keyof HTMLElementTagNameMap>(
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
    if (typeof child === "string") {
      node.appendChild(document.createTextNode(child));
    } else {
      node.appendChild(child);
    }
  }
  return node;
}

export function clearNode(node: Element): void {
  while (node.firstChild) {
    node.removeChild(node.firstChild);
  }
}

export function iconBadge(
  icon: IconName,
  label: string,
  toneClass: string,
  extraAttrs: Readonly<Record<string, AttrValue>> = {},
): HTMLSpanElement {
  return el(
    "span",
    {
      className: `badge badge--${toneClass}`,
      attrs: extraAttrs,
    },
    [createIcon(icon, 14), el("span", { text: label })],
  );
}

interface ToastEntry {
  readonly id: string;
  readonly node: HTMLDivElement;
  hideTimerId: number;
}

const TOAST_EXIT_MS = 180;
let toastQueueState: ToastQueueState = createToastQueue("radar");
let toastIdSeq = 0;
const activeToasts: ToastEntry[] = [];
const pendingToastRemoveTimers = new Set<number>();

function evictToastEntry(entry: ToastEntry, immediate: boolean): void {
  window.clearTimeout(entry.hideTimerId);
  toastQueueState = dismissToast(toastQueueState, entry.id);
  const idx = activeToasts.indexOf(entry);
  if (idx >= 0) {
    activeToasts.splice(idx, 1);
  }
  if (immediate) {
    entry.node.remove();
    return;
  }
  entry.node.removeAttribute("data-open");
  const removeTimerId = window.setTimeout(() => {
    pendingToastRemoveTimers.delete(removeTimerId);
    entry.node.remove();
  }, TOAST_EXIT_MS);
  pendingToastRemoveTimers.add(removeTimerId);
}

export function clearTransientToasts(): void {
  toastQueueState = createToastQueue(toastQueueState.viewKey);
  while (activeToasts.length > 0) {
    const entry = activeToasts.shift();
    if (entry) {
      window.clearTimeout(entry.hideTimerId);
      entry.node.remove();
    }
  }
  for (const timerId of pendingToastRemoveTimers) {
    window.clearTimeout(timerId);
  }
  pendingToastRemoveTimers.clear();
  const region = document.getElementById("toast-region");
  if (region) {
    clearNode(region);
  }
}

export function syncToastView(nextViewKey: string): void {
  const nextQueue = switchToastView(toastQueueState, nextViewKey);
  if (nextQueue.items.length === 0 && activeToasts.length > 0) {
    clearTransientToasts();
  }
  toastQueueState = nextQueue;
}

export function showToast(message: string, tone: "neutral" | "success" = "neutral"): void {
  const region = document.getElementById("toast-region");
  if (!region) {
    return;
  }
  toastIdSeq += 1;
  const id = `toast-${toastIdSeq}`;
  const nowMs = Date.now();
  toastQueueState = pushToast(
    toastQueueState,
    { id, message, tone: tone === "success" ? "success" : "info" },
    nowMs,
    { maxVisible: TOAST_MAX_VISIBLE, ttlMs: TOAST_AUTO_DISMISS_MS },
  );
  const keptIds = new Set(toastQueueState.items.map((item) => item.id));
  for (const existing of [...activeToasts]) {
    if (!keptIds.has(existing.id)) {
      evictToastEntry(existing, true);
    }
  }
  const toast = el(
    "div",
    {
      className: `toast-item toast-item--${tone}`,
      attrs: { role: "status", "data-toast-id": id },
    },
    [
      createIcon(tone === "success" ? "check" : "info", 15),
      el("span", { text: message }),
    ],
  );
  region.appendChild(toast);
  requestAnimationFrame(() => {
    if (toast.isConnected) {
      toast.setAttribute("data-open", "true");
    }
  });
  const entry: ToastEntry = {
    id,
    node: toast,
    hideTimerId: 0,
  };
  entry.hideTimerId = window.setTimeout(() => {
    evictToastEntry(entry, false);
  }, TOAST_AUTO_DISMISS_MS);
  activeToasts.push(entry);
}

export function getFocusableElements(container: HTMLElement): HTMLElement[] {
  const selector = [
    "button:not([disabled])",
    "input:not([disabled])",
    "textarea:not([disabled])",
    "select:not([disabled])",
    "a[href]",
    "[tabindex]:not([tabindex='-1'])",
  ].join(",");
  const list: HTMLElement[] = [];
  for (const item of container.querySelectorAll(selector)) {
    if (item instanceof HTMLElement) {
      const style = window.getComputedStyle(item);
      if (style.display !== "none" && style.visibility !== "hidden") {
        list.push(item);
      }
    }
  }
  return list;
}

export function handleFocusTrapKeydown(event: KeyboardEvent, container: HTMLElement): void {
  if (event.key !== "Tab") {
    return;
  }
  const focusable = getFocusableElements(container);
  if (focusable.length === 0) {
    event.preventDefault();
    return;
  }
  const ids = focusable.map((_, idx) => String(idx));
  const active = document.activeElement;
  const activeIdx = active instanceof HTMLElement ? focusable.indexOf(active) : -1;
  const seeded = openModal(
    createModalState(),
    {
      modalId: container.id || "active-dialog",
      riskLevel: container.getAttribute("role") === "alertdialog" ? "high_risk" : "standard",
      role: container.getAttribute("role") === "alertdialog" ? "alertdialog" : "dialog",
      focusableIds: ids,
      safeButtonId: activeIdx >= 0 ? String(activeIdx) : (event.shiftKey ? (ids[0] ?? "0") : (ids[ids.length - 1] ?? "0")),
    },
    null,
  );
  const next = trapModalTab(seeded, event.shiftKey);
  const targetIdx = next.activeFocusId !== null ? Number(next.activeFocusId) : -1;
  const targetEl = targetIdx >= 0 ? focusable[targetIdx] : undefined;
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (activeIdx < 0 || (event.shiftKey && active === first) || (!event.shiftKey && active === last)) {
    event.preventDefault();
    (targetEl ?? (event.shiftKey ? last : first))?.focus();
  }
}

export function setProgressBarScale(fillEl: HTMLElement, ratio: number): void {
  fillEl.style.transform = quantizeProgress(ratio).cssTransform;
}

export function applyCountdownRingAngles(
  rightArc: HTMLElement,
  leftArc: HTMLElement,
  remainingFraction: number,
): void {
  const safe = Number.isFinite(remainingFraction) ? remainingFraction : 0;
  const f = Math.max(0, Math.min(1, safe));
  const rightDeg = f > 0.5 ? (1 - f) * 360 : 180;
  const leftDeg = f > 0.5 ? 0 : (0.5 - f) * 360;
  rightArc.style.transform = `rotate(${rightDeg.toFixed(2)}deg)`;
  leftArc.style.transform = `rotate(${leftDeg.toFixed(2)}deg)`;
  rightArc.style.opacity = f > 0.5 ? "1" : "0";
  leftArc.style.opacity = f > 0 ? "1" : "0";
}

export function formatBytesApprox(ratio: number, totalMiB = 248.4): string {
  const val = Math.max(0, Math.min(totalMiB, ratio * totalMiB));
  return `${val.toFixed(1)} MiB`;
}
