# 多平台切机交接单（2026-12-26 `T-028` 合入刷新）

- **基准主线**：`main`（`d697a84`，已合入 `T-028`：`DEC-029` `T3` 客户端接线 + `tls_cert.rs:209` Windows CI 修复 + `m2-fs-atomic` `hard_link_count` 修复；[T-028 已归档](../tasks/archive/T-028-t3-server-client-ci-3os-green-and-m2-fix.md)）
- **新 Agent 启动入口**：在任意 OS 上直接读 `AGENTS.md`（v1.9）→ `docs/STATUS.md` → 本文件 → 对应平台启动单（`WINDOWS-START-HERE.md` / `MACOS-START-HERE.md`）与活跃任务卡 [T-017-cross-platform-bringup-and-ui-polish.md](../tasks/active/T-017-cross-platform-bringup-and-ui-polish.md)，即可直接接手，**无需再复制长提示词**。

---

## 1. 三分支拓扑与当前状态

| 分支 | 用途 | 预置专属文件 | 当前状态 |
| :--- | :--- | :--- | :--- |
| **`main`** | 单一权威主线（共享代码 + CI/Release + 治理） | 见全仓 | Linux 1.0 全栈研发（`T-010`–`T-028`）全部合入并归档 |
| **`platform/windows`** | Windows 10/11 编译、测试、打包与 `P0-B2`/`P0-M2` | `scripts/setup_windows.ps1`, `WINDOWS-START-HERE.md` | 已同步 `main`（含 `T-028` Windows CI / `P0-M2` 源码修复），**待在 Windows 实机首跑** |
| **`platform/macos`** | macOS（`1.x` 轨）编译、测试、打包与 `P0-B3`/`P0-M2` | `scripts/setup_macos.sh`, `MACOS-START-HERE.md` | 已同步 `main`（含 `T-028`），**待在 macOS 实机首跑** |

> 同步原则：跨平台修复完成并验收后合入 `main`，再将 `main` 同步回平台分支；**禁止强推 `main`**。

---

## 2. 已就绪且通过 Linux / 远端 CI 实测的基线（切机无需重做）

- **根核心 7 crate**（`edition 2024`、`rust-version 1.100`，零 GUI / 零 `MPL-2.0`）：`T-028` 验收 **`622/622`**（含 `t028_t3_server_relay` `2/2` 与 `server_e2e` `10/10`）、零警告、`cargo-deny licenses ok`、`ROOT_TREE_ZERO_GUI_OK`；已包含 `DEC-029` `T3` 客户端接线、`DEC-028` 单文件受控转发/复制与群发批次重试、`DEC-016` 方案 A 双端中继聊天开关、`DEC-020` Windows 互斥量哈希隔离（`Local\GridYard-Next.SingleInstance.<hash16>`）、Windows CP936 `ipconfig` 解码、macOS `sun_path` 104B 限制与 Template 托盘图标修复。
- **桌面壳 & 共享前端 + 内嵌门户**：`apps/desktop-tauri` **`24/24`** 单一 `zbus v5.19.0`；`apps/web-ui` **`174/174`**、全仓 `G1–G14 = 0`、5 视图均 `≤ 551` 行；`scripts/render_brand_icons.py --check`、`scripts/generate_sbom.py --self-test` 全过。
- **Linux 发行物（`T-028`）**：`gridyard-server`（`4,466,768 B`，SHA `9396939c7148…`）、`gridyard-desktop_0.1.0_amd64.deb`（`8,757,304 B`，SHA `703bebeef9e0…`，`ldd 127/0`，Brotli 内嵌校验一致，隔离冒烟 `0o600`/`0o700`/二开 `32ms`/`SIGTERM 31ms`/零残留），详见 [T-028 交接单](T-028-t3-server-client-ci-3os-green-and-m2-fix-handoff.md)。
- **GitHub Actions 三端 CI 状态**：修复前 `Run #24/#25/#26` 为 Linux PASS / macOS PASS / Windows 仅止于 `tls_cert.rs:209` `unused_mut`；`T-028` 已在三分支合入该修复与 `m2-fs-atomic` `hard_link_count`，待本次推送触发的新一轮 CI 复跑确认三端全绿。
- **`P0-SETUP` 6 份基线 SHA-256**：全部由 `docs/phase0/workspace/checks/P0-SETUP.py` 校验一致。

---

## 3. 切机后的第一条动作（按 OS 选择）

### 在 Windows 上（接手 Agent 或人工）
```powershell
git fetch origin
git checkout platform/windows
git pull --ff-only origin platform/windows
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass; .\scripts\setup_windows.ps1 -InstallTools
```
- 先读根目录 `WINDOWS-START-HERE.md`；跑完检查 `target\dist\windows\windows-verify-report.txt`。
- 若遇编译/单测/打包报错：直接在 `platform/windows` 上按最小范围修复，重跑受影响测试并记录证据，交接至 `docs/handoffs/T-017-windows-handoff.md` 后推送 `origin/platform/windows`。
- GA 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §4 采集 `P0-M2`（`windows.json`）与 `P0-B2`（`b2-windows-manual.json`）。

### 在 macOS 上（接手 Agent 或人工，`1.x` 轨道）
```bash
git fetch origin
git checkout platform/macos
git pull --ff-only origin platform/macos
bash ./scripts/setup_macos.sh --install-tools
```
- 先读根目录 `MACOS-START-HERE.md`；跑完检查 `target/dist/macos/macos-verify-report.txt`。
- 重点核验 `BASE-005`（`crates/gridyard-fs-atomic/src/platform/macos.rs` `ENOTSUP`）、`F_FULLFSYNC`、`Info.plist` 本地网络权限弹窗、Template 托盘深浅色、`glass` 材质与 ad-hoc 签名可用性。
- 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §5 采集 `P0-M2`（`macos.json`）与 `P0-B3`（`b3-macos-manual.json`），交接至 `docs/handoffs/T-017-macos-handoff.md`。

---

## 4. UI 深化专项交接（已完成并合入 `main`）

原体验重塑、`ai_slop.md` 防线与门户清零已通过 `T-017`–`T-028`（5 入口 IA、物理 IP 置顶、离线二维码、`DEC-028` 单文件转发/复制与群发重试、`DEC-016` 方案 A 双端中继聊天开关、`DEC-029` 校内协调服设置区、`G1–G14 = 0`）在 Linux 上完成。切到 Windows（`balanced`）/ macOS（`glass`）实机后，按 [DESLOP_REVIEW.md](../design/DESLOP_REVIEW.md) 补充原生 WebView2 / WKWebView 截图目视复核。

---

## 5. 仍未覆盖的全局待办（诚实清单）

- **远端 CI 复跑确认**：等待本次 `T-028` 推送后 GitHub Actions 三端 CI 结果（预期 `Windows` 修绿）。
- **GA 前外部硬门**：`P0-A`（校园实网 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin 拖拽 / 干净机与 `fcitx5` 候选窗人工目视）、`P0-B2`（Windows 实机）、`P0-B4`（iOS Safari）、`P0-M2`（Windows 报告）。
- **`1.x` / `Phase 2`**：macOS（`P0-B3` 与 `P0-M2`）、`T1 DCUtR` + `quinn`、`mdns-sd`、`keyring`、`spake2`、门户下载 `B17`（维持排除）。
