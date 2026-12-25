// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure GY1- connect card clipboard detector (no React/DOM, Node-testable).
// Never auto-connects, never auto-trusts, and never exposes raw card text in logs or errors.

import { decodeCard } from "../shared/connect_card.js";
import type { DecodedConnectCard } from "../shared/connect_card.js";

export interface ClipboardCardCandidate {
  readonly rawText: string;
  readonly normalizedKey: string;
  readonly decoded: DecodedConnectCard;
}

export interface ClipboardCardOptions {
  readonly selfPeerId: string | null;
  readonly dismissedKeys: ReadonlySet<string>;
}

export function normalizeClipboardCardKey(rawText: string): string {
  return rawText.trim().replace(/[\s-]+/g, "").toUpperCase();
}

export function detectClipboardConnectCard(
  rawText: string | null | undefined,
  options: ClipboardCardOptions,
): ClipboardCardCandidate | null {
  if (typeof rawText !== "string") {
    return null;
  }
  const trimmed = rawText.trim();
  if (!trimmed.toUpperCase().startsWith("GY1-")) {
    return null;
  }
  const normalizedKey = normalizeClipboardCardKey(trimmed);
  if (options.dismissedKeys.has(normalizedKey)) {
    return null;
  }
  let decoded: DecodedConnectCard;
  try {
    decoded = decodeCard(trimmed);
  } catch {
    return null;
  }
  if (
    options.selfPeerId !== null &&
    decoded.peer_id.toLowerCase() === options.selfPeerId.toLowerCase()
  ) {
    return null;
  }
  return { rawText: trimmed, normalizedKey, decoded };
}

export async function readClipboardConnectCard(
  readText: (() => Promise<string>) | undefined,
  options: ClipboardCardOptions,
): Promise<ClipboardCardCandidate | null> {
  if (typeof readText !== "function") {
    return null;
  }
  try {
    const text = await readText();
    return detectClipboardConnectCard(text, options);
  } catch {
    return null;
  }
}
