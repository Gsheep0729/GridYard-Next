// SPDX-License-Identifier: MIT OR Apache-2.0
//! 分区目录注册表与 `Coord`（`0x0601`）请求处理。
//!
//! 严格按分区隔离：任何 `list` / `issue_relay` 操作仅可见调用者所属分区内的有效节点，
//! 零跨分区泄漏；启用分区准入令牌时以 `ring::constant_time::verify_slices_are_equal`
//! 进行常量时间比对，且绝不记录令牌明文。

use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;

use gridyard_proto::control::hello::peer_id_from_pubkey;
use gridyard_proto::control::{Coord, RelayInvite};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId, u64_decimal};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

use crate::config::{is_lan_or_loopback, is_valid_partition_name};
use crate::error::ServerError;

/// 节点显示名最大 UTF-8 字节数。
const MAX_DEVICE_NAME_BYTES: usize = 128;
/// 单节点可公告候选地址上限。
const MAX_ADDRS_PER_PEER: usize = 16;
const POP_DOMAIN: &[u8] = b"GridYard-Directory-PoP-v1";

/// 构造目录 PoP 的签名消息。调用方必须把操作所需的完整规范化内容放进 `details`。
///
/// 消息包含域分隔、操作、分区、节点身份、时间戳和内容长度，避免不同字段拼接出同一消息。
#[must_use]
pub fn directory_pop_message(
    operation: &str,
    partition: &str,
    peer_id: Hex64,
    details: &[u8],
    timestamp_ms: u64,
) -> Vec<u8> {
    fn append_field(out: &mut Vec<u8>, field: &[u8]) {
        out.extend_from_slice(&(u64::try_from(field.len()).unwrap_or(u64::MAX)).to_be_bytes());
        out.extend_from_slice(field);
    }

    let mut out = Vec::with_capacity(
        POP_DOMAIN.len() + operation.len() + partition.len() + details.len() + 64,
    );
    append_field(&mut out, POP_DOMAIN);
    append_field(&mut out, operation.as_bytes());
    append_field(&mut out, partition.as_bytes());
    append_field(&mut out, peer_id.as_bytes());
    out.extend_from_slice(&timestamp_ms.to_be_bytes());
    append_field(&mut out, details);
    out
}

/// 验证目录 PoP 签名、公钥归属与时间戳窗口。
pub fn verify_directory_pop(
    peer_id: Hex64,
    pop: &DirectoryPop,
    message: &[u8],
    now_ms: u64,
    max_skew_ms: u64,
) -> Result<[u8; 64], ServerError> {
    if now_ms.abs_diff(pop.timestamp_ms) > max_skew_ms {
        return Err(ServerError::protocol(
            ErrorCode::PermissionDenied,
            "directory_pop_timestamp_out_of_window",
        ));
    }
    let public_key = pop.public_key.to_bytes();
    if peer_id_from_pubkey(&public_key) != peer_id {
        return Err(ServerError::protocol(
            ErrorCode::PermissionDenied,
            "directory_pop_peer_mismatch",
        ));
    }
    let Some(signature) = gridyard_proto::json_scalar::decode_hex::<64>(&pop.signature) else {
        return Err(ServerError::protocol(
            ErrorCode::PermissionDenied,
            "directory_pop_signature_invalid",
        ));
    };
    UnparsedPublicKey::new(&ED25519, &public_key)
        .verify(message, &signature)
        .map_err(|_| {
            ServerError::protocol(
                ErrorCode::PermissionDenied,
                "directory_pop_signature_invalid",
            )
        })?;
    Ok(signature)
}

fn pop_replay_key(message: &[u8], signature: &[u8; 64]) -> [u8; 32] {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    ctx.update(message);
    ctx.update(signature);
    let digest = ctx.finish();
    let mut out = [0u8; 32];
    out.copy_from_slice(digest.as_ref());
    out
}

/// 可选目录节点持有证明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectoryPop {
    /// 节点原始 Ed25519 公钥（64 位小写 hex）。
    pub public_key: Hex64,
    /// 对规范化目录上下文的 Ed25519 签名（128 位小写 hex）。
    pub signature: String,
    /// 签名生成时刻（Unix 毫秒）。
    #[serde(with = "u64_decimal")]
    pub timestamp_ms: u64,
}

/// 分区准入令牌常量时间比对（遵循 `DEC-022` 钉死 `ring =0.17.14`）。
#[allow(deprecated, reason = "DEC-022 ring =0.17.14")]
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    ring::constant_time::verify_slices_are_equal(left, right).is_ok()
}

/// 分区目录中的节点快照（仅包含可公开于同分区内的字段）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerEntry {
    /// 节点 64 位小写 hex 身份标识。
    pub peer_id: Hex64,
    /// 设备显示名。
    pub device_name: String,
    /// 同分区可达候选地址列表（`ip:port` 字符串）。
    pub addrs: Vec<String>,
    /// 注册过期时间戳（Unix 毫秒，十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub expires_at_ms: u64,
}

/// 仅交付给目标节点的接收端邀请。发起人 ID 仍须接收端以 RPK 验证。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingInvite {
    /// 发起节点。
    pub peer_id: Hex64,
    /// 接收角色票据与中继地址。
    pub invite: RelayInvite,
}

/// `Coord` 请求载荷（反序列化自 `gridyard_proto::control::Coord`）。
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CoordRequest {
    /// 注册或续租节点记录。
    Register {
        /// 所属隔离分区名。
        partition: String,
        /// 分区准入令牌（若该分区已配置令牌则必填）。
        #[serde(default)]
        auth_token: Option<String>,
        /// 调用节点标识。
        peer_id: Hex64,
        /// 设备名称。
        device_name: String,
        /// 候选连接地址（`ip:port`）。
        addrs: Vec<String>,
        /// 可选节点身份持有证明。
        #[serde(default)]
        pop: Option<DirectoryPop>,
    },
    /// 列出调用者所在分区的全部存活节点。
    List {
        /// 所属隔离分区名。
        partition: String,
        /// 分区准入令牌。
        #[serde(default)]
        auth_token: Option<String>,
        /// 调用节点标识。
        peer_id: Hex64,
        /// 可选节点身份持有证明。
        #[serde(default)]
        pop: Option<DirectoryPop>,
    },
    /// 为同分区内的两个在线节点签发双角色一次性中继票据。
    IssueRelay {
        /// 所属隔离分区名。
        partition: String,
        /// 分区准入令牌。
        #[serde(default)]
        auth_token: Option<String>,
        /// 发起节点标识。
        peer_id: Hex64,
        /// 可选节点身份持有证明。
        #[serde(default)]
        pop: Option<DirectoryPop>,
        /// 同分区内的目标节点标识。
        target_peer_id: Hex64,
        /// 可选调用方指定会话 ID（省略则由服务端 CSPRNG 生成）。
        #[serde(default)]
        session_id: Option<SessionId>,
    },
    /// 原子领取本节点当前分区的邀请。
    PollInvites {
        /// 隔离分区。
        partition: String,
        /// 可选准入口令。
        #[serde(default)]
        auth_token: Option<String>,
        /// 领取节点。
        peer_id: Hex64,
        /// 可选节点签名。
        #[serde(default)]
        pop: Option<DirectoryPop>,
    },
    /// 主动注销本节点。
    Unregister {
        /// 所属隔离分区名。
        partition: String,
        /// 分区准入令牌。
        #[serde(default)]
        auth_token: Option<String>,
        /// 节点标识。
        peer_id: Hex64,
        /// 可选节点身份持有证明。
        #[serde(default)]
        pop: Option<DirectoryPop>,
    },
}

impl std::fmt::Debug for CoordRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoordRequest").finish_non_exhaustive()
    }
}

impl CoordRequest {
    /// 从 `Coord` 信封严格解析操作载荷。
    pub fn from_coord(coord: &Coord) -> Result<Self, ServerError> {
        let mut map = coord.payload.clone();
        map.insert("op".to_owned(), serde_json::Value::String(coord.op.clone()));
        serde_json::from_value(serde_json::Value::Object(map))
            .map_err(|_| ServerError::protocol(ErrorCode::CodecError, "coord_request_invalid"))
    }
}

/// `Coord` 响应载荷（编码为 `gridyard_proto::control::Coord`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum CoordResponse {
    /// 注册成功。
    RegisterOk {
        /// 分区名。
        partition: String,
        /// 节点标识。
        peer_id: Hex64,
        /// 当前 TTL（毫秒，十进制字符串）。
        #[serde(with = "u64_decimal")]
        ttl_ms: u64,
    },
    /// 同分区节点列表。
    Peers {
        /// 分区名。
        partition: String,
        /// 该分区内未过期的节点记录。
        peers: Vec<PeerEntry>,
    },
    /// 已签发的双角色中继邀请对。
    RelayPair {
        /// 分区名。
        partition: String,
        /// 会话 ID。
        session_id: SessionId,
        /// 发送端邀请。
        sender: RelayInvite,
        /// 接收端邀请。
        receiver: RelayInvite,
    },
    /// 本轮取走的全部未过期邀请。
    PendingInvites {
        /// 隔离分区。
        partition: String,
        /// 最早签发的邀请在前。
        invites: Vec<PendingInvite>,
    },
    /// 注销成功。
    UnregisterOk {
        /// 分区名。
        partition: String,
        /// 节点标识。
        peer_id: Hex64,
    },
}

impl CoordResponse {
    /// 转换为协议层 `Coord` 信封帧。
    pub fn to_coord(&self) -> Result<Coord, ServerError> {
        let value = serde_json::to_value(self)
            .map_err(|_| ServerError::protocol(ErrorCode::CodecError, "coord_response_encode"))?;
        let mut obj = match value {
            serde_json::Value::Object(map) => map,
            _ => {
                return Err(ServerError::protocol(
                    ErrorCode::CodecError,
                    "coord_response_shape",
                ));
            }
        };
        let op = match obj.remove("op") {
            Some(serde_json::Value::String(op)) => op,
            _ => {
                return Err(ServerError::protocol(
                    ErrorCode::CodecError,
                    "coord_response_op",
                ));
            }
        };
        Ok(Coord { op, payload: obj })
    }
}

#[derive(Debug, Clone)]
struct RateBucket {
    tokens_milli: u64,
    last_ms: u64,
}

impl RateBucket {
    fn new(burst: u32, now_ms: u64) -> Self {
        Self {
            tokens_milli: u64::from(burst).saturating_mul(1_000),
            last_ms: now_ms,
        }
    }

    fn take(&mut self, burst: u32, per_sec: u32, now_ms: u64) -> bool {
        let cap = u64::from(burst).saturating_mul(1_000);
        let elapsed = now_ms.saturating_sub(self.last_ms);
        if elapsed > 0 {
            let added = u128::from(elapsed)
                .saturating_mul(u128::from(per_sec))
                .min(u128::from(cap));
            let added_u64 = u64::try_from(added).unwrap_or(cap);
            self.tokens_milli = self.tokens_milli.saturating_add(added_u64).min(cap);
            self.last_ms = now_ms;
        }
        if self.tokens_milli < 1_000 {
            return false;
        }
        self.tokens_milli -= 1_000;
        true
    }
}

/// 分区隔离目录注册表（由单写者 Actor 独占，无锁）。
///
/// 安全边界说明：目录请求按可选分区共享令牌与限流桶准入；启用
/// `require_directory_pop` 后还必须通过调用节点 Ed25519 公钥持有证明。默认关闭 PoP 以兼容局域网
/// MVP；跨端传输数据仍由端点间 `TLS 1.3 RPK` 端到端加密保护，目录无法解密或伪造对端身份。
pub struct PartitionDirectory {
    max_partitions: usize,
    max_peers_per_partition: usize,
    ttl_ms: u64,
    rate_burst: u32,
    rate_per_sec: u32,
    require_lan_or_loopback: bool,
    require_directory_pop: bool,
    directory_pop_max_skew_ms: u64,
    partition_tokens: BTreeMap<String, String>,
    partitions: BTreeMap<String, BTreeMap<Hex64, PeerEntry>>,
    inboxes: BTreeMap<(String, Hex64), Vec<PendingInvite>>,
    peer_rates: HashMap<(String, Hex64), RateBucket>,
    partition_rates: HashMap<String, RateBucket>,
    /// 已受理 PoP 的有界防重放表：`SHA-256(message || signature) -> expires_at_ms`。
    seen_pops: HashMap<[u8; 32], u64>,
}

impl PartitionDirectory {
    /// 构建目录注册表。
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        max_partitions: usize,
        max_peers_per_partition: usize,
        ttl_ms: u64,
        rate_burst: u32,
        rate_per_sec: u32,
        require_lan_or_loopback: bool,
        require_directory_pop: bool,
        directory_pop_max_skew_ms: u64,
        partition_tokens: BTreeMap<String, String>,
    ) -> Self {
        Self {
            max_partitions,
            max_peers_per_partition,
            ttl_ms,
            rate_burst,
            rate_per_sec,
            require_lan_or_loopback,
            require_directory_pop,
            directory_pop_max_skew_ms,
            partition_tokens,
            partitions: BTreeMap::new(),
            inboxes: BTreeMap::new(),
            peer_rates: HashMap::new(),
            partition_rates: HashMap::new(),
            seen_pops: HashMap::new(),
        }
    }

    /// 当前非空分区数。
    pub fn active_partitions(&self) -> usize {
        self.partitions.len()
    }

    /// 当前未过期节点总数。
    pub fn registered_peers(&self) -> usize {
        self.partitions.values().map(BTreeMap::len).sum()
    }

    /// 校验分区名与可选分区准入令牌。
    #[allow(clippy::too_many_arguments)]
    pub fn authorize(
        &mut self,
        partition: &str,
        peer_id: Hex64,
        auth_token: Option<&str>,
        pop: Option<&DirectoryPop>,
        operation: &str,
        context: &[u8],
        now_ms: u64,
    ) -> Result<(), ServerError> {
        if !is_valid_partition_name(partition) {
            return Err(ServerError::protocol(
                ErrorCode::ProtocolViolation,
                "invalid_partition_name",
            ));
        }
        if peer_id.is_zero() {
            return Err(ServerError::protocol(
                ErrorCode::ProtocolViolation,
                "zero_peer_id",
            ));
        }
        let pending_pop: Option<([u8; 32], u64)> = if self.require_directory_pop {
            let proof = pop.ok_or_else(|| {
                ServerError::protocol(ErrorCode::PermissionDenied, "directory_pop_required")
            })?;
            let message =
                directory_pop_message(operation, partition, peer_id, context, proof.timestamp_ms);
            let signature = verify_directory_pop(
                peer_id,
                proof,
                &message,
                now_ms,
                self.directory_pop_max_skew_ms,
            )?;
            self.seen_pops.retain(|_, expires_at| *expires_at >= now_ms);
            let replay_key = pop_replay_key(&message, &signature);
            if self.seen_pops.contains_key(&replay_key) {
                return Err(ServerError::protocol(
                    ErrorCode::PermissionDenied,
                    "directory_pop_replayed",
                ));
            }
            let max_seen_pops = self
                .max_partitions
                .saturating_mul(self.max_peers_per_partition)
                .saturating_mul(16)
                .max(1_024);
            if self.seen_pops.len() >= max_seen_pops {
                return Err(ServerError::protocol(
                    ErrorCode::TicketRejected,
                    "directory_pop_replay_cache_full",
                ));
            }
            Some((
                replay_key,
                proof
                    .timestamp_ms
                    .saturating_add(self.directory_pop_max_skew_ms),
            ))
        } else {
            None
        };
        if let Some(expected) = self.partition_tokens.get(partition) {
            let provided = auth_token.ok_or_else(|| {
                ServerError::protocol(ErrorCode::PermissionDenied, "partition_token_required")
            })?;
            if !constant_time_eq(expected.as_bytes(), provided.as_bytes()) {
                return Err(ServerError::protocol(
                    ErrorCode::PermissionDenied,
                    "partition_token_invalid",
                ));
            }
        }
        self.check_rate_limit(partition, peer_id, now_ms)?;
        if let Some((replay_key, expires_at)) = pending_pop {
            self.seen_pops.insert(replay_key, expires_at);
        }
        Ok(())
    }

    fn check_rate_limit(
        &mut self,
        partition: &str,
        peer_id: Hex64,
        now_ms: u64,
    ) -> Result<(), ServerError> {
        let burst = self.rate_burst;
        let per_sec = self.rate_per_sec;
        // 分区级上限放大至 `burst * 4` / `per_sec * 4`，防单分区洪泛拖垮其他分区。
        let p_burst = burst.saturating_mul(4);
        let p_per_sec = per_sec.saturating_mul(4);
        let max_p_rates = self.max_partitions.saturating_mul(2).max(64);
        let max_peer_rates = self
            .max_partitions
            .saturating_mul(self.max_peers_per_partition)
            .max(256);
        let rate_idle_ms = self.ttl_ms.max(60_000);
        if !self.partition_rates.contains_key(partition)
            && self.partition_rates.len() >= max_p_rates
        {
            self.partition_rates
                .retain(|_, bucket| now_ms.saturating_sub(bucket.last_ms) < rate_idle_ms);
            if self.partition_rates.len() >= max_p_rates {
                return Err(ServerError::protocol(
                    ErrorCode::TicketRejected,
                    "partition_rate_table_full",
                ));
            }
        }
        let peer_key = (partition.to_owned(), peer_id);
        if !self.peer_rates.contains_key(&peer_key) && self.peer_rates.len() >= max_peer_rates {
            self.peer_rates
                .retain(|_, bucket| now_ms.saturating_sub(bucket.last_ms) < rate_idle_ms);
            if self.peer_rates.len() >= max_peer_rates {
                return Err(ServerError::protocol(
                    ErrorCode::TicketRejected,
                    "peer_rate_table_full",
                ));
            }
        }
        let p_bucket = self
            .partition_rates
            .entry(partition.to_owned())
            .or_insert_with(|| RateBucket::new(p_burst, now_ms));
        if !p_bucket.take(p_burst, p_per_sec, now_ms) {
            return Err(ServerError::protocol(
                ErrorCode::TicketRejected,
                "partition_rate_limited",
            ));
        }
        let bucket = self
            .peer_rates
            .entry(peer_key)
            .or_insert_with(|| RateBucket::new(burst, now_ms));
        if !bucket.take(burst, per_sec, now_ms) {
            return Err(ServerError::protocol(
                ErrorCode::TicketRejected,
                "peer_rate_limited",
            ));
        }
        Ok(())
    }

    /// 注册或续租节点记录。
    pub fn register_peer(
        &mut self,
        partition: &str,
        peer_id: Hex64,
        device_name: String,
        addrs: Vec<String>,
        now_ms: u64,
    ) -> Result<u64, ServerError> {
        self.sweep(now_ms);
        if device_name.is_empty()
            || device_name.len() > MAX_DEVICE_NAME_BYTES
            || device_name.chars().any(char::is_control)
        {
            return Err(ServerError::protocol(
                ErrorCode::ProtocolViolation,
                "invalid_device_name",
            ));
        }
        if addrs.len() > MAX_ADDRS_PER_PEER {
            return Err(ServerError::protocol(
                ErrorCode::ProtocolViolation,
                "too_many_addrs",
            ));
        }
        for raw in &addrs {
            let parsed: SocketAddr = raw.parse().map_err(|_| {
                ServerError::protocol(ErrorCode::ProtocolViolation, "invalid_candidate_addr")
            })?;
            if parsed.port() == 0
                || (self.require_lan_or_loopback && !is_lan_or_loopback(parsed.ip()))
            {
                return Err(ServerError::protocol(
                    ErrorCode::NoReachablePath,
                    "candidate_addr_out_of_scope",
                ));
            }
        }
        if !self.partitions.contains_key(partition) && self.partitions.len() >= self.max_partitions
        {
            return Err(ServerError::protocol(
                ErrorCode::TicketRejected,
                "partition_quota_exhausted",
            ));
        }
        let table = self.partitions.entry(partition.to_owned()).or_default();
        if !table.contains_key(&peer_id) && table.len() >= self.max_peers_per_partition {
            return Err(ServerError::protocol(
                ErrorCode::TicketRejected,
                "partition_peer_quota_exhausted",
            ));
        }
        table.insert(
            peer_id,
            PeerEntry {
                peer_id,
                device_name,
                addrs,
                expires_at_ms: now_ms.saturating_add(self.ttl_ms),
            },
        );
        Ok(self.ttl_ms)
    }

    /// 列出指定分区内全部未过期节点（严禁跨分区返回）。
    pub fn list_peers(&mut self, partition: &str, now_ms: u64) -> Vec<PeerEntry> {
        self.sweep(now_ms);
        self.partitions
            .get(partition)
            .map(|table| table.values().cloned().collect())
            .unwrap_or_default()
    }

    /// 校验发起方与目标方均在**同一分区**内且未过期。
    pub fn verify_pair_in_partition(
        &mut self,
        partition: &str,
        caller: Hex64,
        target: Hex64,
        now_ms: u64,
    ) -> Result<(), ServerError> {
        self.sweep(now_ms);
        if caller == target {
            return Err(ServerError::protocol(
                ErrorCode::ProtocolViolation,
                "relay_target_same_as_caller",
            ));
        }
        let table = self.partitions.get(partition).ok_or_else(|| {
            ServerError::protocol(ErrorCode::PermissionDenied, "caller_not_registered")
        })?;
        if !table.contains_key(&caller) {
            return Err(ServerError::protocol(
                ErrorCode::PermissionDenied,
                "caller_not_registered",
            ));
        }
        if !table.contains_key(&target) {
            // 不泄漏目标节点是否存在于其他分区。
            return Err(ServerError::protocol(
                ErrorCode::NoReachablePath,
                "target_peer_not_found",
            ));
        }
        Ok(())
    }

    /// 仅由目录 Actor 在 verify_pair_in_partition 成功且签出票据后调用。
    pub(crate) fn enqueue(&mut self, partition: &str, target: Hex64, pending: PendingInvite) {
        let inbox = self
            .inboxes
            .entry((partition.to_owned(), target))
            .or_default();
        // 保持 IssueRelay 的兼容响应。满时由新邀请替换最早的一条。
        if inbox.len() == 8 {
            inbox.remove(0);
        }
        inbox.push(pending);
    }

    pub(crate) fn take_invites(
        &mut self,
        partition: &str,
        peer: Hex64,
        now_ms: u64,
    ) -> Vec<PendingInvite> {
        self.sweep(now_ms);
        self.inboxes
            .remove(&(partition.to_owned(), peer))
            .unwrap_or_default()
    }

    /// 主动注销指定分区内的节点。
    pub fn unregister_peer(&mut self, partition: &str, peer_id: Hex64) {
        if let Some(table) = self.partitions.get_mut(partition) {
            table.remove(&peer_id);
            self.inboxes.retain(|(name, target), entries| {
                if name != partition {
                    return true;
                }
                entries.retain(|item| item.peer_id != peer_id);
                *target != peer_id && !entries.is_empty()
            });
            if table.is_empty() {
                self.partitions.remove(partition);
            }
        }
    }

    /// 清理过期节点、空分区与长期空闲的限流桶。
    pub fn sweep(&mut self, now_ms: u64) {
        self.partitions.retain(|_, table| {
            table.retain(|_, entry| entry.expires_at_ms > now_ms);
            !table.is_empty()
        });
        self.inboxes.retain(|(name, target), entries| {
            let Some(peers) = self.partitions.get(name) else {
                return false;
            };
            entries.retain(|item| {
                item.invite.ticket.expires_at_ms > now_ms && peers.contains_key(&item.peer_id)
            });
            peers.contains_key(target) && !entries.is_empty()
        });
        let rate_idle_ms = self.ttl_ms.max(60_000);
        self.peer_rates
            .retain(|_, bucket| now_ms.saturating_sub(bucket.last_ms) < rate_idle_ms);
        self.partition_rates
            .retain(|_, bucket| now_ms.saturating_sub(bucket.last_ms) < rate_idle_ms);
        self.seen_pops.retain(|_, expires_at| *expires_at >= now_ms);
    }
}
