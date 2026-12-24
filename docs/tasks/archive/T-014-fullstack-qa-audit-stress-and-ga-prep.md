# 任务卡 T-014（全栈质量审查、大规模压力回归与 GA 发布准备长任务）：代码质量与可靠性复审 + `gridyard-server` 身份确认增强 + 3 GB/多视图实测 + 跨平台可移植性盘点

- **任务编号**：`T-014`（长周期收口与质量加固任务，逐波落盘检查点）
- **签发日期**：`2026-12-23`
- **基准分支**：`main`（`T-013` 合入后）
- **目标特性分支**：`feat/t014-fullstack-qa-audit-stress-and-ga-prep`
- **对应交接路径**：`docs/handoffs/T-014-handoff.md`

---

## 1. 任务目标与全局作用

- **背景**：截至 `T-013`，GridYard-Next 的 Linux 软件全栈（根核心 7 crate + `apps/web-ui` React 19/零框架门户 + `apps/desktop-tauri` Linux `.deb`）已实现**零代理、零占位、零警告**端到端闭环。
- **本步做什么**：在启动外部跨平台实机验收（Windows / 校园实网 / iOS）前，执行一次覆盖全仓的 **4 波次质量与可靠性长任务**：
  1. **Wave 1 — 全栈只读代码质量、架构与界面一致性复审**：全面核查 7 个 Rust crate、`apps/web-ui` 与 `apps/desktop-tauri` 对 `AGENTS.md`、`ADR-001` v1.5、`docs/specs/` v1.1 与 `docs/design/` 规范的一致性（重点：边界输入校验、权限一致性、并发取消与有界停机、协议状态机与错误码、UI/动效/无障碍与 `DEC-016` 默认策略），产出结构化问题台账；
  2. **Wave 2 — 台账问题修复、品牌 Logo/图标全端替换、`gridyard-server` 节点身份确认增强与宿主细项收敛**：修复 Wave 1 核实的全部阻断/高优先问题及低风险微瑕；以仓库内 [docs/design/brand/](../../design/brand/) 三枚官方 SVG（`gridyard-light.svg` / `gridyard-dark.svg` / `gridyard-mono.svg`）统一替换桌面端 UI、Web 门户、`tauri.conf.json`、系统托盘与 `.deb` hicolor 多尺寸图标；为 `gridyard-server` 目录注册增加**可选配置化的节点 Ed25519 签名校验**（使用现有 `ring`，零新依赖，保持局域网 MVP 默认兼容）；收紧 `single_instance.rs` 的 `meta.uid()` 校验与瞬时 `accept()` 退避，并清理 `ipc::set_compat_publish_mode` 旧入口（若前端已完全迁移至 `core_command`）；
  3. **Wave 3 — 大负载可靠性、断点续传与桌面 6 视图实测套件**：在 Linux 实测真正接近生产量级的负载（不修改只读 `tests/e2e-oracle/`）：① 真实 `gridyard-web-portal` **3 GB 流式上传**（RSS 增量 ≤ 64 MiB）与中途取消 `.part` 清理 ≤ 500 ms；② 真实 `gridyard-core` / `gridyard-net` 大文件（≥ 512 MiB，视耗时扩展至 3 GB）传输中断、续传与源变更拒绝；③ 12 选 10 批量部分失败保留与接收方元数据隔离；④ `gridyard-server` 持续密文转发（≥ 200 MiB，零落盘，RSS/HWM 增量 ≤ 32 MiB，优雅 `SIGTERM` 排空）；⑤ `apps/web-ui/dist/desktop/` 在 headless Chrome 142 + Firefox 143 下的 **6 视图渲染、亮/暗主题、`1280×800` / `390×844` 溢出、降动效与无外链**实测（如采集截图，须通过纯文本子检查或指标脚本汇报，避免向长主对话塞入大量图片）；
  4. **Wave 4 — 跨平台可移植性静态盘点、发行包准备与全栈回归**：核查 `gridyard-fs-atomic` / `storage` / `net` / `core` / `desktop-tauri` 的 `#[cfg(windows)]` 与 `#[cfg(target_os = "macos")]` 分支接口一致性（若未装交叉目标则诚实记 `NotRun`）；构建 `gridyard-server` release 二进制与最新 `gridyard-desktop_0.1.0_amd64.deb` 并刷新统一 SBOM 草稿；输出精简的《新 `.deb` 人工桌面体验核对单》与外部门禁对接指引；全栈门禁回归并停手。
- **诚实边界（本卡不伪装完成）**：外部实机/校园实网门禁（`P0-B2` Windows、`P0-B3` macOS `1.x`、`P0-B4` iOS Safari、`P0-A` 校园实网 `NET-01..06`、`P0-B1` Wayland/KDE/Dolphin/干净机与人工 IME/视觉）及 `Phase 2`（`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`）均按诚实五态留待后续。

---

## 2. 分支、离线约束、编排自由度与只读禁区

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t014-fullstack-qa-audit-stress-and-ga-prep`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **编排自由度**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前 harness 自由采用“主控 + 子智能体”并行或按序推进；仅守住“同一文件/目录同一时刻单写入者”与“直接核查磁盘实证和退出码”。
3. **100% 离线、零新增外部依赖**：Rust（`CARGO_HOME=$PWD/target/phase0/cargo-home`、根 workspace `CARGO_TARGET_DIR=target/p1`、Tauri `target/p1-tauri`）与 `apps/web-ui` **严禁联网安装新 crate 或新 npm 包**；继续严守根 workspace 零 GUI、零 `MPL-2.0`、`#![forbid(unsafe_code)]`（仅 `gridyard-fs-atomic` 例外）与 `replace_owned_state_file()` 仅限既定 3 处生产调用点。
4. **只读禁区**：**严禁修改** `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`apps/desktop-tauri/src-tauri/deny.toml`、`apps/web-ui/package*.json`、`apps/desktop-tauri/src-tauri/Cargo.*`、`crates/gridyard-core/tests/fixtures/core_dtos.v1.json`、`crates/gridyard-core/tests/core_e2e.rs` 与旧仓。确保 `P0-SETUP` 6/6 基线 SHA-256 零变动。
5. **检查点与磁盘/日志卫生**：每波收口更新 `docs/handoffs/T-014-handoff.md`；可用磁盘 `< 10 GiB` 停建报警（注意 3 GB 测试务必使用稀疏文件或测完立即清理临时大文件！）；原始日志与压测产物统一放在 `target/p1-meta/t014/`（gitignored）。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)
2. [docs/handoffs/T-013-handoff.md](../../handoffs/T-013-handoff.md)（当前基线与未覆盖边界）
3. [docs/adr/ADR-001-architecture.md](../../adr/ADR-001-architecture.md)（v1.5 架构与边界）
4. [tests/e2e-oracle/README.md](../../../tests/e2e-oracle/README.md)（v1.4，10 项必测可靠性场景）
5. [docs/design/README.md](../../design/README.md)（UI Token、三级材质、动效与无障碍规范）

---

## 4. 允许修改白名单

- `crates/gridyard-{proto,fs-atomic,storage,net,web-portal,core,server}/`（Wave 2 修复审查发现、`gridyard-server` 可选节点签名确认、Wave 3 压力/可靠性集成测试；严禁改动 `core_e2e.rs` 与既有 `core_dtos.v1.json`）
- `apps/web-ui/`（Wave 2 修复与 UI/无障碍抛光、同步 `--sync-portal`；严禁改动 `package.json`/`package-lock.json`）
- `apps/desktop-tauri/src-tauri/src/`、`apps/desktop-tauri/src-tauri/icons/`、`apps/desktop-tauri/src-tauri/tauri.conf.json`（仅 `bundle.icon` 多尺寸图标清单）、`apps/desktop-tauri/scripts/build_deb.py`（仅 hicolor 多尺寸/scalable 图标打包）（Wave 2 `single_instance.rs` `uid`/退避、旧入口清理与品牌图标替换；严禁改动 `Cargo.toml`/`Cargo.lock`/`deny.toml`）
- `docs/design/brand/`（只读权威源：`gridyard-dark.svg` / `gridyard-light.svg` / `gridyard-mono.svg`）
- `docs/handoffs/T-014-handoff.md`（新建，≤180 行）
- `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）

---

## 5. 四波次实施清单

1. **Wave 1 — 全栈只读代码质量、架构与界面一致性复审**：
   - 将全仓划分为 4 个清晰审查域（可并行）：① 基础与存储层（`proto`、`fs-atomic`、`storage`）；② 网络与服务层（`net`、`server`、`core`）；③ 门户与桌面壳（`web-portal`、`desktop-tauri`）；④ 前端与设计规范（`apps/web-ui` 对照 `docs/design/`）。
   - 核查清单（冷静工程口径）：参数与边界校验、文件权限与符号链接处理、跨平台分支遗漏、并发任务所有权与有界取消、`generation` 单调与终态防复活、`replace_owned_state_file` 越界防护、日志脱敏（PIN/Token/`Sec-WebSocket-Protocol`）、零公网请求、`DEC-016` 默认禁聊策略、合成层动画/对比度/窄屏溢出/IME 四重守卫/零 `"安全"` 字样。
   - 输出问题清单至 `target/p1-meta/t014/audit-ledger.md`（按 `BLOCKING / MAJOR / MINOR / INFO` 附文件行号与验证证据），写入 Wave 1 检查点。
2. **Wave 2 — 台账问题修复、`gridyard-server` 节点身份确认增强与宿主细项收敛**：
   - 修复 Wave 1 全部已核实的 `BLOCKING`、`MAJOR` 与清晰低风险 `MINOR`（每项配回归单测或断言，严禁顺手扩大无关重构）；若涉及规格或基线变更，不改冻结文档，写入交接单建议附录；
   - **品牌 Logo 与软件图标全端替换（源文件 `docs/design/brand/gridyard-{dark,light,mono}.svg`，零外链、零新依赖）**：
     - **桌面端与门户前端**：替换 `apps/web-ui/{shared/icons.ts,desktop/icons.tsx,portal/icons.ts}` 中的旧 `brand` 图形为 `gridyard-mono.svg` 路径（`viewBox="0 0 256 256"`、`currentColor` 随亮/暗主题自适应），按需在侧栏/登录头使用 `gridyard-light.svg` / `gridyard-dark.svg`（随主题切换），并同步更新桌面与门户 `index.html` 的内联 `data:` favicon（零外链！），执行 `build.mjs --sync-portal` 保证 `crates/gridyard-web-portal` 零漂移；
     - **Tauri 应用图标与托盘图标**：使用本机离线 **`python3-gi`（`GdkPixbuf`）** 或 headless Chrome（严禁联网装新工具）将官方 SVG 光栅化为清晰的 RGBA PNG：`apps/desktop-tauri/src-tauri/icons/{32x32.png,128x128.png,128x128@2x.png,icon.png}`（`icon.png` 用 `256×256`、`gridyard-light.svg` 或 `gridyard-dark.svg` 选清晰高对比版，推荐暗色 squircle `gridyard-dark.svg` 作通用桌面图标并在交接单写明选择；`tray.rs` 可评估使用 `gridyard-mono.svg` 适配深浅状态栏），同步更新 `tauri.conf.json` 的 `bundle.icon`（含 `icons/icon.png` 及多尺寸 PNG）；
     - **Linux `.deb` 图标集**：扩展 `apps/desktop-tauri/scripts/build_deb.py`，除 `32x32` 外同步打包 `128x128`、`256x256` 与 `scalable/apps/gridyard-desktop.svg`（使用 `gridyard-dark.svg`），并在 `deb` 校验报告核实全部图标条目与权限 `0o644`；
   - `crates/gridyard-server/`：利用现有 `ring` 新增**可选配置化的节点 Ed25519 签名校验（身份持有确认）**——支持配置开关（如 `require_directory_pop: bool`，默认保持 `false` 以兼容局域网 MVP，开启时拒绝无有效签名或时间戳超窗的目录注册/查询），并补充正负向集成测试；
   - `apps/desktop-tauri/src-tauri/src/single_instance.rs`：补充目录/socket `uid` 归属核对（若需非 `unsafe` 方式，优先 `std::os::unix::fs::MetadataExt::uid()`；核对 `geteuid` 若不便引入 `libc` 则诚实记限制）与 `accept()` 瞬时错误退避重试，防单次瞬断终止唤起循环；确认前端已全走 `core_command` 后清理冗余 `ipc::set_compat_publish_mode`（同步检查测试与 `main.rs` 注册表）；
   - 写入 Wave 2 检查点。
3. **Wave 3 — 大负载可靠性、断点续传与桌面 6 视图实测套件**：
   - 所有临时大文件测试完毕后立即清理，严禁塞满磁盘；所有实测数据写入 `target/p1-meta/t014/stress-report.json`：
     1. **真实 `gridyard-web-portal` 3 GB 流式上传 + 中途取消**：验证主进程 RSS 增量 `≤ 64 MiB`、落盘字节与哈希一致；中途断连 `.part` 清理耗时 `≤ 500 ms` 且零目标文件发布；
     2. **真实 `gridyard-core` / `gridyard-net` 大文件中断续传与源变更拒绝**：实测 `512 MiB`（或更快条件下 `1–3 GB`）传输中强断恢复逐字节一致、源文件内容修改（同大小/同 mtime）拒绝旧 `.part`；
     3. **批量部分失败保留与元数据隔离**：真实 `core`/`net` 走 12 选 10 场景验证零跨接收方元数据泄漏，及多文件第 6 项注错保留前 5 个完整文件、`.part` 及时清理、无整目录回滚；
     4. **`gridyard-server` 持续密文转发负载**：≥ `200 MiB` 双向/单向转发，核实服务进程零落盘（`/proc/<pid>/fd` 与工作目录）、RSS/HWM 增量 `≤ 32 MiB`、开启 PoP 开关下正常注册/拒绝伪造身份、优雅 `SIGTERM` 有界排空；
     5. **`apps/web-ui/dist/desktop/` 双浏览器 6 视图渲染与规范核查**：在 headless Chrome 142 与 Firefox 143 加载构建后桌面端（预览态），逐一核查 6 视图、亮/暗主题、`1280×800` 与 `390×844` 零横向溢出、`prefers-reduced-motion`、零控制台错误、零外链请求、`scroll-padding-top` 与无障碍属性。
   - 写入 Wave 3 检查点。
4. **Wave 4 — 跨平台可移植性盘点、发行物构建与全栈回归 → 硬门停机**：
   - 检查全部 `#[cfg(windows)]` 与 `#[cfg(target_os = "macos")]` 代码块（API 签名、错误映射、路径分隔符、`windows-sys` 版本一致性）；若本机无交叉工具链 target，诚实记 `NotRun` 并列明需在 Win/macOS 实机验证的关键点；
   - 构建 `gridyard-server` release 二进制（记录大小/SHA-256/`ldd`）与最新 `gridyard-desktop_0.1.0_amd64.deb`（`ldd` 零缺失 + X11 烟测 + `portalProbe`），刷新统一 SBOM 草稿至 `target/p1-meta/t014/sbom.json`；
   - 在交接单附简洁《新 `.deb` 人工桌面体验核对单（≤10 步）》与外部门禁实机执行入口（引用现有 `docs/phase0/field-kit/`，不改其文件）；
   - 串行跑通全栈门禁：根 7 crate（`fmt` / 4× `clippy -D warnings` / `test --workspace --offline` / `cargo-deny` / `cargo tree` 零 GUI）、`apps/web-ui`（`--check-portal` / `typecheck` / `node --test` / `license-checker` / 直连双浏览器 E2E）、`apps/desktop-tauri`（**零警告** `clippy` + `release` + `test` + `cargo-deny` + `.deb` + X11 烟测）、`P0-SETUP` 6/6 基线 SHA-256 与零残留进程核查；定稿 `docs/handoffs/T-014-handoff.md` 与 `docs/STATUS.md`，停手汇报。

---

## 6. 量化验收标准

- Wave 1 审计台账覆盖全 7 crate + `web-ui` + `desktop-tauri`；Wave 2 收敛至 **`0 BLOCKING / 0 未修 MAJOR`**，`gridyard-server` 可选节点签名校验正负向测试全过；品牌 Logo 与图标已统一来自 `docs/design/brand/gridyard-{dark,light,mono}.svg`（桌面/门户零漂移、多尺寸 PNG + `.deb` `hicolor` 图标条目齐全、零外链）。
- Wave 3 实测指标全量有实证日志：门户 3 GB 流式 RSS 增量 `≤ 64 MiB`、取消 `.part` 清理 `≤ 500 ms`；`server` ≥ `200 MiB` 转发零落盘且 HWM/RSS 增量 `≤ 32 MiB`；大文件续传与源变更拒绝、批量部分失败与元数据隔离、Chrome/Firefox 桌面 6 视图渲染全 `Pass`；测试结束后临时大文件已清理。
- Wave 4 `gridyard-server` release + `.deb` + 统一 SBOM 就绪；全栈门禁全 `exit 0`（`desktop-tauri` **0 warnings**）、`P0-SETUP` 6/6 SHA-256 零变动、零残留后台进程。

---

## 7. 交接契约

1. `docs/handoffs/T-014-handoff.md`（≤180 行）：四波次矩阵、审计台账统计与已修/遗留项、Wave 3 全部量化实测表（含 RSS/耗时/清理）、`server` release 与 `.deb` SHA/指标、跨平台可移植性盘点、人工 `.deb` 体验核对单、待总架构师裁决/同步清单、诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。


---

## 总架构师验收与归档评语（2026-12-25）

- **验收结论**：`Pass`（`0 BLOCKING`，`0` 编译警告，合并提交 `98f8fa7`，分支 `feat/t014-fullstack-qa-audit-stress-and-ga-prep` → `main`）。
- **独立复验摘要**：只读禁区 `READONLY_CLEAN`、`P0-SETUP` 6/6 SHA-256 `mismatch=0`、`replace_owned_state_file()` 严格保持 3 处生产调用点、`ZERO_ADDED_UNSAFE`、`ZERO_UI_SAFETY`、`ZERO_STRAY`、磁盘 `130G`；重跑 `build.mjs --check-portal`（字节级零漂移）与 `node --test 35/35`（`187.43 ms`）；实核 `03-root-test.log` `suites=71 raw_passed=568 failed=0 ignored=0`（去重 `566`）、6 份 clippy/release 日志 `0` 警告、双端 `cargo-deny licenses ok`、`10-tauri-test-final.log 9/9`、`07b-browser-e2e-direct-final.log` Chrome 142 & Firefox 143 全过；实核磁盘 SHA-256 与交接一致（`.deb` `61b0c724...1f40`、`gridyard-server` `0493d80b...849ad`、`sbom.json` `8eda55ce...9397`）；实核 `stress-report.json`（3 GiB 流式 `+0.80 MiB`、取消 `6.51 ms`、`512 MiB` 续传、`64 MiB` 同 `mtime_ns` 篡改拒收、12 选 10 零泄漏、第 6 项注错 `saved=5/failed=1/incomplete=4`、220 MiB `server` `+0.16 MiB` 零落盘、`SIGTERM 2.51 ms`、6 视图双浏览器）、`deb-report.json`（`ldd 127/0`、4 图标 + 4 合规文档全 `0o644`）与 `smoke-report.json`（`PSS 95.168 MiB`、`portalProbe 200 OK`、`hasInlineDarkFavicon=true`、`SIGTERM 31.54 ms`）。
- **已拍板并转交 `T-015`（`DEC-023`）**：增量扩展 `CoreEvent` DTO（闭合 `webui#1/#2/#4/#18`）、`proto/control/chat.rs` 三层统一 `≤65,536 B`/无 `NUL`、`desktop-tauri` 轻量脱敏 stderr `tracing` 订阅者；并纳入可复现 `scripts/` 打包/SBOM、`agent-desktop` 真窗口点击 E2E 与主流 `README.md` + `docs/guides/` 全量翻新。
