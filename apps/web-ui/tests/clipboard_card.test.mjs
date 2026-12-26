// SPDX-License-Identifier: MIT OR Apache-2.0
// Unit tests for desktop/clipboard_card.ts GY1- clipboard perception helper.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-clip-card-test-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function loadMod(relPath, outName) {
  const outfile = resolve(tempDir, `${outName}.mjs`);
  await build({
    entryPoints: [resolve(webUiRoot, relPath)],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(pathToFileURL(outfile).href);
}

const card = await loadMod("shared/connect_card.ts", "connect_card");
const clip = await loadMod("desktop/clipboard_card.ts", "clipboard_card");

const SELF_PEER_ID = "11".repeat(32);
const OTHER_PEER_ID = "ab".repeat(32);

const validOtherCard = card.encodeCard({
  peer_id: OTHER_PEER_ID,
  tcp_port: 49201,
  addresses: ["192.168.10.25"],
  device_name: "室友笔记本",
});

const validSelfCard = card.encodeCard({
  peer_id: SELF_PEER_ID,
  tcp_port: 49200,
  addresses: ["192.168.10.12"],
  device_name: "本机",
});

describe("clipboard GY1- connect card detection", () => {
  it("triggers candidate for a valid other-peer GY1- card", () => {
    const candidate = clip.detectClipboardConnectCard(`  ${validOtherCard}\n`, {
      selfPeerId: SELF_PEER_ID,
      dismissedKeys: new Set(),
    });
    assert.ok(candidate !== null);
    assert.equal(candidate.decoded.peer_id, OTHER_PEER_ID);
    assert.equal(candidate.decoded.device_name, "室友笔记本");
    assert.equal(candidate.decoded.tcp_port, 49201);
    assert.deepEqual(candidate.decoded.addresses, ["192.168.10.25"]);
    assert.equal("rawText" in candidate, false);
  });

  it("rejects oversized clipboard strings before trimming or decoding", () => {
    const opts = { selfPeerId: SELF_PEER_ID, dismissedKeys: new Set() };
    const padded = `${" ".repeat(clip.MAX_CLIPBOARD_CARD_CHARS + 1)}${validOtherCard}`;
    assert.equal(padded.length > clip.MAX_CLIPBOARD_CARD_CHARS, true);
    assert.equal(clip.detectClipboardConnectCard(padded, opts), null);
    assert.equal(
      clip.detectClipboardConnectCard("G".repeat(clip.MAX_CLIPBOARD_CARD_CHARS + 1), opts),
      null,
    );
  });

  it("skips self-peer connect card (including case-insensitive comparison)", () => {
    assert.equal(
      clip.detectClipboardConnectCard(validSelfCard, {
        selfPeerId: SELF_PEER_ID.toUpperCase(),
        dismissedKeys: new Set(),
      }),
      null,
    );
  });

  it("silently skips invalid, public-IP, truncated, corrupted, and non-GY1- text", () => {
    const opts = { selfPeerId: SELF_PEER_ID, dismissedKeys: new Set() };
    assert.equal(clip.detectClipboardConnectCard("", opts), null);
    assert.equal(clip.detectClipboardConnectCard(null, opts), null);
    assert.equal(clip.detectClipboardConnectCard(undefined, opts), null);
    assert.equal(clip.detectClipboardConnectCard("https://example.com", opts), null);
    assert.equal(clip.detectClipboardConnectCard("GY1-NOTVALID", opts), null);
    assert.equal(clip.detectClipboardConnectCard(validOtherCard.slice(0, -6), opts), null);
    const last = validOtherCard.at(-1);
    const flipped = `${validOtherCard.slice(0, -1)}${last === "0" ? "1" : "0"}`;
    assert.equal(clip.detectClipboardConnectCard(flipped, opts), null);
  });

  it("suppresses repeated prompts after dismissing the same card (ignoring whitespace/hyphens)", () => {
    const first = clip.detectClipboardConnectCard(validOtherCard, {
      selfPeerId: SELF_PEER_ID,
      dismissedKeys: new Set(),
    });
    assert.ok(first !== null);
    const dismissed = new Set([first.normalizedKey]);
    const spaced = `GY1- ${validOtherCard.slice(4).slice(0, 10)} ${validOtherCard.slice(14)}`;
    assert.equal(
      clip.detectClipboardConnectCard(spaced, {
        selfPeerId: SELF_PEER_ID,
        dismissedKeys: dismissed,
      }),
      null,
    );
    assert.equal(
      clip.detectClipboardConnectCard(validOtherCard.toLowerCase(), {
        selfPeerId: SELF_PEER_ID,
        dismissedKeys: dismissed,
      }),
      null,
    );
  });

  it("degrades silently when clipboard API is missing or readText throws", async () => {
    const opts = { selfPeerId: SELF_PEER_ID, dismissedKeys: new Set() };
    assert.equal(await clip.readClipboardConnectCard(undefined, opts), null);
    const denied = await clip.readClipboardConnectCard(async () => {
      throw new Error("NotAllowedError");
    }, opts);
    assert.equal(denied, null);
    const ok = await clip.readClipboardConnectCard(async () => validOtherCard, opts);
    assert.ok(ok !== null);
    assert.equal(ok.decoded.peer_id, OTHER_PEER_ID);

    assert.deepEqual(await clip.probeClipboardConnectCard(undefined, opts), {
      status: "unavailable",
    });
    assert.deepEqual(
      await clip.probeClipboardConnectCard(async () => {
        throw new Error("NotAllowedError");
      }, opts),
      { status: "unavailable" },
    );
    assert.deepEqual(await clip.probeClipboardConnectCard(async () => "", opts), {
      status: "empty_or_other",
    });
    assert.deepEqual(await clip.probeClipboardConnectCard(async () => "plain text", opts), {
      status: "empty_or_other",
    });
    const matched = await clip.probeClipboardConnectCard(async () => validOtherCard, opts);
    assert.equal(matched.status, "match");
    if (matched.status === "match") {
      assert.equal(matched.candidate.decoded.peer_id, OTHER_PEER_ID);
      assert.equal("rawText" in matched.candidate, false);
    }
  });
});
