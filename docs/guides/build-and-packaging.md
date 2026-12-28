# 构建与打包指南（Build & Packaging）

本指南说明如何从源码生成前端产物、品牌图标、统一 SBOM、Linux `.deb` 安装包与独立 `gridyard-server` 可执行文件，并如实列出 Windows / macOS 目标当前的打包路径与待验状态。

---

## 1. 脚本总览

| 脚本 | 作用 |
| :--- | :--- |
| [scripts/render_brand_icons.py](../../scripts/render_brand_icons.py) | 离线从 `docs/design/brand/gridyard-dark.svg` 生成 32/128/256 RGBA PNG、Windows `icon.ico`（6 帧）、macOS `icon.icns`（6 chunk）并拷贝 SVG（强制 `0644`，支持 `--check`） |
| [scripts/generate_sbom.py](../../scripts/generate_sbom.py) | 聚合根 7 crate、桌面壳独立 workspace 与 `apps/web-ui` npm 许可（兼容跨平台可选包与在线 `--online`），生成统一 `sbom.json`（支持 `--check-licenses`、`--self-test`） |
| [scripts/build_server_release.sh](../../scripts/build_server_release.sh) | 构建无头 `gridyard-server` release（零警告守卫），输出至 `target/dist/linux/` 并打印大小、`SHA-256`、`ldd` |
| [scripts/package_linux.sh](../../scripts/package_linux.sh) | 一键串联前端检查 → 图标检查 → SBOM 与许可校验 → Tauri release（零警告）→ `.deb` 组装与自检 |
| [scripts/package_windows.ps1](../../scripts/package_windows.ps1) | Windows 原生打包（PowerShell 5.1/7+）：产出 `gridyard-server.exe`、便携 `.zip` 与可选 NSIS/MSI（附合规声明与 `SHA256SUMS.txt`） |
| [scripts/package_macos.sh](../../scripts/package_macos.sh) | macOS 原生打包（bash 3.2+，`--arch arm64|x64|universal`）：产出 `gridyard-server`、ad-hoc 试跑或 Developer ID 签名 `.dmg`（附合规声明与 `SHA256SUMS.txt`） |
| [scripts/check_release_version.py](../../scripts/check_release_version.py) | 校验 `vX.Y.Z` tag 与 Tauri/Cargo/Web metadata 版本一致 |
| [scripts/sign_windows.ps1](../../scripts/sign_windows.ps1) | 使用临时 PFX 对 Windows exe/MSI/便携包内 exe 做 Authenticode 签名并验证 |
| [scripts/notarize_macos.sh](../../scripts/notarize_macos.sh) | 使用 App Store Connect API key 提交、staple 和验证 macOS DMG |
| [scripts/write_release_manifest.py](../../scripts/write_release_manifest.py) | 对签名完成后的最终 release 目录重新生成确定性 SHA256SUMS |
| [.github/workflows/release.yml](../../.github/workflows/release.yml) | `pilot` 手动试跑或 `vX.Y.Z` production tag：三端原生并行打包、签名/公证、provenance、Draft Release |
| [发布签名指南](release-signing.md) | GitHub Secrets、证书、公证和 Draft Release 操作流程 |
| [apps/desktop-tauri/scripts/build_deb.py](../../apps/desktop-tauri/scripts/build_deb.py) | 底层 `.deb` 组装器与解压审计器（强制要求 `--sbom`，校验 `ldd`、图标尺寸/权限、合规文档哈希/权限） |

---

## 2. 前端构建与内嵌门户同步

```bash
cd apps/web-ui
node scripts/typecheck.mjs   # 需预置 target/phase0/tool-installs/typescript（tsc 7.0.2）
node scripts/build.mjs --check-portal
node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs
```

- `build.mjs` 会直接拼接 `docs/design/tokens.css`，避免设计 Token 手动拷贝漂移。
- 桌面端输出至 `apps/web-ui/dist/desktop/`；手机门户输出至 `apps/web-ui/dist/portal/`，并与 `crates/gridyard-web-portal/src/{index.html,panel.js}` 做逐字节一致性核验。
- 修改 `portal/` 源码或门户共享模块后，先运行 `node scripts/build.mjs --sync-portal` 更新内嵌文件，再运行 `--check-portal`。

---

## 3. 品牌图标光栅化与校验

唯一权威图标源文件：`docs/design/brand/gridyard-dark.svg`（暗底官方图标）。

```bash
# 重新生成 32x32.png / 128x128.png / 128x128@2x.png / icon.png / gridyard-desktop.svg（mode 0644）
python3 scripts/render_brand_icons.py

# 仅校验存在性、0644 权限、8-bit RGBA 尺寸及 SVG SHA-256 一致性
python3 scripts/render_brand_icons.py --check
```

---

## 4. 统一 SBOM 生成与许可门禁

```bash
# 运行脚本内置自测（合成正负例，不修改仓库）
python3 scripts/generate_sbom.py --self-test

# 生成并严格校验全部三个工作区（自动识别离线 target/phase0/cargo-home 或常规 Cargo 环境）
python3 scripts/generate_sbom.py \
  --output target/dist/linux/sbom.json \
  --check-licenses
```

`--check-licenses` 会执行以下硬门禁：

- 根核心工作区（7 crate）：禁止 GUI crate（`tauri`/`wry`/`tao`/`webkit2gtk*`）、禁止任何 `MPL-2.0` 与强传染性 `GPL`/`AGPL`/`LGPL`。
- 桌面壳独立工作区（`apps/desktop-tauri/src-tauri/`）：禁止强传染性许可，且仅允许 `DEC-014` 批准的 5 个未修改上游 `MPL-2.0` crate（`cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`）。
- 前端（`apps/web-ui/`）：调用 `license-checker`（优先 `--license-checker`，其次 `PATH`，最后 `target/phase0/tools/bin/license-checker`）核验所有外部 npm 包均为 `MIT` 且覆盖 `package-lock.json` 全部非可选包。

---

## 5. Linux 一键打包（`.deb`）与安装验证

```bash
# 预览执行步骤（不写入构建产物）
./scripts/package_linux.sh --dry-run

# 完整构建与打包（默认输出到 target/dist/linux/）
./scripts/package_linux.sh
```

常用参数与环境变量：

- `--skip-tests`：跳过 `apps/web-ui` 的 `node --test`（仅调试用，正式出包请勿跳过）。
- `--out-dir <path>`：自定义输出目录（默认 `target/dist/linux/`）。
- `GY_OFFLINE=1` / `GY_ONLINE=1`：强制离线或联网模式。
- `GY_TAURI_TARGET_DIR`：覆写桌面壳 Cargo 输出目录（默认 `target/p1-tauri`）。

### 安装与合规内容核查

```bash
sudo apt install ./target/dist/linux/gridyard-desktop_0.1.0_amd64.deb

# 核查随包二进制、桌面项、多尺寸图标与合规声明（均须 0644）
dpkg -L gridyard-desktop
ls -la /usr/share/doc/gridyard-desktop/
# 应包含：sbom.json、THIRD_PARTY_NOTICES.md、LICENSE-MIT、LICENSE-APACHE
```

卸载：

```bash
sudo apt remove gridyard-desktop
```

> `.desktop` 启动项默认以 `env WEBKIT_DISABLE_DMABUF_RENDERER=1 /usr/bin/gridyard-desktop` 启动，符合 `DEC-003` 与 `OPEN-02` 的 Linux 渲染稳定性约定。

### Wave 2 桌面壳新依赖、单一 `zbus 5.x` 校验与运行时说明

`apps/desktop-tauri/src-tauri/Cargo.toml` 在 Wave 2（`DEC-026` B15/B16）引入了以下三项许可合规依赖（均为 `MIT` / `Apache-2.0` 双许可，零 `GPL`/`MPL` 新增）：

- `tauri-plugin-notification = "2"`（`2.8.1`，系统通知；Linux/BSD 经 `zbus 5`，macOS/Windows 走原生通知栈）
- `notify-rust = "=4.18.2"`（钉死 `4.18.2`，避免拉入 `zbus 6.x` 造成双版本膨胀）
- `tauri-plugin-opener = "2"`（`2.7.3`，文件管理器定位/打开目录；Linux/BSD 经 `zbus 5.9` 调用 `org.freedesktop.FileManager1` / XDG Portal，macOS 走 `objc2-app-kit`，Windows 走 `windows 0.62`）

**Linux 单一 `zbus 5.x` 校验与运行时降级**：

```bash
# 须仅出现单一 zbus v5.x（当前为 zbus v5.19.0），严禁出现 zbus v6.x 或多版本并存
CARGO_HOME="$PWD/target/phase0/cargo-home" cargo tree --offline --locked \
  --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml -i zbus
```

- Linux 运行时依赖桌面会话 D-Bus（`org.freedesktop.Notifications` 与 `org.freedesktop.FileManager1` / `org.freedesktop.portal.OpenURI`）；无通知守护进程或会话总线时通知静默降级、定位失败以脱敏错误返回，不中断主进程。
- **在线预热 / CI 覆盖离线默认**：仓库根 `.cargo/config.toml` 默认设置 `offline = true`；在 CI 或联网原生主机预热新依赖与执行构建时，须显式设置 **`CARGO_NET_OFFLINE=false`**（`.github/workflows/{ci,release}.yml`、`scripts/package_windows.ps1` 与 `scripts/package_macos.sh` 已默认注入）。

### `T-022` / `T-023` `.deb` 复打与校验命令

```bash
bash scripts/build_server_release.sh
bash scripts/package_linux.sh
sha256sum target/dist/linux/gridyard-server target/dist/linux/gridyard-desktop_*.deb target/dist/linux/sbom.json
dpkg-deb -c target/dist/linux/gridyard-desktop_*.deb | grep -E 'usr/bin/gridyard-desktop|share/doc/gridyard-desktop|icons'
```

---

## 6. `gridyard-server` 独立无头打包

```bash
# 预览命令
./scripts/build_server_release.sh --dry-run

# 构建 release（默认输出到 target/dist/linux/gridyard-server）
./scripts/build_server_release.sh
```

脚本会检查零编译警告，输出二进制字节数、`SHA-256` 以及 `ldd` 共享库清单（无 GUI 依赖）。部署与 systemd 配置见 [server-deployment.md](server-deployment.md)。

---

## 7. Windows 与 macOS 原生打包及 GitHub Actions 三端矩阵

> **为何不在 Linux 本机硬交叉打包 Windows / macOS 安装包**：本机仅安装 `x86_64-unknown-linux-gnu`。Windows 的 `libsqlite3-sys` C 编译、WebView2、NSIS/MSI 与签名，以及 macOS 的 SDK 许可、`DMG`、`codesign`/`notarytool` 与 `WKWebView`/`F_FULLFSYNC` 必须经由**对应操作系统原生宿主或 GitHub Actions 原生 Runner**构建与验收。

| 平台 | 目标格式 | 当前状态 | 备注 |
| :--- | :--- | :--- | :--- |
| Linux (`x86_64`) | `.deb` + `gridyard-server` | `Pass`（试点就绪） | Wayland / KDE / Dolphin 拖拽 / 干净机与 `fcitx5` 候选窗人工核对仍待闭环（`P0-B1` 余项） |
| Windows (`x86_64`) | 便携 `.zip` + NSIS/MSI + `gridyard-server.exe` | **`NotRun`（待 Windows 实机 / CI 首跑）** | `tauri.conf.json` 已配 `webviewInstallMode: { "type": "skip" }`（遵守零公网离线友好）；`scripts/package_windows.ps1` 与 `platform/windows` 专属分支已备好 |
| macOS (`arm64` / `x64` / `universal`) | `.dmg`（WKWebView，`1.x`）+ `gridyard-server` | **`NotRun`（待 macOS 实机 / CI 首跑，`1.x`）** | 按 `DEC-002` 不阻塞 Linux+Win GA；`macos.rs` `BASE-005`（`ENOTSUP` 回退顺序）已修待 macOS 实测；`scripts/package_macos.sh` 与 `platform/macos` 专属分支已备好 |

### 7.1 云端 CI / Release 矩阵（推荐）

- **[.github/workflows/ci.yml](../../.github/workflows/ci.yml)**：`push` 至 `main` 或 `platform/**`、以及面向 `main` 的 PR 自动触发 `ubuntu-24.04` / `windows-latest` / `macos-latest` 三端并行构建、检查与测试（最小权限 `contents: read`）。
- **[.github/workflows/release.yml](../../.github/workflows/release.yml)**：支持在 GitHub Actions 页面手动 `workflow_dispatch` 试跑，或推送 `v*` 标签自动产三端安装包、`gridyard-server`、`sbom.json` 与 `SHA256SUMS.txt`；手动 `pilot` 会创建标明 `Pilot / unsigned` 的 Draft Release，`v*` production tag 会创建正式 Draft Release，均由负责人核验后发布。

### 7.2 切换到 Windows / macOS 实机自建与验包

- **Windows 实机**：仓库已提供独立分支 `platform/windows`（内含 `scripts/setup_windows.ps1` 与 `WINDOWS-START-HERE.md`），切换后执行 `pwsh ./scripts/package_windows.ps1`（支持 `-DryRun`、`-SkipTests`、`-SkipInstaller`），并按 [field-kit](../phase0/field-kit/README.md) 完成 `P0-B2` 实测。未设代码签名证书时产出未签名试跑包。
- **macOS 实机**：仓库已提供独立分支 `platform/macos`（内含 `scripts/setup_macos.sh` 与 `MACOS-START-HERE.md`），切换后执行 `bash ./scripts/package_macos.sh --arch arm64`（可选 `x64` / `universal`、`--dry-run`、`--skip-tests`），并按 [field-kit](../phase0/field-kit/README.md) 完成 `P0-B3` 实测。未设 `CODESIGN_IDENTITY` 时默认做 ad-hoc 签名并明确提示「仅限本地试跑」。

### 7.3 发布、签名与 Draft Release

正式发布不需要切换操作系统。GitHub Actions 会在原生 Ubuntu、Windows、macOS runner 上并行构建。个人开发者没有证书时，可以用手动 `workflow_dispatch` 的 `pilot` 模式创建未签名/未公证的 Draft Release；推送严格匹配 metadata 的 `vX.Y.Z` tag 时进入 production，要求 Windows Authenticode 和 macOS Developer ID/notarization Secrets，完成后创建正式 Draft Release，人工核验后再 Publish。

完整的 Secrets 配置、证书准备、公证检查和操作顺序见 [发布签名指南](release-signing.md)。

相关阅读：[开发环境搭建](dev-setup.md) · [服务端部署](server-deployment.md) · [第三方许可声明](../../THIRD_PARTY_NOTICES.md)
