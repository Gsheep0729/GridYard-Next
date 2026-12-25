# DEC-024（提案）：发现、单播询问、名片格式与稳定监听端口（批次 A）

## 1. 提案元信息

- **编号**：`DEC-024`（批次 A：发现与找人）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 契约已核实落定（待批准登记）`
- **所属波次**：**分波次实施**（对齐 `附录 C.1` / `C.2 #2`）
  - **Wave 1**：`B1`（启用发现与重扫）、`B2`（只输 IP 询问）、`物理网卡 IP 优先级排序`、`B5`（连接名片）、`B13`（稳定监听端口）
  - **Wave 2**：`B14`（已配对设备存在性询问：每台仅最近成功 1 个 IP，近 30 天活跃前 20 台）
- **覆盖范围**：`B1`、`B2`、`物理网卡 IP 排序`、`B5`、`B13`、`B14`
- **影响范围**：`apps/desktop-tauri/src-tauri/src/{main.rs,host.rs}`、`crates/gridyard-net`（`node.rs` / `disco.rs` / `api.rs`）、`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`crates/gridyard-storage/src/prefs.rs`、`apps/web-ui/shared/`（`schemas.ts` / `connect_card.ts` / `error_catalog.ts`）及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 2 §2.7–2.8、模块 3（`B1`/`B2`/`B5`/`B13`/`B14`）及 **附录 C（`C.1`/`C.2`/`C.4`）**；Wave 1（`B1`/`B2`/IP 排序/`B5`/`B13`）与 Wave 2（`B14`）细则均已定点查码与查 `docs/specs/` v1.2 核实落定（其中 `B14` 须随本决策批准同步将 `docs/specs/` 升至 v1.3 并先登记 `DECISION-REGISTER.md`）。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-024-discovery-and-inquiry.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-024** | **发现启用、单播询问、物理网卡 IP 排序、连接名片与稳定端口（批次 A）** | **Wave 1**：① **B1**：桌面端启用 `disco_bind = 0.0.0.0:35100`（`DEFAULT_DISCO_PORT = 35100`，`OPEN-03` 初值）并增 `rescan_peers` / `discovery_state_changed`；② **B2**：增 `inquire_peer { address }` 单播 `Hello`（仅私网/回环 IP 字面量，禁 DNS，3 s 超时）与 `inquiry_failed`；③ **IP 排序**：`host.rs` 按默认路由物理网卡 RFC1918/ULA 置顶、虚拟/链路本地降权折叠、排除公网/`100.64.0.0/10`/`198.18.0.0/15`；④ **B5**：确立 `GY1-` + Crockford Base32 连接名片二进制格式（`46..=141 B`，默认折叠 64 位指纹、点击展开 4×4 零截断）；⑤ **B13**：`app_preferences` 第 13 键 `listen_port`（`1024..=65535`，默认 `None`，不导出）。**Wave 2**：⑥ **B14**：`refresh_presence`（`{"type":"refresh_presence"}`，仅 `Trusted` 且未锁设备，每台仅探 1 个最近成功 IP 的发现 UDP 端口、单脉冲共 ≤20 包/轮，近 30 天活跃前 20 台按 `last_seen_ms DESC, peer_id ASC` 排序，≤32 pkt/s）+ `app_preferences` 第 14 键 `presence_auto_refresh`（boolean，默认 `true`，不导出）。严格增量兼容、全波次零新错误码，不放松 fail-closed | 打通 L1–L4 找人漏斗（无账号、不手输 64-hex），复用既有 `Hello` 与目标白名单 | [DEC-024-discovery-and-inquiry.md](DEC-024-discovery-and-inquiry.md) |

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

- **增量命令与精确序列化载荷（已核实 `crates/gridyard-core/src/dto.rs:121-123, 248-266, 309-371, 864-871` 与 `docs/specs/04` §2）**：新增单元变体 `CoreCommand::RefreshPresence`（无字段），序列化精确为 **`{"type":"refresh_presence"}`**（`#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]` 拒收任何多余字段；登记入 `CoreCommand::TAGS` 与 `tag()`，并加入 `dto.rs:1144-1151` 的 `V1_2_INCREMENTAL` 增量夹具豁免白名单（单看 B14 命令标签 +1；四份 Wave 2 草案合批后最终 `CoreCommand::TAGS=36`、`CoreEvent::TAGS=44` 与 `dto.rs:1184-1185` 断言同步以审批包 §3.1 为准）；`CoreCommand::validate()` 与 `RescanPeers` 同分支直接返回 `Ok(())`）。响应不新增专用完成事件：单轮结束后核心复用既有 `CoreCommand::ListKnownPeers` 路径重发 `CoreEvent::KnownPeersSnapshot`（`dto.rs:256, 714-719`），在线线索经既有 `CoreEvent::PeerDiscovered`（`source = Some("presence")`）上报；`core_dtos.v1.json` 零修改，增量 JSON 样例 `{"type":"refresh_presence"}` 写入独立增量夹具/单测。
- **严格探测边界与单脉冲算术（对齐 `附录 C.2 #2`，已核实 `crates/gridyard-net/src/disco.rs:26-31, 35-44, 58-63, 149-183, 366-527` 与 `node.rs:1528-1572`）**：
  - 仅面向 **`trust_pins.json` 中 `state == Trusted` 且 `mismatch_locked == false` 的设备**发起单播 `Hello`（比 `list_known_peers` 快照口径更严：`dispatch.rs:1061-1068` 快照会列出 `Revoked`/`MismatchLocked`，而 `refresh_presence` 一律排除二者与一切未配对候选；钉扎检查复用 `sync_paired_peer_cache` 的 `TrustState::Trusted && !mismatch_locked` 过滤，见 `dispatch.rs:1009-1014`）；
  - **每台设备仅探测 1 个最近成功通信 IP**：取 `peers_cache.last_addrs` 首元素（`history.rs:89-90`；写入顺序保持候选优先级，见 `dispatch.rs:932-939, 1248-1263`），须再经 `is_lan_or_loopback`（`dto.rs:1069-1082`）与 `is_allowed_disco_target`（`disco.rs:66-70`）双重过滤；**目的端口用 UDP 发现端口 `self.disco_inquiry_port`（默认 `DEFAULT_DISCO_PORT = 35100`，见 `runtime.rs:268-272`、`dispatch.rs:461`），严禁误用 TCP 监听端口 `last_tcp_port`**（`Hello` 内的 `tcp_port` 是建链端口，`disco.rs:104`，UDP 发现报文必须发往对端发现 socket 端口）；
  - **近 30 天活跃窗口与前 20 台排序/并列口径**：仅纳入 `last_seen_ms` 满足 `> 0` 且 `now_ms.saturating_sub(last_seen_ms) <= 2_592_000_000`（30 天 = `30 × 24 × 3600 × 1000 ms`）的设备；严格按 **`last_seen_ms DESC, peer_id ASC`**（毫秒值大者在前；**并列时按 64-hex `peer_id` 字典序升序**破并列，与 `history.rs:1091, 1169` 的 `ORDER BY last_seen_ms DESC, peer_id ASC` 及 `dispatch.rs:1108-1113` 完全一致）取前 `MAX_PRESENCE_TARGETS = 20` 台；已存在活跃认证连接的 `peer_id`（`self.pairing.connection(&peer_id).is_some()`，`dispatch.rs:1071-1072`）直接跳过 UDP 探测（其 `presence` 已是 `"online"`）。`last_seen_ms` 缺失或为 0、超过 30 天窗口、以及前 20 名之外的设备均**不进入自动轮询**；点开会话时的按需探测**复用既有 `inquire_peer { address }`**（`dto.rs:251-254`，沿用 `5 s` UI 冷却与 `inquiry_failed` 既有语义）或 `附录 C.2 #2` ① 点击发送时的即时直连，**不为按需探测新增第二条命令**；
  - **包数与既有 `InquirePeer` 机制的差异（关键查码结论）**：现有 `NetCommand::InquirePeer`（`api.rs:439-446`）每次固定最多 2 脉冲（`disco.rs:480-485` 于 `+200 ms` 补发第 2 包），且共享 `MAX_PENDING_INQUIRIES = 16`（`disco.rs:31, 451-457`）并发上限——若直接并发复用 20 个 `InquirePeer` 会产生最多 `40` 个包且第 17–20 台必返回 `rate_limited`，违背 `附录 C.2 #2`“单轮 ≤20 包”。因此 B14 在 `gridyard-net` 新增**批量单脉冲轮次接口** `NetCommand::ProbePresence { targets: Vec<SocketAddr>, reply: oneshot::Sender<()> }`（内部经 `DiscoCommand::PresenceRound` 投递到唯一 `run_discovery` 循环，`disco.rs:35-44, 366`）：**每台目标仅发 `1` 个 `Hello`（`is_reply = false`），不排 `200 ms` 第二脉冲**，单轮严格 `≤ 20` 个 UDP 包、汇总应答窗口 `DISCOVERY_RECV_TIMEOUT = 3 s`（`disco.rs:27`）；在 `run_discovery` 内以有界 `BTreeMap<SocketAddr, Hex64>`（上限 20）跟踪本轮目标来源，命中 `source` 且经 `parse_hello_candidate` 校验 `peer_id == peer_id_from_pubkey(pubkey)`（`disco.rs:155-162`）的 `Hello` 以 `DiscoverySource::Presence`（枚举已存在，`api.rs:118-133`）产出 `NetEvent::PeerDiscovered`，其余未命中广播逻辑照旧（`disco.rs:571-608`）；轮次到期或目标收齐即清理状态并 `reply.send(())`，**单轮在途期间到达的重复轮次触发直接合并忽略（single-flight）**；
  - **触发节奏与全局预算**：启动完成 `1` 次 + 窗口前台每 `60 s` `1` 次（窗口失焦暂停前台定时器，恢复前台时若距上次 ≥ `60 s` 补 `1` 次）+ 用户手动刷新（UI 冷却 `5 s`）；发送前逐包检查 `outbound_times` 共享滑动窗口（`has_rate_budget` / `prune_rate_window`，`disco.rs:135-147`），与 `B1` 重扫、`B2` 询问、`DiscoPong` 应答共同受 `MAX_DISCOVERY_RESPONSES_PER_SECOND = 32 pkt/s` 约束，预算不足的目标本轮跳过不补发；
  - **设置开关偏好键决策（已核实 `crates/gridyard-storage/src/prefs.rs:91-207, 123-181` 与 `docs/specs/03` §3.4）**：**新增第 14 个封闭键 `presence_auto_refresh`**（不新增键则跨重启记忆失效，且无法纳入 `DEC-025` Wave 2 `B11` `set_preference` 封闭键集）。精确契约：Rust 变体 `PreferenceKey::PresenceAutoRefresh` / `PreferenceValue::PresenceAutoRefresh(bool)`；键名 **`"presence_auto_refresh"`**；JSON 类型 **`boolean`**（严格 `bool::deserialize`，字符串/数字拒收并复用既有 `StorageError` 校验错误，对齐 `prefs.rs:313-315`）；默认值 **`true`**（对齐 `附录 C.1 #5`“批准（默认开启）”，`default_value()` 返回 `Some(PreferenceValue::PresenceAutoRefresh(true))`）；`is_exported() == false`（**不导出**，导出白名单仍保持 `6` 键不变，`prefs.rs:171-181, 426`）；`app_preferences` 表 DDL 为 `key TEXT PRIMARY KEY, value_json TEXT NOT NULL`（`schema.rs:115-118`），**无需新增 SQLite 迁移，`LATEST_SCHEMA_VERSION` 保持 `2`**。修改点：`prefs.rs:4` 文档注释、`KEY_NAMES`（`prefs.rs:123-137`）与 `PreferenceKey::ALL`（`prefs.rs:141-155`）扩为 `14`、`default_value()`/`to_json()`/`parse()`/`validate()`/`key()` 分支及测试 `closed_set_has_13_keys_with_exact_names`（改名并断言 `14`，`prefs.rs:395`）同步更新。开关关闭时仅停止“启动自动 1 次 + 前台每 60 s 自动轮询”（启动首轮也在关闭时不发），**用户手动触发 `refresh_presence` 与点开会话按需探测仍可用**；设置读写经 `HistoryHandle::{get_preference,set_preference}`（`history.rs:486-500`）持久化，并与 `DEC-025` Wave 2 `B11` 的 `set_preference { key: "presence_auto_refresh", value: bool }` 封闭键表对齐（`B11` 键集上限同步由 13 调整为 14）。
- **语义边界**：应答须通过 `peer_id == peer_id_from_pubkey(pubkey)`（`disco.rs:159-160`）且匹配 `trust_pins.json` 中 `Trusted && !mismatch_locked` 的已钉扎设备才更新展示提示；命中后经既有 `handle_discovered_peer`（`dispatch.rs:923-958`，其中 `sync_paired_peer_cache` 已传 `require_trusted_only = true`）刷新 `peers_cache.last_seen_ms`，从而令既有 `known_peers_snapshot.presence` 计算（`dispatch.rs:1077-1083`：有认证连接为 `"online"`，`last_seen_ms` 距今 `≤ 120_000 ms` 为 `"recently_seen"`，否则为 `"unknown"`）转入 `"recently_seen"`，**不将未认证 UDP 应答冒充 `"online"`**（`"online"` 仅保留给 TLS 1.3 RFC 7250 RPK 认证的活动连接，`dispatch.rs:1071-1078`）；超时未应答不报错、不改 `trust_pins.json`，仅随 `last_seen_ms` 老化自然回到 `"unknown"`。该应答本身未认证，仅作为展示信号，实际建链仍必须通过 TLS 1.3 RFC 7250 RPK 校验；缓存显示离线时发送入口绝不置灰锁死（对齐 `附录 C.2 #2` ①）。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，`core_dtos.v1.json` 既有字段、语义与测试保持原样；本提案全部命令/事件均为增量新增（`peer_discovered.source` 为可选缺省字段），配增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改**：不删除、不重命名、不改变既有 53 个错误码语义；**Wave 1（`B1`/`B2`/IP 排序/`B5`/`B13`）零新增错误码**（同步入参拒绝复用 `ProtocolViolation`，运行时询问失败走 `inquiry_failed` 事件）；**Wave 2（`B14`）同样零新增错误码**（`docs/specs/02` §2.2 保持 53 个规范码原样，`error_codes.v1.json` 与 `error_catalog.ts` 零改动；已核实 `docs/specs/02-error-codes-and-trust-states.md:25, 220`）。具体错误与异常映射口径：① `refresh_presence` 为无字段单元命令，`validate()` 恒 `Ok(())`，畸形信封/多余字段由 serde `deny_unknown_fields`（`dto.rs:122`）在反序列化阶段直接拒绝，不产生任何 wire 错误码；② 发现未启用（`self.disco.is_none()`，`node.rs:1537`）、到达 `32 pkt/s` 速率预算或单轮内某目标 3 s 未应答，均**静默跳过/等待自然老化，不发 `CoreEvent::Error`、不发 `inquiry_failed`**（`InquiryFailed` 封闭 4 值 `reason` 仅保留给用户显式发起的 `inquire_peer`，见 `dispatch.rs:472-483`），避免每 60 s 自动轮询刷错误弹窗；③ 信任库读取失败/损坏或 `MismatchLocked` 时 fail-closed 直接放弃本轮发包（`TrustPinsCorrupted` / `TrustMismatch` 等仅沿用既有信任库报告路径，绝不因探测失败派生新码），存储历史库只读或不可用时仍可探测但跳过缓存写回（沿用 `dispatch.rs:999-1001` 静默返回策略）。
3. **不放松任何 fail-closed**：
   - `is_allowed_disco_target` 与 `is_lan_or_loopback` 严控私网/链路本地/ULA/回环/受限广播，零公网、零 DNS、零遥测、零 UPnP；
   - `PeerDiscovered`（含 `inquiry`）、`GY1-` 名片、`refresh_presence` 应答一律为未认证候选或展示提示，**信任裁决唯一真理源仍为 `trust_pins.json`**，配对必须走 6 位 SAS + 指纹核对，`MismatchLocked` 严禁直通 `Trusted`；
   - 名片预览与任何界面不得出现“安全”“已验证/保护”等暗示名片可验证身份的措辞。
4. **工程不变量不变**：除既有唯一受审 FFI crate `gridyard-fs-atomic`（维持 `#![deny(unsafe_op_in_unsafe_fn)]` 且 OS FFI 仅限其内）外，其余业务 crate 保持 `#![forbid(unsafe_code)]`，生产代码禁用 `unwrap`/`expect`/`panic`，维持 Tokio Actor + 有界 `mpsc` 通道、`TaskTracker` 显式汇合、`gridyard-fs-atomic` 隔离与核壳彻底解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR（Wave 1 精确章节）**：
  - `docs/specs/01-proto-v2-wire-and-ack.md`：§12 登记 `DEFAULT_DISCO_PORT = 35100`（`OPEN-03` 初值）与 `B1`/`B2` 有界发现/单播规则；§13 增量夹具说明；新增 **附录 A**（`GY1-` 连接名片二进制布局、Crockford Base32 编解码与跨平台物理网卡 IP 优先级排序规则）
  - `docs/specs/03-storage-sqlite-and-backup.md`：§3.4 新增第 13 个封闭键 `listen_port`（`1024..=65535`，默认 `None`，不导出）
  - `docs/specs/04-web-portal-security-and-phase1-cards.md`：§2 增量命令/事件 DTO 与 `connect_card.ts` 边界契约
  - **Wave 2（`B14`）`docs/specs/` v1.3 修订精确章节（先经 `DECISION-REGISTER.md` 登记并获用户确认后实施，遵守 `AGENTS.md` §3.4/§3.6）**：
    - `docs/specs/01-proto-v2-wire-and-ack.md` **§12**（接 `285-289` 行 `DEFAULT_DISCO_PORT` 与 `B1`/`B2` 条目之后新增 `B14` `refresh_presence` 子条款）：命令 `{"type":"refresh_presence"}`、仅 `Trusted && !mismatch_locked`、每台 1 个最近成功 IP × UDP 发现端口（非 `last_tcp_port`）、近 30 天（`2_592_000_000 ms`）活跃前 20 台（`last_seen_ms DESC, peer_id ASC`）、单脉冲 `≤ 20` 包/轮、`3 s` 窗口、`32 pkt/s` 共享预算、single-flight 合并、应答 `peer_discovered.source = "presence"` 与轮末 `known_peers_snapshot`、异常静默跳过零新错误码；**§13**（`295` 行 Wave 1 增量夹具口径处）增补 Wave 2 `refresh_presence` 采用增量夹具/独立单测且 `core_dtos.v1.json` 与 `*.v1.json` 既有向量零修改；不改动 §1–§11 与附录 A 任何线协议字段；
    - `docs/specs/03-storage-sqlite-and-backup.md` **§3.4**（`132-150` 行封闭键表）：表内新增第 14 行 `| presence_auto_refresh | boolean | true（`DEC-024` B14，默认开启；仅约束自动轮询，手动刷新仍可用） | 否 |`，表后说明由 13 键口径更新为 14 键封闭键集，并注明纯 `app_preferences` 行写入、**无 DDL 变更、`LATEST_SCHEMA_VERSION` 保持 `2`**（§6 导出白名单 6 键不变）；**§3.2 / §3.3 迁移表不改**；
    - `docs/specs/04-web-portal-security-and-phase1-cards.md` **§2**（`104` 行增量 DTO 边界条目后新增 Wave 2 `B14` 条目）：`refresh_presence` 的 Zod v4 schema（`z.strictObject({ type: z.literal("refresh_presence") })`）、`contract_parity.test.mjs` 双向断言、`state.ts` 对 `peer_discovered`（`source === "presence"`）与 `known_peers_snapshot` 的归约、`presence_auto_refresh` 偏好键在设置页的读写绑定（与 `DEC-025` Wave 2 `B11` `get_preferences`/`preferences_snapshot`/`set_preference` 衔接，封闭键数 13 → 14）；
    - `docs/specs/02-error-codes-and-trust-states.md`：**零修订**（§2.2 维持 53 个规范码）；`docs/specs/README.md` 头部状态由 `FROZEN (v1.2, 2026-12-25)` 升为 `FROZEN (v1.3, <批准日期>)` 并在括号摘要补记 `DEC-024` Wave 2 `B14` 增量。
  - 核对 `docs/decisions/DECISION-REGISTER.md` 与 `ADR-001`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4）、`contract_parity.test.mjs`、`state.ts` reducer、`error_catalog.ts`
  - `apps/web-ui/shared/connect_card.ts` 及往返测试（`≥ 50` 组往返 + 公网 IP / 错长度 / 错 CRC / 非法端口全拒绝）
- **Rust 单测与集成测试**：
  - 启用发现后 loopback 双节点互见、`rescan_peers` 2 脉冲与速率限制
  - `inquire_peer` 拒绝公网 IP 与主机名、无应答 `3 s` 超时、合法应答 `peer_id` 派生校验
  - `listen_port` 首次持久化与冲突回退 `LISTEN_FALLBACK_PORTS=8` 写回偏好
  - `refresh_presence` 仅探 `Trusted && !mismatch_locked` 已配对设备（`Revoked`/`MismatchLocked`/未配对零包）、每台仅 `1` 个最近成功 IP 的 UDP 发现端口（断言不使用 `last_tcp_port`）、单脉冲单轮包数 `≤ 20`（验证不触发 `MAX_PENDING_INQUIRIES = 16` 拒绝与第二脉冲翻倍）、总包率 `≤ 32 pkt/s` 断言
  - `refresh_presence` 30 天窗口边界（`2_592_000_000 ms` 含端点）、`last_seen_ms` 并列按 `peer_id ASC` 破并列、前 20 截断、single-flight 在途合并与关闭 `presence_auto_refresh` 后手动刷新仍可用断言
  - 偏好键 `presence_auto_refresh` 第 14 键封闭集名称断言、默认 `true`、布尔严格解析（拒 `"true"`/`1`）、`is_exported() == false` 且导出白名单仍为 `6` 键、`app_preferences` 无需迁移直接读写往返断言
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
