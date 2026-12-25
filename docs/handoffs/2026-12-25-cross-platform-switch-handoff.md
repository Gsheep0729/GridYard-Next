# 多平台切机交接单（2026-12-25）

- **基准主线**：`main`（已合入 `T-022` Wave 2 @ `36d9f70` / `ae387bc`，`T-023` 跨平台硬化与全链路收敛待验收合入）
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

- **根核心 7 crate**（`edition 2024`、`rust-version 1.100`，零 GUI / 零 `MPL-2.0`）：Wave 1 + Wave 2（B1–B18）全绿、`t022_wave2` 与 `t023_full_journey` 全过、零警告、单一 `zbus v5.19.0`；`T-023` 已静态修复 Windows `single_instance.rs` `cancel_tx`、`tray.rs` / `host.rs` `#[cfg]`、`ipc.rs` `\\?\` 路径简化与 `wave2.rs` Windows 路径防逃逸边界。
- **共享前端 + 内嵌门户**（`apps/web-ui`）：`typecheck.mjs` + `build.mjs --check-portal` + `node --test` `75/75` 全过，全仓 G1–G14 = `0`；5 入口 IA 全部视图 `≤ 600` 行；`scripts/render_brand_icons.py --check` 7/7 图标（含 `icon.ico` 6 帧、`icon.icns` 6 chunk）全 `0o644` `Pass`；`scripts/generate_sbom.py --self-test` 6/6 `Pass`。
- **Linux 试点发行物**：`T-023` 复打产出 `gridyard-server`（`4,418,392 B`，SHA-256 `1468db2d4e17…`）与 `gridyard-desktop_0.1.0_amd64.deb`（`8,582,140 B`，SHA-256 `0454eb6ee74e…`，`ldd 127/0`，SBOM `65f8a6cd7450…`，冒烟全 `Pass`），详见 [T-023 交接单](T-023-crossplatform-audit-ci-polish-and-docs-handoff.md)。
- **已提前修复的跨平台隐患（`T-016` + `T-023`）**：`plan.rs` Windows `CON`/symlink 测试拆分、`macos.rs` `BASE-005`（`ENOTSUP`/`EOPNOTSUPP` 回退顺序）、`desktop-tauri/Cargo.toml` 显式 `tokio/io-util`、`typecheck.mjs` 跨平台探测、`generate_sbom.py` 命令名兼容、`package_windows.ps1` `exit 0` / PowerShell 通配符与 `CARGO_NET_OFFLINE=false`、`single_instance.rs` Windows `cancel_tx`、`ipc.rs` `open_receive_dir` `\\?\` 简化、`wave2.rs` Windows 路径校验与 `t022_wave2.rs` `#[cfg(unix)]` 测试门控。
- **CI / Release 工作流**：`.github/workflows/ci.yml` 与 `.github/workflows/release.yml` 已显式注入 `CARGO_NET_OFFLINE: "false"`、单一 `zbus 5.x` 断言、零 GUI 断言与统一 SBOM 门禁。
- **`P0-SETUP` 6 份基线 SHA-256**：全部未变（`MISMATCHES={}`）。

---

## 3. 切机后的第一条动作（按 OS 选择）

### 在 Windows 上（接手 Agent 或人工）
```powershell
git fetch origin
git checkout platform/windows
git merge main   # 必须先合并最新 main 以获取 Wave 1+2 与 T-023 跨平台修复
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass; .\scripts\setup_windows.ps1 -InstallTools
```
- 先读根目录 `WINDOWS-START-HERE.md`；跑完检查 `target\dist\windows\windows-verify-report.txt`。
- 若遇编译/单测/打包报错：直接在 `platform/windows` 上按最小范围修复、重跑受影响测试并记录证据，回传推送 `origin/platform/windows`。
- GA 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §4 采集 `P0-M2`（`windows.json`）与 `P0-B2`（`b2-windows-manual.json`）。

### 在 macOS 上（接手 Agent 或人工，`1.x` 轨道）
```bash
git fetch origin
git checkout platform/macos
git merge main   # 必须先合并最新 main 以获取 Wave 1+2 与 T-023 跨平台修复
bash ./scripts/setup_macos.sh --install-tools
```
- 先读根目录 `MACOS-START-HERE.md`；跑完检查 `target/dist/macos/macos-verify-report.txt`。
- 重点核验 `BASE-005`（`crates/gridyard-fs-atomic/src/platform/macos.rs` `ENOTSUP`）、`F_FULLFSYNC`、`Info.plist` 本地网络权限弹窗与 ad-hoc 签名可用性。
- 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §5 采集 `P0-M2`（`macos.json`）与 `P0-B3`（`b3-macos-manual.json`）。

### 云端 CI 观察
- 若 GitHub Actions 已启用，检查 `CI Matrix` 在 `ubuntu-24.04` / `windows-latest` / `macos-latest` 三端的首跑日志；任一红灯优先修成三端全绿。

---

## 4. UI 深化专项交接（已完成并合入 `main`）

原 [docs/design/04-ui-polish-backlog.md](../design/04-ui-polish-backlog.md) 规划的体验重塑与门户清零已通过 `T-017`–`T-022`（5 入口 IA、物理 IP 置顶、离线二维码、`G1–G14 = 0`）与 `T-023`（4 项非阻断视觉 MINOR 收口）在 Linux 上完成。切到 Windows（`balanced`）/ macOS（`glass`）实机后，只需按 [DESLOP_REVIEW.md](../design/DESLOP_REVIEW.md) 补充原生 WebView2 / WKWebView 截图目视复核。

---

## 5. 仍未覆盖的全局待办（诚实清单）

- **GA 前外部硬门**：`P0-A`（校园实网 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin 拖拽 / 干净机与 `fcitx5` 候选窗人工目视）、`P0-B2`（Windows 实机）、`P0-B4`（iOS Safari）、`P0-M2`（Windows 报告）。
- **`1.x` / `Phase 2`**：macOS（`P0-B3` 与 `P0-M2`）、客户端自动接入 `gridyard-server`（`T3`）、`T1 DCUtR` + `quinn`、`mdns-sd`、`keyring`、`spake2`。
