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

use std::net::SocketAddr;
#[cfg(windows)]
use std::path::Prefix;
use std::path::{Component, Path};

use gridyard_proto::error_code::ErrorCode;
use serde::{Deserialize, Serialize};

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

/// 前端提交的用户意图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum CoreCommand {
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
    /// 直连路径发送聊天（中继路径后端回 `ChatRelayForbidden`）。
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
    /// 四阶段有序停机。
    Shutdown,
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

impl CoreCommand {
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
        "shutdown",
    ];

    /// 该命令的 `type` 标签（穷尽匹配：新增变体而忘记登记 `TAGS` 时编译失败）。
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        match self {
            Self::StartPairing { .. } => "start_pairing",
            Self::ConfirmPairing { .. } => "confirm_pairing",
            Self::ReportPairingMismatch { .. } => "report_pairing_mismatch",
            Self::CancelPairing { .. } => "cancel_pairing",
            Self::RevokeTrust { .. } => "revoke_trust",
            Self::RepairTrustStore => "repair_trust_store",
            Self::SendFiles { .. } => "send_files",
            Self::BroadcastFiles { .. } => "broadcast_files",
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
            Self::Shutdown => "shutdown",
        }
    }
}

/// 呈现给前端的脱敏状态快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CoreEvent {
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
        /// 可选发现来源：`broadcast` | `inquiry` | `presence`（向后兼容旧夹具可缺省）。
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
        /// 规范错误码（中继路径为 `ChatRelayForbidden`）。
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
        "error",
    ];

    /// 该事件的 `type` 标签（穷尽匹配：新增变体而忘记登记 `TAGS` 时编译失败）。
    #[must_use]
    pub const fn tag(&self) -> &'static str {
        match self {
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
            | Self::Shutdown => Ok(()),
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
fn is_safe_absolute_source(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    path.components().all(|component| match component {
        Component::RootDir | Component::Normal(_) => true,
        #[cfg(windows)]
        Component::Prefix(prefix) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive.is_ascii_alphabetic(),
            Prefix::UNC(server, share) => !server.is_empty() && !share.is_empty(),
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
            command
                .validate()
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                serde_json::to_value(&command).unwrap(),
                json,
                "{name}: serialized form differs from fixture"
            );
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
        ];
        const V1_2_EVENT_INCREMENTAL: &[&str] = &[
            "transfer_started",
            "peer_connection_changed",
            "trust_mismatch_detected",
            "discovery_state_changed",
            "inquiry_failed",
            "known_peers_snapshot",
            "peer_alias_updated",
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
        assert_eq!(listed(CoreCommand::TAGS), 27);
        assert_eq!(listed(CoreEvent::TAGS), 36);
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
