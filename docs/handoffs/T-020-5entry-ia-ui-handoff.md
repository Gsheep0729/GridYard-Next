# T-020 5 入口 IA 桌面重构、Wave 1 联调与 G1–G14 硬拦截交接单（执行单 #5）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t020-5entry-ia-and-wave1-ui`（切自干净 `main @ e96762c`，未执行 `commit/push/merge`）
- **总体结论**：`Pass`（桌面端与 `shared` 实现 G1–G14 全 0 硬拦截；按用户裁决不改 `portal/*` 与 `panel_fingerprint.test.mjs`，门户存量单独精确锁定 `G2=15` / `G5=2`）

## 1. 交付摘要

1. **5 入口 56px 左轨与三栏响应式壳**（`main.tsx` + `styles.css`）：淘汰旧 6 Tab 与顶栏默认态胶囊；固定顺序 `会话 / 群发与队列 / 文件管理 / 手机传文件 / 设置` + 底部浅/深外观切换；会话页支持 `≥1180px`（三栏，检查器默认收起）、`960–1179px`（检查器右侧浮层）、`<960px`（列表/时间线二选一带返回 + 底部检查器）。
2. **视图拆分与子模块**（移除旧 `desktop/views.tsx`，所有视图均 `≤ 600` 行）：
   - `ConversationsView.tsx`：方案 B 双子页签（`常用`〔需要处理 + 常用设备〕/ `附近`〔未认证候选 + 底部跨网段 IP/`GY1-` 兜底〕）严格去重；首次空态双向引导（让对方找到我 + 主动添加对方与默认折叠指纹预览卡）。
   - `timeline/ConversationTimelinePane.tsx`：统一时间线（聊天 + 传输 + 系统事件按时间与 ID 合并去重）、离线按需发送不锁死（2.5s 探测失败保留草稿并诚实标「未发送（对方不在线）」）、未配对拖入待发拉起配对确认、中继禁聊保留草稿、不支持防覆盖 FS 仅提供「换一个接收文件夹」。
   - `timeline/MyDeviceSheet.tsx`、`timeline/DeviceInspector.tsx`、`timeline/InquiryPreviewCard.tsx`、`timeline/timeline_model.ts`：推荐物理 IP 置顶与虚拟/链路本地 IP 默认折叠、`GY1-` 名片与离线 QR、备注编辑 `set_peer_alias`、连接排查（事实与未知分列 + 复制 JSON）、内联解除配对确认。
   - `FanoutQueueView.tsx`：1 拖 N（≤10 台已配对设备，G11 禁选未配对/锁定并直达会话），队列分「需要处理 / 进行中 / 已完成」并明示不删磁盘文件。
   - `FilesView.tsx`（Wave 1 诚实前端骨架）：零主填充按钮，顶部接收目录条接通 B6 `pickDirectory`，单框搜索 + 7 类单源线性图标标签 + 来源/排序筛选 + 时间分组，**仅展示本次运行已完整保存文件**，无伪造历史或磁盘存在性校验。
   - `PhonePortalView.tsx`：HTTPS URL、离线二维码（`encodePortalQrSvg`，**明文 HTTP 兼容档严禁生码**）、6 位 PIN、60s 锁定倒计时、**默认展开** 64 位证书指纹核对区。
   - `SettingsView.tsx`：零主填充按钮、扁平分区（我的设备 / 文件与目录 / 外观 / 连接排查 / 高级），零工程术语。
3. **共享层与指纹折叠口径**：`shared/icons_data.ts` 新增 12 个单源线性图标；清理 `shared/{error_catalog,trust_state_view,conn_tier_badge}.ts` 内部术语与 ` · ` 分隔符（用户授权追加 `conn_tier_badge.ts`）；`FingerprintDisclosure` 在配对弹层、我的设备、检查器与预览卡默认折叠（固定文案：`展开核对完整设备指纹（64 位）`），`MismatchRevokeDialog` 与 `PhonePortalView` 证书核对区保持默认展开。
4. **门户产物同步**：经 `node scripts/build.mjs --sync-portal` 自动同步 `crates/gridyard-web-portal/src/{index.html,panel.js}`，字节一致校验通过。

## 2. 视图单文件行数表（硬上限 ≤ 600）

| 视图文件 | 精确行数 | 状态 |
| :--- | :---: | :---: |
| `apps/web-ui/desktop/views/ConversationsView.tsx` | 418 | `Pass` |
| `apps/web-ui/desktop/views/FanoutQueueView.tsx` | 338 | `Pass` |
| `apps/web-ui/desktop/views/FilesView.tsx` | 286 | `Pass` |
| `apps/web-ui/desktop/views/PhonePortalView.tsx` | 333 | `Pass` |
| `apps/web-ui/desktop/views/SettingsView.tsx` | 429 | `Pass` |

## 3. G1–G14 门禁状态（零正则削弱）

| 范围 | G1 | G2 | G3 | G4 | G5 | G6 | G7 | G8 | G9 | G10 | G11 | G12 | G13 | G14 |
| :--- | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: | :-: |
| 桌面端 + `shared` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` | `0` |
| `portal/*` 存量（按裁决未改） | `0` | `15` | `0` | — | `2` | `0` | — | — | — | `0` | — | — | — | `0` |

> 说明：因 `pages.rs:36` 含硬编码 `"明文 HTTP · 未加密"` 且本单严禁改 `.rs`，经用户确认保留 `portal/*` 与 `panel_fingerprint.test.mjs` 原样，`copy_hygiene.test.mjs` 对桌面端/shared 全 0 硬拦截、对 `portal/*` 精确锁定 `G2=15` / `G5=2`。

## 4. 实跑验证收据（Linux/x86_64）

- `python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --check` → exit `0`（`Pass`, `rootVarCount=311`, `darkVarCount=81`）
- `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal` → exit `0`（字节一致）
- `node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` → exit `0`（**`67/67 pass, 0 fail`**，含主路径与 5 类高危异常流）
- 视图行数与 `P0-SETUP` 基线哈希 → exit `0`（`VIEW_LINES` 均 `≤ 429`；`BASELINES_COUNT: 6, MISMATCHES: {}`）
- **未覆盖 / NotRun**：桌面壳 `.deb` 复打、三视口（`1280×800` / `760×540` / `390×844`）真实截图与独立小白评审、Wave 2（B18/B4/B7/B9/B11/B14/B15/B16）。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [NotRun] | 760×540 [NotRun] | 门户 390×844 [NotRun]
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass（桌面端/shared 全 0 硬拦截；`portal/*` 存量 G2=15 按裁决锁定）
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass（桌面端全 0 硬拦截；`portal/*` 存量 G5=2 按裁决锁定）
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：Pass（Wave 1 诚实骨架，无伪造 B18）
- 5 类高危异常流覆盖（未做 63 格机械断言）：已测①身份不一致锁定+默认展开双指纹+Toast隔离 ②离线按需探测不锁死+保留草稿 ③不支持 FS 无强行覆盖 ④经中继禁聊保留草稿 ⑤PIN 锁 60s 不缩短+HTTP 禁生二维码
- 回写 DESIGN.md Anti-Patterns 条目：已勾选全部剩余 6 条（共 9/9 `[x]`）
