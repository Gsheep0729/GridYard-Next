# 任务卡 T-017（多平台首跑收口与 UI/UX 全面升级）：Windows / macOS 分支实跑与 `P0-B2`/`P0-B3`/`P0-M2` 验收 + `apps/web-ui` 体验重塑

- **任务编号**：`T-017`（多平台接续与 UI 专项任务卡；新 Agent 在任一 OS 读 `AGENTS.md` → `docs/STATUS.md` → 本卡即可接手）
- **签发日期**：`2026-12-25`
- **基准主线**：`main`（`033c47a`，已含 `T-027` 与 `AGENTS.md` v1.8；切机前请确认 `platform/*` 已同步最新 `origin/main`）
- **工作分支**：
  - Windows 实跑与修复：`platform/windows`（基于 `main`）
  - macOS 实跑与修复：`platform/macos`（基于 `main`）
  - UI/UX 全面升级：`feat/t017-ui-polish`（从 `main` 派生，可与平台验证并行或串行推进）
- **对应交接路径**：`docs/handoffs/T-017-handoff.md`（若分 OS 执行，可在各平台分支追加 `docs/handoffs/T-017-windows-handoff.md` / `T-017-macos-handoff.md`，最终由总架构师汇总）

> [!NOTE]
> **进度注记（2026-12-26，`T-027` 合入 & `T-028` 已签发）**：**轨道 B（UI/UX 全面升级）已由 `T-017`–`T-027` 全部完成并合入 `main`**（5 入口 IA、`DEC-028` 单文件转发/复制与群发批次重试、`DEC-016` 方案 A 双端中继聊天开关、`DEC-020` Windows 互斥量哈希隔离、Win/macOS `START-HERE` 与 `setup_*` 全量重构、全仓 `G1–G14 = 0`）；**轨道 A**（Windows `P0-B2`/`P0-M2` 实机、校园实网 `P0-A`、macOS `P0-B3` `1.x`）切机执行前请先在 `platform/windows` / `platform/macos` 分支执行 `git merge main`（或确认已由总控同步）。以下轨道 A 验收项全部保留不变。

---

## 1. 必读入口（≤4 个文件）

1. [docs/STATUS.md](../../STATUS.md)
2. [docs/handoffs/2026-12-25-cross-platform-switch-handoff.md](../../handoffs/2026-12-25-cross-platform-switch-handoff.md)
3. [docs/design/04-ui-polish-backlog.md](../../design/04-ui-polish-backlog.md)（UI 专项必读）与 [docs/design/README.md](../../design/README.md)
4. 所在平台根目录的启动单：`WINDOWS-START-HERE.md`（`platform/windows`）或 `MACOS-START-HERE.md`（`platform/macos`）

---

## 2. 轨道 A — Windows / macOS 实机首跑与 CI 收口

1. **Windows 轨道（`platform/windows`，GA 硬门）**：
   - 运行 `.\scripts\setup_windows.ps1 -InstallTools`（详见 `WINDOWS-START-HERE.md`），排查并修复所有 Windows 编译/clippy/test/打包报错（最小改动，不改动冻结协议）；
   - 保存 `target\dist\windows\windows-verify-report.txt` 与全部产物哈希摘要；
   - 按 [docs/phase0/field-kit/README.md](../../phase0/field-kit/README.md) §4 完成 `P0-M2`（`windows.json`）与 `P0-B2`（`b2-windows-manual.json`，普通非管理员账户实测）；
   - 提交修复与交接单至 `platform/windows` 并推送 `origin/platform/windows`（禁止强推 `main`）。
2. **macOS 轨道（`platform/macos`，`1.x` 跟进）**：
   - 运行 `bash ./scripts/setup_macos.sh --install-tools`（可选 `--arch universal`），重点核验 `BASE-005`（`macos.rs` `ENOTSUP` 回退）、`F_FULLFSYNC`、本地网络权限弹窗与 ad-hoc 签名；
   - 保存 `target/dist/macos/macos-verify-report.txt`（universal 附 `lipo -info`）；
   - 按 [docs/phase0/field-kit/README.md](../../phase0/field-kit/README.md) §5 完成 `P0-M2`（`macos.json`）与 `P0-B3`（`b3-macos-manual.json`）；
   - 提交修复与交接单至 `platform/macos` 并推送 `origin/platform/macos`。
3. **GitHub Actions `CI Matrix` 首跑**：
   - 检查 `.github/workflows/ci.yml` 在 `ubuntu-24.04` / `windows-latest` / `macos-latest` 的实跑结果；若存在路径、工具名或权限报错，按最小改动修复直至三端全绿。

### 2026-12-26 GitHub Actions 三端 CI 实况（Run #24/#25/#26）与零返工提示

- `Linux (ubuntu-24.04)`：**PASS**（#24 `8m44s` / #25 `10m50s` / #26 `9m33s`）；
- `macOS (macos-latest)`：**PASS**（#24 `9m55s` / #25 `13m16s` / #26 `13m57s`）；
- `Windows (windows-latest)`：Steps 1–10 全过，**仅在 Step 11 `cargo clippy --locked --workspace --all-targets -- -D warnings` 因 `crates/gridyard-web-portal/src/tls_cert.rs:209` 的 `let mut builder = fs::DirBuilder::new();`（非 Unix 下 `unused_mut`）退出 `101`**。
- **切机零返工动作**：若切到 Windows 时 **`T-028` 已合入 `main`**，先执行 `git merge main` 即可直接获得 `tls_cert.rs:209` 与 `m2-fs-atomic/src/harness.rs:158` 修复；若 **`T-028` 尚未合入**，则在 `platform/windows` 先最小修复 `tls_cert.rs:209`（非 Unix 去除 `mut`）及按需修复 `m2-fs-atomic/src/harness.rs:158` 的 `number_of_links()`，再运行 `.\scripts\setup_windows.ps1 -InstallTools`。

---

## 3. 轨道 B — UI/UX 全面升级（`feat/t017-ui-polish` — 已由 `T-017`–`T-022` 闭环合入 `main`）

> 状态：已完成并合入 `main`（5 入口 IA 替代原 6 视图拆分，详见 `docs/handoffs/T-020-5entry-ia-ui-handoff.md`、`T-022-wave2-handoff.md` 与 `T-023-crossplatform-audit-ci-polish-and-docs-handoff.md`）。

严格依据 [docs/design/04-ui-polish-backlog.md](../../design/04-ui-polish-backlog.md) 推进：

1. **拆分与信息架构重构（P0）**：
   - 将 `apps/web-ui/desktop/views.tsx`（1,939 行）按 6 视图拆分至 `apps/web-ui/desktop/views/`；
   - `PeersView`：主屏聚焦简洁设备磁贴/雷达区，将手动 IP+端口与中继票据字段（`pairing_id`/`ticket_id`/`expires_at_ms`/`mac_hex`）收进默认折叠高级区；
   - `TransfersView`：顶部大拖拽暂存主画布 + 清晰状态筛选；
   - `PortalView`：居中大号 PIN + URL 主卡（若新增零外链离线 SVG 二维码，确保零未审批新依赖）；
   - 全面“人话化”用户文案，去除 `u64`/`fail-closed`/`DEC-016`/`R3` 等工程黑话（**严禁削弱任何安全诚实提示**），同时修复 `hasHttpsUrlWithPort` 提示缺口。
2. **视觉与微交互打磨（P1）**：
   - 移除 `components.tsx:180` 撑宽 4×4 等宽格的 `" [≠]"` 字符串拼接，改用不破坏列宽的视觉强调 + `aria-label`；
   - 结合 `docs/design/brand/gridyard-{dark,light}.svg` 补极简线条空状态；
   - 优化留白、字重、主 CTA 数量克制、聊天区气泡间距与合成层视图切换过渡。
3. **多端视觉评审（P2）**：
   - 采集桌面（`1280×800` 与 `760×540`、浅/深色）及门户（`390×844`）真实截图（有条件则在 Linux `solid`、Win `balanced`、macOS `glass` 三端各自取图）；
   - 交由独立视觉评审返回纯文本清单，收敛至 `0 BLOCKING`。

---

## 4. 硬约束与只读禁区

- **只读禁区**：`AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/reviews/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`docs/design/brand/` 与旧仓。保持 `P0-SETUP` 6/6 基线 SHA-256 零变动。
- **UI 红线**：零外链 URL、零 Tailwind、零 `any`、零裸色值/魔法时长、仅合成层动画、保留 `60000ms` 倒计时与零 `"安全"` 措辞（由 `apps/web-ui/tests/static_hygiene.test.mjs` 守卫）。
- **协议与后端边界**：UI 升级严禁擅自更改线协议字段、冻结错误码、`core_dtos.v1.json` 或放宽后端安全校验。
- **编排自由度**：不写死子智能体派发方式、数量或模型选择，按当前 harness 灵活执行。
- **诚实汇报**：未在对应 OS 实跑或未做人工确认的项一律标 `NotRun` / `Blocked`，严禁伪造 `Pass`。

---

## 5. 允许修改白名单

- 轨道 A（`platform/windows`、`platform/macos`）：`scripts/`、`.github/workflows/`、`crates/`（仅修复对应 OS 编译/测试缺陷，附单测）、`apps/desktop-tauri/`（仅修复对应 OS 问题）、`WINDOWS-START-HERE.md` / `MACOS-START-HERE.md`、`docs/handoffs/T-017*.md`
- 轨道 B（`feat/t017-ui-polish`）：`apps/web-ui/`（含同步后的 `crates/gridyard-web-portal/src/{index.html,panel.js}`）、`docs/design/{04-ui-polish-backlog.md,tokens.*}`、`docs/handoffs/T-017*.md`
- 仪表盘：`docs/STATUS.md`（仅顶部状态/写入者与 §1.3 索引；§2 门禁状态仅在补齐真实收据后由总架构师更新）

---

## 6. 验收标准

- **轨道 A**：目标 OS 的 `setup_*` 全步通过、`package_*` 产包与 `SHA256SUMS.txt` 齐全、真实 `P0-B2`/`P0-B3`/`P0-M2` 报告就绪（缺失人工项如实标 `Blocked`/`NotRun`）。
- **轨道 B**：`typecheck.mjs` + `build.mjs --check-portal` + `node --test` 全绿、对应平台桌面打包通过、独立视觉评审 `0 BLOCKING`、`P0-SETUP` 6/6 SHA-256 零变动。
