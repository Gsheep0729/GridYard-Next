// SPDX-License-Identifier: MIT OR Apache-2.0
// View 1: Conversations (default landing screen) — 3-pane responsive shell with
// Scheme B dual sub-tabs (常用 / 附近), My Device trigger, bidirectional empty onboarding,
// and delegates timeline rendering to ConversationTimelinePane & inspector to DeviceInspector.

import { useEffect, useState } from "react";
import type { JSX } from "react";

import { decodeCard } from "../../shared/connect_card.js";
import { lanOrLoopbackIpSchema } from "../../shared/schemas.js";
import { EmptyGeoMark, QrCodeSvg, useImeSubmit } from "../components.js";
import { Icon } from "../icons.js";
import { isWindowForeground } from "../service_session.js";
import { getPeerDisplayLabel, inquiryBlock, pairingTarget } from "../state.js";
import type { DesktopState, PeerEntry } from "../state.js";
import { ConversationTimelinePane } from "../timeline/ConversationTimelinePane.js";
import { DeviceInspector } from "../timeline/DeviceInspector.js";
import { InquiryPreviewCard } from "../timeline/InquiryPreviewCard.js";
import {
  buildLocalConnectCard,
  partitionLanCandidates,
  sanitizeHostDisplayName,
} from "../timeline/timeline_model.js";
import type { ViewActions } from "./types.js";

const INQUIRY_FAILURE = {
  no_reply: "未收到回应，请核对地址或改用连接名片。",
  invalid_address: "地址无效，请输入对方的局域网地址。",
  rate_limited: "询问过于频繁，请稍后重试。",
  discovery_unavailable: "设备发现暂时不可用，请粘贴连接名片。",
};

const RESCAN_COOLDOWN_MS = 10_000;
const PRESENCE_COOLDOWN_MS = 5_000;

function presenceDotClass(peer: PeerEntry): string {
  if (peer.trustState === "MismatchLocked") return "gy-peer-dot gy-peer-dot-locked";
  if (peer.trustState === "Untrusted" || peer.trustState === "Pending") return "gy-peer-dot gy-peer-dot-unpaired";
  if (peer.tier === 2 || peer.tier === 3) return "gy-peer-dot gy-peer-dot-relay";
  if (peer.tier === 0 || peer.tier === 1 || peer.presence === "online") return "gy-peer-dot gy-peer-dot-online";
  return "gy-peer-dot";
}

function peerSubLine(peer: PeerEntry): string {
  if (peer.trustState === "MismatchLocked") return "身份不一致，已暂停";
  if (peer.trustState === "Pending") return "配对中";
  if (peer.trustState === "Revoked") return "已解除配对";
  if (peer.tier === 3) return "校内中继";
  if (peer.tier === 2) return "经中继";
  if (peer.tier === 0 || peer.tier === 1 || peer.presence === "online") return "在线";
  if (peer.presence === "recently_seen") return "最近可见";
  return peer.addresses[0] ?? "状态未知";
}

export function ConversationsView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [searchText, setSearchText] = useState("");
  const [addrInput, setAddrInput] = useState("");
  const [addrError, setAddrError] = useState<string | null>(null);
  const [showEmptyQr, setShowEmptyQr] = useState(false);

  const query = searchText.trim().toLowerCase();
  const offeringPeerIds = new Set<string>();
  for (const sid of state.transferOrder) {
    const rec = state.transfers[sid];
    if (rec !== undefined && rec.phase === "Offering" && rec.peerId !== null) {
      offeringPeerIds.add(rec.peerId);
    }
  }

  // Scheme B strict deduplication: each peerId belongs to exactly one bucket.
  const actionPeers: PeerEntry[] = [];
  const regularPeers: PeerEntry[] = [];
  const nearbyPeers: PeerEntry[] = [];
  for (const id of state.peerOrder) {
    const peer = state.peers[id];
    if (peer === undefined) continue;
    const label = getPeerDisplayLabel(peer, state.peers).toLowerCase();
    const addrMatch = peer.addresses.some((a) => a.toLowerCase().includes(query))
      || (peer.trustState === "Untrusted" && peer.directoryCandidate?.address.toLowerCase().includes(query));
    if (query.length > 0 && !label.includes(query) && !addrMatch) continue;
    const needsAction =
      peer.trustState === "MismatchLocked" ||
      peer.trustState === "Pending" ||
      offeringPeerIds.has(peer.peerId);
    if (needsAction) {
      actionPeers.push(peer);
    } else if (peer.trustState === "Trusted" || peer.trustState === "Revoked") {
      regularPeers.push(peer);
    } else {
      nearbyPeers.push(peer);
    }
  }
  const recentByPeer = new Map(state.recentConversations.map((c) => [c.peer_id, c]));
  regularPeers.sort((a, b) => {
    const aAct = BigInt(recentByPeer.get(a.peerId)?.last_activity_ms ?? 0);
    const bAct = BigInt(recentByPeer.get(b.peerId)?.last_activity_ms ?? 0);
    if (aAct !== bAct) return aAct > bAct ? -1 : 1;
    return b.lastSeenMs - a.lastSeenMs;
  });

  const selectedPeer =
    state.selectedPeerForChat !== null ? state.peers[state.selectedPeerForChat] ?? null : null;
  const viewedPeer = selectedPeer?.peerId;
  const { runCommand, loadPeerTimeline } = actions;
  useEffect(() => {
    if (viewedPeer && !state.isPreview && state.serviceStatus === "connected") {
      // Opening via the queue or returning to the tab also exposes the
      // timeline. Reconcile after marking, even if the view changes meanwhile.
      if (isWindowForeground()) void runCommand({ type: "mark_conversation_read", peer_id: viewedPeer }).then((ok) => {
        if (ok) return runCommand({ type: "list_recent_conversations", limit: 50 });
      });
      void loadPeerTimeline(viewedPeer, { append: false });
    }
  }, [viewedPeer, state.isPreview, state.serviceStatus, runCommand, loadPeerTimeline]);

  const unreadBadge = (id: string): JSX.Element | null => {
    const unread = state.unreadByPeer[id] ?? 0;
    return unread > 0 ? (
      <span className="gy-badge gy-badge-info gy-tabular" aria-label={'未读消息 ' + unread + ' 条'}>
        {unread > 99 ? "99+" : String(unread)}
      </span>
    ) : null;
  };
  const parts = partitionLanCandidates(state.hostEnv.lan_candidates);
  const localCard = buildLocalConnectCard(state);
  const rescanCooldownSec =
    state.lastRescanAtMs !== null
      ? Math.max(0, Math.ceil((RESCAN_COOLDOWN_MS - (state.nowMs - state.lastRescanAtMs)) / 1000))
      : 0;
  const presenceCooldownSec =
    state.lastPresenceRefreshAtMs !== null
      ? Math.max(0, Math.ceil((PRESENCE_COOLDOWN_MS - (state.nowMs - state.lastPresenceRefreshAtMs)) / 1000))
      : 0;

  const selectPeer = (peerId: string): void => {
    actions.dispatch({ type: "SELECT_CHAT_PEER", peerId });
  };

  const inquiryWait = inquiryBlock(state, addrInput);
  const handleLookupInput = (): void => {
    if (inquiryWait !== 0) return;
    const trimmed = addrInput.trim();
    if (trimmed.length === 0) {
      setAddrError("请输入对方 IP 地址或粘贴连接名片");
      return;
    }
    if (trimmed.toUpperCase().startsWith("GY1-")) {
      try {
        const decoded = decodeCard(trimmed);
        if (decoded.peer_id === state.deviceId) {
          setAddrError("这是本机的名片，请粘贴对方的名片。");
          return;
        }
        setAddrError(null);
        actions.dispatch({
          type: "SET_INQUIRY_PREVIEW",
          preview: {
            peerId: decoded.peer_id,
            deviceName: decoded.device_name || "未命名设备",
            addresses: decoded.addresses,
            tcpPort: decoded.tcp_port,
            source: "card",
          },
        });
        setAddrInput("");
      } catch {
        setAddrError("连接名片格式不正确或校验未通过，请重新复制");
      }
      return;
    }
    const parsedIp = lanOrLoopbackIpSchema.safeParse(trimmed);
    if (!parsedIp.success) {
      setAddrError("仅支持输入局域网 IP 地址或以 GY1- 开头的连接名片");
      return;
    }
    setAddrError(null);
    void actions.runCommand({ type: "inquire_peer", address: parsedIp.data });
  };

  const submitLookup = useImeSubmit(handleLookupInput);
  const renderFallbackInput = (inputId: string): JSX.Element => (
    <div className="gy-stack-sm">
      <div className="gy-row gy-lookup-row">
        <input
          id={inputId}
          className="gy-input gy-input-grow"
          placeholder="输入对方 IP 或粘贴连接名片"
          value={addrInput}
          aria-label="输入对方 IP 或粘贴连接名片"
          onChange={(ev) => {
            setAddrError(null);
            if (state.lastInquiryFailure) actions.dispatch({ type: "CLEAR_INQUIRY_FAILURE" });
            setAddrInput(ev.target.value);
          }}
          {...submitLookup}
        />
        <button type="button" className="gy-btn" onClick={handleLookupInput} disabled={inquiryWait !== 0}>
          {inquiryWait === "pending" ? "询问中" : inquiryWait === "waiting" ? "等待上次回应" :
            inquiryWait > 0 ? <span className="gy-mono gy-tabular">{inquiryWait} 秒后询问</span> :
              addrInput.trim().toUpperCase().startsWith("GY1-") ? "查看名片" : "询问"}
        </button>
      </div>
      {addrError !== null && <span className="gy-error-text">{addrError}</span>}
      {state.lastInquiryFailure !== null && (
        <span role="status" className="gy-muted-text">
          <span className="gy-mono">{state.lastInquiryFailure.address}</span> {INQUIRY_FAILURE[state.lastInquiryFailure.reason]}
        </span>
      )}
    </div>
  );

  const renderEmptyOnboarding = (): JSX.Element => (
    <div className="gy-empty-onboard-wrap">
      <div className="gy-empty-onboard-card">
        <div className="gy-empty-onboard-brand-row">
          <EmptyGeoMark variant="conversations" />
          <div className="gy-empty-onboard-head">
            <h1 className="gy-view-title">开始传文件</h1>
          </div>
        </div>
        <div className="gy-empty-onboard-grid">
          <section className="gy-onboard-col" aria-label="让对方找到我">
            <h2 className="gy-section-title">让对方找到我</h2>
            <p className="gy-muted-text">把本机局域网地址或连接名片发给对方。</p>
            {parts.recommended !== null ? (
              <div className="gy-addr-row">
                <span className="gy-mono gy-tabular">{parts.recommended.address}</span>
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  onClick={() => void actions.copyText(parts.recommended?.address ?? "", "已复制推荐地址")}
                >
                  复制
                </button>
              </div>
            ) : (
              <span className="gy-muted-text">暂未识别到推荐物理网卡 IP</span>
            )}
            <div className="gy-row">
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                disabled={localCard === null}
                onClick={() => {
                  if (localCard !== null) {
                    void actions.copyText(localCard, "已复制连接名片");
                  }
                }}
              >
                <Icon name="copy" size={14} />
                <span>复制我的名片</span>
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                disabled={localCard === null}
                onClick={() => setShowEmptyQr((prev) => !prev)}
              >
                <Icon name="qrcode" size={14} />
                <span>{showEmptyQr ? "收起二维码" : "查看二维码"}</span>
              </button>
            </div>
            {showEmptyQr && localCard !== null && (
              <div className="gy-qr-center">
                <QrCodeSvg text={localCard} alt="我的连接名片离线二维码" />
              </div>
            )}
          </section>

          <section className="gy-onboard-col" aria-label="主动添加对方">
            <h2 className="gy-section-title">主动添加对方</h2>
            <p className="gy-muted-text">输入对方屏幕上的 IP，或直接粘贴 GY1- 连接名片。</p>
            {renderFallbackInput("gy-onboard-addr")}
            <InquiryPreviewCard state={state} actions={actions} />
          </section>
        </div>
      </div>
    </div>
  );

  return (
    <div className={`gy-conversations-view${selectedPeer ? " gy-show-timeline" : state.inquiryPreview ? " gy-previewing" : state.conversationsTab === "known" && state.peerOrder.length === 0 ? " gy-begin" : ""}`}>
      <aside className="gy-peer-list-pane" aria-label="设备通讯录">
        <button
          type="button"
          className="gy-me-row"
          onClick={() => actions.dispatch({ type: "SET_MY_DEVICE_SHEET", open: true })}
        >
          <div className="gy-me-row-info">
            <div className="gy-me-row-name">{sanitizeHostDisplayName(state.hostEnv.device_name)}</div>
            <div className="gy-me-row-ip gy-mono gy-tabular">
              {parts.recommended?.address ?? "我的设备与名片"}
            </div>
          </div>
          <Icon name="chevron-right" size={15} />
        </button>

        <div className="gy-list-toolbar">
          <input
            className="gy-input gy-input-grow"
            aria-label="搜索设备"
            placeholder="搜索设备名或 IP"
            value={searchText}
            onChange={(ev) => setSearchText(ev.target.value)}
          />
        </div>

        <div className="gy-left-tab-bar" role="tablist" aria-label="设备分组">
          <div className="gy-left-segmented">
            <button
              type="button"
              role="tab"
              aria-selected={state.conversationsTab === "known"}
              className={`gy-left-segmented-btn ${state.conversationsTab === "known" ? "active" : ""}`}
              onClick={() => actions.dispatch({ type: "SET_CONVERSATIONS_TAB", tab: "known" })}
            >
              <span>常用</span>
              {actionPeers.length > 0 && (
                <span className="gy-tab-count gy-tabular">{actionPeers.length}</span>
              )}
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={state.conversationsTab === "nearby"}
              className={`gy-left-segmented-btn ${state.conversationsTab === "nearby" ? "active" : ""}`}
              onClick={() => actions.dispatch({ type: "SET_CONVERSATIONS_TAB", tab: "nearby" })}
            >
              <span>附近</span>
              {nearbyPeers.length > 0 && (
                <span className="gy-tab-count gy-tabular">{nearbyPeers.length}</span>
              )}
            </button>
          </div>
        </div>

        <div className="gy-peer-list-scroll">
          {state.conversationsTab === "known" ? (
            <>
              {actionPeers.length > 0 && (
                <section className="gy-peer-section" aria-label="需要处理">
                  <div className="gy-peer-section-head">需要处理</div>
                  {actionPeers.map((peer) => (
                    <button
                      type="button"
                      key={peer.peerId}
                      className={`gy-peer-item ${state.selectedPeerForChat === peer.peerId ? "selected" : ""}`}
                      onClick={() => selectPeer(peer.peerId)}
                    >
                      <span className={presenceDotClass(peer)} />
                      <span className="gy-peer-item-main">
                        <span className="gy-peer-item-top">
                          <span className="gy-peer-item-name">{getPeerDisplayLabel(peer, state.peers)}</span>
                          {unreadBadge(peer.peerId)}
                          <span className="gy-badge gy-badge-danger">
                            {peer.trustState === "MismatchLocked"
                              ? "已暂停"
                              : offeringPeerIds.has(peer.peerId)
                                ? "待接收"
                                : "配对中"}
                          </span>
                        </span>
                        <span className="gy-peer-item-sub">{peerSubLine(peer)}</span>
                      </span>
                    </button>
                  ))}
                </section>
              )}

              <section className="gy-peer-section" aria-label="常用设备">
                <div className="gy-row-between">
                  <div className="gy-peer-section-head">常用设备</div>
                  <button
                    type="button"
                    className="gy-btn gy-btn-ghost gy-btn-sm"
                    disabled={state.isPreview || presenceCooldownSec > 0}
                    onClick={() => void actions.refreshPresence()}
                  >
                    {presenceCooldownSec > 0 ? `刷新（${presenceCooldownSec}s）` : "刷新在线"}
                  </button>
                </div>
                {regularPeers.length === 0 && actionPeers.length === 0 ? (
                  <div className="gy-empty-list-state">
                    <span>还没有已配对设备，可在「附近」查找。</span>
                  </div>
                ) : (
                  regularPeers.map((peer) => {
                    const recent = recentByPeer.get(peer.peerId);
                    const subText =
                      recent !== undefined && recent.last_preview.length > 0
                        ? recent.last_preview
                        : peerSubLine(peer);
                    return (
                      <button
                        type="button"
                        key={peer.peerId}
                        className={`gy-peer-item ${state.selectedPeerForChat === peer.peerId ? "selected" : ""}`}
                        onClick={() => selectPeer(peer.peerId)}
                      >
                        <span className={presenceDotClass(peer)} />
                        <span className="gy-peer-item-main">
                          <span className="gy-peer-item-top">
                            <span className="gy-peer-item-name">{getPeerDisplayLabel(peer, state.peers)}</span>
                            {unreadBadge(peer.peerId)}
                            {(peer.tier === 2 || peer.tier === 3) && (
                              <span className="gy-badge gy-badge-relay">经中继</span>
                            )}
                          </span>
                          <span className="gy-peer-item-sub">{subText}</span>
                        </span>
                      </button>
                    );
                  })
                )}
              </section>
            </>
          ) : (
            <div className="gy-nearby-tab-wrap">
              <div className="gy-nearby-status-bar">
                <span>附近设备{state.discoveryListening === false && "（局域网发现未开启）"}</span>
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  disabled={state.isPreview || rescanCooldownSec > 0}
                  onClick={() => void actions.rescanPeers()}
                >
                  {rescanCooldownSec > 0 ? `重扫（${rescanCooldownSec}s）` : "重新扫描"}
                </button>
              </div>
              <div className="gy-nearby-list-items">
                {nearbyPeers.length === 0 ? (
                  <div className="gy-empty-list-state">
                    <span>还没找到其他设备，可重新扫描或输入对方的 IP。</span>
                  </div>
                ) : (
                  nearbyPeers.map((peer) => (
                    <div
                      key={peer.peerId}
                      className={`gy-peer-item ${state.selectedPeerForChat === peer.peerId ? "selected" : ""}`}
                    >
                      <span className={presenceDotClass(peer)} />
                      <button
                        type="button"
                        className="gy-peer-item-main gy-peer-item-btn"
                        onClick={() => actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: peer.peerId })}
                      >
                        <span className="gy-peer-item-name">{getPeerDisplayLabel(peer, state.peers)}</span>
                        <span className="gy-peer-item-sub gy-mono gy-tabular">
                          {peer.discoverySource === "directory" ? "同分区目录 " : "局域网发现 "}
                          {peer.addresses[0] ?? peer.directoryCandidate?.address ?? "未知地址"}
                        </span>
                      </button>
                      <button
                        type="button"
                        className="gy-btn gy-btn-sm"
                        disabled={state.trustStoreState === "corrupt_or_unreadable" || !pairingTarget(peer, state.nowMs)}
                        onClick={() => {
                          const target = pairingTarget(peer, Date.now());
                          if (target) void actions.runCommand({ type: "start_pairing", target }, "已发起配对请求");
                        }}
                      >
                        配对
                      </button>
                    </div>
                  ))
                )}
              </div>
              <div className="gy-nearby-fallback">
                <div className="gy-nearby-fallback-title">跨网段或没找到对方？</div>
                {renderFallbackInput("gy-nearby-addr")}
              </div>
            </div>
          )}
        </div>
      </aside>

      {selectedPeer !== null ? (
        <div className="gy-timeline-slot">
          {state.inquiryPreview !== null && (
            <div className="gy-inquiry-dock">
              <InquiryPreviewCard state={state} actions={actions} />
            </div>
          )}
          <ConversationTimelinePane
            key={selectedPeer.peerId + "/" + (selectedPeer.relayChat?.sessionId ?? "")}
            state={state} peer={selectedPeer} actions={actions}
          />
        </div>
      ) : (
        renderEmptyOnboarding()
      )}

      {selectedPeer !== null && state.inspectorOpen && (
        <DeviceInspector
          state={state}
          peer={selectedPeer}
          actions={actions}
          onClose={() => actions.dispatch({ type: "SET_INSPECTOR_OPEN", open: false })}
        />
      )}
    </div>
  );
}
