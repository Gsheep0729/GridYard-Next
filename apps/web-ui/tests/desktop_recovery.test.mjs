// SPDX-License-Identifier: MIT OR Apache-2.0
// Exercise real desktop reducers, Tauri boundary and React render paths with no browser or network.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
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
      'export * from "./desktop/fanout.ts";',
      'export {SasPairingDialog, ChangeReceiveDirAction} from "./desktop/components.tsx";',
      'export * from "./desktop/service_session.ts";',
      'export * from "./desktop/bridge.ts";',
      'export * from "./desktop/timeline/timeline_model.ts";',
      'export * from "./desktop/timeline/InquiryPreviewCard.tsx";',
      'export * from "./desktop/views/ConversationsView.tsx";',
      'export * from "./desktop/views/FanoutQueueView.tsx";',
      'export * from "./desktop/views/FilesView.tsx";',
      'export * from "./desktop/views/PhonePortalView.tsx";',
      'export * from "./desktop/portal_addresses.ts";',
      'export * from "./desktop/settings/PreferencesSection.tsx";',
      'export * from "./desktop/settings/RelaySection.tsx";',
      'export * from "./desktop/settings/CoordServerSection.tsx";',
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
  const mockWindow = Object.assign(new EventTarget(), { setTimeout, clearTimeout, __TAURI__: {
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
  } });
  globalThis.window = mockWindow;
  const dispatch = (act) => { state = ui.reduceDesktopState(state, act); };
  const session = ui.connectDesktopService(dispatch, () => state, () => {});
  t.after(() => {
    globalThis.window = mockWindow;
    session.close();
    delete globalThis.window;
  });
  return { session, emit, calls, listeners, dispatch, state: () => state };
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
    assert.equal(copy, undefined, "a batched command may not show a success toast before its report");
    assert.match(cmd.batch_id, /^(?!0{32})[a-f0-9]{32}$/);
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

const relayConnected = (s, peer_id = a) => event(s, "peer_connection_changed", {
  peer_id, connected: true, path_tier: "Tier2PeerRelay",
});
const policy = (s, state, session_id = "7", peer_id = a) =>
  event(s, "relay_chat_policy_changed", { state, peer_id, session_id });

test("T-027 relay: keep draft, require both ends, show permanent route in header and composer, immediately revoke", () => {
  const selected = action(trusted(fresh()), "SELECT_CHAT_PEER", { peerId: a });
  const withDraft = action(selected, "SET_CHAT_DRAFT", { peerId: a, draft: "本次草稿" });
  const connected = relayConnected(withDraft);
  assert.equal(ui.canSendChat(connected, connected.peers[a]), false);
  assert.doesNotMatch(render(ui.ConversationsView, connected), /aria-label="输入消息"/);
  const closed = policy(connected, "forbid");
  assert.match(render(ui.ConversationsView, closed), /本次草稿.*发送文件.*gy-btn-link.*本会话允许聊天/);
  const scope = { peerId: a, sessionId: "7", request: { allow: true, deadline: 11_000 } };
  const asked = action(closed, "REQUEST_RELAY_CHAT", scope);
  assert.equal(ui.canSendChat(asked, asked.peers[a]), false);
  const waiting = policy(asked, "awaiting_peer");
  assert.equal(ui.canSendChat(waiting, waiting.peers[a]), false);
  const waitingHtml = render(ui.ConversationsView, waiting);
  assert.match(waitingHtml, /等待对方同意.*本次草稿.*撤回同意/);
  assert.doesNotMatch(waitingHtml, /关闭聊天/);
  const allowed = policy(waiting, "allowed");
  assert.equal(ui.canSendChat(allowed, allowed.peers[a]), true);
  const html = render(ui.ConversationsView, allowed);
  assert.match(html, /gy-timeline-title.*gy-badge-relay.*经中继.*gy-composer-row.*gy-badge-relay.*经中继.*aria-label="输入消息".*本次草稿.*关闭聊天/);
  assert.doesNotMatch(html, /仅支持传文件|等待对方同意|撤回同意|默认关闭/);
  assert.equal((html.match(/gy-btn-primary/g) || []).length, 1);
  assert.equal(action(allowed, "RELAY_CHAT_REQUEST_FAILED", scope), allowed);
  assert.equal(ui.canSendChat(allowed, policy(allowed, "awaiting_peer").peers[a]), false);
  const revoke = { ...scope, request: { allow: false, deadline: 11_000 } };
  const closing = action(allowed, "REQUEST_RELAY_CHAT", revoke);
  assert.equal(ui.canSendChat(closing, closing.peers[a]), false);
  assert.equal(policy(closing, "allowed"), closing);
  const failed = action(closing, "RELAY_CHAT_REQUEST_FAILED", revoke);
  assert.match(render(ui.ConversationsView, failed), /尚未确认关闭.*重试关闭/);
  assert.equal(policy(failed, "allowed"), failed);
  const confirmed = policy(failed, "forbid");
  assert.equal(policy(confirmed, "allowed"), confirmed);
  assert.equal(confirmed.chatDraftsByPeer[a], "本次草稿");
  assert.match(render(ui.ConversationsView, tick(asked, 11_000)), /未能确认开启聊天/);
});

test("T-027 relay: isolate peers, disconnected paths, stale generations, lock, service reset and WebView replay", () => {
  let s = relayConnected(relayConnected(trusted(trusted(fresh()), b)), b);
  s = policy(policy(s, "forbid", "8", b), "allowed", "18446744073709551614");
  assert.equal(ui.canSendChat(s, s.peers[a]), true);
  assert.equal(ui.canSendChat(s, s.peers[b]), false);
  assert.deepEqual(ui.deliveryTarget({ ...s.peers[a], addresses: [], tcpPort: 0 }),
    { peer_id: a, addresses: [], tcp_port: 35200 });
  const draft = action(s, "SET_CHAT_DRAFT", { peerId: a, draft: "随时恢复" });
  const offline = event(draft, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null });
  assert.equal(offline.peers[a].relayChat, undefined);
  assert.equal(ui.canSendChat(offline, offline.peers[a]), true, "offline send still initiates the normal probe");
  assert.equal(policy(offline, "allowed", "18446744073709551614"), offline);
  const live = relayConnected(offline);
  for (const state of ["forbid", "allowed", "awaiting_peer"]) {
    assert.equal(policy(live, state, "18446744073709551614"), live);
  }
  const next = policy(live, "forbid", "18446744073709551615");
  assert.equal(policy(next, "allowed", "18446744073709551614"), next);
  assert.equal(ui.canSendChat(next, next.peers[a]), false);
  assert.equal(next.chatDraftsByPeer[a], "随时恢复");
  const broken = event(draft, "trust_changed", { peer_id: a, visual_state: "MismatchLocked" });
  assert.equal(broken.peers[a].relayChat, undefined);
  assert.equal(policy(broken, "allowed"), broken);
  const reset = action(draft, "SERVICE_RECONNECT");
  assert.equal(reset.chatDraftsByPeer[a], "随时恢复");
  assert.equal(policy(reset, "allowed"), reset);
  const replay = event(policy(relayConnected(reset), "allowed"), "known_peers_snapshot", {
    truncated: false, peers: [{ peer_id: a, display_name: "电脑", visual_state: "Trusted",
      last_addrs: [address], last_tcp_port: 31234, presence: "unknown" }],
  });
  assert.equal(ui.canSendChat(replay, replay.peers[a]), true);
});

test("T-027 files: require fresh host authorization, never build a path or deliver an unavailable row", async (t) => {
  const record = {
    session_id: a.slice(0, 32), file_index: 1, item_id: a.slice(0, 32) + ":1", exists_on_disk: true,
    file_name: "旧名", rel_path: "sub/旧名", size_bytes: "1", saved_at_ms: "1000", source_kind: "web_portal",
    source_label: "手机网页", category: "document", peer_id: null,
  };
  const saved = "/receive/核验后的文件 (1).pdf";
  let state = { ...action(fresh(), "SERVICE_CONNECTED"), activeView: "files", receivedFiles: [record],
    pendingSources: ["/existing.pdf"] };
  const calls = [];
  let reject;
  let current = true;
  let refreshed = 0;
  globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => {
    calls.push([cmd, args]);
    if (reject) throw reject;
    return saved;
  } } } };
  t.after(() => { delete globalThis.window; });
  const actions = {
    dispatch: (act) => { state = ui.reduceDesktopState(state, act); },
    loadReceivedFiles: async () => { refreshed++; },
  };
  const html = render(ui.FilesView, state);
  assert.match(html, /打开所在文件夹.*转发.*复制路径.*移除记录/);
  assert.doesNotMatch(html, /gy-btn-primary|核验后的文件/);
  const missing = { ...record, exists_on_disk: false };
  assert.match(render(ui.FilesView, { ...state, receivedFiles: [missing] }),
    /文件已移动或删除.*disabled="">转发.*disabled="">复制路径.*清除失效记录/);
  await ui.actOnSavedItem(missing, "forward", actions, () => current);
  assert.equal((await ui.resolveSavedItemForForward("bad", -1)).error.code, "ProtocolViolation");
  assert.equal(calls.length, 0);
  reject = { code: "UnsafePath", detail: "sensitive host information" };
  await ui.actOnSavedItem(record, "forward", actions, () => current);
  assert.equal(refreshed, 1);
  assert.equal(state.activeView, "files");
  assert.doesNotMatch(JSON.stringify(state.toasts), /sensitive/);
  reject = null;
  const stale = ui.actOnSavedItem(record, "forward", actions, () => current);
  current = false;
  await stale;
  assert.deepEqual(state.pendingSources, ["/existing.pdf"]);
  current = true;
  await ui.actOnSavedItem(record, "forward", actions, () => current);
  assert.equal(state.activeView, "fanout");
  assert.deepEqual(state.pendingSources, ["/existing.pdf", saved]);
  assert.deepEqual(calls[2], ["resolve_saved_item_for_forward", { session_id: record.session_id, item_index: 1 }]);
  assert.doesNotMatch(JSON.stringify(state.toasts), /核验后的文件/);
});

test("T-027 files: copy only a verified single path, report clipboard denial without logging the path", async (t) => {
  const session_id = a.slice(0, 32);
  let reply = ["/a"];
  const written = [];
  const calls = [];
  globalThis.window = { __TAURI__: { core: { invoke: async (cmd, args) => {
    calls.push([cmd, args]);
    return reply;
  } } } };
  const oldNavigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  let denied = true;
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: {
    writeText: async (path) => {
      if (denied) throw new Error("permission denied " + path);
      written.push(path);
    },
  } } });
  t.after(() => {
    delete globalThis.window;
    if (oldNavigator) Object.defineProperty(globalThis, "navigator", oldNavigator);
    else delete globalThis.navigator;
  });
  assert.equal((await ui.copySavedItemPath(session_id, 2)).error.code, "UnsafePath");
  reply = "/tmp/原件";
  const actions = [];
  const copy = () => ui.actOnSavedItem({ session_id, file_index: 2, exists_on_disk: true }, "copy", {
    dispatch: (act) => actions.push(act),
  }, () => true);
  await copy();
  assert.match(actions[0].message, /未能复制路径.*剪贴板权限/);
  assert.deepEqual(written, []);
  denied = false;
  await copy();
  assert.deepEqual(calls[2], ["copy_saved_item_path", { session_id, item_index: 2 }]);
  assert.deepEqual(written, [reply]);
  assert.equal(actions.length, 2);
  assert.equal(actions[1].tone, "success");
  assert.doesNotMatch(JSON.stringify(actions), /原件|ADD_PENDING_SOURCES/);
  assert.equal((await ui.copySavedItemPath(session_id, 2, () => false)).ok, false);
  assert.deepEqual(written, [reply], "a stale request cannot overwrite a newer clipboard selection");
});

const sent = (peer_id) => ({ peer_id, started: true, session_id: peer_id.slice(0, 32), code: null });
const denied = (peer_id) => ({ peer_id, started: false, session_id: null, code: "NoReachablePath" });

function fanoutHarness() {
  const paired = action(trusted(trusted(fresh()), b), "SET_VIEW", { view: "fanout" });
  let state = action(action(paired, "SELECT_FIRST_TEN_FANOUT"), "ADD_PENDING_SOURCES", { paths: ["/notes"] });
  const calls = [];
  const replies = [];
  const dispatch = (act) => { state = ui.reduceDesktopState(state, act); };
  const runCommand = (cmd, _copy, _context, onUnconfirmed) => {
    calls.push(cmd);
    return new Promise((resolve) => replies.push((result) => {
      if (result === null) onUnconfirmed();
      resolve(result ?? false);
    }));
  };
  return {
    read: () => state,
    calls,
    dispatch,
    submit: (retryId, snapshot = state) => ui.submitFanout(snapshot, { dispatch, runCommand }, retryId),
    reply: (accepted = true) => replies.shift()(accepted),
    report: (batch_id, results) => dispatch({ type: "CORE_EVENT", event: { type: "broadcast_start_report", batch_id, results } }),
  };
}

test("T-027 fanout: correlate in either IPC order, retry only explicit failures with original sources and recipients", async () => {
  for (const reportFirst of [false, true]) {
    const h = fanoutHarness();
    const before = h.read();
    const starting = h.submit();
    await h.submit(undefined, before);
    assert.equal(h.calls.length, 1, "a double click in the same render cannot create a new batch");
    const id = h.calls[0].batch_id;
    h.dispatch({ type: "CLEAR_FANOUT" });
    h.dispatch({ type: "ADD_PENDING_SOURCES", paths: ["/late", "/notes"] });
    h.report("1".repeat(32), [denied(b), sent(a)]);
    h.report(id, [denied(local), sent(a)]);
    h.report(id, [sent(a)]);
    assert.equal(h.read().fanoutBatches[0].awaitingReport, true);
    if (reportFirst) h.report(id, [denied(b), sent(a)]);
    else { h.reply(); await starting; }
    assert.equal(h.read().fanoutSending, true);
    await h.submit(id);
    assert.equal(h.calls.length, 1);
    if (reportFirst) { h.reply(); await starting; }
    else h.report(id, [denied(b), sent(a)]);
    assert.equal(h.read().fanoutSending, false);
    const partial = h.read();
    const html = render(ui.FanoutQueueView, partial);
    assert.match(html, /仅重试未启动的 1 台/);
    assert.match(html, /已启动/);
    assert.match(html, /未启动，未能连接设备/);
    assert.equal((html.match(/gy-btn-primary/g) || []).length, 1);
    h.report(id, [denied(a), denied(b)]);
    const retry = h.submit(id);
    assert.deepEqual(h.calls[1], { type: "broadcast_files", batch_id: id, sources: ["/notes"],
      targets: [{ peer_id: b, addresses: [address], tcp_port: 31234 }] });
    await h.submit(id);
    h.report(id, [sent(a), denied(b)]);
    assert.equal(h.read().fanoutBatches[0].awaitingReport, true, "old attempt with different recipients");
    h.report(id, [sent(b)]);
    h.reply();
    await retry;
    h.report(id, [denied(b)]);
    await h.submit(id);
    assert.equal(h.calls.length, 2);
    assert.deepEqual(h.read().pendingSources, ["/late", "/notes"]);
    assert.equal(h.read().fanoutBatches[0].results[b].session_id, sent(b).session_id);
    assert.doesNotMatch(render(ui.FanoutQueueView, h.read()), /仅重试未启动|已完整保存/);
  }
});

test("T-027 fanout: timeout is unknown, late evidence updates only its own batch and a lost reply never restores files", async () => {
  const h = fanoutHarness();
  const first = h.submit();
  const id = h.calls[0].batch_id;
  h.reply();
  await first;
  h.dispatch({ type: "TICK_CLOCK", nowMs: 11_000 });
  assert.equal(h.read().fanoutSending, false);
  assert.deepEqual(h.read().pendingSources, []);
  const html = render(ui.FanoutQueueView, h.read());
  assert.match(html, /未收到完整结果.*启动状态未知/);
  assert.doesNotMatch(html, /仅重试未启动/);
  await h.submit(id);
  assert.equal(h.calls.length, 1);
  h.dispatch({ type: "ADD_PENDING_SOURCES", paths: ["/second"] });
  const second = h.submit();
  const nextId = h.calls[1].batch_id;
  assert.notEqual(nextId, id);
  h.report(id, [denied(b), sent(a)]);
  assert.equal(h.read().fanoutSending, true);
  h.dispatch({ type: "SERVICE_DISCONNECTED" });
  h.reply(false);
  await second;
  assert.deepEqual(h.read().pendingSources, []);
  assert.equal(h.read().fanoutSending, false);
  assert.equal(h.read().fanoutBatches.find((batch) => batch.id === nextId).awaitingReport, true);
});

test("T-027 fanout: preserve zero-start eligibility on retry rejection and recheck pairing before each retry", async () => {
  const h = fanoutHarness();
  const initial = h.submit();
  const id = h.calls[0].batch_id;
  h.report(id, [denied(a), denied(b)]);
  h.reply();
  await initial;
  assert.match(render(ui.FanoutQueueView, h.read()), /仅重试未启动的 2 台/);
  h.dispatch({ type: "CORE_EVENT", event: { type: "trust_changed", peer_id: a, visual_state: "Revoked" } });
  const retry = h.submit(id);
  assert.deepEqual(h.calls[1].targets.map((t) => t.peer_id), [b]);
  h.reply(false);
  await retry;
  assert.match(render(ui.FanoutQueueView, h.read()), /仅重试未启动的 1 台/);
  h.dispatch({ type: "CORE_EVENT", event: { type: "trust_changed", peer_id: b, visual_state: "MismatchLocked" } });
  await h.submit(id);
  assert.equal(h.calls.length, 2);
  assert.doesNotMatch(render(ui.FanoutQueueView, h.read()), /仅重试未启动/);
  h.dispatch({ type: "DISMISS_FANOUT_BATCH", id });
  h.report(id, [denied(b)]);
  assert.equal(h.read().fanoutBatches.length, 0);
});

test("T-027 fanout: ambiguous launch rejection must not offer a retry or restore original queue", async () => {
  const h = fanoutHarness();
  const pending = h.submit();
  h.reply(null);
  await pending;
  assert.deepEqual(h.read().pendingSources, []);
  assert.equal(h.read().fanoutSending, false);
  assert.match(render(ui.FanoutQueueView, h.read()), /启动状态未知/);
  await h.submit(h.calls[0].batch_id);
  assert.equal(h.calls.length, 1);
  h.report(h.calls[0].batch_id, [sent(a), denied(b)]);
  assert.match(render(ui.FanoutQueueView, h.read()), /仅重试未启动的 1 台/);
});

test("T-027 unread badges: count live messages once, clear only the viewed peer and reconcile without adding the snapshot twice", () => {
  const incoming = (s, peer_id, msg_id) => event(s, "chat_received", { peer_id, msg_id, utc_ms: "1000", body: "你好" });
  const snapshot = (s, counts, truncated = false) => event(s, "recent_conversations_snapshot", {
    conversations: Object.entries(counts).map(([peer_id, n]) => ({
      peer_id, unread_count: String(n), last_activity_ms: "1000", last_kind: "chat", last_preview: "新消息",
    })), truncated,
  });
  let s = action(trusted(trusted(fresh()), b), "SELECT_CHAT_PEER", { peerId: null });
  s = incoming(incoming(incoming(s, a, "m1"), b, "m2"), b, "m2");
  assert.equal(s.unreadChatCount, 2);
  assert.deepEqual(s.unreadByPeer, { [a]: 1, [b]: 1 });
  assert.equal((render(ui.ConversationsView, s).match(/未读消息 1 条/g) || []).length, 2);
  s = snapshot(s, { [a]: 1, [b]: 1 });
  assert.equal(s.unreadChatCount, 2);
  s = action(s, "SELECT_CHAT_PEER", { peerId: a });
  assert.equal(s.unreadChatCount, 1);
  assert.deepEqual(s.unreadByPeer, { [b]: 1 });
  s = incoming(incoming(s, a, "m3"), b, "m4");
  assert.equal(s.unreadChatCount, 2);
  assert.match(render(ui.ConversationsView, s), /未读消息 2 条/);
  s = snapshot(s, { [a]: 5, [b]: 4 });
  assert.equal(s.unreadChatCount, 4);
  s = incoming(action(s, "SET_VIEW", { view: "files" }), a, "m5");
  assert.equal(s.unreadChatCount, 5);
  s = snapshot(s, { [a]: 2 }, true);
  assert.equal(s.unreadChatCount, 6);
  s = action(s, "SET_VIEW", { view: "conversations" });
  assert.equal(s.unreadChatCount, 4);
  s = event(s, "started", { ...starting, history_available: false });
  s = snapshot(incoming(s, b, "m6"), {});
  assert.equal(s.unreadChatCount, 5, "an empty degraded page cannot discard a live count");
  s = snapshot(event(s, "started", starting), {});
  assert.equal(s.unreadChatCount, 0);
  assert.deepEqual(s.unreadByPeer, {});
});

test("T-027 relay: live grants require a local opt-in, and a failed/expired request cannot be revived", () => {
  const live = relayConnected(action(trusted(fresh()), "SERVICE_CONNECTED"));
  assert.equal(policy(live, "allowed"), live);
  const closed = policy(live, "forbid");
  const scope = { peerId: a, sessionId: "7", request: { allow: true, deadline: 2_000 } };
  const asked = action(closed, "REQUEST_RELAY_CHAT", scope);
  for (const blocked of [closed, tick(asked, 2_000), action(asked, "RELAY_CHAT_REQUEST_FAILED", scope)]) {
    assert.equal(policy(blocked, "allowed"), blocked);
    assert.equal(policy(blocked, "awaiting_peer"), blocked);
    assert.equal(ui.canSendChat(blocked, blocked.peers[a]), false);
  }
  const open = policy(asked, "allowed");
  assert.equal(ui.canSendChat(open, open.peers[a]), true);
  const sending = action(open, "ADD_LOCAL_CHAT_SENDING", {
    peerId: a, body: "保留这一条", correlationId: "pending", tier: 2,
  });
  const offline = event(sending, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null });
  const replacement = policy(relayConnected(offline), "forbid", "8");
  assert.equal(replacement.chatDraftsByPeer[a], "保留这一条");
  assert.match(replacement.chatMessagesByPeer[a][0].statusNote, /未确认/);
  const edited = action(replacement, "SET_CHAT_DRAFT", { peerId: a, draft: "新的草稿" });
  const ack = event(edited, "chat_sent", { peer_id: a, msg_id: "actual", correlation_id: "pending" });
  assert.equal(ack.chatDraftsByPeer[a], "新的草稿");
  assert.equal(ack.chatMessagesByPeer[a][0].status, "sent");
  assert.equal(ui.canSendChat(ack, ack.peers[a]), false);
});

test("T-027 service: a corrupt revocation detaches the old listener and preserves the pending draft", async (t) => {
  const s = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      emit({ type: "peer_connection_changed", peer_id: a, connected: true, path_tier: "Tier2PeerRelay" });
      emit({ type: "relay_chat_policy_changed", peer_id: a, session_id: "9", state: "allowed" });
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "list_known_peers") emit({ type: "known_peers_snapshot", truncated: false, peers: [{
      peer_id: a, display_name: "电脑", visual_state: "Trusted", presence: "unknown", last_addrs: [],
    }] });
  });
  await turn();
  assert.equal(ui.canSendChat(s.state(), s.state().peers[a]), true);
  const old = s.listeners.get("core-event");
  s.dispatch({ type: "ADD_LOCAL_CHAT_SENDING", peerId: a, body: "保留", tier: 2, correlationId: "inflight" });
  s.emit({ type: "relay_chat_policy_changed", peer_id: a, session_id: 9, state: "forbid" });
  assert.equal(s.state().serviceStatus, "disconnected");
  assert.equal(s.listeners.size, 0);
  assert.equal(s.state().chatDraftsByPeer[a], "保留");
  old({ payload: { type: "peer_connection_changed", peer_id: a, connected: true, path_tier: "Tier2PeerRelay" } });
  assert.equal(s.state().peers[a], undefined);
});

test("T-027 relay and fanout: a peer without a cached endpoint cannot invalidate its peers' batch", async () => {
  let s = event(trusted(fresh()), "known_peers_snapshot", { truncated: false, peers: [{
    peer_id: b, display_name: "电脑", visual_state: "Trusted", presence: "unknown", last_addrs: [],
  }] });
  s = action(action(s, "SELECT_FIRST_TEN_FANOUT"), "ADD_PENDING_SOURCES", { paths: ["/notes"] });
  let sentCommand;
  await ui.submitFanout(s, { dispatch: () => {}, runCommand: async (cmd) => {
    sentCommand = cmd;
    return true;
  } });
  assert.deepEqual(sentCommand.targets[1].addresses, []);
  assert.ok(sentCommand.targets[1].tcp_port > 0);
  assert.equal(sentCommand.targets[0].peer_id, a);
  assert.deepEqual(sentCommand.targets[0].addresses, [address]);
});

test("T-027 fanout: a second subset never revives a previous unknown launch, regardless of report order", async () => {
  for (const oldFirst of [false, true]) {
    const h = fanoutHarness();
    const start = h.submit();
    const id = h.calls[0].batch_id;
    h.report(id, [denied(a), denied(b)]);
    h.reply();
    await start;
    const trust = (visual_state) => h.dispatch({ type: "CORE_EVENT",
      event: { type: "trust_changed", peer_id: a, visual_state } });
    trust("Revoked");
    const first = h.submit(id);
    assert.deepEqual(h.calls[1].targets.map((t) => t.peer_id), [b]);
    h.reply(null);
    await first;
    trust("Trusted");
    const second = h.submit(id);
    assert.deepEqual(h.calls[2].targets.map((t) => t.peer_id), [a]);
    assert.match(render(ui.FanoutQueueView, h.read()), /启动状态未知/);
    if (oldFirst) h.report(id, [sent(b)]);
    assert.equal(h.read().fanoutSending, true);
    h.report(id, [sent(a)]);
    h.reply();
    await second;
    await h.submit(id);
    assert.equal(h.calls.length, 3);
    if (!oldFirst) h.report(id, [sent(b)]);
    const batch = h.read().fanoutBatches[0];
    assert.equal(batch.results[a].started, true);
    assert.equal(batch.results[b].started, true);
    assert.deepEqual(batch.unconfirmed, []);
    assert.doesNotMatch(render(ui.FanoutQueueView, h.read()), /仅重试|启动状态未知/);
  }
  for (const error of ["IoError: broadcast start not acknowledged", "IoError: core event channel is closed",
    new Error("TAURI_IPC_UNAVAILABLE"), "timeout", null]) assert.equal(ui.isDefiniteBatchRejection(error), false);
  for (const error of ["ProtocolViolation: invalid broadcast batch", "UnsafePath: source path",
    "IoError: no selected transfer target started"]) assert.equal(ui.isDefiniteBatchRejection(error), true);
});

test("T-027 fanout: a stale single-target reply cannot release the next connection's batch", async () => {
  const h = fanoutHarness();
  h.dispatch({ type: "TOGGLE_FANOUT_PEER", peerId: b });
  const first = h.submit();
  assert.equal(h.calls[0].type, "send_files");
  h.dispatch({ type: "SERVICE_RECONNECT" });
  for (const peer_id of [a,b]) h.dispatch({ type: "CORE_EVENT", event: {
    type: "peer_discovered", peer_id, device_name: "电脑", address, tcp_port: 31234, source: "broadcast",
  } });
  for (const peer_id of [a,b]) h.dispatch({ type: "CORE_EVENT", event: { type: "pairing_completed", peer_id } });
  h.dispatch({ type: "SERVICE_CONNECTED" });
  h.dispatch({ type: "SELECT_FIRST_TEN_FANOUT" });
  const second = h.submit();
  h.dispatch({ type: "ADD_PENDING_SOURCES", paths: ["/notes"] });
  h.reply();
  await first;
  assert.equal(h.read().fanoutSending, true);
  assert.deepEqual(h.read().pendingSources, ["/notes"]);
  h.report(h.calls[1].batch_id, [sent(a), sent(b)]);
  h.reply();
  await second;
  assert.equal(h.read().fanoutSending, false);
});

test("T-027 unread: query after marking visible arrivals, preserve live counts on corrupt or degraded snapshots", async (t) => {
  const marked = [];
  let acceptRead;
  const s = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "mark_conversation_read") {
      marked.push(args.command.peer_id);
      return new Promise((resolve) => { acceptRead = resolve; });
    }
  });
  await turn();
  for (const peer_id of [a,b]) {
    s.emit({ type: "peer_discovered", peer_id, device_name: "电脑", address, tcp_port: 31234, source: "broadcast" });
    s.emit({ type: "pairing_completed", peer_id });
  }
  const recentCalls = () => s.calls.filter((name) => name === "list_recent_conversations").length;
  s.dispatch({ type: "SELECT_CHAT_PEER", peerId: a });
  const incoming = (peer_id, msg_id) => s.emit({ type: "chat_received", peer_id, msg_id, utc_ms: "1000", body: "新消息" });
  incoming(a, "visible");
  assert.deepEqual(marked, [a]);
  assert.equal(recentCalls(), 1);
  s.dispatch({ type: "SET_VIEW", view: "files" });
  incoming(a, "background");
  incoming(b, "other");
  acceptRead();
  await turn();
  assert.equal(recentCalls(), 4);
  assert.equal(s.state().unreadChatCount, 2);
  const row = { peer_id: a, unread_count: "0", last_activity_ms: "1000", last_kind: "chat", last_preview: "消息" };
  const snapshot = (conversations) => s.emit({ type: "recent_conversations_snapshot", conversations, truncated: false });
  snapshot([row, row]);
  assert.equal(s.state().unreadChatCount, 2);
  s.emit({ type: "error", code: "HistoryStoreCorrupt", session_id: null, detail: "history unavailable" });
  s.dispatch({ type: "CLEAR_HISTORY_DEGRADED_NOTICE" });
  snapshot([]);
  assert.deepEqual(s.state().unreadByPeer, { [a]: 1, [b]: 1 });
  s.emit(starting);
  snapshot([row]);
  assert.equal(s.state().unreadChatCount, 0);
});

test("T-027 files: WebKit consumes promised clipboard text only for a live authorized request", async (t) => {
  const oldNav = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  const oldItem = Object.getOwnPropertyDescriptor(globalThis, "ClipboardItem");
  let authorize;
  let requested = 0;
  const written = [];
  globalThis.window = { webkit: {}, __TAURI__: { core: {
    invoke: () => new Promise((resolve) => { authorize = resolve; }),
  } } };
  Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: class {
    constructor(items) { this.data = items["text/plain"]; }
  } });
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: {
    async write([item]) { requested++; written.push(await (await item.data).text()); },
  } } });
  t.after(() => {
    delete globalThis.window;
    if (oldNav) Object.defineProperty(globalThis, "navigator", oldNav);
    else delete globalThis.navigator;
    if (oldItem) Object.defineProperty(globalThis, "ClipboardItem", oldItem);
    else delete globalThis.ClipboardItem;
  });
  const copy = (current) => ui.copySavedItemPath(a.slice(0,32), 0, current);
  const allowed = copy();
  assert.equal(requested, 1, "clipboard.write is called in the user gesture");
  assert.deepEqual(written, []);
  authorize("/tmp/核验后的路径");
  assert.equal((await allowed).ok, true);
  let active = true;
  const stale = copy(() => active);
  active = false;
  authorize("/tmp/过期路径");
  assert.equal((await stale).ok, false);
  const malformed = copy();
  authorize(["/tmp/错误形状"]);
  assert.equal((await malformed).error.code, "UnsafePath");
  assert.deepEqual(written, ["/tmp/核验后的路径"]);
});

test("T-027 forwarding: preserve authorized source spellings, send only the selected group and keep it frozen on retry", async () => {
  const directory = ["/saved/课程/讲义.pdf", "/saved/课程/习题.pdf"];
  const windows = ["\\\\?\\C:\\资料\\a.pdf", "\\\\?\\C:\\资料\\b.pdf"];
  const h = fanoutHarness();
  h.dispatch({ type: "ADD_PENDING_SOURCES", paths: [...directory, ...windows] });
  assert.deepEqual(ui.groupPendingSources(h.read().pendingSources), [["/notes"], directory, windows]);
  await h.submit();
  assert.equal(h.calls.length, 0);
  const dispatch = h.dispatch;
  let first;
  await ui.submitFanout(h.read(), { dispatch, runCommand: async (cmd) => {
    first = cmd;
    return true;
  } }, undefined, windows[0]);
  assert.deepEqual(first.sources, windows);
  h.report(first.batch_id, [denied(a), sent(b)]);
  assert.deepEqual(h.read().pendingSources, ["/notes", ...directory]);
  const retry = h.submit(first.batch_id);
  assert.deepEqual(h.calls[0].sources, windows);
  assert.deepEqual(h.calls[0].targets.map((row) => row.peer_id), [a]);
  h.report(first.batch_id, [sent(a)]);
  h.reply();
  await retry;
  assert.deepEqual(h.read().pendingSources, ["/notes", ...directory]);
});

test("T-027 item locator: a mismatched row and a malformed host result cannot queue another file", async (t) => {
  const record = {
    session_id: a.slice(0, 32), file_index: 0, item_id: a.slice(0, 32) + ":0", exists_on_disk: true,
    file_name: "讲义.pdf", rel_path: "讲义.pdf", size_bytes: "2", saved_at_ms: "1000", source_kind: "web_portal",
    source_label: "手机网页", category: "document", peer_id: null,
  };
  const page = { type: "received_files_page", has_more: false, next_before_sort_key: null,
    next_before_item_id: null, total_matched: "1", items: [record] };
  assert.equal(ui.coreEventSchema.safeParse(page).success, true);
  assert.equal(ui.coreEventSchema.safeParse({ ...page, items: [{ ...record, file_index: 1 }] }).success, false);
  globalThis.window = { __TAURI__: { core: { invoke: async () => "/tmp/../other" } } };
  t.after(() => { delete globalThis.window; });
  const dispatched = [];
  await ui.actOnSavedItem(record, "forward", {
    dispatch: (act) => dispatched.push(act), loadReceivedFiles: async () => {},
  }, () => true);
  assert.deepEqual(dispatched.map((act) => act.type), ["PUSH_TOAST", "INVALIDATE_SAVED_ITEM"]);
  assert.equal(dispatched[1].item, record);
  assert.equal(dispatched[0].tone, "warning");
  assert.doesNotMatch(dispatched[0].message, /other/);
});

const openScope = { peerId: a, sessionId: "7", request: { allow: true, deadline: 5_000 } };
const askingRelay = () => action(policy(relayConnected(action(trusted(fresh()), "SERVICE_CONNECTED")), "forbid"),
  "REQUEST_RELAY_CHAT", openScope);

test("T-027 M1: same-session Forbid while opening is not an acknowledgement of our request", () => {
  const pending = askingRelay();
  const simultaneous = policy(policy(pending, "forbid"), "forbid");
  assert.equal(simultaneous.peers[a].relayChat.request, openScope.request);
  assert.equal(ui.canSendChat(simultaneous, simultaneous.peers[a]), false);
  for (const state of [simultaneous, policy(simultaneous, "awaiting_peer")]) {
    const allowed = policy(state, "allowed");
    assert.equal(ui.canSendChat(allowed, allowed.peers[a]), true);
    assert.equal(allowed.peers[a].relayChat.request, undefined);
    const closing = action(allowed, "REQUEST_RELAY_CHAT", {
      ...openScope, request: { allow: false, deadline: 6_000 },
    });
    assert.equal(ui.canSendChat(closing, closing.peers[a]), false);
    assert.equal(policy(closing, "allowed"), closing);
  }
  for (const failed of [tick(simultaneous, 5_000), action(simultaneous, "RELAY_CHAT_REQUEST_FAILED", openScope)]) {
    assert.equal(failed.peers[a].relayChat.failed, "open");
    assert.equal(policy(failed, "allowed"), failed);
  }
});

test("T-027 M2: a relayed message accepted for sending may lack a delivery receipt", () => {
  const active = action(policy(askingRelay(), "allowed"), "SELECT_CHAT_PEER", { peerId: a });
  const msg_id = "01234567-0123-4123-8123-0123456789ab";
  const sending = action(active, "ADD_LOCAL_CHAT_SENDING", { peerId: a, tier: 2, body: "请核对", correlationId: "cid" });
  const sent = event(sending, "chat_sent", { peer_id: a, msg_id, correlation_id: "cid" });
  const delivered = (s) => event(s, "chat_delivered", { msg_id, status: "Delivered" });
  for (const code of ["IoError", "PeerDisconnected", "ChatRelayForbidden"]) {
    for (const interrupted of [sent, policy(sent, "awaiting_peer"), action(sent, "REQUEST_RELAY_CHAT", {
      ...openScope, request: { allow: false, deadline: 6_000 },
    }), event(sent, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null })]) {
      const failed = event(interrupted, "chat_failed", { msg_id, code });
      assert.equal(failed.chatMessagesByPeer[a].length, 1);
      assert.equal(failed.chatMessagesByPeer[a][0].status, "unconfirmed");
      assert.equal(failed.chatDraftsByPeer[a], "请核对");
      assert.match(render(ui.ConversationsView, failed), /送达状态未确认，请核对后再重试/);
      assert.doesNotMatch(render(ui.ConversationsView, failed), /未发送/);
      assert.doesNotMatch(JSON.stringify(failed.toasts), /消息发送失败/);
      const received = delivered(failed);
      assert.equal(received.chatMessagesByPeer[a][0].status, "delivered");
      assert.equal(received.chatDraftsByPeer[a], "");
      assert.equal(event(received, "chat_failed", { msg_id, code }), received);
      const edited = action(failed, "SET_CHAT_DRAFT", { peerId: a, draft: "新草稿" });
      assert.equal(delivered(edited).chatDraftsByPeer[a], "新草稿");
    }
  }
  const disconnected = action(sent, "SERVICE_DISCONNECTED");
  const recovered = event(disconnected, "peer_timeline_page", { peer_id: a, has_more: false, items: [
    { kind: "chat", msg_id, direction: "send", delivery_state: "delivered", timestamp_ms: "1000",
      path_tier: "Tier2PeerRelay", body: "请核对" },
  ] });
  assert.equal(recovered.chatMessagesByPeer[a][0].status, "delivered");
  assert.equal(recovered.chatDraftsByPeer[a], "");
});

test("T-027 M3: blur and tray hide preserve the visible peer's count until visible focus returns", async (t) => {
  let visible = true;
  let focused = true;
  const page = Object.assign(new EventTarget(), { hasFocus: () => focused });
  Object.defineProperty(page, "hidden", { get: () => !visible });
  const old = Object.getOwnPropertyDescriptor(globalThis, "document");
  Object.defineProperty(globalThis, "document", { value: page, configurable: true });
  t.after(() => {
    if (old) Object.defineProperty(globalThis, "document", old);
    else delete globalThis.document;
  });
  const marked = [];
  const s = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "mark_conversation_read") marked.push(args.command.peer_id);
  });
  await turn();
  for (const peer_id of [a, b]) {
    s.emit({ type: "peer_discovered", peer_id, device_name: "电脑", address, tcp_port: 31234, source: "broadcast" });
    s.emit({ type: "pairing_completed", peer_id });
  }
  s.dispatch({ type: "SELECT_CHAT_PEER", peerId: a });
  const blur = () => { focused = false; window.dispatchEvent(new Event("blur")); };
  const focus = () => { focused = true; window.dispatchEvent(new Event("focus")); };
  const changeVisibility = (v) => { visible = v; page.dispatchEvent(new Event("visibilitychange")); };
  const incoming = (peer_id, msg_id) => s.emit({ type: "chat_received", peer_id, msg_id, utc_ms: "1000", body: "新消息" });
  blur();
  incoming(a, "m1");
  assert.equal(s.state().unreadChatCount, 1);
  changeVisibility(false);
  incoming(a, "m2");
  incoming(b, "m3");
  focus();
  s.emit({ type: "recent_conversations_snapshot", truncated: false, conversations: [a, b].map((peer_id) => ({
    peer_id, last_kind: "chat", last_activity_ms: "1000", last_preview: "消息", unread_count: peer_id === a ? "2" : "1",
  })) });
  assert.equal(s.state().unreadChatCount, 3);
  assert.deepEqual(marked, []);
  assert.match(render(ui.ConversationsView, s.state()), /未读消息 2 条/);
  changeVisibility(true);
  focus();
  await turn();
  assert.deepEqual(s.calls.slice(-2), ["mark_conversation_read", "list_recent_conversations"]);
  assert.deepEqual(marked, [a]);
  assert.deepEqual(s.state().unreadByPeer, { [b]: 1 });
  changeVisibility(false);
  incoming(a, "m4");
  blur();
  changeVisibility(true);
  assert.deepEqual(marked, [a]);
  assert.equal(s.state().unreadChatCount, 2);
  focus();
  await turn();
  assert.deepEqual(marked, [a, a]);
  assert.equal(s.state().unreadChatCount, 1);
  s.session.close();
  const saved = s.state();
  blur();
  changeVisibility(false);
  assert.equal(s.state(), saved);
  focus();
  changeVisibility(true);
  assert.deepEqual(marked, [a, a]);
});

test("T-027 m1: the latest delivered reply refreshes the peer's preview and sort order, never a draft", async (t) => {
  const row = (peer_id, last_activity_ms) => ({ peer_id, last_activity_ms, last_kind: "chat",
    last_preview: "旧消息", unread_count: "0" });
  const base = event(trusted(trusted(fresh()), b), "recent_conversations_snapshot", {
    conversations: [row(b, "1010"), row(a, "980")], truncated: false,
  });
  const body = "你好\n\t" + "𠀀".repeat(80) + "不能泄漏";
  const sent = event(action(base, "ADD_LOCAL_CHAT_SENDING", { peerId: a, body, tier: 2, correlationId: "reply", atMs: 1020 }),
    "chat_sent", { peer_id: a, msg_id: "sent1", correlation_id: "reply" });
  assert.equal(sent.recentConversations[0].peer_id, b);
  const delivered = event(sent, "chat_delivered", { msg_id: "sent1", status: "Delivered" });
  assert.equal(delivered.recentConversations[0].peer_id, a);
  assert.equal(delivered.recentConversations[0].last_preview, "你好  " + "𠀀".repeat(76));
  assert.match(render(ui.ConversationsView, delivered), /gy-peer-item-sub">你好  𠀀/);
  const newer = event(sent, "chat_received", { peer_id: a, msg_id: "new", utc_ms: "1021", body: "更新的消息" });
  const delayed = event(newer, "chat_delivered", { msg_id: "sent1", status: "Delivered" });
  assert.equal(delayed.recentConversations[0].last_preview, "更新的消息");
  const s = shell(t, (cmd, _args, emit) => {
    if (cmd === "host_env") { emit(starting); return ui.PREVIEW_HOST_ENV; }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
  });
  await turn();
  const before = s.calls.length;
  s.emit({ type: "chat_delivered", msg_id: "actual", status: "Delivered" });
  assert.deepEqual(s.calls.slice(before), ["list_recent_conversations"]);
});

test("T-027 m2-m4: disconnection history, visible directory guidance and aligned inquiry controls", () => {
  const active = action(policy(askingRelay(), "allowed"), "SELECT_CHAT_PEER", { peerId: a });
  const disconnect = (s) => event(s, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null });
  const offline = disconnect(relayConnected(disconnect(active)));
  assert.deepEqual(offline.systemEventsByPeer[a].slice(-4).map((e) => e.text), [
    "已通过临时中继连接", "临时中继已断开。发送时会尝试重新连接。", "已通过临时中继连接", "临时中继已断开。发送时会尝试重新连接。",
  ]);
  const blocked = event(offline, "error", { code: "DiskPublishUnsupportedFs", detail: "", session_id: null });
  const html = render(ui.ConversationsView, { ...blocked, portal: { ...blocked.portal, running: true } });
  assert.match(html, /请先关闭手机传文件，再更改目录。<\/span>.*disabled="">换一个接收文件夹/);
  assert.doesNotMatch(render(ui.ConversationsView, blocked), /请先关闭手机传文件，再更改目录/);
  assert.match(render(ui.ConversationsView, fresh()), /gy-row gy-lookup-row"><input id="gy-onboard-addr".*<button type="button" class="gy-btn">询问/);
  const css = readFileSync(new URL("../desktop/styles.css", import.meta.url), "utf8");
  assert.match(css, /\.gy-row\s*\{[^}]*align-items:\s*center/);
  assert.match(css, /\.gy-lookup-row > \.gy-btn\s*\{[^}]*height:\s*var\(--gy-input-height\)/);
  assert.match(css, /\.gy-input\s*\{[^}]*height:\s*var\(--gy-input-height\)/);
});

test("T-027 file type: a dotted empty directory keeps reveal and removal, never forward or copy", async (t) => {
  const folder = {
    item_id: a.slice(0, 32) + ":0", session_id: a.slice(0, 32), file_index: 0, file_name: "实验.资料",
    rel_path: "实验.资料", size_bytes: "0", saved_at_ms: "1000", source_kind: "p2p", peer_id: b,
    source_label: "电脑 B", category: "folder", exists_on_disk: true,
  };
  const view = (item) => render(ui.FilesView, { ...action(fresh(), "SERVICE_CONNECTED"),
    activeView: "files", receivedFiles: [item], receivedFilesTotalMatched: "1" });
  const buttons = (html) => [...html.matchAll(/<button([^>]*)>(.*?)<\/button>/gs)]
    .filter(([, , label]) => /打开所在文件夹|^转发$|^复制路径$|^移除记录$|^清除失效记录$/.test(label))
    .map(([, attrs]) => attrs.includes("disabled="));
  const html = view(folder);
  assert.deepEqual(buttons(html), [false, true, true, false]);
  assert.match(html, /文件夹不支持转发或复制路径。.*打开所在文件夹.*转发.*复制路径.*移除记录/);
  assert.equal(html.split('aria-describedby="gy-item-reason-' + folder.item_id + '"').length - 1, 2);
  assert.doesNotMatch(html, /gy-file-row-missing|清除全部失效记录|gy-btn-primary/);
  const missing = { ...folder, exists_on_disk: false };
  const missingHtml = view(missing);
  assert.deepEqual(buttons(missingHtml), [true, true, true, false]);
  assert.match(missingHtml, /gy-file-row-missing.*文件已移动或删除，或暂时无法核验。.*清除失效记录/);
  const calls = [];
  globalThis.window = { __TAURI__: { core: { invoke: async (cmd) => {
    calls.push(cmd);
    return "/tmp/普通文件";
  } } } };
  t.after(() => { delete globalThis.window; });
  const dispatches = [];
  const actions = { dispatch: (act) => dispatches.push(act) };
  for (const row of [folder, missing]) {
    for (const kind of ["forward", "copy"]) await ui.actOnSavedItem(row, kind, actions, () => true);
  }
  assert.deepEqual(calls, []);
  assert.deepEqual(dispatches, []);
  const file = { ...folder, category: "other", file_name: "普通文件", rel_path: "普通文件" };
  for (const source_kind of ["p2p", "web_portal"]) {
    const row = { ...file, source_kind, peer_id: source_kind === "p2p" ? b : null };
    assert.deepEqual(buttons(view(row)), [false, false, false, false]);
    assert.doesNotMatch(view(row), /文件夹不支持转发或复制路径/);
    await ui.actOnSavedItem(row, "forward", actions, () => true);
  }
  assert.deepEqual(calls, ["resolve_saved_item_for_forward", "resolve_saved_item_for_forward"]);
  assert.equal(dispatches.filter((act) => act.type === "ADD_PENDING_SOURCES").length, 2);
});

test("T-027 file type: a changed or unverified row invalidates an in-flight file result", async (t) => {
  const file = {
    item_id: a.slice(0, 32) + ":0", session_id: a.slice(0, 32), file_index: 0, file_name: "零字节文件",
    rel_path: "零字节文件", size_bytes: "0", saved_at_ms: "1000", source_kind: "p2p", peer_id: b,
    source_label: "电脑 B", category: "other", exists_on_disk: true,
  };
  let authorize;
  const written = [];
  const before = Object.getOwnPropertyDescriptor(globalThis, "navigator");
  Object.defineProperty(globalThis, "navigator", { configurable: true,
    value: { clipboard: { writeText: async (path) => written.push(path) } } });
  globalThis.window = { __TAURI__: { core: {
    invoke: () => new Promise((resolve) => { authorize = resolve; }),
  } } };
  t.after(() => {
    delete globalThis.window;
    if (before) Object.defineProperty(globalThis, "navigator", before);
    else delete globalThis.navigator;
  });
  const actions = [];
  let rows = [{ ...file }];
  const run = (kind) => ui.actOnSavedItem(file, kind, { dispatch: (act) => actions.push(act) },
    () => ui.isCurrentSavedFile(file, rows));
  assert.equal(ui.isCurrentSavedFile(file, rows), true);
  for (const change of [{ category: "folder" }, { exists_on_disk: false }, { file_name: "不同文件" }]) {
    for (const kind of ["forward", "copy"]) {
      rows = [{ ...file }];
      const operation = run(kind);
      rows = [{ ...file, ...change }];
      authorize("/tmp/已过期");
      await operation;
    }
  }
  assert.deepEqual(written, []);
  assert.deepEqual(actions, []);
  rows = [{ ...file }];
  const copy = run("copy");
  authorize("/tmp/零字节文件");
  await copy;
  assert.deepEqual(written, ["/tmp/零字节文件"]);
  assert.equal(actions[0].tone, "success");
  const source = readFileSync(new URL("../desktop/views/FilesView.tsx", import.meta.url), "utf8");
  assert.match(source, /仅清除已确认缺失的记录，包括其他分页和未显示的筛选结果。无法核对的记录会跳过。不会删除硬盘文件。/);
});

test("T-027 files: each rejected operation blocks the row before rechecking, even without a reply", async (t) => {
  const item = {
    item_id: a.slice(0, 32) + ":0", session_id: a.slice(0, 32), file_index: 0, file_name: "笔记",
    rel_path: "笔记", size_bytes: "2", saved_at_ms: "1000", source_kind: "p2p", peer_id: b,
    source_label: "电脑 B", category: "other", exists_on_disk: true,
  };
  const commands = { forward: "resolve_saved_item_for_forward", reveal: "reveal_saved_item", copy: "copy_saved_item_path" };
  const calls = [];
  let code;
  globalThis.window = { __TAURI__: { core: { invoke: async (cmd) => {
    calls.push(cmd);
    throw { code, detail: "sensitive host detail" };
  } } } };
  t.after(() => { delete globalThis.window; });
  for (code of ["UnsafePath", "PermissionDenied", "ProtocolViolation"]) {
    for (const [kind, command] of Object.entries(commands)) {
      const row = { ...item, category: kind === "reveal" ? "folder" : "other" };
      let state = { ...action(fresh(), "SERVICE_CONNECTED"), activeView: "files", receivedFiles: [row] };
      let refreshed = 0;
      let disabledBeforeRefresh;
      const actions = {
        dispatch: (act) => { state = ui.reduceDesktopState(state, act); },
        loadReceivedFiles: async () => {
          refreshed++;
          disabledBeforeRefresh = !state.receivedFiles[0].exists_on_disk;
        },
      };
      await ui.actOnSavedItem(row, kind, actions, () => ui.isCurrentSavedFile(row, state.receivedFiles, kind));
      assert.equal(calls.pop(), command);
      assert.equal(refreshed, 1);
      assert.equal(disabledBeforeRefresh, true);
      assert.equal(state.activeView, "files");
      assert.deepEqual(state.pendingSources, []);
      assert.doesNotMatch(JSON.stringify(state.toasts), /sensitive host detail/);
      const html = render(ui.FilesView, state);
      assert.match(html, /文件已移动或删除，或暂时无法核验。/);
      const labels = [...html.matchAll(/<button([^>]*)>(.*?)<\/button>/gs)]
        .filter(([, , label]) => /打开所在文件夹|^转发$|^复制路径$|^清除失效记录$/.test(label))
        .map(([, attrs]) => attrs.includes("disabled="));
      assert.deepEqual(labels, [true, true, true, false]);
      for (const operation of Object.keys(commands)) {
        await ui.actOnSavedItem(state.receivedFiles[0], operation, actions, () => true);
      }
      assert.deepEqual(calls, []);
      const refreshedPage = event(state, "received_files_page", {
        items: [row], has_more: false, next_before_sort_key: null, next_before_item_id: null, total_matched: "1",
      });
      assert.equal(refreshedPage.receivedFiles[0].exists_on_disk, true);
    }
  }
});

const portalSecure = {
  ...ui.DISCONNECTED_PORTAL_SNAPSHOT, running: true, port: 8443, current_pin: "112233",
  urls: ["https://192.168.31.42:8443", "https://[fd42:12::1]:8443"],
  display_host: "device.local", fingerprint_hex: a,
};
const portalCompat = {
  ...portalSecure, compat_enabled: true, compat_port: 8080, compat_pin: "771122",
  compat_expires_at_ms: "601000", locked_until_ms: "61000",
};

test("T-027 portal: manual HTTP shows only independent PIN, future HTTPS separately, no QR or secure controls", () => {
  const html = render(ui.PhonePortalView, { ...fresh(), portal: portalCompat });
  const panel = html.match(/<section[^>]*aria-label="明文 HTTP 访问地址">(.*?)<\/section>/s)?.[1];
  assert.ok(panel);
  assert.match(panel, /http:\/\/192\.168\.31\.42:8080.*复制.*http:\/\/\[fd42:12::1\]:8080.*复制.*独立 PIN.*771122/);
  assert.doesNotMatch(panel, /https:\/\//);
  assert.match(html, /切回 HTTPS 后使用.*https:\/\/192\.168\.31\.42:8443.*https:\/\/\[fd42:12::1\]:8443/);
  assert.match(html, /手机浏览器中手动输入.*独立 PIN.*可能被截获或篡改/);
  assert.doesNotMatch(html, /112233|扫码|已锁定 60 秒|gy-fp-grid|证书|更换 6 位 PIN|gy-btn-primary|立即关闭并切回|data:image|<img/);
  assert.equal(html.match(/771122/g)?.length, 1);
  const source = readFileSync(new URL("../desktop/main.tsx", import.meta.url), "utf8");
  assert.equal(source.match(/>\s*立即关闭并切回 HTTPS\s*<\/button>/g)?.length, 1);
});

test("T-027 portal: no host, port or PIN guessing when plaintext details conflict or are unavailable", () => {
  const addresses = (patch) => ui.portalAddresses({ ...portalCompat, ...patch }, 1_000);
  for (const url of [
    "http://10.1.1.1:8443", "https://192.168.1.1:8443/", "https://10.0.0.1:8443?q=1",
    "https://10.0.0.1:8443#x", "https://10.0.0.1:8443/../", "https://192.168.0.1:1234",
    "https://user:pass@10.0.0.1:8443", "https://device.local:8443", "https://127.0.0.1:8443",
    "https://[::1]:8443", "https://[::ffff:7f00:1]:8443", "https://[2001:db8::1]:8443",
    "https://0.0.0.0:8443", "https://192.168.01.1:8443", "https://10.1.2.3",
    "https://[fd00::1%eth0]:8443", "https://[fd00::1]:8443\n", "https://10.1.2.3:08443",
    "https://8.8.8.8:8443", "https://192.168.1.2:8443@bad.local", "https://192.168.1.2.evil:8443",
  ]) {
    assert.deepEqual(addresses({ urls: [url] }), { https: [], active: [], pin: null }, url);
  }
  for (const patch of [
    { compat_port: null }, { compat_port: 8443 }, { compat_port: 80 }, { port: null }, { running: false },
    { compat_expires_at_ms: null }, { compat_expires_at_ms: "1000" }, { urls: [] },
  ]) {
    assert.deepEqual(addresses(patch).active, []);
    assert.equal(addresses(patch).pin, null);
  }
  for (const compat_pin of [null, portalSecure.current_pin]) {
    assert.equal(addresses({ compat_pin }).pin, null);
    const html = render(ui.PhonePortalView, { ...fresh(), portal: { ...portalCompat, compat_pin } });
    assert.doesNotMatch(html, /112233|771122|扫码|data:image/);
  }
  const urls = [...portalSecure.urls, ...portalSecure.urls, "https://192.168.31.42:8443/malformed"];
  assert.deepEqual(addresses({ urls }).active, ["http://192.168.31.42:8080", "http://[fd42:12::1]:8080"]);
});

test("T-027 portal: fresh snapshots win across manual return, expiry and delayed old PINs", async (t) => {
  let current = portalSecure;
  let releaseOld;
  let hold = false;
  const live = shell(t, (cmd, _args, emit) => {
    if (cmd === "host_env") { emit(starting); return ui.PREVIEW_HOST_ENV; }
    if (cmd === "portal_snapshot") {
      if (hold) return new Promise((resolve) => { releaseOld = resolve; });
      return current;
    }
  });
  await turn();
  const html = () => render(ui.PhonePortalView, live.state());
  const change = (enabled) => live.emit({ type: "web_portal_compat_changed", enabled,
    port: enabled ? 8080 : null, ...(enabled ? { expires_at_ms: "601000" } : {}) });
  assert.match(html(), /112233.*data:image.*gy-fp-grid/);
  for (const expire of [false, true]) {
    current = portalCompat;
    change(true);
    assert.doesNotMatch(html(), /112233|771122|扫码|data:image/);
    await turn();
    assert.equal(live.state().portal.current_pin, null);
    assert.match(html(), /771122/);
    hold = true;
    const old = live.session.refreshPortal();
    hold = false;
    if (expire) {
      live.dispatch({ type: "TICK_CLOCK", nowMs: 601_000 });
      assert.doesNotMatch(html(), /771122|112233|http:\/\/192|data:image/);
      assert.match(html(), /明文访问已到期/);
    }
    current = { ...portalSecure, current_pin: "334455" };
    change(false);
    assert.doesNotMatch(html(), /112233|334455|771122|http:\/\/192/);
    await turn();
    releaseOld(portalCompat);
    await old;
    assert.match(html(), /更换 6 位 PIN.*https:\/\/192\.168\.31\.42:8443.*334455.*data:image.*gy-fp-grid/);
    assert.doesNotMatch(html(), /明文 HTTP 访问地址|112233|771122|http:\/\/192/);
  }
});

test("T-027 relay: a live join before host_env Started and its replay share one closed generation", async (t) => {
  const join = { type: "peer_connection_changed", peer_id: a, connected: true, path_tier: "Tier2PeerRelay" };
  const first = { type: "relay_chat_policy_changed", peer_id: a, session_id: "7", state: "forbid" };
  const live = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(join);
      emit(first);
      emit(starting);
      emit(discovery);
      emit({ type: "relay_host_changed", listening: false, address: null });
      emit(join);
      emit(first);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "list_known_peers") emit({ type: "known_peers_snapshot", truncated: false,
      peers: [{ peer_id: a, display_name: "电脑 A", visual_state: "Trusted", presence: "unknown", last_addrs: [] }] });
  });
  await turn();
  live.dispatch({ type: "SELECT_CHAT_PEER", peerId: a });
  const after = live.state();
  assert.equal(after.serviceStatus, "connected");
  assert.equal(after.peers[a].relayChat.sessionId, first.session_id);
  assert.equal(after.systemEventsByPeer[a].length, 1);
  assert.equal(ui.canSendChat(after, after.peers[a]), false);
  assert.match(render(ui.ConversationsView, after), /本会话允许聊天/);
  live.emit({ ...first, state: "allowed" });
  assert.equal(ui.canSendChat(live.state(), live.state().peers[a]), false);
  live.dispatch({ type: "REQUEST_RELAY_CHAT", ...openScope });
  live.emit({ ...first, state: "awaiting_peer" });
  assert.match(render(ui.ConversationsView, live.state()), /撤回同意/);
  live.emit({ ...first, state: "allowed" });
  assert.match(render(ui.ConversationsView, live.state()), /关闭聊天/);
  // The bootstrap exception is one-shot. A fresh same-tier connection now
  // retires the old generation, even when there was no disconnect event.
  live.emit(join);
  for (const state of ["forbid", "allowed", "awaiting_peer"]) live.emit({ ...first, state });
  assert.equal(live.state().peers[a].relayChat, undefined);
  live.emit({ ...first, session_id: "8" });
  assert.equal(live.state().peers[a].relayChat.state, "forbid");
});

test("T-027 relay: replay refuses lower generations, genuine disconnects, trust loss and tier changes", () => {
  const observed = policy(relayConnected(trusted(fresh())), "forbid", "9");
  const replay = event(observed, "started", starting);
  const awaiting = relayConnected(replay);
  for (const phase of ["allowed", "awaiting_peer"]) {
    for (const generation of ["8", "9", "10"]) assert.equal(policy(awaiting, phase, generation), awaiting);
  }
  assert.equal(policy(awaiting, "forbid", "8"), awaiting);
  const newer = policy(awaiting, "forbid", "10");
  assert.equal(newer.peers[a].relayChat.sessionId, "10");
  assert.equal(policy(newer, "forbid", "9"), newer);
  for (const at of [observed, replay, awaiting]) {
    const off = event(at, "peer_connection_changed", { peer_id: a, path_tier: null, connected: false });
    const direct = event(at, "peer_connection_changed", { peer_id: a, path_tier: "Tier0Direct", connected: true });
    const untrusted = event(at, "trust_changed", { peer_id: a, visual_state: "Revoked" });
    for (const previous of [off, direct, untrusted]) {
      const again = relayConnected(event(previous, "started", starting));
      for (const phase of ["forbid", "allowed", "awaiting_peer"]) {
        assert.equal(policy(again, phase, "9"), again);
      }
      assert.equal(again.peers[a].relayChat, undefined);
    }
  }
});

test("T-027 portal: silent HTTP PIN rotation is read only while visible, one request at a time", async (t) => {
  let response = portalCompat;
  let hold = false;
  let releaseOld;
  const live = shell(t, (cmd, _args, emit) => {
    if (cmd === "host_env") { emit(starting); return { ...ui.PREVIEW_HOST_ENV, platform: "linux" }; }
    if (cmd === "portal_snapshot") return hold ? new Promise((resolve) => { releaseOld = resolve; }) : response;
  });
  await turn();
  const count = () => live.calls.filter((name) => name === "portal_snapshot").length;
  const timers = new Map();
  let id = 0;
  window.setTimeout = (fn, delay) => {
    assert.equal(delay, 12_000);
    timers.set(++id, fn);
    return id;
  };
  window.clearTimeout = (key) => { timers.delete(key); };
  const fire = () => {
    assert.equal(timers.size, 1);
    const [[key, fn]] = timers;
    timers.delete(key);
    void fn();
  };
  assert.equal(ui.showingCompatPortal(live.state()), false);
  live.session.watchCompatPin()();
  assert.equal(count(), 1);
  live.dispatch({ type: "SET_VIEW", view: "portal" });
  assert.equal(ui.showingCompatPortal(live.state()), true);
  for (const patch of [
    { serviceStatus: "connecting" }, { serviceStatus: "disconnected" }, { windowForeground: false },
    { portal: portalSecure }, { isPreview: true }, { activeView: "files" },
  ]) assert.equal(ui.showingCompatPortal({ ...live.state(), ...patch }), false);
  response = { ...portalCompat, compat_pin: "448899" };
  const leave = live.session.watchCompatPin();
  assert.equal(count(), 2);
  await turn();
  assert.equal(live.state().portal.compat_pin, "448899");
  response = { ...portalCompat, compat_pin: "998877" };
  fire();
  await turn();
  assert.equal(live.state().portal.compat_pin, "998877");
  assert.equal(count(), 3);
  hold = true;
  fire();
  assert.equal(count(), 4);
  assert.equal(timers.size, 0, "next timer waits for the current result");
  live.dispatch({ type: "SET_VIEW", view: "files" });
  leave();
  live.dispatch({ type: "SET_VIEW", view: "portal" });
  const stop = live.session.watchCompatPin();
  assert.equal(count(), 4, "re-entry cannot queue a second simultaneous read");
  hold = false;
  response = { ...portalCompat, compat_pin: "665544" };
  releaseOld(portalCompat);
  await turn();
  assert.equal(count(), 5);
  assert.equal(live.state().portal.compat_pin, "665544");
  assert.equal(live.state().portal.current_pin, null);
  assert.equal(timers.size, 1);
  stop();
  assert.equal(timers.size, 0);
  hold = true;
  live.session.watchCompatPin();
  hold = false;
  response = portalSecure;
  live.emit({ type: "web_portal_compat_changed", enabled: false, port: null });
  await turn();
  releaseOld(portalCompat);
  await turn();
  assert.equal(live.state().portal.compat_enabled, false);
  assert.equal(live.state().portal.current_pin, portalSecure.current_pin);
  assert.equal(timers.size, 0);
  response = portalCompat;
  await live.session.refreshPortal();
  live.session.watchCompatPin();
  await turn();
  assert.equal(timers.size, 1);
  live.session.close();
  assert.equal(timers.size, 0);
  assert.equal(live.calls.includes("web_portal"), false, "a refresh never rotates the HTTPS PIN");
});

test("T-028 settings are off by default, mask credentials and show actionable status without raw errors", () => {
  const state = action(fresh(), "SERVICE_CONNECTED");
  const section = (s) => render(ui.CoordServerSection, s);
  assert.match(section(state), /校内协调服管理员获取地址和分区名.*校内协调服地址/);
  assert.match(section(state), /默认关闭.*已关闭.*IP:端口.*type="password".*autoComplete="off".*访问口令仅本次运行有效，重启后需重新填写.*aria-checked="false".*开启并连接/i);
  const config = { addr: "192.168.1.5:35201", partition: "lab-a", enabled: true };
  const status = (s, phase, error = null) => event(s, "coord_server_status_changed", { ...config, state: phase, error });
  const waiting = status(state, "connecting");
  assert.match(section(waiting), /正在连接/);
  const connected = status(waiting, "connected");
  assert.match(section(connected), /已连接.*192.168.1.5:35201.*lab-a.*aria-checked="true".*关闭协调服/);
  assert.equal(connected.preferences.coord_server_addr, config.addr);
  assert.equal("auth_token" in connected.preferences, false);
  const rejected = section(status(connected, "error", "permission_denied"));
  assert.match(rejected, /未获准加入分区.*重试连接.*关闭协调服/);
  assert.doesNotMatch(rejected, /permission_denied|gy-btn-primary|auth_token/);
  assert.match(section(status(connected, "error", "unavailable")), /暂时连不上协调服/);
  assert.doesNotMatch(section(action(connected, "SERVICE_DISCONNECTED")), /已连接/);
});

test("T-028 directory candidates can pair, school relay uses the per-session chat guard", () => {
  const nearby = action(discovered(fresh(), a, "directory"), "SET_CONVERSATIONS_TAB", { tab: "nearby" });
  assert.match(render(ui.ConversationsView, nearby), /同分区目录.*<button type="button" class="gy-btn gy-btn-sm">配对/);
  const paired = event(nearby, "pairing_completed", { peer_id: a });
  const selected = action(paired, "SELECT_CHAT_PEER", { peerId: a });
  const connected = event(selected, "peer_connection_changed", { peer_id: a, connected: true, path_tier: "Tier3ServerRelay" });
  const closed = policy(connected, "forbid");
  assert.equal(ui.canSendChat(closed, closed.peers[a]), false);
  assert.match(render(ui.ConversationsView, closed), /校内中继.*经中继聊天默认关闭/);
  const asked = action(closed, "REQUEST_RELAY_CHAT", { peerId: a, sessionId: "7", request: { allow: true, deadline: 11_000 } });
  const allowed = policy(policy(asked, "awaiting_peer"), "allowed");
  assert.equal(ui.canSendChat(allowed, allowed.peers[a]), true);
  assert.match(render(ui.ConversationsView, allowed), /gy-timeline-title.*经中继.*校内中继.*gy-composer-row.*经中继.*关闭聊天/);
  const disconnected = event(allowed, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null });
  assert.equal(disconnected.peers[a].relayChat, undefined);
  assert.match(render(ui.ConversationsView, disconnected), /校内中继已断开/);
});

test("T-028/B14: pairing reads the verified name without polling or delaying relay events", async (t) => {
  let reads = 0;
  let finishRead;
  const mock = shell(t, (cmd, args, emit) => {
    if (cmd === "host_env") {
      emit(starting);
      return ui.PREVIEW_HOST_ENV;
    }
    if (cmd === "portal_snapshot") return ui.DISCONNECTED_PORTAL_SNAPSHOT;
    if (args.command.type === "get_preferences") {
      emit({ type: "preferences_snapshot", values: { ...ui.DEFAULT_PREFERENCES, presence_auto_refresh: false } });
    }
    if (args.command.type === "list_known_peers" && ++reads === 2) {
      return new Promise((resolve) => { finishRead = resolve; });
    }
  });
  await turn();
  assert.equal(reads, 1);
  assert.equal(ui.mayRefreshPresence(mock.state()), false);
  mock.emit({ type: "peer_discovered", peer_id: a, device_name: "临时目录名", address, tcp_port: 31234, source: "directory" });
  assert.equal(ui.getPeerDisplayName(mock.state(), a), "临时目录名");
  mock.emit({ type: "pairing_completed", peer_id: a });
  mock.emit({ type: "peer_connection_changed", peer_id: a, connected: true, path_tier: "Tier3ServerRelay" });
  assert.equal(reads, 2);
  assert.equal(mock.state().peers[a].trustState, "Trusted");
  assert.equal(mock.state().peers[a].tier, 3);
  assert.notEqual(ui.getPeerDisplayName(mock.state(), a), "临时目录名");
  mock.emit({ type: "known_peers_snapshot", truncated: false, peers: [{
    peer_id: a, display_name: "核实名称", visual_state: "Trusted", presence: "unknown", last_addrs: [],
  }] });
  finishRead();
  await turn();
  assert.equal(ui.getPeerDisplayName(mock.state(), a), "核实名称");
  assert.deepEqual(ui.deliveryTarget(mock.state().peers[a]).addresses, []);
  assert.equal(mock.state().peers[a].tier, 3);
  assert.equal(mock.calls.includes("refresh_presence"), false);
  assert.equal(reads, 2);
});

test("T-028 switching directory scope drops only its unpaired candidates", () => {
  const status = (s, partition) => event(s, "coord_server_status_changed", {
    addr: "127.0.0.1:35201", partition, enabled: true, state: "connected", error: null,
  });
  const base = discovered(status(fresh(), "old"), a, "directory");
  const fromLan = discovered(discovered(base, b), b, "directory");
  const selected = action(fromLan, "SELECT_CHAT_PEER", { peerId: a });
  const next = status(selected, "new");
  assert.equal(next.selectedPeerForChat, null);
  assert.equal(next.peers[a], undefined);
  assert.equal(next.peers[b].discoverySource, "broadcast");
  assert.deepEqual(next.peerOrder, [b]);
  const paired = event(base, "pairing_completed", { peer_id: a });
  const disabled = event(paired, "coord_server_status_changed", {
    addr: "", partition: "", enabled: false, state: "disabled", error: null,
  });
  assert.equal(disabled.peers[a].trustState, "Trusted");
  assert.equal(disabled.peers[a].discoverySource, null);
});

test("T-028 lease: a directory hint cannot replace a known name, direct route or port", () => {
  const observed = (s) => event(s, "peer_discovered", {
    source: "directory", peer_id: a, address: "192.168.1.6", tcp_port: 39654, device_name: "未核验目录名",
  });
  const trustedPeer = { peer_id: a, display_name: "原设备", visual_state: "Trusted", presence: "unknown",
    last_addrs: [address], last_tcp_port: 31234 };
  const known = (s) => event(s, "known_peers_snapshot", { truncated: false, peers: [trustedPeer] });
  const target = { peer_id: a, addresses: [address], tcp_port: 31234 };
  for (const seen of [known(observed(fresh())), observed(known(fresh()))]) {
    assert.equal(ui.getPeerDisplayName(seen, a), "原设备");
    assert.deepEqual(ui.peerToDtoTarget(seen.peers[a]), target);
    const connected = event(seen, "peer_connection_changed", { peer_id: a, connected: true, path_tier: "Tier3ServerRelay" });
    const expired = action(connected, "TICK_CLOCK", { nowMs: 8_000 });
    assert.equal(expired.peers[a].directoryCandidate, undefined);
    assert.equal(expired.peers[a].tier, 3);
    assert.deepEqual(ui.deliveryTarget(expired.peers[a]), target);
    const disconnected = event(expired, "peer_connection_changed", { peer_id: a, connected: false, path_tier: null });
    assert.deepEqual(ui.deliveryTarget(disconnected.peers[a]), target);
    assert.equal(ui.getPeerDisplayName(disconnected, a), "原设备");
  }
  const paired = event(observed(fresh()), "pairing_completed", { peer_id: a });
  assert.deepEqual(ui.deliveryTarget(paired.peers[a]).addresses, []);
  assert.equal(ui.pairingTarget(paired.peers[a], 1_000), null);
  assert.notEqual(ui.getPeerDisplayName(paired, a), "未核验目录名");
});

test("T-028 lease: only explicit pairing can use a live hint, renewal extends it, LAN peers survive", () => {
  const seen = discovered(fresh(), a, "directory");
  const target = { peer_id: a, addresses: [address], tcp_port: 31234 };
  assert.deepEqual(ui.pairingTarget(seen.peers[a], 7_999), target);
  assert.equal(ui.pairingTarget(seen.peers[a], 8_000), null);
  assert.deepEqual(ui.peerToDtoTarget(seen.peers[a]).addresses, []);
  const renewed = discovered(action(seen, "TICK_CLOCK", { nowMs: 4_000 }), a, "directory");
  const mixed = action(discovered(renewed, b), "SET_CONVERSATIONS_TAB", { tab: "nearby" });
  assert.match(render(ui.ConversationsView, mixed), /附近设备.*同分区目录.*局域网发现/);
  const first = action(mixed, "TICK_CLOCK", { nowMs: 8_000 });
  assert.deepEqual(ui.pairingTarget(first.peers[a], 8_000), target);
  const second = action(first, "TICK_CLOCK", { nowMs: 11_000 });
  assert.equal(second.peers[a], undefined);
  assert.deepEqual(second.peerOrder, [b]);
  const laterLan = event(seen, "peer_discovered", {
    source: "broadcast", peer_id: a, address: "10.1.2.3", tcp_port: 39555, device_name: "独立发现",
  });
  const after = action(laterLan, "TICK_CLOCK", { nowMs: 8_000 });
  assert.deepEqual(ui.peerToDtoTarget(after.peers[a]), { peer_id: a, addresses: ["10.1.2.3"], tcp_port: 39555 });
  assert.equal(ui.getPeerDisplayName(after, a), "独立发现");
});
