# Phase 0 M3a/M3b/B5/B1/B4 正式执行交接

- 日期：2026-12-14；平台：Linux x86_64；执行者：Phase 0 开发与验证执行代理。
- 本轮遵守 Phase 0 边界：只改 `docs/phase0/workspace/prototypes/` 与 `docs/phase0/workspace/checks/`，未改 `crates/`、`apps/`、`docs/specs/`、`tests/e2e-oracle/`、旧仓；未 `git add/commit/push`。
- 预检/调试日志位于 `target/phase0/`；每个正式门禁仅保留一份正式收据目录。正式门禁由 `run_gate.py` 启动，所有正式收据都保存在 `docs/phase0/results/`。

## 1. P0-M3a：Pass

正式命令：

```text
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-M3a --attempt 1
```

正式收据：

- `docs/phase0/results/20261214T090802842530Z-P0-M3a-attempt-1-075fce0f429f/`
- 真实 gate exit：`0`；`gate.json`/`wrapper-exit.json` 与 `result` 均为 `Pass`。
- 先修复：`m3a-https/src/lib.rs` 不再使用本机硬编码绝对路径；补齐 `src/client.rs`、`panel.js` 与 `checks/P0-M3a.py`；服务端补齐 TLS peer connect info、HTTP/WS 边界和 PIN 消费/令牌发布前复核。
- 构建：隔离 workspace 中 `cargo build --release --locked --offline --bins` exit `0`。
- TLS：TLS 1.3；服务端证书为 DER；客户端和检查器复算完整 64 位小写 DER SHA-256 指纹并核对 peer 证书。
- 边界：非法 Host `403`；跨 Origin PIN `403`；无 token WS `403`；无 token upload `403`；错误格式 PIN `400`；授权 WS `101`。
- PIN：一次成功登录后 PIN 消费；连续五次错误第五次 `423`；generation `0 -> 1`、token 轮换；旧 token 在锁定期间和解锁后均 `403`；约 `59.90s` 仍锁定，约 `60.05s` 恢复。
- HTTP：默认端口拒绝；未带红字确认的开启请求 `403`；带精确确认开启后可访问 loopback HTTP；关闭后端口立即拒绝。
- 全量：`3,000,000,000` 字节，源/服务端/磁盘 SHA-256 均为 `a3079909991b8d97a5e419c82c91899573662cbcc5ad2ce5cf404c7e8f577b68`；服务端 RSS 增量 `384 KiB`（远低于 `64 MiB`）。
- 断连：`1,500,000,000` 字节时确认 `.part` 已写满且仍有服务端打开句柄；断开后 `1.373963 ms` 清理，`openAfter=[]`，无残留 `.part`。
- 未覆盖：真实 Android Chrome/iOS Safari/桌面 Chrome/Firefox、非 Linux/实网、桌面 GUI 红字交互。

## 2. P0-M3b：Pass

正式命令：

```text
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-M3b --attempt 1
```

正式收据：

- `docs/phase0/results/20261214T093155536246Z-P0-M3b-attempt-1-ea3621d47f7c/`
- 真实 gate exit：`0`；服务端/接收端原型构建 exit `0`。
- 负载：源文件 `3,000,000,000` 字节；独立块 `1,000,000` 字节；每块独立 zstd 压缩、BLAKE3 校验；50% 时保存 `.part` 与 `.part.meta`，外部 `SIGKILL` exit `-9`。
- 未变源：`reason=resume`，从 `1,500,000,000` 偏移续传，最终 `3,000,000,000` 字节和 root 一致。
- mtime 变化、大小变化、内容变化：均 `reason=manifest_mismatch`，从偏移 `0` 重新接收，未错误拼接旧 `.part`。
- TTL 过期：`reason=expired`，从偏移 `0` 重新接收。
- 每个案例完成后 `.part`、`.part.meta` 清除并发布 `data.bin`；字节逐段比对源文件。
- 未覆盖：跨机/跨平台、多文件 LRU 配额淘汰、任意时刻掉电、产品协议与 TLS。

## 3. P0-B5：Blocked

正式命令：

```text
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B5 --attempt 1
```

正式收据：`docs/phase0/results/20261214T094011851974Z-P0-B5-attempt-1-f6eada2b9654/`；真实 gate exit `10`。

- 收据记录 `cargo-deny` 不在允许工作区工具路径中，也未发现 npm 许可扫描器；只记录工具清单，没有把 Cargo metadata 或 `THIRD_PARTY_NOTICES.md` 声明替代真实扫描。
- 未覆盖：`cargo-deny check licenses`、npm 依赖许可报告、Phase 1 完整依赖图和 SBOM。

## 4. P0-B1：Blocked

正式命令：

```text
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B1 --attempt 1
```

正式收据：`docs/phase0/results/20261214T094012044765Z-P0-B1-attempt-1-00f03690f3d5/`；真实 gate exit `10`。

- `apps/desktop-tauri/` 只有 `.gitkeep`，没有可运行 Tauri 2 宿主；检查器保留 Linux 环境清单：X11、GNOME、fcitx5/IBus 可见，但 Wayland、ksni、rpm/AppImage 工具未形成可验收宿主。
- 未运行 IME 预编辑、托盘、拖放、`.deb/.rpm/AppImage` 打包或干净机启动；缺失宿主不触发 Pivot。

## 5. P0-B4：Blocked

正式命令：

```text
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/run_gate.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --item P0-B4 --attempt 1
```

正式收据：`docs/phase0/results/20261214T095201456399Z-P0-B4-attempt-1-f24092f15b8d/`；真实 gate exit `10`。

- 浏览器后端发现仅有 ZCode IAB，没有用户 Chrome/Firefox 扩展或真实手机设备。
- 访问本地自签 HTTPS 页面在输入 PIN 前即返回 `ERR_CERT_AUTHORITY_INVALID`，因此没有把“页面打不开”写成指纹/PIN 通过。
- 未覆盖：Android Chrome、iOS Safari、桌面 Chrome、桌面 Firefox、真实证书替换负向流程和真实浏览器 HTTP 兼容交互。

## 6. 当前结论

- 本轮真实门禁结论：`P0-M3a=Pass`、`P0-M3b=Pass`、`P0-B5=Blocked`、`P0-B1=Blocked`、`P0-B4=Blocked`。
- Phase 0 总门仍未通过；M2 三端总门仍为 `Blocked`，P0-A/B2/B3 仍未运行。不得解锁 `docs/specs/` 或启动 Phase 1 全量业务编码。
- 本轮未提交、未暂存、未推送。下一跳是补齐授权环境/宿主/许可工具后重跑各自正式门禁；真实浏览器需可查看完整证书指纹的 Android Chrome/iOS Safari/桌面浏览器设备。
