// SPDX-License-Identifier: MIT OR Apache-2.0
// B11 14-key preference panel extracted from SettingsView to keep view files <= 600 lines.

import { useEffect, useState } from "react";
import type { JSX } from "react";

import { formatBytes } from "../../shared/format.js";
import { safeAbsolutePathSchema } from "../../shared/schemas.js";
import type { PreferenceKey } from "../../shared/schemas.js";
import type { DesktopState } from "../state.js";
import { partitionLanCandidates, sanitizeHostDisplayName } from "../timeline/timeline_model.js";
import type { ViewActions } from "../views/types.js";
import {
  QUOTA_UNALIGNED_HINT,
  bytesToQuotaInput,
  isQuotaInputUnaligned,
  quotaInputToBytes,
} from "./quota_format.js";
import type { QuotaUnit } from "./quota_format.js";

export function PreferencesSection({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const prefs = state.preferences;
  const [dirInput, setDirInput] = useState(
    state.receiveDirOverride ?? state.hostEnv.receive_dir ?? "",
  );
  const [dirError, setDirError] = useState<string | null>(null);
  const [deviceNameInput, setDeviceNameInput] = useState(
    prefs.device_name ?? state.hostEnv.device_name,
  );
  const [listenPortInput, setListenPortInput] = useState(
    prefs.listen_port !== null ? String(prefs.listen_port) : "",
  );
  const initialQuota = bytesToQuotaInput(prefs.resume_quota_bytes);
  const [quotaAmount, setQuotaAmount] = useState(initialQuota.amount);
  const [quotaUnit, setQuotaUnit] = useState<QuotaUnit>(initialQuota.unit);
  const [ttlInput, setTtlInput] = useState(String(prefs.resume_ttl_hours));
  const [fieldError, setFieldError] = useState<string | null>(null);

  useEffect(() => {
    setDirInput(state.receiveDirOverride ?? state.hostEnv.receive_dir ?? "");
  }, [state.receiveDirOverride, state.hostEnv.receive_dir, state.portal.running]);

  useEffect(() => {
    setDeviceNameInput(prefs.device_name ?? state.hostEnv.device_name);
  }, [prefs.device_name, state.hostEnv.device_name]);

  useEffect(() => {
    setListenPortInput(prefs.listen_port !== null ? String(prefs.listen_port) : "");
  }, [prefs.listen_port]);

  useEffect(() => {
    const nextQuota = bytesToQuotaInput(prefs.resume_quota_bytes);
    setQuotaAmount(nextQuota.amount);
    setQuotaUnit(nextQuota.unit);
  }, [prefs.resume_quota_bytes]);

  useEffect(() => {
    setTtlInput(String(prefs.resume_ttl_hours));
  }, [prefs.resume_ttl_hours]);

  const parts = partitionLanCandidates(state.hostEnv.lan_candidates);
  const quotaUnaligned = isQuotaInputUnaligned(prefs.resume_quota_bytes);

  const savePref = async (key: PreferenceKey, value: unknown, okToast: string): Promise<void> => {
    setFieldError(null);
    const ok = await actions.setPreference(key, value, okToast);
    if (!ok) {
      setFieldError("设置保存失败，请核对输入格式与当前运行状态");
    }
  };

  const handleSaveDir = async (): Promise<void> => {
    const trimmed = dirInput.trim();
    const parsed = safeAbsolutePathSchema.safeParse(trimmed);
    if (!parsed.success) {
      setDirError("请输入合法的绝对路径，且不要包含上级目录跳转");
      return;
    }
    if (state.portal.running) {
      setDirError("请先关闭手机传文件后再更换接收目录");
      return;
    }
    setDirError(null);
    const ok = await actions.setPreference("receive_dir", parsed.data, "已更新接收目录");
    if (ok) {
      actions.dispatch({ type: "SET_RECEIVE_DIR_LOCAL", path: parsed.data });
    }
  };

  const handleSaveDeviceName = (): void => {
    const trimmed = deviceNameInput.trim();
    const bytes = new TextEncoder().encode(trimmed).byteLength;
    if (trimmed.length === 0 || bytes > 64) {
      setFieldError("设备名须非空且不超过 64 字节");
      return;
    }
    void savePref("device_name", trimmed, "已保存设备名");
  };

  const handleSaveListenPort = (): void => {
    const portNum = Number(listenPortInput.trim());
    if (!Number.isInteger(portNum) || portNum < 1024 || portNum > 65535) {
      setFieldError("稳定监听端口须为 1024–65535 的整数");
      return;
    }
    void savePref("listen_port", portNum, "已保存稳定监听端口（下次启动生效）");
  };

  const handleSaveResumePolicy = (): void => {
    const converted = quotaInputToBytes(quotaAmount, quotaUnit);
    const ttlNum = Number(ttlInput.trim());
    if (!converted.ok) {
      setFieldError(converted.error);
      return;
    }
    if (!Number.isInteger(ttlNum) || ttlNum < 1 || ttlNum > 8760) {
      setFieldError("续传保留小时须为 1–8760 的整数");
      return;
    }
    void (async () => {
      const okQuota = await actions.setPreference("resume_quota_bytes", converted.bytes);
      const okTtl = okQuota && await actions.setPreference("resume_ttl_hours", ttlNum, "已保存续传策略，下次启动生效。");
      if (!okQuota || !okTtl) {
        setFieldError("部分续传设置未能保存，请稍后重试");
      } else {
        setFieldError(null);
      }
    })();
  };

  return (
    <>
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
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-device-name">设备名</label>
          <div className="gy-row">
            <input
              id="gy-pref-device-name"
              className="gy-input"
              value={deviceNameInput}
              onChange={(ev) => setDeviceNameInput(ev.target.value)}
            />
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview}
              onClick={handleSaveDeviceName}
            >
              保存
            </button>
          </div>
        </div>
        <div className="gy-kv-row">
          <span className="gy-label">当前显示名</span>
          <span>{sanitizeHostDisplayName(prefs.device_name ?? state.hostEnv.device_name)}</span>
        </div>
        <div className="gy-kv-row">
          <span className="gy-label">推荐局域网地址</span>
          <span className="gy-mono gy-tabular">{parts.recommended?.address ?? "暂未识别"}</span>
        </div>
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-listen-port">稳定监听端口（下次启动生效）</label>
          <div className="gy-row">
            <input
              id="gy-pref-listen-port"
              inputMode="numeric"
              className="gy-input gy-mono"
              placeholder={state.listenPort !== null ? String(state.listenPort) : "1024–65535"}
              value={listenPortInput}
              onChange={(ev) => setListenPortInput(ev.target.value)}
            />
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview}
              onClick={handleSaveListenPort}
            >
              保存
            </button>
          </div>
        </div>
      </section>

      <section className="gy-flat-panel" aria-label="文件与目录">
        <h2 className="gy-section-title">文件与目录</h2>
        <div className="gy-row gy-wrap">
          <input
            id="gy-settings-receive-dir"
            className="gy-input gy-mono gy-input-grow"
            aria-label="接收目录路径"
            placeholder="例如 /home/user/Downloads"
            value={dirInput}
            disabled={state.portal.running || state.isPreview}
            aria-describedby="gy-dir-policy"
            onChange={(ev) => setDirInput(ev.target.value)}
          />
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.portal.running || state.isPreview}
            aria-describedby="gy-dir-policy"
            onClick={() => void actions.pickReceiveDir()}
          >
            选择文件夹
          </button>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.portal.running || state.isPreview}
            aria-describedby="gy-dir-policy"
            onClick={() => void handleSaveDir()}
          >
            保存路径
          </button>
        </div>
        {dirError !== null && <span className="gy-error-text">{dirError}</span>}
        <span className="gy-muted-text" id="gy-dir-policy">
          {state.portal.running
            ? "请先关闭手机传文件，再更改接收目录。"
            : "文件直接保存到这个文件夹，绝不覆盖已有的同名文件。"}
        </span>

        <div className="gy-grid-2">
          <div className="gy-field">
            <label className="gy-label" htmlFor="gy-pref-quota">续传配额（当前 {formatBytes(prefs.resume_quota_bytes)}）</label>
            <div className="gy-quota-input-group">
              <input
                id="gy-pref-quota"
                className="gy-input gy-mono gy-input-grow"
                inputMode="numeric"
                value={quotaAmount}
                onChange={(ev) => setQuotaAmount(ev.target.value)}
              />
              <select
                id="gy-pref-quota-unit"
                className="gy-files-select gy-quota-unit-select"
                aria-label="续传配额单位"
                value={quotaUnit}
                onChange={(ev) => setQuotaUnit(ev.target.value === "MiB" ? "MiB" : "GiB")}
              >
                <option value="GiB">GiB</option>
                <option value="MiB">MiB</option>
              </select>
            </div>
            {quotaUnaligned && (
              <span className="gy-muted-text" role="note">{QUOTA_UNALIGNED_HINT}</span>
            )}
          </div>
          <div className="gy-field">
            <label className="gy-label" htmlFor="gy-pref-ttl">续传保留时间（1–8760 小时）</label>
            <input
              id="gy-pref-ttl"
              inputMode="numeric"
              className="gy-input gy-mono"
              value={ttlInput}
              onChange={(ev) => setTtlInput(ev.target.value)}
            />
          </div>
        </div>
        <div className="gy-row">
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview}
            onClick={handleSaveResumePolicy}
          >
            保存续传策略
          </button>
        </div>
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-retention">未知路径保留策略</label>
          <select
            id="gy-pref-retention"
            className="gy-files-select"
            value={prefs.unknown_retention_path_policy}
            onChange={(ev) =>
              void savePref("unknown_retention_path_policy", ev.target.value, "已更新保留策略")
            }
          >
            <option value="block">默认拦截</option>
            <option value="ask">每次询问</option>
            <option value="allow">允许</option>
          </select>
        </div>
      </section>

      <section className="gy-flat-panel" aria-label="外观与通知">
        <h2 className="gy-section-title">外观与通知</h2>
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-appearance">深浅色外观</label>
          <select
            id="gy-pref-appearance"
            className="gy-files-select"
            value={prefs.appearance}
            onChange={(ev) => {
              const v = ev.target.value;
              if (v === "system" || v === "light" || v === "dark") {
                if (state.isPreview) actions.dispatch({ type: "SET_THEME", theme: v });
                else {
                  void savePref("appearance", v, "已保存外观设置");
                }
              }
            }}
          >
            <option value="system">跟随系统</option>
            <option value="light">浅色</option>
            <option value="dark">深色</option>
          </select>
        </div>
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-material">界面材质</label>
          <select
            id="gy-pref-material"
            className="gy-files-select"
            value={prefs.material_mode}
            onChange={(ev) => {
              const v = ev.target.value;
              if (v === "auto" || v === "glass" || v === "solid") {
                const resolved =
                  v === "auto"
                    ? state.hostEnv.dmabuf_disabled
                      ? "solid"
                      : state.hostEnv.default_material
                    : v;
                if (state.isPreview) actions.dispatch({ type: "SET_MATERIAL", mode: resolved });
                else {
                  void savePref("material_mode", v, "已保存材质设置");
                }
              }
            }}
          >
            <option value="auto">跟随系统</option>
            <option value="solid">实色（推荐）</option>
            <option value="glass">半透明</option>
          </select>
        </div>
        <div className="gy-setting-row">
          <label className="gy-label" htmlFor="gy-pref-motion">动效偏好</label>
          <select
            id="gy-pref-motion"
            className="gy-files-select"
            value={prefs.motion}
            onChange={(ev) => {
              const v = ev.target.value;
              if (v === "auto" || v === "reduced") {
                if (state.isPreview) actions.dispatch({
                  type: "SET_REDUCED_MOTION",
                  pref: v === "reduced" ? "reduce" : "auto",
                });
                else {
                  void savePref("motion", v, "已保存动效设置");
                }
              }
            }}
          >
            <option value="auto">跟随系统</option>
            <option value="reduced">减弱动效</option>
          </select>
        </div>
        <div className="gy-setting-row">
          <div className="gy-stack-sm">
            <label className="gy-label" htmlFor="gy-pref-privacy">后台通知内容</label>
            <span className="gy-muted-text">
              隐藏内容时仅显示通用提示，不含发送方、文件名或消息正文。
            </span>
          </div>
          <select
            id="gy-pref-privacy"
            className="gy-files-select"
            value={prefs.notification_privacy}
            onChange={(ev) =>
              void savePref("notification_privacy", ev.target.value, "已更新通知隐私")
            }
          >
            <option value="hide_content">隐藏内容（默认）</option>
            <option value="show_sender_and_count">仅显示发送方与数量</option>
          </select>
        </div>
        <div className="gy-setting-row">
          <div className="gy-stack-sm">
            <span className="gy-label">自动刷新在线状态</span>
            <span className="gy-muted-text">
              前台每 60 秒轻探近 30 天已配对设备；关闭后仍可手动刷新。
            </span>
          </div>
          <button
            type="button"
            className="gy-btn gy-btn-sm"
            disabled={state.isPreview}
            onClick={() =>
              void savePref(
                "presence_auto_refresh",
                !prefs.presence_auto_refresh,
                prefs.presence_auto_refresh ? "已关闭自动刷新" : "已开启自动刷新",
              )
            }
          >
            {state.unreadablePreference !== null
              ? prefs.presence_auto_refresh ? "关闭自动刷新" : "开启自动刷新"
              : prefs.presence_auto_refresh ? "已开启" : "已关闭"}
          </button>
        </div>
        {fieldError !== null && <span className="gy-error-text">{fieldError}</span>}
      </section>
    </>
  );
}
