# DEC-027（提案）：宿主对话框、系统通知与打开所在文件夹（批次 D）

## 1. 提案元信息

- **编号**：`DEC-027`（批次 D：宿主能力与依赖）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 待核实`
- **所属波次**：**分波次实施**
  - **Wave 1**：`B6`（Tauri 2 官方对话框插件：`pick_files` / `pick_directory`）
  - **Wave 2**：`B15`（系统通知与托盘待处理数）、`B16`（打开/定位已保存文件所在文件夹）
- **覆盖范围**：`B6`、`B15`、`B16`
- **影响范围**：`apps/desktop-tauri/`（`Cargo.toml` / capabilities 权限配置 / `src-tauri/src/ipc.rs`）、`crates/gridyard-core`（B16 只读路径解析接口）、`apps/web-ui/`（路径输入框过渡态、通知文案与打开目录入口）、`deny.toml`、`THIRD_PARTY_NOTICES.md`、离线缓存资产及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F5）、模块 3（`B6`/`B15`/`B16`）及 **附录 C（`C.1 #2/#4`）**；Wave 1（`B6`）插件选型、最小权限与离线缓存前置已核实落定，Wave 2（`B15`/`B16`）保留显式 `Wave 2 核实项`。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-027-host-dialogs-and-os-integration.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-027** | **宿主对话框插件、系统通知与打开所在目录（批次 D）** | **Wave 1**：**B6** 仅在独立桌面 workspace `apps/desktop-tauri` 引入 **`tauri-plugin-dialog = "2"`**（Rust 侧封装 `ipc.rs` 既有 `pick_files` / `pick_directory`，零新增 npm 包、`capabilities/default.json` 维持最小权限零放宽、仅返路径、字节不经 IPC、零新错误码；批准前以路径输入框过渡）。**Wave 2**：**B15** 引入 Tauri 2 官方通知插件并遵循 `notification_privacy`（禁含指纹/PIN/路径/“安全”）；**B16** 新增 `reveal_saved_item`（及按需 `open_receive_dir`），仅允许由后端解析接收目录内路径并**只打开目录不执行文件**。**硬前置**：严守核壳隔离（核心 crate 零 GUI 依赖）、完成 `target/phase0/cargo-home` 离线缓存预热、**`cargo-deny` 许可审查、登记 `THIRD_PARTY_NOTICES.md` 与 SBOM** 后方可施工 | 修复 Linux “选择文件 / 换接收目录”死路（F5）与 `DiskPublishUnsupportedFs` 唯一恢复路径，补齐托盘通知与落盘定位闭环 | [DEC-027-host-dialogs-and-os-integration.md](DEC-027-host-dialogs-and-os-integration.md) |

---

## 2. 决策背景与用户痛点

依据 `GRIDYARD_NEXT_REFORM_DECISION.md` 模块 1 §1.1 静态读码发现：

1. **文件与目录选择器为空壳（F5）**：`apps/desktop-tauri/src-tauri/src/ipc.rs:233-240` 中 `pick_files()` 恒返 `Vec::new()`、`pick_directory()` 恒返 `None`，导致 Linux 端“选择文件”与“更换接收目录”无响应——更严重的是，当目标文件系统不支持无覆盖原子发布而触发 `DiskPublishUnsupportedFs` 时，用户唯一的恢复按钮失效。
2. **后台提醒缺失**：窗口最小化到托盘后，同学发来的文件请求或新消息缺少系统通知与托盘待处理角标/计数，容易错过确认窗口导致超时。
3. **保存后难以定位**：文件原子落盘完成后，用户缺乏一键打开/定位所在文件夹的能力，需手动前往文件管理器逐级查找（与 `docs/design/03` §3.3 要求存在缺口）。

---

## 3. 明确决策内容

### Wave 1：B6 原生文件与目录选择器

- **插件接入与版本（已核实 `apps/desktop-tauri/src-tauri/Cargo.toml`、`Cargo.lock:3358-3359` 当前 `tauri = "2.13.1"`、`capabilities/default.json`）**：
  - 仅在独立桌面 workspace `apps/desktop-tauri/src-tauri/Cargo.toml` 新增 **`tauri-plugin-dialog = "2"`**（`MIT OR Apache-2.0`）；预热拉取后由 `apps/desktop-tauri/src-tauri/Cargo.lock` 钉死与 `tauri 2.13.1` 兼容的精确小版本。
  - **纯 Rust 侧绑定（零新增 npm 包）**：不引入 `@tauri-apps/plugin-dialog`；在 `apps/desktop-tauri/src-tauri/src/main.rs` 注册 `.plugin(tauri_plugin_dialog::init())`，替换 `apps/desktop-tauri/src-tauri/src/ipc.rs:233-241` 既有 `pick_files` / `pick_directory` 空壳，在 Rust 侧异步调用 `app.dialog().file()` 返回本地路径字符串。
  - **最小权限 Capabilities**：`apps/desktop-tauri/src-tauri/capabilities/default.json` **维持零放宽**（仅保留现有 `"core:event:allow-listen"` 与 `"core:event:allow-unlisten"`，**不向 WebView 暴露任何 `dialog:*` 权限**；如未来显式改走前端直调，最小权限亦仅限 `"dialog:allow-open"`，严禁 `"dialog:default"`）。
- **数据边界**：对话框仅返回选中路径；**大文件字节流严禁经过 JS/IPC 内存**；返回路径仍必须通过前端 `isSafeAbsolutePath` 与后端 `set_receive_dir`（或发送文件校验）双层检查。
- **过渡方案**：在 `DEC-027` 获批及离线缓存闭环前，设置页保留可即时校验的路径输入框（直连既有 `set_receive_dir`），按钮文案如实表述为“输入文件夹路径”，绝不呈现无响应按钮。

### Wave 2：B15 系统通知与 B16 打开所在文件夹

#### ① B15：系统通知与托盘待处理数

- **插件接入**：仅在 `apps/desktop-tauri` 引入 **Tauri 2 官方通知插件**（确切 crate 名、钉死版本号、capabilities 权限及 OS 未授予通知权限时的降级策略 `[Wave 2 核实项：待实现前核实 docs/specs/]`），在窗口最小化至托盘时对“待接收文件请求”与“新消息”发出系统通知，并在托盘图标显示待处理数。
- **隐私脱敏**：通知内容严格遵循既有 `notification_privacy` 偏好（完整枚举值与默认档位 `[Wave 2 核实项：待实现前核实 docs/specs/]`）隐藏文件名或消息正文；通知文本**严禁**包含指纹、PIN、本机路径或“安全”字样。

#### ② B16：打开所在文件夹（`reveal_saved_item` / `open_receive_dir`）

- **宿主命令**：新增桌面宿主命令 `reveal_saved_item { session_id, item_index }`（以及按需配套打开接收根目录的 `open_receive_dir`；两者最终命名、入参类型、错误码映射与在 `CoreCommand` 还是纯 Tauri IPC 暴露的边界 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **防越界与防执行红线**：
  - **前端不提交任何文件系统路径**，仅提交 `session_id` 与 `item_index`；
  - 由后端从已保存会话记录中解析目标真实路径，并校验规范化路径严格位于当前 `receive_dir` 内（含符号链接逃逸防线与目录被删除/移动时的失败处理 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；
  - 仅调用系统文件管理器**定位/打开所在目录**，**严禁直接打开或执行任何已接收文件**（各平台文件管理器定位实现方式及是否需额外轻量 crate `[Wave 2 核实项：待实现前核实 docs/specs/]`）。

### 前置门禁：依赖合规与离线缓存（施工硬前提）

在 B6（Wave 1）或 B15/B16（Wave 2）合入任何新增依赖前，必须逐项闭环：

1. **核壳彻底解耦**：所有 Tauri 插件与 OS 集成依赖**仅允许**加入 `apps/desktop-tauri` 宿主层；`crates/gridyard-core`、`gridyard-net`、`gridyard-proto`、`gridyard-storage`、`gridyard-web-portal`、`gridyard-fs-atomic` 严禁引入任何 `tauri`/`wry`/GUI/对话框/通知依赖。
2. **`cargo-deny` 与许可审查**：对新增 crate 及**全部传递依赖**执行 `cargo deny check`，严守 `DEC-009`（严禁静态链接或 vendored GPL/AGPL/LGPL）与 `DEC-014`（如带入未修改上游 `MPL-2.0`，须在 `deny.toml` 审查登记）；同步更新 `THIRD_PARTY_NOTICES.md` 与 SBOM（`scripts/generate_sbom.py`）。
3. **离线缓存前置（已核实 `P0-SETUP.py:1011, 1137` 与 `OPEN-04`）**：统一使用隔离 Cargo 缓存目录 **`target/phase0/cargo-home`**（环境变量 `CARGO_HOME="$PWD/target/phase0/cargo-home"`，按 `OPEN-04` 长期保留）与独立锁文件 `apps/desktop-tauri/src-tauri/Cargo.lock`；因 B6 零新增 npm 包，无需改动 `apps/web-ui/package-lock.json`。施工前必跑命令：
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo fetch --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml`
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo deny --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml check licenses`（并核对根工作区零 GUI / 零 `MPL-2.0`）
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo test --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml && CARGO_HOME="$PWD/target/phase0/cargo-home" cargo clippy --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml --all-targets -- -D warnings`
   - `python3 scripts/generate_sbom.py` 并同步更新 `THIRD_PARTY_NOTICES.md`。
   若任一插件因许可冲突或离线缓存受阻，按 `Pivot` 处置并保留路径输入框过渡方案，不阻塞主线推进。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，保留 `core_dtos.v1.json` 既有字段、语义与测试不变；B16 若涉核心只读查询或 IPC 新命令，以增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改**：不删改既有错误码；**Wave 1（`B6`）零新增错误码**（用户取消返回空列表 / `None`，路径校验复用既有 `UnsafePath` / `PermissionDenied` / `DiskPublishUnsupportedFs`）；Wave 2（`B15`/`B16`）是否新增错误码留作 `[Wave 2 核实项：待实现前核实 docs/specs/]`。
3. **不放松任何 fail-closed**：
   - 对话框返回值仍走完整路径校验，不绕过 `gridyard-fs-atomic` 无覆盖发布与 `DiskPublishUnsupportedFs` fail-closed；
   - `reveal_saved_item` 仅接受受后端解析校验的接收目录内目标，严禁接受前端自由路径、严禁打开/执行文件；
   - 通知内容默认脱敏并禁含指纹/PIN/路径；
   - Tauri capabilities 严格遵循最小权限原则，仅开放所需对话框/通知命令，不放宽任意 fs/shell 权限。
4. **工程不变量不变**：全部业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，维持核壳解耦与 `gridyard-fs-atomic` 系统调用唯一隔离区；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR**：
  - **Wave 1（`B6`）精确章节**：`docs/specs/04-web-portal-security-and-phase1-cards.md`（§2 宿主 Rust 侧 `pick_files` / `pick_directory` 边界、§3 `WP-09` 桌面壳依赖）
  - **Wave 2（`B15`/`B16`）**：`notification_privacy` 脱敏矩阵、`reveal_saved_item` / `open_receive_dir` 契约与越界拒绝口径 `[Wave 2 核实项：待实现前核实 docs/specs/]`
  - 核对 `docs/decisions/DECISION-REGISTER.md`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 IPC / DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`error_catalog.ts`
  - 前端路径输入框过渡态与恢复按钮文案回归测试；通知隐私开关渲染/脱敏断言
- **Rust 单测与集成测试**：
  - `reveal_saved_item` 越界拒绝测试（路径穿越、`receive_dir` 外目标、符号链接逃逸、不存在的 `session_id` / `item_index`）
  - 核壳隔离检查（`gridyard-core` 等核心 crate 依赖树不含 `tauri`/对话框/通知 crate）
  - 桌面端手动冒烟（Linux 必做；Windows/macOS 无实机条件如实标 `Blocked`/`NotRun`）
- **合规 / 离线缓存清单**：
  - `cargo deny check` exit 0（含传递依赖许可审查）
  - `deny.toml`（仅在确需登记未修改上游 `MPL-2.0` 时更新）
  - `THIRD_PARTY_NOTICES.md` 与 SBOM（`scripts/generate_sbom.py`）同步更新
  - Rust crates（及对应 npm 包，若有）离线缓存预热并完成断网编译收据记录

---

## 6. 弃选方案与理由

| 弃选方案 | 拒绝理由 |
| :--- | :--- |
| 坚持零新依赖，后端拼接 shell 命令调用 `zenity` / `kdialog` | KDE 精简环境或无 GTK 工具的 Linux 桌面不可预测，Windows/macOS 仍须另写多套原生分支，且额外引入子进程参数拼接与注入面 |
| 由前端经 IPC 传入绝对路径直接调用宿主 `open` / 文件管理器 | 引入路径遍历风险，违背“所有路径安全检查与解析留在 Rust 后端”的 `AGENTS.md` §2.1 铁律 |
| 保存后默认或点击“直接打开已接收文件” | 将文件传输升级为潜在任意文件执行入口，放大恶意可执行文件风险；只允许定位/打开所在目录 |
| 在 `crates/gridyard-core` 中直接依赖对话框/通知插件 | 破坏核壳彻底解耦架构不变量，污染无 UI 核心 crate 与服务端/CLI 复用边界 |
| 未完成 `cargo-deny` 与离线缓存即提前合并新依赖 | 违反 `DEC-009`/`DEC-014` 许可门禁与断网可构建纪律；须保留路径输入框过渡方案直至门禁闭环 |
