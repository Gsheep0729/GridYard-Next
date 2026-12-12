# 许可证与第三方组件合规声明（THIRD_PARTY_NOTICES）

## 1. 自有原创代码许可与第三方许可边界

- **GridYard-Next 原创源代码**：采用 **`MIT OR Apache-2.0`** 双重开源许可（见根目录 [LICENSE-MIT](LICENSE-MIT) 与 [LICENSE-APACHE](LICENSE-APACHE)），任何人可依二者之一使用、修改和再分发本项目自有源码。
- **第三方组件与运行环境**：根许可证**不能重新授权或覆盖上游第三方版权**。本项目引入的 Rust crates、npm 包、系统或内置浏览器引擎及相关运行库，均继续受各自上游许可证约束：
  - **Linux 系统 WebKitGTK / WebKit**：包含 LGPL 与 BSD 等许可证组件（见 <https://webkit.org/licensing-webkit/>）；
  - **Windows WebView2 / macOS WKWebView**：受各自操作系统/SDK 分发条款约束；
  - **若 Phase 0 触发逃生舱切换为 Electron**：须遵守 Electron 及内置 Chromium 全部上游许可与随包通知义务；
  - **Rust / npm 传递依赖**：受各包 `MIT`、`Apache-2.0`、`BSD-2/3-Clause`、`ISC`、`MPL-2.0`、`Unicode-3.0` 等上游条款约束。

## 2. 净室重写与旧仓代码继承纪律

- 旧仓 `GridYard` 的 `LICENSE` 文件存在条款冲突（保留所有权利 vs 宽松声明）。
- 本仓坚持**净室（Clean-Room）重构**，仅继承业务规格语义与接口设计思想，不直接复制旧仓 C++/QML 源码。若未来确需从旧仓移植任何具体代码或美术资源，必须事先取得全部原著作权人的明确书面重许可确认。

## 3. 发行前强制合规门禁（Phase 1 发布门）

任何对外或面向全校的二进制包分发前，必须完成并归档以下 3 项输出：

1. **Rust 依赖许可检查**：配置并运行 `cargo-deny check licenses`（拦截未声明或不符合仓策略的强传染性许可）；
2. **前端依赖许可清单**：使用许可审查工具导出 `apps/web-ui` 的完整 npm 依赖及许可清单；
3. **随包 SBOM 与 Notice 文件**：针对 Windows（NSIS/便携版）、Linux（`.deb`/`.rpm`/Flatpak/AppImage）与 macOS（`.dmg`）分别生成完整第三方声明文件并随发行包附带。
