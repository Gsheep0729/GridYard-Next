# GridYard-Next Phase 0 现场外带实测工具箱（`field-kit`）

本目录位于 `docs/phase0/workspace/` 之外（不影响 `P0-SETUP` 输入哈希），仅依赖 Python 3 标准库（支持 `python3 -I`），用于把剩余 6 项跨端/真机/实网门禁压缩为 20 分钟内可逐条复制执行的闭环流程。

> **通用原则**：未实测项一律保持 `NotRun`；手机浏览器若无法查看自签证书完整 64 位小写 DER SHA-256 指纹，必须记 `Blocked`，严禁以“能打开且 PIN 正确”代签 `Pass`。

## 0. 一键自检（在仓库根目录执行）

```sh
python3 -I docs/phase0/field-kit/verify_field_reports.py --self-test
python3 -I docs/phase0/field-kit/phone_b4_launcher.py --dry-run
python3 -I docs/phase0/field-kit/merge_p0a_survey.py --self-test
python3 -I docs/phase0/field-kit/export_portable_bundles.py --self-test
python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py --self-test
```

## 1. Linux GUI 人工验证（`P0-B1`，约 4 分钟）

1. 复制模板到隔离报告目录（不提交未填模板）：
   `mkdir -p target/phase0/field-reports && cp docs/phase0/field-kit/b1-linux-manual.template.json target/phase0/field-reports/b1-linux-manual.json`
2. 直接运行已编译探针（或安装 `target/phase0/b1-packages/gridyard-p0-b1-tauri-linux_0.1.0_amd64.deb` 至干净机）：
   `./target/phase0/b1-tauri-target/release/gridyard-p0-b1-tauri-linux`
3. 依次核验 `L-IME-01-X11-fcitx5`、`L-IME-02-Wayland-fcitx5-or-ibus`、`L-TRAY-01-GNOME`、`L-TRAY-02-KDE`、`L-DND-01-Nautilus-Dolphin`、`L-PKG-01-clean-machine`；若 `L-PKG-01` 置 `Pass`，须填写正数 `coldStartMs` 与 `idleRssMiB`。
4. 回填后校验并收口：
   `python3 -I docs/phase0/field-kit/verify_field_reports.py --reports-dir target/phase0/field-reports`
   `python3 -I docs/phase0/workspace/checks/P0-B1.py --root "$PWD" --output-dir target/phase0/b1-manual-run --manual-report target/phase0/field-reports/b1-linux-manual.json`

## 2. 手机浏览器真机验证（`P0-B4`，约 3 分钟）

1. 在与手机同一局域网的 Linux 主机上启动零猜测助手（拒绝 `0.0.0.0` / `::` 等通配监听）：
   `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --list-ips`
   `python3 -I docs/phase0/field-kit/phone_b4_launcher.py --bind-ip <LAN-IPv4> --port 0`
2. 记录终端输出的：手机访问 `https://<LAN-IPv4>:<port>`、完整 64 位小写 DER SHA-256 指纹、6 位一次性 PIN 与 `owner-panel.html` 路径。
3. 分别用 **Android Chrome** 与 **iOS Safari** 打开 URL：先在证书详情核对完整 64 位小写指纹（无法查看立即记 `Blocked`），再核对 `window.isSecureContext === true`、PIN 登录、文件上传、WS `p0-echo`、剪贴板、5 错锁 60 秒。
4. 编辑终端生成的 `b4-phone-manual.draft.json`（或复制 `b4-phone-manual.template.json`）至 `target/phase0/field-reports/b4-phone-manual.json`，按 `Ctrl-C` 停服确认 `tasks == 0` 后运行：
   `python3 -I docs/phase0/workspace/checks/P0-B4.py --root "$PWD" --output-dir target/phase0/b4-manual-run --manual-report target/phase0/field-reports/b4-phone-manual.json`

## 3. 校园实网 6 场景摸底（`P0-A`，约 5 分钟）

> 仅在获准的个人/实验室设备与校内网段测量；严禁扫描网段、ARP 欺骗或绕过认证网关。

1. 在有线授权端编译并启动 `responder`（见 `docs/phase0/workspace/prototypes/p0-a-net-probe/README.md`）：
   `./target/release/responder --bind <有线LAN-IP> --tcp-ports 35100,443 --udp-ports 45678,5353,45679 --timeout-ms 800`
2. 在无线端按 `NET-01..06` 逐场景导出 JSON 碎片到 `target/phase0/field-p0a/`：
   `./target/release/prober --target <有线LAN-IP> --ipv4-target <有线LAN-IP> --scenario NET-01 --location "同宿舍·同AP" --rate 32 --timeout-ms 800 --operator "<姓名>" --evidence "<日志路径>" --json-out target/phase0/field-p0a/NET-01.json --markdown-out target/phase0/field-p0a/NET-01.md`
3. 合并 6 份碎片并生成 §1.2 Markdown 表格行（自动经 `P0-A.validate_survey` 校验，严拒 `R3` 越界推断与合成标记）：
   `python3 -I docs/phase0/field-kit/merge_p0a_survey.py --input-dir target/phase0/field-p0a --operator "<姓名>" --output-json target/phase0/field-reports/p0-a-survey.json --output-md target/phase0/field-reports/p0-a-rows.md`
4. 收口验证：
   `python3 -I docs/phase0/workspace/checks/P0-A.py --root "$PWD" --output-dir target/phase0/p0a-survey-run --survey-report target/phase0/field-reports/p0-a-survey.json`

## 4. Windows 10/11 实机（`P0-M2` + `P0-B2`，约 4 分钟）

1. **`P0-M2`**：在 PowerShell 执行 `docs/phase0/workspace/prototypes/m2-fs-atomic/README.md` 中的构建与运行命令，将生成的 `windows.json` 带回 Linux 的 `target/phase0/m2-platform-reports/windows.json`。
2. **`P0-B2`**：在 `docs/phase0/workspace/prototypes/b1-tauri-linux/` 执行 `cargo tauri build --config src-tauri/tauri.windows.conf.json` 生成 NSIS，并按 `platform/windows-p0-b2-contract.json` 生成便携 `.zip`。
3. 在普通非管理员账户实测 `W-WEB-01..W-PKG-01`，按 `b2-windows-manual.template.json` 回填至 `target/phase0/field-reports/b2-windows-manual.json`（`W-PKG-01=Pass` 须填正数 `coldStartMs`/`idleRssMiB` 且 `nsisVerified`/`portableZipVerified` 为 `true`）。
4. 带回 Linux 后执行：
   `python3 -I docs/phase0/workspace/checks/P0-B2.py --root "$PWD" --output-dir target/phase0/b2-manual-run --manual-report target/phase0/field-reports/b2-windows-manual.json`

## 5. macOS arm64 + x86_64 实机（`P0-M2` + `P0-B3`，约 4 分钟）

1. **`P0-M2`**：在 Terminal 执行 `docs/phase0/workspace/prototypes/m2-fs-atomic/README.md` 中的命令，将 `macos.json` 带回 Linux 的 `target/phase0/m2-platform-reports/macos.json`。两份齐全后收口三端总门：
   `python3 -I docs/phase0/workspace/checks/P0-M2.py --root "$PWD" --output-dir target/phase0/m2-three-platform --platform-reports target/phase0/m2-platform-reports`
2. **`P0-B3`**：执行 `cargo tauri build --target universal-apple-darwin --config src-tauri/tauri.macos.conf.json`，保留 `lipo -info` 输出（须含 `arm64` 与 `x86_64`），实测 `M-IME-01..M-PKG-01` 并按 `b3-macos-manual.template.json` 回填至 `target/phase0/field-reports/b3-macos-manual.json`（`M-PKG-01=Pass` 须含 `coldStartMs`/`idleRssMiB`/`lipoInfo` 且 `gatekeeperDocumented=true`）。
3. 带回 Linux 后执行：
   `python3 -I docs/phase0/workspace/checks/P0-B3.py --root "$PWD" --output-dir target/phase0/b3-manual-run --manual-report target/phase0/field-reports/b3-macos-manual.json`

## 6. 统一校验、外带打捆导出与总控就绪看板

```sh
# 校验全部回填报告
python3 -I docs/phase0/field-kit/verify_field_reports.py --reports-dir target/phase0/field-reports

# 导出 Windows (.zip)、macOS (.tar.gz) 与校园 P0-A (.tar.gz) 干净外带包（含 MANIFEST.sha256，剔除缓存与私钥）
python3 -I docs/phase0/field-kit/export_portable_bundles.py

# 汇总 12 项门禁实况并按 §4 判定 READY_FOR_BATCH2 / PIVOT_REQUIRED / BLOCKED
python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py
python3 -I docs/phase0/field-kit/phase0_readiness_dashboard.py --reports-dir target/phase0/field-reports --json
```
