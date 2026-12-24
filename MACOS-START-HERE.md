# macOS 切机实测与打包启动单（`platform/macos`）

> 本分支基于 `main @ 6002382` 派生，已提前完成 macOS 关键预修（闭合 **`BASE-005`** `crates/gridyard-fs-atomic/src/platform/macos.rs` 的 `ENOTSUP`/`EOPNOTSUPP` 回退顺序、核对 `libc 0.2.191` macOS 常量 `O_NONBLOCK`/`O_NOFOLLOW`/`ELOOP`、补齐 `Cargo.toml` 显式 `io-util`、`typecheck.mjs`、`generate_sbom.py`、`icon.icns`、`tauri.conf.json` `minimumSystemVersion: "12.0"` 与 `package_macos.sh`）。按 `DEC-002`，macOS 为 **`1.x` 跟进轨道**，不阻塞 Linux + Windows GA。

---

## 1. 一键开始（3 行命令）

```bash
git fetch origin
git checkout platform/macos
bash ./scripts/setup_macos.sh --install-tools
```

> 常用可选参数：
> - 仅检查环境缺项：`bash ./scripts/setup_macos.sh --check-only`
> - 打通用双架构包（Apple Silicon + Intel）：`bash ./scripts/setup_macos.sh --arch universal`
> - 使用 Developer ID 正式签名：先 `export CODESIGN_IDENTITY="Developer ID Application: ..."` 再运行

---

## 2. 首次切换前置依赖（若 `--check-only` 提示缺失）

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
brew install node@22
```

> `setup_macos.sh --install-tools` 会自动补齐 `clippy`、`rustfmt`、`cargo-deny`、`typescript@5` 与 `license-checker-rseidelsohn`；兼容 macOS 自带 `bash 3.2`。

---

## 3. 脚本执行内容与产物位置

运行成功后，所有产物与完整文本报告位于 `target/dist/macos/`：

| 产物 | 说明 |
| :--- | :--- |
| `macos-verify-report.txt` | 环境版本 + 每步 `PASS`/`FAIL`/`SKIP` 收据 |
| `gridyard-server` | 独立无头协调目录与盲中继服务端 |
| `GridYard_0.1.0_<arch>.dmg` | 拖拽安装镜像（`Info.plist` 已含 `NSLocalNetworkUsageDescription`，`Contents/Resources/` 随包附带 `sbom.json` 与三份合规声明） |
| `sbom.json` + `SHA256SUMS.txt` | 统一 SBOM 与全部产物校验和 |

---

## 4. macOS 常见提示与实测注意项

1. **未签名试跑包 Gatekeeper 提示**：未设置 `CODESIGN_IDENTITY` 时 `package_macos.sh` 使用 ad-hoc 签名（`codesign --force --deep --sign -`，满足 Apple Silicon 必签要求）。本地测试若被提示损坏/未验证，执行：
   ```bash
   xattr -dr com.apple.quarantine /Applications/GridYard.app
   ```
2. **本地网络权限弹窗**：macOS Sequoia+ 首次发起局域网发现/P2P/Web 门户连接会弹出「本地网络」授权，须允许（`Info.plist` 已写明 `NSLocalNetworkUsageDescription`）。
3. **`BASE-005` 与 `F_FULLFSYNC`**：`cargo test -p gridyard-fs-atomic` 会实际走 `renamex_np(..., RENAME_EXCL)` 与 `F_FULLFSYNC`；请在报告中保留测试日志。
4. **Universal 双架构核验**：若使用 `--arch universal`，请执行 `lipo -info target/dist/macos/gridyard-server` 留证同时包含 `arm64` 与 `x86_64`。

---

## 5. `P0-B3` 与 `P0-M2` 实机验收（`1.x` 门禁）

1. 按 [docs/phase0/field-kit/README.md](docs/phase0/field-kit/README.md) 第 5 节执行：
   - `P0-M2`（`macos.json`）→ 拷回 Linux `target/phase0/m2-platform-reports/macos.json`；
   - `P0-B3`（复制 `docs/phase0/field-kit/b3-macos-manual.template.json` 实测 `M-IME-01..M-PKG-01`）→ 拷回 Linux `target/phase0/field-reports/b3-macos-manual.json`。
2. **回传方式**：若在 macOS 发现需要修复的代码或测试断言，直接在本分支提交并推送：
   ```bash
   git push origin platform/macos
   ```
   回到主开发机后再由总架构师复审合入 `main`；**切勿直接强推 `main`**。
