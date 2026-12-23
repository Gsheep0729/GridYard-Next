# T-012 交接（终稿）— 全栈主干五波次收官（`1-α` 加固 + `WP-08` 前端 + `WP-09` Tauri Linux + `WP-07` `gridyard-server`）

- **任务卡**：`docs/tasks/active/T-012-full-stack-hardening-webui-tauri-and-server.md`（只读，正文零改动）
- **分支 / 基线**：`feat/t012-hardening-webui-tauri-and-server`（自 `main @ 466a80e` 新建）；**严禁并保持零 `commit / push / merge`**，`main` 未改动；`git status --short` 严格位于 §4 白名单内（§3/§2/`AGENTS.md`/`docs/{decisions,adr,specs,phase0,reviews,tasks}/`/`tests/e2e-oracle/`/`THIRD_PARTY_NOTICES.md`/根 `deny.toml` 零改动）。
- **受测平台**：`linux/x86_64`（`DISPLAY=:0`）；`rustc/cargo 1.100.1`、`node v22.18.0`、`npm 10.9.3`、`Chrome 142.0.7444.175`、`Firefox 143.0.3`；磁盘可用 `143 GiB`。
- **隔离构建目录**：Rust 核心 `CARGO_TARGET_DIR=target/p1`，Tauri 壳 `target/p1-tauri`，离线缓存 `target/phase0/cargo-home` / `target/phase0/npm-cache`；原始证据 `target/p1-meta/t012/`（gitignored）。

## 1. 五波次矩阵（诚实五态：`Pass / Pivot / Fail / Blocked / NotRun`）

| 波次 | 范围 | 状态 | 证据 / 备注 |
| :--- | :--- | :--- | :--- |
| Wave 1 | `1-α` 加固 + npm 解锁 + `tsc` 兼容核验 | `Pass` | `trust.rs` Unix `O_NOFOLLOW\|O_NONBLOCK` + 常规文件 + `0o7177→0o600` 收紧（补 `0644`/symlink 测）；`link.rs`/`session.rs`/`node.rs`/`framing.rs` 有界优雅 flush/`poll_close` 回归；`proto/src/lib.rs:3`→`v1.1`；`oracle4_restart.rs` 3 进程重启测试；`apps/web-ui` 装入白名单 9 包全 `MIT`；离线 `tsc 7.0.2` 与 `react@19.3.1`/`zod@4.6.7`/`zod/mini` 兼容（`exit 0`，零额外安装 `typescript`）。 |
| Wave 2 | `WP-08` `apps/web-ui`（桌面 React 19 + 手机零框架门户 + `esbuild`） | `Pass` | `shared/` 相对导入 `docs/design/tokens.generated.ts`、`build.mjs` 拼接 `tokens.css`（零副本漂移，`sync_design_tokens.py --check` `Pass`）；`error_catalog.ts` 对齐 53 规范码 + 15 别名且全置 `frozen-v1.1`；退役 `ipc_schemas.ts` 改用 `zod@4`/`zod/mini` 双向校验 `core_dtos.v1.json`；`desktop/` 6 视图 + 12 选 10 + 4 重 IME + `DEC-016` 禁聊保草稿 + 红字 `alertdialog` + R3 事实/未知分离；`portal/` 修复 `panel.js` 子协议尾点/HTTP 空指针/刷新丢核验态，`dist/{desktop,portal}` 构建完成、`node --test` `24/24` 全绿。 |
| Wave 3 | `WP-09` `apps/desktop-tauri`（独立 Cargo/Lock/Deny + `.deb` + X11 烟测） | `Pass` | 独立 `[workspace]` 隔离 `tauri/wry/MPL-2.0`；`deny.toml` 仅放行 5 个 `DEC-014` `MPL-2.0` crate（`licenses ok`）；`release` + `.deb`（`6.45 MiB`，`ldd` 127 项零缺失，SHA 一致）；X11 烟测 `Pass`（冷启 `201ms`、`Pss 150.87 MiB`、二开退出 `0`、`SIGTERM` 退出 `0` 零残留）。 |
| Wave 4 | `WP-07` `crates/gridyard-server`（无头校内协调/盲中继 MVP） | `Pass` | 合入根 workspace（零 GUI / 零 `MPL-2.0` / 零新依赖）；与 `gridyard-net` 票据 HMAC 字节级兼容、分区隔离、双角色一次性票据、零落盘 E2E 密文盲转发、可选 WS/WSS（`tokio-tungstenite`）、`OPEN-03` JSON+CLI 参数化、有界 `SIGTERM` 排空；`10/10` 测全绿。 |
| Wave 5 | 全栈回归、双浏览器真实联调、SBOM 草稿与两维度只读审查 | `Pass` | 根 7 crate 全门禁 `exit 0`（去重 **`537 passed / 0 failed / 0 ignored`**）；Chrome 142 + Firefox 143 联调真实 `gridyard-web-portal` 全项 `Pass`；SBOM 草稿已导出；`P0-SETUP` 6/6 基线 SHA 零变动；审查 `0 BLOCKING`，全部 `MAJOR` 与易修 `MINOR` 修复复验通过。 |

## 2. 各层门禁、测试计数与关键指标

| 层 / 检查 | 命令或工件 | 结果 / 退出码 | 日志 / 指标 |
| :--- | :--- | :--- | :--- |
| 根 7 crate 格式/Clippy | `cargo fmt --all -- --check` / `clippy --workspace --all-targets --offline -- -D warnings` + `fs-atomic`/`net` `audit-guard` + `web-portal` `test-util` | `exit 0` | `target/p1-meta/t012/w5/01-fmt.log`、`02-clippy-ws.log`、`03a/b/c-*.log`、`fix-rust-clippy.log` |
| 根 7 crate 单元测试与 E2E | `cargo test --workspace --offline`（复验 `storage`+`server` `85/85`） | `exit 0`（去重 **537/0/0**） | `core` 91（86+4+1 三进程重启）、`fs-atomic` 58、`net` 87（+1 flush 回归）、`proto` 98、`server` 10（3+7）、`storage` 75（+2 `0644`/symlink）、`web-portal` 118（64+52+1+1 doc）；注：原始日志 `539` 行含 `oracle4_restart` 两子进程 `--nocapture` 打印 |
| 根许可与零 GUI | `cargo-deny --locked --offline check licenses` / `cargo tree --offline -e features --workspace` | `exit 0` | `licenses ok`；零 `tauri/wry/tao/webkit2gtk/quinn/mdns-sd/keyring/spake2/tracing-subscriber` |
| 边界 grep | `unsafe` / `fs::rename` / `replace_owned_state_file` / `#[ignore]` | `Pass` | 零新 `unsafe`（仅 `fs-atomic`）；生产 `fs::rename` 仅 `fs-atomic/src/lib.rs:706`；`replace_owned_state_file` 仅既定 3 处（`trust.rs:540`/`auth.rs:675`/`compat_journal.rs:209`）；零 `#[ignore]` |
| `apps/web-ui` 构建/测试/许可 | `typecheck.mjs` / `build.mjs` / `node --test tests/*.test.mjs` / `license-checker` | `exit 0` | `tsc 7.0.2` strict 零报错；`24/24`（`5` suites）全绿；9 个 npm 包全 `MIT`（`target/p1-meta/t012/w5/npm-licenses.json`）；产物 `dist/desktop/`（`app.js` 827K / `styles.css` 57K / `index.html` 722B）、`dist/portal/`（`index.html` 62K 内联 CSS / `panel.js` 109K / `styles.css` 48K） |
| `apps/desktop-tauri` | `fmt` / `clippy -D warnings` / `release --offline` / `cargo-deny` | `exit 0` | `licenses ok`（仅 5 个 `DEC-014` `MPL-2.0` 例外）；`fix-tauri-clippy.log` / `fix-tauri-release.log` |
| Linux `.deb` 包 | `target/p1-meta/t012/w3/gridyard-desktop_0.1.0_amd64.deb` | `Pass` | `6,761,824 B`（`6.45 MiB`），SHA `4f02824e...c8f98`，二进制 `50a78915...fc35` 提取一致，`ldd` `127` 库零缺失（`deb-report.json`） |
| X11 实机烟测（`DISPLAY=:0`） | `target/p1-meta/t012/w3/smoke-report-final.json` | `Pass` | 禁 DMABUF + `solid`；`activate.sock`（`0o600`）就绪 `201.02 ms`；3 进程 `Pss 150.871 MiB` / `Rss 469.109 MiB`；二开 `35.97 ms` 退出 `0`；`SIGTERM` `31.42 ms` 退出 `0`，子进程 `81.73 ms` 全回收，socket 已删，`ZERO_STRAY_PROCS` |
| 双浏览器真实门户联调 | `node target/p1-meta/t012/w5/browser_e2e.mjs`（经本地 TLS 透明代理把 `dist/portal/` 接至真实 `gridyard-web-portal`） | `Pass` | **Chrome 142 & Firefox 143 均 6/6 `Pass`**：指纹首屏/零“安全”/错配禁用、正确核验+PIN→`已核验`+`实时通道已连接`、`512 KiB` 流式上传 `scaleX(1)`+磁盘 SHA 一致、`8 MiB` 中途取消零 `.part` 残留、HTTP 兼容档红/琥珀警示条倒计时（`9:56`/`9:55`）、401→423 60s 锁跨刷新保留（`1:00`）；日志 `browser-e2e-final.log` |
| `P0-SETUP` 基线 & SBOM | Python 校验 `BASELINES` / `target/p1-meta/t012/sbom.json` | `Pass` | `checked=6 mismatch=0 []`；SBOM 含根 164 包（外 157）、Tauri 460 包（外 453）、npm 非可选 8 包 |

## 3. `npm` 与 `tsc 7.0.2` 兼容性实测结论

- 白名单装入 `react@19.3.1`、`react-dom@19.3.1`、`zod@4.6.7`、`@types/react@19.3.4`、`@types/react-dom@19.3.0`、`esbuild@0.25.12`（及传递依赖 `csstype@3.2.4`、`scheduler@0.28.0`、`@esbuild/linux-x64@0.25.12`），`license-checker` 全部 `MIT`（`unapproved=0`）。
- 实测仓库离线 `tsc 7.0.2` 在 `strict: true` + `noUncheckedIndexedAccess: true` + `skipLibCheck: false` + `verbatimModuleSyntax: true` 下与 `react@19` / `@types/react@19` / `zod@4` / `zod/mini` **完全兼容（`exit 0`）**；仅需注意 `tsc 7.0.2` 已移除 `baseUrl`（项目 `tsconfig.json` 未使用 `baseUrl`）。

## 4. 两维度只读审查结论与修复收敛

- **安全/权限/边界审查**（首轮 `0 BLOCKING / 4 MAJOR / 5 MINOR`）：已修 `trust.rs`（补 `O_NONBLOCK` 防 FIFO 阻塞、未列 Unix 目标 fail-closed、`0o7177` 清除特殊位）、`server/relay.rs`（`ActorCmd::Done` 改为有界 `send` 防 `max_pairs > 128` 泄漏槽位；瞬时 `accept` 错误退避重试不退出循环）、`server/directory.rs`（`partition_rates`/`peer_rates` 设硬上限防随机键内存膨胀）、`server/ws.rs`（写出按 `MAX_WS_FRAME_BYTES` 分片）、`single_instance.rs`（`0600` 失败 fail-closed、`500ms` 读超时）、`main.rs` 修正文档表述；`directory.rs` 单节点持证签名（PoP）按 Phase 1.5 可信局域网 MVP 边界明文记入代码注释（内层 E2E TLS 1.3 RPK 仍防解密与身份伪造）。
- **架构/规格/UI-动效审查**（首轮 `0 BLOCKING / 3 MAJOR / 7 MINOR`）：已修 `server/relay.rs`、`error_catalog.ts`（头部与全部 53 码统一更新为 `frozen-v1.1`、清除陈旧 `ipc_schemas.ts` 注释）、`schemas_mini.ts`（原生接纳 `"http"`）、`server/config.rs`（`to_ipv4_mapped()`）、`schemas.ts`（简化 `U64_MAX`）、`SettingsView`（诚实标注「兼容发布模式」待 `CoreCommand` 接线）；CSS 红线与 6 视图/`DEC-016`/IME/`alertdialog`/R3 全项 `Pass`。
- **已知残留（非阻断，留后续卡）**：`gridyard-web-portal/src/pages.rs` 仍通过 `include_str!` 内嵌旧 `panel.js`/`index.html`（含子协议尾点 bug、`mode: "http"` 与 HTTP 分支缺 `id="compat-bar"`），待总架构师同步替换嵌入 `dist/portal/`；`error_catalog.ts` 含 17 处 `"安全"`（`esbuild` 转义为 `\u5b89\u5168`，门户运行期已 `scrubCopy` 拦截零渲染）；`HistoryHandle` 为 `!Clone` 且无导出命令，故桌面 `export_backup_summary` 当前返回进程期观测计数；`pick_files`/`pick_directory` 为占位（走原生拖放）；`desktop-tauri` 尚未附加显式 `on_navigation` 白名单。

## 5. 待总架构师同步清单（`ADR-001` / `THIRD_PARTY_NOTICES.md` / 核心接口）

1. **`ADR-001` 建议增补**：登记 `apps/desktop-tauri/src-tauri` 独立 `[workspace]` + `Cargo.lock` + `deny.toml` 隔离形态；登记 `activate.sock`（`0600`）单实例唤起通道；登记 `CoreCommand::SetCompatPublishMode` / `ExportBackupSummary` 与 `gridyard-web-portal` 切换嵌入 `apps/web-ui/dist/portal/` 及统一 `boot.mode` 为 `"http_compat"` 的微调项；登记 `gridyard-server` MVP 目录鉴权（Phase 1.5 可选升级为节点公钥 PoP）。
2. **`THIRD_PARTY_NOTICES.md` 建议增补**：登记 `apps/web-ui` 新增 9 个 `MIT` npm 依赖（React 19.3.1 / React-DOM 19.3.1 / Zod 4.6.7 / esbuild 0.25.12 / `@types/react*` / `csstype` / `scheduler` / `@esbuild/linux-x64`）与 `apps/desktop-tauri/src-tauri` 独立锁文件（453 个外部 crate，仅 `DEC-014` 批准的 5 个 `MPL-2.0` 例外：`cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`）；完整草稿见 `target/p1-meta/t012/sbom.json`。

## 6. 诚实未覆盖项（`Blocked / NotRun / Deferred`）

- **外部实机/实网门禁（`Blocked` / `NotRun`）**：`P0-B2` Windows 实机、`P0-B3` macOS（归 `1.x`）、`P0-B4` iOS Safari 真机、`P0-A` 校园实网 `NET-01..06`、`P0-B1` 余项（Wayland/KDE/Dolphin/干净机与桌面壳人工视觉/IME 手感验收）。
- **本机未覆盖运行项**：`apps/desktop-tauri` WebKitGTK 真窗口内各交互流（仅完成冷启/RSS/二开/`SIGTERM` 烟测，未注入真实跨机配对/文件拖放与 Wayland/fcitx5 IME 实敲）；`gridyard-web-portal` 本仓源码未替换内置 `panel.js`（双浏览器联调经临时本地代理加载 `dist/portal/`）。
- **后续阶段（`Deferred`）**：独立全仓总审计 #1（顺延至 `GA` 前）、`Phase 2` 的 `T1 DCUtR` / `quinn` / `mdns-sd` / `keyring` / `spake2`、以及 `OPEN-03` 实网参数最终锁定。
