# GridYard-Next 仓库实时状态仪表盘（STATUS）

- **最后更新**：2026-12-25
- **当前阶段**：`执行单 #6（T-021）已验收合入 main（Wave 1 .deb 7.19 MB SHA 16d420e5…ff + 进程冒烟 Pass、桌面 20 张视觉复评 0 BLOCKING、门户 index.html:71 归入 Wave 2 清零）；Wave 2 审批包已全量签批（含 02 裁决 A），准备派发执行单 #7（T-022 Wave 2 全栈闭环与门户清零马拉松）`
- **活跃单写入者**：空闲，等待派发执行单 #7（`T-022`；跨平台切机请读 [T-017 任务卡](tasks/active/T-017-cross-platform-bringup-and-ui-polish.md) 与 [多平台切机交接单](handoffs/2026-12-25-cross-platform-switch-handoff.md)）
- **当前活跃任务卡**：[T-017-cross-platform-bringup-and-ui-polish.md](tasks/active/T-017-cross-platform-bringup-and-ui-polish.md)（轨道 A：Win/macOS 实机与 CI 收口；轨道 B 按决策 §6.0 收窄为无争议快修——F9/F10/F13/F11/G1，IA 重构与后端补齐待 Wave 1 获批后另签新卡）
- **桌面宿主选择**：`Tauri 2`（`OPEN-02` 量化 Pivot 阈值已锁定；Linux 默认 `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `solid` 材质；Linux+Win 先 GA，macOS 1.x 跟进）
- **Web 门户决策**：`DEC-019`（默认 HTTPS + 持久化私钥 + 分级指纹 `16+16`/未核验诚实标注 + `256-bit` Token + `15m`/`12h` 上限；HTTP 兼容档限 `10 min` 禁沿用 PIN；iOS 优先引导未核验 HTTPS）

## 1. 当前有效授权与锁定边界

1. **当前有效授权**：`T-016`（`6002382`）、Phase 0 文档套件 + 签批 [Wave 1 审批包](design/dec-drafts/WAVE1-APPROVAL-PACK.md)（`286095b`）、执行单 #2（`ba8e0fd`）、执行单 #3 + `AGENTS.md` v1.7（`5581425`）、执行单 #4（`e96762c`）、执行单 #5（`bbd56cb`）及 **执行单 #6（`T-021`，`8cbc17b`，Wave 1 `.deb` 复打冒烟 Pass、桌面 20 图独立复评 0 BLOCKING，门户 `index.html:71` 转入 Wave 2）均已验收合入 `main`**；**[Wave 2 一键审批包](design/dec-drafts/WAVE2-APPROVAL-PACK.md) 已于 2026-12-25 全部批准（含 §7.3 `02` 裁决 A）**，当前准备派发 **执行单 #7**（`T-022` Wave 2 全栈闭环与门户清零马拉松）。
2. **全局进展摘要**：`P0-SETUP`（18/18）、`P0-B5`（10/10 原型）、11 个 Linux 微原型、**根核心 7 crate（`583/583`、零警告、`cargo-deny licenses ok`、`ROOT_TREE_ZERO_GUI_OK`）**、**`apps/web-ui` + 内嵌门户（`67/67`、5 入口 IA 5 视图均 `≤429` 行、桌面端/shared G1–G14 全 0 硬拦截、3 GiB `+0.80 MiB`）**、**`apps/desktop-tauri`（`15/15`、零警告、Wave 1 `.deb` `7.19 MB` SHA `16d420e5…ff`、`ldd 127/0`、SBOM ok、进程冒烟 Pass）**、**`gridyard-server`（`4.42 MB`、220 MiB `+0.16 MiB` 零落盘）**、**三端 CI/Release 矩阵**与主流文档体系均就绪；剩余外部 GA 门禁为 `P0-A`、`P0-B1` 余项、`P0-B4` iOS、`P0-M2/B2` Win（`macOS` 归 `1.x`，`T3` 客户端接线与 `Phase 2` 待后续）。
3. **里程碑交接索引**：[P0-SETUP Pass](handoffs/2026-12-13-phase0-setup-pass.md) · [P0-M2 Linux Pass/三端 Blocked](handoffs/2026-12-13-phase0-m2-linux-pass-three-platform-blocked.md) · [P0-M1 补登记](handoffs/2026-12-14-phase0-m3a-preflight-notrun-m1-receipt.md) · [P0-M3a/M3b Pass & B5/B1/B4 Blocked](handoffs/2026-12-14-phase0-m3a-m3b-b5-b1-b4-receipt.md) · [P0-B5/B1 准备与优化收口](handoffs/2026-12-15-phase0-b5-b1-receipt.md) · [P0-B4/B5 验收与优化收口](handoffs/2026-12-17-phase0-b4-b5-b1-receipt.md) · [跨平台与 P0-A 续跑验收](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) · [T-001](handoffs/T-001-handoff.md) · [T-002](handoffs/T-002-handoff.md) · [T-003](handoffs/T-003-handoff.md) · [T-004](handoffs/T-004-handoff.md) · [T-005](handoffs/T-005-handoff.md) · [T-006](handoffs/T-006-handoff.md) · [T-007](handoffs/T-007-handoff.md) · [T-008](handoffs/T-008-handoff.md) · [T-009（Wave 1 & 2a 归档）](handoffs/T-009-handoff.md) · **[Batch 2 终局签收单](handoffs/batch2-decision-sheet.md)** · [Phase 1 离线启动盘点](handoffs/phase1-kickoff-audit.md) · [现场实机速查卡](handoffs/operator-field-test-checklist.md) · [统一 UI/动效规范](design/README.md) · [UI 深化清单](design/04-ui-polish-backlog.md) · [Batch 2 预就绪简报](handoffs/batch2-pre-readiness-brief.md) · **[T-010（Phase 1-α 启动卡，已合入 main）](handoffs/T-010-handoff.md)** · **[T-011（Phase 1-α 收官卡，已验收合入 main）](handoffs/T-011-handoff.md)** · **[T-012（全栈 5 波次主干收官，已验收合入 main）](handoffs/T-012-handoff.md)** · **[T-013（Linux 端到端真闭环与抛光，已验收合入 main）](handoffs/T-013-handoff.md)** · **[T-014（全栈审计/压测/品牌图标/合规 `.deb`，已验收合入 main）](handoffs/T-014-handoff.md)** · **[T-015（`DEC-023`/一键打包/实窗 E2E/主流文档，已验收合入 main）](handoffs/T-015-handoff.md)** · **[T-016（跨平台打包/CI 矩阵/预修，已验收合入 main）](handoffs/T-016-handoff.md)** · **[多平台切机交接单（2026-12-25）](handoffs/2026-12-25-cross-platform-switch-handoff.md)** · **[UI 体验重构决策准备交接单（2026-12-25）](handoffs/2026-12-25-design-reform-decision-prep-handoff.md)** · [体验重塑决策（含附录 C）](design/GRIDYARD_NEXT_REFORM_DECISION.md) · [PRODUCT.md](design/PRODUCT.md) · [DESIGN.md](design/DESIGN.md) · [DESLOP_REVIEW.md](design/DESLOP_REVIEW.md) · **[终版原型](design/prototypes/prototype-final.html)** · **[Wave 1 一键审批包](design/dec-drafts/WAVE1-APPROVAL-PACK.md)** · **[T-017 轨道 B 纯前端底座（执行单 #2）](handoffs/T-017-webui-foundation-handoff.md)** · **[T-018 Wave 1 治理升格与前置准备（执行单 #3）](handoffs/T-018-wave1-governance-handoff.md)** · **[T-019 Wave 1 后端 MVP 闭环与增量契约（执行单 #4，已验收合入 main）](handoffs/T-019-wave1-mvp-backend-handoff.md)** · **[T-020 5 入口 IA 桌面重构与 Wave 1 联调（执行单 #5，已验收合入 main）](handoffs/T-020-5entry-ia-ui-handoff.md)** · **[T-021 视觉评审/.deb 冒烟/Wave 2 审批包（执行单 #6，已验收合入 main，门户枚举转入 Wave 2）](handoffs/T-021-wave1-visual-deb-and-wave2-pack-handoff.md)** · **[Wave 2 一键审批包（2026-12-25 全部批准，含 02 裁决 A）](design/dec-drafts/WAVE2-APPROVAL-PACK.md)**。
4. **治理与仓库卫生（`DEC-012` / `DEC-013` / `DEC-015` / `DEC-017`–`027`）**：`AGENTS.md` v1.7、[DECISION-REGISTER.md](decisions/DECISION-REGISTER.md) v2.3、[ADR-001](adr/ADR-001-architecture.md) v1.5、[THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) v1.5 与任务卡体系已同步；Phase 1 以 CI 日志为主收据。
5. **待解锁 / 保护边界**：`docs/specs/`（`FROZEN v1.2, 2026-12-25`）、`crates/`（7 crate 含 `gridyard-server` MVP，零 GUI / 零 `MPL-2.0`）、`apps/{web-ui,desktop-tauri}/`（Linux 已落盘，桌面壳独立 workspace）、`tests/e2e-oracle/`（v1.4，仅独立验收代理维护）。

## 2. Phase 0 门禁进度看板

| 门禁 | 范围 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| `P0-SETUP` | 离线构建、隔离边界与 Rust/TS 工具链冒烟 | `Pass` | Linux/x86_64 full-independent exit 0；摘要 [result.json](phase0/results/20261213T013802833691Z-P0-SETUP-full-6846a34ec651/result.json)；补登 `frontend/package-lock.json` 后 `--safety-only` 18/18 `Pass / exit 0`（[交接](handoffs/T-002-handoff.md)） |
| `P0-A` | 校园 6 场景实网拓扑摸底（NET-01～06） | `Blocked` | Linux/x86_64 exit 10；探针 release 构建/回环/速率(14.78 pps≤32)/突发(14.27 pps≤16)全过，缺校园实网；摘要 [result.json](phase0/results/20261218T142102Z-P0-A-direct-1/result.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-B1` | Linux Tauri 2（X11+Wayland IME/ksni/拖拽/包） | `Blocked` | Linux/x86_64 exit 10；`.deb`/`lddAudit`/`Pss` 143.692MiB(禁DMABUF `129.838MiB`, 冷启 `483.238ms`)/实机 `L-IME-01` & `L-TRAY-01` `Pass`、Nautilus过/`L-DND-01`缺Dolphin为`Blocked`；摘要 [gate.json](phase0/results/20261218T182355387151Z-P0-B1-attempt-3-39690f0f897e/gate.json)；[交接](handoffs/T-002-handoff.md) |
| `P0-B2` | Windows Tauri 2（WebView2/IME/托盘/拖拽/包） | `Blocked` | Linux/x86_64 exit 10；NSIS/便携zip/TS严格/`aclContract=Pass` 全过，缺 Windows 实机；摘要 [result.json](phase0/results/20261218T142358Z-P0-B2-direct-1/result.json)；[交接](handoffs/T-002-handoff.md) |
| `P0-B3` | macOS Tauri 2（WKWebView/本地网络权限/Universal） | `Blocked` | Linux/x86_64 exit 10；Info.plist/Template托盘/lipo自测/TS严格/`aclContract=Pass` 全过，缺 macOS 实机；摘要 [result.json](phase0/results/20261218T142358Z-P0-B3-direct-1/result.json)；[交接](handoffs/T-002-handoff.md) |
| `P0-B-ALT` | Electron 等效三端复验（仅 Pivot 时启用） | `NotRun` | |
| `P0-B4` | 真实手机/桌面浏览器 HTTPS 完整指纹 + PIN 门 | `Blocked` | Linux/x86_64 exit 10；Chrome/Firefox + 真机 `androidChrome` 全过，仅余 `iosSafari=NotRun`；摘要 [gate.json](phase0/results/20261218T194359903390Z-P0-B4-attempt-3-f9a2a007ded5/gate.json)；[交接](handoffs/T-005-handoff.md) |
| `P0-B5` | `cargo-deny` + npm 许可基线扫描 | `Pass` | Linux/x86_64 exit 0；10/10 Cargo 原型 + npm `license-checker` + SBOM `--check --ensure-sbom` 全过（外部去重 449 零新增、本地 11，`unapproved=0`）；摘要 [gate.json](phase0/results/20261218T194543164241Z-P0-B5-attempt-3-bc9a62d61a24/gate.json)；[交接](handoffs/T-005-handoff.md) |
| `P0-M1` | `rustls 0.23` RPK + `yamux` 并发调度与 ≤500ms 汇合 | `Pass` | Linux/x86_64 exit 0；10 任务 0.113ms 汇合；摘要 [result.json](phase0/results/20261213T041027746969Z-P0-M1-independent-790f834a2c90/result.json) |
| `P0-M2a/b/c` | 三端 `fs_atomic` 哨兵/空白抢建（含外部进程）与不支持FS | `Blocked` | Linux 局部 Pass（100/100/200，1800 产物 144,179,200B 全过），缺 Win/macOS 实机；摘要 [gate.json](phase0/results/20261218T142157980022Z-P0-M2-attempt-3-d84ba3afa54a/gate.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-M3a` | `axum` HTTPS 3 GB 流式上传（RSS≤64MiB，断连≤500ms清理） | `Pass` | Linux/x86_64 exit 0；修复 `M3A-HTTP-TE-CL-001` 后 `tlsHolCheck=Pass`（0.042499s），RSS +400 KiB，断连清理 1.175716ms，停机 `tasks=0`；摘要 [gate.json](phase0/results/20261218T194235769013Z-P0-M3a-attempt-3-e9d428c7ed0d/gate.json)；[交接](handoffs/T-005-handoff.md) |
| `P0-M3b` | 原生 P2P 3 GB 独立块压缩续传与源变更拒绝 | `Pass` | Linux/x86_64 exit 0；扩可选 `--rate-limit-mbps` 后 7/7 组 3 GB `SIGKILL` 回归全过（含 `same_mtime_content` 与 `corrupted_meta`）；摘要 [gate.json](phase0/results/20261218T184051898835Z-P0-M3b-attempt-3-5a51a8f457c4/gate.json)；[交接](handoffs/T-003-handoff.md) |

## 3. 核心基线文档版本与 SHA-256（按 `DEC-012` 瘦身）

| 文档 | 版本 | SHA-256（提交前核对值） |
| :--- | :--- | :--- |
| [AGENTS.md](../AGENTS.md) | v1.7 | `6edaa43529fe5d1b296e14b7a6f751788dff0d57bdd0131172e6802ab4d88e90` |
| [docs/adr/ADR-001-architecture.md](adr/ADR-001-architecture.md) | v1.5 | `e43cf5336e2a34cb0a15b481df43eb23977726b123bbc402b66063bd3423f9cd` |

> 其余 4 份基线（`phase0-verification-and-survey.md` v1.3、`B1-B6-closure-matrix.md` v1.2、`tests/e2e-oracle/README.md` v1.4、`THIRD_PARTY_NOTICES.md` v1.5）SHA-256 统一由 [P0-SETUP.py](phase0/workspace/checks/P0-SETUP.py) `BASELINES` 机器校验，本表不再重复镜像。

## 4. 会话交接与更新规则

1. 新会话开始时**必须先读本文件**；若涉及正在进行的任务，按顶部的**当前活跃任务卡**或 `docs/handoffs/` 最新交接进入。
2. 预检/调试日志一律输出至 `target/phase0/`；`docs/phase0/results/` 默认由 `.gitignore` 屏蔽，Git 仅追踪各门禁最终里程碑摘要 JSON（`result.json` / `gate.json` / `exit.json` / `wrapper-exit.json` / `invocation.json` / 清单 JSON）。
3. 完成一轮工作、切换任务或停止前：**先将交接文档写入 `docs/handoffs/T-NNN-handoff.md`**（非任务卡模式写日期交接），再在本文件**仅更新第 2 节看板对应行与写入者状态**（状态仅限 `Pass`/`Pivot`/`Fail`/`Blocked`/`NotRun`），禁止在第 1 节写流水账。
