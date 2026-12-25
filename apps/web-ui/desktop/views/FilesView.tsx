// SPDX-License-Identifier: MIT OR Apache-2.0
// View 3: Files Manager (Wave 1 honest skeleton) — displays ONLY files fully saved
// during the current session (zero fabricated history or disk-existence checks).
// Zero primary filled buttons per PRODUCT.md §5 & DESIGN.md §3.1.

import { useState } from "react";
import type { JSX } from "react";

import { formatBytes } from "../../shared/format.js";
import { Icon } from "../icons.js";
import type { DesktopState, SessionSavedFileRecord } from "../state.js";
import {
  classifyFileCategory,
  FILE_CATEGORY_ICON,
  FILE_CATEGORY_LABELS,
  formatTimeShort,
  getTimeBucket,
  TIME_BUCKET_ORDER,
} from "../timeline/timeline_model.js";
import type { FileCategory, TimeBucket } from "../timeline/timeline_model.js";
import type { ViewActions } from "./types.js";

type SortMode = "time" | "size" | "name";

function parseSizeBigInt(raw: string): bigint {
  try {
    return BigInt(raw);
  } catch {
    return 0n;
  }
}

export function FilesView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [search, setSearch] = useState("");
  const [category, setCategory] = useState<FileCategory>("all");
  const [sourceFilter, setSourceFilter] = useState("all");
  const [sortMode, setSortMode] = useState<SortMode>("time");

  const receiveDir = state.receiveDirOverride ?? state.hostEnv.receive_dir;
  const uniqueSources = new Map<string, string>();
  for (const item of state.sessionSavedFiles) {
    if (item.sourceKind === "peer" && item.sourcePeerId !== null) {
      uniqueSources.set(`peer:${item.sourcePeerId}`, item.sourceName);
    }
  }

  const query = search.trim().toLowerCase();
  const filtered = state.sessionSavedFiles.filter((item) => {
    if (category !== "all" && classifyFileCategory(item.fileName, item.isDirectory) !== category) {
      return false;
    }
    if (sourceFilter === "portal" && item.sourceKind !== "portal") {
      return false;
    }
    if (sourceFilter.startsWith("peer:")) {
      const targetId = sourceFilter.slice(5);
      if (item.sourceKind !== "peer" || item.sourcePeerId !== targetId) {
        return false;
      }
    }
    if (query.length > 0) {
      return (
        item.fileName.toLowerCase().includes(query) ||
        item.sourceName.toLowerCase().includes(query)
      );
    }
    return true;
  });

  const sorted = [...filtered].sort((a, b) => {
    if (sortMode === "size") {
      const diff = parseSizeBigInt(b.sizeBytes) - parseSizeBigInt(a.sizeBytes);
      return diff > 0n ? 1 : diff < 0n ? -1 : 0;
    }
    if (sortMode === "name") {
      return a.fileName.localeCompare(b.fileName);
    }
    return b.savedAtMs - a.savedAtMs;
  });

  const grouped = new Map<TimeBucket, SessionSavedFileRecord[]>();
  if (sortMode === "time") {
    for (const item of sorted) {
      const bucket = getTimeBucket(item.savedAtMs, state.nowMs);
      const list = grouped.get(bucket) ?? [];
      list.push(item);
      grouped.set(bucket, list);
    }
  }

  const renderFileRow = (item: SessionSavedFileRecord): JSX.Element => {
    const cat = classifyFileCategory(item.fileName, item.isDirectory);
    return (
      <div className="gy-file-row" key={item.id}>
        <div className="gy-file-row-main">
          <span className="gy-file-row-icon">
            <Icon name={FILE_CATEGORY_ICON[cat]} size={20} />
          </span>
          <div className="gy-file-row-text">
            <div className="gy-file-row-name">{item.fileName}</div>
            <div className="gy-file-row-meta">
              <span className="gy-mono gy-tabular">{formatBytes(item.sizeBytes)}</span>
              <span>{item.sourceName}</span>
              <span className="gy-mono gy-tabular">{formatTimeShort(item.savedAtMs)}</span>
            </div>
          </div>
        </div>
        <div className="gy-file-row-actions">
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            onClick={() => void actions.revealSavedItem(item.finalPath)}
          >
            <Icon name="folder" size={14} />
            <span>打开所在文件夹</span>
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-link gy-btn-sm"
            onClick={() => {
              actions.dispatch({ type: "ADD_PENDING_SOURCES", paths: [item.finalPath] });
              actions.dispatch({ type: "SET_VIEW", view: "fanout" });
            }}
          >
            <span>转发</span>
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-link gy-btn-sm"
            onClick={() => void actions.copyText(item.finalPath, "已复制文件路径")}
          >
            <span>复制路径</span>
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            title="仅从列表移除，不删除磁盘文件"
            onClick={() => actions.dispatch({ type: "REMOVE_SESSION_SAVED_FILE", id: item.id })}
          >
            <span>移除记录</span>
          </button>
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
              查看和管理已保存到这台电脑的文件（仅展示本次运行中已完整保存的文件，重启后列表重新记录）。
            </p>
          </div>
        </header>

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
          <div className="gy-files-dir-actions gy-wrap">
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={receiveDir === null}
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
              onClick={() => void actions.pickReceiveDir()}
            >
              更改目录
            </button>
          </div>
        </section>

        <section className="gy-files-panel" aria-label="已保存文件列表">
          <div className="gy-files-filter-zone">
            <div className="gy-files-filter-top">
              <div className="gy-files-search-wrap">
                <span className="gy-files-search-icon">
                  <Icon name="search" size={15} />
                </span>
                <input
                  className="gy-input gy-files-search-input"
                  aria-label="搜索文件名或来源设备"
                  placeholder="搜索文件名或来源设备"
                  value={search}
                  onChange={(ev) => setSearch(ev.target.value)}
                />
              </div>
              <select
                className="gy-files-select"
                aria-label="按来源筛选"
                value={sourceFilter}
                onChange={(ev) => setSourceFilter(ev.target.value)}
              >
                <option value="all">全部来源</option>
                <option value="portal">手机传文件</option>
                {[...uniqueSources.entries()].map(([val, name]) => (
                  <option value={val} key={val}>
                    {name}
                  </option>
                ))}
              </select>
              <select
                className="gy-files-select"
                aria-label="排序方式"
                value={sortMode}
                onChange={(ev) => {
                  const v = ev.target.value;
                  setSortMode(v === "size" || v === "name" ? v : "time");
                }}
              >
                <option value="time">按时间</option>
                <option value="size">按大小</option>
                <option value="name">按名称</option>
              </select>
            </div>

            <div className="gy-files-cat-tabs" role="tablist" aria-label="文件分类">
              {FILE_CATEGORY_LABELS.map((cat) => (
                <button
                  type="button"
                  key={cat.id}
                  role="tab"
                  aria-selected={category === cat.id}
                  className={`gy-files-cat-btn ${category === cat.id ? "active" : ""}`}
                  onClick={() => setCategory(cat.id)}
                >
                  {cat.id !== "all" && (
                    <Icon name={FILE_CATEGORY_ICON[cat.id]} size={14} />
                  )}
                  <span>{cat.label}</span>
                </button>
              ))}
            </div>
          </div>

          {sorted.length === 0 ? (
            <div className="gy-files-empty">
              <Icon name="folder" size={24} />
              <span>
                {state.sessionSavedFiles.length === 0
                  ? "本次会话尚未完整保存任何文件"
                  : "没有符合当前筛选条件的文件"}
              </span>
              <span className="gy-muted-text">所有文件均直接保存在接收目录中，移除记录不会删除磁盘文件。</span>
            </div>
          ) : sortMode === "time" ? (
            TIME_BUCKET_ORDER.map((bucket) => {
              const items = grouped.get(bucket);
              if (items === undefined || items.length === 0) return null;
              return (
                <div key={bucket}>
                  <div className="gy-files-group-head">
                    <span>{bucket}</span>
                    <span className="gy-mono gy-tabular">{items.length}</span>
                  </div>
                  {items.map(renderFileRow)}
                </div>
              );
            })
          ) : (
            sorted.map(renderFileRow)
          )}
        </section>
      </div>
    </div>
  );
}
