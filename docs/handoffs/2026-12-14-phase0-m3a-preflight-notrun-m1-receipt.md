# Phase 0 M3a：预检完成但门禁未运行，M1 补登记 Pass

- 日期：2026-12-14；角色：Phase 0 工作区与收据维护员。
- 本轮只读查收 M3a 工作流预检收据，并补登记前轮 P0-M1 独立收据；未重跑验收、未改实现、检查器、`docs/phase0/workspace/tools/` 或原始收据。
- **P0-M3a：`NotRun`**。本轮未开始 M3a 正式门禁运行；预检成功不构成 M3a 门禁结论。预检收据未记录 M3a 门禁结果或 `notCovered` 字段；本轮未做独立复算，检查器尚未编写。仓库仍保留 M3a 原型源码与 server/client 二进制声明，见 `docs/phase0/workspace/prototypes/m3a-https/src/lib.rs:1-132`、`src/server.rs:1-40`、`Cargo.toml:34-41`。
- **P0-M1：`Pass`，仅登记前轮 Linux 局部结果**。独立收据的状态、总退出码、16 项独立复算结论和各子命令收据一致；这不是本轮新增执行。

## M3a 预检收据

- 收据根目录 `R=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results/20261214T010103437761Z-m3a-workflow-preflight-fadf684cc706/`。
- 实际预检命令的完整 `argv` 保存在 `R/command.json:3-8`，工作目录为新仓根目录 `R/command.json:9`。命令为：

  ```text
  /usr/bin/python3 -I -c <R/command.json:7 中记录的完整 Python 预检脚本>
  ```

  该脚本检查 `target/phase0` 及两个工作目录的符号链接、目录类型和属主，读取 `m3a-https/Cargo.lock`，核对隔离 `CARGO_HOME` 缓存中的归档闭包，并报告剩余磁盘空间；环境及隔离路径见 `R/command.json:10-50`。
- 真实退出收据为 `R/exit.json:2-7,36-41`：`exitCode=0`、未超时、未中断、无启动错误、耗时 `0.54311` 秒；原始 stdout 为 `R/stdout.log:1-4`，stderr 文件为空。stdout 原文登记：创建 `m3a-build-dev` 和 `m3a-workflow`，锁定包 `114` 个，其中 registry 包 `113` 个，`missing_in_cache=[]`，`PREFLIGHT_OK freeBytes 36672720896`。
- 预检只证明本机 Linux 工作流环境和离线依赖缓存满足进入后续工作的前置条件。没有 M3a 检查器、构建、原型运行、3 GB 流式上传、RSS 或断连清理测量，也没有独立复算；因此按登记规则写入 `P0-M3a=NotRun`。

## P0-M1 前轮独立结果补登记

- 收据根目录 `R1=/home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results/20261213T041027746969Z-P0-M1-independent-790f834a2c90/`。
- 外层实际命令见 `R1/command.json:3-12`：

  ```text
  /usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/checks/P0-M1.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --output-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results
  ```

  工作目录、开始/结束时间和耗时见 `R1/command.json:14-17`；外层收据 `R1/exit.json:2-18` 登记 `exitCode=0`、未超时、未中断、无启动或清理错误。`R1/result.json:1-5` 登记 `state=Pass`、`platform=linux/x86_64`、`mode=full-independent`。
- `R1/validation.json:1-65` 列出的 16 项独立复算全部为 `Pass`，`R1/result.json:525` 的 `failures` 为空。外层 result 记录的 10 个子命令及其完整收据位于 `R1/result.json:36-435`；本轮只读索引命令为：

  ```text
  rg -n '"exitCode":|"timedOut":|"interrupted":|"launchError":|"captureErrors":|"cleanupErrors":' /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/results/20261213T041027746969Z-P0-M1-independent-790f834a2c90 --glob 'exit.json'
  ```

  该索引输出列出的外层和子命令 `exit.json` 均为 `exitCode=0`，且未见超时、中断、启动错误、捕获错误或清理错误字段异常。
- 实际构建子命令为 `R1/result.json:163-180` 所登记的 `cargo build --offline --locked --release`，退出 `0`；实际运行子命令为 `R1/result.json:340-350` 所登记的独立产物 `p0-m1-rpk-yamux --full`，退出 `0`。构建收据位于 `R1/20261213T041028189987Z-P0-M1-build-144fb49d62e1/`，运行收据和原始 stdout 位于 `R1/20261213T041129739298Z-P0-M1-full-strong-e90b6c00667a/`；运行结果单独计入以下指标。

### 运行量化值

- TLS 1.3、Raw Public Key、双向 pin 和两个错误 pin 分支的结果见 `R1/result.json:1330-1417`；正向 verifier 成功，错误服务端 pin 和错误客户端 pin 均被拒绝，拒绝侧应用字节为 `0`。
- 两条大流持续活动及独立重算结果见 `R1/result.json:1421-1726`、`R1/result.json:2220-2227`：文件 0 完成 `13` 个 1 GiB 周期，发送端 `15015084032` 字节、`461.90935612528244 MiB/s`；文件 1 完成 `14` 个 1 GiB 周期，发送端 `15183069184` 字节、`467.0770870040148 MiB/s`。两条文件均达到每秒 `100 MiB` 的标准。
- 两条小流各发送 `1551` 帧、使用 `1550` 个样本；P95 RTT 分别为 `11.012894 ms` 和 `11.08022 ms`，见 `R1/result.json:1729-1749`。
- 两条文件同时活动 `31.000479423` 秒，四条流同时活动 `30.980001169` 秒，见 `R1/result.json:1751-1754`、`R1/result.json:2220-2227`。
- 取消到全部汇合 `0.113455 ms`，注册/预期/汇合任务均为 `10`，强制 abort `0`、孤儿任务 `0`、`within_500ms=true`，见 `R1/result.json:2129-2218`。

### 未覆盖与边界

- `R1/result.json:2261-2265` 明确登记：本项只验本机回环 Linux/x86_64，不外推校园实网、丢包 HoL、其他 CPU/OS 或 Phase 0 其他门；不验收产品协议、存储和 UI；`cargo-deny`、Clippy、rustfmt 与 B5 许可审计另属专项；没有独立解密抓取 EncryptedExtensions；外部 SIGKILL、掉电和不可中断内核 IO 不在保证范围。
- 本补登记没有新增运行、没有重算载荷或吞吐，也没有把编译结果替代运行结果。M1 的 `Pass` 仅适用于上述 Linux/x86_64 独立结果。

## 收尾与下一跳

- 本轮没有取得 M3a 门禁结论；预检收据未记录实现者、检查器作者或复算员意见，也未记录失败分诊信息。M2 三端总门 `Blocked` 保持原登记。
- 按既有授权顺序，下一跳为 **M3a 正式门禁（不是预检）→ M3b → B5 → Linux B1 → 可用本地真实浏览器 B4**。仍处于 Phase 0，未解锁 `docs/specs/` 或 Phase 1 全量业务编码。
- 本轮应先保存本交接，再更新 `docs/STATUS.md`；只允许这两份文档发生写入，六份核心文档 SHA 表保持不动。
