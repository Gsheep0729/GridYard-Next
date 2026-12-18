# 任务卡 T-001：`P0-B1` Linux 编译打包采样 + 原型架构债清偿 + 现场外带实测工具箱

- **任务编号**：`T-001`（v2 升级版）
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t001-b1-build-and-field-kit`
- **对应交接路径**：`docs/handoffs/T-001-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（4 条工作线并行/递进收口）**：
  1. **工作线 A（`P0-B1` 全链路离线编译 + `.deb` 组装验证 + X11 进程树采样）**：在已就绪的 `webkit2gtk-4.1 2.52.6` / `gtk+-3.0 3.24.41` / `ayatana-appindicator3-0.1 0.5.90` 环境下跑通 383 个缓存 crate 离线 release 编译；使用 `dpkg-deb` 无特权组装与解压验证 `.deb` 安装包；并在真实 X11 会话中采样冷启动耗时（ms）与完整进程树空闲 `VmRSS`（MiB）。
  2. **工作线 B（清偿 Phase 0 已审计发现的 2 项原型架构债）**：消除 `m3a-https/src/server.rs` Accept 环路的 TLS 握手队头阻塞（HoL DoS）并补入 `P0-M3a.py` `tlsHolCheck` 回归 + 重跑 `P0-M3a` / `P0-B4`；修复 `m3b-resume/src/main.rs` 在 `.part.meta` 截断损坏时的崩溃缺陷并扩充 `P0-M3b.py` 至 7 组 SIGKILL 用例。
  3. **工作线 C（生产级 `docs/phase0/field-kit/` 外带实测与回填工具箱）**：在 `docs/phase0/workspace/` 之外建立纯 Python 标准库（`python3 -I`）现场实测包，提供 20 分钟实操手册、5 份模板、直接调用现有检查器真实校验函数的 `verify_field_reports.py`、手机 `P0-B4` 局域网启动助手 `phone_b4_launcher.py` 及 `P0-A` 合并渲染器 `merge_p0a_survey.py`。
  4. **工作线 D（全量自动化回归与 `P0-B5` 许可复核）**：完成全部新改脚本的 `py_compile`、工具箱 `--self-test` / `--dry-run`、重跑 `P0-B5` 确认零退化，并守住仓库卫生与只读禁区。
- **对全局的作用**：一次到位打通 Linux 桌面宿主真实编译/打包/资源观测链路、还清 M3a/M3b 关键健壮性技术债、并将剩余 6 项跨端/真机/校园现场门禁压缩成零猜测、可直接落库校验的执行包，为集中签收 Phase 0 并解锁 Batch 2 规格（`docs/specs/`）奠定坚实基线。

---

## 2. 宿主实情、分支与隔离环境约定

1. **已核实的宿主机事实**：
   - 已安装系统开发依赖：`webkit2gtk-4.1`（`2.52.6`）、`gtk+-3.0`（`3.24.41`）、`ayatana-appindicator3-0.1`（`0.5.90`）、`dpkg-deb`、`/usr/bin/patchelf`。
   - **未安装且严禁本轮安装**：`rpmbuild`、`appimagetool`、`cargo-tauri`（`.deb` 由脚本/命令直接通过 `dpkg-deb --build --root-owner-group` 组装，不得试图安装 `cargo-tauri`）。
2. **分支隔离**：从当前 `main` 新建特性分支 `feat/t001-b1-build-and-field-kit` 施工；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
3. **Rust / Cargo 隔离环境**（调用 `cargo` / `rustc` 时必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
4. **已登记隔离扫描工具**：`target/phase0/tools/bin/cargo-deny`、`target/phase0/tools/bin/license-checker`。
5. **禁止越权操作**：严禁运行 `sudo`/`apt`、严禁写入 `~/.cargo` 或 `~/.npm`、严禁修改任何 `Cargo.toml` / `Cargo.lock` 引入新 crate 或 npm 包、严禁触发未登记外网下载。

---

## 3. 精简必读指针（按需读取）

1. `AGENTS.md`（v1.5 代理工程宪章）
2. `docs/STATUS.md`（实时状态仪表盘）
3. 本任务卡 `docs/tasks/active/T-001-p0-b1-linux-build-and-field-pack.md`
4. `docs/phase0/phase0-verification-and-survey.md`（§2.1 `P0-B1` 与 §2.4 `P0-B4`）
5. 目标检查器与原型源码：`P0-B1.py`、`P0-M3a.py`、`P0-M3b.py`、`m3a-https/src/server.rs`、`m3b-resume/src/main.rs`（以及 `P0-A.py`、`P0-B2.py`、`P0-B3.py`、`P0-B4.py` 中的外部报告校验函数）

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/b1-tauri-linux/`（仅在修复真实编译/clippy 问题时修改，不得破坏已有静态契约，不得增删依赖）
  - `docs/phase0/workspace/prototypes/m3a-https/src/server.rs`（工作线 B1 并发 TLS 握手防阻塞改造；**严禁修改** `Cargo.toml` / `Cargo.lock`）
  - `docs/phase0/workspace/prototypes/m3b-resume/src/main.rs`（工作线 B2 `.part.meta` 损坏容错恢复；**严禁修改** `Cargo.toml` / `Cargo.lock`）
  - `docs/phase0/workspace/checks/P0-B1.py`（工作线 A `.deb` 组装/校验与 X11 冷启/进程树空闲 RSS 采样）
  - `docs/phase0/workspace/checks/P0-M3a.py`（工作线 B1 新增 `tlsHolCheck` 队头阻塞回归项）
  - `docs/phase0/workspace/checks/P0-M3b.py`（工作线 B2 新增 `same_mtime_content` 与 `corrupted_meta` 两组 SIGKILL 用例）
  - `docs/phase0/field-kit/`（工作线 C 新建目录——**刻意置于 `docs/phase0/workspace/` 之外**，确保 `P0-SETUP.py` 的 `REVIEWED_INPUT_SHA256` 工作区扫描零改动！）
  - `docs/handoffs/T-001-handoff.md`（本轮新建，≤100 行）
  - `docs/STATUS.md`（仅允许更新顶部时间/写入者与第 2 节**本轮实际重跑门禁**对应行）
- **绝对只读禁区（严禁触碰）**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改本任务卡正文！）、6 份核心基线文档、`docs/decisions/`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/P0-SETUP.py`、`docs/phase0/workspace/{Cargo.toml,Cargo.lock,p0-smoke,frontend}`、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. 四条工作线分步实施清单

### 工作线 A：`P0-B1` Linux Tauri 2 全链路编译 + 无特权 `.deb` 组装 + X11 进程树采样

1. **离线 release 编译**：
   - 运行 `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B1 --attempt 3`。
   - 若 `b1-tauri-linux` 编译或 clippy 报错，严格遵循 `AGENTS.md` §2.3（`#![forbid(unsafe_code)]`、生产代码零 `unwrap`/`expect`/`panic`）修复并重跑，确保 `cargoReleaseBuild == "Pass"` 与 `binaryProduced == true`。
2. **无特权 `.deb` 组装与解包核验（集成入 `P0-B1.py`）**：
   - 当 `binary_ready` 为真且宿主存在 `dpkg-deb` 时，在 `P0-B1.py` 中自动组装无特权 `.deb` 安装包至 `target/phase0/b1-packages/gridyard-p0-b1-tauri-linux_0.1.0_amd64.deb`（严禁提交 `.deb` 入 Git）：
     - 包内包含可执行文件 `/usr/bin/gridyard-p0-b1-tauri-linux`、`.desktop` 启动文件、应用图标与 `DEBIAN/control`（显式声明运行时 `Depends: libwebkit2gtk-4.1-0, libgtk-3-0t64 | libgtk-3-0, libayatana-appindicator3-1 | libappindicator3-1`）。
     - 使用 `dpkg-deb --build --root-owner-group` 构建，并用 `dpkg-deb --info`、`dpkg-deb --contents` 以及 `dpkg-deb -x` 解包至 `target/phase0/` 临时目录完成结构核验。
     - 将产物路径、文件字节数、SHA-256 与校验结果写入 `metrics["packages"]["deb"]`。
3. **X11 真实进程树冷启/空闲 RSS 采样（集成入 `P0-B1.py`）**：
   - 当 `binary_ready` 为真且当前环境满足 `DISPLAY` + `x11_probe["exitCode"] == 0` 时，在 `command_env(..., desktop=True)` 下进行有界（≤10s）真实启动采样：
     - 从 `Popen` 启动开始计时，至 stderr 观测到 `P0-B1 UI log host-status:`（由 `frontend/app.ts` 通过 `record_ui_log` 发出）为止记为 `coldStartMs`。
     - 待机稳定约 2s 后，从 `/proc/<pid>/status` 及所有子孙进程（WebKitGTK WebProcess/NetworkProcess 等整棵进程树）汇总总 `VmRSS`，换算 MiB 记为 `idleRssMiB`（并记录分进程明细到 `runtimeSample`）。
     - 发送优雅终止信号确认整棵进程树退出、零孤儿残留；若在无界面交互或显示服务拒绝下失败，须如实保留 stderr 原因并将采样状态记为 `NotRun`（不得伪造）。
     - 同步确保无 `--manual-report` 时，6 项人工 GUI 检查（`L-IME-01..L-PKG-01`）依然诚实保持 `NotRun`，`P0-B1` 总体保持 `Blocked / exit 10`。

### 工作线 B：清偿 Phase 0 已审计发现的 2 项原型架构债

1. **`m3a-https` 消除 Accept 环路 TLS 握手队头阻塞（HoL DoS）**：
   - 改造 `docs/phase0/workspace/prototypes/m3a-https/src/server.rs` 中的 `TlsListener`（当前直接在 `accept()` 中串行 `.await` `timeout(5s, tls.accept(tcp))`）：
     - 仅使用现有 `Cargo.toml` 依赖（`Arc<Semaphore>` 如 16 并发握手名额 + `mpsc::channel(16)` + `CancellationToken` + `TaskTracker`），将 TCP accept 与 TLS 握手解耦并发执行；每个握手保持 ≤5s 超时，停机时通过 `shutdown` 取消并由 `TaskTracker` 排空汇合，保证停机回执 `tasks == 0`。
   - 更新 `docs/phase0/workspace/checks/P0-M3a.py`：
     - 新增 `tlsHolCheck` 回归用例：先建立一条挂起不发 TLS ClientHello 字节的原始 TCP 连接，在其保持打开期间并发发起合法 HTTPS `GET /health`，断言在 `< 1.0s` 内返回 `200`（证明无 5s 队头阻塞）；随后关闭挂起连接并验证服务优雅退出 `tasks == 0`。
   - 运行回归：`run_gate.py --item P0-M3a --attempt 3`（必须 `Pass / exit 0`，峰值 RSS 增量 ≤64 MiB，断连清理 ≤500ms，`tlsHolCheck` Pass）以及 `run_gate.py --item P0-B4 --attempt 3`（桌面 Chrome 与 Firefox 均须维持 `Pass`，总体因缺手机真机保持 `Blocked / exit 10`）。
2. **`m3b-resume` 损坏 `.part.meta` 恢复 + 同大小同 `mtime_ns` 改内容强边界**：
   - 修改 `docs/phase0/workspace/prototypes/m3b-resume/src/main.rs`（`receive` 函数元信息读取段落）：当 `data.part.meta` 被掉电截断或损坏导致 `serde_json::from_slice` 失败时，**不得直接报错崩溃**，须将 `reason` 设为 `"corrupted_meta"`、`offset = 0`，清理损坏的 `.part`/`.part.meta` 并从偏移 0 重传。
   - 扩充 `docs/phase0/workspace/checks/P0-M3b.py` 从 5 组至 7 组 SIGKILL 用例，新增：
     - `same_mtime_content`：改写 `source.bin` 字节但保持文件总大小不变，且通过 `os.utime(source, ns=(stamp, stamp))` 精确还原原始 `mtime_ns`；断言 `old['mtime_ns'] == current['mtime_ns']`、`old['file_size'] == current['file_size']`、`old['blake3_root'] != current['blake3_root']`、`reason == 'manifest_mismatch'`、`start == 0`，最终 `data.bin` 与源逐字节一致。
     - `corrupted_meta`：SIGKILL 后将 `data.part.meta` 截断为非法不完整 JSON（如保留前 24 字节）；断言 `reason == 'corrupted_meta'`、`start == 0`，最终 `data.bin` 逐字节一致且 `.part`/`.part.meta` 已清理。
   - 运行回归：`run_gate.py --item P0-M3b --attempt 3`（全部 7 组 SIGKILL 用例须 `Pass / exit 0`）。

### 工作线 C：构建生产级 `docs/phase0/field-kit/` 外带实测与回填工具箱

- 目录位置严格固定在 **`docs/phase0/field-kit/`**（纯 Python 3 标准库，支持 `python3 -I` 隔离执行，不得新增任何第三方包）：
  1. `README.md`（≤120 行）：按 **Linux GUI (`P0-B1`) → 手机浏览器 (`P0-B4`) → 校园实网 (`P0-A`) → Windows (`P0-M2/B2`) → macOS (`P0-M2/B3`)** 顺序给出 20 分钟内可逐条复制执行的命令、报告保存路径与校验命令。
  2. **5 份严格对齐检查器的模板 JSON**：
     - `b1-linux-manual.template.json`
     - `b4-phone-manual.template.json`
     - `b2-windows-manual.template.json`
     - `b3-macos-manual.template.json`
     - `p0-a-survey.template.json`
  3. `verify_field_reports.py`：动态导入并调用 `docs/phase0/workspace/checks/{P0-A,P0-B1,P0-B2,P0-B3,P0-B4}.py` 中的**真实校验逻辑**（禁止手写一套与检查器脱节的平行正则/枚举）；支持：
     - `--self-test`：构造覆盖 5 类的合法 `Pass` 样本确认通过 + 构造缺字段/非法状态/越界枚举的负向样本确认被准确拒绝；
     - `--reports-dir PATH`：扫描目录内已回填报告并打印精确待执行收口命令。
  4. `phone_b4_launcher.py`：零猜测手机 `P0-B4` 局域网实测助手——枚举本机非回环 IPv4 地址、支持 `--bind-ip`（严拒 `0.0.0.0` 等通配监听）、拉起已编译 `p0-m3a-server`（支持从 `/work-dir` 读取 `ready.json` / `secrets.json`）、打印手机访问 URL / 完整 64 位小写 DER SHA-256 指纹 / 6 位 PIN / `owner-panel.html` 路径，并在 `target/phase0/field-sessions/` 下生成 `b4-phone-manual.draft.json` 骨架；支持 `--dry-run` 自检（校验参数、验证拒绝 `0.0.0.0`、在回环地址拉起并优雅关闭确保 0 残留）。
  5. `merge_p0a_survey.py`：将实测 `NET-01.json..NET-06.json` 碎片合并为 `P0-A.py --survey-report` 所需完整 JSON 并渲染对应 §1.2 Markdown 表格行（严格执行红队 `R3` 事实/待定分离）；支持 `--self-test`（合成 6 场景并直接通过 `P0-A.validate_survey` 校验 + 负向拒收验证）。

### 工作线 D：全量回归、`P0-B5` 许可复核与仓库卫生检查

1. 对本轮新增及修改的所有 `.py` 文件执行 `python3 -m py_compile`。
2. 依次运行以下工具箱自检（均须 exit `0`）：
   - `python3 -I docs/phase0/field-kit/verify_field_reports.py --self-test`
   - `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --dry-run`
   - `python3 -I docs/phase0/field-kit/merge_p0a_survey.py --self-test`
3. 运行 `run_gate.py --item P0-B5 --attempt 3`：确认 6/6 Cargo 原型（含改造后的 `m3a-https`、`m3b-resume` 与 `b1-tauri-linux/src-tauri`）+ frontend 许可扫描依然保持 `Pass / exit 0`。
4. 核查仓库卫生：
   - 本轮重跑的门禁在 `docs/phase0/results/` 下各自**仅保留 1 份最终正式目录**（被覆盖的旧 attempt 移入 `target/phase0/archive/`）；
   - `dist/` 与 `.deb` 未被误加进跟踪；
   - `P0-SETUP` 的 6 份核心基线 SHA-256、工作区非原型文件与 `docs/tasks/` 均零篡改（建议以 `git diff --name-only main` 自核白名单）。

---

## 6. 量化验收标准与诚实五态

- **`P0-B1`**：`staticContract == "Pass"`、`typescriptStrict == "Pass"`、`cargoReleaseBuild == "Pass"`、`binaryProduced == true`、`packages.deb` 为完整 `.deb` 路径/字节/SHA-256/解包验证记录；若当前 X11 采样成功则记录真实 `coldStartMs` 与进程树总 `idleRssMiB`（否则如实记 `NotRun` 并附原因）；6 项人工 GUI 检查未做真机实测前一律 `NotRun`，整体 `state == "Blocked"`（exit `10`）。
- **`P0-M3a`**：新增 `tlsHolCheck == "Pass"`，HTTPS 响应在挂起 TCP 连接存在下耗时 `< 1.0s`，停机 `tasks == 0`，RSS 增量 ≤64 MiB，断连清理 ≤500ms，整体 `Pass / exit 0`。
- **`P0-B4`**：桌面 Chrome 与 Firefox 全项 `Pass`，手机两项 `NotRun`，整体 `Blocked / exit 10`。
- **`P0-M3b`**：全部 7 组 SIGKILL 用例（含 `same_mtime_content` 与 `corrupted_meta`）逐字节验证通过，整体 `Pass / exit 0`。
- **`P0-B5`**：6/6 Cargo 原型 + frontend 扫描通过，整体 `Pass / exit 0`。
- **`docs/phase0/field-kit/`**：`verify_field_reports.py --self-test`、`phone_b4_launcher.py --dry-run`、`merge_p0a_survey.py --self-test` 全部 exit `0`。

---

## 7. 交接契约

1. 先将详细实测收据写入 `docs/handoffs/T-001-handoff.md`（≤100 行）：包含特性分支名、四条工作线实际执行命令与退出码、`P0-B1` 编译/`.deb`/冷启/进程树 RSS 数据、`m3a` HoL 耗时与 `m3b` 7 组用例结果、`field-kit` 三项自测结果、本轮重跑门禁的最终正式收据路径及未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部日期/写入者（`空闲`）以及第 2 节**本轮实际重跑门禁**（`P0-B1`、`P0-M3a`、`P0-M3b`、`P0-B4`、`P0-B5`）对应行；严禁改动第 1 节（仅索引若需引用交接可保持精简）或第 3 节 SHA 表。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师独立查收。

---

## 8. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档）。
- **核验要点**：4 条工作线全部达标——`P0-B1` 离线编译/无特权 `.deb`/X11 进程树采样通过并修复损坏 PNG 与子孙进程收养；`P0-M3a`（HoL 响应 `0.043474s`、`tasks=0`）、`P0-M3b`（7/7 SIGKILL 用例）、`P0-B4`（Chrome/Firefox 全过）、`P0-B5`（`[0]*7`）全数确认；`docs/phase0/field-kit/` 直接复用真实检查器校验逻辑。
- **验收优化**：补齐 `capabilities/default.json` 消除 `plugin:event|listen` ACL 拒绝并完成 `P0-B1` 复跑验证（`aclErrors=[]`）、修复 `phone_b4_launcher.py` 交互模式 `stderr` 管道风险、`.gitignore` 增加 `**/src-tauri/gen/`。
