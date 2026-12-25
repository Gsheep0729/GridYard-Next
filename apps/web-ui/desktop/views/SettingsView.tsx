// SPDX-License-Identifier: MIT OR Apache-2.0
// View 5: Settings — flat sections with zero primary filled buttons, zero nested cards,
// zero engineering jargon, B6 native directory picker + validated manual fallback.

import { useEffect, useState } from "react";
import type { JSX } from "react";

import {
  isDecimalU64,
  isIpPortLiteral,
  safeAbsolutePathSchema,
} from "../../shared/schemas.js";
import { Icon } from "../icons.js";
import type {
  DesktopState,
  MaterialMode,
  ReducedMotionPreference,
  ThemePreference,
} from "../state.js";
import { partitionLanCandidates } from "../timeline/timeline_model.js";
import type { ViewActions } from "./types.js";

function toThemePreference(raw: string): ThemePreference {
  return raw === "light" || raw === "dark" ? raw : "system";
}

function toMaterialMode(raw: string): MaterialMode {
  return raw === "glass" || raw === "balanced" ? raw : "solid";
}

function toReducedMotion(raw: string): ReducedMotionPreference {
  return raw === "reduce" ? "reduce" : "auto";
}

export function SettingsView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const [dirInput, setDirInput] = useState(
    state.receiveDirOverride ?? state.hostEnv.receive_dir ?? "",
  );
  const [dirError, setDirError] = useState<string | null>(null);
  const [relayAddr, setRelayAddr] = useState("");
  const [relaySession, setRelaySession] = useState("");
  const [relayTicket, setRelayTicket] = useState("");
  const [relayExpires, setRelayExpires] = useState("");
  const [relayToken, setRelayToken] = useState("");
  const [relayRole, setRelayRole] = useState<"sender" | "receiver">("receiver");
  const [relayError, setRelayError] = useState<string | null>(null);

  useEffect(() => {
    setDirInput(state.receiveDirOverride ?? state.hostEnv.receive_dir ?? "");
  }, [state.receiveDirOverride, state.hostEnv.receive_dir]);

  const parts = partitionLanCandidates(state.hostEnv.lan_candidates);

  const handleSaveDir = async (): Promise<void> => {
    const trimmed = dirInput.trim();
    const parsed = safeAbsolutePathSchema.safeParse(trimmed);
    if (!parsed.success) {
      setDirError("请输入合法的绝对路径，且不要包含上级目录跳转");
      return;
    }
    setDirError(null);
    const ok = await actions.runCommand(
      { type: "set_receive_dir", path: parsed.data },
      "已更新接收目录",
    );
    if (ok) {
      actions.dispatch({ type: "SET_RECEIVE_DIR_LOCAL", path: parsed.data });
    }
  };

  const handleJoinRelay = (): void => {
    const addr = relayAddr.trim();
    const sid = relaySession.trim().toLowerCase();
    const tid = relayTicket.trim();
    const exp = relayExpires.trim();
    const tok = relayToken.trim().toLowerCase();
    if (!isIpPortLiteral(addr)) {
      setRelayError("请填写合法的中继地址与端口");
      return;
    }
    if (!/^[0-9a-f]{32}$/.test(sid)) {
      setRelayError("请填写 32 位十六进制会话编号");
      return;
    }
    if (tid.length === 0) {
      setRelayError("请填写票据编号");
      return;
    }
    if (!isDecimalU64(exp)) {
      setRelayError("请填写合法的到期时间戳");
      return;
    }
    if (!/^[0-9a-f]{64}$/.test(tok)) {
      setRelayError("请填写 64 位十六进制校验码");
      return;
    }
    setRelayError(null);
    void actions.runCommand(
      {
        type: "join_relay",
        relay_addr: addr,
        pairing_id: sid,
        ticket_id: tid,
        role: relayRole,
        expires_at_ms: exp,
        mac_hex: tok,
      },
      "已发起加入临时中继",
    );
  };

  return (
    <div className="gy-page-scroll">
      <div className="gy-page-inner">
        <header className="gy-view-header">
          <div>
            <h1 className="gy-view-title">设置</h1>
            <p className="gy-view-subtitle">管理我的设备、接收目录、外观、连接排查与高级选项。</p>
          </div>
        </header>

        <section className="gy-flat-panel" aria-label="我的设备">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">我的设备</h2>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => actions.dispatch({ type: "SET_MY_DEVICE_SHEET", open: true })}
            >
              查看名片与指纹
            </button>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">设备名</span>
            <span>{state.hostEnv.device_name}</span>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">推荐局域网地址</span>
            <span className="gy-mono gy-tabular">{parts.recommended?.address ?? "暂未识别"}</span>
          </div>
          <div className="gy-kv-row">
            <span className="gy-label">稳定监听端口</span>
            <span className="gy-mono gy-tabular">
              {state.listenPort !== null && state.listenPort > 0 ? String(state.listenPort) : "未启动"}
            </span>
          </div>
        </section>

        <section className="gy-flat-panel" aria-label="文件与目录">
          <h2 className="gy-section-title">文件与目录</h2>
          <div className="gy-row">
            <input
              id="gy-settings-receive-dir"
              className="gy-input gy-mono gy-input-grow"
              aria-label="接收目录路径"
              placeholder="例如 /home/user/Downloads"
              value={dirInput}
              onChange={(ev) => setDirInput(ev.target.value)}
            />
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => void actions.pickReceiveDir()}
            >
              选择文件夹
            </button>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => void handleSaveDir()}
            >
              保存路径
            </button>
          </div>
          {dirError !== null && <span className="gy-error-text">{dirError}</span>}
          <span className="gy-muted-text">接收文件均平铺原子保存，不会覆盖已有同名文件。</span>
        </section>

        <section className="gy-flat-panel" aria-label="外观">
          <h2 className="gy-section-title">外观</h2>
          <div className="gy-setting-row">
            <span className="gy-label">深浅色外观</span>
            <select
              className="gy-files-select"
              aria-label="深浅色外观"
              value={state.themePreference}
              onChange={(ev) =>
                actions.dispatch({ type: "SET_THEME", theme: toThemePreference(ev.target.value) })
              }
            >
              <option value="system">跟随系统</option>
              <option value="light">浅色</option>
              <option value="dark">深色</option>
            </select>
          </div>
          <div className="gy-setting-row">
            <span className="gy-label">界面材质</span>
            <select
              className="gy-files-select"
              aria-label="界面材质"
              value={state.materialMode}
              onChange={(ev) =>
                actions.dispatch({ type: "SET_MATERIAL", mode: toMaterialMode(ev.target.value) })
              }
            >
              <option value="solid">实色（推荐）</option>
              <option value="balanced">均衡</option>
              <option value="glass">半透明</option>
            </select>
          </div>
          <div className="gy-setting-row">
            <span className="gy-label">减弱动画效果</span>
            <select
              className="gy-files-select"
              aria-label="减弱动画效果"
              value={state.reducedMotionPreference}
              onChange={(ev) =>
                actions.dispatch({
                  type: "SET_REDUCED_MOTION",
                  pref: toReducedMotion(ev.target.value),
                })
              }
            >
              <option value="auto">跟随系统</option>
              <option value="reduce">减弱动效</option>
            </select>
          </div>
        </section>

        <section className="gy-flat-panel" aria-label="连接排查">
          <div className="gy-flat-panel-head">
            <h2 className="gy-section-title">连接排查</h2>
            {state.diagnosticReport !== null && (
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                onClick={() =>
                  void actions.copyText(
                    JSON.stringify(state.diagnosticReport, null, 2),
                    "已复制排查信息",
                  )
                }
              >
                <Icon name="copy" size={14} />
                <span>复制排查信息</span>
              </button>
            )}
          </div>
          {state.diagnosticReport === null ? (
            <span className="gy-muted-text">
              暂无排查记录。可在「会话」打开任意设备的详情面板运行排查；停止时只列已观测事实，不猜原因。
            </span>
          ) : (
            <div className="gy-grid-2">
              <div className="gy-stack-sm">
                <span className="gy-label">已观测事实</span>
                {state.diagnosticReport.observedFacts.length === 0 ? (
                  <span className="gy-muted-text">无</span>
                ) : (
                  <ul className="gy-plain-list">
                    {state.diagnosticReport.observedFacts.map((f, i) => (
                      <li key={i} className="gy-mono gy-tabular">
                        {f.target} {f.outcome}（{Math.round(f.elapsedMs)}ms）
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              <div className="gy-stack-sm">
                <span className="gy-label">无法判断</span>
                {state.diagnosticReport.unknownItems.length === 0 ? (
                  <span className="gy-muted-text">无</span>
                ) : (
                  <ul className="gy-plain-list">
                    {state.diagnosticReport.unknownItems.map((u, i) => (
                      <li key={i}>{u}</li>
                    ))}
                  </ul>
                )}
              </div>
            </div>
          )}
        </section>

        <section className="gy-flat-panel" aria-label="高级">
          <h2 className="gy-section-title">高级</h2>

          <div className="gy-setting-row">
            <div className="gy-stack-sm">
              <span className="gy-label">兼容保存方式（默认关闭）</span>
              <span className="gy-muted-text">
                仅当目标磁盘不支持防覆盖原子保存时由你手动开启；开启后写入过程可能留下半成品。
              </span>
            </div>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() =>
                void actions.toggleCompatPublishMode(!state.hostEnv.compat_publish_mode)
              }
            >
              {state.hostEnv.compat_publish_mode ? "恢复防覆盖保存" : "开启兼容保存"}
            </button>
          </div>

          <div className="gy-setting-row">
            <div className="gy-stack-sm">
              <span className="gy-label">导出配置与历史摘要</span>
              <span className="gy-muted-text">不包含本机私钥、身份密钥与配对记录。</span>
            </div>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              onClick={() => void actions.runExportBackup()}
            >
              导出摘要
            </button>
          </div>
          {state.backupManifest !== null && (
            <span className="gy-muted-text gy-tabular">
              已导出摘要：历史传输 {state.backupManifest.session_count} 条，聊天 {state.backupManifest.chat_count} 条。
            </span>
          )}

          <div className="gy-setting-row">
            <div className="gy-stack-sm">
              <span className="gy-label">临时中继宿主</span>
              <span className="gy-muted-text">
                {state.relayHost.listening
                  ? `正在监听：${state.relayHost.address ?? "未知地址"}`
                  : "未开启；仅双方无法直连且需要临时中转时开启。经中继期间不支持聊天。"}
              </span>
            </div>
            <div className="gy-row">
              <button
                type="button"
                className="gy-btn gy-btn-sm"
                disabled={state.relayHost.listening}
                onClick={() => void actions.runCommand({ type: "start_relay_host" }, "已开启临时中继宿主")}
              >
                开启
              </button>
              <button
                type="button"
                className="gy-btn gy-btn-ghost gy-btn-sm"
                disabled={!state.relayHost.listening}
                onClick={() => void actions.runCommand({ type: "stop_relay_host" }, "已停止临时中继宿主")}
              >
                停止
              </button>
            </div>
          </div>

          <details>
            <summary className="gy-label gy-relay-summary">凭票据加入临时中继</summary>
            <div className="gy-stack gy-details-body">
              <div className="gy-grid-2">
                <input
                  className="gy-input gy-mono"
                  aria-label="中继地址与端口"
                  placeholder="中继地址:端口"
                  value={relayAddr}
                  onChange={(ev) => setRelayAddr(ev.target.value)}
                />
                <input
                  className="gy-input gy-mono"
                  aria-label="会话编号"
                  placeholder="32 位会话编号"
                  value={relaySession}
                  onChange={(ev) => setRelaySession(ev.target.value)}
                />
                <input
                  className="gy-input gy-mono"
                  aria-label="票据编号"
                  placeholder="票据编号"
                  value={relayTicket}
                  onChange={(ev) => setRelayTicket(ev.target.value)}
                />
                <input
                  className="gy-input gy-mono"
                  aria-label="到期时间戳"
                  placeholder="到期时间戳"
                  value={relayExpires}
                  onChange={(ev) => setRelayExpires(ev.target.value)}
                />
                <input
                  className="gy-input gy-mono"
                  aria-label="校验码"
                  placeholder="64 位校验码"
                  value={relayToken}
                  onChange={(ev) => setRelayToken(ev.target.value)}
                />
                <select
                  className="gy-files-select"
                  aria-label="中继角色"
                  value={relayRole}
                  onChange={(ev) =>
                    setRelayRole(ev.target.value === "sender" ? "sender" : "receiver")
                  }
                >
                  <option value="sender">发送方</option>
                  <option value="receiver">接收方</option>
                </select>
              </div>
              {relayError !== null && <span className="gy-error-text">{relayError}</span>}
              <div>
                <button type="button" className="gy-btn gy-btn-sm" onClick={handleJoinRelay}>
                  加入中继
                </button>
              </div>
            </div>
          </details>

          <div className="gy-about-row gy-muted-text">
            <span>版本 {state.hostEnv.app_version}</span>
            <span className="gy-mono">{state.hostEnv.platform}</span>
            <span>仅在局域网内传输，不依赖公网服务</span>
          </div>
        </section>
      </div>
    </div>
  );
}
