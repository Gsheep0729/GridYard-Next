# 任务卡 T-012（全栈收官长任务 · 按路线图推进至 Linux 可运行完整产品）：`1-α` 加固 + `WP-08` React 19/门户前端 + `WP-09` Tauri 2 桌面壳（Linux `.deb`）+ `WP-07` `gridyard-server`

- **任务编号**：`T-012`（**全栈主干一次贯通长任务**，逐波落盘检查点防额度/会话中断）
- **签发日期**：`2026-12-23`
- **基准分支**：`main`（`9c0b93c`）
- **目标特性分支**：`feat/t012-hardening-webui-tauri-and-server`
- **对应交接路径**：`docs/handoffs/T-012-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：在负责人授权提前启动 `Phase 1-β`（Linux 端先行）与 `Phase 1.5`（`gridyard-server` 代码预置）的前提下，按研发路线图 **5 波次一次性打通全部可在 Linux 完成的产品主干**：
  1. **Wave 1 — `Phase 1-α` 已知遗留加固 + `WP-08` npm 依赖解锁与 `tsc` 兼容性实测**；
  2. **Wave 2 — `WP-08` `apps/web-ui`**：桌面端 **`React 19 + zod (v4) + tokens.css`（不引 Tailwind）+ `esbuild`** + 手机门户端 **零框架严格 TS + `zod/mini` + `esbuild`** + `error_catalog.ts` / `core_dtos.v1.json` 双向契约测试；
  3. **Wave 3 — `WP-09` `apps/desktop-tauri`**：独立 Tauri 2 桌面壳（**独立 `Cargo.toml`/`Cargo.lock`/`deny.toml`**，绝不把 `tauri`/`wry`/`MPL-2.0` 渗入根核心 workspace！），接线 `CoreRuntime`、单实例唤起、托盘、拖放、Linux 默认 `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `solid` 材质、四阶段停机与 `.deb` 打包；
  4. **Wave 4 — `WP-07` `crates/gridyard-server`**：独立无头校内协调与中继服务 MVP（配置化端口/目录分区/双角色一次性票据/零落盘 E2E TLS 密文透传/配额限流/有界停机；`OPEN-03` 参数全可配置）；
  5. **Wave 5 — 全栈回归、真实浏览器/门户端到端联调、SBOM 汇总与两维度只读审查 → 硬门停机**。
- **诚实边界（本卡绝不伪装已完成）**：以下依赖外部实机/校园网或属 `Phase 2` 的事项须在交接单诚实标 `Blocked` / `NotRun` / `Deferred`——`P0-B2` Windows 实机、`P0-B3` macOS（1.x）、`P0-B4` iOS Safari 真机、`P0-A` 校园实网 `NET-01..06`、`P0-B1` 余项（Wayland/KDE/Dolphin/干净机）、以及 `Phase 2` 的 `T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`。

---

## 2. 分支、授权联网边界、架构铁律与编排自由度

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t012-hardening-webui-tauri-and-server`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**，严禁修改 `docs/tasks/` 正文。
2. **编排与子智能体无硬限制**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前 harness 自由采用“主控 + 子智能体”并行或按序推进；仅守住“同一文件/目录同一时刻单写入者”与“直接核查磁盘实证和退出码”。
3. **联网授权（仅限白名单 npm 包！）**：
   - Rust 侧 **100% 离线**（`CARGO_HOME=$PWD/target/phase0/cargo-home`、`CARGO_TARGET_DIR=$PWD/target/p1`，已实核 `tauri 2.13.1`/`wry 0.58.2`/`tray-icon 0.27.0`/`libappindicator 0.10.0`/`webkit2gtk 3.1.0`/`tokio-tungstenite 0.28.0` 及系统 dev 库 `webkit2gtk-4.1 2.52.6` / `gtk+-3.0 3.24.41` / `ayatana-appindicator3-0.1 0.5.90` **全部已就绪**）；
   - **仅授权为 `apps/web-ui/` 联网安装**（缓存强制指向 `npm_config_cache=$PWD/target/phase0/npm-cache`，不得污染全局 npm）：`react@19`、`react-dom@19`、`@types/react`、`@types/react-dom`、`zod@4`、`esbuild`；仅当实测现有离线 `tsc 7.0.2` 与 `zod@4`/`@types/react` 不兼容时，方允许额外在 `apps/web-ui` 装入兼容版 `typescript` 并在交接单记录实证！安装后必须立刻生成 `apps/web-ui/package-lock.json` 并跑 `target/phase0/tools/bin/license-checker`（`unapproved=0`）；**严禁安装 Tailwind、Vite、TanStack、UI 组件库或 CDN 字体**；若当前环境禁网则诚实记 `Blocked` 并完成 Wave 1/4（纯 Rust）。
4. **核心 workspace 与桌面壳隔离铁律（`AGENTS.md` §2.1 + `DEC-014`）**：
   - 根 `Cargo.toml` 仅允许纯无 UI crate（新增 `crates/gridyard-server` 可放入根 workspace，严守零 GUI 与零 `MPL-2.0`！）；
   - **`apps/desktop-tauri/src-tauri/` 必须使用独立 `Cargo.toml` / `Cargo.lock` / `deny.toml`**（通过 path 依赖 `crates/gridyard-core` 等），其 `deny.toml` 仅以 `[[licenses.exceptions]]` 显式放行 `DEC-014` 批准的 5 个未修改上游 `MPL-2.0` crate（`cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`），确保根核心 workspace 的 `cargo tree` 永远零 `tauri`/`wry`/`MPL-2.0`！
   - 全部新增业务 Rust crate/模块声明 `#![forbid(unsafe_code)]`，遵守 `unwrap_used`/`expect_used`/`panic`/`undocumented_unsafe_blocks`/`disallowed_methods`；`replace_owned_state_file()` 严禁新增未获批调用点；`web-portal/tls-key.pem` 保持独占一次创建不走替换。
5. **只读保护与检查点**：
   - **严禁修改** `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、`deny.toml`（根）、旧仓（需更新的 `ADR-001` / `THIRD_PARTY_NOTICES.md` 增量统一写成建议附录放进 `T-012-handoff.md`，由总架构师查收同步，确保 `P0-SETUP` 6/6 SHA-256 零变动！）。
   - 每波收口立即更新 `docs/handoffs/T-012-handoff.md` 检查点，防中断丢进度；磁盘可用 `< 10 GiB` 停建报警。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)（最新阶段、门禁与基线指纹）
2. [docs/handoffs/T-011-handoff.md](../../handoffs/T-011-handoff.md)（`Phase 1-α` 实况与 §5 残留问题）
3. [docs/specs/04-web-portal-security-and-phase1-cards.md](../../specs/04-web-portal-security-and-phase1-cards.md)（`WP-07`–`WP-09` 与前端/IPC 契约）
4. [docs/design/README.md](../../design/README.md)（Apple 级 Token、三级材质、动效红线与 6 大视图规范）
5. [crates/gridyard-core/tests/fixtures/core_dtos.v1.json](../../../crates/gridyard-core/tests/fixtures/core_dtos.v1.json) & [crates/gridyard-proto/tests/fixtures/error_codes.v1.json](../../../crates/gridyard-proto/tests/fixtures/error_codes.v1.json)

---

## 4. 允许修改白名单

- `crates/gridyard-storage/src/trust.rs`（及对应测试：仅修加载 `trust_pins.json` 的 Unix `0600` 核验/收紧与 `O_NOFOLLOW`）
- `crates/gridyard-net/src/link.rs`（及必要连接/测试：仅修 `send_confirmed` 与 `DisconnectPeer` 的有界优雅 flush/close 时序）
- `crates/gridyard-proto/src/lib.rs`（仅第 3 行注释 `v1.0`→`v1.1`）
- `crates/gridyard-core/tests/`（新增 `Oracle #4` 跨进程重启从磁盘重建接收端 `saved` 集合测试，严禁削弱既有 4 项 `core_e2e`！）
- 根 `Cargo.toml` / `Cargo.lock`（仅新增 `crates/gridyard-server` 成员及已缓存依赖，严禁改动 `ring`/`windows-sys`/`rusqlite` 钉死版本与 lint！）
- `crates/gridyard-server/`（Wave 4 新建）
- `apps/web-ui/`（Wave 1–2 新建）
- `apps/desktop-tauri/`（Wave 3 新建，独立 Cargo package/lock/deny）
- `docs/handoffs/T-012-handoff.md`（新建，≤180 行）
- `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）

---

## 5. 五波次实施清单

1. **Wave 1 — `1-α` 终局加固 + `WP-08` npm 解锁与 `tsc` 核验**：
   - 修复 `trust.rs:368-393`（Unix 打开加 `O_NOFOLLOW`、检测权限过宽则收紧 `0600` 或 fail-closed，补 `0644` 与符号链接负向测试）；
   - 修复 `link.rs:76-95`（`DisconnectPeer` 有界优雅 flush/close，保证已确认帧优先写出而不致无界阻塞，补回归测试）；顺手更正 `gridyard-proto/src/lib.rs:3`；
   - 补 `Oracle #4` 跨进程重启接收端 `saved` 恢复集成测试（`crates/gridyard-core/tests/`）；
   - 隔离安装 `apps/web-ui` 白名单 npm 依赖 → 实测 `tsc 7.0.2` 与 `zod@4`/`@types/react` 兼容性（必要时仅在 `apps/web-ui` 装兼容 `typescript` 并留证）→ `license-checker` 零未批许可；
   - 复跑 core 6 crate `fmt`/`clippy`/`test` 通过并写入 Wave 1 检查点。
2. **Wave 2 — `WP-08` `apps/web-ui`（桌面 React 19 + 手机零框架门户 + `esbuild`）**：
   - 迁入 `docs/design/tokens.css` 与 `tokens.generated.ts` 至 `apps/web-ui/shared/`（相对路径导入，零副本漂移校验）；迁入 `error_catalog.ts` 并与 `error_codes.v1.json` 双向校验；**退役 `ipc_schemas.ts`**（25 项测试转为 `zod@4` / `zod/mini` 契约 fixture，并与 `core_dtos.v1.json` 双向校验，`u64` 全为十进制字符串）；
   - **桌面端 `apps/web-ui/desktop/`（`React 19 + zod v4 + tokens.css + esbuild`）**：6 大视图（Peers 发现/SAS 6 位配对/4 态指纹、`Transfers` 12 选 10 折叠/4 阶段 ACK/部分失败保留、`Chat` `DEC-016` 禁聊保草稿 + 4 重 IME 守卫、`Portal` `16+16`+64-hex/PIN 锁事件+一键换 PIN/端口/`lockedUntil` 60s 倒计时/10 min HTTP 红字 `alertdialog`、`Backup` 零秘密/封闭偏好、`Settings` `glass|balanced|solid`+默认禁 DMABUF `solid`+兼容发布模式警告+R3 事实/未知双区）；零裸色值、零外链、仅合成层动画（hover 允 `color`/`background-color`）、`[hidden] { display: none; }`、无 `@starting-style { opacity: 0 }`；
   - **手机门户 `apps/web-ui/portal/`（零框架严格 TS + `zod/mini` + `esbuild`）**：修正原 `panel.js` 事件分支偏差、`≥44×44px` 触控热区、顶部诚实声明“本地桌面端即本次互传终点”、`16+16` 分级指纹 + 64-hex + 「加密·未核验」徽章（不一致禁 PIN/上传）、6 位 PIN 分格 + `423` 60s 锁跨刷新保留、流式上传进度（`scaleX`）+ 断流清理横幅、10 min HTTP 警示条；
   - 编写 `build` 脚本（`esbuild` 输出 `apps/web-ui/dist/{desktop,portal}/`）、`tsc --noEmit` 与 `node --test` 全量契约/组件测试；写入 Wave 2 检查点。
3. **Wave 3 — `WP-09` `apps/desktop-tauri`（独立 Tauri 2 壳 + Linux `.deb`）**：
   - 建立 `apps/desktop-tauri/src-tauri/`（独立 `Cargo.toml`/`Cargo.lock`/`deny.toml`、`#![forbid(unsafe_code)]`、最小 `capabilities/default.json`、`tauri.conf.json` 内嵌 `apps/web-ui/dist/desktop` 与 `portal` 静态资产）；
   - 实现极薄 IPC 适配层（零业务逻辑）：`CoreRuntime` 托管 + OS 单实例锁（二开唤起主窗）+ Typed Command/Event 桥接（全部 `u64` 十进制字符串）+ `tray-icon`/`libappindicator` 托盘（无扩展优雅降级）+ 原生拖放路径（禁 WebView 跳转）+ Linux 默认 `WEBKIT_DISABLE_DMABUF_RENDERER=1` & `data-material="solid"` + 四阶段优雅退出；
   - 离线 `cargo build --release --offline`、`cargo-deny check licenses`（核实仅 5 个 `DEC-014` `MPL-2.0`）、组装 `.deb` 并执行 `ldd` 闭包核查；若环境有 X11/Xvfb 执行冷启与 RSS/Pss 烟测（否则诚实记 `Blocked`）；写入 Wave 3 检查点。
4. **Wave 4 — `WP-07` `crates/gridyard-server`（独立无头校内协调/中继 MVP）**：
   - 放入根 workspace 独立二进制/库 crate（`#![forbid(unsafe_code)]`，零 GUI、零 `MPL-2.0`、零公网地址）；
   - 实现配置化监听（默认端口参数化，支持 `443`）、分区目录注册、双角色一次性原子票据（防过期/错角色/重放）、**纯密文透传零落盘**、连接/带宽配额限流与 TTL 驱逐、有界 `SIGTERM` 排空（可选 `WSS 443` 仅在现有已缓存 `tokio-tungstenite` 下简洁支持，严禁拉新包）；
   - 编写集成测试（多进程/回环中继、票据拒收、1-bit 篡改、零落盘、优雅停机）；写入 Wave 4 检查点。
5. **Wave 5 — 全栈回归、真实双浏览器联调、SBOM 汇总与两维度只读审查 → 硬门停机**：
   - 串行跑通：① 根 workspace `fmt` / `clippy -D warnings` / `audit-guard` & `test-util` clippy / `cargo test --workspace --offline`（含新增 `server` 与加固回归，0 fail / 0 ignored）/ `cargo-deny licenses ok` / `cargo tree` 零 GUI 与零禁入 crate；② `apps/web-ui` `tsc --noEmit` / `esbuild` / `node --test` / `license-checker` / 零外链与合成层静态扫描 / **headless Chrome 142 + Firefox 143 联调真实 `gridyard-web-portal` 服务的构建后门户页面**（指纹、401→423 60s 锁、上传、断流清理、HTTP 红字 10m）；③ `apps/desktop-tauri` `fmt` / `clippy -D warnings` / `release` / `cargo-deny` / `.deb` 核验 / 烟测（如可用）；④ 导出统一 SBOM 草稿至 `target/p1-meta/t012/sbom.json`（gitignored）并在交接单附 `THIRD_PARTY_NOTICES.md` 与 `ADR-001` 待同步清单；⑤ `P0-SETUP` 6/6 基线 SHA-256 核查零变动；
   - 执行两维度只读审查（安全/权限/边界；架构/规格/UI-动效红线），收敛至 `0 BLOCKING / 0 未修 MAJOR`；定稿 `docs/handoffs/T-012-handoff.md` 与 `docs/STATUS.md`（仅顶部写入者置`空闲` + §1.3 索引），停手汇报。

---

## 6. 量化验收标准与诚实五态

- 核心 workspace（7 crate 含 `gridyard-server`）：`fmt`/`clippy`/`test`/`cargo-deny`/`zero GUI` 全 `exit 0`；`trust.rs` `0600`+`O_NOFOLLOW`、`link.rs` flush 回归与 `Oracle #4` 跨进程重启测试全过。
- `apps/web-ui`：`tsc --noEmit` 严格零 `any`、`esbuild` 双端产物零外链、`node --test` 全绿、`license-checker` `unapproved=0`、Chrome 142 + Firefox 143 真实联调 `gridyard-web-portal` 通过。
- `apps/desktop-tauri`：离线 `release` + `.deb` + `cargo-deny`（仅 5 `DEC-014` `MPL-2.0`）+ `ldd` 通过；若缺 X11/Xvfb 烟测诚实记 `Blocked`。
- 6/6 `P0-SETUP` 基线 SHA-256 零变动；零残留后台进程；`git diff` 严格在白名单内；诚实列出全部未覆盖项（Windows/macOS/iOS/校园实网/`Phase 2`）。

---

## 7. 交接契约

1. `docs/handoffs/T-012-handoff.md`（≤180 行）：五波次矩阵、各层测试/门禁退出码、npm 与 `tsc 7.0.2` 兼容性结论、`.deb` 大小/路径/`ldd`/烟测指标、双浏览器联调摘要、待总架构师同步的 `ADR-001` 与 `THIRD_PARTY_NOTICES.md` 增量清单、两维度审查结论、诚实未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。


---

## 总架构师验收与归档评语（2026-12-23）

- **验收结论**：`Pass`（`0 BLOCKING`，合并提交 `10e1941`，分支 `feat/t012-hardening-webui-tauri-and-server` → `main`）。
- **独立复验摘要**：只读禁区零改动、`P0-SETUP` 6/6 SHA-256 一致、零残留后台进程、`trust.rs` `O_NOFOLLOW|O_NONBLOCK` 常量与 `replace_owned_state_file()` 3 处合法调用点核实无误、`apps/web-ui` `node --test 24/24` 独立复跑通过、9 个 npm 包全 `MIT`；原始 `04-test-ws.log` 重算 `suites=69 passed=539 failed=0 ignored=0`（去重 `537`），`deb-report.json`（`6,761,824 B`，`ldd 127` 零缺失）、`smoke-report-final.json`（`201.02 ms`、`Pss 150.871 MiB`、`SIGTERM 31.42 ms`）、`browser-e2e-report.json`（Chrome 142 & Firefox 143 全过）核查通过。
- **治理同步**：`ADR-001` 升至 v1.5，`THIRD_PARTY_NOTICES.md` 升至 v1.4，`P0-SETUP.py` `BASELINES` 已同步。
- **遗留转交 `T-013`**：`gridyard-web-portal` 真嵌入 `apps/web-ui/portal/` 与 `boot.mode = "http_compat"`、`CoreCommand` 真接线（`SetCompatPublishMode` / `ExportBackupSummary`）、`error_catalog.ts` 清理 17 处 `"安全"`、`tasks.rs:76` 补 `#[cfg(any(test, feature = "audit-guard"))]` 消警、`single_instance.rs` `activate.sock` 迁入 `0o700` 子目录与取消令牌、`on_navigation` 白名单。
