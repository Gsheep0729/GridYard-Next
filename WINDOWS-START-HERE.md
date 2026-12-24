# Windows 切机实测与打包启动单（`platform/windows`）

> 本分支基于 `main @ 6002382` 派生，已提前完成跨平台代码预修（`plan.rs` Windows 保留名测试、`Cargo.toml` 显式 `io-util`、`typecheck.mjs`、`generate_sbom.py`、`icon.ico`、`tauri.conf.json` 与 `package_windows.ps1`）。切换至 Windows 后无需再配置开发 Agent，直接按下面 3 行执行即可完成**环境检测 → 全栈测试 → Windows 出包**。

---

## 1. 一键开始（3 行命令）

```powershell
git fetch origin
git checkout platform/windows
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass; .\scripts\setup_windows.ps1 -InstallTools
```

> 若仅先检查环境缺项（不安装、不构建）：`.\scripts\setup_windows.ps1 -CheckOnly`
> 若仅产出便携 `.zip` 与 `gridyard-server.exe`（跳过 NSIS/MSI）：加 `-SkipInstaller`

---

## 2. 首次切换前置依赖（若 `-CheckOnly` 提示缺失）

用管理员或普通终端执行（按缺项选择）：

```powershell
winget install Git.Git
winget install Rustlang.Rustup
winget install OpenJS.NodeJS.LTS
winget install Python.Python.3.12
winget install Microsoft.EdgeWebView2Runtime
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --quiet --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

可选（用于生成 `.exe` NSIS 安装包与 `.msi`）：

```powershell
cargo install tauri-cli --version "^2" --locked
```

> `setup_windows.ps1 -InstallTools` 会自动补齐 `clippy`、`rustfmt`、`cargo-deny`、`typescript@5` 与 `license-checker-rseidelsohn`，不会擅自安装重型 Visual Studio 组件。

---

## 3. 脚本执行内容与产物位置

运行成功后，所有产物与完整文本报告位于 `target\dist\windows\`：

| 产物 | 说明 |
| :--- | :--- |
| `windows-verify-report.txt` | 环境版本 + 每步 `PASS`/`FAIL`/`SKIP` 收据 |
| `gridyard-server.exe` | 独立无头协调目录与盲中继服务端 |
| `gridyard-desktop_0.1.0_windows-x64-portable.zip` | 免安装便携包（含 `sbom.json`、`THIRD_PARTY_NOTICES.md`、`LICENSE-MIT`、`LICENSE-APACHE`） |
| `*.exe` / `*.msi`（若已装 `cargo-tauri`） | NSIS / MSI 安装包（`webviewInstallMode: skip`，不强连外网下载） |
| `sbom.json` + `SHA256SUMS.txt` | 统一 SBOM 与全部产物校验和 |

---

## 4. Windows 常见提示与实测注意项

1. **SmartScreen / 未签名提示**：默认产出未签名试跑包，双击时点「更多信息 → 仍要运行」仅限本地验收。
2. **Windows Defender 防火墙**：首次开启 P2P 或局域网 Web 门户时，仅勾选**专用网络（Private）**放行；不要放行公用网络。
3. **杀软短暂文件锁定（`ERROR_SHARING_VIOLATION`）**：`gridyard-fs-atomic` 已实现 `MoveFileExW(..., 0)` + 有界重试，测试期间如遇杀软拦截，请在 `windows-verify-report.txt` 附日志。
4. **单实例命名管道**：Windows 端按「用户名 + 数据目录」隔离管道名（`single_instance.rs`），验证二次打开时请使用同一个 `GY_APP_DATA_DIR`。
5. **WebView2 运行时**：`tauri.conf.json` 已按零公网原则设为 `webviewInstallMode: { "type": "skip" }`；Win11 一般自带 WebView2，旧版 Win10 需手动预装。

---

## 5. `P0-B2` 与 `P0-M2` 实机验收（GA 门禁）

1. 按 [docs/phase0/field-kit/README.md](docs/phase0/field-kit/README.md) 第 4 节执行：
   - `P0-M2`（`windows.json`）→ 拷回 Linux `target/phase0/m2-platform-reports/windows.json`；
   - `P0-B2`（复制 `docs/phase0/field-kit/b2-windows-manual.template.json` 实测 `W-WEB-01..W-PKG-01`，普通非管理员账户运行）→ 拷回 Linux `target/phase0/field-reports/b2-windows-manual.json`。
2. **回传方式**：若在 Windows 发现需要修复的代码或测试断言，直接在本分支提交并推送：
   ```powershell
   git push origin platform/windows
   ```
   回到主开发机后再由总架构师复审合入 `main`；**切勿直接强推 `main`**。
