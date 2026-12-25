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
  getHostEnv,
  getPortalSnapshot,
  isTauriRuntime,
  openReceiveDir,
  pickDirectory,
  pickFiles,
  revealSavedItem,
  sendCommand,
  sendPortalLifecycleCommand,
  setCompatPublishMode,
  subscribeEvents,
  subscribeNativeFileDrop,
} from "./bridge.js";
import { probeClipboardConnectCard } from "./clipboard_card.js";
import type { ClipboardCardCandidate } from "./clipboard_card.js";
import {
  HttpCompatAlertDialog,
  MismatchRevokeDialog,
  SasPairingDialog,
  ToastStack,
} from "./components.js";
import { Icon } from "./icons.js";
import type { DesktopIconName } from "./icons.js";
import {
  createInitialDesktopState,
  formatErrorCopy,
  getPeerDisplayName,
  parseMsString,
  peerToDtoTarget,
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
    async (cmd: CoreCommand, okToast?: string): Promise<boolean> => {
      try {
        await sendCommand(cmd);
        if (okToast !== undefined) {
          dispatch({
            type: "PUSH_TOAST",
            id: `cmd-ok-${cmd.type}`,
            message: okToast,
            tone: "success",
          });
        }
        if (cmd.type === "web_portal") {
          const snap = await getPortalSnapshot();
          dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot: snap });
        }
        return true;
      } catch (err) {
        const msg =
          err instanceof Error && err.message === "PREVIEW_MODE_READ_ONLY"
            ? "当前为浏览器只读预览，未连接本地服务"
            : formatErrorCopy(err instanceof Error ? err.message : "CommandFailed");
        dispatch({
          type: "PUSH_TOAST",
          id: `cmd-err-${cmd.type}`,
          message: msg,
          tone: "warning",
        });
        return false;
      }
    },
    [],
  );

  const stageOrSendFilesToPeer = useCallback(
    async (peer: PeerEntry, paths: readonly string[]): Promise<void> => {
      if (paths.length === 0) return;
      const cur = stateRef.current;
      if (peer.trustState === "MismatchLocked" || cur.trustStoreState === "corrupt_or_unreadable") {
        dispatch({
          type: "PUSH_TOAST",
          id: "drop-blocked",
          message: "当前设备状态已暂停收发，请先处理身份不一致或配对记录异常",
          tone: "danger",
        });
        return;
      }
      if (peer.trustState === "Trusted") {
        await runCommand(
          { type: "send_files", target: peerToDtoTarget(peer), sources: [...paths] },
          `已向 ${getPeerDisplayName(cur, peer.peerId)} 发起发送`,
        );
        return;
      }
      // Unpaired drop staging: hold files until pairing succeeds, then auto-send.
      dispatch({ type: "SET_PENDING_UNPAIRED_SEND", pending: { peerId: peer.peerId, paths: [...paths] } });
      dispatch({
        type: "PUSH_TOAST",
        id: "drop-stage-pair",
        message: `已暂存 ${paths.length} 个文件，完成配对后将立即发送`,
        tone: "info",
      });
      if (peer.addresses.length > 0 && peer.tcpPort > 0) {
        await runCommand({ type: "start_pairing", target: peerToDtoTarget(peer) });
      }
    },
    [runCommand],
  );

  // Auto-dispatch staged files once pairing completes for that peer.
  useEffect(() => {
    const pending = state.pendingUnpairedSend;
    if (pending === null) return;
    const peer = state.peers[pending.peerId];
    if (peer === undefined || peer.trustState !== "Trusted") return;
    dispatch({ type: "SET_PENDING_UNPAIRED_SEND", pending: null });
    void runCommand(
      { type: "send_files", target: peerToDtoTarget(peer), sources: [...pending.paths] },
      `配对完成，正在发送暂存的 ${pending.paths.length} 个文件`,
    );
  }, [state.pendingUnpairedSend, state.peers, runCommand]);

  // Initial host snapshot + IPC event subscription + known peers bootstrap.
  useEffect(() => {
    let active = true;
    const unlisteners: Array<() => void> = [];

    const bootstrap = async (): Promise<void> => {
      const preview = !isTauriRuntime();
      try {
        const [env, snapshot] = await Promise.all([
          getHostEnv(),
          getPortalSnapshot(),
        ]);
        if (!active) return;
        dispatch({ type: "SET_HOST_ENV", env, isPreview: preview });
        dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot });
      } catch {
        if (!active) return;
        dispatch({
          type: "PUSH_TOAST",
          id: "ipc-init-fail",
          message: "初始化宿主环境快照失败",
          tone: "warning",
        });
      }

      if (!preview) {
        try {
          const unsubCore = await subscribeEvents(
            (event) => {
              dispatch({ type: "CORE_EVENT", event });
              if (event.type === "started") {
                void sendCommand({ type: "list_known_peers" }).catch(() => {});
                void sendCommand({ type: "get_preferences" }).catch(() => {});
                void sendCommand({ type: "list_recent_conversations", limit: 50 }).catch(() => {});
                void sendCommand({
                  type: "list_received_files",
                  category: "all",
                  source: "all",
                  sort: "time_desc",
                  limit: 50,
                }).catch(() => {});
                if (stateRef.current.preferences.presence_auto_refresh) {
                  dispatch({ type: "MARK_PRESENCE_REFRESH_TRIGGERED", atMs: Date.now() });
                  void sendCommand({ type: "refresh_presence" }).catch(() => {});
                }
              }
              if (event.type === "transfer_finished" || event.type === "web_portal_upload_completed") {
                void sendCommand({ type: "list_recent_conversations", limit: 50 }).catch(() => {});
                const f = stateRef.current.receivedFilesFilter;
                void sendCommand({
                  type: "list_received_files",
                  query: f.query.length > 0 ? f.query : undefined,
                  category: f.category,
                  source: f.source,
                  peer_id: f.source === "peer" && f.peerId !== null ? f.peerId : undefined,
                  sort: f.sort,
                  limit: 50,
                }).catch(() => {});
              }
              if (event.type === "chat_received") {
                void sendCommand({ type: "list_recent_conversations", limit: 50 }).catch(() => {});
              }
              if (
                event.type === "peer_connection_changed" &&
                event.connected
              ) {
                const timer = probeTimersRef.current.get(event.peer_id);
                if (timer !== undefined) {
                  window.clearTimeout(timer);
                  probeTimersRef.current.delete(event.peer_id);
                }
              }
              if (
                event.type === "web_portal_started" ||
                event.type === "web_portal_certificate_changed" ||
                event.type === "web_portal_compat_changed" ||
                event.type === "web_portal_pin_locked" ||
                event.type === "web_portal_pin_unlocked"
              ) {
                void getPortalSnapshot()
                  .then((snap) => {
                    if (active) {
                      dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot: snap });
                    }
                  })
                  .catch(() => {});
              }
            },
            (reason) => {
              dispatch({
                type: "PUSH_TOAST",
                id: "ipc-invalid-event",
                message: reason,
                tone: "warning",
              });
            },
          );
          unlisteners.push(unsubCore);

          void sendCommand({ type: "list_known_peers" }).catch(() => {});
          void sendCommand({ type: "get_preferences" }).catch(() => {});
          void sendCommand({ type: "list_recent_conversations", limit: 50 }).catch(() => {});
          void sendCommand({
            type: "list_received_files",
            category: "all",
            source: "all",
            sort: "time_desc",
            limit: 50,
          }).catch(() => {});

          const unsubDrop = await subscribeNativeFileDrop((paths) => {
            const cur = stateRef.current;
            if (cur.activeView === "conversations" && cur.selectedPeerForChat !== null) {
              const targetPeer = cur.peers[cur.selectedPeerForChat];
              if (targetPeer !== undefined) {
                void stageOrSendFilesToPeer(targetPeer, paths);
                return;
              }
            }
            dispatch({ type: "ADD_PENDING_SOURCES", paths });
            dispatch({ type: "SET_VIEW", view: "fanout" });
            dispatch({
              type: "PUSH_TOAST",
              id: "native-drop",
              message: `已添加 ${paths.length} 项文件到群发待发列表`,
              tone: "info",
            });
          });
          unlisteners.push(unsubDrop);
        } catch {
          if (active) {
            dispatch({
              type: "PUSH_TOAST",
              id: "ipc-sub-fail",
              message: "订阅本地事件通道失败",
              tone: "warning",
            });
          }
        }
      }
    };

    void bootstrap();

    return () => {
      active = false;
      for (const unsub of unlisteners) {
        unsub();
      }
    };
  }, [stageOrSendFilesToPeer]);

  // Periodic wall-clock tick for PIN lockout countdown, HTTP compat timer, and toast TTL pruning.
  useEffect(() => {
    const id = window.setInterval(() => {
      dispatch({ type: "TICK_CLOCK", nowMs: Date.now() });
    }, 500);
    return () => window.clearInterval(id);
  }, []);

  // B14 foreground 60s automatic presence polling (pauses when hidden/blurred; catches up on focus).
  useEffect(() => {
    if (state.isPreview || !state.preferences.presence_auto_refresh) {
      return;
    }
    const maybeAutoRefresh = (): void => {
      if (document.hidden || !document.hasFocus()) {
        return;
      }
      const now = Date.now();
      const last = stateRef.current.lastPresenceRefreshAtMs;
      if (last === null || now - last >= PRESENCE_AUTO_INTERVAL_MS) {
        dispatch({ type: "MARK_PRESENCE_REFRESH_TRIGGERED", atMs: now });
        void sendCommand({ type: "refresh_presence" }).catch(() => {});
      }
    };
    const intervalId = window.setInterval(maybeAutoRefresh, PRESENCE_AUTO_INTERVAL_MS);
    const onFocusOrVis = (): void => maybeAutoRefresh();
    window.addEventListener("focus", onFocusOrVis);
    document.addEventListener("visibilitychange", onFocusOrVis);
    return () => {
      window.clearInterval(intervalId);
      window.removeEventListener("focus", onFocusOrVis);
      document.removeEventListener("visibilitychange", onFocusOrVis);
    };
  }, [state.isPreview, state.preferences.presence_auto_refresh]);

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
    async (peer: PeerEntry, body: string): Promise<void> => {
      const correlationId = `cid-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
      const isOfflineOrUnknown = peer.tier === null || peer.tier === 4;
      dispatch({
        type: "ADD_LOCAL_CHAT_SENDING",
        peerId: peer.peerId,
        body,
        tier: peer.tier,
        correlationId,
      });

      if (isOfflineOrUnknown) {
        dispatch({
          type: "START_OFFLINE_SEND_PROBE",
          peerId: peer.peerId,
          kind: "chat",
          body,
        });
        const prevTimer = probeTimersRef.current.get(peer.peerId);
        if (prevTimer !== undefined) {
          window.clearTimeout(prevTimer);
        }
        const timerId = window.setTimeout(() => {
          probeTimersRef.current.delete(peer.peerId);
          const latestPeer = stateRef.current.peers[peer.peerId];
          if (latestPeer === undefined || latestPeer.tier === null || latestPeer.tier === 4) {
            dispatch({
              type: "MARK_OFFLINE_SEND_FAILED",
              peerId: peer.peerId,
              statusNote: "未发送（对方不在线）",
            });
          }
        }, OFFLINE_PROBE_TIMEOUT_MS);
        probeTimersRef.current.set(peer.peerId, timerId);

        if (peer.addresses.length > 0 && peer.tcpPort > 0) {
          void sendCommand({ type: "probe", target: peerToDtoTarget(peer) }).catch(() => {});
        }
      }

      if (peer.addresses.length === 0 || peer.tcpPort <= 0) {
        return;
      }
      const ok = await runCommand({
        type: "send_chat",
        target: peerToDtoTarget(peer),
        body,
        correlation_id: correlationId,
      });
      if (!ok && isOfflineOrUnknown) {
        const timer = probeTimersRef.current.get(peer.peerId);
        if (timer !== undefined) {
          window.clearTimeout(timer);
          probeTimersRef.current.delete(peer.peerId);
        }
        dispatch({
          type: "MARK_OFFLINE_SEND_FAILED",
          peerId: peer.peerId,
          statusNote: "未发送（对方不在线）",
        });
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
    const dir = await pickDirectory();
    if (dir !== null) {
      const accepted = await runCommand({ type: "set_receive_dir", path: dir }, "已更新本地接收目录");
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
    try {
      await setCompatPublishMode(enabled);
      dispatch({ type: "SET_COMPAT_PUBLISH_MODE", enabled });
      dispatch({
        type: "PUSH_TOAST",
        id: "compat-pub-toggle",
        message: enabled
          ? "已开启兼容保存方式（崩溃遗留半成品须人工核查）"
          : "已恢复防覆盖原子保存",
        tone: enabled ? "warning" : "success",
      });
    } catch {
      dispatch({
        type: "PUSH_TOAST",
        id: "compat-pub-err",
        message: state.isPreview ? "预览模式只读，无法切换" : "切换保存方式失败",
        tone: "warning",
      });
    }
  }, [state.isPreview]);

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

  const revealSavedItemAction = useCallback(
    async (sessionId: string, itemIndex: number): Promise<void> => {
      const res = await revealSavedItem(sessionId, itemIndex);
      if (!res.ok) {
        const msg = state.isPreview
          ? "当前为只读预览模式，未连接本地桌面服务"
          : res.error.code === "UnsafePath"
            ? "文件已移动或删除，无法在目录中定位"
            : formatErrorCopy(res.error.code);
        dispatch({
          type: "PUSH_TOAST",
          id: "reveal-file-unavailable",
          message: msg,
          tone: "warning",
        });
      }
    },
    [state.isPreview],
  );

  const setPortalRunning = useCallback(
    async (running: boolean, port?: number): Promise<boolean> => {
      try {
        await sendPortalLifecycleCommand(running, port);
        const snap = await getPortalSnapshot();
        dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot: snap });
        dispatch({
          type: "PUSH_TOAST",
          id: `portal-toggle-${running}`,
          message: running ? "已开启手机传文件" : "已关闭手机传文件",
          tone: "success",
        });
        return true;
      } catch (err) {
        const rawMsg = err instanceof Error ? err.message : "";
        const msg = state.isPreview
          ? "当前为浏览器只读预览，未连接本地服务"
          : rawMsg.includes("web_portal_disabled_by_env")
            ? "当前启动环境已禁用手机传文件功能"
            : running
              ? "端口被占用或无法监听，请更换端口后重试"
              : "关闭手机传文件失败，请在桌面端稍后重试";
        dispatch({
          type: "PUSH_TOAST",
          id: "portal-toggle-err",
          message: msg,
          tone: "warning",
        });
        return false;
      }
    },
    [state.isPreview],
  );

  const actions: ViewActions = {
    runCommand,
    pickFilesAndQueue,
    pickFilesForPeer,
    pickReceiveDir,
    setPortalRunning,
    openReceiveDir: openReceiveDirAction,
    revealSavedItem: revealSavedItemAction,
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
  const modalOpen =
    state.myDeviceSheetOpen ||
    state.httpCompatDialogOpen ||
    state.pairingModal !== null ||
    state.mismatchRevokePeerId !== null;
  const highRiskAlertDialogOpen =
    state.httpCompatDialogOpen || state.mismatchRevokePeerId !== null;

  const persistentIsTrustError =
    state.persistentError !== null &&
    (state.persistentError.code === "TrustPinsCorrupted" ||
      state.persistentError.code === "TrustMismatchPersistFailed" ||
      state.persistentError.code === "StoreCorruptOrUnreadable");

  const nextTheme = state.themePreference === "dark" ? "light" : "dark";

  return (
    <div className="gy-app-shell">
      <div className="gy-global-banners" aria-hidden={modalOpen} inert={modalOpen}>
        {state.persistentError !== null && (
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
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                onClick={() => void pickReceiveDir()}
              >
                换一个接收文件夹
              </button>
            )}
          </div>
        )}

        {state.portal.compat_enabled && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>
                当前为明文 HTTP 兼容模式（无加密），剩余{" "}
                <strong className="gy-mono gy-tabular">
                  {formatCountdownMs(compatRemainingMs)}
                </strong>{" "}
                后自动关闭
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

        {state.trustStoreState === "corrupt_or_unreadable" && !persistentIsTrustError && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="shield-alert" size={16} />
              <span>配对记录读不出来，已暂停自动连接与互传，历史仍可查看。</span>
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

        {state.historyDegradedNotice !== null && state.activeView !== "files" && (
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

      <div className="gy-workspace" aria-hidden={modalOpen} inert={modalOpen}>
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
            onClick={() => dispatch({ type: "SET_THEME", theme: nextTheme })}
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
          peerId={state.pairingModal.peerId}
          deviceName={getPeerDisplayName(state, state.pairingModal.peerId)}
          code={state.pairingModal.code}
          pendingFilesCount={
            state.pendingUnpairedSend?.peerId === state.pairingModal.peerId
              ? state.pendingUnpairedSend.paths.length
              : 0
          }
          onCopyFingerprint={(hex) => void copyText(hex, "已复制完整设备指纹")}
          onConfirm={(peerId) =>
            void runCommand({ type: "confirm_pairing", peer_id: peerId }, "已确认配对码")
          }
          onMismatch={(peerId) =>
            void runCommand(
              { type: "report_pairing_mismatch", peer_id: peerId },
              "已报告不一致并暂停设备",
            )
          }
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
