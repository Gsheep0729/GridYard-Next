# Phase 1 离线就绪与依赖缺口盘点报告（T-008 Wave 3）

> **诚实声明**：本报告基于纯只读本地磁盘扫描与只读 `--version` 探测生成；**未联网下载任何包、未执行 `cargo`/`npm` 安装或构建、未修改任何 `Cargo.toml`/`Cargo.lock`/`package.json`、未解锁 Phase 1（`docs/specs/`、`crates/`、`apps/` 仍保持锁定）**。当前结论：**`readyForPhase1Offline: false`**（阻断项：`clippy`、`rustfmt`、`rusqlite`、`libsqlite3-sys`）。

- **盘点时间（UTC）**：`2026-12-19T04:20:53Z`
- **平台 / Python**：`linux/x86_64 (6.14.0-36-generic)` / Python `3.12.3`
- **执行命令**：`python3 -I docs/phase0/workspace/checks/check_phase1_offline_readiness.py --root "$PWD" --output-json target/phase0/t008-runs/phase1-readiness.json --json`（`exit 0`；`--self-test` `18/18 Pass`）
- **完整 JSON 产物**：`target/phase0/t008-runs/phase1-readiness.json`（分支 `feat/t008-desktop-preview-ipc-schemas-and-readiness`）

## 1. 离线工具链现状表

| 工具 / 组件 | 所在位置与实测状态 | 版本 / 备注 | Phase 1 判定 |
| :--- | :--- | :--- | :--- |
| `rustc` / `cargo` / `rustdoc` | `~/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/`（共 6 文件，含 `rust-gdb*`/`rust-lldb`） | `rustc 1.100.1 (2026-11-25)` / `cargo 1.100.1 (2026-11-05)` | 就绪 |
| `rustup` 已装组件 | `rustup component list --installed` | 仅 `cargo`、`rust-std`、`rustc`（x86_64-unknown-linux-gnu） | 缺 lint/fmt |
| `cargo-clippy` / `clippy-driver` | 工具链 `bin/` **缺失**；`~/.cargo/bin/` 仅 `rustup` 代理软链 | 实测 `exit 1`（`is not installed for the toolchain`） | **P0 缺口** |
| `cargo-fmt` / `rustfmt` | 工具链 `bin/` **缺失**；`~/.cargo/bin/` 仅 `rustup` 代理软链 | 实测 `exit 1`（`is not installed for the toolchain`） | **P0 缺口** |
| `rust-analyzer` | 工具链 `bin/` **缺失**；`~/.cargo/bin/` 仅 `rustup` 代理软链 | 实测 `exit 1`（`Unknown binary 'rust-analyzer'`） | P2 开发体验 |
| `cargo-deny` | `target/phase0/tools/bin/cargo-deny`（8,955,520 B）；注：`tool-installs/cargo-deny/` 为空目录 | `cargo-deny 0.22.3`（`exit 0`） | 就绪 |
| `node` / `npm` | `~/.nvm/versions/node/v22.18.0/bin/`（含 `corepack`/`npx`） | `node v22.18.0` / `npm 10.9.3`（原生 `node --test` 可用） | 就绪 |
| `typescript` (`tsc`) | `target/phase0/tool-installs/typescript/node_modules/.bin/tsc` | `Version 7.0.2`（`package.json` 实际安装 `7.0.2`） | 就绪 |
| `license-checker` | `target/phase0/tools/bin/license-checker` → `tool-installs/license-checker/` | `license-checker-rseidelsohn 4.4.2` | 就绪 |
| `frontend/node_modules` | `docs/phase0/workspace/frontend/`（占位 `package.json` + `package-lock.json`） | **不存在**；锁文件外部包 `0`（无 `zod`/`eslint`/`vitest`/`@tauri-apps/api`） | P1/P2 缺口 |

## 2. 已缓存核心 Crate 汇总（`target/phase0/cargo-home`）

- **缓存总览**：`.crate` 包 **`514`** 个（唯一 crate 名 **`468`** 个）、`registry/src` 解包 **`514`** 目录；体积 **`811.85 MiB`**（`cache 86.88` + `src 687.27` + `index 37.57 MiB`）；`config` / `config.toml` / `git/` / `vendor/` **均不存在**；存在 **`41`** 个多版本 crate（`deny.toml` 设 `multiple-versions = "warn"`）。
- **对照来源**：`docs/handoffs/spec-drafts/01..04*.draft.md`、`docs/adr/ADR-001-architecture.md`、`prototypes/**/Cargo.toml`（命中统计：已缓存 `21` 项〔含 `cargo-deny` 工具〕、缺失 `10` 项、零依赖替代 `1` 项、已有缓存替代 `3` 项）。

| 分类 | 已缓存 crate（实测 `.crate` 版本；多版本标注收敛提示） |
| :--- | :--- |
| 异步与网络 | `tokio` (`1.54.1`, `1.54.2`)、`tokio-util` (`0.7.20`)、`tokio-rustls` (`0.26.6`)、`yamux` (`0.13.10`)、`rustls` (`0.23.46`)、`tokio-tungstenite` (`0.28.0`)、`futures` (`0.3.34`)、`socket2` (`0.6.7`) |
| 密码与校验 | `ring` (`0.17.14`)、`rcgen` (`0.13.2`)、`blake3` (`1.8.7`)、`sha2` (`0.10.9`, `0.11.3`)、`constant_time_eq` (`0.4.2`)、`zeroize` (`1.9.2`)、`rand` (`0.9.5`) |
| Web / 编码 / 压缩 | `axum` (`0.8.8`)、`hyper` (`1.13.1`)、`serde` (`1.0.229`, `1.0.230`)、`serde_json` (`1.0.149`, `1.0.154`, `1.0.157`)、`zstd` (`0.13.3`, `0.13.6`) |
| 宿主 / 底层 / 工具 | `tauri` (`2.13.1`)、`tauri-build` (`2.8.1`)、`wry` (`0.58.2`)、`tao` (`0.38.0`)、`libc` (`0.2.191`)、`tracing` (`0.1.44`, `0.1.45`)、`thiserror` (`1.0.69`, `2.0.21`)、`uuid` (`1.29.3`) |

> 伴随核实：`docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/Cargo.lock` 实测托盘依赖为 **`tray-icon 0.27.0` + `libappindicator 0.10.0`**（含 `webkit2gtk 3.1.0`），**未使用 `ksni`**。多版本建议清理对齐：`base64`（3 版）、`windows-sys`（4 版）、`serde_json`（3 版）、`tokio`/`serde`/`sha2`/`zstd`/`thiserror`/`tracing`（各 2 版）。

## 3. 需离线补齐缺口行动清单

| 优先级 | 缺口项（类别） | 规格 / 架构引用 | 用途与离线补齐 / 替代建议 |
| :---: | :--- | :--- | :--- |
| **P0** | `clippy` / `rustfmt`（工具链） | `SPEC-04` §5、`AGENTS.md` §2.3 | 离线导入对应 `1.100.1` 官方组件包以执行 `[workspace.lints.clippy]` 门禁与格式检查 |
| **P0** | `rusqlite` + `libsqlite3-sys`（Crate） | `SPEC-03`、`SPEC-04`、`ADR-001` | SQLite 历史库（`bundled` + WAL FIFO Actor）；须同步离线预取 `cc`/`vcpkg`/`pkg-config` 传递依赖并建 `vendor/` + `config.toml` |
| **P1** | `quinn`（Crate） | `SPEC-01`、`SPEC-04`、`ADR-001` | UDP 畅通时无传输层 HoL 的 QUIC 通道；对齐 `rustls 0.23.46` + `ring 0.17.14` 避免拉入 `aws-lc-sys` |
| **P1** | `keyring`（Crate） | `SPEC-03`、`SPEC-04`、`ADR-001` | 三端 OS 钥匙串存私钥；核实 Linux 后端走纯 Rust `zbus`/secret-service（避免 OpenSSL） |
| **P1** | `mdns-sd`（Crate） | `ADR-001` | 同广播域 ≤1s 零配置发现；离线预取并复扫 `cargo-deny` |
| **P1** | `react` / `vue`、`tailwindcss`（npm） | `SPEC-04`、`ADR-001` | `WP-08` 前端框架二选一后离线置 tarball；样式可暂沿零依赖 `docs/design/tokens.{css,generated.ts}` |
| **P1** | `tracing-subscriber`（伴随建议） | `ADR-001`（仅提 `tracing`） | `tracing` 门面已缓存但缺 subscriber；离线补齐滚动日志或自建轻量脱敏 Layer |
| **P2** | `spake2`（概念/Crate） | `ADR-001` | 若 Phase 1 启用 SPAKE2 PAKE 配对需离线预取并做密码学审查（`ed25519-dalek` 未显式点名，可复用 `ring`） |
| **P2** | `@tanstack/virtual`（npm）、`rust-analyzer` | `ADR-001` / 工具链 | 视实测列表规模按需离线预取；IDE 辅助非构建门禁 |
| **零依赖替代** | `zod`（npm） | `SPEC-02`、`SPEC-04`、`ADR-001` | 已有 `ui-design-system-lab/src/components/ipc_schemas.ts`（`1477` 行、`23` 个导出 `*Schema`）零依赖过渡 |
| **已有缓存替代** | `hmac` / `rustix` / `linux-ksni` | `SPEC-01..04`、`ADR-001` | `hmac`→`ring 0.17.14`；`rustix`→`libc 0.2.191`（`m2` 现行 FFI）；`linux-ksni`→`b1` 现用 `tray-icon` + `libappindicator` |

## 4. 磁盘容量与缓存体积

- **文件系统（工作区与 `target/phase0` 同分区）**：总 **`318.82 GiB`** / 已用 **`280.35 GiB`** / 可用 **`22.21 GiB`**（阈值：`warn < 10 GiB`、`critical < 3 GiB` → 状态 `ok`，但仅余约 `7%`，建议 Phase 1 增量编译前评估清理旧构建目录）。
- **`target/phase0` 实际占用（按 inode 去重硬链，与 `du -sb` 吻合）**：**`9486.64 MiB`（`9.26 GiB`）**。主要子目录：`targets` `1393.33`、`b1-tauri-target` `1160.69`、`m1-rpk-yamux` `889.82`、`cargo-home` `811.85`、`b4-m3a-build` `779.60`、`cargo-deny-build` `324.58 MiB`。

## 5. SBOM 基线与新增依赖许可风险提示

- **实际路径与完整性**：`target/phase0/b5-sbom/phase0-sbom.json`（`344,629 B`，生成于 `2026-12-18T19:23:16+00:00`）。SHA-256 = `ecaa12ea6e4e9fc2bd8b63ed29758069edbb6d9da3ee1205a7c131ae4e71dd8b`（**与最新 `P0-B5/gate.json` `Pass` 记录完全一致**）。
- **组件与合规计数**：`cargoPrototypeCount=10`、外部去重 Cargo **`449`**、本地 **`11`**、外部 npm **`0`**、`unapprovedCargoCount=0`、`unapprovedNpmCount=0`、`unknownLicenseCount=0`、`gplFamilyRequiredCount=0`、`deny.toml` 允许 `12` 条 SPDX（SHA `8d717c12...`），共 `35` 种 SPDX 表达式（头部：`MIT OR Apache-2.0` `206`、`MIT` `103`、`Apache-2.0 OR MIT` `39`）。
- **既有特例留档**：`DEC-014` 5 个未修改 MPL-2.0（`cssparser@0.38.0`、`cssparser-macros@0.7.1`、`dtoa-short@0.3.5`、`option-ext@0.2.0`、`selectors@0.41.0`），缺失/意外均为 `0`；`gplFamilyDualMentionedOnly=2`（`r-efi@5.3.0`、`r-efi@7.2.0`，仅多选一提及 `LGPL-2.1-or-later`）。
- **新增引入许可复核要点**：
  1. **`rusqlite` + `libsqlite3-sys`（bundled，高优先级复核）**：含 SQLite C 公有领域源码与构建期脚本，须核验 `deny.toml`、更新 `THIRD_PARTY_NOTICES.md` 与发行 SBOM；
  2. **`quinn` 族**：锁 `rustls + ring`，防误引 `aws-lc-sys`（额外 C/汇编许可与构建面）；
  3. **`keyring` / `mdns-sd` / `spake2` / `linux-ksni`**：核查 Linux `keyring` 后端不含系统 OpenSSL/GPL；关注 `libappindicator` 系统 LGPL 边界；严守 `unknown-registry/unknown-git = "deny"`；
  4. **`clippy` / `rustfmt`**：仅构建期开发工具（`MIT OR Apache-2.0`），不随客户端分发、不计入运行期 SBOM，仍须核对离线包校验和；
  5. **npm 依赖**：接入 `apps/web-ui` 后必须锁定 `package-lock.json`、重跑 `license-checker` 并刷新 SBOM。

## 6. 未覆盖项

- 本次盘点仅限 `linux/x86_64` 主机；Windows/macOS 离线缓存、平台原生工具链（WebView2/Xcode/lipo）及 6 项外部实机门禁（`P0-A`、`P0-B1` 余 4、`P0-B2`、`P0-B3`、`P0-B4` iOS、`P0-M2` 三端总门）不在本次扫描范围。
- 未解析待补齐 crate 的远程传递依赖图（严守断网零查询）；`rustix`/`ed25519-dalek` 等未锁定方案最终取舍须在 `docs/specs/` 冻结阶段签收。
