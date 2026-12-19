// SPDX-License-Identifier: MIT OR Apache-2.0
// Compact local inline thin-stroke SVG icon factory (zero external URLs, zero Emoji UI icons).

const SVG_NS = "http://www.w3.org/2000/svg";

export type PortalIconName =
  | "brand"
  | "shield-check"
  | "shield-alert"
  | "shield-clock"
  | "shield-off"
  | "lock"
  | "unlock"
  | "copy"
  | "check"
  | "x"
  | "alert"
  | "info"
  | "refresh"
  | "upload"
  | "file"
  | "send"
  | "sun"
  | "moon"
  | "layers"
  | "motion"
  | "tier-direct"
  | "tier-relay"
  | "tier-server"
  | "ban"
  | "wifi";

interface PathSpec {
  readonly d: string;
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
}

interface IconDef {
  readonly paths?: readonly PathSpec[];
  readonly circles?: readonly CircleSpec[];
  readonly rects?: readonly RectSpec[];
  readonly strokeWidth?: number;
}

const ICONS: Readonly<Record<PortalIconName, IconDef>> = {
  brand: {
    rects: [{ x: "3", y: "3", width: "18", height: "18", rx: "5" }],
    paths: [{ d: "M8 12h8M12 8v8" }],
    circles: [
      { cx: "8", cy: "12", r: "1.2", fill: "currentColor" },
      { cx: "16", cy: "12", r: "1.2", fill: "currentColor" },
      { cx: "12", cy: "8", r: "1.2", fill: "currentColor" },
      { cx: "12", cy: "16", r: "1.2", fill: "currentColor" },
    ],
    strokeWidth: 1.6,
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
  "shield-clock": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M12 8.8v3.6l2.4 1.4" },
    ],
  },
  "shield-off": {
    paths: [
      { d: "M12 3l7.5 3v5.8c0 4.5-3.2 7.8-7.5 9.2-4.3-1.4-7.5-4.7-7.5-9.2V6L12 3z" },
      { d: "M5 5l14 14" },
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
  send: {
    paths: [{ d: "M20.5 3.5L10.5 13.5M20.5 3.5l-6.3 17-3.7-7-7-3.7 17-6.3z" }],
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
  "tier-direct": {
    circles: [{ cx: "6.5", cy: "12", r: "2.4", fill: "currentColor" }],
    paths: [{ d: "M9.5 12h9.5M15.8 8.8L19 12l-3.2 3.2" }],
  },
  "tier-relay": {
    circles: [
      { cx: "5", cy: "15.5", r: "2" },
      { cx: "12", cy: "7", r: "2" },
      { cx: "19", cy: "15.5", r: "2" },
    ],
    paths: [{ d: "M6.5 14L10.6 8.6M13.4 8.6L17.5 14" }],
  },
  "tier-server": {
    rects: [
      { x: "4", y: "4", width: "16", height: "6", rx: "1.5" },
      { x: "4", y: "14", width: "16", height: "6", rx: "1.5" },
    ],
    circles: [
      { cx: "8", cy: "7", r: "0.9", fill: "currentColor" },
      { cx: "8", cy: "17", r: "0.9", fill: "currentColor" },
    ],
    paths: [{ d: "M12 10v4" }],
  },
  ban: {
    circles: [{ cx: "12", cy: "12", r: "9" }],
    paths: [{ d: "M6 6l12 12" }],
  },
  wifi: {
    paths: [
      { d: "M3.5 9.5a12.5 12.5 0 0 1 17 0" },
      { d: "M6.8 13a8 8 0 0 1 10.4 0" },
      { d: "M10.1 16.4a3.5 3.5 0 0 1 3.8 0" },
    ],
    circles: [{ cx: "12", cy: "19", r: "0.9", fill: "currentColor" }],
  },
};

export function createIcon(name: PortalIconName, size = 16): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "gy-icon");

  const def = ICONS[name];
  svg.setAttribute("stroke-width", String(def.strokeWidth ?? 1.75));

  if (def.rects) {
    for (const r of def.rects) {
      const node = document.createElementNS(SVG_NS, "rect");
      node.setAttribute("x", r.x);
      node.setAttribute("y", r.y);
      node.setAttribute("width", r.width);
      node.setAttribute("height", r.height);
      node.setAttribute("rx", r.rx);
      svg.appendChild(node);
    }
  }
  if (def.circles) {
    for (const c of def.circles) {
      const node = document.createElementNS(SVG_NS, "circle");
      node.setAttribute("cx", c.cx);
      node.setAttribute("cy", c.cy);
      node.setAttribute("r", c.r);
      if (c.fill) {
        node.setAttribute("fill", c.fill);
        node.setAttribute("stroke", "none");
      }
      svg.appendChild(node);
    }
  }
  if (def.paths) {
    for (const p of def.paths) {
      const node = document.createElementNS(SVG_NS, "path");
      node.setAttribute("d", p.d);
      svg.appendChild(node);
    }
  }
  return svg;
}
