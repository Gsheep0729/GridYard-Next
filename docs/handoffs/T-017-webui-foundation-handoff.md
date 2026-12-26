# T-017 轨道 B：执行单 #2 纯前端底座与 G1–G14 门禁交接单

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t017-webui-foundation`（切自干净 `main @ 286095b`，未执行 `commit/push/merge`）
- **总体结论**：`Pass`（零 DEC 纯前端底座与 G1–G14 门禁全部实跑通过；未涉及 `.rs`、锁文件、正式 DEC 或 `THIRD_PARTY_NOTICES.md`）

## 1. 交付摘要（6 项）

1. **分支核验**：确认 `main @ 286095b` 且工作树干净后切出 `feat/t017-webui-foundation`。
2. **单一图标数据源（G6）**：新建纯数据模块 `apps/web-ui/shared/icons_data.ts`（无 DOM/React，合并 45 图标并保留 `docs/design/brand/gridyard-mono.svg` 官方双 path、`viewBox="0 0 256 256"`；常规图标统一 `viewBox="0 0 24 24"`、`stroke-width=1.6`、`currentColor`）。`shared/icons.ts`、`desktop/icons.tsx`（保留 `DesktopIconName`）、`portal/icons.ts` 全部收敛为薄渲染器。
3. **F9（G7）**：`docs/design/tokens.json` 中 `--gy-z-toast` 由 `400` 改为 `250` 并同步 `tokens.css` / `tokens.generated.ts`（`0 < 100 < 200 < 250 < 300`）；`main.tsx` 与 `ToastStack` 落实高危 `alertdialog`（`HttpCompatAlertDialog` / `MismatchRevokeDialog`）打开时普通 Toast 只排队不渲染，`toast_queue.ts` 新增 `getVisibleToasts`。
4. **F10（G8）**：`TOAST_AUTO_DISMISS_MS` 由 `2600` 改为 `4000`，补齐 `3999ms` 存活 / `4000ms` 过期单测。
5. **F11（G12）**：`HttpCompatAlertDialog` 新增 `httpsUrls?: readonly string[]`（`main.tsx` 传入 `state.portal.urls`），仅展示带端口 `https://...:<port>` 切回地址，无二维码、无“安全”字样。
6. **F13（G9）& B8（G11）**：移除 `FingerprintGrid` 单元格 `" [≠]"` 与 `MismatchRevokeDialog` 标题提示，差异仅由 `gy-fp-cell-diff` 与完整 `aria-label` 表达；`trust_state_view.ts` 导出 `canSelectFanoutPeer` 与 `getFanoutBlockReason`，`views.tsx` 群发复选框与快选逻辑接入信任门禁、显示文字原因并提供“前往发现与信任”直达按钮（未改 5 入口 IA）。

## 2. G1–G14 自动化门禁与基线计数表

| ID | 类型 | 规则 | 结果 / 计数 | 落点 |
| :--- | :--- | :--- | :--- | :--- |
| G1 | 基线只减不增 | 用户可见文案禁源码/内部术语泄漏 | `39 <= 39` (`Pass`) | `copy_hygiene.test.mjs` |
| G2 | 基线只减不增 | 仅禁 ` · ` / ` \| `，允许 `/` | `28 <= 28` (`Pass`) | `copy_hygiene.test.mjs` |
| G3 | 基线只减不增 | 禁 Emoji 功能图标 | `0 <= 0` (`Pass`) | `copy_hygiene.test.mjs` |
| G4 | 基线只减不增 | 禁非 `--gy-*` 内联 `style={{` | `9 <= 9` (`Pass`) | `copy_hygiene.test.mjs` |
| G5 | 基线只减不增 | 核心属性 Token 化（允许布局/断点 `px` 与 `0`/`1px`/`2px`） | `4 <= 4` (`Pass`) | `copy_hygiene.test.mjs` |
| G6 | 硬拦截 (0) | 图标单源、零外泄 `d=`、双端名集一致、官方品牌双 path/favicon | `0` 违规 (`Pass`) | `static_hygiene.test.mjs` |
| G7 | 硬拦截 (0) | `--gy-z-toast(250) < --gy-z-modal(300)` + `alertdialog` Toast 隔离 | `0` 违规 (`Pass`) | `components.test.mjs` |
| G8 | 硬拦截 (0) | `TOAST_AUTO_DISMISS_MS === 4000` | `0` 违规 (`Pass`) | `components.test.mjs` |
| G9 | 硬拦截 (0) | 指纹栅格 16 格纯 4 位 hex、无 `[≠]`、含 `aria-label` | `0` 违规 (`Pass`) | `components.test.mjs` |
| G10 | 基线只减不增 | 渲染路径禁调 `shortPeerId` | `1 <= 1` (`Pass`) | `copy_hygiene.test.mjs` |
| G11 | 硬拦截 (0) | `canSelectFanoutPeer` 仅 `Trusted && readable` 为真并接入视图 | `0` 违规 (`Pass`) | `components.test.mjs` |
| G12 | 硬拦截 (0) | HTTP 弹窗渲染带端口 HTTPS URL、无二维码/“安全” | `0` 违规 (`Pass`) | `components.test.mjs` |
| G13 | 基线只减不增 | 默认态 `Trusted`/`Tier0` 彩色徽章存量 | `2 <= 2` (`Pass`) | `copy_hygiene.test.mjs` |
| G14 | 硬拦截 (0) | 门户固定声明、60s 锁、零“安全”与 `--check-portal` 字节一致 | `0` 违规 (`Pass`) | `static_hygiene.test.mjs` |

## 3. 改动文件清单（均在白名单内）

- 新建：`apps/web-ui/shared/icons_data.ts`、`apps/web-ui/tests/copy_hygiene.test.mjs`、`docs/handoffs/T-017-webui-foundation-handoff.md`
- 修改：`apps/web-ui/shared/{icons.ts,toast_queue.ts,trust_state_view.ts}`、`apps/web-ui/portal/icons.ts`、`apps/web-ui/desktop/{icons.tsx,components.tsx,main.tsx,views.tsx,styles.css}`、`apps/web-ui/tests/{static_hygiene.test.mjs,components.test.mjs}`、`docs/design/{tokens.json,tokens.css,tokens.generated.ts,DESIGN.md}`、`docs/STATUS.md`
- 工具自动同步：`crates/gridyard-web-portal/src/{index.html,panel.js}`（由 `node scripts/build.mjs --sync-portal` 生成）

## 4. 实跑验证收据与未覆盖项

- `python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --check` → exit 0 (`Pass`, `rootVarCount=311`, `darkVarCount=81`)
- `node scripts/typecheck.mjs` → exit 0 (`Pass`)
- `node scripts/build.mjs --check-portal` → exit 0 (`Pass`, byte-for-byte match)
- `node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` → exit 0 (`54/54 pass, 0 fail`)
- `P0-SETUP` 6 份锁定基线 SHA-256 校验 → exit 0 (`BASELINES_COUNT=6`, `MISMATCHES={}`)
- **未覆盖 / NotRun**：本次未运行 `cargo build/test`、桌面壳 `.deb` 打包、三端截图视觉评审。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [NotRun] | 760×540 [NotRun] | 门户 390×844 [NotRun]
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass（G9/G14 硬拦截 0 违规；G1/G2/G3/G10 锁定基线只减不增）
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass（G6 硬拦截 0 违规；G4/G5/G13 锁定基线只减不增）
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass（G7/G8/G11/G12 硬拦截 0 违规；折叠/离线/拖发留后续任务卡）
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：NotApplicable
- 5 类高危异常流覆盖（未做 63 格机械断言）：已通过单测覆盖身份不一致去 `[≠]` 与 `alertdialog` Toast 隔离、群发锁定/不可读禁选、门户 60s 锁与明文 HTTP 弹窗 HTTPS 地址；断网按需探测与不支持 FS 留后续卡
- 回写 DESIGN.md Anti-Patterns 条目：已勾选 3 条（Toast z-index、指纹 `[≠]`、群发复选框）
