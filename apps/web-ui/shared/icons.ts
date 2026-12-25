// SPDX-License-Identifier: MIT OR Apache-2.0
// Thin DOM SVG icon renderer consuming the single vector source in ./icons_data.ts (G6).

import {
  DEFAULT_ICON_STROKE_WIDTH,
  DEFAULT_ICON_VIEWBOX,
  ICON_NAMES,
  ICONS_DATA,
} from "./icons_data.js";
import type { IconDef, IconName } from "./icons_data.js";

export { ICON_NAMES, ICONS_DATA };
export type { IconDef, IconName };

// Standard W3C SVG XML namespace identifier (never fetched over network).
const SVG_NS = "http://www.w3.org/2000/svg";

export function createIcon(name: IconName, size = 18, className = ""): Element {
  const def = ICONS_DATA[name];
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", def.viewBox ?? DEFAULT_ICON_VIEWBOX);
  svg.setAttribute("width", String(size));
  svg.setAttribute("height", String(size));
  svg.setAttribute("fill", def.fill ?? "none");
  svg.setAttribute("stroke", def.stroke ?? "currentColor");
  svg.setAttribute("stroke-width", String(def.strokeWidth ?? DEFAULT_ICON_STROKE_WIDTH));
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
    if (r.fill !== undefined) {
      el.setAttribute("fill", r.fill);
    }
    if (r.stroke !== undefined) {
      el.setAttribute("stroke", r.stroke);
    }
    svg.appendChild(el);
  }
  for (const c of def.circles ?? []) {
    const el = document.createElementNS(SVG_NS, "circle");
    el.setAttribute("cx", c.cx);
    el.setAttribute("cy", c.cy);
    el.setAttribute("r", c.r);
    if (c.fill !== undefined) {
      el.setAttribute("fill", c.fill);
    }
    if (c.stroke !== undefined) {
      el.setAttribute("stroke", c.stroke);
    }
    svg.appendChild(el);
  }
  for (const p of def.paths ?? []) {
    const el = document.createElementNS(SVG_NS, "path");
    el.setAttribute("d", p.d);
    if (p.fill !== undefined) {
      el.setAttribute("fill", p.fill);
    }
    if (p.stroke !== undefined) {
      el.setAttribute("stroke", p.stroke);
    }
    svg.appendChild(el);
  }

  return svg;
}
