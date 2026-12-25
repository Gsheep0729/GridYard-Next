// SPDX-License-Identifier: MIT OR Apache-2.0
// Pure component tests migrated from ui-design-system-lab covering the 8 DOM-free modules.

import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { build } from "esbuild";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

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
  return import(pathToFileURL(outfile).href);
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
  return import(pathToFileURL(outfile).href);
}

const desktopState = await loadDesktopState();

async function loadComponentsSsr() {
  const outfile = resolve(tempDir, "components_ssr.cjs");
  await build({
    stdin: {
      contents: [
        'export { createElement } from "react";',
        'export { renderToStaticMarkup } from "react-dom/server";',
        'export { FingerprintDisclosure, FingerprintGrid, HttpCompatAlertDialog, MismatchRevokeDialog, SasPairingDialog, ToastStack } from "./desktop/components.tsx";',
        'export { ConversationsView } from "./desktop/views/ConversationsView.tsx";',
        'export { FilesView } from "./desktop/views/FilesView.tsx";',
        'export { PhonePortalView } from "./desktop/views/PhonePortalView.tsx";',
        'export { buildPeerTimeline, classifyFileCategory, partitionLanCandidates } from "./desktop/timeline/timeline_model.ts";',
      ].join("\n"),
      resolveDir: webUiRoot,
      loader: "ts",
    },
    bundle: true,
    format: "cjs",
    platform: "node",
    target: ["node22"],
    jsx: "automatic",
    outfile,
    logLevel: "silent",
  });
  const require = createRequire(import.meta.url);
  return require(outfile);
}

const ssr = await loadComponentsSsr();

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

  it("handles DEC-023 transfer_started outgoing progress and terminal guard (webui#1)", () => {
    const peerA = "a".repeat(64);
    const sid = "1".repeat(32);
    let s = desktopState.createInitialDesktopState(false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_started",
        session_id: sid,
        peer_id: peerA,
        device_name: "Peer-A",
        root_name: "archive.tar",
        is_directory: false,
        total_files: 1,
        total_bytes: "1000",
        files: [{ index: 0, rel_path: "archive.tar", size: "1000", chunk_size: 262144 }],
        transfer_generation: "2",
      },
    });
    assert.equal(s.transferOrder[0], sid);
    assert.equal(s.transfers[sid].direction, "send");
    assert.equal(s.transfers[sid].phase, "Transferring");
    assert.equal(s.transfers[sid].decideDeadlineMs, null);
    assert.equal(s.transfers[sid].transferGeneration, "2");

    // Progress updates in-flight outgoing record.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_progress",
        session_id: sid,
        file_index: 0,
        bytes_done: "500",
        bytes_total: "1000",
      },
    });
    assert.equal(s.transfers[sid].progressRatio, 0.5);
    assert.equal(s.transfers[sid].files[0].bytesDone, "500");

    // Duplicate same-generation transfer_started must not reset progress or duplicate order.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_started",
        session_id: sid,
        peer_id: peerA,
        device_name: "Peer-A",
        root_name: "archive.tar",
        is_directory: false,
        total_files: 1,
        total_bytes: "1000",
        files: [{ index: 0, rel_path: "archive.tar", size: "1000", chunk_size: 262144 }],
        transfer_generation: "2",
      },
    });
    assert.equal(s.transferOrder.filter((id) => id === sid).length, 1);
    assert.equal(s.transfers[sid].progressRatio, 0.5);

    // Finish session, then confirm late progress and late transfer_started cannot revive it.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_finished",
        session_id: sid,
        peer_id: peerA,
        direction: "send",
        terminal_state: "Cancelled",
        saved: "0",
        failed: "0",
        incomplete: "1",
        error_code: null,
      },
    });
    assert.equal(s.transfers[sid].phase, "Cancelled");
    const afterLate = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_progress",
        session_id: sid,
        file_index: 0,
        bytes_done: "900",
        bytes_total: "1000",
      },
    });
    assert.equal(afterLate.transfers[sid].phase, "Cancelled");
    assert.equal(afterLate.transfers[sid].progressRatio, 0.5);
    const afterLateStart = desktopState.reduceDesktopState(afterLate, {
      type: "CORE_EVENT",
      event: {
        type: "transfer_started",
        session_id: sid,
        peer_id: peerA,
        device_name: "Peer-A",
        root_name: "archive.tar",
        is_directory: false,
        total_files: 1,
        total_bytes: "1000",
        files: [{ index: 0, rel_path: "archive.tar", size: "1000", chunk_size: 262144 }],
        transfer_generation: "3",
      },
    });
    assert.equal(afterLateStart.transfers[sid].phase, "Cancelled");
  });

  it("correlates concurrent and rapid chat_sent ACKs safely (webui#2)", () => {
    const peerA = "a".repeat(64);
    const peerB = "b".repeat(64);
    let s = desktopState.createInitialDesktopState(false);

    // Concurrent sends across Peer A and Peer B.
    s = desktopState.reduceDesktopState(s, {
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: peerA,
      body: "hi A",
      tier: 0,
      correlationId: "cid-a1",
    });
    s = desktopState.reduceDesktopState(s, {
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: peerB,
      body: "hi B",
      tier: 0,
      correlationId: "cid-b1",
    });

    // Wrong peer_id for correlation_id must fail closed.
    const wrongPeer = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-bad", peer_id: peerB, correlation_id: "cid-a1" },
    });
    assert.equal(wrongPeer.chatMessagesByPeer[peerA][0].status, "sending");
    assert.equal(wrongPeer.chatMessagesByPeer[peerB][0].status, "sending");

    // Unknown correlation_id must fail closed.
    const unknownCid = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-miss", correlation_id: "cid-unknown" },
    });
    assert.equal(unknownCid.chatMessagesByPeer[peerA][0].status, "sending");
    assert.equal(unknownCid.chatMessagesByPeer[peerB][0].status, "sending");

    // Unattributed chat_failed with multiple pending peers must not corrupt unrelated peers.
    const unattribFail = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_failed", msg_id: null, code: "ProtocolError" },
    });
    assert.equal(unattribFail.chatMessagesByPeer[peerA][0].status, "sending");
    assert.equal(unattribFail.chatMessagesByPeer[peerB][0].status, "sending");
    assert.equal(unattribFail.lastError.code, "ProtocolError");

    // Valid ACK for Peer A resolves ONLY Peer A.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-a1", peer_id: peerA, correlation_id: "cid-a1" },
    });
    assert.equal(s.chatMessagesByPeer[peerA][0].msgId, "srv-a1");
    assert.equal(s.chatMessagesByPeer[peerA][0].status, "sent");
    assert.equal(s.chatMessagesByPeer[peerB][0].status, "sending");
    assert.equal(s.pendingChatByCorrelationId["cid-a1"], undefined);
    assert.ok(s.pendingChatByCorrelationId["cid-b1"] !== undefined);

    // Rapid consecutive sends to Peer A resolved out-of-order.
    s = desktopState.reduceDesktopState(s, {
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: peerA,
      body: "a2",
      tier: 0,
      correlationId: "cid-a2",
    });
    s = desktopState.reduceDesktopState(s, {
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: peerA,
      body: "a3",
      tier: 0,
      correlationId: "cid-a3",
    });

    // Legacy ACK with no peer_id/correlation_id must refuse when >1 message is pending.
    const legacyAmbig = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-legacy" },
    });
    assert.equal(legacyAmbig.chatMessagesByPeer[peerA][1].status, "sending");
    assert.equal(legacyAmbig.chatMessagesByPeer[peerA][2].status, "sending");

    // Resolve cid-a3 before cid-a2; lastPendingChatMsgByPeer[peerA] must fall back to cid-a2.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-a3", peer_id: peerA, correlation_id: "cid-a3" },
    });
    assert.equal(s.chatMessagesByPeer[peerA][1].status, "sending");
    assert.equal(s.chatMessagesByPeer[peerA][2].msgId, "srv-a3");
    assert.equal(s.chatMessagesByPeer[peerA][2].status, "sent");
    assert.equal(s.lastPendingChatMsgByPeer[peerA], s.chatMessagesByPeer[peerA][1].msgId);

    // peer_id-only ACK resolves Peer A's remaining pending message without touching Peer B.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-a2", peer_id: peerA },
    });
    assert.equal(s.chatMessagesByPeer[peerA][1].msgId, "srv-a2");
    assert.equal(s.chatMessagesByPeer[peerA][1].status, "sent");
    assert.equal(s.lastPendingChatMsgByPeer[peerA], undefined);
    assert.equal(s.chatMessagesByPeer[peerB][0].status, "sending");

    // Single remaining pending message (Peer B) still resolves via legacy v1 fallback.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "chat_sent", msg_id: "srv-b1" },
    });
    assert.equal(s.chatMessagesByPeer[peerB][0].msgId, "srv-b1");
    assert.equal(s.chatMessagesByPeer[peerB][0].status, "sent");
    assert.deepEqual(s.lastPendingChatMsgByPeer, {});
    assert.deepEqual(s.pendingChatByCorrelationId, {});
  });

  it("updates peer tier via peer_connection_changed fail-closed (webui#4)", () => {
    const peerA = "a".repeat(64);
    let s = desktopState.createInitialDesktopState(false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "peer_discovered",
        peer_id: peerA,
        device_name: "A",
        tcp_port: 35200,
        address: "192.168.1.5",
      },
    });
    assert.equal(s.peers[peerA].tier, null);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "peer_connection_changed", peer_id: peerA, path_tier: "Tier0Direct", connected: true },
    });
    assert.equal(s.peers[peerA].tier, 0);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), true);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "peer_connection_changed", peer_id: peerA, path_tier: "Tier2PeerRelay", connected: true },
    });
    assert.equal(s.peers[peerA].tier, 2);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "peer_connection_changed", peer_id: peerA, path_tier: "Tier0Direct", connected: false },
    });
    assert.equal(s.peers[peerA].tier, null);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "peer_connection_changed", peer_id: peerA, path_tier: null, connected: true },
    });
    assert.equal(s.peers[peerA].tier, null);
    assert.equal(conn.isChatAllowedForTier(s.peers[peerA].tier), false);
  });

  it("tracks dual fingerprints and persist_failed on trust_mismatch_detected and clears on revoke (webui#18)", () => {
    const peerA = "a".repeat(64);
    const pinned = "1".repeat(64);
    const received = `${"1".repeat(56)}${"f".repeat(8)}`;
    let s = desktopState.createInitialDesktopState(false);

    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: {
        type: "trust_mismatch_detected",
        peer_id: peerA,
        pinned_fingerprint: pinned,
        received_fingerprint: received,
        persist_failed: false,
      },
    });
    assert.equal(s.peers[peerA].trustState, "MismatchLocked");
    assert.equal(s.peers[peerA].pinnedFingerprint, pinned);
    assert.equal(s.peers[peerA].receivedFingerprint, received);
    assert.equal(s.peers[peerA].mismatchPersistFailed, false);
    assert.equal(s.trustStoreState, "healthy");
    assert.equal(fp.diffFingerprints(received, pinned).diffCount, 2);

    // Follow-up trust_changed("MismatchLocked") keeps the dual fingerprints intact.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "trust_changed", peer_id: peerA, visual_state: "MismatchLocked" },
    });
    assert.equal(s.peers[peerA].pinnedFingerprint, pinned);
    assert.equal(s.peers[peerA].receivedFingerprint, received);

    // Revoke clears stale mismatch fingerprints.
    s = desktopState.reduceDesktopState(s, {
      type: "CORE_EVENT",
      event: { type: "trust_changed", peer_id: peerA, visual_state: "Revoked" },
    });
    assert.equal(s.peers[peerA].trustState, "Revoked");
    assert.equal(s.peers[peerA].pinnedFingerprint, null);
    assert.equal(s.peers[peerA].receivedFingerprint, null);
    assert.equal(s.peers[peerA].mismatchPersistFailed, false);

    // persist_failed=true locks trustStoreState and populates persistentError.
    const failPersist = desktopState.reduceDesktopState(desktopState.createInitialDesktopState(false), {
      type: "CORE_EVENT",
      event: {
        type: "trust_mismatch_detected",
        peer_id: peerA,
        pinned_fingerprint: pinned,
        received_fingerprint: received,
        persist_failed: true,
      },
    });
    assert.equal(failPersist.peers[peerA].mismatchPersistFailed, true);
    assert.equal(failPersist.trustStoreState, "corrupt_or_unreadable");
    assert.equal(failPersist.persistentError.code, "TrustMismatchPersistFailed");
  });

  it("G7: enforces z-index stack invariant (--gy-z-toast < --gy-z-modal) and suppresses toasts under alertdialog", () => {
    const tokensCss = readFileSync(resolve(webUiRoot, "../../docs/design/tokens.css"), "utf8");
    const tokensTs = readFileSync(resolve(webUiRoot, "../../docs/design/tokens.generated.ts"), "utf8");
    const readCssZ = (name) => {
      const m = tokensCss.match(new RegExp(`--gy-z-${name}:\\s*(\\d+)`));
      assert.ok(m !== null && m[1] !== undefined, `missing --gy-z-${name} in tokens.css`);
      return Number(m[1]);
    };
    const zBase = readCssZ("base");
    const zSticky = readCssZ("sticky");
    const zPopover = readCssZ("popover");
    const zToast = readCssZ("toast");
    const zModal = readCssZ("modal");
    assert.deepEqual([zBase, zSticky, zPopover, zToast, zModal], [0, 100, 200, 250, 300]);
    assert.ok(zBase < zSticky && zSticky < zPopover && zPopover < zToast && zToast < zModal);
    assert.match(tokensTs, /"--gy-z-toast":\s*"250"/);
    assert.match(tokensTs, /"--gy-z-modal":\s*"300"/);

    const q = toast.pushToast(
      toast.createToastQueue(),
      { id: "queued-1", message: "后台已完成", tone: "info" },
      0,
    );
    assert.deepEqual(toast.getVisibleToasts(q, true), []);
    assert.equal(q.items.length, 1);
    assert.equal(toast.getVisibleToasts(q, false).length, 1);

    const suppressedHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ToastStack, {
        items: q.items,
        suppressed: true,
        onDismiss: () => {},
      }),
    );
    assert.equal(suppressedHtml, "");

    const visibleHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ToastStack, {
        items: q.items,
        suppressed: false,
        onDismiss: () => {},
      }),
    );
    assert.ok(visibleHtml.includes('role="status"'));
    assert.ok(visibleHtml.includes("后台已完成"));

    const mainSrc = readFileSync(resolve(webUiRoot, "desktop/main.tsx"), "utf8");
    assert.match(mainSrc, /highRiskAlertDialogOpen\s*=\s*[\s\S]*httpCompatDialogOpen[\s\S]*mismatchRevokePeerId/);
    assert.match(mainSrc, /<ToastStack[\s\S]*suppressed=\{highRiskAlertDialogOpen\}/);
  });

  it("G8: sets TOAST_AUTO_DISMISS_MS strictly to 4000ms", () => {
    assert.equal(toast.TOAST_AUTO_DISMISS_MS, 4000);
    const q = toast.pushToast(
      toast.createToastQueue(),
      { id: "ttl", message: "hello", tone: "info" },
      0,
    );
    assert.equal(toast.pruneExpiredToasts(q, 3999).items.length, 1);
    assert.equal(toast.pruneExpiredToasts(q, 4000).items.length, 0);
  });

  it("G9: keeps FingerprintGrid cells strictly 4 hex chars without [≠] and exposes diff via class and aria-label", () => {
    const pinned = "a".repeat(64);
    const received = `${"a".repeat(60)}bbbb`;
    const gridHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.FingerprintGrid, { hex: received, compareHex: pinned }),
    );
    assert.equal(gridHtml.includes("[≠]"), false);
    const cellMatches = [...gridHtml.matchAll(/<span class="([^"]*gy-fp-cell[^"]*)"[^>]*aria-label="([^"]+)"[^>]*>([^<]+)<\/span>/g)];
    assert.equal(cellMatches.length, 16);
    for (const match of cellMatches) {
      assert.match(match[3] ?? "", /^[0-9a-f]{4}$/);
    }
    const diffCell = cellMatches[15];
    assert.ok(diffCell !== undefined);
    assert.ok((diffCell[1] ?? "").includes("gy-fp-cell-diff"));
    assert.equal(diffCell[2], "第 16 组 bbbb，不一致");

    const dialogHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.MismatchRevokeDialog, {
        peerId: "c".repeat(64),
        deviceName: "测试设备",
        pinnedFingerprint: pinned,
        receivedFingerprint: received,
        persistFailed: false,
        onCancel: () => {},
        onConfirmRevoke: () => {},
      }),
    );
    assert.equal(dialogHtml.includes("[≠]"), false);
  });

  it("G11: restricts canSelectFanoutPeer strictly to Trusted with readable trust store", () => {
    const states = [
      "Untrusted",
      "Pending",
      "Trusted",
      "Revoked",
      "MismatchLocked",
      "StoreCorruptOrUnreadable",
    ];
    for (const st of states) {
      for (const readable of [true, false]) {
        const expected = st === "Trusted" && readable === true;
        assert.equal(
          trust.canSelectFanoutPeer(st, readable),
          expected,
          `canSelectFanoutPeer(${st}, ${readable}) must be ${expected}`,
        );
      }
    }
    assert.equal(trust.getFanoutBlockReason("Trusted", true), null);
    assert.equal(trust.getFanoutBlockReason("Untrusted", true), "未配对");
    assert.equal(trust.getFanoutBlockReason("Pending", true), "未配对");
    assert.equal(trust.getFanoutBlockReason("Revoked", true), "未配对");
    assert.equal(trust.getFanoutBlockReason("MismatchLocked", true), "身份不一致已锁定");
    assert.equal(trust.getFanoutBlockReason("StoreCorruptOrUnreadable", true), "配对记录不可读");
    assert.equal(trust.getFanoutBlockReason("Trusted", false), "配对记录不可读");

    const fanoutSrc = readFileSync(resolve(webUiRoot, "desktop/views/FanoutQueueView.tsx"), "utf8");
    assert.match(fanoutSrc, /canSelectFanoutPeer\(/);
    assert.match(fanoutSrc, /getFanoutBlockReason\(/);
  });

  it("G12: renders port-qualified HTTPS fallback URLs in HttpCompatAlertDialog without QR code or 安全 copy", () => {
    const html = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.HttpCompatAlertDialog, {
        open: true,
        httpsUrls: [
          "https://192.168.1.20:38443",
          "https://10.0.0.5:38443",
          "http://192.168.1.20:38080",
        ],
        onKeepHttps: () => {},
        onConfirmEnable: () => {},
      }),
    );
    assert.ok(html.includes("https://192.168.1.20:38443"));
    assert.ok(html.includes("https://10.0.0.5:38443"));
    assert.equal(html.includes("http://192.168.1.20:38080"), false);
    assert.equal(html.includes("安全"), false);
    assert.equal(html.includes("<canvas"), false);
    assert.equal(/qrcode/i.test(html), false);
    for (const svgMatch of html.matchAll(/<svg\b[^>]*>/g)) {
      assert.ok((svgMatch[0] ?? "").includes("gy-icon"), `unexpected non-icon SVG in HttpCompatAlertDialog: ${svgMatch[0]}`);
    }

    const mainSrc = readFileSync(resolve(webUiRoot, "desktop/main.tsx"), "utf8");
    assert.match(mainSrc, /<HttpCompatAlertDialog[\s\S]*httpsUrls=\{state\.portal\.urls\}/);
  });

  it("covers T-020 main path and 5 high-risk anomaly flows", () => {
    const noopActions = {
      runCommand: async () => true,
      pickFilesAndQueue: async () => {},
      pickFilesForPeer: async () => {},
      pickReceiveDir: async () => {},
      toggleCompatPublishMode: async () => {},
      runExportBackup: async () => {},
      copyText: async () => {},
      sendChatWithOnDemandProbe: async () => {},
      stageOrSendFilesToPeer: async () => {},
      rescanPeers: async () => {},
      dispatch: () => {},
    };
    const peerA = "a".repeat(64);
    const peerB = "b".repeat(64);
    const peerC = "c".repeat(64);

    // 1. Default-collapsed fingerprint disclosure in SasPairingDialog vs default-expanded in MismatchRevokeDialog.
    const sasHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.SasPairingDialog, {
        peerId: peerA,
        deviceName: "隔壁电脑",
        code: "123456",
        pendingFilesCount: 2,
        onConfirm: () => {},
        onMismatch: () => {},
        onCancel: () => {},
      }),
    );
    assert.ok(sasHtml.includes("展开核对完整设备指纹（64 位）"));
    assert.equal(sasHtml.includes("gy-fp-grid"), false);
    assert.ok(sasHtml.includes("完成配对后将立即发送这 2 个文件"));

    // 2. Offline on-demand send: button stays enabled for offline Trusted peer, failure keeps draft.
    let offlineState = desktopState.createInitialDesktopState(false);
    offlineState = desktopState.reduceDesktopState(offlineState, {
      type: "CORE_EVENT",
      event: { type: "peer_discovered", peer_id: peerA, device_name: "离线电脑", tcp_port: 35200, address: "192.168.1.5" },
    });
    offlineState = desktopState.reduceDesktopState(offlineState, {
      type: "CORE_EVENT",
      event: { type: "pairing_completed", peer_id: peerA },
    });
    offlineState = desktopState.reduceDesktopState(offlineState, { type: "SELECT_CHAT_PEER", peerId: peerA });
    const offlineHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ConversationsView, { state: offlineState, actions: noopActions }),
    );
    assert.match(offlineHtml, /<button[^>]*class="gy-btn gy-btn-primary"[^>]*>[\s\S]*?发送/);
    assert.equal(/<button[^>]*class="gy-btn gy-btn-primary"[^>]*disabled/.test(offlineHtml), false);

    offlineState = desktopState.reduceDesktopState(offlineState, {
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: peerA,
      body: "你好",
      tier: null,
    });
    offlineState = desktopState.reduceDesktopState(offlineState, {
      type: "START_OFFLINE_SEND_PROBE",
      peerId: peerA,
      kind: "chat",
      body: "你好",
    });
    offlineState = desktopState.reduceDesktopState(offlineState, {
      type: "MARK_OFFLINE_SEND_FAILED",
      peerId: peerA,
      statusNote: "未发送（对方不在线）",
    });
    assert.equal(offlineState.chatDraftsByPeer[peerA], "你好");
    assert.equal(offlineState.chatMessagesByPeer[peerA][0].status, "failed");
    assert.equal(offlineState.chatMessagesByPeer[peerA][0].statusNote, "未发送（对方不在线）");

    // 3. DiskPublishUnsupportedFs shows only folder-change recovery and no force-overwrite wording.
    const unsupState = desktopState.reduceDesktopState(offlineState, {
      type: "CORE_EVENT",
      event: { type: "error", code: "DiskPublishUnsupportedFs", detail: "fs unsupported", session_id: null },
    });
    const unsupHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ConversationsView, { state: unsupState, actions: noopActions }),
    );
    assert.ok(unsupHtml.includes("换一个接收文件夹"));
    assert.equal(unsupHtml.includes("强行覆盖"), false);

    // 4. Relay chat block keeps draft and shows file-send recovery.
    let relayState = desktopState.reduceDesktopState(offlineState, {
      type: "CORE_EVENT",
      event: { type: "peer_connection_changed", peer_id: peerA, path_tier: "Tier2PeerRelay", connected: true },
    });
    relayState = desktopState.reduceDesktopState(relayState, {
      type: "SET_CHAT_DRAFT",
      peerId: peerA,
      draft: "中继保留草稿",
    });
    const relayHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ConversationsView, { state: relayState, actions: noopActions }),
    );
    assert.ok(relayHtml.includes("经中继连接仅支持传文件，草稿已保留"));
    assert.ok(relayHtml.includes("中继保留草稿"));
    assert.ok(relayHtml.includes("发送文件"));

    // 5. PhonePortalView: HTTPS renders QR + default-expanded fingerprint + 60s lock; compat HTTP forbids QR.
    const portalHttpsState = {
      ...desktopState.createInitialDesktopState(false),
      nowMs: 1_000,
      portal: {
        running: true,
        urls: ["https://192.168.1.20:38443"],
        fingerprint_hex: "f".repeat(64),
        port: 38443,
        display_host: "192.168.1.20",
        current_pin: "654321",
        compat_enabled: false,
        compat_port: null,
        compat_pin: null,
        compat_expires_at_ms: null,
        locked_until_ms: "61000",
      },
    };
    const portalHttpsHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.PhonePortalView, { state: portalHttpsState, actions: noopActions }),
    );
    assert.ok(portalHttpsHtml.includes("data:image/svg+xml;charset=utf-8,"));
    assert.ok(portalHttpsHtml.includes("gy-fp-grid"));
    assert.ok(portalHttpsHtml.includes("已锁定 60 秒"));

    const portalCompatHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.PhonePortalView, {
        state: {
          ...portalHttpsState,
          portal: { ...portalHttpsState.portal, compat_enabled: true, compat_port: 38080, compat_pin: "111222" },
        },
        actions: noopActions,
      }),
    );
    assert.equal(portalCompatHtml.includes("data:image/svg+xml;charset=utf-8,"), false);
    assert.ok(portalCompatHtml.includes("明文 HTTP 兼容模式禁止生成二维码"));

    // 6. FilesView Wave 2 B18: zero primary filled buttons, real DB records, honest missing dimming, zero disk delete copy.
    let filesState = desktopState.createInitialDesktopState(false);
    filesState = desktopState.reduceDesktopState(filesState, {
      type: "CORE_EVENT",
      event: {
        type: "received_files_page",
        items: [
          {
            item_id: `${"1".repeat(32)}:0`,
            session_id: "1".repeat(32),
            file_index: 0,
            file_name: "notes.pdf",
            rel_path: "docs/notes.pdf",
            source_kind: "web_portal",
            peer_id: null,
            source_label: "手机网页上传",
            category: "document",
            size_bytes: "2048",
            saved_at_ms: "1766640000000",
            exists_on_disk: true,
          },
          {
            item_id: `${"2".repeat(32)}:0`,
            session_id: "2".repeat(32),
            file_index: 0,
            file_name: "gone.png",
            rel_path: "gone.png",
            source_kind: "p2p",
            peer_id: peerA,
            source_label: "测试电脑",
            category: "image",
            size_bytes: "4096",
            saved_at_ms: "1766639900000",
            exists_on_disk: false,
          },
        ],
        has_more: false,
        next_before_sort_key: null,
        next_before_item_id: null,
        total_matched: "2",
      },
    });
    const filesHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.FilesView, { state: filesState, actions: noopActions }),
    );
    assert.equal(filesHtml.includes("gy-btn-primary"), false);
    assert.ok(filesHtml.includes("notes.pdf"));
    assert.ok(filesHtml.includes("gone.png"));
    assert.ok(filesHtml.includes("文件已移动或删除"));
    assert.ok(filesHtml.includes("移除记录不会删除硬盘上的文件"));
    assert.equal(filesHtml.includes("安全"), false);

    // 6b. relay_invite_issued stores transiently without pushing any toast.
    const beforeInviteToasts = filesState.toasts.items.length;
    const afterInvite = desktopState.reduceDesktopState(filesState, {
      type: "CORE_EVENT",
      event: {
        type: "relay_invite_issued",
        role: "sender",
        invite_code: "GYR1-secret-placeholder",
      },
    });
    assert.equal(afterInvite.issuedRelayInvites.sender, "GYR1-secret-placeholder");
    assert.equal(afterInvite.toasts.items.length, beforeInviteToasts);

    // 7. Strict bucket dedup & timeline merge & IP priority sorting.
    const dedupState = desktopState.reduceDesktopState(
      desktopState.reduceDesktopState(offlineState, {
        type: "CORE_EVENT",
        event: { type: "peer_discovered", peer_id: peerB, device_name: "待配对", tcp_port: 35200, address: "192.168.1.9" },
      }),
      {
        type: "CORE_EVENT",
        event: { type: "peer_discovered", peer_id: peerC, device_name: "待处理", tcp_port: 35200, address: "192.168.1.8" },
      },
    );
    const knownHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ConversationsView, { state: { ...dedupState, conversationsTab: "known" }, actions: noopActions }),
    );
    const knownRail = knownHtml.match(/<aside class="gy-peer-list-pane"[\s\S]*?<\/aside>/)?.[0] ?? "";
    assert.ok(knownRail.includes("离线电脑"));
    assert.equal(knownRail.includes("待配对"), false);

    const nearbyHtml = ssr.renderToStaticMarkup(
      ssr.createElement(ssr.ConversationsView, { state: { ...dedupState, conversationsTab: "nearby" }, actions: noopActions }),
    );
    const nearbyRail = nearbyHtml.match(/<aside class="gy-peer-list-pane"[\s\S]*?<\/aside>/)?.[0] ?? "";
    assert.ok(nearbyRail.includes("待配对"));
    assert.equal(nearbyRail.includes("离线电脑"), false);

    const merged = ssr.buildPeerTimeline(
      peerA,
      [
        { msgId: "m1", peerId: peerA, direction: "out", body: "hi", utcMs: "200", tier: 0, status: "sent", errorCode: null },
        { msgId: "m1", peerId: peerA, direction: "out", body: "hi", utcMs: "200", tier: 0, status: "sent", errorCode: null },
      ],
      {},
      [],
      [{ id: "s1", peerId: peerA, timestampMs: 100, text: "已配对", tone: "neutral" }],
    );
    assert.equal(merged.length, 2);
    assert.equal(merged[0].kind, "system");
    assert.equal(merged[1].kind, "chat");

    const partitioned = ssr.partitionLanCandidates([
      { address: "172.17.0.1", interface_name: "docker0", kind: "virtual" },
      { address: "192.168.1.10", interface_name: "wlp2s0", kind: "recommended" },
    ]);
    assert.equal(partitioned.recommended.address, "192.168.1.10");
    assert.equal(partitioned.folded.length, 1);
  });
});
