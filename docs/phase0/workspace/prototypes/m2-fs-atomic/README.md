<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# P0-M2：Linux 三场景独立微原型

仅依手册 `docs/phase0/phase0-verification-and-survey.md:91-93` 验证文件发布，不含产品协议、会话、数据库或 UI；不接入公共 workspace。原创双许可见本仓 `LICENSE-MIT` / `LICENSE-APACHE`。直接及实际传递依赖见 `DEPENDENCIES.json` 和 `Cargo.lock:5-14`，只有一个原创本地 path crate，无 crates.io/npm 依赖，不需要 fetch。

## 固定负载与实现入口

- `full` 固定依次 M2a 100 轮、M2b 100 轮、M2c 100 轮（每轮“已有哨兵/原名空白”各一次，共 200 次负向发布）。没有轮数或线程数缩减参数。
- a/b 每轮 8 个原生内部线程 + 1 个独立 OS 进程，九份内容各 65,536 字节，包含场景/轮次/writer 标识及不同伪随机填充。先完整写入并 `sync_all`/关闭源文件，全部 READY 后打开同一个 `release.gate` 开始屏障。该文件仅是一次性起跑闩，不保护文件发布、候选名或系统调用；无发布协作锁。外进程在任何内部线程启动前 spawn，不是线程结束后的补测（`src/harness.rs:112-188,244-304`）。
- READY 收集经 Linux abstract Unix socket，无 LAN/TCP 监听。核对 8 个同 PID 不同 TID 的原生线程，以及另一个 PID 的外进程；每份 DONE 记录发布起止时间和真实 syscall 分支计数。所有线程显式 join、child 显式 wait，原始 worker argv/cwd/环境策略先保存并输出、完整 stdout/stderr 留在本轮私有目录并汇入外层收据（`src/harness.rs:149-215,218-316`）。
- 只有 `fs-atomic/src/lib.rs` 允许 FFI：真实 glibc `renameat2(-100,src,-100,dst,1)` 即 `RENAME_NOREPLACE`。只有明确 `EINVAL` 才 `hard_link + unlink`；`EEXIST` 仅触发下一个 `collision (n).bin`，其它错误不改走覆写 rename。M2c 在同一个 `publish` / `publish_once` 分支注入 `EINVAL + EOPNOTSUPP`，没有替代 a/b 的内核路径（`src/harness.rs:84-93,355-390`；`fs-atomic/src/lib.rs:66-172`）。
- a/b 所有轮次原名/避让产物完整保留；核对每份完整字节及 SHA-256、九份不同摘要、文件名精确集合、无丢失、无 `.part` 残留。a 哨兵摘要必须前后相同、原名赢家 0；b 原名赢家恰好 1。c 保留临时内容、已有原目标不变、空白目标仍不存在，200/200 必须 `DiskPublishUnsupportedFs`，无 unlink 或非法降级。摘要代码原创且每次启动先验三个公开已知答案；逐字节比较并不依赖摘要正确性（`src/digest.rs:55-70`、`src/harness.rs:314-390`）。

## 独立执行方命令契约（本 ask 未执行 full）

以下 `root` 为固定新仓绝对路径，`ws` 为独立公共工作区，`receipt` 是已签收公共逐命令入口。先只读核对 Git 状态、目录不存在及磁盘空间，不覆盖/删除旧目录；独立执行方将本例末尾 `independent-01` 换成自己的全新唯一后缀。所有编译/运行串行经 receipt，不新增公共 check。

```bash
root=/home/gy_ubuntu/QT_Code_gy/GridYard-Next
ws="$root/docs/phase0/workspace"
p="$ws/prototypes/m2-fs-atomic"
receipt="$ws/tools/with_env.py"
target="$root/target/phase0/m2-build-independent-01"
work="$root/target/phase0/m2-full-independent-01"

# 该命令也先归档，再检查 >=4 GiB 空间并创建全新私有编译目录。
/usr/bin/python3 -I "$receipt" --root "$root" --label m2-independent-preflight --timeout 60 -- /usr/bin/python3 -I -c 'import pathlib,shutil,subprocess,sys; r,t,w=map(pathlib.Path,sys.argv[1:]); subprocess.run(["/usr/bin/git","-C",str(r),"status","--short","--branch"],check=True); assert r.resolve()==r; assert t.parent==w.parent==r/"target/phase0"; assert not t.exists() and not w.exists(); print("freeBytes",shutil.disk_usage(r).free,"requiredBytes",4*1024**3); assert shutil.disk_usage(r).free>=4*1024**3; t.mkdir(mode=0o700)' "$root" "$target" "$work"

/usr/bin/python3 -I "$receipt" --root "$root" --label m2-independent-closure --timeout 60 --cwd "$ws" -- /home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo metadata --offline --locked --format-version 1 --manifest-path "$p/Cargo.toml"

/usr/bin/python3 -I "$receipt" --root "$root" --label m2-independent-build --timeout 300 --cwd "$ws" -- /home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/cargo build --offline --locked --release --manifest-path "$p/Cargo.toml" --target-dir "$target" --message-format=json-render-diagnostics

/usr/bin/python3 -I "$receipt" --root "$root" --label m2-independent-full --timeout 1800 -- "$target/release/p0-m2-fs-atomic" full --work-dir "$work"
```

空间预算：a 100×10×64 KiB + b 100×9×64 KiB + c 100×3×64 KiB = 144,179,200 字节保留内容；另留每轮 READY/DONE/worker 原始日志、文件系统分配、构建和收据余量，总运行预算 4 GiB。不删早期轮次省空间，不以缩负载签收。隔离编译根/负载根 0700，原始文件 0600。`--work-dir` 必须是 `target/phase0/` 的全新直接子目录；实际程序拒绝复用，拒绝 `target/phase0` 指向符号链接。

## 输出/退出协议

stdout 为逐行 JSON：`config` → 每轮 `worker-command`、9×`ready`、`release`、`worker-wait`、`worker-output`、9×`artifact`、`round` → c 的 `negative` → 最后一行 `summary`。异常子进程的全 stdout/stderr 原样汇入外层收据，异常时不能假定 stdout 全为 JSON。

- `round`：`readyBeforeRelease=9`、`joinedThreads=8`、`externalExit=0`、`retainedDistinctWriters=9`、`originalWinners`（a=0/b=1）、哨兵 before/after SHA、`remainingSources=0`、真实 `trace`。
- `artifact`：writer/PID/TID、external、最终 name/bytes/sha256、`byteExact=true`、start/end 纳秒、trace。`trace.kernelRenameat2Calls` 必须与候选尝试数一致，a/b 两个 injected 计数必须为 0；hard-link 分支必须伴真实 EINVAL。
- `negative`：`error=DiskPublishUnsupportedFs`、源及目标前后 SHA、保留条目数、注入两计数各 1、真实内核调用和 unlink 为 0。
- 成功 `full` 最后 `summary`：`mode=full`、`scope=Linux-only`、`m2aRounds=m2bRounds=100`、`m2cAttempts=diskPublishUnsupportedFs=200`、`state=Pass`；**这个 Pass 只指本机 Linux 子项**。`threePlatformGate=Blocked`、Win/macOS 均 Blocked，不能作为三端门或 Phase 0 总门通过。
- `diagnostic` 固定各跑 a/b 一轮、c 两次，summary 必为 `state=NotRun`，绝不替代 full。退出 0 仅表示请求的那种运行执行成功；错误为 20，非 Linux 为 10。公共 wrapper 自身超时/锁忙/错误退出语义以公共 README 为准。

## 本 ask 实际证据与未覆盖

以下均为原始 receipt 目录（其 `command.json` / `provenance.json` / `stdout.log` / `stderr.log` / `exit.json` 保存原始 argv、cwd、允许环境策略、时间及真实退出码），不是独立强验收结果：

| 实际命令 | 原始证据（相对 root） | 本 ask 结果 |
| --- | --- | --- |
| 绝对 `rustc --version --verbose`、Cargo、glibc、uname | `docs/phase0/results/20261213T092508392402Z-m2-toolchain-offline-prewrite-6a5ec95eb570/` | exit0，Rust/Cargo 1.100.1，Linux x86_64/glibc 2.39 |
| `cargo generate-lockfile --offline --manifest-path <p>/Cargo.toml` | `docs/phase0/results/20261213T095544925622Z-m2-offline-generate-lock-89f25009f648/` | exit0 |
| `cargo metadata --offline --locked --format-version 1 --manifest-path <p>/Cargo.toml` | `docs/phase0/results/20261213T095900600836Z-m2-offline-actual-dependency-closure-3e3840b716fb/` | exit0；实际图仅两个本地包 |
| 上述 release build；target 为 `target/phase0/m2-build-author` | `docs/phase0/results/20261213T101802263980Z-m2-final-offline-build-diagnostic-a44adbbe4aca/` | exit0，仅编译，不是专项 Pass |
| `target/phase0/m2-build-author/release/p0-m2-fs-atomic diagnostic --work-dir <root>/target/phase0/m2-author-diagnostic-final` | `docs/phase0/results/20261213T101829939377Z-m2-final-one-round-not-acceptance-5d7edc5886cb/` | exit0；stdout:24,47,48-50 为单轮结果、两次负向及最终 NotRun |
| Python `-I` 用 hashlib 独立核对最终小诊断 | `docs/phase0/results/20261213T102103344501Z-m2-final-small-audit-with-python-anchors-78749b47850a/` | exit0；18 个产物摘要、哨兵及两个外进程退出均核对，stdout:3-6 保存结果/源码和二进制指纹/0700 权限 |
| 前一次小审计尾部调用不存在的 `/usr/bin/rg` | `docs/phase0/results/20261213T101954089373Z-m2-final-static-and-small-artifact-audit-539e869e5f98/` | exit1，stderr:1-10 为真实 FileNotFoundError；未改网络/装工具，改用已登记 Python 只读定位，原 Fail 保留 |

本 ask 没有执行 `full`，因此 Linux 100+100 轮与 M2c 完整 200 次仍 **NotRun**，交独立执行方实测；不存在缺 crates 导致的本机阻塞。Windows/macOS 没有获授权实机且本原型只实现 Linux，均 **Blocked**；交叉编译不作运行证据。真实不支持原语的文件系统未测，c 仅使用手册许可的故障注入；成功硬链回退在本机诊断没有触发（a/b EINVAL=0），不冒充已覆盖。未执行 cargo-deny/许可完整审计（系统/sysroot 未核实许可明记 UNKNOWN），不签 B5，不变更宿主或 Phase 1 门。
