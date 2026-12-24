# 任务卡 T-016（跨平台打包就绪与云端构建矩阵）：Windows / macOS 安装包脚本 + `.ico`/`.icns` 品牌图标 + GitHub Actions CI/Release 矩阵 + 多平台 SBOM

- **任务编号**：`T-016`（跨平台发行准备任务，逐波落盘检查点）
- **签发日期**：`2026-12-25`
- **基准分支**：`main`（`T-015` 合入后）
- **目标特性分支**：`feat/t016-cross-platform-packaging-and-ci-matrix`
- **对应交接路径**：`docs/handoffs/T-016-handoff.md`

---

## 1. 任务目标与全局作用

- **背景**：截至 `T-015`，Linux 端已达成试点 RC 级闭环（`571/571` 测试、`41/41` 前端、`13/13` Tauri、零警告、一键 `scripts/package_linux.sh` 产出含品牌图标与 SBOM/Notice/Licenses 的 `.deb`、`AT-SPI` 真窗点击 E2E 通过、主流 `README.md` 与 `docs/guides/` 就绪）。
- **为什么走原生 CI 矩阵而非在 Linux 硬交叉打包**：本机仅安装 `x86_64-unknown-linux-gnu`；Windows 的 `libsqlite3-sys` C 编译 / WebView2 loader / 代码签名 / NSIS 与 macOS 的 `osxcross` SDK 限制、`DMG`、`codesign`/`notarytool`、`WKWebView`/`F_FULLFSYNC` 均应通过**目标 OS 原生 Runner（GitHub Actions）**可靠出包。
- **本步做什么（3 波次一次性备齐三端打包资产与云端矩阵）**：
  1. **Wave 1 — 跨平台品牌图标（`.ico` / `.icns`）+ `generate_sbom.py` 多平台兼容 + `tauri.conf.json` 打包配置**；
  2. **Wave 2 — `scripts/package_windows.ps1`、`scripts/package_macos.sh` 与 `.github/workflows/{ci,release}.yml`（Linux / Windows / macOS 原生构建与发布矩阵，含随包 SBOM / `THIRD_PARTY_NOTICES.md` / 双许可 + 校验和）**；
  3. **Wave 3 — 静态校验 / Linux 本机实跑兼容性检查 + 更新 `docs/guides/build-and-packaging.md` 与 `README.md`（CI 与打包章节）+ 两维度只读审查 → 硬门停机**。
- **诚实边界（本卡绝不伪装已完成）**：本机为 Linux，**无法在本地执行 Windows `.exe`/`.msi`/`.zip` 或 macOS `.dmg` 真构建、代码签名与 `P0-B2`/`P0-B3` 实机验收**——相关脚本与 workflow 仅做语法、静态审查与结构自测，运行结果须诚实标 `NotRun`（待推上 GitHub Actions 或对应实机首次跑通）。

---

## 2. 分支、离线约束、编排自由度与只读禁区

1. **分支与禁提交红线**：从 `main` 创建并切换到 `feat/t016-cross-platform-packaging-and-ci-matrix`；**严禁改动 `main`，严禁执行 `git commit / push / merge`**。
2. **编排自由度**：不写死子智能体派发方式、数量、并发上限或模型选择——请按当前 harness 自由采用“主控 + 子智能体”并行或按序推进；仅守住“同一文件/目录同一时刻单写入者”与“直接核查磁盘实证和退出码”。
3. **100% 离线、零新增外部依赖**：仅使用本机已有 Python 3（`struct`/标准库即可零依赖编码 `.ico` 与 `.icns` 或用现有 `Pillow`）、`bash`、Git、离线 Rust（`target/phase0/cargo-home`）；严禁联网安装新 crate、npm 包或工具；严禁改动 `Cargo.lock`、`package-lock.json` 与 `deny.toml`。
4. **只读禁区**：**严禁修改** `AGENTS.md`、`docs/decisions/`、`docs/adr/`、`docs/specs/`、`docs/phase0/`、`docs/reviews/`、`docs/tasks/`、`docs/design/brand/`、`tests/e2e-oracle/`、`THIRD_PARTY_NOTICES.md`、根 `deny.toml`、`apps/desktop-tauri/src-tauri/{Cargo.*,deny.toml}`、`apps/web-ui/package*.json`、`crates/` 业务代码（除非 `T-016` 静态核查发现必须修的 Win/macOS 打包路径微瑕疵，须在交接单说明且不得改动协议/核心逻辑）与旧仓。确保 `P0-SETUP` 6/6 基线 SHA-256 零变动。
5. **检查点**：每波收口更新 `docs/handoffs/T-016-handoff.md`；原始日志放 `target/p1-meta/t016/`（gitignored）。

---

## 3. 精简必读指针（≤5 个入口）

1. [docs/STATUS.md](../../STATUS.md)
2. [docs/handoffs/T-015-handoff.md](../../handoffs/T-015-handoff.md)（最新 `scripts/` 现状与 `tsc 7.0.2` 提示）
3. [scripts/render_brand_icons.py](../../../scripts/render_brand_icons.py) & [scripts/generate_sbom.py](../../../scripts/generate_sbom.py) & [scripts/package_linux.sh](../../../scripts/package_linux.sh)
4. [apps/desktop-tauri/src-tauri/tauri.conf.json](../../../apps/desktop-tauri/src-tauri/tauri.conf.json)
5. [docs/guides/build-and-packaging.md](../../guides/build-and-packaging.md)

---

## 4. 允许修改白名单

- `scripts/`（升级 `render_brand_icons.py` 支持生成/校验 `.ico` + `.icns`，升级 `generate_sbom.py` 支持跨平台 `platform`/可选包解析，新建 `package_windows.ps1`、`package_macos.sh`）
- `apps/desktop-tauri/src-tauri/icons/`（新增 `icon.ico`、`icon.icns`；维持既有 PNG 与 SVG 零退化）
- `apps/desktop-tauri/src-tauri/tauri.conf.json`（更新 `bundle.icon`、Windows NSIS/WebView2 与 macOS bundle 元数据；**Linux 行为保持不变**）
- `.github/workflows/`（新建：`ci.yml` 与 `release.yml`）
- `docs/guides/build-and-packaging.md` & `README.md`（仅补充三端 CI/Release 触发说明与打包命令，零死链、不伪造已通过徽章）
- `docs/handoffs/T-016-handoff.md`（新建，≤160 行）
- `docs/STATUS.md`（仅顶部写入者置`空闲`与 §1.3 索引追加；严禁改 §2/§3）

---

## 5. 三波次实施清单

1. **Wave 1 — 跨平台品牌图标、多 OS SBOM 与 `tauri.conf.json` 配置**：
   - 扩展 `scripts/render_brand_icons.py`（零新依赖，基于现有 PNG 输出生成并校验）：
     - `apps/desktop-tauri/src-tauri/icons/icon.ico`（内嵌 `16/32/48/64/128/256` RGBA PNG frames，按标准 ICO 头写入并在 `--check` 校验魔数/帧数/尺寸）；
     - `apps/desktop-tauri/src-tauri/icons/icon.icns`（内嵌标准 PNG-based macOS ICNS chunk：`icp4`/`icp5`/`icp6`/`ic07`/`ic08`/`ic09`/`ic10` 按需涵盖 `16/32/64/128/256/512`，使用 `gridyard-dark.svg` 离线光栅化并在 `--check` 校验 `icns` 魔数/总长/chunk 列表）；
     - 保持既有 `32x32.png`、`128x128.png`、`128x128@2x.png`、`icon.png`、`gridyard-desktop.svg` 完全合格且权限 `0o644`；
   - 扩展 `scripts/generate_sbom.py`：兼容 Windows / macOS `package-lock.json` 平台可选包（如 `@esbuild/win32-x64`、`@esbuild/darwin-arm64`、`@esbuild/darwin-x64`）以及无隔离 `target/phase0/cargo-home` 的纯在线 CI Runner 环境（自动探测 `CARGO_HOME`、支持 `--online` 参数），保留 `--self-test` 全绿并新增多 OS 解析单测；
   - 更新 `apps/desktop-tauri/src-tauri/tauri.conf.json`：`bundle.icon` 加入 `icons/icon.ico` 与 `icons/icon.icns`；设置合理的 `bundle.targets`（注意 Linux `package_linux.sh` 仍直接用 release 二进制 + `build_deb.py`，不要破坏现有 `.deb` 打包！如使用 `tauri build` 命令行 `--bundles` 覆盖目标即可）、Windows `webviewInstallMode`（**离线提示 / 不在无网环境强制下载外网程序**，遵循零公网/离线友好原则并在文档写明！）、macOS `minimumSystemVersion` 与 `category` / `bundle.resources`（确认三端都能随包携带 `THIRD_PARTY_NOTICES.md`、`LICENSE-MIT`、`LICENSE-APACHE` 与 `sbom.json`；若 Linux `build_deb.py` 与 `tauri.conf.json` 的 `resources` 需区分，写清晰注释并在文档说明）。
   - 写入 Wave 1 检查点。

2. **Wave 2 — Windows / macOS 打包脚本与 GitHub Actions CI/Release 矩阵**：
   - **`scripts/package_windows.ps1`**（PowerShell 5.1/7 兼容，`$ErrorActionPreference = 'Stop'`）：
     - 串联 `apps/web-ui`（`npm ci` / `build --check-portal` / `typecheck`〔自动检测全局/本地/预置 `tsc`〕/ `node --test`）→ `render_brand_icons.py --check` → `generate_sbom.py --online` → `gridyard-server.exe` release → `gridyard-desktop` release / `tauri-cli` 打 NSIS（`.exe`）+ MSI（可选）或便携版 `.zip`（含 `gridyard-desktop.exe`、`sbom.json`、`THIRD_PARTY_NOTICES.md`、`LICENSE-MIT`、`LICENSE-APACHE`）→ 输出至 `target/dist/windows/` 并生成 `SHA256SUMS.txt`；支持 `-DryRun` 与 `-SkipTests`；
   - **`scripts/package_macos.sh`**（`set -euo pipefail`，兼容 macOS bash 3.2！）：
     - 支持 `--arch arm64|x64|universal`、`--dry-run`、`--skip-tests`；串联前端 → 图标校验 → SBOM → `gridyard-server` release → `gridyard-desktop` `.app` / `.dmg`（可选 `CODESIGN_IDENTITY` / `NOTARY_*` 环境变量，未设则明确打印「未签名试点包，仅限本地测试」）；随包嵌入合规文档与 `sbom.json` 至 `Contents/Resources/` → 输出至 `target/dist/macos/` 并生成 `SHA256SUMS.txt`；
   - **`.github/workflows/ci.yml`**（PR / push `main` 触发，最小 `permissions: contents: read`，Action 钉版本且遵循安全写法——**禁止把 `${{ github.event.* }}` 等不可信输入直接插值进 `run:`**）：
     - `ubuntu-latest`：核心 7 crate `fmt`/`clippy -D warnings`/`test`/`cargo-deny`/`cargo tree` 零 GUI、`apps/web-ui` 校验与测试、`scripts/` 自测、桌面壳 `clippy`/`test`（可选）；
     - `windows-latest`：核心 7 crate（含 `fs-atomic`/`storage`/`net`/`web-portal`/`core`/`server`）`clippy -D warnings` 与 `test`（直接覆盖 `T-014` 修完但本地无法编译的 Windows 分支！）、桌面壳 `check`/`test`；
     - `macos-latest`：核心 7 crate（重点覆盖 `BASE-005` `ENOTSUP` / `F_FULLFSYNC`！）`clippy -D warnings` 与 `test`、桌面壳 `check`/`test`；
     - 注：CI 中 `typecheck.mjs` 若 `apps/web-ui/package.json` 仍未内置 `typescript`，请在 CI 步骤用固定版本 `npx --no-install` 或临时安装并清晰注释（**不擅自改仓库只读的 `package.json`/`package-lock.json`！**）。
   - **`.github/workflows/release.yml`**（仅 `workflow_dispatch` 与 `v*` tag 触发，最小权限 `contents: write`）：
     - 矩阵构建三端安装包 + 三端 `gridyard-server` + 各自 `sbom.json` + `SHA256SUMS.txt`：
       - `ubuntu-24.04`（`linux-amd64`）：调用 `./scripts/package_linux.sh` + `./scripts/build_server_release.sh`（`.deb` + `gridyard-server`）；
       - `windows-latest`（`windows-amd64`）：调用 `pwsh ./scripts/package_windows.ps1`（`.exe` / `.msi` / 便携 `.zip` + `gridyard-server.exe`）；
       - `macos-latest`（`macos-arm64` / `x64`）：调用 `./scripts/package_macos.sh`（未签名试跑 `.dmg` + `gridyard-server`）；
     - 上传 Actions Artifacts；仅在 `v*` tag 时创建 **Draft Release**（便于负责人人工验收后发布！）；
   - 写入 Wave 2 检查点。

3. **Wave 3 — 验证、文档同步与两维度只读审查 → 硬门停机**：
   - 实跑本机可验项：`scripts/render_brand_icons.py` + `--check`（确认 `.ico`/`.icns`/PNG/SVG 全过）、`scripts/generate_sbom.py --self-test`、`python3 -I -m py_compile`、`bash -n scripts/package_linux.sh scripts/build_server_release.sh scripts/package_macos.sh`、YAML 语法解析检查 `.github/workflows/{ci,release}.yml`（无 `pwsh` 则静态审查 PS1 语法并诚实标 `NotRun`）、`scripts/package_linux.sh --dry-run` 或完整实跑一次验证 `tauri.conf.json` 更新未破坏 Linux `.deb` 打包；
   - 更新 `docs/guides/build-and-packaging.md` 与 `README.md`（写明「Linux 为何不直接交叉打包 Win/macOS」「如何用 GitHub Actions 一键产三端包」「Win/macOS 本地打包步骤与未签名提示」「`v*` tag Draft Release 流程」）；核查全部文档零死链、零外链、零指向 `/target/` 的链接；
   - 核查 `P0-SETUP` 6/6 SHA-256 零变动、只读禁区零改动、零残留进程；
   - 执行两维度只读审查（CI/脚本安全性；跨平台配置/文档真实性），收敛至 `0 BLOCKING / 0 未修 MAJOR`；定稿 `docs/handoffs/T-016-handoff.md` 与 `docs/STATUS.md`（仅顶部写入者置`空闲` + §1.3 索引），停手汇报。

---

## 6. 量化验收标准

- `apps/desktop-tauri/src-tauri/icons/{icon.ico,icon.icns}` 由 `scripts/render_brand_icons.py` 离线生成并通过 `--check`（魔数、帧数、尺寸、权限 `0o644`），既有 PNG/SVG 零退化。
- `scripts/generate_sbom.py --self-test` 全过（含多 OS 可选包测试用例）；`scripts/package_windows.ps1`、`scripts/package_macos.sh` 与 `.github/workflows/{ci,release}.yml` 全部落盘并通过静态/YAML/shell 语法与安全审计。
- Linux `.deb` 打包兼容性未受 `tauri.conf.json` 更新破坏；`docs/guides/build-and-packaging.md` 与 `README.md` 准确更新且零死链。
- `P0-SETUP` 6/6 SHA-256 零变动；诚实标明 Windows / macOS 真实编译、签名与 `P0-B2`/`P0-B3` 实机验证为 **`NotRun`**。

---

## 7. 交接契约

1. `docs/handoffs/T-016-handoff.md`（≤160 行）：三波次矩阵、`.ico`/`.icns` 结构核验、多平台 SBOM 自测、脚本与 workflow 摘要、Linux 兼容性验证、两维度审查结论、首次推送触发 GitHub Actions 的操作步骤、诚实 `NotRun` 清单。
2. 仅更新 `docs/STATUS.md` 顶部写入者（`空闲`）与 §1.3 索引（严禁改 §2/§3）。
3. 停手汇报，**严禁执行 `git commit / push / merge`**。

---

## 总架构师验收评语（2026-12-25）

- **结论**：`Accept & Merge`（Linux 侧可验证项全部 `Pass`，零编译警告、零锁文件变更、`P0-SETUP` 6/6 SHA-256 零变动）。
- **关键加值**：除原定 `.ico`/`.icns`、Win/macOS 打包脚本与 `.github/workflows/{ci,release}.yml` 外，提前审计并修复了 5 处跨平台切换隐患（`plan.rs` Windows `CON`/symlink 测试、`macos.rs` `BASE-005` `ENOTSUP` 回退顺序、`desktop-tauri` 显式 `tokio/io-util`、`typecheck.mjs` 跨平台探测、`generate_sbom.py` `license-checker-rseidelsohn` 探测），并修复了 `package_windows.ps1` 的 `exit 0` 提前终止与 PowerShell 5.1 BOM 问题。
- **诚实边界**：Windows / macOS 原生构建、签名与 `P0-B2`/`P0-B3`/`P0-M2` 实机验收诚实保持 `NotRun`，将在 `platform/windows` 与 `platform/macos` 专属分支及 GitHub Actions 矩阵首跑闭环。
