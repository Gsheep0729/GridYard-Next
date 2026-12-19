# GridYard-Next Desktop Shell UI Preview (`desktop-tauri-ui-preview`)

> **Phase 0 诚实声明**：本目录是用于设计验证、交互走查与 Schema 契约演练的**纯前端内存模拟桌面壳预览**。不含真实 Tauri/Rust 后端、真实网络传输、真实 SQLite 写入或磁盘原子发布操作；全部命令与事件均在浏览器内存中通过 `ui-design-system-lab/dist/components/ipc_schemas.js` 做 fail-closed 校验。

## 同源复用

- 设计 Token：`/design/tokens.css`（严禁裸色与 `--gy-raw-*`）
- 共享组件库（全 9 模块，经白名单 `/kit/*.js` 引入）：
  1. `conn_tier_badge.js` — Tier 0–4 元数据、`DEC-016` 直连禁聊判据与 R3 事实/未知项模型
  2. `fingerprint_grid.js` — 64 位小写 hex 校验、16 组切分与错配 diff
  3. `ime_guard.js` — 4 重 IME 组合态防误发守卫
  4. `modal_sheet.js` — 焦点陷阱、高危 `alertdialog` 禁背景点击与焦点恢复状态机
  5. `pin_input.js` — 6 位 PIN 输入、粘贴、退格、5 次错误锁定 60 秒倒计时状态机
  6. `toast_queue.js` — 有限队列去重、TTL 与切页/开弹窗清理
  7. `transfer_reducer.js` — 世代守卫、量化 `scaleX` 进度与禁止强行覆盖/无回滚状态机
  8. `trust_state_view.js` — `trust_pins.json` 展示映射与 fail-closed 状态转移校验
  9. `ipc_schemas.js` — 内存级 Tauri Command/Event、Web 门户与备份清单运行时 Schema 校验与单调世代门

## 6 大桌面视图

1. **设备与信任（`peers`）**：4 态/6 态信任视图、64-hex `8×4` 指纹网格与 `[≠]` 错配高亮、带外确认勾选框 + `verify_trust_pin`、Tier 0–4 探测与 R3 事实/未知项诊断。
2. **传输队列（`transfers`）**：`transfer_reducer` 驱动、`transform: scaleX(...)` 进度条、`12-choose-10` 默认折叠（显示 10 项 + “展开其余 2 项”）、接受/拒绝/取消与诚实终态。
3. **直连聊天（`chat`）**：顶部常驻 Tier 0–4 动态切换条、Tier ≥ 2 按 `DEC-016` 强制禁聊并保留草稿、4 重 IME 防误发与拦截计数演练。
4. **Web 门户（`portal`）**：本地自签 HTTPS 默认开启、6 位 PIN 轮换与输入校验、`423 Locked` 倒计时环（带 `s` 单位）、可选 HTTP 兼容模式高危弹窗确认。
5. **历史与备份（`backup`）**：SQLite WAL 摘要、本机私钥/身份密钥/`trust_pins.json` 物理隔离排除声明、`export_backup` 与 `backupManifestSchema` 敏感键夹带 fail-closed 演示。
6. **设置与诊断（`settings`）**：三级材质（`glass` / `balanced` / `solid`，标注 Linux 禁用 DMABUF 实底无模糊模式）与明暗主题切换、接收目录选择、`DiskPublishUnsupportedFs` `alertdialog` 阻断弹窗（严禁强制覆盖，含 `document` 级焦点陷阱）及 IPC 桥接实时统计与演练。

## 离线构建与验证

```bash
# 1. 类型检查与编译
/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node \
  target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc \
  -p docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/tsconfig.json --noEmit

/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node \
  target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc \
  -p docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/tsconfig.json

# 2. 自测与全量无头 Chrome/Firefox 验证
python3 -I docs/phase0/workspace/checks/verify_desktop_ui_preview.py --self-test
python3 -I docs/phase0/workspace/checks/verify_desktop_ui_preview.py \
  --root "$PWD" --output-dir target/phase0/t008-runs/desktop-preview
```
