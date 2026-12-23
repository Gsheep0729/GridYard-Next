# 许可证与第三方组件合规声明（THIRD_PARTY_NOTICES）

- **文档版本**：v1.4（2026-12-23，`T-012` 合入后补登 `apps/web-ui` 9 个 `MIT` npm 包与 `apps/desktop-tauri/src-tauri` 独立锁文件）

## 1. 自有原创代码许可与第三方许可边界

- **GridYard-Next 原创源代码**：采用 **`MIT OR Apache-2.0`** 双重开源许可（见根目录 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)），任何人可依二者之一使用、修改和再分发本项目自有源码。
- **第三方组件与运行环境（`DEC-009` / `DEC-014` 2026-12-19 澄清）**：根许可证**不能重新授权或覆盖上游第三方版权**。本项目**严禁静态链接或 vendored 的 GPL/AGPL/LGPL 组件**；系统动态运行库与随包合规声明如下：
  - **Linux 系统动态库（LGPL）**：`libwebkit2gtk-4.1` / WebKit（见 <https://webkit.org/licensing-webkit/>）与 `libayatana-appindicator3` 等系统动态链接库按 `DEC-009` 履行随包声明义务；
  - **`rusqlite` bundled SQLite**：内嵌 SQLite 源码属公有领域（Public Domain）；`T-010` 实际引入 `rusqlite = "=0.44.0"`（`MIT`）与 `libsqlite3-sys 0.41.0`（`MIT`，内嵌 SQLite `3.55.0`），并经隔离拉取 `cc 1.15.0`、`fallible-iterator 0.3.0`、`fallible-streaming-iterator 0.1.9`、`hashlink 0.12.3`、`rsqlite-vfs 0.2.0`、`sqlite-wasm-rs 0.7.1`、`vcpkg 0.2.15`（全部 `cargo-deny check licenses` 通过，`unapproved = 0`）；
  - **加密与系统原语核心依赖（`T-010`）**：`ring = "=0.17.14"`（`Apache-2.0 AND ISC`，钉死见 `DEC-022`）、`libc 0.2.191`（`MIT OR Apache-2.0`）、`windows-sys = "=0.61.2"`（`MIT OR Apache-2.0`，Windows 目标，与 `tokio` 钉死同版；`ring` 在 `aarch64-pc-windows-*` 另间接依赖 `windows-sys 0.52.0`）、`blake3 1.8.x`（`CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception`）、`zstd 0.13.x`（`MIT`）；
  - **Windows WebView2 / macOS WKWebView**：受各自操作系统/SDK 分发条款约束；
  - **若触发逃生舱切换为 Electron**：须同步补齐 Electron 及内置 Chromium / ffmpeg（LGPL 动态库）全部上游许可与随包通知义务；
  - **Rust / npm 传递依赖**：受各包 `MIT`、`Apache-2.0`、`BSD-2/3-Clause`、`ISC`、`MPL-2.0`（`DEC-014` 未修改文件）、`Unicode-3.0` 等上游条款约束。
  - **根核心工作区（7 个本地 crate，含 `gridyard-server`）**：`T-012` SBOM 统计共 `164` 个包（外部 `157` 个），`cargo-deny check licenses` 零 `MPL-2.0`、零 GUI 依赖、零未批许可。
  - **桌面壳独立工作区（`apps/desktop-tauri/src-tauri/`）**：独立 `Cargo.lock` / `deny.toml`，`T-012` SBOM 统计共 `460` 个包（外部 `453` 个）；`cargo-deny check licenses` 通过，仅按 `DEC-014` 以 `[[licenses.exceptions]]` 显式放行 5 个未修改上游 `MPL-2.0` crate：`cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`。
  - **前端依赖（`apps/web-ui/`，`license-checker` 全 `MIT`、`unapproved = 0`）**：`react 19.3.1`、`react-dom 19.3.1`、`zod 4.6.7`、`esbuild 0.25.12`、`@types/react 19.3.4`、`@types/react-dom 19.3.0`、`csstype 3.2.4`、`scheduler 0.28.0` 及平台可选包 `@esbuild/linux-x64 0.25.12`（`package-lock.json` 非可选锁包 8 个，本机实装核验 9 个；完整草稿见 `target/p1-meta/t012/sbom.json`）。

## 2. 净室重写与旧仓代码继承纪律

- 旧仓 `GridYard` 的 `LICENSE` 文件存在条款冲突（保留所有权利 vs 宽松声明）。
- 本仓坚持**净室（Clean-Room）重构**，仅继承业务规格语义与接口设计思想，不直接复制旧仓 C++/QML 源码。若未来确需从旧仓移植任何具体代码或美术资源，必须事先取得全部原著作权人的明确书面重许可确认。

## 3. 发行前强制合规门禁（Phase 1 发布门）

任何对外或面向全校的二进制包分发前，必须完成并归档以下 3 项输出：

1. **Rust 依赖许可检查**：配置并运行 `cargo-deny check licenses`（拦截未声明或不符合仓策略的强传染性许可）；
2. **前端依赖许可清单**：使用许可审查工具导出 `apps/web-ui` 的完整 npm 依赖及许可清单；
3. **随包 SBOM 与 Notice 文件**：针对 Windows（NSIS/便携版）、Linux（`.deb`/`.rpm`/Flatpak/AppImage）与 macOS（`.dmg`）分别生成完整第三方声明文件并随发行包附带。
