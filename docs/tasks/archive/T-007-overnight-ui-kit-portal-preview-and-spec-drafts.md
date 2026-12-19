# 任务卡 T-007（超长夜间主控 + 同模型多智能体 5 波次马拉松）：UI 抛光 / 零依赖组件库 / Web 门户实时预览 / Token 编译器与 Batch 2 规格预稿

- **任务编号**：`T-007`（超长夜间任务，**逐波次落盘检查点防额度中断丢进度**）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t007-overnight-ui-kit-portal-preview-and-spec-drafts`
- **对应交接路径**：`docs/handoffs/T-007-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（严格在 Phase 0 授权边界内，按开发路线一口气推进 5 个高价值波次，每一波次产出可直接拷入 Phase 1 的工程资产与实测收据；额度耗尽前每波收口立即更新检查点）**：
  1. **Wave 1 — `T-006` 尾项抛光与 QA 脚本满血收紧**：修复 `T-006` R2 留存的 `POLISH-1..3` 与 `MINOR-1..4`（全局 `scroll-padding-top`、移除指纹格 `overflow: hidden` 静默裁切、窄屏横滚导航隐藏滚动条+边缘渐隐+激活项居中、单屏主导任务收敛），收紧 `verify_ui_design_system.py`（全量 `fail_on_overlap=True`、`scaleX` ↔ `aria-valuenow/100` 数值一致校验、倒计时环 `<30s` 后半程截帧、`390px` 第二指纹面板 `c742 [≠]` 入镜截图 + `--self-test` 全覆）。
  2. **Wave 2 — 零依赖无框架 TypeScript 核心组件与状态机套件（`ui-component-kit`）+ Node 22 原生单元测试**：在 `ui-design-system-lab/src/components/` 提炼可直接迁入未来 `apps/web-ui` 的 8 个严格 TS 模块（`ime_guard`、`pin_input`、`fingerprint_grid`、`transfer_reducer`、`trust_state_view`、`toast_queue`、`modal_sheet`、`conn_tier_badge`），并编写 **Node 22 原生 `node --test`** 单元测试（覆盖四重 IME 防误发、代次单调防复活、部分失败不回滚、`DiskPublishUnsupportedFs` fail-closed、64-hex 差异计数、PIN 60s 锁态不因刷新绕过、Toast 回收上限）。
  3. **Wave 3 — Apple 风移动优先 Web 门户端到端实时预览（`web-portal-ui-preview/`）+ 现场测试速查卡 + `P0-M10` 注释清理**：
     - 新建独立 `docs/phase0/workspace/prototypes/web-portal-ui-preview/`（**绝不修改 `m3a-https` / `b1-tauri-linux`**），复用 Wave 2 `ui-component-kit` 与 `docs/design/tokens.css`，搭配纯标准库 Python 本地回环模拟服务端（`127.0.0.1:0`），用 headless Chrome + Firefox 实测手机 `390×844` 与桌面 `1280×800` 上传 `scaleX` 进度、断流清理、5 错锁 60s 摇动、HTTP 红字 `alertdialog` 键盘焦点陷阱与 `DEC-016` 禁聊提示。
     - 编写简明 **`docs/handoffs/operator-field-test-checklist.md`**（≤100 行），给出剩余 6 项外部实机/校园实网门禁的一键操作顺序。
     - 顺手清理 `docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py` 中 `notCovered` 的历史 `M3A-HTTP-TE-CL-001` 过期注释并重跑 `P0-M10`。
  4. **Wave 4 — 单一权威 Token 编译器（`sync_design_tokens.py`）+ 4 份 Batch 2 规格预稿（`docs/handoffs/spec-drafts/`）**：
     - 新增纯标准库 `sync_design_tokens.py`（`--generate` / `--check` / `--self-test`），从 `docs/design/tokens.json` 确定性生成 `tokens.css` 与 `tokens.generated.ts`（并接入校验）。
     - **严禁触碰锁定的 `docs/specs/`**——在 **`docs/handoffs/spec-drafts/`** 撰写 4 份标注 `DRAFT — PENDING PHASE 0 EXIT GATE` 的可冻结规格预稿（`01-proto-v2-wire-and-ack.draft.md`、`02-error-codes-and-trust-states.draft.md`、`03-storage-sqlite-and-backup.draft.md`、`04-web-portal-security-and-phase1-cards.draft.md`），基于 `M1–M10` 实测数据与 `docs/design/` 完备定稿（含精确字段、错误码表、状态转移图与 Phase 1 按 crate 并行拆分卡）。
  5. **Wave 5 — 全量零退化总验收 + 独立三轨红队复审 → 硬门停机**：串行跑通全部检查器、`node --test`、`verify_phase0_prototypes.py --json`（仍 `exit 0`）、`P0-SETUP --safety-only`（18/18 归档）与 5 个 `field-kit` 自检，并派发 `Visual-Critic`（纯文本读图）、`Design-Auditor` 与 `Spec-Code-Auditor`（全部 `Model: "inherit"`）做独立只读验收后硬门停手。
- **对全局的作用**：将**所有可自动化的 Phase 0 + UI 设计系统 + 组件库 + Web 门户端到端交互预览 + Batch 2 规格预稿**推进到极致，一旦负责人补齐外部硬件/校园实网并批准开工，即可直接把 `ui-component-kit` 迁入 `apps/web-ui`、把 `spec-drafts/` 审核升格进 `docs/specs/`，实现 **Phase 1 零返工闪电启动**。

---

## 2. 环境、模型一致性、检查点防中断与硬红线

1. **分支与禁提交红线**：仅主控开局从 `main` 创建并切换到 `feat/t007-overnight-ui-kit-portal-preview-and-spec-drafts`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **模型一致性铁律（强制）**：主控派发的**每一个**子智能体（Wave 1–5 所有实现、修复、测试、审计与视觉读图子智能体）**必须使用与主控完全相同的模型（`Model: "inherit"`，严禁降级为 `flash` / `flash_lite`）**；每次收口须记录子智能体 ID 与模型。
3. **逐波次落盘检查点（额度耗尽零损失）**：
   - 主控在 Wave 1 启动前即创建 `docs/handoffs/T-007-handoff.md` 骨架；
   - **每完成一个 Wave 并核验退出码后，立即追加更新 `docs/handoffs/T-007-handoff.md` 中该 Wave 的状态、文件清单、退出码与子智能体 ID**；若额度临近耗尽或某 Wave 出现无法收敛的阻断项，立即停止开启新 Wave，以当前完整检查点收口汇报。
4. **工具链与零新增依赖**：
   - Node 22：`/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node`（原生支持 `node --test`，零 npm 依赖）；
   - 离线 TypeScript 7.0.2：`target/phase0/tool-installs/typescript/`；
   - **严禁联网、严禁修改 `package.json`/`Cargo.toml`/`Cargo.lock`、严禁引入外部 npm/Cargo 包、严禁任何外部 CDN/字体/图片 URL**；
   - 严禁并行调用 `P0-SETUP.py` / `run_gate.py`（`serial.lock` 互斥，仅主控 Wave 5 串行执行）。
5. **截图与长会话卫生**：主控与代码/设计审计子智能体**禁止直接读取 PNG 图片**；所有截图检查统一派短生命周期 `Visual-Critic`（`Model: "inherit"`）读图并仅回**纯文本**审阅清单。
6. **Skills 复用**：UI/动效/审阅子智能体开工前按职责读取 `~/.gemini/config/skills/` 下对应 Skill（`apple-design`、`apple-hig-reviewer`、`animate`、`choreograph`、`animation-performance`、`gestures`、`emil-design-eng`、`design-system`、`frontend-design`）。
7. **Phase 0 绝对停止门**：哪怕 5 个 Wave 全部提前完成，**严禁解锁或写入 `docs/specs/`、`crates/`、`apps/`、`tests/e2e-oracle/`**！

---

## 3. 严格分域白名单与只读禁区

- **允许修改白名单**：
  - `docs/design/`（仅 Wave 1 必要的 `POLISH` / `MINOR` 文档对齐，及 Wave 4 `sync_design_tokens.py` 确定性同步的 `tokens.css` / `tokens.generated.ts`，须保持 100% 一致）
  - `docs/phase0/workspace/prototypes/ui-design-system-lab/`（Wave 1 抛光 + Wave 2 `src/components/*.ts` 与 `tests/*.test.mjs`）
  - `docs/phase0/workspace/prototypes/web-portal-ui-preview/`（Wave 3 新建独立预览原型）
  - `docs/phase0/workspace/checks/verify_ui_design_system.py`（Wave 1 收紧）
  - `docs/phase0/workspace/checks/verify_web_portal_preview.py`（Wave 3 新建）
  - `docs/phase0/workspace/checks/sync_design_tokens.py`（Wave 4 新建）
  - `docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py`（Wave 3 仅更新 `notCovered` 中已过期的 `M3A-HTTP-TE-CL-001` 备注文字并重跑，严禁改任何断言！）
  - `docs/handoffs/operator-field-test-checklist.md`（Wave 3 新建，≤100 行）
  - `docs/handoffs/spec-drafts/`（Wave 4 新建 4 份 `*.draft.md`）
  - `docs/handoffs/T-007-handoff.md`（新建并逐波次更新，≤140 行）
  - `docs/STATUS.md`（仅顶部时间/写入者与 §1.3 索引追加；严禁改 §2/§3）
- **绝对只读禁区**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、6 份核心基线文档、`docs/decisions/`、`docs/handoffs/{T-001..T-006,batch2-*}.md`、`docs/phase0/results/`、`docs/phase0/workspace/{tools,field-kit,frontend,p0-smoke}/`、`docs/phase0/workspace/prototypes/{m1..m8,m3a,m3b,b1,b5,p0-a}/`、既有检查器 `P0-SETUP/A/B1..B5/M1..M9` 与 `verify_phase0_prototypes.py`、旧仓。

---

## 4. 五波次详细实施清单

### Wave 1：`T-006` 抛光与 `verify_ui_design_system.py` 满血收紧（并行 2 Worker + `Visual-Critic` 复核）
- `W1-UI-Polisher`（独占 `ui-design-system-lab/{index.html,styles.css,src/*}` + `docs/design/*.md` 对应条款）：
  - 落实 `POLISH-1..3` 与 `MINOR-1..4`（先查阅 `docs/handoffs/T-006-handoff.md` 与 `target/phase0/t006-runs/` 中 R2 报告清单，逐项关闭）：全局 `scroll-padding-top` 避让 sticky 顶栏、移除 `.fp-group` 等指纹容器的 `overflow: hidden` 静默裁切、390px 窄屏横向导航隐藏原生滚动条 + 左右边缘渐隐 + 自动居中激活项、单屏视觉焦点收敛。
- `W1-QA-Tightener`（独占 `verify_ui_design_system.py`）：
  - 全量 `fail_on_overlap=True`；新增 **`scaleX` transform 与 `aria-valuenow/100` 数值一致性校验**；补抓倒计时环后半程 `<30s` 截图（`trust-pin-lock-late.png`）与 `390px` 第二指纹面板 `c742 [≠]` 完整入镜截图（`mobile-trust-mismatch-peer2.png`）；扩展 `--self-test` 覆盖新规则（须全部 `Pass / exit 0`）。
- Wave 1 检查点：跑通 `verify_ui_design_system.py --self-test` + 实跑 `target/phase0/t007-runs/ui-lab/` + `Visual-Critic`（纯文本）确认无新阻断 → 写入 `T-007-handoff.md` Wave 1 检查点。

### Wave 2：零依赖可复用 `ui-component-kit` + Node 22 原生单测（并行 2 Worker + 串行 `node --test`）
- 在 `ui-design-system-lab/src/components/` 提炼框架无关、严格 TS（零 `any`、零 `@ts-ignore`、零外部依赖）纯模块（并在 `lab` 主流程中复用其中纯逻辑，保证无死代码）：
  1. `ime_guard.ts`（四重 `compositionstart`/`compositionend`/`isComposing`/`keyCode===229` + 保护窗）；
  2. `pin_input.ts`（6 位分格状态机：粘贴清洗、退格回跳、错 5 次锁定 60s 单调到期时间戳、防刷新绕过）；
  3. `fingerprint_grid.ts`（64 位小写 hex 严格校验、4×4×4 分组、双侧逐组 diff 返回精确差异组数与高亮掩码、零截断）；
  4. `transfer_reducer.ts`（单文件/批量不可变状态机：单调 `generation` 丢弃迟到帧、部分失败 `5 saved / 1 failed / 4 incomplete` 绝不整单回滚、`DiskPublishUnsupportedFs` fail-closed 阻断无强行覆盖）；
  5. `trust_state_view.ts`（四态 + `MismatchLocked` + `StoreCorruptOrUnreadable` 映射，未勾选确认禁直通 `Trusted`）；
  6. `toast_queue.ts`（`2600ms` 自动回收、同屏上限 `2`、切视图即清空）；
  7. `modal_sheet.ts`（`alertdialog` 焦点陷阱、默认焦点安全按钮、高危禁点遮罩关、`Esc` 退出）；
  8. `conn_tier_badge.ts`（`Tier 0–4` 元数据 + `DEC-016` 策略函数 + `R3` 事实/未知结构化模型）。
- `W2-Test-Author` 在 `ui-design-system-lab/tests/*.test.mjs` 编写基于 `node:test` + `node:assert/strict` 的全覆盖单元测试（导入 `dist/components/*.js`）；主控验证 `tsc --noEmit` + 编译 + `node --test` 全绿并记录用例总数与通过数 → 写入 Wave 2 检查点。

### Wave 3：Web 门户实时预览 + 现场操作速查卡 + `P0-M10` 备注清理（并行 2 Worker）
- `W3-Portal-Preview`（独占 `prototypes/web-portal-ui-preview/` + `checks/verify_web_portal_preview.py`）：
  - 基于 Wave 2 `ui-component-kit` + `docs/design/tokens.css` 构建手机优先（兼顾桌面）免安装 Web 门户端到端交互预览（**完全独立，不碰 `m3a-https`**）；
  - `verify_web_portal_preview.py` 启动纯 stdlib 本地 `127.0.0.1:0` 模拟后端（支持模拟 PIN 校验/5 错锁 60s/轮换、分块上传进度与强断清理、WS 回声、`HTTP` 兼容警示开关状态），驱动 headless Chrome + Firefox 实测：桌面 `1280×800` 与手机 `390×844` 零溢出、零 console 错、真实进度 `scaleX` 与 `aria-valuenow` 同步、断流后 `.part` 已清理反馈、PIN 锁 60s 倒计时与刷新不绕过、`alertdialog` 焦点陷阱与 `Esc` 退出、`DEC-016` 非直连禁用聊天、导出截图至 `target/phase0/t007-runs/portal-preview/screenshots/`。
- `W3-Ops-Polish`（独占 `docs/handoffs/operator-field-test-checklist.md` + `P0-M10-cross-proto-drill.py` 仅 `notCovered` 文字）：
  - 精简编写现场操作员速查卡（≤100 行，覆盖 Wayland/KDE/Dolphin/干净机、iOS Safari、`windows-field-bundle.zip`、`macos-field-bundle.tar.gz`、`campus-p0a-bundle.tar.gz` 精确命令与回填路径）；
  - 更新 `P0-M10-cross-proto-drill.py` 过期 `notCovered` 备注文字（不改断言）并重跑输出至 `target/phase0/t007-runs/m10/`。
- Wave 3 检查点 → 写入 `T-007-handoff.md`。

### Wave 4：单一权威 Token 编译器 + 4 份 Batch 2 规格预稿（并行 2 Worker）
- `W4-Token-Compiler`（独占 `checks/sync_design_tokens.py` + 确认 `docs/design/tokens.{css,generated.ts}` 与 `tokens.json` 完全一致）：
  - 纯 stdlib 实现 `--generate` / `--check` / `--self-test`（检验篡改值/缺失变量/多余变量均报错 exit `20`），确保未来 `apps/web-ui` 改 `tokens.json` 一键同步 CSS 与 TS。
- `W4-Spec-Drafter`（独占 `docs/handoffs/spec-drafts/`，**严禁碰 `docs/specs/`**）：
  - 产出 4 份标注 `DRAFT — PENDING PHASE 0 EXIT GATE` 的高完成度规格预稿（每份 ≤220 行，紧扣 `M1–M10` 实测与 `docs/design/`）：
    1. `01-proto-v2-wire-and-ack.draft.md`（帧编码、不可变 `generation`、4 阶段 ACK 与 `EmptyDirOffer`、12 选 10 隔离、独立块续传、`DEC-016`）；
    2. `02-error-codes-and-trust-states.draft.md`（全仓错误码与 UI 映射、`TrustAuthError` 四态+`MismatchPersistFailed`、`DiskPublishUnsupportedFs`、`R3` 诊断 JSON）；
    3. `03-storage-sqlite-and-backup.draft.md`（`rusqlite` bundled WAL + FIFO Actor、`.corrupt.<ts_ms>.<seq>`、`trust_pins.json` 隔离与零私钥备份、4 阶段有序停机）；
    4. `04-web-portal-security-and-phase1-cards.draft.md`（`rcgen`+`rustls` + 64-hex DER SHA-256 + PIN + 全路由禁 `TE`+`3s` 体超时 + 红字 HTTP 门、Phase 1 按 crate 并行派单卡切分与 `clippy`/`rusqlite` 前置清单）。
- Wave 4 检查点 → 写入 `T-007-handoff.md`。

### Wave 5：全量零退化总验收 + 独立三轨只读复审 → 硬门停机
1. 主控串行执行并记录退出码：
   - `py_compile` 全部新增/修改 `.py`；
   - `sync_design_tokens.py --self-test` 与 `--check`；
   - `verify_ui_design_system.py --self-test` 与 `--root "$PWD" --output-dir target/phase0/t007-runs/ui-lab`；
   - `node --test`（`ui-component-kit` 全量单测）；
   - `verify_web_portal_preview.py --self-test` 与 `--root "$PWD" --output-dir target/phase0/t007-runs/portal-preview`；
   - `verify_phase0_prototypes.py --root "$PWD" --json`（仍 `exit 0`）；
   - `P0-SETUP.py --safety-only`（18/18 `Pass / exit 0`，归档至 `target/phase0/archive/`）；
   - 5 个 `field-kit` 工具 `--self-test` / `--dry-run`。
2. 派发 3 个独立只读审计子智能体（全部 `Model: "inherit"`）：
   - **`Visual-Critic-T007`**（唯一读图代理，仅返回纯文本报告，检查 Wave 1 + Wave 3 新截图）；
   - **`Design-Auditor-T007`**（对照 `apple-hig-reviewer` + `emil-design-eng` 审查 `docs/design/`、`ui-component-kit`、`web-portal-ui-preview`）；
   - **`Spec-Code-Auditor-T007`**（审查 `spec-drafts/` 与 `M1–M10` 事实一致性、6 基线 SHA、禁区零触碰、零外链/零 `any`/零 `unsafe`、零残留进程）。
3. 若发现阻断项，派回原 Worker 最多 2 轮收敛复验；最终定稿 `docs/handoffs/T-007-handoff.md` 并更新 `docs/STATUS.md`（仅顶部时间/写入者置`空闲` 与 §1.3 索引），**停手汇报，严禁 commit/push/merge，严禁进 Phase 1**。

---

## 5. 量化验收标准与诚实五态

- Wave 1–5 均在 `T-007-handoff.md` 有独立检查点与实际退出码；若因额度中断，未启动波次诚实标 `NotRun`。
- 已完成波次须全绿：零 `BLOCKING`、零外链、零 `any`、零非合成层动画、Token 三端一致、`node --test` 100% Pass、Chrome/Firefox 零溢出零 console 错、`verify_phase0_prototypes.py` `exit 0`、`P0-SETUP --safety-only` `18/18 Pass`、6 基线 SHA 零变动、零残留后台进程。

---

## 6. 交接契约

1. `docs/handoffs/T-007-handoff.md`（≤140 行）：逐波次完成矩阵、全部子智能体 ID + `Model: "inherit"` 确认、各命令与退出码、`node --test` 用例数、浏览器实测与截图路径、3 轨审计结论摘要与诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 7. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档；完整证据见 [T-007-handoff.md](../../handoffs/T-007-handoff.md)）。
- **独立核验**：
  - 12 个子智能体全员 `Model: "inherit"`；三轨只读独立复审均 0 `BLOCKING`；主控与非读图审计代理零读 PNG；
  - 6 份核心基线 SHA-256 零变动；`docs/specs/` 仍仅含 `README.md`（未越权解锁）；`P0-M10` diff 精确仅第 779 行备注；`ui-design-system-lab/` 与 `web-portal-ui-preview/` 零 `any`/零 `@ts-ignore`/零 `innerHTML`/零 `transition: all`/零外链（仅标准 SVG namespace）；零残留进程；
  - `sync_design_tokens.py --check` `Pass`（`:root` 311 / 暗色 81 双块逐字一致，`tokens.css` 0 行 diff）、`node --test` `43/43`、`verify_phase0_prototypes.py --json` `exit 0`（11/11 Linux Pass）、`portal-preview-w5/result.json` `status=Pass`、`P0-SETUP --safety-only` `18/18` 已归档。
- **综合决策与下一棒**：诚实记录的可选微抛光（因 `429` 中止）与 `web-portal-ui-preview` 模拟服务端 `429→423 Locked` 对齐、`P0-M10` 第 8/681 行历史措辞清理，连同 **桌面壳 6 视图实时预览（`desktop-tauri-ui-preview`）**、**运行时 DTO Schema 校验原型（`ipc_schemas.ts`）**、**Phase 1 离线依赖/工具链盘点** 与 **统一总验收聚合脚本（`verify_all_phase0_assets.py`）** 一并签发为 `T-008`。
