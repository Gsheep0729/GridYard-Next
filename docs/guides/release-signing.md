# GridYard 发布、签名与公证

## 发布模型

发布不要求开发者切换到 Linux、Windows、macOS 机器。`.github/workflows/release.yml` 会在 GitHub Actions 的三个原生 runner 上并行构建：

- Ubuntu：`.deb`、`gridyard-server`、SBOM、校验清单；
- Windows：便携 ZIP、NSIS/MSI、`gridyard-server.exe`；
- macOS：arm64 DMG、`gridyard-server`、SBOM、校验清单。

手动 `workflow_dispatch` 默认是 **pilot**，没有签名凭据也可以验证打包流程，并自动创建一个明确标注 `Pilot / unsigned` 的 Draft Release。`vX.Y.Z` tag 自动走 **production**，要求正式签名凭据，完成后创建正式 Draft Release。负责人检查安装包、签名、SBOM 和校验清单后，再在 GitHub 页面点击 Publish。

Release workflow 会校验 tag 版本与以下 metadata 一致：

- `apps/desktop-tauri/src-tauri/tauri.conf.json`；
- 根 `Cargo.toml`；
- `apps/desktop-tauri/src-tauri/Cargo.toml`；
- `apps/web-ui/package.json`。

当前这些版本是 `0.1.0`，所以正式 tag 应为 `v0.1.0`，直到版本 metadata 一起升级。

## Pilot 与 production

| 模式 | 触发 | 签名要求 | Release 行为 |
|---|---|---|---|
| pilot | Actions → Run workflow → `release_mode=pilot` | Windows 不签名；macOS ad-hoc；Linux 无包签名 | 创建 `Pilot / unsigned` Draft Release，人工 Publish |
| production | 推送严格的 `vX.Y.Z` tag | Windows Authenticode；macOS Developer ID + notarization；缺任一 secret 立即失败 | 创建正式 Draft Release，人工 Publish |

pilot 产物只能用于测试。它们不应被标作正式可信安装包。

## GitHub Secrets

不要把证书、私钥、密码或 API key 发到聊天里，也不要提交进 Git。将以下值放到仓库 Settings → Secrets and variables → Actions → New repository secret：

### Windows Authenticode

- `WINDOWS_SIGNING_PFX_BASE64`：代码签名 PFX 文件的 base64 内容；
- `WINDOWS_SIGNING_PFX_PASSWORD`：PFX 密码；
- `WINDOWS_SIGNING_TIMESTAMP_URL`：RFC-3161 时间戳服务 URL。

需要一张包含私钥的 Authenticode 代码签名证书。证书可以来自商业 CA 或组织的代码签名服务。生产 job 使用 `signtool` 签名并用 `signtool verify /pa` 验证：独立 server、NSIS/MSI，以及便携 ZIP 内的桌面 exe 都会处理。PFX 只存在 runner 临时目录，job 结束会删除。

### macOS Developer ID + notarization

- `MACOS_CERTIFICATE_P12_BASE64`：Developer ID Application 证书及私钥导出的 `.p12` base64 内容；
- `MACOS_CERTIFICATE_PASSWORD`：`.p12` 密码；
- `MACOS_SIGNING_IDENTITY`：证书身份名，例如 `Developer ID Application: ...`；
- `APPLE_API_KEY_ID`：App Store Connect API key ID；
- `APPLE_API_ISSUER_ID`：App Store Connect issuer ID；
- `APPLE_API_KEY_P8_BASE64`：对应 `.p8` 私钥的 base64 内容。

需要 Apple Developer Program、Developer ID Application 证书和 App Store Connect API key。production runner 会创建临时 keychain，导入证书，使用 hardened runtime 和 timestamp 签名，然后调用 `xcrun notarytool`，最后执行 `xcrun stapler staple/validate`、`codesign --verify` 和 `spctl` 检查。临时 keychain、`.p12` 和 `.p8` 文件会在 job 结束清理。

### Linux

当前目标是 GitHub Draft Release，不是 APT 软件源，因此 Linux 不引入 GPG repository signing。Linux 产物仍有 SBOM、逐平台 SHA-256 清单和 GitHub Actions build provenance。以后若维护 APT 仓库，再单独配置 GPG repository key 和发布目标。

## 操作流程

1. 先在 `main` 合入已通过三端 CI 的代码。
2. 确认四处版本 metadata 相同。
3. 没有证书时，打开 Actions → Cross-Platform Release Matrix → Run workflow，选择 `main` 和 `release_mode=pilot`。三端完成后会创建唯一的 `pilot-<version>-run-<number>` Draft Release；检查后可以点击 Publish，下载者会看到未签名/未公证警告。
4. 准备好所有 production Secrets 后，创建与 metadata 一致的 tag（production 不从手动 workflow 直接发布），例如：

   ```bash
   git tag -a v0.1.0 -m "GridYard v0.1.0"
   git push origin v0.1.0
   ```

5. 等待三端 job 完成，打开 Draft Release，检查：
   - Windows 安装包签名发布者、时间戳和验证结果；
   - macOS DMG notarization/staple/Gatekeeper 结果；
   - Linux/Windows/macOS 的 SHA256SUMS；
   - SBOM、许可证和第三方声明；
   - 产物版本与 tag 一致。
6. 通过人工安装/启动/升级前检查后，点击 **Publish release**。

## 本地预检

```bash
python3 -I scripts/check_release_version.py --tag v0.1.0 --require-tag
bash scripts/package_macos.sh --arch arm64 --dry-run
pwsh -NoProfile -File scripts/package_windows.ps1 -DryRun
python3 -I scripts/generate_sbom.py --self-test
```

本地没有对应证书时，不要伪造 production 结果。签名和公证只能在真实凭据存在的 GitHub runner 上标记 Pass。
