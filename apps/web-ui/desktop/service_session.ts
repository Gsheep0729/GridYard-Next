// SPDX-License-Identifier: MIT OR Apache-2.0
// A session owns both listeners and all snapshot reads. Late resolutions from
// an unmounted React effect or an earlier reconnect must not update the UI.

import { PREFERENCE_KEYS } from "../shared/schemas.js";
import type { CoreCommand, CoreEvent, PortalSnapshot } from "../shared/schemas.js";
import {
  getHostEnv, getPortalSnapshot, isTauriRuntime, sendCommand, sendPortalLifecycleCommand, subscribeEvents, subscribeNativeFileDrop,
} from "./bridge.js";
import type { DesktopAction, DesktopState } from "./state.js";

export function isWindowForeground(): boolean {
  return typeof document === "undefined" || (!document.hidden && document.hasFocus());
}

export function mayRefreshPresence(state: DesktopState): boolean {
  return !state.isPreview && state.serviceStatus === "connected" && state.preferencesLoaded &&
    state.preferences.presence_auto_refresh && state.trustStoreState === "healthy";
}

export function showingCompatPortal(state: DesktopState): boolean {
  return state.activeView === "portal" && state.windowForeground && !state.isPreview &&
    state.serviceStatus === "connected" && state.portal.running && state.portal.compat_enabled;
}

export type ServiceSession = {
  close(): void;
  setPortalRunning(running: boolean, port?: number): Promise<boolean>;
  refreshPortal(): Promise<PortalSnapshot | null>;
  watchCompatPin(): () => void;
  refreshPreferences(): Promise<void>;
};

export function connectDesktopService(
  dispatch: (action: DesktopAction) => void,
  read: () => DesktopState,
  onDrop: (paths: readonly string[]) => void,
): ServiceSession {
  let active = true;
  let portalRevision = 0;
  let portalRead: Promise<PortalSnapshot> | undefined;
  let stopWatchingPin: (() => void) | undefined;
  const preview = !isTauriRuntime();
  const stops: Array<() => void> = [];
  let watchdog: number | undefined;
  let started = false;
  let trustUnavailable = false;
  let bootstrapped = false;

  function close(): void {
    active = false;
    stopWatchingPin?.();
    window.clearTimeout(watchdog);
    for (const stop of stops.splice(0)) stop();
  }

  function fail(): void {
    if (!active) return;
    close();
    dispatch({ type: "SERVICE_DISCONNECTED" });
  }

  function keep(stop: () => void): boolean {
    if (active) stops.push(stop);
    else stop();
    return active;
  }

  function checkReady(): void {
    if (!active || !bootstrapped || (!preview && !started)) return;
    window.clearTimeout(watchdog);
    dispatch({ type: "SERVICE_CONNECTED" });
  }

  async function refreshPreferences(): Promise<void> {
    if (!active || preview) return;
    try {
      await sendCommand({ type: "get_preferences" });
    } catch (err) {
      if (!active) return;
      // handle_get_preferences rejects corrupt values with exactly the affected key.
      // Other failures, including a dropped command reply, still require reconnect.
      const reason = err instanceof Error ? err.message : err;
      const key = PREFERENCE_KEYS.find((name) => reason === `CodecError: ${name}`);
      if (!key) return fail();
      dispatch({ type: "PREFERENCE_UNREADABLE", key });
    }
  }

  async function refreshPortal(current = () => true): Promise<PortalSnapshot | null> {
    if (!active) return null;
    const revision = ++portalRevision;
    const request = getPortalSnapshot();
    portalRead = request;
    try {
      const snapshot = await request;
      if (!active || revision !== portalRevision || !current()) return null;
      dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot });
      return snapshot;
    } catch {
      if (revision === portalRevision && current()) fail();
      return null;
    } finally {
      if (portalRead === request) portalRead = undefined;
    }
  }

  // The HTTP PIN also changes on a lockout, but only HTTPS lockouts are
  // broadcast to the desktop. Read the current value, never rotate either PIN.
  function watchCompatPin(): () => void {
    stopWatchingPin?.();
    let watching = true;
    let timer: number | undefined;
    const current = () => active && watching && showingCompatPortal(read());
    const stop = () => {
      watching = false;
      window.clearTimeout(timer);
      if (stopWatchingPin === stop) stopWatchingPin = undefined;
    };
    async function poll(): Promise<void> {
      // A fast tab switch must not stack reads behind an earlier request.
      while (current() && portalRead) await portalRead.catch(() => {});
      if (!current()) return;
      const snapshot = await refreshPortal(current);
      if (current() && snapshot?.compat_enabled !== false) timer = window.setTimeout(poll, 12_000);
    }
    stopWatchingPin = stop;
    void poll();
    return stop;
  }

  async function setPortalRunning(running: boolean, port?: number): Promise<boolean> {
    if (!active || read().portalBusy) return false;
    dispatch({ type: "PORTAL_OPERATION", busy: true, warning: null });
    let error: string | null = null;
    try {
      await sendPortalLifecycleCommand(running, port);
    } catch (err) {
      error = err instanceof Error ? err.message : typeof err === "string" ? err : "";
    }
    const snapshot = await refreshPortal();
    if (!active) return false;
    void refreshPreferences();
    let warning: string | null = null;
    if (error !== null) {
      if (preview) warning = "当前为只读预览，请使用桌面端。";
      else if (error.includes("web_portal_disabled_by_env")) warning = "当前启动环境已禁用手机传文件。";
      else if (error.startsWith("HistoryStoreCorrupt")) {
        warning = !running && snapshot?.running === false
          ? "本次已关闭，但未能保存设置。下次启动时可能重新开启，请检查本地存储。"
          : "未能保存手机传文件设置，请检查本地存储后重试。";
      } else warning = "未能完成操作，请查看当前运行状态后重试。";
    }
    dispatch({ type: "PORTAL_OPERATION", busy: false, warning });
    return error === null && snapshot?.running === running;
  }

  function queryFiles(): Promise<void> {
    const f = read().receivedFilesFilter;
    return sendCommand({
      type: "list_received_files",
      query: f.query || undefined,
      category: f.category,
      source: f.source,
      peer_id: f.source === "peer" ? f.peerId ?? undefined : undefined,
      sort: f.sort,
      limit: 50,
    });
  }
  const recent: CoreCommand = { type: "list_recent_conversations", limit: 50 };

  function markViewed(peerId: string): void {
    void sendCommand({ type: "mark_conversation_read", peer_id: peerId })
      .catch(() => {}).then(() => { if (active) return sendCommand(recent); }).catch(() => {});
  }

  // A timeline can remain mounted in the tray. Track focus synchronously:
  // React may not have committed a blur before the next event arrives.
  let foreground = read().windowForeground;
  function updateForeground(): void {
    if (!active) return;
    const visible = isWindowForeground();
    if (visible === foreground) return;
    foreground = visible;
    dispatch({ type: "WINDOW_FOREGROUND", active: visible });
    const current = read();
    const id = current.selectedPeerForChat;
    if (visible && current.serviceStatus === "connected" && current.activeView === "conversations" &&
        id && current.peers[id]) markViewed(id);
  }

  function onEvent(event: CoreEvent): void {
    if (!active) return;
    const previouslyVisible = foreground;
    if (event.type === "chat_received" || event.type === "recent_conversations_snapshot") updateForeground();
    dispatch({ type: "CORE_EVENT", event });
    switch (event.type) {
      case "started":
        started = true;
        trustUnavailable = event.trust_store_state === "corrupt_or_unreadable";
        checkReady();
        break;
      case "preference_updated":
        if (read().unreadablePreference === event.key) void refreshPreferences();
        if (event.key === "receive_dir") void queryFiles().catch(() => {});
        break;
      case "pairing_completed":
        // Read the verified name from Core even when presence polling is off.
        void sendCommand({ type: "list_known_peers" }).catch(() => {});
        break;
      case "transfer_finished":
      case "web_portal_upload_completed":
        void sendCommand(recent).catch(() => {});
        void queryFiles().catch(() => {});
        break;
      case "received_records_removed":
        void queryFiles().catch(() => {});
        break;
      case "chat_delivered":
        void sendCommand(recent).catch(() => {});
        break;
      case "chat_received": {
        const current = read();
        if (foreground && current.activeView === "conversations" && current.selectedPeerForChat === event.peer_id &&
            current.peers[event.peer_id] !== undefined) {
          if (previouslyVisible) markViewed(event.peer_id);
        } else void sendCommand(recent).catch(() => {});
        break;
      }
      case "web_portal_stopped":
        ++portalRevision;
        break;
      case "web_portal_started":
      case "web_portal_session_authorized":
      case "web_portal_certificate_changed":
      case "web_portal_compat_changed":
      case "web_portal_pin_locked":
      case "web_portal_pin_unlocked":
        void refreshPortal();
        break;
    }
  }

  async function start(): Promise<void> {
    if (!preview) {
      if (typeof document !== "undefined") {
        const host = window;
        const page = document;
        host.addEventListener("focus", updateForeground);
        host.addEventListener("blur", updateForeground);
        page.addEventListener("visibilitychange", updateForeground);
        stops.push(() => {
          host.removeEventListener("focus", updateForeground);
          host.removeEventListener("blur", updateForeground);
          page.removeEventListener("visibilitychange", updateForeground);
        });
        updateForeground();
      }
      watchdog = window.setTimeout(fail, 10_000);
      // host_env re-emits current Started and discovery. Never call it from Started.
      if (!keep(await subscribeEvents(onEvent, (_reason, affectsConnection) => {
        // A malformed revocation must never leave the previous Allow active.
        if (affectsConnection) return fail();
        if (active) dispatch({ type: "PUSH_TOAST", tone: "warning", id: "invalid-event", message: "收到了无法识别的状态更新，请重新连接。" });
      }))) return;
      if (!keep(await subscribeNativeFileDrop((paths) => { if (active) onDrop(paths); }))) return;
    }
    const env = await getHostEnv();
    if (!active) return;
    dispatch({ type: "SET_HOST_ENV", env, isPreview: preview });
    await refreshPortal();
    if (!active) return;
    if (!preview) {
      // A broken trust store still needs the live repair action. It must not
      // turn a connected host into a permanent reconnect loop.
      await refreshPreferences();
      if (!active) return;
      if (!trustUnavailable) {
        try {
          await sendCommand({ type: "list_known_peers" });
        } catch (err) {
          if (!trustUnavailable) throw err;
        }
      }
      if (!active) return;
      // History can degrade independently of a working connection.
      void sendCommand(recent).catch(() => {});
      void queryFiles().catch(() => {});
    }
    bootstrapped = true;
    checkReady();
  }

  void start().catch(fail);
  return { close, refreshPortal, watchCompatPin, refreshPreferences, setPortalRunning };
}
