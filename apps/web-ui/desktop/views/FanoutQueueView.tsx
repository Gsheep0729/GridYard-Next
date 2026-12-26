// SPDX-License-Identifier: MIT OR Apache-2.0
// View 2: Fanout & Queue — 1-to-N batch sending (<= 10 paired devices, strict G11 gate)
// and global transfer queue split into 需要处理 / 进行中 / 已完成.

import { useState, type JSX } from "react";

import { formatBytes } from "../../shared/format.js";
import { canSelectFanoutPeer, getFanoutBlockReason } from "../../shared/trust_state_view.js";
import { EmptyGeoMark, ProgressBar } from "../components.js";
import { batchResult, groupPendingSources, makeBatchId, retryablePeers } from "../fanout.js";
import type { FanoutBatch } from "../fanout.js";
import { Icon } from "../icons.js";
import { computeTransferRate } from "../timeline/timeline_model.js";
import {
  formatErrorCopy,
  deliveryTarget,
  getPeerDisplayLabel,
  MAX_FANOUT_RECIPIENTS,
} from "../state.js";
import type { DesktopState, TransferRecord } from "../state.js";
import type { ViewActions } from "./types.js";

function phaseText(phase: TransferRecord["phase"]): string {
  switch (phase) {
    case "Offering":
      return "等待接收";
    case "Transferring":
      return "传输中";
    case "Verifying":
      return "校验中";
    case "PeerSaved":
      return "已完整保存";
    case "Interrupted":
      return "已中断";
    case "Failed":
      return "未完成";
    case "Cancelled":
      return "已取消";
    case "Rejected":
      return "已拒绝";
  }
}

// Cover double activation before React has committed the busy state.
const submitted = new WeakSet<DesktopState>();

function selectedGroup(groups: string[][], first?: string) {
  return groups.length === 1 ? groups[0] : groups.find((group) => group[0] === first);
}

export async function submitFanout(
  state: DesktopState, actions: ViewActions, retryId?: string, selectedSource?: string,
): Promise<void> {
  const trustReadable = state.trustStoreState === "healthy";
  if (state.fanoutSending || submitted.has(state) || !trustReadable) return;
  const previous = state.fanoutBatches.find((b) => b.id === retryId);
  if (retryId !== undefined && !previous) return;
  const selected = previous ? retryablePeers(state, previous) : state.fanoutSelectedPeerIds;
  const sources = previous?.sources ?? selectedGroup(groupPendingSources(state.pendingSources), selectedSource);
  if (!selected.length || !sources?.length) return;
  const peers = selected
    .map((id) => state.peers[id])
    .filter(
      (p): p is NonNullable<typeof p> =>
        p !== undefined && canSelectFanoutPeer(p.trustState, trustReadable),
    )
    .slice(0, MAX_FANOUT_RECIPIENTS);
  if (peers.length !== selected.length) return;
  const targets = peers.map(deliveryTarget);
  const firstTarget = targets[0];
  if (!previous && targets.length === 1 && firstTarget) {
    submitted.add(state);
    actions.dispatch({ type: "SET_FANOUT_SENDING", busy: true, sources });
    let ok = false;
    try {
      ok = await actions.runCommand(
        { type: "send_files", target: firstTarget, sources: [...sources] }, "已发起文件发送", "fanout");
    } finally {
      actions.dispatch({ type: "SET_FANOUT_SENDING", busy: false, sources, ok });
    }
    return;
  }

  let id: string;
  try {
    id = previous?.id ?? makeBatchId();
  } catch {
    actions.dispatch({ type: "PUSH_TOAST", id: "batch-start-failed", tone: "warning",
      message: "无法创建群发任务，文件仍在待发列表。请重试。" });
    return;
  }
  const batch: FanoutBatch = {
    id, sources: [...sources],
    recipients: previous?.recipients ?? peers.map((peer) => ({
      peerId: peer.peerId, label: getPeerDisplayLabel(peer, state.peers),
    })),
    results: previous?.results ?? {}, attempt: (previous?.attempt ?? 0) + 1, requested: [...selected],
    unconfirmed: previous?.awaitingReport
      ? [...previous.unconfirmed, previous.requested] : previous?.unconfirmed ?? [],
    awaitingReply: true, awaitingReport: true, deadline: state.nowMs + 120_000,
  };
  submitted.add(state);
  actions.dispatch({ type: "BEGIN_FANOUT_BATCH", batch });
  let unknown = false;
  const ok = await actions.runCommand(
    { type: "broadcast_files", targets, sources: [...sources], batch_id: id },
    undefined, "fanout", () => { unknown = true; });
  const accepted = unknown ? null : ok;
  actions.dispatch({ type: "FANOUT_ACK", id, attempt: batch.attempt, accepted });
}

function startFailure(code: string): string {
  switch (code) {
    case "TrustRequired": return "请先在「会话」中核对配对状态。";
    case "NoReachablePath":
    case "PeerDisconnected": return "未能连接设备，请检查对方是否在线。";
    case "UnsafePath": return "文件位置不可用，请重新选择文件。";
    case "PermissionDenied": return "没有访问权限，请检查文件和目录。";
    case "IoError": return "读写失败，请检查文件和设备连接。";
    case "ProtocolViolation": return "请求未通过检查，请核对文件和接收设备。";
    case "CodecError": return "无法读取发送信息，请重新选择文件。";
    default: return formatErrorCopy(code);
  }
}

function BatchReport({ batch, state, actions }: {
  readonly batch: FanoutBatch;
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const retryCount = retryablePeers(state, batch).length;
  const waiting = batch.deadline !== null;
  const unknown = (batch.awaitingReport && !waiting) || batch.unconfirmed.length > 0;
  return (
    <section className="gy-flat-panel gy-batch-report" aria-label="群发启动结果">
      <div className="gy-flat-panel-head">
        <h2 className="gy-section-title">群发启动结果</h2>
        <div className="gy-row gy-wrap">
          {retryCount > 0 && (
            <button type="button" className="gy-btn gy-btn-sm" disabled={state.fanoutSending}
              onClick={() => void submitFanout(state, actions, batch.id)}>
              仅重试未启动的 {retryCount} 台
            </button>
          )}
          {!waiting && (
            <button type="button" className="gy-btn gy-btn-link gy-btn-sm"
              onClick={() => actions.dispatch({ type: "DISMISS_FANOUT_BATCH", id: batch.id })}>
              移除本次结果
            </button>
          )}
        </div>
      </div>
      <details>
        <summary className="gy-batch-sources">
          {batch.sources.length} 项文件（{batch.sources[0]?.split(/[\\/]/).pop()}）
        </summary>
        {batch.sources.map((path) => <div key={path} className="gy-mono gy-tabular">{path}</div>)}
      </details>
      {unknown && <span className="gy-error-text" role="status">未收到完整结果，请先核对下方传输队列，避免重复发送。</span>}
      <div className="gy-flat-list" aria-live="polite">
        {batch.recipients.map(({ peerId, label }) => {
          const row = batchResult(batch, peerId);
          const peer = state.peers[peerId];
          const reason = peer ? getFanoutBlockReason(peer.trustState, state.trustStoreState === "healthy") : "设备暂不可用";
          return (
            <div className="gy-flat-row" key={peerId}>
              <span className="gy-row-title" title={label}>{label}</span>
              {!row ? <span className="gy-muted-text">{waiting && batch.requested.includes(peerId) ? "正在确认" : "启动状态未知"}</span>
                : row.started ? <span className="gy-muted-text">已启动</span>
                : <span className="gy-error-text">未启动，{reason ? reason + "，请先在「会话」中处理。" : startFailure(row.code)}</span>}
            </div>
          );
        })}
      </div>
    </section>
  );
}

export function FanoutQueueView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const trustReadable = state.trustStoreState === "healthy";
  const selectedCount = state.fanoutSelectedPeerIds.length;
  const sourceCount = state.pendingSources.length;
  const [selectedSource, setSelectedSource] = useState<string>();
  const groups = groupPendingSources(state.pendingSources);
  const selection = selectedGroup(groups, selectedSource);

  const peers = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is NonNullable<typeof p> => p !== undefined);
  const selectableCount = peers.filter((peer) => canSelectFanoutPeer(peer.trustState, trustReadable)).length;

  const actionQueue: TransferRecord[] = [];
  const activeQueue: TransferRecord[] = [];
  const finishedQueue: TransferRecord[] = [];

  for (const sid of state.transferOrder) {
    const rec = state.transfers[sid];
    if (rec === undefined) continue;
    if (rec.phase === "Offering" || rec.phase === "Interrupted" || rec.phase === "Failed") {
      actionQueue.push(rec);
    } else if (rec.phase === "Transferring" || rec.phase === "Verifying") {
      activeQueue.push(rec);
    } else {
      finishedQueue.push(rec);
    }
  }

  const renderQueueRow = (rec: TransferRecord): JSX.Element => {
    const rate =
      rec.phase === "Transferring" || rec.phase === "Verifying"
        ? computeTransferRate(rec, state.nowMs)
        : null;
    return (
    <div className="gy-flat-row" key={rec.sessionId}>
      <div className="gy-flat-row-main">
        <div className="gy-row-between">
          <span className="gy-row-title">{rec.rootName}</span>
          <span className="gy-muted-text gy-mono gy-tabular">
            {formatBytes(rec.totalBytes)}
          </span>
        </div>
        <div className="gy-row-meta">
          <span>{rec.direction === "send" ? "发送给" : "来自"} {rec.deviceName}</span>
          <span>{phaseText(rec.phase)}</span>
          {rate !== null && (
            <strong className="gy-mono gy-tabular gy-rate-percent">{rate.percentText}</strong>
          )}
        </div>
        {rate !== null && (
          <div className="gy-stack-sm">
            <ProgressBar ratio={rec.progressRatio} label={`${rec.rootName} 传输进度`} />
            <div className="gy-muted-text gy-mono gy-tabular gy-rate-meta">
              <span>{rate.speedText ?? "正在测速"}</span>
              <span>{rate.etaText ?? "剩余时间估算中"}</span>
            </div>
          </div>
        )}
        {rec.errorCode !== null && rec.phase === "Failed" && (
          <span className="gy-error-text">{formatErrorCopy(rec.errorCode)}</span>
        )}
      </div>
      <div className="gy-flat-row-actions">
        {rec.phase === "Offering" && (
          <>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => void actions.runCommand({ type: "accept_transfer", session_id: rec.sessionId }, "已开始接收")}
            >
              接收
            </button>
            <button
              type="button"
              className="gy-btn gy-btn-ghost gy-btn-sm"
              onClick={() => void actions.runCommand({ type: "reject_transfer", session_id: rec.sessionId, reason: null }, "已拒绝接收")}
            >
              拒绝
            </button>
          </>
        )}
        {rec.phase === "Interrupted" && rec.direction !== "send" && <span className="gy-muted-text">等待发送方继续传输</span>}
        {rec.phase === "Interrupted" && rec.direction === "send" && (
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            onClick={() => void actions.runCommand({ type: "resume_transfer", session_id: rec.sessionId }, "已请求继续传输")}
          >
            继续传输
          </button>
        )}
        {(rec.phase === "Transferring" || rec.phase === "Verifying") && (
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            onClick={() => void actions.runCommand({ type: "cancel_transfer", session_id: rec.sessionId, reason: null }, "已取消传输")}
          >
            取消
          </button>
        )}
      </div>
    </div>
    );
  };

  return (
    <div className="gy-page-scroll">
      <div className="gy-page-inner">
        <header className="gy-view-header gy-sticky-header">
          <div>
            <h1 className="gy-view-title">群发与队列</h1>
            <p className="gy-view-subtitle">最多同时选择 {MAX_FANOUT_RECIPIENTS} 台已配对设备批量发送。</p>
          </div>
          <button
            type="button"
            className="gy-btn gy-btn-primary"
            disabled={state.fanoutSending || selectedCount === 0 || !selection || !trustReadable}
            onClick={() => {
              setSelectedSource(undefined);
              void submitFanout(state, actions, undefined, selectedSource);
            }}
          >
            <Icon name="send" size={14} />
            <span>{state.fanoutSending ? "正在发起传输" : `发送给 ${selectedCount} 台设备`}</span>
          </button>
        </header>

        {state.fanoutBatches.map((batch) => <BatchReport key={batch.id} batch={batch} state={state} actions={actions} />)}

        <section className="gy-flat-panel" aria-label="待发文件">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">待发文件（{sourceCount}）</h2>
            <div className="gy-row">
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                onClick={() => void actions.pickFilesAndQueue()}
              >
                <Icon name="paperclip" size={14} />
                <span>添加文件</span>
              </button>
              {sourceCount > 0 && (
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  disabled={state.fanoutSending}
                  onClick={() => actions.dispatch({ type: "CLEAR_PENDING_SOURCES" })}
                >
                  清空
                </button>
              )}
            </div>
          </div>
          {sourceCount === 0 ? (
            <div className="gy-empty-inline gy-empty-inline-geo">
              <EmptyGeoMark variant="fanout" compact />
              <span>暂未选择文件，可点击「添加文件」或直接拖入窗口。</span>
            </div>
          ) : (
            <>
              {groups.length > 1 && (
                <p className="gy-muted-text">文件需要分批发送。请选择本次发送的一组，其余文件会保留在待发列表。</p>
              )}
              {groups.map((group, index) => (
                <div key={group[0]} className="gy-flat-list">
                  {groups.length > 1 && (
                    <label className="gy-checkbox-row">
                      <input type="radio" name="source-group" checked={selection === group}
                        disabled={state.fanoutSending} onChange={() => setSelectedSource(group[0])} />
                      第 {index + 1} 组（{group.length} 项）
                    </label>
                  )}
                  {group.map((src) => (
                    <div className="gy-flat-row" key={src}>
                      <span className="gy-mono gy-path-text" title={src}>{src}</span>
                      <button
                        type="button"
                        className="gy-btn gy-btn-ghost gy-btn-sm"
                        disabled={state.fanoutSending}
                        onClick={() => actions.dispatch({ type: "REMOVE_PENDING_SOURCE", path: src })}
                      >
                        移除
                      </button>
                    </div>
                  ))}
                </div>
              ))}
            </>
          )}
        </section>

        <section className="gy-flat-panel" aria-label="选择接收设备">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">
              接收设备（<span className="gy-tabular">{selectedCount} / {MAX_FANOUT_RECIPIENTS}</span>）
            </h2>
            <div className="gy-row">
              {selectableCount > 0 && (
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  onClick={() => actions.dispatch({ type: "SELECT_FIRST_TEN_FANOUT" })}
                >
                  {selectableCount > MAX_FANOUT_RECIPIENTS
                    ? `全选前 ${MAX_FANOUT_RECIPIENTS} 台`
                    : `全选 ${selectableCount} 台`}
                </button>
              )}
              {selectedCount > 0 && (
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  onClick={() => actions.dispatch({ type: "CLEAR_FANOUT" })}
                >
                  清空选择
                </button>
              )}
            </div>
          </div>
          {peers.length === 0 ? (
            <div className="gy-empty-inline gy-empty-inline-geo">
              <EmptyGeoMark variant="fanout" compact />
              <span>暂无设备，请先前往「会话」查找并配对。</span>
            </div>
          ) : (
            <div className="gy-flat-list">
              {peers.map((peer) => {
                const selectable = canSelectFanoutPeer(peer.trustState, trustReadable);
                const blockReason = getFanoutBlockReason(peer.trustState, trustReadable);
                const checked = state.fanoutSelectedPeerIds.includes(peer.peerId);
                return (
                  <div
                    className={`gy-flat-row${selectable ? "" : " gy-flat-row-disabled"}`}
                    key={peer.peerId}
                  >
                    <label className="gy-checkbox-row gy-checkbox-grow">
                      <input
                        type="checkbox"
                        checked={checked}
                        disabled={!selectable}
                        onChange={() =>
                          actions.dispatch({ type: "TOGGLE_FANOUT_PEER", peerId: peer.peerId })
                        }
                      />
                      <span
                        className={`gy-row-title${selectable ? "" : " gy-flat-row-disabled-title"}`}
                      >
                        {getPeerDisplayLabel(peer, state.peers)}
                      </span>
                      {blockReason !== null && (
                        <span className="gy-muted-text">{blockReason}</span>
                      )}
                    </label>
                    {!selectable && (
                      <button
                        type="button"
                        className="gy-btn gy-btn-sm gy-btn-link"
                        onClick={() => {
                          actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: peer.peerId });
                          actions.dispatch({ type: "SET_VIEW", view: "conversations" });
                        }}
                      >
                        {peer.trustState === "MismatchLocked" ? "查看原因" : "去配对"}
                      </button>
                    )}
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {actionQueue.length > 0 && (
          <section className="gy-flat-panel" aria-label="需要处理">
            <div className="gy-flat-panel-head">
              <h2 className="gy-section-title">需要处理（{actionQueue.length}）</h2>
            </div>
            <div className="gy-flat-list">{actionQueue.map(renderQueueRow)}</div>
          </section>
        )}

        <section className="gy-flat-panel" aria-label="进行中">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">进行中（{activeQueue.length}）</h2>
          </div>
          {activeQueue.length === 0 ? (
            <div className="gy-empty-inline">当前没有进行中的传输任务。</div>
          ) : (
            <div className="gy-flat-list">{activeQueue.map(renderQueueRow)}</div>
          )}
        </section>

        <section className="gy-flat-panel" aria-label="已完成">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">已完成（{finishedQueue.length}）</h2>
            {finishedQueue.length > 0 && (
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                onClick={() => actions.dispatch({ type: "CLEAR_FINISHED_TRANSFERS" })}
              >
                清除已完成记录（不删磁盘文件）
              </button>
            )}
          </div>
          {finishedQueue.length === 0 ? (
            <div className="gy-empty-inline">暂无已完成记录。</div>
          ) : (
            <div className="gy-flat-list">{finishedQueue.map(renderQueueRow)}</div>
          )}
        </section>
      </div>
    </div>
  );
}
