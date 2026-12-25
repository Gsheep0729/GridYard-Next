// SPDX-License-Identifier: MIT OR Apache-2.0
// Unified single-peer conversation timeline pane: chat + transfer + system events,
// offline on-demand send probing (never locks Send button), relay chat block preserving draft,
// unsupported-FS honest banner, and 4-layer IME guard.

import { useRef } from "react";
import type { JSX, KeyboardEvent } from "react";

import { isChatAllowedForTier } from "../../shared/conn_tier_badge.js";
import { formatBytes } from "../../shared/format.js";
import {
  createImeGuardState,
  handleCompositionEnd,
  handleCompositionStart,
  shouldSubmitOnKeydown,
} from "../../shared/ime_guard.js";
import { ProgressBar, TierBadge, TrustBadge } from "../components.js";
import { Icon } from "../icons.js";
import { deliveryErrorCopy, getPeerDisplayName, peerToDtoTarget } from "../state.js";
import type { DesktopState, PeerEntry, TransferRecord } from "../state.js";
import type { ViewActions } from "../views/types.js";
import { buildPeerTimeline, formatTimeShort } from "./timeline_model.js";

function transferPhaseText(rec: TransferRecord): string {
  switch (rec.phase) {
    case "Offering":
      return "等待接收";
    case "Transferring":
      return "传输中";
    case "Verifying":
      return "校验中";
    case "PeerSaved":
      return rec.direction === "send" ? "对方已完整保存" : "已完整保存";
    case "Interrupted":
      return "已中断";
    case "Failed":
      return "未完成";
    case "Rejected":
      return "已拒绝";
    case "Cancelled":
      return "已取消";
  }
}

export function ConversationTimelinePane({
  state,
  peer,
  actions,
}: {
  readonly state: DesktopState;
  readonly peer: PeerEntry;
  readonly actions: ViewActions;
}): JSX.Element {
  const imeRef = useRef(createImeGuardState());

  const messages = state.chatMessagesByPeer[peer.peerId] ?? [];
  const systemEvents = state.systemEventsByPeer[peer.peerId] ?? [];
  const timeline = buildPeerTimeline(
    peer.peerId,
    messages,
    state.transfers,
    state.transferOrder,
    systemEvents,
  );
  const draft = state.chatDraftsByPeer[peer.peerId] ?? "";
  const isRelay = peer.tier === 2 || peer.tier === 3;
  const isLocked = peer.trustState === "MismatchLocked";
  const isCorrupt = state.trustStoreState === "corrupt_or_unreadable";
  const isPaired = peer.trustState === "Trusted";
  const failedFiles = state.failedFilesByPeer[peer.peerId] ?? [];
  const unsupportedFs = state.persistentError?.code === "DiskPublishUnsupportedFs";
  const chatBlockedByRelay = isRelay && !isChatAllowedForTier(peer.tier);

  const submitChat = (): void => {
    if (isLocked || isCorrupt || chatBlockedByRelay || !isPaired) return;
    const body = draft.trim();
    if (body.length === 0) return;
    void actions.sendChatWithOnDemandProbe(peer, body);
  };

  return (
    <div className="gy-timeline-pane">
      <header className="gy-timeline-header">
        <div className="gy-timeline-header-left">
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm gy-back-btn"
            aria-label="返回设备列表"
            onClick={() => actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: null })}
          >
            <Icon name="arrow-left" size={16} />
          </button>
          <div className="gy-timeline-title-wrap">
            <div className="gy-timeline-title">
              <span>{getPeerDisplayName(state, peer.peerId)}</span>
              <TierBadge tier={peer.tier} />
              {peer.trustState !== "Trusted" && <TrustBadge state={peer.trustState} />}
            </div>
            <div className="gy-timeline-meta gy-mono gy-tabular">
              {peer.addresses[0] ?? "未知地址"}
            </div>
          </div>
        </div>
        <div className="gy-timeline-header-right">
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={isLocked || isCorrupt}
            onClick={() => void actions.pickFilesForPeer(peer)}
          >
            <Icon name="upload" size={14} />
            <span>发文件</span>
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            aria-label="切换设备详情"
            aria-expanded={state.inspectorOpen}
            onClick={() => actions.dispatch({ type: "SET_INSPECTOR_OPEN", open: !state.inspectorOpen })}
          >
            <Icon name="sidebar-right" size={16} />
          </button>
        </div>
      </header>

      {isLocked && (
        <div className="gy-notice-bar gy-notice-danger" role="alert">
          <span>对方身份与上次配对不一致，已断开并暂停互传。</span>
          <button
            type="button"
            className="gy-btn gy-btn-danger gy-btn-sm"
            onClick={() => actions.dispatch({ type: "SET_MISMATCH_REVOKE_PEER", peerId: peer.peerId })}
          >
            对比指纹并解除锁定
          </button>
        </div>
      )}

      {unsupportedFs && (
        <div className="gy-notice-bar gy-notice-danger" role="alert">
          <span>{state.persistentError?.detail}</span>
          <button type="button" className="gy-btn gy-btn-sm" disabled={state.portal.running} title={state.portal.running ? "请先关闭手机传文件" : undefined} onClick={() => void actions.pickReceiveDir()}>
            换一个接收文件夹
          </button>
        </div>
      )}

      {failedFiles.length > 0 && (
        <div className="gy-notice-bar gy-notice-warning gy-wrap" role="status">
          <span>{failedFiles.length} 项文件未发送。</span>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={isCorrupt || !isPaired}
            onClick={() => void actions.stageOrSendFilesToPeer(peer, failedFiles)}
          >
            重试发送
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            onClick={() => actions.dispatch({ type: "FILE_SEND_RESULT", peerId: peer.peerId, paths: failedFiles, ok: true })}
          >
            移除待发项
          </button>
        </div>
      )}

      <div className="gy-timeline-stream">
        {state.historyDegradedNotice !== null && (
          <div className="gy-tl-system gy-tl-system-warning" role="status">
            {state.historyDegradedNotice.message}
          </div>
        )}
        {state.peerTimelineCursorByPeer[peer.peerId]?.hasMore === true && (
          <div className="gy-tl-system">
            <button
              type="button"
              className="gy-btn gy-btn-ghost gy-btn-sm"
              disabled={state.peerTimelineCursorByPeer[peer.peerId]?.loading === true}
              onClick={() => void actions.loadPeerTimeline(peer.peerId, { append: true })}
            >
              {state.peerTimelineCursorByPeer[peer.peerId]?.loading === true
                ? "正在加载更早记录"
                : "加载更早记录"}
            </button>
          </div>
        )}
        {timeline.length === 0 ? (
          <div className="gy-empty-stream">
            <span>
              {isPaired
                ? "还没有聊天或文件记录，可直接发送消息或拖入文件。"
                : "拖入文件或点击上方「发文件」，将在核对配对码后自动发送。"}
            </span>
          </div>
        ) : (
          timeline.map((item) => {
            if (item.kind === "system") {
              return (
                <div className={`gy-tl-system gy-tl-system-${item.event.tone}`} key={item.id}>
                  {item.event.text}
                </div>
              );
            }
            if (item.kind === "chat") {
              const msg = item.entry;
              const statusText =
                msg.status === "sending"
                  ? "发送中"
                  : msg.status === "sent"
                    ? "已发送"
                    : msg.status === "delivered" || msg.status === "duplicate"
                      ? "已送达"
                      : msg.status === "failed"
                        ? msg.statusNote ?? "未发送"
                        : "";
              return (
                <div
                  className={`gy-tl-row ${msg.direction === "out" ? "gy-tl-out" : "gy-tl-in"}`}
                  key={item.id}
                >
                  <div className="gy-tl-bubble">{msg.body}</div>
                  <div className="gy-tl-meta gy-mono gy-tabular">
                    <span>{formatTimeShort(item.timestampMs)}</span>
                    {statusText.length > 0 && <span>{statusText}</span>}
                    {msg.status === "failed" && msg.direction === "out" && !chatBlockedByRelay && isPaired && !isCorrupt && (
                      <button
                        type="button"
                        className="gy-btn gy-btn-link gy-btn-sm"
                        onClick={() => void actions.sendChatWithOnDemandProbe(peer, msg.body, msg.correlationId ?? msg.msgId)}
                      >
                        重试
                      </button>
                    )}
                  </div>
                </div>
              );
            }
            const rec = item.record;
            return (
              <div className={`gy-tl-row ${rec.direction === "send" ? "gy-tl-out" : "gy-tl-in"}`} key={item.id}>
                <div className="gy-transfer-card">
                  <div className="gy-row-between">
                    <span className="gy-transfer-name">{rec.rootName}</span>
                    <span className="gy-muted-text gy-mono gy-tabular">{formatBytes(rec.totalBytes)}</span>
                  </div>
                  <div className="gy-row-between">
                    <span className="gy-muted-text">{transferPhaseText(rec)}</span>
                    <span className="gy-muted-text gy-mono gy-tabular">{formatTimeShort(item.timestampMs)}</span>
                  </div>
                  {(rec.phase === "Transferring" || rec.phase === "Verifying") && (
                    <ProgressBar ratio={rec.progressRatio} label={`${rec.rootName} 进度`} />
                  )}
                  {rec.errorCode !== null && rec.phase === "Failed" && (
                    <span className="gy-error-text">{deliveryErrorCopy(rec.errorCode, "conversations")}</span>
                  )}
                  {rec.phase === "Offering" && (
                    <div className="gy-row">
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
                      <button
                        type="button"
                        className="gy-btn gy-btn-ghost gy-btn-sm"
                        disabled={state.portal.running}
                        title={state.portal.running ? "请先关闭手机传文件" : undefined}
                        onClick={() => void actions.pickReceiveDir()}
                      >
                        改保存位置
                      </button>
                    </div>
                  )}
                  {rec.phase === "Interrupted" && rec.direction !== "send" && (
                    <span className="gy-muted-text">等待发送方继续传输</span>
                  )}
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
                      className="gy-btn gy-btn-ghost gy-btn-sm"
                      onClick={() => void actions.runCommand({ type: "cancel_transfer", session_id: rec.sessionId, reason: null }, "已取消传输")}
                    >
                      取消
                    </button>
                  )}
                </div>
              </div>
            );
          })
        )}
      </div>

      <footer className="gy-composer">
        {isLocked || isCorrupt ? (
          <div className="gy-muted-text">当前状态已暂停收发，请先处理上方提示。</div>
        ) : chatBlockedByRelay ? (
          <div className="gy-relay-bar" role="status">
            <div className="gy-stack-sm">
              <span>经中继连接仅支持传文件，草稿已保留</span>
              {draft.trim().length > 0 && (
                <span className="gy-muted-text">已保留草稿：{draft}</span>
              )}
            </div>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => void actions.pickFilesForPeer(peer)}
            >
              发送文件
            </button>
          </div>
        ) : !isPaired ? (
          <div className="gy-row-between">
            <span className="gy-muted-text">尚未配对，可点右侧发起配对，或直接拖入文件待发。</span>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={peer.addresses.length === 0 || peer.tcpPort <= 0}
              onClick={() => void actions.runCommand({ type: "start_pairing", target: peerToDtoTarget(peer) }, "已发起配对请求")}
            >
              {peer.trustState === "Revoked" ? "重新配对" : "配对"}
            </button>
          </div>
        ) : (
          <div className="gy-composer-row">
            <input
              className="gy-input gy-input-grow"
              aria-label="输入消息"
              placeholder="输入消息（离线时点击发送会自动探测）"
              value={draft}
              onChange={(ev) => actions.dispatch({ type: "SET_CHAT_DRAFT", peerId: peer.peerId, draft: ev.target.value })}
              onCompositionStart={() => {
                imeRef.current = handleCompositionStart(imeRef.current);
              }}
              onCompositionEnd={() => {
                imeRef.current = handleCompositionEnd(imeRef.current, Date.now());
              }}
              onKeyDown={(ev: KeyboardEvent<HTMLInputElement>) => {
                if (
                  shouldSubmitOnKeydown(
                    imeRef.current,
                    {
                      key: ev.key,
                      shiftKey: ev.shiftKey,
                      isComposing: ev.nativeEvent.isComposing,
                      keyCode: ev.keyCode,
                    },
                    Date.now(),
                  )
                ) {
                  ev.preventDefault();
                  submitChat();
                }
              }}
            />
            <button
              type="button"
              className="gy-btn gy-btn-primary"
              onClick={submitChat}
            >
              <Icon name="send" size={14} />
              <span>发送</span>
            </button>
          </div>
        )}
      </footer>
    </div>
  );
}
