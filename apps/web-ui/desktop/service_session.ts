// SPDX-License-Identifier: MIT OR Apache-2.0
// A session owns both listeners and all snapshot reads. Late resolutions from
// an unmounted React effect or an earlier reconnect must not update the UI.

import { PREFERENCE_KEYS } from "../shared/schemas.js";
import type { CoreCommand, CoreEvent, PortalSnapshot } from "../shared/schemas.js";
import {
  getHostEnv, getPortalSnapshot, isTauriRuntime, sendCommand, sendPortalLifecycleCommand, subscribeEvents, subscribeNativeFileDrop,
} from "./bridge.js";
import type { DesktopAction, DesktopState } from "./state.js";

export function mayRefreshPresence(state: DesktopState): boolean {
  return !state.isPreview && state.serviceStatus === "connected" && state.preferencesLoaded &&
    state.preferences.presence_auto_refresh && state.trustStoreState === "healthy";
}

export type ServiceSession = {
  close(): void;
  setPortalRunning(running: boolean, port?: number): Promise<boolean>;
  refreshPortal(): Promise<PortalSnapshot | null>;
  refreshPreferences(): Promise<void>;
};

export function connectDesktopService(
  dispatch: (action: DesktopAction) => void,
  read: () => DesktopState,
  onDrop: (paths: readonly string[]) => void,
): ServiceSession {
  let active = true;
  let portalRevision = 0;
  const preview = !isTauriRuntime();
  const stops: Array<() => void> = [];
  let watchdog: number | undefined;
  let started = false;
  let trustUnavailable = false;
  let bootstrapped = false;

  function close(): void {
    active = false;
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

  async function refreshPortal(): Promise<PortalSnapshot | null> {
    if (!active) return null;
    const revision = ++portalRevision;
    try {
      const snapshot = await getPortalSnapshot();
      if (!active || revision !== portalRevision) return null;
      dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot });
      return snapshot;
    } catch {
      if (revision === portalRevision) fail();
      return null;
    }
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

  function onEvent(event: CoreEvent): void {
    if (!active) return;
    dispatch({ type: "CORE_EVENT", event });
    switch (event.type) {
      case "started":
        started = true;
        trustUnavailable = event.trust_store_state === "corrupt_or_unreadable";
        checkReady();
        break;
      case "preference_updated":
        if (read().unreadablePreference === event.key) void refreshPreferences();
        break;
      case "transfer_finished":
      case "web_portal_upload_completed":
        void sendCommand(recent).catch(() => {});
        void queryFiles().catch(() => {});
        break;
      case "received_records_removed":
        void queryFiles().catch(() => {});
        break;
      case "chat_received":
        void sendCommand(recent).catch(() => {});
        break;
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
      watchdog = window.setTimeout(fail, 10_000);
      // host_env re-emits current Started and discovery. Never call it from Started.
      if (!keep(await subscribeEvents(onEvent, () => {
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
  return { close, refreshPortal, refreshPreferences, setPortalRunning };
}
