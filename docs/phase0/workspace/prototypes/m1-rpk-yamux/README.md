<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# P0-M1：RPK TLS 1.3 + yamux 回环微原型

只有本项独立 `[workspace]`，不实现产品协议、会话、存储或 UI。运行时创建瞬时内存 Ed25519 密钥，不写私钥、不启用 key log。只绑定 `127.0.0.1:0`，不连接公网业务端点。构建依赖/target 使用已签收公共隔离环境。

## 固定最强命令（交独立执行方；本轮未运行 `--full`）

从 `/home/gy_ubuntu/QT_Code_gy/GridYard-Next` 执行，以下两条串行。公共 wrapper 先落原始 argv/cwd、环境策略、开始时间，再采集完整 stdout/stderr、退出码与结束时间；不需改公共 gate/checks。

```sh
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/with_env.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --label m1-independent-build --timeout 300 -- /home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo build --offline --locked --release --manifest-path /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/prototypes/m1-rpk-yamux/Cargo.toml --target-dir /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/m1-rpk-yamux/build
/usr/bin/python3 -I /home/gy_ubuntu/QT_Code_gy/GridYard-Next/docs/phase0/workspace/tools/with_env.py --root /home/gy_ubuntu/QT_Code_gy/GridYard-Next --label m1-independent-full --timeout 60 -- /home/gy_ubuntu/QT_Code_gy/GridYard-Next/target/phase0/m1-rpk-yamux/build/release/p0-m1-rpk-yamux --full
```

`--full` 固定为 **31 秒持续工作**，两条文件流各重复 **1,073,741,824 字节**周期（不是写完后 sleep）；接收端逐字节验证模式，每周期回传累计收到字节。两个独立 64 字节控制/聊天流分别以 20ms tick 发送；发送与回包并行驱动，不用串行 ping-pong 偷减发帧频率。Tokio 固定 4 worker。没有降载配置；`--diagnostic` 是显式不同模式：每条文件流仅 64KiB、100ms 小诊断，最终 `scope=diagnostic-only,state=NotRun,criteria.all=null`，不能签收 M1。

输出是 JSONL：`negative_tls` 两行、`positive_tls`、逐秒 `activity`、`shutdown`，最后一行完整结果。正常强测 exit0 仅表示本探针全部自检为真，exit20 为 Fail，错误也通过 stderr JSON 报告。wrapper 自身最后一行是命令收据 JSON，不是探针指标；读取其 `stdoutPath` 的最后非空 JSON 行。独立验收不得只看退出码。

关键指标：

- `tls`：真实 rustls 0.23.46；只允许 TLS1.3、双方 RFC7250-only resolver/verifier；解析实际线上的 ClientHello extension 19/20，均必须为 `[1,2]`（长度1、RawPublicKey=2）。收到双方44字节 Ed25519 SPKI，与固定值逐字匹配，并通过 `verify_tls13_signature_with_raw_key` 验证双方 CertificateVerify。未解密抓取 EncryptedExtensions；RPK 接受由 rustls 的 only-RPK 协商强制、实际 SPKI 和双向签名共同证明，不伪造抓包字段（`src/tls.rs:48,61,89,164,238`）。
- 两个错 pin 分支分别验证服务器 pin 和客户端 pin。错客户端 pin 时 TLS1.3 客户端可能已本地完成并写入31字节 marker，但服务端必须在自己的握手期拒绝，应用分发收到 **0字节**；输出诚实保留两侧不同结果（`src/tls.rs:191`）。禁止拿“对端未尝试写”代替拒绝证据。
- `files[i].sender/receiver`：各自字节数、首末进度时间、真实活动跨度、墙钟/活动 MiB/s、最大进度间隔和每个完整周期字节/时长/吞吐。通过判据使用接收端墙钟吞吐 **每条≥100MiB/s**，不以总和冒充；每条必须实际完成且确认至少1个1GiB周期、活动≥30s、两条共同活动跨度≥30s，每秒两条都有进度，最大进度间隔<500ms（额外保守判据；`src/main.rs:200,328,392`）。
- `small_streams[i]`：所有序号/发送时间/RTT样本，nearest-rank P95，实际发/收/回显数、最大发送间隔、调度迟到与错过槽数；两条各P95<50ms、收/发≥1500且无错过20ms槽才通过（`src/main.rs:257,392`）。
- `shutdown`：发出 CancellationToken 之后测量 `task_tracker_wait_ms` 和 `cancel_to_all_join_ms`，均≤500ms；10个注册任务均需活跃到取消并全部逐个 await，0遗留、0强制 abort、无任务错误。取消先双向 shutdown TCP，再销毁受影响 I/O future/半帧，绝不恢复失同步流。超时仍排空，5秒后仅 abort 自有未完成 task 并显式 await，任何此分支均不能 Pass（`src/main.rs:96,138`）。

## 实际证据与未覆盖

以下目录均在 `docs/phase0/results/`，每个保存 `command.json`、`provenance.json`、`launch.json`、`exit.json` 和完整 stdout/stderr；没有本轮强验收结果。

- `20261213T015122153848Z-m1-readonly-inventory-c9ecbd82aa84/`：空间44,738,539,520可用字节；已验证绝对 rustc/cargo 1.100.1；原型原先不存在，用户只读缓存无 yamux（stdout.log:2-24,100-117）。M1无磁盘负载文件；31秒会持续传输至少各3.1GiB但只复用64KiB内存块。依赖/构建额外空间预留2GiB+1GiB储备，没有缩小1GiB强测周期。
- `20261213T015252258525Z-m1-offline-closure-b6d4328a32ea/`：原始离线解析 exit101：`no matching package named futures found`（stderr.log:1-5）。
- `20261213T015306644566Z-m1-official-fetch-once-fe298f9ce4d5/`：仅一次有界官方 `cargo fetch --manifest-path .../Cargo.toml` exit0，真实锁定88个第三方包；不改TLS/代理/源，不写用户旧缓存（stderr.log:1-95）。每个crate由Cargo放入独立包目录，脚本/源码不置于下载目录。
- `20261213T020640940815Z-m1-build-small-diagnostic-ad11d3a9d203/`：首次编译的真实借用错误exit101保留（stderr.log:61-76），后续已修，不删除Fail。
- `20261213T024029688498Z-m1-final-race-safe-build-23a95ce28df6/`：上述固定 build argv 的实际离线release编译 exit0（stderr.log:1-2）；不是运行通过。
- `20261213T024132180127Z-m1-final-race-safe-diagnostic-56e207a9a36d/`：实际命令 `.../target/phase0/m1-rpk-yamux/build/release/p0-m1-rpk-yamux --diagnostic` exit0。两次真实错 pin 拒绝且服务端应用0字节、双向RPK TLS1.3成立（stdout.log:1-3）。**仅2×64KiB/约0.101秒**；P95约0.300/0.123ms、wait约0.147ms、全部join约0.195ms、10/10、0孤儿（stdout.log:5-6），绝不外推31秒/1GiB强测。
- `20261213T022139816858Z-m1-offline-actual-closure-57e39091ee84/` 与 `20261213T022708337610Z-m1-offline-all-locked-metadata-b2b8dd10e287/`：官方准备后 offline/locked metadata exit0，Linux实际可达59个第三方依赖、锁文件88个总包，见 `DEPENDENCIES.json`。生成登记的首次KeyError（exit1）在 `20261213T022608461287Z-m1-register-dependencies-325789687dc0/` 保留；补齐全平台metadata后 `20261213T022748692393Z-m1-register-dependencies-complete-02d846a1ea15/` 成功。
- `20261213T024211687958Z-m1-final-source-evidence-9599bab4cc8e/`：最终源码/manifest/lock/依赖登记/二进制SHA与小诊断汇总（stdout.log:1-53）。当时可用44,216,049,664字节。自有build父目录已在 `20261213T021613247892Z-m1-private-target-permissions-02610c8f4d80/` 收紧为0700，不更改共享目录权限。

**客观缺口**：本轮依任务只做依赖准备、编译和小诊断；`--full` / 两条≥1GiB持续≥30秒 / ≥100MiB/s / 强负载P95与500ms清理 **NotRun**，交独立执行方实测。没有已发现的M1依赖/平台阻塞。cargo-deny、Clippy、rustfmt未执行；许可登记是上游manifest声明而非B5审计。编译/小诊断不表示Phase0或M1签收。没有改根crates/apps、公共工具/配置/checks、STATUS、Oracle或锁定规格；所有已存在共享改动保持原样。
