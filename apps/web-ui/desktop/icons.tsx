// SPDX-License-Identifier: MIT OR Apache-2.0
// Thin React SVG icon wrapper consuming the single vector source in ../shared/icons_data.ts (G6).

import type { JSX } from "react";

import {
  DEFAULT_ICON_STROKE_WIDTH,
  DEFAULT_ICON_VIEWBOX,
  ICON_NAMES,
  ICONS_DATA,
} from "../shared/icons_data.js";
import type { IconName } from "../shared/icons_data.js";

export type DesktopIconName = IconName;
export const DESKTOP_ICON_NAMES = ICON_NAMES;

interface IconProps {
  readonly name: DesktopIconName;
  readonly size?: number;
  readonly className?: string;
}

export function Icon({ name, size = 16, className = "" }: IconProps): JSX.Element {
  const def = ICONS_DATA[name];
  return (
    <svg
      viewBox={def.viewBox ?? DEFAULT_ICON_VIEWBOX}
      width={size}
      height={size}
      fill={def.fill ?? "none"}
      stroke={def.stroke ?? "currentColor"}
      strokeWidth={def.strokeWidth ?? DEFAULT_ICON_STROKE_WIDTH}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      className={className ? `gy-icon ${className}` : "gy-icon"}
    >
      {(def.rects ?? []).map((r, i) => (
        <rect
          key={`r-${i}`}
          x={r.x}
          y={r.y}
          width={r.width}
          height={r.height}
          rx={r.rx}
          fill={r.fill}
          stroke={r.stroke}
        />
      ))}
      {(def.circles ?? []).map((c, i) => (
        <circle
          key={`c-${i}`}
          cx={c.cx}
          cy={c.cy}
          r={c.r}
          fill={c.fill}
          stroke={c.stroke}
        />
      ))}
      {(def.paths ?? []).map((p, i) => (
        <path
          key={`p-${i}`}
          d={p.d}
          fill={p.fill}
          stroke={p.stroke}
        />
      ))}
    </svg>
  );
}
