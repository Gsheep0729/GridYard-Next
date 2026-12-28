<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# macOS 12+ · 从源码到首次互传

适用于含 T-027 的检出目录，macOS 在 1.x 轨道验收。请从仓库根目录执行，报告里保留 `git rev-parse --short HEAD` 的实际值。脚本兼容系统 Bash 3.2。

## 1. 检查与出包

```bash
bash scripts/setup_macos.sh --check-only
bash scripts/setup_macos.sh --install-tools
```

- 第一条只检查并写摘要，基础工具包括 Xcode Command Line Tools、macOS SDK、Git、`xcrun`、`clang`、`hdiutil`、`codesign`、`lipo`、`plutil` 和 `shasum`。缺开发工具时用 `xcode-select --install`。需要 rustup 与 Rust ≥ 1.100、Node.js ≥ 22 配 npm、Python ≥ 3.10。推荐 Node 22 和 Python 3.12，确认 `python3 -I -V` 指向所选版本。
- 第二条补装 Rust 的 clippy、rustfmt，以及缺少的 cargo-deny、全局 TypeScript 5 和 license-checker-rseidelsohn。构建子进程使用 `CARGO_NET_OFFLINE=false`，首次开发构建需下载依赖。应用互传可断外网运行。
- 后续直接用 `bash scripts/setup_macos.sh`。依次核验品牌图标、SBOM、前端类型、内嵌门户字节一致、Node 测试、根仓零 GUI、三组 feature、两个 Rust 工作区的格式、clippy、测试与许可、桌面 dialog、notification、opener 三插件。`--skip-package` 只验不打包，`--skip-tests` 不可用作全量验收。环境缺项退出 2，其他错误保留失败步骤与原始非零退出码。
- 默认按当前终端架构选择 `arm64` 或 `x64`。用 `bash scripts/setup_macos.sh --arch universal` 同时为 Apple Silicon 与 Intel 出包。仅预览时用 `bash scripts/package_macos.sh --arch universal --dry-run`，不会构建。

每轮以 `target/dist/macos/SHA256SUMS.txt` 为准。内含独立服务端 `gridyard-server`、`GridYard_<版本>_<架构>.dmg` 与 `sbom.json` 的校验值。应用包 Resources 中附带 SBOM、双许可及第三方声明。未设置 `CODESIGN_IDENTITY` 时应用与服务端只做 ad-hoc 签名，供本机试点。配置本机可用的 Developer ID Application 身份后会签名并校验；正式 GitHub Release 还会调用 `scripts/notarize_macos.sh` 完成 notarization、staple 和 Gatekeeper 验证。生产凭据只存在 GitHub Actions Secrets，不要提交 `.p12`、`.p8` 或密码。若 Gatekeeper 阻止 pilot 包，保留提示并核对来源，不要移除隔离标记。

```bash
(
  set -e
  cd target/dist/macos
  shasum -a 256 -c SHA256SUMS.txt
  lipo -info gridyard-server
  image="$(awk '/\.dmg$/ {print $2}' SHA256SUMS.txt)"
  hdiutil attach -readonly "$image"
)
```

在 Finder 打开刚挂载镜像里的 GridYard。核对实际卷名，以当前版本的卷为例执行以下命令。Universal 版本须同时出现 `arm64` 与 `x86_64`。两机直连无需启动独立服务端。

```bash
app="/Volumes/GridYard 0.1.0/GridYard.app"
codesign --verify --strict --all-architectures --verbose=2 "$app"
lipo -info "$app/Contents/MacOS/gridyard-desktop"
```

## 2. 首轮人工验收

1. 在「系统设置 → 隐私与安全性 → 本地网络」检查授权（支持此选项的系统）。拒绝、恢复后分别观察附近设备。验证 Wi-Fi/以太网地址优先于虚拟接口。WKWebView 在 1280×800 和 760×540 下无横向溢出，自动材质应为 `glass`，低对比时切换纯色复测。检查菜单栏 Template 图标深浅色、关闭保活、二开唤回、通知中心授权和拒绝后的待办计数。
2. 用拼音预编辑确认 Enter 不误发。拖入 Finder 中文空格路径，核对未配对先配对、离线保稿、最近会话快照前后未读数同步。「文件管理」检查 Finder 定位、复制路径与转发，移走文件后操作应置灰。移除记录不得删除文件。
3. 群发给两台已配对设备，让其中一台暂时不可达。恢复后只重试未启动设备，已启动的设备不重复收到。第三台作为临时中继，先单端开启等待，再双端允许聊天，检查两处琥珀徽章，任一端关闭或断连后应恢复禁聊。手机传文件默认关闭。
4. **P0-B3** 按 [现场工具箱 §5](docs/phase0/field-kit/README.md) 另行构建 Universal 原型，填 [M-IME-01 至 M-PKG-01](docs/phase0/field-kit/b3-macos-manual.template.json)，保留两种架构实测、冷启、空闲 RSS、签名和 Gatekeeper 记录。原型权限清单中的 Bonjour 条目只用于原型验证，产品当前不接入 mDNS。交回 `target/phase0/field-reports/b3-macos-manual.json`。Windows P0-B2 另按 [Windows 启动单](WINDOWS-START-HERE.md) 实测。
5. **P0-M2** 在两种架构上分别按 [macOS full](docs/phase0/workspace/prototypes/m2-fs-atomic/README.md) 用全新目录运行，保留 `renamex_np`、`F_FULLFSYNC` 与 100/100/200 轮结果。按架构分存原始报告，将本次对应 `macos.json` 交回 `target/phase0/m2-platform-reports/`。
6. **P0-A** 按 [现场工具箱 §3](docs/phase0/field-kit/README.md) 在获准校园设备间记录 NET-01 至 NET-06 的观测事实，合并六份报告交回 `target/phase0/field-reports/p0-a-survey.json`。无对应现场时标 Blocked。

### 在独立副本构建 P0-B3 原型

另开终端进入仓库根目录，避免沿用 M2 的临时环境。原型依赖 Tauri CLI 2（如缺失可用 `CARGO_NET_OFFLINE=false cargo install tauri-cli --version '^2' --locked`）。先编译原型自己的前端，再分别核对应用及其两个架构切片。

```bash
(
  set -eu
  export CARGO_NET_OFFLINE=false
  export CARGO_TARGET_DIR="$PWD/target/phase0/b3-tauri-target"
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
  mkdir -p target/phase0
  probe="$(mktemp -d "$PWD/target/phase0/b3-src.XXXXXXXX")"
  cp -R docs/phase0/workspace/prototypes/b1-tauri-linux/{frontend,tsconfig.json,src-tauri} "$probe/"
  cd "$probe"
  tsc -p tsconfig.json
  cp frontend/index.html dist/index.html
  cargo tauri build --target universal-apple-darwin --config src-tauri/tauri.macos.conf.json
  lipo -info "$CARGO_TARGET_DIR/universal-apple-darwin/release/gridyard-p0-b1-tauri-linux"
)
```

## 3. 一键收集反馈

```bash
{
  printf '%s\n' '复现步骤与实际结果（请补充）' '预期结果（请补充）' '首次失败与退出码（请补充）'
  cat target/dist/macos/macos-verify-report.txt
} > target/macos-feedback.txt
```

补充失败命令首段错误、硬件架构和授权状态。分享前移除个人路径、设备地址、正文、配对码和邀请。不要附应用数据目录、数据库、密钥或完整环境变量。
