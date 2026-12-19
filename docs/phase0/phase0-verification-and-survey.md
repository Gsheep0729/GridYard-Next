# GridYard-Next Phase 0 验证清单与校园拓扑摸底手册（v1.3 分级解锁版）

- **文档版本与状态**：**v1.3（2026-12-19 终局复核对齐版；按 `DEC-017` 实行 `α / β / GA / 1.x / Phase 2` 分级解锁，`OPEN-02` 阈值与 `OPEN-03` 预置策略已锁定）**
- **生成日期**：2026-12-13（v1.3 修订：2026-12-19）
- **关联方案**：[ADR-001-architecture.md](../adr/ADR-001-architecture.md) | [B1-B6-closure-matrix.md](../reviews/B1-B6-closure-matrix.md) | [DECISION-REGISTER.md](../decisions/DECISION-REGISTER.md)
- **分级门禁原则（`DEC-017`）**：不再因 6 项外部实机门禁阻塞纯核心开发。`Phase 1-α` 补齐 4 项离线依赖并冻结 `docs/specs/` 即开工；`Phase 1-β` 待 `P0-B2` 通过；`GA` 待剩余外部门禁闭环。

---

## 一、门控 P0-A：校园实网拓扑、ACL、IPv6 与 AP 隔离摸底

### 1.1 合法授权与安全探测红线
- 仅在自己或实验室团队**拥有合法使用权与明确授权的个人设备及校内网段**之间执行常规连通测量。
- 探测仅限固定端点与有界包速率/超时预算，**严禁**任何跨网段端口扫描、ARP 欺骗、管理帧注入或绕过校园网认证计费网关的操作。

### 1.2 校园典型场景现场采样矩阵（逐项填写实测数值/状态）

| 场景编号 | 测试位置组合 | IPv4 类型（私有/CGNAT/公网） | IPv6 全局单播 & **是否疑似经外网绕行（traceroute 前几跳）** | UDP `45678` 广播 | mDNS `5353` 组播（时延 ms） | 端点 TCP 高端口（如 `35100`） | 端点 TCP `443` | 端点 UDP & NAT 行为 | **观测事实**（广播通断/TCP超时/ICMP拒绝） | 共同可达有线同伴（Peer Relay 候选） | 是否有独立校内服务器权限及端口 |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| **NET-01** | 同宿舍 · 同 Wi-Fi AP | | | | | | | | | | |
| **NET-02** | 同宿舍 · 无线 ↔ 有线台式机 | | | | | | | | | | |
| **NET-03** | 教学楼/图书馆 · 跨 AP | | | | | | | | | | |
| **NET-04** | 跨楼/跨 VLAN · 宿舍无线 ↔ 实验室有线 | | | | | | | | | | |
| **NET-05** | 跨楼/跨 VLAN · 教学区 A ↔ B | | | | | | | | | | |
| **NET-06** | 断外网纯内网（未认证外网测试） | | | | | | | | | | |

### 1.3 观测事实 → 推理分类映射表（B6 与 R3 收口：严禁超越证据臆断）

| 观测到的实测现象 | 归类：已证事实 / 可能原因 / 未知 | 对应的架构校准决策 |
| :--- | :--- | :--- |
| **O1**：广播无响应，但手动 IPv4/IPv6 TCP 直连秒通 | **已证事实**：本次发现未收到对端应答，手动单播建连成功。<br>**可能原因**：AP 广播抑制、多网卡绑定、本地防火墙或应答机制差异。 | 置顶 `mdns-sd`、邀请码及候选单播；**无需中继**。 |
| **O2**：IPv6 `traceroute` 可见跳数均为校内前缀、未出现外部公网跳 | **已证事实**：本次可见路由中未观察到外部公网跳点。<br>**未知**：静默/不响应跳点、隐式隧道、非对称回程路径及其他区策略（前缀白名单属准入策略，不等于物理留域严格证明）。 | 经用户明确准入策略后允许试用对应校内前缀；**无充分网络侧证明时仍标为“留域未知”**，并明示“未知路径是否允许”策略。 |
| **O3**：两无线端互相 TCP `connect` 超时，且均能连通同网段/邻近有线台式机 | **已证事实**：本次两终端直连超时、双方均可达该第三节点。<br>**可能原因**：AP 客户端隔离、主机防火墙或入口 ACL。 | 确认 **Tier 2（有线节点开启授权【临时 Peer Relay】）** 对该场景有效，升格为 Phase 1 重点特性。 |
| **O4**：跨 VLAN 高端口超时，但校内主机 **TCP 443 / WSS 443** 畅通 | **已证事实**：该校内主机 443 端口双向可达。<br>**可能原因**：校园 VLAN 防火墙仅放行 80/443。 | 确认 `gridyard-server` 主监听 **TCP 443 + 可选 WSS 443**；同时提请用户裁决 E2E 聊天走中继。 |
| **O5**：某区域两终端既不可直连、又无共同可达有线/校内主机 | **已证事实**：当前授权测试范围内未观察到任何可达路径。<br>**未知**：是否存在未获授权的隐藏内部路径。 | **严守 Tier 4 诚实汇报**：将该区域标记为“无可达路径”，引导开启个人便携热点，绝不承诺全校必达。 |

---

## 二、门控 P0-B：全桌面宿主与真实目标浏览器验收清单（B1/B4/B5 收口）

> **状态枚举严格约定**：每项仅允许填写 **`Pass` / `Pivot` / `Fail` / `Blocked` / `NotRun`**；**Pivot 代表换方案，绝不自动计为 Pass**，换到 Electron 后必须跑完 **P0-B-ALT 等效复验全表** 才可关闭宿主门。

### 2.1 P0-B1 Linux（Tauri 2 Plan A：分 X11 与 Wayland 双会话、无开发环境干净机复测）
- [ ] **L-IME-01/02（fcitx5 & IBus 中文预编辑）**：拼音候选窗紧跟光标（不飘左上角）；**预编辑未上屏按 `Enter` 不误发**；上屏后 `Enter` 发送、`Shift+Enter` 换行。
- [ ] **L-TRAY-01/02（`linux-ksni` 托盘与无托盘降级）**：在 KDE Plasma 与 GNOME（含/不含 AppIndicator 扩展）验证图标显示、左键单击/双击唤回、右键菜单、隐藏保活；无托盘环境不崩溃并触发降级提示。
- [ ] **L-DND-01（Nautilus/Dolphin 拖拽防跳转）**：一次拖入多文件与含中文/空格目录，WebKitGTK 不跳页，Rust 收到完整本地路径。
- [ ] **L-PKG-01（打包与资源基线）**：至少打出 `.deb`/`.rpm`（及 AppImage 补充），在无开发环境干净机成功启动，记录冷启耗时与空闲 RSS（MiB）。

### 2.2 P0-B2 Windows（Tauri 2 Plan A：Windows 10 / 11）
- [ ] **W-WEB-01 & W-IME-01**：WebView2 自动加载正常；微软拼音/主流输入法预编辑按 `Enter` 不误发、`Shift+Enter` 换行正常。
- [ ] **W-TRAY-01 & W-DND-01**：托盘左键唤回/右键菜单/原生通知正常；Explorer 多文件与文件夹拖拽拿到原始路径。
- [ ] **W-FW-01 & W-PKG-01**：Windows 防火墙首次局域网监听弹窗提示正常；NSIS 与绿色便携 `.zip` 在普通非管理员账户运行正常，记录空闲 RSS。

### 2.3 P0-B3 macOS（Tauri 2 Plan A：Apple Silicon + Intel）
- [ ] **M-IME-01 & M-TRAY-01**：WKWebView 下原生简体拼音及常见中文 IME 候选框无偏移；菜单栏 Template 图标在深浅色模式清晰、关窗后台保活。
- [ ] **M-DND-01 & M-PERM-01**：Finder 多文件/目录拖入不跳页；`Info.plist` 配置 `NSLocalNetworkUsageDescription` 与 `_gridyard._tcp` 后，允许弹窗即恢复本地广播/mDNS。
- [ ] **M-PKG-01**：验证 Universal Binary（`lipo -info` 含 `arm64`+`x86_64`）与 `.dmg` 分发启动流程及签名/Gatekeeper 文档化。

### 2.4 P0-B4 真实目标浏览器兼容与安全上下文门（B1 选项 A + R1 闭环必测）
使用真实 **Android Chrome / iOS Safari / 桌面 Chrome & Firefox** 连接本机 `axum` 门户，逐项实测：
- [ ] **WEB-TLS-01（`DEC-019` 分级指纹核验 + Secure Context）**：扫码打开 `https://<LAN-IP>:<port>`，展示完整 64-hex DER SHA-256 指纹；前 16 + 后 16 hex（128 bit）一致标「**已核验**」，未核验继续标「**加密·未核验**」（绝不显示“安全”）；核对 `window.isSecureContext === true`、上传、WS 与剪贴板。**iOS Safari 若可接受自签证书则优先引导未核验 HTTPS（优于明文 HTTP）**。
- [ ] **WEB-TLS-02（替换证书/指纹不匹配负向拒绝）**：模拟中间人替换自签证书导致指纹与桌面展示不匹配时，流程必须中断拒绝继续输入 PIN 与上传。
- [ ] **WEB-AUTH-01（PIN 锁定与边界防护）**：错输 6 位 PIN 连续 **5 次立即锁定 60 秒并轮换令牌**（桌面端展示锁定事件并提供一键换 PIN/端口）；`Host`/`Origin`/分级 `Sec-Fetch-Site` 校验与无令牌 WS 升级 `403` 拒绝；**15 分钟滑动过期 + 12 小时绝对上限**。
- [ ] **WEB-HTTP-01（默认关闭 + 10 分钟限时红字兼容档）**：确认出厂默认不监听明文 HTTP；开启 HTTP 兼容档前弹出红字警告，**单次开启最多 10 分钟自动关闭、双端红字横幅、PIN 不得沿用**（仅作最后兜底）。

### 2.5 P0-B-ALT 宿主逃生阈值与 Electron 等效复验门（`OPEN-02` 量化定版）

**触发 Pivot 到 Electron 的硬性阈值**（满足任一即停 Tauri 2 切 Electron，复用 100% `gridyard-core` 与 React 前端）：
1. **Linux Wayland 中文 IME**：在 Ubuntu 24.04 / Fedora 最新版 Wayland 下，`fcitx5` 与 `ibus` 均不可输入中文，**且 `GDK_BACKEND=x11`（XWayland）回落亦失效**；
2. **Linux 干净机 WebKitGTK**：在 Ubuntu 22.04/24.04、Debian 12 或 Fedora 干净机白屏/崩溃，**且 `WEBKIT_DISABLE_DMABUF_RENDERER=1` 亦失效**；
3. **Windows WebView2**：出现阻断级故障。
> **不触发 Pivot、仅降级**：KDE 托盘失败→常驻窗口可选托盘；Dolphin 拖拽失败→退回文件选择器；rpm/AppImage 缺失→以 `.deb`+Flatpak 为主。Linux 默认设置 `WEBKIT_DISABLE_DMABUF_RENDERER=1` + `solid` 材质。

**触发 Pivot 后必须全部复验通过（否则宿主门仍为 Fail，绝不放行 Phase 1）**：
- [ ] **E-LIN / E-WIN / E-MAC**：Electron 在 Linux（X11+Wayland fcitx5/IBus/ksni 托盘/拖拽）、Windows、macOS（含 `NSLocalNetworkUsageDescription`）全部通过同等交互门；
- [ ] **E-BRG（桥接安全与 3 GB 性能）**：验证 `napi-rs` 或本地加密 IPC 桥接在大文件传写下 RSS 稳定、主进程安全边界（`contextIsolation: true`、`nodeIntegration: false`、`sandbox: true`）无绕过；
- [ ] **E-RES（包体与内存验收）**：实测并经用户确认接受 Electron 的安装包体积与空闲常驻内存基线；
- [ ] **E-LIC（上游声明补齐）**：同步更新 [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) 纳入 Chromium 上游声明检查。

### 2.6 P0-B5 许可与依赖合规基线门（B4 收口）
- [ ] **LIC-01**：用最小 `Cargo.toml` + `package.json` 原型试跑 **`cargo-deny check licenses`** 与 npm 依赖许可扫描，确认无未声明或强传染性依赖阻塞分发，形成初始 [THIRD_PARTY_NOTICES.md](../../THIRD_PARTY_NOTICES.md) 清单模板。

---

## 三、门控 P0-C：四大核心底层机制微原型验证门（B2 / B3 / B5 收口）

> 仅编写独立百行级微测试，明确给出负载、时长与超时预算，不写业务 UI。

| 微原型编号 | 验证对象与测试条件 | 硬性量化通过标准（Pass Criteria） |
| :--- | :--- | :--- |
| **P0-M1** | **`rustls 0.23` RPK + `yamux` 多流并发与排空**<br>条件：回环链路，2 条 1 GB 模拟文件流以 ≥100 MiB/s 并发写（0% 丢包），同时每 20 ms 发送控制/聊天小帧，测试时间 ≥30s。（注：专门验证应用层调度公平性；传输层丢包 HoL 仅由可选 QUIC 消除。） | 1. 错 Ed25519 公钥连接在 TLS 握手期直接被拒（0 字节到达应用层）；<br>2. 控制/聊天小帧 P95 往返延迟 **< 50 ms**；<br>3. 触发 `CancellationToken` 后，全部传输与控制 task 在 **≤ 500 ms** 内完成清理与 `TaskTracker::wait()` 汇合，0 孤儿任务。 |
| **P0-M2a** | **三端 `fs_atomic` 原名已有哨兵竞争（R2 收口）**<br>条件：在 **Linux、Windows、macOS** 各跑 100 轮：每轮预设哨兵文件 `collision.bin`，同时启动 **8 个内部线程 + 1 个不受应用锁约束的独立外部 OS 进程** 竞争改名/写入 `collision.bin`。 | 1. 原名哨兵文件在 100 轮中 **0 次被覆盖或修改**（原内容哈希 100% 不变）；<br>2. **0 个竞争者**取得原名 `collision.bin`，所有成功产物全部避让为 `collision (n).bin` 且字节完整、无丢失。 |
| **P0-M2b** | **三端 `fs_atomic` 原名初始不存在竞争（R2 收口）**<br>条件：同上环境跑 100 轮，每轮开始时目标目录**不存在** `collision.bin`，由 8 个内部线程 + 1 个独立外部 OS 进程同时抢建 `collision.bin`。 | 1. 恰好 **1 个**写入者取得原名 `collision.bin`；<br>2. 其余成功写入者全部安全避让为 `collision (n).bin`；<br>3. 0 次彼此覆盖，所有成功写入者的内容均独立完整留存。 |
| **P0-M2c** | **不支持原语文件系统负向测试（R2 收口）**<br>条件：在不支持无覆盖改名与硬链的文件系统/模拟返回 `EINVAL`+禁硬链环境下尝试发布。 | **100% fail-closed 返回 `DiskPublishUnsupportedFs`**，绝不调用覆写型 `rename()` 或协作锁降级。 |
| **P0-M3a** | **局域网 Web（`axum` HTTPS）3 GB 流式上传与清理**<br>条件：浏览器/流式客户端向本机 `axum` 自签 HTTPS 端口上传 3 GB 数据流；分“全量完成”与“1.5 GB 处主动断连/取消”两组。 | 1. 错 PIN 5 次锁定 60s；<br>2. 全量 3 GB 上传期间服务端进程 **峰值 RSS 增量 ≤ 64 MiB**；<br>3. 中途断连或取消后，服务端在 **≤ 500 ms** 内释放文件句柄并删除全部 `.part` 临时文件（Web 一期明确不支持续传）。 |
| **P0-M3b** | **原生 P2P（`yamux`+独立块 `zstd`）3 GB 断点续传与源变更防错配**<br>条件：传输 3 GB 文件至 50% 强杀进程；分“源文件未改重连续传”与“源文件被修改后再重连”两组。 | 1. 强杀后 `.part` 与 `.part.meta` 正确保留（受配额/TTL 约束）；<br>2. 源文件未改重连后从**最后已校验未压缩偏移**接续，最终整文件 `blake3_root` 一致；<br>3. 源文件被改后重连，立即识别 `manifest_id` 不匹配并拒绝错误拼接，自动清理重启。 |

---

## 四、Phase 0 签收总表与进入 Phase 1 门禁

| 门控项目 | 目标/平台 | 实测关键指标与原始日志路径 | 状态（`Pass`/`Pivot`/`Fail`/`Blocked`/`NotRun`） |
| :--- | :--- | :--- | :--- |
| **P0-A** 校园实网拓扑摸底（NET-01～06） | 获准校内网段 | | `NotRun` |
| **P0-B1** Linux Tauri 2（X11+Wayland） | 目标 Linux 发行版 | RSS=___ MiB / 冷启=___ ms | `NotRun` |
| **P0-B2** Windows Tauri 2 | Win 10/11 | RSS=___ MiB / 冷启=___ ms | `NotRun` |
| **P0-B3** macOS Tauri 2 | arm64 + x86_64 | RSS=___ MiB / 冷启=___ ms | `NotRun` |
| **P0-B-ALT**（仅 Pivot 时）Electron 等效复验 | 三端 + 桥接 + 包体 | | `NotRun` |
| **P0-B4** 真实目标浏览器 HTTPS/HTTP 选项 A 门 | 手机 + 桌面浏览器 | | `NotRun` |
| **P0-B5** `cargo-deny` + npm 许可检查 | 全仓依赖 | | `NotRun` |
| **P0-M1** `rustls` RPK + `yamux` 并发/汇合 | 本地回环 | 小帧 P95=___ ms / 汇合=___ ms | `NotRun` |
| **P0-M2a/b/c** 三端 `fs_atomic`（哨兵/空白抢建/不支持FS） | Linux / Win / macOS | 覆写=___ / fail-closed=___ | `NotRun` |
| **P0-M3a** `axum` Web 3 GB 流式上传与清理 | 浏览器/流客户端 | RSS 增量=___ MiB / 清理=___ ms | `NotRun` |
| **P0-M3b** 原生 3 GB 块压缩续传与错配拒绝 | 强杀重启对比 | | `NotRun` |

### 分级放行裁决规则（`DEC-017`）
- **`Phase 1-α`**：补齐 `clippy`/`rustfmt`/`rusqlite`/`libsqlite3-sys` 并冻结 `docs/specs/` → 立即开工纯 Rust 核心 crate（`proto`/`storage`/`fs-atomic`/`core`/`net` T0+T2+T4）与 Linux Web 门户；
- **`Phase 1-β`**：`P0-B2` 通过 + 离线缓存 npm 依赖并核验 `tsc 7.0.2` 兼容性 → 开工桌面壳（Linux+Win）与 React 前端；
- **`GA`**：`P0-A`（专测宿舍→教学楼 L3）、`P0-B1` 余项、`P0-B4` iOS（允许以 `Blocked` + 未核验 HTTPS / 10 min HTTP 兜底文档化闭环）、默认参数锁定与聊天中继每会话开关就绪；
- **`1.x`**：macOS（`P0-B3`）、`T3` `gridyard-server`（视 `P0-A`）；**`Phase 2`**：`T1`/`quinn`/`mdns-sd`/`keyring`/`spake2`。
