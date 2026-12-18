# 任务卡 T-001：`P0-B1` Linux 编译打包采样 + 现场外带一键实测包（Field Kit）

- **任务编号**：`T-001`
- **签发日期**：`2026-12-18`
- **基准分支**：`main`
- **目标特性分支**：`feat/t001-b1-build-and-field-kit`
- **对应交接路径**：`docs/handoffs/T-001-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么**：
  1. 在负责人安装系统依赖（`webkit2gtk-4.1` 等）后，跑通 `P0-B1` Linux Tauri 2 原型的离线 release 编译、`.deb` 打包构建与基础冷启耗时（ms）/ 空闲 RSS（MiB）采样；
  2. 在 `docs/phase0/workspace/field-kit/` 组装一套**经脚本自检通过的“Phase 0 现场外带一键实测包”**，统一打包 Linux GUI、手机 `P0-B4`、校园 `P0-A`、Windows `P0-M2/B2` 与 macOS `P0-M2/B3` 的一页式操作手册、5 份严格对齐检查器 Schema 的空白报告模板，以及 `verify_field_reports.py` 校验工具。
- **对全局的作用**：打通 Linux 桌面宿主编译与打包验证链路，并把剩余 6 项仅需真机/现场运行的门禁压缩成“零猜测、可自动校验”的外带执行包，为全面收口 Phase 0 并解锁 Batch 2 规格（`docs/specs/`）铺平最后一段路。

---

## 2. 分支与隔离环境约定

1. **分支隔离**：从当前 `main` 新建特性分支 `feat/t001-b1-build-and-field-kit` 施工；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **Rust / Cargo 隔离环境**（调用 `cargo`/`rustc` 时必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
3. **禁止越权操作**：严禁运行 `sudo`/`apt`、严禁写入 `~/.cargo` 或 `~/.npm`、严禁触发未登记外网下载。

---

## 3. 精简必读指针（≤5 文件）

1. `AGENTS.md`（v1.5 代理工程宪章）
2. `docs/STATUS.md`（实时状态仪表盘）
3. 本任务卡 `docs/tasks/active/T-001-p0-b1-linux-build-and-field-pack.md`
4. `docs/phase0/phase0-verification-and-survey.md`（§2.1 `P0-B1` 与 §2.4 `P0-B4`）
5. `docs/phase0/workspace/checks/P0-B1.py`（核对 `--manual-report` 与打包/采样字段）

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/prototypes/b1-tauri-linux/`（仅在修复真实编译/打包问题时修改，不可破坏已有静态契约）
  - `docs/phase0/workspace/checks/P0-B1.py`（仅在需要补充 `.deb` 打包检查或冷启/RSS 采样辅助时做最小修改）
  - `docs/phase0/workspace/field-kit/`（本轮新建目录：`README.md`、5 份 JSON 模板、`verify_field_reports.py`）
  - `docs/handoffs/T-001-handoff.md`（本轮新建，≤80 行）
  - `docs/STATUS.md`（仅允许更新顶部时间/写入者与第 2 节本轮实际运行门禁对应行）
- **绝对只读禁区（严禁触碰）**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改本任务卡正文！）、6 份核心基线文档、`docs/decisions/`、`docs/phase0/workspace/tools/*`、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. 分步实施清单

1. **前置系统依赖探测**：
   - 运行 `pkg-config --modversion webkit2gtk-4.1`：
     - 若返回 `0`：执行步骤 2；
     - 若返回非 `0`：诚实记录缺失版本信息，跳过步骤 2，直接完成步骤 3 与步骤 4。
2. **`P0-B1` 编译、`.deb` 打包与资源采样**：
   - 运行 `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B1 --attempt 3`。
   - 若 `b1-tauri-linux` 编译失败，按 `AGENTS.md` §2.3（`#![forbid(unsafe_code)]`、禁 `unwrap`/`expect`/`panic`）修复并重新通过 `run_gate.py` 验收，将旧失败收据移入 `target/phase0/archive/`。
   - 若 `dpkg-deb` / `tauri` bundle 可用，构建 `.deb` 包并将产物复制/输出至 `target/phase0/b1-packages/`（严禁提交 `.deb` 入 Git），记录精确路径与文件字节大小。
   - 在当前 X11 会话尝试启动编出的 `gridyard-p0-b1-tauri-linux` 二进制采样冷启就绪时间（ms）与稳定空闲 RSS（读 `/proc/<pid>/status` `VmRSS`），采样后优雅退出；若当前环境无可用显示交互/被拒，则诚实记 `NotRun`。
   - 6 项人工 GUI 实测（`L-IME-01..L-PKG-01`）未在真机人工核对前一律保持 `NotRun`，`P0-B1` 总体诚实维持 `Blocked / exit 10`。
3. **构建 `docs/phase0/workspace/field-kit/` 外带实测包**：
   - 读取 `P0-A.py`、`P0-M2.py`、`P0-B1.py`、`P0-B2.py`、`P0-B3.py`、`P0-B4.py` 中对外部报告文件的**精确 Schema 校验规则**（不得修改原有检查器协议）。
   - 产出以下文件：
     - `README.md`（≤120 行）：按 **Linux GUI → 手机 `P0-B4` → 校园 `P0-A` → Windows `P0-M2/B2` → macOS `P0-M2/B3`** 顺序给出复制即跑的实测命令、报告回填路径与一键复核命令。
     - 5 份模板 JSON：`b1-linux-manual.template.json`、`b4-phone-manual.template.json`、`b2-windows-manual.template.json`、`b3-macos-manual.template.json`、`p0-a-survey.template.json`。
     - `verify_field_reports.py`：支持 `--self-test`（验证 5 份模板字段结构、必填键、合法状态枚举，且以 `Pass` 示例构造验证不报错、以缺字段样本验证拒绝）；以及支持 `--reports-dir PATH` 扫描已回填报告并打印精确待执行门禁命令。
4. **回归与零退化核验**：
   - 运行 `python3 -I docs/phase0/workspace/field-kit/verify_field_reports.py --self-test`（须 exit `0`）。
   - 对本轮新增或修改的全部 `.py` 脚本执行 `python3 -m py_compile`。
   - 若 `b1-tauri-linux/src-tauri/Cargo.lock` 在编译过程中发生变动，必须重跑 `run_gate.py --item P0-B5 --attempt 3` 确认 6/6 原型 + frontend 仍为 `Pass / exit 0`。

---

## 6. 量化验收标准与诚实五态

- 所有中间日志与产物均位于 `target/phase0/`；`docs/phase0/results/` 下每个实跑门禁**仅保留 1 份最终正式目录**。
- `verify_field_reports.py --self-test` 退出码 `0`；模板与各自目标检查器（`P0-B1`/`B2`/`B3`/`B4`/`A`）的 Schema 字段 100% 对齐。
- 若 `webkit2gtk-4.1` 已安装：`P0-B1` 的 `cargoReleaseBuild == "Pass"`、`binaryProduced == true`、`staticContract == "Pass"`、`typescriptStrict == "Pass"`、整体 `state == "Blocked"`（exit `10`），并附 `.deb` / 冷启 / RSS 实测记录或清晰 `NotRun` 说明。
- 若 `b1-tauri-linux/src-tauri/Cargo.lock` 未变且 `P0-B1` 未动其他原型：`P0-B5` 保持 `Pass / exit 0`。

---

## 7. 交接契约

1. 将本轮简洁收据写入 `docs/handoffs/T-001-handoff.md`（≤80 行）：包含分支名、实际命令与退出码、`P0-B1` 编译/`.deb`/冷启/RSS 数据（或未安装原因）、`field-kit` 自测收据、未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）与第 2 节本轮实跑门禁行，严禁改第 1 节流水账或第 3 节 SHA 表。
3. 停手汇报，等待总架构师独立查收。
