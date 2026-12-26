// SPDX-License-Identifier: MIT OR Apache-2.0
//! 测试 / 审计护栏（规格 `02` §2.5，`audit-guard` feature 或 `#[cfg(test)]` 之外不存在）。
//!
//! 本模块提供三类**仅测试与审计构建可见**的入口，生产构建零命中：
//!
//! 1. **出口审计账本**：每一次 `TCP connect` / `UDP send_to` 都记账（类型、地址、时刻）；
//!    `EgressGuard::RejectNonLoopback` 打开时，任何面向非回环地址的出口即失败并返回
//!    [`NonLoopbackForbidden`]——它是测试专用码，**不进 `NetError`、不进 wire、不进 IPC**。
//! 2. **入口与链路观测**：入口拒绝记录（阶段 + 规范错误码）、已接受 `DataChunk` 的偏移、
//!    每条连接的信任闸门 / `DEC-016` / 代次计数、中继宿主的转发与票据拒绝计数。
//! 3. **故障注入**：模拟恶意或故障对端（`Hello.pubkey` 不符、篡改某块、`zstd` 膨胀炸弹、
//!    绕过本地守卫开 `Chat` 流、跳过接收端流头守卫、指定聊天 `msg_id`、发送端限速、
//!    `SessionOpen` / `SessionAccept` 宣告 `chat_relay_policy = Allow`）。
//!
//! 全部状态为进程级（集成测试二进制各自独立进程）；锁只在同步小节内持有，跨 `.await` 不持锁。

use std::fmt;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use gridyard_proto::control::LinkTier;
use gridyard_proto::data::{DataChunkHeader, MAX_CHUNK_SIZE};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::frame::{FLAG_COMPRESSED_ZSTD, FLAG_LAST_CHUNK};
use gridyard_proto::json_scalar::SessionId;

use crate::api::PeerId;
use crate::counters::{LinkCounterCell, RelayCounterCell};
use crate::util::{now_ms, peer_prefix};

pub use crate::tap::{OutboundTap, RecordedFrame, RecordedKind};

/// 账本与记录的条数上限（防测试自身无界增长）。
const MAX_RECORDS: usize = 8_192;

/// 测试专用拒绝原因：出口目标不是回环地址（护栏打开时）。不进生产错误码枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NonLoopbackForbidden;

impl fmt::Display for NonLoopbackForbidden {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NonLoopbackForbidden")
    }
}

/// 出口护栏模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EgressGuard {
    /// 不拦截（仅记账）。
    #[default]
    Off,
    /// 任何非回环出口立即失败并记账。
    RejectNonLoopback,
}

/// 出口类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EgressKind {
    /// `TCP` 主动建连。
    TcpConnect,
    /// `UDP` 数据报发送。
    UdpSend,
}

/// 一条出口账本记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRecord {
    /// 出口类型。
    pub kind: EgressKind,
    /// 目标地址。
    pub addr: SocketAddr,
    /// 是否回环。
    pub loopback: bool,
    /// 时刻（Unix 纪元毫秒）。
    pub at_ms: u64,
    /// 是否被护栏拒绝。
    pub forbidden: bool,
}

/// 一条入口拒绝记录（脱敏：只含对端前缀、阶段标识与规范错误码）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngressRejection {
    /// `peer:<前 8 位 hex>`。
    pub peer: String,
    /// 拒绝发生的阶段（静态标识符）。
    pub stage: &'static str,
    /// 规范错误码。
    pub code: ErrorCode,
}

/// 一条已接受 `DataChunk` 的记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkRecord {
    /// `peer:<前 8 位 hex>`。
    pub peer: String,
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 文件条目索引。
    pub file_index: u32,
    /// 未压缩偏移。
    pub uncompressed_offset: u64,
    /// 时刻（Unix 纪元毫秒）。
    pub at_ms: u64,
}

/// 中继宿主观测计数快照。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RelayCounters {
    /// 已盲转发字节总数。
    pub relayed_bytes: u64,
    /// `TicketMalformed` 拒绝数。
    pub rejected_malformed: u64,
    /// `TicketInvalid` 拒绝数。
    pub rejected_invalid: u64,
    /// `TicketRoleMismatch` 拒绝数。
    pub rejected_role_mismatch: u64,
    /// `TicketExpired` 拒绝数。
    pub rejected_expired: u64,
    /// `TicketReplayed` 拒绝数。
    pub rejected_replayed: u64,
    /// 配额拒绝数（连接对上限 / 宿主关闭）。
    pub rejected_capacity: u64,
    /// 建成的连接对总数。
    pub pairs_formed: u64,
    /// 票据签发数（张）。
    pub tickets_issued: u64,
    /// 当前活跃套接字数。
    pub live_sockets: u64,
}

/// 连接计数快照（数值已读取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkSnapshot {
    /// `peer:<前 8 位 hex>`（聚合时为 `*`）。
    pub peer: String,
    /// 路径层级（聚合时取 `Tier0Direct` 占位）。
    pub path_tier: LinkTier,
    /// 连接是否已关闭（聚合时为「任一已关闭」）。
    pub closed: bool,
    /// `TrustedMatch` 前丢弃的业务帧 / 流头数。
    pub dropped_untrusted: u64,
    /// 已放行的业务帧数。
    pub business_delivered: u64,
    /// `DEC-016` 守卫 2/3 拒绝数。
    pub rejected_relay_chat: u64,
    /// 已送达聊天字节数。
    pub delivered_chat_bytes: u64,
    /// 已送达聊天条数。
    pub delivered_chat_count: u64,
    /// `StaleGeneration` 静默丢弃数。
    pub dropped_stale: u64,
    /// `TerminalSession` 静默丢弃数。
    pub dropped_terminal: u64,
    /// 复活次数（恒为 `0`）。
    pub revived_sessions: u64,
    /// `NonMonotonicGeneration` 拒开数。
    pub rejected_non_monotonic_opens: u64,
    /// `Hello.pubkey ≠ TLS RPK` 检出数。
    pub hello_pubkey_mismatch: u64,
}

impl LinkSnapshot {
    fn of(cell: &LinkCounterCell) -> Self {
        Self {
            peer: cell.peer.clone(),
            path_tier: cell.tier,
            closed: cell.closed.load(Ordering::Relaxed),
            dropped_untrusted: load(&cell.dropped_untrusted),
            business_delivered: load(&cell.business_delivered),
            rejected_relay_chat: load(&cell.rejected_relay_chat),
            delivered_chat_bytes: load(&cell.delivered_chat_bytes),
            delivered_chat_count: load(&cell.delivered_chat_count),
            dropped_stale: load(&cell.dropped_stale),
            dropped_terminal: load(&cell.dropped_terminal),
            revived_sessions: load(&cell.revived_sessions),
            rejected_non_monotonic_opens: load(&cell.rejected_non_monotonic_opens),
            hello_pubkey_mismatch: load(&cell.hello_pubkey_mismatch),
        }
    }

    fn zero() -> Self {
        Self {
            peer: String::new(),
            path_tier: LinkTier::Tier0Direct,
            closed: false,
            dropped_untrusted: 0,
            business_delivered: 0,
            rejected_relay_chat: 0,
            delivered_chat_bytes: 0,
            delivered_chat_count: 0,
            dropped_stale: 0,
            dropped_terminal: 0,
            revived_sessions: 0,
            rejected_non_monotonic_opens: 0,
            hello_pubkey_mismatch: 0,
        }
    }

    fn plus(self, other: &Self) -> Self {
        Self {
            peer: "*".to_owned(),
            path_tier: LinkTier::Tier0Direct,
            closed: self.closed || other.closed,
            dropped_untrusted: self.dropped_untrusted + other.dropped_untrusted,
            business_delivered: self.business_delivered + other.business_delivered,
            rejected_relay_chat: self.rejected_relay_chat + other.rejected_relay_chat,
            delivered_chat_bytes: self.delivered_chat_bytes + other.delivered_chat_bytes,
            delivered_chat_count: self.delivered_chat_count + other.delivered_chat_count,
            dropped_stale: self.dropped_stale + other.dropped_stale,
            dropped_terminal: self.dropped_terminal + other.dropped_terminal,
            revived_sessions: self.revived_sessions + other.revived_sessions,
            rejected_non_monotonic_opens: self.rejected_non_monotonic_opens
                + other.rejected_non_monotonic_opens,
            hello_pubkey_mismatch: self.hello_pubkey_mismatch + other.hello_pubkey_mismatch,
        }
    }
}

/// 故障注入种类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// 下一条发出的 `Hello` 使用与 `TLS RPK` 不符的 `pubkey`。
    HelloPubkeyMismatch,
    /// 发送端把指定文件、指定未压缩偏移的块体翻 `1` 位（块哈希保持诚实）。
    TamperChunk {
        /// 文件条目索引。
        file_index: u32,
        /// 块的未压缩偏移。
        chunk_offset: u64,
    },
    /// 发送端（中继路径）把指定文件偏移 `0` 的块替换为解压后超过 `uncompressed_len` 的 `zstd` 炸弹。
    ZstdBomb {
        /// 文件条目索引。
        file_index: u32,
    },
    /// 发送端在中继路径上无视本地守卫 1 强行开 `Chat` 流。
    OpenChatDespiteRelay,
    /// 接收端对下一条入站 `Chat` 流头跳过守卫 2（用于触达帧级守卫 3）。
    SkipChatStreamGuardOnce,
    /// 下一条发出的 `ChatMsg` 使用指定 `msg_id`。
    ChatMsgId(String),
    /// 下一次开 Chat 流改发 ChatAck，仅审计构建用来触达 DEC-016 帧级守卫。
    ChatAckInsteadOfMsg,
    /// 全部出站数据流限速（字节 / 秒），直到调用 [`clear_faults`]。
    DataRateLimit {
        /// 每秒字节数。
        bytes_per_sec: u64,
    },
    /// 本端下一条 `SessionOpen` / `SessionAccept` 把 `chat_relay_policy` 宣告为 `Allow`（模拟 GA 版或
    /// 违规对端；接收端必须按 `Forbid` 处理并记脱敏日志，规格 `01` §12）。
    AdvertiseChatRelayAllow,
    /// 下一条中继链路模拟旧版端点，Hello 不宣告每会话聊天协商能力。
    LegacyRelayHello,
}

#[derive(Default)]
struct State {
    guard: AtomicU64,
    non_loopback: AtomicU64,
    egress: Mutex<Vec<EgressRecord>>,
    rejections: Mutex<Vec<IngressRejection>>,
    chunks: Mutex<Vec<ChunkRecord>>,
    links: Mutex<Vec<Arc<LinkCounterCell>>>,
    relays: Mutex<Vec<Arc<RelayCounterCell>>>,
    faults: Mutex<Vec<Fault>>,
    data_rate_limit: AtomicU64,
}

static STATE: OnceLock<State> = OnceLock::new();

fn state() -> &'static State {
    STATE.get_or_init(State::default)
}

fn load(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

/// 设置出口护栏模式。
pub fn set_egress_guard(guard: EgressGuard) {
    let value = u64::from(guard == EgressGuard::RejectNonLoopback);
    state().guard.store(value, Ordering::SeqCst);
}

/// 当前出口护栏模式。
#[must_use]
pub fn egress_guard() -> EgressGuard {
    if state().guard.load(Ordering::SeqCst) == 0 {
        EgressGuard::Off
    } else {
        EgressGuard::RejectNonLoopback
    }
}

/// 出口检查 + 记账（全部出口的唯一入口）。
pub(crate) fn check_egress(kind: EgressKind, addr: SocketAddr) -> Result<(), NonLoopbackForbidden> {
    let loopback = addr.ip().is_loopback();
    let forbidden = !loopback && state().guard.load(Ordering::SeqCst) != 0;
    if !loopback {
        state().non_loopback.fetch_add(1, Ordering::Relaxed);
    }
    if let Ok(mut ledger) = state().egress.lock()
        && ledger.len() < MAX_RECORDS
    {
        ledger.push(EgressRecord {
            kind,
            addr,
            loopback,
            at_ms: now_ms(),
            forbidden,
        });
    }
    if forbidden {
        Err(NonLoopbackForbidden)
    } else {
        Ok(())
    }
}

/// 出口账本快照。
#[must_use]
pub fn egress_ledger() -> Vec<EgressRecord> {
    state()
        .egress
        .lock()
        .map(|ledger| ledger.clone())
        .unwrap_or_default()
}

/// 清空出口账本与拒绝 / 块记录。
pub fn clear_ledger() {
    if let Ok(mut ledger) = state().egress.lock() {
        ledger.clear();
    }
    if let Ok(mut list) = state().rejections.lock() {
        list.clear();
    }
    if let Ok(mut list) = state().chunks.lock() {
        list.clear();
    }
}

/// 非回环出口次数（`tests/e2e-oracle` #7 的 `nonLoopbackCount`）。
#[must_use]
pub fn non_loopback_count() -> u64 {
    state().non_loopback.load(Ordering::Relaxed)
}

/// 入口拒绝记录（脱敏）。
pub(crate) fn note_rejection(peer: &PeerId, stage: &'static str, code: ErrorCode) {
    if let Ok(mut list) = state().rejections.lock()
        && list.len() < MAX_RECORDS
    {
        list.push(IngressRejection {
            peer: peer_prefix(peer),
            stage,
            code,
        });
    }
}

/// 入口拒绝记录快照。
#[must_use]
pub fn ingress_rejections() -> Vec<IngressRejection> {
    state()
        .rejections
        .lock()
        .map(|list| list.clone())
        .unwrap_or_default()
}

/// 已接受块的偏移记录。
pub(crate) fn note_chunk(peer: &PeerId, session_id: &SessionId, file_index: u32, offset: u64) {
    if let Ok(mut list) = state().chunks.lock()
        && list.len() < MAX_RECORDS
    {
        list.push(ChunkRecord {
            peer: peer_prefix(peer),
            session_id: *session_id,
            file_index,
            uncompressed_offset: offset,
            at_ms: now_ms(),
        });
    }
}

/// 某会话某文件已被接受的块偏移（按到达顺序）。
#[must_use]
pub fn chunk_offsets(session_id: &SessionId, file_index: u32) -> Vec<u64> {
    state()
        .chunks
        .lock()
        .map(|list| {
            list.iter()
                .filter(|c| c.session_id == *session_id && c.file_index == file_index)
                .map(|c| c.uncompressed_offset)
                .collect()
        })
        .unwrap_or_default()
}

/// 清空块记录（新一轮续传前调用）。
pub fn clear_chunks() {
    if let Ok(mut list) = state().chunks.lock() {
        list.clear();
    }
}

/// 为一条新连接登记计数单元（生产构建不登记）。
pub(crate) fn register_link(cell: &Arc<LinkCounterCell>) {
    if let Ok(mut links) = state().links.lock() {
        if links.len() >= MAX_RECORDS {
            links.remove(0);
        }
        links.push(Arc::clone(cell));
    }
}

/// 全部连接计数快照（按登记顺序）。
#[must_use]
pub fn link_counters() -> Vec<LinkSnapshot> {
    state()
        .links
        .lock()
        .map(|links| links.iter().map(|cell| LinkSnapshot::of(cell)).collect())
        .unwrap_or_default()
}

/// 全部连接计数求和。
#[must_use]
pub fn link_counters_sum() -> LinkSnapshot {
    link_counters()
        .into_iter()
        .fold(LinkSnapshot::zero(), |acc, next| acc.plus(&next))
}

/// 指定对端前缀（`peer:xxxxxxxx`）的连接计数求和。
#[must_use]
pub fn link_counters_for(peer_prefix: &str) -> LinkSnapshot {
    link_counters()
        .into_iter()
        .filter(|s| s.peer == peer_prefix)
        .fold(LinkSnapshot::zero(), |acc, next| acc.plus(&next))
}

/// 登记一个中继宿主的计数单元。
pub(crate) fn register_relay(cell: &Arc<RelayCounterCell>) {
    if let Ok(mut relays) = state().relays.lock() {
        if relays.len() >= MAX_RECORDS {
            relays.remove(0);
        }
        relays.push(Arc::clone(cell));
    }
}

/// 中继宿主计数快照（求和）。
#[must_use]
pub fn relay_counters() -> RelayCounters {
    let cells: Vec<Arc<RelayCounterCell>> = state()
        .relays
        .lock()
        .map(|relays| relays.iter().map(Arc::clone).collect())
        .unwrap_or_default();
    let mut sum = RelayCounters::default();
    for c in &cells {
        sum.relayed_bytes += load(&c.relayed);
        sum.rejected_malformed += load(&c.malformed);
        sum.rejected_invalid += load(&c.invalid);
        sum.rejected_role_mismatch += load(&c.role_mismatch);
        sum.rejected_expired += load(&c.expired);
        sum.rejected_replayed += load(&c.replayed);
        sum.rejected_capacity += load(&c.capacity);
        sum.pairs_formed += load(&c.pairs);
        sum.tickets_issued += load(&c.issued);
        sum.live_sockets += load(&c.live_sockets);
    }
    sum
}

/// 排入一个故障注入。
pub fn inject(fault: Fault) {
    if let Fault::DataRateLimit { bytes_per_sec } = &fault {
        state()
            .data_rate_limit
            .store(*bytes_per_sec, Ordering::SeqCst);
    }
    if let Ok(mut faults) = state().faults.lock() {
        faults.push(fault);
    }
}

/// 取出并移除第一个匹配种类的故障。
pub(crate) fn take_fault(kind: &str) -> Option<Fault> {
    let faults = &mut *state().faults.lock().ok()?;
    let index = faults.iter().position(|f| fault_kind(f) == kind)?;
    Some(faults.remove(index))
}

/// 当前出站数据限速（`0` 表示不限）。
pub(crate) fn data_rate_limit() -> u64 {
    state().data_rate_limit.load(Ordering::Relaxed)
}

/// 清空全部故障注入与限速。
pub fn clear_faults() {
    if let Ok(mut faults) = state().faults.lock() {
        faults.clear();
    }
    state().data_rate_limit.store(0, Ordering::SeqCst);
}

/// 待触发的故障种类（按注入顺序）。
#[must_use]
pub fn pending_faults() -> Vec<&'static str> {
    state()
        .faults
        .lock()
        .map(|faults| faults.iter().map(fault_kind).collect())
        .unwrap_or_default()
}

fn fault_kind(fault: &Fault) -> &'static str {
    match fault {
        Fault::HelloPubkeyMismatch => "hello_pubkey_mismatch",
        Fault::TamperChunk { .. } => "tamper_chunk",
        Fault::ZstdBomb { .. } => "zstd_bomb",
        Fault::OpenChatDespiteRelay => "open_chat_despite_relay",
        Fault::SkipChatStreamGuardOnce => "skip_chat_stream_guard_once",
        Fault::ChatMsgId(_) => "chat_msg_id",
        Fault::ChatAckInsteadOfMsg => "chat_ack_instead_of_msg",
        Fault::DataRateLimit { .. } => "data_rate_limit",
        Fault::AdvertiseChatRelayAllow => "advertise_chat_relay_allow",
        Fault::LegacyRelayHello => "legacy_relay_hello",
    }
}

/// 取出命中 `(file_index, chunk_offset)` 的 `TamperChunk` 故障；未命中的同类故障保留。
fn take_tamper(file_index: u32, chunk_offset: u64) -> bool {
    let Ok(mut faults) = state().faults.lock() else {
        return false;
    };
    let Some(index) = faults.iter().position(|f| {
        matches!(
            f,
            Fault::TamperChunk {
                file_index: want_file,
                chunk_offset: want_offset,
            } if *want_file == file_index && *want_offset == chunk_offset
        )
    }) else {
        return false;
    };
    faults.remove(index);
    true
}

/// 构造一个解压后为 `2 × MAX_CHUNK_SIZE` 零字节的 `zstd` 块体（声称长度必然更小 → 膨胀炸弹）。
fn zstd_bomb_body() -> Option<Vec<u8>> {
    let body =
        gridyard_proto::compress::compress_chunk(&vec![0u8; 2 * MAX_CHUNK_SIZE as usize]).ok()?;
    match body {
        gridyard_proto::compress::ChunkBody::Zstd(bytes) => Some(bytes),
        gridyard_proto::compress::ChunkBody::Raw(_) => None,
    }
}

/// 发送端数据限速令牌桶（仅测试 / 审计构建）：容量为 1 秒配额。
pub(crate) struct DataPacer {
    limit: u64,
    tokens: f64,
    last: Option<std::time::Instant>,
}

impl DataPacer {
    /// 按当前全局限速设定构造（`0` 表示不限）。
    pub(crate) fn new() -> Self {
        let limit = data_rate_limit();
        Self {
            limit,
            tokens: limit as f64,
            last: None,
        }
    }

    /// 等待到有 `n` 字节配额。
    pub(crate) async fn wait(&mut self, n: usize) {
        if self.limit == 0 {
            return;
        }
        let now = std::time::Instant::now();
        if let Some(last) = self.last {
            self.tokens = (self.tokens
                + now.duration_since(last).as_secs_f64() * self.limit as f64)
                .min(self.limit as f64);
        }
        self.last = Some(now);
        let need = n as f64;
        if self.tokens < need {
            let wait = std::time::Duration::from_secs_f64((need - self.tokens) / self.limit as f64);
            tokio::time::sleep(wait).await;
            self.tokens = 0.0;
        } else {
            self.tokens -= need;
        }
    }
}

/// 对出站 `DataChunk` 帧应用限速与故障注入（篡改块体 / `zstd` 膨胀炸弹）。
///
/// 输入为完整载荷（`48 B` 子头 + 字节体），返回可能被替换的 `(Flags, 载荷)`。
pub(crate) async fn transform_outbound_chunk(
    pacer: &mut DataPacer,
    flags: u16,
    payload: Vec<u8>,
) -> (u16, Vec<u8>) {
    pacer.wait(payload.len()).await;
    let Ok(header) = DataChunkHeader::decode(&payload) else {
        return (flags, payload);
    };
    if let Some(Fault::ZstdBomb { file_index }) = take_fault("zstd_bomb")
        && file_index == header.file_index
        && let Some(bomb) = zstd_bomb_body()
    {
        let mut body = header.encode().to_vec();
        body.extend_from_slice(&bomb);
        return (flags | FLAG_COMPRESSED_ZSTD, body);
    }
    if payload.len() > 48 && take_tamper(header.file_index, header.uncompressed_offset) {
        let mut payload = payload;
        payload[48] ^= 0x01;
        // 翻转位后按原样体发出（置 COMPRESSED 位会被解压防线先行拦截，掩盖「哈希不符」路径）。
        return (flags & FLAG_LAST_CHUNK, payload);
    }
    (flags, payload)
}

/// 清理全部护栏状态（测试收尾用）。
pub fn reset_all() {
    clear_ledger();
    clear_chunks();
    clear_faults();
    set_egress_guard(EgressGuard::Off);
    if let Ok(mut links) = state().links.lock() {
        links.clear();
    }
    if let Ok(mut relays) = state().relays.lock() {
        relays.clear();
    }
}
