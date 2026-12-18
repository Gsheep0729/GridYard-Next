# 任务卡 T-002：Phase 0 内存剖析与库审计 + 自动化 SBOM/Notices + 跨端分发包与总控就绪看板

- **任务编号**：`T-002`
- **签发日期**：`2026-12-19`
- **基准分支**：`main`
- **目标特性分支**：`feat/t002-phase0-hardening-sbom-and-readiness`
- **对应交接路径**：`docs/handoffs/T-002-handoff.md`

---

## 1. 任务目标与全局作用

- **本步做什么（4 条实质工作线）**：
  1. **工作线 A（`P0-B1/B2/B3` 物理内存 `Pss` 剖析 + `.deb` 动态库覆盖审计 + 三端 ACL 契约同步）**：为 Linux 采样补齐基于 `/proc/<pid>/smaps_rollup` 的去重物理内存 `Pss`（含默认渲染器 vs `WEBKIT_DISABLE_DMABUF_RENDERER=1` 对比）；在 `P0-B1.py` 打包阶段对二进制执行 `ldd` 动态库覆盖审计验证 `DEBIAN/control` `Depends:` 完整性；并在 `P0-B2.py` 与 `P0-B3.py` 中同步锁定 `capabilities/default.json` 最小权限静态契约。
  2. **工作线 B（`P0-B5` 自动化 Phase 0 SBOM 与真实 `THIRD_PARTY_NOTICES` 模板生成器）**：基于离线 `cargo metadata`、6 个 Cargo 原型 `Cargo.lock`、`frontend/package-lock.json` 与 `deny.toml`，自动产出完整的 `target/phase0/b5-sbom/phase0-sbom.json` 与更新后的 `third-party-notices-template.md`（消除 `<package>` 占位符与过时的“5 原型”文本），并将 `--check` 集成进 `P0-B5.py`。
  3. **工作线 C（`docs/phase0/field-kit/` 跨平台便携外带分发包导出器 + Phase 0 总控签收仪表盘）**：构建一键导出 Windows / macOS / 校园 `P0-A` 独立外带包（含 `MANIFEST.sha256` 与零敏感泄漏校验）的 `export_portable_bundles.py`，以及汇总 12 项门禁实况与 Pivot/放行门判定的 `phase0_readiness_dashboard.py`，同步更新 `field-kit/README.md`（≤120 行）。
  4. **工作线 D（Phase 0 全量自动化回归与 `P0-SETUP --safety-only` 边界零污染核验）**：跑通 `P0-SETUP --safety-only`、6 项受影响自动化门禁/检查器与 `field-kit` 5 个工具自检，保持零新依赖、零越权修改。
- **对全局的作用**：把 Phase 0 从“原型跑通”推进到“打包库覆盖可审计、内存真相可量化对比 `OPEN-02`、SBOM/合规声明机器自动闭环、Windows/macOS/校园外带测试一键打捆即走、总控放行判定一键可视”的发布前准生产基线，确保后续一拿到真机/校园数据即可一次性无阻签收 Phase 0 并解锁 Batch 2。

---

## 2. 宿主实情、分支与隔离环境约定

1. **分支隔离**：从当前 `main` 新建特性分支 `feat/t002-phase0-hardening-sbom-and-readiness` 施工；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **Rust / Cargo 隔离环境**（调用 `cargo` / `rustc` 时必须显式传入）：
   - `PATH=/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin:$PATH`
   - `CARGO_HOME=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/cargo-home`
3. **已登记隔离扫描工具**：`target/phase0/tools/bin/cargo-deny`、`target/phase0/tools/bin/license-checker`。
4. **禁止越权操作**：严禁运行 `sudo`/`apt`、严禁写入 `~/.cargo` 或 `~/.npm`、严禁修改任何 `Cargo.toml` / `Cargo.lock` / `package.json` / `package-lock.json` 引入或增删任何依赖、严禁触发外网下载。

---

## 3. 精简必读指针（按需读取）

1. `AGENTS.md`（v1.5 代理工程宪章）
2. `docs/STATUS.md`（实时状态仪表盘）
3. 本任务卡 `docs/tasks/active/T-002-phase0-hardening-sbom-and-readiness-pack.md`
4. 上一棒交接 `docs/handoffs/T-001-handoff.md`
5. 涉及检查器与基线：`P0-B1.py`、`P0-B2.py`、`P0-B3.py`、`P0-B5.py`、`docs/phase0/workspace/prototypes/b5-license-baseline/`、`docs/phase0/field-kit/README.md`

---

## 4. 允许修改白名单与只读禁区

- **允许修改白名单**：
  - `docs/phase0/workspace/checks/P0-B1.py`（工作线 A：`/proc/<pid>/smaps_rollup` `Pss` 剖析 + DMABUF 环境变量对比采样 + `ldd` 动态库覆盖审计）
  - `docs/phase0/workspace/checks/P0-B2.py`、`docs/phase0/workspace/checks/P0-B3.py`（工作线 A：同步 `capabilities/default.json` 最小权限静态校验）
  - `docs/phase0/workspace/checks/P0-B5.py` 与 `docs/phase0/workspace/prototypes/b5-license-baseline/`（工作线 B：新增 `generate_notices_and_sbom.py` 并更新 `third-party-notices-template.md`，集成 `--check` 至 `P0-B5.py`；**严禁修改** `deny.toml` 放行额外未批准许可）
  - `docs/phase0/field-kit/`（工作线 C：新增 `export_portable_bundles.py`、`phase0_readiness_dashboard.py` 并精简更新 `README.md` 保持 ≤120 行）
  - `docs/handoffs/T-002-handoff.md`（本轮新建，≤100 行）
  - `docs/STATUS.md`（仅允许更新顶部时间/写入者与第 2 节**本轮实际重跑门禁**对应行）
- **绝对只读禁区（严禁触碰）**：
  - `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、`docs/tasks/`（严禁修改本任务卡正文与归档卡！）、6 份核心基线文档（含根目录 `THIRD_PARTY_NOTICES.md`）、`docs/decisions/`、`docs/phase0/workspace/tools/*`、`docs/phase0/workspace/checks/{P0-SETUP,P0-A,P0-M1,P0-M2,P0-M3a,P0-M3b,P0-B4}.py`、`docs/phase0/workspace/{Cargo.toml,Cargo.lock,p0-smoke,frontend}`、全部原型 `Cargo.toml`/`Cargo.lock` 与 `b1-tauri-linux` 源码/配置、旧仓 `/home/gy_ubuntu/QT_Code_gy/GridYard/GridYard`。

---

## 5. 四条工作线分步实施清单

### 工作线 A：`P0-B1/B2/B3` 真实物理内存 `Pss` 剖析 + `.deb` 动态库审计 + 三端 ACL 同步

1. **Linux 去重物理内存 `Pss` 剖析与渲染器对比（更新 `P0-B1.py`）**：
   - 在 `collect_process_tree` 中同步读取 `/proc/<pid>/smaps_rollup` 内的 `Pss:`（以及 `SwapPss:` 若存在），为每个进程增加 `pssKiB` 字段；若某子进程权限或短瞬退出不可读，诚实标记 `null` 不得估算造假。
   - 在 `sample_x11_runtime` 中汇总进程树总 `totalPssKiB` 与 `idlePssMiB`，形成与 `idleRssMiB`（重复计算共享 `.so` 后约 458 MiB）的对比指标，为 `OPEN-02`（Tauri 2 vs Electron 真实内存门槛）提供客观数据。
   - 新增一次对照采样（`dmabufDisabledSample`，传入 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 且同样使用 `PR_SET_CHILD_SUBREAPER` + 子孙回收 + `aclErrors` 检查），量化记录默认模式与禁用 DMABUF 模式的冷启 ms 与 `Pss` / `VmRSS` 差异；两次采样均须零 `aclErrors`、零孤儿残留。
2. **`.deb` 动态库覆盖审计（更新 `P0-B1.py` `build_and_verify_deb`）**：
   - 对编译出的 `gridyard-p0-b1-tauri-linux` 运行 `ldd`，解析全部动态链接 `.so`；
   - 校验关键运行库（`libwebkit2gtk-4.1`、`libgtk-3`、`libayatana-appindicator3` / `libgdk_pixbuf`、`libglib-2.0`、`libgio-2.0`、`libsoup-3.0`、`libjavascriptcoregtk-4.1` 等）是否均被 `DEBIAN/control` `Depends:` 直接或传递声明覆盖，或记录未覆盖/非预期外置 `.so` 列表到 `metrics["packages"]["deb"]["lddAudit"]`；若缺失关键运行时包名则修正 `DEB_DEPENDS` 并复验 `.deb`。
3. **三端 ACL 最小权限契约同步（更新 `P0-B2.py` 与 `P0-B3.py`）**：
   - 在 `P0-B2.py` 与 `P0-B3.py` 的静态契约检查中同步校验 `b1-tauri-linux/src-tauri/capabilities/default.json` 存在、`windows == ["main"]`、包含 `core:event:allow-listen` 与 `core:event:allow-unlisten`，且不含高危通配权限（如 `core:default` 以外的未审权限或 `*`）；同步验证 `P0-B2` / `P0-B3` 的原有检查全通过。

### 工作线 B：`P0-B5` 自动化 Phase 0 SBOM 与真实 `THIRD_PARTY_NOTICES` 生成器

1. **编写离线 SBOM 与声明生成器**：
   - 在 `docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py` 实现纯 Python 标准库（`python3 -I`）脚本：
     - 离线解析 **6 个 Cargo 原型**（`m1-rpk-yamux`、`m2-fs-atomic`、`m3a-https`、`m3b-resume`、`b1-tauri-linux/src-tauri`、`p0-a-net-probe`）的 `Cargo.lock` 与 `cargo metadata --offline --locked --format-version 1`（显式传入隔离 `CARGO_HOME` 与 `PATH`），提取去重后的精确 `(name, version, license, repository, authors)` 列表；
     - 解析 `docs/phase0/workspace/frontend/package.json`、`frontend/package-lock.json` 与 `target/phase0/tools/bin/license-checker`（或已安装 `node_modules` 元数据）中的前端依赖与声明；
     - 输出完整机器可读 SBOM 至 **`target/phase0/b5-sbom/phase0-sbom.json`**（严禁将大体积 SBOM 放入 Git；记录去重 crate 总数、npm 包总数、各 SPDX 许可分布、`DEC-014` 5 个 `MPL-2.0` crate 文件级合规条目、及拒绝列表检查结果）；
     - 同步更新 `docs/phase0/workspace/prototypes/b5-license-baseline/third-party-notices-template.md`：修正旧文中“5 原型”为 **6 个 Cargo 原型**，消除 `| cargo/npm | <package> | ...` 占位符，替换为基于真实扫描的统计摘要表、SPDX 分布表、`DEC-014` 5 个 `MPL-2.0` 上游 crate 完整出处与上游源码 URL、以及 SBOM 验证路径；根目录 `THIRD_PARTY_NOTICES.md` **严禁触碰**。
2. **集成 `--check` 与 `--self-test` 并接入 `P0-B5.py`**：
   - `generate_notices_and_sbom.py --check` 须校验：`phase0-sbom.json` 与 `third-party-notices-template.md` 同步覆盖 6 个 Cargo 原型、零 GPL/AGPL/LGPL、零 `UNKNOWN` 未声明许可、`DEC-014` 5 个 `MPL-2.0` crate 无遗漏；
   - 在 `P0-B5.py` 中调用 `--check`（注意：若 `P0-B5` 校验 `third-party-notices-template.md` 的哈希或存在性，须确保自洽并通过）并重跑 `run_gate.py --item P0-B5 --attempt 3`，必须保持 `Pass / exit 0`。

### 工作线 C：`docs/phase0/field-kit/` 跨平台外带分发包导出器 + Phase 0 总控就绪看板

1. **新增 `docs/phase0/field-kit/export_portable_bundles.py`（纯 Python 标准库）**：
   - 在 `target/phase0/field-bundles/` 自动组装 3 份立即可拷走的离线/外带实测目录与压缩包（`.tar.gz` / `.zip`，严禁提交入 Git）：
     1. **`windows-field-bundle`**：包含 `m2-fs-atomic`、`b1-tauri-linux` 前端/Rust 源码与 `tauri.windows.conf.json`、`b2-windows-manual.template.json`、`platform/windows-p0-b2-contract.json`、以及生成的 PowerShell 一键指引脚本 `run-windows-field.ps1`；
     2. **`macos-field-bundle`**：包含 `m2-fs-atomic`、`b1-tauri-linux` 源码与 `tauri.macos.conf.json`、`Info.plist`、`b3-macos-manual.template.json`、以及一键运行与 `lipo -info` 校验脚本 `run-macos-field.sh`；
     3. **`campus-p0a-bundle`**：包含 `p0-a-net-probe` 源码、若已构建则在内的 Linux `responder`/`prober` 二进制、`p0-a-survey.template.json`、以及按 `NET-01..06` 带速率上限引导运行的 `run-campus-p0a.sh`；
   - **安全卫生门禁**：导出过程必须自动剔除一切 `target/`、`dist/`、`gen/`、`node_modules/`、`secrets.json`、`.der`、`.key` 等敏感/构建缓存文件，并为每个包生成 `MANIFEST.sha256`；
   - 支持 `--self-test`：生成测试包、用 `bash -n` 校验 `.sh` 脚本语法、校验 `MANIFEST.sha256` 100% 匹配、并断言零构建缓存/私钥泄漏（exit `0`）。
2. **新增 `docs/phase0/field-kit/phase0_readiness_dashboard.py`（纯 Python 标准库）**：
   - 自动扫描 `docs/phase0/results/` 中各门禁最新正式收据（`gate.json` / `result.json`）及可选 `--reports-dir`，聚合 12 项门禁（`P0-SETUP`、`P0-A`、`P0-B1/B2/B3/B-ALT/B4/B5`、`P0-M1/M2/M3a/M3b`）当前实况：
     - 严格按 `docs/phase0/phase0-verification-and-survey.md` §4 规则判定总控就绪状态：`READY_FOR_BATCH2`（11 项全 `Pass` 或触发 Pivot 后 `P0-B-ALT` 全 `Pass`）、`PIVOT_REQUIRED`、或 `BLOCKED`；
     - 为每项 `Blocked` / `NotRun` 门禁列出精准的“下一条操作员命令”与剩余人工子项清单；
   - 支持 `--self-test`（至少验证 3 组内置构造场景：当前真实 `BLOCKED` 态、全绿 `READY_FOR_BATCH2` 模拟态、以及触发 `PIVOT_REQUIRED` 模拟态，exit `0`）。
3. **精简更新 `docs/phase0/field-kit/README.md`**：补充导出器与总控就绪看板调用命令（保持全文 ≤120 行）。

### 工作线 D：全量回归、`P0-SETUP --safety-only` 边界核验与仓库卫生

1. 执行 `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only`：验证 6 份核心基线 SHA-256、公共工具与 `workspace` 非原型输入零污染（须 `Pass / exit 0`）。
2. 对所有新增与修改的 `.py` 脚本执行 `python3 -m py_compile`（须 exit `0`）。
3. 依次运行全部 `field-kit` 自测（全部须 exit `0`）：
   - `python3 -I docs/phase0/field-kit/verify_field_reports.py --self-test`
   - `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --dry-run`
   - `python3 -I docs/phase0/field-kit/merge_p0a_survey.py --self-test`
   - `python3 -I docs/phase0/field-kit/export_portable_bundles.py --self-test`
   - `python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py --self-test`
   - `python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py`（检查当前仓库真实输出为 `BLOCKED` 且精准列出剩余 6 项外部条件）
4. 按序运行并验证门禁：
   - `python3 -I docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py --check`（exit `0`）
   - `run_gate.py --item P0-B5 --attempt 3`（须 `Pass / exit 0`）
   - `run_gate.py --item P0-B1 --attempt 3`（须 `Blocked / exit 10`，且包含 `Pss` 剖析、DMABUF 对比采样与 `lddAudit`，零 `aclErrors`、零残留）
   - `python3 -I docs/phase0/workspace/checks/P0-B2.py --root ... --output-dir target/phase0/b2-check-t002` 与 `P0-B3.py`（均须 `Blocked / exit 10`，且 ACL 静态校验为 `Pass`）
   - 若为 `P0-B1` / `P0-B5` 生成多份正式目录，将旧 attempt 移入 `target/phase0/archive/`，确保 `docs/phase0/results/` 下本轮重跑门禁各**仅保留 1 份最终正式目录**。

---

## 6. 量化验收标准与诚实五态

- **`P0-SETUP --safety-only`**：exit `0`，6 份核心基线 SHA-256 零变动。
- **`P0-B1`**：`cargoReleaseBuild == "Pass"`、`packages.deb.status == "Pass"`、`packages.deb.lddAudit` 完整记录并无未覆盖关键运行时库、`runtimeSample.status == "Pass"`（含去重 `idlePssMiB` / `totalPssKiB` 与 DMABUF 对比采样、`aclErrors == []`、零残留）；6 人工项维持 `NotRun`，整体 `Blocked / exit 10`。
- **`P0-B2` / `P0-B3`**：新增 `capabilities/default.json` 最小权限静态校验 `Pass`，整体因缺实机维持 `Blocked / exit 10`。
- **`P0-B5`**：`generate_notices_and_sbom.py --check` exit `0`，`target/phase0/b5-sbom/phase0-sbom.json` 与更新后模板覆盖全量 6 个 Cargo 原型 + frontend，`P0-B5` 保持 `Pass / exit 0`。
- **`field-kit`**：5 个工具 `--self-test` / `--dry-run` 全部 exit `0`，`export_portable_bundles.py` 导出目录与包内零敏感/构建缓存泄漏，`README.md` ≤120 行。

---

## 7. 交接契约

1. 将本轮详细收据写入 `docs/handoffs/T-002-handoff.md`（≤100 行）：包含分支名、全部执行命令与退出码、`P0-B1` `Pss` vs `VmRSS` 及 DMABUF 对比实测值、`ldd` 审计结果、SBOM crate/npm 统计、`field-kit` 五项自测收据与未覆盖项。
2. 仅更新 `docs/STATUS.md` 顶部时间/写入者（`空闲`）以及第 2 节**本轮实际重跑门禁**（`P0-B1`、`P0-B2`、`P0-B3`、`P0-B5` 等）对应行；严禁修改第 1 节（仅索引可追加）或第 3 节 SHA 表。
3. 停手汇报，**严禁执行 `git commit / push / merge`**，等待总架构师独立查收。

---

## 8. 总架构师验收评语（2026-12-19）

- **验收结论**：**`Accepted & Merged`**（合入 `main` 并归档）。
- **核验要点**：工作线 A/B/C 全部高标准达标——`P0-B1` 去重物理 `Pss`（143.692 MiB）与禁 DMABUF 对比（129.838 MiB / 冷启 483.238 ms）、127 `.so`/`111` 包 `lddAudit` 全覆盖、`P0-B2/B3` ACL 同步、`P0-B5` 6 原型+SBOM/Notices 自动生成与校验、`field-kit` 外带包导出器与就绪看板均实测通过。
- **验收优化与现场合流**：补登 `frontend/package-lock.json` 令 `P0-SETUP --safety-only` 恢复 18/18 `Pass`；修复 `P0-B4.py` 浏览器 profile 清理竞态与 `phase0_readiness_dashboard.py` `subitems` 解析；为 `P0-B5` 补入 `--ensure-sbom` 干净检出弹性；同步将用户实测的 Linux X11/GNOME（`L-IME-01`/`L-TRAY-01` `Pass`）与真机 `androidChrome`（`Pass`）报告落库并重跑正式收据，同时登记 `DEC-016` 关闭 `OPEN-01`。
