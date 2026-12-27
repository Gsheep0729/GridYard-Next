// SPDX-License-Identifier: MIT OR Apache-2.0
//! 脱敏 `Command` / `Event` `DTO` 契约层（`DEC-021`，`WP-06`）。
//!
//! 前端（`Phase 1-β` 的 `zod v4`）与本 crate 之间的唯一线契约：
//!
//! - 内部标签 `type`（`snake_case`）；全部 `u64` 为**十进制字符串**（[`gridyard_proto::json_scalar::u64_decimal`]，
//!   与线协议 / `IPC` 口径统一，规避 `2^53` 精度丢失）；`u16` / `u32` / `bool` / 枚举用 `JSON` 原生类型。
//! - 命令侧 `deny_unknown_fields`：前端不得提交契约之外的字段；入参在边界层再经 [`CoreCommand::validate`]
//!   校验（`peer_id` 必须 64 位小写 hex、地址必须是 `IP` 字面量（零 `DNS`）、源路径必须绝对且不含 `..`）。
//! - 事件侧**脱敏**：只含相对路径 / 最终文件名 / 规范错误码 / 前缀分类，绝不含用户主目录绝对路径、`PIN`、
//!   令牌、私钥或 `Rust Debug` 字符串。
//! - 错误码严格取自 [`gridyard_proto::ErrorCode`]（与 `error_codes.v1.json` 夹具同一集合）。
//!
//! 共享夹具：`tests/fixtures/core_dtos.v1.json`（每个命令与事件至少一条样本 + 负向样本），由集成测试
//! 做双向断言（夹具 → `Rust` → 与夹具结构相等），供 `Phase 1-β` 的 `zod` 契约做同一夹具的对向校验。

use std::collections::BTreeMap;
use std::net::SocketAddr;
#[cfg(windows)]
use std::path::Prefix;
use std::path::{Component, Path};

use gridyard_proto::error_code::ErrorCode;
use gridyard_storage::{
    MAX_PEER_TIMELINE_LIMIT, MAX_RECEIVED_FILES_LIMIT, MAX_RECEIVED_FILES_QUERY_BYTES,
    MAX_RECENT_CONVERSATIONS_LIMIT, MAX_REMOVE_RECEIVED_RECORDS, PreferenceKey, PreferenceValue,
    ReceivedFileCategory, ReceivedFileSort, ReceivedFileSource, TimelineKind, check_lower_uuid,
    parse_item_id,
};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;

use crate::error::CoreError;

/// `known_peers_snapshot` 返回的硬上限（`DEC-025`）。
pub const MAX_KNOWN_PEERS: usize = 500;
/// `set_peer_alias` 允许的最大 UTF-8 字节数（`DEC-025`）。
pub const MAX_PEER_ALIAS_BYTES: usize = 64;

/// 已配对设备摘要（`visual_state` 唯一取自 `trust_pins.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoKnownPeer {
    /// 对端标识（64 位小写 hex）。
    pub peer_id: String,
    /// 对端自称展示名。
    pub display_name: String,
    /// 本地用户备注（`≤ 64 B` UTF-8）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<String>,
    /// 权威信任视觉态：`Trusted` | `Revoked` | `MismatchLocked`。
    pub visual_state: String,
    /// 最近地址列表（最多 4 个私网/链路本地/ULA/回环 IP 字面量）。
    pub last_addrs: Vec<String>,
    /// 最近端口（`1..=65535`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tcp_port: Option<u16>,
    /// 最近可见时刻（Unix 纪元毫秒，十进制字符串）。
    #[serde(
        with = "gridyard_proto::json_scalar::u64_decimal_opt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub last_seen_ms: Option<u64>,
    /// 最近可达路径层。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_tier: Option<String>,
    /// 在线状态：`online` | `recently_seen` | `unknown`。
    pub presence: String,
}

/// 建连目标（`IP` 字面量 + 端口；前端不得提交主机名）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoTarget {
    /// 对端标识（64 位小写 hex）。
    pub peer_id: String,
    /// 直连候选地址（`IP` 字面量，端口取 `tcp_port`；零 `DNS`）。
    pub addresses: Vec<String>,
    /// 对端宣告的 TCP 端口。
    pub tcp_port: u16,
}

/// 传输条目摘要（脱敏：仅相对路径与规模）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoFile {
    /// 条目序号。
    pub index: u32,
    /// 相对路径。
    pub rel_path: String,
    /// 字节数（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub size: u64,
    /// 块长。
    pub chunk_size: u32,
}

/// Web 门户控制动作（桌面端管理面板入口）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WebPortalAction {
    /// 按需启动门户（`DEC-026` B7；可选指定端口）。
    Start {
        /// 目标端口（`1024..=65535`，缺省沿用开发覆盖或持久化 `web_portal_port`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
    },
    /// 按需停止门户并立即撤销会话、`≤500 ms` 清理 `.part`（`DEC-026` B7）。
    Stop,
    /// 一键吊销全部 Web 会话。
    RevokeSessions,
    /// 一键换 `PIN`。
    RotatePin,
    /// 一键换端口。
    ChangePort {
        /// 新端口（`1024..=65535`）。
        port: u16,
    },
    /// 开启 `HTTP` 兼容档（须精确确认串）。
    EnableCompatHttp {
        /// 精确确认串。
        confirmation: String,
    },
    /// 关闭 `HTTP` 兼容档。
    DisableCompatHttp,
    /// 地址变化后以同一私钥重签证书。
    RefreshCertificate {
        /// 本机全部 `LAN IP`。
        lan_addrs: Vec<String>,
        /// `<host>.local`。
        host_local_name: Option<String>,
    },
}

/// B9 本机私有中继邀请角色枚举（`DEC-026`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RelayInviteRoleDto {
    /// 发送端角色。
    Sender,
    /// 接收端角色。
    Receiver,
}

/// B4 传输会话时间线条目内文件子项（脱敏，无绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoTimelineFileItem {
    /// 会话内文件索引（JSON 整数）。
    pub file_index: u32,
    /// 相对路径。
    pub rel_path: String,
    /// 避让后的最终文件名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_name: Option<String>,
    /// 字节数（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub size_bytes: u64,
    /// 条目状态（`saved` | `failed` | `incomplete`）。
    pub item_state: String,
}

/// B4 统一时间线封闭枚举条目（`DEC-025`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DtoTimelineItem {
    /// 聊天消息条目。
    Chat {
        /// 消息 UUID。
        msg_id: String,
        /// `send` | `recv`。
        direction: String,
        /// 正文。
        body: String,
        /// `sent` | `delivered`（绝无 `read`）。
        delivery_state: String,
        /// 路径层。
        path_tier: String,
        /// 时间戳（Unix 毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        timestamp_ms: u64,
    },
    /// 传输会话条目。
    Transfer {
        /// 会话 ID（32-hex）。
        session_id: String,
        /// `send` | `recv` | `web_recv`。
        direction: String,
        /// 四硬终态之一。
        terminal_state: String,
        /// 路径层。
        transport_tier: String,
        /// 总文件数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        total_files: u64,
        /// 已保存文件数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        saved_files: u64,
        /// 失败文件数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        failed_files: u64,
        /// 创建时刻（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        created_at_ms: u64,
        /// 结束时刻（十进制字符串）。
        #[serde(
            with = "gridyard_proto::json_scalar::u64_decimal_opt",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        finished_at_ms: Option<u64>,
        /// 现存子条目。
        items: Vec<DtoTimelineFileItem>,
    },
}

/// B4 最近会话摘要 DTO（`DEC-025`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoRecentConversation {
    /// 对端 64-hex ID。
    pub peer_id: String,
    /// 最近活动时刻（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub last_activity_ms: u64,
    /// `chat` | `transfer`。
    pub last_kind: String,
    /// 脱敏预览摘要（无路径、无分隔符）。
    pub last_preview: String,
    /// 本端未查看入站聊天条数（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub unread_count: u64,
}

/// B18 已收文件脱敏 DTO（绝不含绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DtoReceivedFile {
    /// 稳定定位键：`<session_id>:<file_index>`。
    pub item_id: String,
    /// 32-hex 会话 ID。
    pub session_id: String,
    /// 文件索引（JSON 整数）。
    pub file_index: u32,
    /// 展示文件名。
    pub file_name: String,
    /// 接收目录内相对路径。
    pub rel_path: String,
    /// `p2p` | `web_portal`。
    pub source_kind: String,
    /// 对端 64-hex ID（`web_portal` 为 `null`）。
    pub peer_id: Option<String>,
    /// 展示来源名（`web_portal` 恒 `"手机网页上传"`）。
    pub source_label: String,
    /// 具体分类（非 `all`）。
    pub category: String,
    /// 文件大小（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub size_bytes: u64,
    /// 保存时刻（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub saved_at_ms: u64,
    /// 接收目录边界内只读磁盘存在性结论。
    pub exists_on_disk: bool,
}

/// 带批次的命令仍使用原有 broadcast_files 标签，禁止额外的线标签。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
enum BroadcastTag {
    #[serde(rename = "broadcast_files")]
    Files,
}

/// DEC-028b 的增量请求，保留旧版 Rust BroadcastFiles 字段构造方式。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastBatch {
    #[serde(rename = "type")]
    tag: BroadcastTag,
    /// 同批次重试时复用的本地 ID。
    pub batch_id: String,
    /// 首次选择或重试的目标。
    pub targets: Vec<DtoTarget>,
    /// 同一批次保持不变的原始路径。
    pub sources: Vec<String>,
}

/// 单个目标的启动结果，不代表对端已保存。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BroadcastStartResult {
    /// 接收方标识。
    pub peer_id: String,
    /// Net 已确认分配传输会话。
    pub started: bool,
    /// 已启动目标的真实传输 ID。
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub session_id: Option<String>,
    /// 仅在未启动时返回规范错误码。
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub code: Option<ErrorCode>,
}

fn is_nonzero_hex32(value: &str) -> bool {
    gridyard_proto::json_scalar::SessionId::from_hex(value).is_some_and(|id| !id.is_zero())
}

fn read_batch_id<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let value = String::deserialize(de)?;
    if !is_nonzero_hex32(&value) {
        return Err(serde::de::Error::custom("invalid batch id"));
    }
    Ok(value)
}

fn read_broadcast_results<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Vec<BroadcastStartResult>, D::Error> {
    let results = Vec::<BroadcastStartResult>::deserialize(de)?;
    let mut seen = std::collections::HashSet::new();
    if !(1..=crate::fanout::FANOUT_MAX_SELECTED).contains(&results.len())
        || results.iter().any(|row| {
            validate_peer_id(&row.peer_id).is_err()
                || !seen.insert(&row.peer_id)
                || !match (&row.session_id, &row.code) {
                    (Some(id), None) => row.started && is_nonzero_hex32(id),
                    (None, Some(code)) => !row.started && code.is_canonical(),
                    _ => false,
                }
        })
    {
        return Err(serde::de::Error::custom("invalid broadcast results"));
    }
    Ok(results)
}

fn read_policy_peer<'de, D: serde::Deserializer<'de>>(de: D) -> Result<String, D::Error> {
    let peer = String::deserialize(de)?;
    validate_peer_id(&peer).map_err(serde::de::Error::custom)?;
    Ok(peer)
}

fn read_policy_generation<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
    let generation = read_connection_generation(de)?;
    if generation == 0 {
        return Err(serde::de::Error::custom("zero connection generation"));
    }
    Ok(generation)
}

fn read_connection_generation<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
    let raw = String::deserialize(de)?;
    raw.parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == raw)
        .ok_or_else(|| serde::de::Error::custom("invalid connection generation"))
}

/// 协调服的即时状态，不代表任何目录设备已通过信任校验。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordState {
    /// 未启用。
    #[default]
    Disabled,
    /// 正在尝试连接。
    Connecting,
    /// 已完成目录注册与轮询。
    Connected,
    /// 连接出错，等待重试。
    Error,
}

fn read_coord_token<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<String>, D::Error> {
    String::deserialize(de)
        .map(Some)
        .map_err(|_| serde::de::Error::custom("invalid coordination credential"))
}

/// 前端提交的用户意图。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CoreCommand {
    /// 一次提交整组校内协调服配置，省略口令表示清空。
    ConfigureCoordServer {
        /// 是否启用。
        enabled: bool,
        /// 内网 IP 与端口。
        addr: String,
        /// 隔离分区。
        partition: String,
        /// 仅内存中有效的可选访问口令。
        #[serde(
            default,
            deserialize_with = "read_coord_token",
            skip_serializing_if = "Option::is_none"
        )]
        auth_token: Option<String>,
    },
    /// 发起 `SAS` 配对（会先建连以取得 `TLS Exporter`）。
    StartPairing {
        /// 对端。
        target: DtoTarget,
    },
    /// 本机用户确认比对值一致。
    ConfirmPairing {
        /// 对端标识。
        peer_id: String,
    },
    /// 本机用户判定比对值不一致。
    ReportPairingMismatch {
        /// 对端标识。
        peer_id: String,
    },
    /// 取消进行中的配对。
    CancelPairing {
        /// 对端标识。
        peer_id: String,
    },
    /// 吊销信任（保留吊销记录）。
    RevokeTrust {
        /// 对端标识。
        peer_id: String,
    },
    /// 显式「备份并修复」信任库（仅 `StoreCorruptOrUnreadable` 时有效）。
    RepairTrustStore,
    /// 向单个对端发送文件 / 目录。
    SendFiles {
        /// 对端。
        target: DtoTarget,
        /// 源路径（绝对路径；后端做安全校验）。
        sources: Vec<String>,
    },
    /// 群发：12 选 10 隐私隔离调度。
    BroadcastFiles {
        /// 全部候选对端（可达性由后端判定）。
        targets: Vec<DtoTarget>,
        /// 源路径。
        sources: Vec<String>,
    },
    /// 受理传入传输。
    AcceptTransfer {
        /// 会话标识。
        session_id: String,
    },
    /// 拒收传入传输。
    RejectTransfer {
        /// 会话标识。
        session_id: String,
        /// 脱敏原因。
        reason: Option<String>,
    },
    /// 取消传输。
    CancelTransfer {
        /// 会话标识。
        session_id: String,
        /// 脱敏原因。
        reason: Option<String>,
    },
    /// 续传已中断的会话（同 `session_id` + 更高代次）。
    ResumeTransfer {
        /// 会话标识。
        session_id: String,
    },
    /// 发送聊天（中继连接尚未双向同意时后端回 `ChatRelayForbidden`）。
    SendChat {
        /// 对端。
        target: DtoTarget,
        /// 正文。
        body: String,
        /// 可选前端关联 ID（仅回显于 `ChatSent`，不上线协议）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        correlation_id: Option<String>,
    },
    /// 授权探测并产出 `R3` 诊断。
    Probe {
        /// 对端。
        target: DtoTarget,
    },
    /// 一键开启临时 Peer Relay 宿主。
    StartRelayHost,
    /// 关闭中继宿主。
    StopRelayHost,
    /// 为一对端点签发并投递中继邀请。
    IssueRelayInvites {
        /// 发起端。
        sender: DtoTarget,
        /// 接收端。
        receiver: DtoTarget,
    },
    /// 以收到的邀请加入中继配对。
    JoinRelay {
        /// 中继地址（`IP:端口` 字面量）。
        relay_addr: String,
        /// 中继配对标识（32 位小写 hex）。
        pairing_id: String,
        /// 票据标识。
        ticket_id: String,
        /// 角色：`sender` | `receiver`。
        role: String,
        /// 到期时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        expires_at_ms: u64,
        /// 票据 `MAC`（64 位小写 hex）。
        mac_hex: String,
    },
    /// 设置接收目录。
    SetReceiveDir {
        /// 绝对路径。
        path: String,
    },
    /// Web 门户控制。
    WebPortal {
        /// 动作。
        action: WebPortalAction,
    },
    /// 运行期切换兼容发布模式开关（默认关闭；仅显式开启后才走 `publish_compat_journaled`）。
    SetCompatPublishMode {
        /// `true` = 开启非原子兼容发布（写意图日志），`false` = 恢复默认无覆盖原子发布。
        enabled: bool,
    },
    /// 导出只读零秘密业务备份摘要（经 `gridyard-storage::HistoryHandle` 读取持久化计数）。
    ExportBackupSummary,
    /// 触发一次有界 UDP 双脉冲重扫（`2` 脉冲、`200 ms` 间隔）。
    RescanPeers,
    /// 只输私网/回环 IP 字面量发起单播询问（严禁公网与 DNS）。
    InquirePeer {
        /// 私网/回环 IPv4 或 IPv6 字面量。
        address: String,
    },
    /// 查询已知（已配对/已钉扎）设备快照（上限 `500` 条）。
    ListKnownPeers,
    /// 设置或清除已配对设备的本地备注（`≤ 64 B` UTF-8，无控制字符）。
    SetPeerAlias {
        /// 对端标识（64 位小写 hex）。
        peer_id: String,
        /// 备注文本（`None` 或空串清除为 `NULL`）。
        alias: Option<String>,
    },
    /// B14：对近 30 天活跃前 20 台已配对设备执行单脉冲存在性探测（多余字段由 serde 拒收）。
    RefreshPresence {},
    /// B4：按复合游标分页读取单个对端的统一时间线。
    LoadPeerTimeline {
        /// 对端 64-hex ID。
        peer_id: String,
        /// 游标时间戳（十进制字符串）。
        #[serde(
            with = "gridyard_proto::json_scalar::u64_decimal_opt",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        before_ms: Option<u64>,
        /// 游标种类：`chat` | `transfer`。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_kind: Option<String>,
        /// 游标 ID（32-hex 或小写 UUID）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_id: Option<String>,
        /// 页大小（`1..=100`）。
        limit: u32,
    },
    /// B4：读取最近有持久化互动的会话列表。
    ListRecentConversations {
        /// 页大小（`1..=50`）。
        limit: u32,
    },
    /// B4：将本端某对端会话的未读内存水位推进至当前时刻（无回执事件、不发对端已读）。
    MarkConversationRead {
        /// 对端 64-hex ID。
        peer_id: String,
    },
    /// B11：读取全部 17 个封闭偏好键快照。
    GetPreferences,
    /// B11：严格校验并写入单一偏好键（非法键/值显式拒为 `ProtocolViolation`）。
    SetPreference {
        /// 封闭 14 键之一。
        key: String,
        /// 严格类型 JSON 值。
        value: JsonValue,
    },
    /// B18：查询已完整保存的接收文件分页。
    ListReceivedFiles {
        /// 可选检索词。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<String>,
        /// 7 值封闭分类。
        category: String,
        /// 3 值封闭来源。
        source: String,
        /// `source == "peer"` 时必填。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_id: Option<String>,
        /// 3 值封闭排序。
        sort: String,
        /// 游标排序键。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_sort_key: Option<String>,
        /// 游标项 ID。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before_item_id: Option<String>,
        /// 页大小（`1..=100`）。
        limit: u32,
    },
    /// B18：移除指定已收文件索引行（单批 `≤ 100`，零磁盘删除）。
    RemoveReceivedRecords {
        /// 项 ID 列表（`<32hex>:<u32>`）。
        item_ids: Vec<String>,
    },
    /// B18：清除确定磁盘缺失的已收文件索引行（零磁盘删除）。
    ClearMissingReceivedRecords,
    /// 四阶段有序停机。
    Shutdown,
    /// 仅允许本次受信的中继连接聊天。
    SetRelayChatPolicy {
        /// 当前设备。
        peer_id: String,
        /// 连接代次，非文件传输 ID。
        #[serde(
            serialize_with = "gridyard_proto::json_scalar::u64_decimal::serialize",
            deserialize_with = "read_connection_generation"
        )]
        session_id: u64,
        /// 本端显式选择。
        allow: bool,
    },
    /// 严格使用原标签且必须携带 batch_id，放在最后由 serde 兼容旧调用。
    #[serde(untagged)]
    BroadcastBatch(BroadcastBatch),
}

/// 只读零秘密业务备份摘要偏好子集（仅封闭非秘密字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupSummaryPreferencesDto {
    /// 本机设备名。
    pub device_name: String,
    /// 界面材质档位（若历史库中已保存）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_mode: Option<String>,
    /// 兼容发布模式运行时开关。
    pub compat_publish_mode: bool,
    /// 接收目录（仅在已配置时提供）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receive_dir: Option<String>,
}

/// 只读零秘密业务备份摘要（天然排除私钥、身份密钥与 `trust_pins.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupSummaryDto {
    /// 摘要结构版本（恒为 `1`）。
    pub schema_version: u32,
    /// 导出时刻（Unix 纪元毫秒，十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub exported_at_ms: u64,
    /// 强制排除秘密材料（构造保证恒为 `true`）。
    pub exclude_secrets: bool,
    /// 导入后须重新配对（构造保证恒为 `true`）。
    pub requires_repairing_on_import: bool,
    /// 封闭偏好子集。
    pub preferences: BackupSummaryPreferencesDto,
    /// 持久化传输会话计数（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub session_count: u64,
    /// 持久化聊天消息计数（十进制字符串）。
    #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
    pub chat_count: u64,
}

// Never format raw command bodies (credentials, invitations or private file paths).
impl std::fmt::Debug for CoreCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreCommand")
            .field("type", &self.tag())
            .finish_non_exhaustive()
    }
}

impl CoreCommand {
    /// 构造带本机批次 ID 的群发请求。
    pub fn broadcast_batch(
        batch_id: String,
        targets: Vec<DtoTarget>,
        sources: Vec<String>,
    ) -> Self {
        Self::BroadcastBatch(BroadcastBatch {
            tag: BroadcastTag::Files,
            batch_id,
            targets,
            sources,
        })
    }

    /// 全部命令的 `type` 标签（与枚举变体一一对应，供契约夹具与前端查表）。
    pub const TAGS: &'static [&'static str] = &[
        "start_pairing",
        "confirm_pairing",
        "report_pairing_mismatch",
        "cancel_pairing",
        "revoke_trust",
        "repair_trust_store",
        "send_files",
        "broadcast_files",
        "accept_transfer",
        "reject_transfer",
        "cancel_transfer",
        "resume_transfer",
        "send_chat",
        "probe",
        "start_relay_host",
        "stop_relay_host",
        "issue_relay_invites",
        "join_relay",
        "set_receive_dir",
        "web_portal",
        "set_compat_publish_mode",
        "export_backup_summary",
        "rescan_peers",
        "inquire_peer",
        "list_known_peers",
        "set_peer_alias",
        "refresh_presence",
        "load_peer_timeline",
        "list_recent_conversations",
        "mark_conversation_read",
        "get_preferences",
        "set_preference",
        "list_received_files",
        "remove_received_records",
        "clear_missing_received_records",
        "shutdown",
        "set_relay_chat_policy",
        "configure_coord_server",
    ];

    /// 该命令的 `type` 标签（穷尽匹配：新增变体而忘记登记 `TAGS` 时编译失败）。
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        match self {
            Self::ConfigureCoordServer { .. } => "configure_coord_server",
            Self::StartPairing { .. } => "start_pairing",
            Self::ConfirmPairing { .. } => "confirm_pairing",
            Self::ReportPairingMismatch { .. } => "report_pairing_mismatch",
            Self::CancelPairing { .. } => "cancel_pairing",
            Self::RevokeTrust { .. } => "revoke_trust",
            Self::RepairTrustStore => "repair_trust_store",
            Self::SendFiles { .. } => "send_files",
            Self::BroadcastFiles { .. } | Self::BroadcastBatch(_) => "broadcast_files",
            Self::SetRelayChatPolicy { .. } => "set_relay_chat_policy",
            Self::AcceptTransfer { .. } => "accept_transfer",
            Self::RejectTransfer { .. } => "reject_transfer",
            Self::CancelTransfer { .. } => "cancel_transfer",
            Self::ResumeTransfer { .. } => "resume_transfer",
            Self::SendChat { .. } => "send_chat",
            Self::Probe { .. } => "probe",
            Self::StartRelayHost => "start_relay_host",
            Self::StopRelayHost => "stop_relay_host",
            Self::IssueRelayInvites { .. } => "issue_relay_invites",
            Self::JoinRelay { .. } => "join_relay",
            Self::SetReceiveDir { .. } => "set_receive_dir",
            Self::WebPortal { .. } => "web_portal",
            Self::SetCompatPublishMode { .. } => "set_compat_publish_mode",
            Self::ExportBackupSummary => "export_backup_summary",
            Self::RescanPeers => "rescan_peers",
            Self::InquirePeer { .. } => "inquire_peer",
            Self::ListKnownPeers => "list_known_peers",
            Self::SetPeerAlias { .. } => "set_peer_alias",
            Self::RefreshPresence {} => "refresh_presence",
            Self::LoadPeerTimeline { .. } => "load_peer_timeline",
            Self::ListRecentConversations { .. } => "list_recent_conversations",
            Self::MarkConversationRead { .. } => "mark_conversation_read",
            Self::GetPreferences => "get_preferences",
            Self::SetPreference { .. } => "set_preference",
            Self::ListReceivedFiles { .. } => "list_received_files",
            Self::RemoveReceivedRecords { .. } => "remove_received_records",
            Self::ClearMissingReceivedRecords => "clear_missing_received_records",
            Self::Shutdown => "shutdown",
        }
    }
}

/// 呈现给前端的脱敏状态快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreEvent {
    /// 不包含任何口令的校内协调服状态。
    CoordServerStatusChanged {
        /// 是否启用。
        enabled: bool,
        /// 已配置的 IP 与端口。
        addr: String,
        /// 隔离分区。
        partition: String,
        /// 当前状态。
        state: CoordState,
        /// 仅允许本机生成的固定错误原因。
        error: Option<String>,
    },
    /// 组合根启动完成。
    Started {
        /// 本机对端标识。
        device_id: String,
        /// 监听端口。
        listen_port: u16,
        /// 历史库是否可用。
        history_available: bool,
        /// 信任库状态：`healthy` | `corrupt_or_unreadable`。
        trust_store_state: String,
        /// 是否已设置接收目录。
        receive_dir_set: bool,
    },
    /// 发现报文线索（未认证宣告）。
    PeerDiscovered {
        /// 对端标识（未经核验）。
        peer_id: String,
        /// 设备名。
        device_name: String,
        /// 宣告端口。
        tcp_port: u16,
        /// 观察到的来源地址。
        address: String,
        /// 可选发现来源：`broadcast` | `inquiry` | `presence` | `directory`（向后兼容旧夹具可缺省）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
    /// 对端信任视觉态变化：`Untrusted` | `Pending` | `Trusted` | `Revoked` | `MismatchLocked`。
    TrustChanged {
        /// 对端标识。
        peer_id: String,
        /// 视觉态。
        visual_state: String,
    },
    /// 已钉扎对端出示不同公钥，进入 `MismatchLocked` 阻断态。
    TrustMismatchDetected {
        /// 对端标识。
        peer_id: String,
        /// 本地已钉扎公钥指纹（64 位小写 hex）。
        pinned_fingerprint: String,
        /// 对端本次出示公钥指纹（64 位小写 hex）。
        received_fingerprint: String,
        /// 错配锁定标志落盘是否失败。
        persist_failed: bool,
    },
    /// 对端连接建立 / 断开及路径层级变化。
    PeerConnectionChanged {
        /// 对端标识。
        peer_id: String,
        /// 路径层级：`Tier0Direct` | `Tier1HolePunch` | `Tier2PeerRelay` | `Tier3ServerRelay`，断开时为 `None`。
        path_tier: Option<String>,
        /// 是否已连接。
        connected: bool,
    },
    /// 需在本机屏幕显示的配对比对值。
    PairingCode {
        /// 对端标识。
        peer_id: String,
        /// 6 位 `SAS` 或完整 64-hex 指纹。
        code: String,
    },
    /// 配对成功并已写入 `Trusted`。
    PairingCompleted {
        /// 对端标识。
        peer_id: String,
    },
    /// 配对失败 / 冷却锁定。
    PairingFailed {
        /// 对端标识（冷却锁定时可缺省）。
        peer_id: Option<String>,
        /// 规范错误码。
        code: String,
        /// 冷却剩余毫秒（十进制字符串）。
        #[serde(
            with = "gridyard_proto::json_scalar::u64_decimal_opt",
            skip_serializing_if = "Option::is_none",
            default
        )]
        retry_in_ms: Option<u64>,
    },
    /// 对端发来传输请求，等待本机接收确认。
    TransferOffered {
        /// 会话标识。
        session_id: String,
        /// 对端标识。
        peer_id: String,
        /// 对端设备名。
        device_name: String,
        /// 根名。
        root_name: String,
        /// 是否目录。
        is_directory: bool,
        /// 文件数。
        total_files: u32,
        /// 总字节（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        total_bytes: u64,
        /// 文件条目。
        files: Vec<DtoFile>,
        /// 确认时限（Unix 纪元毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        decide_deadline_ms: u64,
    },
    /// 本机发起的传输已登记。
    TransferStarted {
        /// 会话标识。
        session_id: String,
        /// 对端标识。
        peer_id: String,
        /// 对端设备名。
        device_name: String,
        /// 根名。
        root_name: String,
        /// 是否目录。
        is_directory: bool,
        /// 文件数。
        total_files: u32,
        /// 总字节（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        total_bytes: u64,
        /// 文件条目。
        files: Vec<DtoFile>,
        /// 传输代次（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        transfer_generation: u64,
    },
    /// 传输进度。
    TransferProgress {
        /// 会话标识。
        session_id: String,
        /// 条目序号。
        file_index: u32,
        /// 已确认字节（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        bytes_done: u64,
        /// 条目总字节（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        bytes_total: u64,
    },
    /// 条目已无覆盖发布。
    TransferItemSaved {
        /// 会话标识。
        session_id: String,
        /// 条目序号。
        file_index: u32,
        /// 相对路径。
        rel_path: String,
        /// 最终文件名（含 `name (n)` 避让）。
        final_name: String,
    },
    /// 传输进入硬终态。
    TransferFinished {
        /// 会话标识。
        session_id: String,
        /// 对端标识（Web 接收为空）。
        peer_id: Option<String>,
        /// 方向：`send` | `recv` | `web_recv`。
        direction: String,
        /// 硬终态：`PeerSaved` | `Cancelled` | `Rejected` | `Failed`。
        terminal_state: String,
        /// 已保存条目数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        saved: u64,
        /// 失败条目数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        failed: u64,
        /// 未开始条目数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        incomplete: u64,
        /// 致命错误码。
        error_code: Option<String>,
    },
    /// 传输因断连 / 强杀中断（可续传非硬终态 `Interrupted`）。
    TransferInterrupted {
        /// 会话标识。
        session_id: String,
        /// 对端标识。
        peer_id: String,
    },
    /// 收到聊天消息（已落库）。
    ChatReceived {
        /// 对端标识。
        peer_id: String,
        /// 消息标识。
        msg_id: String,
        /// 发送时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        utc_ms: u64,
        /// 正文。
        body: String,
    },
    /// 本机消息已发出。
    ChatSent {
        /// 消息标识。
        msg_id: String,
        /// 对端标识（64 位小写 hex；向后兼容旧夹具可缺省）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer_id: Option<String>,
        /// 回显发起命令的 `correlation_id`（向后兼容旧夹具可缺省）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        correlation_id: Option<String>,
    },
    /// 本机消息送达状态。
    ChatDelivered {
        /// 消息标识。
        msg_id: String,
        /// `Delivered` | `Duplicate`。
        status: String,
    },
    /// 聊天发送失败。
    ChatFailed {
        /// 消息标识（尚未生成时可缺省）。
        msg_id: Option<String>,
        /// 规范错误码（未获双向同意的中继连接为 `ChatRelayForbidden`）。
        code: String,
    },
    /// `R3` 诊断报告。
    DiagnosticReady {
        /// 报告（`gridyard_proto::r3` 严格模型）。
        report: gridyard_proto::r3::R3DiagnosticReport,
    },
    /// 中继宿主状态变化。
    RelayHostChanged {
        /// 是否在监听。
        listening: bool,
        /// 监听地址（`IP:端口`）。
        address: Option<String>,
        /// 到期时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(
            with = "gridyard_proto::json_scalar::u64_decimal_opt",
            skip_serializing_if = "Option::is_none",
            default
        )]
        expires_at_ms: Option<u64>,
    },
    /// 收到中继邀请。
    RelayInvited {
        /// 邀请者标识。
        from: String,
        /// 中继地址。
        relay_addr: String,
        /// 到期时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        expires_at_ms: u64,
    },
    /// Web 门户已启动。
    WebPortalStarted {
        /// 访问地址。
        urls: Vec<String>,
        /// 证书指纹（64 位小写 hex）。
        fingerprint_hex: String,
        /// 端口。
        port: u16,
    },
    /// 门户证书重签。
    WebPortalCertificateChanged {
        /// 新指纹。
        fingerprint_hex: String,
    },
    /// 连续错 `PIN` 锁定。
    WebPortalPinLocked {
        /// 解锁时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        locked_until_ms: u64,
    },
    /// `PIN` 锁定到期。
    WebPortalPinUnlocked,
    /// 某会话通过 `PIN` 验证。
    WebPortalSessionAuthorized {
        /// 是否已核验指纹。
        verified: bool,
    },
    /// Web 上传完成并已无覆盖发布。
    WebPortalUploadCompleted {
        /// 最终文件名。
        file_name: String,
        /// 字节数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        bytes: u64,
        /// 内容 `SHA-256`。
        sha256_hex: String,
    },
    /// Web 上传中止。
    WebPortalUploadAborted {
        /// 规范错误码。
        error_code: String,
    },
    /// `HTTP` 兼容档开关变化。
    WebPortalCompatChanged {
        /// 是否开启。
        enabled: bool,
        /// 明文端口。
        port: Option<u16>,
        /// 到期时刻（Unix 纪元毫秒，十进制字符串）。
        #[serde(
            with = "gridyard_proto::json_scalar::u64_decimal_opt",
            skip_serializing_if = "Option::is_none",
            default
        )]
        expires_at_ms: Option<u64>,
    },
    /// 开始停机。
    ShuttingDown,
    /// 停机完成。
    ShutdownFinished {
        /// 停止新接入完成时刻（单调毫秒，十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        stop_accept_ms: u64,
        /// 网络汇合完成时刻。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        net_drain_ms: u64,
        /// 存储 `FIFO` 排空完成时刻。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        storage_drain_ms: u64,
        /// 可退出时刻。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        exit_ready_ms: u64,
        /// 孤儿任务数（十进制字符串）。
        #[serde(with = "gridyard_proto::json_scalar::u64_decimal")]
        orphan_tasks: u64,
    },
    /// UDP 发现监听状态（诚实上报是否绑定在默认端口 `35100`）。
    DiscoveryStateChanged {
        /// 是否正在监听。
        listening: bool,
        /// 是否绑定在默认发现端口 `35100`。
        port_is_default: bool,
    },
    /// 单播询问失败（封闭 4 值枚举，不新增错误码）。
    InquiryFailed {
        /// 目标 IP 字面量。
        address: String,
        /// 原因：`no_reply` | `invalid_address` | `rate_limited` | `discovery_unavailable`。
        reason: String,
    },
    /// 已知（已配对/已钉扎）设备快照（硬上限 `500`）。
    KnownPeersSnapshot {
        /// 设备列表（按 `last_seen_ms DESC, peer_id ASC`）。
        peers: Vec<DtoKnownPeer>,
        /// 是否因超过 `500` 上限而截断。
        truncated: bool,
    },
    /// 设备备注已落库更新。
    PeerAliasUpdated {
        /// 对端标识（64 位小写 hex）。
        peer_id: String,
        /// 规范化后的备注（清除时为 `None`）。
        alias: Option<String>,
    },
    /// B4：单对端统一时间线分页快照。
    PeerTimelinePage {
        /// 对端 64-hex ID。
        peer_id: String,
        /// 时间线条目（按时间倒序）。
        items: Vec<DtoTimelineItem>,
        /// 是否仍有更早记录。
        has_more: bool,
        /// 下一页游标时间戳（十进制字符串）。
        next_before_ms: Option<String>,
        /// 下一页游标种类。
        next_before_kind: Option<String>,
        /// 下一页游标 ID。
        next_before_id: Option<String>,
    },
    /// B4：最近会话列表快照。
    RecentConversationsSnapshot {
        /// 最近会话摘要。
        conversations: Vec<DtoRecentConversation>,
        /// 是否被截断。
        truncated: bool,
    },
    /// B11：17 键封闭偏好快照。
    PreferencesSnapshot {
        /// 固定包含全部 17 个封闭键。
        values: BTreeMap<String, JsonValue>,
    },
    /// B11：单个偏好已生效并落库。
    PreferenceUpdated {
        /// 偏好键名。
        key: String,
        /// 规范化值。
        value: JsonValue,
    },
    /// B18：已收文件分页快照。
    ReceivedFilesPage {
        /// 当前页文件行。
        items: Vec<DtoReceivedFile>,
        /// 是否仍有更多记录。
        has_more: bool,
        /// 下一页排序键。
        next_before_sort_key: Option<String>,
        /// 下一页项 ID。
        next_before_item_id: Option<String>,
        /// 总匹配数（十进制字符串）。
        total_matched: String,
    },
    /// B18：移除/清除失效记录回执（零磁盘删除）。
    ReceivedRecordsRemoved {
        /// 已移除项 ID。
        removed_item_ids: Vec<String>,
        /// 跳过项 ID。
        skipped_item_ids: Vec<String>,
    },
    /// B7：门户已停止（含幂等 `stop`）。
    WebPortalStopped,
    /// B9：本机桌面窗口私有事件，承载宿主打出的 `GYR1-` 整串邀请（严禁写日志或 Toast）。
    RelayInviteIssued {
        /// 角色枚举。
        role: RelayInviteRoleDto,
        /// `GYR1-` 整串邀请码。
        invite_code: String,
    },
    /// 当前中继连接的授权状态。
    RelayChatPolicyChanged {
        /// 对端设备。
        #[serde(deserialize_with = "read_policy_peer")]
        peer_id: String,
        /// 该连接的 conn_gen。
        #[serde(
            serialize_with = "gridyard_proto::json_scalar::u64_decimal::serialize",
            deserialize_with = "read_policy_generation"
        )]
        session_id: u64,
        /// 本端看到的协商结果。
        state: gridyard_net::api::RelayChatState,
    },
    /// 本机群发逐目标的启动回执，禁止进入对端报文。
    BroadcastStartReport {
        /// 本机批次标识。
        #[serde(deserialize_with = "read_batch_id")]
        batch_id: String,
        /// 与本次请求中的目标一一对应。
        #[serde(deserialize_with = "read_broadcast_results")]
        results: Vec<BroadcastStartResult>,
    },
    /// 需呈现给用户的错误。
    Error {
        /// 规范错误码。
        code: String,
        /// 脱敏说明。
        detail: String,
        /// 关联会话（可缺省）。
        session_id: Option<String>,
    },
}

impl CoreEvent {
    /// 全部事件的 `type` 标签（与枚举变体一一对应，供契约夹具与前端查表）。
    pub const TAGS: &'static [&'static str] = &[
        "started",
        "peer_discovered",
        "peer_connection_changed",
        "trust_changed",
        "trust_mismatch_detected",
        "pairing_code",
        "pairing_completed",
        "pairing_failed",
        "transfer_offered",
        "transfer_started",
        "transfer_progress",
        "transfer_item_saved",
        "transfer_finished",
        "transfer_interrupted",
        "chat_received",
        "chat_sent",
        "chat_delivered",
        "chat_failed",
        "diagnostic_ready",
        "relay_host_changed",
        "relay_invited",
        "web_portal_started",
        "web_portal_certificate_changed",
        "web_portal_pin_locked",
        "web_portal_pin_unlocked",
        "web_portal_session_authorized",
        "web_portal_upload_completed",
        "web_portal_upload_aborted",
        "web_portal_compat_changed",
        "shutting_down",
        "shutdown_finished",
        "discovery_state_changed",
        "inquiry_failed",
        "known_peers_snapshot",
        "peer_alias_updated",
        "peer_timeline_page",
        "recent_conversations_snapshot",
        "preferences_snapshot",
        "preference_updated",
        "received_files_page",
        "received_records_removed",
        "web_portal_stopped",
        "relay_invite_issued",
        "relay_chat_policy_changed",
        "broadcast_start_report",
        "coord_server_status_changed",
        "error",
    ];

    /// 该事件的 `type` 标签（穷尽匹配：新增变体而忘记登记 `TAGS` 时编译失败）。
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        match self {
            Self::CoordServerStatusChanged { .. } => "coord_server_status_changed",
            Self::Started { .. } => "started",
            Self::PeerDiscovered { .. } => "peer_discovered",
            Self::PeerConnectionChanged { .. } => "peer_connection_changed",
            Self::TrustChanged { .. } => "trust_changed",
            Self::TrustMismatchDetected { .. } => "trust_mismatch_detected",
            Self::PairingCode { .. } => "pairing_code",
            Self::PairingCompleted { .. } => "pairing_completed",
            Self::PairingFailed { .. } => "pairing_failed",
            Self::TransferOffered { .. } => "transfer_offered",
            Self::TransferStarted { .. } => "transfer_started",
            Self::TransferProgress { .. } => "transfer_progress",
            Self::TransferItemSaved { .. } => "transfer_item_saved",
            Self::TransferFinished { .. } => "transfer_finished",
            Self::TransferInterrupted { .. } => "transfer_interrupted",
            Self::ChatReceived { .. } => "chat_received",
            Self::ChatSent { .. } => "chat_sent",
            Self::ChatDelivered { .. } => "chat_delivered",
            Self::ChatFailed { .. } => "chat_failed",
            Self::DiagnosticReady { .. } => "diagnostic_ready",
            Self::RelayHostChanged { .. } => "relay_host_changed",
            Self::RelayInvited { .. } => "relay_invited",
            Self::WebPortalStarted { .. } => "web_portal_started",
            Self::WebPortalCertificateChanged { .. } => "web_portal_certificate_changed",
            Self::WebPortalPinLocked { .. } => "web_portal_pin_locked",
            Self::WebPortalPinUnlocked => "web_portal_pin_unlocked",
            Self::WebPortalSessionAuthorized { .. } => "web_portal_session_authorized",
            Self::WebPortalUploadCompleted { .. } => "web_portal_upload_completed",
            Self::WebPortalUploadAborted { .. } => "web_portal_upload_aborted",
            Self::WebPortalCompatChanged { .. } => "web_portal_compat_changed",
            Self::ShuttingDown => "shutting_down",
            Self::ShutdownFinished { .. } => "shutdown_finished",
            Self::DiscoveryStateChanged { .. } => "discovery_state_changed",
            Self::InquiryFailed { .. } => "inquiry_failed",
            Self::KnownPeersSnapshot { .. } => "known_peers_snapshot",
            Self::PeerAliasUpdated { .. } => "peer_alias_updated",
            Self::PeerTimelinePage { .. } => "peer_timeline_page",
            Self::RecentConversationsSnapshot { .. } => "recent_conversations_snapshot",
            Self::PreferencesSnapshot { .. } => "preferences_snapshot",
            Self::PreferenceUpdated { .. } => "preference_updated",
            Self::ReceivedFilesPage { .. } => "received_files_page",
            Self::ReceivedRecordsRemoved { .. } => "received_records_removed",
            Self::WebPortalStopped => "web_portal_stopped",
            Self::RelayInviteIssued { .. } => "relay_invite_issued",
            Self::RelayChatPolicyChanged { .. } => "relay_chat_policy_changed",
            Self::BroadcastStartReport { .. } => "broadcast_start_report",
            Self::Error { .. } => "error",
        }
    }
}

impl CoreCommand {
    /// 边界层入参校验：标识格式、地址必须为 `IP` 字面量、端口与路径合法性、正文上限。
    ///
    /// # Errors
    ///
    /// 任一字段不合法返回 [`CoreError`]（`ProtocolViolation` 或 `UnsafePath`），零副作用。
    pub fn validate(&self) -> Result<(), CoreError> {
        match self {
            Self::StartPairing { target } | Self::Probe { target } => validate_target(target),
            Self::SendFiles { target, sources } => {
                validate_target(target)?;
                validate_sources(sources)
            }
            Self::SendChat {
                target,
                body,
                correlation_id,
            } => {
                validate_target(target)?;
                validate_body(body)?;
                if let Some(cid) = correlation_id {
                    validate_correlation_id(cid)?;
                }
                Ok(())
            }
            Self::SetRelayChatPolicy {
                peer_id,
                session_id,
                ..
            } => {
                validate_peer_id(peer_id)?;
                if *session_id == 0 {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "connection generation",
                    ));
                }
                Ok(())
            }
            Self::BroadcastBatch(BroadcastBatch {
                batch_id,
                targets,
                sources,
                ..
            }) => {
                let mut seen = std::collections::HashSet::new();
                if !is_nonzero_hex32(batch_id)
                    || !(1..=crate::fanout::FANOUT_MAX_SELECTED).contains(&targets.len())
                    || targets.iter().any(|target| !seen.insert(&target.peer_id))
                {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "invalid broadcast batch",
                    ));
                }
                for target in targets {
                    validate_target(target)?;
                }
                validate_sources(sources)
            }
            Self::BroadcastFiles { targets, sources } => {
                if targets.is_empty() {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "no broadcast targets",
                    ));
                }
                for target in targets {
                    validate_target(target)?;
                }
                validate_sources(sources)
            }
            Self::ConfirmPairing { peer_id }
            | Self::ReportPairingMismatch { peer_id }
            | Self::CancelPairing { peer_id }
            | Self::RevokeTrust { peer_id } => validate_peer_id(peer_id),
            Self::RepairTrustStore
            | Self::StartRelayHost
            | Self::StopRelayHost
            | Self::SetCompatPublishMode { .. }
            | Self::ExportBackupSummary
            | Self::RescanPeers
            | Self::ListKnownPeers
            | Self::RefreshPresence {}
            | Self::GetPreferences
            | Self::ClearMissingReceivedRecords
            | Self::Shutdown => Ok(()),
            Self::MarkConversationRead { peer_id } => validate_peer_id(peer_id),
            Self::LoadPeerTimeline {
                peer_id,
                before_ms,
                before_kind,
                before_id,
                limit,
            } => {
                validate_peer_id(peer_id)?;
                if *limit == 0 || *limit > MAX_PEER_TIMELINE_LIMIT {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "limit"));
                }
                match (before_ms, before_kind.as_deref(), before_id.as_deref()) {
                    (None, None, None) => Ok(()),
                    (Some(_), Some(kind_str), Some(id)) => {
                        let kind = TimelineKind::parse(kind_str).ok_or_else(|| {
                            CoreError::new(ErrorCode::ProtocolViolation, "before_kind")
                        })?;
                        match kind {
                            TimelineKind::Transfer => validate_session_id(id),
                            TimelineKind::Chat => check_lower_uuid(id, "before_id").map_err(|_| {
                                CoreError::new(ErrorCode::ProtocolViolation, "before_id")
                            }),
                        }
                    }
                    _ => Err(CoreError::new(ErrorCode::ProtocolViolation, "cursor")),
                }
            }
            Self::ListRecentConversations { limit } => {
                if *limit == 0 || *limit > MAX_RECENT_CONVERSATIONS_LIMIT {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "limit"));
                }
                Ok(())
            }
            Self::ConfigureCoordServer {
                enabled,
                addr,
                partition,
                auth_token,
            } => {
                if (*enabled && (addr.is_empty() || partition.is_empty()))
                    || PreferenceValue::CoordServerAddr(addr.clone())
                        .validate()
                        .is_err()
                    || PreferenceValue::CoordPartition(partition.clone())
                        .validate()
                        .is_err()
                    || auth_token
                        .as_ref()
                        .is_some_and(|s| s.is_empty() || s.len() > 256)
                {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "invalid coordination settings",
                    ));
                }
                Ok(())
            }
            Self::SetPreference { key, value } => {
                if key.starts_with("coord_") {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "use configure_coord_server",
                    ));
                }
                let parsed_key = PreferenceKey::parse(key).ok_or_else(|| {
                    CoreError::new(ErrorCode::ProtocolViolation, "preference key")
                })?;
                PreferenceValue::parse(parsed_key, value).map_err(|_| {
                    CoreError::new(ErrorCode::ProtocolViolation, parsed_key.as_str())
                })?;
                Ok(())
            }
            Self::ListReceivedFiles {
                query,
                category,
                source,
                peer_id,
                sort,
                before_sort_key,
                before_item_id,
                limit,
            } => {
                if *limit == 0 || *limit > MAX_RECEIVED_FILES_LIMIT {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "limit"));
                }
                if let Some(q) = query
                    && (q.len() > MAX_RECEIVED_FILES_QUERY_BYTES || q.contains('\0'))
                {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "query"));
                }
                if ReceivedFileCategory::parse(category).is_none() {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "category"));
                }
                let parsed_source = ReceivedFileSource::parse(source)
                    .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "source"))?;
                match parsed_source {
                    ReceivedFileSource::All | ReceivedFileSource::WebPortal => {
                        if peer_id.is_some() {
                            return Err(CoreError::new(ErrorCode::ProtocolViolation, "peer_id"));
                        }
                    }
                    ReceivedFileSource::Peer => {
                        let pid = peer_id.as_deref().ok_or_else(|| {
                            CoreError::new(ErrorCode::ProtocolViolation, "peer_id")
                        })?;
                        validate_peer_id(pid)?;
                    }
                }
                let parsed_sort = ReceivedFileSort::parse(sort)
                    .ok_or_else(|| CoreError::new(ErrorCode::ProtocolViolation, "sort"))?;
                match (before_sort_key.as_deref(), before_item_id.as_deref()) {
                    (None, None) => Ok(()),
                    (Some(k), Some(item_id)) => {
                        parse_item_id(item_id).map_err(|_| {
                            CoreError::new(ErrorCode::ProtocolViolation, "before_item_id")
                        })?;
                        match parsed_sort {
                            ReceivedFileSort::TimeDesc | ReceivedFileSort::SizeDesc => {
                                if k.is_empty()
                                    || !k.bytes().all(|b| b.is_ascii_digit())
                                    || (k.len() > 1 && k.starts_with('0'))
                                    || k.parse::<u64>().is_err()
                                {
                                    return Err(CoreError::new(
                                        ErrorCode::ProtocolViolation,
                                        "before_sort_key",
                                    ));
                                }
                            }
                            ReceivedFileSort::NameAsc => {
                                if k.is_empty() || k.contains('\0') {
                                    return Err(CoreError::new(
                                        ErrorCode::ProtocolViolation,
                                        "before_sort_key",
                                    ));
                                }
                            }
                        }
                        Ok(())
                    }
                    _ => Err(CoreError::new(ErrorCode::ProtocolViolation, "cursor")),
                }
            }
            Self::RemoveReceivedRecords { item_ids } => {
                if item_ids.is_empty() || item_ids.len() > MAX_REMOVE_RECEIVED_RECORDS {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "item_ids"));
                }
                for item_id in item_ids {
                    parse_item_id(item_id)
                        .map_err(|_| CoreError::new(ErrorCode::ProtocolViolation, "item_id"))?;
                }
                Ok(())
            }
            Self::InquirePeer { address } => {
                let ip = address.parse::<std::net::IpAddr>().map_err(|_| {
                    CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "inquire address must be a private or loopback IP literal",
                    )
                })?;
                if !is_lan_or_loopback(ip) {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "inquire address must be a private or loopback IP literal",
                    ));
                }
                Ok(())
            }
            Self::SetPeerAlias { peer_id, alias } => {
                validate_peer_id(peer_id)?;
                if let Some(text) = alias
                    && (text.chars().any(char::is_control)
                        || text.trim().len() > MAX_PEER_ALIAS_BYTES)
                {
                    return Err(CoreError::new(
                        ErrorCode::ProtocolViolation,
                        "peer alias must be <= 64 UTF-8 bytes without control chars",
                    ));
                }
                Ok(())
            }
            Self::AcceptTransfer { session_id }
            | Self::RejectTransfer { session_id, .. }
            | Self::CancelTransfer { session_id, .. }
            | Self::ResumeTransfer { session_id } => validate_session_id(session_id),
            Self::IssueRelayInvites { sender, receiver } => {
                validate_target(sender)?;
                validate_target(receiver)
            }
            Self::JoinRelay {
                relay_addr,
                pairing_id,
                ticket_id,
                role,
                mac_hex,
                ..
            } => {
                validate_socket_literal(relay_addr)?;
                validate_session_id(pairing_id)?;
                if ticket_id.is_empty() || ticket_id.len() > 128 {
                    return Err(CoreError::new(
                        ErrorCode::TicketMalformed,
                        "ticket id length",
                    ));
                }
                if role != "sender" && role != "receiver" {
                    return Err(CoreError::new(ErrorCode::TicketRoleMismatch, "role"));
                }
                if gridyard_proto::json_scalar::Hex64::from_hex(mac_hex).is_none() {
                    return Err(CoreError::new(ErrorCode::TicketMalformed, "mac_hex"));
                }
                Ok(())
            }
            Self::SetReceiveDir { path } => {
                if is_safe_absolute_source(Path::new(path)) {
                    Ok(())
                } else {
                    Err(CoreError::new(ErrorCode::UnsafePath, "receive_dir"))
                }
            }
            Self::WebPortal { action } => validate_portal_action(action),
        }
    }
}

fn validate_portal_action(action: &WebPortalAction) -> Result<(), CoreError> {
    match action {
        WebPortalAction::Start { port } => {
            if let Some(p) = port
                && !(1024..=u16::MAX).contains(p)
            {
                return Err(CoreError::new(
                    ErrorCode::ProtocolViolation,
                    "web portal port",
                ));
            }
            Ok(())
        }
        WebPortalAction::Stop => Ok(()),
        WebPortalAction::ChangePort { port } => {
            if (1024..=u16::MAX).contains(port) {
                Ok(())
            } else {
                Err(CoreError::new(
                    ErrorCode::ProtocolViolation,
                    "web portal port",
                ))
            }
        }
        WebPortalAction::RefreshCertificate { lan_addrs, .. } => {
            for address in lan_addrs {
                if address.parse::<std::net::IpAddr>().is_err() {
                    return Err(CoreError::new(ErrorCode::ProtocolViolation, "lan address"));
                }
            }
            Ok(())
        }
        // 确认串是否精确相等由门户裁决（门户拒绝即不开启明文监听），组合根不复制该常量。
        WebPortalAction::RevokeSessions
        | WebPortalAction::RotatePin
        | WebPortalAction::DisableCompatHttp
        | WebPortalAction::EnableCompatHttp { .. } => Ok(()),
    }
}

pub(crate) const MAX_CHAT_BODY_BYTES: usize = 65_536;

fn validate_body(body: &str) -> Result<(), CoreError> {
    if body.is_empty() || body.len() > MAX_CHAT_BODY_BYTES || body.contains('\0') {
        return Err(CoreError::new(
            ErrorCode::ProtocolViolation,
            "chat body length or nul byte",
        ));
    }
    Ok(())
}

fn validate_correlation_id(cid: &str) -> Result<(), CoreError> {
    if cid.is_empty()
        || cid.len() > 128
        || !cid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(CoreError::new(
            ErrorCode::ProtocolViolation,
            "chat correlation_id",
        ));
    }
    Ok(())
}

fn validate_target(target: &DtoTarget) -> Result<(), CoreError> {
    validate_peer_id(&target.peer_id)?;
    if target.tcp_port == 0 {
        return Err(CoreError::new(ErrorCode::ProtocolViolation, "tcp_port"));
    }
    for address in &target.addresses {
        if address.parse::<std::net::IpAddr>().is_err() {
            return Err(CoreError::new(
                ErrorCode::ProtocolViolation,
                "address must be an IP literal",
            ));
        }
    }
    Ok(())
}

fn validate_peer_id(peer_id: &str) -> Result<(), CoreError> {
    if gridyard_proto::json_scalar::Hex64::from_hex(peer_id).is_some() {
        Ok(())
    } else {
        Err(CoreError::new(ErrorCode::ProtocolViolation, "peer_id"))
    }
}

fn validate_session_id(session_id: &str) -> Result<(), CoreError> {
    if gridyard_proto::json_scalar::SessionId::from_hex(session_id).is_some() {
        Ok(())
    } else {
        Err(CoreError::new(ErrorCode::ProtocolViolation, "session_id"))
    }
}

fn validate_socket_literal(address: &str) -> Result<(), CoreError> {
    address.parse::<SocketAddr>().map(|_| ()).map_err(|_| {
        CoreError::new(
            ErrorCode::ProtocolViolation,
            "address must be an IP literal",
        )
    })
}

fn validate_sources(sources: &[String]) -> Result<(), CoreError> {
    if sources.is_empty() {
        return Err(CoreError::new(ErrorCode::ProtocolViolation, "no sources"));
    }
    for source in sources {
        if !is_safe_absolute_source(Path::new(source)) {
            return Err(CoreError::new(ErrorCode::UnsafePath, "source path"));
        }
    }
    Ok(())
}

/// 绝对路径、不含 `..`、无空前缀（符号链接在真正读取时由传输层拒绝）。
pub(crate) fn is_safe_absolute_source(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    path.components().all(|component| match component {
        Component::RootDir | Component::Normal(_) => true,
        #[cfg(windows)]
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive.is_ascii_alphabetic(),
            Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                !server.is_empty() && !share.is_empty()
            }
            _ => false,
        },
        _ => false,
    })
}

pub(crate) fn is_lan_or_loopback(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        std::net::IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4() {
                return mapped.is_loopback() || mapped.is_private() || mapped.is_link_local();
            }
            v6.is_unique_local() || (v6.segments()[0] & 0xffc0 == 0xfe80)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::r3::R3DiagnosticReport;
    use serde_json::Value;

    const FIXTURE: &str = include_str!("../tests/fixtures/core_dtos.v1.json");

    fn fixture() -> Value {
        serde_json::from_str(FIXTURE).unwrap()
    }

    fn samples(section: &str) -> Vec<(String, Value)> {
        fixture()[section]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["name"].as_str().unwrap().to_owned(),
                    entry["json"].clone(),
                )
            })
            .collect()
    }

    #[test]
    fn fixture_commands_round_trip_both_ways_and_validate() {
        let samples = samples("commands");
        // v1.1 冻结夹具共 21 个基础标签（web_portal 有 6 条动作样本 = 26 条）；新增 v1.2 命令另行测试。
        assert_eq!(samples.len(), 26);
        for (name, json) in samples {
            let command: CoreCommand = serde_json::from_value(json.clone())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                serde_json::to_value(&command).unwrap(),
                json,
                "{name}: serialized form differs from fixture"
            );
            // 冻结夹具的路径样本是 POSIX 绝对路径；Windows 上无盘符前缀的 `/srv/...` 不是本平台绝对路径，
            // 产品校验按设计拒绝（见 `is_safe_absolute_source`）。与 t027 集成测试同一做法：仅在该平台
            // 把路径改写为本平台绝对路径再校验，夹具文件与生产校验均不改动。
            #[cfg(windows)]
            let command = match command {
                CoreCommand::SendFiles { target, sources: _ } => CoreCommand::SendFiles {
                    target,
                    sources: vec![r"C:\share\report.pdf".to_owned()],
                },
                CoreCommand::BroadcastFiles {
                    targets,
                    sources: _,
                } => CoreCommand::BroadcastFiles {
                    targets,
                    sources: vec![r"C:\share\Photos".to_owned()],
                },
                CoreCommand::SetReceiveDir { path: _ } => CoreCommand::SetReceiveDir {
                    path: r"C:\incoming".to_owned(),
                },
                other => other,
            };
            command
                .validate()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }

    #[test]
    fn fixture_events_round_trip_both_ways() {
        for (name, json) in samples("events") {
            let event: CoreEvent = serde_json::from_value(json.clone())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                serde_json::to_value(&event).unwrap(),
                json,
                "{name}: serialized form differs from fixture"
            );
        }
    }

    #[test]
    fn every_variant_has_at_least_one_fixture_sample() {
        const V1_2_INCREMENTAL: &[&str] = &[
            "set_compat_publish_mode",
            "export_backup_summary",
            "rescan_peers",
            "inquire_peer",
            "list_known_peers",
            "set_peer_alias",
            "refresh_presence",
            "load_peer_timeline",
            "list_recent_conversations",
            "mark_conversation_read",
            "get_preferences",
            "set_preference",
            "list_received_files",
            "remove_received_records",
            "clear_missing_received_records",
            "set_relay_chat_policy",
            "configure_coord_server",
        ];
        const V1_2_EVENT_INCREMENTAL: &[&str] = &[
            "transfer_started",
            "peer_connection_changed",
            "trust_mismatch_detected",
            "discovery_state_changed",
            "inquiry_failed",
            "known_peers_snapshot",
            "peer_alias_updated",
            "peer_timeline_page",
            "recent_conversations_snapshot",
            "preferences_snapshot",
            "preference_updated",
            "received_files_page",
            "received_records_removed",
            "web_portal_stopped",
            "relay_invite_issued",
            "relay_chat_policy_changed",
            "broadcast_start_report",
            "coord_server_status_changed",
        ];
        for tag in CoreCommand::TAGS {
            if V1_2_INCREMENTAL.contains(tag) {
                continue;
            }
            assert!(
                samples("commands")
                    .iter()
                    .any(|(_, json)| json["type"] == *tag),
                "command `{tag}` lacks a fixture sample"
            );
        }
        for tag in CoreEvent::TAGS {
            if V1_2_EVENT_INCREMENTAL.contains(tag) {
                continue;
            }
            assert!(
                samples("events")
                    .iter()
                    .any(|(_, json)| json["type"] == *tag),
                "event `{tag}` lacks a fixture sample"
            );
        }
        let listed = |tags: &'static [&'static str]| -> usize { tags.len() };
        assert_eq!(listed(CoreCommand::TAGS), 38);
        assert_eq!(listed(CoreEvent::TAGS), 47);
    }

    #[test]
    fn v1_2_incremental_commands_and_backup_summary_round_trip() {
        for (cmd, expected) in [
            (
                CoreCommand::SetCompatPublishMode { enabled: true },
                serde_json::json!({ "type": "set_compat_publish_mode", "enabled": true }),
            ),
            (
                CoreCommand::ExportBackupSummary,
                serde_json::json!({ "type": "export_backup_summary" }),
            ),
        ] {
            cmd.validate().unwrap();
            let encoded = serde_json::to_value(&cmd).unwrap();
            assert_eq!(encoded, expected);
            let decoded: CoreCommand = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, cmd);
            assert!(CoreCommand::TAGS.contains(&cmd.tag()));
        }
        assert!(
            serde_json::from_value::<CoreCommand>(serde_json::json!({
                "type": "set_compat_publish_mode",
                "enabled": true,
                "extra": 1
            }))
            .is_err()
        );
        let summary = BackupSummaryDto {
            schema_version: 1,
            exported_at_ms: 1_766_200_000_000,
            exclude_secrets: true,
            requires_repairing_on_import: true,
            preferences: BackupSummaryPreferencesDto {
                device_name: "LAB".to_owned(),
                material_mode: Some("solid".to_owned()),
                compat_publish_mode: false,
                receive_dir: None,
            },
            session_count: 2,
            chat_count: 5,
        };
        let encoded = serde_json::to_value(&summary).unwrap();
        assert_eq!(encoded["exported_at_ms"], "1766200000000");
        assert_eq!(encoded["session_count"], "2");
        assert_eq!(encoded["chat_count"], "5");
        assert_eq!(
            serde_json::from_value::<BackupSummaryDto>(encoded).unwrap(),
            summary
        );
    }

    #[test]
    fn invalid_samples_are_rejected_at_the_declared_stage() {
        for entry in fixture()["invalid"].as_array().unwrap() {
            let name = entry["name"].as_str().unwrap();
            let json = entry["json"].clone();
            match (
                entry["kind"].as_str().unwrap(),
                entry["stage"].as_str().unwrap(),
            ) {
                ("command", "serde") => {
                    assert!(
                        serde_json::from_value::<CoreCommand>(json).is_err(),
                        "{name}"
                    );
                }
                ("event", "serde") => {
                    assert!(serde_json::from_value::<CoreEvent>(json).is_err(), "{name}");
                }
                ("command", "validate") => {
                    let command: CoreCommand =
                        serde_json::from_value(json).unwrap_or_else(|error| {
                            panic!("{name} must parse before validation: {error}")
                        });
                    assert!(
                        command.validate().is_err(),
                        "{name} must be rejected by validate()"
                    );
                }
                other => panic!("unexpected invalid sample kind/stage {other:?}"),
            }
        }
    }

    #[test]
    fn diagnostic_sample_is_a_valid_honest_r3_report() {
        let (name, json) = samples("events")
            .into_iter()
            .find(|(name, _)| name == "diagnostic_ready")
            .unwrap();
        let event: CoreEvent = serde_json::from_value(json).unwrap();
        let CoreEvent::DiagnosticReady { report } = event else {
            panic!("{name} is not diagnostic_ready");
        };
        let round = R3DiagnosticReport::from_json(&serde_json::to_vec(&report).unwrap()).unwrap();
        round.validate().unwrap();
        assert_eq!(report.claimed_root_cause, serde_json::Value::Null);
        assert!(!report.guesses_allowed && report.redacted);
        assert!(
            round
                .observed_facts
                .iter()
                .all(|fact| fact.target.starts_with("peer:") && fact.target.len() == 13)
        );
    }

    #[test]
    fn serialized_dto_never_contains_secrets_or_home_paths() {
        let scan = |value: &Value, keys: &mut Vec<String>| {
            fn walk(value: &Value, keys: &mut Vec<String>) {
                match value {
                    Value::Object(map) => {
                        for (key, inner) in map {
                            keys.push(key.clone());
                            walk(inner, keys);
                        }
                    }
                    Value::Array(items) => items.iter().for_each(|item| walk(item, keys)),
                    Value::String(text) => keys.push(text.clone()),
                    _ => {}
                }
            }
            walk(value, keys);
        };
        let fixture = fixture();
        let mut everything = Vec::new();
        scan(&fixture["events"], &mut everything);
        scan(&fixture["commands"], &mut everything);
        for text in &everything {
            assert!(
                !text.starts_with("/home/")
                    && !text.starts_with("/Users/")
                    && !text.starts_with("/root"),
                "{text}"
            );
            assert!(!text.contains("BEGIN PRIVATE KEY"), "{text}");
        }
        for key in &everything {
            assert_ne!(key, "token");
            assert_ne!(key, "secret");
            assert_ne!(key, "private_key");
            assert_ne!(key, "bearer");
            assert_ne!(key, "exporter");
        }
    }

    #[test]
    #[cfg(windows)]
    fn windows_forward_accepts_canonical_unc_but_rejects_device_paths() {
        assert!(is_safe_absolute_source(Path::new(
            r"\\?\UNC\host\share\dir\file.txt"
        )));
        assert!(!is_safe_absolute_source(Path::new(r"\\.\PhysicalDrive0")));
        assert!(!is_safe_absolute_source(Path::new(
            r"\\?\GLOBALROOT\Device\Harddisk0"
        )));
    }

    #[test]
    fn validate_rejects_unsafe_input() {
        let bad = CoreCommand::SendChat {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec!["lab-pc.local:35100".to_owned()],
                tcp_port: 35100,
            },
            body: "hi".to_owned(),
            correlation_id: None,
        };
        assert_eq!(
            bad.validate().unwrap_err().code,
            ErrorCode::ProtocolViolation
        );
        let traversal = CoreCommand::SetReceiveDir {
            path: "/srv/../etc".to_owned(),
        };
        assert_eq!(
            traversal.validate().unwrap_err().code,
            ErrorCode::UnsafePath
        );
        let relative = CoreCommand::SetReceiveDir {
            path: "srv/incoming".to_owned(),
        };
        assert_eq!(relative.validate().unwrap_err().code, ErrorCode::UnsafePath);
        let empty_body = CoreCommand::SendChat {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec![],
                tcp_port: 35100,
            },
            body: String::new(),
            correlation_id: None,
        };
        assert_eq!(
            empty_body.validate().unwrap_err().code,
            ErrorCode::ProtocolViolation
        );
        let mut oversized_body = "x".repeat(65_536);
        oversized_body.push('x');
        let oversized = CoreCommand::SendChat {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec![],
                tcp_port: 35100,
            },
            body: oversized_body,
            correlation_id: None,
        };
        assert_eq!(
            oversized.validate().unwrap_err().code,
            ErrorCode::ProtocolViolation
        );
        let nul_body = CoreCommand::SendChat {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec![],
                tcp_port: 35100,
            },
            body: "hello\0world".to_owned(),
            correlation_id: None,
        };
        assert_eq!(
            nul_body.validate().unwrap_err().code,
            ErrorCode::ProtocolViolation
        );
        let multiline_body = CoreCommand::SendChat {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec![],
                tcp_port: 35100,
            },
            body: "line\nfeed".to_owned(),
            correlation_id: Some("cid-1_ok".to_owned()),
        };
        assert!(multiline_body.validate().is_ok());
        for bad_cid in [
            String::new(),
            "a".repeat(129),
            "bad id".to_owned(),
            "a/b".to_owned(),
        ] {
            let cmd = CoreCommand::SendChat {
                target: DtoTarget {
                    peer_id: "b".repeat(64),
                    addresses: vec![],
                    tcp_port: 35100,
                },
                body: "ok".to_owned(),
                correlation_id: Some(bad_cid),
            };
            assert_eq!(
                cmd.validate().unwrap_err().code,
                ErrorCode::ProtocolViolation
            );
        }
        #[cfg(not(windows))]
        {
            assert!(!is_safe_absolute_source(Path::new(r"C:\folder\file.txt")));
            assert!(!is_safe_absolute_source(Path::new(
                r"\\server\share\file.txt"
            )));
            assert!(is_safe_absolute_source(Path::new("/tmp/safe/file.txt")));
            assert!(!is_safe_absolute_source(Path::new("/tmp/../escape")));
        }
        #[cfg(windows)]
        {
            assert!(is_safe_absolute_source(Path::new(r"C:\folder\file.txt")));
            assert!(is_safe_absolute_source(Path::new(
                r"\\?\C:\folder\file.txt"
            )));
            assert!(is_safe_absolute_source(Path::new(
                r"\\server\share\file.txt"
            )));
            assert!(!is_safe_absolute_source(Path::new(r"C:relative.txt")));
            assert!(!is_safe_absolute_source(Path::new(r"C:\folder\..\escape")));
            assert!(!is_safe_absolute_source(Path::new(r"\\.\C:\folder")));
            assert!(!is_safe_absolute_source(Path::new(
                r"\\?\GLOBALROOT\Device\Harddisk0"
            )));
        }
        let zero_port = CoreCommand::Probe {
            target: DtoTarget {
                peer_id: "b".repeat(64),
                addresses: vec![],
                tcp_port: 0,
            },
        };
        assert_eq!(
            zero_port.validate().unwrap_err().code,
            ErrorCode::ProtocolViolation
        );
    }
}
