// SPDX-License-Identifier: MIT OR Apache-2.0
// View 3: Files Manager (Wave 2 B18 + B16) — flat sections, ZERO primary filled buttons,
// real SQLite pagination/search/7-category/3-source/3-sort, honest missing-file dimming,
// inline confirm guaranteeing zero disk file deletion, and B16 session_id+item_index reveal.

import { useState } from "react";
import type { JSX } from "react";

import { formatBytes } from "../../shared/format.js";
import type {
  DtoReceivedFile,
  ReceivedFileCategory,
  ReceivedFileSort,
} from "../../shared/schemas.js";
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
              {!item.exists_on_disk && (
                <span className="gy-badge gy-badge-muted">文件已移动或删除</span>
              )}
            </div>
            <div className="gy-file-row-meta">
              <span className="gy-mono gy-tabular">{formatBytes(item.size_bytes)}</span>
              <span>{item.source_label}</span>
              {hasSubdir && <span className="gy-mono">{item.rel_path}</span>}
              <span className="gy-mono gy-tabular">{formatTimeShort(savedMs)}</span>
            </div>
          </div>
        </div>
        <div className="gy-file-row-actions">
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
                disabled={!item.exists_on_disk || state.isPreview}
                onClick={() => void actions.revealSavedItem(item.session_id, item.file_index)}
              >
                <Icon name="folder" size={14} />
                <span>打开所在文件夹</span>
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-link gy-btn-sm"
                disabled={state.isPreview}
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
            <span>将清除所有失效记录，包括其他分页和未显示的筛选结果。不会删除硬盘文件。</span>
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
