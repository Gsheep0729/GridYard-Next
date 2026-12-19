# 任务交接：T-008（主控 + 同模型多智能体 4 波次）门户微抛光 / 桌面壳实时预览 / 运行时 Schema 契约 / Phase 1 离线盘点与总验收聚合器

- **分支**：`feat/t008-desktop-preview-ipc-schemas-and-readiness`（基于 `main` `3dfdacb`，未执行 `commit/push/merge`）
- **状态**：`Pass`（Wave 1–4 全部完成；三轨独立复审全 **`BLOCKING: none`**，2 项 P1 抛光已闭环复审 `Pass`；`P0-SETUP --safety-only` `18/18 Pass`；`verify_all_phase0_assets.py` 诚实呈报 `softwareAssetsPass=true`、`phase0OverallReady=false`、`phase1ReadyForOffline=false`）
- **日期**：`2026-12-19` ｜ **范围**：严格在 `T-008` §3 白名单内，Phase 0 禁区与 6 份核心基线零变动

## 1. 四波次完成矩阵

| 波次 | 内容 | 状态 | 核心证据 / 退出码 |
| :--- | :--- | :---: | :--- |
| Wave 1 | `T-007` 尾项微抛光（`web-portal-ui-preview` + `429→423 Locked` + `P0-M10` 备注清理） | `Pass` | `tsc` `exit 0`；`verify_web_portal_preview.py` `--self-test` **`54/54`** & 实跑 **`Pass / exit 0`**（PIN 锁 `[401,401,401,401,423]`、Chrome 142 零错/桌面步骤 4 `aboveFold=true`、Firefox 143 `nonBgRatio=0.177121`）；`P0-M10` **`5/5 Pass / exit 0`**（`2053.29ms`） |
| Wave 2 | 零依赖 `ipc_schemas.ts`（`node --test`）+ `desktop-tauri-ui-preview/` + `verify_desktop_ui_preview.py` | `Pass` | `node --test` **`15 suites / 68 tests / 68 pass / 0 fail`**（原 43 + 新 25）；`verify_desktop_ui_preview.py` `--self-test` **`53/53`** & 实跑 **`Pass / exit 0`**（9/9 kit、Chrome 142 6 视图零错、Firefox 143 `nonBgRatio=0.42237`、P1 抛光复跑 `Pass`） |
| Wave 3 | `check_phase1_offline_readiness.py` + `docs/handoffs/phase1-kickoff-audit.md` | `Pass` | `--self-test` **`18/18 Pass`** & `--json` `exit 0`（诚实报告 `readyForPhase1Offline=false`，4 项 P0 缺口）；报告 `75` 行（≤120） |
| Wave 4 | `verify_all_phase0_assets.py` + 全量零退化回归 + 三轨独立复审 + P1 收敛 | `Pass` | `--self-test` **`24/24`** & `--json` `exit 0`（`7/7` 软件资产 `Pass`，6 外部核心门禁 `Blocked`）；`P0-SETUP --safety-only` `18/18`；5 `field-kit` 全过；`ui-lab-w4` `6/6`；三轨全 **`BLOCKING: none`** |

## 2. 子智能体清单与模型一致性确认（全部 `Model: "inherit"`，零降级）

| 波次 | 角色 | 类型 | 会话 ID | 模型 | 状态 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| W1 | `W1-Portal-Polisher` | `self` | `1e790afa-179a-4881-93db-38f859fae7a7` | `inherit` | `Pass` |
| W2a | `W2-Schema-Author` | `self` | `a980cdcf-29c1-4fdb-bf25-7ea74fa29894` | `inherit` | `Pass` |
| W2b | `W2-Desktop-Preview` | `self` | `2e9dcf5c-09e9-4aac-ae4d-c96344135669` | `inherit` | `Pass` |
| W3 | `W3-Offline-Auditor` | `self` | `5b550355-5580-4321-8ffe-2a36af3ab754` | `inherit` | `Pass` |
| W4a | `W4-Aggregator-Author` | `self` | `afb7ef93-7fd8-4570-8993-3f3b36ebbfbc` | `inherit` | `Pass` |
| W4 | `Visual-Critic-T008` | `research` | `862bb611-a2ac-4168-b0ff-65fea63b9c0a` | `inherit` | `Pass`（首轮 `Pass with minor polish` → 2 P1 闭环复审 `Pass`） |
| W4 | `Design-Auditor-T008` | `research` | `ad1bc1b4-4105-433c-b71d-556405f77cba` | `inherit` | `Pass with minor info` |
| W4 | `Code-Spec-Auditor-T008` | `research` | `8ad874f9-8f5b-4e24-9069-babdcf3bff5e` | `inherit` | `Pass with minor info` |

> 主控与非读图审计代理未读取任何 PNG 图片；`Visual-Critic-T008` 仅返回纯文本审阅结论。

## 3. 各波次核心交付与变更清单

- **Wave 1（微抛光与 `423` 对齐）**：`P0-M10-cross-proto-drill.py`（仅 L7–8 与 L681 清理过期 `M3A-HTTP-TE-CL-001` 描述，零断言改动）；`web-portal-ui-preview/{styles.css,src/portal.ts}`（断流标题按 `partCleaned && remainingPartFiles === 0` 分支、Toast 去重与操作前清理、`body overflow-x: clip`、`alertdialog` 文档级焦点陷阱 `0→1→0→0` 且初始焦点落 `保持 HTTPS`、锁环补 `s` 单位与 `role="timer"`、390px 统计卡 `2+1`、`.byte-unit` `KiB` 不换行、窄屏导航 `padding-block: 8px`、步骤 1 带外指纹确认勾选门禁、桌面步骤 4 折叠线收敛 `btnBottom=778.5px`、`429→423 Locked` 对齐）；`verify_web_portal_preview.py`（新增断言与负例自测，业务零 `429`）。
- **Wave 2（Schema 契约与桌面壳预览）**：新增 `ui-design-system-lab/src/components/ipc_schemas.ts`（零依赖/零 DOM/零 `any` Zod 等价校验层，14 命令/8 事件/Portal `423` 禁 `429`/Backup 禁止键递归扫描/单调 `generation` 门控/防 `__proto__`）与 `tests/ipc_schemas.test.mjs`（25 新测）；新建独立 `desktop-tauri-ui-preview/`（9/9 kit 全复用、`bridge.ts` 严格过 Schema 校验、6 视图、`12-choose-10` 折叠、`Tier 0–4`+`DEC-016` 禁聊保草稿、4 重 IME 拦截、`glass/balanced/solid`、备份零私钥、`DiskPublishUnsupportedFs` fail-closed 弹窗）与 `verify_desktop_ui_preview.py`。
- **Wave 3（Phase 1 离线盘点）**：新增 `check_phase1_offline_readiness.py`（纯 stdlib 只读扫描，零联网模块）与 `docs/handoffs/phase1-kickoff-audit.md`（75 行）：`rustc/cargo 1.100.1`（缺 `clippy`/`rustfmt`）、`cargo-deny 0.22.3`（`target/phase0/tools/bin/cargo-deny`）、`node 22.18.0` / `tsc 7.0.2`、`cargo-home` `514` `.crate`（468 唯一、`811.85 MiB`）、`target/phase0` `9.26 GiB`、分区总 `318.82` / 已用 `280.35` / 可用 `22.21 GiB`（Wave 4 实跑微动至 `22.18 GiB`）、SBOM SHA `ecaa12ea...71dd8b`（外部 Cargo `449` / 本地 `11` / `unapproved=0`）、已缓存 21 / 缺失 10 / 零依赖替代 1（`zod→ipc_schemas.ts`）/ 已有缓存替代 3。
- **Wave 4（总验收聚合器与 P1 收敛）**：新增纯 stdlib 只读 `verify_all_phase0_assets.py`（汇总 8 大资产，5 `live` + 3 `receipt`，拒写禁区且原子落盘，绝不覆写 `phase1-readiness.json` 与核心门禁）；P1 收敛微调 `desktop-tauri-ui-preview/{src/desktop.ts,styles.css}`（传输卡标注 `会话 gen#2` 与侧栏全局 `gen#3` 语义区隔、暗色顶栏分段控件选中态对齐 `.pill-btn.is-active` 纯 token 高对比、焦点陷阱跳过 `disabled`、View 4 倒计时环补 `role="timer"` 与 `aria-label`）及 `phase1-kickoff-audit.md` L57（`280.34→280.35 GiB`）。

## 4. 验收命令与退出码

| 命令 | 退出码 | 关键指标 / 产物路径 |
| :--- | :---: | :--- |
| `python3 -W error -m py_compile {P0-M10-cross-proto-drill,verify_web_portal_preview,verify_desktop_ui_preview,check_phase1_offline_readiness,verify_all_phase0_assets}.py` | `0` | 零警告 |
| `P0-M10-cross-proto-drill.py --root "$PWD" --output-dir target/phase0/t008-runs/m10` | `0` | `5/5 Pass`, `durationMs=2053.29`, `lingeringPids=[]` |
| `tsc -p web-portal-ui-preview/tsconfig.json --noEmit && build` | `0` | 零错零 `any` |
| `verify_web_portal_preview.py --self-test` / 实跑 (`t008-runs/portal-preview-w1`) | `0` / `0` | **`54/54 Pass`**；HTTP 7/7、PIN `[401,401,401,401,423]`、`aboveFold=true`、Firefox `nonBgRatio=0.177121`；PNG 共 `8` 张（Chrome `7` + Firefox `1`） |
| `tsc -p ui-design-system-lab/tsconfig.json --noEmit && build && node --test ui-design-system-lab/tests/*.test.mjs` | `0` | **`15 suites / 68 tests / 68 pass / 0 fail`**（原 43 + 新 25） |
| `tsc -p desktop-tauri-ui-preview/tsconfig.json --noEmit && build` | `0` | 零错零 `any`（P1 抛光后复跑） |
| `verify_desktop_ui_preview.py --self-test` / 实跑 (`t008-runs/desktop-preview`) | `0` / `0` | **`53/53 Pass`**；P1 抛光后复跑 `Pass`，桥接 `accepted=10/rejected=1/eventsAccepted=9/staleDropped=1`、`imeBlocked=4`、`pageHas429=false`、`solid` 无模糊、Firefox `nonBgRatio=0.42237`；PNG 共 `9` 张（Chrome `8` + Firefox `1`） |
| `check_phase1_offline_readiness.py --self-test` / `--json` (`t008-runs/phase1-readiness.json`) | `0` / `0` | **`18/18 Pass`**；`readyForPhase1Offline=false`, `networkUsed=false`；报告 `75` 行 |
| `sync_design_tokens.py --check` / `verify_phase0_prototypes.py --json` | `0` / `0` | 零漂移；11 微原型零退化 |
| 5 个 `docs/phase0/field-kit/*.py` (`--self-test` / `--dry-run`) | 全 `0` | `5/5 Pass` |
| `verify_ui_design_system.py --root "$PWD" --output-dir target/phase0/t008-runs/ui-lab-w4` | `0` | `6/6 Pass`（`ipc_schemas.ts` 合入零退化） |
| `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only ...`（已归档） | `0` | **`18/18 Pass`**, `allSafetyFailures=[]`（`target/phase0/archive/20261219T042242Z-P0-SETUP-safety-t008-final`；`docs/phase0/results/` 零污染） |
| `verify_all_phase0_assets.py --self-test` / `--json` (`t008-runs/all-phase0-assets.json`) | `0` / `0` | **`24/24 Pass`**；`softwareAssetsPass=true` (`7/7`)、`coreGatesMutated=false`、`phase0OverallReady=false`、`blockedCoreGates=["P0-A","P0-B1","P0-B2","P0-B3","P0-B4","P0-M2"]`、`phase1ReadyForOffline=false` |

> 截图路径：`target/phase0/t008-runs/portal-preview-w1/screenshots/`（8 张：`Chrome 7 + Firefox 1`）与 `target/phase0/t008-runs/desktop-preview/screenshots/`（9 张：`Chrome 8 + Firefox 1`）。

## 5. 三轨独立复审摘要与诚实未覆盖项

- **`Visual-Critic-T008`（纯文本）**：首轮 `Pass with minor polish`（17/17 截图正常渲染、T-007 全部遗留闭环、`BLOCKING: none`，提 2 项 P1 + 9 项 P2）；完成 2 项 P1 修复后复核 `desktop-peers-dark.png` 与 `desktop-transfers-12c10-light.png` 均 **`Pass`**（`BLOCKING: none`）。
- **`Design-Auditor-T008`**：`Pass with minor info`（**`BLOCKING: none`**、`P1: none`；零裸色/零 `--gy-raw-*`/全 token 解析/仅合成层动画/零外链/零 `any`/零 `innerHTML`/9/9 kit 全复用/`ipc_schemas.ts` 零 DOM 防 `__proto__`；所提 `disabled` 焦点陷阱与 `role="timer"` P2 已顺手闭环）。
- **`Code-Spec-Auditor-T008`**：`Pass with minor info`（**`BLOCKING: none`**、`P1: none`；`git` 分支正确且停在 `3dfdacb` 零提交、变更 100% 落白名单、6/6 核心基线 SHA-256 零变动、`P0-M10` 仅 L7–8/L681 文案、业务零 `429`、盘点与聚合器诚实性核实、`docs/phase0/results/` 零污染、SPDX 齐全、零残留进程；所提 `280.35 GiB` 与 `2053.29ms` 已同步修正）。
- **诚实未覆盖项与 Phase 1 待拍板**：
  1. **外部硬件/校园实网门禁未变（6 项 `Blocked`）**：`P0-A`、`P0-B1` 余 4 项、`P0-B2`、`P0-B3`、`P0-B4` `iosSafari`、`P0-M2` Win+macOS；
  2. **Phase 1 离线缺口（4 项 P0 `Blocked`）**：`clippy`、`rustfmt`、`rusqlite`、`libsqlite3-sys`（及 P1 `quinn`/`keyring`/`mdns-sd` 等，详见 `phase1-kickoff-audit.md`）；
  3. 其余低优先级视觉/ARIA `P2`（如 `portal` 断流横幅字段拆分、`.fp-grid-8x4` `role="row"`、桌面 `<960px` 窄窗、真实 Tauri/Rust/TLS/落盘联调、聚合器默认读取 3 份浏览器收据不重跑 CDP）留待 Phase 1 迁入 `apps/web-ui` 与冻结 `docs/specs/` 时收敛；
  4. **绝对停止门未越界**：未解锁 `docs/specs/`，未触碰 `crates/`、`apps/`、`tests/e2e-oracle/`、`docs/tasks/`，未执行 `commit/push/merge`。
