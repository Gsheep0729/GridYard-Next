# T-025 三端 CI 全绿修雷、Win/macOS 全仓可移植性清扫与 T-024 尾项收口交接单（执行单 #10）

- **日期**：2026-12-25
- **分支 / 基线**：`feat/t025-ci-3os-green-and-crossplatform-sweep`（切自干净 `main @ cd1c1cd`；未执行 `git commit`/`push`/`merge`/`rebase`）
- **总体结论**：**`Pass`**（Stage A–D Linux 本机全量闭环；根 7 crate 离线门禁全绿、桌面壳 `19/19` 单一 `zbus v5.19.0`、前端 `85/85` G1–G14=0、`P0-SETUP` 6/6、`render_brand_icons.py --self-test` 2/2、`generate_sbom.py --self-test` 7/7、定向 6 图复评 `0B/0M/2m`、`.deb` `8,584,964 B` SHA `925dc520abaa` + 隔离冒烟 `ok=true`；未执行 `git commit`/`push`/`merge`/`rebase`；远端 GitHub Actions 3/3 实绿待总控推送后复查）

## 1. 分阶段执行矩阵

### Stage A — 根治三端 CI 故障 + 全仓 Rust `1.101.0` & Win/macOS `#[cfg]` 清扫：`Pass`（Linux 本机验证；远端 3/3 实绿待总控推送后复查 GitHub Actions）
- **A1 Windows 图标权限校验（`scripts/render_brand_icons.py`）**：
  - 新增 `should_check_posix_mode()`（`os.name == "posix"`），为 `verify_ico`、`verify_icns`、`check_icons` 增可选 `check_mode` 参数；非 POSIX 下仅跳过 `mode == 0o644` 比较并在输出 JSON 标注 `modeCheckSkipped: true`，其余存在性、大小、RGBA 尺寸、ICO/ICNS frame/chunk 与 SVG SHA-256 仍严格校验；`render_icons()` 保留 `chmod(0o644)` 保护 Linux `.deb` 权限。
  - 新增 `--self-test`（2 用例：POSIX 拒绝 `0o666` / 模拟非 POSIX 放行 `0o666` 且 `modeCheckSkipped: true`；模拟非 POSIX 仍拒绝篡改 SVG 与截断 ICO）。
  - 验证：`python3 -I scripts/render_brand_icons.py --check` exit 0；`python3 -I scripts/render_brand_icons.py --self-test` **`2/2 OK`**。
- **A2 Rust `1.101.0` `clippy::unnecessary_box_pin` 清扫（全仓 10 处：改 6 处、留 4 处）**：

| # | 文件与行号 | 原写法 / 场景 | 处置 | 理由 |
| :--- | :--- | :--- | :--- | :--- |
| 1 | `crates/gridyard-core/src/shutdown.rs:372` | 局部测试 `async` block | 改 `std::pin::pin!` | 局部栈 pin，无需堆分配 |
| 2 | `crates/gridyard-core/src/shutdown.rs:392` | 局部测试 `async` block | 改 `std::pin::pin!` | 局部栈 pin，无需堆分配 |
| 3 | `crates/gridyard-core/src/shutdown.rs:408` | 局部测试 `async` block | 改 `std::pin::pin!` | 局部栈 pin，无需堆分配 |
| 4 | `crates/gridyard-core/src/shutdown.rs:443` | 局部测试 `PanicOnPoll` | 改 `std::pin::pin!` | 局部栈 pin，无需堆分配 |
| 5 | `crates/gridyard-web-portal/src/upload.rs:861` | 局部测试 `watch.synchronize()` | 改 `std::pin::pin!` | 局部栈 pin，无需堆分配 |
| 6 | `crates/gridyard-core/tests/core_e2e.rs:491` | `enqueue_history_write` 局部 `future`（特批单行） | 改 `std::pin::pin!` | 局部栈 pin，断言零改动 |
| 7 | `crates/gridyard-core/src/shutdown.rs:115` | `Option::map` 返回 `Pin<Box<...>>` | 保留 | 需跨出闭包生命周期 |
| 8 | `crates/gridyard-core/src/shutdown.rs:120` | `Option::map` 返回 `Pin<Box<...>>` | 保留 | 需跨出闭包生命周期 |
| 9 | `crates/gridyard-web-portal/tests/common/mod.rs:216` | `match cert` `Some` 分支 `connect_tls` | 保留 | 与 TCP 分支不同具体类型，擦除为 `Pin<Box<dyn Stream>>` |
| 10 | `crates/gridyard-web-portal/tests/common/mod.rs:217` | `match cert` `None` 分支 `TcpStream::connect` | 保留 | 与 TLS 分支不同具体类型，擦除为 `Pin<Box<dyn Stream>>` |

  > 注：`apps/desktop-tauri/src-tauri` 全量搜索 `Box::pin(` 为 `0` 处。

- **A3 `import_memory.rs` 及全仓实证 Win/macOS `#[cfg]` 缺陷清扫（12 文件最小修补，含 Stage B 合并修补的 `ipc.rs`）**：
  1. `crates/gridyard-storage/tests/import_memory.rs`（L15, L17, L19, L20）：`mod common;`、`use std::fs;`、`use common::TempDir;`、`use gridyard_storage::{...};` 补 `#[cfg(target_os = "linux")]`。
  2. `crates/gridyard-fs-atomic/tests/journal_bounds.rs`（L15, L17, L18, L20, L22, L25）：`mod common;`、`use std::fs::{self, OpenOptions};`、`use std::io::Write;`、`use gridyard_fs_atomic::{CompatJournal, PublishError};`、`use common::TempDir;`、`fn peak_rss_kib()` 补 `#[cfg(target_os = "linux")]`。
  3. `crates/gridyard-storage/tests/shutdown_drain.rs`（L16, L18, L20, L21–24, L27）：`mod common;`、`use std::sync::Arc;`、`use common::*;`、`use gridyard_storage::{...};`、`fn peer_id` 补 `#[cfg(target_os = "linux")]`。
  4. `crates/gridyard-net/tests/relay_multiprocess.rs`：`mod support;` 补 `#[cfg(target_os = "linux")]`；将 Linux 专用导入、常量、类型、辅助函数与 `child_process_entry_impl` / `run_three_process_relay` 包入 `#[cfg(target_os = "linux")] mod linux_impl`，顶层保留 `--exact child_process_entry` 测试入口与非 Linux 跳过入口。
  5. `crates/gridyard-core/tests/t014_core_regressions.rs`（L14, L16–21）：仅 `#[cfg(unix)]` 测试使用的 `NetEvent`/`TransferUpdate`/`ChatMsg`/`ErrorCode`/`SessionId`/`EntryCounts`/`TransferState`/`PortalEvent`/`oneshot` 补 `#[cfg(unix)]`。
  6. `crates/gridyard-storage/src/util.rs`（L4, L99）：移除顶层 `Permissions` 导入，Unix `#[cfg(unix)]` 内改用 `fs::Permissions::from_mode(0o600)`。
  7. `crates/gridyard-storage/tests/corrupt_isolation.rs`（L21）：拆分 `#[cfg(unix)] use gridyard_storage::StorageError;`。
  8. `crates/gridyard-web-portal/src/auth.rs`（L56）：`const SECRETS_FILE_MODE: u32 = 0o600;` 补 `#[cfg(unix)]`。
  9. `apps/desktop-tauri/src-tauri/src/single_instance.rs`（L5）：拆分 `#[cfg(not(windows))] use std::path::PathBuf;`。
  10. `crates/gridyard-storage/tests/single_instance_lock.rs`（L200, L285）：`storage.shutdown();` 后补 `drop(storage);` 以释放 `SingleInstanceLock`（避免 Windows 重开 `&second` 失败）；`gridyard.lock` 存在断言补 `#[cfg(unix)]`。
  11. `crates/gridyard-fs-atomic/src/platform/windows.rs`（`acquire_lock`）：调用 `CreateMutexW` 前校验 `app_data_dir` 存在且为目录（对齐 `process_lock.rs` 契约与 `tests/lock.rs:105`），未改动冻结规格 `03` §8 的 `MUTEX_NAME`。
  12. `apps/desktop-tauri/src-tauri/src/ipc.rs`（Stage B 合并修改）：`sanitize_picked_path_accepts_clean_absolute_and_rejects_traversal` 中 `/tmp/*` 断言补 `#[cfg(not(windows))]` 并新增 `#[cfg(windows)]` `C:\Temp\sample.txt` 等用例。
- **架构级异常上报（不越界改红线 `docs/specs/03-storage-sqlite-and-backup.md` §8）**：
  - `03` §8 锁定 Windows 单实例互斥量为全局固定名 `Local\GridYard-Next.SingleInstance`（不区分 `app_data_dir`），导致 `windows-latest` CI 跑 `cargo test --workspace` 时，同进程多节点 `CoreRuntime` 集成测试（`t014`/`t015`/`t019`/`t023`）与并发 `Storage::open` 测试会互抢互斥量报 `AnotherInstanceRunning`。
  - 备选方案待总控拍板：**方案 A**：修订 `DEC-020` / `03` §8，按规范化 `app_data_dir` 哈希派生互斥量名（与 `single_instance.rs` Windows 命名管道隔离口径对齐）；**方案 B**：保留生产固定名，仅增测试专用隔离开关 + `--test-threads=1`。
- **A4 `scripts/generate_sbom.py` Windows 兼容修补与 CI YAML 审阅**：
  - `run_cargo_metadata` 与 `run_npm_licenses` 补充 `encoding="utf-8"`（修复 Windows 下 `python3 -I` 默认 `cp1252` 解码风险）。
  - `resolve_license_checker` 在 `os.name == "nt"` 时优先查找 `.cmd` / `.exe`，避免 Git Bash 下误选中 POSIX shim；新增 `build_license_checker_cmd()` 对 Windows `.cmd`/`.bat` 走 `cmd.exe /c`，并补充双分支单测。
  - 验证：`python3 -I scripts/generate_sbom.py --self-test` **`7/7 OK`**。
  - `.github/workflows/ci.yml` 与 `.github/workflows/release.yml` 只读审查无额外必挂缺陷，保持原样。
- **检查点编译验证**：`cargo check --workspace --all-targets --offline` exit 0（4.30s）。

### Stage B — 收口 `T-024` 1 项视觉 MINOR 与 5 项低优纵深防御：`Pass`
- **视觉 MINOR（唯一 1 项）**：`apps/web-ui/desktop/styles.css` 新增 `.gy-btn-link:disabled { color: var(--gy-text-secondary); text-decoration: none; cursor: not-allowed; }`。
- **5 项低优纵深防御（5/5）**：
  1. `apps/web-ui/desktop/clipboard_card.ts`：新增 `MAX_CLIPBOARD_CARD_CHARS = 512`，在 `rawText.trim()` 前做 O(1) 早期长度拦截。
  2. `apps/web-ui/desktop/clipboard_card.ts`：移除 `ClipboardCardCandidate` 未消费字段 `rawText`（保留 `normalizedKey` 与 `decoded`）。
  3. `apps/web-ui/desktop/clipboard_card.ts` + `main.tsx`：新增 `probeClipboardConnectCard()` 三态返回（`match` / `empty_or_other` / `unavailable`），重聚焦读到空文本或非名片时自动 `setClipboardCard(null)` 收起既有提示条，读权限不可用/报错时保持静默。
  4. `apps/web-ui/desktop/settings/quota_format.ts` + `PreferencesSection.tsx`：导出 `QUOTA_UNALIGNED_HINT`（「原值非整倍数，保存后将按当前单位取整」）与 `isQuotaInputUnaligned()`，输入框下方轻量非阻断 `role="note"` 提示。
  5. `apps/desktop-tauri/src-tauri/src/ipc.rs`：`\\?\UNC\` 分支新增拒单点段 `.` 校验，并同步补全单点段 UNC 回归用例与 `sanitize_picked_path` Windows/Unix 双分支单测。
- **同步单测与检查点**：`apps/web-ui/tests/clipboard_card.test.mjs`、`quota_format.test.mjs` 更新；前端 `typecheck + build --check-portal + node --test` **`85/85 pass`**（G1–G14 = `0`）；桌面壳 `cargo test --offline` **`19/19 pass`**。

### Stage C — 只读审计 `platform/windows` 与 `platform/macos` 启动脚本差异：`Pass`（仅 `git show` 只读查阅，未切分支或改写）

| 目标分支 | 关键差异与同步更新清单（供总控在 CI 3/3 实绿后一步合并刷新） |
| :--- | :--- |
| **共同项（Win + macOS）** | ① 基线 SHA 停留在 `main @ 6002382`，合并后须刷新启动单顶部 `main` SHA 与功能摘要（Wave 1/2 + 5 入口 IA + 剪贴板名片 + T-025 CI 修绿）；② **`setup_windows.ps1` 与 `setup_macos.sh` 均未设 `CARGO_NET_OFFLINE=false`**（根 `.cargo/config.toml` 默认 `offline = true`），新机无 `target/phase0/cargo-home` 时首次 `cargo clippy` 会失败（打包脚本已设，启动脚本须对齐）；③ 补根仓零 GUI `cargo tree --locked -e normal` 断言与 `generate_sbom.py --online --check-licenses` 预检，Python 调用统一加 `-I` 并顺跑 `render_brand_icons.py --self-test`；④ 启动单补 Wave 1/2 新增桌面插件实机核验项（`tauri-plugin-dialog`、`tauri-plugin-opener`、`tauri-plugin-notification`），并注明 `zbus v5.19.0` 仅限 Linux 桌面壳。 |
| **`platform/windows`** | ① **关键 Bug**：`scripts/setup_windows.ps1:369` 仍写 `node --test tests\*.test.mjs ...`，PowerShell 不为外部命令展开通配符（`package_windows.ps1:75-76` 已改 `Get-ChildItem` 数组展开），合并后须同步修掉；② 标注 `Local\GridYard-Next.SingleInstance` 固定互斥量与多节点 `CoreRuntime` 并发测试潜在冲突（待总控拍板方案 A/B）。 |
| **`platform/macos`** | ① 确认 `setup_macos.sh` 与 `package_macos.sh` 的前置工具（`hdiutil`/`codesign`/`lipo`）一致；② 启动单补 macOS 通知中心权限、Finder 定位（`tauri-plugin-opener`）及 `1.x` 轨道 `glass` 材质实机核验提示。 |

### Stage D — 全栈离线门禁 + 定向视觉复评 + `.deb` 复打冒烟：`Pass`
- **根 7 crate 离线门禁**（`CARGO_HOME="$PWD/target/phase0/cargo-home"`）：
  - `cargo fmt --all -- --check`：`PASS`
  - `cargo clippy --workspace --all-targets --offline -- -D warnings`：`PASS`（`1.50s`）
  - 3 组 feature clippy（`gridyard-fs-atomic --features audit-guard`、`gridyard-net --features audit-guard`、`gridyard-web-portal --features test-util`）：全 `PASS`
  - `cargo-deny --offline --locked check licenses`：`licenses ok`
  - `cargo tree --offline --locked -e normal`：`ROOT_TREE_ZERO_GUI_OK`
  - `cargo test --workspace --offline`：`PASS`（exit `0`；日志 `target/p1-meta/t025-root-test.log`）
- **桌面壳离线门禁**（`apps/desktop-tauri/src-tauri`）：
  - `cargo fmt -- --check`（在 `src-tauri` 内执行以匹配 edition 2021）：`PASS`
  - `cargo clippy --all-targets --offline -- -D warnings`：`PASS`（`1.88s`）
  - `cargo test --offline`：**`19/19 pass`**（`0.02s`）
  - `cargo tree --offline --locked -i zbus`：单一 **`zbus v5.19.0`**
  - `cargo-deny --offline --locked check licenses`：`licenses ok`
- **跨平台脚本、YAML 与前端门禁**：
  - `python3 -I scripts/render_brand_icons.py --check`：`PASS`；`--self-test`：**`2/2 OK`**
  - `python3 -I scripts/generate_sbom.py --self-test`：**`7/7 OK`**
  - `bash -n scripts/*.sh`：`PASS`；`.github/workflows/{ci,release}.yml` `yaml.safe_load`：**`YAML_OK`**
  - `P0-SETUP.py` `BASELINES` 核验：**`BASELINES_OK=6/6`**
  - `cd apps/web-ui && node scripts/typecheck.mjs && node scripts/build.mjs --check-portal && node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`：**`85/85 pass`**（14 suites，0 fail，G1–G14 = `0`）
- **定向视觉截图核验与独立读图复评**（主会话零读 PNG；`target/p1-meta/t025/capture_targeted.py` 生成 6 图至 `target/p1-meta/t025/screenshots/`，`verify` `ok=true, expected=6, present=6, issues=[]`，DOM 探针证实 `.gy-btn-link:disabled` 浅色 `rgb(66, 75, 89)` / 深色 `rgb(182, 191, 205)`、`textDecorationLine: none`、`cursor: not-allowed`、`hintFound: true`、`overflow: false`；独立只读子代理 `da946a55-6b62-42ff-8172-b257b2a5015d`）：
  - **结论**：**`BLOCKING=0 / MAJOR=0 / MINOR=2`**（两处 T-025 改动浅/深色、`1280×800`/`760×540` 全过；零「安全」/G1/G2/G3/Emoji 泄漏）。
  - **2 项非阻断既有观感 MINOR（留后续可选迭代）**：① `1280×800` 下「文件管理」禁用提示位于左侧路径下方，与最右侧「更改目录」横向间距较远（`760×540` 已自然紧邻）；② `settings` 续传配额/保留小时数字框在 `1280×800` 略宽，及建议后续确认顶部接收目录路径字体是否命中 `--gy-font-mono`。
- **Linux `.deb` 复打与隔离冒烟**（`bash scripts/package_linux.sh`，零警告，exit `0`；日志 `target/p1-meta/t025/package_linux.log`）：
  - `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`：**`8,584,964 B`**，SHA-256 **`925dc520abaa4d1b91e78b93fb11c27f76855aeba4a60b4f3bbc2b3223a2b2f6`**（`925dc520abaa`）。
  - 二进制 SHA-256：`0f760252f7fce9cdfe25bedce0abb0bed6364d14cb6adf5ccc66ae3f050f5be9`（`extractedShaMatch=true`）；`ldd` **`127` 已链 / `0` 缺**；4 图标全 `Pass`；4 合规文档全 `Pass`（`docDirMode=0o755`）。
  - `target/dist/linux/sbom.json`：**`128,700 B`**，SHA-256 `65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b`（`corePackages=164/157 ext`, `tauriPackages=509/502 ext`, `npmChecked=10`, `licenseViolations=[]`, `status=Pass`）。
  - `bash target/p1-meta/t025/smoke.sh` → **`ok=true`**（`1276ms`）：`activate.sock` **`0o600`**、`ipc/` **`0o700`**、单实例二开 exit `0`（`104ms`）、`SIGTERM` 优雅退出 exit `0`（`45ms`）、`strayProcs=0`、`secretLeaked=false`（全隔离临时目录，未触碰宿主机用户实例）。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 定向 [Pass]（`0B/0M/2m`） | 760×540 定向 [Pass]（`0B/0M/0m`） | 门户 390×844 [NotRun]（本轮未改门户，沿 T-024 `0B/0M/0m`）
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass（前端 `85/85` G1–G14=0）
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass
- 文件管理 B18 专项（禁用态链接按钮中性弱化）：Pass
- 5 类高危异常流覆盖（未做 63 格机械断言）：Pass（未回归；沿 T-024 §4.2）
- 回写 `DESIGN.md` Anti-Patterns 条目：无新增（未改红线 `docs/design/*`）

## 2. 未覆盖 / Blocked / NotRun（诚实五态）
- **远端 GitHub Actions `CI Matrix` 3/3 实跑复验**：**`NotRun`**（本轮严禁 `commit`/`push`，待总控合入推送后复查）。
- **Windows / macOS 实机与交叉目标 `cargo check`**：**`NotRun` / `Blocked`**（本机仅装 `x86_64-unknown-linux-gnu`）。
- **校园实网 `P0-A` / iOS Safari `P0-B4` / `dpkg -i` 全流程**：**`NotRun` / `Blocked`**。

## 3. 红线核验与待拍板异常
- **红线核验**：分支 `feat/t025-ci-3os-green-and-crossplatform-sweep`，`HEAD=cd1c1cd`（未执行 `commit`/`push`/`merge`/`rebase`）；`git diff --name-only` 仅含 24 个白名单代码/测试/脚本文件 + 本文 + `docs/STATUS.md`（仅顶部与 §1.3）；`crates/gridyard-core/tests/core_e2e.rs` 仅 `L491` 单行 `Box::pin` → `std::pin::pin!`。
- **需总控拍板的唯一异常**：`docs/specs/03-storage-sqlite-and-backup.md` §8 锁定 Windows 单实例互斥量为全局固定名 `Local\GridYard-Next.SingleInstance`，在 `windows-latest` CI 跑 `cargo test --workspace` 时会导致同进程多节点 `CoreRuntime` 集成测试（`t014`/`t015`/`t019`/`t023`）与并发 `Storage::open` 测试互抢报 `AnotherInstanceRunning`（详见 Stage A3 方案 A/B）。
- **建议总控验收提交说明**：`fix(ci): T-025 cross-platform 3-OS CI fixes, Rust 1.101 box_pin/cfg sweep, and T-024 minor follow-ups`

## 4. Run `#16`（`a39ea29`）实测复盘与二次修绿
- **Run `#16`（ID `51800329804`，`main @ a39ea29`）**：**Linux 已全绿（`success`，9m 34s）**；Run `#15` 全部 3 个阻断错误已根除。
- **新暴露的 2 个故障 + 1 组提前拦截的 Windows 必挂点**：
  1. **Windows `scripts/generate_sbom.py:522`**：`test_build_license_checker_cmd_windows_and_posix` 在 Windows 上 `Path("/usr/bin/license-checker")` 渲染为反斜杠 `\\usr\\bin\\license-checker` 导致字面量断言失败 → 改为与 `str(posix_checker)` / `str(win_*)` 对比（本地已通过 POSIX 自测与 `PureWindowsPath` 模拟校验）。
  2. **macOS `crates/gridyard-core/tests/core_e2e.rs:{817,1768,1775,1782}`**：`oracle_1_to_5_real_components` 超时等待 `TransferReq`、`oracle_6_to_10_core_trust_r3_relay_web_and_shutdown` 报 `r3.connection_established == false`，根因是 macOS `lo0` 默认仅配置 `127.0.0.1` 而测试使用了 `127.0.0.2..11`（`NetNode` 本身已绑通配地址，各端点端口互异）→ 全部改为 `Ipv4Addr::LOCALHOST`（本地 `cargo fmt`、`clippy -D warnings`、`core_e2e` **4/4 pass in 3.11s**）。
  3. **提前拦截 Windows 前端测试必挂点（8 文件）**：`apps/web-ui/tests/{clipboard_card,components,connect_card,contract_parity,qr,quota_format,relay_invite,static_hygiene}.test.mjs` 的 10 处动态 `import(<绝对路径>)` 统一包裹 `pathToFileURL(...).href`（防 Node.js Windows `ERR_UNSUPPORTED_ESM_URL_SCHEME`）；`static_hygiene.test.mjs:77` `file.includes("/dist/")` 改 `file.replaceAll("\\", "/").includes("/dist/")`（防 Windows 反斜杠漏判 bundled JS）。
- **仍需观察**：Windows Run `#17` 通过前端与 SBOM 后若进入 `cargo test --workspace`，仍可能触发 `docs/specs/03-storage-sqlite-and-backup.md` §8 锁定的全局固定互斥量 `Local\GridYard-Next.SingleInstance` 冲突（待用户拍板方案 A/B）。

## 5. Run `#17`（`e42a6c7`）实测复盘与三次修绿
- **Run `#17`（ID `51802197265`，`main @ e42a6c7`）**：**Linux 连续全绿（`success`，8m 51s）**；Windows 已通过图标、SBOM 自测、`npm ci` 与 `typecheck`；macOS 已通过全部 `core_e2e`（4/4）与 `t019_wave1` 3/4。
- **新暴露的 2 个精确根因与修复**：
  1. **Windows `apps/web-ui/scripts/build.mjs --check-portal` CRLF 漂移**：`index.html`（`70405 vs 70409 B`，差 4 LF）与 `panel.js`（`117712 vs 117713 B`，差 1 LF），精确对应 Windows `core.autocrlf=true` 把 LF 转成 CRLF（仓内 `index.html` 为 `68532 B / 1877 LF`、`panel.js` 为 `117712 B / 1 LF`）→ 新增 `.gitattributes`（`* text=auto eol=lf`；`*.ps1`/`*.bat`/`*.cmd` 保留 `crlf`；图片/归档标记 `binary`）。
  2. **macOS `crates/gridyard-core/tests/t019_wave1.rs:455` 端口回退未触发**：测试占用 `0.0.0.0:first_port`，而 `crates/gridyard-net/src/node.rs::bind_listener` 直接绑定 `[::]:port`（`IPV6_V6ONLY = false`）；macOS/BSD 与 Windows 双栈下两者可同时绑定成功，导致未回退到 `port + 1`（同隐患亦影响 `relay_tickets.rs:157` 与真实跨平台运行）→ 在 `bind_listener` 对非零端口先探测 `0.0.0.0:port` 与 `127.0.0.1:port`（仅遇 `AddrInUse` 跳过）。

## 6. Run `#18`（`1e360ce`）实测复盘与四次修绿
- **Run `#18`（ID `51803743482`，`main @ 1e360ce`）**：**Linux 连续全绿（`success`，8m 54s）**；**Windows 已全过图标、SBOM 自测、`npm ci`、`typecheck`、`build --check-portal`、全部 85 前端测试、SBOM/license 与 `cargo fmt`**；**macOS 已全过 `gridyard-core`（含 `core_e2e` 4/4 与 `t019_wave1` 4/4）与 `gridyard-fs-atomic`**。
- **新暴露的 2 个精确根因与顺手预修**：
  1. **Windows `clippy::needless_return`**：`crates/gridyard-net/src/identity.rs:299` 与 `crates/gridyard-net/src/transfer/meta.rs:1139` 的 `#[cfg(windows)]` 末行 `return Ok(());` 改为 `Ok(())`；全仓 `#[cfg(windows)]` 复扫再预修 `crates/gridyard-core/src/wave2.rs:180` 末行多余 `return`。
  2. **macOS `crates/gridyard-net/tests/relay_tickets.rs:59` `listen_candidates_exhausted`**：测试原先从 macOS 临时端口段（`49152..=65535`，顺序递增分配）拿 `preferred`，随后同进程 `host`/`a`/`b`/`direct()` 与并行用例 `unjoined_invites_...` 连续占满 `preferred + 1..=8` → 新增 `reserve_occupied_port_with_free_window()` 在非临时段 `20_000..=30_000` 挑选连续空闲窗口并保持 `127.0.0.1:preferred` 占用。

## 7. Run `#19`（`80cfa23`）实测复盘与五次修绿
- **Run `#19`（ID `51806193192`，`main @ 80cfa23`）**：**Linux 连续全绿（`success`，10m 42s）**；**macOS 已全过 `gridyard-net`（含 `relay_tickets`）、`gridyard-proto`、`gridyard-server`、`gridyard-fs-atomic`、`gridyard-core` 与 `gridyard-storage` 单测**；**Windows 已全过 `gridyard-net`/`core`/`proto`/`fs-atomic`/`web-portal`/`server` 库与前后端门禁**。
- **新暴露的 2 个精确根因与顺手预修**：
  1. **Windows `crates/gridyard-storage/tests/common/mod.rs:78` `unused_variables`**：`make_writable(dir: &Path)` 仅在 `#[cfg(unix)]` 分支使用 `dir`（阻断 `trust_store`/`corrupt_isolation`/`history_schema` 三个测试目标编译）→ 补 `#[cfg(not(unix))] let _ = dir;`。
  2. **macOS `crates/gridyard-storage/tests/compat_journal.rs:49` `/var` → `/private/var` 符号链接不一致**：`Storage::open` 对 `app_data_dir` 调用了 `fs::canonicalize`，因此 `journal.path` 与 `storage.lock_path()` 均为 `/private/var/...`，而测试用未规范化的 `dir.path()` → `compat_journal.rs:49` 与预查到的同款隐患 `single_instance_lock.rs:{53,177}` 统一补 `.canonicalize().unwrap()`。
