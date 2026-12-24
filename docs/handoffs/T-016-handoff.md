# T-016 交接单：跨平台打包资产、Bug 预修与 GitHub Actions 三端矩阵

- **任务卡**：[T-016-cross-platform-packaging-and-ci-matrix.md](../tasks/archive/T-016-cross-platform-packaging-and-ci-matrix.md)
- **分支**：`feat/t016-cross-platform-packaging-and-ci-matrix`（基于 `main @ 25a2923`）
- **日期**：2026-12-25
- **结论**：Linux 侧可验证项全部 `Pass`（零编译警告、零锁文件变更、`P0-SETUP` 6/6 SHA-256 零变动）；Windows / macOS 原生编译、代码签名与 `P0-B2`/`P0-B3` 实机验收诚实保持 **`NotRun`**（待在 `platform/windows`、`platform/macos` 专属分支或 GitHub Actions 首跑闭环）。

---

## 1. 三波次执行总览

| 波次 | 范围 | 状态 | 关键结果 |
| :--- | :--- | :--- | :--- |
| Wave 1 | 跨平台源码预审与预修、`.ico`/`.icns`、多 OS SBOM、`tauri.conf.json`、`typecheck.mjs` | `Pass` | 见 §2–§3；`Cargo.lock` / `package-lock.json` 零改动 |
| Wave 2 | `scripts/package_windows.ps1`、`scripts/package_macos.sh`、`.github/workflows/{ci,release}.yml` | `Pass`（静态/语法） | Win/macOS 实跑为 `NotRun`；CI 最小权限 `contents: read`、Release 仅 `v*` Draft 且最小权限 `contents: write` |
| Wave 3 | Linux 全套回归、文档同步与 `.deb` 复打验证 | `Pass` | 见 §4；全部链接零死链、零外链、零 `target/` 链接 |

---

## 2. 提前排查并修复的跨平台隐患（切换系统免返工）

1. **`crates/gridyard-net/src/transfer/plan.rs`**：原 `symlinks_and_unsafe_names_are_rejected` 未加 `#[cfg(unix)]` 且尝试在盘上创建 Windows 保留名 `CON`。已拆分为 `#[cfg(unix)] symlinks_are_rejected`、`#[cfg(not(windows))]` 保留名测试与 `#[cfg(windows)]`（`\\.\CON`，在文件系统访问前即由 `validate_component` 拒报 `UnsafePath`）。
2. **`crates/gridyard-fs-atomic/src/platform/macos.rs`（闭合 `BASE-005`）**：`rename_error_is_unsupported` 先排除 `rename_error_allows_fallback(err)`，避免 macOS 将 `ENOTSUP`/`EOPNOTSUPP` 归类为 `ErrorKind::Unsupported` 时提前阻断硬链回退。
3. **`apps/desktop-tauri/src-tauri/Cargo.toml`**：显式补列 `tokio` 的 `"io-util"` feature（已在既有 `Cargo.lock` 中统一解析，零锁文件变更、零新 crate）。
4. **`apps/web-ui/scripts/typecheck.mjs`**：支持跨平台自动探测 `TSC_BIN` → 离线缓存 `target/phase0/tool-installs/typescript/.../tsc(.cmd)` → 本地 `node_modules/.bin/tsc(.cmd)` → `PATH`（Windows 下 `shell: true`）。
5. **`scripts/generate_sbom.py`**：`resolve_license_checker` 同时探测 `license-checker` 与 `license-checker-rseidelsohn`（修复 CI `npm install -g license-checker-rseidelsohn` 后的命令名差异）；补充跨平台 npm 可选包单测 `test_npm_optional_platform_packages_cross_os`。
6. **`scripts/package_windows.ps1`**：修复 `Run-Step` 内 `exit 0` 提前终止整脚本的问题（改用 `return` / `throw`）、`finally` 中安全恢复 `CARGO_TARGET_DIR`、通过 BOM-free UTF-8 临时 `--config` JSON 在 NSIS/MSI 构建时注入 `sbom.json` 与三份合规声明（不影响常规 `cargo test`）。

---

## 3. 跨平台图标与打包资产核验

| 文件 | 规格 | 权限 | SHA-256 |
| :--- | :--- | :--- | :--- |
| `apps/desktop-tauri/src-tauri/icons/icon.ico` | 6 帧 RGBA PNG（`16/32/48/64/128/256`），`26,425 B` | `0o644` | `971dab028c5ba004dda928c7c970849ac3dbfd0ff403645045684e2e42cc38fc` |
| `apps/desktop-tauri/src-tauri/icons/icon.icns` | 6 chunk（`icp4`–`ic09`），`51,385 B` | `0o644` | `b2de8ef4c0beb36950ba9d25ec70ef1f5573b0595d5b8aa013530b25005c4e42` |
| 既有 4 张 PNG + `gridyard-desktop.svg` | 与 `docs/design/brand/gridyard-dark.svg` 一致 | `0o644` | `render_brand_icons.py --check` `Pass` |

`apps/desktop-tauri/src-tauri/tauri.conf.json` 已加入 `icon.ico`/`icon.icns`、`windows.webviewInstallMode: { "type": "skip" }`（遵守零公网离线友好）与 `macOS.minimumSystemVersion: "12.0"`（已对照 `tauri-utils 2.11.1` `config.rs` serde 定义核实）。

---

## 4. Linux 本机实跑验证收据

| 检查 / 命令 | 退出码 | 结果 |
| :--- | ---: | :--- |
| `python3 -I -m py_compile scripts/{render_brand_icons,generate_sbom}.py` | `0` | `Pass` |
| `python3 -I scripts/render_brand_icons.py --check` | `0` | `Pass`（7/7 图标 `0o644`） |
| `python3 -I scripts/generate_sbom.py --self-test` | `0` | `Pass`（6/6，含跨平台可选 npm 包） |
| `bash -n scripts/{package_linux,build_server_release,package_macos}.sh` | `0` | `Pass` |
| PyYAML 解析与不可信 `${{ github.event.* }}` 扫描（`ci.yml`, `release.yml`） | `0` | `Pass`（`ci.yml` 1 矩阵 job；`release.yml` 4 jobs） |
| 文档链接审计（`README.md`, `build-and-packaging.md`, `dev-setup.md`） | `0` | `Pass`（`DEAD_LINKS=[]`, `TARGET_LINKS=[]`, `EXT_LINKS=[]`） |
| `P0-SETUP.py` `BASELINES` SHA-256 核对 | `0` | `Pass`（6/6，`MISMATCHES={}`） |
| `apps/web-ui`: `typecheck.mjs` + `build.mjs --check-portal` | `0` | `Pass`（字节级一致） |
| `cargo fmt --all -- --check` + `clippy -p gridyard-fs-atomic -p gridyard-net --all-targets --offline -- -D warnings` + `cargo test` | `0` | `Pass`（连同桌面壳共 35 组 `172 passed / 0 failed / 0 ignored`） |
| `apps/desktop-tauri/src-tauri`: `clippy --all-targets --locked --offline -- -D warnings` + `cargo test --locked --offline` | `0` | `Pass`（`13/13`，零警告，`Cargo.lock` 零变更） |
| `bash scripts/package_linux.sh`（完整实跑，含 `41/41` 前端 + SBOM + release + `.deb` 审计） | `0` | `Pass`（`deb`: `6,977,934 B`, `1236ce5a...f8`, `extractedShaMatch=true`, `ldd 127/0`; `sbom`: `d5e65c5e...91`, `licenseViolations=[]`） |

---

## 5. 诚实未覆盖清单（`NotRun`）与后续分支操作

- **未在本地执行（`NotRun`）**：
  - `scripts/package_windows.ps1`（本机无 `pwsh` 与 Windows SDK/MSVC）与 `P0-B2`/`P0-M2` Windows 实机测试；
  - `scripts/package_macos.sh`（本机非 macOS，无 SDK/`hdiutil`/`codesign`）与 `P0-B3`/`P0-M2` macOS 实机测试；
  - GitHub Actions `ci.yml` / `release.yml` 首次云端实跑。
- **双系统专属分支**：从合入后的 `main` 派生并推送 `platform/windows`（附 `scripts/setup_windows.ps1` 与 `WINDOWS-START-HERE.md`）与 `platform/macos`（附 `scripts/setup_macos.sh` 与 `MACOS-START-HERE.md`），切换系统后直接 `git checkout` 一键验环境、跑测试与出包。
- **云端 Draft Release**：推送 `v*` 标签（如 `v0.1.0-alpha.1`）或在 GitHub Actions 手动运行 `Cross-Platform Release Matrix`。
