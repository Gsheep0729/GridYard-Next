# DEC-024（提案）：发现、单播询问、名片格式与稳定监听端口（批次 A）

## 1. 提案元信息

- **编号**：`DEC-024`（批次 A：发现与找人）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 待核实`
- **所属波次**：**分波次实施**（对齐 `附录 C.1` / `C.2 #2`）
  - **Wave 1**：`B1`（启用发现与重扫）、`B2`（只输 IP 询问）、`物理网卡 IP 优先级排序`、`B5`（连接名片）、`B13`（稳定监听端口）
  - **Wave 2**：`B14`（已配对设备存在性询问：每台仅最近成功 1 个 IP，近 30 天活跃前 20 台）
- **覆盖范围**：`B1`、`B2`、`物理网卡 IP 排序`、`B5`、`B13`、`B14`
- **影响范围**：`apps/desktop-tauri/src-tauri/src/{main.rs,host.rs}`、`crates/gridyard-net`（`node.rs` / `disco.rs` / `api.rs`）、`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`crates/gridyard-storage/src/prefs.rs`、`apps/web-ui/shared/`（`schemas.ts` / `connect_card.ts` / `error_catalog.ts`）及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 2 §2.7–2.8、模块 3（`B1`/`B2`/`B5`/`B13`/`B14`）及 **附录 C（`C.1`/`C.2`/`C.4`）**；Wave 1（`B1`/`B2`/IP 排序/`B5`/`B13`）细则已定点查码与查 `docs/specs/` 核实落定，Wave 2（`B14`）保留显式 `Wave 2 核实项`。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-024-discovery-and-inquiry.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-024** | **发现启用、单播询问、物理网卡 IP 排序、连接名片与稳定端口（批次 A）** | **Wave 1**：① **B1**：桌面端启用 `disco_bind = 0.0.0.0:35100`（`DEFAULT_DISCO_PORT = 35100`，`OPEN-03` 初值）并增 `rescan_peers` / `discovery_state_changed`；② **B2**：增 `inquire_peer { address }` 单播 `Hello`（仅私网/回环 IP 字面量，禁 DNS，3 s 超时）与 `inquiry_failed`；③ **IP 排序**：`host.rs` 按默认路由物理网卡 RFC1918/ULA 置顶、虚拟/链路本地降权折叠、排除公网/`100.64.0.0/10`/`198.18.0.0/15`；④ **B5**：确立 `GY1-` + Crockford Base32 连接名片二进制格式（`46..=141 B`，默认折叠 64 位指纹、点击展开 4×4 零截断）；⑤ **B13**：`app_preferences` 第 13 键 `listen_port`（`1024..=65535`，默认 `None`，不导出）。**Wave 2**：⑥ **B14**：`refresh_presence`（仅已配对设备，每台仅探 1 个最近成功 IP，近 30 天活跃前 20 台，≤32 pkt/s）。严格增量兼容、零新错误码（Wave 1），不放松 fail-closed | 打通 L1–L4 找人漏斗（无账号、不手输 64-hex），复用既有 `Hello` 与目标白名单 | [DEC-024-discovery-and-inquiry.md](DEC-024-discovery-and-inquiry.md) |

---

## 2. 决策背景与用户痛点

依据 `GRIDYARD_NEXT_REFORM_DECISION.md` 模块 1 §1.1 静态读码发现，当前“找到人 → 配对 → 发文件”链路存在三处根本断点：

1. **自动发现硬编码关闭（F1）**：`apps/desktop-tauri/src-tauri/src/main.rs:395` 将 `CoreConfig.disco_bind` 硬编码为 `None`，`crates/gridyard-net/src/node.rs:320-326, 357-365` 仅在 `Some(configured)` 时绑定发现 socket 并调用 `spawn_discovery`，且 `disco.rs` 仅在启动时发送双脉冲，导致同网段“附近设备”恒空且无“重新扫描”能力。
2. **本机身份与端口不可稳定复用（F2）**：桌面监听端口默认为 `0`（`main.rs:370-373`，每次重启内核随机分配），导致常用设备缓存地址与已分享名片重启即失效；用户跨网段时被迫面对 64 位 ID + IP + 端口的手抄门槛。
3. **缺少轻量化跨网段与在线探测路径**：用户无法仅输入对方 IP 发起单播询问，无法通过纯文本/离线二维码名片交换候选地址，也无法获知已配对常用设备当前是否在线；多网卡宿主（容器/虚拟机/VPN 并存）还容易把虚拟网卡地址排在首位，造成连接失败。

---

## 3. 明确决策内容

### ① B1：启用 UDP 发现与有界重新扫描

- **启动接线与默认发现端口**：冻结规格 `docs/specs/01` §14 将 Tier 0–4 端口归 `OPEN-03` GA 锁定；现行 `crates/gridyard-net/src/node.rs:224-261`（`bind_discovery_socket`）与 `disco.rs:38-52`（`default_announcement_targets` 向 `255.255.255.255` / `ff02::1` 的 `local_addr.port()` 广播）要求同网段节点共用默认发现端口。Wave 1 锁定 **`DEFAULT_DISCO_PORT: u16 = 35100`**（绑定 `0.0.0.0:35100`，对齐 `01` §13 `Hello` 金标准样例端口 `35100`，位于非特权区 `1024..=49151` 且避开门户 `8443`，作为 `OPEN-03` 初值登记入 `01` §12 并在 GA 随 `P0-A` 校准锁定；开发/测试支持 `GY_DISCO_PORT` 覆盖）。桌面组合根 `apps/desktop-tauri/src-tauri/src/main.rs:395` 将 `CoreConfig.disco_bind` 由 `None` 改为 `Some(SocketAddr::from(([0, 0, 0, 0], disco_port)))`；绑定失败沿用 `node.rs:238-259` 临时端口 `0` 回退策略并通过 `discovery_state_changed` 诚实上报，不得静默假装可用。
- **增量命令**：`CoreCommand::RescanPeers` → `{"type":"rescan_peers"}`（无载荷字段，对齐 `dto.rs:85` `#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]`）；触发 `NetCommand::RescanPeers { reply: oneshot::Sender<Result<(), NetError>> }`，发送固定 2 脉冲、间隔 **`DISCOVERY_PULSE_INTERVAL = 200 ms`**（实证 `crates/gridyard-net/src/disco.rs:27`）；全局受 `MAX_DISCOVERY_RESPONSES_PER_SECOND = 32`（`disco.rs:25`）与 `MAX_DISCO_TARGETS = 8`（`disco.rs:28`）约束；UI 侧施加 `10 s` 冷却。
- **增量事件**：`CoreEvent::DiscoveryStateChanged { listening: bool, port_is_default: bool }` → `{"type":"discovery_state_changed","listening":true,"port_is_default":true}`（对齐 `dto.rs:315` `snake_case` 标签），驱动「我的设备」面板诚实显示“同网段的人能自动看到你”或“仅可被名片找到”。

### ② B2：只输 IP 单播询问（L3 找人，零线协议改动）

- **增量命令**：`CoreCommand::InquirePeer { address: String }` → `{"type":"inquire_peer","address":"192.168.1.20"}`；`CoreCommand::validate()` 解析 `IpAddr` 字面量并校验 `is_lan_or_loopback`，**拒绝公网 IP、拒绝主机名与任何 DNS 解析**，非法入参同步返回既有 `ProtocolViolation`。
- **网络机制**：`gridyard-net`（`api.rs:277` 既有命名风格）新增 `NetCommand::InquirePeer { address: IpAddr, port: u16, reply: oneshot::Sender<Result<DiscoveredPeer, NetError>> }`，目标端口默认 **`DEFAULT_DISCO_PORT = 35100`**（支持测试覆盖），向目标 IP 单播既有 `Hello`（`is_reply=false`，复用 `crates/gridyard-proto/src/control/hello.rs:40-57`），单次 `≤ 2` 包（间隔 `200 ms`），等待窗口 **`DISCOVERY_RECV_TIMEOUT = 3 s`**（`disco.rs:26`）。
- **增量事件与流控**：应答经 `peer_id == peer_id_from_pubkey(pubkey)`（`disco.rs:249-250`）一致性校验后产出 `CoreEvent::PeerDiscovered`（向后兼容增量可选字段 `#[serde(default, skip_serializing_if = "Option::is_none")] source: Option<String>`，封闭值 `"broadcast"` | `"inquiry"` | `"presence"`，缺省兼容旧夹具）；超时或失败产出增量事件 `CoreEvent::InquiryFailed { address: String, reason: String }`（`type: "inquiry_failed"`），封闭 `reason` 枚举为 **`"no_reply"` | `"invalid_address"` | `"rate_limited"` | `"discovery_unavailable"`**。**Wave 1 不新增 `02` §2.2 错误码**（同步入参拒绝复用 `ProtocolViolation`，运行时询问失败经 `inquiry_failed` 映射人话文案）。UI 侧 `5 s` 冷却，全局复用 `MAX_DISCOVERY_RESPONSES_PER_SECOND = 32 pkt/s`。

### ③ 物理网卡 IP 优先级排序（跨平台候选地址规范）

- **既有实现核实**：位于 `apps/desktop-tauri/src-tauri/src/host.rs:115-264`（`detect_lan_addrs()`）。当前 Linux 调用 `hostname -I`、Windows 调用 `ipconfig`、macOS 调用 `ifconfig`，仅做 `addrs.sort_unstable()` 与去重（`host.rs:258-259`），未识别网卡名与默认路由，容易将 Docker `172.17.x.x` 或虚拟网卡地址排在物理 Wi-Fi `192.168.x.x` 之前。
- **跨平台零新依赖识别规则**：
  - **Linux**：优先解析 `ip -o addr show up scope global`（不可用时回退 `hostname -I`）+ `ip route show default`（或 `/proc/net/route`）识别默认路由物理网卡名，并结合 `/sys/class/net/<ifname>/device` 存在性与虚拟前缀表（`docker*`/`br-*`/`veth*`/`virbr*`/`vmnet*`/`vboxnet*`/`tun*`/`tap*`/`utun*`/`wg*`/`tailscale*`/`zt*`/`cni*`/`flannel*`/`podman*`/`lo`）分类；
  - **Windows**：按 `ipconfig` 适配器段落头识别物理（`Wireless LAN adapter`/`Ethernet adapter`）与虚拟关键字（`vEthernet`/`WSL`/`Docker`/`VMware`/`VirtualBox`/`Hyper-V`/`TAP`/`TUN`/`Tailscale`/`WireGuard`/`ZeroTier`/`Loopback`/`Pseudo`），以存在非空 `Default Gateway`/`默认网关` 的物理网卡置顶；
  - **macOS**：按 `ifconfig` 接口块（`en*` 物理 vs `lo*`/`utun*`/`awdl*`/`llw*`/`bridge*`/`vmnet*`/`vboxnet*`/`gif*`/`stf*`/`anpi*`）+ `route -n get default` 识别默认路由物理网卡。
- **四档确定性排序（用于「我的设备」、`GY1-` 名片 `≤ 4` 地址截选与候选展示）**：
  1. **推荐置顶（`recommended`）**：默认路由物理网卡的 RFC 1918 私网 IPv4 / IPv6 ULA（`fc00::/7`）；
  2. **次选物理（`secondary`）**：其余物理有线/无线网卡的 RFC 1918 / ULA；
  3. **降权折叠（`virtual` / `link_local`）**：虚拟网卡 RFC 1918（如 Docker `172.17.0.0/16`、WSL/VMware/VirtualBox）与 IPv4/IPv6 链路本地（`169.254.0.0/16`、`fe80::/10`）；
  4. **严格过滤禁入**：严禁包含公网 IP；`100.64.0.0/10`（Tailscale/CGNAT）与 `198.18.0.0/15`（TUN 代理）继续受 `is_lan_or_loopback` 排除于 `announced_addrs` 与 `GY1-` 名片之外（宿主观测到仅作折叠提示）；回环地址（`127.0.0.0/8` / `::1`）不作跨机分享/名片首选。
- **DTO 增量**：`HostEnvDto` 增量可选字段 `lan_candidates: Vec<LanAddrCandidateDto>`（`{ address: String, interface_name: String, kind: "recommended" | "secondary" | "virtual" | "link_local" }`），保留既有 `GY_LAN_ADDRS` 环境变量覆盖。

### ④ B5：连接名片交换格式（`GY1-`，写入新规格附录）

- **模块位置**：新增 `apps/web-ui/shared/connect_card.ts`，提供 `encodeCard(self)` / `decodeCard(text)` 纯函数；输入框与剪贴板粘贴自动识别 `GY1-` 前缀。
- **编码与二进制布局（大端序，总长 `46..=141 B`）**：
  - 文本编码：`GY1-` + 大写 Crockford Base32（字母表 `0123456789ABCDEFGHJKMNPQRSTVWXYZ`，无 `=` 填充；字符集完全落入 QR Alphanumeric 模式，含 `GY1-` 共 `78..=230` 字符，可装入 QR Version 5–9 EC-M）。解码器剥离前缀后忽略空白与 `-`、大小写不敏感、将 `I`/`L`→`1` 与 `O`→`0`，并拒绝非零尾填充比特。
  - 二进制字段序：
    1. `version`（`1 B` `u8`，固定 `0x01`）
    2. `peer_id`（`32 B` 原始字节，非 ASCII hex）
    3. `tcp_port`（`2 B` `u16` BE，合法区间 `1..=65535`）
    4. `addr_count`（`1 B` `u8`，合法区间 `1..=4`）
    5. `addrs`（`addr_count` 项，每项 `addr_family 1 B`：`0x04` = IPv4 + `4 B` / `0x06` = IPv6 + `16 B`；每项须为私网/链路本地/ULA，禁公网/回环/未指定地址，去重并按物理网卡优先级排序）
    6. `name_len`（`1 B` `u8`，合法区间 `0..=32`）
    7. `device_name`（`name_len` 字节有效 UTF-8，禁控制字符）
    8. `crc32`（`4 B` `u32` BE，IEEE 802.3 多项式 `0xEDB88320`，覆盖以上全部前置字节）。
- **消费边界与指纹折叠（对齐 `附录 C.4` 与 `PRODUCT.md` §1/§3）**：`decodeCard` 经 Zod 严格校验后映射为既有 `DtoTarget` 进入既有 `start_pairing`（`dto.rs:30-37`）；名片预览**默认展示对方设备名（自称）、地址与默认折叠的完整 64-hex 设备指纹下拉栏（固定文案：`展开核对完整设备指纹（64 位）`），点击后以完整 4×4 栅格（前 16 与后 16 高亮）零截断展开**，严禁使用截断串充当身份；CRC 仅用于防手抄错误，不具防篡改能力；若该 `peer_id` 已配对，仅更新展示用最近地址，不触碰信任状态。

### ⑤ B13：稳定监听端口

- **偏好键扩充（已核实 `crates/gridyard-storage/src/prefs.rs:24-27, 119-200, 344-346` 与 `docs/specs/03` §3.4）**：在既有 12 个封闭键基础上新增第 13 键 **`listen_port`**：JSON `u16` 整数，合法区间 **`1024..=65535`**（新增常量 `MIN_LISTEN_PORT = 1024`，对齐 `MIN_WEB_PORTAL_PORT = 1024`，拒绝特权端口 `0..1024`），`PreferenceKey::is_exported() == false`（不导出），`PreferenceKey::default_value()` 返回 **`None`**（与 `ReceiveDir` / `DeviceName` 同模式）。
- **生命周期**：首次启动缺省 `listen_port` → 以 `ListenConfig { preferred_port: 0 }` 由内核分配后写入偏好；后续启动优先绑定 `listen_port`；若被占用，沿用既有 `LISTEN_FALLBACK_PORTS = 8`（`crates/gridyard-net/src/config.rs:35`）`candidate_ports()` 连续回退逻辑，并将实际绑定端口写回偏好，同时更新「我的设备」面板与 `Hello.tcp_port`；`GY_LISTEN_PORT` 保留作开发调试覆盖。严禁开放特权端口，严禁 UPnP / 端口映射。

### ⑥ B14（Wave 2）：已配对设备存在性询问（严格收紧封顶）

- **增量命令**：新增 `CoreCommand::refresh_presence`（精确序列化载荷 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **严格探测边界（对齐 `附录 C.2 #2`）**：
  - 仅面向**已配对设备**发起单播 `Hello`（绝不探测未配对候选）；
  - **每台设备仅探测 1 个最近成功通信 IP**（不对其余历史地址扇出发包）；
  - **仅自动轮询最近 30 天内活跃的前 20 台设备**（其余在点开会话时按需探测；超过 20 台时的并列排序口径与轮询策略 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；
  - 触发节奏：启动 `1` 次 + 窗口前台每 `60 s` `1` 次 + 用户手动刷新；单轮 `≤ 20` 包、超时 `≤ 3 s`；全局复用 `≤ 32 pkt/s` 预算；
  - 可在设置中关闭（是否为此新增独立偏好键及键名 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **语义边界**：应答须通过 `peer_id == peer_id_from_pubkey(pubkey)` 且匹配已钉扎设备才点亮“在线”提示；该应答本身未认证，仅作为展示信号，实际建链仍必须通过 TLS 1.3 RFC 7250 RPK 校验。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，`core_dtos.v1.json` 既有字段、语义与测试保持原样；本提案全部命令/事件均为增量新增（`peer_discovered.source` 为可选缺省字段），配增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改**：不删除、不重命名、不改变既有 53 个错误码语义；**Wave 1（`B1`/`B2`/IP 排序/`B5`/`B13`）零新增错误码**（同步入参拒绝复用 `ProtocolViolation`，运行时询问失败走 `inquiry_failed` 事件）；Wave 2（`B14`）是否需新增错误码留作 `[Wave 2 核实项：待实现前核实 docs/specs/]`。
3. **不放松任何 fail-closed**：
   - `is_allowed_disco_target` 与 `is_lan_or_loopback` 严控私网/链路本地/ULA/回环/受限广播，零公网、零 DNS、零遥测、零 UPnP；
   - `PeerDiscovered`（含 `inquiry`）、`GY1-` 名片、`refresh_presence` 应答一律为未认证候选或展示提示，**信任裁决唯一真理源仍为 `trust_pins.json`**，配对必须走 6 位 SAS + 指纹核对，`MismatchLocked` 严禁直通 `Trusted`；
   - 名片预览与任何界面不得出现“安全”“已验证/保护”等暗示名片可验证身份的措辞。
4. **工程不变量不变**：全部业务 crate 保持 `#![forbid(unsafe_code)]`，生产代码禁用 `unwrap`/`expect`/`panic`，维持 Tokio Actor + 有界 `mpsc` 通道、`TaskTracker` 显式汇合、`gridyard-fs-atomic` 隔离与核壳彻底解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR（Wave 1 精确章节）**：
  - `docs/specs/01-proto-v2-wire-and-ack.md`：§12 登记 `DEFAULT_DISCO_PORT = 35100`（`OPEN-03` 初值）与 `B1`/`B2` 有界发现/单播规则；§13 增量夹具说明；新增 **附录 A**（`GY1-` 连接名片二进制布局、Crockford Base32 编解码与跨平台物理网卡 IP 优先级排序规则）
  - `docs/specs/03-storage-sqlite-and-backup.md`：§3.4 新增第 13 个封闭键 `listen_port`（`1024..=65535`，默认 `None`，不导出）
  - `docs/specs/04-web-portal-security-and-phase1-cards.md`：§2 增量命令/事件 DTO 与 `connect_card.ts` 边界契约
  - Wave 2（`B14`）`refresh_presence` 与可选设置键章节：`[Wave 2 核实项：待实现前核实 docs/specs/]`
  - 核对 `docs/decisions/DECISION-REGISTER.md` 与 `ADR-001`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`state.ts` reducer、`error_catalog.ts`
  - `apps/web-ui/shared/connect_card.ts` 及往返测试（`≥ 50` 组往返 + 公网 IP / 错长度 / 错 CRC / 非法端口全拒绝）
- **Rust 单测与集成测试**：
  - 启用发现后 loopback 双节点互见、`rescan_peers` 2 脉冲与速率限制
  - `inquire_peer` 拒绝公网 IP 与主机名、无应答 `3 s` 超时、合法应答 `peer_id` 派生校验
  - `listen_port` 首次持久化与冲突回退 `LISTEN_FALLBACK_PORTS=8` 写回偏好
  - `refresh_presence` 仅探已配对设备、每台仅 `1` 个最近成功 IP、单轮上限 `20` 台、总包率 `≤ 32 pkt/s` 断言
- **合规 / 离线缓存清单**：
  - 本提案不引入新 Rust/npm 依赖（复用既有 `Hello` 与纯 TS 编解码），无需新增 `deny.toml` 豁免或离线缓存项。

---

## 6. 弃选方案与理由

| 弃选方案 | 拒绝理由 |
| :--- | :--- |
| `gy://` 自定义 URL Scheme 名片 | 需在三平台安装器注册系统协议处理器，引入“网页点击即唤起本地应用”的新攻击面，且与零公网/零外链口径冲突 |
| JSON / Base64 文本名片 | Base64 含小写与 `+/`，导致 QR 退化为字节模式（体积增大）且极易被聊天软件自动转义破坏 |
| 用 `mdns-sd` 或外部 DNS 按设备名找人 | `mdns-sd` 按 `DEC-017`/`AGENTS.md` 归属 `Phase 2`，外部 DNS 触碰零公网红线；现阶段以 L3 只输 IP 替代 |
| 对所有历史设备与全部缓存地址全量扇出探测 | 放大校园局域网广播/单播噪声并迅速耗尽 `32 pkt/s` 预算；收紧为“仅已配对、每台 1 个最近成功 IP、上限 20 台活跃设备” |
| 扫码/名片/发现即自动信任或跳过指纹核对 | 违反模块 3 §3.2 红线：名片与发现报文均无防篡改能力，信任只能由 6 位 SAS 配对码 + 指纹核对建立 |
