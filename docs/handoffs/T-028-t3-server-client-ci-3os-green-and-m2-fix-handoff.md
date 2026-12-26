# T-028 执行单 #13 交接

2026-12-26 · [已归档任务卡](../tasks/archive/T-028-t3-server-client-ci-3os-green-and-m2-fix.md) · Linux x86_64

**Pass（Linux 本地，待总控验收）**。根仓 622/622、桌面 24/24、前端 174/174、独立原型 1/1。视觉与代码终审均为 0B / 0M。服务端、.deb、内嵌资源和隔离冒烟通过。远端三端 CI 尚未复跑，Windows 源码修复待实机验证。

## 1. 基线与授权

起点为干净的 `main`，HEAD、main 和本地 origin/main 均为 `7f17108215a9ee853eccf078b5495143d34e1fc3`。执行 `git switch -c feat/t028-t3-server-client-ci-3os-green-and-m2-fix main`，exit 0。未提交、推送、合并或变基，工作树含新文件，验收需同时检查未跟踪项。下文 D 指本地忽略目录 `target/p1-meta/t028`。主控、Rust 与 CI/M2 同时最多三席，CI/M2 交还写域后启用独立 UI 席。仅视觉评审席读截图。

用户在会话中批准扩展原型白名单至 `docs/phase0/workspace/prototypes/m2-fs-atomic/src/{main,digest}.rs`，仅允许 rustfmt 和 digest 的两处等价 as_chunks 改写，要求复跑完整门禁。理由见 D/impl-ci/before-fmt.log（exit 1）与 before-clippy.log（exit 101）。不改任务卡、任何依赖文件、旧夹具、Oracle 或错误码，不降低门禁。

## 2. 决策和四项落地收据

主控先登记 [DEC-029](../decisions/DECISION-REGISTER.md) v2.6 和 DEC-017 接线解锁，再将 [README、01、03、04](../specs/README.md) 冻结为 v1.5。02 仍为 v1.1，沿用 53 码。

1. **Windows CI 源码修复**。针对 Run #24/#25/#26 的 `crates/gridyard-web-portal/src/tls_cert.rs:209`，显式调用 `recursive(false)`，所有目标都需要可变 builder，保持只创建末级目录的行为。非 Unix 测试核对 mode_of 无 POSIX 位的约定。全仓静态清扫修复 1 处 `unused_mut`，未见其他同类阻断。`storage/util.rs:76` 已调用 `recursive(true)`，`fs-atomic/tests/publish.rs:618` 受 Unix 条件保护。见 `D/impl-ci/cfg-{pre,after}.txt` 与 `targets.log`。仅安装 Linux 目标。
2. **Windows P0-M2**。仅在独立原型 fs-atomic 内隔离 GetFileInformationByHandle，校验 C 结构大小及链接数字段偏移，File 持有调用期间的句柄。Unix 读取 nlink 并检查转换。两处产物检查继续要求普通文件且只有一个硬链接。Windows 比较规范路径时统一 verbatim 前缀。保留 100/100/200 轮、外部写进程和不支持文件系统的拒绝断言。Windows 入口更新为待实机 windows.json。
3. **Linux 打包与矩阵**。构建和 dry-run 使用同一命令数组，显式追加 `--features tauri/custom-protocol`。两份工作流已有 ubuntu-24.04、windows-latest、macos-latest 三端，保留原配置。D/impl-ci/workflows.log、dry-run.log 均 exit 0。
4. **T3 TCP 接线**。默认关闭。仅显式内网或回环 IP 与端口，禁 DNS。目录签名提供持有证明，纯 TCP 目录通道本身不加密，分区口令仅限可信内网，切勿复用其他服务的密码。对端文件与聊天另走端到端 TLS。

## 3. 过程与恢复

- 原型工作目录为 `docs/phase0/workspace/prototypes/m2-fs-atomic`。D/impl-ci/commands.tsv 逐条列出命令、目录和退出码，对应同名 .log。第一批允许文件格式化后，整原型 fmt 与 clippy 剩余阻断为上述新增授权两文件。首次 full 的工作目录不符合原型限定，另一次 diagnostic 受沙箱 EPERM 限制，均 exit 20。改为 target/phase0 直属新目录，full-final exit 0，报告 D/impl-ci/linux.json。仅 Linux 结果。
- 扩权后两文件仅 rustfmt 与两个固定宽度切片循环改用 `as_chunks::<64>().0`、`as_chunks::<4>().0.iter()`。D/impl-ci/approved-{rustfmt,fmt,clippy,test,build,full}.log 均 exit 0，单测 1/1。Linux 完整重跑 `full --work-dir <仓根>/target/phase0/t028-m2-ci-full-approved --report <仓根>/target/p1-meta/t028/impl-ci/linux-approved.json`，M2a/b 各 100 轮，M2c 200 次，1800 个抢建产物，Linux Pass，三端 Blocked。未改原型清单或锁文件。
- Rust 初次 server/storage 回环测试因沙箱 EPERM 退出 101，移到沙箱外重跑 exit 0。首次测试 Clippy 因提取共享测试辅助函数后的未用导入等退出 101，已修。D/impl-rust/{server-storage,server-storage-retry,tests-clippy,tests-clippy2,last-clippy}.log。离线锁定执行 `cargo test --offline --locked -p gridyard-core --test t028_t3_server_relay -p gridyard-server --test server_e2e -p gridyard-storage --test preferences_backup`，2/2、10/10、4/4，exit 0，D/impl-rust/e2e-2.log。日志脱敏、宿主 IPC 边界定向各 1/1，exit 0，redaction.log、desktop-bridge.log。后续移除新增测试的 unwrap，复跑以全集为准。
- 前端单测在沙箱内只汇总到测试文件，另以 `node --experimental-test-isolation=none --test` 加相同文件列表统计具体用例。D/impl-ui/commands.tsv 记录预检命令和退出码。预演与正式复拍分开计数。

## 4. T3 验证方法与局限

- 服务端仍返回原双角色票据对，按分区和目标保存最近 8 条接收邀请。签名、分区口令、限流校验通过才原子取走，票据或租约到期、节点注销时清理。目录候选只作发现线索，不能写信任记录。无有效可展示地址的旧目录项不伪造端口。
- 组合命令在 SQLite 单事务写入三个公开设置，封闭键增至 17 个，导出仍为 6 个。禁止通过单键命令绕过整组校验。重启恢复配置，不恢复口令。命令 Debug 仅含类别，状态和错误无口令。IPC 复用桌面统一桥，Rust / Zod 通过增量夹具核对 38 个命令和 47 个事件。
- `t028_t3_server_relay` 从独立空目录启动实际 RelayServer 示例进程，强制 PoP、分区口令经 stdin 临时注入。两个真实 CoreRuntime 模拟 AP 隔离。初版清空直连候选，复审版使用非空、接受后立即断开的回环端点，让实际直连失败。先拒绝错误口令，再验证双方发现、首次 SAS、断线后自动 T3 建链、双方 PeerSaved、接收字节 SHA-256 一致。默认拒聊，单方等待，双方显式同意后消息送达，再断开并检查新代次恢复禁聊。重启要求重新填写口令。停机检查目录注册、分区、活动和待配对中继、存活连接都为零。
- 回环观察器在服务端双向入口检查跨读取边界的测试文件名、正文和聊天标记，未观察到这些明文。服务端工作目录保持空，测试根目录无该随机口令。此证据仅涵盖本次传输标记、临时目录和可观察计数。控制面 TCP 口令不在文件密文承诺内。

## 5. 串行门禁与各轮审查

- 环境为 Linux x86_64，`CARGO_HOME=$PWD/target/phase0/cargo-home`，PATH 前置 rustup stable 和 target/phase0/tools/bin，离线构建。桌面使用 target/p1-tauri。三轮门禁均串行执行，D/gates.sh 留有精确参数，各次 `D/<轮次>/commands.tsv` 及同名 .log 可复核目录、实际命令、退出码和耗时。沙箱无法创建测试套接字，实测使用沙箱外本机回环。
- `bash "$D/gates.sh" gates-1 all` exit 0，35/35，根仓 622/622、桌面 24/24、前端 171/171、原型 1/1。D/hygiene-2 红线检查及 diff --check exit 0。执行 `bash "$D/gates.sh" shots-1 capture` exit 0，D/shots-1/after 21 张，模拟桌面 IPC、回环门户服务。
- Final-Code-Auditor 第一轮 **0B / 1M / 1m**。目录地址虽未由发现处理直接写库，仍可经 UI 的目标参数回流到已配对地址缓存并用于存在性探测。另有过期候选留在附近列表。两项发回原写入席修复，不能以第一轮测试绿灯替代复审。
- Final-Visual-Judge 第一轮逐图评审桌面 18 张 **0B / 0M / 3m**，门户 3 张 **0B / 0M / 2m**。桌面需区分服务地址与同学地址、混合发现来源、禁聊时发送文件的操作顺序。门户未核验文案间隔符和锁定/错配时禁用按钮下沿超首屏均为存量观察，风险提示和恢复指引可见。门户属于禁改范围，未改门户或弱化自动检查。

### 第一轮整改

删除从命令目标记录候选地址的 `record_target_hint` 与 `known_target_hints`。在连接结果回填时仅采用真实出站 T0 获胜套接字的认证地址，入站临时端口、失败候选、T3 与断开事件均不得替换已有直连端点。用不可达非空目标验证先失败、后经 T3 配对传文件时无缓存地址，再建立一次真实 T0，验证后续 T3 聊天、断连和重启保留真实 T0 地址与名称。D/impl-rust/cache-regression.log，`cargo test --offline --locked -p gridyard-core --test t028_t3_server_relay --test t019_wave1` 6/6，exit 0。D/impl-rust/cache-final-clippy.log，Core 和 Net 全目标 Clippy exit 0。

桌面用独立临时字段保存目录候选，仅显式配对可取用。每 3 秒刷新目录，展示层 7 秒未刷新即撤下临时线索，换区、停用及出错立即清理，保留独立来源及在途配对。实际准入由 Rust 和服务端裁决。设置说明地址与分区名来源，附近列表逐项区分发现来源，禁聊时先显示发送文件。更新 [DESIGN §6](../design/DESIGN.md) 3 条。D/impl-ui/{check4,build5,tests6,capture3}.log，exit 0，173/173、预演 21 张。D/hygiene-3 含此次送审代码 SHA-256。

### 第二轮复核

`bash "$D/gates.sh" gates-2 all`、`bash "$D/gates.sh" shots-2 capture` 均 exit 0。35/35，根仓 622/622、桌面 24/24、前端 173/173、原型 1/1。D/recheck.log、D/gates-2/commands.tsv、D/shots-2/{capture.log,after/}。独立读图 21 张，桌面 0B/0M/0m，门户 0B/0M/2m。源码实际使用 DEC-019 的「加密·未核验」，两侧无空格，未命中 G2 禁止的带空格装饰分隔符，保留评审计数及观察。独立代码复审 0B/0M/1m，原重大和过期问题闭环，新增一项为关闭自动刷新时可能无法及时取得目录首次配对后的已信名称。

### 第三轮门禁与送审版本

第二轮的名称问题已修正。桌面收到 `pairing_completed` 时单独请求一次 `list_known_peers` 读取已核实名称，无需开启在线状态自动刷新，也不阻塞中继事件。`D/impl-ui/{check5,build6,tests7,tests8}.log` 均为 exit 0。回归用例见 `D/gates-3/ui-detail.log` 第 101 项。

沿用前一会话 `D/closeout.log` 中的第三轮结果，未重跑或复拍。用 `git diff --name-only HEAD` 和 `git ls-files --others --exclude-standard` 核对文件集合，再比对 `D/hygiene-4/redlines.log`，打包前 51 个修改文件与 8 个新文件的 SHA-256 全部一致。核对结果见 `D/release/preflight.log`。

| 既有日志目录 | 退出码 | 验收结果 |
|---|---|---|
| `D/hygiene-4` | 4/4 为 0 | 分支基线、白名单、暂存区、`git diff --check` 通过。唯一新增的 `unsafe` 调用在独立原型的 `fs-atomic` 内。 |
| `D/gates-3` | 35/35 为 0 | 根 7 crate 622/622，桌面 24/24，原型 1/1，前端 174/174。类型检查、格式、Clippy、3 组特性、生产特性编译、根依赖树零 GUI、单一 `zbus v5.19.0`、根与桌面 `licenses ok`。 |
| `D/gates-3/root-test.log` | 0，计入根仓 | `t028_t3_server_relay` 2/2，含夹具及完整发现、SAS、T3 文件、聊天授权与注销。独立 `server_e2e` 10/10，含邀请上限、隔离、消费一次及清理。 |
| `D/gates-3/{workflows,baseline,sbom-self,tokens,views}.log` | 均为 0 | CI/Release 两份矩阵静态校验、P0-SETUP 6/6 指纹、SBOM 自测 7/7、设计 Token 同步。会话、群发、文件、手机、设置依次 509 / 500 / 551 / 374 / 151 行。 |
| `D/shots-3` | 1/1 为 0 | `python3 -IB "$D/capture.py"` 记录 56 条桌面 DOM 检查通过，另有门户检查。图像在 `D/after/`，桌面 IPC 与门户异常响应为模拟场景。 |

## 6. 离线验收命令索引

以仓库为工作目录。rustc / cargo 1.100.1、cargo-deny 0.22.3、Node 22.18.0、Linux 6.14.0-36-generic。命令各自 stdout/stderr 写在同轮目录下的 `<标签>.log`。下表与各轮 commands.tsv 配套，所有常规验收项要求退出 0。

| 目标 | 执行命令 | 日志标签 |
|---|---|---|
| apps/web-ui | `node scripts/typecheck.mjs`，`node scripts/build.mjs --check-portal`，`node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs`，再加 `--experimental-test-isolation=none` 同列表，逐一统计 5 个视图 | typecheck、check-portal、ui-tests、ui-detail、views |
| 根 7 crate | `cargo fmt --all -- --check`，`cargo clippy --workspace --all-targets --offline -- -D warnings`，`cargo clippy -p <包> --features <特性> --all-targets --offline -- -D warnings`（gridyard-fs-atomic、gridyard-net 用 audit-guard，gridyard-web-portal 用 test-util），`cargo test --workspace --offline` | root-fmt、root-clippy、fs-clippy、net-clippy、portal-clippy、root-test |
| 根依赖树 | `cargo tree --offline --locked -e normal`，检查无 tauri/wry/tao/webkit2gtk/gtk/electron；根和桌面各执行 `cargo-deny --offline --locked check licenses` | root-tree、root-no-gui、root-deny、desktop-deny |
| apps/desktop-tauri/src-tauri | `cargo fmt -- --check`，`cargo clippy --all-targets --offline -- -D warnings`，`cargo test --offline`，`cargo tree --offline --locked -i zbus`，`cargo check --offline --locked --features tauri/custom-protocol --all-targets` | desktop-fmt、desktop-clippy、desktop-test、desktop-tree、zbus-check、desktop-product |
| 独立 m2-fs-atomic | `cargo fmt --all -- --check`，`cargo clippy --all-targets --offline -- -D warnings`，`cargo test --offline` | m2-fmt、m2-clippy、m2-test |
| 脚本及基线 | 对 scripts/*.sh 逐个执行 bash -n，`bash scripts/package_linux.sh --dry-run`，yaml.safe_load 两份工作流并断言三端，`python3 -I scripts/render_brand_icons.py` 分别加 --check 与 --self-test，`python3 -I scripts/generate_sbom.py --self-test`，`python3 -I "$D/baseline.py"` 核对 P0-SETUP 六个 SHA-256（仅指纹），`python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --check` | scripts、dry-run、dry-check、workflows、icons-check、icons-self、sbom-self、baseline、tokens |

## 7. 独立终审与设计回执

**Final-Code-Auditor** 第三轮 **0B / 0M / 1m**。审查 `git diff HEAD`、未跟踪项、`git diff --check HEAD`、暂存区与四个分支引用，并逐件核对 SHA-256，命令均 exit 0。范围与 `D/hygiene-4/redlines.log` 一致，包含获批的两个原型文件。未发现新增生产 `unwrap`、`expect`、`panic`、越界 `unsafe`、依赖漂移、公网硬编码、DNS 解析或口令持久化、日志泄漏。两项 Windows 源码修复通过静态审查。

复核了信箱鉴权、限流、PoP、分区及 TTL，两端中继仍核对预期身份并走 RPK TLS、TrustGate 和 DEC-016A。退出时给 `unregister` 400 ms 预算，由 TaskOwner 汇合。前轮目录地址写回、线索过期及自动刷新关闭时的名称问题已整改，见 `D/gates-3/ui-detail.log` 第 101–104 项及 T3 实测。

**保留 1m**。[state.ts](../../apps/web-ui/desktop/state.ts) 第 1029–1042、1234–1260、1382–1394 行有一个边缘时序。若仅靠目录发现的设备在配对或待发期间线索过期，随后配对失败并断开，且目录未再发现它，「附近」可能留下不可配对的未命名行。此项来自静态审查，未实机复现，未见旧地址重拨或信任写入。本次仅收尾，未改动业务代码。

**Final-Visual-Judge** 独立逐图查看 `D/after/` 全部 21 张。主控与代码席只使用文字回执和日志。桌面两种尺寸各 9 张，覆盖空态、协调服关闭、已连接、报错、附近来源、禁聊、双方允许聊天、文件动作和 HTTP 确认，合计 **0B / 0M / 0m**。门户 PIN、锁定 60 秒及证书错配 3 张，**0B / 0M / 2m**。

门户保留两项既有轻微观察。「加密·未核验」的间隔号视觉上接近装饰分隔符，沿用 DEC-019 的无空格写法，G2 未命中。锁定和错配画面中禁用的「验证并连接」按钮下沿略超首屏，风险提示和恢复指引仍可见。门户属本单禁改区，未调整页面或检查规则。

### DESLOP_REVIEW 自检回执

- 视口截图核验：1280×800 [Pass] | 760×540 [Pass] | 门户 390×844 [Pass]
- 文案/术语（G1–G3、G9–G10、G14）Pass。零「安全」措辞，G2 允许 `/`。可辨认「同分区目录」「校内中继」和口令有效期，切换目的地时清空口令，连接后不回显。
- 视觉/Token/图标（G4–G6、G13）Pass。五入口 56 px 导航轨，设置与文件页无主填充按钮，每屏最多一个可用主按钮。布局和断点沿用 G5 的 px 例外。
- 层级/行为（G7–G8、G11–G12）Pass。常规完整指纹默认折叠，离线状态本身不禁用发送，未配对文件仅在对应配对确认后放行。明文确认层无二维码，焦点在弹窗内。G1–G14 硬拦截合计 0。
- 文件管理 B18 专项 Pass。列表扁平，窄窗操作换行，无法核验的条目禁用定位、转发与复制路径。平铺无覆盖发布依据 Rust 测试与 Linux M2 报告。
- 五类高危异常流按证据分层。身份不一致锁定与双指纹、离线状态与待发保留由 Rust / 前端回归及发送条件核对覆盖。不支持防覆盖的文件系统由故障测试和 M2c 的 200 次拒绝覆盖。中继禁聊、双方授权与断开复位有回环实测和桌面检查。门户锁定 60 秒、错配禁用及 HTTP 明文警示有模拟响应与截图。前三类未在本轮复拍完整桌面流程，真实断网重试耗时与 iOS 动态倒计时 NotRun。
- 回写 [DESIGN.md §6](../design/DESIGN.md) Anti-Patterns 新增 3 条，涉及服务地址说明、逐行区分来源、禁聊时优先发文件。

## 8. Linux 发行物与隔离冒烟

2026-12-26 在仓根串行执行，目标为 Linux x86_64 / amd64，沿用 §5 的离线环境。`D/release/commands.tsv` 逐条记录命令、退出码、耗时、工作目录及日志名。下列命令均 exit 0。

| 操作 | 实测结果 | 原始记录（相对 `D/release/`） |
|---|---|---|
| `bash scripts/build_server_release.sh` | 5 s。锁定依赖、离线 release，零编译警告，服务端 `ldd` 无缺失。 | `server.log` |
| `bash scripts/package_linux.sh` | 83 s。未跳过脚本自带的前端检查，174/174，门户字节一致。实际构建命令为 `cargo build --release --locked --features tauri/custom-protocol --offline`，零编译警告。SBOM 审查 157 个核心外部包、502 个桌面外部包及 10 个 npm 项，许可违规 0。 | `package.log`、`target/dist/linux/deb-report.json` |
| `python3 -I "$D/smoke.py"` | 宿主会话 D-Bus 与 X11。启动解包后的桌面程序，`activate.sock` 为 `0o600`，`ipc/` 为 `0o700`。二开 exit 0（32 ms），首进程存活。仅对测试首进程发 SIGTERM，exit 0（31 ms）。总耗时 1482 ms，残留进程 0，246 B 输出未命中泄密规则。 | `preflight.log`、`smoke.log` |
| `python3 -I "$D/artifacts.py" "$D/release"` | 校验 .deb 大小、摘要、解包二进制、4 档图标和 4 份合规文件。桌面 `ldd` 链接 127 项，缺失 0。 | `artifacts.log` |
| `node "$D/embedded.mjs"` | 在 release 二进制中定位并解压 Brotli 资源，JS、CSS 与本轮桌面产物逐字节一致。入口 HTML 引用、CSP、`configure_coord_server`、`coord_server_status_changed` 及原有中继、转发命令通过检查。 | `embedded.log` |
| `stat -c '%s %n'`、`sha256sum`、`sha256sum -c "$D/release/checksums.log"` | 下列四项复核一致。包内桌面二进制与本地 release 二进制摘要一致。 | `sizes.log`、`checksums.log`、`hash-check.log` |

冒烟前用 `busctl --user` 的 `GetId` 和 `xdpyinfo` 确认宿主机当前会话可用。`DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus`，`DISPLAY=:0`，使用会话的 X11 授权文件。`dpkg-deb -x` 解到独立的 `/tmp/gy28-*`，HOME、TMPDIR、XDG 各目录、GY_APP_DATA_DIR、GY_RECEIVE_DIR 均在其中。端口临时分配，`GY_LAN_ADDRS=127.0.0.1`，仅检查测试进程和进程组。退出后临时目录已清理，保留脱敏统计。未操作用户已有实例。

| 路径 | 字节 | SHA-256 |
|---|---:|---|
| `target/dist/linux/gridyard-server` | 4,466,768 | `9396939c71480b8ef767997cfbce292e29abc845a62a6de75f460222c82a6b9a` |
| `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb` | 8,757,304 | `703bebeef9e05d0a0c2f3359f2518a56797f0a4f650904a66328762b349b43e6` |
| `target/dist/linux/sbom.json` | 128,700 | `65f8a6cd7450a311b882608487c16828ebf97bca57d0a1988e617c4ef1bcc49b` |
| `target/p1-tauri/release/gridyard-desktop-tauri` | 37,748,328 | `3593796273dfb556edba2d86f1d836fb8f4bfa552837d4aecd6e31d8a0a4ca89` |

## 9. 交还与未覆盖项

- **Pass** 适用于本单 Linux 本地验收。双轨终审均为 0B / 0M，保留 §7 的三个轻微观察。当前特性分支交还总控，未提交、推送、合并、变基或切换分支。
- **NotRun** 本分支远端三端 Actions、Windows 和 macOS 编译与实机运行、Windows `kernel32` 路径、`dpkg -i`、真实桌面全流程与 iOS Safari。既有 Run #24/#25/#26 仅描述修复前状态。
- **Blocked** 缺少 Windows P0-B2 / P0-M2 实机 `windows.json`、macOS P0-B3 / P0-M2 报告、校园 P0-A 实网条件及 iOS P0-B4 余项。Linux P0-B1 余项不在本轮复验范围。T-017 轨道 A 继续处理实机与实网，macOS 归 1.x。
- **范围外** T1 DCUtR、quinn、mdns-sd、keyring、spake2、门户下载 B17。沿用 T-028 的保护边界，STATUS 仅更新顶部和 §1.3–§1.5，§1.1–§1.2 保留已合入基线。交接后用 `python3 -I "$D/check.py"` 与 `git diff --check HEAD` 复核，见 `D/release/{redlines,diff-check}.log`。
