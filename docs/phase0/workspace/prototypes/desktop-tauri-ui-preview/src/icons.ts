// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure inline SVG icon factory using createElementNS (zero external assets, zero innerHTML).

export const SVG_NS = "http://www.w3.org/2000/svg";

export type IconName =
  | "brand"
  | "peers"
  | "transfers"
  | "chat"
  | "portal"
  | "backup"
  | "settings"
  | "shield"
  | "alert"
  | "lock"
  | "check"
  | "file"
  | "sun"
  | "moon"
  | "folder"
  | "refresh";

interface ShapeDef {
  readonly tag: "path" | "rect" | "circle";
  readonly attrs: Readonly<Record<string, string>>;
}

const ICON_SHAPES: Readonly<Record<IconName, readonly ShapeDef[]>> = {
  brand: [
    { tag: "rect", attrs: { x: "3", y: "3", width: "18", height: "18", rx: "5" } },
    { tag: "path", attrs: { d: "M7.5 9.5h9M7.5 14.5h9M9.5 7.5v9M14.5 7.5v9" } },
  ],
  peers: [
    { tag: "rect", attrs: { x: "3", y: "5", width: "12", height: "9", rx: "2" } },
    { tag: "path", attrs: { d: "M6 17h6M9 14v3" } },
    { tag: "rect", attrs: { x: "16", y: "8", width: "5", height: "9", rx: "1.5" } },
  ],
  transfers: [
    { tag: "path", attrs: { d: "M7 4v14m0 0-3-3m3 3 3-3M17 20V6m0 0-3 3m3-3 3 3" } },
  ],
  chat: [
    { tag: "path", attrs: { d: "M5 6h14a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2h-7l-4 3v-3H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Z" } },
  ],
  portal: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "8" } },
    { tag: "path", attrs: { d: "M4.5 12h15M12 4a12 12 0 0 1 0 16M12 4a12 12 0 0 0 0 16" } },
  ],
  backup: [
    { tag: "rect", attrs: { x: "4", y: "5", width: "16", height: "5", rx: "1.5" } },
    { tag: "rect", attrs: { x: "4", y: "14", width: "16", height: "5", rx: "1.5" } },
    { tag: "path", attrs: { d: "M8 7.5h.01M8 16.5h.01M12 10v4" } },
  ],
  settings: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "3" } },
    { tag: "path", attrs: { d: "M12 3v3M12 18v3M3 12h3M18 12h3M5.6 5.6l2.1 2.1M16.3 16.3l2.1 2.1M18.4 5.6l-2.1 2.1M7.7 16.3l-2.1 2.1" } },
  ],
  shield: [
    { tag: "path", attrs: { d: "M12 3 5 6v5.5c0 4.2 3 7.8 7 9.5 4-1.7 7-5.3 7-9.5V6l-7-3Z" } },
    { tag: "path", attrs: { d: "m9.2 12.2 2 2 3.8-4" } },
  ],
  alert: [
    { tag: "path", attrs: { d: "M12 4 3.5 19h17L12 4Z" } },
    { tag: "path", attrs: { d: "M12 10v4.2M12 17h.01" } },
  ],
  lock: [
    { tag: "rect", attrs: { x: "5", y: "11", width: "14", height: "9", rx: "2" } },
    { tag: "path", attrs: { d: "M8 11V8a4 4 0 0 1 8 0v3" } },
  ],
  check: [
    { tag: "path", attrs: { d: "m5 12.5 4.2 4.2L19 7" } },
  ],
  file: [
    { tag: "path", attrs: { d: "M7 3h7l4 4v14H7a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1Z" } },
    { tag: "path", attrs: { d: "M14 3v4h4" } },
  ],
  sun: [
    { tag: "circle", attrs: { cx: "12", cy: "12", r: "4" } },
    { tag: "path", attrs: { d: "M12 3v2M12 19v2M3 12h2M19 12h2M5.6 5.6l1.4 1.4M17 17l1.4 1.4M18.4 5.6 17 7M7 17l-1.4 1.4" } },
  ],
  moon: [
    { tag: "path", attrs: { d: "M18.5 14.5A7 7 0 0 1 9.5 5.5a7 7 0 1 0 9 9Z" } },
  ],
  folder: [
    { tag: "path", attrs: { d: "M3.5 7A2 2 0 0 1 5.5 5h4l2 2h7a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2V7Z" } },
  ],
  refresh: [
    { tag: "path", attrs: { d: "M19 10a7 7 0 1 0 .2 5M19 5v5h-5" } },
  ],
};

export function createIcon(name: IconName, size = 16, className = "gy-icon"): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("fill", "none");
  svg.setAttribute("stroke", "currentColor");
  svg.setAttribute("stroke-width", "1.75");
  svg.setAttribute("stroke-linecap", "round");
  svg.setAttribute("stroke-linejoin", "round");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("focusable", "false");
  svg.setAttribute("class", className);

  const shapes = ICON_SHAPES[name];
  for (const shape of shapes) {
    const el = document.createElementNS(SVG_NS, shape.tag);
    for (const [k, v] of Object.entries(shape.attrs)) {
      el.setAttribute(k, v);
    }
    svg.appendChild(el);
  }
  return svg;
}
