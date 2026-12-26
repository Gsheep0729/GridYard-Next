// SPDX-License-Identifier: MIT OR Apache-2.0
// View 3: Files Manager (Wave 2 B18 + B16) — flat sections, ZERO primary filled buttons,
// real SQLite pagination/search/7-category/3-source/3-sort, honest missing-file dimming,
// inline confirm guaranteeing zero disk file deletion, and B16 session_id+item_index reveal.

import { useLayoutEffect, useRef, useState } from "react";
import type { JSX } from "react";

import { formatBytes } from "../../shared/format.js";
import type {
  DtoReceivedFile,
  HostCommandError,
  ReceivedFileCategory,
  ReceivedFileSort,
} from "../../shared/schemas.js";
import { copySavedItemPath, resolveSavedItemForForward, revealSavedItem } from "../bridge.js";
import { EmptyGeoMark, useImeSubmit } from "../components.js";
import { Icon } from "../icons.js";
import type { DesktopIconName } from "../icons.js";
import { getPeerDisplayName, parseMsString } from "../state.js";
import type { DesktopState } from "../state.js";
import { formatTimeShort, getTimeBucket, TIME_BUCKET_ORDER } from "../timeline/timeline_model.js";
import type { TimeBucket } from "../timeline/timeline_model.js";
import type { ViewActions } from "./types.js";

const CATEGORY_TABS: readonly {
  readonly id: ReceivedFileCategory;
  readonly label: string;
  readonly icon?: DesktopIconName;
}[] = [
  { id: "all", label: "全部" },
  { id: "document", label: "文档", icon: "file-doc" },
  { id: "image", label: "图片", icon: "file-image" },
  { id: "audio_video", label: "音视频", icon: "file-media" },
  { id: "archive", label: "压缩包", icon: "file-archive" },
  { id: "folder", label: "文件夹", icon: "folder" },
  { id: "other", label: "其他", icon: "file" },
];

const CATEGORY_ICON: Readonly<Record<Exclude<ReceivedFileCategory, "all">, DesktopIconName>> = {
  document: "file-doc",
  image: "file-image",
  audio_video: "file-media",
  archive: "file-archive",
  folder: "folder",
  other: "file",
};

const ITEM_FAILURES: Record<HostCommandError["code"], string> = {
  ProtocolViolation: "无法使用这条记录，请重新搜索文件。",
  HistoryStoreCorrupt: "暂时无法核对接收记录，请检查本地存储。",
  PermissionDenied: "无法访问接收目录，请检查目录和权限。",
  UnsafePath: "无法在当前接收目录核实文件，请检查文件位置。",
  UnsupportedPlatform: "此操作在当前环境不可用，请使用桌面端。",
  IoError: "未能读取文件位置，请检查文件后重试。",
};

type SavedOperation = "reveal" | "forward" | "copy";

function canUseSavedFile(item: DtoReceivedFile, kind?: SavedOperation): boolean {
  // A zero-length file can be valid. Only the host knows whether the
  // original transfer recorded a directory, regardless of its name.
  return item.exists_on_disk === true && (kind === "reveal" || item.category !== "folder");
}

export function isCurrentSavedFile(
  item: DtoReceivedFile, rows: readonly DtoReceivedFile[], kind?: SavedOperation,
): boolean {
  return canUseSavedFile(item, kind) && rows.some((row) =>
    row.item_id === item.item_id && row.session_id === item.session_id &&
    row.file_index === item.file_index && row.category === item.category && row.exists_on_disk &&
    row.rel_path === item.rel_path && row.file_name === item.file_name && row.saved_at_ms === item.saved_at_ms);
}

export async function actOnSavedItem(
  item: DtoReceivedFile,
  kind: SavedOperation,
  actions: ViewActions,
  isCurrent: () => boolean,
): Promise<void> {
  if (!canUseSavedFile(item, kind) || !isCurrent()) return;
  const result = kind === "reveal" ? await revealSavedItem(item.session_id, item.file_index)
    : kind === "forward" ? await resolveSavedItemForForward(item.session_id, item.file_index)
    : await copySavedItemPath(item.session_id, item.file_index, isCurrent);
  if (!isCurrent()) return;
  if (!result.ok) {
    const { code, detail } = result.error;
    actions.dispatch({
      type: "PUSH_TOAST", id: "saved-item-unavailable", tone: "warning",
      message: kind === "copy" && code === "IoError" && detail === "clipboard unavailable"
        ? "未能复制路径，请检查剪贴板权限后重试。" : ITEM_FAILURES[code],
    });
    if (code === "PermissionDenied" || code === "UnsafePath" || code === "ProtocolViolation") {
      // Fail closed even if the refresh itself fails or times out.
      actions.dispatch({ type: "INVALIDATE_SAVED_ITEM", item });
      void actions.loadReceivedFiles();
    }
    return;
  }
  if (kind === "reveal") return;
  if (kind === "forward") {
    if (!("path" in result) || typeof result.path !== "string") return;
    actions.dispatch({ type: "ADD_PENDING_SOURCES", paths: [result.path] });
    actions.dispatch({ type: "SET_VIEW", view: "fanout" });
  }
  actions.dispatch({
    type: "PUSH_TOAST", id: "saved-item-ok", tone: "success",
    message: kind === "forward" ? "文件已在待发列表中，请核对接收设备。" : "已复制文件路径。",
  });
}

export function FilesView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const filter = state.receivedFilesFilter;
  const [searchDraft, setSearchDraft] = useState(filter.query);
  const [confirmRemoveId, setConfirmRemoveId] = useState<string | null>(null);
  const [confirmClearMissing, setConfirmClearMissing] = useState(false);
  const [busyItem, setBusyItem] = useState<string | null>(null);
  const pending = useRef<{ item: DtoReceivedFile; kind: SavedOperation } | null>(null);
  const live = useRef<DesktopState | null>(state);
  useLayoutEffect(() => {
    live.current = state;
    // Invalidate immediately, even if a later refresh restores the row
    // before the earlier IPC promise resolves.
    if (pending.current && !isCurrentSavedFile(pending.current.item, state.receivedFiles, pending.current.kind)) {
      pending.current = null;
      setBusyItem(null);
    }
    return () => { live.current = null; };
  }, [state]);
  useLayoutEffect(() => {
    pending.current = null;
    setBusyItem(null);
  }, [state.serviceStatus, state.receiveDirOverride, filter]);

  const handleSavedItem = async (item: DtoReceivedFile, kind: SavedOperation): Promise<void> => {
    if (pending.current || !canUseSavedFile(item, kind)) return;
    const request = { item, kind };
    pending.current = request;
    setBusyItem(item.item_id);
    try {
      await actOnSavedItem(item, kind, actions, () => {
        const current = live.current;
        return pending.current === request && current?.serviceStatus === "connected" && !current.isPreview &&
          current.receiveDirOverride === state.receiveDirOverride &&
          isCurrentSavedFile(item, current.receivedFiles, kind);
      });
    } finally {
      if (pending.current === request) {
        pending.current = null;
        if (live.current) setBusyItem(null);
      }
    }
  };

  const receiveDir = state.receiveDirOverride ?? state.hostEnv.receive_dir;
  const hasMissing = state.receivedFiles.some((item) => !item.exists_on_disk);
  const sourceValue =
    filter.source === "peer" && filter.peerId !== null
      ? `peer:${filter.peerId}`
      : filter.source;

  const peerSources = new Map<string, string>();
  for (const pid of state.peerOrder) {
    const peer = state.peers[pid];
    if (peer !== undefined && peer.trustState === "Trusted") {
      peerSources.set(pid, getPeerDisplayName(state, pid));
    }
  }
  for (const item of state.receivedFiles) {
    if (item.source_kind === "p2p" && item.peer_id !== null && !peerSources.has(item.peer_id)) {
      peerSources.set(item.peer_id, item.source_label);
    }
  }

  const applyFilter = (patch: Partial<typeof filter>): void => {
    setConfirmRemoveId(null);
    setConfirmClearMissing(false);
    void actions.loadReceivedFiles({ append: false, override: patch });
  };

  const submitSearch = useImeSubmit(() => applyFilter({ query: searchDraft.trim() }));

  const handleConfirmRemove = (itemId: string): void => {
    setConfirmRemoveId(null);
    void actions.runCommand({
      type: "remove_received_records",
      item_ids: [itemId],
    });
  };

  const handleConfirmClearMissing = (): void => {
    setConfirmClearMissing(false);
    void actions.runCommand({ type: "clear_missing_received_records" });
  };

  const renderRow = (item: DtoReceivedFile): JSX.Element => {
    const savedMs = parseMsString(item.saved_at_ms) ?? state.nowMs;
    const isConfirming = confirmRemoveId === item.item_id;
    const hasSubdir = item.rel_path.includes("/");
    const unavailable = !item.exists_on_disk || state.isPreview || state.serviceStatus !== "connected";
    const fileOnlyDisabled = unavailable || busyItem !== null || !canUseSavedFile(item);
    const reasonId = !canUseSavedFile(item) ? "gy-item-reason-" + item.item_id : undefined;
    return (
      <div
        className={`gy-file-row ${item.exists_on_disk ? "" : "gy-file-row-missing"}`}
        key={item.item_id}
      >
        <div className="gy-file-row-main">
          <span className="gy-file-row-icon">
            <Icon name={CATEGORY_ICON[item.category]} size={20} />
          </span>
          <div className="gy-file-row-text">
            <div className="gy-file-row-name">
              <span>{item.file_name}</span>
            </div>
            <div className="gy-file-row-meta">
              <span className="gy-mono gy-tabular">{formatBytes(item.size_bytes)}</span>
              <span>{item.source_label}</span>
              {hasSubdir && <span className="gy-mono">{item.rel_path}</span>}
              <span className="gy-mono gy-tabular">{formatTimeShort(savedMs)}</span>
            </div>
            {reasonId && (
              <span className="gy-muted-text" id={reasonId}>
                {item.exists_on_disk ? "文件夹不支持转发或复制路径。" : "文件已移动或删除，或暂时无法核验。"}
              </span>
            )}
          </div>
        </div>
        <div className="gy-file-row-actions" aria-busy={busyItem === item.item_id}>
          {isConfirming ? (
            <>
              <span className="gy-muted-text">仅移除记录，不删除硬盘文件</span>
              <button
                type="button"
                className="gy-btn gy-btn-danger-outline gy-btn-sm"
                onClick={() => handleConfirmRemove(item.item_id)}
              >
                确认移除
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                onClick={() => setConfirmRemoveId(null)}
              >
                取消
              </button>
            </>
          ) : (
            <>
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                aria-describedby={!item.exists_on_disk ? reasonId : undefined}
                disabled={unavailable || busyItem !== null}
                onClick={() => void handleSavedItem(item, "reveal")}
              >
                <Icon name="folder" size={14} />
                <span>打开所在文件夹</span>
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-link gy-btn-sm"
                aria-describedby={reasonId}
                disabled={fileOnlyDisabled}
                onClick={() => void handleSavedItem(item, "forward")}
              >
                转发
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-link gy-btn-sm"
                aria-describedby={reasonId}
                disabled={fileOnlyDisabled}
                onClick={() => void handleSavedItem(item, "copy")}
              >
                复制路径
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-link gy-btn-sm"
                disabled={state.isPreview || busyItem === item.item_id}
                onClick={() => setConfirmRemoveId(item.item_id)}
              >
                {item.exists_on_disk ? "移除记录" : "清除失效记录"}
              </button>
            </>
          )}
        </div>
      </div>
    );
  };

  return (
    <div className="gy-page-scroll">
      <div className="gy-page-inner">
        <header className="gy-view-header">
          <div>
            <h1 className="gy-view-title">文件管理</h1>
            <p className="gy-view-subtitle">
              查看已完整保存的接收记录，移除记录不会删除硬盘上的文件。
            </p>
          </div>
          {hasMissing && !confirmClearMissing && (
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview}
              onClick={() => setConfirmClearMissing(true)}
            >
              清除全部失效记录
            </button>
          )}
        </header>

        {confirmClearMissing && (
          <div className="gy-notice-bar gy-notice-warning gy-wrap" role="alert">
            <span>仅清除已确认缺失的记录，包括其他分页和未显示的筛选结果。无法核对的记录会跳过。不会删除硬盘文件。</span>
            <div className="gy-row">
              <button
                type="button"
                className="gy-btn gy-btn-danger-outline gy-btn-sm"
                onClick={handleConfirmClearMissing}
              >
                确认清除失效记录
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                onClick={() => setConfirmClearMissing(false)}
              >
                取消
              </button>
            </div>
          </div>
        )}

        {state.historyDegradedNotice !== null && (
          <div className="gy-notice-bar gy-notice-warning" role="status">
            <span>{state.historyDegradedNotice.message}</span>
          </div>
        )}

        <section className="gy-files-dir-bar" aria-label="接收目录">
          <div className="gy-files-dir-info">
            <span className="gy-files-dir-icon">
              <Icon name="folder" size={18} />
            </span>
            <div className="gy-files-dir-meta">
              <span className="gy-files-dir-label">当前接收目录</span>
              <span className="gy-files-dir-path gy-mono gy-tabular">
                {receiveDir ?? "尚未设置接收目录"}
              </span>
            </div>
          </div>
          <div className="gy-files-dir-controls">
            <div className="gy-files-dir-actions gy-wrap">
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={receiveDir === null || state.isPreview}
              onClick={() => void actions.openReceiveDir()}
            >
              <Icon name="folder" size={14} />
              <span>打开下载目录</span>
            </button>
            {receiveDir !== null && (
              <button
                type="button"
                className="gy-btn gy-btn-link gy-btn-sm"
                onClick={() => void actions.copyText(receiveDir, "已复制接收目录路径")}
              >
                复制目录路径
              </button>
            )}
            <button
              type="button"
              className="gy-btn gy-btn-link gy-btn-sm"
              disabled={state.portal.running || state.isPreview}
              aria-describedby={state.portal.running ? "gy-files-dir-hint" : undefined}
              title={state.portal.running ? "请先关闭手机传文件后再更换目录" : "更换本地接收目录"}
              onClick={() => void actions.pickReceiveDir()}
            >
              更改目录
            </button>
            </div>
            {state.portal.running && (
              <span id="gy-files-dir-hint" className="gy-muted-text gy-files-dir-hint">
                请先关闭手机传文件，再更改目录。
              </span>
            )}
          </div>
        </section>

        <section className="gy-files-panel" aria-label="已保存文件列表">
          <div className="gy-files-filter-zone">
            <div className="gy-files-filter-top">
              <div className="gy-files-search-group">
                <div className="gy-files-search-wrap">
                  <span className="gy-files-search-icon">
                    <Icon name="search" size={15} />
                  </span>
                  <input
                    className="gy-input gy-files-search-input"
                    aria-label="搜索文件名或来源设备"
                    placeholder="搜索文件名或来源设备"
                    value={searchDraft}
                    onChange={(ev) => {
                      const next = ev.target.value;
                      setSearchDraft(next);
                      if (next.trim().length === 0) {
                        applyFilter({ query: "" });
                      }
                    }}
                    {...submitSearch}
                  />
                </div>
                <button
                  type="button"
                  className="gy-btn gy-files-search-btn"
                  onClick={() => applyFilter({ query: searchDraft.trim() })}
                >
                  搜索
                </button>
              </div>
              <select
                className="gy-files-select"
                aria-label="按来源筛选"
                value={sourceValue}
                onChange={(ev) => {
                  const v = ev.target.value;
                  if (v === "all" || v === "web_portal") {
                    applyFilter({ source: v, peerId: null });
                  } else if (v.startsWith("peer:")) {
                    applyFilter({ source: "peer", peerId: v.slice(5) });
                  }
                }}
              >
                <option value="all">全部来源</option>
                <option value="web_portal">手机网页上传</option>
                {[...peerSources.entries()].map(([pid, label]) => (
                  <option value={`peer:${pid}`} key={pid}>
                    {label}
                  </option>
                ))}
              </select>
              <select
                className="gy-files-select"
                aria-label="排序方式"
                value={filter.sort}
                onChange={(ev) => {
                  const v = ev.target.value;
                  const nextSort: ReceivedFileSort =
                    v === "size_desc" || v === "name_asc" ? v : "time_desc";
                  applyFilter({ sort: nextSort });
                }}
              >
                <option value="time_desc">按时间</option>
                <option value="size_desc">按大小</option>
                <option value="name_asc">按名称</option>
              </select>
            </div>

            <div className="gy-files-cat-tabs" role="tablist" aria-label="文件分类">
              {CATEGORY_TABS.map((cat) => (
                <button
                  type="button"
                  key={cat.id}
                  role="tab"
                  aria-selected={filter.category === cat.id}
                  className={`gy-files-cat-btn ${filter.category === cat.id ? "active" : ""}`}
                  onClick={() => applyFilter({ category: cat.id })}
                >
                  {cat.icon !== undefined && <Icon name={cat.icon} size={14} />}
                  <span>{cat.label}</span>
                </button>
              ))}
            </div>
          </div>

          {state.receivedFilesLoading && state.receivedFiles.length === 0 ? (
            <div className="gy-files-empty">
              <span>正在读取已保存文件记录</span>
            </div>
          ) : state.receivedFiles.length === 0 ? state.historyDegradedNotice === null && (
            <div className="gy-files-empty">
              <EmptyGeoMark variant="files" />
              <span>
                {filter.query.length > 0 || filter.category !== "all" || filter.source !== "all"
                  ? "没有符合当前筛选条件的文件"
                  : "暂无已完整保存的接收记录"}
              </span>
            </div>
          ) : (
            <>
              {filter.sort === "time_desc" ? (
                (() => {
                  const grouped = new Map<TimeBucket, DtoReceivedFile[]>();
                  for (const item of state.receivedFiles) {
                    const bucket = getTimeBucket(parseMsString(item.saved_at_ms) ?? state.nowMs, state.nowMs);
                    const list = grouped.get(bucket) ?? [];
                    list.push(item);
                    grouped.set(bucket, list);
                  }
                  return TIME_BUCKET_ORDER.map((bucket) => {
                    const list = grouped.get(bucket);
                    if (list === undefined || list.length === 0) return null;
                    return (
                      <div key={bucket}>
                        <div className="gy-files-group-head">
                          <span>{bucket}</span>
                          <span className="gy-mono gy-tabular">{list.length}</span>
                        </div>
                        {list.map(renderRow)}
                      </div>
                    );
                  });
                })()
              ) : (
                <>
                  <div className="gy-files-group-head">
                    <span>匹配记录</span>
                    <span className="gy-mono gy-tabular">{state.receivedFilesTotalMatched}</span>
                  </div>
                  {state.receivedFiles.map(renderRow)}
                </>
              )}
              {state.receivedFilesHasMore && (
                <div className="gy-files-empty">
                  <button
                    type="button"
                    className="gy-btn gy-btn-sm"
                    disabled={state.receivedFilesLoading}
                    onClick={() => void actions.loadReceivedFiles({ append: true })}
                  >
                    {state.receivedFilesLoading ? "正在加载" : "加载更多记录"}
                  </button>
                </div>
              )}
            </>
          )}
        </section>
      </div>
    </div>
  );
}
