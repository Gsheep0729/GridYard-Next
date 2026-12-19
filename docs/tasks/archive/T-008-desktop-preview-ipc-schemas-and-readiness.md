# 任务卡 T-008（主控 + 同模型多智能体 4 波次长任务）：门户微抛光 / 桌面壳实时预览 / 运行时 Schema 契约 / Phase 1 离线盘点与总验收聚合器

- **任务编号**：`T-008`（长任务，**逐波次落盘检查点防额度中断丢进度**）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t008-desktop-preview-ipc-schemas-and-readiness`
- **对应交接路径**：`docs/handoffs/T-008-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（严格在 Phase 0 授权边界内，补齐桌面端交互壳预览、零依赖运行时 Schema 校验器、Phase 1 离线盘点与全仓软件总验收入口，顺带闭环 `T-007` 全部遗留微抛光）**：
  1. **Wave 1 — `T-007` 尾项微抛光闭环（`web-portal-ui-preview` + `P0-M10` 文案清理）**：
     - 闭环 `T-007` 因 `429` 中止的非阻断微抛光：`portal.ts` 断流标题严格按 `partCleaned && remainingPartFiles === 0` 分支；新上传/弹窗前清理并去重残留 Toast；`body` 设 `overflow-x: clip`；`alertdialog` 焦点陷阱键盘监听上移至 `document` 级；锁态倒计时环补 `s` 单位（`23s`）；390px 统计卡改 `2+1`；`KiB` 加 `white-space: nowrap`；窄屏导航 `padding-block` 增至 `6–8px`；步骤 1 补显式带外指纹确认勾选框；
     - **关键对齐**：将 `verify_web_portal_preview.py` 模拟服务端 PIN 锁态返回码由 `429` 统一对齐为生产 `m3a-https` 与 `SPEC-04` 契约的 **`423 Locked`**；
     - 清理 `P0-M10-cross-proto-drill.py` 第 8 行 docstring 与第 681 行 `m3aTeClNote` 中的过期 `M3A-HTTP-TE-CL-001` 措辞（**严禁改任何断言**）并重跑 `P0-M10`。
  2. **Wave 2 — 零依赖运行时 IPC/Portal Schema 校验器 + `desktop-tauri-ui-preview/` 桌面壳实时预览**：
     - 在 `ui-design-system-lab/src/components/ipc_schemas.ts`（并配套 `tests/ipc_schemas.test.mjs`、`node --test` 全测）实现**零 npm 依赖、`Zod` 语义等价的严格运行时 Schema 校验层**（零 `any`，覆盖 `spec-drafts/01..04` 全部核心 Command/Event/Portal JSON 载荷：拒绝缺字段、多余未声明字段、非法枚举、越界长度、非 64 位小写 hex 指纹、非单调 `generation` 帧），提前锁定未来 `apps/web-ui` 前后端边界契约。
     - 新建独立 `docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/`（**严禁改 `b1-tauri-linux` 或 `m3a-https`**），复用 `docs/design/tokens.css` 与 `ui-design-system-lab/src/components/` 全部模块（含新 `ipc_schemas.ts`），搭配内存级模拟 Tauri Command/Event 桥接（严格过 `ipc_schemas.ts` 校验！），跑通 **6 大桌面视图 + 三级材质切换（`glass`/`balanced`/`solid` 模拟 Linux DMABUF 禁用）+ `12-choose-10` 批次折叠 + `Tier 0–4` 动态切换与 `DEC-016` 禁聊留草稿 + `DiskPublishUnsupportedFs` 阻断弹窗 + 备份导出零私钥说明 + 四重 IME `compositionstart`/`isComposing`/`keyCode===229` 模拟防误发**；
     - 编写纯 stdlib `docs/phase0/workspace/checks/verify_desktop_ui_preview.py`（`--self-test` + headless Chrome `1280×800` Light/Dark/Solid + Firefox 烟测 + 零溢出/零外链/零 console 错 + 截图存 `target/phase0/t008-runs/desktop-preview/screenshots/`）。
  3. **Wave 3 — Phase 1 离线就绪与依赖缺口盘点（`check_phase1_offline_readiness.py` + `docs/handoffs/phase1-kickoff-audit.md`）**：
     - 纯 stdlib 脚本只读扫描 `target/phase0/cargo-home`、离线工具链 `/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/`、Node/npm、`docs/handoffs/spec-drafts/` 引用 crate、磁盘可用空间与 `b5-sbom/phase0-sbom.json`，输出 `target/phase0/t008-runs/phase1-readiness.json` 与简明报告 `docs/handoffs/phase1-kickoff-audit.md`（≤120 行），精确列出“已缓存可直接用 vs 需离线补齐（`clippy`、`rustfmt`、`rusqlite`/`libsqlite3-sys`、`quinn`、`keyring`、`zod` 等）”的行动清单与许可风险提示（**严禁联网下载**）。
  4. **Wave 4 — Phase 0 全资产统一总验收聚合器（`verify_all_phase0_assets.py`）+ 全量零退化回归 + 三轨独立复审 → 硬门停机**：
     - 编写纯 stdlib 只读聚合脚本 `docs/phase0/workspace/checks/verify_all_phase0_assets.py`（`--self-test` + `--json`，汇总核心 12 门禁状态 `phase0_readiness_dashboard.py` + 11 微原型 `verify_phase0_prototypes.py` + `sync_design_tokens` + `verify_ui_design_system` + `node --test` + `verify_web_portal_preview` + `verify_desktop_ui_preview` + `check_phase1_offline_readiness` 一键呈报，**不篡改核心 12 门禁结论**）；
     - 串行跑通全部检查、`P0-SETUP --safety-only`（18/18 归档）与 5 个 `field-kit` 自检；
     - 派发 3 轨独立只读审计子智能体（`Visual-Critic-T008` 纯文本读图、`Design-Auditor-T008`、`Code-Spec-Auditor-T008`，全员 `Model: "inherit"`），有阻断最多 2 轮收敛后写入 `docs/handoffs/T-008-handoff.md` 并更新 `docs/STATUS.md` 停手汇报。
- **对全局的作用**：至此除了**必须依赖真实外部硬件/校园网**的 6 项门禁与 `clippy`/`rusqlite` 离线包之外，**GridYard-Next 的桌面壳、手机 Web 门户、9 个零依赖 TS 组件+运行时 Schema 契约、统一 Design Tokens 编译器、4 份规格预稿、以及一键总验收看板已全部就绪并经过真实双浏览器验证**。

---

## 2. 环境、模型一致性、检查点防中断与硬红线

1. **分支与禁提交红线**：仅主控开局从 `main` 创建并切换到 `feat/t008-desktop-preview-ipc-schemas-and-readiness`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **模型一致性铁律（强制）**：主控派发的**每一个**子智能体（含修复/测试/审计/视觉读图）**必须使用与主控完全相同的模型（`Model: "inherit"`，严禁降级为 `flash` / `flash_lite`）**；若遇 `429 RESOURCE_EXHAUSTED`，诚实记录并退避重试或保留上一完整检查点停手汇报，绝不私自切低级模型。
3. **逐波次落盘检查点**：Wave 1 启动前即建 `docs/handoffs/T-008-handoff.md` 骨架；每波收口立即写入状态/退出码/子智能体 ID，防中途额度耗尽丢进度。
4. **工具链与零新增依赖**：
   - Node 22：`/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node`（原生 `node --test`）；
   - 离线 TypeScript 7.0.2：`target/phase0/tool-installs/typescript/`；
   - **严禁联网、严禁改动 `package.json`/`Cargo.toml`/`Cargo.lock`、严禁新增 npm/Cargo 依赖、严禁外链 CDN/字体/图片**；
   - 共享互斥槽 `target/phase0/serial.lock` 仅限主控 Wave 4 串行调用 `P0-SETUP.py`。
5. **截图与长会话卫生**：主控与非读图审计代理**严禁直接读 PNG**；所有截图审阅统一由短生命周期 `Visual-Critic` 子智能体（`Model: "inherit"`）读图并仅回**纯文本**报告。
6. **Skills 复用**：UI/动效/审计子智能体按职责先读 `~/.gemini/config/skills/` 下对应 Skill。
7. **Phase 0 绝对停止门**：**严禁触碰或解锁 `docs/specs/`、`crates/`、`apps/`、`tests/e2e-oracle/`**！

---

## 3. 严格分域白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/web-portal-ui-preview/`（Wave 1 微抛光）
  - `docs/phase0/workspace/checks/verify_web_portal_preview.py`（Wave 1 `429→423 Locked` 与微抛光断言更新）
  - `docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py`（Wave 1 仅清理第 8/681 行过期备注文字，零断言改动）
  - `docs/phase0/workspace/prototypes/ui-design-system-lab/src/components/ipc_schemas.ts` 与 `tests/ipc_schemas.test.mjs`（Wave 2 新增，不破坏现有 8 组件与 43 单测；可在 `src/components/index.ts` 或实验室做类型引入验证）
  - `docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/`（Wave 2 新建独立桌面壳预览）
  - `docs/phase0/workspace/checks/verify_desktop_ui_preview.py`（Wave 2 新建）
  - `docs/phase0/workspace/checks/check_phase1_offline_readiness.py` 与 `docs/handoffs/phase1-kickoff-audit.md`（Wave 3 新建）
  - `docs/phase0/workspace/checks/verify_all_phase0_assets.py`（Wave 4 新建）
  - `docs/handoffs/T-008-handoff.md`（新建并逐波次更新，≤140 行）
  - `docs/STATUS.md`（仅顶部时间/写入者与 §1.3 索引追加；严禁改 §2/§3）
- **绝对只读禁区**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、6 份核心基线文档、`docs/decisions/`、`docs/design/`、`docs/handoffs/{T-001..T-007,batch2-*,operator-*,spec-drafts/}`、`docs/phase0/results/`、`docs/phase0/workspace/{tools,field-kit,frontend,p0-smoke}/`、`docs/phase0/workspace/prototypes/{m1..m8,m3a,m3b,b1,b5,p0-a}/`、既有检查器 `P0-SETUP/A/B1..B5/M1..M9`、`verify_phase0_prototypes.py`、`sync_design_tokens.py`、`verify_ui_design_system.py`、旧仓。

---

## 4. 量化验收标准与诚实五态

- **Wave 1**：`verify_web_portal_preview.py` `--self-test` & 实跑全 `Pass / exit 0`（PIN 锁返回 **`423`**、Toast 零遮挡、`alertdialog` 文档级焦点陷阱、断流标题分支、`s` 单位与 `KiB` 不孤立换行），`P0-M10` `5/5 Pass / exit 0`（过期文字已清）。
- **Wave 2**：`ipc_schemas.ts` 严格 TS 零 `any` + `node --test` 全绿（原有 43 + 新增 Schema 用例 100% Pass）；`verify_desktop_ui_preview.py` `--self-test` & 实跑全 `Pass / exit 0`（Chrome `1280×800` Light/Dark/Solid + Firefox 烟测、6 视图零溢出零外链零 console 错、模拟 IME `isComposing`/`keyCode===229` 拦截发送、`DEC-016` 禁用聊天留草稿、`DiskPublishUnsupportedFs` fail-closed）。
- **Wave 3**：`check_phase1_offline_readiness.py` `--self-test` & 实跑 `exit 0`，`phase1-kickoff-audit.md` ≤120 行且基于真实磁盘缓存盘点（零编造）。
- **Wave 4**：`verify_all_phase0_assets.py` `--self-test` & `--json` 准确呈报全部资产绿灯与 6 项核心外部 `Blocked` 门禁（绝不虚报 Phase 0 总门 `Pass`）；`P0-SETUP --safety-only` `18/18 Pass` 归档；5 个 `field-kit` 全过；3 轨独立审计均 0 `BLOCKING`；6 基线 SHA 零变动；零残留后台进程。

---

## 5. 交接契约

1. `docs/handoffs/T-008-handoff.md`（≤140 行）：逐波次完成矩阵、全部子智能体 ID + `Model: "inherit"` 确认、各命令与退出码、`node --test` 总数、Chrome/Firefox 矩阵与截图路径、3 轨审计结论与诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 6. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-008-handoff.md](../../handoffs/T-008-handoff.md)）。
- **独立核验**：
  - 8 个子智能体全员 `Model: "inherit"`（零降级）；三轨独立只读复审均 0 `BLOCKING`（`Visual-Critic-T008` 首轮所提 2 项 P1 修复后复核 `Pass`）；主控与非读图审计代理零读 PNG；
  - 6 份核心基线 SHA-256 零变动；`docs/specs/` 仍仅含 `README.md`；`crates/`、`apps/`、`tests/e2e-oracle/`、`docs/decisions/`、`docs/adr/`、`docs/phase0/results/`（`RESULTS_FS=177` / `RESULTS_GIT=41`）与 `P0-SETUP.py`/`field-kit/` 全部零改动；`P0-M10-cross-proto-drill.py` diff 精确仅第 7–8 行 docstring 与第 681 行 `m3aTeClNote`；
  - 静态扫描 `desktop-tauri-ui-preview/src/`、`web-portal-ui-preview/src/` 与 `ipc_schemas.ts`：零 `any`/零 `@ts-ignore`/零 `innerHTML`/零 `eval`/零外链（仅标准 SVG namespace）、零 HTTP `429`（仅 SHA-256 字面量中出现 `429`）、`ipc_schemas.ts` 零 `window`/`document` 引用、SPDX 头齐全、零残留后台进程或嵌套 `target/`；
  - 独立复跑：`node --test` `15 suites / 68 tests / 68 pass`、`sync_design_tokens.py --check` `exit 0`、`verify_all_phase0_assets.py --json` `exit 0`（`softwareAssetsPass=true` `7/7`，`phase0OverallReady=false`，`blockedCoreGates=["P0-A","P0-B1","P0-B2","P0-B3","P0-B4","P0-M2"]`）、`check_phase1_offline_readiness.py --json` `exit 0`（`readyForPhase1Offline=false`，4 项 P0 缺口：`clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys`）；核验 `desktop-preview/result.json` 与 `portal-preview-w1/result.json` 均 `status=Pass`、`P0-SETUP --safety-only` `18/18` 归档目录在盘。
- **独立审查发现的 2 项收尾改进（合入 `T-009`）**：① `verify_all_phase0_assets.py` 中 3 份浏览器资产采用 `source: "receipt"`，缺乏源码 `mtime > receiptMtime` 的过期（staleness）拦截；② `desktop-tauri-ui-preview/src/desktop.ts:1846` 内联了 `http://www.w3.org/2000/svg` 未复用 `icons.ts` 的 `SVG_NS`。
- **综合决策与下一棒**：`T-009` 定位为 **Phase 0 收官级软件筹备批次**（Batch 2 裁决单 + `error_catalog.ts` + UI/IPC 10 项不变量模拟 E2E + `release-prep/` 离线 CI 预案与磁盘瘦身手册 + 聚合器新鲜度门控）。`T-009` 完成后，Linux 端无硬件依赖的 Phase 0 软件/设计/预稿筹备已彻底穷尽，**后续不再派发新的 Phase 0 软件任务卡**，主关键路径切换至 **6 项外部实机/校园实网门禁 + 4 项离线工具链/依赖缺口 + Batch 2 `TBD` 人工拍板**。
