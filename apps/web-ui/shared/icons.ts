// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure local inline SF-style thin-stroke SVG icon factory (zero external URLs, zero Emoji UI icons).

// Standard W3C SVG XML namespace identifier (never fetched over network).
const SVG_NS = "http://www.w3.org/2000/svg";

export type IconName =
  | "radar"
  | "queue"
  | "shield"
  | "shield-check"
  | "shield-alert"
  | "shield-off"
  | "shield-clock"
  | "globe"
  | "diag"
  | "settings"
  | "sun"
  | "moon"
  | "layers"
  | "motion"
  | "monitor"
  | "phone"
  | "upload"
  | "file"
  | "folder"
  | "lock"
  | "unlock"
  | "copy"
  | "check"
  | "x"
  | "alert"
  | "info"
  | "refresh"
  | "chevron-right"
  | "send"
  | "tier-direct"
  | "tier-routed"
  | "tier-holepunch"
  | "tier-relay"
  | "tier-server"
  | "tier-unreachable"
  | "ban"
  | "laptop"
  | "server"
  | "database"
  | "key"
  | "brand";

interface PathSpec {
  readonly d: string;
  readonly fill?: string;
}

interface CircleSpec {
  readonly cx: string;
  readonly cy: string;
  readonly r: string;
  readonly fill?: string;
}

interface RectSpec {
  readonly x: string;
  readonly y: string;
  readonly width: string;
  readonly height: string;
  readonly rx: string;
  readonly fill?: string;
}

interface IconDef {
  readonly paths?: readonly PathSpec[];
  readonly circles?: readonly CircleSpec[];
  readonly rects?: readonly RectSpec[];
  readonly strokeWidth?: number;
}

const ICONS: Readonly<Record<IconName, IconDef>> = {
  brand: {
    paths: [
      { d: "M167.9 89.4C165.2 82.6 158.2 79.5 150.9 80.3C135.8 83.3 137.0 102.8 130.1 113.9L71.8 174.0C92.8 171.5 117.0 168.7 135.8 158.9C146.5 153.0 151.5 139.6 147.3 128.4C156.1 135.6 154.5 151.3 147.3 160.1C135.1 174.2 111.2 178.2 83.9 182.6L54.5 212.0H78.7L104.9 185.8C107.8 185.8 110.6 185.6 113.1 185.4L120.7 199.9H127.8L120.2 184.7C125.1 184.1 129.7 183.1 133.9 181.9L141.4 199.9H148.6L141.0 179.7C157.8 172.9 170.6 157.8 170.4 139.3C171.1 126.5 162.2 117.3 164.3 105.3C165.0 102.4 166.6 100.9 169.2 100.5L176.9 99.0L167.9 89.4Z", fill: "currentColor" },
      { d: "M52.1 199.7 A34.50 34.50 0 0 1 47.8 193.2 C44.0 185.8 44.0 176.1 44.0 156.8 L44.0 99.2 C44.0 79.9 44.0 70.2 47.8 62.8 A34.50 34.50 0 0 1 62.8 47.8 C70.2 44.0 79.9 44.0 99.2 44.0 L156.8 44.0 C176.1 44.0 185.8 44.0 193.2 47.8 A34.50 34.50 0 0 1 208.2 62.8 C212.0 70.2 212.0 79.9 212.0 99.2 L212.0 156.8 C212.0 176.1 212.0 185.8 208.2 193.2 A34.50 34.50 0 0 1 193.2 208.2 C185.8 212.0 176.1 212.0 156.8 212.0 L99.2 212.0 C97.1 212.0 95.2 212.0 93.4 212.0 L105.8 199.5 L164.3 199.5 C176.6 199.5 182.8 199.5 187.5 197.1 A22.00 22.00 0 0 0 197.1 187.5 C199.5 182.8 199.5 176.6 199.5 164.3 L199.5 91.7 C199.5 79.4 199.5 73.2 197.1 68.5 A22.00 22.00 0 0 0 187.5 58.9 C182.8 56.5 176.6 56.5 164.3 56.5 L91.7 56.5 C79.4 56.5 73.2 56.5 68.5 58.9 A22.00 22.00 0 0 0 58.9 68.5 C56.5 73.2 56.5 79.4 56.5 91.7 L56.5 164.3 C56.5 176.6 56.5 182.8 58.9 187.5 A22.00 22.00 0 0 0 61.0 190.8 Z", fill: "currentColor" },
    ],
    strokeWidth: 0,
  },
  radar: {
    circles: [
      { cx: "12", cy: "12", r: "9" },
      { cx: "12", cy: "12", r: "5" },
      { cx: "12", cy: "12", r: "1.2", fill: "currentColor" },
    ],
    paths: [{ d: "M12 12l6.2-6.2" }],
  },
  queue: {
    paths: [
      { d: "M4 7h16" },
      { d: "M4 12h11" },
      { d: "M4 17h7" },
      { d: "M17 13v6M14.5 16.5L17 19l2.5-2.5" },
    ],
  },
  shield: {
    paths: [{ d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" }],
  },
  "shield-check": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M8.8 12.2l2.1 2.1 4.4-4.5" },
    ],
  },
  "shield-alert": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M12 8.2v4.6" },
    ],
    circles: [{ cx: "12", cy: "16", r: "0.9", fill: "currentColor" }],
  },
  "shield-off": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M5 5l14 14" },
    ],
  },
  "shield-clock": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M12 8.8v3.6l2.4 1.4" },
    ],
  },
  globe: {
    circles: [{ cx: "12", cy: "12", r: "9" }],
    paths: [
      { d: "M3 12h18" },
      { d: "M12 3c2.5 2.7 3.8 5.7 3.8 9s-1.3 6.3-3.8 9c-2.5-2.7-3.8-5.7-3.8-9S9.5 5.7 12 3z" },
    ],
  },
  diag: {
    paths: [{ d: "M3 12h4l2.2-5 3.6 10 2.2-5H21" }],
  },
  settings: {
    circles: [{ cx: "12", cy: "12", r: "3" }],
    paths: [
      {
        d: "M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09a1.65 1.65 0 0 0-1-1.51 1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09a1.65 1.65 0 0 0 1.51-1 1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9c0 .68.4 1.29 1.02 1.56.16.07.33.11.49.11H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z",
      },
    ],
  },
  sun: {
    circles: [{ cx: "12", cy: "12", r: "4" }],
    paths: [
      { d: "M12 2.5v2M12 19.5v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2.5 12h2M19.5 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4" },
    ],
  },
  moon: {
    paths: [{ d: "M20.2 14.5A8.2 8.2 0 0 1 9.5 3.8 8.5 8.5 0 1 0 20.2 14.5z" }],
  },
  layers: {
    paths: [
      { d: "M12 3.5L3 8l9 4.5L21 8l-9-4.5z" },
      { d: "M3 12.5l9 4.5 9-4.5" },
      { d: "M3 16.5l9 4.5 9-4.5" },
    ],
  },
  motion: {
    circles: [{ cx: "17", cy: "7", r: "2.5" }],
    paths: [{ d: "M4 17l5-5M3 12l4-4M8 20l5-5" }],
  },
  monitor: {
    rects: [{ x: "3", y: "4", width: "18", height: "12", rx: "2" }],
    paths: [{ d: "M8 20h8M12 16v4" }],
  },
  phone: {
    rects: [{ x: "7", y: "2.5", width: "10", height: "19", rx: "2.2" }],
    paths: [{ d: "M10.5 18h3" }],
  },
  upload: {
    paths: [
      { d: "M12 15V4M7.5 8.5L12 4l4.5 4.5" },
      { d: "M4 16v2.5A2 2 0 0 0 6 20.5h12a2 2 0 0 0 2-2V16" },
    ],
  },
  file: {
    paths: [
      { d: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8l-5-5z" },
      { d: "M14 3v5h5" },
    ],
  },
  folder: {
    paths: [
      { d: "M3.5 7.5a2 2 0 0 1 2-2h4l2 2h7a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2v-9.5z" },
    ],
  },
  lock: {
    rects: [{ x: "5", y: "10.5", width: "14", height: "10", rx: "2.2" }],
    paths: [{ d: "M8.2 10.5V7.8a3.8 3.8 0 0 1 7.6 0v2.7" }],
  },
  unlock: {
    rects: [{ x: "5", y: "10.5", width: "14", height: "10", rx: "2.2" }],
    paths: [{ d: "M8.2 10.5V7.8a3.8 3.8 0 0 1 7.2-1.6" }],
  },
  copy: {
    rects: [{ x: "9", y: "9", width: "11", height: "11", rx: "2" }],
    paths: [{ d: "M5 15H4.5A1.5 1.5 0 0 1 3 13.5V4.5A1.5 1.5 0 0 1 4.5 3h9A1.5 1.5 0 0 1 15 4.5V5" }],
  },
  check: {
    paths: [{ d: "M5 12.5l4.4 4.4L19 7.5" }],
  },
  x: {
    paths: [{ d: "M6.5 6.5l11 11M17.5 6.5l-11 11" }],
  },
  alert: {
    paths: [
      { d: "M12 4L3.2 19.2a1.2 1.2 0 0 0 1 1.8h15.6a1.2 1.2 0 0 0 1-1.8L12 4z" },
      { d: "M12 10v4.2" },
    ],
    circles: [{ cx: "12", cy: "17.2", r: "0.9", fill: "currentColor" }],
  },
  info: {
    circles: [
      { cx: "12", cy: "12", r: "9" },
      { cx: "12", cy: "8", r: "0.9", fill: "currentColor" },
    ],
    paths: [{ d: "M12 11.2v5.3" }],
  },
  refresh: {
    paths: [
      { d: "M19.5 12a7.5 7.5 0 1 1-2.2-5.3L19.5 9" },
      { d: "M19.5 4.5V9H15" },
    ],
  },
  "chevron-right": {
    paths: [{ d: "M9 6l6 6-6 6" }],
  },
  send: {
    paths: [{ d: "M20.5 3.5L10.5 13.5M20.5 3.5l-6.3 17-3.7-7-7-3.7 17-6.3z" }],
  },
  "tier-direct": {
    circles: [{ cx: "6.5", cy: "12", r: "2.4", fill: "currentColor" }],
    paths: [{ d: "M9.5 12h9.5M15.8 8.8L19 12l-3.2 3.2" }],
  },
  "tier-routed": {
    circles: [{ cx: "5.5", cy: "14.5", r: "2.2", fill: "currentColor" }],
    paths: [{ d: "M7.5 13C10 8.5 14 8.5 18.5 11.5M15.2 8.8l3.5 2.7-3.6 1.9" }],
  },
  "tier-holepunch": {
    paths: [
      { d: "M12 4.5l4.2 7.5L12 19.5 7.8 12 12 4.5z" },
      { d: "M3 12h4.2M16.8 12H21" },
    ],
  },
  "tier-relay": {
    circles: [
      { cx: "5", cy: "16", r: "2.1" },
      { cx: "12", cy: "7.5", r: "2.1" },
      { cx: "19", cy: "16", r: "2.1" },
    ],
    paths: [{ d: "M6.5 14.3l4-5.1M13.5 9.2l4 5.1" }],
  },
  "tier-server": {
    rects: [
      { x: "4", y: "4.5", width: "16", height: "6", rx: "1.5" },
      { x: "4", y: "13.5", width: "16", height: "6", rx: "1.5" },
    ],
    circles: [
      { cx: "8", cy: "7.5", r: "0.9", fill: "currentColor" },
      { cx: "8", cy: "16.5", r: "0.9", fill: "currentColor" },
    ],
    paths: [{ d: "M12 7.5h4.5M12 16.5h4.5" }],
  },
  "tier-unreachable": {
    circles: [{ cx: "12", cy: "12", r: "8.5" }],
    paths: [
      { d: "M6 6l12 12" },
      { d: "M12 16.5h.01" },
    ],
  },
  ban: {
    circles: [{ cx: "12", cy: "12", r: "8.8" }],
    paths: [{ d: "M6.2 6.2l11.6 11.6" }],
  },
  laptop: {
    rects: [{ x: "4", y: "5", width: "16", height: "11", rx: "1.8" }],
    paths: [{ d: "M2.5 19h19" }],
  },
  server: {
    rects: [
      { x: "4.5", y: "3.5", width: "15", height: "7", rx: "1.5" },
      { x: "4.5", y: "13.5", width: "15", height: "7", rx: "1.5" },
    ],
    circles: [
      { cx: "8.2", cy: "7", r: "0.9", fill: "currentColor" },
      { cx: "8.2", cy: "17", r: "0.9", fill: "currentColor" },
    ],
  },
  database: {
    paths: [
      { d: "M4.5 6.5c0-1.66 3.36-3 7.5-3s7.5 1.34 7.5 3-3.36 3-7.5 3-7.5-1.34-7.5-3z" },
      { d: "M4.5 6.5v11c0 1.66 3.36 3 7.5 3s7.5-1.34 7.5-3v-11" },
      { d: "M4.5 12c0 1.66 3.36 3 7.5 3s7.5-1.34 7.5-3" },
    ],
  },
  key: {
    circles: [{ cx: "8.5", cy: "14.5", r: "4" }],
    paths: [{ d: "M11.6 11.4L19.5 3.5M16.5 6.5l3 3M14.2 8.8l2 2" }],
  },
};

export function createIcon(name: IconName, size = 18, className = ""): Element {
  const def = ICONS[name];
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", name === "brand" ? "0 0 256 256" : "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", name === "brand" ? "currentColor" : "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", String(def.strokeWidth ?? (size <= 16 ? 1.75 : 1.6)));
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.classList.add("gy-icon");
  if (className) {
    svg.classList.add(className);
  }

  for (const r of def.rects ?? []) {
    const el = document.createElementNS(SVG_NS, "rect");
    el.setAttribute("x", r.x);
    el.setAttribute("y", r.y);
    el.setAttribute("width", r.width);
    el.setAttribute("height", r.height);
    el.setAttribute("rx", r.rx);
    if (r.fill) {
      el.setAttribute("fill", r.fill);
    }
    svg.appendChild(el);
  }
  for (const c of def.circles ?? []) {
    const el = document.createElementNS(SVG_NS, "circle");
    el.setAttribute("cx", c.cx);
    el.setAttribute("cy", c.cy);
    el.setAttribute("r", c.r);
    if (c.fill) {
      el.setAttribute("fill", c.fill);
    }
    svg.appendChild(el);
  }
  for (const p of def.paths ?? []) {
    const el = document.createElementNS(SVG_NS, "path");
    el.setAttribute("d", p.d);
    if (p.fill) {
      el.setAttribute("fill", p.fill);
    }
    svg.appendChild(el);
  }

  return svg;
}
