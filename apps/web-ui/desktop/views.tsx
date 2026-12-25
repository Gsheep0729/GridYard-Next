// SPDX-License-Identifier: MIT OR Apache-2.0
// All 6 desktop views:
//   1. PeersView    (发现与信任: LAN peers, manual IP+port, SAS, 4-state fail-closed, relay host)
//   2. TransfersView (传输与群发: native paths only, 12-select-10 fanout, 4-phase ACK, partial failure)
//   3. ChatView     (直连聊天: DEC-016 relay hard-block + draft preservation, 4-layer IME guard)
//   4. PortalView   (局域网门户: HTTPS URLs, 64-hex fingerprint, PIN, 60s lock, compat HTTP)
//   5. BackupView   (备份与偏好: zero-secret guarantee, closed preference keys, manifest summary)
//   6. SettingsView (设置与诊断: material/theme/motion, DMABUF, compat publish, R3 facts vs unknowns)

import { useEffect, useRef, useState } from "react";
import type { JSX, KeyboardEvent } from "react";

import { getConnTierMeta } from "../shared/conn_tier_badge.js";
import {
  formatBytes,
  formatCountdownMs,
  safeTimestampLabel,
  shortPeerId,
} from "../shared/format.js";
import {
  createImeGuardState,
  handleCompositionEnd,
  handleCompositionStart,
  shouldSubmitOnKeydown,
} from "../shared/ime_guard.js";
import type { ImeGuardState } from "../shared/ime_guard.js";
import { PIN_LOCK_DURATION_MS } from "../shared/pin_input.js";
import {
  CLOSED_PREFERENCE_KEYS,
  COMPAT_HTTP_MAX_MS,
  hex32Schema,
  hex64Schema,
  isIpLiteral,
  isIpPortLiteral,
  isSafeAbsolutePath,
} from "../shared/schemas.js";
import type { CoreCommand, DtoTarget } from "../shared/schemas.js";
import {
  canSelectFanoutPeer,
  canTransitionToTrusted,
  getFanoutBlockReason,
} from "../shared/trust_state_view.js";

import {
  FingerprintGrid,
  ProgressBar,
  TierBadge,
  TrustBadge,
} from "./components.js";
import { Icon } from "./icons.js";
import {
  connTierEnumToNumber,
  formatErrorCopy,
  MAX_FANOUT_RECIPIENTS,
  parseMsString,
  peerToDtoTarget,
} from "./state.js";
import type {
  DesktopAction,
  DesktopState,
  MaterialMode,
  PeerEntry,
  ReducedMotionPreference,
  ThemePreference,
  TransferPhase,
} from "./state.js";

export interface ViewActions {
  readonly runCommand: (cmd: CoreCommand, okToast?: string) => Promise<boolean>;
  readonly pickFilesAndQueue: () => Promise<void>;
  readonly pickReceiveDir: () => Promise<void>;
  readonly toggleCompatPublishMode: (enabled: boolean) => Promise<void>;
  readonly runExportBackup: () => Promise<void>;
  readonly copyText: (text: string, label: string) => Promise<void>;
  readonly dispatch: (action: DesktopAction) => void;
}

/* =========================================================================
 * 1. PeersView — 发现与信任
 * ========================================================================= */
export function PeersView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [manualPeerId, setManualPeerId] = useState("");
  const [manualIp, setManualIp] = useState("");
  const [manualPort, setManualPort] = useState("45888");
  const [manualError, setManualError] = useState<string | null>(null);
  const [relayAddr, setRelayAddr] = useState("");
  const [relayPairingId, setRelayPairingId] = useState("");
  const [relayTicketId, setRelayTicketId] = useState("");
  const [relayExpiresMs, setRelayExpiresMs] = useState("");
  const [relayMacHex, setRelayMacHex] = useState("");
  const [relayRole, setRelayRole] = useState<"sender" | "receiver">("sender");
  const [relayError, setRelayError] = useState<string | null>(null);

  const buildManualTarget = (): DtoTarget | null => {
    const pid = manualPeerId.trim().toLowerCase();
    const ip = manualIp.trim();
    const portNum = Number(manualPort.trim());
    if (!hex64Schema.safeParse(pid).success) {
      setManualError("设备 ID 须为 64 位小写 hex");
      return null;
    }
    if (!isIpLiteral(ip)) {
      setManualError("地址须为合法 IPv4 或 IPv6 字面量（禁止 DNS 域名）");
      return null;
    }
    if (!Number.isInteger(portNum) || portNum < 1 || portNum > 65535) {
      setManualError("端口范围须为 1–65535");
      return null;
    }
    setManualError(null);
    return { peer_id: pid, addresses: [ip], tcp_port: portNum };
  };

  const handleJoinRelay = (): void => {
    const addr = relayAddr.trim();
    if (!isIpPortLiteral(addr)) {
      setRelayError("中继地址须为 IP:端口 字面量");
      return;
    }
    if (!hex32Schema.safeParse(relayPairingId.trim().toLowerCase()).success) {
      setRelayError("pairing_id 须为 32 位小写 hex");
      return;
    }
    if (relayTicketId.trim().length === 0) {
      setRelayError("请填写 ticket_id");
      return;
    }
    if (!/^(?:0|[1-9][0-9]*)$/.test(relayExpiresMs.trim())) {
      setRelayError("expires_at_ms 须为十进制 u64 字符串");
      return;
    }
    if (!hex64Schema.safeParse(relayMacHex.trim().toLowerCase()).success) {
      setRelayError("mac_hex 须为 64 位小写 hex");
      return;
    }
    setRelayError(null);
    void actions.runCommand(
      {
        type: "join_relay",
        relay_addr: addr,
        pairing_id: relayPairingId.trim().toLowerCase(),
        ticket_id: relayTicketId.trim(),
        role: relayRole,
        expires_at_ms: relayExpiresMs.trim(),
        mac_hex: relayMacHex.trim().toLowerCase(),
      },
      "已发送中继加入请求",
    );
  };

  const peers: PeerEntry[] = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is PeerEntry => p !== undefined);

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">发现与信任</h1>
          <p className="gy-view-subtitle">
            纯内网发现、手动单播连接与四态 fail-closed 信任管理。首次配对须核对完整 64 位指纹或 6 位 SAS 校验码。
          </p>
        </div>
        <div className="gy-row">
          <span className="gy-badge gy-badge-neutral gy-tabular">
            已发现 {peers.length} 台设备
          </span>
        </div>
      </div>

      <section className="gy-card" aria-label="已发现的局域网设备">
        <div className="gy-card-header">
          <h2 className="gy-card-title">
            <Icon name="radar" size={16} />
            <span>局域网设备列表</span>
          </h2>
          <span className="gy-muted-text">
            本机 ID：{state.deviceId ? shortPeerId(state.deviceId) : "未启动"}
          </span>
        </div>

        {peers.length === 0 ? (
          <div className="gy-empty-state">
            <Icon name="radar" size={24} />
            <strong>当前网段暂未发现其他 GridYard 设备</strong>
            <span className="gy-muted-text">
              无线 AP 可能抑制广播发现；可使用下方“手动 IP + 端口”发起单播探测或配对。
            </span>
          </div>
        ) : (
          <div className="gy-list">
            {peers.map((peer) => {
              const target = peerToDtoTarget(peer);
              const trustTransition = canTransitionToTrusted(peer.trustState, false);
              return (
                <div className="gy-list-row" key={peer.peerId}>
                  <div className="gy-row-between">
                    <div className="gy-row">
                      <span className="gy-peer-name">{peer.deviceName}</span>
                      <TierBadge tier={peer.tier} />
                      <TrustBadge state={peer.trustState} />
                    </div>
                    <span className="gy-muted-text gy-mono">
                      {peer.addresses.join(", ") || "无地址"}:{peer.tcpPort}
                    </span>
                  </div>
                  <div className="gy-row-between">
                    <span className="gy-muted-text gy-mono gy-peer-id gy-wrap-anywhere">
                      ID: {peer.peerId}
                    </span>
                    <div className="gy-row">
                      <button
                        type="button"
                        className="gy-btn gy-btn-sm"
                        disabled={peer.addresses.length === 0}
                        onClick={() => void actions.runCommand({ type: "probe", target }, "已发起有界探测")}
                      >
                        <Icon name="diag" size={13} />
                        <span>探测</span>
                      </button>

                      {(peer.trustState === "Untrusted" || peer.trustState === "Revoked") && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-primary gy-btn-sm"
                          disabled={peer.addresses.length === 0 || state.trustStoreState === "corrupt_or_unreadable"}
                          onClick={() => void actions.runCommand({ type: "start_pairing", target }, "已发起配对请求")}
                        >
                          <Icon name="shield-clock" size={13} />
                          <span>发起配对</span>
                        </button>
                      )}

                      {peer.trustState === "Pending" && peer.pairingCode !== null && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-primary gy-btn-sm"
                          onClick={() =>
                            actions.dispatch({
                              type: "SET_PAIRING_MODAL",
                              modal: { peerId: peer.peerId, code: peer.pairingCode ?? "" },
                            })
                          }
                        >
                          核对校验码
                        </button>
                      )}

                      {peer.trustState === "Trusted" && (
                        <>
                          <button
                            type="button"
                            className="gy-btn gy-btn-sm"
                            onClick={() => {
                              actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: peer.peerId });
                              actions.dispatch({ type: "SET_VIEW", view: "chat" });
                            }}
                          >
                            <Icon name="chat" size={13} />
                            <span>聊天</span>
                          </button>
                          <button
                            type="button"
                            className="gy-btn gy-btn-sm"
                            onClick={() => void actions.runCommand({ type: "revoke_trust", peer_id: peer.peerId }, "已吊销设备信任")}
                          >
                            <Icon name="shield-off" size={13} />
                            <span>吊销信任</span>
                          </button>
                        </>
                      )}

                      {/* STRICT fail-closed: NEVER offer direct MismatchLocked -> Trusted */}
                      {peer.trustState === "MismatchLocked" && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-danger gy-btn-sm"
                          onClick={() =>
                            actions.dispatch({
                              type: "SET_MISMATCH_REVOKE_PEER",
                              peerId: peer.peerId,
                            })
                          }
                        >
                          <Icon name="shield-alert" size={13} />
                          <span>解除锁定并吊销</span>
                        </button>
                      )}
                    </div>
                  </div>
                  {peer.trustState === "MismatchLocked" && (
                    <span className="gy-error-text">{trustTransition.reason}</span>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>

      <section className="gy-card" aria-label="手动 IP 加端口连接与配对">
        <h2 className="gy-card-title">
          <Icon name="key" size={16} />
          <span>手动单播连接 / 探测 / 配对</span>
        </h2>
        <p className="gy-card-desc">
          仅接受纯 IPv4 / IPv6 字面量（零外部 DNS 查询）。
        </p>
        <div className="gy-grid-2">
          <div className="gy-field">
            <label className="gy-label" htmlFor="gy-manual-peer-id">
              对端设备 ID（64 位小写 hex）
            </label>
            <input
              id="gy-manual-peer-id"
              className="gy-input gy-mono"
              value={manualPeerId}
              placeholder="64 位小写十六进制"
              onChange={(ev) => setManualPeerId(ev.target.value)}
            />
          </div>
          <div className="gy-row">
            <div className="gy-field" style={{ flex: "1 1 160px" }}>
              <label className="gy-label" htmlFor="gy-manual-ip">
                IP 字面量
              </label>
              <input
                id="gy-manual-ip"
                className="gy-input gy-mono"
                value={manualIp}
                placeholder="例如 192.168.1.24"
                onChange={(ev) => setManualIp(ev.target.value)}
              />
            </div>
            <div className="gy-field" style={{ width: "110px" }}>
              <label className="gy-label" htmlFor="gy-manual-port">
                端口
              </label>
              <input
                id="gy-manual-port"
                className="gy-input gy-mono"
                value={manualPort}
                onChange={(ev) => setManualPort(ev.target.value)}
              />
            </div>
          </div>
        </div>
        {manualError !== null && <span className="gy-error-text">{manualError}</span>}
        <div className="gy-row">
          <button
            type="button"
            className="gy-btn"
            onClick={() => {
              const target = buildManualTarget();
              if (target !== null) {
                void actions.runCommand({ type: "probe", target }, "已向目标发起有界探测");
              }
            }}
          >
            <Icon name="diag" size={14} />
            <span>手动探测</span>
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-primary"
            disabled={state.trustStoreState === "corrupt_or_unreadable"}
            onClick={() => {
              const target = buildManualTarget();
              if (target !== null) {
                void actions.runCommand({ type: "start_pairing", target }, "已发起手动配对请求");
              }
            }}
          >
            <Icon name="shield-clock" size={14} />
            <span>手动配对</span>
          </button>
        </div>
      </section>

      <section className="gy-card gy-card-muted" aria-label="Tier 2 临时 Peer Relay 宿主">
        <div className="gy-row-between">
          <h2 className="gy-card-title">
            <Icon name="tier-relay" size={16} />
            <span>Tier 2 临时中继宿主（零落盘密文透传）</span>
          </h2>
          <span className={`gy-badge ${state.relayHost.listening ? "gy-badge-relay" : "gy-badge-neutral"}`}>
            {state.relayHost.listening ? "宿主监听中" : "宿主未开启"}
          </span>
        </div>
        <p className="gy-card-desc">
          仅当双方均可 TCP 触达且由宿主使用者显式授权开启时可用。中继路径下在线聊天强制禁用（DEC-016）。
        </p>
        <div className="gy-row">
          <button
            type="button"
            className="gy-btn"
            disabled={state.relayHost.listening}
            onClick={() => void actions.runCommand({ type: "start_relay_host" }, "已开启临时中继宿主")}
          >
            开启宿主
          </button>
          <button
            type="button"
            className="gy-btn"
            disabled={!state.relayHost.listening}
            onClick={() => void actions.runCommand({ type: "stop_relay_host" }, "已停止临时中继宿主")}
          >
            停止宿主
          </button>
          {state.relayHost.address !== null && (
            <span className="gy-muted-text gy-mono">
              监听：{state.relayHost.address}
            </span>
          )}
        </div>
        <details>
          <summary className="gy-label gy-relay-summary">
            凭票据加入临时中继（高级）
          </summary>
          <div className="gy-stack" style={{ marginTop: "var(--gy-space-2)" }}>
            <div className="gy-grid-2">
              <input
                className="gy-input gy-mono"
                aria-label="中继 IP:端口"
                placeholder="relay_addr (IP:port)"
                value={relayAddr}
                onChange={(ev) => setRelayAddr(ev.target.value)}
              />
              <input
                className="gy-input gy-mono"
                aria-label="pairing_id"
                placeholder="pairing_id (32 hex)"
                value={relayPairingId}
                onChange={(ev) => setRelayPairingId(ev.target.value)}
              />
              <input
                className="gy-input gy-mono"
                aria-label="ticket_id"
                placeholder="ticket_id"
                value={relayTicketId}
                onChange={(ev) => setRelayTicketId(ev.target.value)}
              />
              <input
                className="gy-input gy-mono"
                aria-label="expires_at_ms"
                placeholder="expires_at_ms (u64 字符串)"
                value={relayExpiresMs}
                onChange={(ev) => setRelayExpiresMs(ev.target.value)}
              />
              <input
                className="gy-input gy-mono"
                aria-label="mac_hex"
                placeholder="mac_hex (64 hex)"
                value={relayMacHex}
                onChange={(ev) => setRelayMacHex(ev.target.value)}
              />
              <select
                className="gy-select"
                aria-label="中继角色"
                value={relayRole}
                onChange={(ev) =>
                  setRelayRole(ev.target.value === "receiver" ? "receiver" : "sender")
                }
              >
                <option value="sender">sender（发送方）</option>
                <option value="receiver">receiver（接收方）</option>
              </select>
            </div>
            {relayError !== null && <span className="gy-error-text">{relayError}</span>}
            <div>
              <button type="button" className="gy-btn gy-btn-sm" onClick={handleJoinRelay}>
                凭票据加入中继
              </button>
            </div>
          </div>
        </details>
      </section>
    </div>
  );
}

/* =========================================================================
 * 2. TransfersView — 传输与群发
 * ========================================================================= */
function phaseBadge(phase: TransferPhase): JSX.Element {
  switch (phase) {
    case "Offering":
      return <span className="gy-badge gy-badge-info">① 待受理（Offering）</span>;
    case "Transferring":
      return <span className="gy-badge gy-badge-info">② 传输中（Transferring）</span>;
    case "Verifying":
      return <span className="gy-badge gy-badge-warning">③ 校验落盘（Verifying）</span>;
    case "PeerSaved":
      return <span className="gy-badge gy-badge-success">④ 对方已完整保存</span>;
    case "Interrupted":
      return <span className="gy-badge gy-badge-warning">已中断（可续传）</span>;
    case "Cancelled":
      return <span className="gy-badge gy-badge-neutral">已取消</span>;
    case "Rejected":
      return <span className="gy-badge gy-badge-neutral">已拒绝</span>;
    case "Failed":
      return <span className="gy-badge gy-badge-danger">失败</span>;
  }
}

export function TransfersView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const peers: PeerEntry[] = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is PeerEntry => p !== undefined);
  const foldedPeerCount = Math.max(0, peers.length - MAX_FANOUT_RECIPIENTS);

  const trustStoreReadable = state.trustStoreState === "healthy";
  const selectablePeers = peers.filter((p) =>
    canSelectFanoutPeer(p.trustState, trustStoreReadable),
  );
  const selectedEligibleCount = state.fanoutSelectedPeerIds.filter((id) => {
    const peer = state.peers[id];
    return peer !== undefined && canSelectFanoutPeer(peer.trustState, trustStoreReadable);
  }).length;

  const selectedTargets: DtoTarget[] = state.fanoutSelectedPeerIds
    .map((id) => state.peers[id])
    .filter(
      (p): p is PeerEntry =>
        p !== undefined &&
        p.addresses.length > 0 &&
        canSelectFanoutPeer(p.trustState, trustStoreReadable),
    )
    .map(peerToDtoTarget);

  const handleDispatchSend = (): void => {
    if (state.pendingSources.length === 0 || selectedTargets.length === 0) {
      return;
    }
    const onlyTarget = selectedTargets.length === 1 ? selectedTargets[0] : undefined;
    void Promise.resolve(
      onlyTarget !== undefined
        ? actions.runCommand(
            { type: "send_files", target: onlyTarget, sources: [...state.pendingSources] },
            "已提交单对单文件发送请求",
          )
        : actions.runCommand(
            {
              type: "broadcast_files",
              targets: selectedTargets,
              sources: [...state.pendingSources],
            },
            `已提交群发请求（${selectedTargets.length} 台，接收方互不可见）`,
          ),
    ).then((accepted) => {
      if (accepted) {
        actions.dispatch({ type: "CLEAR_PENDING_SOURCES" });
      }
    });
  };

  const hasUnsupportedFs = state.transferOrder.some(
    (id) => state.transfers[id]?.errorCode === "DiskPublishUnsupportedFs",
  );

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">传输与群发</h1>
          <p className="gy-view-subtitle">
            文件字节流绝不经过 JS/IPC 内存（仅传递原生路径）。未收到对端第 ④ 级整单确认前，绝不虚报“已完整保存”。
          </p>
        </div>
        <button
          type="button"
          className="gy-btn"
          onClick={() => actions.dispatch({ type: "CLEAR_FINISHED_TRANSFERS" })}
        >
          清除已完成视图记录
        </button>
      </div>

      {hasUnsupportedFs && (
        <div className="gy-card gy-card-danger" role="alert">
          <div className="gy-row-between">
            <div className="gy-stack">
              <strong className="gy-row">
                <Icon name="alert" size={16} />
                <span>目标文件系统不支持无覆盖原子写入（DiskPublishUnsupportedFs）</span>
              </strong>
              <span className="gy-card-desc">
                已 fail-closed 阻止保存以防止覆盖现有文件；严禁强行覆盖，请更换本地接收目录或取消未完成项。
              </span>
            </div>
            <button
              type="button"
              className="gy-btn gy-btn-danger"
              onClick={() => void actions.pickReceiveDir()}
            >
              更换本地接收目录
            </button>
          </div>
        </div>
      )}

      {/* Native Path Drop Zone + 12-select-10 Fanout Picker */}
      <section className="gy-card" aria-label="发起传输与群发">
        <div className="gy-drop-zone">
          <Icon name="upload" size={24} />
          <strong>拖入文件或目录至此窗口（仅接收原生路径，零 JS 文件字节读取）</strong>
          <span className="gy-muted-text">
            只读复制发送，不修改或删除源文件；接收方须显式确认后才会落盘。
          </span>
          <div className="gy-row">
            <button
              type="button"
              className="gy-btn gy-btn-primary"
              onClick={() => void actions.pickFilesAndQueue()}
            >
              <Icon name="file" size={14} />
              <span>拖入文件 / 目录（说明）</span>
            </button>
            {state.pendingSources.length > 0 && (
              <button
                type="button"
                className="gy-btn"
                onClick={() => actions.dispatch({ type: "CLEAR_PENDING_SOURCES" })}
              >
                清空待发清单
              </button>
            )}
          </div>
        </div>

        {state.pendingSources.length > 0 && (
          <div className="gy-stack">
            <span className="gy-label">
              待发送原生路径（{state.pendingSources.length} 项）
            </span>
            <div className="gy-list">
              {state.pendingSources.map((src) => (
                <div className="gy-row-between" key={src}>
                  <span className="gy-mono gy-muted-text">{src}</span>
                  <button
                    type="button"
                    className="gy-btn gy-btn-ghost gy-btn-sm"
                    aria-label="移出待发送列表"
                    onClick={() =>
                      actions.dispatch({ type: "REMOVE_PENDING_SOURCE", path: src })
                    }
                  >
                    <Icon name="x" size={13} />
                  </button>
                </div>
              ))}
            </div>
          </div>
        )}

        <div className="gy-stack">
          <div className="gy-row-between">
            <span className="gy-label">
              选择接收设备（已选 {selectedEligibleCount} / {MAX_FANOUT_RECIPIENTS} 台；各接收方互不可见）
            </span>
            <div className="gy-row">
              {selectablePeers.length > 0 && (
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  onClick={() => {
                    actions.dispatch({ type: "CLEAR_FANOUT" });
                    for (const peer of selectablePeers.slice(0, MAX_FANOUT_RECIPIENTS)) {
                      actions.dispatch({ type: "TOGGLE_FANOUT_PEER", peerId: peer.peerId });
                    }
                  }}
                >
                  快选前 {Math.min(MAX_FANOUT_RECIPIENTS, selectablePeers.length)} 台
                </button>
              )}
              {state.fanoutSelectedPeerIds.length > 0 && (
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  onClick={() => actions.dispatch({ type: "CLEAR_FANOUT" })}
                >
                  取消选择
                </button>
              )}
            </div>
          </div>

          {foldedPeerCount > 0 && (
            <div className="gy-banner gy-banner-warning" role="status">
              <span className="gy-banner-content">
                <Icon name="info" size={15} />
                <span>
                  共 {peers.length} 台设备：单次群发上限 {MAX_FANOUT_RECIPIENTS} 台，超出 {foldedPeerCount} 台已折叠提示（防止意外风暴，需分批发送）。
                </span>
              </span>
            </div>
          )}

          {peers.length === 0 ? (
            <span className="gy-muted-text">
              暂无可选设备，请先在“发现与信任”页发现或手动添加对端。
            </span>
          ) : (
            <div className="gy-grid-2">
              {peers.map((peer) => {
                const selectable = canSelectFanoutPeer(peer.trustState, trustStoreReadable);
                const blockReason = getFanoutBlockReason(peer.trustState, trustStoreReadable);
                const checked = selectable && state.fanoutSelectedPeerIds.includes(peer.peerId);
                const disableSelect =
                  !selectable || (!checked && selectedEligibleCount >= MAX_FANOUT_RECIPIENTS);
                return (
                  <div
                    className={selectable ? "gy-list-row" : "gy-list-row gy-list-row-disabled"}
                    key={peer.peerId}
                  >
                    <div className="gy-row-between">
                      <label className="gy-checkbox-row">
                        <input
                          type="checkbox"
                          checked={checked}
                          disabled={disableSelect}
                          onChange={() => {
                            if (!selectable) {
                              return;
                            }
                            actions.dispatch({
                              type: "TOGGLE_FANOUT_PEER",
                              peerId: peer.peerId,
                            });
                          }}
                        />
                        <span>{peer.deviceName}</span>
                      </label>
                      <div className="gy-row">
                        {!selectable && blockReason !== null && (
                          <span className="gy-muted-text gy-fanout-reason">{blockReason}</span>
                        )}
                        <TrustBadge state={peer.trustState} />
                        {!selectable && (
                          <button
                            type="button"
                            className="gy-btn gy-btn-ghost gy-btn-sm"
                            onClick={() => actions.dispatch({ type: "SET_VIEW", view: "peers" })}
                          >
                            前往发现与信任
                          </button>
                        )}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          <div>
            <button
              type="button"
              className="gy-btn gy-btn-primary"
              disabled={state.pendingSources.length === 0 || selectedTargets.length === 0}
              onClick={handleDispatchSend}
            >
              <Icon name="send" size={14} />
              <span>
                {selectedTargets.length > 1
                  ? `群发给 ${selectedTargets.length} 台设备`
                  : "发起发送"}
              </span>
            </button>
          </div>
        </div>
      </section>

      {/* Active & History Transfer List */}
      <section className="gy-card" aria-label="传输队列与历史">
        <h2 className="gy-card-title">
          <Icon name="queue" size={16} />
          <span>传输队列</span>
        </h2>

        {state.transferOrder.length === 0 ? (
          <div className="gy-empty-state">
            <Icon name="queue" size={24} />
            <strong>暂无传输任务</strong>
            <span className="gy-muted-text">
              拖入文件或点击“选择文件”发起发送；清除视图记录不会删除磁盘上的已保存文件。
            </span>
          </div>
        ) : (
          <div className="gy-list">
            {state.transferOrder.map((id) => {
              const rec = state.transfers[id];
              if (rec === undefined) {
                return null;
              }
              const isManifestMismatch =
                rec.errorCode === "ManifestMismatch" || rec.errorCode === "manifest_mismatch";
              const isTerminal =
                rec.phase === "PeerSaved" ||
                rec.phase === "Cancelled" ||
                rec.phase === "Rejected" ||
                rec.phase === "Failed";
              const barVariant =
                rec.phase === "PeerSaved"
                  ? "success"
                  : rec.phase === "Failed"
                    ? "error"
                    : rec.phase === "Interrupted"
                      ? "paused"
                      : "default";

              return (
                <div className="gy-list-row" key={rec.sessionId}>
                  <div className="gy-row-between">
                    <div className="gy-row">
                      <Icon name={rec.isDirectory ? "folder" : "file"} size={16} />
                      <strong>{rec.rootName}</strong>
                      {phaseBadge(rec.phase)}
                    </div>
                    <span className="gy-muted-text gy-tabular">
                      {rec.direction === "send"
                        ? "发送"
                        : rec.direction === "web_recv"
                          ? "Web 接收"
                          : "接收"}{" "}
                      · {rec.deviceName} · {formatBytes(rec.totalBytes)}
                    </span>
                  </div>

                  <ProgressBar
                    ratio={rec.progressRatio}
                    variant={barVariant}
                    label={`${rec.rootName} 传输进度`}
                  />

                  <div className="gy-row-between">
                    <div className="gy-counters">
                      <span className="gy-counter-saved">已保存 {rec.savedCount}</span>
                      <span className="gy-counter-failed">失败 {rec.failedCount}</span>
                      <span className="gy-counter-incomplete">未完成 {rec.incompleteCount}</span>
                    </div>
                    <div className="gy-row">
                      {rec.files.length > 1 && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-ghost gy-btn-sm"
                          aria-expanded={rec.expanded}
                          onClick={() =>
                            actions.dispatch({
                              type: "TOGGLE_TRANSFER_EXPAND",
                              sessionId: rec.sessionId,
                            })
                          }
                        >
                          <Icon
                            name={rec.expanded ? "chevron-down" : "chevron-right"}
                            size={14}
                          />
                          <span>{rec.expanded ? "收起明细" : `展开 ${rec.files.length} 项`}</span>
                        </button>
                      )}
                      {rec.phase === "Offering" && (
                        <>
                          <button
                            type="button"
                            className="gy-btn gy-btn-primary gy-btn-sm"
                            onClick={() =>
                              void actions.runCommand(
                                { type: "accept_transfer", session_id: rec.sessionId },
                                "已接受传输请求",
                              )
                            }
                          >
                            接受
                          </button>
                          <button
                            type="button"
                            className="gy-btn gy-btn-sm"
                            onClick={() =>
                              void actions.runCommand(
                                {
                                  type: "reject_transfer",
                                  session_id: rec.sessionId,
                                  reason: null,
                                },
                                "已拒绝传输请求",
                              )
                            }
                          >
                            拒绝
                          </button>
                        </>
                      )}
                      {rec.phase === "Interrupted" && !isManifestMismatch && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-primary gy-btn-sm"
                          onClick={() =>
                            void actions.runCommand(
                              { type: "resume_transfer", session_id: rec.sessionId },
                              "已发起断点续传",
                            )
                          }
                        >
                          继续传输
                        </button>
                      )}
                      {isManifestMismatch && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-primary gy-btn-sm"
                          onClick={() => {
                            actions.dispatch({
                              type: "PUSH_TOAST",
                              id: `resend-${rec.sessionId}`,
                              message: "源文件已变化，请重新选择文件从头发送",
                              tone: "warning",
                            });
                          }}
                        >
                          从头重新发送
                        </button>
                      )}
                      {!isTerminal && rec.phase !== "Offering" && (
                        <button
                          type="button"
                          className="gy-btn gy-btn-sm"
                          onClick={() =>
                            void actions.runCommand(
                              {
                                type: "cancel_transfer",
                                session_id: rec.sessionId,
                                reason: null,
                              },
                              "已发送取消指令（.part 将在 ≤500ms 内清理）",
                            )
                          }
                        >
                          取消未完成项
                        </button>
                      )}
                    </div>
                  </div>

                  <span className="gy-muted-text">
                    已完成并保存的文件会保留在目标目录，不会被取消或后续失败回滚。
                  </span>

                  {rec.errorCode !== null && (
                    <span className="gy-error-text">
                      {formatErrorCopy(rec.errorCode)}
                    </span>
                  )}

                  {rec.expanded && rec.files.length > 0 && (
                    <div className="gy-batch-items">
                      {rec.files.map((f) => {
                        const baseName = f.relPath.split(/[\\/]/).pop() ?? f.relPath;
                        const renamed =
                          f.savedFinalName !== null && f.savedFinalName !== baseName;
                        return (
                          <div className="gy-batch-item" key={f.index}>
                            <span className="gy-mono">{f.relPath}</span>
                            <span className="gy-muted-text gy-tabular">
                              {formatBytes(f.size)} ·{" "}
                              {f.savedFinalName !== null
                                ? renamed
                                  ? `已保存（另存为 ${f.savedFinalName}）`
                                  : "已保存"
                                : `${Math.round(f.progressRatio * 100)}%`}
                            </span>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
}

/* =========================================================================
 * 3. ChatView — 直连聊天（DEC-016 + 4-layer IME guard）
 * ========================================================================= */
export function ChatView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const imeRef = useRef<ImeGuardState>(createImeGuardState());
  const nextCorrelationSeqRef = useRef(0);
  const peers: PeerEntry[] = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is PeerEntry => p !== undefined);

  const selectedPeer =
    state.selectedPeerForChat !== null ? state.peers[state.selectedPeerForChat] : undefined;
  const tierMeta = selectedPeer !== undefined ? getConnTierMeta(selectedPeer.tier) : null;
  const chatAllowed =
    selectedPeer !== undefined &&
    selectedPeer.trustState === "Trusted" &&
    selectedPeer.addresses.length > 0 &&
    tierMeta?.chatAllowed === true;

  const draft =
    selectedPeer !== undefined ? (state.chatDraftsByPeer[selectedPeer.peerId] ?? "") : "";
  const messages =
    selectedPeer !== undefined ? (state.chatMessagesByPeer[selectedPeer.peerId] ?? []) : [];

  const sendCurrentDraft = (): void => {
    if (selectedPeer === undefined || !chatAllowed) {
      return;
    }
    const trimmed = draft.trim();
    if (trimmed.length === 0) {
      return;
    }
    nextCorrelationSeqRef.current += 1;
    const correlationId = `cid-${Date.now()}-${nextCorrelationSeqRef.current}-${Math.random().toString(16).slice(2, 8)}`;
    const target = peerToDtoTarget(selectedPeer);
    actions.dispatch({
      type: "ADD_LOCAL_CHAT_SENDING",
      peerId: selectedPeer.peerId,
      body: trimmed,
      tier: selectedPeer.tier,
      correlationId,
    });
    void actions.runCommand({
      type: "send_chat",
      target,
      body: trimmed,
      correlation_id: correlationId,
    });
  };

  const handleTextareaKeyDown = (ev: KeyboardEvent<HTMLTextAreaElement>): void => {
    const canSubmit = shouldSubmitOnKeydown(
      imeRef.current,
      {
        key: ev.key,
        isComposing: ev.nativeEvent.isComposing,
        keyCode: ev.keyCode,
        shiftKey: ev.shiftKey,
        metaKey: ev.metaKey,
        ctrlKey: ev.ctrlKey,
        altKey: ev.altKey,
      },
      performance.now(),
      { graceWindowMs: 80 },
    );
    if (ev.key === "Enter" && !ev.shiftKey && canSubmit) {
      ev.preventDefault();
      sendCurrentDraft();
    }
  };

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">直连聊天</h1>
          <p className="gy-view-subtitle">
            按 DEC-016 路径策略，在线聊天严格限定直连路径（T0/T1）。中继态下发送会被硬阻断，但你的草稿将被完整保留。
          </p>
        </div>
      </div>

      <div className="gy-chat-layout">
        <aside className="gy-card" aria-label="聊天设备选择">
          <h2 className="gy-card-title">会话对象</h2>
          {peers.length === 0 ? (
            <span className="gy-muted-text">暂无已发现设备</span>
          ) : (
            <div className="gy-list">
              {peers.map((peer) => {
                const active = peer.peerId === state.selectedPeerForChat;
                return (
                  <button
                    type="button"
                    key={peer.peerId}
                    className={`gy-list-row ${active ? "gy-list-row-selected" : ""}`}
                    style={{ textAlign: "left", cursor: "pointer" }}
                    onClick={() =>
                      actions.dispatch({ type: "SELECT_CHAT_PEER", peerId: peer.peerId })
                    }
                  >
                    <span className="gy-peer-name">{peer.deviceName}</span>
                    <div className="gy-row">
                      <TierBadge tier={peer.tier} />
                      <TrustBadge state={peer.trustState} />
                    </div>
                  </button>
                );
              })}
            </div>
          )}
        </aside>

        <section className="gy-card" aria-label="聊天消息区">
          {selectedPeer === undefined ? (
            <div className="gy-empty-state">
              <Icon name="chat" size={24} />
              <strong>请选择一个已信任且直连的设备开始聊天</strong>
            </div>
          ) : (
            <>
              <div className="gy-row-between">
                <div className="gy-row">
                  <strong className="gy-peer-name">{selectedPeer.deviceName}</strong>
                  <TierBadge tier={selectedPeer.tier} />
                  <TrustBadge state={selectedPeer.trustState} />
                </div>
                <span className="gy-muted-text">不虚报“已读”</span>
              </div>

              {tierMeta !== null && !tierMeta.chatAllowed && (
                <div className="gy-banner gy-banner-warning" role="alert" id="chat-lock-reason-tier">
                  <span className="gy-banner-content">
                    <Icon name="ban" size={16} />
                    <span>
                      {tierMeta.disabledReason}（已输入草稿已保留，切回直连即可发送）
                    </span>
                  </span>
                </div>
              )}

              {selectedPeer.trustState !== "Trusted" && (
                <div className="gy-banner gy-banner-info" role="status" id="chat-lock-reason-trust">
                  <span className="gy-banner-content">
                    <Icon name="shield-clock" size={16} />
                    <span>请先在“发现与信任”页完成指纹配对并信任该设备后再聊天。</span>
                  </span>
                </div>
              )}

              <div className="gy-chat-messages" aria-live="polite">
                {messages.length === 0 ? (
                  <span className="gy-muted-text">暂无消息记录。</span>
                ) : (
                  messages.map((m) => {
                    const cls =
                      m.status === "failed"
                        ? "gy-bubble gy-bubble-out gy-bubble-failed"
                        : m.direction === "out"
                          ? "gy-bubble gy-bubble-out"
                          : "gy-bubble";
                    const statusLabel =
                      m.status === "sending"
                        ? "发送中…"
                        : m.status === "sent"
                          ? "已发送（直连）"
                          : m.status === "delivered"
                            ? "对方已接收"
                            : m.status === "duplicate"
                              ? "重复帧已忽略"
                              : m.status === "failed"
                                ? `发送失败${m.errorCode ? `（${m.errorCode}）` : ""}`
                                : "已收到";
                    return (
                      <div className={cls} key={m.msgId}>
                        <span>{m.body}</span>
                        <span className="gy-bubble-meta gy-tabular">
                          <span>{safeTimestampLabel(m.utcMs)}</span>
                          <span>{statusLabel}</span>
                        </span>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="gy-stack">
                <textarea
                  className="gy-textarea"
                  aria-label="聊天消息输入框"
                  aria-disabled={!chatAllowed}
                  aria-describedby={
                    [
                      tierMeta !== null && !tierMeta.chatAllowed ? "chat-lock-reason-tier" : "",
                      selectedPeer.trustState !== "Trusted" ? "chat-lock-reason-trust" : "",
                    ]
                      .filter(Boolean)
                      .join(" ") || undefined
                  }
                  disabled={!chatAllowed}
                  placeholder={
                    chatAllowed
                      ? "输入消息（Enter 发送，Shift+Enter 换行；已启用四层中文输入法防误发保护）"
                      : "当前路径或信任状态不允许发送（草稿已保留）"
                  }
                  value={draft}
                  onChange={(ev) =>
                    actions.dispatch({
                      type: "SET_CHAT_DRAFT",
                      peerId: selectedPeer.peerId,
                      draft: ev.target.value,
                    })
                  }
                  onCompositionStart={() => {
                    imeRef.current = handleCompositionStart(imeRef.current);
                  }}
                  onCompositionEnd={() => {
                    imeRef.current = handleCompositionEnd(imeRef.current, performance.now());
                  }}
                  onBlur={() => {
                    imeRef.current = { ...imeRef.current, composing: false };
                  }}
                  onKeyDown={handleTextareaKeyDown}
                />
                <div className="gy-row-between">
                  <span className="gy-muted-text">
                    {draft.length > 0 && !chatAllowed
                      ? `已保留 ${draft.length} 字符草稿`
                      : "支持 fcitx5 / IBus 中文输入法 80ms 保护窗口"}
                  </span>
                  <button
                    type="button"
                    className="gy-btn gy-btn-primary"
                    disabled={!chatAllowed || draft.trim().length === 0}
                    aria-disabled={!chatAllowed || draft.trim().length === 0}
                    onClick={sendCurrentDraft}
                  >
                    <Icon name="send" size={14} />
                    <span>发送</span>
                  </button>
                </div>
              </div>
            </>
          )}
        </section>
      </div>
    </div>
  );
}

/* =========================================================================
 * 4. PortalView — 局域网门户
 * ========================================================================= */
export function PortalView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const { portal, nowMs } = state;
  const [portInput, setPortInput] = useState(
    portal.port !== null ? String(portal.port) : "8443",
  );
  const [lanIpsInput, setLanIpsInput] = useState("");
  const [hostLocalInput, setHostLocalInput] = useState("");
  const [portalFormError, setPortalFormError] = useState<string | null>(null);

  useEffect(() => {
    if (portal.port !== null) {
      setPortInput(String(portal.port));
    }
  }, [portal.port]);

  const lockedUntil = parseMsString(portal.locked_until_ms);
  const lockRemainingMs = lockedUntil !== null ? Math.max(0, lockedUntil - nowMs) : 0;
  const isLocked = lockRemainingMs > 0;

  const compatExpires = parseMsString(portal.compat_expires_at_ms);
  const compatRemainingMs =
    portal.compat_enabled && compatExpires !== null
      ? Math.max(0, compatExpires - nowMs)
      : 0;

  const handleChangePort = (): void => {
    const portNum = Number(portInput.trim());
    if (!Number.isInteger(portNum) || portNum < 1024 || portNum > 65535) {
      setPortalFormError("门户端口范围须为 1024–65535");
      return;
    }
    setPortalFormError(null);
    void actions.runCommand(
      { type: "web_portal", action: { change_port: { port: portNum } } },
      `已请求切换门户端口至 ${portNum}`,
    );
  };

  const handleRefreshCert = (): void => {
    const rawIps = lanIpsInput
      .split(/[,，\s]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    for (const ip of rawIps) {
      if (!isIpLiteral(ip)) {
        setPortalFormError(`非法 IP 字面量：${ip}`);
        return;
      }
    }
    const hostLocal = hostLocalInput.trim();
    setPortalFormError(null);
    void actions.runCommand(
      {
        type: "web_portal",
        action: {
          refresh_certificate: {
            lan_addrs: rawIps,
            host_local_name: hostLocal.length > 0 ? hostLocal : null,
          },
        },
      },
      "已刷新自签证书，请重新核对 64 位指纹",
    );
  };

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">局域网门户</h1>
          <p className="gy-view-subtitle">
            本地桌面端即本次 Web 互传终点（一期不支持浏览器断点续传；断连后临时 .part 将在 500ms 内清理）。
          </p>
        </div>
        <span className={`gy-badge ${portal.running ? "gy-badge-success" : "gy-badge-neutral"}`}>
          <Icon name={portal.running ? "lock" : "ban"} size={13} />
          <span>{portal.running ? "HTTPS 服务运行中" : "门户未运行"}</span>
        </span>
      </div>

      {isLocked && (
        <div className="gy-card gy-card-danger" role="alert">
          <div className="gy-row-between">
            <strong className="gy-row">
              <Icon name="lock" size={16} />
              <span>PIN 连续错误 5 次，已锁定 60 秒</span>
            </strong>
            <span className="gy-mono gy-tabular">
              剩余 {formatCountdownMs(lockRemainingMs)}
            </span>
          </div>
          <ProgressBar
            ratio={lockRemainingMs / PIN_LOCK_DURATION_MS}
            variant="error"
            label="PIN 锁定倒计时"
          />
          <span className="gy-muted-text">
            当前会话令牌已作废轮换；请等待解锁后向手机端提供新生成的 6 位 PIN。
          </span>
        </div>
      )}

      <div className="gy-grid-2">
        <section className="gy-card" aria-label="HTTPS 访问地址与指纹">
          <h2 className="gy-card-title">
            <Icon name="globe" size={16} />
            <span>LAN HTTPS 访问地址</span>
          </h2>
          {portal.urls.length === 0 ? (
            <span className="gy-muted-text">
              当前暂无可用局域网地址（请确认门户已启动）。
            </span>
          ) : (
            <div className="gy-list">
              {portal.urls.map((url) => (
                <div className="gy-row-between" key={url}>
                  <span className="gy-mono">{url}</span>
                  <button
                    type="button"
                    className="gy-btn gy-btn-sm"
                    onClick={() => void actions.copyText(url, "已复制门户地址")}
                  >
                    <Icon name="copy" size={13} />
                    <span>复制</span>
                  </button>
                </div>
              ))}
            </div>
          )}

          <FingerprintGrid
            hex={portal.fingerprint_hex ?? ""}
            title="HTTPS 证书 DER SHA-256 指纹（前 16 与后 16 位高亮，零截断）"
            onCopy={(val) => void actions.copyText(val, "已复制 64 位完整证书指纹")}
          />
        </section>

        <section className="gy-card" aria-label="PIN 与会话管理">
          <h2 className="gy-card-title">
            <Icon name="key" size={16} />
            <span>一次性 6 位 PIN 与会话</span>
          </h2>
          <div className="gy-row-between">
            <div>
              <span className="gy-label">当前 HTTPS 档 PIN</span>
              <div className="gy-pin-display" style={{ marginTop: "var(--gy-space-1)" }}>
                {portal.current_pin ?? "------"}
              </div>
            </div>
            <div className="gy-stack">
              <button
                type="button"
                className="gy-btn gy-btn-primary"
                onClick={() =>
                  void actions.runCommand(
                    { type: "web_portal", action: "rotate_pin" },
                    "已轮换 6 位一次性 PIN",
                  )
                }
              >
                <Icon name="refresh" size={14} />
                <span>一键换 PIN</span>
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-danger"
                onClick={() =>
                  void actions.runCommand(
                    { type: "web_portal", action: "revoke_sessions" },
                    "已吊销全部 Web 会话",
                  )
                }
              >
                <Icon name="shield-off" size={14} />
                <span>一键吊销全部会话</span>
              </button>
            </div>
          </div>

          <span className="gy-muted-text gy-tabular">
            累计已授权会话：{state.portalSessionsAuthorized}（15 分钟滑动闲置 / 12 小时绝对上限）
          </span>
          {state.portalLastUploadNotice !== null && (
            <span className="gy-muted-text">{state.portalLastUploadNotice}</span>
          )}

          <div className="gy-stack" style={{ borderTop: "1px solid var(--gy-border-subtle)", paddingTop: "var(--gy-space-3)" }}>
            <div className="gy-row">
              <div className="gy-field" style={{ width: "140px" }}>
                <label className="gy-label" htmlFor="gy-portal-port">
                  监听端口（1024–65535）
                </label>
                <input
                  id="gy-portal-port"
                  className="gy-input gy-mono"
                  value={portInput}
                  onChange={(ev) => setPortInput(ev.target.value)}
                />
              </div>
              <button
                type="button"
                className="gy-btn"
                style={{ alignSelf: "flex-end" }}
                onClick={handleChangePort}
              >
                切换端口
              </button>
            </div>
            <div className="gy-grid-2">
              <div className="gy-field">
                <label className="gy-label" htmlFor="gy-cert-ips">
                  刷新证书 LAN IP（逗号分隔）
                </label>
                <input
                  id="gy-cert-ips"
                  className="gy-input gy-mono"
                  placeholder="例如 192.168.1.10"
                  value={lanIpsInput}
                  onChange={(ev) => setLanIpsInput(ev.target.value)}
                />
              </div>
              <div className="gy-field">
                <label className="gy-label" htmlFor="gy-cert-host">
                  可选 .local 主机名
                </label>
                <input
                  id="gy-cert-host"
                  className="gy-input gy-mono"
                  placeholder="可选，如 lab-pc.local"
                  value={hostLocalInput}
                  onChange={(ev) => setHostLocalInput(ev.target.value)}
                />
              </div>
            </div>
            {portalFormError !== null && (
              <span className="gy-error-text">{portalFormError}</span>
            )}
            <div>
              <button type="button" className="gy-btn" onClick={handleRefreshCert}>
                <Icon name="refresh" size={14} />
                <span>刷新自签证书</span>
              </button>
            </div>
          </div>
        </section>
      </div>

      {/* HTTP Compat Mode Card (ALWAYS defaults OFF, opens non-bypassable alertdialog) */}
      <section
        className={`gy-card ${portal.compat_enabled ? "gy-card-danger" : ""}`}
        aria-label="HTTP 兼容模式"
      >
        <div className="gy-row-between">
          <div className="gy-stack">
            <h2 className="gy-card-title">
              <Icon name={portal.compat_enabled ? "unlock" : "lock"} size={16} />
              <span>HTTP 明文兼容模式（默认关闭，最长 10 分钟）</span>
            </h2>
            <p className="gy-card-desc">
              仅用于无法打开自签 HTTPS 的极少数场景（iOS 仍优先引导未核验 HTTPS）。开启须经不可绕过的红字确认弹窗，且使用独立 PIN（禁沿用 HTTPS 档 PIN）。
            </p>
          </div>
          {portal.compat_enabled ? (
            <button
              type="button"
              className="gy-btn gy-btn-danger"
              onClick={() =>
                void actions.runCommand(
                  { type: "web_portal", action: "disable_compat_http" },
                  "已关闭明文 HTTP 并切回 HTTPS",
                )
              }
            >
              立即关闭并切回 HTTPS
            </button>
          ) : (
            <label className="gy-checkbox-row">
              <input
                type="checkbox"
                role="switch"
                aria-checked={false}
                checked={false}
                onChange={() =>
                  actions.dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: true })
                }
              />
              <span>临时开启明文 HTTP…</span>
            </label>
          )}
        </div>
        {portal.compat_enabled && (
          <div className="gy-stack">
            <div className="gy-row-between">
              <span className="gy-error-text gy-tabular">
                明文端口：{portal.compat_port ?? "-"} · 独立 HTTP PIN：{portal.compat_pin ?? "------"}
              </span>
              <span className="gy-mono gy-tabular">
                自动关闭倒计时：{formatCountdownMs(compatRemainingMs)}
              </span>
            </div>
            <ProgressBar
              ratio={compatRemainingMs / COMPAT_HTTP_MAX_MS}
              variant="error"
              label="明文 HTTP 自动关闭倒计时"
            />
          </div>
        )}
      </section>
    </div>
  );
}

/* =========================================================================
 * 5. BackupView — 备份与偏好
 * ========================================================================= */
export function BackupView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const { backupManifest } = state;

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">备份与偏好</h1>
          <p className="gy-view-subtitle">
            物理隔离 SQLite 历史库与信任/私钥存储，导出遵循零密钥与封闭偏好键集契约。
          </p>
        </div>
        <button
          type="button"
          className="gy-btn gy-btn-primary"
          onClick={() => void actions.runExportBackup()}
        >
          <Icon name="backup" size={14} />
          <span>导出脱敏备份摘要</span>
        </button>
      </div>

      <section className="gy-card gy-card-warning" role="note" aria-label="零密钥导出保证">
        <h2 className="gy-card-title">
          <Icon name="shield-alert" size={16} />
          <span>零密钥保证（导入后须重新配对）</span>
        </h2>
        <p className="gy-card-desc">
          业务备份导出<strong>天然排除</strong>本机私钥、身份密钥与信任库（<code>trust_pins.json</code>）。在新设备导入后，所有设备须重新核验完整 64 位指纹并配对；HTTP 兼容档状态绝不落库。
        </p>
      </section>

      <section className="gy-card" aria-label="封闭偏好键集">
        <h2 className="gy-card-title">
          <Icon name="key" size={16} />
          <span>允许导出的封闭偏好键集（CLOSED_PREFERENCE_KEYS）</span>
        </h2>
        <div className="gy-key-list">
          {CLOSED_PREFERENCE_KEYS.map((key) => (
            <span className="gy-badge gy-badge-neutral gy-mono" key={key}>
              {key}
            </span>
          ))}
        </div>
      </section>

      <section className="gy-card" aria-label="最近备份摘要">
        <h2 className="gy-card-title">最近导出的 BackupManifest</h2>
        {backupManifest === null ? (
          <div className="gy-empty-state">
            <Icon name="backup" size={24} />
            <span>尚未导出备份摘要，点击右上角按钮即可生成经 Zod 校验的脱敏摘要。</span>
          </div>
        ) : (
          <dl className="gy-kv">
            <dt>schema_version</dt>
            <dd className="gy-mono">{backupManifest.schema_version}</dd>
            <dt>exported_at_ms</dt>
            <dd className="gy-mono">
              {backupManifest.exported_at_ms}（{safeTimestampLabel(backupManifest.exported_at_ms)}）
            </dd>
            <dt>exclude_secrets</dt>
            <dd className="gy-mono">{String(backupManifest.exclude_secrets)}（已排除所有私钥与 trust_pins）</dd>
            <dt>requires_repairing_on_import</dt>
            <dd className="gy-mono">{String(backupManifest.requires_repairing_on_import)}（导入后须重配）</dd>
            <dt>session_count / chat_count</dt>
            <dd className="gy-mono gy-tabular">
              {backupManifest.session_count} / {backupManifest.chat_count}
            </dd>
            <dt>preferences</dt>
            <dd className="gy-mono">
              {JSON.stringify(backupManifest.preferences)}
            </dd>
          </dl>
        )}
      </section>
    </div>
  );
}

/* =========================================================================
 * 6. SettingsView — 设置与诊断（含 R3 事实/未知严格分离）
 * ========================================================================= */
function toMaterialMode(value: string): MaterialMode {
  if (value === "glass" || value === "balanced" || value === "solid") {
    return value;
  }
  return "solid";
}

function toThemePreference(value: string): ThemePreference {
  if (value === "system" || value === "light" || value === "dark") {
    return value;
  }
  return "system";
}

function toReducedMotionPreference(value: string): ReducedMotionPreference {
  return value === "reduce" ? "reduce" : "auto";
}

export function SettingsView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [dirInput, setDirInput] = useState(state.hostEnv.receive_dir ?? "");
  const [dirError, setDirError] = useState<string | null>(null);
  const { hostEnv, diagnosticReport } = state;

  useEffect(() => {
    if (hostEnv.receive_dir !== null) {
      setDirInput(hostEnv.receive_dir);
    }
  }, [hostEnv.receive_dir]);

  const handleSaveManualDir = (): void => {
    const val = dirInput.trim();
    if (!isSafeAbsolutePath(val)) {
      setDirError("请输入合法绝对路径（禁止 .. 路径穿越或空字符）");
      return;
    }
    setDirError(null);
    void actions.runCommand({ type: "set_receive_dir", path: val }, "已更新本地接收目录").then((accepted) => {
      if (accepted) {
        actions.dispatch({ type: "SET_RECEIVE_DIR_LOCAL", path: val });
      }
    });
  };

  return (
    <div className="gy-stack-lg">
      <div className="gy-view-header">
        <div>
          <h1 className="gy-view-title">设置与诊断</h1>
          <p className="gy-view-subtitle">
            外观材质、兼容发布模式、本地接收目录与 R3 诊断（严格分离已观测事实与未知项，绝不猜填根因）。
          </p>
        </div>
      </div>

      <div className="gy-grid-2">
        <section className="gy-card" aria-label="外观与宿主环境">
          <h2 className="gy-card-title">
            <Icon name="settings" size={16} />
            <span>材质、外观与宿主状态</span>
          </h2>
          <div className="gy-field">
            <label className="gy-label" htmlFor="gy-material-select">
              窗口材质（DMABUF 禁用时默认实色 solid）
            </label>
            <select
              id="gy-material-select"
              className="gy-select"
              value={state.materialMode}
              onChange={(ev) =>
                actions.dispatch({
                  type: "SET_MATERIAL",
                  mode: toMaterialMode(ev.target.value),
                })
              }
            >
              <option value="solid">实色（solid — 推荐兼容性）</option>
              <option value="balanced">均衡（balanced）</option>
              <option value="glass">毛玻璃（glass — 仅浮层）</option>
            </select>
          </div>

          <div className="gy-grid-2">
            <div className="gy-field">
              <label className="gy-label" htmlFor="gy-theme-select">
                颜色外观
              </label>
              <select
                id="gy-theme-select"
                className="gy-select"
                value={state.themePreference}
                onChange={(ev) =>
                  actions.dispatch({
                    type: "SET_THEME",
                    theme: toThemePreference(ev.target.value),
                  })
                }
              >
                <option value="system">跟随系统</option>
                <option value="light">浅色</option>
                <option value="dark">深色</option>
              </select>
            </div>
            <div className="gy-field">
              <label className="gy-label" htmlFor="gy-motion-select">
                动效偏好
              </label>
              <select
                id="gy-motion-select"
                className="gy-select"
                value={state.reducedMotionPreference}
                onChange={(ev) =>
                  actions.dispatch({
                    type: "SET_REDUCED_MOTION",
                    pref: toReducedMotionPreference(ev.target.value),
                  })
                }
              >
                <option value="auto">跟随系统</option>
                <option value="reduce">减少动态效果</option>
              </select>
            </div>
          </div>

          <dl className="gy-kv">
            <dt>运行平台</dt>
            <dd className="gy-mono">{hostEnv.platform}</dd>
            <dt>Linux DMABUF 状态</dt>
            <dd>
              <span
                className={`gy-badge ${hostEnv.dmabuf_disabled ? "gy-badge-warning" : "gy-badge-success"}`}
              >
                {hostEnv.dmabuf_disabled
                  ? "已禁用（自动实色回退）"
                  : "正常 / 未禁用"}
              </span>
            </dd>
            <dt>系统托盘</dt>
            <dd>{hostEnv.tray_available ? "可用" : "不可用"}</dd>
            <dt>应用版本</dt>
            <dd className="gy-mono">{hostEnv.app_version}</dd>
          </dl>
        </section>

        <section className="gy-card" aria-label="接收目录与兼容发布模式">
          <h2 className="gy-card-title">
            <Icon name="folder" size={16} />
            <span>接收目录与兼容发布模式</span>
          </h2>
          <div className="gy-field">
            <label className="gy-label" htmlFor="gy-recv-dir">
              本地接收目录
            </label>
            <div className="gy-row">
              <input
                id="gy-recv-dir"
                className="gy-input gy-mono"
                style={{ flex: "1 1 200px" }}
                value={dirInput}
                placeholder="例如 /home/user/Downloads"
                onChange={(ev) => setDirInput(ev.target.value)}
              />
              <button
                type="button"
                className="gy-btn"
                onClick={() => void actions.pickReceiveDir()}
              >
                手动填写说明
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-primary"
                onClick={handleSaveManualDir}
              >
                保存
              </button>
            </div>
            <span className="gy-muted-text">
              当前 Linux 构建未内置系统目录选择器，请直接输入绝对路径后点「保存」。
            </span>
            {dirError !== null && <span className="gy-error-text">{dirError}</span>}
          </div>

          <div className="gy-card gy-card-muted">
            <label className="gy-checkbox-row">
              <input
                type="checkbox"
                checked={hostEnv.compat_publish_mode}
                onChange={(ev) =>
                  void actions.toggleCompatPublishMode(ev.target.checked)
                }
              />
              <span>
                <strong>兼容发布模式（默认关闭）</strong>
              </span>
            </label>
            <p className="gy-muted-text">
              已通过 <code>CoreCommand::SetCompatPublishMode</code> 真实接线至 <code>gridyard-net</code> / <code>gridyard-web-portal</code> 与 <code>gridyard-fs-atomic::publish_compat_journaled</code>；默认关闭并严格保持无覆盖原子发布（遇不支持文件系统 fail-closed 返回 <code>DiskPublishUnsupportedFs</code>）。仅在显式开启后才采用带意图日志的非原子可见写入（<code>create_new</code> + 复制 <code>.part</code> + 删除 <code>.part</code>），崩溃遗留半成品将在启动时告警且<strong>绝不自动删除用户侧文件名</strong>，重试递增 <code>name (n)</code>。
            </p>
          </div>
        </section>
      </div>

      {/* R3 Diagnostic Card — Strictly separating Observed Facts vs Unknown Items */}
      <section className="gy-card" aria-label="R3 连接诊断报告">
        <div className="gy-row-between">
          <div>
            <h2 className="gy-card-title">
              <Icon name="diag" size={16} />
              <span>R3 连接诊断卡片（事实与未知严格分离）</span>
            </h2>
            <p className="gy-muted-text">
              claimedRootCause: null · guessesAllowed: false · redacted: true（绝不臆测防火墙/AP 隔离根因）
            </p>
          </div>
          {diagnosticReport !== null && (
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() =>
                void actions.copyText(
                  JSON.stringify(diagnosticReport, null, 2),
                  "已复制脱敏 R3 诊断报告",
                )
              }
            >
              <Icon name="copy" size={13} />
              <span>复制脱敏报告</span>
            </button>
          )}
        </div>

        {diagnosticReport === null ? (
          <div className="gy-empty-state">
            <Icon name="diag" size={24} />
            <strong>尚未收到针对任何目标的 R3 诊断报告</strong>
            <span className="gy-muted-text">
              前往“发现与信任”页对选定设备点击“探测”即可生成有界事实报告（零公网包）。
            </span>
          </div>
        ) : (
          <div className="gy-stack-lg">
            <div className="gy-row">
              <TierBadge tier={connTierEnumToNumber(diagnosticReport.selectedTier)} />
              <span
                className={`gy-badge ${diagnosticReport.connectionEstablished ? "gy-badge-success" : "gy-badge-neutral"}`}
              >
                {diagnosticReport.connectionEstablished ? "已建连" : "未建连"}
              </span>
              <span className="gy-badge gy-badge-neutral gy-tabular">
                速率预算 ≤{diagnosticReport.rateBudget.maxPktPerSec} pkt/s · 单次超时{" "}
                {diagnosticReport.rateBudget.perAttemptTimeoutMs} ms
              </span>
              <span className="gy-muted-text gy-mono">
                采样：{diagnosticReport.sampledAtUtc} · 留域：{diagnosticReport.retentionStatus}
              </span>
            </div>

            <div className="gy-grid-2">
              <div className="gy-card gy-card-muted">
                <h3 className="gy-card-title">已观测事实（observedFacts）</h3>
                {diagnosticReport.observedFacts.length === 0 ? (
                  <span className="gy-muted-text">无已观测事实条目。</span>
                ) : (
                  <ul className="gy-r3-list">
                    {diagnosticReport.observedFacts.map((fact, idx) => (
                      <li key={idx}>
                        <span className="gy-mono">
                          [{fact.tier} · {fact.protocol}]
                        </span>{" "}
                        {fact.target} → <strong>{fact.outcome}</strong>（
                        <span className="gy-tabular">{fact.elapsedMs} ms</span>）
                        {fact.detail ? ` — ${fact.detail}` : ""}
                      </li>
                    ))}
                  </ul>
                )}
              </div>

              <div className="gy-card gy-card-dashed">
                <h3 className="gy-card-title">未知项（unknownItems — 无法从本地判定）</h3>
                {diagnosticReport.unknownItems.length === 0 ? (
                  <span className="gy-muted-text">无额外未知项记录。</span>
                ) : (
                  <ul className="gy-r3-list">
                    {diagnosticReport.unknownItems.map((item, idx) => (
                      <li key={idx}>{item}</li>
                    ))}
                  </ul>
                )}
                <span className="gy-muted-text">
                  以上项目超出本机观测权限，GridYard-Next 不会猜测或绕过网络策略。
                </span>
              </div>
            </div>

            {diagnosticReport.guidance.length > 0 && (
              <div className="gy-stack">
                <span className="gy-label">可执行的核查建议</span>
                <ul className="gy-r3-list">
                  {diagnosticReport.guidance.map((g, idx) => (
                    <li key={idx}>{g}</li>
                  ))}
                </ul>
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
