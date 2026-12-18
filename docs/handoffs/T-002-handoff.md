# T-002 交接收据（内存 `Pss` 剖析 + `ldd`/ACL 审计 + SBOM/Notices + 外带包与就绪看板）

- **特性分支**：`feat/t002-phase0-hardening-sbom-and-readiness`（基于 `main` `42264652242e956fdec10b04c8a214cde1995dda`，未改动 `main`，未执行 `git commit / push / merge`）。
- **完成时间**：2026-12-19。
- **修改/新增文件（全部在任务卡白名单内）**：
  - 修改：`docs/phase0/workspace/checks/{P0-B1.py,P0-B2.py,P0-B3.py,P0-B5.py}`、`docs/phase0/workspace/prototypes/b5-license-baseline/third-party-notices-template.md`、`docs/phase0/field-kit/README.md`、`docs/STATUS.md`。
  - 新增：`docs/phase0/workspace/prototypes/b5-license-baseline/generate_notices_and_sbom.py`、`docs/phase0/field-kit/{export_portable_bundles.py,phase0_readiness_dashboard.py}`、`docs/handoffs/T-002-handoff.md`。
  - 隔离输出（不入 Git）：`target/phase0/b5-sbom/phase0-sbom.json`、`target/phase0/field-bundles/`、`target/phase0/{b2-check-t002,b3-check-t002}`。

## 1. 执行命令、退出码与最终正式收据

| 门禁 / 工具 | 实际命令 | 退出码 / 状态 | 收据 / 结果路径 |
| :--- | :--- | :--- | :--- |
| `P0-SETUP --safety-only` | `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-SETUP.py --safety-only --root "$PWD" --output-dir ...` | `0` / `Pass`（18/18 项全过） | 补登 `frontend/package-lock.json` 后复跑通过（见 §4） |
| `P0-B5` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B5 --attempt 3` | `0` / `Pass` | [gate.json](../phase0/results/20261218T182345481590Z-P0-B5-attempt-3-0b1008889a77/gate.json) |
| `P0-B1` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B1 --attempt 3` | `10` / `Blocked` | [gate.json](../phase0/results/20261218T182355387151Z-P0-B1-attempt-3-39690f0f897e/gate.json) |
| `P0-B4` | `/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root ... --item P0-B4 --attempt 3` | `10` / `Blocked` | [gate.json](../phase0/results/20261218T182427161050Z-P0-B4-attempt-3-12a0ee337e0d/gate.json) |
| `P0-B2` | `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-B2.py --root "$PWD" --output-dir target/phase0/b2-check-t002` | `10` / `Blocked`（ACL `Pass`） | `target/phase0/b2-check-t002/result.json` |
| `P0-B3` | `/usr/bin/python3 -I docs/phase0/workspace/checks/P0-B3.py --root "$PWD" --output-dir target/phase0/b3-check-t002` | `10` / `Blocked`（ACL `Pass`） | `target/phase0/b3-check-t002/result.json` |
| `py_compile` + `README` | `python3 -m py_compile`（7 脚本）+ `wc -l docs/phase0/field-kit/README.md` | `0` / `79` 行（≤120） | 无语法错误 |
| `generate_notices_and_sbom` | `--generate` / `--check --ensure-sbom` / `--self-test` | `0` / `Pass` | 9 SPDX 用例 + 占位符负向拒认全过 |
| `verify_field_reports` | `python3 -I docs/phase0/field-kit/verify_field_reports.py --self-test` | `0` / `Pass` | 5 正向 + 12 负向全过 |
| `phone_b4_launcher` | `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --dry-run` | `0` / `Pass` | 拒通配/回环、`tasks=0`、草稿过 `P0-B4` |
| `merge_p0a_survey` | `python3 -I docs/phase0/field-kit/merge_p0a_survey.py --self-test` | `0` / `Pass` | 6×12、R3 分离、合成/违禁词全拒 |
| `export_portable_bundles` | `python3 -I docs/phase0/field-kit/export_portable_bundles.py --self-test` & 导出 | `0` / `Pass` | `bash -n`/负向过滤/审计全过 |
| `phase0_readiness_dashboard` | `--self-test` & 实仓运行 | `0` / `Pass`（实仓 `BLOCKED`） | 4 场景全过，精准列出 6 项缺口（含 `iosSafari`） |

## 2. 关键量化指标与取证结果

### 2.1 工作线 A（`P0-B1` `Pss` vs `VmRSS`、DMABUF 对比、`.deb` `ldd` 审计、`P0-B2/B3` ACL）
- **默认模式 vs `WEBKIT_DISABLE_DMABUF_RENDERER=1`（均为 `Pass`、`pssComplete=true`、`SwapPss=0 KiB`、`aclErrors=[]`、`groupAlive=false`、`orphans=[]`）**：

| 模式 | 冷启耗时 | 进程树 `VmRSS` | 去重物理 `Pss` | `Pss` 相对 `VmRSS` 差额 | 进程拆分（`Pss` / `VmRSS` KiB） |
| :--- | ---: | ---: | ---: | ---: | :--- |
| 默认渲染器 | `1004.948 ms` | `459.973 MiB` (`471,012 KiB`) | `145.046 MiB` (`148,527 KiB`) | `-314.927 MiB`（降幅 `68.47%`） | 主 `54,965/189,448` · Net `10,789/49,464` · Web `82,773/232,100` |
| 禁 DMABUF | `502.968 ms` (`-501.98 ms`) | `437.180 MiB` (`447,672 KiB`, `-22.793`) | `131.216 MiB` (`134,365 KiB`, `-13.830`) | `-305.964 MiB` | 主 `65,861/199,740` · Net `10,801/49,424` · Web `57,703/198,508` |

- **`.deb` 与 `lddAudit`（`Pass`）**：产物 `2,430,136 B`（SHA-256 `5497214632d8c1bcf895f09a3b2662dd38bc8fdd73c19bbf63ac3a18c547bb7d`），解包二进制 SHA-256 `cf1a617ac42d22b3347b25cf3f5a77654b2918179ea946bb2661bc4af88de2d6`；`ldd` 解析 **`127`** 个动态库、归属 **`111`** 个 Debian 包、`DEB_DEPENDS` 传递闭包 **`292`** 个包；`notFound=[]`、`unexpectedExternal=[]`、`unownedPaths=[]`、`uncoveredPackages=[]`、`missingKeyLibs=[]`、`appindicatorDeclared=true`（`libayatana-appindicator3-1 | libappindicator3-1` 为运行期 `dlopen` 声明）。`DEB_DEPENDS` 无需补改。
- **`P0-B1` 人工项**：6 项 `L-IME-01..L-PKG-01` 保持 `NotRun`，整体 `Blocked / exit 10`。
- **`P0-B2` / `P0-B3` ACL 同步**：均验证 `capabilities/default.json` 存在、`windows == ["main"]`、`permissions == ["core:event:allow-listen", "core:event:allow-unlisten"]`、`wildcards=[]`、`unapproved=[]`（`aclContract.status == "Pass"`、`staticContract == "Pass"`、`typescriptStrict == "Pass"`、`P0-B3` `universalSelfTest == true`）；因缺实机维持 `Blocked / exit 10`。

### 2.2 工作线 B（`P0-B5` 自动化 SBOM 与模板更新）
- **`phase0-sbom.json`**：SHA-256 `0546df1552279346b266d7190a99274929b4983e0b4676ac0b08a8b5e9a9961d`（位于 `target/phase0/b5-sbom/`，不入 Git）。
- **统计闭环**：覆盖 **6 个 Cargo 原型**（`m1-rpk-yamux` 88/1、`m2-fs-atomic` 0/2、`m3a-https` 113/1、`m3b-resume` 79/1、`b1-tauri-linux` 383/1、`p0-a-net-probe` 4/1）与 `frontend`（`0` 外置锁定 npm 包，根占位包 `private: true` 声明 `MIT OR Apache-2.0`、`license-checker` 按私有包规则打印 `UNLICENSED`）。
- **去重总计**：**449** 个外置 Cargo crate + **7** 个本地包 + **0** 个外置 npm 包；`unapproved=0`、`gplFamilyRequired=0`、`unknownLicense=0`、`dec014Mpl20=5/5`（`cssparser@0.38.0`、`cssparser-macros@0.7.1`、`dtoa-short@0.3.5`、`option-ext@0.2.0`、`selectors@0.41.0`，含完整上游仓库 URL）；另有 `2` 个双许可仅提及项 `r-efi@{5.3.0,7.2.0}`（`MIT OR Apache-2.0 OR LGPL-2.1-or-later`，选用 MIT/Apache-2.0）。
- **模板与 `P0-B5`**：`third-party-notices-template.md`（SHA-256 `84f76c658a10255cfc55557b3bcf73f7a40763acd29305a6be8bfb556852592f`）已消除 `<package>` 占位符与“5 原型”旧文；`P0-B5` 门禁 `cargoExitCodes=[0,0,0,0,0,0]`、`npmExit=[0]`、`sbomNoticesCheck.exitCode=0`，整体 `Pass / exit 0`。`deny.toml` 与根目录 `THIRD_PARTY_NOTICES.md` 未触碰。

### 2.3 工作线 C（外带分发包导出与就绪看板）
- **`target/phase0/field-bundles/`**（零 `target/`/`dist/`/`gen/`/`node_modules/`/`secrets.json`/`.der`/`.key` 泄漏，`MANIFEST.sha256` 100% 匹配）：
  - `windows-field-bundle.zip`：`26` 文件，`66,658 B`，SHA-256 `759cf56327b0b7a0cfe4296f0f4d899a8357ac8921a85bf5f81cbe738caee53b`
  - `macos-field-bundle.tar.gz`：`26` 文件，`61,503 B`，SHA-256 `1920b8975ce5a2fbdd96cbe7cce343f1f16f70e58c72d4297e79a2cd3bd54ec2`
  - `campus-p0a-bundle.tar.gz`：`11` 文件（含预编译 Linux `responder`/`prober`），`498,387 B`，SHA-256 `d363b5a95a13af510729b3e61dfedf3fcf49bf0e211a61068768f59c74b8a4d4`
- **`phase0_readiness_dashboard.py`**：已正确过滤 `P0-SETUP` `safety-only` 与历史 `serial-slot-busy` 空壳收据，实时识别新 `P0-B1` / `P0-B5` 收据；当前判定 **`BLOCKED`**（`5/12` Pass，精准列出 `P0-A`, `P0-B1`, `P0-B2`, `P0-B3`, `P0-B4`, `P0-M2` 6 项缺口与下一条命令）。

### 2.4 工作线 D 取证说明（`P0-SETUP --safety-only` 历史输入差额）
- `P0-SETUP --safety-only` 返回 `Fail / exit 20`，原因：`Cargo/TS输入变化或出现新增build.rs等未审代码，禁止运行`。
- 逐项核对 `source-before.json`：`baselines match = True`（6 份核心基线 SHA-256 零变动）、`TESTABLE_SOURCE_SHA256` 与公共工具文件集合完全一致、`missing keys = []`、`changed keys = {}`，唯一差异为 **`extra keys = ['frontend/package-lock.json']`**（源自既有提交 `90fd390`，2026-12-18 `P0-B5`）。因 `P0-SETUP.py` 属本任务只读禁区，未做修改；建议总架构师下轮决定是否将 `frontend/package-lock.json` 登记入 `REVIEWED_INPUT_SHA256`。

## 3. 未覆盖项与仓库卫生
- **未覆盖项（诚实边界）**：`P0-B1` 6 项人工 GUI 实测与 `rpm`/`AppImage`、`P0-B4` 手机双浏览器真机、`P0-A` 校园 `NET-01..06` 实网、`P0-M2/B2/B3` Windows/macOS 实机；根目录 `THIRD_PARTY_NOTICES.md` 与 `P0-SETUP.py` 保持只读未改；`P0-B1` / `P0-B5` 本轮各仅跑 1 次（无本轮冗余旧 attempt 需归档；既有 Git 跟踪历史目录未动）。
- **边界核对**：`git status --short` 仅含白名单内修改与新增文件，零新依赖、`crates/` / `apps/` / `docs/specs/` / `tests/e2e-oracle/` 零触碰。

## 4. 总架构师查收优化、实测入库与 `DEC-016` 记录（2026-12-19）

1. **`P0-SETUP.py`**：补登 `frontend/package-lock.json`（`6f001600...`）后复跑 `--safety-only` 18/18 项 `Pass / exit 0`。
2. **`P0-B4.py` + 手机真机入库**：修复 `chrome_stop` / `firefox_stop` 进程组收尾与 `cleanup_profile` 2s 重试消除 `ENOTEMPTY` 竞态；将负责人实测的 `b4-phone-manual.json` 落库 `m3a-https/manual-verification.json` 并重跑 `P0-B4`（`desktopChrome`、`desktopFirefox`、`androidChrome` 三端全 `Pass`，仅余 `iosSafari=NotRun`）。
3. **`P0-B1` Linux 真机入库**：落库 `b1-tauri-linux/manual-verification.json` 并重跑 `P0-B1`（`L-IME-01-X11-fcitx5` 与 `L-TRAY-01-GNOME` 为 `Pass`、`L-DND-01` `Blocked`；默认 `Pss=143.692 MiB`/冷启 `1111.352 ms`，禁 DMABUF `Pss=129.838 MiB`/冷启 `483.238 ms`）。
4. **`P0-B5` 干净检出弹性 + 看板解析**：新增 `--ensure-sbom` 并在清删 `phase0-sbom.json` 后重跑 `P0-B5` `Pass / exit 0`；修复 `phase0_readiness_dashboard.py` 对 `P0-B4` `metrics["subitems"]` 的优先读取。
5. **关闭 `OPEN-01`（`DEC-016`）**：用户拍板 Phase 1 与开发验证期在线聊天严格限定仅直连，禁止经中继转发。
