// SPDX-License-Identifier: MIT OR Apache-2.0
// Strict, zero-`any`, zero-unsafe-cast DOM helpers, toast manager, and modal focus trap.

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
  readonly node: HTMLDivElement;
  hideTimerId: number;
}

const TOAST_MAX_VISIBLE = 2;
const TOAST_AUTO_DISMISS_MS = 2600;
const TOAST_EXIT_MS = 180;
const activeToasts: ToastEntry[] = [];
const pendingToastRemoveTimers = new Set<number>();

function evictToastEntry(entry: ToastEntry, immediate: boolean): void {
  window.clearTimeout(entry.hideTimerId);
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

export function showToast(message: string, tone: "neutral" | "success" = "neutral"): void {
  const region = document.getElementById("toast-region");
  if (!region) {
    return;
  }
  // Keep at most 2 lightweight toasts visible, evicting oldest and cancelling its timer.
  while (activeToasts.length >= TOAST_MAX_VISIBLE) {
    const oldest = activeToasts[0];
    if (!oldest) {
      break;
    }
    evictToastEntry(oldest, true);
  }
  const toast = el(
    "div",
    {
      className: `toast-item toast-item--${tone}`,
      attrs: { role: "status" },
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
  const first = focusable[0];
  const last = focusable[focusable.length - 1];
  if (!first || !last) {
    return;
  }
  const active = document.activeElement;
  if (event.shiftKey) {
    if (active === first || !(active instanceof Node) || !container.contains(active)) {
      event.preventDefault();
      last.focus();
    }
  } else {
    if (active === last || !(active instanceof Node) || !container.contains(active)) {
      event.preventDefault();
      first.focus();
    }
  }
}

export function setProgressBarScale(fillEl: HTMLElement, ratio: number): void {
  const clamped = Math.max(0, Math.min(1, Number.isFinite(ratio) ? ratio : 0));
  fillEl.style.transform = `scaleX(${clamped.toFixed(4)})`;
}

export function applyCountdownRingAngles(
  rightArc: HTMLElement,
  leftArc: HTMLElement,
  remainingFraction: number,
): void {
  const f = Math.max(0, Math.min(1, remainingFraction));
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
