// SPDX-License-Identifier: MIT OR Apache-2.0
//! 组合根（`gridyard-core`）与传输层之间的唯一边界：命令、事件与裁决类型。
//!
//! 通信模型：组合根经 [`NetHandle::command_tx`] 投递 [`NetCommand`]（有界 `mpsc`），节点以 [`NetEvent`]
//! 回传（有界 `mpsc`）。需要组合根裁决的交互（信任授权、接收确认、聊天落库）一律由事件携带 `oneshot`
//! 回执通道；传输任务等待裁决期间仍须对 `Cancel` 等对端帧保持响应，且等待有界（超时按拒绝处理）。
//!
//! # 脱敏纪律
//!
//! - [`SasExporter`] 是会话秘密：`Debug` 输出恒为 `[REDACTED]`，不得进入日志或事件快照。
//! - 事件里的路径只含相对路径与最终文件名，绝不含用户主目录绝对路径。
//! - 全部 `u64` 在跨进程 `DTO`（由 `gridyard-core` 负责）中转为十进制字符串；本模块内部保留原生类型。

use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use gridyard_proto::control::{
    ChatAckStatus, ChatMsg, LinkTier, PairReq, PairRsp, RelayInvite, ResumeOffset, TransferReq,
};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::state_machine::{EntryCounts, TransferState};
use tokio::sync::{mpsc, oneshot};

use crate::error::NetError;
use crate::tls::EXPORTER_LEN;

/// 对端标识：`BLAKE3(对端 Ed25519 公钥 32 B)`，64 位小写 hex。
pub type PeerId = Hex64;

/// `TLS 1.3 Exporter`（`SAS` 派生输入，会话秘密）。
#[derive(Clone, PartialEq, Eq)]
pub struct SasExporter([u8; EXPORTER_LEN]);

impl SasExporter {
    /// 由 `export_keying_material` 输出构造。
    #[must_use]
    pub const fn from_bytes(bytes: [u8; EXPORTER_LEN]) -> Self {
        Self(bytes)
    }

    /// 原始字节（仅供 `gridyard_proto::sas::derive_sas`）。
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; EXPORTER_LEN] {
        &self.0
    }
}

impl fmt::Debug for SasExporter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SasExporter([REDACTED])")
    }
}

/// 未配对的原因细分（与规范码 `TrustRequired` 的 `detail` 同值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotPairedDetail {
    /// 无记录或 `Untrusted`。
    Untrusted,
    /// 配对确认中。
    Pending,
    /// 信任已被吊销。
    Revoked,
}

impl NotPairedDetail {
    /// 规范 `detail` 字符串。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Untrusted => "Untrusted",
            Self::Pending => "Pending",
            Self::Revoked => "Revoked",
        }
    }
}

/// 信任闸门裁决（由组合根查询 `trust_pins.json` 后回执）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustGate {
    /// 已信任且公钥匹配：放行业务帧。
    TrustedMatch,
    /// 未配对：仅放行握手帧（`Hello` / `SessionOpen` / `SessionAccept` / `PairReq` / `PairRsp`）。
    NotPaired {
        /// 原因细分。
        detail: NotPairedDetail,
    },
    /// 呈交公钥与钉扎不符：立即断开并锁定，零业务帧、零配对帧。
    TrustedMismatch,
    /// 信任库损坏：阻断一切业务帧（握手帧亦只放行 `Hello` 以便对端得到明确错误）。
    StoreCorrupt,
}

/// 接收确认裁决（`TrustedMatch` 亦不等于自动接收）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferDecision {
    /// 受理：`.part` 与最终文件落在 `dest_dir`（接收目录由后端校验）。
    Accept {
        /// 接收目录。
        dest_dir: PathBuf,
    },
    /// 拒收：回 `TransferRsp{accepted:false}`，会话进入 `Rejected`，接收目录零 `.part`。
    Reject {
        /// 规范错误码（必填）。
        error_code: ErrorCode,
        /// 脱敏原因（可选，≤ `1024 B`）。
        reason: Option<String>,
    },
}

/// 发现线索来源（`DEC-024` Wave 1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoverySource {
    /// 局域网广播/组播或启动/重扫脉冲收到的 `Hello`。
    Broadcast,
    /// 用户显式只输 IP 发起的单播询问 `Hello` 应答。
    Inquiry,
    /// 已连接/已知对端在线线索。
    Presence,
    /// 校内协调服同分区目录，未经认证。
    Directory,
}

impl DiscoverySource {
    /// 规范线字符串表示（`"broadcast" | "inquiry" | "presence" | "directory"`）。
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Broadcast => "broadcast",
            Self::Inquiry => "inquiry",
            Self::Presence => "presence",
            Self::Directory => "directory",
        }
    }
}

/// 发现报文得到的对端线索（**未认证宣告**，仅作候选，不触发任何状态变更）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPeer {
    /// 宣告的 `peer_id`（未经验证）。
    pub peer_id: PeerId,
    /// 宣告的公钥（未经验证）。
    pub pubkey: Hex64,
    /// 设备名。
    pub device_name: String,
    /// 宣告的 TCP 端口。
    pub tcp_port: u16,
    /// 候选地址（由观察到的报文源地址与宣告地址组成，全部为 IP 字面量，绝不经 DNS）。
    pub candidate_addrs: Vec<SocketAddr>,
    /// 观察时刻（Unix 纪元毫秒）。
    pub observed_at_ms: u64,
    /// 发现来源。
    pub source: DiscoverySource,
}

/// 建连目标：显式地址候选（IP 字面量）与可选的 `Tier 2` 中继邀请。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTarget {
    /// 期望的对端标识。
    pub peer_id: PeerId,
    /// `T0` 直连候选（IPv6 / IPv4 混排，由 Happy Eyeballs 交替尝试）。
    pub addrs: Vec<SocketAddr>,
    /// `T2` 中继邀请（`T0` 全部失败后使用）。
    pub relay: Option<RelayInvite>,
}

/// 已建立的连接信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionInfo {
    /// 本机主动直连并经 RPK 校验的真实对端套接字。被动连接与中继均不提供。
    pub direct_endpoint: Option<SocketAddr>,
    /// 对端标识（`BLAKE3(公钥)`）。
    pub peer_id: PeerId,
    /// 对端原始公钥。
    pub peer_pubkey: Hex64,
    /// 对端设备名。
    pub device_name: String,
    /// 路径层级。
    pub path_tier: LinkTier,
    /// 生效的连接级代次。
    pub conn_gen: u64,
    /// 信任闸门裁决。
    pub trust: TrustGate,
    /// `SAS` 派生输入（会话秘密）。
    pub sas_exporter: SasExporter,
}

/// 当前连接内的中继聊天状态。意愿本身不写入握手快照或历史库。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelayChatState {
    /// 本端未开启。
    Forbid,
    /// 本端已开启，等待对端。
    AwaitingPeer,
    /// 同一代连接双方均已开启。
    Allowed,
}

/// 仅供本机 Net / Core 去重和拒绝迟到的授权更新，不进入线帧。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RelayChatSnapshot {
    /// 授权所属连接代次。
    pub conn_gen: u64,
    /// 在同一代内单调递增，防止旧授权复活。
    pub revision: u64,
    /// 从当前端点看到的状态。
    pub state: RelayChatState,
}

impl RelayChatSnapshot {
    /// 新连接一律从未授权开始。
    pub fn initial(conn_gen: u64) -> Self {
        Self {
            conn_gen,
            revision: 0,
            state: RelayChatState::Forbid,
        }
    }
}

/// 中继宿主对外信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayHostInfo {
    /// 宿主监听地址（发给两端写入 `RelayInvite.relay_addr`）。
    pub addr: SocketAddr,
    /// 票据有效期参考时刻（Unix 纪元毫秒，建站时快照）。宿主本身持续运行至显式
    /// [`NetCommand::StopRelayHost`] / 节点停机；此后每次签发的票据各自自签发时刻起算 `ttl`。
    pub expires_at_ms: u64,
}

/// 发送源：单个文件或整个目录（相对路径安全校验与两级哈希由本 crate 执行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferSource {
    /// 单个文件；`root_name` 取文件名。
    File {
        /// 源文件绝对路径。
        path: PathBuf,
    },
    /// 目录；`root_name` 取目录名，空目录以 `EmptyDirOffer` 传递。
    Directory {
        /// 源目录绝对路径。
        path: PathBuf,
    },
}

/// 中继邀请与角色的对应关系（[`RelayInvite`] 内票据的 `role`）。
pub use gridyard_proto::control::RelayRole;

/// 配对帧（连接级，未受信时亦放行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairFrame {
    /// 发起方请求。
    Request {
        /// 对端标识。
        peer_id: PeerId,
        /// 请求。
        request: PairReq,
    },
    /// 应答。
    Response {
        /// 对端标识。
        peer_id: PeerId,
        /// 应答。
        response: PairRsp,
    },
}

/// 传输启动回执：含实际计划发送的 `TransferReq`，供组合根建立准确台账。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferStart {
    /// 新会话标识。
    pub session_id: SessionId,
    /// 初始传输代次。
    pub transfer_generation: u64,
    /// 由 Net `build_plan` 生成且随后由发送任务发出的实际清单。
    pub request: Arc<TransferReq>,
}

/// 因 `.part.meta` 不可续用而必须从偏移 `0` 重启的条目及原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetEntry {
    /// 条目序号。
    pub file_index: u32,
    /// 规范错误码（`ManifestMismatch` / `CorruptedMeta` / `ResumeExpired` / `InvalidPrefix`）。
    pub code: ErrorCode,
}

/// 传输会话状态变化 / 进度。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferUpdate {
    /// 状态迁移（含三段计数 `saved / failed / incomplete`）。
    StateChanged {
        /// 会话标识。
        session_id: SessionId,
        /// 新状态。
        state: TransferState,
        /// 三段计数。
        counts: EntryCounts,
        /// 致命错误（进入 `Failed` 时）。
        error: Option<NetError>,
    },
    /// 单条目进度。
    Progress {
        /// 会话标识。
        session_id: SessionId,
        /// 条目序号。
        file_index: u32,
        /// 已确认字节。
        bytes_done: u64,
        /// 条目总字节。
        bytes_total: u64,
    },
    /// 传输代次打开完成：接收端视角为本端算出的续传偏移，发送端视角为对端 `TransferRsp.resume_offsets`。
    /// 仅在存在续传偏移或需要从 0 重启的条目时发出。
    Resumed {
        /// 会话标识。
        session_id: SessionId,
        /// 本次打开的传输代次。
        transfer_generation: u64,
        /// 续传偏移（`verified_uncompressed_offset == size` 表示该条目此前已发布，无须再发）。
        resume_offsets: Vec<ResumeOffset>,
        /// 不可续用而清理并从 0 重启的条目。
        reset_from_zero: Vec<ResetEntry>,
    },
    /// 条目已无覆盖发布。
    ItemSaved {
        /// 会话标识。
        session_id: SessionId,
        /// 条目序号。
        file_index: u32,
        /// 最终文件名（含 `name (n)` 避让，不含目录）。
        final_name: String,
    },
}

/// 组合根发给传输层的命令。
#[derive(Debug)]
pub enum NetCommand {
    /// 建连（`T0` 候选 → `T2` 中继 → `T4` 诊断），回执连接信息。
    Connect {
        /// 目标。
        target: PeerTarget,
        /// 回执。
        reply: oneshot::Sender<Result<ConnectionInfo, NetError>>,
    },
    /// 断开与某对端的全部连接（吊销信任、错配锁定后调用）。
    DisconnectPeer {
        /// 对端标识。
        peer_id: PeerId,
    },
    /// 重新裁决某对端的信任闸门（配对成功写库后调用，无须重建连接）。
    ///
    /// 回执仅在本次重新裁决**确实完成**后发出：只有当前连接被重裁为
    /// [`TrustGate::TrustedMatch`] 才回 `Ok(())`；链路不存在、控制队列不可用、
    /// 对端呈交的信任结论不是 `TrustedMatch`（未配对/被吊销/公钥不符/信任库损坏）
    /// 或裁决超时，都回明确的 `Err`，绝不把「命令已入队」当作刷新成功。
    RefreshTrust {
        /// 对端标识。
        peer_id: PeerId,
        /// 重新裁决结果回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 授权探测并产出 `R3` 诊断（`T0 + T2 + T4`）。
    Probe {
        /// 目标。
        target: PeerTarget,
        /// 回执 `R3` 报告。
        reply: oneshot::Sender<Result<gridyard_proto::r3::R3DiagnosticReport, NetError>>,
    },
    /// 一键开启临时 Peer Relay 宿主（显式授权）。
    StartRelayHost {
        /// 回执宿主信息。
        reply: oneshot::Sender<Result<RelayHostInfo, NetError>>,
    },
    /// 关闭中继宿主并拆除全部在途转发，等待端口释放并复位会话级授权位后回执。
    StopRelayHost {
        /// 停机完成回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 宿主为一对端点签发双角色一次性票据，并经宿主↔端点的既有直连控制流分别投递 `RelayInvite`
    /// （`sender` 票据给发起端，`receiver` 票据给接收端）；两张票据绑定同一中继配对标识。
    IssueRelayInvites {
        /// 中继配对标识（即票据内 `session_id`）。
        pairing_id: SessionId,
        /// 发起端目标。
        sender: PeerTarget,
        /// 接收端目标。
        receiver: PeerTarget,
        /// 两份邀请均已投递后回执（发起端票据, 接收端票据）。
        reply: oneshot::Sender<Result<(RelayInvite, RelayInvite), NetError>>,
    },
    /// 以邀请加入中继配对：`sender` 角色主动入链并充当 `TLS` / `yamux` 发起方，`receiver` 角色
    /// 入链后在其中继腿上等待发起方接入；两端均回执建成的连接（`Tier2PeerRelay`）。
    JoinViaRelay {
        /// 收到的邀请。
        invite: RelayInvite,
        /// 回执连接信息。
        reply: oneshot::Sender<Result<ConnectionInfo, NetError>>,
    },
    /// 发起传输（新建 `session_id`，`transfer_generation = 1`）。
    SendTransfer {
        /// 目标（已有连接则复用其控制流）。
        target: PeerTarget,
        /// 发送源。
        sources: Vec<TransferSource>,
        /// 回执会话标识。
        reply: oneshot::Sender<Result<SessionId, NetError>>,
    },
    /// 使用组合根预先分配的会话标识发起传输，并返回实际发送清单。
    SendTransferWithSession {
        /// 目标（已有连接则复用其控制流）。
        target: PeerTarget,
        /// 组合根分配的非零且本节点未见过的会话标识。
        session_id: SessionId,
        /// 发送源。
        sources: Vec<TransferSource>,
        /// 回执实际会话标识、代次与 Net 生成的清单。
        reply: oneshot::Sender<Result<TransferStart, NetError>>,
    },
    /// 以同一 `session_id` 和更高 `transfer_generation` 续传可恢复的原生传输。
    ResumeTransfer {
        /// 目标（须已有受信连接）。
        target: PeerTarget,
        /// 上一代传输的会话标识。
        session_id: SessionId,
        /// 与初次发送相同的源；发送端按初次清单校验 `(size, mtime_ns)`。
        sources: Vec<TransferSource>,
        /// 回执原会话标识。
        reply: oneshot::Sender<Result<SessionId, NetError>>,
    },
    /// 取消传输（回 `Cancel`，`.part` ≤ `500 ms` 清理）。
    CancelTransfer {
        /// 会话标识。
        session_id: SessionId,
        /// 脱敏原因。
        reason: Option<String>,
    },
    /// 仅授权当前已建立并受信的中继连接；不会隐式重连。
    SetRelayChatPolicy {
        /// 目标对端。
        peer_id: PeerId,
        /// 当前连接代次。
        conn_gen: u64,
        /// 本端是否允许聊天。
        allow: bool,
        /// 控制帧已实际写出的回执。
        reply: oneshot::Sender<Result<RelayChatSnapshot, NetError>>,
    },
    /// 发送聊天消息，中继路径须双方在本次连接中显式授权。
    SendChat {
        /// 目标。
        target: PeerTarget,
        /// 正文（`text/plain`）。
        body: String,
        /// 回执 `msg_id`。
        reply: oneshot::Sender<Result<String, NetError>>,
    },
    /// 在 Core 已校验的连接上发送，禁止排队期间被切换至另一代或另一次授权。
    SendChatOnConnection {
        /// 已授权的对端。
        peer_id: PeerId,
        /// 取得实际路径时对应的连接代次。
        conn_gen: u64,
        /// 中继连接必须同时匹配授权版本，直连为 None。
        relay_revision: Option<u64>,
        /// 正文（纯文本）。
        body: String,
        /// 中继聊天入队后即回复消息 ID，送达与失败通过 ChatStatus 分开通知，
        /// 避免等待对端回执期间阻塞本端关闭。直连保留原有语义。
        reply: oneshot::Sender<Result<String, NetError>>,
    },
    /// 发送 `PairReq`。
    SendPairReq {
        /// 目标。
        target: PeerTarget,
        /// 请求。
        request: PairReq,
        /// 回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 发送 `PairRsp`（对端须已有连接）。
    SendPairRsp {
        /// 对端标识。
        peer_id: PeerId,
        /// 应答。
        response: PairRsp,
        /// 回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 运行期切换兼容发布模式开关（默认关闭；仅显式开启后才走 `publish_compat_journaled`）。
    SetCompatPublishMode {
        /// `true` = 启用带意图日志的非原子兼容发布，`false` = 恢复默认无覆盖原子发布。
        enabled: bool,
        /// 切换完成回执（避免调用方在 `NodeActor` 应用前就误判完成或回滚失效）。
        reply: oneshot::Sender<()>,
    },
    /// 触发一次有界 UDP 双脉冲重扫（`2` 脉冲、`200 ms` 间隔、全局复用 `32 pkt/s` 限速）。
    RescanPeers {
        /// 受理回执。
        reply: oneshot::Sender<Result<(), NetError>>,
    },
    /// 仅对私网/回环 IP 字面量发送有界单播 `Hello` 询问（`≤ 2` 包、`3 s` 超时、严禁 DNS/公网）。
    InquirePeer {
        /// 目标 IP 字面量（私网/回环/链路本地/ULA）。
        address: IpAddr,
        /// 目标 UDP 发现端口（默认 `35100`）。
        port: u16,
        /// 询问结果回执。
        reply: oneshot::Sender<Result<DiscoveredPeer, NetError>>,
    },
    /// 仅对已配对设备执行单脉冲存在性探测（`≤ 20` 目标、`3 s` 窗口、single-flight、共享 `32 pkt/s` 预算）。
    ProbePresence {
        /// 目标 UDP 发现地址（`last_addrs[0]:disco_inquiry_port`，严禁用 `last_tcp_port`）。
        targets: Vec<SocketAddr>,
        /// 本轮完成/合并或跳过回执。
        reply: oneshot::Sender<()>,
    },
    /// 有界停机：停止新接入 → 网络 / 传输任务有界汇合（≤ `2 s`）→ 回执停机报告。
    Shutdown {
        /// 回执。
        reply: oneshot::Sender<()>,
    },
}

/// 传输层上报给组合根的事件。
#[derive(Debug)]
pub enum NetEvent {
    /// 校内协调服周期轮询状态，仅报告固定错误类别。
    CoordStatus {
        /// 当前配置代次。
        generation: u64,
        /// 成功为 None。
        error: Option<&'static str>,
    },
    /// 目录候选与当前配置代次，绝不直接授予信任。
    DirectoryPeer {
        /// 当前配置代次。
        generation: u64,
        /// 同分区候选。
        info: DiscoveredPeer,
    },
    /// 连接建立后索取信任闸门裁决（必须回执；超时按 `NotPaired` 处理）。
    AuthorizePeer {
        /// 对端标识。
        peer_id: PeerId,
        /// 对端原始公钥。
        pubkey: Hex64,
        /// 回执裁决。
        reply: oneshot::Sender<TrustGate>,
    },
    /// 收到未认证的发现宣告（仅线索，不触发状态变更、信任写入或自动建连）。
    PeerDiscovered {
        /// 线索。
        info: DiscoveredPeer,
    },
    /// 连接已完成 `Hello` 协商与 `SessionOpen` / `SessionAccept`。
    ConnectionOpened {
        /// 连接信息。
        info: ConnectionInfo,
    },
    /// 连接关闭（可恢复中断：在途会话转 `Interrupted`）。
    ConnectionClosed {
        /// 对端标识。
        peer_id: PeerId,
        /// 连接代次，未完成握手时为空。
        conn_gen: Option<u64>,
        /// 关闭原因。
        error: Option<NetError>,
    },
    /// 收到配对帧。
    PairFrameReceived {
        /// 配对帧。
        frame: PairFrame,
    },
    /// 收到中继宿主经直连控制流投递的 `RelayInvite`（仅当宿主连接处于 `TrustedMatch` 才投递）。
    RelayInvited {
        /// 投递者标识。
        from: PeerId,
        /// 邀请。
        invite: RelayInvite,
    },
    /// 对端发来 `TransferReq`，等待本地接收确认（未回执前接收目录零 `.part`）。
    TransferOffered {
        /// 会话标识。
        session_id: SessionId,
        /// 对端标识。
        peer_id: PeerId,
        /// 路径层级。
        path_tier: LinkTier,
        /// 传输请求（含完整清单）。
        request: Arc<TransferReq>,
        /// 回执裁决。
        reply: oneshot::Sender<TransferDecision>,
    },
    /// 传输状态变化 / 进度。
    TransferChanged {
        /// 更新。
        update: TransferUpdate,
    },
    /// 对端在当前中继控制流上更新了意愿。
    RelayChatPolicyChanged {
        /// 当前对端。
        peer_id: PeerId,
        /// 仅对同代连接有效的协商结果。
        snapshot: RelayChatSnapshot,
    },
    /// 受信路径收到聊天消息；回执 `Delivered` 表示已落库（仅表「已送达并落库」，绝不表已读）。
    ChatReceived {
        /// 收到此消息的连接代次。
        conn_gen: u64,
        /// 接收时的聊天授权版本。直连恒为零。
        policy_revision: u64,
        /// 对端标识。
        peer_id: PeerId,
        /// 消息。
        message: ChatMsg,
        /// 回执。
        reply: oneshot::Sender<ChatAckStatus>,
    },
    /// 本机发出的聊天消息的送达状态。
    ChatStatus {
        /// 消息标识。
        msg_id: String,
        /// `Ok(Delivered)` / `Ok(Duplicate)` 或失败。
        status: Result<ChatAckStatus, NetError>,
    },
    /// 中继宿主状态变化（`None` = 已关闭）。
    RelayHostChanged {
        /// 宿主信息。
        info: Option<RelayHostInfo>,
    },
}

/// 传输节点的 Tokio 侧句柄：只暴露 [`NetHandle::command_tx`]（有界命令通道的发送端）。本类型自身不含
/// 任何异步请求方法——组合根自行投递 [`NetCommand`]，回执取自各命令自带的 `oneshot` 通道。
#[derive(Debug, Clone)]
pub struct NetHandle {
    command_tx: mpsc::Sender<NetCommand>,
}

impl NetHandle {
    /// 由节点构造时注入命令通道。
    pub(crate) const fn new(command_tx: mpsc::Sender<NetCommand>) -> Self {
        Self { command_tx }
    }

    /// 命令通道（供组合根直接投递）。
    #[must_use]
    pub const fn command_tx(&self) -> &mpsc::Sender<NetCommand> {
        &self.command_tx
    }
}
