// SPDX-License-Identifier: MIT OR Apache-2.0
// React 19 desktop entry point mounting the 5-entry 56px left icon rail shell,
// Wave 1 backend wiring (list_known_peers, rescan_peers, inquire_peer, set_peer_alias, B6 pickers),
// offline on-demand send probing, unpaired drop staging, global critical banners,
// ToastStack, MyDeviceSheet, HttpCompatAlertDialog, SasPairingDialog, and MismatchRevokeDialog.

import { StrictMode, useCallback, useEffect, useReducer, useRef, useState } from "react";
import type { JSX, KeyboardEvent as ReactKeyboardEvent } from "react";
import { createRoot } from "react-dom/client";

import { formatCountdownMs } from "../shared/format.js";
import type { CoreCommand, HTTP_COMPAT_CONFIRM_PHRASE, PreferenceKey } from "../shared/schemas.js";

import {
  exportBackupSummary,
  isTauriRuntime,
  openReceiveDir,
  pickDirectory,
  pickFiles,
  sendCommand,
} from "./bridge.js";
import { connectDesktopService, mayRefreshPresence, showingCompatPortal } from "./service_session.js";
import type { ServiceSession } from "./service_session.js";
import { probeClipboardConnectCard } from "./clipboard_card.js";
import type { ClipboardCardCandidate } from "./clipboard_card.js";
import {
  ChangeReceiveDirAction,
  HttpCompatAlertDialog,
  MismatchRevokeDialog,
  SasPairingDialog,
  ToastStack,
} from "./components.js";
import { Icon } from "./icons.js";
import { isDefiniteBatchRejection } from "./fanout.js";
import type { DesktopIconName } from "./icons.js";
import {
  commandErrorToast,
  canSendChat,
  createInitialDesktopState,
  deliveryTarget,
  formatErrorCopy,
  getPeerDisplayName,
  inquiryBlock,
  INQUIRY_COOLDOWN_MS,
  isTrustNotice,
  pairingFilePreview,
  parseMsString,
  pairingTarget,
  reduceDesktopState,
} from "./state.js";
import type { DesktopViewId, PeerEntry, ReceivedFilesFilter } from "./state.js";
import { MyDeviceSheet } from "./timeline/MyDeviceSheet.js";
import { ConversationsView } from "./views/ConversationsView.js";
import { FanoutQueueView } from "./views/FanoutQueueView.js";
import { FilesView } from "./views/FilesView.js";
import { PhonePortalView } from "./views/PhonePortalView.js";
import { SettingsView } from "./views/SettingsView.js";
import type { ViewActions } from "./views/types.js";

interface NavItemDef {
  readonly id: DesktopViewId;
  readonly label: string;
  readonly icon: DesktopIconName;
}

const NAV_ITEMS: readonly NavItemDef[] = [
  { id: "conversations", label: "会话", icon: "chat" },
  { id: "fanout", label: "群发与队列", icon: "queue" },
  { id: "files", label: "文件管理", icon: "folder" },
  { id: "portal", label: "手机传文件", icon: "phone" },
  { id: "settings", label: "设置", icon: "settings" },
];

const OFFLINE_PROBE_TIMEOUT_MS = 2500;
const RESCAN_COOLDOWN_MS = 10_000;
const PRESENCE_MANUAL_COOLDOWN_MS = 5_000;
const PRESENCE_AUTO_INTERVAL_MS = 60_000;

const PREFERENCE_LABELS: Record<PreferenceKey, string> = {
  receive_dir: "接收目录", resume_quota_bytes: "续传配额", resume_ttl_hours: "续传保留时间",
  compat_publish_mode: "兼容保存方式", material_mode: "界面材质", appearance: "深浅色外观",
  motion: "动效偏好", unknown_retention_path_policy: "未知路径保留策略", notification_privacy: "后台通知内容",
  device_name: "设备名", web_portal_enabled: "手机传文件开关", web_portal_port: "手机传文件端口",
  listen_port: "稳定监听端口", presence_auto_refresh: "自动刷新在线状态",
  coord_server_enabled: "校内协调服开关", coord_server_addr: "校内协调服地址", coord_partition: "分区名",
};

function DesktopApp(): JSX.Element {
  const [state, dispatch] = useReducer(
    reduceDesktopState,
    !isTauriRuntime(),
    createInitialDesktopState,
  );
  const [dragging, setDragging] = useState(false);
  const [clipboardCard, setClipboardCard] = useState<ClipboardCardCandidate | null>(null);
  const dragDepthRef = useRef(0);
  const dismissedClipboardCardsRef = useRef<Set<string>>(new Set());
  const clipboardSeqRef = useRef(0);
  const stateRef = useRef(state);
  stateRef.current = state;
  const [connectionAttempt, setConnectionAttempt] = useState(0);
  const session = useRef<ServiceSession | null>(null);
  const inquiry = useRef({ id: 0, readyAt: 0 });
  const nextStage = useRef(0);
  const consumedStage = useRef(0);

  const reconnect = useCallback(() => {
    session.current?.close();
    dispatch({ type: "SERVICE_RECONNECT" });
    setConnectionAttempt((n) => n + 1);
  }, []);

  const probeTimersRef = useRef(new Map<string, number>());

  useEffect(() => {
    const timers = probeTimersRef.current;
    return () => {
      for (const id of timers.values()) {
        window.clearTimeout(id);
      }
      timers.clear();
    };
  }, []);

  // Sync root attributes with tokens.css contract.
  useEffect(() => {
    const root = document.documentElement;
    root.setAttribute("data-material", state.materialMode);
    if (state.themePreference === "system") {
      root.removeAttribute("data-theme");
    } else {
      root.setAttribute("data-theme", state.themePreference);
    }
    if (state.reducedMotionPreference === "reduce") {
      root.setAttribute("data-reduced-motion", "true");
    } else {
      root.removeAttribute("data-reduced-motion");
    }
  }, [state.materialMode, state.themePreference, state.reducedMotionPreference]);

  const runCommand = useCallback(
    async (cmd: CoreCommand, okToast?: string, context?: "fanout", onUnconfirmed?: () => void): Promise<boolean> => {
      const owner = session.current;
      // The ID stays local and survives view switches. Core events carry the IP.
      let inquiryId: number | undefined;
      if (cmd.type === "inquire_peer") {
        const atMs = Date.now();
        if (atMs < inquiry.current.readyAt || inquiryBlock(stateRef.current, cmd.address, atMs) !== 0) return false;
        // Cover Enter + click in the same render, before React applies the reducer.
        inquiry.current.readyAt = atMs + INQUIRY_COOLDOWN_MS;
        inquiryId = ++inquiry.current.id;
        dispatch({ type: "START_INQUIRY", id: inquiryId, address: cmd.address, atMs });
      }
      if (cmd.type === "probe") {
        if (stateRef.current.diagnosticPendingPeerId !== null) return false;
        dispatch({ type: "SET_DIAGNOSTIC_PENDING", peerId: cmd.target.peer_id });
      }
      try {
        await sendCommand(cmd);
        if (owner !== session.current) return false;
        if (inquiryId !== undefined) dispatch({ type: "INQUIRY_PUBLISHED", id: inquiryId, atMs: Date.now() });
        if (cmd.type === "repair_trust_store") reconnect();
        if (cmd.type === "configure_coord_server" && stateRef.current.unreadablePreference?.startsWith("coord_")) {
          void owner?.refreshPreferences();
        }
        if (cmd.type === "web_portal") {
          await owner?.refreshPortal();
          if (typeof cmd.action === "object" && "change_port" in cmd.action) {
            void owner?.refreshPreferences();
          }
        }
        if (okToast !== undefined) {
          dispatch({
            type: "PUSH_TOAST",
            id: `cmd-ok-${cmd.type}`,
            message: okToast,
            tone: "success",
          });
        }
        return true;
      } catch (err) {
        if (owner !== session.current) return false;
        if (cmd.type === "probe") dispatch({ type: "SET_DIAGNOSTIC_PENDING", peerId: null });
        if (cmd.type === "web_portal") await owner?.refreshPortal();
        const raw = err instanceof Error ? err.message : typeof err === "string" ? err : "";
        if (raw.includes("core command channel is closed") || raw.includes("core command acknowledgement was dropped") || raw === "TAURI_IPC_UNAVAILABLE") {
          owner?.close();
          dispatch({ type: "SERVICE_DISCONNECTED" });
        }
        if (cmd.type === "configure_coord_server") return false; // Never expose raw errors or credentials.
        if (cmd.type === "set_relay_chat_policy") return false; // Inline, scoped to the live connection.
        if (cmd.type === "broadcast_files" && cmd.batch_id && onUnconfirmed && !isDefiniteBatchRejection(err)) {
          // A lost acknowledgement (including Core's "broadcast start not
          // acknowledged") may hide an actual launch. Never requeue it.
          onUnconfirmed();
          return false;
        }
        const failure = commandErrorToast(cmd.type, raw, stateRef.current.activeView,
          cmd.type === "broadcast_files" && cmd.batch_id ? undefined : context);
        if (inquiryId !== undefined) {
          dispatch({ type: "INQUIRY_REJECTED", id: inquiryId, message: failure.message });
          return false;
        }
        dispatch({ type: "PUSH_TOAST", ...failure, tone: "warning" });
        return false;
      }
    },
    [reconnect],
  );

  const stageOrSendFilesToPeer = useCallback(
    async (requested: PeerEntry, paths: readonly string[]): Promise<void> => {
      if (paths.length === 0) return;
      const cur = stateRef.current;
      const peer = cur.peers[requested.peerId];
      if (!peer || peer.trustState === "MismatchLocked" || cur.trustStoreState !== "healthy" ||
        cur.serviceStatus !== "connected" || cur.pairingModal || cur.mismatchRevokePeerId ||
        cur.myDeviceSheetOpen || cur.httpCompatDialogOpen) {
        dispatch({
          type: "PUSH_TOAST", id: "drop-blocked", tone: "danger",
          message: "暂时无法发送，请先完成当前确认并检查配对状态。",
        });
        return;
      }
      if (peer.trustState === "Trusted") {
        const target = deliveryTarget(peer);
        const ok = target.tcp_port > 0 && (target.addresses.length > 0 || peer.tier === 2 || peer.tier === 3 || cur.coordServer?.state === "connected") && await runCommand(
          { type: "send_files", target, sources: [...paths] },
          `已向 ${getPeerDisplayName(cur, peer.peerId)} 发起发送`,
        );
        dispatch({ type: "FILE_SEND_RESULT", peerId: peer.peerId, paths, ok });
        return;
      }
      const target = pairingTarget(peer, Date.now());
      if (cur.pendingUnpairedSend || peer.trustState === "Pending" || !target) {
        dispatch({ type: "PUSH_TOAST", id: "pair-busy", tone: "warning", message: "未添加文件，请完成配对或重新查找设备后重试。" });
        return;
      }
      const id = ++nextStage.current;
      dispatch({ type: "SET_PENDING_UNPAIRED_SEND", pending: {
        id, peerId: peer.peerId, paths: [...paths], expiresAtMs: Date.now() + 120_000,
      } });
      if (!await runCommand({ type: "start_pairing", target })) {
        dispatch({ type: "CLEAR_STAGED_PAIRING", id });
      }
    },
    [runCommand],
  );

  useEffect(() => {
    const p = state.pendingUnpairedSend;
    if (!p?.ready || !p.accepted || p.id <= consumedStage.current) return;
    consumedStage.current = p.id;
    dispatch({ type: "CLEAR_STAGED_PAIRING", id: p.id });
    const peer = stateRef.current.peers[p.peerId];
    if (peer?.trustState === "Trusted" && p.expiresAtMs > Date.now()) {
      void stageOrSendFilesToPeer(peer, p.paths);
    }
  }, [state.pendingUnpairedSend, stageOrSendFilesToPeer]);

  useEffect(() => {
    const current = connectDesktopService(dispatch, () => stateRef.current, (paths) => {
      const cur = stateRef.current;
      if (cur.serviceStatus !== "connected" || cur.pairingModal || cur.mismatchRevokePeerId ||
        cur.httpCompatDialogOpen || cur.myDeviceSheetOpen) return;
      if (cur.activeView === "conversations" && cur.selectedPeerForChat !== null) {
        const peer = cur.peers[cur.selectedPeerForChat];
        if (peer) void stageOrSendFilesToPeer(peer, paths);
        return;
      }
      dispatch({ type: "ADD_PENDING_SOURCES", paths });
      dispatch({ type: "SET_VIEW", view: "fanout" });
    });
    session.current = current;
    return () => {
      session.current = null;
      current.close();
    };
  }, [connectionAttempt, stageOrSendFilesToPeer]);

  // Periodic wall-clock tick for PIN lockout countdown, HTTP compat timer, and toast TTL pruning.
  useEffect(() => {
    const id = window.setInterval(() => {
      dispatch({ type: "TICK_CLOCK", nowMs: Date.now() });
    }, 500);
    return () => window.clearInterval(id);
  }, []);

  const showCompatPin = showingCompatPortal(state);
  useEffect(() => {
    if (showCompatPin) return session.current?.watchCompatPin();
  }, [showCompatPin, connectionAttempt]);

  // B14 foreground 60s automatic presence polling (pauses when hidden/blurred; catches up on focus).
  useEffect(() => {
    if (!mayRefreshPresence(state)) {
      return;
    }
    const maybeAutoRefresh = (): void => {
      if (!mayRefreshPresence(stateRef.current) || document.hidden || !document.hasFocus()) {
        return;
      }
      const now = Date.now();
      const last = stateRef.current.lastPresenceRefreshAtMs;
      if (last === null || now - last >= PRESENCE_AUTO_INTERVAL_MS) {
        dispatch({ type: "MARK_PRESENCE_REFRESH_TRIGGERED", atMs: now });
        void sendCommand({ type: "refresh_presence" }).catch(() => {});
      }
    };
    maybeAutoRefresh();
    const intervalId = window.setInterval(maybeAutoRefresh, PRESENCE_AUTO_INTERVAL_MS);
    const onFocusOrVis = (): void => maybeAutoRefresh();
    window.addEventListener("focus", onFocusOrVis);
    document.addEventListener("visibilitychange", onFocusOrVis);
    return () => {
      window.clearInterval(intervalId);
      window.removeEventListener("focus", onFocusOrVis);
      document.removeEventListener("visibilitychange", onFocusOrVis);
    };
  }, [state.isPreview, state.serviceStatus, state.preferencesLoaded, state.preferences.presence_auto_refresh, state.trustStoreState]);

  // Passive GY1- connect card clipboard perception on focus/visible (never logs, auto-connects, or prompts permissions).
  useEffect(() => {
    const checkClipboard = (): void => {
      if (document.visibilityState !== "visible") {
        return;
      }
      clipboardSeqRef.current += 1;
      const seq = clipboardSeqRef.current;
      const readText =
        typeof navigator !== "undefined" && typeof navigator.clipboard?.readText === "function"
          ? () => navigator.clipboard.readText()
          : undefined;
      void probeClipboardConnectCard(readText, {
        selfPeerId: stateRef.current.deviceId,
        dismissedKeys: dismissedClipboardCardsRef.current,
      }).then((result) => {
        if (seq !== clipboardSeqRef.current) {
          return;
        }
        if (result.status === "match") {
          setClipboardCard(result.candidate);
        } else if (result.status === "empty_or_other") {
          setClipboardCard(null);
        }
      });
    };
    const onFocus = (): void => checkClipboard();
    const onVisibility = (): void => {
      if (document.visibilityState === "visible") {
        checkClipboard();
      }
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      clipboardSeqRef.current += 1;
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);

  // Prevent WebKitGTK default navigation when dragging files onto the window.
  useEffect(() => {
    const onDragEnter = (ev: DragEvent): void => {
      ev.preventDefault();
      ev.stopPropagation();
      dragDepthRef.current += 1;
      setDragging(true);
    };
    const onDragOver = (ev: DragEvent): void => {
      ev.preventDefault();
      ev.stopPropagation();
    };
    const onDragLeave = (ev: DragEvent): void => {
      ev.preventDefault();
      ev.stopPropagation();
      dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
      if (dragDepthRef.current === 0) {
        setDragging(false);
      }
    };
    const onDrop = (ev: DragEvent): void => {
      ev.preventDefault();
      ev.stopPropagation();
      dragDepthRef.current = 0;
      setDragging(false);
    };
    const onKeyDown = (ev: KeyboardEvent): void => {
      if (ev.key === "Escape" && (dragDepthRef.current > 0 || dragging)) {
        dragDepthRef.current = 0;
        setDragging(false);
      }
    };

    window.addEventListener("dragenter", onDragEnter);
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("dragleave", onDragLeave);
    window.addEventListener("drop", onDrop);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("dragenter", onDragEnter);
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("dragleave", onDragLeave);
      window.removeEventListener("drop", onDrop);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [dragging]);

  const sendChatWithOnDemandProbe = useCallback(
    async (peer: PeerEntry, body: string, retryOf?: string): Promise<void> => {
      const cur = stateRef.current;
      const live = cur.peers[peer.peerId];
      const owner = session.current;
      if (cur.serviceStatus !== "connected" || !live || !canSendChat(cur, live) ||
          peer.relayChat?.sessionId !== live.relayChat?.sessionId) return;
      const correlationId = `cid-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      const peerId = live.peerId;
      dispatch({ type: "ADD_LOCAL_CHAT_SENDING", peerId, body, tier: live.tier, correlationId, retryOf, atMs: Date.now() });
      const fail = (statusNote: string, timedOut: boolean): void => {
        dispatch({ type: "CHAT_SEND_FAILED", peerId, correlationId, statusNote, timedOut });
      };
      const target = deliveryTarget(live);
      if ((!target.addresses.length && !live.relayChat && cur.coordServer?.state !== "connected") || target.tcp_port <= 0) {
        fail("未发送，请重新查找设备", false);
        return;
      }
      // send_chat already establishes the connection. A separate diagnostic probe
      // would queue behind other commands and cannot identify this message.
      if (live.tier === null || live.tier === 4) {
        probeTimersRef.current.set(correlationId, window.setTimeout(() => {
          probeTimersRef.current.delete(correlationId);
          const currentTier = stateRef.current.peers[peerId]?.tier;
          if (currentTier === undefined || currentTier === null || currentTier === 4) {
            fail("未发送（对方不在线）", true);
          }
        }, OFFLINE_PROBE_TIMEOUT_MS));
      }
      const ok = await runCommand({
        type: "send_chat", target, body, correlation_id: correlationId,
      });
      if (!ok) {
        window.clearTimeout(probeTimersRef.current.get(correlationId));
        probeTimersRef.current.delete(correlationId);
        if (owner === session.current && stateRef.current.serviceStatus === "connected") fail("未发送", false);
      }
    },
    [runCommand],
  );

  const pickFilesAndQueue = useCallback(async (): Promise<void> => {
    const paths = await pickFiles();
    if (paths.length > 0) {
      dispatch({ type: "ADD_PENDING_SOURCES", paths });
      dispatch({
        type: "PUSH_TOAST",
        id: "pick-files-ok",
        message: `已选择 ${paths.length} 项文件`,
        tone: "info",
      });
    } else {
      dispatch({
        type: "PUSH_TOAST",
        id: "pick-files-guide",
        message: state.isPreview
          ? "预览模式无法打开文件选择框，请拖入文件或连接桌面端"
          : "未选择文件；也可以直接拖入窗口添加",
        tone: "info",
      });
    }
  }, [state.isPreview]);

  const pickFilesForPeer = useCallback(
    async (peer: PeerEntry): Promise<void> => {
      const paths = await pickFiles();
      if (paths.length > 0) {
        await stageOrSendFilesToPeer(peer, paths);
      } else if (state.isPreview) {
        dispatch({
          type: "PUSH_TOAST",
          id: "pick-peer-files-preview",
          message: "预览模式无法打开文件选择框",
          tone: "info",
        });
      }
    },
    [stageOrSendFilesToPeer, state.isPreview],
  );

  const pickReceiveDir = useCallback(async (): Promise<void> => {
    if (stateRef.current.portal.running) return;
    const dir = await pickDirectory();
    if (stateRef.current.portal.running) return;
    if (dir !== null) {
      const accepted = await runCommand({ type: "set_preference", key: "receive_dir", value: dir }, "已更新本地接收目录");
      if (accepted) {
        dispatch({ type: "SET_RECEIVE_DIR_LOCAL", path: dir });
      }
    } else {
      dispatch({
        type: "PUSH_TOAST",
        id: "pick-dir-guide",
        message: state.isPreview
          ? "预览模式无法打开文件夹选择框，可在设置中手动填写绝对路径"
          : "未更换目录；也可以在设置中填写绝对路径后保存",
        tone: "info",
      });
    }
  }, [runCommand, state.isPreview]);

  const toggleCompatPublishMode = useCallback(async (enabled: boolean): Promise<void> => {
    await runCommand(
      { type: "set_preference", key: "compat_publish_mode", value: enabled },
      enabled ? "已开启兼容保存，请留意未传完的文件。" : "已恢复防覆盖保存。",
    );
  }, [runCommand]);

  const runExportBackup = useCallback(async (): Promise<void> => {
    try {
      const manifest = await exportBackupSummary();
      dispatch({ type: "SET_BACKUP_MANIFEST", manifest });
      dispatch({
        type: "PUSH_TOAST",
        id: "backup-ok",
        message: "已导出脱敏摘要（不含私钥与配对记录）",
        tone: "success",
      });
    } catch {
      dispatch({
        type: "PUSH_TOAST",
        id: "backup-err",
        message: state.isPreview ? "预览模式无法导出摘要" : "导出摘要失败",
        tone: "warning",
      });
    }
  }, [state.isPreview]);

  const rescanPeers = useCallback(async (): Promise<void> => {
    const now = Date.now();
    const last = stateRef.current.lastRescanAtMs;
    if (last !== null && now - last < RESCAN_COOLDOWN_MS) {
      return;
    }
    dispatch({ type: "MARK_RESCAN_TRIGGERED", atMs: now });
    await runCommand({ type: "rescan_peers" }, "已重新扫描局域网");
  }, [runCommand]);

  const copyText = useCallback(async (text: string, label: string): Promise<void> => {
    try {
      await navigator.clipboard.writeText(text);
      dispatch({ type: "PUSH_TOAST", id: "copy-ok", message: label, tone: "success" });
    } catch {
      dispatch({
        type: "PUSH_TOAST",
        id: "copy-fail",
        message: "无法访问剪贴板，请手动选中复制",
        tone: "warning",
      });
    }
  }, []);

  const refreshPresence = useCallback(async (): Promise<void> => {
    const now = Date.now();
    const last = stateRef.current.lastPresenceRefreshAtMs;
    if (last !== null && now - last < PRESENCE_MANUAL_COOLDOWN_MS) {
      return;
    }
    dispatch({ type: "MARK_PRESENCE_REFRESH_TRIGGERED", atMs: now });
    await runCommand({ type: "refresh_presence" }, "正在刷新在线状态");
  }, [runCommand]);

  const loadPeerTimeline = useCallback(
    async (peerId: string, opts?: { readonly append?: boolean }): Promise<void> => {
      const append = opts?.append === true;
      const cursor = stateRef.current.peerTimelineCursorByPeer[peerId];
      if (append && (cursor === undefined || !cursor.hasMore || cursor.loading)) {
        return;
      }
      dispatch({ type: "SET_PEER_TIMELINE_LOADING", peerId, loading: true });
      const ok = await runCommand({
        type: "load_peer_timeline",
        peer_id: peerId,
        before_ms: append ? cursor?.nextBeforeMs ?? undefined : undefined,
        before_kind: append ? cursor?.nextBeforeKind ?? undefined : undefined,
        before_id: append ? cursor?.nextBeforeId ?? undefined : undefined,
        limit: 50,
      });
      if (!ok) {
        dispatch({ type: "SET_PEER_TIMELINE_LOADING", peerId, loading: false });
      }
    },
    [runCommand],
  );

  const loadReceivedFiles = useCallback(
    async (opts?: {
      readonly append?: boolean;
      readonly override?: Partial<ReceivedFilesFilter>;
    }): Promise<void> => {
      const append = opts?.append === true;
      const nextFilter: ReceivedFilesFilter = {
        ...stateRef.current.receivedFilesFilter,
        ...opts?.override,
      };
      if (opts?.override !== undefined) {
        dispatch({ type: "SET_RECEIVED_FILES_FILTER", patch: opts.override });
      } else {
        dispatch({ type: "SET_RECEIVED_FILES_LOADING", loading: true, append });
      }
      const nextCursor = stateRef.current.receivedFilesNextCursor;
      const ok = await runCommand({
        type: "list_received_files",
        query: nextFilter.query.length > 0 ? nextFilter.query : undefined,
        category: nextFilter.category,
        source: nextFilter.source,
        peer_id:
          nextFilter.source === "peer" && nextFilter.peerId !== null
            ? nextFilter.peerId
            : undefined,
        sort: nextFilter.sort,
        before_sort_key: append ? nextCursor.sortKey ?? undefined : undefined,
        before_item_id: append ? nextCursor.itemId ?? undefined : undefined,
        limit: 50,
      });
      if (!ok) {
        dispatch({ type: "SET_RECEIVED_FILES_LOADING", loading: false, append: false });
      }
    },
    [runCommand],
  );

  const setPreference = useCallback(
    async (key: PreferenceKey, value: unknown, okToast?: string): Promise<boolean> => {
      return runCommand({ type: "set_preference", key, value }, okToast);
    },
    [runCommand],
  );

  const openReceiveDirAction = useCallback(async (): Promise<void> => {
    const res = await openReceiveDir();
    if (!res.ok) {
      const msg = state.isPreview
        ? "当前为只读预览模式，未连接本地桌面服务"
        : formatErrorCopy(res.error.code);
      dispatch({
        type: "PUSH_TOAST",
        id: "open-dir-unavailable",
        message: msg,
        tone: "warning",
      });
    }
  }, [state.isPreview]);

  const setPortalRunning = useCallback(
    async (running: boolean, port?: number): Promise<boolean> =>
      session.current?.setPortalRunning(running, port) ?? false,
    [],
  );

  const actions: ViewActions = {
    runCommand,
    pickFilesAndQueue,
    pickFilesForPeer,
    pickReceiveDir,
    setPortalRunning,
    openReceiveDir: openReceiveDirAction,
    toggleCompatPublishMode,
    runExportBackup,
    copyText,
    sendChatWithOnDemandProbe,
    stageOrSendFilesToPeer,
    rescanPeers,
    refreshPresence,
    loadPeerTimeline,
    loadReceivedFiles,
    setPreference,
    dispatch,
  };

  const handleConfirmEnableHttpCompat = (
    confirmation: typeof HTTP_COMPAT_CONFIRM_PHRASE,
  ): void => {
    dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: false });
    void runCommand(
      { type: "web_portal", action: { enable_compat_http: { confirmation } } },
      "已临时开启明文 HTTP 兼容模式（10 分钟后自动关闭）",
    );
  };

  const pendingOfferCount = state.transferOrder.filter(
    (id) => state.transfers[id]?.phase === "Offering",
  ).length;
  const mismatchCount = state.peerOrder.filter(
    (id) => state.peers[id]?.trustState === "MismatchLocked",
  ).length;

  const compatExpires = parseMsString(state.portal.compat_expires_at_ms);
  const compatRemainingMs =
    state.portal.compat_enabled && compatExpires !== null
      ? Math.max(0, compatExpires - state.nowMs)
      : 0;
  // Timer expiry suppresses the HTTP address immediately. Only a host
  // snapshot or a disable event can restore the HTTPS controls and QR.
  const compatDue = state.portal.compat_enabled && compatExpires !== null && compatRemainingMs === 0;
  useEffect(() => {
    if (compatDue) void session.current?.refreshPortal();
  }, [compatDue, compatExpires]);
  const modalOpen =
    state.myDeviceSheetOpen ||
    state.httpCompatDialogOpen ||
    state.pairingModal !== null ||
    state.mismatchRevokePeerId !== null;
  const highRiskAlertDialogOpen =
    state.httpCompatDialogOpen || state.mismatchRevokePeerId !== null;

  const persistentIsTrustError = isTrustNotice(state.persistentError);
  const timelineVisible = state.activeView === "conversations" && state.selectedPeerForChat !== null &&
    state.peers[state.selectedPeerForChat] !== undefined;
  const diskWarningInTimeline = state.persistentError?.code === "DiskPublishUnsupportedFs" && timelineVisible;
  const preferenceView = state.unreadablePreference === "web_portal_enabled" || state.unreadablePreference === "web_portal_port"
    ? "portal" : "settings";

  const nextTheme = state.themePreference === "dark" ? "light" : "dark";

  return (
    <div className="gy-app-shell">
      <div className="gy-global-banners" aria-hidden={modalOpen} inert={modalOpen}>
        {state.serviceStatus === "disconnected" && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span>本地服务未响应，暂时无法收发文件或配对。</span>
            <button type="button" className="gy-btn gy-btn-sm" onClick={reconnect}>重新连接</button>
          </div>
        )}
        {state.persistentError !== null && state.serviceStatus === "connected" && !diskWarningInTimeline && (
          <div className="gy-banner gy-banner-danger" role="alert" aria-live="assertive">
            <span className="gy-banner-content">
              <Icon name="shield-alert" size={16} />
              <span>{state.persistentError.detail}</span>
            </span>
            {persistentIsTrustError && (
              <button
                type="button"
                className="gy-btn gy-btn-danger gy-btn-sm"
                onClick={() => void runCommand({ type: "repair_trust_store" }, "已发起备份并重建配对记录")}
              >
                备份并重建配对记录
              </button>
            )}
            {state.persistentError.code === "DiskPublishUnsupportedFs" && (
              <ChangeReceiveDirAction running={state.portal.running} pick={pickReceiveDir} />
            )}
          </div>
        )}

        {state.portal.compat_enabled && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>
                当前为明文 HTTP 兼容模式（无加密），
                {compatExpires === null ? "暂时无法确认到期时间" : compatDue ? "已到期，正在核对关闭状态" : (
                  <>剩余 <strong className="gy-mono gy-tabular">{formatCountdownMs(compatRemainingMs)}</strong> 后自动关闭</>
                )}
              </span>
            </span>
            <button
              type="button"
              className="gy-btn gy-btn-danger gy-btn-sm"
              onClick={() =>
                void runCommand(
                  { type: "web_portal", action: "disable_compat_http" },
                  "已关闭明文 HTTP 并切回 HTTPS",
                )
              }
            >
              立即关闭并切回 HTTPS
            </button>
          </div>
        )}

        {state.serviceStatus === "connected" && state.trustStoreState === "corrupt_or_unreadable" && !persistentIsTrustError && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="shield-alert" size={16} />
              <span>{formatErrorCopy("StoreCorruptOrUnreadable")}</span>
            </span>
            <button
              type="button"
              className="gy-btn gy-btn-danger gy-btn-sm"
              onClick={() => void runCommand({ type: "repair_trust_store" }, "已发起备份并重建配对记录")}
            >
              备份并重建配对记录
            </button>
          </div>
        )}

        {state.unreadablePreference !== null && state.serviceStatus === "connected" && (
          <div className="gy-banner gy-banner-warning" role="status">
            <span>无法读取「{PREFERENCE_LABELS[state.unreadablePreference]}」，已暂停自动刷新在线状态。请重新保存这项设置。</span>
            {state.activeView !== preferenceView && (
              <button type="button" className="gy-btn gy-btn-sm" onClick={() => dispatch({ type: "SET_VIEW", view: preferenceView })}>
                {preferenceView === "portal" ? "前往手机传文件" : "前往设置"}
              </button>
            )}
          </div>
        )}

        {state.historyDegradedNotice !== null && state.activeView !== "files" && !timelineVisible && (
          <div className="gy-banner gy-banner-warning" role="status">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>{state.historyDegradedNotice.message}</span>
            </span>
          </div>
        )}

        {state.isPreview && (
          <div className="gy-banner gy-banner-info" role="status">
            <span className="gy-banner-content">
              <Icon name="info" size={16} />
              <span>当前为浏览器只读预览模式，未连接本地桌面服务。</span>
            </span>
          </div>
        )}
      </div>

      <div className="gy-workspace" aria-hidden={modalOpen} inert={modalOpen || state.serviceStatus !== "connected"}>
        <nav className="gy-nav-rail" aria-label="主导航">
          <div className="gy-nav-brand" title="GridYard-Next">
            <Icon name="brand" size={24} />
          </div>

          <div className="gy-nav-group" role="tablist" aria-orientation="vertical">
            {NAV_ITEMS.map((item) => {
              const selected = state.activeView === item.id;
              const badge =
                item.id === "conversations"
                  ? mismatchCount + state.unreadChatCount
                  : item.id === "fanout"
                    ? pendingOfferCount
                    : 0;
              return (
                <button
                  id={`gy-tab-${item.id}`}
                  key={item.id}
                  type="button"
                  role="tab"
                  aria-label={item.label}
                  title={item.label}
                  aria-selected={selected}
                  aria-controls={`gy-panel-${item.id}`}
                  tabIndex={selected ? 0 : -1}
                  className={`gy-nav-btn ${selected ? "active" : ""}`}
                  onKeyDown={(event: ReactKeyboardEvent<HTMLButtonElement>) => {
                    if (
                      event.key !== "ArrowDown" &&
                      event.key !== "ArrowUp" &&
                      event.key !== "Home" &&
                      event.key !== "End"
                    ) {
                      return;
                    }
                    event.preventDefault();
                    const idx = NAV_ITEMS.findIndex((n) => n.id === item.id);
                    const nextIdx =
                      event.key === "Home"
                        ? 0
                        : event.key === "End"
                          ? NAV_ITEMS.length - 1
                          : event.key === "ArrowDown"
                            ? (idx + 1) % NAV_ITEMS.length
                            : (idx - 1 + NAV_ITEMS.length) % NAV_ITEMS.length;
                    const nextItem = NAV_ITEMS[nextIdx];
                    if (nextItem !== undefined) {
                      dispatch({ type: "SET_VIEW", view: nextItem.id });
                      document.getElementById(`gy-tab-${nextItem.id}`)?.focus();
                    }
                  }}
                  onClick={() => dispatch({ type: "SET_VIEW", view: item.id })}
                >
                  <Icon name={item.icon} size={20} />
                  {badge > 0 && (
                    <span className={`gy-nav-badge ${mismatchCount > 0 && item.id === "conversations" ? "danger" : "info"}`}>
                      {badge > 99 ? "99+" : String(badge)}
                    </span>
                  )}
                </button>
              );
            })}
          </div>

          <div className="gy-nav-spacer" />

          <button
            type="button"
            className="gy-nav-btn"
            aria-label={nextTheme === "dark" ? "切换为深色外观" : "切换为浅色外观"}
            title={nextTheme === "dark" ? "切换为深色外观" : "切换为浅色外观"}
            onClick={() => {
              if (state.isPreview) dispatch({ type: "SET_THEME", theme: nextTheme });
              else void setPreference("appearance", nextTheme);
            }}
          >
            <Icon name={state.themePreference === "dark" ? "sun" : "moon"} size={20} />
          </button>
        </nav>

        <main id="gy-main" className="gy-view-root" tabIndex={-1}>
          {clipboardCard !== null && (
            <div className="gy-clipboard-card-bar" role="status" aria-label="检测到连接名片">
              <span className="gy-banner-content">
                <Icon name="qrcode" size={16} />
                <span>检测到连接名片：{clipboardCard.decoded.device_name || "未命名设备"}</span>
              </span>
              <div className="gy-row">
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  onClick={() => {
                    dismissedClipboardCardsRef.current.add(clipboardCard.normalizedKey);
                    const decoded = clipboardCard.decoded;
                    setClipboardCard(null);
                    dispatch({
                      type: "SET_INQUIRY_PREVIEW",
                      preview: {
                        peerId: decoded.peer_id,
                        deviceName: decoded.device_name || "未命名设备",
                        addresses: decoded.addresses,
                        tcpPort: decoded.tcp_port,
                        source: "card",
                      },
                    });
                    dispatch({ type: "SET_VIEW", view: "conversations" });
                    dispatch({ type: "SET_CONVERSATIONS_TAB", tab: "nearby" });
                  }}
                >
                  查看并连接
                </button>
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  onClick={() => {
                    dismissedClipboardCardsRef.current.add(clipboardCard.normalizedKey);
                    setClipboardCard(null);
                  }}
                >
                  忽略
                </button>
              </div>
            </div>
          )}
          <div
            key={state.activeView}
            id={`gy-panel-${state.activeView}`}
            className="gy-view-panel"
            role="tabpanel"
            aria-labelledby={`gy-tab-${state.activeView}`}
          >
            {state.activeView === "conversations" && (
              <ConversationsView state={state} actions={actions} />
            )}
            {state.activeView === "fanout" && (
              <FanoutQueueView state={state} actions={actions} />
            )}
            {state.activeView === "files" && (
              <FilesView state={state} actions={actions} />
            )}
            {state.activeView === "portal" && (
              <PhonePortalView state={state} actions={actions} />
            )}
            {state.activeView === "settings" && (
              <SettingsView state={state} actions={actions} />
            )}
          </div>
        </main>
      </div>

      <div
        className={`gy-drop-overlay ${dragging ? "gy-drop-overlay-active" : ""}`}
        aria-hidden={!dragging}
      >
        <Icon name="upload" size={24} />
        <strong>松开以添加文件</strong>
        <span className="gy-muted-text">当前在已配对或未配对会话内会直接发起或进入配对确认。</span>
      </div>

      {state.myDeviceSheetOpen && (
        <MyDeviceSheet
          state={state}
          actions={actions}
          onClose={() => dispatch({ type: "SET_MY_DEVICE_SHEET", open: false })}
        />
      )}

      <HttpCompatAlertDialog
        open={state.httpCompatDialogOpen}
        httpsUrls={state.portal.urls}
        onKeepHttps={() => dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: false })}
        onConfirmEnable={handleConfirmEnableHttpCompat}
      />

      {state.pairingModal !== null && (
        <SasPairingDialog
          key={state.pairingModal.peerId + state.pairingModal.code}
          peerId={state.pairingModal.peerId}
          deviceName={getPeerDisplayName(state, state.pairingModal.peerId)}
          code={state.pairingModal.code}
          {...pairingFilePreview(state)}
          onCopyFingerprint={(hex) => void copyText(hex, "已复制完整设备指纹")}
          onConfirm={(peerId) => {
            const p = state.pendingUnpairedSend;
            if (p?.peerId === peerId && p.code) {
              dispatch({ type: "CONFIRM_STAGED_PAIRING", peerId, code: p.code });
            }
            void runCommand({ type: "confirm_pairing", peer_id: peerId }, "已确认配对码").then((ok) => {
              if (p?.peerId === peerId) dispatch({ type: ok ? "ACCEPT_STAGED_PAIRING" : "CLEAR_STAGED_PAIRING", id: p.id });
            });
          }}
          onMismatch={(peerId) => {
            dispatch({ type: "SET_PENDING_UNPAIRED_SEND", pending: null });
            void runCommand({ type: "report_pairing_mismatch", peer_id: peerId }, "已报告不一致并暂停设备");
          }}
          onCancel={(peerId) => {
            dispatch({ type: "SET_PAIRING_MODAL", modal: null });
            if (state.pendingUnpairedSend?.peerId === peerId) {
              dispatch({ type: "SET_PENDING_UNPAIRED_SEND", pending: null });
            }
            void runCommand({ type: "cancel_pairing", peer_id: peerId }, "已取消配对");
          }}
        />
      )}

      {state.mismatchRevokePeerId !== null && (() => {
        const mismatchPeer = state.peers[state.mismatchRevokePeerId];
        return (
          <MismatchRevokeDialog
            peerId={state.mismatchRevokePeerId}
            deviceName={getPeerDisplayName(state, state.mismatchRevokePeerId)}
            pinnedFingerprint={mismatchPeer?.pinnedFingerprint ?? null}
            receivedFingerprint={mismatchPeer?.receivedFingerprint ?? null}
            persistFailed={mismatchPeer?.mismatchPersistFailed ?? false}
            onCancel={() => dispatch({ type: "SET_MISMATCH_REVOKE_PEER", peerId: null })}
            onConfirmRevoke={(peerId) => {
              dispatch({ type: "SET_MISMATCH_REVOKE_PEER", peerId: null });
              void runCommand(
                { type: "revoke_trust", peer_id: peerId },
                "已解除锁定并清除旧配对记录，请重新配对",
              );
            }}
          />
        );
      })()}

      <ToastStack
        items={state.toasts.items}
        suppressed={highRiskAlertDialogOpen}
        onDismiss={(id) => dispatch({ type: "DISMISS_TOAST", id })}
      />
    </div>
  );
}

const mountNode = document.getElementById("root");
if (mountNode !== null) {
  createRoot(mountNode).render(
    <StrictMode>
      <DesktopApp />
    </StrictMode>,
  );
}
