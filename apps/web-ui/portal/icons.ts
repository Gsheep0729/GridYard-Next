// SPDX-License-Identifier: MIT OR Apache-2.0
// Local inline SVG icon helper for the zero-framework LAN Web Portal (WP-08).
// Reuses the shared DOM renderer backed by ../shared/icons_data.ts (G6).

import { ICON_NAMES } from "../shared/icons_data.js";
import type { IconName } from "../shared/icons_data.js";
import { createIcon } from "../shared/icons.js";

export { createIcon, ICON_NAMES };
export type { IconName };

export function setSlotIcon(target: Element | null, name: IconName, size = 18, className = ""): void {
  if (!target) {
    return;
  }
  const icon = createIcon(name, size, className);
  target.replaceChildren(icon);
}
