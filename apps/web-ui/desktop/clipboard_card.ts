// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure GY1- connect card clipboard detector (no React/DOM, Node-testable).
// Never auto-connects, never auto-trusts, and never exposes raw card text in logs or errors.

import { decodeCard } from "../shared/connect_card.js";
import type { DecodedConnectCard } from "../shared/connect_card.js";

export const MAX_CLIPBOARD_CARD_CHARS = 512;

export interface ClipboardCardCandidate {
  readonly normalizedKey: string;
  readonly decoded: DecodedConnectCard;
}

export interface ClipboardCardOptions {
  readonly selfPeerId: string | null;
  readonly dismissedKeys: ReadonlySet<string>;
}

export type ClipboardProbeResult =
  | { readonly status: "match"; readonly candidate: ClipboardCardCandidate }
  | { readonly status: "empty_or_other" }
  | { readonly status: "unavailable" };

export function normalizeClipboardCardKey(rawText: string): string {
  return rawText.trim().replace(/[\s-]+/g, "").toUpperCase();
}

export function detectClipboardConnectCard(
  rawText: string | null | undefined,
  options: ClipboardCardOptions,
): ClipboardCardCandidate | null {
  if (typeof rawText !== "string" || rawText.length > MAX_CLIPBOARD_CARD_CHARS) {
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
  return { normalizedKey, decoded };
}

export async function probeClipboardConnectCard(
  readText: (() => Promise<string>) | undefined,
  options: ClipboardCardOptions,
): Promise<ClipboardProbeResult> {
  if (typeof readText !== "function") {
    return { status: "unavailable" };
  }
  let text: string;
  try {
    text = await readText();
  } catch {
    return { status: "unavailable" };
  }
  const candidate = detectClipboardConnectCard(text, options);
  if (candidate !== null) {
    return { status: "match", candidate };
  }
  return { status: "empty_or_other" };
}

export async function readClipboardConnectCard(
  readText: (() => Promise<string>) | undefined,
  options: ClipboardCardOptions,
): Promise<ClipboardCardCandidate | null> {
  const result = await probeClipboardConnectCard(readText, options);
  return result.status === "match" ? result.candidate : null;
}
