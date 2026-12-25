# DEC-025（提案）：常用设备持久化、历史回填与偏好读写（批次 B）

## 1. 提案元信息

- **编号**：`DEC-025`（批次 B：持久化与回填）
- **状态**：`Wave 1 已批准（2026-12-25）/ Wave 2 待核实`
- **所属波次**：**分波次实施**
  - **Wave 1**：`B3`（`peers_cache v2` 与常用设备查询/别名）、`B12` 基础部分（诚实在线三态 + 启动骨架）
  - **Wave 2**：`B4`（会话历史分页回填与最近会话列表）、`B11`（统一偏好读写命令）、`B12` 完整联动（历史加载态、降级提示与本地服务断开横幅）、**`B18`（已收文件索引查询与磁盘存在性校验）**
- **覆盖范围**：`B3`、`B4`、`B11`、`B12`、`B18`
- **影响范围**：`crates/gridyard-storage`（`schema.rs` / `prefs.rs` / 历史查询接口）、`crates/gridyard-core`（`dto.rs` / `runtime.rs`）、`apps/web-ui/shared/`（`schemas.ts` / `error_catalog.ts`）、桌面前端 `state.ts` reducer 及 `docs/specs/`
- **依据文档**：[GRIDYARD_NEXT_REFORM_DECISION.md](../GRIDYARD_NEXT_REFORM_DECISION.md) 模块 1 §1.1（F4/F12）、模块 3（`B3`/`B4`/`B11`/`B12`）及 **附录 C（含 `C.4` 最终定型补充裁决）**；Wave 1（`B3` / `B12` 基础）细则已定点查码与查 `docs/specs/` 核实落定，Wave 2（`B4` / `B11` / `B18`）保留显式 `Wave 2 核实项`。

> **拟登记至 `DECISION-REGISTER.md` 摘要行（供批准后复制；复制到 `docs/decisions/DECISION-REGISTER.md` 时将权威细则文档路径补为 `../design/dec-drafts/DEC-025-persistence-and-history.md`）**
>
> | 编号 | 决策主题 | 锁定结论 | 核心依据 / 生效范围 | 权威细则文档 |
> | :--- | :--- | :--- | :--- | :--- |
> | **DEC-025** | **常用设备持久化、历史回填、偏好读写、已收文件索引与诚实在线态（批次 B）** | **Wave 1**：**B3** 将 `peers_cache` 无损迁移至 `v2`（`MIGRATIONS` + `VACUUM INTO` 快照，新增 `alias`/`last_addrs_json`/`last_tcp_port`，仅写已配对设备，严禁写未认证候选）并增 `list_known_peers` / `known_peers_snapshot`（上限 `500`）/ `set_peer_alias` / `peer_alias_updated`（零新错误码，`backup.rs` 可选增 `peer_aliases` 映射）；配 **B12 基础**（三值在线态 + 骨架屏）。**Wave 2**：**B4** 新增只读有界 `load_peer_timeline`（`limit ≤ 100`）/ `peer_timeline_page` 与 `list_recent_conversations`（`limit ≤ 50`）；**B11** 新增 `get_preferences` / `preferences_snapshot` / `set_preference`（仅封闭键集 12+1 键，明文 HTTP 兼容档永不落库）；**B18** 新增只读有界 `list_received_files`（`limit ≤ 100`）/ `received_files_page`（覆盖 P2P 接收与手机网页上传已完整保存文件，磁盘平铺原子落盘 + 虚拟分类 + 接收目录边界内只读磁盘存在性诚实校验，定位复用 B16）；配 **B12 完整**。严守 `DEC-008` SQLite 与 `trust_pins.json` 物理隔离 | 消除“重启即失忆”、无查询命令断点与“文件管理”顶层视图缺口（F4/F12/C.4） | [DEC-025-persistence-and-history.md](DEC-025-persistence-and-history.md) |

---

## 2. 决策背景与用户痛点

依据 `GRIDYARD_NEXT_REFORM_DECISION.md` 模块 1 §1.1 静态读码发现：

1. **核心层零查询命令（F4）**：`crates/gridyard-core/src/dto.rs:256-280` 的 23 个 `CoreCommand` 中没有任何查询类命令；`peers_cache` 表（`crates/gridyard-storage/src/schema.rs:74-79`）存在但核心生产路径从不读写；`chat_messages` / `transfer_sessions` 只写不回读给前端，导致用户每次重启左栏空空荡荡、给同伴起的备注丢失、主题/接收目录/设备名无法持久化读写。
2. **启动无历史回填（F12）**：`crates/gridyard-core/src/runtime.rs:241-246` 启动时仅发送 `Started { history_available }`，前端既无法回看昨天 3GB 资料是否保存成功，也在冷启时闪现空界面，且无“在线 / 最近可见 / 未知”的诚实观测状态。

---

## 3. 明确决策内容

### Wave 1：常用设备持久化与基础在线/骨架态

#### ① B3：`peers_cache` 迁移 `v2` 与常用设备命令

- **表结构无损迁移（已核实 `crates/gridyard-storage/src/schema.rs:74-79, 124-128, 246-335` 与 `docs/specs/03` §3.2–3.3）**：
  - 既有 `v1` 四列：`peer_id TEXT PRIMARY KEY`、`display_name TEXT NOT NULL`（≤ 64 B）、`last_seen_ms INTEGER NOT NULL`、`last_tier TEXT CHECK (last_tier IN ('Tier0Direct','Tier1HolePunch','Tier2PeerRelay','Tier3ServerRelay','Tier4Unreachable'))`。
  - 既有迁移机制：常量表 `MIGRATIONS: &[(u32, &str)]`（现 `&[(1, V1_DDL)]`，`LATEST_SCHEMA_VERSION = 1`），双校验 `PRAGMA user_version == MAX(schema_migrations.version) == LATEST_SCHEMA_VERSION`；`v1 → v2` 前向升级前自动 `VACUUM INTO` 生成 `gridyard.db.migrate-snapshot.v1.<ts_ms>`，单事务执行 `V2_DDL` + 写 `schema_migrations(2, ts_ms)` + 置 `PRAGMA user_version = 2`（失败 fail-closed 报 `HistoryStoreCorrupt`，高版本降级只读）。
  - `V2_DDL` 无损新增三列：
    - `alias TEXT CHECK (alias IS NULL OR length(CAST(alias AS BLOB)) <= 64)`（用户备注，对齐 `prefs.rs:336-343` `DeviceName` 校验：`trim()` 后 UTF-8 `≤ 64 B`、`MAX_PEER_ALIAS_BYTES = 64`，禁 `char::is_control` 与 `\0`；传 `None` 或裁剪后空串 `""` 表示**清除备注**，SQLite 存 `NULL`，前端回退显示 `display_name`）；
    - `last_addrs_json TEXT NOT NULL DEFAULT '[]'`（`≤ 4` 个私网/链路本地/ULA IP 字面量，结合 `DEC-024` 物理网卡 IP 优先级排序与近期成功连接地址维护）；
    - `last_tcp_port INTEGER CHECK (last_tcp_port IS NULL OR (last_tcp_port BETWEEN 1 AND 65535))`（最近监听 TCP 端口）。
- **严格写入门禁**：核心仅在 `PairingCompleted`、`TrustChanged`、`PeerConnectionChanged` 及**已配对设备**的 `PeerDiscovered` 事件时，经存储 FIFO 单写 Actor 执行 `upsert`；**严禁将未认证发现候选写入 `peers_cache`**。
- **增量命令 / 事件（`dto.rs:85, 315` `snake_case` 标签，命令侧 `deny_unknown_fields`，`u64` 十进制字符串）**：
  - `CoreCommand::ListKnownPeers` → `{"type":"list_known_peers"}`；后端硬上限 **`MAX_KNOWN_PEERS_SNAPSHOT = 500`**，按 `last_seen_ms DESC, peer_id ASC`（对齐 `history.rs:872`）；返回 `CoreEvent::KnownPeersSnapshot { peers: Vec<DtoKnownPeer>, truncated: bool }`（`DtoKnownPeer` 含 `peer_id`、`display_name`、`alias: Option<String>`、`visual_state`［**唯一取自 `trust_pins.json`**，取值 `"Trusted"` | `"Revoked"` | `"MismatchLocked"`］、`last_addrs: Vec<String>`［≤ 4］、`last_tcp_port: Option<u16>`、`last_seen_ms: Option<String>`［`u64` 十进制字符串］、`last_tier: Option<String>`、`presence: String`［`"online"` | `"recently_seen"` | `"unknown"`］）。`history_available == false` 时仍以 `trust_pins.json` 为主键集返回已配对/吊销/锁定列表（缓存字段置空、`presence: "unknown"`），严守 `DEC-008` 隔离。
  - `CoreCommand::SetPeerAlias { peer_id: String, alias: Option<String> }` → `{"type":"set_peer_alias","peer_id":"...","alias":"..."}`；入参非法同步返 `ProtocolViolation`；对端不在 `trust_pins.json` 返 `CoreEvent::Error { code: "TrustRequired", ... }`（绝不为未配对设备建行）；历史库不可用返 `HistoryStoreCorrupt`；FIFO Actor 落库成功回执 `CoreEvent::PeerAliasUpdated { peer_id: String, alias: Option<String> }`。
- **备份口径（已核实 `docs/specs/03` §6 与 `crates/gridyard-storage/src/backup.rs:4-8, 121-137`）**：`peers_cache` 现处于 `03` §6 强制黑名单，且 `BackupDocument`（`schema_version = 1`, `deny_unknown_fields`）无备注字段。拟修订方案：保留 `peers_cache` 瞬时展示列（`display_name`/`last_seen_ms`/`last_tier`/`last_addrs_json`/`last_tcp_port`）与全部密钥继续黑名单；在 `03` §6 白名单与 `BackupDocument` 中向后兼容新增可选字段 `peer_aliases: BTreeMap<PeerIdHex64, String>`（`#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]`，`schema_version` 维持 `1`；导入校验每键 64-hex、值 `≤ 64 B` 无控制字符、拒敏感键名，绝不触碰 `trust_pins.json`）。

#### ② B12（Wave 1 基础部分）：诚实在线三态与冷启骨架

- 依赖 `B3`（已配对设备）与 `DEC-024`（`B13`/`B14` 在线询问与建链事件），设备在线态收敛为诚实三值：
  - **在线**：近 `60 s` 内收到有效应答或存在已建立连接；
  - **最近可见**：展示上次观测时间戳；
  - **未知**：无有效近期观测。
- 启动拉取 `known_peers_snapshot` 完成前渲染骨架屏与“正在载入”提示，避免冷启闪空。

### Wave 2：历史回填、统一偏好读写与降级联动

#### ③ B4：会话历史分页回填与最近会话列表

- **复用既有存储能力**：直接读取 `chat_messages`、`transfer_sessions`、`transfer_items` 及既有 `list_sessions` / `list_chat_messages`（精确表结构、游标排序规则、既有函数签名与所处文件 `[Wave 2 核实项：待实现前核实 docs/specs/]`），不另造平行历史表。
- **增量只读命令 / 事件**：
  - `load_peer_timeline { peer_id, before_ms?, limit }` → `peer_timeline_page { items, has_more }`：强制硬上限 **`limit ≤ 100`**；按 `DEC-021` 铁律，IPC 中所有 `u64` / 毫秒时间戳一律序列化为十进制字符串；
  - `list_recent_conversations { limit }`（强制硬上限 **`limit ≤ 50`**）：驱动左栏会话排序与未读数（返回事件名与未读计算口径 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **脱敏与降级**：返回项仅允许相对路径/最终文件名，**严禁暴露本机绝对路径、密钥、PIN 或会话令牌**；当 `Started.history_available == false` 时，前端降级为“历史暂不可用”，**绝不阻塞实时收发**（沿用 `runtime.rs:241-246` 语义）。

#### ④ B11：统一偏好读写命令

- **增量命令 / 事件**：新增 `get_preferences` → `preferences_snapshot`、`set_preference { key, value }`。
- **封闭键集边界**：仅接受 `crates/gridyard-storage/src/prefs.rs:2-6` 既有的 **12 个封闭键**（完整键表核实结果见 `DEC-024`/Wave 1 审批包；`B11` 统一读写契约与值域回显 `[Wave 2 核实项：待实现前核实 docs/specs/]`）+ `DEC-024` 新增的 `listen_port`（共 13 键）。
- **校验与例外**：非法键或非法值回退默认值或显式拒绝（具体行为与错误码 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；`receive_dir` 必须走既有安全绝对路径校验；偏好不含任何密钥；**明文 HTTP 兼容档严格禁止落库**（`prefs.rs:6`）。

#### ⑤ B12（Wave 2 完整联动）：历史加载、不可用降级与断连横幅

- 衔接 `B4`/`B11` 补齐会话切换历史加载态、历史库不可用降级提示，以及本地服务断开持久横幅与“重试连接本地服务”动作。
- 只陈述观测事实，不推测断连根因，不把未知链路显示为直连，不伪造已读状态。

#### ⑥ B18：已收文件索引查询与磁盘存在性校验

- **覆盖范围与落盘原则**：面向所有已完整保存至指定接收目录的文件（含 P2P 接收与手机网页上传），严格维持**磁盘平铺原子落盘 + 应用内多维虚拟分类 + 磁盘存在性诚实校验**，不改动既有原子无覆盖发布路径，不在磁盘自动建分类子目录。
- **增量只读命令 / 事件**：
  - `list_received_files`（支持搜索词［匹配文件名与来源设备名/备注］、虚拟分类［`全部 / 文档 / 图片 / 音视频 / 压缩包 / 文件夹 / 其他`］、来源筛选［全部来源 / 指定设备 / 手机传文件］、排序［按时间 / 大小 / 名称］与有界分页，强制硬上限 **`limit ≤ 100`**；精确入参结构、枚举值与游标字段 `[Wave 2 核实项：待实现前核实 docs/specs/]`）→ `received_files_page`（返回脱敏条目、虚拟分类与磁盘存在性标记；精确事件字段名及 IPC `u64` 十进制字符串映射 `[Wave 2 核实项：待实现前核实 docs/specs/]`）；
  - 移除记录 / 清除失效记录动作（仅清理索引视图记录，**严禁删除磁盘文件**；具体命令名与软删/硬删语义 `[Wave 2 核实项：待实现前核实 docs/specs/]`）。
- **数据源约束（禁编造表字段）**：优先复用既有已完整保存记录；P2P 与手机网页上传各自的落盘表名、字段定义、联合索引，以及手机网页上传是否已统一入 SQLite 索引 `[Wave 2 核实项：待实现前核实 docs/specs/]`。
- **磁盘存在性校验与目录定位**：
  - 后端仅在指定接收目录边界内执行只读存在性元数据检查（防 `..` 路径穿越与符号链接逃逸，绝不打开或执行文件）；
  - 磁盘文件已不存在时诚实返回失效标记，前端灰显标注「文件已移动或删除」并禁用打开/转发，提供「清除失效记录」；
  - 「打开所在文件夹」定位动作复用 `DEC-027` B16（只定位不执行）；「转发」由前端带入群发待发列表；历史库不可用时仅降级「文件管理」列表，不阻塞实时收发。

---

## 4. 安全底线与向后兼容承诺

1. **既有 DTO 夹具零修改**：沿用 `DEC-023` 先例，保留 `core_dtos.v1.json` 既有字段、语义与测试不变；本提案所有查询与偏好命令/事件均以增量夹具与 Zod schema 校验。
2. **既有 53 个错误码零删改**：不删改既有错误码；**Wave 1（`B3`）零新增错误码**（复用 `ProtocolViolation` / `TrustRequired` / `HistoryStoreCorrupt`）；Wave 2（`B4`/`B11`/`B18`）是否新增错误码留作 `[Wave 2 核实项：待实现前核实 docs/specs/]`。
3. **不放松任何 fail-closed 与数据隔离**：
   - 严格保持 `DEC-008` 物理隔离：**`peers_cache` 仅作展示缓存，信任裁决只读 `trust_pins.json`**，不存密钥/PIN/指纹以外的身份材料；
   - 继续遵守 `DEC-022`：`Interrupted` 属在途可续传态，SQLite `transfer_sessions.terminal_state` 仍仅存 4 个硬终态（`PeerSaved` / `Cancelled` / `Rejected` / `Failed`）；
   - 所有查询只读且强分页有界（`B3: 500` / `B4: 100` & `50` / `B18: 100`），防前端或异常消息触发无界内存放大；`B18` 磁盘存在性检查严守接收目录边界，拦截路径穿越与符号链接逃逸，移除/清除记录绝不删除磁盘文件；
   - 历史库损坏或不可用时仅降级历史与文件管理查询能力，绝不跳过 `trust_pins.json` 校验或放宽写入边界。
4. **工程不变量不变**：全部业务 crate 维持 `#![forbid(unsafe_code)]`，禁用 `unwrap`/`expect`/`panic`，所有 SQLite 写入走既有 FIFO 单写 Actor（WAL/`FULL`/`foreign_keys=ON`/`busy_timeout=5000`/`autocheckpoint=1000`），保持 OS 级进程单实例锁与核壳解耦；`tests/e2e-oracle/` 保持只读禁改。

---

## 5. 需同步修订的规格与测试夹具清单

- **规格与 ADR**：
  - **Wave 1 精确章节**：`docs/specs/03-storage-sqlite-and-backup.md`（§3.2–3.3 `peers_cache v2` 与迁移、§6 `peer_aliases` 可选导出字段）及 `docs/specs/04-web-portal-security-and-phase1-cards.md`（§2 增量 DTO `list_known_peers` / `known_peers_snapshot` / `set_peer_alias` / `peer_alias_updated`）
  - **Wave 2（`B4`/`B11`/`B18`）**：`load_peer_timeline` / `list_recent_conversations` / `get_preferences` / `set_preference` / **`list_received_files`** 与 `B18` 数据源表/索引核实 `[Wave 2 核实项：待实现前核实 docs/specs/]`
  - 核对 `docs/decisions/DECISION-REGISTER.md`（批准后再更新）
- **契约夹具与前端校验**：
  - 增量 DTO 夹具（保留 `core_dtos.v1.json` 不变）
  - `apps/web-ui/shared/schemas.ts`（Zod v4，IPC `u64`/时间戳字符串校验）、`contract_parity.test.mjs`、`state.ts` reducer、`error_catalog.ts`
- **Rust 单测与集成测试**：
  - `peers_cache` `v1 → v2` 无损迁移测试；未认证候选不写入断言；`alias` 长度与边界校验
  - `load_peer_timeline` 上限 `100` 与游标翻页、脱敏（无绝对路径/秘密）与 `history_available=false` 降级不影响实时收发
  - `list_recent_conversations` 上限 `50` 与未读计数
  - `list_received_files`（B18）上限 `100`、检索/分类/来源/排序组合、接收目录边界越界与符号链接逃逸拦截、磁盘文件缺失诚实标记、`清除失效记录` 不删除磁盘文件、`history_available=false` 降级
  - `set_preference` 拒绝封闭键集之外键、拒绝明文 HTTP 兼容档落库、非法值处理
- **合规 / 离线缓存清单**：
  - 本提案复用既有 `rusqlite`（bundled SQLite 公有领域，`DEC-009`）与标准文件系统只读元数据检查，零新依赖。

---

## 6. 弃选方案与理由

| 弃选方案 | 拒绝理由 |
| :--- | :--- |
| 将常用设备、备注或偏好存于 WebView `localStorage` | 清理缓存即丢失、无法纳入业务备份导出，且违背后端为唯一事实源与核壳解耦原则 |
| 将未认证发现候选也持久化写入 `peers_cache` | 污染常用设备列表并制造“曾经见过=已经信任”的隐性错觉，增大噪声与隐私面 |
| 合并 `peers_cache` 与 `trust_pins.json` 到同一 SQLite 库 | 直接违反 `DEC-008` 物理隔离红线，导致历史库损坏波及身份信任锚点 |
| 开放无上限历史拉取或自由键值偏好表 | 放大内存/IPC 载荷 DoS 风险，破坏封闭键集审计与输入校验边界 |
| 在历史库不可用时阻断应用启动或收发 | 违背既有 `history_available` 降级设计，破坏用户核心传文件可用性 |
