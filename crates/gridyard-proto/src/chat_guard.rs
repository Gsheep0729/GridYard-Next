// SPDX-License-Identifier: MIT OR Apache-2.0
//! `DEC-016` 端点侧聊天中继守卫（规格 01 §12）：α/β 禁止经中继路径聊天。
//!
//! 三处守卫（全部返回 `ChatRelayForbidden`）：
//! 1. **发送端**：本地判定连接为中继路径时拒开 `Chat` 流（保留草稿、禁自动重试）；
//! 2. **接收端**：中继路径连接上收到 `Kind=0x03 Chat` 流头 → 拒绝并重置该流（计 `rejected_relay_chat`）；
//! 3. **帧级**：中继路径连接上出现任何 `ChatMsg`/`ChatAck` → 丢弃并计 `rejected_relay_chat`，
//!    `delivered_chat_bytes` 恒为 `0`。
//!
//! 路径判定：本端连通引擎给出的层级与 `SessionOpen.path_tier` 任一为中继即按中继处理。
//! 策略默认 `Forbid`，仅双方均为 `Allow` 时生效为 `Allow`；α/β 恒发 `Forbid`。

use crate::control::{ChatRelayPolicy, PathClass};
use crate::error::ProtoError;
use crate::msg_type::MsgType;
use crate::stream_header::StreamKind;

/// 连接级 `DEC-016` 守卫与计数器。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayChatGuard {
    policy: ChatRelayPolicy,
    path: PathClass,
    rejected_relay_chat: u64,
    delivered_chat_count: u64,
    delivered_chat_bytes: u64,
}

impl RelayChatGuard {
    /// 以**生效**策略与路径分类构造。
    pub const fn new(policy: ChatRelayPolicy, path: PathClass) -> Self {
        Self {
            policy,
            path,
            rejected_relay_chat: 0,
            delivered_chat_count: 0,
            delivered_chat_bytes: 0,
        }
    }

    /// 生效策略：仅双方均为 `Allow` 时为 `Allow`，否则 `Forbid`。
    pub const fn effective_policy(
        local: ChatRelayPolicy,
        peer: ChatRelayPolicy,
    ) -> ChatRelayPolicy {
        ChatRelayPolicy::effective(local, peer)
    }

    /// 路径分类。
    pub const fn path(&self) -> PathClass {
        self.path
    }

    /// 生效策略。
    pub const fn policy(&self) -> ChatRelayPolicy {
        self.policy
    }

    /// 聊天流是否被放行：直连恒放行；中继仅当生效策略为 `Allow`。
    pub const fn chat_allowed(&self) -> bool {
        match self.path {
            PathClass::Direct => true,
            PathClass::Relay => matches!(self.policy, ChatRelayPolicy::Allow),
        }
    }

    /// 守卫 1（发送端）：中继路径且策略 `Forbid` 时拒开 `Chat` 流。
    pub fn check_open_chat_stream(&self) -> Result<(), ProtoError> {
        if self.chat_allowed() {
            Ok(())
        } else {
            Err(ProtoError::ChatRelayForbidden)
        }
    }

    /// 守卫 2（接收端）：收到流头；中继路径上的 `Chat` 流头 → 拒绝并计数。
    pub fn check_stream_header(&mut self, kind: StreamKind) -> Result<(), ProtoError> {
        if kind == StreamKind::Chat && !self.chat_allowed() {
            self.rejected_relay_chat += 1;
            return Err(ProtoError::ChatRelayForbidden);
        }
        Ok(())
    }

    /// 守卫 3（帧级）：`ChatMsg`/`ChatAck` 在中继路径且策略 `Forbid` → 丢弃并计数；否则记为已送达。
    ///
    /// `payload_len` 为载荷字节数（未知时传 `None`，仅计条数）。
    pub fn check_frame(
        &mut self,
        msg_type: MsgType,
        payload_len: Option<usize>,
    ) -> Result<(), ProtoError> {
        if !msg_type.is_chat() {
            return Ok(());
        }
        if self.chat_allowed() {
            self.delivered_chat_count += 1;
            self.delivered_chat_bytes +=
                u64::try_from(payload_len.unwrap_or(0)).unwrap_or(u64::MAX);
            return Ok(());
        }
        self.rejected_relay_chat += 1;
        Err(ProtoError::ChatRelayForbidden)
    }

    /// 被拒绝的中继聊天事件数（守卫 2 与 3；本地拒开不计）。
    pub const fn rejected_relay_chat(&self) -> u64 {
        self.rejected_relay_chat
    }

    /// 已送达聊天条数。
    pub const fn delivered_chat_count(&self) -> u64 {
        self.delivered_chat_count
    }

    /// 已送达聊天字节数（中继禁止路径恒为 `0`）。
    pub const fn delivered_chat_bytes(&self) -> u64 {
        self.delivered_chat_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOW: ChatRelayPolicy = ChatRelayPolicy::Allow;
    const FORBID: ChatRelayPolicy = ChatRelayPolicy::Forbid;

    #[test]
    fn effective_policy_only_when_both_allow() {
        assert_eq!(ChatRelayPolicy::default(), FORBID);
        assert_eq!(RelayChatGuard::effective_policy(FORBID, ALLOW), FORBID);
        assert_eq!(RelayChatGuard::effective_policy(ALLOW, FORBID), FORBID);
        assert_eq!(RelayChatGuard::effective_policy(ALLOW, ALLOW), ALLOW);
    }

    #[test]
    fn three_guards_on_relay_path_forbid() {
        let mut g = RelayChatGuard::new(FORBID, PathClass::Relay);
        assert_eq!(
            g.check_open_chat_stream().unwrap_err(),
            ProtoError::ChatRelayForbidden
        );
        assert_eq!(g.rejected_relay_chat(), 0);
        assert_eq!(
            g.check_stream_header(StreamKind::Chat).unwrap_err(),
            ProtoError::ChatRelayForbidden
        );
        assert_eq!(g.check_stream_header(StreamKind::Control), Ok(()));
        assert_eq!(
            g.check_frame(MsgType::ChatMsg, Some(10)).unwrap_err(),
            ProtoError::ChatRelayForbidden
        );
        assert_eq!(
            g.check_frame(MsgType::ChatAck, None).unwrap_err(),
            ProtoError::ChatRelayForbidden
        );
        assert_eq!(g.check_frame(MsgType::Cancel, Some(10)), Ok(()));
        assert_eq!(g.rejected_relay_chat(), 3);
        assert_eq!(g.delivered_chat_bytes(), 0);
        assert_eq!(g.delivered_chat_count(), 0);
    }

    #[test]
    fn direct_path_and_allow_policy() {
        let mut g = RelayChatGuard::new(FORBID, PathClass::Direct);
        assert_eq!(g.check_open_chat_stream(), Ok(()));
        assert_eq!(g.check_stream_header(StreamKind::Chat), Ok(()));
        assert_eq!(g.check_frame(MsgType::ChatMsg, Some(10)), Ok(()));
        assert_eq!(g.delivered_chat_bytes(), 10);
        let mut g = RelayChatGuard::new(ALLOW, PathClass::Relay);
        assert!(g.chat_allowed());
        assert_eq!(g.check_frame(MsgType::ChatMsg, Some(5)), Ok(()));
        assert_eq!(g.delivered_chat_count(), 1);
        assert_eq!(g.rejected_relay_chat(), 0);
    }
}
