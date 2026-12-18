# GridYard-Next 仓库实时状态仪表盘（STATUS）

- **最后更新**：2026-12-19
- **当前阶段**：`Phase 0 — Pre-Implementation Gate`（`P0-SETUP`、`P0-B5`（6 原型）与 Linux 四大微原型 `P0-M1` / `P0-M2 Linux` / `P0-M3a` / `P0-M3b` 全过；`P0-A` / `P0-B1` / `P0-B2` / `P0-B3` / `P0-B4` / `P0-M2 三端总门` 均为 `Blocked`；Phase 0 尚未全部签收）
- **活跃单写入者**：空闲（`T-001` 已验收优化并合入 `main` 归档，`T-002` 已签发，公共写入槽已释放）
- **当前活跃任务卡**：[T-002-phase0-hardening-sbom-and-readiness-pack.md](tasks/active/T-002-phase0-hardening-sbom-and-readiness-pack.md)（待启动执行代理）
- **桌面宿主选择**：`Plan A = Tauri 2（待 P0-B1/2/3 实测；Linux 未过则 Pivot 至 Electron 并全套复验 P0-B-ALT）`
- **Web 门户决策**：`B1 选项 A`（默认自签 HTTPS + 完整 DER SHA-256 核验 + 6 位 PIN；可选红字警示 HTTP 默认关闭）

## 1. 当前有效授权与锁定边界

1. **当前有效授权**：Phase 0 门禁开发、验证与收据维护（按分支隔离开发、提交前由总架构师独立查收）；`P0-A` 校园实网、Windows/macOS 实机及更改系统包/信任库须按轮次单独确认。
2. **全局进展摘要**：`P0-SETUP`、`P0-B5` 与 Linux 四大微原型（`P0-M1` / `P0-M2 Linux` / `P0-M3a` 含并发 TLS 握手 / `P0-M3b` 7 组 SIGKILL）全部实测通过；`P0-B1` 离线编译/`.deb`/X11 采样（零 ACL 错误）已过待 6 项人工 GUI 实测；`P0-B4` 桌面双浏览器已过待手机真机；`docs/phase0/field-kit/` 外带工具箱已就位；剩余缺口集中于跨端/真机/校园实网（`P0-B1` GUI、`P0-B4` 手机、`P0-M2/B2/B3` Win+macOS、`P0-A` 校园实网）。
3. **里程碑交接索引**：[P0-SETUP Pass](handoffs/2026-12-13-phase0-setup-pass.md) · [P0-M2 Linux Pass/三端 Blocked](handoffs/2026-12-13-phase0-m2-linux-pass-three-platform-blocked.md) · [P0-M1 补登记](handoffs/2026-12-14-phase0-m3a-preflight-notrun-m1-receipt.md) · [P0-M3a/M3b Pass & B5/B1/B4 Blocked](handoffs/2026-12-14-phase0-m3a-m3b-b5-b1-b4-receipt.md) · [P0-B5/B1 准备与优化收口](handoffs/2026-12-15-phase0-b5-b1-receipt.md) · [P0-B4/B5 验收与优化收口](handoffs/2026-12-17-phase0-b4-b5-b1-receipt.md) · [跨平台与 P0-A 续跑验收](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) · [T-001 P0-B1编译/原型债清偿/field-kit](handoffs/T-001-handoff.md)。
4. **治理与仓库卫生（`DEC-013` / `DEC-015`）**：`AGENTS.md` v1.5、[DECISION-REGISTER.md](decisions/DECISION-REGISTER.md)、[ROADMAP.md](plan/ROADMAP.md) 与任务卡派单体系 [docs/tasks/README.md](tasks/README.md) 已就位；`docs/phase0/results/` 默认由 `.gitignore` 屏蔽，Git 仅追踪里程碑正式摘要 JSON。
5. **明确锁定（禁止提前实施）**：`docs/specs/`（未解锁）、Phase 1 全量业务代码（`crates/`、`apps/`）、`tests/e2e-oracle/`（实现代理只读禁改）。

## 2. Phase 0 门禁进度看板

| 门禁 | 范围 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| `P0-SETUP` | 离线构建、隔离边界与 Rust/TS 工具链冒烟 | `Pass` | Linux/x86_64 full-independent exit 0；摘要 [result.json](phase0/results/20261213T013802833691Z-P0-SETUP-full-6846a34ec651/result.json) |
| `P0-A` | 校园 6 场景实网拓扑摸底（NET-01～06） | `Blocked` | Linux/x86_64 exit 10；探针 release 构建/回环/速率(14.78 pps≤32)/突发(14.27 pps≤16)全过，缺校园实网；摘要 [result.json](phase0/results/20261218T142102Z-P0-A-direct-1/result.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-B1` | Linux Tauri 2（X11+Wayland IME/ksni/拖拽/包） | `Blocked` | Linux/x86_64 exit 10；离线 release 编译/`.deb`(2,430,150B)/X11 采样(冷启 1010.019ms、3 进程 VmRSS 458.355MiB、`aclErrors=0`)全过，6 人工 GUI 项 NotRun；摘要 [gate.json](phase0/results/20261218T171639441904Z-P0-B1-attempt-3-eef993730414/gate.json)；[交接](handoffs/T-001-handoff.md) |
| `P0-B2` | Windows Tauri 2（WebView2/IME/托盘/拖拽/包） | `Blocked` | Linux/x86_64 exit 10；NSIS/便携zip/TS严格静态全过，缺 Windows 实机；摘要 [result.json](phase0/results/20261218T142358Z-P0-B2-direct-1/result.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-B3` | macOS Tauri 2（WKWebView/本地网络权限/Universal） | `Blocked` | Linux/x86_64 exit 10；Info.plist/Template托盘/lipo自测/TS严格全过，缺 macOS 实机；摘要 [result.json](phase0/results/20261218T142358Z-P0-B3-direct-1/result.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-B-ALT` | Electron 等效三端复验（仅 Pivot 时启用） | `NotRun` | |
| `P0-B4` | 真实手机/桌面浏览器 HTTPS 完整指纹 + PIN 门 | `Blocked` | Linux/x86_64 exit 10；HoL 改造后 Chrome/Firefox 全过，手机两项 NotRun；摘要 [gate.json](phase0/results/20261218T170605634195Z-P0-B4-attempt-3-ed64af1d6ff7/gate.json)；[交接](handoffs/T-001-handoff.md) |
| `P0-B5` | `cargo-deny` + npm 许可基线扫描 | `Pass` | Linux/x86_64 exit 0；6 Cargo 原型 + npm `license-checker` 全过（`[0,0,0,0,0,0,0]`）；摘要 [gate.json](phase0/results/20261218T170838012101Z-P0-B5-attempt-3-9de82ac03f83/gate.json)；[交接](handoffs/T-001-handoff.md) |
| `P0-M1` | `rustls 0.23` RPK + `yamux` 并发调度与 ≤500ms 汇合 | `Pass` | Linux/x86_64 exit 0；10 任务 0.113ms 汇合；摘要 [result.json](phase0/results/20261213T041027746969Z-P0-M1-independent-790f834a2c90/result.json) |
| `P0-M2a/b/c` | 三端 `fs_atomic` 哨兵/空白抢建（含外部进程）与不支持FS | `Blocked` | Linux 局部 Pass（100/100/200，1800 产物 144,179,200B 全过），缺 Win/macOS 实机；摘要 [gate.json](phase0/results/20261218T142157980022Z-P0-M2-attempt-3-d84ba3afa54a/gate.json)；[交接](handoffs/2026-12-18-phase0-overnight-crossplatform-receipt.md) |
| `P0-M3a` | `axum` HTTPS 3 GB 流式上传（RSS≤64MiB，断连≤500ms清理） | `Pass` | Linux/x86_64 exit 0；`tlsHolCheck=Pass`（0.043474s），RSS +536 KiB，断连清理 1.281514ms，停机 `tasks=0`；摘要 [gate.json](phase0/results/20261218T170454817973Z-P0-M3a-attempt-3-a6f9c0115705/gate.json)；[交接](handoffs/T-001-handoff.md) |
| `P0-M3b` | 原生 P2P 3 GB 独立块压缩续传与源变更拒绝 | `Pass` | Linux/x86_64 exit 0；7/7 组 SIGKILL（含 `same_mtime_content` 与 `corrupted_meta`）全过；摘要 [gate.json](phase0/results/20261218T170724420116Z-P0-M3b-attempt-3-6f5ae7836917/gate.json)；[交接](handoffs/T-001-handoff.md) |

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
