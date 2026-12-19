# 任务交接：T-009（主控 + 同模型多智能体 4 波次收官批次）Batch 2 裁决单 / 统一错误码目录 / 10 项不变量 UI-IPC 模拟 E2E / 离线 CI 预案与收据新鲜度门控

- **分支**：`feat/t009-batch2-reconciliation-e2e-mock-and-release-prep`（基于 `main` `1784e33`）
- **状态**：`Partial Accepted & Closed (Option B)`（用户暂停 `T-009` 并指示立即合入已完成部分：`Wave 1 Pass`、`Wave 2a Pass`；`Wave 2b/2c/3/4 NotRun`，转入 `DEC-017–DEC-021` 终局架构决策回填）
- **日期**：`2026-12-19` ｜ **范围**：严格受 `T-009` §4 白名单 + §3 勘误约束

## 1. 四波次完成矩阵

| 波次 | 内容 | 状态 | 核心证据 / 退出码 |
| :--- | :--- | :---: | :--- |
| Wave 1 | `batch2-decision-sheet.md` + 零依赖 `error_catalog.ts` / `tests/error_catalog.test.mjs` | `Pass` | `tsc --noEmit` `exit 0`；`node --test` **`82/82`**（16 suites，原 68 + 新 14，0 skipped）；严格引用核对 `14/14`；`verify_ui_design_system.py` `6/6`；裁决单 `114` 行（≤160；26 项裁决 + 6 项非裁决；210 处 `文件:行号` 引用机械核验全在范围内） |
| Wave 2 | `T-008` 两项收尾微修 + `verify_e2e_mock_flows.py` + `verify_all_phase0_assets.py` 新鲜度门控 | `Partial`（2a `Pass`，2b/2c `NotRun`） | 2a：`tsc` `exit 0`、检查器 `--self-test` `53/53` + 实跑 `Pass`、窄窗探针 `156/156`；2b/2c 因选项 B 提前收口未执行 |
| Wave 3 | `release-prep/{ci-matrix.yml.draft,offline-bootstrap-runbook.md,validate_release_prep.py}` | `NotRun` | 因选项 B 转入 `DEC-017–DEC-021` 决策回填与 `Phase 1-α` 筹备未执行 |
| Wave 4 | 全量回归 + 三轨独立审计（`Visual-Critic` / `Design-Auditor` / `Code-Spec-Auditor`）→ 停手汇报 | `NotRun` | 同上（已由总架构师复核 diff、`tsc`、`node --test 82/82` 与 Wave 2a 既有收据并备案归档） |

## 2. 子智能体清单与模型一致性确认

| 波次 | 角色 | 派发方式 | 子智能体 ID | 模型 | 状态 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| W1 | `W1-Decision-Sheet` | 原生 `Agent` | `agent_89893d04-78ef-4e9d-959d-b1b1183cf912` | 自报 `account:zai-start-plan/GLM-5.4`（= 主控，零降级） | `Pass`（主控独立复核 + 2 处事实同步） |
| W2 | `W2-Preview-Microfix` | 原生 `Agent` | `agent_65766aea-ec3f-4816-965c-42555ec8bd29` | 自报 `account:zai-start-plan/GLM-5.4`（= 主控，零降级） | `Pass`（主控独立复核 + 断点收敛修正） |
| W2 | `W2-E2E-Mock` | 原生 `Agent` | `agent_aa01ca37-80d5-4863-a7ac-e7b3bf239ee3` | 中止前未及自报 | `Interrupted`（用户暂停；`verify_e2e_mock_flows.py` 未落盘，零写入） |
| W1 | `W1-Error-Catalog` | 原生 `Agent` | `agent_a02db80b-08e2-4490-93dd-9162797a8c08` | 自报 `account:zai-start-plan/GLM-5.4`（= 主控 `ListModels [current]`，零降级） | `Pass`（主控独立复核 + 1 项收敛修正） |

> **模型与派发注记（如实记录）**：本宿主 `CreateSession` 拒绝 `inherit` 哨兵；显式传同模型 `account:zai-start-plan/GLM-5.4` 所建的两个 root 会话（`sess_d06c02b5-…`、`sess_0212cdba-…`）均停在权限审批且零写入，已中止并按用户指示归档。经用户当面确认改用**原生 `Agent` 子智能体**；该工具在本宿主无 `model` 参数、模型由类型定义决定（项目与用户目录均无 `.zcode/agents/` 覆盖），故每次派发均要求子智能体在回报首行**自报系统提示中的模型名**并登记于上表；若自报为降级模型则丢弃其产出并保留检查点停手。

## 3. 总架构师勘误（T-009 errata，`2026-12-19` 当面裁决，已在验收归档阶段备案；供 `Code-Spec-Auditor-T009` 核对放行）

1. **`SVG_NS` 白名单特批 1 行**：授权修改 `docs/phase0/workspace/prototypes/desktop-tauri-ui-preview/src/icons.ts:4` 为 `export const SVG_NS = "http://www.w3.org/2000/svg";`，并在 `desktop.ts`（原 `:1846`）改为 `import { SVG_NS }` 复用；**严禁改 `icons.ts` 其他任何行**。`verify_desktop_ui_preview.py` 为动态扫描无硬编码行号，重跑即可。
2. **`.fp-grid-8x4 role="row"` 落点更正**：按实际位置在 `desktop-tauri-ui-preview/src/desktop.ts`（原 `:1209`）与 `styles.css` 修复——每 8 组包一层 `<div class="fp-row" role="row">`；建议 `.fp-grid-8x4 { display: grid; gap: var(--gy-fp-group-gap); }` + `.fp-row { display: grid; grid-template-columns: repeat(8, minmax(0, 1fr)); gap: var(--gy-fp-group-gap); }`，且 `≤960px` 下改 `repeat(4, minmax(0, 1fr))`；避免 `display: contents`（跨引擎无障碍兼容性坑）；改后重跑 `verify_desktop_ui_preview.py`。
3. **门户 `.fp-matrix` / `.fp-row` 保持只读**（不强改 `portal.ts`）：若发现缺 ARIA role 或 `<960px` 问题，如实记入本交接即可。
4. 其余要求与白名单不变。

## 4. 检查点与产出摘要

- Wave 0：已创建并切换至目标分支，建立本交接骨架。
- Pause 检查点 1 / 2（`14:16` / `14:25 +09:00`）：两次按指令暂停，均无任何 Wave 产物写入。
- **Wave 1 启动检查点（`2026-12-19T14:33+09:00`）**：`HEAD=1784e33=main`、`git status --short` 仅 `?? docs/handoffs/T-009-handoff.md`；并行派发 `W1-Decision-Sheet` 与 `W1-Error-Catalog`（写集互不相交）。
- 主控预检备忘：`.fp-grid-8x4` 现为 `role="grid"` 直接挂 `role="gridcell"`（缺 `role="row"`）；现有 CSS `.fp-grid-8x4` 在 `styles.css:712`（8 列）、`≤960px` 块在 `:1460`；`--gy-fp-group-gap` 定义于 `docs/design/tokens.css:318`（勘误建议的 token 实存）。
- 完整性基线（`14:35 +09:00`，存 `target/phase0/t009-runs/_integrity/`）：6 份核心基线 SHA-256 与 `STATUS.md` 登记值逐一相符；`target/phase0/` 清单快照 `161,529` 文件 / `317` 顶层项，收尾时比对证明零删除。
- **W1-Error-Catalog 中途验收（主控独立复核）**：`error_catalog.ts` 1825 行（51 码全 `pending-batch2`、14 条别名记录、零 `any`/DOM/外链/非空断言、编译产物零运行时 import、深冻结、`Map` 查表防原型链）+ `tests/error_catalog.test.mjs`；`tsc --noEmit` `exit 0`；`node --test` **`82/82`、16 suites、0 fail、0 skipped**（原 68 + 新 14）；`verify_ui_design_system.py` `exit 0`（6/6，收据 `target/phase0/t009-runs/ui-lab-w1/`）。**主控收敛修正**：原测试把仓库外文档精确行号写死为断言（242 条引用逐行比对 + 2 处行号切片），已改为默认与行号无关、逐行核对仅在 `GRIDYARD_ERROR_CATALOG_STRICT_CITATIONS=1` 时启用；两种模式均实跑 `Pass`，并以“内存平移 `AGENTS.md` 一行”负例证明门控有效（严格模式 `Fail`、默认模式 `Pass`，零文件改动）。
- **W1-Decision-Sheet 验收（主控独立复核）**：`docs/handoffs/batch2-decision-sheet.md` `114` 行，状态 `PENDING OWNER SIGN-OFF`、全文无“已冻结”表述；A 组任务卡点名 16 组冲突全部映射到 `B2-D01..D26`（帧头/魔数 D01–D02、`MsgType` D03、流头 D04、`Flags` D05、编码 D06、`ChatRelay*` D10、`TrustPins*` D11、`TrustMismatch*` D12、`unknowns` D13、`NonLoopbackForbidden` D14、`PRAGMA` D16、副文件 D17、Token D20、闲置/吊销 D21、`Sec-Fetch-Site` D22、WS 子协议 D23、`WP-08` 框架 D24、`Zod`⇄`serde` D25），预稿 4 份末尾 `TBD` 清单逐条有归属（另 D07–D09/D15/D18/D19/D26 与非裁决项 `B2-N01..N06`）；主控机械核验 `28` 个被引文件、`210` 处 `文件:行号` 全部在范围内，语义抽样 `36` 行逐条吻合。**主控同步 2 处并行撰写造成的事实滞后**（D15“查表器尚未落盘”→ 已落盘并复核；D14 `testOnly` → 目录实存字段 `userVisible: false`）。**待 Wave 2 后复核项**：D10 引用的 `desktop-tauri-ui-preview/src/desktop.ts:1633,1738` 属易变文件，`W2-Preview-Microfix` 改动后须重新核对行号。
- **Wave 1 关闭检查点**：Wave 1 两项全部 `Pass`；`W2-Preview-Microfix` 已于 Wave 1 尾段提前派发（写集不相交，Wave 2 余下两步仍按序串行）。
- **裁决单外部回填注（非主控所为）**：`batch2-decision-sheet.md` 于 `15:37:31 +09:00` 被本主控流程之外的写入者改动（行数 `114→116`）：§8 勾选框被填（多数采纳推荐；`B2-D07` 选备选 `1 MiB`；`B2-D24/D26` 选备选 React 19 + Tailwind + Zod 并复用 Phase 0 纯 TS 逻辑层；若干“另议”注记），文末回填注自称“按负责人转发的复核建议回填，尚未签字、未冻结”。主控未做此改动、未回退，仅同步 `B2-D10` 的 `desktop.ts` 行号引用（`:1633,1738`→`:1644,1749`，Wave 2 微修致漂移）；复核后 `116` 行、`210` 处引用全部有效、无“已冻结”表述。**请负责人确认该回填是否出自本人授意。**
- **W2-Preview-Microfix 验收（主控独立复核）**：仅改 `icons.ts`（恰 1 行 `export const SVG_NS`，§3 勘误 1）、`desktop.ts`（`import { SVG_NS }` 复用、内联命名空间清零；指纹网格每 8 组包一层 `role="row"`，实存 **16 格 = 2 行 × 8 列**，`aria-rowindex`/`aria-colindex` 齐全，§3 勘误 2）、`styles.css`。`tsc --noEmit` / 构建 `exit 0`；`verify_desktop_ui_preview.py --self-test` **`53/53`**、实跑 **`Pass / exit 0`**（收据 `target/phase0/t009-runs/desktop-preview-w2-final/`）。**主控收敛修正**：子智能体为做到 390 宽零溢出把整个 `≤960px` 外壳改为单列堆叠，会连带改变 `960px`（规格最小支持宽）的双栏布局，并把 PIN 格缩到 `40.8px`（低于 `--gy-touch-min`）；已改为外壳堆叠与 PIN `3+3` 换行落到新断点 `≤720px`（721–960 保持双栏，PIN 全程 `44px`）。窄窗探针复跑 **13 档宽度（961→390）× 6 视图 × 2 主题 = `156/156` 零溢出**（scrollWidth 与几何双判据），附加检查 `78/78`，内存负对照可检出（收据 `target/phase0/t009-runs/desktop-narrow-probe/result-controller.json`）；布局实测 `960/721` 双栏（侧栏 `248px` 在左）、`720/390` 堆叠。
- **门户只读检查结论（§3 勘误 3，未改门户任何文件）**：`web-portal-ui-preview/src/portal.ts:1268-1292` 的 `.fp-matrix`（无 `role`、无 `aria-label`）与 `.fp-row` ×4（无 `role`）未设 `grid`/`row`/`gridcell` 语义，仅 `.fp-group` ×16 为原生可聚焦 `<button>` 且带 `aria-label`；溢出方面 `{960,959,900,820,720,600,390}×4 步骤×2 主题 = 64/64` 零溢出（门户断点为 `820/600`，无 `960` 断点）。留待 Phase 1 迁入 `apps/web-ui` 时补 ARIA。
- **Pause 检查点 3（`2026-12-19T15:58+09:00`，用户指令“暂停”）**：`W2-E2E-Mock` 已 `TaskStop` 中止，中止时尚在调研、**未写入任何文件**（`docs/phase0/workspace/checks/verify_e2e_mock_flows.py` 不存在，`target/phase0/t009-runs/e2e-mock/` 不存在）；`pgrep` 无残留 headless Chrome 与检查器进程；`HEAD=1784e33`、分支不变；`git status --short` = 3 个 ` M`（`desktop-tauri-ui-preview/src/{desktop.ts,icons.ts}`、`styles.css`）+ 4 个未跟踪（本交接、裁决单、`error_catalog.ts`、`error_catalog.test.mjs`）；未执行任何 `commit/push/merge`；`docs/STATUS.md` 未改（写入者仍显示空闲，与暂停状态一致）。
- **恢复步骤**：① 向负责人确认 §4 所述裁决单外部回填是否出自其授意；② 以同一简报重新派发 `W2-E2E-Mock`（注意：桌面预览已含指纹网格 `role="row"` 行包裹与 `≤720px` 堆叠断点，`#…` 钩子 id 未变）；③ 其 `Pass` 后派发 `W2-Aggregator-Freshness`（T-009 收据布局约定：`target/phase0/t009-runs/{ui-lab-w4,portal-preview-w4,desktop-preview-w4,e2e-mock-w4}/result.json`，聚合器默认路径与 `staleAssets`/`--strict-freshness` 按此对齐）；④ 再进入 Wave 3、Wave 4。

## 5. 验收命令与退出码

- （待逐波回填）

## 6. 10 项模拟 E2E 映射表（UI/IPC Mock Only）

- （待 Wave 2 回填）

## 7. 磁盘只读分析摘要（严禁删除任何产物）

- （待 Wave 3 回填）

## 8. 三轨审计结论与诚实未覆盖项

- （待 Wave 4 回填）
