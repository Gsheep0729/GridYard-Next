# 任务卡 T-009（主控 + 同模型多智能体 4 波次收官批次）：Batch 2 裁决单 / 统一错误码目录 / 10 项不变量 UI-IPC 模拟 E2E / 离线 CI 预案与收据新鲜度门控

- **任务编号**：`T-009`（**Phase 0 最后一批软件筹备长任务**，逐波落盘检查点防中断）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t009-batch2-reconciliation-e2e-mock-and-release-prep`
- **对应交接路径**：`docs/handoffs/T-009-handoff.md`

---

## 1. 任务目标与全局作用

- **定位声明**：`T-008` 后 Linux 端 Phase 0 软件与 UI 原型已接近穷尽。本卡仅收口**真正能在 Phase 1 省下返工的高价值筹备项**（严禁凑数、严禁触碰 Phase 1 禁区）；**`T-009` 完工后不再编造新的 Phase 0 软件任务卡**，全局主关键路径全面转入：6 项外部实机/校园实网门禁 + 4 项离线 P0 缺口（`clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys`）+ 负责人签收 Batch 2 裁决单。
- **四波次交付内容**：
  1. **Wave 1 — Batch 2 全仓跨文档 `TBD` 裁决单 + 零依赖统一错误码目录 `error_catalog.ts`**：
     - 对账 `docs/handoffs/spec-drafts/01..04.draft.md`、`docs/adr/ADR-001-architecture.md`、`docs/design/03-screens-and-security-ux-spec.md` 与 `m3a/m4/m5/m6/m8` 真实代码定义，产出 **`docs/handoffs/batch2-decision-sheet.md`**（≤160 行）：逐项列出全部待冻结冲突（帧头 `10 B` vs `18 B GYP2` vs `GYM8`、`MsgType` 表、`StreamHeader` `session_id(16B)`/`Probe`/`Flags`、载荷编码 JSON vs 二进制、`ChatRelayForbidden` vs `ChatRelayDisallowed`、`TrustPinsCorrupted` vs `StoreCorruptOrUnreadable`、`TrustMismatch` vs `MismatchLocked`、`unknowns` vs `unknownItems`、`NonLoopbackForbidden` 测试域归属、SQLite `PRAGMA`/副文件 `-wal`/`-shm` 隔离、Web Token `128-bit` vs `256-bit`、`15 min` 闲置过期与一键吊销、`Sec-Fetch-Site` 拒收矩阵、生产 WS 子协议名、`WP-08` 前端框架 `React 19 / Vue 3 / 零依赖严格 TS` 与 `Zod`⇄`serde` 单一源策略），给出推荐默认值、影响范围与 **2 分钟勾选拍板框**。
     - 在 `ui-design-system-lab/src/components/error_catalog.ts` + `tests/error_catalog.test.mjs` 封装**零依赖、零 DOM、零 `any`** 统一错误码→中文文案/可重试性/安全动作查表器（闭合 `spec-drafts/02-error-codes-and-trust-states.draft.md:58` 的 `TBD` 项），兼容登记原型别名与 UX 别名标注（标 `canonicalStatus: "pending-batch2"`，绝不伪称已冻结），通过 `node --test` 全测（不破坏现有 9 模块与 68 单测）。
  2. **Wave 2 — 10 项 `tests/e2e-oracle` 不变量 UI/IPC 模拟集成验证器 + `T-008` 两项收尾微修 + 总聚合器新鲜度门控**：
     - 修复 `T-008` 审计发现的 2 项小尾项：① `desktop-tauri-ui-preview/src/desktop.ts` 复用 `icons.ts` 导出的 `SVG_NS`（消除内联 `http://www.w3.org/2000/svg`）；② 检查并补齐 `desktop-tauri-ui-preview` `<960px` 窄窗零溢出与 `web-portal-ui-preview` `.fp-grid-8x4` `role="row"` 可访问性（如需改 CSS/TS 须同步重跑对应 `verify_*_preview.py` 刷新 `target/phase0/t009-runs/` 收据）；
     - 新建纯 stdlib **`docs/phase0/workspace/checks/verify_e2e_mock_flows.py`**（`--self-test` + headless Chrome），将 `tests/e2e-oracle/README.md` 的 **10 项破坏性不变量**显式映射并在 **`UI + ipc_schemas + error_catalog + Portal` 模拟层**逐项验证（输出醒目标签 **`Mock/UI-Layer Only — NOT replacing Phase 1 Rust/OS Oracle`**，严禁修改 `tests/e2e-oracle/` 与 Rust 微原型！）：同名冲撞/不支持 FS 阻断弹窗、四阶段断流零假报 `PeerSaved`、弱网续传/源变更 UI 提示、10 文件部分失败保留前 5 个、12 选 10 渲染 DOM + IPC 事件载荷零泄漏他机 ID/地址、未信态零投递、`Tier 0–4` + `DEC-016` 零公网/禁聊留草稿、`R3` 零臆测根因、门户 `423 Locked` 刷新不绕过与 `60s` 倒计时、停机/损坏备份零私钥与 `generation` 丢旧帧；
     - 增强 **`docs/phase0/workspace/checks/verify_all_phase0_assets.py`**：为 3 个 `source: "receipt"` 浏览器资产增加 **源码 `mtime > receiptMtime` 新鲜度校验**（输出 `staleAssets`、支持 `--strict-freshness` 非零退出），并接入 `error_catalog` 测试与 `verify_e2e_mock_flows` 摘要（**严禁篡改核心 12 门禁结论**）。
  3. **Wave 3 — `release-prep/` 离线 CI 三端预案、离线补齐剧本与磁盘瘦身指南（严禁写入 `.github/workflows/`！）**：
     - 新建 **`docs/phase0/workspace/release-prep/`**（纯预案草稿区，不触发真实 CI，不解锁 Phase 1）：
       1. `ci-matrix.yml.draft`（顶部显著标 `DRAFT — PENDING PHASE 0 EXIT GATE`，规划 Linux/Windows/macOS 3 端 `cargo-deny` + `SBOM` + `clippy`/`rustfmt` + `node --test` + `sync_design_tokens --check` + `verify_all_phase0_assets` 门禁，全部 Action 标明须钉死完整 SHA 而非 `@main`/`@master`，零遥测/零公网中继）；
       2. `offline-bootstrap-runbook.md`（≤120 行：负责人一键补齐 `clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys` 与 P1 `quinn`/`keyring`/`mdns-sd` 的离线校验与 `vendor/` 步骤，以及当前 `22.2 GiB` 可用 / `9.27 GiB` `target/phase0/` 的安全清理建议清单——**严禁实际删除任何文件**）；
       3. `validate_release_prep.py`（纯 stdlib 只读校验器，`--self-test` + `--json`，校验 `ci-matrix.yml.draft` 无浮动 `@main`/`@master`、无公网控制面/STUN/遥测域名、版本与 `phase1-kickoff-audit.md` 一致、`field-kit` 包清单无泄露，并输出只读 `target/phase0/` 空间拆分 JSON）。
  4. **Wave 4 — 全量回归 + 三轨独立复审 → 硬门停机**：
     - 串行执行 `py_compile`、`node --test`（含新增 `error_catalog`）、`sync_design_tokens --check`、`verify_ui_design_system.py`（如触碰 lab 目录）、`verify_web_portal_preview.py`、`verify_desktop_ui_preview.py`、`verify_e2e_mock_flows.py`、`validate_release_prep.py`、`verify_phase0_prototypes.py --json`、`verify_all_phase0_assets.py --json --strict-freshness`、`P0-SETUP --safety-only`（18/18 归档）、5 个 `field-kit` 自检；
     - 派发 3 轨独立只读审计（`Visual-Critic-T009` 仅当存在新/更新截图时启用纯文本读图、`Design-Auditor-T009`、`Code-Spec-Auditor-T009`，全员 `Model: "inherit"`），0 `BLOCKING` 收敛后写入 `docs/handoffs/T-009-handoff.md` 与更新 `docs/STATUS.md` 停手汇报。

---

## 2. 分支、模型一致性、检查点与隔离红线

1. **分支与禁提交红线**：仅主控从 `main` 创建并切换到 `feat/t009-batch2-reconciliation-e2e-mock-and-release-prep`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **模型一致性铁律（强制）**：所有子智能体（含修复/审计/视觉读图）**必须显式传入 `Model: "inherit"`**（严禁降级 `flash`/`flash_lite`）；遇 `429` 诚实记录并退避或保留检查点停手。
3. **逐波次落盘检查点**：Wave 1 启动前即创建 `docs/handoffs/T-009-handoff.md` 骨架，每波收口立即更新状态/退出码/子智能体 ID。
4. **工具链与零依赖红线**：Node 22（`/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node`）、离线 TS 7.0.2（`target/phase0/tool-installs/typescript/`）；**严禁联网、严禁改动 `package.json`/`Cargo.toml`/`Cargo.lock`、严禁新增依赖、严禁删除 `target/phase0/` 下既有产物、严禁将工作流写入 `.github/`**。
5. **截图卫生**：主控与非读图审计代理**严禁直接读 PNG**；视觉检查一律委派短生命周期 `Visual-Critic-T009`（`Model: "inherit"`）返回纯文本报告。
6. **Phase 0 绝对停止门**：严禁解锁或修改 `docs/specs/`、`crates/`、`apps/`、`tests/e2e-oracle/`、`docs/decisions/`。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)（阶段、基线 SHA-256 与门禁看板）
2. [docs/handoffs/T-008-handoff.md](../../handoffs/T-008-handoff.md)（上一轮成果与收尾项）
3. [docs/handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md](../../handoffs/spec-drafts/01-proto-v2-wire-and-ack.draft.md)（连同 `02..04.draft.md` 仅按 Wave 1 需加载）
4. [tests/e2e-oracle/README.md](../../../tests/e2e-oracle/README.md)（10 项破坏性不变量只读映射基准）
5. [docs/handoffs/phase1-kickoff-audit.md](../../handoffs/phase1-kickoff-audit.md)（离线缺口与磁盘容量基准）

---

## 4. 允许修改白名单与只读禁区

- **允许修改 / 新增白名单**：
  - `docs/handoffs/batch2-decision-sheet.md`（Wave 1 新增，≤160 行）
  - `docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/error_catalog.ts` 与 `tests/error_catalog.test.mjs`（Wave 1 新增，不改既有 9 模块与 9 测试）
  - `docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/{src/desktop.ts,styles.css}` 与 `web-portal-ui-preview/{src/portal.ts,styles.css}`（Wave 2 仅限 §1 的 2 项收尾微修与 `<960px`/ARIA）
  - `docs/phase0/workspace/checks/verify_e2e_mock_flows.py`（Wave 2 新增）
  - `docs/phase0/workspace/checks/verify_all_phase0_assets.py`（Wave 2 增新鲜度校验与接入）
  - `docs/phase0/workspace/release-prep/{ci-matrix.yml.draft,offline-bootstrap-runbook.md,validate_release_prep.py}`（Wave 3 新增）
  - `docs/handoffs/T-009-handoff.md`（新建，≤140 行）
  - `docs/STATUS.md`（仅顶部时间/写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）
- **绝对只读禁区**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、`docs/decisions/`、`docs/adr/`、`docs/design/`、`THIRD_PARTY_NOTICES.md`、`.github/`、6 份核心基线文档、`docs/handoffs/{T-001..T-008,batch2-pre-*,operator-*,phase1-*,spec-drafts/}`、`docs/phase0/results/`、`docs/phase0/field-kit/`、`docs/phase0/workspace/{tools,frontend,p0-smoke}/`、全部 Rust 微原型与 `P0-SETUP/A/B1..B5/M1..M10` 检查器、`verify_phase0_prototypes.py`、`sync_design_tokens.py`、`verify_ui_design_system.py`、`check_phase1_offline_readiness.py`、旧仓。

---

## 5. 分步实施清单

1. **Wave 1**：创建交接骨架 → 并行 `W1-Decision-Sheet`（生成 `batch2-decision-sheet.md`）+ `W1-Error-Catalog`（生成 `error_catalog.ts` + `error_catalog.test.mjs`，跑 `tsc` 与 `node --test`）→ 写入 Wave 1 检查点。
2. **Wave 2**：`W2-Preview-Microfix`（完成 §1 微修并重跑对应预览检查器输出到 `target/phase0/t009-runs/`）→ `W2-E2E-Mock`（实现 `verify_e2e_mock_flows.py` + `--self-test` + Chrome 实跑）→ `W2-Aggregator-Freshness`（为 `verify_all_phase0_assets.py` 加新鲜度校验、负例 `--self-test` 与新检查接入）→ 写入 Wave 2 检查点。
3. **Wave 3**：并行 `W3-CI-Runbook`（撰写 `ci-matrix.yml.draft` 与 `offline-bootstrap-runbook.md`）+ `W3-Prep-Validator`（实现 `validate_release_prep.py` 并实跑 `--self-test` + `--json`）→ 写入 Wave 3 检查点。
4. **Wave 4**：主控串行全量回归（含 `verify_all_phase0_assets.py --json --strict-freshness`、`P0-SETUP --safety-only` 归档、5 `field-kit`）→ 并行 3 轨只读审计（`Visual-Critic-T009`、`Design-Auditor-T009`、`Code-Spec-Auditor-T009`）→ 最多 2 轮收敛 → 更新交接与 `STATUS.md` → **硬门停机汇报**。

---

## 6. 量化验收标准与诚实五态

- **Wave 1**：`batch2-decision-sheet.md`（≤160 行）覆盖 `spec-drafts/01..04` 全部实存 `TBD` 冲突且标注源文件行号；`error_catalog.ts` 零 `any`/零 DOM/零外链，`node --test` 全绿（原 `68` + 新增测试 100% Pass）。
- **Wave 2**：`verify_e2e_mock_flows.py` `--self-test` & Chrome 实跑全 `Pass / exit 0` 且 JSON 明确标注 `scope: "ui_ipc_mock_only"` 与 `replacesPhase1Oracle: false`；`verify_all_phase0_assets.py --self-test` 含陈旧收据负例并 `--json --strict-freshness` `exit 0`（`staleAssets=[]`，`phase0OverallReady=false` 诚实保持 6 门 `Blocked`）；若触碰 UI 源码则对应预览脚本均在 `t009-runs/` 全绿。
- **Wave 3**：`validate_release_prep.py` `--self-test` & `--json` `exit 0`；`.github/` 零改动；`ci-matrix.yml.draft` 无浮动 `@main`/`@master` 且无公网控制面/遥测；`offline-bootstrap-runbook.md` ≤120 行且未删任何 `target/` 文件。
- **Wave 4**：`verify_phase0_prototypes.py --json` `exit 0`、`P0-SETUP --safety-only` `18/18 Pass`（归档）、5 `field-kit` 全过、3 轨独立审计均 0 `BLOCKING`、6 基线 SHA-256 零变动、零残留后台进程。

---

## 7. 交接契约

1. `docs/handoffs/T-009-handoff.md`（≤140 行）：逐波次完成矩阵、全部子智能体 ID + `Model: "inherit"` 确认、各命令退出码、10 项模拟 E2E 映射表、磁盘只读分析摘要、3 轨审计结论与诚实未覆盖项，以及醒目提示**“Phase 0 Linux 软件筹备已全部收官，下一步仅余 6 项外部实机/校园实网门禁 + 4 项离线 P0 缺口 + Batch 2 拍板单”**。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 8. 总架构师验收与中止备案（2026-12-19，选项 B）

- **验收结论**：**`Partial Accepted & Closed at Wave 1 (Option B)`**（用户暂停 `T-009` 并指示立即合入已完成部分、转入终局架构决策回填）。
- **备案勘误（正式追认）**：
  1. 特批 `docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/src/icons.ts:4` 单行导出 `export const SVG_NS`，`desktop.ts` 改为 `import { SVG_NS }` 复用；
  2. `.fp-grid-8x4` `role="row"` 实际位于 `desktop-tauri-ui-preview/src/desktop.ts` 与 `styles.css`（每 8 组包 `<div class="fp-row" role="row">` + `≤960px` 4 列 + `≤720px` 堆叠壳回退，未使用 `display: contents`），门户 `.fp-matrix` 保持只读。
- **独立复核与诚实五态**：
  - Wave 1 `Pass`：`docs/handoffs/batch2-decision-sheet.md`（26 项裁决 + 6 项非裁决，114 行）与 `error_catalog.ts` / `tests/error_catalog.test.mjs` 实跑 `node --test` **`16 suites / 82 tests / 82 pass / 0 fail`**（exit `0`）；
  - Wave 2a `Pass`：`icons.ts`/`desktop.ts`/`styles.css`（`+71/-8`）实跑 `tsc --noEmit` `DESKTOP_TSC_OK`（exit `0`），既有交接记录 `verify_desktop_ui_preview.py --self-test` `53/53` + 实跑 `Pass`、窄窗探针 `156/156`（收据 `target/phase0/t009-runs/desktop-preview-w2-final/`）；
  - Wave 2b / 2c / Wave 3 / Wave 4 诚实记为 **`NotRun`**（随 `DEC-017–DEC-021` 架构冻结与 `Phase 1-α` 分级解锁直接跃迁，不再重开 Phase 0 软件批次）。
