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
import type { DesktopState } from "../state.js";
import type { ViewActions } from "../views/types.js";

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

  const trustedPeers = state.peerOrder
    .map((id) => state.peers[id])
    .filter((p): p is NonNullable<typeof p> => p !== undefined && p.trustState === "Trusted");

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
    const cmd = toJoinRelayCommand(decodedInvite);
    void actions.runCommand(cmd, "已发起加入临时中继").then((ok) => {
      if (ok) {
        setInvitePaste("");
        setDecodedInvite(null);
      }
    });
  };

  const handleIssueInvites = (): void => {
    const sender = state.peers[senderPeerId];
    const receiver = state.peers[receiverPeerId];
    if (sender === undefined || receiver === undefined) {
      setInviteError("请先选择发送方与接收方设备");
      return;
    }
    setInviteError(null);
    void actions.runCommand(
      {
        type: "issue_relay_invites",
        sender: peerToDtoTarget(sender),
        receiver: peerToDtoTarget(receiver),
      },
      "已生成双端临时邀请",
    );
  };

  return (
    <div className="gy-stack">
      <div className="gy-setting-row">
        <div className="gy-stack-sm">
          <span className="gy-label">临时中继宿主（仅本次运行有效）</span>
          <span className="gy-muted-text">
            {state.relayHost.listening
              ? `正在监听：${state.relayHost.address ?? "地址待就绪"}（重启后自动关闭，经中继期间不支持聊天）`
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
              value={senderPeerId}
              onChange={(ev) => setSenderPeerId(ev.target.value)}
            >
              <option value="">选择发送方设备</option>
              {trustedPeers.map((p) => (
                <option key={p.peerId} value={p.peerId}>
                  {getPeerDisplayName(state, p.peerId)}
                </option>
              ))}
            </select>
            <select
              className="gy-files-select"
              aria-label="选择接收方"
              value={receiverPeerId}
              onChange={(ev) => setReceiverPeerId(ev.target.value)}
            >
              <option value="">选择接收方设备</option>
              {trustedPeers.map((p) => (
                <option key={p.peerId} value={p.peerId}>
                  {getPeerDisplayName(state, p.peerId)}
                </option>
              ))}
            </select>
          </div>
          <div className="gy-row">
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={senderPeerId.length === 0 || receiverPeerId.length === 0}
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
                      onClick={() => void actions.copyText(code, `已复制${roleLabel}`)}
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
            <span className="gy-mono gy-tabular">到期时间：{decodedInvite.expires_at_ms}</span>
          </div>
        )}
        {inviteError !== null && <span className="gy-error-text">{inviteError}</span>}
        <div>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview || decodedInvite === null}
            onClick={handleJoinRelay}
          >
            加入临时中继
          </button>
        </div>
      </div>
    </div>
  );
}
