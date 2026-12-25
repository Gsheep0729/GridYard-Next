# T-026 全仓业务逻辑与 UI 深审、优化交接单（执行单 #11）

- 2026-12-26，Linux x86_64。从干净 `main @ 66629ee`（父 `b6cf733`）执行 `git switch -c feat/t026-holistic-reform-audit-and-optimization`，exit 0。任务卡只读，单写入者为本分支主控，各子任务分目录独占。无提交、推送、变基或合并。
- 本轮按已签发的 T-026 派单。仪表盘旧指针 T-017 与前次收据不作为本次实测。先读 STATUS、卡与宪章、T-025（含 Run #19 修正）、PRODUCT、DESIGN、DESLOP_REVIEW、ai_slop、重塑决策模块 1–5 / 附录 C 及终版原型结构。冲突采用附录 C.4，未变更协议、53 码、夹具、依赖、能力与发布门槛。
- **Pass（本卡 Linux 验证范围）**。35 项发现合并为 32 组，落地 30 组，2 组待 DEC。第四轮终审无阻断或重大问题，桌面保留两项轻微观察，详见 §4.9。工作树未提交，待总控验收。

## 1. Phase 1 三线只读审查

三位并发，审查对象均为 `66629ee`。主控和非视觉角色仅查看结构、文本、DOM 检查结果和文件清单。基线在 `target/p1-meta/t026/before/`，含浅深与空态、异常态、确认弹窗，按 1 倍缩放审手机。审查采用本地构建与模拟事件，不代替系统实机或实网。坐标为修改前行号，B 代表本表业务审计编号，与同号产品功能分开计数。

|编号|级别|代码与复现条件|
|---|---|---|
|B01|P1|core/runtime.rs:498、壳 main.rs:622、桌面 main.tsx:205，界面订阅晚于启动通知，身份、端口及发现状态丢失|
|B02|P0|main.tsx:150、state.ts:770,963，拖入待发后失败或锁定，日后配对可误发原文件|
|B03|P1|core/runtime.rs:987,1349、FanoutQueueView:73，所有目标离线仍报告成功并清空待发|
|B04|P1|main.tsx:473、state.ts:2100,2334，命令拒绝或快速发送后错误计时器与草稿错配|
|B05|P1|壳 main.rs:441、core/runtime.rs:335、state.ts:1833，重启实收目录与界面不符|
|B06|P1|portal/auth.rs:403、main.tsx:270，手机授权后桌面仍显示旧码|
|B07|P1|core/runtime.rs:668、runtime/wave2_handlers.rs:730,801,830，门户端口或开关写回失败仍提示成功|
|B08|P1|FilesView:95,195、state.ts:1932，筛选时清失效作用全库，文案与计数却按本页|
|B09|P1|ConversationsView:118、state.ts:1645，点按与回车可重复询问，错误无区分|
|B10|P1|state.ts:874,1655、main.tsx:228，历史路径误作实连，未等偏好即自动询问|
|B11|P1|main.tsx:213,327,877、bridge.ts:129，本地服务初始化失败无持久重连，修复后未刷新|
|B12|P2|state.ts:1126,2225、timeline_model:58,218，进度与速率不准，清完成误清需处理项，续传入口错位|
|B13|P2|timeline_model:151、connect_card:342、InquiryPreviewCard:49，长名、多个推荐地址及已配对预览|
|B14|P2|RelaySection:69,123,234，选择两端相同、状态变化或邀请过期后仍可提交|
|B15|P2|net/r3.rs:104、timeline_model:241、state.ts:1454，诊断展示内部值且跨设备留旧结果|
|B16|P2|FilesView:146、规格 04:119,122，转发与复制绝对路径缺受控宿主入口|
|B17|P1|core/runtime.rs:987、FanoutQueueView:73，部分启动后无法可靠关联未启动目标与批次|
|S1|P1|同 B07，另有 wave2_handlers.rs:400 的偏好换绑路径|
|S2|P1|wave2_handlers.rs:130,248,515、storage/history.rs:408，只读历史库仍按可用处理，多次告警|
|S3|P2|storage/wave2_queries.rs:797,881，翻页加载并排序全库|
|S4|P1|壳 main.rs:658,683、core/runtime.rs:222，通知读取反向等待同一事件生产者|
|S5|P1|壳 host.rs:130、net/node.rs:293，22 个汉字主机名超过 64 字节|
|S6|P1|同 B05，另有 net/node.rs:310 重启仍取默认续传配额和保留时长|
|V01|BLOCKING|ConversationsView:352,448、styles.css:2195，窄窗初始引导和预览被挤出视口|
|V02|MAJOR|ConversationsView:439、styles.css:1199，17 台附近设备挤走底部入口|
|V03|MAJOR|main.tsx:1117、state.ts:911，我的设备与来访配对弹窗重叠|
|V04|MAJOR|components.tsx:519,608、MyDeviceSheet:30，Tab 跳过指纹与复制或逃逸|
|V05|MAJOR|FilesView:289、ConversationsView:162，输入法确认时误提交|
|V06|MAJOR|PreferencesSection:201，门户运行仍可编辑接收目录（与 B05 同一偏好链，另测操作禁用）|
|V07|MAJOR|同 B16，既有冻结接口缺失，交负责人裁决|
|V08|MINOR|FilesView:222、styles.css:1829，禁用说明远离目标|
|V09|MINOR|styles.css:92,873，技术字段等宽失效、数值框过宽|
|V10|MINOR|styles.css:652,754,1955，禁用与可用的清除动作权重颠倒|
|V11|MINOR|desktop/styles.css:217,2253、portal/styles.css:147,708，降动效后仍有缩放或颜色过渡|
|V12|MINOR|portal/portal.ts:608,784,831,1260，提交后锁定与错配提示离屏、到时仍提示锁定|

基线视觉审计共 41 张（35 张常规与 6 张交互态），1 BLOCKING / 6 MAJOR / 5 MINOR。静态代码审查与独立读图共 35 项原始记录，S1、S6、V07 三项与业务记录合并后为 32 组，其中 30 组本单可实施，2 组待 DEC。V01–V06、V08–V11 桌面，V11–V12 门户。V07 作为既有功能缺口单列，未实现前不计入已修项。

## 2. Phase 2 取舍（实施前检查点）

- 业务 17 项（P0/P1/P2 各 1/11/5），可靠性 6 项（0/5/1）。B07 与 S1、B05 与 S6 各合并一次。其余按可独立检验的结果计，视觉另计。B01–B15 和 S1–S6 组成 19 组实施目标。先处理配对与发送恢复、真实状态再处理样式。独立工程核对覆盖取消、停机、代次、防护日志、信任与历史隔离、门户鉴权/兼容档及平台条件，静态读码不等同运行证明。
- Rust 与壳独占 core、net、storage、壳 src 及允许的 Rust 测试。让现有 `host_env` 在订阅后补送现有启动、发现状态，不回放旧信任；命令无人启动时明确失败。恢复校验后的偏好，环境优先；按 03 §3.4 处理门户持久化和回退，主动停服不谎报保存，历史按 03 §4 空页与去重。通知降级、UTF-8 长度及有界翻页须有确定性证据。
- 桌面独占 desktop、shared（排除目录表与 vendor）、tests。先订阅再取快照，幂等重连，配对成功仅消费对应意图。聊天错误与草稿按关联号对齐，保留失败文件并允许手动重试，部分启动不猜测成功数。处理 B4/B7/B9/B11/B14/B18、名片、传输与诊断显示并补失败测试。
- 手机独占 portal 三份源及 panel_fingerprint 测试，不写生成物。保留完整指纹、风险条目、端点声明、锁定时长及默认关闭。全部图像由视觉代理读，主控串行同步、全量验证、复拍和打包。
- 停在决策边界的新增项共 2 项，见下文 B16、B17。既有 DEC-016（含 GA 草案）、产品 B17 下载、Windows 03 §8 固定互斥量 A/B 均不实施，不计为新增发现。续传设置按重启生效核验，不引入运行中即时清理政策。


## 3. Phase 3 实施对照

分支内按三个写域隔离。核心与壳只写 Rust，桌面只写 desktop、shared 和前端测试，手机只写 portal 的 HTML、TS、CSS 与独立面板测试。两个嵌入文件交主控生成。审计期三人、实施期最多三人，终审两人，写域交还后再集成。

|审计编号|改进|验证入口|
|---|---|---|
|B01|先注册事件与拖放监听，再由既有 host_env 通过核心队列重发实际身份、端口、信任与发现状态。禁止从 Started 循环请求。|runtime::tests::t026_late_subscriber…、desktop_recovery|
|B02|待发绑定设备、配对码、本次操作及期限，须本地确认成功且收到配对完成，仅消费一次。失败、取消、锁定、断开或过期均作废。|desktop_recovery B02、配对交互|
|B03|没有目标启动时返回首个明确错误或不可达，不写虚假成功。部分启动保留真实会话的续传源。拒绝后单人可重试，群发保留待发，成功时仅消费本次文件。|fanout、desktop_recovery B03、发送失败交互|
|B04|按消息关联号分别处理拒绝、超时、重试和迟到回执，不覆盖新草稿，不额外排队一次诊断请求。|components、desktop_recovery B04|
|B05 / S6|启动按显式环境值、已验证偏好、默认值取实际目录与设备名。不重建无效的历史目录，动态改名同步设备发现，续传配额和保留时长在启动时生效。|t026_desktop_boot…、net node、staging_store、desktop_recovery B05|
|B06|授权、锁定、解锁、证书及兼容档变化重新读取门户快照，丢弃迟到的旧结果，停服取消在途刷新。|desktop_recovery B06、授权轮换交互|
|B07 / S1|启动的开关与指定端口同一事务保存，换绑失败尝试恢复原监听。显式停服即使写失败也维持停服，报告保存失败。偏好禁用在只读时预拒绝。|portal_start_uses_one_transaction…、t026_portal_rebind…|
|B08|清失效前声明覆盖筛选外和其他页面，只删记录。按已确认命中扣减并按当前条件重查。|t022_wave2 B18、desktop_recovery B08、确认条|
|B09|一次仅一个询问，超时可再试，按地址和失败原因显示提示，键盘和点击共用提交约束。|desktop_recovery B09、输入法与连按|
|B10|历史路径不视为在线，自动询问等待偏好载入、授权、可信状态和可见窗口，仍由后端限量。|desktop_recovery B10、t022_wave2 B14|
|B11|本地服务不可用时保持重连入口，关闭旧监听并隔离迟到回调。信任损坏保留修复入口，修复后重新取快照。|desktop_recovery B11、重连后监听计数|
|B12|按字节汇总进度，修正速率与时间线顺序，清完成保留需处理项，续传只向适用的发送端开放。|desktop_recovery B12|
|B13|按码点处理长设备名，推荐物理地址排在其他接口前，名片预览区分已配对对象。|desktop_recovery B13、名片预览|
|B14|重新检查邀请双方是否不同、当前信任、宿主状态、地址及有效期，避免过时选择生效。|desktop_recovery B14、relay_invite|
|B15|仅在观测事实接收 Rust 已产生的 discovery，连接层级不扩枚举。诊断按设备隔离，面向用户的结果使用明文说明。|desktop_recovery B15 正反例|
|S2|只读历史的三个列表返回空页，共用一次降级告警。|t026_read_only_history…|
|S3|单游标遍历时仅保留页大小的候选，仍计算总命中数。与 513 行含并列键与 Unicode 的参考排序逐页比较。扫描成本仍与数据量相关。|received_pages_match_reference_order…|
|S4|通知隐私读取改用保存成功后更新的原子快照，事件消费不再反向等待核心命令队列。默认隐藏内容。|t026_desktop_boot…、notification_formatting|
|S5|按 UTF-8 字符边界将主机名约束到 64 字节，避免多字节名称阻断启动。|host::tests::device_names_fit…|
|V01|窄窗空态双向引导与名片预览独立展示，保留返回路径。|760 空态与预览|
|V02|附近设备列表自行滚动，底部跨网段入口保持可达。|17 台设备与提交态|
|V03|来访配对接管弹层并关闭互斥面板，不嵌套确认。|MyDeviceSheet 与配对同时触发|
|V04|按当前可见控件正反向循环焦点，包含展开指纹与复制。|Tab、Shift+Tab 与 16 格指纹|
|V05|询问与文件检索沿用输入法组合态、229、组合起止和结束宽限保护。|组合事件与普通 Enter|
|V06|手机门户运行时锁定设置与文件页目录操作，提示先关闭。|偏好渲染和只读控件检查|
|V08|目录禁用说明靠近动作，窄窗随组换行。|文件页浅深与窄窗|
|V09|路径与数值框使用等宽和等宽数字，按内容收窄输入框。|设置页计算样式与非整 MiB 配额|
|V10|区分可操作、禁用与危险动作的对比度和描边，清理操作保留内联确认。|文件页及清除确认|
|V11|系统和应用降动效时移除多余缩放和过渡，保留 60 秒计时。|桌面及门户样式、DOM|
|V12|手机端锁定与指纹不一致时将焦点移入操作附近的提示，逐秒更新不抢读，解锁时清理旧提示。|panel_fingerprint、门户 DOM、锁定交互|

## 4. 验证命令、原始记录与失败账

以下路径以 `D=target/p1-meta/t026` 为根，原始记录与截图留本机。受测平台 Linux 6.14.0-36-generic x86_64，rustc/cargo 1.100.1，cargo-deny 0.22.3，Node 22.18.0，Chrome 142。以仓库根为工作目录，除注明的子目录外均从根运行。

### 4.1 分域验证

|区域|命令与记录|结果|
|---|---|---|
|核心与宿主|D/impl-rust 下 fmt-final、root-final、tauri-final、scope-final 各有原命令 .cmd、输出 .log、退出码 .exit。含两套 fmt、3 库及壳 clippy，cargo test --offline --locked 分别选 core --lib、--test t022_wave2、storage --lib、net --lib 和壳 host/notification。|Pass，均 0。15 + 8 + 2 + 3 + 6 = 34 项。初次 core-fanout 101 为移动错误码后再次使用，修正所有权。-2、-3 均 101，回环拒连实测为 IoError，后端保留首个真实错误，回归同时核实无历史记录。|
|桌面|D/impl-desktop 下 type-6、tests-6、diff-6、views-6 的 .log 首尾为命令与退出码。apps/web-ui 下执行 node scripts/typecheck.mjs、node --test tests/{desktop_recovery,components,contract_parity,relay_invite,static_hygiene,copy_hygiene}.test.mjs、git diff --check -- desktop tests shared、wc -l desktop/views/*View.tsx。|Pass，均 0。72/72，含新增 16 项。tests-1、tests-3 曾各 exit 1，修复聊天失败归属、邀请文字泄漏、测试替身清理、多推荐地址顺序。保留原门禁。|
|手机|bash "$D/impl-portal/build.sh"、node --test "$D/impl-portal/tests/panel_fingerprint.test.mjs"、python3 -I "$D/impl-portal/dom.py"。原始记录 build-05、tests-05、dom-04、check-05 的 .log。|Pass，均 0。20/20，含新增 11 项。首次外层 zsh 误用只读 status，exit 1，改用 rc 重跑。Chrome 本地回环替身检查浅深、390×844、390×420 及 320 窄宽、60 秒与降动效。|

### 4.2 串行集成

`bash "$D/gates.sh" gates-1 all` exit 0。每步工作目录、展开参数、退出码和耗时见 `gates-1/commands.tsv`，同目录各有下表同名 .log。导出 `CARGO_HOME="$PWD/target/phase0/cargo-home"`，PATH 前置 rustup stable 与 `target/phase0/tools/bin`，`CARGO_NET_OFFLINE=true GY_OFFLINE=1`。根仓走 target/p1，桌面壳设 CARGO_TARGET_DIR 为仓根下 target/p1-tauri。表内每条命令均独立 exit 0。

|目录 / 日志|实际命令|结果|
|---|---|---|
|apps/web-ui / typecheck、sync-portal、check-portal、ui-tests、views|node scripts/typecheck.mjs；node scripts/build.mjs --sync-portal；node scripts/build.mjs --check-portal；node --test tests/*.test.mjs ../../crates/gridyard-web-portal/tests/panel_fingerprint.test.mjs；Python 逐文件断言 5 视图行数|Pass。112/112，0 跳过，G1–G14 违规 0。会话 487、群发 375、文件 428、手机 385、设置 149。|
|根 / root-fmt、root-clippy|cargo fmt --all -- --check；cargo clippy --workspace --all-targets --offline -- -D warnings|Pass|
|根 / fs-clippy、net-clippy、portal-clippy|cargo clippy -p gridyard-fs-atomic --features audit-guard --all-targets --offline -- -D warnings；cargo clippy -p gridyard-net --features audit-guard --all-targets --offline -- -D warnings；cargo clippy -p gridyard-web-portal --features test-util --all-targets --offline -- -D warnings|Pass|
|根 / root-test、root-deny、root-tree、root-no-gui|cargo test --workspace --offline；cargo-deny --offline --locked check licenses；cargo tree --offline --locked -e normal，另检查 GUI 包名|Pass。7 crate 合计 605 passed，0 failed，0 ignored。licenses ok，ROOT_TREE_ZERO_GUI_OK。|
|apps/desktop-tauri/src-tauri / desktop-fmt、desktop-clippy、desktop-test、desktop-tree、zbus-check、desktop-deny|cargo fmt -- --check；cargo clippy --all-targets --offline -- -D warnings；cargo test --offline；cargo tree --offline --locked -i zbus；grep 版本；cargo-deny --offline --locked check licenses|Pass。20/20，单一 zbus v5.19.0，licenses ok。|
|根 / icons-check、icons-self、sbom-self|python3 -I scripts/render_brand_icons.py --check；python3 -I scripts/render_brand_icons.py --self-test；python3 -I scripts/generate_sbom.py --self-test|Pass。图标 2/2、SBOM 7/7。|
|根 / baseline、tokens|python3 -I "$D/baseline.py"；python3 -I docs/phase0/workspace/checks/sync_design_tokens.py --check|Pass。只读提取 P0-SETUP.py 的 BASELINES，逐文件重算 SHA-256，6/6 一致。本次只复核指纹。Token 311/81、7 个动效时长、深色块一致。|

### 4.3 界面交互与独立审查

- `bash "$D/gates.sh" shots-1 capture` 调用 `python3 -IB "$D/capture.py"`，exit 0。日志 shots-1/capture.log。基于 T-024、T-025 本机采集脚本，手机取消原有缩放，固定 1×。基线 before/ 41 张，初次复拍 after/ 55 张（首轮证据现存 after-review-1/），其中桌面 47、手机 8。桌面使用正式 dist 及内存事件替身，手机用本机回环模拟应答。仅独立视觉角色读取图像，主控核查文件清单、DOM 与事件结果。
- 首轮 after-review-1/desktop_capture_report.json 记录常规 26 张，capture_report.json 覆盖禁用目录与非整 MiB 配额 6 张，interactions.json 另含 15 张与 26 项交互断言。正反 Tab 焦点、单弹窗、展开 16 格、组合输入和宽限期、17 台设备、配对确认与失败、手动重试、重复完成只发一次、重连监听数、PIN 轮换、禁聊草稿及文件系统阻断均通过。手机端另测 5 次错误后实际等待 60 秒，锁定期按钮禁用、提示获焦，到期旧文案消失且恢复输入。未连接真实手机或同学设备。

### 4.4 首轮双轨终审与整改

主控在集成后执行 `bash "$D/gates.sh" review-pre hygiene`，exit 0。两位独立终审同时只读，结论以文字交回。首轮整体 **Fail**，即使自动检查全绿也不能签收。整改记在原审计组下，不增加 Phase 1 计数。

|首轮|问题|处理与复查要点|
|---|---|---|
|代码 0B / 3M / 1m 中的 M1|B11 单个偏好损坏会让全部服务反复掉线|只把明确匹配受支持键的偏好解码错误作为局部故障，保留通信和修复入口，未读到有效偏好不主动询问。其他解码异常或断线仍关闭旧监听。|
|M2|B01、B10、B11 重连后中继无法停止，仍经中继的连接会误显示聊天输入框|重放现有监听与活动对端的实时层级。确认停服后清空，不恢复邀请、票据或历史路径，保持端点侧禁聊。|
|M3|B14 将宿主的首次时间参考当作停机期限|监听持续到停止，每张邀请独立计时，重新检查签发和加入条件。|
|m1|B09 询问超时后，旧地址的迟到回执会清掉新询问或覆盖名片|分开处理设备发现与当前询问完成，另核对异步命令失败所属的尝试。|
|视觉桌面 0B / 0M / 4m|展开指纹后窄窗操作靠下，发送错误遮住会话操作，群发失败提示重复，空列表仍可点全选|核对区独立滚动，按钮保持可见，错误提示移开并合并，空态隐藏批量选择。|
|视觉门户 0B / 0M / 1m|通过 PIN 后重连提示冲淡了成功反馈|保留 PIN 通过及换码回执，单独展示连接状态，不改变证书核验等级。|

- Rust 的 `impl-rust/relay-fix.{cmd,log,exit}` 收录格式、t022_wave2 的 B9 与只读历史、t026_late_subscriber、t023_full_journey 的中继禁聊与 diff 检查，4/4，exit 0。B9 用 1 ms 票据期覆盖过期、重连、停止、再次重连。
- 桌面按 §4.1 同一组命令复测。初次 `impl-desktop/tests-7.log` exit 1，测试夹具还保留先前成功配对的提示，改为模拟实际导航后计数。`{type,tests,diff,views}-8.log` 均 exit 0，75/75。手机重跑 §4.1 的前两条命令，`impl-portal/{build,tests}-06.log` 均 exit 0，21/21。
- 实时层级复测见 `impl-rust/connection-fix.{cmd,log,exit}`。运行 fmt、core 单测 sync_peer_connection_events、t026_reconnect_replays、t026_late_subscriber 与上项 T022 两项、T023 一项及 diff 检查，6/6，exit 0。2 s 超时保护，依次确认中继与直连同时在线、只有中继、两个都已断开。常规通知继续去重。
- 询问按规范化地址结算，过期回复仍加入附近列表。命令失败按本地递增编号结算。桌面 §4.1 重跑见 `impl-desktop/{type,tests,diff,views}-9.log`，全部 exit 0，78/78，含新增 22 项。覆盖 IPv6 等价表示、旧请求迟到、名片预览及实时中继先于历史直连快照到达。

### 4.5 改后全量重验

`bash "$D/gates.sh" gates-2 all` 整体 exit 0，逐项见 `gates-2/commands.tsv` 与同名 .log，目录、环境和命令同 §4.2。26 个步骤均 exit 0，含工具版本检查与自动生成的门户同步。

|检查|Linux x86_64 重验|
|---|---|
|前端与内嵌门户|Pass。119/119，0 跳过，G1–G14 违规 0，HTML 和 JS 字节一致。会话 484、群发 374、文件 428、手机 385、设置 149 行。|
|根仓|Pass。fmt、默认及 3 组 feature clippy 均通过，606 passed / 0 failed / 0 ignored，licenses ok，ROOT_TREE_ZERO_GUI_OK。|
|桌面壳|Pass。fmt、clippy、20/20，单一 zbus v5.19.0，licenses ok。|
|脚本与基线|Pass。图标检查与 2/2、自测 SBOM 7/7，基线 6/6，设计 Token 311/81、7 个时长及深色块一致。|

`bash "$D/gates.sh" shots-2 capture` exit 0。见 `shots-2/{capture.py,capture.log,commands.tsv}` 与 `after-review-2/`。桌面 49 张（26 + 6 + 17）及门户 8 张全部由清洁视觉会话独立读图。38 项附加桌面交互断言，覆盖旧查询不替换名片、配对操作可点击、错误不遮挡、单条反馈、重连后中继保留禁聊且可签发与停止、偏好损坏不探测但能手动发消息。手机再次自然等待完整 60 秒，验证未核验时 PIN 成功与连接重试可同时呈现。主控 `bash "$D/gates.sh" review-2 hygiene` exit 0。

### 4.6 第二轮双轨结果与追加整改

- 代码 0B / 0M / 1m。38 个受跟踪变更和 3 个新增文件，红线为空。复审者 `git --no-optional-locks diff --check HEAD` 与两份门户生成物 `cmp` 均 exit 0，未发现新增跨平台静态编译隐患。首轮 4 个复现路径已修。B09 尚有同一 IP 在核心队列延迟时重问，旧失败结算新等待的边界。主控对照冻结规格 01 §12（第 287–289 行）复核，另确认需要独立于 3 秒网络窗口的 5 秒界面冷却。
- 视觉桌面 49 张 0B / 0M / 3m，门户 8 张 0B / 0M / 1m。桌面会话 `chat-rejected`、文件页 `publish-unsupported` 两处说明过于技术化，`files-empty-light` 重复页首说明。门户 `connected-dark` 四个状态并列导致重连提示孤行。均作为已有审计组的修订，不重复计入 35 项原始发现。
- 桌面将 3 秒询问窗口和 5 秒冷却分开。点击与回车共用冷却，等价 IP 串行处理。主机命令返回时为已排队的事件预留 1 秒，不提前截断可见窗口。无返回的请求最多保留 30 秒，待处理记录至多 6 条。询问中或冷却中仍能读本地名片。对聊天未发送和不支持发布的场景分别给出可执行的下一步，移除空文件列表的重复说明。冻结错误目录无改动。
- 在 apps/web-ui 重跑 §4.1 桌面的 4 个命令，见 `impl-desktop/{type,tests,diff,views}-10.log` 及 `-11.log`，全部 exit 0。先后 81/81、82/82，最后一轮含新增 26 项。先前有一次启动辅助函数未加载，exit 127，未执行测试，修正调用后取上述实跑结果。
- 手机将固定的空闲与绝对时限置于状态下方，保留 PIN 验证结果、证书核对状态和连接重试反馈。运行 `bash "$D/impl-portal/build.sh"`、`node --test "$D/impl-portal/tests/panel_fingerprint.test.mjs"`、`python3 -I "$D/impl-portal/dom-connected.py"` 均 exit 0，见 `impl-portal/{build,tests,dom-connected}-07.log`。22/22，模拟 WebSocket 重连另测 320、360、390 三种宽度各浅深两色，无溢出，保留完整 64 位指纹。

### 4.7 第三轮集成与双轨复审

`bash "$D/gates.sh" gates-3 all` exit 0。完整命令和每项日志位置见 `gates-3/commands.tsv`，与 §4.2 同一组环境、目录和参数。含版本采集共 26 步，逐项 exit 0。

|检查|Linux x86_64 第三轮结果|
|---|---|
|前端及门户|Pass。类型检查、同步及两份嵌入产物逐字节比对通过，124/124，0 跳过，G1–G14 违规 0。会话 486、群发 374、文件 425、手机 385、设置 149 行。|
|根 7 crate|Pass。fmt、全目标 clippy 和 3 组 feature clippy 零警告。606 passed / 0 failed / 0 ignored，licenses ok，ROOT_TREE_ZERO_GUI_OK。|
|桌面壳|Pass。fmt、全目标 clippy 零警告，20 passed / 0 failed / 0 ignored，单一 zbus v5.19.0，licenses ok。|
|脚本和基线|Pass。品牌图标校验及自测 2/2，SBOM 自测 7/7。P0-SETUP 指纹 6/6，设计变量 311/81、7 个时长及深色块一致。|

`bash "$D/gates.sh" shots-3 capture` exit 0，用时 122 秒。脚本副本、收据与日志见 `shots-3/{capture.py,commands.tsv,capture.log}`。截图与三个 JSON 报告在 `after-review-3/`。共 57 张，桌面 1280×800 有 39 张、760×540 有 10 张，门户 390×844 有 8 张。桌面 26 张常规、6 张定向、17 张交互态均未出现整页水平溢出。附加 42 项桌面交互断言通过，含提前收到失败仍须冷却、冷却后可重问、询问途中能打开名片、迟到失败不覆盖名片。手机端再测 5 次错误和自然到期，解锁时恢复输入且清除旧提示。

复审前 `bash "$D/gates.sh" review-3 hygiene` exit 0，41 个路径处于白名单。主控只按文件名与 JSON、命令记录核对 3 轮门禁和复拍，`python3 -I "$D/receipt.py"` exit 0，见 `review-3/receipt.log`。当时的检查脚本副本在 `review-3/receipt.py`。

|第三轮独立复审|结论与处理范围|
|---|---|
|代码 0B / 0M / 2m|审阅完整差异和新增文件，`git diff --check HEAD`、红线差异与两份生成物 `cmp` 均 exit 0，未发现新增跨平台风险。只读历史只告警一次，重新加载的界面可能只收到不可用快照却显示普通空页。连接拒绝时核心错误事件与命令拒绝也可能各弹一次提醒。分别并入 S2/B11、B03。|
|桌面 49 张 0B / 0M / 4m|可选设备少于上限时仍按上限标全选、失效单条与批量动作同名、配对即发文件没有文件名，归入 B03、B08、B02。剩余一项为 B16/V07 转发与复制路径，维持待 DEC，不放置空入口。|
|手机 8 张 0B / 0M / 1m|指纹不一致后仍可见「留空则保持」一般指引，归入 V12。|

### 4.8 第三轮意见处理

不增 Rust 和 IPC 接口，按原有桌面、门户两个写域收尾。

- S2/B11 让初始快照和错误事件共用一条历史不可用提示。空页不再显示正常无记录文案。服务恢复后清除提示。
- B03 在当前提示有效期内，对普通传输启动错误和同一错误码的零启动拒绝合并显示。两种到达顺序都保留操作建议。部分启动、其他错误、持久提示和配对异常分开验证。新群发移除上一轮普通启动失败提示。没有批次标识时不能保证跨视图、超出提示时限的两条回执相互关联。
- B03 全选按合格设备数显示，超过 10 台才显示上限。B08 批量动作在点击前明确为「清除全部失效记录」。B02 只展示对应配对意图的首个文件名和总数，不显示父目录。长名、控制字符、双向文字和 Windows 路径另测。
- V12 指纹不一致时仅收起「留空」建议，保留同网段风险、关闭页面并核对的指引与完整指纹。
- 桌面在 apps/web-ui 下运行 `node scripts/typecheck.mjs`、`node --test tests/{desktop_recovery,components,contract_parity,relay_invite,static_hygiene,copy_hygiene}.test.mjs`、`git diff --check -- desktop tests`、`wc -l desktop/views/*View.tsx`，均 exit 0。见 `impl-desktop/{type,tests,diff,views}-12.log`，88/88，新增 6 个用例。
- 手机运行 `bash "$D/impl-portal/build.sh"`、`node --test "$D/impl-portal/tests/panel_fingerprint.test.mjs"`、`python3 -I "$D/impl-portal/dom.py"` 均 exit 0。见 `impl-portal/{build,tests,dom}-08.log`，22/22，覆盖正常、锁定、本地核对失败与服务器报告不一致的提示边界。另测手机宽度、短视口和降动效。

### 4.9 第四轮全量验证与终审

`bash "$D/gates.sh" gates-4 all` exit 0。与 §4.2 同环境、同工作目录、同参数，含版本采集的 26 个步骤逐项 exit 0。完整命令及原始日志文件名见 `gates-4/commands.tsv`，同目录保留各项 .log。

|检查|Linux x86_64 结果|
|---|---|
|前端与内嵌门户|Pass。typecheck、--sync-portal、--check-portal、测试 130/130，失败、跳过与 G1–G14 违规均 0。会话 486、群发 376、文件 425、手机 385、设置 149 行。|
|根 7 crate|Pass。fmt、全目标 clippy、3 组 feature clippy 零警告，606 passed / 0 failed / 0 ignored，licenses ok，ROOT_TREE_ZERO_GUI_OK。|
|桌面壳|Pass。fmt、全目标 clippy 零警告，20 passed / 0 failed / 0 ignored，单一 zbus v5.19.0，licenses ok。|
|图标、SBOM 与基线|Pass。图标校验和 2/2 自测，SBOM 7/7 自测，P0-SETUP 6/6 指纹，设计变量 311/81、7 个时长与深色块一致。|

`bash "$D/gates.sh" shots-4 capture` exit 0，用时 124 秒。脚本副本、命令和日志见 `shots-4/{capture.py,commands.tsv,capture.log}`。本轮截图与 `desktop_capture_report.json`、`capture_report.json`、`interactions.json` 均在 `after/`。共 59 张，桌面 1280×800 有 40 张、760×540 有 11 张，手机 390×844 有 8 张，覆盖浅深主题和交互态。桌面常规 26 张、定向 6 张、附加交互 19 张，49 项交互断言通过。核实了配对前只显示首个文件名、不暴露父目录，按可选数显示群发范围，区分单条和批量清除，两种回执顺序下启动失败只提醒一次，历史不可用及恢复时提示随之改变。门户指纹不一致后禁止 PIN 输入、隐藏留空建议、保留风险提示。连续输错 5 次后自然等待 60 秒，锁定提示可见，到期恢复输入。

`bash "$D/gates.sh" review-4 hygiene`、`python3 -I "$D/receipt.py"` 均 exit 0。见 `review-4/{commands.tsv,redlines.log,receipt.log}`。终审时共 41 个改动路径，四轮门禁与复拍记录一致。两名独立只读评审并行，主控和代码评审未读图片。

|第四轮终审|范围与结论|
|---|---|
|Final-Code-Auditor 0B / 0M / 0m|复核全部 38 个受跟踪变更及 3 个新增文件。独立执行 `git --no-optional-locks diff --check HEAD`、受保护路径 `git diff --stat HEAD -- …`、两份门户产物 `cmp` 均 exit 0，独立记录见本次评审会话。未发现新增生产 unwrap、expect、panic、unsafe，未见冗余 Box::pin、平台导入或 CRLF 隐患。Rust 1.101.0 和非 Linux 平台仅静审。|
|Final-Visual-Judge 桌面 0B / 0M / 2m|逐张审阅 51 张原图。`desktop-760-conversations-list-light.png` 的导航显示两条未读，常用设备行没有对应计数。`desktop-1280-files-light.png` 和 `desktop-760-files-light.png` 缺少单文件转发动作，已归入 B16 / V07，待决策后再开放。|
|Final-Visual-Judge 门户 0B / 0M / 0m|逐张审阅 8 张原图，包含指纹核对失败、明文提示与 PIN 锁定。倒计时与交互由采集脚本单独验证。|

**未读计数补验**。打包后执行 `python3 -IB "$D/check_unread.py"` exit 0，原始记录见 `review-4/unread.log` 和 `review-4/unread.exit`。Chrome 760×540 模拟两条来信，最近会话查询累计从 1 次增至 3 次。原截图的模拟端未回送最近会话快照。快照到达前导航为 2，三行分别为 0、0、0。补送 `recent_conversations_snapshot` 后导航仍为 2，三行变为 0、1、1。快照滞后或缺失时仍可能不同步，保留 MINOR，不据模拟结果推断实机延时。终审时 DESIGN §6 已增 16 条，补验后再记 1 条，合计 17 条。

### 4.10 Linux 打包、隔离冒烟与交还检查

`bash "$D/gates.sh" package-1 package` exit 0。三步均来自本次特性分支工作树，原始命令、目录、耗时和退出码见 `package-1/commands.tsv`。

|命令与日志|Linux x86_64 结果|
|---|---|
|`bash scripts/package_linux.sh` · `package-1/package.log`|Pass，exit 0，46 秒。前端 130/130，无跳过。离线锁定 release 编译零警告，SBOM 许可检查无违规。4 个图标、4 份合规文档均通过，ldd 127 条链接、缺失 0。|
|`env DISPLAY=:0 dbus-run-session -- python3 -I "$D/smoke.py"` · `package-1/smoke.log`|Pass，exit 0。用 dpkg-deb -x 解至临时目录，包内二进制与 release 哈希一致。隔离 HOME、XDG、数据和接收目录、端口与会话，不操作宿主已有实例。activate.sock 0o600，ipc/ 0o700，二开 exit 0（32ms），SIGTERM exit 0（32ms），残留进程 0，所查 247 B 日志未检出秘密泄漏，全程 1549ms。|
|`python3 -I "$D/artifacts.py" "$D/package-1"` · `package-1/artifacts.log`|Pass，exit 0。另核包元数据、文件散列、图标、文档、动态库及冒烟结果。|

产物 `target/dist/linux/gridyard-desktop_0.1.0_amd64.deb` 共 8604766 B，SHA-256 为 `c7af3b419a9edffd8e2cd9d069488e2605bb26e35c0cb6b527db65820e0ea471`。同目录留存 `deb-report.json`、`sbom.json`。未安装到系统。

交接单先于看板定稿。最后用 `python3 -I "$D/update-status.py"` 更新看板顶部四行和 §1.3，执行 `bash "$D/gates.sh" hygiene-final hygiene` 检查红线、暂存区、白名单、换行及差异，执行 `python3 -I "$D/summary_checks.py"` 复核收据、任务卡原文和生成物。原始命令、退出码和检查结果见 `hygiene-final/{commands.tsv,redlines.log,diff-check.log,status.log,delta.log,summary.log,summary.exit,update-status.exit}`。

**交还检查 Pass**。看板更新、卫生检查四步及收据复核均 exit 0。39 个受跟踪变更与 3 个新增文件全部在白名单内。任务卡正文、红线和暂存区差异均为空，STATUS §2 起逐字一致，门户两份嵌入产物与构建输出逐字节一致。

## 5. 体验自检

### DESLOP_REVIEW 自检回执
- 视口截图核验：1280×800 [Pass] | 760×540 [Pass] | 门户 390×844 [Pass]
- 文案/术语（G1–G3, G9–G10, G14，无“安全”，G2 允许 `/`）：Pass
- 视觉/Token/图标（G4–G6, G13，单主按钮，G5 允许布局/断点 `px`）：Pass
- 层级/行为（G7–G8, G11–G12，指纹默认折叠，离线不锁死，未配对拖入待发）：Pass
- 文件管理 B18 专项（扁平分区、无主填充按钮、失效诚实态、平铺落盘）：Pass（限这四项与冻结范围内的检索、定位、清记录。完整清单中的单文件转发、复制路径仍缺失，见 §6）
- 5 类高危异常流覆盖（未做 63 格机械断言）：身份不一致锁定时双完整指纹、离线立即拒绝与超时保稿、文件系统不支持无覆盖发布时仅换目录、中继禁聊保稿、PIN 连错 5 次等待 60 秒及 HTTP 风险确认。HTTP 弹窗内 HTTPS 地址带端口、无二维码，确认默认禁用。离线超时为状态机测试，未实测校园掉线延时。
- 回写 DESIGN.md Anti-Patterns 条目：新增 17 条

交互断言由本机采集脚本执行。仓内新增的桌面回归和门户面板测试可随原 `node --test` 命令执行。既有 G1–G14 检查、图标源、品牌和设计变量未放宽或更改。

## 6. 待负责人拍板的架构级优化建议

本次新增 2 组。均未改动冻结接口、夹具、错误码或决策。如果获批，先在决策登记表明确授权与边界，再签发新卡。

1. **审计 B16 / V07，文件管理中的转发与复制单文件路径。** 现有受控入口可定位、可复制接收目录，缺少基于记录重新授权单文件的通道。建议由 Rust 按记录 ID 再检查接收根目录、文件存在性与实际指向，显式操作后交给群发待发列表或本机剪贴板。需拍板权限范围、路径披露及失效反馈。当前不在前端拼装路径、不泄漏绝对路径、不启动文件、不删除磁盘文件。
2. **审计 B17，群发部分启动后的逐设备重试。** 当前全部未启动可准确报错并保留文件，部分启动只能看到已创建的传输。请求、目标和会话缺少稳定的批次关联，不能凭时间顺序推测失败对象。建议在获批后定义批次与逐目标结果、重试幂等边界，只补发明确未启动的目标。该编号与产品 B17「桌面向手机下载」无关。

既有 DEC-016 GA 方案与 Windows 03 §8 全局互斥量 A/B 继续待裁，不计入本次新增项。1.0 中继端点禁聊、五入口 56px 导航、常用与附近双页签、常规完整指纹默认折叠、离线可发、未配对拖入先配对、手机门户默认关闭均保留，未开放下载。

## 7. 覆盖边界与交还

- **Blocked** 既有校园 P0-A、Windows/macOS 外部宿主及 iOS Safari 需要对应环境，本轮无实机结论。**NotRun** 本轮未切机、未复跑远端三端 CI、未实跑 Rust 1.101.0，未执行 `dpkg -i` 或系统升级，未重跑大文件压力、独立 Oracle 或外部网络验收。未作 Pivot。
- 现有询问事件只有地址，命令失败回调可按本地编号归属。同一 IP 的请求已串行，正常等待、冷却和事件宽限期内均有保护，名片在询问时仍可查看。若事件在命令返回的宽限期或 30 秒保留上限之后才抵达，且此时已向同一 IP 发起新询问，仍无法从协议确定它属于哪一轮。分页已收窄内存，精确总数仍需遍历符合条件的数据。动态视觉证据来自浏览器与模拟数据，壳进程冒烟不代替 WebKitGTK 实机交互验收。
- 仅保留特性分支工作树，未暂存、未提交、未推送、未合并、未变基。验收前保留三个新增文件及两个自动生成的门户文件。日志、截图与产物留在被忽略目录，未加入版本管理。
