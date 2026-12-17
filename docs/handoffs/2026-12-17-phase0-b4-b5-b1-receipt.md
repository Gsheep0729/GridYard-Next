# 2026-12-18 Phase 0 P0-B4/P0-B5 查收优化与收口交接

- **分支/基线**：`feat/p0-b4-b5-b1`；基线 HEAD `43053b6c1e30b6763b81497e572d779b30c6edbb`。
- **架构裁决与查收优化**：
  1. 新增 **`DEC-014`**：批准未修改上游 `MPL-2.0` 传递依赖 crate（Tauri 引入的 `cssparser`、`cssparser-macros`、`dtoa-short`、`option-ext`、`selectors`）写入 `deny.toml` 并保留上游声明义务，严禁改其源码、继续严禁 GPL/AGPL/LGPL。
  2. 隔离安装 `license-checker-rseidelsohn@4.4.2` 到 `target/phase0/tool-installs/license-checker` 并生成 `target/phase0/tools/bin/license-checker`，补修 `P0-B5.py` 缺失的 `scan_state_for_records` 辅助函数，`P0-B5` 实扫 **Pass**。
  3. 为 `P0-B4.py` 补齐 `git-before/after` 与 `gitInvariance` 前后不变硬校验，并动态裁剪 `notCovered`。

## 1. P0-B5：`Pass`（exit `0`）

- 正式命令：`/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B5 --attempt 3` → `0`。
- 正式 gate：[gate.json](../phase0/results/20261217T161237570186Z-P0-B5-attempt-3-5fc4bc795483/gate.json)。
- Cargo 5 原型（`m1`、`m2`、`m3a`、`m3b`、`b1-tauri-linux/src-tauri`）`cargo-deny 0.22.3` 离线扫全部 exit `0`（`[0,0,0,0,0]`）；`frontend`（含 `package-lock.json`）`license-checker` exit `0`；`gitInvariance` 不变；模板 SHA 与正式 `gate.json` 一致。
- 未覆盖：Phase 1 完整依赖图与根 `THIRD_PARTY_NOTICES.md` 发行前生成。

## 2. P0-B4：`Blocked`（exit `10`；桌面 Chrome/Firefox 自动项全部 `Pass`）

- 正式命令：`/usr/bin/python3 -I docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B4 --attempt 3` → `10`。
- 正式 gate：[gate.json](../phase0/results/20261217T161035679110Z-P0-B4-attempt-3-19579cfd643f/gate.json)。
- 桌面真浏览器：`desktopChrome=Pass`（`Google Chrome 142.0.7444.175` headless，上传 31B）、`desktopFirefox=Pass`（`Mozilla Firefox 143.0.3` headless，上传 32B）；`WEB-TLS-01`（64-hex 指纹、`Secure Context=true`、PIN、WS 回声 `p0-echo`）、`WEB-TLS-02`（替换证书指纹拒认，服务端零消费）、`WEB-AUTH-01`（5 错锁 60s、边界 403）、`WEB-HTTP-01`（默认关闭、红字确认开关）全 `Pass`；`gitInvariance` 通过；剪贴板 Firefox 通过、Chrome headless 因无焦点失败已如实记账。
- 手机真机：`androidChrome=NotRun`、`iosSafari=NotRun`（缺真机手机），故总体保持 `Blocked`。

## 3. P0-B1 状态与手机 ≤3 分钟手测清单

- `P0-B1` 本轮 `pkg-config --modversion webkit2gtk-4.1` exit `1`，按边界跳过，保留两份锁文件（`frontend/package-lock.json` 与 `b1-tauri-linux/src-tauri/Cargo.lock`）。
- 手机手测清单：
  1. 主机启动 `cargo run --release --locked --offline --bin p0-m3a-server -- --work-dir <target/phase0目录> --address <LAN-IP>:<端口> --http-address 127.0.0.1:0`，查看 `ready.json`/`owner-panel.html` 完整 64-hex DER SHA-256。
  2. 同 LAN 手机 Android Chrome / iOS Safari 打开 `https://<LAN-IP>:<端口>`，在证书详情核对完整 64-hex 指纹并确认 `window.isSecureContext === true`（不能查指纹即记 `Blocked` 并中止）。
  3. 依次测 PIN 登录、上传、WS `p0-echo`、剪贴板、5 错锁 60s 与解锁，将结果写入 `docs/phase0/workspace/prototypes/m3a-https/manual-verification.json` 后重跑 `P0-B4`。
