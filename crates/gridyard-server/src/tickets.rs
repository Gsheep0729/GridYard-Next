// SPDX-License-Identifier: MIT OR Apache-2.0
//! 双角色一次性 HMAC-SHA256 票据存储（与 `gridyard-net/src/relay.rs` 字节级兼容）。
//!
//! - 每次启动由 CSPRNG（`ring::rand::SystemRandom`）生成 32 字节内存 HMAC 密钥；
//!   密钥绝不落盘、绝不记录日志、绝不分发出进程。
//! - 校验与消耗在单写者 Actor 内同步完成（无 `.await` 竞态窗口）。
//! - 待配对超时或作废时，同一 `session_id` 的剩余票据置为已消耗墓碑并保留至 TTL，
//!   防止孤立的另一条腿被重放。

use std::collections::{HashMap, HashSet};

use gridyard_proto::control::{RelayInvite, RelayJoin, RelayRole, RelayTicket};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use ring::hmac;
use ring::rand::{SecureRandom, SystemRandom};

use crate::error::ServerError;

/// 与 `gridyard-net/src/relay.rs` 完全一致的域分离前缀。
const MAC_DOMAIN: &[u8] = b"GridYard/RelayTicket/v1\0";

/// 构造 `HMAC-SHA256` 规范输入串（与 `gridyard-net` 字节级对齐）。
///
/// 格式：`b"GridYard/RelayTicket/v1\0" || session_id(16) || ticket_id(16) || role(1) || expires_at_ms(8 BE)`。
pub fn mac_input(ticket: &RelayTicket) -> Result<Vec<u8>, ServerError> {
    let ticket_id = SessionId::from_hex(&ticket.ticket_id).ok_or_else(|| {
        ServerError::protocol(ErrorCode::TicketMalformed, "relay_ticket_id_format")
    })?;
    if ticket.session_id == SessionId::default() || ticket.expires_at_ms == 0 {
        return Err(ServerError::protocol(
            ErrorCode::TicketMalformed,
            "relay_ticket_shape",
        ));
    }
    let mut bytes = Vec::with_capacity(MAC_DOMAIN.len() + 41);
    bytes.extend_from_slice(MAC_DOMAIN);
    bytes.extend_from_slice(ticket.session_id.as_bytes());
    bytes.extend_from_slice(ticket_id.as_bytes());
    bytes.push(match ticket.role {
        RelayRole::Sender => 1,
        RelayRole::Receiver => 2,
    });
    bytes.extend_from_slice(&ticket.expires_at_ms.to_be_bytes());
    Ok(bytes)
}

#[derive(Debug)]
struct IssuedTicket {
    ticket: RelayTicket,
    consumed: bool,
}

/// 单写者内存票据状态机。
pub struct TicketStore {
    key: hmac::Key,
    rng: SystemRandom,
    ttl_ms: u64,
    max_pairs: usize,
    max_issued_tickets: usize,
    issued: HashMap<String, IssuedTicket>,
    slots: HashSet<SessionId>,
}

impl TicketStore {
    /// 以 CSPRNG 内存密钥初始化票据存储。
    pub fn new(
        ttl_ms: u64,
        max_pairs: usize,
        max_issued_tickets: usize,
    ) -> Result<Self, ServerError> {
        let rng = SystemRandom::new();
        let mut raw_key = [0u8; 32];
        rng.fill(&mut raw_key)
            .map_err(|_| ServerError::Io(std::io::Error::other("relay_rng_failed")))?;
        Ok(Self {
            key: hmac::Key::new(hmac::HMAC_SHA256, &raw_key),
            rng,
            ttl_ms,
            max_pairs,
            max_issued_tickets,
            issued: HashMap::new(),
            slots: HashSet::new(),
        })
    }

    /// 当前内存中保留的票据与墓碑条目数。
    pub fn issued_count(&self) -> usize {
        self.issued.len()
    }

    /// 生成随机 `16 B` 小写 hex 会话/票据 ID。
    pub fn random_session_id(&self) -> Result<SessionId, ServerError> {
        let mut buf = [0u8; 16];
        self.rng
            .fill(&mut buf)
            .map_err(|_| ServerError::Io(std::io::Error::other("relay_rng_failed")))?;
        if buf.iter().all(|&b| b == 0) {
            buf[0] = 1;
        }
        Ok(SessionId::from_bytes(buf))
    }

    /// 原子签发双角色一次性中继邀请对 `(sender, receiver)`。
    pub fn issue_pair(
        &mut self,
        session_id: SessionId,
        relay_addr: &str,
        now_ms: u64,
    ) -> Result<(RelayInvite, RelayInvite), ServerError> {
        if session_id == SessionId::default() {
            return Err(ServerError::protocol(
                ErrorCode::TicketMalformed,
                "relay_pairing_id_zero",
            ));
        }
        if self.slots.contains(&session_id)
            || self
                .issued
                .values()
                .any(|item| item.ticket.session_id == session_id)
        {
            return Err(ServerError::protocol(
                ErrorCode::TicketReplayed,
                "relay_pairing_already_issued",
            ));
        }
        if self.issued.len().saturating_add(2) > self.max_issued_tickets
            || self.slots.len() >= self.max_pairs
        {
            return Err(ServerError::protocol(
                ErrorCode::TicketRejected,
                "relay_capacity",
            ));
        }
        let sender = self.make_invite(session_id, RelayRole::Sender, relay_addr, now_ms)?;
        let receiver = self.make_invite(session_id, RelayRole::Receiver, relay_addr, now_ms)?;
        if sender.ticket.ticket_id == receiver.ticket.ticket_id {
            return Err(ServerError::Io(std::io::Error::other(
                "relay_rng_collision",
            )));
        }
        for invite in [&sender, &receiver] {
            self.issued.insert(
                invite.ticket.ticket_id.clone(),
                IssuedTicket {
                    ticket: invite.ticket.clone(),
                    consumed: false,
                },
            );
        }
        self.slots.insert(session_id);
        Ok((sender, receiver))
    }

    fn make_invite(
        &self,
        session_id: SessionId,
        role: RelayRole,
        relay_addr: &str,
        now_ms: u64,
    ) -> Result<RelayInvite, ServerError> {
        let mut id_bytes = [0u8; 16];
        self.rng
            .fill(&mut id_bytes)
            .map_err(|_| ServerError::Io(std::io::Error::other("relay_rng_failed")))?;
        let mut ticket = RelayTicket {
            session_id,
            ticket_id: SessionId::from_bytes(id_bytes).to_hex_string(),
            role,
            expires_at_ms: now_ms.saturating_add(self.ttl_ms),
            mac_hex: Hex64::default(),
        };
        let input = mac_input(&ticket)?;
        let tag = hmac::sign(&self.key, &input);
        let mac: [u8; 32] = tag
            .as_ref()
            .try_into()
            .map_err(|_| ServerError::Io(std::io::Error::other("relay_mac_length")))?;
        ticket.mac_hex = Hex64::from_bytes(mac);
        Ok(RelayInvite {
            relay_addr: relay_addr.to_owned(),
            ticket,
        })
    }

    /// 校验并原子消耗一次 `RelayJoin` 票据。
    ///
    /// 若返回 `Ok(())`，该票据已不可逆标记为已消耗。
    pub fn consume_join(
        &mut self,
        join: &RelayJoin,
        pending_role: Option<RelayRole>,
        is_active: bool,
        now_ms: u64,
    ) -> Result<(), ServerError> {
        let input = mac_input(&join.ticket)?;
        hmac::verify(&self.key, &input, join.ticket.mac_hex.as_bytes())
            .map_err(|_| ServerError::protocol(ErrorCode::TicketInvalid, "relay_ticket_mac"))?;
        if join.ticket.role != join.claimed_role {
            return Err(ServerError::protocol(
                ErrorCode::TicketRoleMismatch,
                "relay_ticket_role",
            ));
        }
        if join.ticket.expires_at_ms <= now_ms {
            return Err(ServerError::protocol(
                ErrorCode::TicketExpired,
                "relay_ticket_expired",
            ));
        }
        let issued = self.issued.get_mut(&join.ticket.ticket_id).ok_or_else(|| {
            ServerError::protocol(ErrorCode::TicketInvalid, "relay_ticket_not_issued")
        })?;
        if issued.ticket != join.ticket {
            return Err(ServerError::protocol(
                ErrorCode::TicketInvalid,
                "relay_ticket_binding",
            ));
        }
        if issued.consumed {
            return Err(ServerError::protocol(
                ErrorCode::TicketReplayed,
                "relay_ticket_consumed",
            ));
        }
        if is_active || pending_role == Some(join.claimed_role) {
            return Err(ServerError::protocol(
                ErrorCode::TicketRoleMismatch,
                "relay_duplicate_role",
            ));
        }
        issued.consumed = true;
        Ok(())
    }

    /// 待配对超时或中止时作废整对票据（保留墓碑至 TTL，但立即归还配对槽）。
    pub fn tombstone_session(&mut self, session_id: SessionId) {
        self.slots.remove(&session_id);
        for item in self
            .issued
            .values_mut()
            .filter(|item| item.ticket.session_id == session_id)
        {
            item.consumed = true;
        }
    }

    /// 活跃中继对结束后归还配对槽。
    pub fn release_slot(&mut self, session_id: SessionId) {
        self.slots.remove(&session_id);
    }

    /// 清理已过期票据与孤立配对槽（保留尚未过期的已消耗墓碑防重放）。
    pub fn sweep(
        &mut self,
        now_ms: u64,
        pending_ids: &HashSet<SessionId>,
        active_ids: &HashSet<SessionId>,
    ) {
        self.issued
            .retain(|_, item| item.ticket.expires_at_ms > now_ms);
        let live_sessions: HashSet<SessionId> = self
            .issued
            .values()
            .filter(|item| !item.consumed)
            .map(|item| item.ticket.session_id)
            .collect();
        self.slots.retain(|sid| {
            live_sessions.contains(sid) || pending_ids.contains(sid) || active_ids.contains(sid)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sid(byte: u8) -> SessionId {
        SessionId::from_bytes([byte; 16])
    }

    #[test]
    fn duplicate_same_role_and_tombstone_are_rejected() {
        let mut store = TicketStore::new(10_000, 2, 16).unwrap();
        let (sender, receiver) = store.issue_pair(sid(7), "127.0.0.1:443", 1_000).unwrap();

        // First leg consumes sender.
        store
            .consume_join(
                &RelayJoin {
                    ticket: sender.ticket.clone(),
                    claimed_role: RelayRole::Sender,
                },
                None,
                false,
                1_001,
            )
            .unwrap();

        // Replaying sender is rejected with TicketReplayed.
        let err = store
            .consume_join(
                &RelayJoin {
                    ticket: sender.ticket.clone(),
                    claimed_role: RelayRole::Sender,
                },
                Some(RelayRole::Sender),
                false,
                1_002,
            )
            .unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::TicketReplayed);

        // Manually test duplicate same role with an unconsumed ticket for same session.
        let mut dup_ticket = receiver.ticket.clone();
        dup_ticket.role = RelayRole::Sender;
        dup_ticket.ticket_id = SessionId::from_bytes([0x42; 16]).to_hex_string();
        let input = mac_input(&dup_ticket).unwrap();
        let tag = hmac::sign(&store.key, &input);
        let mac: [u8; 32] = tag.as_ref().try_into().unwrap();
        dup_ticket.mac_hex = Hex64::from_bytes(mac);
        store.issued.insert(
            dup_ticket.ticket_id.clone(),
            IssuedTicket {
                ticket: dup_ticket.clone(),
                consumed: false,
            },
        );
        let err = store
            .consume_join(
                &RelayJoin {
                    ticket: dup_ticket,
                    claimed_role: RelayRole::Sender,
                },
                Some(RelayRole::Sender),
                false,
                1_003,
            )
            .unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::TicketRoleMismatch);

        // Tombstoning invalidates the remaining sibling receiver ticket until TTL.
        store.tombstone_session(sid(7));
        let err = store
            .consume_join(
                &RelayJoin {
                    ticket: receiver.ticket,
                    claimed_role: RelayRole::Receiver,
                },
                None,
                false,
                1_004,
            )
            .unwrap_err();
        assert_eq!(err.error_code(), ErrorCode::TicketReplayed);
    }

    #[test]
    fn mac_input_matches_gridyard_net_layout() {
        let ticket = RelayTicket {
            session_id: SessionId::from_bytes([0x11; 16]),
            ticket_id: SessionId::from_bytes([0x22; 16]).to_hex_string(),
            role: RelayRole::Receiver,
            expires_at_ms: 0x0102_0304_0506_0708,
            mac_hex: Hex64::default(),
        };
        let bytes = mac_input(&ticket).unwrap();
        assert_eq!(&bytes[..24], b"GridYard/RelayTicket/v1\0");
        assert_eq!(&bytes[24..40], &[0x11; 16]);
        assert_eq!(&bytes[40..56], &[0x22; 16]);
        assert_eq!(bytes[56], 2);
        assert_eq!(&bytes[57..65], &0x0102_0304_0506_0708u64.to_be_bytes());
        assert_eq!(bytes.len(), 65);
    }
}
