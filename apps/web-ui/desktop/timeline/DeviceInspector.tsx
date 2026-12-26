// SPDX-License-Identifier: MIT OR Apache-2.0
// Collapsible 320px right device inspector: alias editing (set_peer_alias),
// default-collapsed 64-hex fingerprint, connection diagnostics (facts vs unknowns),
// and inline trust revoke confirmation (zero nested modals).

import { useEffect, useState } from "react";
import type { JSX } from "react";

import { getConnTierMeta } from "../../shared/conn_tier_badge.js";
import { peerAliasInputSchema } from "../../shared/schemas.js";
import { getTrustStatePresentation } from "../../shared/trust_state_view.js";
import { FingerprintDisclosure } from "../components.js";
import { Icon } from "../icons.js";
import { getPeerDisplayName, pairingTarget, peerToDtoTarget } from "../state.js";
import { humanizeDiagnosticFact, humanizeDiagnosticUnknown } from "./timeline_model.js";
import type { DesktopState, PeerEntry } from "../state.js";
import type { ViewActions } from "../views/types.js";

function presenceLabel(peer: PeerEntry): string {
  if (peer.tier !== null && peer.tier !== 4) {
    return "在线";
  }
  switch (peer.presence) {
    case "online":
      return "在线";
    case "recently_seen":
      return "最近可见";
    default:
      return "未知";
  }
}

export function DeviceInspector({
  state,
  peer,
  actions,
  onClose,
}: {
  readonly state: DesktopState;
  readonly peer: PeerEntry;
  readonly actions: ViewActions;
  readonly onClose: () => void;
}): JSX.Element {
  const [aliasDraft, setAliasDraft] = useState(peer.alias ?? "");
  const [aliasError, setAliasError] = useState<string | null>(null);
  const [confirmingRevoke, setConfirmingRevoke] = useState(false);

  useEffect(() => {
    setAliasDraft(peer.alias ?? "");
    setAliasError(null);
    setConfirmingRevoke(false);
  }, [peer.peerId, peer.alias]);

  const trustMeta = getTrustStatePresentation(peer.trustState);
  const displayName = getPeerDisplayName(state, peer.peerId);
  const tierLabel = peer.tier === null ? "尚未连接" : getConnTierMeta(peer.tier).label;

  const handleSaveAlias = (): void => {
    const trimmed = aliasDraft.trim();
    if (trimmed.length > 0) {
      const parsed = peerAliasInputSchema.safeParse(trimmed);
      if (!parsed.success) {
        setAliasError("备注须在 64 字节以内，且不能包含控制字符");
        return;
      }
    }
    setAliasError(null);
    void actions.runCommand(
      { type: "set_peer_alias", peer_id: peer.peerId, alias: trimmed.length > 0 ? trimmed : null },
      trimmed.length > 0 ? "已更新设备备注" : "已清除设备备注",
    );
  };

  const handleCopyDiag = (): void => {
    if (state.diagnosticReport === null) {
      return;
    }
    void actions.copyText(
      JSON.stringify(state.diagnosticReport, null, 2),
      "已复制排查信息",
    );
  };

  return (
    <aside className="gy-inspector-pane" aria-label="设备详情">
      <div className="gy-inspector-head">
        <span className="gy-inspector-title">设备详情</span>
        <button
          type="button"
          className="gy-btn gy-btn-ghost gy-btn-sm"
          aria-label="收起设备详情"
          onClick={onClose}
        >
          <Icon name="x" size={15} />
        </button>
      </div>

      <div className="gy-inspector-scroll">
        <section className="gy-inspector-section">
          <div className="gy-inspector-device-name">{displayName}</div>
          <div className="gy-kv-row">
            <span className="gy-label">配对状态</span>
            <span>{trustMeta.badgeLabel}</span>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">在线状态</span>
            <span>{presenceLabel(peer)}</span>
          </div>
          {peer.discoverySource === "directory" && (
            <div className="gy-kv-row">
              <span className="gy-label">发现方式</span>
              <span>同分区目录</span>
            </div>
          )}
          <div className="gy-kv-row">
            <span className="gy-label">当前路径</span>
            <span>{tierLabel}</span>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">端口</span>
            <span className="gy-mono gy-tabular">
              {peer.tcpPort > 0 ? String(peer.tcpPort) : "未知"}
            </span>
          </div>
          {peer.addresses.length > 0 && (
            <div className="gy-stack-sm">
              <span className="gy-label">已知地址</span>
              {peer.addresses.map((addr) => (
                <span className="gy-mono gy-tabular gy-inspector-addr" key={addr}>
                  {addr}
                </span>
              ))}
            </div>
          )}
        </section>

        <section className="gy-inspector-section">
          <label className="gy-label" htmlFor="gy-inspector-alias">
            备注名（留空时显示对方设备名）
          </label>
          <div className="gy-row">
            <input
              id="gy-inspector-alias"
              className="gy-input gy-input-grow"
              placeholder={peer.deviceName || "输入好记的名字"}
              value={aliasDraft}
              onChange={(ev) => setAliasDraft(ev.target.value)}
            />
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview}
              onClick={handleSaveAlias}
            >
              保存
            </button>
          </div>
          {aliasError !== null && <span className="gy-error-text">{aliasError}</span>}
        </section>

        <section className="gy-inspector-section">
          <FingerprintDisclosure
            hex={peer.peerId}
            title="对方完整 64 位设备指纹"
            defaultExpanded={false}
            onCopy={(val) => void actions.copyText(val, "已复制完整设备指纹")}
          />
        </section>

        <section className="gy-inspector-section">
          <div className="gy-row-between">
            <span className="gy-label">连接排查</span>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.diagnosticPendingPeerId !== null || peer.addresses.length === 0 || peer.tcpPort <= 0}
              onClick={() =>
                void actions.runCommand(
                  { type: "probe", target: peerToDtoTarget(peer) },
                  "已发起连接排查",
                )
              }
            >
              <Icon name="diag" size={14} />
              <span>{state.diagnosticPendingPeerId === peer.peerId ? "正在排查" : "运行排查"}</span>
            </button>
          </div>
          {state.diagnosticReport === null ? (
            <span className="gy-muted-text">尚未运行排查；只列出实际测到的结果，不猜原因。</span>
          ) : (
            <div className="gy-stack-sm">
              <div className="gy-label">测到的连接情况（{state.diagnosticReport.observedFacts.length}）</div>
              {state.diagnosticReport.observedFacts.length === 0 ? (
                <span className="gy-muted-text">无</span>
              ) : (
                <ul className="gy-plain-list">
                  {state.diagnosticReport.observedFacts.slice(0, 4).map((fact, idx) => (
                    <li key={idx} className="gy-mono gy-tabular">
                      {humanizeDiagnosticFact(fact.outcome)}（{Math.round(fact.elapsedMs)}ms）
                    </li>
                  ))}
                </ul>
              )}
              <div className="gy-label">暂时测不出来的部分（{state.diagnosticReport.unknownItems.length}）</div>
              {state.diagnosticReport.unknownItems.length === 0 ? (
                <span className="gy-muted-text">无</span>
              ) : (
                <ul className="gy-plain-list">
                  {state.diagnosticReport.unknownItems.slice(0, 4).map((u, idx) => (
                    <li key={idx}>{humanizeDiagnosticUnknown(u)}</li>
                  ))}
                </ul>
              )}
              <button type="button" className="gy-btn gy-btn-ghost gy-btn-sm" onClick={handleCopyDiag}>
                <Icon name="copy" size={14} />
                <span>复制排查信息</span>
              </button>
            </div>
          )}
        </section>

        <section className="gy-inspector-section">
          {peer.trustState === "MismatchLocked" && (
            <button
              type="button"
              className="gy-btn gy-btn-danger"
              onClick={() =>
                actions.dispatch({ type: "SET_MISMATCH_REVOKE_PEER", peerId: peer.peerId })
              }
            >
              对比指纹并解除锁定
            </button>
          )}
          {peer.trustState === "Trusted" && !confirmingRevoke && (
            <button
              type="button"
              className="gy-btn gy-btn-ghost"
              onClick={() => setConfirmingRevoke(true)}
            >
              解除配对
            </button>
          )}
          {peer.trustState === "Trusted" && confirmingRevoke && (
            <div className="gy-stack-sm">
              <span className="gy-muted-text">解除后如需再次互传，须重新核对配对码。</span>
              <div className="gy-row">
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  onClick={() => setConfirmingRevoke(false)}
                >
                  取消
                </button>
                <button
                  type="button"
                  className="gy-btn gy-btn-danger gy-btn-sm"
                  onClick={() => {
                    setConfirmingRevoke(false);
                    void actions.runCommand({ type: "revoke_trust", peer_id: peer.peerId }, "已解除配对");
                  }}
                >
                  确认解除配对
                </button>
              </div>
            </div>
          )}
          {(peer.trustState === "Untrusted" || peer.trustState === "Revoked") && (
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.trustStoreState === "corrupt_or_unreadable" || !pairingTarget(peer, state.nowMs)}
              onClick={() => {
                const target = pairingTarget(peer, Date.now());
                if (target) void actions.runCommand({ type: "start_pairing", target }, "已发起配对请求");
              }}
            >
              {peer.trustState === "Revoked" ? "重新配对" : "发起配对"}
            </button>
          )}
        </section>
      </div>
    </aside>
  );
}
