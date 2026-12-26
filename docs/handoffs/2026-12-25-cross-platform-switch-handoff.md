# 多平台切机交接单（2026-12-26 刷新）

- **基准主线**：`main`（`033c47a`，已合入 `T-027` 全部重构与跨平台整备；同步提交 `AGENTS.md` v1.8 与活跃任务卡 [T-028](../tasks/active/T-028-t3-server-client-ci-3os-green-and-m2-fix.md)）
- **新 Agent 启动入口**：在任意 OS 上直接读 `AGENTS.md` → `docs/STATUS.md` → 本文件 → 对应平台启动单（`WINDOWS-START-HERE.md` / `MACOS-START-HERE.md`）与活跃任务卡 [T-017-cross-platform-bringup-and-ui-polish.md](../tasks/active/T-017-cross-platform-bringup-and-ui-polish.md)，即可直接接手，**无需再复制长提示词**。

---

## 1. 三分支拓扑与当前状态

| 分支 | 用途 | 预置专属文件 | 当前状态 |
| :--- | :--- | :--- | :--- |
| **`main`** | 单一权威主线（共享代码 + CI/Release + 治理） | 见全仓 | Linux 全栈 RC + `T-027` 全绿（`Pass`）；已签发 `T-028`（`T3` 客户端接线 + CI/M2 修复） |
| **`platform/windows`** | Windows 10/11 编译、测试、打包与 `P0-B2`/`P0-M2` | `scripts/setup_windows.ps1`, `WINDOWS-START-HERE.md` | 已与 `main` 同步，**待在 Windows 实机首跑**（见 §3 CI 提示） |
| **`platform/macos`** | macOS（`1.x` 轨）编译、测试、打包与 `P0-B3`/`P0-M2` | `scripts/setup_macos.sh`, `MACOS-START-HERE.md` | 已与 `main` 同步，**待在 macOS 实机首跑** |

> 同步原则：跨平台修复完成并验收后合入 `main`，再将 `main` 同步回平台分支；**禁止强推 `main`**。

---

## 2. 已就绪且通过 Linux / 远端 CI 实测的基线（切机无需重做）

- **根核心 7 crate**（`edition 2024`、`rust-version 1.100`，零 GUI / 零 `MPL-2.0`）：`T-027` 验收 **`617/617`**（含 `t027_dec028_dec016` 7/7）、零警告、`cargo-deny licenses ok`、`ROOT_TREE_ZERO_GUI_OK`；已包含 `DEC-028` 单文件受控转发/复制与群发批次重试、`DEC-016` 方案 A 双端中继聊天开关、`DEC-020` Windows 互斥量按规范目录哈希隔离（`Local\GridYard-Next.SingleInstance.<hash16>`）、Windows CP936 `ipconfig` 解码、macOS `sun_path` 104B 限制与 Template 托盘图标修复。
- **共享前端 + 内嵌门户**（`apps/web-ui`）：`typecheck.mjs` + `build.mjs --check-portal` + `node --test` **`165/165`**，全仓 `G1–G14 = 0`；5 入口 IA 全部视图 `≤ 551` 行；`scripts/render_brand_icons.py --check` Pass；`scripts/generate_sbom.py --self-test` Pass。
- **Linux 发行物（`T-027`）**：`gridyard-desktop_0.1.0_amd64.deb`（`8,678,930 B`，SHA-256 `7de47fc2e7be…`，`ldd 127/0`，Brotli 内嵌校验一致，隔离冒烟 `0o600`/`0o700`/二开 `32ms`/`SIGTERM 16ms`/零残留），详见 [T-027 交接单](T-027-dec028-dec016-and-win-mac-overhaul-handoff.md)。
- **GitHub Actions 三端 CI 实况（2026-12-26，`Run #24/#25/#26`）**：
  - `Linux (ubuntu-24.04)`：**PASS**（#24 `8m44s` / #25 `10m50s` / #26 `9m33s`）
  - `macOS (macos-latest)`：**PASS**（#24 `9m55s` / #25 `13m16s` / #26 `13m57s`）
  - `Windows (windows-latest)`：Steps 1–10 全过，**仅在 Step 11 `cargo clippy --locked --workspace --all-targets -- -D warnings` 因 `crates/gridyard-web-portal/src/tls_cert.rs:209` `let mut builder = fs::DirBuilder::new();`（非 Unix 下 `unused_mut`）退出 `101`**（已纳入 `T-028` 修复）。
- **`P0-SETUP` 6 份基线 SHA-256**：全部由 `docs/phase0/workspace/checks/P0-SETUP.py` 校验一致。

---

## 3. 切机后的第一条动作（按 OS 选择）

### 在 Windows 上（接手 Agent 或人工）
```powershell
git fetch origin
git checkout platform/windows
git pull --ff-only origin platform/windows
# 若 T-028 已合入 main，先合并 main 获取 tls_cert.rs:209 与 P0-M2 修复：
# git merge main
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass; .\scripts\setup_windows.ps1 -InstallTools
```
- 先读根目录 `WINDOWS-START-HERE.md`；跑完检查 `target\dist\windows\windows-verify-report.txt`。
- 若切机时 `T-028` 尚未合入且遇到 `tls_cert.rs:209` `unused_mut` 或 `docs/phase0/workspace/prototypes/m2-fs-atomic/src/harness.rs:158` `number_of_links()` nightly 报错：先按最小范围修复，重跑受影响测试并记录证据，交接至 `docs/handoffs/T-017-windows-handoff.md` 后推送 `origin/platform/windows`。
- GA 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §4 采集 `P0-M2`（`windows.json`）与 `P0-B2`（`b2-windows-manual.json`）。

### 在 macOS 上（接手 Agent 或人工，`1.x` 轨道）
```bash
git fetch origin
git checkout platform/macos
git pull --ff-only origin platform/macos
# 若 T-028 已合入 main，先合并 main：
# git merge main
bash ./scripts/setup_macos.sh --install-tools
```
- 先读根目录 `MACOS-START-HERE.md`；跑完检查 `target/dist/macos/macos-verify-report.txt`。
- 重点核验 `BASE-005`（`crates/gridyard-fs-atomic/src/platform/macos.rs` `ENOTSUP`）、`F_FULLFSYNC`、`Info.plist` 本地网络权限弹窗、Template 托盘深浅色、`glass` 材质与 ad-hoc 签名可用性。
- 门禁收据：按 [docs/phase0/field-kit/README.md](../phase0/field-kit/README.md) §5 采集 `P0-M2`（`macos.json`）与 `P0-B3`（`b3-macos-manual.json`），交接至 `docs/handoffs/T-017-macos-handoff.md`。

---

## 4. UI 深化专项交接（已完成并合入 `main`）

原体验重塑、`ai_slop.md` 防线与门户清零已通过 `T-017`–`T-027`（5 入口 IA、物理 IP 置顶、离线二维码、`DEC-028` 单文件转发/复制与群发重试、`DEC-016` 方案 A 双端中继聊天开关、`G1–G14 = 0`）在 Linux 上完成。切到 Windows（`balanced`）/ macOS（`glass`）实机后，按 [DESLOP_REVIEW.md](../design/DESLOP_REVIEW.md) 补充原生 WebView2 / WKWebView 截图目视复核。

---

## 5. 仍未覆盖的全局待办（诚实清单）

- **Linux 下一棒（`T-028`）**：`DEC-029` `T3` 校内协调服桌面客户端接线、修复 `tls_cert.rs:209` Windows `unused_mut`、修复 `m2-fs-atomic/src/harness.rs:158` Windows `hard_link_count`、`scripts/package_linux.sh` 显式补齐 `--features tauri/custom-protocol`。
- **GA 前外部硬门**：`P0-A`（校园实网 `NET-01..06`）、`P0-B1` 余项（Wayland / KDE / Dolphin 拖拽 / 干净机与 `fcitx5` 候选窗人工目视）、`P0-B2`（Windows 实机）、`P0-B4`（iOS Safari）、`P0-M2`（Windows 报告）。
- **`1.x` / `Phase 2`**：macOS（`P0-B3` 与 `P0-M2`）、`T1 DCUtR` + `quinn`、`mdns-sd`、`keyring`、`spake2`、门户下载 `B17`（维持排除）。
