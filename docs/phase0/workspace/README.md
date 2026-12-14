<!-- SPDX-License-Identifier: MIT OR Apache-2.0 -->
# Phase 0 独立公共工作区

本目录仅容纳公共收据/运行器、隔离 Cargo workspace、无依赖 `p0-smoke` 及前端占位；不是 Phase 1 或产品实现。Tauri 将来使用独立 manifest，不加入纯 Rust workspace，缺 GTK 不阻断纯 Rust 探针。

## 当前安全状态和归属

- 历史 `safeToRun=false`、未完成修复交接和原始失败日志均保留。本轮任务提供的独立 `--safety-only` 结果是真实 **Fail / exit20**：`docs/phase0/results/20261212T220400370802Z-P0-SETUP-safety-4b621d6c889b/`；原始 CLI 日志显示缺失 `run_command` 导致 NameError/AttributeError。不能把未触达的取消/注入用例认定为通过。
- 本轮补公开接口及锁内初始化/拒绝收据、当前源码加载与进程身份边界；只做维护员语法/小诊断。此前 `safeToTest=true` 仅允许已读候选的有界独立测试，不是对新源码的批准；本轮没有重跑完整安全集、gate、Rust smoke 或 TS typecheck。
- `tools/`、公共配置与本文由公共维护员负责。`checks/` 属独立复核员；不得修改 `P0-SETUP.py`、其候选/批准指纹或绕过保险闸。新增 runtime/helper 必须一并独立复核；源码变化不会自动解闸。
- 本轮修复收据：`docs/phase0/results/20261212T220556639449Z-public-api-repair-e5a04070230c/`。独立验收的配置拒绝 worker 判据冲突按任务反馈保留，交其作者处理，不通过改变公共退出语义迁就测试。
- 不读写 `docs/specs/`、不改 Oracle 或旧仓，不提交/暂存/推送/换分支；不改系统包、信任库、桌面会话或全局 shell。全部专项仍未签收。

## 最小调用协议（批准后才能执行）

所有路径指向 `/home/gy_ubuntu/QT_Code_gy/GridYard-Next`（下称 root）。从新仓或 workspace 调用，Python 使用 `-I`。不要从下载/解包目录运行解释器；下载视作不可信数据。

```text
/usr/bin/python3 -I <workspace>/tools/run_gate.py --root <root> --item <P0-SETUP|P0-M1|P0-M2|P0-M3a|P0-M3b|P0-B5|P0-B1|P0-B4> --attempt <1..3>
/usr/bin/python3 -I <workspace>/tools/with_env.py --root <root> --label <label> --timeout <seconds> [--cwd <root内目录>] [--parent <results内目录>] -- <绝对命令路径> <原始参数...>
```

- gate 委托 `checks/<item>.py --root <root> --output-dir <本次目录>`；缺源码是错误，不是假缺环境。check 写 `result.json`，或最后非空 stdout 行给 JSON：`item,state,platform,metrics,evidencePaths,notCovered`。
- **P0-SETUP 独立安全集/完整验收是调度例外**：按任务反馈中的既有裁决，由工作流直接调用独立脚本，不能在持锁的公共 gate 内执行需要竞争同一锁的整套验收。检查必须自行报告错误，不释放祖先锁、不跳互斥用例；本维护员本轮不执行该脚本。公共 gate 的固定协议仍保留，不能把 loader/runtime 探针当 gate 端到端通过。
- wrapper 最后输出紧凑 JSON。gate 退出码：0=Pass、10=Blocked、20=Fail、30=Pivot。未知退出/协议/清理错误为 Fail，不按 stderr 猜 Blocked。Pivot 仅限手册 Linux 硬阈值，不是缺依赖；不自动放行 Phase 1。
- `receipt.run_command(root=..., argv=[...], cwd=..., label=..., timeout=..., env=..., parent=..., sensitive_values=(...))` 是独立 check 的逐命令接口。公开入口先进入共享 scope，再构造环境；`env=None` 使用允许列表，显式 env 也必须通过同一策略。可设置隔离树内独立 `CARGO_TARGET_DIR`、`CARGO_NET_OFFLINE`。
- with_env/receipt CLI：串行槽忙10、超时124、中断128+信号（SIGINT=130、SIGTERM=143）、启动/采集/清理错误125；正常完成保留子命令退出码。原始 `exitCode`、signal、timeout/interrupted 与 adopted wait status 分开保存，不能把125改成0来迁就拒绝类验收。
- check 默认工作预算7200秒；取消后另有有界分层宽限。wrapper 不更新 STATUS，不替 check 证明平台或量化指标。

## 日志和来源

每次新建 `docs/phase0/results/<UTC时间>-<label>-<uuid>/`，从不覆盖旧收据；新收据目录0700、文件0600。

- `command.json` 在执行真实命令之前 fsync，记录原始 argv/cwd、已验证允许的环境、起始时间和超时。锁忙/初始化/策略拒绝也保存四件收据，`exitCode=null`、`launchError` 给原因，绝不生成假子命令退出码；未验证环境只记变量名，不记被拒绝值。
- `provenance.json` 记录工具绝对/解析路径、工具/配置及公共源码 SHA、Cargo 来源；它是取证，不是独立批准。`launch.json` 记录实际 helper argv、原始 exec argv、cwd、pass_fds 和是否新建会话。
- `stdout.log`、`stderr.log` 二进制全量采集，不只保留 tail。`exit.json` 保存实际退出、时间、时长、信号、被收养进程的 wait 状态及采集/清理错误。直属 Popen 由本层 wait；已由其自有父进程回收的普通后代不会凭空编造 wait status。嵌套公共调用各有收据。
- 锁与信号处理保持到 exit.json fsync 后才释放。gate 另存 invocation、gate JSON、wrapper exit/stdout/stderr。敏感 argv 或非法输入的早期拒绝、磁盘不可写、外部 SIGKILL/掉电不能保证收据齐全，必须报告缺口，绝不把缺收据解释为 Pass。
- PIN/token/私钥禁止放 argv 或打印；使用 `target/phase0/` 内0700目录与0600私有文件。显式 `sensitive_values` 和继承代理URL/凭据在内存跨块脱敏；不提供通用秘密发现保证。代理值、会话授权路径/总线值不入环境日志，不用 env/debug 输出泄漏其它秘密。
- 公共 loader 直接编译当前 `.py`，共享模块实例，不读/不改/不删除既有 pyc；需修改源码后启动新进程，不在运行中热替换。工作流仍须独立核对本次候选指纹。

## 环境、工具与 Cargo 来源

- 只继承显示/桌面/IME必要变量和现有代理变量；后者原样传递、只记变量名，不改代理/网络/信任库。Rust/Cargo flags/wrapper/source/config、NODE_OPTIONS/NODE_PATH、loader、shell/Python注入及原始PATH不继承；显式 env 增加未批准变量就拒绝。
- HOME、CARGO_HOME、RUSTUP_HOME、target、npm/Node/XDG缓存、TMP 均在 `target/phase0/`。只创建/收紧自有无符号链接隔离目录权限；不写用户原 Rustup/Cargo cache。当前不自动复用用户缓存；若后续复用，须另做只读完整闭包调查，不把缓存当可写 home 或隐式配置来源。
- PATH 只列登记 Rust、Node、隔离工具/TS bin 及 `/usr/bin:/bin:/usr/sbin:/sbin`。`tool-paths.json` 登记位置；`tool-pins.json` 是维护员观察的解析路径/SHA，不是验收指纹。工具位置/字节或 TypeScript 来源锁变化即拒绝，不自动学习新值。
- Rust/Cargo 已有绝对路径在 `/home/gy_ubuntu/.rustup/toolchains/stable-x86_64-unknown-linux-gnu/bin/`；Node/npm 在 `/home/gy_ubuntu/.nvm/versions/node/v22.18.0/bin/`；Python `/usr/bin/python3`；TypeScript 在 `target/phase0/tool-installs/typescript/`。已有工具只读使用，不重装。
- Cargo 检查实际 cwd 向上的 `.cargo/config`/`config.toml` 和隔离 CARGO_HOME，只批准 workspace `.cargo/config.toml` 精确 build/term 结构。其它祖先配置存在即拒绝，仓外不读正文。禁止调用方 cargo --config/--registry 改源；默认官方 crates.io，无 source replacement。npm 保留官方registry及关闭audit/fund/update的策略；Git不读系统/用户全局配置。
- npm user/global分别固定为 `target/phase0/npm-config/user.npmrc` 与 `global.npmrc`，不共用 `/dev/null`。公共串行槽内创建自有0700目录和两份不同真实路径/不同inode、单硬链的自有0600空常规文件；无符号链接，既有非空/权限或归属不符即拒绝，不清空、覆写或收紧他人文件。环境验证核对固定路径及空内容，不允许调用方替换路径或增加环境变量，不读取宿主npm配置、不改全局shell/npm。此次仅原收据入口 `npm --version` 小诊断由exit1转exit0（10.9.3）；修改后候选仍须独立复核，不能以此签收完整setup、安全集或B5。
- 这不是恶意代码沙箱：获准 check、依赖 build.rs 仍可执行代码，必须审查及锁定来源；禁止用 shell包装或自改配置绕协议。公共 Python 必须由可信解释器在干净 loader 环境启动；事后环境过滤不能撤销解释器启动前的 LD_PRELOAD。
- cargo-deny 尚不可用，Rustfmt/Clippy在已查位置未发现；不重复已裁停止的网络安装。它们不是无依赖 smoke 的必需项，但版本或安装元数据也不替代 B5 的真实许可扫描。

## 共享串行锁与进程生命周期（Linux）

- with_env、receipt直接调用、gate进入同一 `runtime.scope`，最外层持有 `target/phase0/serial.lock` 非阻塞 flock；忙则不运行，不终止他人，不初始化共享缓存。`P0_SERIAL_FD` 不是授权布尔值。
- 必须专用主线程、无既有子进程。嵌套继承同一 open-file-description，检查文件inode/用户、`/proc/locks` 内核owner、owner启动时间、真实祖先和session/进程组；另开同一路径不能重入。最多4层真实OS父子深度，超限拒绝。同进程共享 scope，但忙时或非主线程不可重入启动第二命令。
- 仅最外层命令 `start_new_session`。`exec_child.py` ready/release屏障先登记session再exec原始argv，避免短命令归属竞态。
- 每层专用运行器设置自身 subreaper，排空后恢复；只沿自身 `/proc/<pid>/task/*/children` 链走查，复核当前父子关系和parent starttime，包含自行setsid的后代；不用进程名或系统扫描。发送信号用pidfd/starttime绑定身份。直属 Popen 显式wait，被收养后代记录wait状态，不静默drop。
- timeout、SIGTERM、SIGINT/KeyboardInterrupt取消；内层向仍活着的真实祖先转发，同时向自有树传TERM。外层留各层写exit时间；取消后不启动新命令。Linux /proc、pidfd、subreaper不可用就拒绝，不假称跨平台已验证。
- depth4..0宽限为3/9/15/21/30秒；到期只强杀仍属本树的PID，再有界wait/收养汇合及采集收尾。正常命令退出仍有后代也取消/回收并报错，不允许后台继续；无法汇合或管道不结束必须记录错误，不能Pass。
- 外部 SIGKILL、掉电、不可中断内核I/O及同用户恶意篡改不在保证范围。嵌套超时、TERM/INT/真正KeyboardInterrupt、零遗留/逐层收据、伪造FD、互斥和嵌套无死锁，均须在当前最终源码上由独立工作流重测；本轮小诊断不能替代。

## 负载目录、预算与阶段门

- 大文件、target、工具下载缓存、证书/短期密钥仅放 `target/phase0/`，不入仓。每份下载/解包独立新空目录，脚本留tools；Python读取外来内容用 `-I`。
- `disk_budget.py` 仅按显式参数量空间，不生成负载、不签收；payload不得低于3,000,000,000字节。历史4份3GiB+2份1.5GiB+10GiB构建+5GiB储备需30GiB只是当时预算；专项运行前按真实生命周期、压缩产物及残留重算峰值，不缩负载凑Pass。
- 默认回环；LAN只绑定本机已知地址，不扫描/连未知对端。依赖下载不授权上传仓库、遥测或公网业务控制面。
- P0-SETUP只证明最小工具链，不代表M1/M2/M3/B5/B1/B4。未测平台诚实NotRun/Blocked，缺依赖不是Pivot，编译不替代运行或真实浏览器。Phase0全部签收和用户明确批准前，specs与Phase1继续锁定。
