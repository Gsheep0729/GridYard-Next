// SPDX-License-Identifier: MIT OR Apache-2.0
// Local inline SVG icon helper for the zero-framework LAN Web Portal (WP-08).
// Reuses the shared pure SVG vector definitions (zero external URLs, zero emoji icons).

import { createIcon, type IconName } from "../shared/icons.js";

export type { IconName };
export { createIcon };

export function setSlotIcon(target: Element | null, name: IconName, size = 18, className = ""): void {
  if (!target) {
    return;
  }
  const icon = createIcon(name, size, className);
  target.replaceChildren(icon);
}
