// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure component tests migrated from ui-design-system-lab covering the 8 DOM-free modules.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const webUiRoot = resolve(here, "..");
const tempDir = mkdtempSync(resolve(tmpdir(), "gy-webui-comp-"));
process.on("exit", () => {
  rmSync(tempDir, { recursive: true, force: true });
});

async function load(name) {
  const outfile = resolve(tempDir, `${name}.mjs`);
  await build({
    entryPoints: [resolve(webUiRoot, `shared/${name}.ts`)],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(outfile);
}

const conn = await load("conn_tier_badge");
const fp = await load("fingerprint_grid");
const ime = await load("ime_guard");
const modal = await load("modal_sheet");
const pin = await load("pin_input");
const toast = await load("toast_queue");
const xfer = await load("transfer_reducer");
const trust = await load("trust_state_view");

async function loadDesktopState() {
  const outfile = resolve(tempDir, "desktop_state.mjs");
  await build({
    entryPoints: [resolve(webUiRoot, "desktop/state.ts")],
    bundle: true,
    format: "esm",
    platform: "node",
    target: ["node22"],
    outfile,
    logLevel: "silent",
  });
  return import(outfile);
}

const desktopState = await loadDesktopState();

describe("migrated pure UI-lab components", () => {
  it("enforces DEC-016 relay chat block and R3 no-guess rule", () => {
    assert.equal(conn.isChatAllowedForTier(0), true);
    assert.equal(conn.isChatAllowedForTier(1), true);
    assert.equal(conn.isChatAllowedForTier(2), false);
    assert.equal(conn.isChatAllowedForTier(3), false);
    assert.equal(conn.isChatAllowedForTier(4), false);
    const diag = conn.buildR3Diagnostic(["timeout"], ["peer powered on?"]);
    assert.deepEqual(diag.observedFacts, ["timeout"]);
    assert.deepEqual(diag.unknownItems, ["peer powered on?"]);
    assert.equal(diag.guessesAllowed, false);
  });

  it("splits and diffs 64-hex fingerprints without truncation", () => {
    const a = "0".repeat(64);
    const b = `${"0".repeat(63)}1`;
    assert.equal(fp.isValidFingerprintHex(a), true);
    assert.equal(fp.isValidFingerprintHex("xyz"), false);
    assert.equal(fp.splitFingerprintGroups(a).length, 16);
    const diff = fp.diffFingerprints(a, b);
    assert.equal(diff.valid, true);
    assert.equal(diff.diffCount, 1);
    assert.equal(diff.diffMask[15], true);
  });

  it("blocks Enter submit across all 4 IME guard layers", () => {
    const s0 = ime.createImeGuardState();
    assert.equal(ime.shouldSubmitOnKeydown(s0, { key: "Enter", shiftKey: false, isComposing: true, keyCode: 13 }, 100), false);
    assert.equal(ime.shouldSubmitOnKeydown(s0, { key: "Enter", shiftKey: false, isComposing: false, keyCode: 229 }, 100), false);
    const s1 = ime.handleCompositionStart(s0);
    assert.equal(ime.shouldBlockSubmit(s1, { key: "Enter", isComposing: false, keyCode: 13 }, 120).blocked, true);
    const s2 = ime.handleCompositionEnd(s1, 200);
    assert.equal(ime.shouldBlockSubmit(s2, { key: "Enter", isComposing: false, keyCode: 13 }, 230).reason, "graceWindow");
    assert.equal(ime.shouldBlockSubmit(s2, { key: "Enter", isComposing: false, keyCode: 13 }, 400).blocked, false);
  });

  it("enforces 5-attempt 60s PIN lockout with persistence", () => {
    const storeMap = new Map();
    const storage = {
      getItem: (k) => storeMap.get(k) ?? null,
      setItem: (k, v) => storeMap.set(k, v),
      removeItem: (k) => storeMap.delete(k),
    };
    let s = pin.createPinState();
    s = pin.applyPinPaste(s, 0, "000000", 1000).state;
    for (let i = 0; i < 5; i += 1) {
      s = pin.submitPinAttempt(s, "123456", 1000 + i * 100).state;
    }
    assert.equal(pin.isPinLocked(s, 2000), true);
    assert.ok(pin.getPinRemainingSeconds(s, 2000) >= 58);
    pin.persistPinLock(storage, "gy.pin.lock", s, 2000);
    const restoredUntil = pin.restorePinLock(storage, "gy.pin.lock", 2000);
    const restored = pin.createPinState(restoredUntil, 2000);
    assert.equal(pin.isPinLocked(restored, 2000), true);
  });

  it("blocks backdrop dismissal for high_risk alertdialog", () => {
    const opened = modal.openModal(
      modal.createModalState(),
      {
        modalId: "http-compat",
        riskLevel: "high_risk",
        role: "alertdialog",
        focusableIds: ["keep-https", "ack-check", "enable-http"],
        safeButtonId: "keep-https",
        destructiveButtonId: "enable-http",
      },
      "toggle-compat",
    );
    assert.equal(opened.activeFocusId, "keep-https");
    const afterBackdrop = modal.closeModal(opened, "backdrop");
    assert.equal(afterBackdrop.closed, false);
    assert.equal(afterBackdrop.state.open, true);
    const afterEsc = modal.closeModal(opened, "esc");
    assert.equal(afterEsc.closed, true);
    assert.equal(afterEsc.state.open, false);
  });

  it("caps toast queue at 2 visible items and expires cleanly", () => {
    let q = toast.createToastQueue();
    q = toast.pushToast(q, { id: "1", message: "a", tone: "info" }, 0);
    q = toast.pushToast(q, { id: "2", message: "b", tone: "info" }, 10);
    q = toast.pushToast(q, { id: "3", message: "c", tone: "warning" }, 20);
    assert.equal(q.items.length, 2);
    q = toast.pruneExpiredToasts(q, 5000);
    assert.equal(q.items.length, 0);
  });

  it("enforces monotonic transfer reducer and forbids MismatchLocked->Trusted", () => {
    let t = xfer.createInitialTransferState();
    t = xfer.reduceTransfer(t, {
      type: "START_SESSION",
      generation: 1,
      items: [{ id: "f0", name: "a.bin" }],
    });
    t = xfer.reduceTransfer(t, { type: "ITEM_PROGRESS", generation: 1, itemId: "f0", ratio: 0.5 });
    assert.equal(xfer.quantizeProgress(0.5).cssTransform, "scaleX(0.5000)");
    const stale = xfer.reduceTransfer(t, { type: "ITEM_PROGRESS", generation: 0, itemId: "f0", ratio: 0.1 });
    assert.equal(stale.generation, 1);
    assert.equal(stale.droppedStaleEvents, 1);
    assert.equal(trust.canTransitionToTrusted("MismatchLocked", true).allowed, false);
    assert.equal(trust.canTransitionToTrusted("StoreCorruptOrUnreadable", true).allowed, false);
    assert.equal(trust.canTransitionToTrusted("Revoked", true).allowed, false);
    assert.equal(trust.canTransitionToTrusted("Pending", true).allowed, true);
  });

  it("keeps desktop reducer fail-closed on terminal events, chat ACKs, unknown tiers, and fatal errors", () => {
    const peerA = "a".repeat(64);
    const peerB = "b".repeat(64);
    let s = desktopState.createInitialDesktopState(false);

    // Unknown peer starts with tier: null (chat disabled) and unknown progress stays untouched (DTO gap).
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "peer_discovered",
        peer_id: peerA,
        device_name: "A",
        addresses: ["127.0.0.1"],
        tcp_port: 35200,
      },
    });
    assert.equal(s.peers[peerA].tier, null);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), false);
    const beforeUnknownProg = s;
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_progress",
        session_id: "unknown-out",
        file_index: 0,
        bytes_done: "10",
        bytes_total: "100",
      },
    });
    assert.deepEqual(s.transferOrder, beforeUnknownProg.transferOrder);

    // Ambiguous cross-peer chat_sent must not cross-mark both peers; unique pending resolves cleanly.
    s = desktopState.reduceDesktopState(s, { type: "ADD_LOCAL_CHAT_SENDING", peerId: peerA, body: "hi A", tier: 0 });
    s = desktopState.reduceDesktopState(s, { type: "ADD_LOCAL_CHAT_SENDING", peerId: peerB, body: "hi B", tier: 0 });
    const afterAmbiguous = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "ack-1" },
    });
    assert.equal(afterAmbiguous.chatMessagesByPeer[peerA][0].status, "sending");
    assert.equal(afterAmbiguous.chatMessagesByPeer[peerB][0].status, "sending");

    let single = desktopState.createInitialDesktopState(false);
    single = desktopState.reduceDesktopState(single, { type: "ADD_LOCAL_CHAT_SENDING", peerId: peerA, body: "solo", tier: 0 });
    single = desktopState.reduceDesktopState(single, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "ack-solo" },
    });
    assert.equal(single.chatMessagesByPeer[peerA][0].msgId, "ack-solo");
    assert.equal(single.chatMessagesByPeer[peerA][0].status, "sent");
    assert.deepEqual(single.lastPendingChatMsgByPeer, {});

    // Hard terminal states ignore late item_saved, interrupted, finished, and progress events.
    let term = desktopState.createInitialDesktopState(false);
    term = desktopState.reduceDesktopState(term, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_offered",
        session_id: "s-term",
        peer_id: peerA,
        device_name: "A",
        root_name: "doc.bin",
        is_directory: false,
        total_files: 1,
        total_bytes: "100",
        decide_deadline_ms: "1000",
        files: [{ index: 0, rel_path: "doc.bin", size: "100" }],
      },
    });
    term = desktopState.reduceDesktopState(term, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_finished",
        session_id: "s-term",
        peer_id: peerA,
        direction: "recv",
        terminal_state: "Cancelled",
        saved: "0",
        failed: "0",
        incomplete: "1",
        error_code: null,
      },
    });
    for (const late of [
      { type: "transfer_item_saved", session_id: "s-term", file_index: 0, final_name: "doc.bin" },
      { type: "transfer_interrupted", session_id: "s-term", reason: "late" },
      {
        type: "transfer_finished",
        session_id: "s-term",
        peer_id: peerA,
        direction: "recv",
        terminal_state: "PeerSaved",
        saved: "1",
        failed: "0",
        incomplete: "0",
        error_code: null,
      },
    ]) {
      term = desktopState.reduceDesktopState(term, { type: "CORE_EVENT", event: late });
      assert.equal(term.transfers["s-term"].phase, "Cancelled");
    }

    // Fatal canonical trust errors lock trustStoreState and route to persistentError, not expiring toast.
    for (const code of ["TrustPinsCorrupted", "TrustMismatchPersistFailed"]) {
      const errState = desktopState.reduceDesktopState(desktopState.createInitialDesktopState(false), {
        type: "CORE_EVENT",
        event: { type: "error", session_id: null, code, detail: "boom" },
      });
      assert.equal(errState.trustStoreState, "corrupt_or_unreadable");
      assert.equal(errState.persistentError.code, code);
      assert.equal(errState.toasts.items.length, 0);
    }
    const compatErr = desktopState.reduceDesktopState(desktopState.createInitialDesktopState(false), {
      type: "CORE_EVENT",
      event: { type: "error", session_id: null, code: "CompatPublishIncomplete", detail: "half left" },
    });
    assert.equal(compatErr.persistentError.code, "CompatPublishIncomplete");
    assert.equal(compatErr.toasts.items.length, 0);

    // Incoming chat with unknown peer tier records null instead of guessing Unreachable (4).
    const chatState = desktopState.reduceDesktopState(desktopState.createInitialDesktopState(false), {
      type: "CORE_EVENT",
      event: {
        type: "chat_received",
        peer_id: peerA,
        msg_id: "m1",
        body: "hello",
        utc_ms: "100",
        duplicate: false,
      },
    });
    assert.equal(chatState.chatMessagesByPeer[peerA][0].tier, null);
  });
});
