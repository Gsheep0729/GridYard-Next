# GridYard-Next 仓库实时状态仪表盘（STATUS）

- **最后更新**：2026-12-23
- **当前阶段**：`Phase 1-α 已完成（6 核心 Rust crate 已合入 main）；负责人已授权暂停审计 #1，按 T-012 先行推进 Linux 全栈主干（1-α 加固 + WP-08 + WP-09 Linux + WP-07）`
- **活跃单写入者**：空闲（`T-012` 已完成 5 波次开发、回归与两维度审查并留在 `feat/t012-hardening-webui-tauri-and-server` 待负责人验收合入 `main`；见 [T-012 交接](handoffs/T-012-handoff.md)）
- **当前活跃任务卡**：[T-012-full-stack-hardening-webui-tauri-and-server.md](tasks/active/T-012-full-stack-hardening-webui-tauri-and-server.md)（全栈 5 波次主干收官卡，编排与子代理无硬限制）
- **桌面宿主选择**：`Tauri 2`（`OPEN-02` 量化 Pivot 阈值已锁定；Linux 默认 `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `solid` 材质；Linux+Win 先 GA，macOS 1.x 跟进）
- **Web 门户决策**：`DEC-019`（默认 HTTPS + 持久化私钥 + 分级指纹 `16+16`/未核验诚实标注 + `256-bit` Token + `15m`/`12h` 上限；HTTP 兼容档限 `10 min` 禁沿用 PIN；iOS 优先引导未核验 HTTPS）

## 1. 当前有效授权与锁定边界

1. **当前有效授权**：`Phase 1-α` 全部 6 个核心 crate（`proto`/`fs-atomic`/`storage`/`net`/`web-portal`/`core`）已合入 `main`；负责人已授权暂停独立全仓总审计 #1，先按 **`T-012`** 推进 Linux 全栈主干（`1-α` 加固 + `Phase 1-β` Linux 先行 `WP-08`/`WP-09` + `Phase 1.5` `WP-07` `gridyard-server` 代码预置）；独立全仓审计顺延至 `T-012` 后、`GA` 前执行，Windows/GA 仍须补齐 `P0-B2` 等外部实机/校园实网门禁。
2. **全局进展摘要**：`P0-SETUP`（18/18）、`P0-B5`（10/10 原型）、11 个 Linux 微原型、`error_catalog.ts`（`82/82`）及 **`Phase 1-α` 全部 6 核心 Rust crate（`523/523`、`clippy -D warnings`、`cargo-deny licenses ok`）** 全 `Pass`；剩余外部 GA 门禁为 `P0-A`（专测宿舍→教学楼 L3）、`P0-B1` 余项、`P0-B4` iOS、`P0-M2/B2` Win（`macOS` 归 1.x）。
3. **里程碑交接索引**：[P0-SETUP Pass](handoffs/2026-12-13-phase0-setup-pass.md) · [P0-M2 Linux Pass/三端 Blocked](handoffs/2026-12-13-phase0-m2-linux-pass-three-platform-blocked.md) · [P0-M1 补登记](handoffs/2026-12-14-phase0-m3a-preflight-notrun-m1-receipt.md) · [P0-M3a/M3b Pass & B5/B1/B4 Blocked](handoffs/2026-12-14-phase0-m3a-m3b-b5-b1-b4-receipt.md) · [P0-B5/B1 准备与优化收口](handoffs/2026-12-15-phase0-b5-b1-receipt.md) · [P0-B4/B5 验收与优化收口](handoffs/2026-12-17-phase0-b4-b5-b1-receipt.md) · [跨平台与 P0-A 续跑验收](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) · [T-001](handoffs/T-001-handoff.md) · [T-002](handoffs/T-002-handoff.md) · [T-003](handoffs/T-003-handoff.md) · [T-004](handoffs/T-004-handoff.md) · [T-005](handoffs/T-005-handoff.md) · [T-006](handoffs/T-006-handoff.md) · [T-007](handoffs/T-007-handoff.md) · [T-008](handoffs/T-008-handoff.md) · [T-009（Wave 1 & 2a 归档）](handoffs/T-009-handoff.md) · **[Batch 2 终局签收单](handoffs/batch2-decision-sheet.md)** · [Phase 1 离线启动盘点](handoffs/phase1-kickoff-audit.md) · [现场实机速查卡](handoffs/operator-field-test-checklist.md) · [统一 UI/动效规范](design/README.md) · [Batch 2 预就绪简报](handoffs/batch2-pre-readiness-brief.md) · **[T-010（Phase 1-α 启动卡，已合入 main）](handoffs/T-010-handoff.md)** · **[T-011（Phase 1-α 收官卡，已验收合入 main）](handoffs/T-011-handoff.md)** · **[T-012（全栈 5 波次主干收官，待验收合入）](handoffs/T-012-handoff.md)**。
4. **治理与仓库卫生（`DEC-012` / `DEC-013` / `DEC-015` / `DEC-017`–`022`）**：`AGENTS.md` v1.6、[DECISION-REGISTER.md](decisions/DECISION-REGISTER.md) v2.1、[ROADMAP.md](plan/ROADMAP.md) 与任务卡体系已就位；Phase 1 以 CI 日志为主收据。
5. **待解锁 / 保护边界**：`docs/specs/`（已 **`FROZEN v1.1, 2026-12-20`**）、`crates/{gridyard-proto,gridyard-fs-atomic,gridyard-storage,gridyard-net,gridyard-web-portal,gridyard-core}/`（`Phase 1-α` 全落盘）、`crates/gridyard-server/`（Phase 1.5）、`apps/`（待 `Phase 1-β`）、`tests/e2e-oracle/`（v1.4，仅独立验收代理维护）。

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
| [AGENTS.md](../AGENTS.md) | v1.6 | `5b2df536d80afc2a81d93f675493219c0528d8498b4ec579e0f93d643d14bbd7` |
| [docs/adr/ADR-001-architecture.md](adr/ADR-001-architecture.md) | v1.4 | `1ed2b9f167c1aef1b8d26ac5aae7cbaf9b532edc6e3c9440ed11fe6d437c6995` |

> 其余 4 份基线（`phase0-verification-and-survey.md` v1.3、`B1-B6-closure-matrix.md` v1.2、`tests/e2e-oracle/README.md` v1.4、`THIRD_PARTY_NOTICES.md` v1.3）SHA-256 统一由 [P0-SETUP.py](phase0/workspace/checks/P0-SETUP.py) `BASELINES` 机器校验，本表不再重复镜像。

## 4. 会话交接与更新规则

1. 新会话开始时**必须先读本文件**；若涉及正在进行的任务，按顶部的**当前活跃任务卡**或 `docs/handoffs/` 最新交接进入。
2. 预检/调试日志一律输出至 `target/phase0/`；`docs/phase0/results/` 默认由 `.gitignore` 屏蔽，Git 仅追踪各门禁最终里程碑摘要 JSON（`result.json` / `gate.json` / `exit.json` / `wrapper-exit.json` / `invocation.json` / 清单 JSON）。
3. 完成一轮工作、切换任务或停止前：**先将交接文档写入 `docs/handoffs/T-NNN-handoff.md`**（非任务卡模式写日期交接），再在本文件**仅更新第 2 节看板对应行与写入者状态**（状态仅限 `Pass`/`Pivot`/`Fail`/`Blocked`/`NotRun`），禁止在第 1 节写流水账。
