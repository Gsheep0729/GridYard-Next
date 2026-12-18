# T-001 交接收据（`P0-B1` 编译打包采样 + 原型债清偿 + `field-kit`）

- **特性分支**：`feat/t001-b1-build-and-field-kit`（基于 `main` `02e76af940bed02b7990440bd6200afdbc3fa720`，未改动 `main`，未执行 `git commit / push / merge`）。
- **完成时间**：2026-12-19。
- **修改/新增文件**：
  - 修改：`docs/phase0/workspace/checks/{P0-B1.py,P0-M3a.py,P0-M3b.py}`、`docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/icons/icon.png`、`docs/phase0/workspace/prototypes/m3a-https/src/server.rs`、`docs/phase0/workspace/prototypes/m3b-resume/src/main.rs`、`.gitignore`、`docs/STATUS.md`。
  - 新增：`docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/capabilities/default.json`、`docs/phase0/field-kit/{README.md,verify_field_reports.py,phone_b4_launcher.py,merge_p0a_survey.py,b1-linux-manual.template.json,b4-phone-manual.template.json,b2-windows-manual.template.json,b3-macos-manual.template.json,p0-a-survey.template.json}`、`docs/handoffs/T-001-handoff.md`。

## 1. 四条工作线执行命令、退出码与最终正式收据

| 门禁 / 检查 | 实际命令 | 退出码 / 状态 | 最终正式收据路径 |
| :--- | :--- | :--- | :--- |
| `P0-B1` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B1 --attempt 3` | `10` / `Blocked` | [gate.json](../phase0/results/20261218T171639441904Z-P0-B1-attempt-3-eef993730414/gate.json) |
| `P0-M3a` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-M3a --attempt 3` | `0` / `Pass` | [gate.json](../phase0/results/20261218T170454817973Z-P0-M3a-attempt-3-a6f9c0115705/gate.json) |
| `P0-B4` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B4 --attempt 3` | `10` / `Blocked` | [gate.json](../phase0/results/20261218T170605634195Z-P0-B4-attempt-3-ed64af1d6ff7/gate.json) |
| `P0-M3b` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-M3b --attempt 3` | `0` / `Pass` | [gate.json](../phase0/results/20261218T170724420116Z-P0-M3b-attempt-3-6f5ae7836917/gate.json) |
| `P0-B5` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B5 --attempt 3` | `0` / `Pass` | [gate.json](../phase0/results/20261218T170838012101Z-P0-B5-attempt-3-9de82ac03f83/gate.json) |
| `py_compile` | `python3 -m py_compile`（3 个改造检查器 + 3 个 `field-kit` 脚本） | `0` | 无语法错误；`field-kit/README.md` 共 `69` 行（≤120） |
| `verify_field_reports` | `python3 -I docs/phase0/field-kit/verify_field_reports.py --self-test` | `0` / `Pass` | 5 正向样本全过 + 12 负向样本全拒（复用真实检查器函数） |
| `phone_b4_launcher` | `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --dry-run` | `0` / `Pass` | HoL 改造前后各跑一次：拒 `0.0.0.0`/`::`/`127.0.0.1`、`stopped tasks=0`、草稿过 `P0-B4.manual_report` |
| `merge_p0a_survey` | `python3 -I docs/phase0/field-kit/merge_p0a_survey.py --self-test` | `0` / `Pass` | 6×12 Markdown、R3 分离、合成拒认、缺 `NET-06` 与违禁词全拒 |
| 模板校验 | `python3 -I docs/phase0/field-kit/verify_field_reports.py --reports-dir docs/phase0/field-kit` | `0` / `Pass` | 5/5 模板通过真实检查器结构校验 |

## 2. 关键量化指标与现场修复记录

### 2.1 工作线 A（`P0-B1` 编译 + `.deb` + X11 采样）
- **自动化检查**：`staticContract=Pass`、`typescriptStrict=Pass`、`distGenerated=true`、`cargoReleaseBuild=Pass`（离线 383 个缓存 crate）、`binaryProduced=true`、`dbusProbeExit=0`、`statusNotifierWatcherPresent=true`、`x11ProbeExit=0`、`webkitPkgConfigExit=0`、`gitIntegrity=Pass`。
- **无特权 `.deb`（`Pass`）**：
  - 产物：`target/phase0/b1-packages/gridyard-p0-b1-tauri-linux_0.1.0_amd64.deb`（`2,430,150` 字节，SHA-256 `6b399b0aedb1456df76a2e8e87e15213b0dfa64ba6e867c31a563e83e1430be9`）。
  - 二进制 SHA-256：`cf1a617ac42d22b3347b25cf3f5a77654b2918179ea946bb2661bc4af88de2d6`；`dpkg-deb --info / --contents / -x` 全 exit `0`，解包二进制哈希一致，显式声明 `Depends: libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libayatana-appindicator3-1 | libappindicator3-1`。
- **X11 真实进程树采样（`Pass`，零子孙残留、零 ACL 错误）**：
  - `coldStartMs = 1010.019 ms`（`Popen` 至 `P0-B1 UI log host-status:`）。
  - `idleRssMiB = 458.355 MiB`（`469,356 KiB`）：`gridyard-p0-b1-` (`189,524 KiB`) + `WebKitNetworkPr` (`49,244 KiB`) + `WebKitWebProces` (`230,588 KiB`)。
  - `aclErrors = []`、`processGroupAliveAfterStop = false`、`orphanPidsAfterStop = []`。
- **实测捕获并修复的缺陷**：
  1. 原有 81 字节 `src-tauri/icons/icon.png` 的 `IDAT` zlib 校验损坏导致 `gdk-pixbuf` panic（`rc=101`）；已替换为有效 131 字节 32×32 RGBA PNG。
  2. WebKitGTK 子进程收养导致 `descendants-remain-after-command`；已在 `P0-B1.py` `sample_x11_runtime` 内启用 `PR_SET_CHILD_SUBREAPER` 并显式回收。
  3. 原缺 `capabilities` 导致 `plugin:event|listen not allowed by ACL`（详见第 4 节总架构师补齐最小权限修复并复验通过）。
- **人工项**：无 `--manual-report`，`L-IME-01..L-PKG-01` 全部诚实保持 `NotRun`，整体 `Blocked / exit 10`。

### 2.2 工作线 B（`m3a` TLS HoL 与 `m3b` 7 组 SIGKILL 用例）
- **`m3a-https`（`Pass / exit 0`）**：`TlsListener` 已解耦为 `Arc<Semaphore>(16)` + `mpsc::channel(16)` + `CancellationToken` + `TaskTracker` 并发握手（每握手 ≤5s 超时，停机先等 `accept_task` 再 `tracker.close()/wait()`）；未增删依赖。
  - `tlsHolCheck = Pass`：**`tlsHolElapsedSec = 0.043474 s`**（< 1.0s，挂起无 ClientHello TCP 连接期间合法 `GET /health` 返回 200）。
  - `full.deltaKiB = 536`（≤65536 KiB / 64 MiB）；`cut.cleanupMs = 1.281514 ms`（≤500 ms）；`stillLockedSec = 59.942`、`unlockedSec = 60.092`；`server.exitCode = 0`、`{"event":"stopped","tasks":0}`。
- **`P0-B4`（`Blocked / exit 10`）**：`desktopChrome = Pass`（`Google Chrome 142.0.7444.175`，31B）、`desktopFirefox = Pass`（`Mozilla Firefox 143.0.3`，32B）；`WEB-TLS-01/02`、`WEB-AUTH-01`、`WEB-HTTP-01` 全 `Pass`；`serverDrain = Pass`；`androidChrome` / `iosSafari` 保持 `NotRun`。
- **`m3b-resume`（`Pass / exit 0`）**：`data.part.meta` 反序列化失败改为 `reason="corrupted_meta"`、`offset=0` 清理重传；全部 **7/7** 组 SIGKILL 用例 `byteEqual=True` 且 `.part`/`.part.meta` 已清理：
  - `same` (`resume`, `start=1500000000`, `3000000000B`)
  - `mtime` (`manifest_mismatch`, `start=0`, `3000000000B`)
  - `size` (`manifest_mismatch`, `start=0`, `3000000001B`)
  - `content` (`manifest_mismatch`, `start=0`, `3000000000B`)
  - `same_mtime_content` (`manifest_mismatch`, `start=0`, `3000000000B`, `mtimeEq=True`, `sizeEq=True`, `rootEq=False`)
  - `ttl` (`expired`, `start=0`, `3000000000B`)
  - `corrupted_meta` (`corrupted_meta`, `start=0`, `3000000000B`)

### 2.3 工作线 C & D（`field-kit` + `P0-B5` + 仓库卫生）
- **`P0-B5`（`Pass / exit 0`）**：6 个 Cargo 原型 `cargo-deny` 与 frontend `license-checker` 全部 exit `0`（`[0,0,0,0,0,0,0]`）；`gitInvariance` True。
- **归档与卫生**：
  - 本轮被覆盖的 2 个 `P0-B1` 旧 attempt 目录已移至 `target/phase0/archive/`（`20261218T170027941822Z-P0-B1-attempt-3-648f66281a1b`、`20261218T170301682563Z-P0-B1-attempt-3-b6378fda83d2`）；本轮重跑的 5 项门禁在 `docs/phase0/results/` 下各仅新增 **1** 份最终正式目录（既有 Git 跟踪的历史基线目录原样保留以避免 `main` 差异噪点，待总架构师合并时替换）。
  - 6 份核心基线 SHA-256 与 `docs/STATUS.md` 第 3 节完全一致；`dist/` 与 `.deb` 未被跟踪；`crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`、`docs/decisions/` 零改动。
  - **需注意未跟踪构建产物**：`tauri-build` 自动生成 `docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/gen/schemas/`（`acl-manifests.json`、`capabilities.json`、`desktop-schema.json`、`linux-schema.json`），当前 `.gitignore` 仅忽略 `apps/desktop-tauri/src-tauri/gen/schemas/`，本轮未越白名单改 `.gitignore`，请总架构师合并前裁决。

## 3. 未覆盖项（诚实边界）

1. `cargo-clippy` 未安装于当前隔离工具链（`error: no such command: clippy`），故 `m3a-https` / `m3b-resume` / `b1-tauri-linux` 本轮仅通过 `cargo build --release --locked --offline`（无警告）未跑 `clippy`。
2. `P0-B1` 6 项人工 GUI 实测（X11/Wayland IME、GNOME/KDE 托盘、Nautilus/Dolphin 拖拽、无开发环境干净机）、`rpm` 与 `AppImage`（宿主无 `rpmbuild`/`appimagetool`）。
3. `P0-B4` 真实 Android Chrome / iOS Safari 指纹核验与 Chrome headless 无焦点剪贴板限制。
4. `P0-A` 校园实网 `NET-01..06` 及 `P0-M2/B2/B3` Windows/macOS 实机（已备好 `docs/phase0/field-kit/` 供外带收口）。

## 4. 总架构师查收优化记录（2026-12-19）

1. **修复 Tauri 2 运行期 ACL 拒绝**：新增最小权限 `capabilities/default.json`（仅授权 `main` 窗口 `core:event:allow-listen` / `allow-unlisten`），重跑 `P0-B1` 后 `runtime.stderr.log` 仅含 `ready` 与 `host-status`（`aclErrors=[]`）。
2. **修复 `phone_b4_launcher.py` 阻塞风险与 `P0-B1.py` 校验**：将 `run_interactive` 改为直写 `server.stderr.log` 消除 `PIPE` 缓冲区写满阻塞；在 `P0-B1.py` 增加 `aclErrors` 硬性 Fail 门禁与 `.deb` 就绪文案同步；在 `.gitignore` 新增 `**/src-tauri/gen/` 屏蔽构建 schema 产物。
