// SPDX-License-Identifier: MIT OR Apache-2.0
// View 4: Phone Portal (手机传文件) — HTTPS URL, offline QR (STRICTLY never for plaintext HTTP),
// large 6-digit PIN, 60s lockout countdown, and DEFAULT-EXPANDED 64-hex certificate fingerprint.

import { useEffect, useState } from "react";
import type { JSX } from "react";

import { formatCountdownMs } from "../../shared/format.js";
import { PIN_LOCK_DURATION_MS } from "../../shared/pin_input.js";
import { isIpLiteral } from "../../shared/schemas.js";
import { FingerprintGrid, ProgressBar, QrCodeSvg } from "../components.js";
import { Icon } from "../icons.js";
import { portalAddresses } from "../portal_addresses.js";
import { parseMsString } from "../state.js";
import type { DesktopState } from "../state.js";
import type { ViewActions } from "./types.js";

export function PhonePortalView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const { portal, nowMs } = state;
  const portalDisabledByEnv = state.hostEnv.portal_disabled_by_env === true;
  const portalPortOverride = state.hostEnv.portal_port_override ?? null;
  const defaultPort = portal.port ?? portalPortOverride ?? state.preferences.web_portal_port;
  const [portInput, setPortInput] = useState(String(defaultPort));
  const [lanIpsInput, setLanIpsInput] = useState("");
  const [hostLocalInput, setHostLocalInput] = useState("");
  const [portalFormError, setPortalFormError] = useState<string | null>(null);

  useEffect(() => {
    setPortInput(String(portal.port ?? portalPortOverride ?? state.preferences.web_portal_port));
  }, [portal.port, portalPortOverride, state.preferences.web_portal_port]);

  const lockedUntil = parseMsString(portal.locked_until_ms);
  const lockRemainingMs = lockedUntil !== null ? Math.max(0, lockedUntil - nowMs) : 0;
  const isLocked = lockRemainingMs > 0;

  // A local deadline can hide a stale PIN but cannot confirm HTTP shutdown.
  const compat = portal.compat_enabled;
  const { https, active, pin } = portalAddresses(portal, nowMs);
  const primaryHttpsUrl = https[0] ?? null;
  const expired = compat && Number(portal.compat_expires_at_ms) <= nowMs && portal.compat_expires_at_ms !== null;

  const handleChangePort = (): void => {
    const portNum = Number(portInput.trim());
    if (!Number.isInteger(portNum) || portNum < 1024 || portNum > 65535) {
      setPortalFormError("端口范围须为 1024–65535");
      return;
    }
    setPortalFormError(null);
    if (portal.running) {
      void actions.runCommand(
        { type: "web_portal", action: { change_port: { port: portNum } } },
        `已请求切换端口至 ${portNum}`,
      );
    } else {
      void actions.setPreference("web_portal_port", portNum, `已保存默认端口 ${portNum}`);
    }
  };

  const handleRefreshCert = (): void => {
    const rawIps = lanIpsInput
      .split(/[,，\s]+/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    for (const ip of rawIps) {
      if (!isIpLiteral(ip)) {
        setPortalFormError(`非法 IP 地址：${ip}`);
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
      "已刷新证书，请重新核对 64 位指纹",
    );
  };

  return (
    <div className="gy-page-scroll">
      <div className="gy-page-inner">
        <header className="gy-view-header gy-sticky-header">
          <div>
            <h1 className="gy-view-title">手机传文件</h1>
            <p className="gy-view-subtitle">
              {compat
                ? active.length > 0 && pin
                  ? "在手机浏览器中手动输入下方 HTTP 地址，再输入独立 PIN。"
                  : "明文 HTTP 连接信息暂不可用，请先切回 HTTPS。"
                : "手机扫码即可把文件传到这台电脑，所有文件都由这台电脑接收保存。"}
            </p>
          </div>
          <div className="gy-portal-header-actions">
            {portal.running ? (
              <button
                type="button"
                className={compat ? "gy-btn" : "gy-btn gy-btn-primary"}
                disabled={state.portalBusy}
                onClick={() => void actions.setPortalRunning(false)}
              >
                <Icon name="x" size={14} />
                <span>关闭手机传文件</span>
              </button>
            ) : (
              <button
                type="button"
                className="gy-btn gy-btn-primary"
                disabled={state.portalBusy || isLocked || portalDisabledByEnv}
                onClick={() => void actions.setPortalRunning(true)}
              >
                <Icon name="phone" size={14} />
                <span>开启手机传文件</span>
              </button>
            )}
            {!compat && (
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                disabled={state.portalBusy || !portal.running || isLocked}
                onClick={() =>
                  void actions.runCommand(
                    { type: "web_portal", action: "rotate_pin" },
                    "已更换 6 位 PIN",
                  )
                }
              >
                <Icon name="refresh" size={14} />
                <span>更换 6 位 PIN</span>
              </button>
            )}
          </div>
        </header>

        {state.portalWarning && (
          <div className="gy-notice-bar gy-notice-warning" role="alert">{state.portalWarning}</div>
        )}
        {portalDisabledByEnv && (
          <div className="gy-notice-bar gy-notice-warning" role="status">
            <span>当前启动环境已禁用手机传文件功能，移除禁用环境变量后方可开启。</span>
          </div>
        )}

        {!compat && portalPortOverride !== null && !portalDisabledByEnv && (
          <div className="gy-notice-bar gy-notice-info" role="status">
            <span>
              当前会话使用环境变量临时覆盖端口{" "}
              <strong className="gy-mono gy-tabular">{portalPortOverride}</strong>
              ，不会改动已保存的默认端口。
            </span>
          </div>
        )}

        {!compat && isLocked && (
          <div className="gy-notice-bar gy-notice-danger gy-stack-sm" role="alert">
            <div className="gy-row-between">
              <strong className="gy-row">
                <Icon name="lock" size={16} />
                <span>连续输错 5 次，已锁定 60 秒</span>
              </strong>
              <span className="gy-mono gy-tabular">剩余 {formatCountdownMs(lockRemainingMs)}</span>
            </div>
            <ProgressBar
              ratio={lockRemainingMs / PIN_LOCK_DURATION_MS}
              variant="error"
              label="PIN 锁定倒计时"
            />
            <span className="gy-muted-text">当前会话已作废；请等待倒计时结束后提供新 PIN。</span>
          </div>
        )}

        <section className="gy-flat-panel" aria-label={compat ? "明文 HTTP 访问地址" : "连接地址与二维码"}>
          <div className="gy-portal-grid">
            <div className="gy-stack">
              <div className="gy-row-between">
                <span className="gy-label">当前状态</span>
                <span>{compat ? "明文 HTTP" : portal.running ? "运行中" : "未启动"}</span>
              </div>
              <div className="gy-stack-sm">
                <span className="gy-label">{compat ? "手动输入 HTTP 地址" : "访问地址"}</span>
                {active.length === 0 ? (
                  <span className="gy-muted-text">
                    {expired ? "明文访问已到期，正在核对关闭状态。" : "暂未生成可用局域网地址。"}
                  </span>
                ) : (
                  active.map((url) => (
                    <div className="gy-addr-row" key={url}>
                      <span className="gy-mono gy-tabular">{url}</span>
                      <button
                        type="button"
                        className="gy-btn gy-btn-ghost gy-btn-sm"
                        onClick={() => void actions.copyText(url, "已复制访问地址")}
                      >
                        复制
                      </button>
                    </div>
                  ))
                )}
              </div>
              <div className="gy-stack-sm">
                <span className="gy-label">{compat ? "独立 PIN（一次性 6 位）" : "一次性 6 位 PIN"}</span>
                <div className="gy-pin-display gy-mono gy-tabular">{pin ?? "------"}</div>
                {compat && active.length > 0 && (
                  <span className="gy-muted-text">
                    {pin ? "若手机提示已锁定，请等手机倒计时结束后使用此处的新 PIN。"
                      : "暂未获取独立 PIN，请勿输入 HTTPS 的 PIN。"}
                  </span>
                )}
                <span className="gy-muted-text gy-tabular">
                  累计已授权会话：{state.portalSessionsAuthorized}
                  {compat ? "（关闭明文访问后，明文会话失效）" : "（15 分钟闲置/12 小时上限）"}
                </span>
                {state.portalLastUploadNotice !== null && (
                  <span className="gy-muted-text">{state.portalLastUploadNotice}</span>
                )}
              </div>
              <div className="gy-row-between gy-wrap">
                <div className="gy-stack-sm">
                  <span className="gy-muted-text">断开全部会话会让已连接的手机退出。关闭手机传文件会同时停止接收新连接。</span>
                  <button
                    type="button"
                    className="gy-btn gy-btn-danger-outline gy-btn-sm gy-self-start"
                    disabled={!portal.running}
                    onClick={() =>
                      void actions.runCommand(
                        { type: "web_portal", action: "revoke_sessions" },
                        "已断开全部手机会话",
                      )
                    }
                  >
                    断开全部会话
                  </button>
                </div>
              </div>
            </div>

            <div className="gy-qr-center">
              {compat ? (
                <div className="gy-no-qr-box" role="note">
                  <Icon name="alert" size={20} />
                  <strong className="gy-error-text">PIN 和文件未经加密，可能被截获或篡改。</strong>
                  <span>明文 HTTP 兼容模式禁止生成二维码</span>
                </div>
              ) : primaryHttpsUrl !== null ? (
                <>
                  <QrCodeSvg
                    portalOnly
                    text={primaryHttpsUrl}
                    alt="手机传文件 HTTPS 二维码"
                  />
                  <span className="gy-muted-text">使用手机浏览器扫码打开</span>
                </>
              ) : (
                <div className="gy-no-qr-box">
                  <Icon name="qrcode" size={20} />
                  <span>{portal.running ? "请检查本机局域网地址。" : "启动后生成二维码"}</span>
                </div>
              )}
            </div>
          </div>
        </section>

        {compat ? (
          <section className="gy-flat-panel gy-stack-sm" aria-label="切回 HTTPS 后使用">
            <h2 className="gy-section-title">切回 HTTPS 后使用</h2>
            {https.length ? https.map((url) => (
              <span className="gy-muted-text gy-mono gy-tabular" key={url}>{url}</span>
            )) : <span className="gy-muted-text">暂无可用的 HTTPS 地址，请检查本机局域网连接。</span>}
          </section>
        ) : (
          <>
            <section className="gy-flat-panel" aria-label="证书指纹核对">
              <div className="gy-fp-compact">
                <FingerprintGrid
                  hex={portal.fingerprint_hex ?? ""}
                  title="手机连接证书指纹（64 位）"
                  onCopy={(val) => void actions.copyText(val, "已复制 64 位完整证书指纹")}
                />
              </div>
            </section>

            <section className="gy-flat-panel" aria-label="明文 HTTP 兼容模式">
              <div className="gy-row-between">
                <div className="gy-stack-sm">
                  <h2 className="gy-section-title">明文 HTTP 兼容模式（默认关闭）</h2>
                  <span className="gy-muted-text">
                    内容不加密，需手动输入地址并使用独立 PIN。10 分钟后自动关闭。
                  </span>
                </div>
                <button
                  type="button"
                  className="gy-btn gy-btn-sm"
                  disabled={!portal.running}
                  onClick={() => actions.dispatch({ type: "SET_HTTP_COMPAT_DIALOG", open: true })}
                >
                  临时开启明文 HTTP
                </button>
              </div>
            </section>

            <section className="gy-flat-panel" aria-label="端口与证书调整">
              <details>
                <summary className="gy-label gy-disclosure-trigger">端口与证书高级选项</summary>
                <div className="gy-stack gy-details-body">
                  <div className="gy-row">
                    <div className="gy-field">
                      <label className="gy-label" htmlFor="gy-portal-port">
                        监听端口（1024–65535）
                      </label>
                      <input
                        id="gy-portal-port"
                        inputMode="numeric"
                        className="gy-input gy-mono"
                        value={portInput}
                        onChange={(ev) => setPortInput(ev.target.value)}
                      />
                    </div>
                    <button type="button" className="gy-btn gy-btn-sm gy-btn-align-end" onClick={handleChangePort}>
                      {portal.running ? "切换端口" : "保存端口"}
                    </button>
                  </div>
                  <div className="gy-grid-2">
                    <div className="gy-field">
                      <label className="gy-label" htmlFor="gy-cert-ips">
                        刷新证书 IP（逗号分隔）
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
                        可选局域网主机名
                      </label>
                      <input
                        id="gy-cert-host"
                        className="gy-input gy-mono"
                        placeholder="例如 lab-pc.local"
                        value={hostLocalInput}
                        onChange={(ev) => setHostLocalInput(ev.target.value)}
                      />
                    </div>
                  </div>
                  {portalFormError !== null && <span className="gy-error-text">{portalFormError}</span>}
                  <div>
                    <button type="button" className="gy-btn gy-btn-sm" onClick={handleRefreshCert}>
                      刷新证书
                    </button>
                  </div>
                </div>
              </details>
            </section>
          </>
        )}
      </div>
    </div>
  );
}
