<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Windows 10/11 x64 · 从源码到首次互传

适用于含 T-027 的检出目录。以 `git rev-parse --short HEAD` 记录实测版本。旧平台分支若没有下列开关或文件，先确认拿到的是同一份源码。用普通账户从仓库根目录运行。

## 1. 检查、构建与启动

```powershell
.\scripts\setup_windows.ps1 -CheckOnly
.\scripts\setup_windows.ps1 -InstallTools
```

第一条只检测并写摘要。第二条在基础环境齐备时补装缺少的 Rust 组件、cargo-deny、全局 TypeScript 5 和 license-checker-rseidelsohn，然后执行验证和打包。后续直接运行 `.\scripts\setup_windows.ps1`。可用 Windows PowerShell 5.1 或 PowerShell 7，遵循单位的脚本执行策略。

| 检查项 | 缺失时处理 |
|---|---|
| Git、Rust ≥ 1.100 | 安装 Git 和 rustup，运行 `rustup update stable`，用 `rustc -vV` 确认 host 为 `x86_64-pc-windows-msvc`。 |
| Visual Studio 2022 Build Tools | 在 Visual Studio Installer 勾选「使用 C++ 的桌面开发」、MSVC x64 工具和 Windows SDK。检测用 `vswhere.exe` 或开发者终端里的 `cl.exe`。 |
| Node.js、Python | 建议 Node 22 LTS 配 npm、Python 3.12（最低 3.10）。重开终端，用 `node -v`、`py -3 -I -V` 检查。没有 `py` 时可用 `python -I`。 |
| WebView2 Evergreen Runtime | 用系统安装渠道补齐。安装包的 `webviewInstallMode=skip` 不会代装。 |
| NSIS 和 WiX | 仅需便携包可用 `-SkipInstaller`。制作安装包先装 `cargo install tauri-cli --version "^2" --locked`（仓库默认离线，需先 `$env:CARGO_NET_OFFLINE='false'`），首次运行可能下载工具到 Tauri 缓存。构建机需允许获取对应依赖。 |

脚本仅在构建进程中设 `CARGO_NET_OFFLINE=false`。首次开发构建需要依赖源，应用局域网通信不依赖公网。验证覆盖图标、SBOM、前端类型与门户字节一致性、Node 测试、根仓零 GUI、三组 feature、两个 Rust 工作区的格式、clippy、测试和许可，以及桌面 dialog、notification、opener 三插件。`-SkipPackage` 只验不打包，`-SkipTests` 会跳过测试，不作验收凭证。退出 0 表示所选步骤通过，2 表示缺环境，1 表示执行失败。

全新构建后 `cargo test` 偶发在启动刚链接出的测试程序时报 `could not execute process ... (never executed)` 与 `os error 32`（链接期则表现为 `LNK1104`）。这是 Defender 实时扫描暂时占用了新文件，不是代码问题，原样重跑即可。CI 用 `scripts/ci_cargo_test.sh` 只对该签名做有界重试，其余失败照常终止。

产物位于 `target\dist\windows\`。按本轮 `SHA256SUMS.txt` 选取文件，忽略目录里未列出的旧包。独立 `gridyard-server.exe` 无须为两台设备的直连启动。需要确保 NSIS 与 MSI 均出包时，运行 `.\scripts\package_windows.ps1 -RequireInstaller`。

```powershell
$dist = Resolve-Path 'target\dist\windows'
$names = Get-Content -LiteralPath "$dist\SHA256SUMS.txt" -Encoding UTF8 | ForEach-Object {
    $hash, $name = $_ -split '  ', 2
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $dist $name)).Hash -ne $hash) { throw "校验失败 $name" }
    $name
}
$zip = $names | Where-Object { $_ -like '*-portable.zip' }
$run = Join-Path $env:TEMP ("gy-" + [guid]::NewGuid().ToString('N'))
Expand-Archive -LiteralPath (Join-Path $dist $zip) -DestinationPath $run
$env:GY_APP_DATA_DIR = Join-Path $run 'profile-a'
$env:GY_RECEIVE_DIR = Join-Path $run 'received'
New-Item -ItemType Directory -Path $env:GY_RECEIVE_DIR | Out-Null
Start-Process -FilePath (Join-Path $run 'gridyard-desktop.exe')
```

在同一窗口再次执行最后一行应唤回原窗口。并行启动第二个配置时，将 `GY_APP_DATA_DIR` 和 `GY_RECEIVE_DIR` 分别改为新目录（例如 `profile-b` 和 `received-b`），并为 `GY_LISTEN_PORT`、`GY_DISCO_PORT` 指定两个空闲高端口，避免端口占用干扰测试。用第二个配置再次启动，应只唤回它自己的窗口。互斥量 `Local\GridYard-Next.SingleInstance.<hash16>` 与激活管道按规范目录隔离。仅为本次测试设置的环境变量随终端退出而失效。便携包含 SBOM、双许可与第三方声明。源码本地打包默认是未签名试点包；正式 GitHub Release 会在 Windows runner 用 `scripts/sign_windows.ps1` 对 server、便携包内 exe、NSIS/MSI 做 Authenticode 签名并验证。签名所需的 PFX/密码/时间戳 URL 只配置在 GitHub Actions Secrets，绝不提交仓库。

## 2. 首轮人工验收

- 在 WebView2 检查 1280×800 和 760×540，自动材质应为 `balanced`，出现显示问题可在「设置」切到纯色。确认常用和附近、中文输入法预编辑、通知拒绝后的托盘计数、关闭隐藏和二开唤回。防火墙只按授权放行专用网络。
- 用中文和空格文件名从资源管理器拖入未配对会话，核对配对码后再发送。检查已读行、离线发送保稿、实时来信与导航未读数同步。「文件管理」可定位、转发或复制已保存文件的路径，移走测试文件后应显示失效。清记录不得删文件。
- 群发给两台已配对设备，其中一台暂时不可达。确认逐台结果，恢复连接后仅重试未启动设备，第一台不应重复收到。用第三台设备开启临时中继，双端逐一开启聊天，核对等待态、标题和输入框徽章、关闭以及重连复位。手机传文件默认关闭。
- **P0-B2** 按 [现场工具箱 §4](docs/phase0/field-kit/README.md) 单独构建原型，填 [W-WEB-01 至 W-PKG-01](docs/phase0/field-kit/b2-windows-manual.template.json)。要求非管理员实测 NSIS、便携包、冷启毫秒和空闲 RSS。交回 `target/phase0/field-reports/b2-windows-manual.json`。
- **P0-M2 已完成源码修复，待 Windows 实机采集 `windows.json`**。T-028 的独立原型通过 `GetFileInformationByHandle` 读取硬链接数，可使用稳定版 Rust。在全新测试目录按 [Windows full](docs/phase0/workspace/prototypes/m2-fs-atomic/README.md) 运行，保留 100/100/200 次无覆盖验证原始 `windows.json`，交回 `target/phase0/m2-platform-reports/`。采集完成后删除配方新建的 `target\phase0\cargo-home`（原型零依赖，它只是空壳），否则 `setup_windows.ps1` 与 `package_windows.ps1` 的 SBOM 步骤会把它误认为预置离线缓存而失败。若无法完成，记录命令、`rustc -vV`、首个诊断与退出码，标记实机门禁 `Blocked`。不要跳过硬链接计数检查或代填报告。
- **P0-A** 按 [现场工具箱 §3](docs/phase0/field-kit/README.md) 仅在获准设备间记录 NET-01 至 NET-06 的现场事实，合并六份报告交回 `target/phase0/field-reports/p0-a-survey.json`。无对应现场时标 Blocked。

### 在独立副本构建 P0-B2 原型

从仓库根目录另开 PowerShell，确认已安装 Tauri CLI 2 和 TypeScript。产品构建不会生成原型的 `dist`。以下步骤只在 `target` 内准备副本，给 Windows 资源编译器补齐 ICO，并让输出目录与便携包契约一致。沿用当前账户的常规 Cargo 缓存，不沿用 M2 临时环境。

```powershell
$ErrorActionPreference = 'Stop'
$env:CARGO_NET_OFFLINE = 'false'
$base = Join-Path $PWD 'target\phase0'
$env:CARGO_TARGET_DIR = Join-Path $base 'b2-tauri-target'
$probe = Join-Path $base ("b2-src-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $probe -Force | Out-Null
foreach ($part in 'frontend', 'tsconfig.json', 'src-tauri') {
    Copy-Item -LiteralPath "docs\phase0\workspace\prototypes\b1-tauri-linux\$part" -Destination $probe -Recurse
}
Copy-Item -LiteralPath 'apps\desktop-tauri\src-tauri\icons\icon.ico' -Destination "$probe\src-tauri\icons\icon.ico"
Push-Location -LiteralPath $probe
try {
    tsc.cmd -p tsconfig.json
    if ($LASTEXITCODE) { throw '原型前端编译失败' }
    Copy-Item -LiteralPath frontend\index.html -Destination dist\index.html
    cargo tauri build --config src-tauri/tauri.windows.conf.json
    if ($LASTEXITCODE) { throw '原型打包失败' }
} finally { Pop-Location }
Compress-Archive -LiteralPath "$env:CARGO_TARGET_DIR\release\gridyard-p0-b1-tauri-linux.exe" -DestinationPath "$base\gridyard-p0-b2-portable.zip" -Force
```

原型按自身配置使用 WebView2 引导器。测量产品时另记产品版本和运行环境，不混用两份收据。

## 3. 一键收集反馈

```powershell
@('复现步骤与实际结果（请补充）', '预期结果（请补充）', '首次失败及退出码（请补充）') +
    (Get-Content -LiteralPath 'target\dist\windows\windows-verify-report.txt' -Encoding UTF8) |
    Set-Content -LiteralPath 'target\windows-feedback.txt' -Encoding UTF8
```

补充失败命令的首段错误、系统显示比例与是否复现。分享前去除个人路径、设备地址、正文、配对码和邀请。不要附应用数据目录、数据库、密钥或完整环境变量。
