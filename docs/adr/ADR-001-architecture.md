# ADR-001：GridYard-Next 零沉没成本重构技术架构总方案（v1.2 收口版）

- **文档版本与状态**：**v1.2（B1–B6 与第二轮 R1–R3/C1 红队查收问题全量文档闭环版；非实施授权，须经 Phase 0 实测签收与用户正式批复后进入业务编码）**
- **生成日期**：2026-12-13
- **适用仓库**：`/home/gy_ubuntu/QT_Code_gy/GridYard-Next`（净室重构新仓；同步镜像至旧仓 `.local.md`）
- **修订依据**：
  - 前置草案（v1.0）：`GridYard零沉没成本重构技术架构总方案-ADR草案-20261213.local.md`（SHA-256：`02784221798b8e165fd7e8a8a90d2a75d736e9b5011cdf84b7313abab86776ee`）
  - 首轮与次轮独立查收交接：[GridYard重构方案查收结论与打磨交接-20261213.md](file:///tmp/gridyard-architecture-acceptance-EbAUrLth/GridYard重构方案查收结论与打磨交接-20261213.md)、[GridYard-Next-v1.1快速只读复查交接-20261213.md](file:///tmp/gridyard-next-v11-handoff-hAGYCu0T/GridYard-Next-v1.1快速只读复查交接-20261213.md)（闭环详情见 [../reviews/B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md)）
  - 业务基线参考：[需求规格说明书.md](file:///home/gy_ubuntu/QT_Code_gy/GridYard/GridYard/doc/课程交付/需求规格说明书.md)

---

## 第 1 章 真实产品定位与不可妥协的业务不变量

### 1.1 五大真实选型硬锚点

脱离旧仓 C++/Qt 历史包袱后，新架构由以下 5 项产品定位与工程现实共同决定：

1. **全桌面一等公民 + 局域网免安装 Web 互传**：
   - 桌面客户端完整覆盖 **Windows + Linux + macOS** 三端一等公民体验；
   - 手机、访客或未安装客户端的设备通过**局域网浏览器扫码/输入一次性 PIN 即可直接与桌面端互传文件与文本**，一期无需另行维护原生 Android/iOS 安装包（核心层保持无 UI 边界以预留移动端 FFI 复用能力）。
2. **极端校园网络覆盖与严格留域**：
   - 既支持“有校内独立协调/中继服务器”，也**必须将“完全没有校内服务器部署权限”作为一等场景**；
   - 严守“**业务数据与控制信令不出校园网、断外网纯内网可用**”边界——零公网控制面、零公网 STUN、零公网中继（DERP/public relay）、零公共 pkarr/DNS、零外部遥测。
3. **现代精致 UI + 轻量化常驻托盘**：
   - 追求低常驻内存、小安装包与快速响应的托盘后台收发体验，在 Phase 0 实机验证三端宿主（含 Linux X11/Wayland 中文输入法与托盘、macOS 本地网络权限、目标浏览器 HTTPS 安全上下文）。
4. **清晰的无争议开源许可与第三方合规边界**（**B4 收口**）：
   - **GridYard-Next 自有原创源代码采用 `MIT OR Apache-2.0` 双重许可**（终结旧仓 `LICENSE` 前后矛盾）；
   - **第三方组件、系统运行库与桌面浏览器引擎严格遵守各自上游许可证**（包括 Linux WebKitGTK/WebKit 的 LGPL/BSD 条款、或切换 Electron 时的 Chromium 上游许可），发行前必须通过 `cargo-deny`、npm 许可清单与随包 SBOM 门禁。
5. **顶级编码 Agent 主导全量重构**：
   - 主要实现者是编码 Agent；将宽松研发预算投入到**强机器反馈环、冻结规格契约与独立不可篡改的黑盒验收 Oracle** 中。

### 1.2 必须完整保留的 SRS 业务与安全不变量

源自 [需求规格说明书.md](file:///home/gy_ubuntu/QT_Code_gy/GridYard/GridYard/doc/课程交付/需求规格说明书.md)，任何实现必须严格遵守：

- **零账号上手与 1 秒互见**：广播/组播可达的同网段内，启动 ≤1 秒完成互见，无需注册账号与配置服务器地址（G3、NFR-P5）。
- **接收者知情决定权**：接收前明确展示发送方身份/信任态、文件名、大小、目录根层预览，由接收者主动接受或拒绝；自动接受默认关闭（FR-B5-04/06/07）。
- **并发同名绝不覆盖**（**B3 收口**）：接收目标已存在时按 `name (n)`（单文件保扩展名、目录不加后缀）避让；底层必须采用 OS 内核级无覆盖原子原语或明确等价硬链原语（见第 4 章模块 4），**严禁采用协作式应用锁降级或覆写型 `rename()`，不支持原语的文件系统必须 fail-closed 报错拒绝并提示更换本地目录**（FR-B5-09、D-6）。
- **输入与完整性底线**：严防路径穿越（相对路径归一化逃逸及平台非法保留名直接拒收）、逐文件摘要校验失败立即拒收并清理当前 `.part`、完整支持零字节文件与空目录占位；**v2 收紧**：取消 v1 中空摘要跳过校验的历史豁免。
- **多文件部分保留契约与四级完成确认**（**B2 收口**）：多文件/目录传输中途失败或取消时，**不回滚此前已完成发布的文件**，仅清理当前半成品并如实说明部分结果（SRS:588, 631–633, 844）；`TransferDoneAck` 绝不触发跨文件回滚。同时严守四级完成边界：**① 请求受理 → ② 本地写缓冲与排空 → ③ 对端逐文件无覆盖原子发布且可见 → ④ 对端整单确认**，未获 ④ 绝不向用户宣称“对端已完整保存”。（注：**目录可见性与断电耐久分开承诺**，底层尽最大努力 `fsync`/`F_FULLFSYNC`，但不对任意磁盘缓存/网络挂载作无条件掉电不丢数据保证。）
- **独立群发与隐私隔离**：一对多群发共享一次准备清单，各目标独立授权、独立进度与终态，离线目标自动剔除且不虚造历史；**严禁向任一接收方披露本次群发的其他目标设备或任务信息**（FR-B4-13）。
- **聊天语义边界**：文本聊天不虚报对方已读；发送端仅在本地成功写出后按“已发送（Sent）”落库，发送失败仅留界面失败态（FR-B3-05、ADR-007）。对于“E2E 加密后是否允许聊天走校内/临时中继”，采用**默认优先直连、策略显式开关控制**边界，绝不在无加密通道上静默转发聊天。
- **信任表与历史库物理隔离**：`trust_pins.json`（配对公钥指纹与服务端 TOFU 锚点）与 SQLite 历史库物理隔离且四态严禁折叠（`TrustedMatch` / `TrustedMismatch` / `NotPaired` / `StoreCorruptOrUnreadable` fail-closed），满足历史库损坏仍可安全传输（NFR-R4）及业务备份导出天然排除私钥、身份密钥与信任表（DEC-11）。
- **统一停机次序**：进程退出按**停止新接入 → 网络/传输任务有界超时排空与显式汇合 → 存储 FIFO 队列排空 → UI 销毁**收敛。

### 1.3 分期克制原则

| 阶段 | 目标与纳入范围 | 明确克制/暂不纳入 |
| :--- | :--- | :--- |
| **Phase 0（前置定型门）** | 校园实网拓扑/ACL/IPv6/AP 隔离摸底；Win+Linux+macOS 宿主门 + 真实目标浏览器安全门；RPK+`yamux` / 三端 `fs_atomic` / `axum` 流式上传微原型 | 不写完整业务代码；若 Tauri Linux 未过门，Pivot 至 Electron 并**必须跑完同等全套复验**后才算通过 |
| **Phase 1（核心闭环 v1.0）** | 完整落地 SRS S1–S4、3 GB 原文件偏移断点续传 + 独立块 `zstd` 压缩、Ed25519 RPK + `trust_pins.json`、五级智能连通引擎（含一键临时 Peer Relay）、局域网免安装 Web 互传（B1 选项 A）、SQLite 历史/迁移、独立 `gridyard-server` | 不含跨设备自动历史同步、离线漫游队列、多人群聊；Web 门户一期不支持断点续传 |
| **Phase 2（校园治理与富交互）** | 独立服务端分区目录（房间/课题组/白名单/限流配额、TCP 443 + WSS 443）、聊天图片/剪贴板/富文本与局域网多人群聊 | 仅在 Phase 1 稳定后按需求触发，保持协议字段前向兼容 |
| **Phase 3（按需审慎评估）** | 可选局域网已配对设备间增量历史同步 / 短时宿主离线暂存 | 若实测校园用户仍以“即时交接+轻交流”为主，为防冗余可直接永久不实施 |

---

## 第 2 章 宏观技术栈决策与多语言综合对比（含编码 Agent 视角）

### 2.1 总体组合拍板

> **最终选型**：**独立无 UI Rust 核心与服务端（`gridyard-proto` + `gridyard-fs-atomic` + `gridyard-net` + `gridyard-storage` + `gridyard-web-portal` + `gridyard-core` + `gridyard-server`）+ TypeScript 共享前端（React 19 / Vue 3 + Tailwind CSS + Zod）+ Tauri 2 三端桌面宿主（保留 Electron 零核心返工逃生舱）**。

**选型逻辑**：
1. **Rust** 承担全部高并发网络、五级连通引擎、密码认证、3 GB 流水线、三端无覆盖原子系统调用、内嵌 `axum` Web 门户与 SQLite 存储：靠编译器所有权与枚举穷尽把大量并发/生命周期错误拦截在编译期，同时避免 OpenSSL 动态库分发复杂度并控制常驻内存。
2. **TypeScript** 承担**桌面 UI 与局域网免安装 Web UI 的共享前端**：一套界面组件同时覆盖三端桌面与手机/访客浏览器。
3. **Tauri 2** 作为轻量宿主（Win WebView2、macOS WKWebView、Linux WebKitGTK + `linux-ksni`）。核心彻底不依赖 `tauri` crate；若 Phase 0 证明 Linux WebKitGTK 无法满足体验门，触发 Pivot 至 Electron 并对新宿主完成同等三端验收，核心业务逻辑零重写。

### 2.2 六大候选整栈横向对比

| 评估维度 | 1. Rust 核心/服务 + TS 前端 + Tauri 2（首选） | 2. Go 核心/服务 + TS 前端 + Wails v3 | 3. 全栈 C#（.NET 9+ NativeAOT + Avalonia） | 4. 全栈 TS（Electron + Node.js） | 5. Flutter（Dart）+ Rust 核 / 纯 Dart | 6. 纯 C++23 + Qt 6 / Slint / Rust+Qt(R2) |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **Win + Linux + macOS + 免安装 Web 共享** | **极佳**：桌面与 Web 门户共享 TS 前端；Tauri 支持三端 | **极佳**：同享 TS 前端；Wails v3 支持三端，受 Linux GTK4/WebKitGTK 6.0 生态约束 | **割裂**：桌面三端原生好，但**免安装 Web 端须另写一套 TS 页面** | **佳**：全 Web 共享；跨三端桌面一致性极高 | **割裂**：Flutter Web（WASM）首屏重，不适合手机局域网扫码即用 | **割裂**：Qt/Slint 无法共享给手机浏览器免安装 Web 互传 |
| **托盘 / IME / 无障碍 / 包体** | Win/macOS 优秀；包体小、空闲内存低；**Linux 须过 Phase 0 门**（Electron 作等效可替代逃生舱） | 同左（受 Linux WebKitGTK 约束）；Go 交叉编译省心 | 零 WebView、NativeAOT 启动快；**Linux 官方明确 AT-SPI2 无障碍支持残缺** | 桌面一致最稳（自带 Chromium）；**空闲内存 120–250+ MB、包体 70–150+ MB** | 自绘像素一致；需维护第三方托盘/拖放插件与 AppImage 路径适配 | Qt 桌面稳但 OpenSSL/AppImage 捆绑重；Slint 复杂控件生态小 |
| **原创许可与第三方合规** | 原创 `MIT OR Apache-2.0` 清洁；**系统 WebKitGTK 含 LGPL/BSD、macOS/Win 受 OS WebView 条款约束，须做 SBOM（见 B4）** | 原创 BSD-3/MIT；同受系统 WebView 条款约束 | 原创 MIT；Linux `SslStream` 仍依赖系统 OpenSSL 3 | 原创 MIT；须随包履行 Chromium 全部第三方声明 | 原创 BSD-3；需审计引擎依赖 | Qt 强依赖 LGPLv3 合规；Slint Royalty-free 2.0 强制署名与付费 GUI 测试条件 |
| **网络/穿透/3GB 性能** | **顶级**：Tokio + `rustls` RPK + `yamux`/`quinn` + SIMD `blake3` + `zstd` + 精确原子调用 | **顶级且迭代极快**：`net`/`crypto/tls` + `quic-go` + goroutine | **优秀**：`System.IO.Pipelines` + `CancellationToken` 模型极佳 | **较弱**：大文件与 `renameat2`/`renamex_np` 仍需原生扩展 | 纯 Dart 生态偏弱；接 Rust 需维护桥接代码 | C++ 生态成熟但内存安全自理；**R2（Qt+Rust）双重税最差** |
| **编码 Agent 主导开发特征** | 编译期捕获所有权、并发与 `Result` 遗漏；**须以 lint 禁止 `Arc<Mutex<>>`/`.unwrap()` 及裸 `select!` 取消陷阱** | 语法简单、编译快；**但 goroutine 泄漏与数据竞争易逃过常规编译与普通单测** | 类型系统强、取消传播清晰；双前端（XAML+Web）增加同步负担 | TS 熟练度高；**易用 `any`/断言逃逸且易混淆渲染与后端信任边界** | 多一层代码生成桥接增加排查链路 | C++ 的 UB、线程亲和、析构悬空编译期静默放行，Agent 重构风险最高 |

---

## 第 3 章 核心专题：校园网 AP 穿透与复杂隔离可达性最佳方案

### 3.1 解构校园网所谓的“AP 隔离”：四类本质不同的网络场景

1. **假性隔离（广播/组播受限，但 L3 单播互通）**：无线控制器滤除 `255.255.255.255` 与 mDNS，但两端 IPv4 单播或 **高校 CERNET2 IPv6 全局单播** 可路由互通。带外交换地址后即可直连，无需中继。
2. **校园多级 NAT / 宿舍自接路由器 NAT / 状态防火墙**：阻断主动入站建连，允许双方出站 UDP/TCP。可通过**双向协同打洞**建立直连。
3. **软性二层 AP 客户端隔离**：AP 丢弃同 BSS 无线客户端间 L2 帧，但允许终端上行到达网关、有线校园网或（若网关未设 L3 同段 ACL）L3 Hairpinning。当存在至少一台**两端均能触达且经用户授权开启的非隔离有线节点**时，即可由该节点作中继桥梁。
4. **硬性全隔离（L2 AP 隔离 + L3 ACL 禁横向互访 + 无共同可达辅助节点）**：物理与策略层完全阻断。**任何合法软件在严守留域且不做欺骗/注入攻击的前提下均无法穿透**——必须诚实给出已知观测事实并引导人工替代方案。

> **B6 与 R3 留域与诊断严谨性声明**：
> - **全局 IPv6 留域边界**：高校双栈环境下获得全局 IPv6 地址，**并不自动证明路由一定停留在校内**。即使 `traceroute` 可见跳点未出现外部公网跳，也只能说明**“本次可见路由未观察到外部跳点”**（不能排除隐式/静默跳、隧道或非对称回程路径）。因此，校内 IPv6 前缀白名单属于**准入策略，而非严格物理留域证明**；未经足够网络侧依据确认的路径一律标为 **“留域未知”**，受用户显式“允许/阻止未知路径”策略约束，绝不伪称为“已证明未出校园网”。
> - **探测礼貌与权限**：所有连接与端口探测仅面向**用户主动选定或获准目录返回的目标设备**，受固定并发、包速率（例如打洞探测 `≤ 32 pkt/s`）与超时预算（例如 `≤ 3s`）约束，绝不做全网段扫描或以“规避防火墙安全监测”为设计导向。
> - **诚实诊断边界**：单靠超时**无法区分** AP 隔离、上级 ACL 拦截还是对端主机防火墙阻断。终端诊断只汇报**已观测事实**（如“本次发现无应答”“直连 TCP 超时”“未配置可用临时中继或校内服务器”）与**可能原因/未知**，绝不臆断根因。

### 3.2 六大标杆项目横向借鉴对比

| 标杆项目 | 可借鉴核心机制 | 须回避的局限 |
| :--- | :--- | :--- |
| **Tailscale** | `magicsock` + `DISCO` 多路径探测、有界端口喷射打洞、**Peer Relays（内网非隔离节点互助中继）** | 依赖外部控制面/账号与 root/管理员 TUN 虚拟网卡，违背零账号免提权与断外网自治 |
| **EasyTier** | 纯 Rust 去中心化多协议回退（UDP/TCP/WSS/QUIC）与节点互助代理 | 依赖虚拟网卡驱动与整网转发，GridYard 只需纯用户态应用层连通 |
| **iroh** | `noq` QUIC + QAD 探测 + Ed25519 公钥身份 + HTTP/1.1 Upgrade 私有 relay | `N0`/`N0DisableRelay` 含公共查找；禁 UDP 时被迫全走 relay；`iroh-blobs 0.105` 非生产质量且导出覆写 |
| **rust-libp2p** | `AutoNAT v2` 逐地址核验、`Circuit Relay v2` 配额/TTL 限流、**`DCUtR` 经中继协同升级直连** | 框架过重、绑定 Multiaddr/Swarm；但三件套协议思想极适合轻量自研复刻 |
| **Syncthing** | 本地与全局发现分离 + 私有 Relay 池 | 偏重后台同步，缺乏交互式接收前确认与单次任务取消 |
| **LocalSend & croc** | LocalSend 的零配置局域网互见体验；**`croc` 的 SPAKE2 PAKE 短口令零知识配对** | LocalSend 无力跨 AP 隔离；`croc` 默认依赖公网中继 |

### 3.3 拍板：GridYard 五级智能连通引擎（`gridyard-net`）

```text
  发现候选 (UDP双脉冲 + mDNS + 邀请码/目录) ──► 收集 [校园合规IPv6/多网卡IPv4 + 端口]
                                                        │
     ┌──────────────────────────────────────────────────┴──────────────────────────────────────────────────┐
     ▼                                                                                                     ▼
[Tier 0: 双栈并发直连竞争 (Happy Eyeballs)]                                               (直连超时/被NAT或策略阻断)
  • 优先尝试符合校内前缀策略的 IPv6 与本地 IPv4 候选                                                        │
  • 并发竞争 TCP+TLS 1.3+yamux (禁UDP校园网主力) 与 QUIC/quinn (UDP通畅且无丢包HoL时启用)                ▼
                                                                                          [Tier 1: DCUtR 协同打洞 + 有界端口探测]
                                                                                             • 仅在存在任意双方可达且获准的辅助节点
                                                                                               (Peer Relay 或校内服) 时启用反射与同步信令
                                                                                             • 双向同时 UDP/QUIC 穿孔；对称 NAT 下采用
                                                                                               严格包速率与时间预算内的有界端口碰撞
                                                                                                           │
                                                                                                   (直连与打洞均未建立)
                                                                                                           ▼
                                                                                          [Tier 2: 校园 Peer Relay (条件化无服务器互助)]
                                                                                             • 前提：至少存在一台两端均可 TCP 触达、未受隔离、
                                                                                               且由其使用者显式授权开启【临时中继宿主】的节点
                                                                                             • 配额保护(限速/连接上限/TTL自动过期)
                                                                                             • 仅转发单层 E2E TLS 1.3 密文，零落盘
                                                                                                           │
                                                                                                   (无临时宿主但有获准校内服)
                                                                                                           ▼
                                                                                          [Tier 3: 独立校内服务器 gridyard-server]
                                                                                             • 同源码无头部署，监听 TCP 443 + 可选 WSS 443
                                                                                             • 分区目录治理 + 双角色一次性原子票据
                                                                                             • 单层 E2E TLS 1.3 密文透传，fail-closed
                                                                                                           │
                                                                                                       (所有可用路径耗尽)
                                                                                                           ▼
                                                                                          [Tier 4: 诚实物理观测汇报与合规引导]
                                                                                             • 汇报已观测事实(如“广播无响应/直连超时/无可用中继”)
                                                                                               与可能原因(AP隔离/ACL/本机防火墙)，不臆断确定根因
                                                                                             • 引导：请两端均可访问的有线电脑开启【临时中继】
                                                                                               或改用系统便携热点直连 (不自动抢占网卡做Wi-Fi Direct)
```

### 3.4 八类校园场景下的五级连通能力速查

| 校园场景 | 发现/定位 | 文件传输（Tier 0–4） | 聊天（默认直连优先；支持显式策略开启 E2E 中继） |
| :--- | :--- | :--- | :--- |
| **1. 同广播域且互通** | UDP 广播 + `mdns-sd`（≤1s） | Tier 0 直连（TCP/TLS 或 QUIC） | Tier 0 同复用连接直聊 |
| **2. 广播过滤、L3 互通** | 邀请码/二维码、IP/目录 | Tier 0 候选遍历直连 | Tier 0 同复用连接直聊 |
| **3. 跨 VLAN 仅放少数端口** | 目录（443）/邀请码 | 端点端口通则 Tier 0；否则 Tier 3（TCP/WSS 443） | 直连通则直聊；否则按授权走 E2E 密文中继 |
| **4. 禁 UDP、TCP 可用** | 邀请码/TCP 目录（零 UDP） | **Tier 0 TCP+TLS 1.3 直传（无需中继）** | **Tier 0 TCP+TLS 1.3 直聊** |
| **5. 宿舍/多级 NAT 阻入站** | 辅助节点/目录交换候选 | **Tier 1 DCUtR 协同打洞**；失败退 Tier 2/3 | 随 Tier 1 打洞后直聊；否则按策略处理 |
| **6. AP 隔离+无校内服务器** | 邀请码/临时宿主房间码 | **仅当存在双方均可达且已授权的有线临时宿主时**走 Tier 2；否则 Tier 4 | 同左（受 Peer Relay 低带宽配额保护） |
| **7. 断外网纯内网** | 全内置（广播/mDNS/邀请码/内网服） | **100% 可用**，零公网包 | **100% 可用** |
| **8. 无任何共同可达路径** | 历史离线视图 | **Tier 4 汇报观测事实并明确失败** | **明确失败**（保留历史可读） |

---

## 第 4 章 九大核心模块多方案对比与最佳组件选型（Win + Linux + macOS + Web）

### 模块 1：核心并发架构
- **拍板**：`crates/gridyard-core` 采用 **Tokio Actor + 有界 `mpsc` 通道**，零 GUI 依赖，`#![forbid(unsafe_code)]`。

### 模块 2：传输承载与多路复用（**B5 收口**）
- **拍板**：`TransportStream` 抽象层以 **TCP + `rustls`（TLS 1.3）+ `yamux`** 为第一主力，UDP 畅通时并发竞争 **`quinn`（QUIC）**，严控出口下挂 **`WSS over 443`**。
- **精确技术边界**：`yamux` 在单条 TCP 连接上提供**应用层多流并发调度与公平复用**（消除控制流与聊天流在应用队列里的互相阻塞，取代旧连接 glare 裁决），**但不能消除底层 TCP 丢包重传造成的传输层队头阻塞（HoL）**——仅在 UDP 畅通切换到 `quinn` QUIC 时才获得传输层无 HoL 收益。

### 模块 3：安全双配置架构（**B1 收口——已按用户选项 A 锁定**）

必须将**原生端到端协议**与**局域网浏览器免安装门户**的安全模型彻底分开，绝不混用证明关系：

| 维度 | 配置一：原生 P2P 与独立服务端（`gridyard-net`） | 配置二：局域网免安装 Web 门户（`gridyard-web-portal`，选项 A） |
| :--- | :--- | :--- |
| **传输与身份基础** | **TLS 1.3 RFC 7250 Raw Public Key（`rustls 0.23`）**：双方仅凭 32 字节 Ed25519 裸公钥完成双向认证（零 X.509 过期与 OpenSSL 依赖）。 | **独立桌面终点**：明确定位**本地桌面端自身就是 Web 互传的应用层终点**（Phase 1 Web 端仅支持“浏览器 ↔ 本地桌面端”直传，不借桌面端转接远端而虚称跨跳 E2E）。 |
| **传输加密与页面可信源** | 全程强制双向 RPK TLS 1.3；中继节点仅见不透明密文。 | **默认档（HTTPS 自签 + 完整指纹核验，R1 收口）**：内嵌 `rcgen` 生成绑到本机 LAN IP SAN 的本地自签 X.509 证书（纯 Rust `rustls`，零 OpenSSL），满足浏览器 Secure Context；桌面端弹窗同时展示二维码与该证书的 **完整 DER SHA-256（64 位小写十六进制，按 `4×16` 分组）**。用户在浏览器点击信任继续后、**输入 PIN 或上传任何文件前，必须在浏览器证书详情中核对完整 SHA-256 指纹与桌面界面完全一致**（指纹不匹配须立刻中止并拒绝提交 PIN）。若特定手机浏览器无法查看自签证书指纹，则该浏览器的“首次可信引导”记为 **`Blocked`**（不得宣称防中间人，须更换可核验浏览器或由用户显式降级为未核验兼容档）。<br>**可选兼容档（HTTP，默认关闭）**：须在桌面端通过**显式红字确认弹窗**开启，明确披露：LAN 明文 HTTP 非 Secure Context（`crypto.subtle` 不可用）、无加密且不防同网段主动篡改/嗅探，仅限可信近距离临时互传。 |
| **首次配对与准入** | 未配对设备走 KDE 式完整指纹核对或一次性 **SPAKE2 PAKE** 短口令验证，通过后写入 `trust_pins.json` 四态锁定。 | 一次性 **6 位随机 PIN + 128 位作用域 Session Token**（PIN 连续错误 **5 次即锁定 60 秒并作废轮换当前令牌**）；严格校对 `Host` 与 `Origin` 白名单（防跨站请求伪造与 DNS 重绑定）；WebSocket 升级须携带有效认证令牌；闲置 15 分钟自动过期，支持桌面端一键吊销全部分发会话。 |

### 模块 4：3 GB 大文件流水线、断点续传与三端原子无覆盖发布（**B2 + B3 收口**）

1. **压缩、校验与偏移定义（B2 收口）**：
   - `offset` 一律定义为**原始未压缩文件的字节偏移（`0..file_size`）**；
   - `zstd`（1–3 级，按文件头/后缀跳过已压缩媒体归档）严格按**独立分块（per-chunk）**压缩：每个 `DataChunk` 独立解压并核对未压缩块字节的 `chunk_blake3(32B)`，从而保证任意块边界均可独立校验与断点恢复；
   - 全部块写入 `.part` 完毕后，另行计算整文件 `blake3_root` 与 `TransferReq` 清单核对，通过后方可执行原子发布（明确区分“逐块校验”与“全文件发布前总校验”）。
   - **续传错配防线**：`.part.meta` 持久化绑定 `(manifest_id, file_index, file_size, chunk_size, blake3_root)`；续传恢复前发端校验源文件的 `(size, mtime_ns)`，若源文件在断连期间已被修改则 `manifest_id` 变化，收端直接拒绝接续并重新开始。
2. **明确分离原生与 Web 半成品生命周期（B2 收口）**：

| 触发事件 | 会话终态 | 原生 P2P 磁盘 `.part` 与 `.part.meta` | 局域网 Web 门户（Phase 1）磁盘 `.part` | 对端可观察结果 |
| :--- | :--- | :--- | :--- | :--- |
| **任一方显式 `Cancel`** | `Cancelled` | **≤500 ms 内删除当前 `.part` 与 `.part.meta`**；此前已完成发布的多文件保持保留 | **≤500 ms 内删除当前 `.part`** | 明确“已取消”，不可续传，绝不复活 |
| **校验失败 / 路径非法** | `Failed(Integrity/Security)` | **≤500 ms 内删除当前 `.part` 与 `.part.meta`** | **≤500 ms 内删除当前 `.part`** | 明确报错拒收 |
| **可恢复断网 / 进程强杀** | `Interrupted`（原生）/ `Failed`（Web） | **保留 `.part` 与 `.part.meta` 供续传**（受本地总暂存配额如 10 GiB 与 24h TTL 约束，超限按 LRU 清理） | **一期明确不支持浏览器断点续传**；连接断开/超时 **≤500 ms 内清理 `.part`** | 原生端显示“已中断，可重连续传”；Web 端显示“传输中断，已清理半成品” |
| **全部文件发布完成 + `TransferDoneAck`** | `Completed` | `.part` 已逐个原子改名为最终目标，`.part.meta` 清理 | 同左 | 双方各自按真实结果展示“对端已保存” |

3. **三端原语级无覆盖发布 `crates/gridyard-fs-atomic`（B3 收口）**：
   - 未完成文件一律以 `OpenOptions::create_new(true)` 独占创建 `<目标名>.part.<rand>`。
   - 最终发布**绝不调用协作式应用锁或覆写型 `std::fs::rename()`**：
     - **Linux**：`rustix::fs::renameat_with(..., RenameFlags::NOREPLACE)`；仅当底层明确不支持（返回 `EINVAL`）时，尝试原子不覆写等价原语 `hard_link + unlink`；
     - **macOS**：`libc::renamex_np(src, dst, libc::RENAME_EXCL)`（APFS/HFS+ 原生不覆写）+ 提交前 `fcntl(fd, F_FULLFSYNC)`；不支持 `renamex_np` 时尝试 `link + unlink`；
     - **Windows**：Win32 `MoveFileExW(src, dst, 0)`（不传 `MOVEFILE_REPLACE_EXISTING`），仅对杀毒软件导致的短暂 `ERROR_SHARING_VIOLATION` 做有界短退避重试；
   - 若返回“目标已存在（`EEXIST`/`ERROR_FILE_EXISTS`）”，按 `name (n)` 递增重试（至多 64 次后显式报错）；**若底层文件系统既不支持无覆盖原子改名也不支持硬链（如某些网络挂载或特殊虚拟文件系统），必须立刻 fail-closed 返回 `DiskPublishUnsupportedFs` 并引导用户更换本地接收目录，绝不静默降级**。

### 模块 5–9：发现、Web、桌面宿主、存储与可观测性
- **发现与服务端**：UDP 双脉冲广播 + `mdns-sd`（macOS 配置 `NSLocalNetworkUsageDescription` 与 `_gridyard._tcp`）+ 邀请码 + 客户端一键【临时 Peer Relay 宿主】+ 独立 `gridyard-server`（分区目录、限流、双角色一次性票据、TCP/WSS 443）。
- **Web 门户**：内嵌 `axum` 流式 `BodyStream`/`Multipart` 直写 `.part`（3 GB 上传主进程 RSS 增量 ≤ 64 MiB）。
- **桌面前端与宿主**：TS（`strict` + `noUncheckedIndexedAccess`）+ React 19/Vue 3 + Tailwind + `@tanstack/virtual` + `Zod`；Tauri 2（Win WebView2 / macOS WKWebView Universal `.dmg` + 公证 / Linux WebKitGTK + `linux-ksni` 托盘，主推 `.deb`/`.rpm`/Flatpak），并保留 **Electron 等效可验证逃生舱**（详情与复验门见 [Phase 0 验证清单](../phase0/phase0-verification-and-survey.md)）。
- **存储与凭据**：`rusqlite`（`bundled` WAL FIFO 单写 Actor）+ 物理隔离 `trust_pins.json` + `keyring` 三端钥匙串（无头降级 `0600` 文件）+ `tracing` 脱敏滚动日志。

---

## 第 5 章 GridYard 协议 v2 骨架与状态机规范（B2 收口）

### 5.1 线路分层与不可变流代次绑定

```text
[物理传输层] TCP (直连 / Peer Relay / Server Relay / WSS 443)  或  QUIC (UDP 直连)
      ▼
[密码认证层] TLS 1.3 RFC 7250 Raw Public Key Ed25519 (原生)  |  本地自签 HTTPS (Web 默认)
      │  └─ 握手确定 PeerId = BLAKE3(Ed25519_PubKey_32B)；未入 trust_pins 前禁投业务帧
      ▼
[流复用层]   yamux 多路复用 (TCP) / QUIC 原生双向流
      │  每个新建数据/控制流必带不可变流头 (StreamHeader):
      │    StreamKind(1B): 0x01 Control | 0x02 FileData | 0x03 Chat | 0x04 Probe
      │    [当 StreamKind == FileData 时紧跟不可变上下文]: session_id(16B) | generation(u64)
      │  → 同一 FileData 流内的所有 DataChunk 与 FileVerifyAck 自动绑定该 (session_id, generation)，
      │    既无需每块重复携带，又彻底隔离跨连接/跨重启后的旧流迟到数据！
      ▼
[帧封装格式] 大端序 10 字节帧头:
             Version(2B: 0x0200) | Type(2B) | Flags(2B) | Length(4B) | Payload
             • Flags bit 0: COMPRESSED_ZSTD (单块独立压缩)
             • Flags bit 1: LAST_CHUNK (当前文件末块)
             • 控制帧上限: 1 MiB；数据块未压缩上限: 4 MiB
```

### 5.2 核心消息类型骨架

| 分区 | Type 码 | 名称 | 核心字段与关键契约 |
| :--- | :--- | :--- | :--- |
| **发现与探活** | `0x0001` | `Hello` | `proto_ver(0x0200)`, `peer_id`, `pubkey`, `device_name`, `tcp_port`, `quic_port?`, `ipv6_addrs[]`, `is_reply`, `caps_bitmask` |
| | `0x0002` | `DiscoPing/Pong` | `tx_id(12B)`, `observed_addr`, `sent_at_mono_ns` |
| **配对与信任** | `0x0010/11` | `PairReq/Rsp` | `method(Fingerprint | Spake2Pake)`, `spake2_msg?`, `key_confirm_mac?`, `accepted`, `reason?` |
| **文件传输** | `0x0101` | `TransferReq` | `session_id`, `generation(u64)`, `manifest_id(32B)`, `is_directory`, `root_name`, `empty_dirs[]`, `total_files`, `total_bytes`, `files[{index, rel_path, size, blake3_root, chunk_size}]` |
| | `0x0102` | `TransferRsp` | `session_id`, `generation`, `accepted`, `error_code`, `reason`, `resume_offsets[{file_index, verified_uncompressed_offset}]` |
| | `0x0201` | `DataChunk` | `file_index(u32)`, `uncompressed_offset(u64)`, `uncompressed_len(u32)`, `chunk_blake3(32B)`, `payload_bytes`（流头已绑定 `session_id` + `generation`） |
| | `0x0301` | `FileVerifyAck` | `file_index`, `verified(bool)`, `error_code`, `reason`（仅在无覆盖原子发布成功且目录项可见后发 `verified=true`） |
| | `0x0302` | `TransferDone` | `session_id`, `generation` |
| | `0x0303` | `TransferDoneAck` | `session_id`, `generation`, `ok`, `error_code`（四级确认终点；空目录亦必经此帧；绝不触发跨文件回滚） |
| | `0x0401` | `Cancel` | `session_id`, `generation`, `reason` |
| **聊天消息** | `0x0501` | `ChatMsg` | `msg_id(UUID)`, `utc_ms`, `content_type`, `body`, `reply_to?`（`msg_id` 幂等去重） |
| **协调与中继** | `0x0601/02/03` | `Coord* / Dcutr* / Relay*` | 分区目录注册、观察候选交换、`RelayInvite/Join/Ready`（`RelayReady` 后单层 E2E TLS 透传，**零明文注入**） |

---

## 第 6 章 面向编码 Agent 的工程规范与独立黑盒验收宪章

### 6.1 Workspace 目录结构与硬门禁
- 目录规范已在 [../../README.md](../../README.md) 与 [../../AGENTS.md](../../AGENTS.md) 固化为单一权威入口。
- Rust 业务 crate 强制 `#![forbid(unsafe_code)]`（仅 `gridyard-fs-atomic` 例外）、禁 `unwrap`/`expect`/`panic`、Actor 通道通信、`TaskTracker` + `CancellationToken` 有界汇合；TS 端强制 `strict` + 禁 `any` + 全边界 `Zod`。

### 6.2 独立黑盒验收 Oracle（10 项破坏性必测门，详见 [../../tests/e2e-oracle/README.md](../../tests/e2e-oracle/README.md)）
1. 三端并发同名冲撞（**R2 收口**：拆为 3 组独立可判定场景并纳入**不受应用锁约束的独立外部 OS 进程**——① 原名已有哨兵：哨兵 0 变化、0 竞争者取得原名、其余全避让为 `name (n)`；② 原名初始不存在：恰好 1 个取得原名、其余全避让为 `name (n)`；③ 不支持无覆盖/硬链 FS：100% fail-closed 返回 `DiskPublishUnsupportedFs`）；
2. 四级完成确认各阶段断流注入（请求受理后 / 本地写队列未排空 / 末块落盘前 / `TransferDoneAck` 返回前，严禁假报已保存；空目录同验）；
3. 3 GB 弱网断点续传与源修改错配（5–20 Mbps 限速 50% 强杀续传成功；源文件改动后恢复自动拒绝旧 `.part` 重传）；
4. 多文件部分失败保留语义（前 5 完整文件保留、第 6 个 `.part` ≤500 ms 清理、无整目录回滚）；
5. 群发 12 选 10 接收方信息隔离审计（抓包及 UI 零披露其他接收者）；
6. 未配对/错公钥/未授权状态零业务越权（零转发、零弹窗、零落库）；
7. 纯内网断外网零公网出口抓包（0 个公网 DNS/STUN/relay 报文）；
8. Peer Relay / Server Relay 单层 E2E 密文透传与零落盘审计；
9. 局域网 Web 门户真实浏览器验收（自签 HTTPS Secure Context、PIN 5 次锁死、`Host`/`Origin` 校验、3 GB 流式上传 RSS 增量 ≤64 MiB、断连 ≤500 ms 清 `.part`）；
10. 优雅停机（网络 ≤2s 有界汇合 → 存储排空 → UI）与 SQLite 损坏独立降级恢复（`trust_pins.json` 毫发无损）。
