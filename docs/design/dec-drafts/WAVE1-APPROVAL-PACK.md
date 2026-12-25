# Wave 1 一键审批包（WAVE1-APPROVAL-PACK）

- **制备日期**：2026-12-25
- **用途**：供产品负责人一次性审阅并拍板 **Wave 1** 全部拟登记 `DEC` 摘要、增量契约、字节格式、依赖与离线缓存前置、`THIRD_PARTY_NOTICES.md` 登记项及需修订的 `docs/specs/` 精确章节。
- **效力说明**：产品负责人已于 2026-12-25 正式签批通过 Wave 1 全部条目（含 `BackupDocument.peer_aliases` 随 Wave 1 同步启用）；正式登记 `docs/decisions/DECISION-REGISTER.md`、修订 `docs/specs/` 与 `THIRD_PARTY_NOTICES.md` 将由执行单 #3 落地。

---

## 1. 审批范围与硬不变量

| 范围 | 纳入项 | 对应草案 |
| :--- | :--- | :--- |
| **本轮审批（Wave 1）** | `B1`（启用发现 + 有界重扫）、`B2`（只输 IP 单播询问）、`物理网卡 IP 优先级排序`、`B5`（`GY1-` 连接名片）、`B13`（稳定监听端口 `listen_port`）、`B3`（`peers_cache v2` + 常用设备查询/别名）、`B12 基础`（诚实在线三态 + 冷启骨架）、`B6`（`tauri-plugin-dialog` Rust 侧原生选择器）、`B10`（MIT 静态单文件 QR 编码器 + 明文 HTTP 禁生码） | [DEC-024](DEC-024-discovery-and-inquiry.md)、[DEC-025](DEC-025-persistence-and-history.md)、[DEC-026](DEC-026-portal-and-relay-lifecycle.md)、[DEC-027](DEC-027-host-dialogs-and-os-integration.md) |
| **不纳入本轮（Wave 2）** | `B4`、`B7`、`B9`、`B11`、`B14`、`B15`、`B16`、`B18`（待 Wave 1 闭环跑通后另起核实与审批） | 同上草案 Wave 2 小节 |
| **明确本轮不做** | `B17`（门户「桌面 → 手机」下载，留待独立后续 DEC） | [DEC-026](DEC-026-portal-and-relay-lifecycle.md) §3 ④ |

**向后兼容硬不变量（Wave 1 全量保持）**：
- `crates/gridyard-core/tests/fixtures/core_dtos.v1.json` 既有字段、语义与测试**零修改**（仅增量新增命令/事件与可选字段 `peer_discovered.source`）。
- `docs/specs/02` 既有 **53 个规范错误码零删改、零新增**（Wave 1 全部同步入参校验复用 `ProtocolViolation` / `TrustRequired` / `HistoryStoreCorrupt` / `UnsafePath` / `PermissionDenied` / `DiskPublishUnsupportedFs`；运行时询问失败走结构化事件 `inquiry_failed`）。
- 核心 7 crate 保持零 GUI 依赖、零 `MPL-2.0`、`#![forbid(unsafe_code)]` 与生产零 `unwrap`/`expect`/`panic`；`trust_pins.json` 保持唯一信任裁决源并与 SQLite 物理隔离；`tests/e2e-oracle/` 保持只读禁改。

---

## 2. 拟写入 `docs/decisions/DECISION-REGISTER.md` 的摘要行

> 复制到 `docs/decisions/DECISION-REGISTER.md` 时，请将下方每行最后一列的链接路径补为 `../design/dec-drafts/<文件名>.md`。

| 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
| :--- | :--- | :--- | :--- | :--- |
| **DEC-024** | **发现启用、单播询问、物理网卡 IP 排序、连接名片与稳定端口（批次 A）** | **Wave 1**：① **B1**：桌面端启用 `disco_bind = 0.0.0.0:35100`（`DEFAULT_DISCO_PORT = 35100`，`OPEN-03` 初值）并增 `rescan_peers` / `discovery_state_changed`；② **B2**：增 `inquire_peer { address }` 单播 `Hello`（仅私网/回环 IP 字面量，禁 DNS，3 s 超时）与 `inquiry_failed`；③ **IP 排序**：`host.rs` 按默认路由物理网卡 RFC1918/ULA 置顶、虚拟/链路本地降权折叠、排除公网/`100.64.0.0/10`/`198.18.0.0/15`；④ **B5**：确立 `GY1-` + Crockford Base32 连接名片二进制格式（`46..=141 B`，默认折叠 64 位指纹、点击展开 4×4 零截断）；⑤ **B13**：`app_preferences` 第 13 键 `listen_port`（`1024..=65535`，默认 `None`，不导出）。**Wave 2**：⑥ **B14**：`refresh_presence`（仅已配对设备，每台仅探 1 个最近成功 IP，近 30 天活跃前 20 台，≤32 pkt/s）。严格增量兼容、零新错误码（Wave 1），不放松 fail-closed | 打通 L1–L4 找人漏斗（无账号、不手输 64-hex），复用既有 `Hello` 与目标白名单 | [DEC-024-discovery-and-inquiry.md](DEC-024-discovery-and-inquiry.md) |
| **DEC-025** | **常用设备持久化、历史回填、偏好读写、已收文件索引与诚实在线态（批次 B）** | **Wave 1**：**B3** 将 `peers_cache` 无损迁移至 `v2`（`MIGRATIONS` + `VACUUM INTO` 快照，新增 `alias`/`last_addrs_json`/`last_tcp_port`，仅写已配对设备，严禁写未认证候选）并增 `list_known_peers` / `known_peers_snapshot`（上限 `500`）/ `set_peer_alias` / `peer_alias_updated`（零新错误码，`backup.rs` 可选增 `peer_aliases` 映射）；配 **B12 基础**（三值在线态 + 骨架屏）。**Wave 2**：**B4** 新增只读有界 `load_peer_timeline`（`limit ≤ 100`）/ `peer_timeline_page` 与 `list_recent_conversations`（`limit ≤ 50`）；**B11** 新增 `get_preferences` / `preferences_snapshot` / `set_preference`（仅封闭键集 12+1 键，明文 HTTP 兼容档永不落库）；**B18** 新增只读有界 `list_received_files`（`limit ≤ 100`）/ `received_files_page`（覆盖 P2P 接收与手机网页上传已完整保存文件，磁盘平铺原子落盘 + 虚拟分类 + 接收目录边界内只读磁盘存在性诚实校验，定位复用 B16）；配 **B12 完整**。严守 `DEC-008` SQLite 与 `trust_pins.json` 物理隔离 | 消除“重启即失忆”、无查询命令断点与“文件管理”顶层视图缺口（F4/F12/C.4） | [DEC-025-persistence-and-history.md](DEC-025-persistence-and-history.md) |
| **DEC-026** | **门户按需启停、中继宿主会话级授权、MIT 静态 QR 与 B17 界限（批次 C）** | **Wave 1（纯前端配套）**：**B10** 静态 vendor **Project Nayuki `QR-Code-generator` `v1.8.0` `qrcodegen.ts`（`MIT`）** 至 `apps/web-ui/shared/vendor/qrcodegen.ts`，薄封装 `shared/qr.ts`（零运行时外链、零 npm 运行时依赖、登记 `THIRD_PARTY_NOTICES.md`、**明文 HTTP 兼容档严禁生成二维码**、零新错误码）。**Wave 2**：**B7** `WebPortalAction` 增 `start`/`stop` 落地 `web_portal_enabled=false` 默认关闭并持久化启停/端口（`stop` `≤ 500 ms` 清理 `.part`，HTTP 兼容档不落库且 `10 min` 自动关）；**B9** 临时中继宿主改为「设置 → 高级 → 临时中继」会话级显式授权（默认关、不跨重启恢复）并接入整串邀请/加入（`DEC-016` 禁聊不变）。**本轮不做**：**B17** 门户“桌面→手机”下载留待独立后续 DEC | 消除手写 RS 风险并合规化扫码（F7），收口 Wave 2 常驻暴露面（F6）与必败按钮（F3），锁定 B17 边界 | [DEC-026-portal-and-relay-lifecycle.md](DEC-026-portal-and-relay-lifecycle.md) |
| **DEC-027** | **宿主对话框插件、系统通知与打开所在目录（批次 D）** | **Wave 1**：**B6** 仅在独立桌面 workspace `apps/desktop-tauri` 引入 **`tauri-plugin-dialog = "2"`**（Rust 侧封装 `ipc.rs` 既有 `pick_files` / `pick_directory`，零新增 npm 包、`capabilities/default.json` 维持最小权限零放宽、仅返路径、字节不经 IPC、零新错误码；批准前以路径输入框过渡）。**Wave 2**：**B15** 引入 Tauri 2 官方通知插件并遵循 `notification_privacy`（禁含指纹/PIN/路径/“安全”）；**B16** 新增 `reveal_saved_item`（及按需 `open_receive_dir`），仅允许由后端解析接收目录内路径并**只打开目录不执行文件**。**硬前置**：严守核壳隔离（核心 crate 零 GUI 依赖）、完成 `target/phase0/cargo-home` 离线缓存预热、**`cargo-deny` 许可审查、登记 `THIRD_PARTY_NOTICES.md` 与 SBOM** 后方可施工 | 修复 Linux “选择文件 / 换接收目录”死路（F5）与 `DiskPublishUnsupportedFs` 唯一恢复路径，补齐托盘通知与落盘定位闭环 | [DEC-027-host-dialogs-and-os-integration.md](DEC-027-host-dialogs-and-os-integration.md) |

---

## 3. Wave 1 增量命令 / 事件 / 偏好键 / `peers_cache v2` 定义总表

### 3.1 既有多端实测常量（已定点核实，直接复用）

| 常量 | 实测值 | 位置 |
| :--- | :--- | :--- |
| `DEFAULT_DISCO_PORT`（新增 `OPEN-03` 初值） | `35100`（UDP `0.0.0.0:35100`，支持 `GY_DISCO_PORT` 覆盖） | 对齐 `docs/specs/01` §13 `Hello` 金标准样例端口 `35100` |
| `DISCOVERY_PULSE_INTERVAL` | `200 ms` | `crates/gridyard-net/src/disco.rs:27` |
| `DISCOVERY_RECV_TIMEOUT` | `3 s` | `crates/gridyard-net/src/disco.rs:26` |
| `MAX_DISCOVERY_RESPONSES_PER_SECOND` | `32` | `crates/gridyard-net/src/disco.rs:25` |
| `MAX_DISCO_TARGETS` | `8` | `crates/gridyard-net/src/disco.rs:28` |
| `LISTEN_FALLBACK_PORTS` | `8` | `crates/gridyard-net/src/config.rs:35` |
| `MIN_WEB_PORTAL_PORT` / `DEFAULT_WEB_PORTAL_PORT` | `1024` / `8443` | `crates/gridyard-storage/src/prefs.rs:25,27` |
| `MAX_DEVICE_NAME_BYTES` | `64` | `crates/gridyard-storage/src/prefs.rs:29` |

### 3.2 新增 `CoreCommand` / `NetCommand` / `CoreEvent` / `HostEnvDto`

所有 `CoreCommand` / `CoreEvent` 沿用 `#[serde(tag = "type", rename_all = "snake_case")]`，命令侧 `deny_unknown_fields`，所有 `u64` / 时间戳字段一律十进制字符串。

| 层 | 变体 / 字段 | `type` 标签与字段定义 | 关键约束 / 同步错误映射 |
| :--- | :--- | :--- | :--- |
| `CoreCommand` | `RescanPeers` | `{"type":"rescan_peers"}` | 固定 2 脉冲、`200 ms` 间隔、UI 冷却 `10 s` |
| `CoreCommand` | `InquirePeer` | `{"type":"inquire_peer","address":"<ip>"}` | 仅私网/回环 IPv4/IPv6 字面量，禁 DNS；非法同步返 `ProtocolViolation` |
| `CoreCommand` | `ListKnownPeers` | `{"type":"list_known_peers"}` | 后端硬上限 `500` 条，排序 `last_seen_ms DESC, peer_id ASC` |
| `CoreCommand` | `SetPeerAlias` | `{"type":"set_peer_alias","peer_id":"<64hex>","alias":"<str\|null>"}` | `trim()` 后 UTF-8 `≤ 64 B` 无控制字符/`\0`；`None`/空串清除写 `NULL`；未配对返 `TrustRequired`，库不可用返 `HistoryStoreCorrupt` |
| `NetCommand` | `RescanPeers` | `{ reply: oneshot::Sender<Result<(), NetError>> }` | 复用 `MAX_DISCOVERY_RESPONSES_PER_SECOND = 32` |
| `NetCommand` | `InquirePeer` | `{ address: IpAddr, port: u16, reply: oneshot::Sender<Result<DiscoveredPeer, NetError>> }` | 默认 `port = 35100`，`≤ 2` 包，`3 s` 等待窗 |
| `CoreEvent`（新） | `DiscoveryStateChanged` | `{"type":"discovery_state_changed","listening":bool,"port_is_default":bool}` | 驱动「我的设备」诚实显示发现状态 |
| `CoreEvent`（新） | `InquiryFailed` | `{"type":"inquiry_failed","address":"<ip>","reason":"no_reply"\|"invalid_address"\|"rate_limited"\|"discovery_unavailable"}` | 封闭 4 值枚举，不新增错误码 |
| `CoreEvent`（扩） | `PeerDiscovered.source` | 可选 `#[serde(default, skip_serializing_if = "Option::is_none")] source: Option<String>` | 封闭值 `"broadcast"` \| `"inquiry"` \| `"presence"`；缺省兼容旧夹具 |
| `CoreEvent`（新） | `KnownPeersSnapshot` | `{"type":"known_peers_snapshot","peers":DtoKnownPeer[],"truncated":bool}` | `DtoKnownPeer`: `{ peer_id, display_name, alias?, visual_state, last_addrs[], last_tcp_port?, last_seen_ms?, last_tier?, presence }`；`visual_state` 唯一取自 `trust_pins.json`（`"Trusted"`\|`"Revoked"`\|`"MismatchLocked"`）；`presence` 为 `"online"`\|`"recently_seen"`\|`"unknown"`；历史库不可用时仍返回信任库主键集 |
| `CoreEvent`（新） | `PeerAliasUpdated` | `{"type":"peer_alias_updated","peer_id":"<64hex>","alias":"<str\|null>"}` | FIFO Actor 落库成功后回执 |
| `HostEnvDto`（扩） | `lan_candidates` | `{ address: string, interface_name: string, kind: "recommended"\|"secondary"\|"virtual"\|"link_local" }[]` | 保留既有 `GY_LAN_ADDRS` 覆盖 |

### 3.3 `app_preferences` 封闭键集（12 既有核对 + 第 13 键 `listen_port`）

| 键 | JSON 类型 / 值域 | 默认值 | 备份导出 | 变更 |
| :--- | :--- | :--- | :---: | :--- |
| `receive_dir` | string（绝对路径，`≤ 4096 B`） | `None`（首启选择） | 否 | 既有不变 |
| `resume_quota_bytes` | `u64` 十进制字符串 | `"10737418240"`（10 GiB） | 是 | 既有不变 |
| `resume_ttl_hours` | 整数（`1..=8760`） | `24` | 是 | 既有不变 |
| `compat_publish_mode` | boolean | `false` | 否 | 既有不变 |
| `material_mode` | `"auto"`\|`"glass"`\|`"solid"` | `"auto"` | 是 | 既有不变 |
| `appearance` | `"system"`\|`"light"`\|`"dark"` | `"system"` | 是 | 既有不变 |
| `motion` | `"auto"`\|`"reduced"` | `"auto"` | 是 | 既有不变 |
| `unknown_retention_path_policy` | `"block"`\|`"ask"`\|`"allow"` | `"block"` | 否 | 既有不变 |
| `notification_privacy` | `"hide_content"`\|`"show_sender_and_count"` | `"hide_content"` | 是 | 既有不变 |
| `device_name` | string（`1..=64 B`） | `None`（取主机名） | 否 | 既有不变 |
| `web_portal_enabled` | boolean | `false` | 否 | 既有不变 |
| `web_portal_port` | 整数（`1024..=65535`） | `8443` | 否 | 既有不变 |
| **`listen_port`（新增）** | 整数（`1024..=65535`，`MIN_LISTEN_PORT = 1024`） | **`None`**（首启 OS 分配后落库；回退 `LISTEN_FALLBACK_PORTS = 8` 后写回） | **否** | **DEC-024 B13** |

### 3.4 `peers_cache v1 → v2` 无损迁移与备份口径（B3）

- **迁移机制**：沿用 `crates/gridyard-storage/src/schema.rs` 常量表 `MIGRATIONS`（升为 `&[(1, V1_DDL), (2, V2_DDL)]`，`LATEST_SCHEMA_VERSION = 2`）；`user_version = 1 → 2` 前自动 `VACUUM INTO` 生成 `gridyard.db.migrate-snapshot.v1.<ts_ms>`，单事务执行并双校验 `PRAGMA user_version == MAX(schema_migrations.version) == 2`（失败 fail-closed 报 `HistoryStoreCorrupt`，高版本降级只读）。
- **既有 `v1` 四列（保留不变）**：`peer_id TEXT PRIMARY KEY`、`display_name TEXT NOT NULL`、`last_seen_ms INTEGER NOT NULL`、`last_tier TEXT CHECK (...)`。
- **新增 `V2_DDL` 三列**：
  ```sql
  ALTER TABLE peers_cache ADD COLUMN alias TEXT CHECK (alias IS NULL OR length(CAST(alias AS BLOB)) <= 64);
  ALTER TABLE peers_cache ADD COLUMN last_addrs_json TEXT NOT NULL DEFAULT '[]';
  ALTER TABLE peers_cache ADD COLUMN last_tcp_port INTEGER CHECK (last_tcp_port IS NULL OR (last_tcp_port BETWEEN 1 AND 65535));
  ```
- **写入门禁**：仅在 `PairingCompleted`、`TrustChanged`、`PeerConnectionChanged` 及已配对设备的 `PeerDiscovered` 时 `upsert`，**严禁写入未认证发现候选**。
- **备份口径**：`peers_cache` 瞬时展示列（`display_name`/`last_seen_ms`/`last_tier`/`last_addrs_json`/`last_tcp_port`）与全部密钥继续留在黑名单；`BackupDocument`（`schema_version = 1`）可选增量字段 `peer_aliases: BTreeMap<PeerIdHex64, String>`（`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`，导入校验 64-hex 键、值 `≤ 64 B` 无控制字符、禁敏感键名，绝不触碰 `trust_pins.json`）。*请负责人一并确认是否随 Wave 1 同步纳入 `peer_aliases` 导出。*

---

## 4. `GY1-` 连接名片精确字节格式与物理网卡 IP 排序

### 4.1 `GY1-` 编码与二进制字段序（总长 `46..=141 B`，大端序）

- **文本格式**：`GY1-` + 大写 Crockford Base32（`0123456789ABCDEFGHJKMNPQRSTVWXYZ`，无 `=` 填充；含前缀共 `78..=230` 字符，落入 QR Alphanumeric 模式，适配 Version 5–9 EC-M）。解码器剥离前缀后忽略空白与 `-`、大小写不敏感、映射 `I`/`L`→`1` 与 `O`→`0`，拒绝非零尾填充比特。

| 序号 | 字段 | 长度 | 编码 / 约束 |
| :---: | :--- | :--- | :--- |
| 1 | `version` | `1 B` | `u8`，固定 `0x01` |
| 2 | `peer_id` | `32 B` | 原始 32 字节（非 ASCII hex） |
| 3 | `tcp_port` | `2 B` | `u16` BE，`1..=65535` |
| 4 | `addr_count` | `1 B` | `u8`，`1..=4` |
| 5 | `addrs[i]` | `addr_count × (5 \| 17) B` | `family 1 B`（`0x04` = IPv4 + `4 B`；`0x06` = IPv6 + `16 B`）；私网/链路本地/ULA，禁公网/回环/未指定，去重且按物理网卡优先级排序 |
| 6 | `name_len` | `1 B` | `u8`，`0..=32` |
| 7 | `device_name` | `name_len B` | 有效 UTF-8，禁控制字符 |
| 8 | `crc32` | `4 B` | `u32` BE，IEEE 802.3（`0xEDB88320`）覆盖字段 1–7；仅防手抄错，不具防篡改能力 |

- **预览 UI 口径（附录 C.4）**：名片预览默认显示设备名、地址与默认折叠下拉栏（`展开核对完整设备指纹（64 位）`），点击展开完整 4×4 栅格（前 16 与后 16 高亮）零截断；严禁截断串充当身份，严禁写“安全/已验证”。

### 4.2 跨平台物理网卡 IP 四档排序（`host.rs`）

- **识别源（零新依赖）**：Linux 优先 `ip -o addr show up scope global`（回退 `hostname -I`）+ `ip route show default`（或 `/proc/net/route`）+ `/sys/class/net/<if>/device` 与虚拟前缀表；Windows 按 `ipconfig` 适配器段落头与非空默认网关；macOS 按 `ifconfig` 接口块（`en*` vs `lo*`/`utun*`/`awdl*`/`bridge*`/`vmnet*`/`vboxnet*` 等）+ `route -n get default`。
- **排序档位**：① `recommended`（默认路由物理网卡 RFC1918/ULA，置顶）→ ② `secondary`（其余物理网卡 RFC1918/ULA）→ ③ `virtual` / `link_local`（Docker `172.17.0.0/16`/WSL/VMware/VirtualBox 与 `169.254.0.0/16`/`fe80::/10`，降权默认折叠）→ ④ **过滤禁入**：公网 IP 严禁进入；`100.64.0.0/10`（Tailscale/CGNAT）与 `198.18.0.0/15`（TUN 代理）排除于 `announced_addrs` 与名片之外；回环不作跨机分享/名片首选。

---

## 5. B6 原生对话框插件（`tauri-plugin-dialog`）前置清单

- **作用域**：仅修改独立桌面 workspace `apps/desktop-tauri/src-tauri/Cargo.toml`（当前锁定 `tauri = "2.13.1"`），核心 7 crate 严禁引入。
- **Crate 与版本**：`tauri-plugin-dialog = "2"`（`MIT OR Apache-2.0`）；预热后由 `apps/desktop-tauri/src-tauri/Cargo.lock` 钉死精确小版本。
- **绑定与最小权限**：纯 Rust 侧封装（`.plugin(tauri_plugin_dialog::init())` + `ipc.rs::pick_files` / `pick_directory` 调用 `app.dialog().file()`），**零新增 npm 包**（不引 `@tauri-apps/plugin-dialog`），`apps/desktop-tauri/src-tauri/capabilities/default.json` **维持零放宽**（仅留 `core:event:allow-listen` / `core:event:allow-unlisten`，不开放任何 `dialog:*` 权限）。
- **离线缓存与验证命令（`CARGO_HOME="$PWD/target/phase0/cargo-home"`，按 `OPEN-04` 长期保留）**：
  1. `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo fetch --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml`
  2. `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo deny --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml check licenses`（并核对根工作区零 GUI / 零 `MPL-2.0`）
  3. `CARGO_HOME="$PWD/target/phase0/cargo-home" cargo test --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml && CARGO_HOME="$PWD/target/phase0/cargo-home" cargo clippy --offline --locked --manifest-path apps/desktop-tauri/src-tauri/Cargo.toml --all-targets -- -D warnings`
  4. `python3 scripts/generate_sbom.py` 并同步更新 `THIRD_PARTY_NOTICES.md`。
- **受阻退路**：若许可审查或离线缓存预热受阻，按 `Pivot` 保留设置页可校验路径输入框过渡方案（直连 `set_receive_dir`），不阻塞其他 Wave 1 项。

---

## 6. B10 离线二维码 MIT 静态单文件选型与 `THIRD_PARTY_NOTICES.md` 拟登记项

- **选型**：**Project Nayuki `QR-Code-generator`（`nayuki/QR-Code-generator`）TypeScript 单文件版 `qrcodegen.ts`**，钉死 **`v1.8.0`**（`MIT`，Copyright © Project Nayuki，上游路径 `typescript-javascript/qrcodegen.ts`，零运行时依赖，禁手写 Reed-Solomon）。
- **落位与接口**：
  - 静态 vendor 至 `apps/web-ui/shared/vendor/qrcodegen.ts`（完整保留上游版权与 MIT 头）；
  - 薄封装 `apps/web-ui/shared/qr.ts` 导出 `encodeQrSvg(text, { ecc = "M", quietZone = 4 })`（单 `<svg><path fill="currentColor"/></svg>`，零外链、零内联 `style`）与 `encodePortalQrSvg(url)`（**强校验 `https://` 前缀，遇 `http://` 明文兼容档直接拒绝抛错**）。
- **拟写入 `THIRD_PARTY_NOTICES.md` §1 的登记草案文本**：
  > - **离线二维码静态单文件（`apps/web-ui/shared/vendor/qrcodegen.ts`）**：`qrcodegen.ts`（上游 `nayuki/QR-Code-generator` **`v1.8.0`**，`MIT`，Copyright © Project Nayuki；零 npm 运行时依赖、零外链；入仓后须补记实测文件 SHA-256，符合 `DEC-009`）。

---

## 7. 批准后需同步修订的 `docs/specs/` 精确章节清单

| 规格文件 | 精确章节 | 修订内容 |
| :--- | :--- | :--- |
| `docs/specs/01-proto-v2-wire-and-ack.md` | §12、§13、新增 **附录 A** | §12 登记 `DEFAULT_DISCO_PORT = 35100`（`OPEN-03` 初值）与 B1/B2 有界规则；§13 增增量夹具说明；新增附录 A 固化 `GY1-` 二进制布局、Crockford Base32 与跨平台物理网卡 IP 排序 |
| `docs/specs/02-error-codes-and-trust-states.md` | 无改动 | Wave 1 维持既有 53 个规范错误码不变 |
| `docs/specs/03-storage-sqlite-and-backup.md` | §3.2–3.3、§3.4、§6 | §3.2–3.3 `peers_cache` `v1 → v2` 迁移（三列 DDL + `VACUUM INTO`）；§3.4 增第 13 键 `listen_port`；§6 明确 `peer_aliases` 可选导出字段与既有黑名单 |
| `docs/specs/04-web-portal-security-and-phase1-cards.md` | §1.5、§2、§3（`WP-08`/`WP-09`）、§5 | §1.5 明文 HTTP 禁生码；§2 增量 DTO、`connect_card.ts`、`shared/vendor/qrcodegen.ts` + `shared/qr.ts` 与 Rust 侧 `pick_files`/`pick_directory` 边界；§3 `WP-09` 登记 `tauri-plugin-dialog` 约束；§5 标注 `B17` 不在本轮 |

---

## 8. 一键审批签字清单

- [x] **同意登记 `DEC-024`（Wave 1）**：`DEFAULT_DISCO_PORT = 35100`、`rescan_peers` / `inquire_peer` / `inquiry_failed`、`host.rs` 四档物理网卡排序、`GY1-` 二进制布局与默认折叠 64 位指纹预览、`listen_port` 第 13 键（`1024..=65535`，默认 `None`，不导出）。
- [x] **同意登记 `DEC-025`（Wave 1）**：`peers_cache v2` 三列无损迁移、`list_known_peers`（上限 `500`）/ `set_peer_alias` / `peer_alias_updated`、B12 基础三值在线态与骨架屏；**已确认 `BackupDocument.peer_aliases` 可选导出字段随 Wave 1 同步启用**。
- [x] **同意登记 `DEC-026`（Wave 1）**：B10 引入 Project Nayuki `qrcodegen.ts v1.8.0`（`MIT`）静态单文件、明文 HTTP 禁生码、登记 `THIRD_PARTY_NOTICES.md`；锁定 `B17` 本轮不做。
- [x] **同意登记 `DEC-027`（Wave 1）**：B6 仅在 `apps/desktop-tauri` 引入 `tauri-plugin-dialog = "2"`（Rust 侧封装，零新增 npm 包，`capabilities/default.json` 零放宽），施工前闭环 `target/phase0/cargo-home` 离线缓存 + `cargo-deny` + SBOM。
- [x] **同意维持 Wave 1 零新错误码与 `core_dtos.v1.json` 零修改**。
- [x] **同意授权修订 §7 所列 `docs/specs/` 精确章节及 `THIRD_PARTY_NOTICES.md`**（另如需启用 `AGENTS.md` 文首阅读钩子，须单独确认并同步更新 `docs/STATUS.md` 指纹与 `P0-SETUP.py` 基线）。
- [x] **确认 Wave 2（B4/B7/B9/B11/B14/B15/B16/B18）延后至 Wave 1 闭环跑通后再核实与审批**。

> **签批结论（2026-12-25）**：产品负责人已批准 Wave 1 全部条目（含 `BackupDocument.peer_aliases`），授权后续按执行单 #3 推进正式登记与规格修订。
