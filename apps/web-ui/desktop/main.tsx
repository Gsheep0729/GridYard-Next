// SPDX-License-Identifier: MIT OR Apache-2.0
// React 19 desktop entry point mounting the GridYard-Next shell:
// topbar, sidebar, global persistent warnings, native drag/drop guard, 6 views,
// toast queue, HttpCompatAlertDialog (04 §1.5), SasPairingDialog, MismatchRevokeDialog.

import { StrictMode, useCallback, useEffect, useReducer, useRef, useState } from "react";
import type { JSX, KeyboardEvent as ReactKeyboardEvent } from "react";
import { createRoot } from "react-dom/client";

import { formatCountdownMs } from "../shared/format.js";
import type { CoreCommand, HTTP_COMPAT_CONFIRM_PHRASE } from "../shared/schemas.js";

import {
  exportBackupSummary,
  getHostEnv,
  getPortalSnapshot,
  isTauriRuntime,
  pickDirectory,
  pickFiles,
  sendCommand,
  setCompatPublishMode,
  subscribeEvents,
  subscribeNativeFileDrop,
} from "./bridge.js";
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
  reduceDesktopState,
} from "./state.js";
import type { DesktopViewId } from "./state.js";
import {
  BackupView,
  ChatView,
  PeersView,
  PortalView,
  SettingsView,
  TransfersView,
} from "./views.js";
import type { ViewActions } from "./views.js";

interface NavItemDef {
  readonly id: DesktopViewId;
  readonly label: string;
  readonly icon: DesktopIconName;
}

const NAV_ITEMS: readonly NavItemDef[] = [
  { id: "peers", label: "发现与信任", icon: "radar" },
  { id: "transfers", label: "传输与群发", icon: "queue" },
  { id: "chat", label: "直连聊天", icon: "chat" },
  { id: "portal", label: "局域网门户", icon: "globe" },
  { id: "backup", label: "备份与偏好", icon: "backup" },
  { id: "settings", label: "设置与诊断", icon: "settings" },
];

function DesktopApp(): JSX.Element {
  const [state, dispatch] = useReducer(
    reduceDesktopState,
    !isTauriRuntime(),
    createInitialDesktopState,
  );
  const [navOpen, setNavOpen] = useState(false);
  const [dragging, setDragging] = useState(false);
  const dragDepthRef = useRef(0);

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

  // Initial host snapshot + IPC event subscription.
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
        if (!active) {
          return;
        }
        dispatch({ type: "SET_HOST_ENV", env, isPreview: preview });
        dispatch({ type: "SET_PORTAL_SNAPSHOT", snapshot });
      } catch {
        if (!active) {
          return;
        }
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

          const unsubDrop = await subscribeNativeFileDrop((paths) => {
            dispatch({ type: "ADD_PENDING_SOURCES", paths });
            dispatch({ type: "SET_VIEW", view: "transfers" });
            dispatch({
              type: "PUSH_TOAST",
              id: "native-drop",
              message: `已添加 ${paths.length} 个原生路径到待发清单`,
              tone: "info",
            });
          });
          unlisteners.push(unsubDrop);
        } catch {
          if (active) {
            dispatch({
              type: "PUSH_TOAST",
              id: "ipc-sub-fail",
              message: "订阅后端事件通道失败",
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
  }, []);

  // Periodic wall-clock tick for PIN lockout countdown, HTTP compat timer, and toast TTL pruning.
  useEffect(() => {
    const id = window.setInterval(() => {
      dispatch({ type: "TICK_CLOCK", nowMs: Date.now() });
    }, 500);
    return () => window.clearInterval(id);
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
      // Do NOT read ev.dataTransfer.files bytes into JS; wait for Tauri native-file-drop event.
    };
    const onKeyDown = (ev: KeyboardEvent): void => {
      if (ev.key === "Escape") {
        if (dragDepthRef.current > 0 || dragging) {
          dragDepthRef.current = 0;
          setDragging(false);
        }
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
            ? "预览模式未连接 Tauri 后端，命令已忽略（只读预览）"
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
          ? "预览模式无法打开原生文件对话框"
          : "当前 Linux 桌面构建未内置系统文件对话框，请直接将文件或目录拖入本窗口添加。",
        tone: "info",
      });
    }
  }, [state.isPreview]);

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
          ? "预览模式无法打开原生目录对话框，请在设置页手动填写绝对路径。"
          : "当前 Linux 桌面构建未内置系统目录对话框，请在「设置与诊断」输入框手动填写接收目录绝对路径后点「保存」。",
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
          ? "已开启兼容发布模式（非原子可见，崩溃遗留须人工核查）"
          : "已恢复默认原子无覆盖发布模式",
        tone: enabled ? "warning" : "success",
      });
    } catch {
      dispatch({
        type: "PUSH_TOAST",
        id: "compat-pub-err",
        message: state.isPreview
          ? "预览模式只读，无法切换兼容发布模式"
          : "切换兼容发布模式失败",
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
        message: "已导出脱敏备份摘要（零私钥）",
        tone: "success",
      });
    } catch {
      dispatch({
        type: "PUSH_TOAST",
        id: "backup-err",
        message: state.isPreview
          ? "预览模式未连接后端，无法导出备份摘要"
          : "导出备份摘要失败",
        tone: "warning",
      });
    }
  }, [state.isPreview]);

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

  const actions: ViewActions = {
    runCommand,
    pickFilesAndQueue,
    pickReceiveDir,
    toggleCompatPublishMode,
    runExportBackup,
    copyText,
    dispatch,
  };

  const handleConfirmEnableHttpCompat = (
    confirmation: typeof HTTP_COMPAT_CONFIRM_PHRASE,
  ): void => {
    dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: false });
    void runCommand(
      {
        type: "web_portal",
        action: { enable_compat_http: { confirmation } },
      },
      "已临时开启明文 HTTP 兼容模式（10 分钟后自动关闭）",
    );
  };

  const pendingOfferCount = state.transferOrder.filter(
    (id) => state.transfers[id]?.phase === "Offering",
  ).length;

  const compatExpires = parseMsString(state.portal.compat_expires_at_ms);
  const compatRemainingMs =
    state.portal.compat_enabled && compatExpires !== null
      ? Math.max(0, compatExpires - state.nowMs)
      : 0;
  const modalOpen =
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

  return (
    <div className="gy-app">
      {/* Topbar (Floating Chrome) */}
      <header className="gy-topbar" aria-label="顶部状态栏" aria-hidden={modalOpen} inert={modalOpen}>
        <div className="gy-topbar-left">
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-menu-toggle"
            aria-label="切换导航栏"
            aria-expanded={navOpen}
            onClick={() => setNavOpen((prev) => !prev)}
          >
            <Icon name="menu" size={18} />
          </button>
          <span className="gy-brand">
            <Icon name="brand" size={20} className="gy-brand-icon" />
            <span>GridYard-Next</span>
          </span>
        </div>

        <div className="gy-topbar-pills">
          <span className="gy-badge gy-badge-neutral">
            纯内网 · 零公网依赖
          </span>
          <span className="gy-badge gy-badge-neutral">
            {state.materialMode === "solid"
              ? "实色"
              : state.materialMode === "balanced"
                ? "均衡"
                : "毛玻璃"}
          </span>
          {state.hostEnv.dmabuf_disabled && (
            <span className="gy-badge gy-badge-warning">DMABUF 已禁用</span>
          )}
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            aria-label="切换浅色与深色外观"
            onClick={() =>
              dispatch({
                type: "SET_THEME",
                theme: state.themePreference === "dark" ? "light" : "dark",
              })
            }
          >
            <Icon name={state.themePreference === "dark" ? "sun" : "moon"} size={15} />
          </button>
        </div>
      </header>

      {/* Global Persistent Banners across ALL views */}
      <div className="gy-global-banners" aria-hidden={modalOpen} inert={modalOpen}>
        {state.persistentError !== null && (
          <div className="gy-banner gy-banner-danger" role="alert" aria-live="assertive">
            <span className="gy-banner-content">
              <Icon name="shield-alert" size={16} />
              <span>
                <strong>{state.persistentError.code}</strong>：{state.persistentError.detail}
              </span>
            </span>
            {state.persistentError.code === "TrustPinsCorrupted" ||
            state.persistentError.code === "TrustMismatchPersistFailed" ||
            state.persistentError.code === "StoreCorruptOrUnreadable" ? (
              <button
                type="button"
                className="gy-btn gy-btn-danger gy-btn-sm"
                onClick={() => void runCommand({ type: "repair_trust_store" }, "已发起备份并修复信任库")}
              >
                备份并修复
              </button>
            ) : null}
          </div>
        )}

        {state.portal.compat_enabled && (
          <div className="gy-banner gy-banner-danger" role="alert">
            <span className="gy-banner-content">
              <Icon name="alert" size={16} />
              <span>
                <strong>当前处于明文 HTTP 兼容模式</strong>（无加密、不防篡改、非 Secure Context）· 剩余{" "}
                <strong className="gy-tabular">
                  {formatCountdownMs(compatRemainingMs)}
                </strong>
                自动关闭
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
              <span>
                信任库损坏或不可读（StoreCorruptOrUnreadable），已 fail-closed 停用一切自动信任与传输。
              </span>
            </span>
            <button
              type="button"
              className="gy-btn gy-btn-danger gy-btn-sm"
              onClick={() => void runCommand({ type: "repair_trust_store" }, "已发起备份并修复信任库")}
            >
              备份并修复
            </button>
          </div>
        )}

        {state.isPreview && (
          <div className="gy-banner gy-banner-info" role="status">
            <span className="gy-banner-content">
              <Icon name="info" size={16} />
              <span>
                当前为浏览器只读预览模式（未连接 Tauri 后端 IPC），不会伪造实时传输或已配对设备。
              </span>
            </span>
          </div>
        )}
      </div>

      {/* Sidebar (Floating Chrome) */}
      <nav
        className={`gy-sidebar ${navOpen ? "" : "gy-sidebar-collapsed"}`}
        aria-label="主导航"
        aria-hidden={modalOpen}
        inert={modalOpen}
      >
        <div className="gy-nav-list" role="tablist" aria-orientation="vertical">
          {NAV_ITEMS.map((item) => {
            const selected = state.activeView === item.id;
            const badge =
              item.id === "transfers"
                ? pendingOfferCount
                : item.id === "chat"
                  ? state.unreadChatCount
                  : 0;
            return (
              <button
                id={`gy-tab-${item.id}`}
                key={item.id}
                type="button"
                role="tab"
                aria-selected={selected}
                aria-controls={`gy-panel-${item.id}`}
                tabIndex={selected ? 0 : -1}
                className="gy-nav-item"
                onKeyDown={(event: ReactKeyboardEvent<HTMLButtonElement>) => {
                  if (
                    event.key !== "ArrowDown" &&
                    event.key !== "ArrowUp" &&
                    event.key !== "ArrowRight" &&
                    event.key !== "ArrowLeft" &&
                    event.key !== "Home" &&
                    event.key !== "End"
                  ) {
                    return;
                  }
                  event.preventDefault();
                  const currentIndex = NAV_ITEMS.findIndex((navItem) => navItem.id === item.id);
                  const nextIndex =
                    event.key === "Home"
                      ? 0
                      : event.key === "End"
                        ? NAV_ITEMS.length - 1
                        : event.key === "ArrowDown" || event.key === "ArrowRight"
                          ? (currentIndex + 1) % NAV_ITEMS.length
                          : (currentIndex - 1 + NAV_ITEMS.length) % NAV_ITEMS.length;
                  const nextItem = NAV_ITEMS[nextIndex];
                  if (nextItem !== undefined) {
                    dispatch({ type: "SET_VIEW", view: nextItem.id });
                    document.getElementById(`gy-tab-${nextItem.id}`)?.focus();
                  }
                }}
                onClick={() => {
                  dispatch({ type: "SET_VIEW", view: item.id });
                  setNavOpen(false);
                }}
              >
                <span className="gy-nav-item-main">
                  <Icon name={item.icon} size={16} />
                  <span>{item.label}</span>
                </span>
                {badge > 0 && <span className="gy-nav-badge">{badge}</span>}
              </button>
            );
          })}
        </div>
      </nav>

      {/* Main Workspace */}
      <main id="gy-main" className="gy-main" tabIndex={-1}>
        <div
          id={`gy-panel-${state.activeView}`}
          className="gy-main-inner"
          role="tabpanel"
          aria-labelledby={`gy-tab-${state.activeView}`}
          aria-hidden={modalOpen}
          inert={modalOpen}
        >
          {state.activeView === "peers" && (
            <PeersView state={state} actions={actions} />
          )}
          {state.activeView === "transfers" && (
            <TransfersView state={state} actions={actions} />
          )}
          {state.activeView === "chat" && (
            <ChatView state={state} actions={actions} />
          )}
          {state.activeView === "portal" && (
            <PortalView state={state} actions={actions} />
          )}
          {state.activeView === "backup" && (
            <BackupView state={state} actions={actions} />
          )}
          {state.activeView === "settings" && (
            <SettingsView state={state} actions={actions} />
          )}
        </div>
      </main>

      {/* Global Drag Overlay (native-file-drop paths only) */}
      <div
        className={`gy-drop-overlay ${dragging ? "gy-drop-overlay-active" : ""}`}
        aria-hidden={!dragging}
      >
        <Icon name="upload" size={32} />
        <strong>松开以交由后端接收原生路径</strong>
        <span className="gy-muted-text">
          只读复制发送，大文件字节流绝不经过 JS/IPC 内存。
        </span>
      </div>

      {/* Non-bypassable HTTP Compat AlertDialog (04 §1.5) */}
      <HttpCompatAlertDialog
        open={state.httpCompatDialogOpen}
        httpsUrls={state.portal.urls}
        onKeepHttps={() => dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: false })}
        onConfirmEnable={handleConfirmEnableHttpCompat}
      />

      {/* SAS Pairing Dialog */}
      {state.pairingModal !== null && (
        <SasPairingDialog
          peerId={state.pairingModal.peerId}
          deviceName={getPeerDisplayName(state, state.pairingModal.peerId)}
          code={state.pairingModal.code}
          onConfirm={(peerId) =>
            void runCommand({ type: "confirm_pairing", peer_id: peerId }, "已确认配对校验码")
          }
          onMismatch={(peerId) =>
            void runCommand(
              { type: "report_pairing_mismatch", peer_id: peerId },
              "已报告不匹配并锁定设备",
            )
          }
          onCancel={(peerId) => {
            dispatch({ type: "SET_PAIRING_MODAL", modal: null });
            void runCommand({ type: "cancel_pairing", peer_id: peerId }, "已取消配对");
          }}
        />
      )}

      {/* MismatchLocked -> Revoked Secondary Confirmation Dialog */}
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
                "已解除锁定并转为 Revoked（须重新核验配对）",
              );
            }}
          />
        );
      })()}

      {/* Bounded Toast Queue */}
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
