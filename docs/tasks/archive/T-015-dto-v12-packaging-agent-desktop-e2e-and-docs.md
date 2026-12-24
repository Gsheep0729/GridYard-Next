# 任务卡 T-015（体验补完、可复现打包、真桌面点击 E2E 与全仓主流文档翻新）：`DEC-023` + `scripts/` 一键打包与 SBOM + `agent-desktop` 实窗交互验收 + 主流 `README.md` 与 `docs/guides/`

- **任务编号**：`T-015`（Linux 试点发布就绪收口长任务，逐波落盘检查点）
- **签发日期**：`2026-12-25`
- **基准分支**：`main`（`T-014` 合入并登记 `DEC-023` 后）
- **目标特性分支**：`feat/t015-dec023-packaging-desktop-e2e-and-docs`
- **对应交接路径**：`docs/handoffs/T-015-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：把 `T-014` 验收后留下的最后 3 块工程短板一次性补齐，使 Linux 端从“内测可用”升级为**克隆即建、一键打包、真窗口实点验证、文档齐备的规范开源仓库**：
  1. **Wave 1 — 落地 `DEC-023`（3 项已获批裁决）**：增量扩展 `CoreEvent` DTO（彻底闭合 `webui#1/#2/#4/#18`，保留旧 `core_dtos.v1.json` 兼容）+ `gridyard-proto/src/control/chat.rs` 统一 `≤ 65,536 B` 无 `NUL` + `desktop-tauri` 轻量脱敏 stderr `tracing` 订阅者；
  2. **Wave 2 — 可复现构建、统一 SBOM 与一键打包脚本入仓（`scripts/`）**：把原散落在 `target/p1-meta/`（gitignored）的临时脚本正规化入仓，支持干净检出后一键生成品牌 PNG、前端构建、统一 SBOM、`gridyard-server` release、`gridyard-desktop` `.deb`（含图标/SBOM/Notice/Licenses/`ldd` 核查）；
  3. **Wave 3 — 使用 `agent-desktop`（AT-SPI 无障碍树 / MCP）执行真 `gridyard-desktop` 窗口点击 E2E**：直接启动打包出的 `.deb` 二进制（真实 WebKitGTK，非浏览器预览态），通过纯文本 JSON 快照与交互动作完成 6 视图点击、亮暗切换、HTTP 兼容弹窗键盘/焦点/`Esc`、`system-tray` 菜单、单实例二开唤起、真实门户启停与优雅退出清理核验；
  4. **Wave 4 — 主流开源风格 `README.md` 与 `docs/guides/` 全量文档翻新 + 最终全栈零警告回归与两维度只读审查 → 硬门停机**。
- **诚实边界（本卡绝不伪装已完成）**：以下依赖外部实机/实网或属 `Phase 2` 的事项须在 `README.md`、`docs/guides/` 与交接单中**诚实标明状态**——`T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`、`gridyard-server` 协调目录客户端自动接线（当前服务端 MVP 与 `gridyard-net` `T0`/`T2`/`T4` 已实现，但桌面端尚未自动向协调服务器注册/建链）、`P0-A` 校园实网 `NET-01..06`、`P0-B1` 余项（Wayland/KDE/Dolphin/干净机与 `fcitx5` 候选窗人工目视）、`P0-B2` Windows、`P0-B3` macOS（`1.x`）、`P0-B4` iOS Safari、`BASE-005`（macOS `ENOTSUP`）。

---

## 2. 分支、离线约束、编排自由度与只读禁区

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t015-dec023-packaging-desktop-e2e-and-docs`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **编排自由度**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前 harness 自由采用“主控 + 子智能体”并行或按序推进；仅守住“同一文件/目录同一时刻单写入者”与“直接核查磁盘实证和退出码”。
3. **100% 离线、零新增外部依赖**：Rust（`CARGO_HOME=$PWD/target/phase0/cargo-home`、根 workspace `CARGO_TARGET_DIR=target/p1`、Tauri `target/p1-tauri`）与 `apps/web-ui` **严禁联网安装新 crate 或新 npm 包**；继续严守根 workspace 零 GUI、零 `MPL-2.0`、`#![forbid(unsafe_code)]`（仅 `gridyard-fs-atomic` 例外）与 `replace_owned_state_file()` 仅限既定 3 处生产调用点。
4. **只读禁区**：**严禁修改** `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`docs/design/brand/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`apps/desktop-tauri/src-tauri/deny.toml`、`apps/web-ui/package*.json`、`apps/desktop-tauri/src-tauri/Cargo.*`、**`crates/gridyard-core/tests/fixtures/core_dtos.v1.json`**（旧夹具保持不变，新事件用新增量夹具/测试！）、`crates/gridyard-core/tests/core_e2e.rs` 与旧仓。确保 `P0-SETUP` 6/6 基线 SHA-256 零变动。
5. **检查点与工具 hygiene**：每波收口更新 `docs/handoffs/T-015-handoff.md`；Wave 3 操控 `agent-desktop` **优先用纯 JSON `desktop_snapshot` / `desktop_get` / `desktop_is`（不往长主对话塞入大量截图）**；若当前执行环境未挂载 `agent-desktop` MCP 或无 X11/AT-SPI 可达，须诚实记 `Blocked` 并说明原因，严禁伪造 GUI 点击 `Pass`；可用磁盘 `< 10 GiB` 停建报警；原始日志放 `target/p1-meta/t015/`（gitignored）。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)
2. [docs/decisions/DECISION-REGISTER.md](../../decisions/DECISION-REGISTER.md)（重点：`DEC-023`）
3. [docs/handoffs/T-014-handoff.md](../../handoffs/T-014-handoff.md)（§2/§4/§7 基线数据与脚本路径）
4. [docs/design/brand/](../../design/brand/)（`gridyard-{dark,light,mono}.svg`）
5. [apps/desktop-tauri/scripts/build_deb.py](../../../apps/desktop-tauri/scripts/build_deb.py)

---

## 4. 允许修改白名单

- `crates/gridyard-proto/src/control/chat.rs`（及对应测试：`≤ 65,536 B` 且不含 `NUL`）
- `crates/gridyard-core/src/` 与 `crates/gridyard-core/tests/`（增量 `CoreEvent` DTO 与回归测试；**禁改 `core_e2e.rs` 与既有 `fixtures/core_dtos.v1.json`**）
- `crates/gridyard-net/src/`（仅在发射真实发送起始/连接层级快照事件需薄接线时最小改动）
- `apps/web-ui/`（同步 `schemas.ts`、`desktop/{state,views,components,main,bridge}.*` 与测试；禁改 `package*.json`；若改门户须跑 `--sync-portal`）
- `apps/desktop-tauri/src-tauri/src/`（仅轻量脱敏 stderr `tracing` 订阅者与必要测试；禁改 `Cargo.*`/`deny.toml`）
- `scripts/`（新建可复现打包与 SBOM 工具链：`generate_sbom.py`、`render_brand_icons.py`、`package_linux.sh`、`build_server_release.sh`）
- `README.md`（按主流开源桌面软件规范重写）
- `docs/guides/`（新建：`dev-setup.md`、`build-and-packaging.md`、`server-deployment.md`）
- `docs/handoffs/T-015-handoff.md`（新建，≤180 行）
- `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）

---

## 5. 四波次实施清单

1. **Wave 1 — 落地 `DEC-023`（闭合 `webui#1/#2/#4/#18` + `chat.rs` + 桌面订阅者）**：
   - **`CoreEvent` 增量扩展（不破坏 `core_dtos.v1.json`）**：
     - `webui#1`：新增发送会话起始事件（携带真实 `session_id`、对端与文件摘要），桌面队列不再丢弃发送中进度并显示取消入口；
     - `webui#2`：`chat_sent` 增量携带可选 `peer_id` / `correlation_id`（精确关联单笔待确认消息，解锁跨对端并发聊天而不误标）；
     - `webui#4`：新增对端实时连接层级变更事件（真实上报 `Tier0Direct` / `Tier2PeerRelay` / `Tier3ServerRelay` / `Tier4` 或 `null`；未知态维持默认禁聊）；
     - `webui#18`：错配事件/状态携带独立 `pinned_fingerprint` 与 `received_fingerprint`，桌面 `MismatchRevokeDialog` 真实渲染双 64-hex 指纹对比矩阵与差异组数；
     - 同步更新 `apps/web-ui/shared/schemas.ts`（`zod@4`）与 `contract_parity.test.mjs` / `components.test.mjs`（新增增量夹具 `core_dtos.v1_2_ext.json` 或等价测试，**严禁改 `core_dtos.v1.json`**）；
   - **`gridyard-proto/src/control/chat.rs`**：同步校验正文 UTF-8 字节 `≤ 65,536 B` 且不含 `\0`，补正负向单测（保留多行换行合法）；
   - **`apps/desktop-tauri/src-tauri/src/main.rs`**：复用 `gridyard-server` 写法安装零新依赖的轻量脱敏 stderr `tracing` 订阅者（脱敏 `PIN`/`Token`/`ticket`/`sig`/`auth`/`Sec-WebSocket-Protocol`，UTF-8 安全截断），验证启动/回环回落/异常停机诊断可见且无敏感泄漏；
   - 写入 Wave 1 检查点。

2. **Wave 2 — 可复现构建、品牌图标、统一 SBOM 与一键打包脚本入仓（`scripts/`）**：
   - `scripts/render_brand_icons.py`：离线从 `docs/design/brand/gridyard-dark.svg` 生成 `32x32`/`128x128`/`128x128@2x`/`icon.png` 并复制 `gridyard-desktop.svg`（支持 `--check` 校验 SHA/尺寸/RGBA）；
   - `scripts/generate_sbom.py`：基于 `cargo metadata --offline --locked`（根 7 crate + 桌面壳独立 workspace）+ `apps/web-ui/package-lock.json` + `license-checker` 产出统一 `sbom.json`（含 `--output`、`--check-licenses`、`--self-test`，严禁硬编码 Phase 0 原型路径！）；
   - `scripts/build_server_release.sh`：一键离线/在线双模（自动识别 `target/phase0/cargo-home` 或用户默认 Cargo）构建 `gridyard-server` release 并打印大小、`SHA-256`、`ldd`；
   - `scripts/package_linux.sh`：串联 `apps/web-ui`（`typecheck` + `build --check-portal` + `node --test`）→ `scripts/render_brand_icons.py --check` → `scripts/generate_sbom.py` → `apps/desktop-tauri` release（零警告）→ `apps/desktop-tauri/scripts/build_deb.py`（强制带 `--sbom`）→ 产出至 `target/dist/linux/` 并打印完整 `SHA-256` 校验和与 `.deb` 检查摘要（支持 `--dry-run` 或 `--skip-tests`）；
   - 实跑 `scripts/package_linux.sh` 与 `scripts/build_server_release.sh` 并记录退出码与输出指纹，写入 Wave 2 检查点。

3. **Wave 3 — `agent-desktop` 真 `gridyard-desktop` Linux 窗口点击 E2E**：
   - 若环境挂载 `zcode-workflow-kit_agent-desktop`（Linux `accessibility: granted`）且 `DISPLAY` 可用：启动 Wave 2 打包 `.deb` 解出的真实 `/usr/bin/gridyard-desktop`（使用隔离 `GY_APP_DATA_DIR`、`GY_RECEIVE_DIR`、`GY_PORTAL_PORT=0` 或空闲高位端口、`WEBKIT_DISABLE_DMABUF_RENDERER=1`），通过纯 JSON `desktop_snapshot` / `desktop_find` / `desktop_click` / `desktop_press` / `desktop_get` / `desktop_is` 实测并写入 `target/p1-meta/t015/agent-desktop-e2e.json`：
     1. 主窗口启动无障碍树可见、零 `"安全"` 字样；
     2. 逐一点按全部 **6 个导航标签页**，断言对应主视图标题与关键控件均切换到位；
     3. 点击顶栏亮/暗主题切换与降动效设置，断言状态变化；
     4. 打开「局域网门户」查看真实 `https://` 地址与 64-hex 指纹，点击开启明文 HTTP 触发红字弹窗，验证默认焦点落于「保持 HTTPS 默认档」、未勾选禁用确认按钮、`Esc` 安全退出（不真开启明文或开启后立即验证警示条再关闭）；
     5. 检查 `system-tray` surface（若桌面环境存在 `StatusNotifierWatcher`）或记录降级状态；
     6. 再次启动第二实例验证瞬退退出码 `0` 且主窗口单实例保留；
     7. 发送 `SIGTERM` 或点托盘退出，确认退出码 `0`、`ipc/activate.sock` 已清理、零残留进程；
   - **诚实约束**：凡当前环境/WebKitGTK 无障碍树未暴露的元素（如阴影 DOM/托盘内部/真实 `fcitx5` 候选窗），诚实记 `Blocked`/`NotRun` 并附原始 snapshot 节点摘要，严禁猜填 `Pass`！测完务必结束所有测试窗口并清理隔离目录。
   - 写入 Wave 3 检查点。

4. **Wave 4 — 主流开源风格 `README.md` + `docs/guides/` 全套上手/打包/部署文档 + 最终门禁与两维度只读审查 → 硬门停机**：
   - **重写根目录 `README.md`**（按主流开源桌面软件结构排版，全部内容与真实代码一致，零夸大、零外链 CDN 字体）：
     1. 顶部居中 **`<picture>` 自适应主题 Logo**：`<source media="(prefers-color-scheme: dark)" srcset="docs/design/brand/gridyard-dark.svg">` + 默认 `<img src="docs/design/brand/gridyard-light.svg" alt="GridYard-Next Logo" width="128" height="128">`；
     2. 居中标题 `GridYard-Next` + 一句话简介 + 居中克制徽章行（`License: MIT OR Apache-2.0`、`Platforms: Linux (Pilot) | Windows (Pending) | macOS (1.x)`、`Rust + Tauri 2 + React 19`、`Zero Public Control Plane` 等；**用仓库真实状态，不伪造未接入的 CI 绿徽章或假下载量！**）；
     3. 产品界面/状态概览说明（若暂无合入 Git 的脱敏截图，用清晰的架构图/ASCII 简图或表格，勿引用 `/target/` 下被忽略的路径！）；
     4. **核心特性与安全留域原则**（零公网控制面/STUN/中继/DNS/遥测、TLS 1.3 RFC 7250 RPK、原子无覆盖发布、3 GiB 低内存流式门户、`DEC-016`）；
     5. **连通层级实现现状诚实矩阵**（清晰区分：**已实现** `T0` 双栈直连、`T2` 临时 Peer Relay 宿主、独立 `gridyard-server` 盲中继 MVP、`T4/R3` 物理观测；**待接线/待后续** 客户端自动连 `gridyard-server` 协调目录、`T1 DCUtR` + `quinn` 归 `Phase 2`）；
     6. **快速开始（从 `git clone` 到运行 / 打包）**：精简 5 行命令示例，并链向下方 `docs/guides/` 详解；
     7. **仓库目录结构**（真实对齐当前 7 crate + `apps/{web-ui,desktop-tauri}` + `scripts/` + `tests/e2e-oracle/`）、**文档总导航**、**已知边界与路线图**、**参与贡献与双许可说明**。
   - **新建 `docs/guides/` 三份实战指南（全部命令须对照本机实际工具链/脚本核实可跑）**：
     - `docs/guides/dev-setup.md`：从 `git clone git@github.com:Gsheep0729/GridYard-Next.git`（或 HTTPS）开始，Ubuntu/Debian `apt` 系统依赖（`libwebkit2gtk-4.1-dev` 等）、Rust 工具链（`rustup` + `clippy` + `rustfmt`）、Node.js 22 / npm、`cargo-deny` / `license-checker` 安装、**常规联网构建 vs 仓库隔离离线缓存（`target/phase0/cargo-home`）双路径**、开发运行与测试命令、常见问题排障（如 `noble-updates` 源冲突、`cargo` 不在 PATH、`WEBKIT_DISABLE_DMABUF_RENDERER=1`、`tsc 7.0.2`）；
     - `docs/guides/build-and-packaging.md`：前端构建与 `--sync-portal`/`--check-portal`、品牌 SVG 光栅化（`scripts/render_brand_icons.py`）、统一 SBOM（`scripts/generate_sbom.py`）、Linux 一键打 `.deb`（`scripts/package_linux.sh`）与安装验证（`sudo apt install ./gridyard-desktop_0.1.0_amd64.deb`、核查 `/usr/share/doc/gridyard-desktop/`）、`gridyard-server` 独立打包、以及 Windows/macOS 目标打包步骤与当前待验清单（诚实标注 `NotRun`）；
     - `docs/guides/server-deployment.md`：`gridyard-server` 独立无头部署说明、CLI/JSON 参数（监听端口、TLS/WSS、`require_directory_pop`、限流与配额、`OPEN-03`）、零落盘盲中继原理、systemd 示例、`SIGTERM` 有界停机与常见运维排查。
   - **全栈最终门禁回归**（串行，全部 `exit 0`、**零编译警告**）：
     - 根 7 crate：`fmt --check` / 4× `clippy -D warnings` / `cargo test --workspace --offline`（0 fail / 0 ignored）/ `cargo-deny licenses ok` / `cargo tree` 零 GUI 零 `MPL-2.0`；
     - `apps/web-ui`：`--check-portal` / `typecheck` / `node --test`（含 `panel_fingerprint.test.mjs`）/ `license-checker`（外部 9/9 `MIT`）/ 零代理双浏览器直连门户 E2E（或复用脚本实跑）；
     - `apps/desktop-tauri`：`fmt --check` / `clippy -D warnings`（0 warnings）/ `test` / `release`（0 warnings）/ `cargo-deny`（仅 5 `DEC-014` `MPL-2.0`）/ `scripts/package_linux.sh` 最新 `.deb` 验证；
     - Python 脚本 `py_compile` + `scripts/generate_sbom.py --self-test` + `scripts/render_brand_icons.py --check`；
     - `P0-SETUP` 6/6 基线 SHA-256 零变动、`replace_owned_state_file` 3 处、零新增 `unsafe`、零残留进程、文档内所有相对链接有效性检查（零死链、零指向 `/target/` 的公开文档链接！）。
   - 执行两维度只读审查（安全/边界；架构/规格/文档真实性），收敛至 `0 BLOCKING / 0 未修 MAJOR`；定稿 `docs/handoffs/T-015-handoff.md` 与 `docs/STATUS.md`（仅顶部写入者置`空闲` + §1.3 索引），停手汇报。

---

## 6. 量化验收标准

- `DEC-023` 三项全部闭环：`webui#1/#2/#4/#18` 真接线且 `core_dtos.v1.json` 字节零改动、`proto/control/chat.rs` 三层校验统一、`desktop-tauri` 脱敏 stderr `tracing` 可见且零泄密。
- `scripts/{render_brand_icons.py,generate_sbom.py,build_server_release.sh,package_linux.sh}` 入仓且实际跑通，产出最新 `.deb`（含图标 + SBOM + Notice + Licenses）与 `gridyard-server` release。
- `agent-desktop` 真 `gridyard-desktop` 点击 E2E 有真实 JSON 快照与报告（未暴露项诚实标 `Blocked`/`NotRun`），测后零残留窗口/进程。
- `README.md` 符合主流开源桌面项目规范（顶部自适应明暗 `<picture>` Logo、徽章、诚实连通矩阵、快速开始、目录与文档导航）且 `docs/guides/` 三篇文档齐备、零死链。
- 全栈门禁全部 `exit 0`、**零警告**、`P0-SETUP` 6/6 SHA-256 零变动。

---

## 7. 交接契约

1. `docs/handoffs/T-015-handoff.md`（≤180 行）：四波次矩阵、`DEC-023` 接线与新测试、`scripts/` 实跑结果与新发行物 SHA、`agent-desktop` 实窗 E2E 明细（含诚实 `Blocked`/`NotRun`）、`README.md` / `docs/guides/` 清单与链接核查、全栈门禁退出码、两维度审查结论、剩余外部实机/校园实网与 `Phase 2` 边界。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。


---

## 总架构师验收与归档评语（2026-12-25）

- **验收结论**：`Pass`（`0 BLOCKING`，`0` 编译警告，合并提交 `b90c498`，分支 `feat/t015-dec023-packaging-desktop-e2e-and-docs` → `main`）。
- **独立复验摘要**：只读禁区 `READONLY_CLEAN`、`P0-SETUP` 6/6 SHA-256 `mismatch=0`、`replace_owned_state_file()` 严格保持 3 处生产调用点、`ZERO_ADDED_UNSAFE`、`ZERO_STRAY`、`130G` 可用；重跑 `scripts/generate_sbom.py --self-test`（`5/5 OK`）、`scripts/render_brand_icons.py --check`（`Pass`，5 图标 `0o644`）、`build.mjs --check-portal`（字节级零漂移）、`node --test`（`41/41`, `169.74 ms`）；核验 `03-root-test.log` `suites=72 raw_passed=573 failed=0 ignored=0`（去重 `571`）、`w4-fix/*.log` 均 `0` 警告、磁盘 `target/dist/linux/*` SHA-256 与交接完全一致（`.deb` `2018e35a...fc`、`gridyard-server` `1468db2d...23`、`sbom.json` `d5e65c5e...91`）；`README.md` + `docs/guides/*.md` `DEAD_LINKS=[]`；核验 `agent-desktop-e2e.json`（诚实记录 `agent-desktop 1.3.1` 在 WebKitGTK/dbusmenu 的限制，直连 `AT-SPI` + `gdbus` 跑通最终 `.deb` 6 标签/动效/HTTP 弹窗焦点与 `Esc`/托盘菜单/单实例/`SIGTERM`）。
- **转交 `T-016`**：制备 `.ico`/`.icns`、跨平台 `generate_sbom.py`、`scripts/package_windows.ps1`、`scripts/package_macos.sh` 与 GitHub Actions 三端原生 CI/Release 矩阵（Linux 不直接硬交叉打 Win/macOS 安装包）。
