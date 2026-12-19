# Phase 0 现场实机/实网测试一键速查卡

- **适用范围**：剩余 6 项外部硬件/校园实网门禁（Linux/Android/全部微原型软件门禁已就绪）。
- **通用规则**：未实测项保持 `NotRun`；证书无法核验完整 64 位小写 SHA-256 须记 `Blocked`；所有回传文件放 `target/phase0/`，严禁提交中间原始目录。
- **外带包现状**（`target/phase0/field-bundles/`，不含 `target/`/`node_modules/`/私钥；需重打可运行 `python3 -I docs/phase0/field-kit/export_portable_bundles.py`）：
  - `windows-field-bundle.zip`（26 文件，66,658 B，`MANIFEST.sha256` 在包内；最近导出见 `export-summary.json`）
  - `macos-field-bundle.tar.gz`（26 文件，61,504 B）｜`campus-p0a-bundle.tar.gz`（11 文件，含 Linux x86_64 `responder`/`prober`，498,377 B）

## 1. `P0-B1` Linux 剩余 4 项

- **已通过保留**：`L-IME-01-X11-fcitx5`、`L-TRAY-01-GNOME`；报告文件 `target/phase0/field-reports/b1-linux-manual.json`（模板 `docs/phase0/field-kit/b1-linux-manual.template.json`）。
- **前提与顺序**：
  1. `L-IME-02-Wayland-fcitx5-or-ibus`：注销切 `ubuntu-wayland` 会话（`XDG_SESSION_TYPE=wayland`），跑探针测 fcitx5/IBus 候选窗与 Enter/Shift+Enter。
  2. `L-TRAY-02-KDE`：在 KDE Plasma（`kwin_x11`/`kwin_wayland`）测托盘图标、左键唤回、右键菜单与退出。
  3. `L-DND-01-Nautilus-Dolphin`：Nautilus 已过；安装并打开 **Dolphin** 补测多文件与中文空格路径拖拽（无跳页且 Rust 收到完整路径）。
  4. `L-PKG-01-clean-machine`：无开发环境干净机安装 `.deb` 启动（置 `Pass` 须填正数 `coldStartMs`/`idleRssMiB`；缺 `rpmbuild`/`appimagetool` 时如实注明）。
```sh
./target/phase0/b1-tauri-target/release/gridyard-p0-b1-tauri-linux
# 干净机安装：sudo apt install ./target/phase0/b1-packages/gridyard-p0-b1-tauri-linux_0.1.0_amd64.deb
```
- **回填校验**（Linux 仓库根）：
```sh
python3 -I docs/phase0/workspace/checks/P0-B1.py --root "$PWD" --output-dir target/phase0/b1-manual-run --manual-report target/phase0/field-reports/b1-linux-manual.json
```

## 2. `P0-B4` `iosSafari`（iPhone/iPad 真机）

- **前提**：主机与 iOS 设备同 Wi-Fi，保留 `target/phase0/field-reports/b4-phone-manual.json` 中已过的 `androidChrome` 记录（模板 `docs/phase0/field-kit/b4-phone-manual.template.json`）。
- **执行**：
```sh
python3 -I docs/phase0/field-kit/phone_b4_launcher.py --list-ips
python3 -I docs/phase0/field-kit/phone_b4_launcher.py --bind-ip <LAN-IPv4> --port 0
```
- **核对清单**：记录终端打印的 `https://<LAN-IPv4>:<port>`、64 位小写 DER SHA-256 指纹、6 位 PIN 与 `owner-panel.html`；iOS Safari 核验完整指纹（无法查看则记 `Blocked`）、`window.isSecureContext === true`、PIN 登录、上传、WS `p0-echo`、剪贴板、5 错锁 60s 与 HTTP 保持关闭；`Ctrl-C` 停服确认 `tasks == 0`。
- **回填校验**（更新 `iosSafari` 节点至 `target/phase0/field-reports/b4-phone-manual.json`）：
```sh
python3 -I docs/phase0/workspace/checks/P0-B4.py --root "$PWD" --output-dir target/phase0/b4-manual-run --manual-report target/phase0/field-reports/b4-phone-manual.json
```

## 3. `P0-M2 / P0-B2` Windows 10/11 实机

- **前提**：拷走 `target/phase0/field-bundles/windows-field-bundle.zip`；目标机已备 Rust/Cargo 离线依赖缓存与 Tauri Windows 工具链。
- **解压、校验与执行**（PowerShell）：
```powershell
Expand-Archive .\windows-field-bundle.zip -DestinationPath .
Set-Location .\windows-field-bundle
Get-Content .\MANIFEST.sha256 | ForEach-Object { $h,$f = $_ -split '  ',2; if ((Get-FileHash $f -Algorithm SHA256).Hash.ToLower() -ne $h) { throw "mismatch: $f" } }
.\run-windows-field.ps1
```
- **产物与人工项**：脚本产出 `field-outputs\windows.json`、NSIS 安装包（`b1-tauri-linux\src-tauri\target\release\bundle\nsis\`）与 `field-outputs\gridyard-p0-b2-portable.zip`。复制 `reports\b2-windows-manual.template.json` → `field-outputs\b2-windows-manual.json`，在**非管理员账户**实测 `W-WEB-01`/`W-IME-01`/`W-TRAY-01`/`W-DND-01`/`W-FW-01`/`W-PKG-01`（`Pass` 须填正数 `coldStartMs`/`idleRssMiB` 且 `nsisVerified`/`portableZipVerified`=`true`）。
- **回传 Linux 路径**：`field-outputs\windows.json` → `target/phase0/m2-platform-reports/windows.json`；`field-outputs\b2-windows-manual.json` → `target/phase0/field-reports/b2-windows-manual.json`。

## 4. `P0-M2 / P0-B3` macOS arm64 + x86_64 实机

- **前提**：拷走 `target/phase0/field-bundles/macos-field-bundle.tar.gz`；目标机已备 Rust/Cargo 离线依赖缓存、`universal-apple-darwin` 目标与 Xcode CLI。
- **解压、校验与执行**（Terminal）：
```sh
tar -xzf macos-field-bundle.tar.gz && cd macos-field-bundle
shasum -a 256 -c MANIFEST.sha256
./run-macos-field.sh --dry-run
./run-macos-field.sh
```
- **产物与人工项**：产出 `field-outputs/macos.json`，并对 `GridYard P0-B3 macOS Probe.app/Contents/MacOS/gridyard-p0-b1-tauri-linux` 执行 `lipo -info`（须含 `arm64` 与 `x86_64`）。复制 `reports/b3-macos-manual.template.json` → `field-outputs/b3-macos-manual.json`，实测 `M-IME-01`/`M-TRAY-01`/`M-DND-01`/`M-PERM-01`（本地网络权限弹窗、`Info.plist` 含 `NSLocalNetworkUsageDescription` 与 `_gridyard._tcp`）/`M-PKG-01`（`Pass` 须填 `coldStartMs`/`idleRssMiB`/`lipoInfo` 且 `gatekeeperDocumented=true`）。
- **回传 Linux 路径**：`field-outputs/macos.json` → `target/phase0/m2-platform-reports/macos.json`；`field-outputs/b3-macos-manual.json` → `target/phase0/field-reports/b3-macos-manual.json`。

## 5. `P0-A` 校园实网 6 场景（`NET-01`～`NET-06`）

- **前提**：仅在获准的个人/实验室设备与校内网段测试，严禁网段扫描或绕过网关；拷走 `target/phase0/field-bundles/campus-p0a-bundle.tar.gz`（非 x86_64 需在 `p0-a-net-probe` 内 `cargo build --offline --locked --release --bins`）。
```sh
tar -xzf campus-p0a-bundle.tar.gz && cd campus-p0a-bundle && sha256sum -c MANIFEST.sha256
./run-campus-p0a.sh --mode self-test
# 有线授权端（禁 0.0.0.0 / ::；TCP 35100,443 + UDP 45678,5353,45679）：
./run-campus-p0a.sh --mode responder --bind <有线LAN-IP>
# 无线授权端（≤32 pps，逐场景将 NET-01 替换为 NET-02..NET-06）：
./run-campus-p0a.sh --mode prober --target <有线LAN-IP> --scenario NET-01 --location "<地点>" --operator "<姓名>" [--ipv6-target <IPv6>]
```
- **回传 Linux 路径**：将 `field-p0a/NET-01.json`～`NET-06.json`（及 `.md`）拷回 `target/phase0/field-p0a/`。

## 6. 汇总校验、看板收口与总架构师入库

```sh
# 1) 合并 P0-A 6 场景并校验全部人工报告
python3 -I docs/phase0/field-kit/merge_p0a_survey.py --input-dir target/phase0/field-p0a --operator "<姓名>" --output-json target/phase0/field-reports/p0-a-survey.json --output-md target/phase0/field-reports/p0-a-rows.md
python3 -I docs/phase0/field-kit/verify_field_reports.py --reports-dir target/phase0/field-reports
# 2) 按需重跑各门禁收口（Win+macOS M2 齐备后跑 P0-M2）
python3 -I docs/phase0/workspace/checks/P0-A.py --root "$PWD" --output-dir target/phase0/p0a-survey-run --survey-report target/phase0/field-reports/p0-a-survey.json
python3 -I docs/phase0/workspace/checks/P0-B2.py --root "$PWD" --output-dir target/phase0/b2-manual-run --manual-report target/phase0/field-reports/b2-windows-manual.json
python3 -I docs/phase0/workspace/checks/P0-B3.py --root "$PWD" --output-dir target/phase0/b3-manual-run --manual-report target/phase0/field-reports/b3-macos-manual.json
python3 -I docs/phase0/workspace/checks/P0-M2.py --root "$PWD" --output-dir target/phase0/m2-three-platform --platform-reports target/phase0/m2-platform-reports
# 3) 刷新 12 项门禁就绪看板（READY_FOR_BATCH2 / PIVOT_REQUIRED / BLOCKED）
python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py --reports-dir target/phase0/field-reports
```
- **入库纪律**：由总架构师复核后将正式摘要 JSON（`result.json`/`gate.json`）通过 `git add -f` 登记，再更新 `docs/STATUS.md`；**严禁**误删历史归档或将 `target/`、外带包与海量中间预检目录提交入 Git。
