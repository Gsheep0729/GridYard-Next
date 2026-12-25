// SPDX-License-Identifier: MIT OR Apache-2.0
// "My Device" sheet displaying recommended physical LAN IP, collapsed virtual IPs,
// stable listen port, default-collapsed 64-hex fingerprint, GY1- connect card, offline QR,
// and honest discovery status with 10s rescan cooldown.

import { useEffect, useRef, useState } from "react";
import type { JSX, KeyboardEvent } from "react";

import { FingerprintDisclosure, QrCodeSvg } from "../components.js";
import { Icon } from "../icons.js";
import type { DesktopState } from "../state.js";
import type { ViewActions } from "../views/types.js";
import { buildLocalConnectCard, partitionLanCandidates, sanitizeHostDisplayName } from "./timeline_model.js";

const RESCAN_COOLDOWN_MS = 10_000;

export function MyDeviceSheet({
  state,
  actions,
  onClose,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
  readonly onClose: () => void;
}): JSX.Element {
  const [showFoldedIps, setShowFoldedIps] = useState(false);
  const [showQr, setShowQr] = useState(true);
  const closeBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    const timer = window.setTimeout(() => closeBtnRef.current?.focus(), 0);
    return () => window.clearTimeout(timer);
  }, []);

  const handleKeyDown = (ev: KeyboardEvent<HTMLDivElement>): void => {
    if (ev.key === "Escape") {
      ev.preventDefault();
      onClose();
    }
  };

  const parts = partitionLanCandidates(state.hostEnv.lan_candidates);
  const connectCard = buildLocalConnectCard(state);
  const rescanRemainingMs =
    state.lastRescanAtMs !== null
      ? Math.max(0, RESCAN_COOLDOWN_MS - (state.nowMs - state.lastRescanAtMs))
      : 0;
  const rescanCooldownSec = Math.ceil(rescanRemainingMs / 1000);

  const discoveryText = state.isPreview
    ? "当前为浏览器只读预览，未开启局域网监听"
    : state.discoveryListening === false
      ? "自动发现监听未开启，可使用连接名片或输入对方 IP"
      : state.discoveryListening === true
        ? state.discoveryPortIsDefault === false
          ? "已使用备用端口监听发现（可能影响自动互见）"
          : "正在局域网内等待其他设备"
        : "正在等待本地服务上报发现状态";

  return (
    <div
      className="gy-modal-backdrop"
      role="presentation"
      onClick={(ev) => {
        if (ev.target === ev.currentTarget) {
          onClose();
        }
      }}
      onKeyDown={handleKeyDown}
    >
      <div
        className="gy-modal-sheet gy-my-device-sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="gy-my-device-title"
      >
        <div className="gy-row-between">
          <h2 id="gy-my-device-title" className="gy-modal-title">
            <Icon name="laptop" size={20} />
            <span>我的设备</span>
          </h2>
          <button
            ref={closeBtnRef}
            type="button"
            className="gy-btn gy-btn-ghost gy-btn-sm"
            aria-label="关闭我的设备面板"
            onClick={onClose}
          >
            <Icon name="x" size={16} />
          </button>
        </div>

        <div className="gy-flat-section">
          <div className="gy-kv-row">
            <span className="gy-label">设备名</span>
            <span className="gy-kv-val">{sanitizeHostDisplayName(state.hostEnv.device_name)}</span>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">稳定监听端口</span>
            <span className="gy-mono gy-tabular">
              {state.listenPort !== null && state.listenPort > 0 ? String(state.listenPort) : "未启动"}
            </span>
          </div>
        </div>

        <div className="gy-flat-section">
          <div className="gy-row-between">
            <span className="gy-label">推荐局域网地址</span>
            {parts.recommended !== null && (
              <span className="gy-subtle-tag">推荐</span>
            )}
          </div>
          {parts.recommended === null && parts.secondary.length === 0 ? (
            <span className="gy-muted-text">
              {state.isPreview
                ? "预览环境未采集本机网卡地址"
                : "暂未识别到推荐物理网卡 IP，可展开虚拟或链路本地地址查看"}
            </span>
          ) : (
            <div className="gy-stack-sm">
              {parts.recommended !== null && (
                <div className="gy-addr-row">
                  <div className="gy-addr-main">
                    <span className="gy-mono gy-tabular">{parts.recommended.address}</span>
                    <span className="gy-muted-text">{parts.recommended.interface_name}</span>
                  </div>
                  <button
                    type="button"
                    className="gy-btn gy-btn-ghost gy-btn-sm"
                    onClick={() => void actions.copyText(parts.recommended?.address ?? "", "已复制推荐地址")}
                  >
                    <Icon name="copy" size={14} />
                    <span>复制</span>
                  </button>
                </div>
              )}
              {parts.secondary.map((cand) => (
                <div className="gy-addr-row" key={`${cand.interface_name}-${cand.address}`}>
                  <div className="gy-addr-main">
                    <span className="gy-mono gy-tabular">{cand.address}</span>
                    <span className="gy-muted-text">{cand.interface_name}</span>
                  </div>
                  <button
                    type="button"
                    className="gy-btn gy-btn-ghost gy-btn-sm"
                    onClick={() => void actions.copyText(cand.address, "已复制地址")}
                  >
                    <Icon name="copy" size={14} />
                    <span>复制</span>
                  </button>
                </div>
              ))}
            </div>
          )}

          {parts.folded.length > 0 && (
            <div className="gy-disclosure">
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm gy-disclosure-trigger"
                aria-expanded={showFoldedIps}
                onClick={() => setShowFoldedIps((prev) => !prev)}
              >
                <Icon name={showFoldedIps ? "chevron-down" : "chevron-right"} size={14} />
                <span>展开虚拟或链路本地地址（{parts.folded.length}）</span>
              </button>
              {showFoldedIps && (
                <div className="gy-stack-sm">
                  {parts.folded.map((cand) => (
                    <div className="gy-addr-row" key={`${cand.interface_name}-${cand.address}`}>
                      <div className="gy-addr-main">
                        <span className="gy-mono gy-tabular">{cand.address}</span>
                        <span className="gy-muted-text">
                          {cand.interface_name}（{cand.kind === "virtual" ? "虚拟网卡" : "链路本地"}）
                        </span>
                      </div>
                      <button
                        type="button"
                        className="gy-btn gy-btn-ghost gy-btn-sm"
                        onClick={() => void actions.copyText(cand.address, "已复制地址")}
                      >
                        复制
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </div>

        <div className="gy-flat-section">
          <div className="gy-row-between">
            <span className="gy-label">发现状态</span>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview || rescanCooldownSec > 0}
              onClick={() => void actions.rescanPeers()}
            >
              <Icon name="refresh" size={14} />
              <span>{rescanCooldownSec > 0 ? `重新扫描（${rescanCooldownSec}s）` : "重新扫描"}</span>
            </button>
          </div>
          <span className="gy-muted-text">{discoveryText}</span>
        </div>

        <div className="gy-flat-section">
          <div className="gy-row-between">
            <span className="gy-label">连接名片与二维码</span>
            {connectCard !== null && (
              <div className="gy-row">
                <button
                  type="button"
                  className="gy-btn gy-btn-ghost gy-btn-sm"
                  onClick={() => setShowQr((prev) => !prev)}
                >
                  <Icon name="qrcode" size={14} />
                  <span>{showQr ? "隐藏二维码" : "显示二维码"}</span>
                </button>
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  onClick={() => void actions.copyText(connectCard, "已复制连接名片")}
                >
                  <Icon name="copy" size={14} />
                  <span>复制我的名片</span>
                </button>
              </div>
            )}
          </div>
          {connectCard === null ? (
            <span className="gy-muted-text">等待本地服务就绪并获取局域网地址后生成连接名片。</span>
          ) : (
            <div className="gy-stack-sm">
              <div className="gy-card-code-box gy-mono">{connectCard}</div>
              {showQr && (
                <div className="gy-qr-center">
                  <QrCodeSvg text={connectCard} alt="我的连接名片离线二维码" />
                  <span className="gy-muted-text">对方扫码或粘贴后须先核对配对码才能建立配对</span>
                </div>
              )}
            </div>
          )}
        </div>

        <div className="gy-flat-section">
          <FingerprintDisclosure
            hex={state.deviceId ?? ""}
            title="本机完整 64 位设备指纹"
            defaultExpanded={false}
            onCopy={(val) => void actions.copyText(val, "已复制完整设备指纹")}
          />
        </div>
      </div>
    </div>
  );
}
