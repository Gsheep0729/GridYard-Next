# 多平台切机交接单（2026-12-25）

- **基准主线**：`main`（已合入 `T-016`，`6002382`）
- **新 Agent 启动入口**：读完 `AGENTS.md` → `docs/STATUS.md` → 本文件与活跃任务卡 [T-017-cross-platform-bringup-and-ui-polish.md](../tasks/active/T-017-cross-platform-bringup-and-ui-polish.md)，即可按当前所在 OS 直接接手，**无需再复制长提示词**。

---

## 1. 三分支拓扑与当前状态

| 分支 | 用途 | 预置专属文件 | 当前状态 |
| :--- | :--- | :--- | :--- |
| **`main`** | 单一权威主线（共享代码 + CI/Release + 治理） | 见全仓 | Linux 试点 RC + `T-016` 全绿（`Pass`）；Win/macOS 实跑为 `NotRun` |
| **`platform/windows`** | Windows 10/11 编译、测试、打包与 `P0-B2`/`P0-M2` | `scripts/setup_windows.ps1`, `WINDOWS-START-HERE.md` | 已从 `main` 派生并推送，**待在 Windows 实机首跑** |
| **`platform/macos`** | macOS（`1.x` 轨）编译、测试、打包与 `P0-B3`/`P0-M2` | `scripts/setup_macos.sh`, `MACOS-START-HERE.md` | 已从 `main` 派生并推送，**待在 macOS 实机首跑** |

> 同步原则：跨平台修复完成并验收后合入 `main`，再将 `main` 同步回平台分支；**禁止强推 `main`**。

---

## 2. 已就绪且通过 Linux 实测的基线（切机无需重做）

- **根核心 7 crate**（`edition 2024`、`rust-version 1.100`，零 GUI / 零 `MPL-2.0`）：`T-015` 实测 `571/571` 去重全过；`T-016` 复核 `fs-atomic` + `net` + `desktop-tauri` 共 35 组 `172/172` 全过、零警告。
- **共享前端 + 内嵌门户**（`apps/web-ui`）：`typecheck.mjs` + `build.mjs --check-portal` + `node --test` `41/41` 全过；`scripts/render_brand_icons.py --check` 7/7 图标（含 `icon.ico` 6 帧、`icon.icns` 6 chunk）全 `0o644` `Pass`；`scripts/generate_sbom.py --self-test` 6/6 `Pass`（已兼容 `license-checker-rseidelsohn`）。
- **Linux 试点发行物**：`scripts/package_linux.sh` 零警告产出 `gridyard-desktop_0.1.0_amd64.deb`（`6,977,934 B`，SHA-256 `1236ce5ab41d668a116354e9f820d5077ad37848c664a9355b7b7e9d0fac16f8`，`ldd 127/0`，含 4 图标与 4 合规文档）及统一 `sbom.json`（`d5e65c5ed103baaa2e3e32d22799339509a94e6bbdce4b02380ac3b1d9857191`）。
- **已提前修复的跨平台隐患（`T-016`）**：`plan.rs` Windows `CON`/symlink 测试拆分、`macos.rs` `BASE-005`（`ENOTSUP`/`EOPNOTSUPP` 回退顺序）、`desktop-tauri/Cargo.toml` 显式 `tokio/io-util`、`typecheck.mjs` 跨平台探测、`generate_sbom.py` 命令名兼容、`package_windows.ps1` `exit 0` 提前中止与 PS 5.1 UTF-8 BOM 问题。
- **CI / Release 工作流**：`.github/workflows/ci.yml`（`ubuntu-24.04` / `windows-latest` / `macos-latest`）与 `.github/workflows/release.yml`（手动或 `v*` 标签生成 Draft Release）。
- **`P0-SETUP` 6 份基线 SHA-256**：全部未变（`MISMATCHES={}`）。

---

## 3. 切机后的第一条动作（按 OS 选择）

### 在 Windows 上（接手 Agent 或人工）
```powershell
git fetch origin
git checkout platform/windows
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass; .\scripts\setup_windows.ps1 -InstallTools
```
- 先读根目录 `WINDOWS-START-HERE.md`；跑完检查 `target\dist\windows\windows-verify-report.txt`。
- 若遇编译/单测/打包报错：直接在 `platform/windows` 上按最小范围修复、重跑受影响测试并记录证据，回传推送 `origin/platform/windows`。
- GA 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §4 采集 `P0-M2`（`windows.json`）与 `P0-B2`（`b2-windows-manual.json`）。

### 在 macOS 上（接手 Agent 或人工，`1.x` 轨道）
```bash
git fetch origin
git checkout platform/macos
bash ./scripts/setup_macos.sh --install-tools
```
- 先读根目录 `MACOS-START-HERE.md`；跑完检查 `target/dist/macos/macos-verify-report.txt`。
- 重点核验 `BASE-005`（`crates/gridyard-fs-atomic/src/platform/macos.rs` `ENOTSUP`）、`F_FULLFSYNC`、`Info.plist` 本地网络权限弹窗与 ad-hoc 签名可用性。
- 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §5 采集 `P0-M2`（`macos.json`）与 `P0-B3`（`b3-macos-manual.json`）。

### 云端 CI 观察
- 若 GitHub Actions 已启用，检查 `CI Matrix` 在 `ubuntu-24.04` / `windows-latest` / `macos-latest` 三端的首跑日志；任一红灯优先修成三端全绿。

---

## 4. UI 深化专项交接（用户明确反馈“当前 UI 还有很大进步空间”）

已基于 `apps/web-ui/desktop/` 实码审阅沉淀可执行清单：[docs/design/04-ui-polish-backlog.md](../design/04-ui-polish-backlog.md)。核心改进方向：

1. **去工程化与渐进式披露**：把 `PeersView` 直露的 `pairing_id`/`ticket_id`/`expires_at_ms`/`mac_hex` 与手动 IP 表单收进折叠高级面板，主屏改为简洁设备磁贴/雷达区；把工程术语改写为自然中文（保留全部安全诚实红线）。
2. **明确主次焦点与视觉呼吸感**：`TransfersView` 做大拖拽主画布、`PortalView` 做大号 PIN + URL + 离线 SVG 二维码主卡；减少“全宽卡片墙”平铺与多余副标题。
3. **拆解大文件与细节对齐**：将 `views.tsx`（1,939 行）按 6 视图拆分；移除 `components.tsx:180` 会撑宽等宽单元格的 `" [≠]"` 字符串拼接；结合官方 `gridyard-{dark,light}.svg` 补空状态几何插图；闭环 `T-015` 记录的 HTTP 弹窗 URL `hasHttpsUrlWithPort` 提示。
4. **三端真实截图评审**：Linux（`solid`）、Windows WebView2（`balanced`）、macOS WKWebView（`glass`）与手机门户 `390×844` 各自在浅/深色下截图并由独立视觉评审代理收敛至 `0 BLOCKING`。

---

## 5. 仍未覆盖的全局待办（诚实清单）

- **GA 前外部硬门**：`P0-A`（校园实网 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin 拖拽 / 干净机与 `fcitx5` 候选窗人工目视）、`P0-B2`（Windows 实机）、`P0-B4`（iOS Safari）、`P0-M2`（Windows 报告）。
- **`1.x` / `Phase 2`**：macOS（`P0-B3` 与 `P0-M2`）、客户端自动接入 `gridyard-server`（`T3`）、`T1 DCUtR` + `quinn`、`mdns-sd`、`keyring`、`spake2`。
