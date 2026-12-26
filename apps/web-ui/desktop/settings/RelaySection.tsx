// SPDX-License-Identifier: MIT OR Apache-2.0
// B9 session-level temporary relay host controls, GYR1- invite display/QR, and single-box invite join.

import { useState } from "react";
import type { JSX } from "react";

import {
  decodeRelayInvite,
  RelayInviteFormatError,
  toJoinRelayCommand,
} from "../../shared/relay_invite.js";
import type { RelayInvitePayload } from "../../shared/relay_invite.js";
import { QrCodeSvg } from "../components.js";
import { Icon } from "../icons.js";
import { getPeerDisplayName, peerToDtoTarget } from "../state.js";
import type { DesktopState, PeerEntry } from "../state.js";
import type { ViewActions } from "../views/types.js";

export function relayEndpoints(
  state: DesktopState, senderId: string, receiverId: string,
): readonly [PeerEntry, PeerEntry] | null {
  // The host runs until stopped. Only issued invitations expire after 60 seconds.
  if (state.isPreview || !state.relayHost.listening || state.trustStoreState !== "healthy" || senderId === receiverId) return null;
  const valid = (peer: PeerEntry | undefined): peer is PeerEntry =>
    peer?.trustState === "Trusted" && peer.peerId !== state.deviceId && peer.tcpPort > 0 && peer.addresses.length > 0;
  const sender = state.peers[senderId];
  const receiver = state.peers[receiverId];
  return valid(sender) && valid(receiver) ? [sender, receiver] : null;
}

export function inviteActive(code: string, nowMs: number): boolean {
  try {
    return BigInt(decodeRelayInvite(code).expires_at_ms) > BigInt(nowMs);
  } catch {
    return false;
  }
}

export function RelaySection({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [invitePaste, setInvitePaste] = useState("");
  const [decodedInvite, setDecodedInvite] = useState<RelayInvitePayload | null>(null);
  const [inviteError, setInviteError] = useState<string | null>(null);
  const [senderPeerId, setSenderPeerId] = useState("");
  const [receiverPeerId, setReceiverPeerId] = useState("");
  const [showQrRole, setShowQrRole] = useState<"sender" | "receiver" | null>(null);

  const [busy, setBusy] = useState(false);
  const canIssue = !busy && relayEndpoints(state, senderPeerId, receiverPeerId) !== null;
  const remainingSeconds = decodedInvite
    ? (BigInt(decodedInvite.expires_at_ms) - BigInt(state.nowMs) + 999n) / 1000n : 0n;
  const expired = decodedInvite !== null && remainingSeconds <= 0n;
  const trustedPeers = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is NonNullable<typeof p> => p !== undefined && p.trustState === "Trusted" && state.trustStoreState === "healthy" && p.addresses.length > 0 && p.tcpPort > 0 && p.peerId !== state.deviceId);

  const handleDecodePaste = (nextValue: string): void => {
    setInvitePaste(nextValue);
    const trimmed = nextValue.trim();
    if (trimmed.length === 0) {
      setDecodedInvite(null);
      setInviteError(null);
      return;
    }
    try {
      const parsed = decodeRelayInvite(trimmed);
      setDecodedInvite(parsed);
      setInviteError(null);
    } catch (err) {
      setDecodedInvite(null);
      setInviteError(err instanceof RelayInviteFormatError ? err.message : "邀请码格式无效");
    }
  };

  const handleJoinRelay = (): void => {
    if (decodedInvite === null) {
      setInviteError("请先粘贴有效的 GYR1- 邀请码");
      return;
    }
    if (busy || state.isPreview || state.trustStoreState !== "healthy" || !inviteActive(invitePaste.trim(), Date.now())) return;
    setBusy(true);
    const cmd = toJoinRelayCommand(decodedInvite);
    void actions.runCommand(cmd, "已发起加入临时中继").then((ok) => {
      setBusy(false);
      if (ok) {
        setInvitePaste("");
        setDecodedInvite(null);
      }
    });
  };

  const handleIssueInvites = (): void => {
    const pair = relayEndpoints(state, senderPeerId, receiverPeerId);
    if (!pair || busy) return;
    const [sender, receiver] = pair;
    setInviteError(null);
    setBusy(true);
    setShowQrRole(null);
    actions.dispatch({ type: "CLEAR_ISSUED_RELAY_INVITES" });
    void actions.runCommand(
      {
        type: "issue_relay_invites",
        sender: peerToDtoTarget(sender),
        receiver: peerToDtoTarget(receiver),
      },
      "已生成双端临时邀请",
    ).finally(() => setBusy(false));
  };

  return (
    <div className="gy-stack">
      <div className="gy-setting-row">
        <div className="gy-stack-sm">
          <span className="gy-label">临时中继宿主（仅本次运行有效）</span>
          <span className="gy-muted-text">
            {state.relayHost.listening
              ? `正在监听：${state.relayHost.address ?? "地址待就绪"}（重启后自动关闭，聊天需双方在本次连接中开启）`
              : "默认关闭，不会跨重启保留；仅在双方无法直连且需要临时中转时手动开启。"}
          </span>
        </div>
        <div className="gy-row">
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview || state.relayHost.listening}
            onClick={() =>
              void actions.runCommand({ type: "start_relay_host" }, "已开启临时中继宿主")
            }
          >
            开启
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview || !state.relayHost.listening}
            onClick={() =>
              void actions.runCommand({ type: "stop_relay_host" }, "已停止临时中继宿主")
            }
          >
            停止
          </button>
        </div>
      </div>

      {state.relayHost.listening && (
        <div className="gy-stack-sm" aria-label="签发中继邀请">
          <span className="gy-label">签发双端整串邀请（60 秒有效）</span>
          <div className="gy-grid-2">
            <select
              className="gy-files-select"
              aria-label="选择发送方"
              disabled={busy}
              value={senderPeerId}
              onChange={(ev) => { setSenderPeerId(ev.target.value); actions.dispatch({ type: "CLEAR_ISSUED_RELAY_INVITES" }); }}
            >
              <option value="">选择发送方设备</option>
              {trustedPeers.map((p) => (
                <option key={p.peerId} value={p.peerId} disabled={p.peerId === receiverPeerId}>
                  {getPeerDisplayName(state, p.peerId)}
                </option>
              ))}
            </select>
            <select
              className="gy-files-select"
              aria-label="选择接收方"
              disabled={busy}
              value={receiverPeerId}
              onChange={(ev) => { setReceiverPeerId(ev.target.value); actions.dispatch({ type: "CLEAR_ISSUED_RELAY_INVITES" }); }}
            >
              <option value="">选择接收方设备</option>
              {trustedPeers.map((p) => (
                <option key={p.peerId} value={p.peerId} disabled={p.peerId === senderPeerId}>
                  {getPeerDisplayName(state, p.peerId)}
                </option>
              ))}
            </select>
          </div>
          <div className="gy-row">
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={!canIssue}
              onClick={handleIssueInvites}
            >
              生成 GYR1- 邀请
            </button>
            {(state.issuedRelayInvites.sender !== null ||
              state.issuedRelayInvites.receiver !== null) && (
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                onClick={() => {
                  setShowQrRole(null);
                  actions.dispatch({ type: "CLEAR_ISSUED_RELAY_INVITES" });
                }}
              >
                清除邀请显示
              </button>
            )}
          </div>

          {(["sender", "receiver"] as const).map((role) => {
            const code = state.issuedRelayInvites[role];
            if (code === null) return null;
            const roleLabel = role === "sender" ? "发送方邀请" : "接收方邀请";
            if (!inviteActive(code, state.nowMs) || state.trustStoreState !== "healthy" ||
              (senderPeerId && receiverPeerId && !relayEndpoints(state, senderPeerId, receiverPeerId))) {
              return <span key={role} className="gy-muted-text">{roleLabel}已失效，请重新选择设备并生成邀请。</span>;
            }
            return (
              <div className="gy-stack-sm" key={role}>
                <div className="gy-row-between gy-wrap">
                  <div className="gy-stack-xs">
                    <span className="gy-label">{roleLabel}</span>
                    <span className="gy-muted-text">已生成一次性邀请码，为防旁观不直接回显</span>
                  </div>
                  <div className="gy-row">
                    <button
                      type="button"
                      className="gy-btn gy-btn-sm"
                      onClick={() => { if (inviteActive(code, Date.now())) void actions.copyText(code, `已复制${roleLabel}`); }}
                    >
                      <Icon name="copy" size={14} />
                      <span>复制整串</span>
                    </button>
                    <button
                      type="button"
                      className="gy-btn gy-btn-sm"
                      onClick={() => setShowQrRole((cur) => (cur === role ? null : role))}
                    >
                      <Icon name="qrcode" size={14} />
                      <span>{showQrRole === role ? "收起二维码" : "二维码"}</span>
                    </button>
                  </div>
                </div>
                {showQrRole === role && (
                  <div className="gy-qr-center">
                    <QrCodeSvg text={code} alt={`${roleLabel}二维码`} />
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      <div className="gy-stack-sm" aria-label="加入临时中继">
        <label className="gy-label" htmlFor="gy-relay-invite">
          粘贴整串邀请加入临时中继
        </label>
        <textarea
          id="gy-relay-invite"
          className="gy-input gy-mono"
          rows={2}
          aria-label="GYR1- 邀请码"
          placeholder="粘贴对方分享的 GYR1- 整串邀请码"
          readOnly={busy}
          value={invitePaste}
          onChange={(ev) => handleDecodePaste(ev.target.value)}
        />
        <span className="gy-muted-text">
          邀请凭据仅在本地解析确认，不会写入日志或弹出内容提示。
        </span>
        {decodedInvite !== null && (
          <div className="gy-stack-sm" aria-label="邀请信息核对">
            <span className="gy-label">已解析，请核对后加入</span>
            <span className="gy-mono gy-tabular">中继地址：{decodedInvite.relay_addr}</span>
            <span className="gy-mono gy-tabular">
              身份：{decodedInvite.role === "sender" ? "发送方" : "接收方"}
            </span>
            <span className="gy-mono gy-tabular">
              {expired ? "邀请已过期，请向对方索取新邀请。" : `剩余 ${remainingSeconds} 秒`}
            </span>
          </div>
        )}
        {inviteError !== null && <span className="gy-error-text">{inviteError}</span>}
        <div>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview || busy || state.trustStoreState !== "healthy" || decodedInvite === null || expired}
            onClick={handleJoinRelay}
          >
            加入临时中继
          </button>
        </div>
      </div>
    </div>
  );
}
