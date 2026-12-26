# GridYard-Next 代理工程宪章（AGENTS.md）

> **当前阶段门禁（`v1.8`，2026-12-26 更新；依 `DEC-017` 分级解锁）**：Linux 全栈软件与体验重塑（`T-010`–`T-027`）已合入 `main`；当前活跃卡为 Linux 端 **`T-028`**（`T3` 校内协调服客户端接线 + GitHub Actions 三端 CI Windows `tls_cert.rs:209` 修绿 + `P0-M2` Windows 原型修复）与跨平台实机卡 **`T-017` 轨道 A**（Windows `P0-B2`/`P0-M2` GA 硬门与校园实网 `P0-A`；`macOS` 归 `1.x`，`T1`/`quinn`/`mdns-sd`/`keyring`/`spake2` 归 `Phase 2`，门户下载 `B17` 排除）。

> **UI / 交互强制阅读钩子（D5-2，2026-12-25 启用）**：修改任何用户可见界面、文案或交互流程前，必须先读 [docs/design/PRODUCT.md](docs/design/PRODUCT.md)、[docs/design/DESIGN.md](docs/design/DESIGN.md) 与唯一主审查清单 [docs/design/DESLOP_REVIEW.md](docs/design/DESLOP_REVIEW.md)；与更高层规范冲突时按 `AGENTS.md → DECISION-REGISTER → ADR-001 → docs/specs/ → PRODUCT.md → DESIGN.md` 效力顺序裁决，且 UI 任务期间禁止叠加与本 Token 体系冲突的全局设计类 Skill。

## 每次新会话启动顺序（Startup Protocol）

1. **先读状态仪表盘**：读取 [docs/STATUS.md](docs/STATUS.md)，确认当前阶段、最新实测进度、各门禁状态、单写入者占用情况、本轮有效授权边界及**当前活跃任务卡指针**（`docs/tasks/active/T-NNN-*.md`）。
2. **按需加载上下文**：若存在对应活跃任务卡，先通读该任务卡并严格受其白名单与验收标准约束；仅按下方路由读取与当前任务相关的规范文档，不把无关长文档全文背入上下文。
3. **收尾交接规则**：会话结束、切换或压缩前，先将详细交接与验证证据写入 `docs/handoffs/`（任务卡模式固定写入 `docs/handoffs/T-NNN-handoff.md`），再更新 [docs/STATUS.md](docs/STATUS.md)。

### 跨平台切机自动接手路由（Windows / macOS / Linux 新 Agent 直读生效）

- **若当前宿主机为 Windows**：确认分支为 `platform/windows`（且已与最新 `origin/main` 同步），按顺序读取 [docs/STATUS.md](docs/STATUS.md) → [WINDOWS-START-HERE.md](WINDOWS-START-HERE.md) → [docs/tasks/active/T-017-cross-platform-bringup-and-ui-polish.md](docs/tasks/active/T-017-cross-platform-bringup-and-ui-polish.md) → [docs/handoffs/2026-12-25-cross-platform-switch-handoff.md](docs/handoffs/2026-12-25-cross-platform-switch-handoff.md)，直接按 `T-017` 轨道 A 执行 `.\scripts\setup_windows.ps1 -InstallTools`、最小修复、实机验收与交接至 `docs/handoffs/T-017-windows-handoff.md`（若 `T-028` 尚未合入且遇 `tls_cert.rs:209` `unused_mut` 或 `m2-fs-atomic/src/harness.rs:158` 编译阻断，按 `T-017` 注记先做最小修复）。
- **若当前宿主机为 macOS**：确认分支为 `platform/macos`（且已与最新 `origin/main` 同步），按顺序读取 [docs/STATUS.md](docs/STATUS.md) → [MACOS-START-HERE.md](MACOS-START-HERE.md) → [docs/tasks/active/T-017-cross-platform-bringup-and-ui-polish.md](docs/tasks/active/T-017-cross-platform-bringup-and-ui-polish.md) → [docs/handoffs/2026-12-25-cross-platform-switch-handoff.md](docs/handoffs/2026-12-25-cross-platform-switch-handoff.md)，直接按 `T-017` 轨道 A 执行 `bash ./scripts/setup_macos.sh --install-tools`（按需 `--arch universal`）、`P0-B3`/`P0-M2` 验收与交接至 `docs/handoffs/T-017-macos-handoff.md`。
- **若当前宿主机为 Linux**：读取 [docs/STATUS.md](docs/STATUS.md) 顶部的当前活跃任务卡指针（当前为 [docs/tasks/active/T-028-t3-server-client-ci-3os-green-and-m2-fix.md](docs/tasks/active/T-028-t3-server-client-ci-3os-green-and-m2-fix.md)），切出任务卡指定特性分支严格按卡施工，严禁在特性分支私自 `commit`/`push`/`merge`。

---

## 1. 按需查阅路由（Context Pointers）

保持上下文精简：不要把长文档全文背入每轮对话，仅按当前任务分支精确加载对应权威入口：

- **仓库实时阶段、门禁状态、单写入者与核心文档指纹** → 读 [docs/STATUS.md](docs/STATUS.md)
- **当前活跃任务卡、派单模板与归档记录** → 读 [docs/tasks/README.md](docs/tasks/README.md) 与 `docs/tasks/active/`
- **全部已锁定决策总表与待裁决事项** → 读 [docs/decisions/DECISION-REGISTER.md](docs/decisions/DECISION-REGISTER.md)
- **需求分析基线与全校园演进差额** → 读 [docs/decisions/01-requirements-baseline-and-delta.md](docs/decisions/01-requirements-baseline-and-delta.md)
- **全语言技术选型与 AP 穿透决策全历程** → 读 [docs/decisions/02-tech-stack-and-ap-traversal-decision-log.md](docs/decisions/02-tech-stack-and-ap-traversal-decision-log.md)
- **分阶段研发路线与计划总导航** → 读 [docs/plan/ROADMAP.md](docs/plan/ROADMAP.md)
- **架构选型、安全双配置、五级连通引擎、协议 v2 骨架与模块边界** → 读 [docs/adr/ADR-001-architecture.md](docs/adr/ADR-001-architecture.md)
- **校园实网摸底、Win/Linux/macOS 宿主验收、Electron 逃生阈值与微原型指标** → 读 [docs/phase0/phase0-verification-and-survey.md](docs/phase0/phase0-verification-and-survey.md)
- **红队 B1–B6 与 R1–R3/C1 问题闭环对照与遗留条件** → 读 [docs/reviews/B1-B6-closure-matrix.md](docs/reviews/B1-B6-closure-matrix.md)
- **独立黑盒验收边界与 10 项破坏性故障注入用例** → 读 [tests/e2e-oracle/README.md](tests/e2e-oracle/README.md)
- **Batch 2 协议细节与 Phase 1 开发卡（Phase 0 通过后解锁）** → 读 [docs/specs/README.md](docs/specs/README.md)
- **产品心智、5 入口 IA、找人漏斗与失败优先契约** → 读 [docs/design/PRODUCT.md](docs/design/PRODUCT.md)
- **视觉防线、G1–G14 门禁、Anti-Patterns 与唯一审查主清单** → 读 [docs/design/DESIGN.md](docs/design/DESIGN.md) 与 [docs/design/DESLOP_REVIEW.md](docs/design/DESLOP_REVIEW.md)
- **原创双许可、第三方依赖与 SBOM 合规门禁** → 读 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)

---

## 2. 架构与边界不变量（所有实现代理强制遵守）

### 2.1 核壳彻底解耦
- `crates/gridyard-core`、`gridyard-net`、`gridyard-proto`、`gridyard-storage`、`gridyard-web-portal` **严禁依赖 `tauri`、`wry` 或任何 Electron/GUI crate**。
- 前端只提交用户意图（Command）并渲染脱敏状态快照（Event）；**所有路径安全检查、接收授权、覆盖避让、票据校验与会话终态裁决一律留在 Rust 后端执行**。

### 2.2 内存安全与跨平台原子发布
- 所有 Rust 业务 crate 顶层声明 **`#![forbid(unsafe_code)]`**，禁止通过 `unsafe` 绕过编译器检查。
- 操作系统原生无覆盖原子发布与系统调用**全部集中隔离在 `crates/gridyard-fs-atomic`**（唯一允许受审小范围 `unsafe`/OS FFI 的 crate；统一用 **`libc` + `windows-sys`（钉死与 `tokio` 相同单一版本）**）：
  - Linux：`libc::syscall(libc::SYS_renameat2, ..., RENAME_NOREPLACE)`，遇不支持返回 `EINVAL` 时回退 `hard_link + unlink`；
  - macOS：`libc::renamex_np(..., RENAME_EXCL)` + `F_FULLFSYNC`，不支持时回退 `link + unlink`；
  - Windows：`MoveFileExW(src, dst, 0)`（不传 `MOVEFILE_REPLACE_EXISTING`），仅对杀毒软件导致的短暂 `ERROR_SHARING_VIOLATION` 做有界重试。
- 若目标文件系统既不支持原子无覆盖改名也不支持硬链，**默认必须 fail-closed 返回 `DiskPublishUnsupportedFs` 并提示更换本地目录**；可选**默认关闭、用户显式开启的「兼容发布模式」**（`create_new(true)` + 复制 `.part` + 删除 `.part`；UI 明示非原子可见，崩溃遗留半成品须告警且绝不自动删用户侧文件名，重试递增 `name (n)`）。
- **应用自有状态文件例外 API（`DEC-020`）**：`replace_owned_state_file()`（临时文件 + `fsync` + 原子替换 + 目录 `fsync`）仅允许更新应用数据目录下的 `trust_pins.json`、`.part.meta`、`secrets.json`，配 lint/审计严禁用于用户发布目标。

### 2.3 Rust 异步并发与错误纪律
- 全局 `[workspace.lints.clippy]` 强制拒绝生产代码中的 `unwrap_used`、`expect_used`、`panic`（仅测试允许）；所有外部输入、网络帧与磁盘错误走显式 `Result` 传播。
- 采用 **Tokio Actor + 有界 `mpsc` 通道** 管理会话与传输任务，禁止以巨型 `Arc<Mutex<AppState>>` 贯穿异步 IO，禁止跨 `.await` 持有 `std::sync::Mutex`。
- `CancellationToken` 仅用于发出取消信号，**本身不使 `tokio::select!` 分支具备取消安全性**。每个 `select!` 分支必须：要么仅调用真正取消安全（cancellation-safe）的帧/缓冲封装以保留部分读写进度，要么在取消触发时立即执行确定性拆除（关闭受影响流/连接并丢弃半帧状态，绝不在已失同步流上继续读写）。全部后台任务注册到 `TaskTracker`，停机按 **停止新接入 → 网络任务有界超时汇合 → 存储 FIFO 队列排空 → UI 销毁** 顺序收敛，禁止以任务 `drop` 替代显式 `join`/排空。
- 每个传输绑定单调递增 `generation`（`FileData` 流绑定于不可变 `31 B` `GYS2` 流头，`Control`/`Chat` 流头为连接级代次，跨传输控制帧在消息体携带 `transfer_generation`）；进入取消、拒绝或失败终态后，迟到回调与跨连接旧事件一律按代次丢弃，绝不复活会话。

### 2.4 TypeScript 与 Web 门户边界（`DEC-021`）
- 桌面端 **`React 19 + zod (v4) + tokens.css`（不引 Tailwind）+ `esbuild`**；手机门户 **零框架严格 TS + `zod/mini` + `esbuild`**；退役自研 `ipc_schemas.ts`，保留 `error_catalog.ts`。全量开启 `"strict": true` 与 `noUncheckedIndexedAccess: true`，禁用 `any` 与无校验类型断言；**IPC `u64` 一律用十进制字符串**。
- 所有 Tauri Command 入参与 `axum` HTTP/WebSocket 载荷在边界层全量经过 `Zod` Schema 校验；**大文件字节流绝不经过 JS/IPC 内存**。
- Web 门户默认运行在本地自签 HTTPS（`rcgen`+`rustls`，私钥持久化）+ 分级指纹核验（16+16 hex=已核验 / 未核验诚实标注，同时展示完整 64-hex）+ 一次性 6 位 PIN（错 5 次锁 60s，`256-bit` Token，15 min 滑动 + 12h 绝对上限），`Host`/`Origin`/分级 `Sec-Fetch-Site` 严格校验；HTTP 兼容模式默认关闭，开启须红字确认、**限 10 分钟自动关闭且禁沿用 PIN**（iOS 优先引导未核验 HTTPS）；明确保证本地桌面端即 Web 互传终点。

### 2.5 数据隔离、安全留域与许可
- **强制启用 OS 级进程单实例锁**。SQLite 历史库（`rusqlite` bundled + WAL/`FULL` + FIFO 单写 Actor）与 `trust_pins.json`（`replace_owned_state_file()` + 严格四态 fail-closed）物理隔离；业务备份导出天然排除本机私钥、身份密钥与 `trust_pins.json`。
- 严守**断外网纯内网可用、零公网控制面/STUN/中继/DNS/遥测**；网络探测仅面向获准对端并在有界包速率与超时内收敛，停止时诚实汇报已观测事实，不猜填根因；`DEC-016` 中继禁聊由**端点侧**执行。
- 原创源码文件遵循 `MIT OR Apache-2.0`；严禁**静态链接或 vendored** 的 GPL/AGPL/LGPL；系统动态库（WebKitGTK、`libayatana-appindicator` 等 LGPL）按 `DEC-009` 履行随包声明；引入新 crate 或 npm 包必须同步登记并经 `cargo-deny` / npm 许可审查。

---

## 3. 独立验收与协作工作流纪律

1. **Oracle 作者与实现者分离**：负责业务开发的代理仅在 `crates/` 与 `apps/` 工作，**将 `tests/e2e-oracle/` 视为只读禁改区**；`tests/e2e-oracle/` 由独立验收代理依据冻结规格维护，严禁实现代理通过修改或削弱测试来凑绿。
2. **禁止从旧仓盲抄源码**：旧仓 `../GridYard/GridYard` 仅作业务语义对照，本仓坚持净室重构（Clean-Room）；任何跨仓移植须先经用户对原著作权人重许可的明确确认。
3. **诚实汇报收据**：每次任务完成回执必须写明实际执行命令、退出码、原始日志位置、受测平台/目标与未覆盖项；严格区分 `Pass / Pivot / Fail / Blocked / NotRun`，禁止将编译通过或静态读码写成运行时通过。
4. **单写入者与先冻后写**：同一时间仅允许一个写入代理操作同一模块；禁止在未冻结 `docs/specs/` 契约前擅自变更线协议字段或错误码枚举。
5. **Git 提交与推送经 SSH 进行**：由用户通过 SSH 远程 `origin`（`git@github.com:Gsheep0729/GridYard-Next.git`）完成提交与推送。
6. **决策变更先登记后实施**：需求口径、技术选型、协议或门禁阈值变更必须先在 [docs/decisions/DECISION-REGISTER.md](docs/decisions/DECISION-REGISTER.md) 登记并获用户确认，再更新对应 ADR 或规格文件，保留历史演进可追溯性。
7. **仓库卫生、看板精简与分支纪律**：[docs/STATUS.md](docs/STATUS.md) 保持精简实时仪表盘（SHA 指纹表仅留 `AGENTS.md` 与 `ADR-001`，Phase 1 以 CI 日志作主收据）；长过程日志归档至 `docs/handoffs/`；禁止将海量中间预检/重试原始目录批量提交入 Git；禁止将无法构建的 WIP 半成品直接提交至 `main` 分支。
8. **任务卡驱动与只读派单契约（DEC-015）**：执行代理仅依 `docs/tasks/active/T-NNN-*.md` 在特性分支施工并交接至 `docs/handoffs/T-NNN-handoff.md`，**严禁修改任务卡正文**以防篡改验收口径；中断续跑只需沿同一任务卡核查并接续；验收合并入 `main` 后由总架构师附评语归档至 `docs/tasks/archive/`。
