// SPDX-License-Identifier: MIT OR Apache-2.0
// View 5: Settings — flat sections with zero primary filled buttons, zero nested cards,
// zero engineering jargon. Controls are grouped under desktop/settings/.

import type { JSX } from "react";

import { Icon } from "../icons.js";
import { CoordServerSection } from "../settings/CoordServerSection.js";
import { PreferencesSection } from "../settings/PreferencesSection.js";
import { RelaySection } from "../settings/RelaySection.js";
import type { DesktopState } from "../state.js";
import {
  humanizeDiagnosticFact,
  humanizeDiagnosticUnknown,
} from "../timeline/timeline_model.js";
import type { ViewActions } from "./types.js";

export function SettingsView({
  state,
  actions,
}: {
  readonly state: DesktopState;
  readonly actions: ViewActions;
}): JSX.Element {
  return (
    <div className="gy-page-scroll">
      <div className="gy-page-inner">
        <header className="gy-view-header">
          <div>
            <h1 className="gy-view-title">设置</h1>
            <p className="gy-view-subtitle">
              管理设备偏好、接收目录、外观通知、校内协调服与连接排查。
            </p>
          </div>
        </header>

        <PreferencesSection state={state} actions={actions} />

        <CoordServerSection state={state} actions={actions} />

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
                <span className="gy-label">测到的连接情况</span>
                {state.diagnosticReport.observedFacts.length === 0 ? (
                  <span className="gy-muted-text">无</span>
                ) : (
                  <ul className="gy-plain-list">
                    {state.diagnosticReport.observedFacts.map((f, i) => (
                      <li key={i} className="gy-mono gy-tabular">
                        {humanizeDiagnosticFact(f.outcome)}（{Math.round(f.elapsedMs)}ms）
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              <div className="gy-stack-sm">
                <span className="gy-label">暂时测不出来的部分</span>
                {state.diagnosticReport.unknownItems.length === 0 ? (
                  <span className="gy-muted-text">无</span>
                ) : (
                  <ul className="gy-plain-list">
                    {state.diagnosticReport.unknownItems.map((u, i) => (
                      <li key={i}>{humanizeDiagnosticUnknown(u)}</li>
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
                仅当目标磁盘做不到绝不覆盖同名文件时由你手动开启；开启后若中途异常退出，文件夹里可能留下没传完的半成品文件。
              </span>
            </div>
            <button
              type="button"
              className="gy-btn gy-btn-sm"
              disabled={state.isPreview}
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
              已导出摘要：历史传输 {state.backupManifest.session_count} 条，聊天{" "}
              {state.backupManifest.chat_count} 条。
            </span>
          )}

          <RelaySection state={state} actions={actions} />

          <div className="gy-about-row gy-muted-text">
            <span>版本 {state.hostEnv.app_version}</span>
            <span className="gy-mono">
              {state.hostEnv.platform === "linux" ? "Linux" : state.hostEnv.platform}
            </span>
            <span>仅在局域网内传输，不依赖公网服务</span>
          </div>
        </section>
      </div>
    </div>
  );
}
