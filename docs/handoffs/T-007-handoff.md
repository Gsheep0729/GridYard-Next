# 任务交接：T-007（超长夜间 5 波次马拉松）UI 抛光 / 组件库 / Web 门户实时预览 / Token 编译器与 Batch 2 规格预稿

- **分支**：`feat/t007-overnight-ui-kit-portal-preview-and-spec-drafts`（基于 `main` `6251a48`，未执行 `commit/push/merge`）
- **状态**：`Pass`（Wave 1–5 全部完成；三轨独立复审均 **`blocking: none`**；`P0-SETUP --safety-only` `18/18 Pass`；另：审计后可选 `web-portal-ui-preview` 微抛光因子智能体 `RESOURCE_EXHAUSTED (429)` 未执行，源码 mtime `05:59` 早于 `06:06:54` Wave 5 实测，无半成品）
- **日期**：`2026-12-19` ｜ **范围**：严格在 `T-007` §3 白名单内，Phase 0 禁区与 6 份核心基线零变动

## 1. 五波次完成矩阵

| 波次 | 内容 | 状态 | 核心证据 / 退出码 |
| :--- | :--- | :---: | :--- |
| Wave 1 | `T-006` 尾项抛光（`POLISH-1..3` / `MINOR-1..4`）与 `verify_ui_design_system.py` 收紧 | `Pass` | `verify_ui_design_system.py` `exit 0`（6/6 Pass），`--self-test` **`36/36 Pass`**，`Visual-Critic-W1` `Pass with minor polish`（0 `BLOCKING`） |
| Wave 2 | 零依赖 `ui-component-kit`（8 严格 TS 模块）+ Node 22 `node --test` | `Pass` | `tsc --noEmit` & 编译 `exit 0`；`node --test` **`8 suites / 43 tests / 43 pass / 0 fail / exit 0`** |
| Wave 3 | `web-portal-ui-preview` + `verify_web_portal_preview.py` + `operator-field-test-checklist.md` + `P0-M10` 注释清理 | `Pass` | `verify_web_portal_preview.py` `--self-test` **`35/35`** & 实测 **`Pass / exit 0`**；速查卡 `93` 行；`P0-M10` `5/5 Pass / exit 0` |
| Wave 4 | `sync_design_tokens.py` + 4 份 `docs/handoffs/spec-drafts/*.draft.md` | `Pass` | `tokens.css` **0 行 diff**；`tokens.generated.ts` TS 严检 `exit 0`；`--self-test` **`16/16`**；4 预稿 115–159 行均 ≤220 行 |
| Wave 5 | 全量零退化总验收 + 独立三轨只读复审 | `Pass` | 15/15 自动门禁实测 **`exit 0`**（含 `P0-SETUP --safety-only` `18/18`、`verify_phase0_prototypes` `exit 0`、5 `field-kit` 全过）；三轨审计全 0 `BLOCKING` |

## 2. 子智能体清单与模型一致性确认（全部 `Model: "inherit"`，零降级）

| 波次 | 角色 | 类型 | 会话 ID | 模型 | 状态 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| W1 | `W1-UI-Polisher` | `self` | `57d72c3f-c654-45f1-95c8-8ad2980dbe68` | `inherit` | `Pass` |
| W1 | `W1-QA-Tightener` | `self` | `ba44134d-dfed-46ac-a008-b7192dc8cbdd` | `inherit` | `Pass` |
| W1 | `Visual-Critic-W1` | `research` | `31a35953-4995-423e-a37d-11b27d6443bb` | `inherit` | `Pass with minor polish` |
| W2 | `W2-Kit-Author` | `self` | `dda9a924-e8f0-4b60-9243-be620dc74185` | `inherit` | `Pass` |
| W2 | `W2-Test-Author` | `self` | `305ff9f9-eb7d-405c-84f2-575cdf7a3370` | `inherit` | `Pass` |
| W3 | `W3-Portal-Preview` | `self` | `9ba1de7e-cc41-4596-8541-82ea7523a827` | `inherit` | `Pass`（可选尾轮抛光遇 `429` 未执行） |
| W3 | `W3-Ops-Polish` | `self` | `abdf239c-d112-436a-8694-d16c42562c43` | `inherit` | `Pass` |
| W4 | `W4-Token-Compiler` | `self` | `ecd188e7-e790-4b46-887f-6609517973b9` | `inherit` | `Pass` |
| W4 | `W4-Spec-Drafter` | `self` | `92480a85-64b2-40de-9de2-7b6f4818d4fe` | `inherit` | `Pass` |
| W5 | `Visual-Critic-T007` | `research` | `cf3e3ea4-44ef-4dba-a8d6-504670cea5c3` | `inherit` | `Pass with minor polish` |
| W5 | `Design-Auditor-T007` | `research` | `4c390223-9fd2-4584-bd5c-6112bafcef9b` | `inherit` | `Pass with minor info` |
| W5 | `Spec-Code-Auditor-T007` | `research` | `9eebb916-c61e-4087-a2c4-313cb4cf90a1` | `inherit` | `Pass with minor info` |

> 主控与非读图审计代理未读取任何 PNG 图片；`Visual-Critic*` 仅返回纯文本审阅结论。

## 3. 各波次核心交付与变更清单

- **Wave 1（抛光与 QA 收紧）**：`ui-design-system-lab/{styles.css,src/{dom,views,main}.ts}`、`docs/design/0{1,2,3}-*.md`、`verify_ui_design_system.py`（全局 `scroll-padding-top`：桌面 `72px ≥ 52px` / 390px `112px ≥ 91px`；移除 2 处 `.fp-group` `overflow: hidden` 且 32/32 组零裁切；390px 横滚导航隐藏滚动条 + 边缘渐隐 + 激活项居中；主蓝按钮 ≤ 2；全量 7 处 Toast `fail_on_overlap=True`；`scaleX ↔ aria-valuenow/100` 校验误差 `0.0`；后半程 `trust-pin-lock-late.png` 与 `mobile-trust-mismatch-peer2.png`）。
- **Wave 2（零依赖组件库与单测）**：新增 `ui-design-system-lab/src/components/{ime_guard,pin_input,fingerprint_grid,transfer_reducer,trust_state_view,toast_queue,modal_sheet,conn_tier_badge}.ts`（零 DOM 全局、零 `any`、零 `@ts-ignore`、零外链，全部接入实验室零死代码）及 `ui-design-system-lab/tests/*.test.mjs`（8 文件、43 用例）；顺带居中 390px `.segmented-strip`/`.segmented-inline` 激活项。
- **Wave 3（Web 门户实时预览与现场速查）**：新建独立 `docs/phase0/workspace/prototypes/web-portal-ui-preview/`（经白名单 `/design/tokens.css` 与 `/kit/*.js` 复用全部 8 模块，零改 `m3a-https`）、`verify_web_portal_preview.py`（纯 stdlib 本地模拟后端 + RFC 6455 `/ws/echo` + Chrome CDP + Firefox 像素烟测）、`docs/handoffs/operator-field-test-checklist.md`（93 行，覆盖剩余 6 项外部实机/校园实网门禁）；`P0-M10-cross-proto-drill.py` 仅更新第 779 行 `notCovered` 过期备注（零断言变更）。
- **Wave 4（Token 编译器与 Batch 2 规格预稿）**：新建 `sync_design_tokens.py`、`docs/design/tokens.generated.ts`（440 行，`:root` 311 / 暗色 81 / 7 时长 / 6 缓动，`tokens.css` SHA-256 `40cba100...ab6089` **0 行 diff**）；新建 `docs/handoffs/spec-drafts/{01-proto-v2-wire-and-ack,02-error-codes-and-trust-states,03-storage-sqlite-and-backup,04-web-portal-security-and-phase1-cards}.draft.md`（141/159/157/115 行，全带 `DRAFT — PENDING PHASE 0 EXIT GATE`，零触碰 `docs/specs/`；主控已将 `04` 预稿中 `tokens.generated.ts` 的 `TBD` 同步为实际路径）。

## 4. Wave 5 串行总验收命令与退出码

| 命令 | 退出码 | 关键指标 / 证据路径 |
| :--- | :---: | :--- |
| `python3 -W error -m py_compile {verify_ui_design_system,verify_web_portal_preview,sync_design_tokens,P0-M10-cross-proto-drill}.py` | `0` | 零警告 |
| `python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --self-test` / `--check` | `0` / `0` | `16/16 Pass`；`rootVarCount=311`, `darkVarCount=81`, `darkBlocksVerbatimEqual=true` |
| `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --self-test` | `0` | `36/36 Pass`（`target/phase0/t007-runs/qa-selftest/self-test.json`） |
| `python3 -I docs/phase0/workspace/checks/verify_ui_design_system.py --root "$PWD" --output-dir target/phase0/t007-runs/ui-lab-w5` | `0` | `6/6 Pass`（`pinLockLate` `23s`/`24s` 后半程、`peer2` `c742 [≠]` 完整、10+1 进度条误差 `0.0`、7/7 Toast 零遮挡） |
| `/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/node --test ui-design-system-lab/tests/*.test.mjs` | `0` | `8 suites / 43 tests / 43 pass / 0 fail` |
| `python3 -I docs/phase0/workspace/checks/verify_web_portal_preview.py --self-test` | `0` | `35/35 Pass` |
| `python3 -I docs/phase0/workspace/checks/verify_web_portal_preview.py --root "$PWD" --output-dir target/phase0/t007-runs/portal-preview-w5` | `0` | `Pass`（HTTP 安全探针 7/7、Chrome 142 零溢出/零外链/零 console 错/PIN 刷新不绕过 60s 锁/上传 `scaleX=0.2` 误差 `0.00000`/断流 `.part` 清理/HTTP 实底 `alertdialog` 焦点陷阱/`DEC-016` 禁聊留草稿/WS 回声、Firefox 143 烟测 `nonBgRatio=0.1692`/`distinctBuckets=66`） |
| `python3 -I docs/phase0/workspace/checks/P0-M10-cross-proto-drill.py --root "$PWD" --output-dir target/phase0/t007-runs/m10` | `0` | `5/5 Pass`（Wave 3 收口实测，`durationMs=2058.1ms`, `lingeringPids=[]`） |
| `python3 -I docs/phase0/workspace/checks/verify_phase0_prototypes.py --root "$PWD" --json` | `0` | 零退化（10 原型全过） |
| `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir "$PWD/docs/phase0/results/<stamp>"`（已归档） | `0` | **`18/18 Pass`**, `allSafetyFailures=[]`（`target/phase0/archive/20261218T210713Z-P0-SETUP-safety-t007-final`；`docs/phase0/results/` 无残留） |
| 5 个 `docs/phase0/field-kit/*.py` (`--self-test` / `--dry-run`) | 全 `0` | 5/5 Pass |

> 浏览器截图路径：`target/phase0/t007-runs/ui-lab-w5/screenshots/`（14 张）与 `target/phase0/t007-runs/portal-preview-w5/screenshots/`（8 张：`portal-mobile-{pin,locked,uploading,aborted-cleaned}.png`、`portal-desktop-{upload,http-alertdialog,dec016-relay}.png`、`portal-firefox-smoke.png`）。总验收日志：`target/phase0/t007-runs/wave5-verify/summary.log`（首轮 14/15 `exit 0`，`P0-SETUP` 改按 `docs/phase0/results/` 路径约束重跑 `exit 0` 并归档）。

## 5. 三轨独立复审摘要与诚实未覆盖项

- **`Visual-Critic-T007`（纯文本）**：`Pass with minor polish`（**0 `BLOCKING`**）。确认 `mobile-trust-mismatch.png` 中 `MismatchLocked` 已完整居中零裁切、`peer2` 与 `trust-pin-lock-late`（`23s`）及 `portal-firefox-smoke` 全部正常；记录 3 项非阻断 `P1`（移动端断流 Toast 遮挡内联横幅、开启新上传/弹窗前清理残留 Toast、`portal-desktop-http-alertdialog` 焦点环停在复选框）与若干 `P2`（锁环补 `s` 单位、390px 统计卡 2+1、`KiB` 孤立换行、桌面步骤 4 折叠线）。
- **`Design-Auditor-T007`**：`Pass with minor info`（**0 `BLOCKING`**）。实核 `tokens` 同源（0 裸色/0 `--gy-raw-*`）、合成层白名单、零外链/零 `any`/零 `innerHTML`、8 模块零重复；提示 5 项 Phase 1 前收敛建议（断流标题按 `partCleaned && remainingPartFiles===0` 分支、`body` `overflow-x: clip`、`alertdialog` 键盘监听上移至 `document`、窄屏导航 `padding-block` 略增至 6–8px、步骤 1 显式带外确认勾选框）。
- **`Spec-Code-Auditor-T007`**：`Pass with minor info`（**0 `BLOCKING`**）。**6/6 核心基线 SHA-256 与 `STATUS.md` §3 完全一致**；**禁区 `clean`**；`P0-M10` diff 确认仅第 779 行备注；安全扫描 `clean`；**零残留后台进程**；4 份预稿关键数据与 `M1–M10` 实测一致。
- **诚实未覆盖项与 Phase 1 待拍板**：
  1. 审计后拟对 `web-portal-ui-preview/` 执行的可选微抛光因子智能体触发 `RESOURCE_EXHAUSTED (429)` 中止未落盘（`portal.ts`/`styles.css` 未改，留待下轮或迁入 `apps/web-ui` 时一并闭环）；
  2. 预览模拟服务端 PIN 锁态返回 HTTP `429`（生产 `m3a-https` 与 `SPEC-02` 保持 `423 Locked`）；`P0-M10` 第 8 行 docstring 与第 681 行 `m3aTeClNote` 留旧措辞（遵守白名单未扩改）；
  3. 4 份预稿已标注 `ADR-001` 与微原型差异（`10 B` vs `18 B GYP2`、`ChatRelayForbidden` vs `Disallowed`、`128-bit` vs `256-bit` token、`m8 unknowns` vs `unknownItems`）及 `WP-08` 框架选型/`Zod`；
  4. **外部硬件/校园实网门禁未变**：`P0-A`、`P0-B1` 余 4 项、`P0-B2`、`P0-B3`、`P0-B4` `iosSafari`、`P0-M2` Win+macOS，以及离线 `clippy`/`rustfmt` 与 `rusqlite` bundled 许可审查。**未解锁 `docs/specs/`，未进入 Phase 1。**
