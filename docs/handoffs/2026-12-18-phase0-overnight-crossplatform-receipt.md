# 2026-12-18 Phase 0 夜间跨平台与网络探针续跑交接收据

- **分支/基线**：`feat/p0-overnight-crossplatform-and-netprobe`（`HEAD=90fd39006eeb354de886190b44c6934da45d929e`，未 commit/push/merge）。

## 1. 上一棒阶段 1/2 独立审计发现与修复

1. **Stage 1（`P0-A`）**：① `prober.rs` `--loopback-peer` 误把 `--discovery-port` 覆写为 `--echo-port`、`chrono_free_time()` 输出 `unix:...` 非 ISO-8601、缺 `ipv4Unicast/ipv6Unicast.reachable` 布尔字段、Markdown 表格仅 10 列错位 → 已修复（保留显式端口、纯标准库 ISO-8601 UTC、补齐顶层 `reachable` 与 12 列对齐）。② `P0-A.py` 硬编码分支名、使用 debug 产物、`stderr` 双后缀命名、未拒绝合成报告伪装真报告 → 已修复并归档旧目录至 `target/phase0/archive/`。
2. **Stage 2（`P0-M2`）**：① `m2-fs-atomic/src/harness.rs` L604 `"evidenceRoot":{}` 缺参致编译失败，且 Linux summary 与 `P0-M2.py` 文案不一致 → 已修复。② `fs-atomic/src/lib.rs` macOS `EOPNOTSUPP` 误设为 `45`（实为 `102`）及冗余嵌套 `unsafe` → 已修正并补全 `EPERM/EXDEV/ENOSYS` fail-closed。③ `P0-M2.py` 未同步新文件 SHA-256 `PINS`、拒绝 `run_gate.py` 工作目录 `docs/phase0/workspace`、且嵌套 `depth>0` 时 `group.pid` 为检查器自身导致误报 → 已修复兼容。

## 2. 四阶段新增与改动文件清单

- **修改**：`docs/phase0/workspace/prototypes/p0-a-net-probe/src/bin/prober.rs`、`docs/phase0/workspace/checks/P0-A.py`、`docs/phase0/workspace/prototypes/m2-fs-atomic/{fs-atomic/src/lib.rs,src/harness.rs,src/main.rs,README.md}`、`docs/phase0/workspace/checks/P0-M2.py`、`docs/phase0/workspace/prototypes/b1-tauri-linux/src-tauri/src/main.rs`（macOS `.icon_as_template(true)` 与非 Linux 托盘放行，保留全部 `P0-B1` 17 项特征串）、`docs/phase0/workspace/checks/P0-B5.py`（纳新第 6 原型 `p0-a-net-probe`）、`docs/STATUS.md`。
- **新增**：`docs/phase0/workspace/prototypes/b1-tauri-linux/{src-tauri/tauri.windows.conf.json,src-tauri/tauri.macos.conf.json,src-tauri/Info.plist,platform/windows-p0-b2-contract.json}`、`docs/phase0/workspace/checks/{P0-B2.py,P0-B3.py}`、本交接文件；`p0-a-net-probe/` 由上一棒新增经本轮审计修补。

## 3. 本轮实跑命令、退出码、关键指标与正式收据

| 门禁 | 实跑命令（`python3 -I`） | 退出码 / 状态 | 关键量化指标 & 正式收据 |
| :--- | :--- | :--- | :--- |
| `P0-A` | `cargo build --release --offline --locked` + `P0-A.py --output-dir docs/phase0/results/20261218T142102Z-P0-A-direct-1` | `0` 编译 / `10` `Blocked` | `rxTxAdjustedPps=14.78`（≤32）；`responderEchoPps=14.27`（最小间隔 `69.976 ms` ≥62.5）；正负向/Markdown/合成解析全过；[result.json](../phase0/results/20261218T142102Z-P0-A-direct-1/result.json) |
| `P0-M2` | `run_gate.py --item P0-M2 --attempt 3` | `10` `Blocked`（Linux `Pass`） | `m2a=100/m2b=100/m2c=200`；`externalWorkers=200`；`1800` 份 `144,179,200 B` 逐字节过；`failures=[]`；[gate.json](../phase0/results/20261218T142157980022Z-P0-M2-attempt-3-d84ba3afa54a/gate.json) |
| `P0-B2` | `P0-B2.py --output-dir docs/phase0/results/20261218T142358Z-P0-B2-direct-1` | `10` `Blocked` | `staticContract=Pass`、`typescriptStrict=Pass`、`distGenerated=true`、`gitInvariance=true`；缺 Win 实机；[result.json](../phase0/results/20261218T142358Z-P0-B2-direct-1/result.json) |
| `P0-B3` | `P0-B3.py --output-dir docs/phase0/results/20261218T142358Z-P0-B3-direct-1` | `10` `Blocked` | `Info.plist` 含 `_gridyard._tcp`、`universalSelfTest=true`、`typescriptStrict=Pass`；缺 macOS 实机；[result.json](../phase0/results/20261218T142358Z-P0-B3-direct-1/result.json) |
| `P0-B5` | `run_gate.py --item P0-B5 --attempt 3` | `0` `Pass` | 6 个 Cargo 原型 `cargo-deny` `[0,0,0,0,0,0]` + `npm license-checker` `[0]`；[gate.json](../phase0/results/20261218T142415342588Z-P0-B5-attempt-3-8e7399f88eee/gate.json) |
| 零退化 | `pkg-config --modversion webkit2gtk-4.1`；`P0-B1.static_contract()`；11 个检查器 `py_compile`；6 基线 SHA-256 | `1`（跳过 `B1` 重跑）/ `0` | `P0-B1` `static_contract=Pass`；11 个检查器全编过；6 基线 SHA-256 与 `STATUS.md` 一致；禁区零改动 |

## 4. 负责人外带一键验收清单（Windows / macOS / 校园实网）

1. **Windows 10/11（`P0-M2` + `P0-B2`）**：
   - `P0-M2`：PowerShell 运行 `docs/phase0/workspace/prototypes/m2-fs-atomic/README.md` 脚本，带回 `windows.json` 放入 Linux `target/phase0/m2-platform-reports/`。
   - `P0-B2`：`cargo tauri build --config src-tauri/tauri.windows.conf.json` 打 NSIS 并按 `platform/windows-p0-b2-contract.json` 打便携 `.zip`；非管理员账户实测 `W-WEB-01..W-PKG-01`，写 `manual-verification-windows.json`（含 `coldStartMs`/`idleRssMiB`/`nsisVerified`/`portableZipVerified`），运行 `P0-B2.py --manual-report ...`。
2. **macOS arm64 + x86_64（`P0-M2` + `P0-B3`）**：
   - `P0-M2`：Terminal 运行 `m2-fs-atomic/README.md` 脚本，带回 `macos.json` 放入 `target/phase0/m2-platform-reports/`；两份就位后在 Linux 跑 `P0-M2.py --platform-reports target/phase0/m2-platform-reports`。
   - `P0-B3`：`cargo tauri build --target universal-apple-darwin --config src-tauri/tauri.macos.conf.json`，记录 `lipo -info` 与 `M-IME-01..M-PKG-01` 实测（含 `Info.plist` 本地网络弹窗与深浅色托盘），写 `manual-verification-macos.json` 并运行 `P0-B3.py --manual-report ...`。
3. **校园实网（`P0-A`）**：
   - 有线授权端：`./target/release/responder --bind <LAN-IP> --tcp-ports 35100,443 --udp-ports 45678,5353,45679`；无线端按 `NET-01..06` 逐场景运行 `./target/release/prober --target <LAN-IP> --scenario NET-0X --location "..." --operator "..." --evidence "..." --json-out NET-0X.json --markdown-out NET-0X.md`。
   - 合并 6 份 JSON 为 `{"operator":...,"testedAt":...,"evidence":[...],"scenarios":[...]}`，执行 `P0-A.py --survey-report <path>` 签收，并将 `.md` 行贴入手册 §1.2。
