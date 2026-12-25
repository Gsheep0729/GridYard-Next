# DEC-027（提案）：宿主对话框、系统通知与打开所在文件夹（批次 D）

## 1. 提案元信息

- **编号**：`DEC-027`（批次 D：宿主能力与依赖）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 契约已核实落定（2026-12-25，随规格 v1.3 修订生效）`
- **所属波次**：**分波次实施**
  - **Wave 1**：`B6`（Tauri 2 官方对话框插件：`pick_files` / `pick_directory`）
  - **Wave 2**：`B15`（系统通知与托盘待处理数）、`B16`（打开/定位已保存文件所在文件夹）
- **覆盖范围**：`B6`、`B15`、`B16`
- **影响范围**：`apps/desktop-tauri/`（`Cargo.toml` / capabilities 权限配置 / `src-tauri/src/ipc.rs`）、`crates/gridyard-core`（B16 只读路径解析接口）、`apps/web-ui/`（路径输入框过渡态、通知文案与打开目录入口）、`deny.toml`、`THIRD_PARTY_NOTICES.md`、离线缓存资产及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F5）、模块 3（`B6`/`B15`/`B16`）及 **附录 C（`C.1 #2/#4`）**；Wave 1（`B6`）与 Wave 2（`B15`/`B16`）的插件选型、最小权限、命令契约、路径防线与错误码映射均已核实落定（依据 `AGENTS.md → DECISION-REGISTER.md → ADR-001 → docs/specs/` 效力顺序，并以 `crates/`、`apps/desktop-tauri/` 源码只读核查为据）。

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

- **插件接入与版本钉法（已核实 crates.io 官方包与 `apps/desktop-tauri/src-tauri/Cargo.toml:26-27`、`Cargo.lock:3416-3417`）**：
  - 仅在独立桌面 workspace `apps/desktop-tauri/src-tauri/Cargo.toml` 新增 **`tauri-plugin-notification = "2"`**（`Apache-2.0 OR MIT`；当前最新 2.x 为 `2.8.1`，要求 `tauri ^2.12`，与本壳已锁 `tauri 2.13.1` 兼容；拉取后由独立 `Cargo.lock` 锁定精确小版本，如 `2.8.1`）。其 `Cargo.toml` 对桌面底层声明 `notify-rust = "4.18"`（即 semver `^4.18`，`MIT OR Apache-2.0`，要求 Rust ≥ 1.89.0）；经核实 crates.io sparse index 与解包 `Cargo.toml`，`notify-rust 4.18.x` 的 `zbus` 要求为 `^5`，而 `4.19.0` / `4.19.1` 已升级为 `^6`（`features=["proxy"]`、`default-features=false`）。为避免 `cargo fetch` 按 `^4.18` 默认锁到 `4.19.x` 而与 `tauri-plugin-notification` 自身的 `zbus = "5"` 及 `tauri-plugin-opener` 的 `zbus = "5.9"` 形成双版本并存，**必须在宿主 `Cargo.toml` 同步显式精确声明 `notify-rust = "=4.18.2"`**（4.18.x 末版、未 yanked、`MIT OR Apache-2.0`、MSRV `1.89.0`、`zbus ^5`；默认 `default = ["z"]` 启用 `zbus`，`dbus` 为 optional feature `d` 默认不启用），由 `Cargo.lock` 将 `notify-rust` 钉为 `4.18.2`。验证口径：预热后 `cargo tree -i zbus` 全树仅出现单一 `zbus 5.x`、无 `zbus 6.x`。
  - **纯 Rust 侧发送（零新增 npm 包）**：不引入 `@tauri-apps/plugin-notification`；在 `main.rs`（当前 `tauri_plugin_dialog::init()` 位于 `main.rs:480`）追加 `.plugin(tauri_plugin_notification::init())`，宿主桥接层使用 `tauri_plugin_notification::NotificationExt` 调 `app.notification().builder().title(...).body(...).show()`。
- **最小权限 Capabilities（`capabilities/default.json` 维持零放宽）**：
  - 插件内置默认权限集 `notification:default` 含 `notification:allow-notify`、`notification:allow-show`、`notification:allow-is-permission-granted` 等 16 项权限，但**仅约束 WebView 经 IPC 发起的 `plugin:notification|*` 命令**；宿主 Rust 后端直接调用 `app.notification()` 不经过插件 ACL，因此 `capabilities/default.json` **不添加 `notification:*`**，继续只保留 `"core:event:allow-listen"` 与 `"core:event:allow-unlisten"`（与既有 `pick_files`/`pick_directory` 纯 Rust 封装一致，见 `ipc.rs:256-286`）。严禁为图省事开放 `"notification:default"` 暴露任意前端弹通知面。
- **触发时机与待处理数**：
  - 窗口隐藏至托盘后触发：桌面壳现有隐藏逻辑在 `main.rs:324-336`（`WindowEvent::CloseRequested` 且 `tray_available == true` 时 `window.hide()`；`tray_available` 由 `setup_tray` 写入，见 `main.rs:493-498` 与 `tray.rs:55-94`）。当主窗处于 `!is_visible()`（或 `is_minimized()`）时，监听既有 `CoreEvent` 广播中的 `TransferOffered`（待接收文件请求，`crates/gridyard-core/src/dto.rs:459`）与 `ChatReceived`（新消息，`dto.rs:558`）发出系统通知；前台查看对应会话时遵循 `docs/design/03-screens-and-security-ux-spec.md` §1.4 前台去重，不重复弹 OS 通知。
  - **托盘待处理数**：`tauri::tray::TrayIcon` 不提供跨平台原生角标 API，锁定用**托盘 tooltip + 菜单标题**呈现待处理数（如 `TrayIcon::set_tooltip` 与 `MenuItem::set_text` 更新为 `"GridYard — 3 项待处理"`，只统计当前待确认 `TransferOffered` 会话数与未读 `ChatReceived` 计数之和，主窗重新聚焦或处理完毕后清零）。托盘宿主不可用（`tray_host_available() == false` 或无 `org.kde.StatusNotifierWatcher`，见 `tray.rs:14-43`）时跳过托盘角标更新，仅保留窗口内角标，不视为错误。
- **OS 未授权 / 投递失败的降级策略**：
  - Tauri 2 桌面端 `permission_state()` / `request_permission()` 在桌面实现中恒返回 `PermissionState::Granted`（`tauri-plugin-notification` `src/desktop.rs` 源码核实）；但底层 `notify-rust` 在 Linux 无 D-Bus 通知守护进程（`org.freedesktop.Notifications`）或桌面会话不支持通知、`show()` 返回 `Err`，以及 Windows/macOS 用户在系统设置中关闭本应用通知时，通知可能不可达。
  - 降级口径：① 启动或首次弹通知时检测投递错误/无通知宿主；② 发送失败或不可达时**绝不阻断传输或弹窗报错**，降级为**托盘 tooltip 待处理计数 + 主窗内 L2 徽章/L3 状态条**提示“系统通知未送达，请在窗口内确认待接收请求”；③ 通知权限被拒时不循环请求系统权限、不弹模态打扰；④ Windows 开发态未安装包显示 PowerShell/终端名称属官方已知行为，Windows 通知仅在安装包形态（`AppUserModelID` 生效，非 `target/debug` 路径）作完整验收。
- **隐私脱敏（已核实 `crates/gridyard-storage/src/prefs.rs:81-88, 200-202` 与 `docs/specs/03-storage-sqlite-and-backup.md:144`）**：
  - 键名：`notification_privacy`（`PreferenceKey::NotificationPrivacy`，属 6 个备份导出键之一，`prefs.rs:171-181`，导入导出口径见 `crates/gridyard-storage/src/backup.rs:83,105,459-461` 与 `03` §3.4、§6）。
  - 完整枚举仅 2 值（`NotificationPrivacy` Rust 枚举 ↔ JSON 字符串）：
    - `"hide_content"`（`NotificationPrivacy::HideContent`）—— **默认档位**（`PreferenceKey::default_value()` 返回 `HideContent`；`docs/design/03-screens-and-security-ux-spec.md:515` 文案为「隐藏内容详情（推荐）」）：标题固定 `"GridYard"`，正文通用占位（如 `"收到文件传输请求"` / `"收到新消息"`，仅可带不含身份与文件名的总数）。
    - `"show_sender_and_count"`（`NotificationPrivacy::ShowSenderAndCount`）—— 显示发送方与数量档位（`03` §7 文案「显示发送方与文件数量」）：仅允许展示发送方 `device_name` 与 `total_files` / 未读条数（如 `"来自 <device_name> 的传输请求（N 个文件）"` / `"收到来自 <device_name> 的 M 条新消息"`）；**绝不展示 `ChatReceived.body` 正文、`TransferOffered.root_name` / `files[].rel_path` 等文件名或清单**。
  - 读取路径：由宿主从持久化偏好读取 `history.get_preference(PreferenceKey::NotificationPrivacy)`（或后端脱敏后注入只读快照，严禁将 PIN/指纹混入通知载荷）；读取失败或未设置时按默认 `hide_content` 处理。
  - 两档均**严禁**包含：任何 64-hex 或 16+16 hex 指纹/公钥、6 位 PIN、本机或绝对文件系统路径（`receive_dir` / 完整路径）、消息正文全文、群发其他接收方设备名，以及“安全”字样。

#### ② B16：打开所在文件夹（`reveal_saved_item` / `open_receive_dir`）

- **暴露边界与最终命名（定为纯 Tauri IPC，不进 `CoreCommand`）**：
  - 两个命令均为**桌面宿主纯 Tauri IPC**（`#[tauri::command]` 定义于 `apps/desktop-tauri/src-tauri/src/ipc.rs` 并注册进 `main.rs` 的 `tauri::generate_handler!`，与既有 `pick_files`/`pick_directory`/`host_env` 同层），**不加入 `CoreCommand`**。理由：`CoreCommand` 有 27 个封闭 `TAGS` 与 `core_dtos.v1.json` 契约（`crates/gridyard-core/src/dto.rs:123, 307-376`），其返回值模型 `CoreHandle::command() -> Result<(), CoreError>` 仅回 ack（`runtime.rs:86-102`）；B16 需要后端解析后的路径做 OS 定位且不得把宿主文件管理器调用塞进核心传输 Actor，因此核心层至多暴露只读查询接口，宿主层负责 OS 调用。
  - **最终命令签名（命令名 snake_case，函数参数使用下划线 + `#[tauri::command(rename_all = "snake_case")]`）**：
    - Tauri 宏默认将参数名转为 camelCase（`tauri-macros 2.8.1` `src/command/wrapper.rs:51, 541-543`），故须显式加 `rename_all = "snake_case"`，使前端 `invoke` 入参键精确为 `session_id`、`item_index`，与 `AGENTS.md` 契约命名一致：
      ```rust
      #[tauri::command(rename_all = "snake_case")]
      pub async fn reveal_saved_item(
          app: AppHandle,
          state: State<'_, AppState>,
          session_id: String,
          item_index: u32,
      ) -> Result<(), HostCommandError>;

      #[tauri::command]
      pub async fn open_receive_dir(
          app: AppHandle,
          state: State<'_, AppState>,
      ) -> Result<(), HostCommandError>;
    ```
  - **前端既有调用对齐（必须同步修改）**：`apps/web-ui/desktop/bridge.ts:226-252` 目前为占位实现——`openReceiveDir()` 调 `invokeTauri("open_receive_dir")`（无参，与新契约兼容），但 `revealSavedItem(finalPath: string)` 调的是 `invokeTauri("reveal_saved_item", { path })`（**违规传路径**），且 `FilesView.tsx:118` 传 `item.finalPath`。Wave 2 施工时必须把 `bridge.ts` 的 `revealSavedItem` 改为 `(sessionId: string, itemIndex: number)`（先经 `z.string().regex(/^[0-9a-f]{32}$/)` 与 `z.number().int().nonnegative().max(0xffffffff)` 校验），`FilesView` 列表项改携 `sessionId` 与 `fileIndex`（对应 `CoreEvent::TransferItemSaved.file_index`，`dto.rs:518-526`）；传输队列卡片的“打开所在目录”（`docs/design/03` §3.3，名称保留）走同一命令打开目标父目录/批次目录。`openReceiveDir` 无需改入参。返回 `Result<(), HostCommandError>` 失败时由 bridge 捕获 `false`，沿用既有 Toast 文案（`main.tsx:555-578`），不新增全局错误码。

- **结构化错误映射（复用既有 53 个规范错误码，零新增）**：
  - `ipc.rs` 现有命令把错误 `.to_string()` 成 `"Code: detail"`（`CoreError::Display`，`crates/gridyard-core/src/error.rs:36-39`）。为让前端 `error_catalog.ts` 稳定查表，B16 新增宿主私有 DTO `HostCommandError { code: String, detail: String }`（`#[derive(Serialize)]`，`code` 只取 `ErrorCode::code()` 规范码名，`detail` ≤ 256 B 脱敏文本、不含绝对路径/PIN/指纹）；前端 Zod 同时兼容字符串前缀解析。
  - 精确错误码映射表：

    | 失败场景 | 错误码（既有 53 码之一） | 处理与前端动作 |
    | :--- | :--- | :--- |
    | `session_id` 非 32 位小写 hex、或 `item_index` 在会话 `transfer_items` 中不存在、或 `item_state != ItemState::Saved`（`saved` 以外不可定位，`crates/gridyard-storage/src/model.rs:83-90`） | **`ProtocolViolation`** | 复用核心对非法 `session_id` / 未知会话参数错误的既定映射（`crates/gridyard-core/src/runtime/dispatch.rs:1194-1197`、`506`）；不打开任何目录 |
    | 历史库不可用（`!history.is_available()`）或查询返回存储内部错误（除参数校验失败外） | **`HistoryStoreCorrupt`** | 与 `runtime/dispatch.rs:1140-1158` 历史不可用映射一致；提示走文件管理器手动打开 |
    | 未设置 `receive_dir`、或 `receive_dir` 目录缺失/非真实目录/权限不足导致不可读（`ENOENT`/`EACCES`） | **`PermissionDenied`** | 对齐既有 `validate_receive_dir`（`runtime/dispatch.rs:1216-1230`）与 `AcceptTransfer` 未设目录映射（`dispatch.rs:255-260`）；Toast 提示重选接收目录 |
    | 目标文件 `canonicalize` 不存在（文件被移动/删除）、`final_name` 缺失或不是单段安全文件名 | **`UnsafePath`** | fail-closed 拒绝；对齐 `dispatch.rs:1221-1228`；UI 灰显并标“文件已移动或删除”（呼应 B18 口径），绝不回退打开任意路径 |
    | `canonicalize` 后规范化路径**不严格位于**规范化后的当前 `receive_dir` 内（`..` 穿越、前缀混淆如 `/recv2` 冒充 `/recv`、符号链接逃逸到外部目录） | **`UnsafePath`** | 拒绝并记脱敏审计日志，不调用 opener |
    | 非桌面目标平台（非 Linux/Windows/macOS）或 opener 不支持该平台的 `reveal` 调用 | **`UnsupportedPlatform`** | 复用 `ErrorCode::UnsupportedPlatform`（`crates/gridyard-proto/src/error_code.rs:131`）；提示手动前往目录 |
    | 文件管理器子进程/D-Bus `ShowItems`/`OpenDirectory` 失败或超时 | **`IoError`** | 捕获 opener 返回的 `Err`（不 panic、不 `unwrap`），提示手动复制路径打开 |

- **规范化路径严格位于 `receive_dir` 内的符号链接逃逸防线与目录缺失处理（全在后端执行，`AGENTS.md` §2.1）**：
  1. **基准目录解析与新鲜度**：后端以当前生效的 `receive_dir` 为准。注意 `AppState.receive_dir` 是启动时写入的字符串（`main.rs:472`），`SetReceiveDir` 只更新 `CoreRuntime.receive_dir` 并写库 `PreferenceKey::ReceiveDir`（`dispatch.rs:368-383`），不会自动刷新 `AppState.receive_dir`（`ipc.rs:66`）。因此 B16 必须以 Core 当前生效 `receive_dir`（由 Core 提供只读查询或在 `SetReceiveDir` 成功后同步刷新宿主快照）并回退读取持久化 `PreferenceKey::ReceiveDir` 为准，严禁盲用过期快照。随后执行 `std::fs::canonicalize(&receive_dir)`：目录不存在、被删除、非目录或权限拒绝 → 返回 `PermissionDenied`，**绝不自动 `create_dir_all` 重建**。
  2. **数据库记录读取**：`session_id` 先过 `32` 位小写 hex 校验；通过 Core 只读接口访问 `storage.history().list_transfer_items(session_id)`（已有公开接口，`crates/gridyard-storage/src/history.rs:531-537`，底层按 `file_index` 升序并做 `check_session_id`），匹配 `file.file_index == item_index`。要求 `session.direction` 为 `SessionDirection::Recv` 或 `WebRecv`（`"recv"` / `"web_recv"`，`model.rs:41-48`；`send` 方向为本机外发源文件，不在 `receive_dir` 内，直接按 `UnsafePath` 拒绝，防止借 B16 定位任意外发源目录）。要求 `item.item_state == ItemState::Saved` 且 `item.final_name` 为 `Some(name)`。
  3. **文件名与父目录推导（防双重拼接）**：磁盘落盘规则为 `parent = receive_dir/<rel_path 父目录>`、文件名为避让后的 `final_name`（`crates/gridyard-net/src/transfer/receiver.rs:953-978`；`final_name` 字段本身**不含父目录**，只是 `published.path.file_name()`，见 `receiver.rs:985-990` 与 `dto.rs:526`）。因此目标相对路径必须取 `Path::new(&item.rel_path).parent().unwrap_or(Path::new("")).join(final_name)`，**严禁**直接用 `receive_dir.join(rel_path).join(final_name)` 或 `receive_dir.join(final_name)` 一刀切（多文件目录批次会丢父目录、单文件若拿 `rel_path` 又会重复）。
  4. **逐段与 `canonicalize` 双重防线**：先拒绝 `final_name` 含 `/`、`\`、NUL、`.`、`..` 或为空；再拼接 `candidate = canonical_receive_dir.join(rel_parent).join(final_name)`，执行 `std::fs::canonicalize(&candidate)`（解析所有中间与末端符号链接）得到 `canonical_target`；用 `canonical_target.strip_prefix(&canonical_receive_dir)` 做**组件级前缀包含判断**（不是字符串 `starts_with`），且要求 `canonical_target != canonical_receive_dir`（`strip_prefix` 后非空组件集）。若符号链接指向 `receive_dir` 外部，`canonicalize` 结果越界即返回 `UnsafePath`；若符号链接指向 `receive_dir` 内部，仅打开其父目录也不执行文件，且仍要求最终父目录同样在 `receive_dir` 内。
  5. **文件被删除 / 移动 / 悬空链接**：`canonicalize` 返回 `NotFound`（目标不存在或符号链接悬空）→ 映射 `UnsafePath` 返回，前端将该条目标灰为“文件已移动或删除”；不打开残留的父目录冒充成功（传输批次整批的“打开所在目录”若只需开目录，仍须先过父目录 `canonicalize` 与 `strip_prefix` 包含检查）。
  6. **TOCTOU 收敛**：解析完成后立即把已校验的 `canonical_target`（而不是前端传入或未经校验重组的路径）交给定位调用；`reveal` 只打开系统文件管理器，不读取文件内容。
  7. **`open_receive_dir` 精确行为**：不接受任何入参；取当前生效 `receive_dir` 执行 `canonicalize` 并用 `metadata.is_dir()` 确认其为真实目录（缺失/非目录 → `PermissionDenied`，同样不自动重建），随后调 `app.opener().open_path(canonical_receive_dir.to_string_lossy().into_owned(), None::<&str>)` 在默认文件管理器中**打开该目录本身**（`with` 恒为 `None`，绝不传用户指定的应用程序名；仅因目标已被后端证明是 `is_dir()` 目录才允许调 `open_path`，文件定位一律走 `reveal_item_in_dir`）。

- **各平台文件管理器定位实现方式与依赖选型（用 Tauri 官方 opener 插件，不自研命令拼接）**：
  - **决策：引入 Tauri 2 官方打开插件 `tauri-plugin-opener = "2"`**（`Apache-2.0 OR MIT`；当前最新 2.x 为 `2.7.3`，要求 `tauri ^2.12` 与锁内 `tauri 2.13.1` 兼容；Rust 依赖 `open = "5"` 为 `MIT`、`dunce = "1"`、Linux 目标依赖 `zbus = "5.9"`、`url = "2"`），由 `Cargo.lock` 锁定精确小版本。**不需要**再单独引入 `open`/`opener` 轻量 crate 到业务代码（`notify-rust` 仅作为宿主 `Cargo.toml` 的显式精确钉依赖 `=4.18.2` 用于统一 `zbus 5.x`，不在业务代码直接调用），也**严禁**手写 `Command::new("explorer"/"open"/"xdg-open")` 参数拼接。备选“纯 `std::process::Command` 零插件”弃选理由：Windows Shell 选中 API 与 macOS `NSWorkspace` 选中接口用纯命令拼不准确，Linux 缺少 `org.freedesktop.FileManager1` 时的回退也易漏，官方 `tauri-plugin-opener` 已封装跨平台实现与阻塞隔离。
  - **调用方式（文件定位只调 `reveal_item_in_dir`；仅 `open_receive_dir` 已验目录分支可调 `open_path(..., None)`，永不调 `open_url`）**：在 `main.rs` 注册 `.plugin(tauri_plugin_opener::init())`；宿主命令内用 `tauri_plugin_opener::OpenerExt` 调 `app.opener().reveal_item_in_dir(&canonical_target)`。**注意纯 Rust `Opener` 方法自身同步阻塞、内部不含 `spawn_blocking`**（`tauri-plugin-opener 2.7.3` `src/lib.rs` 直接同步调用；`spawn_blocking` 仅存在于 WebView IPC 命令处理器 `src/commands.rs`，本方案不走 WebView IPC），因此宿主 async command 必须显式包 `tauri::async_runtime::spawn_blocking`（或 `tokio::task::spawn_blocking`）调用 `reveal_item_in_dir` 与 `open_path(..., None)`，避免阻塞 Tokio worker。**永不调用 `open_url`**；除 `open_receive_dir` 在 `is_dir()` 校验通过后执行 `open_path(canonical_receive_dir, None)` 打开目录本身外，文件定位**永不调 `open_path`**，因此即使 `reveal` 内部在特定桌面环境回退打开目录，打开的也是**目录**而非文件本体。
  - **Capabilities 最小权限**：`tauri-plugin-opener` 的 `opener:default` 同时包含 `allow-open-url`、`allow-reveal-item-in-dir` 与 `allow-default-urls`（已核实官方 `permissions/default.toml`），**严禁**把 `"opener:default"` 加进 `capabilities/default.json`（会把开 URL 权限暴露给 WebView，违背导航守卫与最小权限原则）。因本命令在 Rust 后端直接调 `app.opener().reveal_item_in_dir()`、不走 WebView 插件 IPC，ACL 不拦截后端调用，故 `capabilities/default.json` **零新增权限**，仅允许 Rust 侧引用 `tauri_plugin_opener::OpenerExt`（不开 `allow-open-path`、不开 `allow-open-url`）。
  - **三平台底层行为（依据 `tauri-plugin-opener` `src/reveal_item_in_dir.rs` 源码核实）**：
    - **Linux（GA 必测）**：先经 `zbus` session bus 调 D-Bus `org.freedesktop.FileManager1`（`/org/freedesktop/FileManager1`）的 `ShowItems(uris, "")` 选中并定位文件；若失败（如无该 D-Bus 服务），自动回退 `org.freedesktop.portal.Desktop`（`/org/freedesktop/portal/desktop`，`OpenURI` 接口）的 `OpenDirectory` 打开所在目录（**绝不调 `xdg-open <file>` 执行文件**）。
    - **Windows（GA 目标）**：先调 Win32 Shell `SHOpenFolderAndSelectItems`（COM 选中父目录内目标项）；若遇 `ERROR_FILE_NOT_FOUND` 则回退 `ShellExecuteExW` 打开父文件夹（`explore`）。插件内部含平台 FFI，符合“FFI 集中隔离在受审依赖/crate”边界——`apps/desktop-tauri` 自身代码维持 `#![forbid(unsafe_code)]`，不为 B16 手写 `unsafe`。
    - **macOS（归 1.x，按契约预留）**：`canonicalize` 路径后调 `NSWorkspace.activateFileViewerSelectingURLs`（等价于“在访达中显示”）。当前阶段无 macOS 实机，实机冒烟如实标 `NotRun`/`Blocked`。

- **核心层只读接口（不污染核心 DTO 与契约）**：在 `gridyard-core` 内仅为宿主提供**非 IPC 的 Rust 方法**（如在 `CoreHandle` 增加 `resolve_received_item_dir(&self, session_id: &str, item_index: u32) -> Result<PathBuf, CoreError>` 内部查询通道或只读快照读取方法，并在 `CoreRuntime` 内复用 `self.storage` 与 `self.receive_dir`，见 `crates/gridyard-core/src/runtime.rs:136,146`）。该 Rust 方法不进 `CoreCommand` 枚举、不改 `CoreCommand::TAGS`（B16 自身不新增命令标签；四份 Wave 2 草案合批后最终 `CoreCommand::TAGS=36`、`CoreEvent::TAGS=44`，以审批包 §3.1 为准）、不改 `CoreEvent`、不改 `core_dtos.v1.json`。若 Wave 2 为控制改动面而由宿主通过 `CoreHandle` 只读存储句柄完成查询，也必须保证所有 `canonicalize` 与 `strip_prefix` 防线在 Rust 后端代码中执行（禁在前端做路径拼接判断）。

- **B15 与偏好读取的联动边界**：B15 读取 `notification_privacy` 同样走后端 `PreferenceKey::NotificationPrivacy`（不依赖 B11 通用前端 `get/set preference` 是否已完成——B15 只读存储偏好值即可工作；设置页若已有偏好写入接口则复用，否则不在本 DEC 内顺带扩张 B11 范围）。

### 前置门禁：依赖合规与离线缓存（施工硬前提）

在 B6（Wave 1）或 B15/B16（Wave 2）合入任何新增依赖前，必须逐项闭环：

1. **核壳彻底解耦**：所有 Tauri 插件与 OS 集成依赖**仅允许**加入 `apps/desktop-tauri` 宿主层；`crates/gridyard-core`、`gridyard-net`、`gridyard-proto`、`gridyard-storage`、`gridyard-web-portal`、`gridyard-fs-atomic` 严禁引入任何 `tauri`/`wry`/GUI/对话框/通知/opener 依赖。B16 在 `gridyard-core` 中新增的只读路径解析仅使用 `std::fs` / `tokio::fs` 与既有 `gridyard-storage` 查询接口，零 OS 子进程/Shell 调用、零 `unsafe`。
2. **`cargo-deny` 与许可审查**：对新增 crate 及**全部传递依赖**执行 `cargo deny check`（配置文件为桌面壳独立的 `apps/desktop-tauri/src-tauri/deny.toml`，现有 5 个 `MPL-2.0` 例外仅限 `cssparser`/`cssparser-macros`/`dtoa-short`/`option-ext`/`selectors`，见该文件 `32-50` 行）。已核实直接依赖与关键传递依赖许可：`tauri-plugin-notification`（`Apache-2.0 OR MIT`）、`tauri-plugin-opener`（`Apache-2.0 OR MIT`）、`notify-rust`（`MIT OR Apache-2.0`）、`open`（`MIT`）；仍须警惕 Linux `zbus`/`dbus` 与 `notify-rust` 在目标平台解析出的传递树是否引入新许可条目，严守 `DEC-009`（严禁静态链接或 vendored GPL/AGPL/LGPL）与 `DEC-014`（如带入未修改上游 `MPL-2.0`，须先登记审查），同步更新 `THIRD_PARTY_NOTICES.md` 与 SBOM（`scripts/generate_sbom.py`）。注意 `tauri-plugin-opener` 在 Linux 下依赖 `zbus = "5.9"`，`tauri-plugin-notification 2.8.1` 直接依赖 `zbus = "5"`，而 `notify-rust 4.18.2`（宿主精确钉住）依赖 `zbus ^5` 且默认 feature `z` 启用 zbus（`dbus` 为 optional feature `d` 默认不启用；锁内既有 `dbus 0.9.12` / `libdbus-sys 0.2.7` 来自 `tao 0.38.0` 而非 `notify-rust`；`apps/desktop-tauri/src-tauri/Cargo.lock` 当前尚无 `zbus`/`notify-rust`/`open`），预热拉取后须用 `cargo tree -i zbus` 核对全树仅共享单一 `zbus 5.x`、无 `zbus 6.x` 并存与重复编译。
3. **离线缓存前置（已核实 `P0-SETUP.py:1011, 1137` 与 `OPEN-04`）**：统一使用隔离 Cargo 缓存目录 **`target/phase0/cargo-home`**（环境变量 `CARGO_HOME="$PWD/target/phase0/cargo-home"`，按 `OPEN-04` 长期保留）与独立锁文件 `apps/desktop-tauri/src-tauri/Cargo.lock`；因 B6 零新增 npm 包，无需改动 `apps/web-ui/package-lock.json`。施工前必跑命令：
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo fetch --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml`
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo deny --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml check licenses`（并核对根工作区零 GUI / 零 `MPL-2.0`）
   - `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo test --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml && CARGO_HOME="$PWD/target/phase0/cargo-home" cargo clippy --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml --all-targets -- -D warnings`
   - `python3 scripts/generate_sbom.py` 并同步更新 `THIRD_PARTY_NOTICES.md`。
   若任一插件因许可冲突或离线缓存受阻，按 `Pivot` 处置并保留路径输入框过渡方案，不阻塞主线推进。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，保留 `core_dtos.v1.json` 既有字段、语义与测试不变；B16 若涉核心只读查询或 IPC 新命令，以增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改、B15/B16 均零新增错误码（决策已落定）**：不删改既有错误码；**Wave 1（`B6`）零新增错误码**（用户取消返回空列表 / `None`，路径校验复用既有 `UnsafePath` / `PermissionDenied` / `DiskPublishUnsupportedFs`）；**Wave 2（`B15`/`B16`）同样零新增规范错误码**：
   - **B15 通知**：属于后台尽力送达的提醒能力，通知宿主缺失、OS 拒绝通知权限或 `show()` 投递失败**不构成传输/会话错误码**（绝不向 `TransferFinished.error_code` 或会话终态写入通知错误，那会误报传输失败），仅做宿主内观测、降级为托盘 tooltip 计数与窗口内徽章提示，返回前端的是宿主状态标志而非新错误码。
   - **B16 定位**：失败严格复用既有规范码——`ProtocolViolation`（参数格式/索引不存在/非已保存项/非接收方向）、`HistoryStoreCorrupt`（历史库不可用或内部读取失败）、`PermissionDenied`（未设 `receive_dir` 或目录缺失/不可读）、`UnsafePath`（路径穿越、符号链接越界逃逸、目标文件已移动删除/`canonicalize` 不存在、非单段文件名）、`UnsupportedPlatform`（不支持定位的平台或 opener 平台不支持错误）、`IoError`（文件管理器 D-Bus/Shell 调用失败或超时）。复用 `crates/gridyard-proto/tests/fixtures/error_codes.v1.json`（53 码）与 `crates/gridyard-proto/src/error_code.rs`（`ErrorCode` 枚举 `ALL` 固定 53 项，`dto.rs` 既有映射测试不变），`docs/specs/02` 的 `codes`[53] 与 `core_dtos.v1.json` 在 v1.3 修订中继续零修改。
3. **不放松任何 fail-closed**：
   - 对话框返回值仍走完整路径校验，不绕过 `gridyard-fs-atomic` 无覆盖发布与 `DiskPublishUnsupportedFs` fail-closed；
   - `reveal_saved_item` 仅接受受后端解析校验的接收目录内目标，严禁接受前端自由路径、严禁打开/执行文件；
   - 通知内容默认脱敏并禁含指纹/PIN/路径；
   - Tauri capabilities 严格遵循最小权限原则：`capabilities/default.json` **零新增权限**（维持仅 `core:event:allow-listen` 与 `core:event:allow-unlisten`），`dialog`/`notification`/`opener` 全部仅由 Rust 后端直接调用不经 WebView IPC，严禁开放 `dialog:*` / `notification:*` / `opener:default` / `opener:allow-open-url` / `opener:allow-open-path`，不放宽任何 fs/shell 权限。
4. **工程不变量不变**：除既有唯一受审 FFI crate `gridyard-fs-atomic`（维持 `#![deny(unsafe_op_in_unsafe_fn)]` 且 OS FFI 仅限其内）外，其余业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，维持核壳解耦与 `gridyard-fs-atomic` 系统调用唯一隔离区；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR（先按 `AGENTS.md` §3.6 在 `DECISION-REGISTER.md` 补登 Wave 2 已批准锁定结论，再统一修订 `docs/specs/` 为 `v1.3`；版本状态行见 `docs/specs/README.md:3` 与 `04` 头部第 3 行当前均为 `FROZEN (v1.2, 2026-12-25)`）**：
  - **Wave 1（`B6`）既有修订落点（已完成于 v1.2，保持不删不改）**：`docs/specs/04-web-portal-security-and-phase1-cards.md`（§2 宿主 Rust 侧 `pick_files` / `pick_directory` 边界，见 `04:106`、§3 `WP-09` 桌面壳依赖，见 `04:120`）。
  - **Wave 2（`B15`/`B16`）v1.3 精确修订章节清单**：
    1. `docs/specs/README.md`：顶部状态行 `v1.2` → `v1.3`（日期与修订摘要补入 `DEC-027` Wave 2 `B15`/`B16`），索引表中 `02`、`03`、`04` 的说明列同步注明 v1.3 增量；§4 变更控制纪律不变。
    2. `docs/specs/02-error-codes-and-trust-states.md`：**§2.2 错误码表保持 53 个规范码零增删**（§2.2 标题 `02:25`、`codes`[53] 夹具约束 `02:220` 均不改数值），在 **§2.4 分层定名**（`02:100`）或 §4 后新增一条说明注记，明确 B15 通知失败映射到宿主降级提示（不产线协议/终态错误码），B16 定位失败在宿主 IPC 边界复用 `ProtocolViolation` / `HistoryStoreCorrupt` / `PermissionDenied` / `UnsafePath` / `UnsupportedPlatform` / `IoError` 六码映射表；`error_codes.v1.json` 与 `ErrorCode` Rust 枚举零变更。
    3. `docs/specs/03-storage-sqlite-and-backup.md`：**§3.4 `app_preferences` 封闭键集表**（`notification_privacy` 行位于 `03:144`）保持键名、2 个枚举值与默认 `"hide_content"` 不变，在该表下方补充 `notification_privacy` 与系统通知脱敏矩阵的对应关系（`hide_content` → 仅通用占位文案；`show_sender_and_count` → 仅 `device_name` + 文件数/未读数，禁文件名/正文），并注明 B16 从 `transfer_items`（`final_name`、`rel_path`、`item_state`，DDL 见 `03` §3.2）与 `transfer_sessions.direction`（`recv`/`web_recv` 才可定位，`send` 拒绝）只读解析目标，表结构、列与迁移版本号（`v1`/`v2`）均不变。
    4. `docs/specs/04-web-portal-security-and-phase1-cards.md`：
       - 头部状态行 `v1.2` → `v1.3`。
       - **§2 前端与 IPC 边界**（`04:94`，紧接 `04:106` 的 B6 选择器边界之后）新增两条边界小节：① **宿主系统通知边界（`DEC-027` B15）**——`tauri-plugin-notification = "2"` 纯 Rust 侧 `app.notification()` 发送、`capabilities/default.json` 零放宽（严禁 `notification:*` 权限）、窗口隐藏到托盘时对 `TransferOffered`/`ChatReceived` 触发、`notification_privacy` 两档脱敏矩阵与“禁指纹/PIN/路径/正文/文件名/‘安全’字样”、托盘 tooltip/菜单文本显示待处理数、未授权或投递失败降级不阻断传输；② **宿主定位目录边界（`DEC-027` B16）**——纯 Tauri IPC `reveal_saved_item`（`#[tauri::command(rename_all = "snake_case")]`，入参 `{ session_id: string(32-hex), item_index: u32 }`，返回 `Result<(), HostCommandError>`）与 `open_receive_dir`（无入参）不进入 `CoreCommand`/`CoreEvent`/`core_dtos.v1.json`，前端禁止提交 `path`（同步纠正 `apps/web-ui/desktop/bridge.ts:238-251` 现有 `{ path }` 占位签名），后端 `receive_dir`/`transfer_items` 解析 + `rel_path` 父目录拼 `final_name` + 双重 `canonicalize` 与 `strip_prefix` 组件级包含防线 + 目录缺失 `PermissionDenied` / 目标不存在或越界 `UnsafePath` 映射，以及文件定位仅调 `app.opener().reveal_item_in_dir`（`open_receive_dir` 仅对已验 `is_dir()` 目录调 `open_path(..., None)`，永不调 `open_url`、不在其他分支调 `open_path`）的硬红线、纯 Rust API 同步阻塞须由宿主外包 `tauri::async_runtime::spawn_blocking` 说明与六码错误映射表。
       - **§3 分级派单卡 `WP-09`**（`04:120`）：在桌面壳交付范围中补充 Wave 2 项——仅在 `apps/desktop-tauri` 独立 workspace 引入 `tauri-plugin-notification = "2"` 与 `tauri-plugin-opener = "2"`（纯 Rust 封装 `reveal_item_in_dir`/`NotificationExt`，零新增 npm 包、`capabilities/default.json` 零放宽、不开 `notification:*`/`opener:default`/`opener:allow-open-url`/`opener:allow-open-path` 权限），阶段归属与 `GRIDYARD_NEXT_REFORM_DECISION.md` 附录 C `C.1` 一致（Wave 2，排在 Phase 4 / Wave 1 闭环门之后）。
  - **ADR**：`docs/adr/ADR-001-architecture.md` 核壳解耦与宿主命令边界章节若有壳 IPC 清单索引，补一行纯壳侧命令指针即可，不改核心协议与信任模型。
  - 核对 `docs/decisions/DECISION-REGISTER.md`（DEC-027 行当前已存在，Wave 2 规格修订前须先更新该行摘要补上 B15 插件名/`reveal_saved_item` 纯 Tauri IPC 契约后再改 `docs/specs/`，遵守 `docs/specs/README.md` §4.1 先登记后修订）。
- **契约夹具与前端校验**：
  - 增量宿主 IPC JSON 样例夹具（`reveal_saved_item` 请求 `{ "session_id": "<32-hex>", "item_index": 0 }` 与 `HostCommandError { code, detail }` 样例，独立文件存放；`core_dtos.v1.json`、`error_codes.v1.json` 保持不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4）新增 `revealSavedItemArgsSchema` / `hostCommandErrorSchema`；`contract_parity.test.mjs` 校验宿主样例；`error_catalog.ts` 仅消费既有 6 个规范码，不新增错误码条目；同步修正 `apps/web-ui/desktop/bridge.ts:226-252`（`revealSavedItem(sessionId, itemIndex)` 去除 `{ path }`）与 `apps/web-ui/desktop/views/FilesView.tsx`、`main.tsx`、`views/types.ts` 的 `item.sessionId` / `item.fileIndex` 传参链路
  - 前端路径输入框过渡态与恢复按钮文案回归测试；通知隐私开关（`hide_content` / `show_sender_and_count`）渲染与脱敏断言
- **Rust 单测与集成测试**：
  - `reveal_saved_item` 越界拒绝测试：路径穿越（`rel_path` 或 `final_name` 注入 `..`）、`receive_dir` 外目标、接收目录内符号链接指向外部目录的逃逸拒绝、前缀相邻目录混淆（`recv` vs `recv2`）、悬空符号链接、目标文件被移动/删除（`canonicalize` 失败 → `UnsafePath`）、`receive_dir` 被删除（→ `PermissionDenied` 且不自动重建）、不存在的 `session_id` / 非法 hex / 不存在的 `item_index`（→ `ProtocolViolation`）、`item_state != Saved`（→ `ProtocolViolation`）、`direction == Send` 的外发源文件拒绝（→ `UnsafePath`）、多层子目录批次正确解析到 `receive_dir/<rel_parent>/<final_name>` 的父目录并定位成功（不执行文件）
  - B15 通知脱敏单测：固定两档文案断言输出不含指纹正则（`[0-9a-f]{16,64}`）、6 位数字 PIN 组合、路径分隔符绝对路径、`ChatReceived.body` 原文、`root_name`/`rel_path` 与“安全”二字
  - 核壳隔离检查（`gridyard-core` 等核心 crate 依赖树不含 `tauri`/对话框/通知/opener crate；桌面壳 `capabilities/default.json` 权限集合断言仅为原两项 `core:event` 权限）
  - 桌面端手动冒烟（Linux 必做：含最小化/关窗隐藏托盘、`TransferOffered`/`ChatReceived` 通知、D-Bus 通知关闭时降级、`FileManager1` 存在与缺失两态定位；Windows 安装包冒烟列入 GA 门禁；macOS 无实机条件如实标 `NotRun`/`Blocked`）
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
| 为 B15/B16 向 `capabilities/default.json` 加 `notification:default` 或 `opener:default` | 官方 `opener:default` 自带 `allow-open-url`/`allow-default-urls`，`notification:default` 开放全部 WebView 通知命令，均非最小权限；纯 Rust 侧调用本就不需要这些 WebView 权限 |
| 前端继续传 `finalPath` / `{ path }` 给 `reveal_saved_item` 或直接拼接 shell 命令调 `open`/`xdg-open` | 前端自由路径绕过后端归属校验；shell 参数拼接与 `xdg-open <file>` 回退有任意文件执行/注入风险（`tauri-plugin-opener` 的 `reveal_item_in_dir` 已规避） |
| 把 `open_receive_dir` / `reveal_saved_item` 塞进 `CoreCommand` 或为其新增第 54 个规范错误码 | 破坏 `CoreCommand` 27 命令闭集、`CoreHandle::command() -> Result<(), CoreError>` 无返回值 ack 模型与 `core_dtos.v1.json` 冻结夹具；宿主 OS 能力失败用既有六码与降级提示即可完整表达，无需扰动线协议与 Oracle 错误码契约 |
| 未完成 `cargo-deny` 与离线缓存即提前合并新依赖 | 违反 `DEC-009`/`DEC-014` 许可门禁与断网可构建纪律；须保留路径输入框过渡方案直至门禁闭环 |
