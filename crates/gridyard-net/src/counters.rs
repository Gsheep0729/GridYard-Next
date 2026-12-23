// SPDX-License-Identifier: MIT OR Apache-2.0
//! 连接与中继宿主的原子计数（生产构建只写不读；读取快照仅在 `audit` 护栏之后暴露）。

use std::sync::atomic::{AtomicBool, AtomicU64};

/// 每条连接的计数单元（无锁；关闭后保留以供审计断言）。
#[allow(
    dead_code,
    reason = "fields are exposed to cfg(test)/audit-guard snapshot code"
)]
pub(crate) struct LinkCounterCell {
    /// `peer:<前 8 位 hex>`。
    pub peer: String,
    /// 路径层级。
    pub tier: gridyard_proto::control::LinkTier,
    /// 连接是否已关闭。
    pub closed: AtomicBool,
    /// `TrustedMatch` 前丢弃的业务帧 / 流头数。
    pub dropped_untrusted: AtomicU64,
    /// 已放行的业务帧数（`TrustedMatch` 后进入路由的帧）。
    pub business_delivered: AtomicU64,
    /// `DEC-016` 守卫 2/3 拒绝数。
    pub rejected_relay_chat: AtomicU64,
    /// 已送达聊天字节数（中继禁止路径恒为 `0`）。
    pub delivered_chat_bytes: AtomicU64,
    /// 已送达聊天条数。
    pub delivered_chat_count: AtomicU64,
    /// `StaleGeneration` 静默丢弃数。
    pub dropped_stale: AtomicU64,
    /// `TerminalSession` 静默丢弃数。
    pub dropped_terminal: AtomicU64,
    /// 复活次数（恒为 `0`：没有任何把终态会话变回非终态的路径）。
    pub revived_sessions: AtomicU64,
    /// `NonMonotonicGeneration` 拒开数。
    pub rejected_non_monotonic_opens: AtomicU64,
    /// `Hello.pubkey ≠ TLS RPK` 检出数。
    pub hello_pubkey_mismatch: AtomicU64,
}

impl LinkCounterCell {
    /// 新建全零计数。
    pub(crate) fn new(peer: String, tier: gridyard_proto::control::LinkTier) -> Self {
        Self {
            peer,
            tier,
            closed: AtomicBool::new(false),
            dropped_untrusted: AtomicU64::new(0),
            business_delivered: AtomicU64::new(0),
            rejected_relay_chat: AtomicU64::new(0),
            delivered_chat_bytes: AtomicU64::new(0),
            delivered_chat_count: AtomicU64::new(0),
            dropped_stale: AtomicU64::new(0),
            dropped_terminal: AtomicU64::new(0),
            revived_sessions: AtomicU64::new(0),
            rejected_non_monotonic_opens: AtomicU64::new(0),
            hello_pubkey_mismatch: AtomicU64::new(0),
        }
    }

    /// 原子 `+1`。
    pub(crate) fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// 标记连接已关闭。
    pub(crate) fn mark_closed(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// 中继宿主的计数单元。
pub(crate) struct RelayCounterCell {
    /// 已盲转发字节总数。
    pub relayed: AtomicU64,
    /// `TicketMalformed` 拒绝数。
    pub malformed: AtomicU64,
    /// `TicketInvalid` 拒绝数。
    pub invalid: AtomicU64,
    /// `TicketRoleMismatch` 拒绝数。
    pub role_mismatch: AtomicU64,
    /// `TicketExpired` 拒绝数。
    pub expired: AtomicU64,
    /// `TicketReplayed` 拒绝数。
    pub replayed: AtomicU64,
    /// 配额拒绝数（连接对上限 / 宿主关闭）。
    pub capacity: AtomicU64,
    /// 建成的连接对总数。
    pub pairs: AtomicU64,
    /// 票据签发数（张）。
    pub issued: AtomicU64,
    /// 当前活跃套接字数。
    pub live_sockets: AtomicU64,
}

impl RelayCounterCell {
    /// 新建全零计数。
    pub(crate) fn new() -> Self {
        Self {
            relayed: AtomicU64::new(0),
            malformed: AtomicU64::new(0),
            invalid: AtomicU64::new(0),
            role_mismatch: AtomicU64::new(0),
            expired: AtomicU64::new(0),
            replayed: AtomicU64::new(0),
            capacity: AtomicU64::new(0),
            pairs: AtomicU64::new(0),
            issued: AtomicU64::new(0),
            live_sockets: AtomicU64::new(0),
        }
    }
}
