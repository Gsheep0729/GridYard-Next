// SPDX-License-Identifier: MIT OR Apache-2.0

import { useEffect, useRef, useState } from "react";
import type { JSX } from "react";

import { coordAddressSchema, coordPartitionSchema, coordTokenSchema } from "../../shared/schemas.js";
import type { DesktopState } from "../state.js";
import type { ViewActions } from "../views/types.js";

export function CoordServerSection({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  const current = state.coordServer;
  const active = current?.enabled ?? state.preferences.coord_server_enabled ?? false;
  const savedAddr = current?.addr ?? state.preferences.coord_server_addr ?? "";
  const savedPartition = current?.partition ?? state.preferences.coord_partition ?? "";
  const [addr, setAddr] = useState(savedAddr);
  const [partition, setPartition] = useState(savedPartition);
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const password = useRef<HTMLInputElement>(null);
  const unavailable = state.serviceStatus !== "connected" || state.isPreview;
  const edited = addr !== savedAddr || partition !== savedPartition;

  // Never transfer a pending password to a different configuration or host session.
  useEffect(() => {
    setAddr(savedAddr);
    setPartition(savedPartition);
    if (password.current) password.current.value = "";
    setFailure(null);
  }, [active, savedAddr, savedPartition, unavailable]);

  const resetDestination = (): void => {
    if (password.current) password.current.value = "";
    setFailure(null);
  };

  const configure = async (enabled: boolean): Promise<void> => {
    if (unavailable || busy) return;
    const token = enabled ? password.current?.value : undefined;
    if (password.current) password.current.value = "";
    if (enabled && !coordAddressSchema.safeParse(addr).success) {
      setFailure("请填写内网 IP 和端口，例如 192.168.1.5:35201。");
      return;
    }
    if (enabled && !coordPartitionSchema.safeParse(partition).success) {
      setFailure("分区名须为 1 到 64 个字符，只能用英文字母、数字、点、下划线或短横线。");
      return;
    }
    if (token && !coordTokenSchema.safeParse(token).success) {
      setFailure("访问口令过长，请缩短至 256 字节以内。");
      return;
    }
    setFailure(null);
    setBusy(true);
    // Closing always uses the applied configuration, even with incomplete edits.
    const ok = await actions.runCommand({
      type: "configure_coord_server",
      enabled,
      addr: enabled ? addr : savedAddr,
      partition: enabled ? partition : savedPartition,
      ...(token ? { auth_token: token } : {}),
    });
    setBusy(false);
    if (!ok) setFailure("未能确认协调服设置是否生效，请核对设置后重试。");
  };

  const status = unavailable ? "本地服务未连接"
    : !active ? "已关闭"
    : current?.state === "connected" ? "已连接"
    : current?.state === "error" ? "未连接"
    : "正在连接";
  const issue = failure ?? (current?.state !== "error" || edited ? null
    : current.error === "permission_denied"
      ? "未获准加入分区。请核对分区名和访问口令后重试。"
      : "暂时连不上协调服。请核对内网地址和端口后重试。");

  return (
    <section className="gy-flat-panel" aria-label="校内协调服">
      <div className="gy-flat-panel-head">
        <h2 className="gy-section-title">校内协调服（可选，默认关闭）</h2>
        <span className="gy-label" role="status">{status}</span>
      </div>
      <span className="gy-label">请向校内协调服管理员获取地址和分区名。开启后可在「附近」找到同分区设备，直连失败时可通过校内中继传文件。</span>
      <div className="gy-coord-fields">
        <label className="gy-stack-sm gy-label">
          校内协调服地址
          <input className="gy-input gy-mono" value={addr} placeholder="IP:端口"
            autoComplete="off" spellCheck={false} disabled={unavailable || busy}
            onChange={(e) => { setAddr(e.currentTarget.value); resetDestination(); }} />
        </label>
        <label className="gy-stack-sm gy-label">
          分区名
          <input className="gy-input" value={partition} placeholder="与对方相同的分区名"
            autoComplete="off" spellCheck={false} disabled={unavailable || busy}
            onChange={(e) => { setPartition(e.currentTarget.value); resetDestination(); }} />
        </label>
        <label className="gy-stack-sm gy-label">
          访问口令（可选）
          <input className="gy-input" ref={password} type="password" autoComplete="off"
            placeholder={active ? "重连时按需重新填写" : "无需口令可留空"}
            aria-describedby="gy-coord-notice" disabled={unavailable || busy}
            onChange={() => setFailure(null)} />
        </label>
      </div>
      <div className="gy-stack-sm gy-label" id="gy-coord-notice">
        <span>访问口令仅本次运行有效，重启后需重新填写。</span>
        <span>口令以明文发送，请仅在可信内网使用，勿填写个人密码。</span>
      </div>
      <div className="gy-flat-panel-head">
        <div aria-live="polite">
          {issue ? <span className="gy-error-text">{issue}</span>
            : active && edited && <span className="gy-label">更改尚未应用。</span>}
        </div>
        <div className="gy-row">
          {active && (
            <button type="button" className="gy-btn gy-btn-sm" disabled={unavailable || busy}
              onClick={() => void configure(true)}>
              {edited ? "应用更改" : current?.state === "error" ? "重试连接" : "重新连接"}
            </button>
          )}
          <button type="button" role="switch" aria-label="校内协调服" aria-checked={active}
            className="gy-btn gy-btn-sm" disabled={unavailable || busy}
            onClick={() => void configure(!active)}>
            {active ? "关闭协调服" : "开启并连接"}
          </button>
        </div>
      </div>
    </section>
  );
}
