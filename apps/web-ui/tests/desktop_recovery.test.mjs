// SPDX-License-Identifier: MIT OR Apache-2.0
// Exercise real desktop reducers, Tauri boundary and React render paths with no browser or network.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdtempSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const dir = mkdtempSync(join(tmpdir(), "gy-recovery-"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
const outfile = join(dir, "test.cjs");
await build({
  stdin: {
    resolveDir: resolve(dirname(fileURLToPath(import.meta.url)), ".."),
    contents: [
      'export {createElement} from "react";',
      'export {renderToStaticMarkup} from "react-dom/server";',
      'export * from "./desktop/state.ts";',
      'export {SasPairingDialog} from "./desktop/components.tsx";',
      'export * from "./desktop/service_session.ts";',
      'export * from "./desktop/bridge.ts";',
      'export * from "./desktop/timeline/timeline_model.ts";',
      'export * from "./desktop/timeline/InquiryPreviewCard.tsx";',
      'export * from "./desktop/views/ConversationsView.tsx";',
      'export * from "./desktop/views/FanoutQueueView.tsx";',
      'export * from "./desktop/views/FilesView.tsx";',
      'export * from "./desktop/settings/PreferencesSection.tsx";',
      'export * from "./desktop/settings/RelaySection.tsx";',
      'export {decodeCard} from "./shared/connect_card.ts";',
      'export {encodeRelayInvite} from "./shared/relay_invite.ts";',
      'export {coreEventSchema} from "./shared/schemas.ts";',
    ].join("\n"),
    loader: "ts",
  },
  platform: "node", target: ["node22"], jsx: "automatic", format: "cjs", bundle: true, outfile,
});
const ui = createRequire(import.meta.url)(outfile);
const a = "a".repeat(64);
const b = "b".repeat(64);
const local = "d".repeat(64);
const address = "192.168.5.12";
const starting = {
  type: "started", device_id: local, listen_port: 31234,
  history_available: true, trust_store_state: "healthy", receive_dir_set: true,
};
const discovery = { type: "discovery_state_changed", listening: true, port_is_default: true };
const fresh = () => ({ ...ui.createInitialDesktopState(false), nowMs: 1_000 });
const action = (s, type, data = {}) => ui.reduceDesktopState(s, { type, ...data });
const event = (s, type, data = {}) => action(s, "CORE_EVENT", { event: { type, ...data } });
const discovered = (s, peer_id = a, source = "broadcast") => event(s, "peer_discovered", {
  peer_id, device_name: "同学的电脑", address, tcp_port: 31234, source,
});
const trusted = (s, peer_id = a) => event(discovered(s, peer_id), "pairing_completed", { peer_id });
const render = (Component, state) => ui.renderToStaticMarkup(ui.createElement(Component, { state, actions: {} }));
const turn = () => new Promise((resolve) => setImmediate(resolve));

function shell(t, invoke) {
  const listeners = new Map();
  const calls = [];
  let state = fresh();
  const emit = (payload) => listeners.get("core-event")?.({ payload });
  const mockWindow = { setTimeout, clearTimeout, __TAURI__: {
    core: {
      invoke: async (name, args) => {
        calls.push(args?.command?.type ?? name);
        return invoke(name, args, emit);
      },
    },
    event: {
      listen: async (name, handler) => {
        calls.push(name);
        listeners.set(name, handler);
        return () => { if (listeners.get(name) === handler) listeners.delete(name); };
      },
    },
  } };
  globalThis.window = mockWindow;
  const dispatch = (act) => { state = ui.reduceDesktopState(state, act); };
  const session = ui.connectDesktopService(dispatch, () => state, () => {});
  t.after(() => {
    globalThis.window = mockWindow;
    session.close();
    delete globalThis.window;
  });
  return { session, emit, calls, listeners, state: () => state };
}

test("B01/B06/B10: live snapshot follows listeners, no recursive Started, only newest PIN can win", async (t) => {
  let oldSnapshot;
  let portalReads = 0;
  const mock = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      emit(discovery);
      return { ...ui.PREVIEW_HOST_ENV, platform: "linux", receive_dir: "/live" };
    }
    if (cmd === "portal_snapshot") {
      portalReads++;
      if (portalReads === 2) return new Promise((resolve) => { oldSnapshot = resolve; });
      return { ...ui.DISCONNECTED_PORTAL_SNAPSHOT, running: true, current_pin: portalReads === 1 ? "123456" : "654321" };
    }
    if (args.command.type === "get_preferences") {
      emit({ type: "preferences_snapshot", values: { ...ui.DEFAULT_PREFERENCES, presence_auto_refresh: false } });
    }
  });
  await turn();
  assert.deepEqual(mock.calls.slice(0, 3), ["core-event", "native-file-drop", "host_env"]);
  assert.equal(mock.state().serviceStatus, "connected");
  assert.equal(mock.state().discoveryListening, true);
  assert.equal(mock.state().listenPort, 31234);
  assert.equal(mock.state().preferencesLoaded, true);
  assert.equal(ui.mayRefreshPresence(mock.state()), false);
  mock.emit(starting);
  assert.equal(mock.calls.filter((name) => name === "host_env").length, 1);
  assert.equal(mock.calls.filter((name) => name === "get_preferences").length, 1);
  mock.emit({ type: "web_portal_session_authorized", verified: true });
  assert.equal(mock.state().portal.current_pin, null);
  mock.emit({ type: "web_portal_session_authorized", verified: false });
  await turn();
  assert.equal(mock.state().portal.current_pin, "654321");
  oldSnapshot({ ...ui.DISCONNECTED_PORTAL_SNAPSHOT, current_pin: "111111" });
  await turn();
  assert.equal(mock.state().portal.current_pin, "654321");
  mock.session.close();
  assert.equal(mock.listeners.size, 0);
});

test("B11: failure detaches listeners, cancelled bootstrap releases late listener, corrupt trust remains repairable", async (t) => {
  const cancelled = shell(t, () => assert.fail("closed session must not read snapshots"));
  cancelled.session.close();
  await turn();
  assert.equal(cancelled.listeners.size, 0);
  const failed = shell(t, () => { throw Error("unavailable"); });
  await turn();
  assert.equal(failed.state().serviceStatus, "disconnected");
  assert.equal(failed.listeners.size, 0);
  const repair = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit({ ...starting, trust_store_state: "corrupt_or_unreadable" });
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    assert.notEqual(args.command.type, "list_known_peers");
  });
  await turn();
  assert.equal(repair.state().serviceStatus, "connected");
  assert.equal(ui.isTrustNotice(repair.state().persistentError), true);
  repair.emit(starting);
  assert.equal(repair.state().persistentError, null);
});

test("B11: missing Tauri event API and invalid listener ID both fail explicitly", async (t) => {
  const previous = globalThis.window;
  t.after(() => { if (previous === undefined) delete globalThis.window; else globalThis.window = previous; });
  const internals = { invoke: async () => null };
  globalThis.window = { __TAURI_INTERNALS__: internals };
  await assert.rejects(ui.subscribeEvents(() => {}));
  const released = [];
  Object.assign(internals, { transformCallback: () => 47, unregisterCallback: (id) => released.push(id) });
  await assert.rejects(ui.subscribeEvents(() => {}));
  assert.deepEqual(released, [47]);
});

test("B11/S2: a new WebView gets a single history warning even after Core emitted its one error", async (t) => {
  const degraded = { ...starting, history_available: false };
  const live = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(degraded);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "list_recent_conversations") {
      emit({ type: "recent_conversations_snapshot", conversations: [], truncated: false });
    }
    if (args.command.type === "list_received_files") {
      emit({ type: "received_files_page", items: [], has_more: false,
        next_before_item_id: null, next_before_sort_key: null, total_matched: "0" });
    }
  });
  await turn();
  assert.equal(live.state().serviceStatus, "connected");
  assert.equal(live.state().historyAvailable, false);
  const files = render(ui.FilesView, live.state());
  assert.equal(files.match(/历史记录暂时不可用/g)?.length, 1);
  assert.match(files, /设置可能无法保存/);
  assert.doesNotMatch(files, /暂无已完整保存|没有符合当前筛选/);
  const warning = { type: "error", code: "HistoryStoreCorrupt", detail: "history unavailable", session_id: null };
  live.emit(warning);
  live.emit(degraded);
  live.emit({ type: "peer_timeline_page", peer_id: a, items: [], has_more: false,
    next_before_ms: null, next_before_id: null, next_before_kind: null });
  const selected = action(trusted(live.state()), "SELECT_CHAT_PEER", { peerId: a });
  assert.equal(render(ui.ConversationsView, selected).match(/历史记录暂时不可用/g)?.length, 1);
  assert.equal(live.state().toasts.items.length, 0);
  live.emit(starting);
  assert.equal(live.state().historyDegradedNotice, null);
  assert.equal(live.state().historyAvailable, true);
  assert.match(render(ui.FilesView, live.state()), /暂无已完整保存/);
  live.emit(warning);
  assert.ok(live.state().historyDegradedNotice);
  assert.equal(live.state().toasts.items.length, 0);
  live.emit({ ...degraded, trust_store_state: "corrupt_or_unreadable" });
  assert.ok(ui.isTrustNotice(live.state().persistentError));
  assert.doesNotMatch(live.state().persistentError.detail, /历史.*可.*查看/);
});

test("B11: corrupt preference keeps service and trust repair live, polling waits for a valid snapshot", async (t) => {
  for (const trustBroken of [false, true]) {
    let repaired = false;
    const live = shell(t, (cmd, args, emit) => {
      if (cmd === "host_env") {
        emit(trustBroken ? { ...starting, trust_store_state: "corrupt_or_unreadable" } : starting);
        return ui.PREVIEW_HOST_ENV;
      }
      if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
      if (args.command.type === "get_preferences") {
        if (!repaired) throw trustBroken ? Error("CodecError: motion") : "CodecError: motion";
        emit({ type: "preferences_snapshot", values: { ...ui.DEFAULT_PREFERENCES, motion: "reduced" } });
      }
    });
    await turn();
    assert.equal(live.state().serviceStatus, "connected");
    assert.equal(live.state().unreadablePreference, "motion");
    assert.equal(live.state().preferencesLoaded, false);
    assert.equal(ui.mayRefreshPresence(live.state()), false);
    assert.equal(live.calls.includes("list_known_peers"), !trustBroken);
    assert.equal(ui.isTrustNotice(live.state().persistentError), trustBroken);
    assert.equal(live.listeners.size, 2);
    repaired = true;
    live.emit({ type: "preference_updated", key: "motion", value: "reduced" });
    await turn();
    assert.equal(live.state().preferencesLoaded, true);
    assert.equal(live.state().unreadablePreference, null);
    assert.equal(ui.mayRefreshPresence(live.state()), !trustBroken);
    assert.equal(ui.isTrustNotice(live.state().persistentError), trustBroken);
    live.session.close();
  }
});

test("B11: unrelated codec errors, malformed replies and dropped IPC still disconnect", async (t) => {
  for (const failure of ["CodecError: invalid", "CodecError: motion extra", Error("core command channel is closed")]) {
    const broken = shell(t, (cmd, args, emit) => {
      if (cmd === "host_env") {
        emit(starting);
        return ui.PREVIEW_HOST_ENV;
      }
      if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
      if (args.command.type === "get_preferences") throw failure;
    });
    await turn();
    assert.equal(broken.state().serviceStatus, "disconnected");
    assert.equal(broken.listeners.size, 0);
    assert.equal(broken.state().unreadablePreference, null);
  }
});

test("B02: pairing confirmation previews only the first filename of the matching attempt", () => {
  const preview = (path, modal = { peerId: a, code: "123456" }) => {
    const pending = { peerId: a, code: "123456", paths: [path, "/private/second.txt"] };
    const props = ui.pairingFilePreview({ pendingUnpairedSend: pending, pairingModal: modal });
    return ui.renderToStaticMarkup(ui.createElement(ui.SasPairingDialog, { ...modal, deviceName: "同学电脑", ...props }));
  };
  for (const path of ["/private/讲义.pdf", "C:\\private\\讲义.pdf", "\\\\host\\private\\讲义.pdf", "Z:讲义.pdf"]) {
    const html = preview(path);
    assert.match(html, /完成配对后将立即发送这 2 个文件/);
    assert.match(html, /<bdi [^>]*title="讲义.pdf">讲义.pdf<\/bdi>/);
    assert.doesNotMatch(html, /private|second\.txt|host\\|[CZ]:|gy-fp-grid/);
  }
  const long = "讲义".repeat(100) + ".pdf";
  assert.ok(preview("/private/" + long).includes('class="gy-path-text" title="' + long + '"'));
  const controls = preview("/private/第\n一\u0000章\u202E<test>\u2069.pdf");
  assert.match(controls, /第�一�章�&lt;test&gt;�\.pdf/);
  assert.doesNotMatch(controls, /private|[\u0000\u202E\u2069]|<test>/);
  assert.doesNotMatch(preview("/private/"), /private|<bdi/);
  for (const modal of [{ peerId: b, code: "123456" }, { peerId: a, code: "654321" }]) {
    assert.doesNotMatch(preview("/private/讲义.pdf", modal), /讲义|完成配对后/);
  }
});

test("B02/V03: only the matching confirmed attempt can release staged files, never a trust snapshot", () => {
  const pending = { peerId: a, id: 1, paths: ["/tmp/a"], expiresAtMs: 2000 };
  const stage = action(discovered(fresh()), "SET_PENDING_UNPAIRED_SEND", { pending });
  const open = action(stage, "SET_MY_DEVICE_SHEET", { open: true });
  const code = event(open, "pairing_code", { peer_id: a, code: "123456" });
  assert.equal(code.myDeviceSheetOpen, false);
  assert.equal(action(code, "SET_HTTP_COMPAT_DIALOG", { open: true }).httpCompatDialogOpen, false);
  const confirmed = action(code, "CONFIRM_STAGED_PAIRING", { peerId: a, code: "123456" });
  const ack = action(confirmed, "ACCEPT_STAGED_PAIRING", { id: 1 });
  const trust = event(ack, "trust_changed", { peer_id: a, visual_state: "Trusted" });
  assert.equal(trust.pendingUnpairedSend.ready, undefined);
  assert.equal(event(trust, "pairing_completed", { peer_id: b }).pendingUnpairedSend.ready, undefined);
  assert.equal(event(code, "pairing_completed", { peer_id: a }).pendingUnpairedSend, null);
  const ready = event(trust, "pairing_completed", { peer_id: a });
  assert.equal(ready.pendingUnpairedSend.ready, true);
  const consumed = action(ready, "CLEAR_STAGED_PAIRING", { id: 1 });
  assert.equal(event(consumed, "pairing_completed", { peer_id: a }).pendingUnpairedSend, null);
  for (const failed of [
    action(ack, "CLEAR_STAGED_PAIRING", { id: 1 }),
    action(ack, "SET_PAIRING_MODAL", { modal: null }),
    event(ack, "pairing_failed", { peer_id: a, code: "SasMismatch" }),
    event(ack, "pairing_failed", { peer_id: null, code: "SasMismatch" }),
    event(ack, "trust_changed", { peer_id: a, visual_state: "Revoked" }),
    event(ack, "trust_changed", { peer_id: a, visual_state: "MismatchLocked" }),
    event(ack, "trust_mismatch_detected", { peer_id: a, persist_failed: true, received_fingerprint: b, pinned_fingerprint: a }),
    event(ack, "error", { code: "TrustPinsCorrupted", detail: "", session_id: null }),
    action(ack, "TICK_CLOCK", { nowMs: 2000 }),
    action(ack, "SERVICE_DISCONNECTED"),
  ]) {
    assert.equal(failed.pendingUnpairedSend, null);
    assert.equal(event(failed, "pairing_completed", { peer_id: a }).pendingUnpairedSend, null);
  }
});

test("B03: retain rejected files for retry, prune revoked fanout targets and preserve later selections", () => {
  const paired = trusted(trusted(fresh()), b);
  const failed = action(paired, "FILE_SEND_RESULT", { peerId: a, paths: ["/a"], ok: false });
  assert.match(render(ui.ConversationsView, failed), /重试发送/);
  const later = action(failed, "FILE_SEND_RESULT", { peerId: a, paths: ["/b"], ok: false });
  const retry = action(later, "FILE_SEND_RESULT", { peerId: a, paths: ["/a"], ok: true });
  assert.deepEqual(retry.failedFilesByPeer[a], ["/b"]);
  const selected = action(paired, "SELECT_FIRST_TEN_FANOUT");
  const locked = event(selected, "trust_changed", { peer_id: b, visual_state: "MismatchLocked" });
  assert.deepEqual(locked.fanoutSelectedPeerIds, [a]);
});

test("B04: identical rapid messages, immediate rejection, timeout, late acknowledgement and retry preserve newer text", () => {
  const submit = (s, correlationId, retryOf) => action(s, "ADD_LOCAL_CHAT_SENDING", {
    peerId: a, body: "你好", tier: null, correlationId, retryOf,
  });
  const fail = (s, correlationId, timedOut) => action(s, "CHAT_SEND_FAILED", {
    peerId: a, correlationId, timedOut, statusNote: "未发送",
  });
  const sent = (s, correlation_id) => event(s, "chat_sent", { correlation_id, peer_id: a, msg_id: "ack-" + correlation_id });
  const two = submit(submit(trusted(fresh()), "one"), "two");
  const first = fail(two, "one", false);
  assert.deepEqual(first.chatMessagesByPeer[a].map((m) => m.status), ["failed", "sending"]);
  assert.equal(first.chatDraftsByPeer[a], "");
  assert.deepEqual(Object.keys(first.pendingChatByCorrelationId), ["two"]);
  const timedOut = fail(first, "two", true);
  assert.equal(timedOut.chatDraftsByPeer[a], "你好");
  assert.deepEqual(timedOut.pendingChatByCorrelationId, {});
  const late = sent(timedOut, "two");
  assert.equal(late.chatMessagesByPeer[a][1].status, "sent");
  assert.equal(late.chatDraftsByPeer[a], "");
  assert.equal(fail(late, "two", true).chatDraftsByPeer[a], "");
  const edit = action(timedOut, "SET_CHAT_DRAFT", { peerId: a, draft: "另一条消息" });
  const retry = submit(edit, "three", "one");
  assert.equal(sent(retry, "two").chatDraftsByPeer[a], "另一条消息");
  assert.equal(fail(retry, "three", false).chatDraftsByPeer[a], "另一条消息");
  const delayedFailure = event(late, "chat_failed", { msg_id: "ack-two", code: "IoError" });
  assert.equal(delayedFailure.chatDraftsByPeer[a], "你好");
  assert.equal(event(delayedFailure, "chat_delivered", { msg_id: "ack-two", status: "Delivered" }).chatMessagesByPeer[a][1].status, "failed");
});

test("B05/V06: effective directory beats stored default and directory controls lock during portal operation", () => {
  const live = action(fresh(), "SET_HOST_ENV", { env: { ...ui.PREVIEW_HOST_ENV, receive_dir: "/live" }, isPreview: false });
  const prefs = event(live, "preferences_snapshot", { values: { ...ui.DEFAULT_PREFERENCES, receive_dir: "/stored" } });
  assert.equal(prefs.receiveDirOverride, "/live");
  const html = render(ui.PreferencesSection, { ...prefs, portal: { ...prefs.portal, running: true } });
  assert.match(html, /id="gy-settings-receive-dir"[^>]*disabled[^>]*value="\/live"/);
  assert.match(html, /<button[^>]*disabled[^>]*>选择文件夹/);
  assert.match(html, /<button[^>]*disabled[^>]*>保存路径/);
  assert.equal(action(prefs, "SET_RECEIVE_DIR_LOCAL", { path: "/new" }).preferences.receive_dir, "/new");
});

test("desktop failures point to the real diagnostic or folder action, and the file empty state explains removal once", () => {
  const paired = action(trusted(fresh()), "SET_INSPECTOR_OPEN", { open: true });
  const failed = event(paired, "chat_failed", { msg_id: null, code: "NoReachablePath" });
  assert.match(failed.lastError.detail, /暂时连不上对方.*设备详情.*运行排查/);
  const inspector = render(ui.ConversationsView, failed);
  assert.match(inspector, /设备详情/);
  assert.match(inspector, /运行排查/);
  const blocked = event(paired, "error", { code: "DiskPublishUnsupportedFs", detail: "", session_id: null });
  const html = render(ui.ConversationsView, blocked);
  assert.match(html, /无法保证不覆盖同名文件，已停止保存/);
  assert.equal(html.match(/换一个接收文件夹/g)?.length, 1);
  assert.doesNotMatch(html, /无覆盖原子写入/);
  const empty = render(ui.FilesView, fresh());
  assert.match(empty, /暂无已完整保存的接收记录/);
  assert.equal(empty.match(/移除记录不会删除/g)?.length, 1);
});

test("B08: global removals only subtract confirmed matches while waiting for the filtered refresh", () => {
  const state = { ...fresh(), receivedFilesTotalMatched: "54", receivedFiles: [{ item_id: "in-page" }] };
  const result = event(state, "received_records_removed", { removed_item_ids: ["in-page", "elsewhere"], skipped_item_ids: ["skip"] });
  assert.equal(result.receivedFilesTotalMatched, "53");
  assert.deepEqual(result.receivedFiles, []);
  assert.match(result.toasts.items[0].message, /跳过 1 条/);
});

test("B08: a missing row and the all-pages action have distinct labels and preserve files", () => {
  const file = {
    item_id: a.slice(0, 32) + ":0", session_id: a.slice(0, 32), file_index: 0, file_name: "讲义.pdf",
    rel_path: "讲义.pdf", size_bytes: "5", saved_at_ms: "1000", source_kind: "p2p", peer_id: b,
    source_label: "电脑 B", category: "document", exists_on_disk: false,
  };
  const state = { ...fresh(), receivedFiles: [file], receivedFilesTotalMatched: "1" };
  const html = render(ui.FilesView, state);
  assert.match(html, /<header[^>]*>.*清除全部失效记录.*<\/header>/);
  assert.equal(html.match(/清除失效记录/g)?.length, 1);
  assert.match(html, /gy-file-row-missing.*文件已移动或删除.*清除失效记录/);
  assert.match(html, /移除记录不会删除硬盘上的文件/);
  assert.doesNotMatch(render(ui.FilesView, { ...state, receivedFiles: [{ ...file, exists_on_disk: true }] }), /清除.*失效记录/);
});

const inquire = (s, id, ip = address) => action(s, "START_INQUIRY", { id, address: ip, atMs: s.nowMs });
const tick = (s, nowMs) => action(s, "TICK_CLOCK", { nowMs });

test("B09/B13: one pending inquiry, timeout, distinct reasons and an already-paired preview", () => {
  const inquiry = inquire(trusted(fresh()), 1);
  assert.match(render(ui.ConversationsView, { ...inquiry, conversationsTab: "nearby" }), /disabled="">询问中/);
  const timeout = action(inquiry, "TICK_CLOCK", { nowMs: 4_000 });
  assert.equal(timeout.pendingInquiry, null);
  assert.equal(timeout.lastInquiryFailure.reason, "no_reply");
  for (const [reason, copy] of [["invalid_address", "地址无效"], ["rate_limited", "询问过于频繁"], ["discovery_unavailable", "暂时不可用"]]) {
    const failed = event(inquiry, "inquiry_failed", { address, reason });
    assert.ok(render(ui.ConversationsView, { ...failed, conversationsTab: "nearby" }).includes(copy));
  }
  const result = discovered(inquiry, a, "inquiry");
  assert.equal(result.pendingInquiry, null);
  const preview = render(ui.InquiryPreviewCard, result);
  assert.match(preview, /打开会话/);
  assert.doesNotMatch(preview, /发起配对/);
  assert.match(preview, /展开核对完整设备指纹（64 位）/);
});

test("B09: late A remains discoverable without settling B, replacing a card, or clearing a retry", () => {
  const reject = (s, id) => action(s, "INQUIRY_REJECTED", { id, message: "询问未能发起" });
  const failA = (s) => event(s, "inquiry_failed", { address, reason: "no_reply" });
  const replyA = (s) => discovered(s, a, "inquiry");
  const expired = tick(inquire(fresh(), 1), 4_000);
  assert.equal(replyA(expired).inquiryPreview, null);
  assert.equal(replyA(expired).lastInquiryFailure.reason, "no_reply");
  const other = "192.168.5.13";
  const waiting = inquire(tick(expired, 6_000), 2, other);
  const late = reject(failA(replyA(waiting)), 1);
  assert.deepEqual(late.peers[a].addresses, [address]);
  assert.equal(late.pendingInquiry.id, 2);
  assert.equal(late.inquiryPreview, null);
  assert.equal(late.lastInquiryFailure, null);
  assert.equal(late.toasts.items.length, 0);
  const result = event(late, "peer_discovered", {
    peer_id: b, device_name: "电脑 B", address: other, tcp_port: 31234, source: "inquiry",
  });
  assert.equal(result.pendingInquiry, null);
  assert.equal(replyA(result).inquiryPreview.peerId, b);
  const preview = { peerId: b, deviceName: "名片 B", addresses: [other], tcpPort: 31234, source: "card" };
  const card = action(expired, "SET_INQUIRY_PREVIEW", { preview });
  assert.deepEqual(reject(failA(replyA(card)), 1).inquiryPreview, preview);
  const retry = reject(inquire(tick(failA(expired), 6_000), 3), 1);
  assert.equal(retry.pendingInquiry.id, 3);
  const rejected = reject(retry, 3);
  assert.equal(rejected.pendingInquiry, null);
  assert.equal(rejected.toasts.items[0].message, "询问未能发起");
});

test("B09: five seconds between network inquiries, even on fast failure, never block local cards", () => {
  const pending = inquire(fresh(), 1);
  const other = "192.168.5.13";
  assert.equal(ui.inquiryBlock(pending, " gy1-example "), 0);
  assert.doesNotMatch(render(ui.ConversationsView, pending), /readonly=""[^>]*aria-label="输入对方 IP/i);
  const failed = event(pending, "inquiry_failed", { address, reason: "rate_limited" });
  assert.equal(ui.inquiryBlock(failed, address), 5);
  assert.equal(ui.inquiryBlock(failed, other, 5_999), 1);
  assert.equal(ui.inquiryBlock(failed, "GY1-example", 5_999), 0);
  assert.equal(inquire(tick(failed, 5_999), 2, other).pendingInquiry, null);
  assert.equal(inquire(tick(failed, 6_000), 2, other).pendingInquiry.id, 2);
  const success = discovered(pending, a, "inquiry");
  assert.equal(ui.inquiryBlock(success, address, 5_999), 1);
  assert.equal(ui.inquiryBlock(success, address, 6_000), 0);
  const card = { peerId: b, deviceName: "电脑 B", addresses: [other], tcpPort: 31234, source: "card" };
  const preview = action(pending, "SET_INQUIRY_PREVIEW", { preview: card });
  assert.deepEqual(discovered(preview, a, "inquiry").inquiryPreview, card);
  assert.equal(ui.inquiryBlock(preview, other), 5);
});

test("B09: same-IP retries wait for the old Core result, then accept only the new reply", () => {
  const expired = tick(inquire(fresh(), 1), 4_000);
  assert.equal(expired.lastInquiryFailure.reason, "no_reply");
  assert.equal(ui.inquiryBlock(expired, address), 2);
  const delayed = tick(expired, 6_000);
  assert.equal(ui.inquiryBlock(delayed, address), "waiting");
  assert.equal(inquire(delayed, 2).pendingInquiry, null);
  assert.equal(ui.inquiryBlock(delayed, "192.168.5.13"), 0);
  assert.equal(ui.inquiryBlock(delayed, "GY1-example"), 0);
  const oldFailure = event(delayed, "inquiry_failed", { address, reason: "rate_limited" });
  assert.equal(oldFailure.lastInquiryFailure.reason, "no_reply");
  const retry = inquire(oldFailure, 3);
  const oldAcknowledgement = action(retry, "INQUIRY_PUBLISHED", { id: 1, atMs: 6_001 });
  assert.equal(oldAcknowledgement.pendingInquiry.id, 3);
  const success = discovered(oldAcknowledgement, b, "inquiry");
  assert.equal(success.inquiryPreview.peerId, b);
  assert.equal(success.lastInquiryFailure, null);
  assert.equal(success.inquiriesInFlight.length, 0);
  const v6 = tick(inquire(fresh(), 1, "FD00:0:0:0:0:0:0:A"), 6_000);
  assert.equal(ui.inquiryBlock(v6, "fd00::a"), "waiting");
});

test("B09: bounded retention releases missing events and acknowledgements, including reverse IPC order", () => {
  const delayed = tick(inquire(fresh(), 1), 6_000);
  const ack = action(delayed, "INQUIRY_PUBLISHED", { id: 1, atMs: 6_000 });
  assert.equal(ui.inquiryBlock(ack, address, 6_999), "waiting");
  const failed = event(ack, "inquiry_failed", { address, reason: "no_reply" });
  assert.equal(ui.inquiryBlock(failed, address), 0);
  const retry = inquire(tick(ack, 7_000), 2);
  assert.equal(discovered(retry, a, "inquiry").inquiryPreview.peerId, a);
  const abandoned = tick(delayed, 31_000);
  assert.equal(abandoned.inquiriesInFlight.length, 0);
  assert.equal(ui.inquiryBlock(abandoned, address), 0);
  let many = fresh();
  for (let id = 1; id <= 12; id++) {
    many = inquire(tick(many, 1_000 + (id - 1) * 5_000), id, "192.168.5." + id);
    assert.ok(many.inquiriesInFlight.length <= 6);
  }
});

test("B09: equivalent IPv6 spellings match on both reply and failure, other addresses do not", () => {
  const target = "FD00:0000:0000:0000:0000:0000:0000:000A";
  const waiting = inquire(fresh(), 1, target);
  const reply = (ip) => event(waiting, "peer_discovered", {
    peer_id: b, device_name: "电脑 B", address: ip, tcp_port: 31234, source: "inquiry",
  });
  assert.equal(reply("fd00::b").pendingInquiry.id, 1);
  assert.equal(reply("fd00::a").inquiryPreview.peerId, b);
  const failed = event(waiting, "inquiry_failed", { address: "fd00::a", reason: "rate_limited" });
  assert.equal(failed.pendingInquiry, null);
  assert.equal(failed.lastInquiryFailure.reason, "rate_limited");
});

test("B10/B11: reconnect replays a live relay before cached direct peers without re-enabling chat", async (t) => {
  const live = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      emit({ type: "peer_connection_changed", peer_id: a, connected: true, path_tier: "Tier2PeerRelay" });
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "list_known_peers") {
      emit({ type: "known_peers_snapshot", truncated: false, peers: [{
        peer_id: a, display_name: "电脑 A", visual_state: "Trusted", presence: "unknown", last_addrs: [address],
        last_tier: "Tier0Direct", last_tcp_port: 31234,
      }] });
    }
  });
  await turn();
  const selected = action(live.state(), "SELECT_CHAT_PEER", { peerId: a });
  assert.equal(selected.serviceStatus, "connected");
  assert.equal(selected.peers[a].trustState, "Trusted");
  assert.equal(selected.peers[a].presence, "online");
  assert.equal(selected.peers[a].tier, 2);
  const html = render(ui.ConversationsView, selected);
  assert.match(html, /经中继连接仅支持传文件/);
  assert.doesNotMatch(html, /aria-label="输入消息"/);
});

test("B10: no probing before opt-in snapshot, no live tier from history, disconnect clears online", () => {
  const connected = action(fresh(), "SERVICE_CONNECTED");
  assert.equal(ui.mayRefreshPresence(connected), false);
  const prefs = event(connected, "preferences_snapshot", { values: ui.DEFAULT_PREFERENCES });
  assert.equal(ui.mayRefreshPresence(prefs), true);
  const remembered = event(prefs, "known_peers_snapshot", { truncated: false, peers: [{
    peer_id: a, display_name: "电脑", visual_state: "Trusted", presence: "unknown", last_addrs: [address],
    last_tier: "Tier2PeerRelay", last_tcp_port: 12345,
  }] });
  assert.equal(remembered.peers[a].tier, null);
  const live = event(remembered, "peer_connection_changed", { peer_id: a, path_tier: "Tier2PeerRelay", connected: true });
  assert.equal(live.peers[a].tier, 2);
  const offline = event(live, "peer_connection_changed", { peer_id: a, path_tier: null, connected: false });
  assert.equal(offline.peers[a].presence, "recently_seen");
  assert.equal(offline.peers[a].tier, null);
});

test("B12: byte-weighted progress, stable timeline, rate past 15s, sender-only resume and queue cleanup", () => {
  const data = {
    peer_id: a, device_name: "电脑", root_name: "课件", is_directory: true,
    total_bytes: "10000", total_files: 2, transfer_generation: "1",
    files: [{ index: 1, rel_path: "a", size: "1000" }, { index: 2, rel_path: "b", size: "9000" }],
  };
  const started = event(trusted(fresh()), "transfer_started", { ...data, session_id: "s1" });
  const progress = (s, file_index, bytes_done) => event(s, "transfer_progress", {
    session_id: "s1", file_index, bytes_done, bytes_total: file_index === 1 ? "1000" : "9000",
  });
  const small = progress(action(started, "TICK_CLOCK", { nowMs: 17_000 }), 1, "1000");
  assert.equal(small.transfers.s1.progressRatio, 0.1);
  assert.equal(small.transfers.s1.phase, "Transferring");
  assert.equal(ui.buildPeerTimeline(a, [], small.transfers, ["s1"], [])[0].timestampMs, 1_000);
  const half = progress(small, 2, "4000");
  assert.equal(half.transfers.s1.progressRatio, 0.5);
  assert.equal(ui.computeTransferRate(half.transfers.s1, 17_000).speedText, "313 B/s");
  assert.equal(progress(half, 2, "1").transfers.s1.progressRatio, 0.5);
  const complete = progress(half, 2, "9000");
  assert.equal(complete.transfers.s1.phase, "Verifying");
  const failed = event(half, "transfer_finished", {
    session_id: "s1", peer_id: a, terminal_state: "Failed", direction: "send",
    saved: "0", failed: "1", incomplete: "1", error_code: "IoError",
  });
  assert.deepEqual(action(failed, "CLEAR_FINISHED_TRANSFERS").transferOrder, ["s1"]);
  const recv = event(failed, "transfer_offered", { ...data, session_id: "s2", decide_deadline_ms: "200000" });
  const interrupted = event(recv, "transfer_interrupted", { session_id: "s2", peer_id: a });
  for (const view of [ui.ConversationsView, ui.FanoutQueueView]) {
    const html = render(view, interrupted);
    assert.match(html, /等待发送方继续传输/);
    assert.doesNotMatch(html, /<button[^>]*>继续传输/);
  }
});

test("B13: long device names keep code-point boundaries and all physical recommendations precede other interfaces", () => {
  const st = { ...fresh(), deviceId: local, listenPort: 34334 };
  st.hostEnv = { ...st.hostEnv, device_name: "网".repeat(21), lan_candidates: [
    { address: "172.17.0.1", kind: "virtual", interface_name: "docker" },
    { address: "192.168.5.5", kind: "secondary", interface_name: "en1" },
    { address, kind: "recommended", interface_name: "en2" },
    { address: "192.168.5.10", kind: "recommended", interface_name: "en3" },
  ] };
  const card = ui.decodeCard(ui.buildLocalConnectCard(st));
  assert.equal(card.device_name, "网".repeat(10));
  assert.deepEqual(card.addresses, [address, "192.168.5.10", "192.168.5.5"]);
});

test("B14: a listening host outlives its first minute, while each ticket expires independently", () => {
  const active = event(trusted(trusted(fresh()), b), "relay_host_changed", {
    listening: true, address, expires_at_ms: "61000",
  });
  assert.ok(ui.relayEndpoints(active, a, b));
  const later = action(active, "TICK_CLOCK", { nowMs: 65_000 });
  assert.ok(ui.relayEndpoints(later, a, b));
  assert.equal(ui.relayEndpoints(later, a, a), null);
  const stopped = event(later, "relay_host_changed", { listening: false, address: null });
  assert.equal(ui.relayEndpoints(stopped, a, b), null);
  const noAddress = { ...active, peers: { ...active.peers, [a]: { ...active.peers[a], addresses: [] } } };
  assert.equal(ui.relayEndpoints(noAddress, a, b), null);
  const revoked = event(active, "trust_changed", { peer_id: b, visual_state: "Revoked" });
  assert.equal(ui.relayEndpoints(revoked, a, b), null);
  assert.equal(ui.relayEndpoints({ ...active, trustStoreState: "corrupt_or_unreadable" }, a, b), null);
  const code = ui.encodeRelayInvite({
    session_id: "d".repeat(32), ticket_id: "1".repeat(32), mac_hex: b, role: "sender",
    expires_at_ms: "125000", relay_addr: "192.168.5.12:39800",
  });
  assert.equal(ui.inviteActive(code, 124_999), true);
  assert.equal(ui.inviteActive(code, 125_000), false);
  assert.ok(ui.relayEndpoints(action(later, "TICK_CLOCK", { nowMs: 125_000 }), a, b));
  assert.equal(ui.inviteActive("invalid", 1_000), false);
});

test("B15: discovery facts validate without adding a connection tier, no raw internals or cross-peer results", () => {
  const report = {
    schemaVersion: 1, sampledAtUtc: "2026-12-25T12:00:00Z", selectedTier: "Tier4Unreachable",
    connectionEstablished: false, rateBudget: { maxPktPerSec: 32, perAttemptTimeoutMs: 3000 },
    retentionStatus: "unknown", claimedRootCause: null, guessesAllowed: false, redacted: true,
    observedFacts: [{ tier: "discovery", target: "peer", protocol: "udp", outcome: "no_response", elapsedMs: 200, detail: "" }],
    unknownItems: ["未测试授权目标之外的路径、T1 或 T3"], guidance: [],
  };
  const diagnostic = { type: "diagnostic_ready", report };
  assert.equal(ui.coreEventSchema.safeParse(diagnostic).success, true);
  assert.equal(ui.coreEventSchema.safeParse({ ...diagnostic, report: { ...report, selectedTier: "discovery" } }).success, false);
  assert.equal(ui.coreEventSchema.safeParse({ ...diagnostic, report: { ...report, observedFacts: [{ ...report.observedFacts[0], tier: "invalid" }] } }).success, false);
  const pending = action(trusted(fresh()), "SET_DIAGNOSTIC_PENDING", { peerId: a });
  const ready = event(pending, "diagnostic_ready", { report });
  assert.deepEqual(ready.diagnosticReport, report);
  assert.equal(action(ready, "SELECT_CHAT_PEER", { peerId: b }).diagnosticReport, null);
  const switched = action(pending, "SELECT_CHAT_PEER", { peerId: b });
  assert.equal(event(switched, "diagnostic_ready", { report }).diagnosticReport, null);
  assert.match(ui.humanizeDiagnosticFact("no_response"), /未收到/);
  assert.doesNotMatch(ui.humanizeDiagnosticFact("internal_value"), /internal_value/);
  assert.doesNotMatch(ui.humanizeDiagnosticUnknown(report.unknownItems[0]), /T1|T3/);
});

test("B07: an explicit stop can revoke a live listener yet fail to persist the preference", async (t) => {
  let enabled = true;
  const mock = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return { ...ui.DISCONNECTED_PORTAL_SNAPSHOT, running: enabled };
    if (args.command.type === "web_portal") {
      assert.equal(args.command.action, "stop");
      enabled = false;
      emit({ type: "web_portal_stopped" });
      throw "HistoryStoreCorrupt: portal settings unavailable";
    }
  });
  await turn();
  assert.equal(mock.state().portal.running, true);
  assert.equal(await mock.session.setPortalRunning(false), false);
  assert.equal(mock.state().portal.running, false);
  assert.equal(mock.state().portalBusy, false);
  assert.match(mock.state().portalWarning, /已关闭.*未能保存.*下次启动/);
  assert.equal(mock.state().toasts.items.length, 0);
});

const targetError = {
  type: "error", code: "IoError", detail: "a selected transfer target was unavailable", session_id: null,
};
const targetRejected = (command, context, code = "IoError") => ({
  type: "PUSH_TOAST", tone: "warning",
  ...ui.commandErrorToast(command, code + ": no selected transfer target started", context ?? "conversations", context),
});

test("B03: a target error and its rejection keep one actionable toast in either IPC order", () => {
  for (const [cmd, context] of [["send_files"], ["send_files", "fanout"], ["broadcast_files", "fanout"]]) {
    for (const code of ["IoError", "PeerDisconnected"]) {
      const rejected = targetRejected(cmd, context, code);
      const failed = { type: "CORE_EVENT", event: { ...targetError, code } };
      for (const order of [[rejected, failed], [failed, rejected]]) {
        const s = order.reduce(ui.reduceDesktopState, fresh());
        assert.equal(s.lastError.code, code);
        assert.deepEqual(s.toasts.items.map((item) => item.message), [rejected.message]);
        assert.match(rejected.message, /重试/);
        assert.equal(rejected.message.includes("待发列表"), context === "fanout");
      }
    }
  }
});

test("B03: partial success, distinct errors, trust and persistent notices survive transfer deduplication", () => {
  const rejected = ui.reduceDesktopState(fresh(), targetRejected("broadcast_files", "fanout"));
  for (const other of [{ code: "PeerDisconnected" }, { detail: "file read error" }, { code: "TrustRequired" }]) {
    assert.equal(event(rejected, "error", { ...targetError, ...other }).toasts.items.length, 2);
  }
  for (const code of ["TrustPinsCorrupted", "DiskPublishUnsupportedFs"]) {
    const failed = event(rejected, "error", { ...targetError, code });
    assert.equal(failed.persistentError.code, code);
    assert.equal(failed.toasts.items.length, 1);
  }
  const retry = action(rejected, "SET_FANOUT_SENDING", { busy: true });
  const partial = event(retry, "error", targetError);
  const submitted = action(partial, "PUSH_TOAST", { id: "cmd-ok-broadcast_files", tone: "success", message: "已提交群发" });
  const warnings = submitted.toasts.items.filter((item) => item.tone === "warning");
  assert.equal(warnings.length, 1);
  assert.doesNotMatch(warnings[0].message, /文件已保留/);
  assert.equal(event(tick(rejected, 5_001), "error", targetError).toasts.items.length, 1);
});

test("B03: zero-start rejection retains fanout sources, retry consumes only its own batch without claiming a recipient count", async () => {
  const fanout = action(trusted(trusted(fresh()), b), "SET_VIEW", { view: "fanout" });
  const peers = action(fanout, "SELECT_FIRST_TEN_FANOUT");
  let state = action(peers, "ADD_PENDING_SOURCES", { paths: ["/first"] });
  let result = false;
  const dispatch = (a) => { state = ui.reduceDesktopState(state, a); };
  const runCommand = async (cmd, copy, context) => {
    assert.equal(context, "fanout");
    assert.equal(cmd.type, "broadcast_files");
    assert.deepEqual(cmd.sources, ["/first"]);
    assert.equal(cmd.targets.length, 2);
    assert.equal(state.fanoutSending, true);
    assert.doesNotMatch(copy, /2 台/);
    if (result) dispatch({ type: "ADD_PENDING_SOURCES", paths: ["/later"] });
    else {
      dispatch({ type: "CORE_EVENT", event: targetError });
      dispatch(targetRejected(cmd.type, context));
    }
    return result;
  };
  await ui.submitFanout(state, { dispatch, runCommand });
  assert.equal(state.fanoutSending, false);
  assert.equal(state.toasts.items.length, 1);
  assert.deepEqual(state.pendingSources, ["/first"]);
  result = true;
  await ui.submitFanout(state, { dispatch, runCommand });
  assert.deepEqual(state.pendingSources, ["/later"]);
});

test("B03: bulk selection counts only eligible devices, displays 1–10, then limits to the first ten", () => {
  let group = event(discovered(discovered(fresh()), b), "trust_changed", { peer_id: b, visual_state: "MismatchLocked" });
  const eligible = [];
  for (let n = 0; n <= 12; n++) {
    if (n > 0) {
      const id = n.toString(16).padStart(64, "0");
      eligible.push(id);
      group = trusted(group, id);
    }
    const html = render(ui.FanoutQueueView, group);
    if (n === 0) assert.doesNotMatch(html, /全选/);
    else assert.ok(html.includes(n > 10 ? "全选前 10 台" : `全选 ${n} 台`));
    assert.deepEqual(action(group, "SELECT_FIRST_TEN_FANOUT").fanoutSelectedPeerIds, eligible.slice(0, 10));
  }
  const corrupt = { ...group, trustStoreState: "corrupt_or_unreadable" };
  assert.doesNotMatch(render(ui.FanoutQueueView, corrupt), /全选/);
  assert.deepEqual(action(corrupt, "SELECT_FIRST_TEN_FANOUT").fanoutSelectedPeerIds, []);
});

test("B03: bulk selection requires a selectable device and single-target fanout reports only one failure", async () => {
  const paired = action(trusted(fresh()), "SET_VIEW", { view: "fanout" });
  for (const state of [fresh(), discovered(fresh()), { ...paired, trustStoreState: "corrupt_or_unreadable" }]) {
    assert.doesNotMatch(render(ui.FanoutQueueView, state), /全选/);
  }
  assert.match(render(ui.FanoutQueueView, paired), /全选 1 台/);
  let state = action(action(paired, "SELECT_FIRST_TEN_FANOUT"), "ADD_PENDING_SOURCES", { paths: ["/a"] });
  const dispatch = (act) => { state = ui.reduceDesktopState(state, act); };
  await ui.submitFanout(state, { dispatch, runCommand: async (cmd, _copy, context) => {
    assert.equal(cmd.type, "send_files");
    assert.equal(context, "fanout");
    dispatch(targetRejected(cmd.type, context));
    dispatch({ type: "CORE_EVENT", event: targetError });
    return false;
  } });
  assert.equal(state.toasts.items.length, 1);
  assert.deepEqual(state.pendingSources, ["/a"]);
});
