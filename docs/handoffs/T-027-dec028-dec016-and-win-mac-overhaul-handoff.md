# T-027 执行单 #12 交接记录

2026-12-26 · [只读派单](../tasks/active/T-027-dec028-dec016-and-win-mac-overhaul.md) · **本轮 Linux 离线验收 Pass，候选工作树待总控验收。** 外部实机门禁保持原状态。

## 1. 分支与协作

- 起点为干净 `main` 的 `50f8d98431b6e536e270134fbd04b686ea11420f`。从该点切出 `feat/t027-dec028-dec016-and-win-mac-overhaul`，保留全部工作树变更及新增文件，暂存区为空。未提交、推送、合并、变基，也未切回或改写基线分支。
- 主控先登记 v2.5 并冻结 v1.4。Worker-Rust 独占四个 Rust crate 与桌面宿主源码，Worker-Desktop-UI 独占桌面、共享 schema 与前端测试。主控先承接跨平台重构，UI 席交还后将跨平台写域移交 Worker-CrossPlatform 复核及补齐打包参数。该席只读 Rust，发现的套接字问题由 Worker-Rust 在独占范围内修复。任一时刻总计最多 3 席。全量门禁由主控串行执行，双轨终审两席并行只读。仅视觉席读截图。
- 本文日志前缀 `D=target/p1-meta/t027`，相对仓库根目录。命令收据及原始日志留在本机忽略目录。环境为 Linux x86_64 6.14.0-36-generic、rustc/cargo 1.100.1、cargo-deny 0.22.3、Node 22.18.0，详见 `D/gates-4/tools.log`。在根目录设置 `CARGO_HOME="$PWD/target/phase0/cargo-home"`、`CARGO_NET_OFFLINE=true`、`GY_OFFLINE=1`，PATH 前置 rustup stable 和 `target/phase0/tools/bin`。桌面工作区另设 `CARGO_TARGET_DIR=<仓根>/target/p1-tauri`。

## 2. 四项决策与验收证据

[决策登记](../decisions/DECISION-REGISTER.md) v2.5 和 [方案 A 签批](../design/dec-drafts/DEC-016-ga-relay-chat-prep.md) 已同步。[规格](../specs/README.md) README、01、03、04 均为 `FROZEN (v1.4, 2026-12-26)`。02 保持 v1.1，沿用 53 码。四份已有 Core 夹具和协议夹具保持原字节。只加 `core_dtos.v1_4_t027.json`，Rust 与 Zod 对齐 37 个命令标签、46 个事件标签，含错误形状、额外字段及非法代次反例。

| 决策 | 实际行为与验证 |
|---|---|
| DEC-016 A | 会话握手双方初始 Forbid。先协商已有 Hello 位 CAPS_RELAY_CHAT，再在受信、已完成握手的当前连接上用有序 Control 流的 SessionAccept 同步意愿。混合新旧端的能力值 7/3 仍可传文件，双方拒绝开聊。Core 按连接代次和授权版本丢弃迟到更新，Node 和 Session 发送前重查。关闭立即暂停，断连丢弃授权，保留草稿，不自动发送。三节点回环覆盖单向 ChatRelayForbidden、双方放行及送达、任一端关、重连复位、旧代拒绝、双方同时开启及确认在途时撤销。测试对盲转字节检查未见测试正文，授权状态不写库。|
| DEC-020 | 先规范化现存数据目录，统一斜杠、大小写、末尾分隔符及 verbatim 盘符、UNC 表示。复用仓内 SHA-256 实现，取前 8 字节的小写 hex。互斥量与管道共用后缀。同目录互斥、异目录并行、跨进程拒绝和释放后重开由 Linux 锁实测及 Windows 纯函数用例覆盖。|
| DEC-028a | 两个纯宿主 IPC 都只收记录键。重查当前接收根、会话方向 recv 或 web_recv、PeerSaved 和 saved。阻塞池内核对根与文件规范路径、组件前缀、存在性和普通文件，拒绝符号链接置换、越界、移动、发送方向及未完成记录。复用 HostCommandError 六码，返回一条路径给待发队列或立即复制。UI 过期请求不触发复制，WebKit 在点击时预订剪贴板操作，核验成功后才提供文本。剪贴板失败可见，失效行禁用。未扩大 capability。核对的是操作时的路径和文件类型。文件装入队列后可能发生外部修改，实际发送沿用 Rust 发送端的文件检查。|
| DEC-028b | 保留无批号调用。带批号时逐设备报告真实传输 ID 或既有码。重试复用批号与源文件，只向明确未启动目标发起。已启动的会话只回放原结果。触发双击、回执与命令应答逆序、失败及超时均有回归。无可靠回执时保留未知态，避免误重发。批号不进协议。为限制内存，单进程最多保留 4096 个批号，满时拒新并保留旧回执，进程重启后不保留账本。|

未读数由同一份逐设备计数驱动会话行和导航。实时事件到达即更新，最近会话快照到达后用权威值校正。窄窗和标准窗都复验了两条未读到达及快照覆盖，快照前后导航均为 2，两行各为 1。查询失败先发降级告警再发空页，不用占位空页清零，截断快照只校正本页。

## 3. Win/macOS 就绪审计

在本分支运行 `git show platform/windows:WINDOWS-START-HERE.md`、`git show platform/windows:scripts/setup_windows.ps1`、`git show platform/macos:MACOS-START-HERE.md`、`git show platform/macos:scripts/setup_macos.sh`，均 exit 0。原始输入、两分支指纹与 SHA-256 在 `D/source/`。Windows 为 `9115150`，macOS 为 `ed5c54f`。连同未跟踪的新测试在内，索引 23 个 Rust 文件的 114 行相关条件编译引用，并审阅对应分支及其平台模块，索引见 `D/source/cfg-final.txt`。下表是代码和可移植逻辑审计，Windows/macOS 原生编译、系统调用和界面效果均待实机。

| 入口 | 结论及待验项 |
|---|---|
| Windows `platform/windows.rs` 发布 | 保留 MoveFileExW(...,0)、仅共享冲突有界退避、碰撞避让及不支持文件系统拒绝。P0-M2 的外部争抢和真实文件系统待验。|
| Windows 锁与管道 | 修复 ① 以 CreateMutexW(FALSE) 对象存续判重，避免跨线程 ReleaseMutex，沿原 FFI 点关闭句柄。② 管道双端由同一目录后缀派生并保留用户隔离，拒绝远端客户端。待在两个配置目录实测二开唤回和并发存储。|
| Windows `dto.rs`、`ipc.rs`、opener | 修复 ③ 允许规范 VerbatimUNC，拒绝设备路径。保留短路径去 verbatim、长路径保留及只在文件管理器定位。Windows 路径专用用例待该目标执行。|
| `host.rs` 地址选择 | 修复 ④ 中文 Windows ipconfig 的 CP936 默认网关标签在有损解码时丢失。Linux 上用原始字节及 UTF-8 样例验证排序。macOS ifconfig 回归覆盖过滤广播和非局域网地址。|
| macOS `tray.rs`、通知 | 修复 ⑤ 托盘按字形亮度提取带抗锯齿的透明度模板，调用 icon_templated。纯像素测试和通知隐私矩阵通过，通知中心和系统菜单栏待实测。|
| macOS `platform/macos.rs` | 核查 renamex_np(RENAME_EXCL)、不支持时 link + unlink、文件和目录同步及 F_FULLFSYNC。实际卷耐久边界与双架构 P0-M2 待验。|
| 主窗口、外观与系统集成 | Windows 默认 balanced，macOS 默认 glass，可切 solid，Linux 禁 DMABUF 时维持 solid。WebView2、WKWebView、IME、拖入、Finder/Explorer、单实例和本地网络权限列入切机步骤。|
| macOS 单实例测试 | 修复 ⑥ 常见的 49 字节临时目录前缀令测试路径超过 Darwin 套接字长度限制。Linux 等长前缀复现旧测试失败，短目录名改用进程号和递增序号，最长 88 B，保留权限、唤起、拒绝符号链接与清理断言。未变更生产目录策略。|
| 其余 cfg | 复核 fs-atomic 平台选择、随机数和测试分支，net 身份文件、续传元数据与清单，storage 信任库和目录权限、Core 规范路径及原型平台分支。未改原型、Oracle 或发布目标。|

### 打包与切机

- [Windows 启动单](../../WINDOWS-START-HERE.md) 和 [macOS 启动单](../../MACOS-START-HERE.md) 分开先决检查、显式工具安装、测试、出包与人工验收。各有校验、隔离原型、现场记录去向、脱敏反馈模板。两套 setup 设置 `CARGO_NET_OFFLINE=false`，使用隔离 Python，查根仓零 GUI、三个 Tauri 插件、三组 feature 和双工作区。PowerShell 使用 ASCII/CRLF、UTF-8 无 BOM 清单，枚举 `*.test.mjs` 后传参，检查外部程序退出码，恢复工作目录和环境变量。检查 WebView2、VS C++、WiX/NSIS，正式 Release 必须得到新的 NSIS、MSI 和便携包。
- macOS 检查 CLT/SDK、hdiutil、codesign、lipo 等。先合并并验证桌面与服务端架构，再签名，校验 Info.plist、资源和磁盘镜像。默认 ad-hoc 试点，不做公证。Windows 便携包与 macOS 手工构建补 `--features tauri/custom-protocol`。依据为 [Tauri CLI 构建选项](https://docs.rs/crate/tauri-cli/2.13.1/source/src/interface/rust.rs) 与本机锁定的 tauri 2.13.1。
- CI/Release 在托管运行器使用 checkout/setup-node v5 和上传 v6、下载 v7，应用工具链保持 Node 22。产物按平台先验清单，发布汇总对同名 server 和 SBOM 加平台前缀，再生成整份 `SHA256SUMS.txt`。原始汇总脚本在 12 个模拟资产上通过，损坏、多余、缺失和同名冲突均按预期退出 1。该模拟未上传资产。
- 证据为 `D/cross-resume/{validation,api-evidence,release-manifest}.txt`。前两份分别记录 Bash/YAML/链接/三架构 dry-run 以及公开 API 查证（HTTP 200）。实机结果不得由模拟代填。四项决策、6 项条件编译相关修正与两个打包开关分别统计，未把脚本检查计入 Rust 修正数。

## 4. 集成命令与故障记录

从仓库根目录执行 `bash "$D/resume/integrate.sh" 4`。依次为 `bash "$D/gates.sh" hygiene-4 hygiene`、`bash "$D/gates.sh" gates-4 all`、`bash "$D/gates.sh" shots-4 capture` 及 `python3 -I "$D/receipts.py" gates-4 shots-4`，均 exit 0，见 `D/resume/integrate-4.log`、`D/shots-4/receipts.log`。下表日志名均相对 `D/gates-4/`，后缀为 `.log`。每一组 `commands.tsv` 列出实际命令、退出码、耗时、工作目录和日志名。常规检查均须 exit 0，反例按所列预期验收。

| 工作目录 | 命令与验收范围 | 本机结果与原始日志 |
|---|---|---|
| `apps/web-ui` | `node scripts/typecheck.mjs`，`node scripts/build.mjs --sync-portal`，`node scripts/build.mjs --check-portal`，`node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs` | Pass，165/165，无跳过。为遵守门户禁写，`D/sync.sh` 仅在隔离副本执行同步和检查，再用 `cmp` 对照受保护的 HTML/JS。真实工作树也执行检查并构建用于复拍的桌面文件。`typecheck / sync-portal / check-portal / ui-tests / views`。 |
| 根目录 | `cargo fmt --all -- --check`，`cargo clippy --workspace --all-targets --offline -- -D warnings`，分包执行 `cargo clippy -p <包> --features <特性> --all-targets --offline -- -D warnings` | Pass。gridyard-fs-atomic 和 gridyard-net 为 audit-guard，gridyard-web-portal 为 test-util。零警告，`root-fmt / root-clippy / fs-clippy / net-clippy / portal-clippy`。 |
| 根目录 | `cargo test --workspace --offline`，`cargo-deny --offline --locked check licenses`，`cargo tree --offline --locked -e normal` | Pass，7 crate 合计 617/617，含 T-027 7 项，未忽略。licenses ok，ROOT_TREE_ZERO_GUI_OK。`root-test / root-deny / root-tree / root-no-gui`。 |
| `apps/desktop-tauri/src-tauri` | `cargo fmt -- --check`，`cargo clippy --all-targets --offline -- -D warnings`，`cargo test --offline`，`cargo tree --offline --locked -i zbus`，`cargo-deny --offline --locked check licenses` | Pass，23/23，零警告、无忽略。单一 zbus v5.19.0，licenses ok。`desktop-fmt / desktop-clippy / desktop-test / desktop-tree / zbus-check / desktop-deny`。 |
| 同上 | `cargo check --offline --locked --features tauri/custom-protocol --all-targets` | Pass，Linux 宿主能解析并编译新增打包参数。未编译 Win/macOS 目标。`desktop-product`。 |
| 根目录 | `python3 -I scripts/render_brand_icons.py --check` 与 `--self-test`，`python3 -I scripts/generate_sbom.py --self-test`，`python3 -I "$D/baseline.py"`，`python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --check` | Pass。P0-SETUP 的 BASELINES 六份 SHA-256 全匹配，此处只验指纹。`icons-check / icons-self / sbom-self / baseline / tokens`。 |
| 根目录 | 对 `scripts/*.sh` 逐文件 `bash -n`，`python3 -I "$D/cross.py"`，`python3 -I "$D/resume/mac-script-test.py"` | Pass。yaml.safe_load 解析两份工作流，核验 Bash 步骤、plist、各架构计划、PowerShell 文件编码及清单。Linux 命令桩模拟含中文空格的目录、三种架构、签名参数分支、工具拒绝、GUI 依赖和插件缺失。错误退出码 37/2/1 按预期传播，临时目录已清理。无原生签名结论。`scripts / cross / mac-stubs`。 |
| 根目录 | `command -v pwsh` 未找到 | PowerShell AST 解析 NotRun。`pwsh.log`。仅有源码静态检查和后续 CI 解析步骤。 |

五个视图行数分别为 ConversationsView 503、FanoutQueueView 500、FilesView 551、PhonePortalView 374、SettingsView 149。全仓 G1–G14 零违规，设计 Token 校验通过。

### 4.1 过程中的失败与恢复

- 早期编译和定向用例保存在 `D/impl-rust/`、`D/impl-ui/`。同名 `.cmd`、`.log`、`.exit` 为实际命令、输出、退出码。Rust 的 `core-check-1`、`net-check-1/2`、`lock-1`、`t027-relay-1`、`desktop-2` 均曾 exit 101，分别补全命令或事件分支和类型、修正测试借用及 Clippy 分块写法。前端 `typecheck-1`、`contracts-1`、`desktop-2` 曾 exit 1，修正类型与夹具对齐、未读计数。最终以全量重跑为准。
- `D/impl-rust/rust-final-1.log` 一次已收文件定向测试报 `NotFound`，exit 101，日志不足以确认唯一根因。`rust-final-2` 三轮通过，`D/rust-resume/03-files-repeat.log` 单项 16/16，`07-targeted.log` 集成 5 项连续 6 轮均通过。补充历史错误顺序、目录变更、混合版本协商及在途撤销验证，见 `D/rust-resume/{01-history,02-chat-guards,04-revoke,05-legacy,06-format-clippy,07-targeted}.log` 与 `exits.tsv`。
- `D/rust-resume/08-macos-long-prefix-before.log` 以 49 B 的 TMPDIR 在 Linux 复现原测试绑定失败，exit 101。修后同前缀 `cargo test --offline --locked -- single_instance` 6/6 及 clippy 均 exit 0，见 `09-macos-long-prefix-after.log`。
- `D/ui-resume/focus-1.log` 的 G2 将一处 TS 联合类型判断为装饰分隔符，exit 1。改用类型推断，未改正则。`focus-final.log` 定向 106/106，`typecheck-final.log` 与 `hygiene-final.log` 均 exit 0，见 `D/ui-resume/commands.tsv`。
- 第一轮 `D/gates-1` 根仓 613/613、桌面 22/22、前端 142/142。其后补充握手、未读、批次与长路径回归，原 46 张截图单独保存在 `D/shots-1/after/`，不并入终审张数。

## 5. 双轨独立终审与复拍

每轮由两名独立子代理同时只读审查。视觉席只看清单和截图，以第一次使用的学生视角检查。代码席看对基线的全部差异及未跟踪源码，不读图。主控核对命令、文本回执与文件名，不读截图。以下 B、M、m 分别为阻断、主要、次要问题。

### 第一轮及修正

第二次全量门禁 `D/gates-2/commands.tsv` 全部 exit 0，根仓 615/615、桌面壳 23/23、前端 151/151。`D/shots-2/after/` 共 50 张，桌面 23+19、门户 8，初审桌面 0B/0M/4m，门户 0B/0M/0m。代码席审阅 53 个已跟踪文件差异及 9 个新增文件，0B/3M/1m。该版本未作为最终收据。

| 来源 | 发现与处置 | 回归证据 |
|---|---|---|
| 代码 M1 | 双端同时申请时，同一连接重复送达的关闭状态清掉了本地请求。等待真实回执，仍拒绝提前发送，允许随后获准并关闭。 | 同代重复事件、授权和关闭乱序、超时，以及双视口浏览器断言。 |
| 代码 M2 | 中继聊天已发出但 ACK 在撤销或断开时丢失，原提示可能引导重发。现在显示「送达状态未确认，请核对后再重试」，保留草稿，迟到送达仅清理原稿。 | IoError、PeerDisconnected、ChatRelayForbidden、迟到回执、历史回补、用户新稿以及浏览器中命令计数。 |
| 代码 M3 | 仅凭选中会话自动标读会漏掉托盘消息。以可见且聚焦为条件，恢复时先标读当前设备再请求最近会话。 | 可见性与焦点的两种恢复次序、订阅销毁、浏览器模拟失焦与恢复。 |
| 代码 m1 | 同名替代目录、根内替代链接在列表显示可用，点击却被拒。现在列表、批量清理和两条 IPC 共用接收根与逐段路径核验。目录仍可定位，类型错配或不可读记录不批量清理。 | 实际 SQLite 行、同级与父级链接、悬空链接、目录替换、接收根置换。修前 `D/rust-review-fix/01-regression-baseline.log` exit 101，修后 `02-regression-fix.log` exit 0。 |
| 视觉 m1–m2 | 已送达的回复没有更新会话预览。窄窗断连后仍突出历史连接状态。同步预览和排序，增加当前已断开及重新连接的说明。 | 核验回复预览、旧回执不得压过新消息、双徽章消失和离线可发送。 |
| 视觉 m3–m4 | 手机传文件运行时换目录按钮缺少就近解释，首次引导询问按钮高度偏差。将先关闭门户的提示移到按钮旁，两处询问输入行共用 Token。 | 门户开关两态分别检查按钮和解释。窄窗及标准窗读取相邻控件矩形，高度同为 40 px 且上沿对齐。 |

- 修复由原写入席分时接回。前端定向测试 111/111，类型与静态门禁均 exit 0，见 `D/ui-review-fix/commands.tsv`。Rust 修前、修后及扩展回归见 `D/rust-review-fix/exits.tsv` 和同名日志。
- 首轮视觉席同时指出模拟数据的问题。门户初始快照实际开启，旧图不能证明默认关闭。修正为未启动、无 URL、无二维码、无 PIN，与根仓 B7 测试分开验。转发和复制模拟路径改为接收根下该记录的相对目录与文件名，核对两个 IPC 只传同一记录键、队列和剪贴板接收同一路径。手机门户深色 PIN 成功页实际处于重连，终版按重连命名。新增 HTTP 生效后的禁生码与独立 PIN 校验。旧图与预览不参与最终计数。
- 复核 m1 时用真实双端回环收取空目录（含带点名称）和无扩展名的零字节文件。原分类把 2 个目录算成 3 个，`D/rust-review-fix/06-real-empty-entries-baseline.log` exit 101。依 DEC-028a 只转普通文件，在 04 §2.1 先补明文件与目录如何区分，沿用原记录、原 DTO 与分类值。原生接收按大小和摘要辨认空目录，网页接收始终按文件处理。修后 `07-real-empty-entries-fix.log`、`08-core-storage-validation.log` 均 exit 0，后者验证 23/23。网页零字节样例经 web_recv_rows 入库，未做真机上传。
- 目录行保留定位和移除记录，禁用两个单文件操作并就近解释。普通文件仍可转发或复制。无法核验与已移走的记录均显示原因，批量清理明确跳过无法核验的记录。`D/ui-files-fix/commands.tsv` 记录前端定向检查，113/113 通过。

### 第二轮及修正

`D/gates-3/commands.tsv` 记录根仓 617/617（含 T-027 7 项）、桌面壳 23/23、前端 158/158。全量门禁 exit 0，`D/shots-3/after/` 共 59 张，29+22+8。`D/shots-3/receipts.log` 有 83 条 DOM 检查记录。视觉席报桌面 0B/1M/2m，门户 0B/0M/0m。代码席审阅 54 个已跟踪文件差异及 9 个新增文件，0B/0M/2m。

| 来源 | 复核与处置 | 验证 |
|---|---|---|
| 视觉 M1、m1 | 进入 HTTP 后仍引导扫码，突出显示 HTTPS 地址与原 PIN，两个红色切回动作又与关闭整个服务竞争。宿主快照中的两个 PIN 实际独立。明文时改为提示手输当前 HTTP 地址，显示独立 PIN，另标切回 HTTPS 后使用的地址。只保留一处立即切回入口，整项关闭降级为次按钮。 | 宽窄两窗都实际点击风险确认、复制地址及切回。检查当前 PIN 取自对应快照，未显示另一档 PIN，明文档无二维码，恢复 HTTPS 后地址、二维码和 PIN 正确。 |
| 视觉 m2 | 单端等待时「关闭聊天」让人误判为已启用。改为「撤回同意」，保留双方同意后的「关闭聊天」。 | 两个视口分别在等待和启用状态点击，核查当前连接关闭命令、草稿保留和输入框状态，复拍撤回与主动关闭。 |
| 代码 m1 | 列表加载后移走接收根，转发或复制返回 PermissionDenied 但没有刷新。移动单个文件后点击定位也可能只见提示。三项操作统一在核验不通过时重查。 | 模拟两次 PermissionDenied 和一次 UnsafePath，检查三次独立重新查询、失效页回送后灰显三项动作、有行内解释且无复制或转发副作用。 |
| 代码 m2 | 订阅桌面事件后收到实时连接及 Forbid，启动时 host_env 紧接着重放同代连接会使入口消失。按启动重放边界处理，真正断连后仍拒绝旧代。 | 浏览器模拟在取得宿主环境前收到同代两组连接及策略，检查显式开启入口、请求代次、双向许可和断连后旧授权失效。 |

- 修前核对 `D/shots-3/build.sha256` 后以 `python3 -IB "$D/resume/browser-cases.py" before-4 replay items http relay` 在旧构建上复现。前三项命中原失败断言，最后一项找不到「撤回同意」，exit 1，见 `D/before-4/test.log`。修后用相同断言纳入整套浏览器回归。门户第 2 张深色画面改为实际输入首尾两行并核对成功，然后改错并确认拦截 PIN，替代重复取景。

- 前端原写入席定向测试见 `D/ui-visual-2/commands.tsv`。最初 112/113，exit 1。失效动作现在立即将目标行置灰，测试同步要求先提示再准确标记该项失效，保留不添加其他文件的断言。第二次 119/119。补上兼容档 PIN 换发后第三次 120/120，类型检查和定向测试均 exit 0。
- 明文档第 5 次输错会换发独立 PIN。桌面只能收到 HTTPS 档的锁定和解锁事件，因此兼容页处于前台且服务已连接时，进入即读，每次读取完成 12 秒后再读，切页、失焦、断连时停止。用模拟快照验证无通知换发、切走超过一个周期后无读取、返回时立即读新值。不发换码命令。兼容地址取自已核验的局域网 IP 和实际监听端口。IPv6 只验证解析和方括号渲染，当前 Core 门户监听为 IPv4，未验证 IPv6 连接。

### 终版范围与独立结论

- 全量验收以 `D/gates-4/commands.tsv` 为准。运行 `python3 -IB "$D/capture.py"`，原始回执见 `D/shots-4/{commands.tsv,capture.log,receipts.log,build.sha256}`。最终 `D/after/` 共 69 张，标准窗 1280×800 共 33 张，窄窗 760×540 共 28 张，门户 390×844 共 8 张。采集器记录 115 条 DOM 校验与状态，核查每个桌面画面导航宽度 56 px、5 入口、无整页横向溢出、可用主操作不超过一个、确认层焦点留在层内。另校验 60 秒锁定未提前结束。
- 浏览器为 Linux 本机无头 Chrome，桌面加载实际构建文件，Tauri 快照、事件、命令回执及剪贴板采用脚本模拟。门户以回环测试服务提供页面及 PIN 应答。没有读取真实凭据或连接用户设备。截图用于辨认交互状态，后台行为由 Rust 回环、SQLite、IPC 及状态机测试分开核验。

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass] | 760×540 [Pass] | 门户 390×844 [Pass]
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：Pass
- 5 类高危异常流覆盖（未做 63 格机械断言）：身份不一致双指纹与焦点、离线仍可发送且失败保稿、防覆盖文件系统阻断和换目录、经中继默认禁聊与双端开关、门户 PIN 锁定 60 秒及 HTTP 风险确认和明文档禁生码。模拟场景未计作原生托盘、网络耗时或 iOS 实机验证。
- 回写 DESIGN.md Anti-Patterns 条目：新增 12 条

## 6. Linux 打包与隔离冒烟

在仓库根目录执行 `bash "$D/gates.sh" package-1 package`，各项均 exit 0。命令、工作目录与耗时见 `D/package-1/commands.tsv`。测试目标为 Linux x86_64，本地解包运行，不安装到系统。

| 核验项 | 命令、结果及原始证据 |
|---|---|
| 构建及发行物 | `bash scripts/package_linux.sh` 重新类型检查、构建和运行前端测试、检查图标，执行统一 SBOM 许可检查并离线构建。零编译警告，两工作区 licenses ok。`D/package-1/package.log`、`target/dist/linux/sbom.json`、`target/dist/linux/deb-report.json`。 |
| 包体 | `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb`，8678930 B，SHA-256 `7de47fc2e7be736eb802d4fab49ec71e046ff7f5a0611cefab7f4ffa550458b7`。解包二进制与构建产物一致。ldd 127 个动态链接、0 缺失。4 个图标和 4 份合规文档通过，含两个许可证、第三方声明及可解析的 SBOM。 |
| 进程冒烟 | `env DISPLAY=:0 dbus-run-session -- python3 -I "$D/smoke.py"`，临时目录独立 HOME、TMPDIR、XDG、接收目录和应用数据目录，独立 D-Bus，临时端口，`GY_LAN_ADDRS=127.0.0.1` 仅通告回环地址。沿用产品的监听逻辑，没有为测试改动宿主网络。使用 `dpkg-deb -x` 解包后的程序，`activate.sock` 0o600、`ipc/` 0o700。二开 exit 0（32 ms），首进程仍在。仅向测试首进程发送 SIGTERM，exit 0（16 ms），测试进程及进程组无残留。输出扫描 246 B，未发现 PIN、令牌、凭据、私钥或个人目录泄漏。临时目录退出即清理，保留脱敏计数 `D/package-1/smoke.log`。 |
| 独立核对 | `python3 -I "$D/artifacts.py" "$D/package-1"` 重算 SHA-256 并核验报告，`node "$D/resume/embedded.mjs"` 核对二进制实际内嵌的 Brotli 资源。JS、CSS 解压后与复拍构建逐字节一致，入口 HTML 含 CSP 和两项资源引用。见 `D/package-1/{artifacts,embedded}.log` 与 `D/shots-4/build.sha256`。 |

## 7. 范围、实机门禁与交还

- **Blocked**　Windows 独立 P0-M2 [原型](../phase0/workspace/prototypes/m2-fs-atomic/src/harness.rs#L158) 用 `number_of_links() == 1`。依 [Rust 1.101 文档](https://doc.rust-lang.org/std/os/windows/fs/trait.MetadataExt.html#tymethod.number_of_links)，该 API 仅 nightly 且返回 `Option<u32>`。静态判定该原型需另卡修订。原型在本单白名单外，未动哨兵、轮次或判断条件。该结论不外推到产品 crate。
- **需总控核对**　白名单外的 `scripts/package_linux.sh` 仍使用 `cargo build --release --locked`，未显式传 `--features tauri/custom-protocol`。当前配置没有 devUrl，Tauri 仍嵌入 frontendDist。已核对实际资源并通过指定的进程冒烟。建议后续统一 Linux 与 Windows/macOS 的构建参数。本次未以进程启动替代原生界面交互验收。
- **NotRun**　Windows 与 macOS 原生编译及真机、PowerShell AST、WebView2 / WKWebView、系统剪贴板和托盘、多机实网、校园 P0-A、iOS Safari、系统安装 `dpkg -i`、远端 CI/Release、签名公证及独立 Oracle 验收。原仪表盘 §2 的外部门禁保持原状态。T3 客户端接线归 T-028。产品 B17 桌面向手机提供下载仍排除。
- **交还**　先写本文再更新 [STATUS](../STATUS.md) 顶部及 §1.3–§1.5，冻结仪表盘其余区域。校验入口为 `bash "$D/gates.sh" hygiene-final hygiene` 和 `python3 -I "$D/resume/index-evidence.py"`，另有 `python3 -I "$D/resume/closeout.py" 4` 核对审查时工作树 SHA、交接顺序和链接。见 `D/hygiene-final/`。任务卡 SHA-256 `025eec7ceed22e021b05a1ffce82e620df5536aa2e471228940b2300dc2b4284`。白名单外 diff 为空，原 4 夹具、02、53 码、权限及依赖清单没有变化。保留未提交工作树交总控，包含新增文件，验收时需同时检查未跟踪文件。

## 8. 总架构师收尾附注（2026-12-26）

- 接续会话在第 1 波独立终审回执到达前暂停；总架构师已独立复核 `gates-4`（30/30）、`shots-4`（69 图 / 115 DOM 检查）、`t027_dec028_dec016`（7/7）、桌面壳（23/23）、前端（165/165，G1–G14=0）、单一 `zbus v5.19.0`、双仓 `cargo-deny licenses ok`、`P0-SETUP` 6/6 与红线零改动，并直接执行 `package_linux.sh`、`smoke.py`、`artifacts.py`、`embedded.mjs` 与交接单组装（产物 `.deb` `8,678,930 B`，SHA-256 `7de47fc2e7be736eb802d4fab49ec71e046ff7f5a0611cefab7f4ffa550458b7`）。
- 诚实边界：`smoke.py` 沿隔离临时 `HOME`/`XDG`/`GY_APP_DATA_DIR`/`GY_RECEIVE_DIR` 目录运行，但使用宿主桌面 D-Bus 会话（因当前沙箱下 `dbus-run-session` 无 `/run/user/1000/doc` FUSE 挂载权限且 `xdg-desktop-portal` 挂起）；第 2 轮独立视觉/代码复审问题已全量修复并回归测试，但 `shots-4` 之后的独立 PNG 读图终审诚实记为 `NotRun`。
