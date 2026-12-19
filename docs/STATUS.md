# GridYard-Next 仓库实时状态仪表盘（STATUS）

- **最后更新**：2026-12-19
- **当前阶段**：`Phase 0 — Pre-Implementation Gate`（`P0-SETUP`、`P0-B5`（10 原型）与全部 Linux 微原型 `P0-M1` / `P0-M2 Linux` / `P0-M3a` / `P0-M3b` / `M4–M10` 全部 `Pass`（`T-005` 已修复 `M3A-HTTP-TE-CL-001`，`verify_phase0_prototypes.py` `exit 0` 零已知软件缺陷）；`P0-A` / `P0-B1` / `P0-B2` / `P0-B3` / `P0-B4` / `P0-M2 三端总门` 均为 `Blocked`）
- **活跃单写入者**：空闲（`T-008` 已验收归档并合入 `main`；待主控按 `T-009` 执行 Phase 0 收官级软件筹备批次：Batch 2 裁决单/错误码目录/10 项不变量 UI-IPC 模拟 E2E/离线 CI 预案与收据新鲜度门控）
- **当前活跃任务卡**：[T-009-batch2-reconciliation-e2e-mock-and-release-prep.md](tasks/active/T-009-batch2-reconciliation-e2e-mock-and-release-prep.md)（主控 + 同模型多智能体 4 波次收官版，逐波落盘检查点）
- **桌面宿主选择**：`Plan A = Tauri 2（待 P0-B1/2/3 实测；Linux 未过则 Pivot 至 Electron 并全套复验 P0-B-ALT）`
- **Web 门户决策**：`B1 选项 A`（默认自签 HTTPS + 完整 DER SHA-256 核验 + 6 位 PIN；可选红字警示 HTTP 默认关闭）

## 1. 当前有效授权与锁定边界

1. **当前有效授权**：Phase 0 门禁开发、验证与收据维护（按分支隔离开发、提交前由总架构师独立查收）；`P0-A` 校园实网、Windows/macOS 实机及更改系统包/信任库须按轮次单独确认。
2. **全局进展摘要**：`P0-SETUP`（18/18）、`P0-B5`（10/10 原型，本地 `11`、外部 `449` 零新增、`unapproved=0`）、`P0-M1`/`M2 Linux`/`M3a`/`M3b`（7/7）及 `M4–M10` 全部 `Pass`（`T-005` 已闭环 `M3A-HTTP-TE-CL-001` 并修补矩阵误报，`verify_phase0_prototypes.py --json` `exit 0` 零缺陷）；`P0-B1` 实机 `L-IME-01`/`L-TRAY-01` 已过、`Pss=143.692 MiB`（禁 DMABUF `129.838 MiB`/冷启 `483.238 ms`）；`P0-B4` 双桌面 + Android 真机已过仅余 iOS Safari；`DEC-016` 已锁定聊天仅直连；剩余外部硬件门禁为 `P0-A`、`P0-B1` 4 项、`P0-B4` iOS、`P0-M2/B2/B3` Win+macOS。
3. **里程碑交接索引**：[P0-SETUP Pass](handoffs/2026-12-13-phase0-setup-pass.md) · [P0-M2 Linux Pass/三端 Blocked](handoffs/2026-12-13-phase0-m2-linux-pass-three-platform-blocked.md) · [P0-M1 补登记](handoffs/2026-12-14-phase0-m3a-preflight-notrun-m1-receipt.md) · [P0-M3a/M3b Pass & B5/B1/B4 Blocked](handoffs/2026-12-14-phase0-m3a-m3b-b5-b1-b4-receipt.md) · [P0-B5/B1 准备与优化收口](handoffs/2026-12-15-phase0-b5-b1-receipt.md) · [P0-B4/B5 验收与优化收口](handoffs/2026-12-17-phase0-b4-b5-b1-receipt.md) · [跨平台与 P0-A 续跑验收](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) · [T-001 P0-B1编译/原型债清偿/field-kit](handoffs/T-001-handoff.md) · [T-002 Pss剖析/SBOM/外带包与实机入库](handoffs/T-002-handoff.md) · [T-003 夜间 M4–M7 微原型与 9 原型许可闭环](handoffs/T-003-handoff.md) · [T-004 M8/M9对抗/7项固化/M10与10原型B5](handoffs/T-004-handoff.md) · [T-005 M3A-TE+CL修复与原型全绿收口](handoffs/T-005-handoff.md) · [T-006 Apple UI/动效规范与离线实验室](handoffs/T-006-handoff.md) · [T-007 夜间5波次组件库/门户预览/Token编译与规格预稿](handoffs/T-007-handoff.md) · [T-008 门户微抛光/桌面壳预览/IPC Schema/离线盘点与总聚合](handoffs/T-008-handoff.md) · [Phase 1 离线启动盘点](handoffs/phase1-kickoff-audit.md) · [现场实机速查卡](handoffs/operator-field-test-checklist.md) · [统一 UI/动效规范入口](design/README.md) · [Batch 2 预就绪简报](handoffs/batch2-pre-readiness-brief.md)。
4. **治理与仓库卫生（`DEC-013` / `DEC-015` / `DEC-016`）**：`AGENTS.md` v1.5、[DECISION-REGISTER.md](decisions/DECISION-REGISTER.md) v1.4、[ROADMAP.md](plan/ROADMAP.md) 与任务卡派单体系 [docs/tasks/README.md](tasks/README.md) 已就位；`docs/phase0/results/` 默认由 `.gitignore` 屏蔽，Git 仅追踪里程碑正式摘要 JSON。
5. **明确锁定（禁止提前实施）**：`docs/specs/`（未解锁）、Phase 1 全量业务代码（`crates/`、`apps/`）、`tests/e2e-oracle/`（实现代理只读禁改）。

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

## 3. 核心基线文档版本与 SHA-256

| 文档 | 版本 | SHA-256（提交前核对值） |
| :--- | :--- | :--- |
| [AGENTS.md](../AGENTS.md) | v1.5 | `9c6dff6943a88e0d251aa13382ee32227717625d005ff486b3554478daa493e8` |
| [docs/adr/ADR-001-architecture.md](adr/ADR-001-architecture.md) | v1.2 | `79239c438d7aa5525b7895d2ba5c8ff7ae46270f6531f6c6f4d71decacecf146` |
| [docs/phase0/phase0-verification-and-survey.md](phase0/phase0-verification-and-survey.md) | v1.2 | `03ef264b4d1e39e90ce11a3c93c541ddfdf9fd27f5fa1e6d5dcc828bccd7a024` |
| [docs/reviews/B1-B6-closure-matrix.md](reviews/B1-B6-closure-matrix.md) | v1.2 | `218e638aad5b33cd716684cf79d582856ad57100c7c18b54a4460bd8694a0996` |
| [tests/e2e-oracle/README.md](../tests/e2e-oracle/README.md) | v1.2 | `5609c9804f6f7901cc6e63aa3deb18717c1e8138d6a665a6ff1d5906518b4a75` |
| [THIRD_PARTY_NOTICES.md](../THIRD_PARTY_NOTICES.md) | v1.1 | `ef5348c6b6e0934191c659f8a7a90ed50d656a9e71988c06e0d84f10e71553ce` |

## 4. 会话交接与更新规则

1. 新会话开始时**必须先读本文件**；若涉及正在进行的任务，按顶部的**当前活跃任务卡**或 `docs/handoffs/` 最新交接进入。
2. 预检/调试日志一律输出至 `target/phase0/`；`docs/phase0/results/` 默认由 `.gitignore` 屏蔽，Git 仅追踪各门禁最终里程碑摘要 JSON（`result.json` / `gate.json` / `exit.json` / `wrapper-exit.json` / `invocation.json` / 清单 JSON）。
3. 完成一轮工作、切换任务或停止前：**先将交接文档写入 `docs/handoffs/T-NNN-handoff.md`**（非任务卡模式写日期交接），再在本文件**仅更新第 2 节看板对应行与写入者状态**（状态仅限 `Pass`/`Pivot`/`Fail`/`Blocked`/`NotRun`），禁止在第 1 节写流水账。
