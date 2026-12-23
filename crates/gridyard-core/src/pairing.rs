// SPDX-License-Identifier: MIT OR Apache-2.0
//! 6 位 `SAS` 配对闸门（`02` §3.3，`DEC-019`）——纯逻辑，无 I/O。
//!
//! - **派生**：`SAS = derive_sas(TLS Exporter, pk_local, pk_peer)`（[`gridyard_proto::sas`]），两端各自
//!   屏幕显示；主动中间人下两段独立 `TLS` 会话的 `Exporter` 不同，两端看到的 `SAS` 必不相同。
//! - **单次失败即断会话**：任一端判定不一致 → 回 `PairRsp(accepted = false, SasMismatch)` 并**立即断开**
//!   该配对会话与连接，本机失败计数 `+1`。
//! - **连续错 3 次冷却锁定**：计数达 [`PAIRING_MAX_FAILURES`] → `PairingCooldownLocked`，冷却
//!   [`PAIRING_COOLDOWN_MS`]（单调时钟），期间拒绝一切配对请求；计数域为**本机全局**（跨对端），防更换
//!   身份绕过；任一成功配对将计数清零。
//! - **未受信零投递**：闸门只产出「显示 / 等待 / 回帧 / 断开 / 写信任」动作，写 `trust_pins.json` 与断连
//!   由组合根执行；通过并写入 `Trusted` 前，该对端的一切业务帧仍被传输层闸门丢弃。

use std::fmt;

use gridyard_proto::control::PairMethod;
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::Hex64;
use gridyard_proto::sas::{PAIRING_COOLDOWN_MS, PAIRING_MAX_FAILURES, SasDerivation, derive_sas};

/// 配对等待用户确认的超时（超时即作废，不计失败）。
pub const PAIRING_WAIT_TIMEOUT_MS: u64 = 120_000;

/// 配对角色：发起方发 `PairReq`，应答方回 `PairRsp`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingRole {
    /// 发起方。
    Initiator,
    /// 应答方。
    Responder,
}

/// 闸门产出的动作，由组合根逐一执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingAction {
    /// 在本机屏幕显示比对值（6 位 `SAS` 或完整 64-hex 指纹）。
    ShowCode {
        /// 比对值。
        code: String,
    },
    /// 本机已确认一致，等待对端 `PairRsp`。
    AwaitPeer,
    /// 回 `PairRsp{accepted: false}` 并立即断开配对会话与连接。
    RejectAndDisconnect {
        /// 规范错误码（不支持的方法无错误码）。
        code: Option<ErrorCode>,
        /// 脱敏原因。
        reason: Option<String>,
    },
    /// 立即断开配对会话与连接（对端已判定不一致，不再回帧）。
    Disconnect {
        /// 规范错误码。
        code: ErrorCode,
    },
    /// 两端均确认：写入 `trust_pins.json` 为 `Trusted`，尚未回复本地确认时先回正向应答。
    TrustPeer {
        /// 是否需要向对端回 `PairRsp{accepted: true}`（应答方）。
        reply_accepted: bool,
    },
    /// 连续失败达上限：进入冷却锁定。
    CooldownLocked {
        /// 剩余冷却毫秒。
        remaining_ms: u64,
    },
}

/// 配对闸门错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingError {
    /// 冷却锁定中（`PairingCooldownLocked`）。
    CooldownLocked {
        /// 剩余冷却毫秒。
        remaining_ms: u64,
    },
    /// 已有一个配对会话在进行。
    AlreadyPairing {
        /// 进行中的对端。
        peer_id: Hex64,
    },
    /// 没有进行中的配对会话。
    NoActivePairing,
    /// 事件属于另一个对端。
    WrongPeer {
        /// 期望的对端。
        expected: Hex64,
    },
    /// 配对等待超时，会话已作废。
    TimedOut,
}

impl PairingError {
    /// 对应的规范错误码（超时与无会话属内部编排错误，映射为 `ProtocolViolation`）。
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self {
            Self::CooldownLocked { .. } => ErrorCode::PairingCooldownLocked,
            Self::AlreadyPairing { .. } | Self::NoActivePairing | Self::WrongPeer { .. } => {
                ErrorCode::ProtocolViolation
            }
            Self::TimedOut => ErrorCode::SasMismatch,
        }
    }
}

impl fmt::Display for PairingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CooldownLocked { remaining_ms } => {
                write!(f, "PairingCooldownLocked: retry in {remaining_ms} ms")
            }
            Self::AlreadyPairing { .. } => f.write_str("a pairing session is already in progress"),
            Self::NoActivePairing => f.write_str("no pairing session in progress"),
            Self::WrongPeer { .. } => f.write_str("pairing event belongs to another peer"),
            Self::TimedOut => f.write_str("pairing wait timed out"),
        }
    }
}

impl std::error::Error for PairingError {}

/// `SAS` 派生输入：两端原始公钥与本连接的 `TLS Exporter`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SasInput<'a> {
    /// 本机原始 `Ed25519` 公钥。
    pub local_pubkey: &'a Hex64,
    /// 对端原始 `Ed25519` 公钥（来自 `TLS RPK`，非对端自称）。
    pub peer_pubkey: &'a Hex64,
    /// 本连接的 `TLS 1.3 Exporter`（会话秘密，不得记入日志）。
    pub exporter: &'a [u8; 32],
}

/// 进行中的配对会话。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActivePairing {
    peer_id: Hex64,
    role: PairingRole,
    method: PairMethod,
    code: String,
    started_at_ms: u64,
    local_confirmed: bool,
    peer_accepted: bool,
}

/// `SAS` 配对闸门（本机全局单例语义：同一时刻至多一个配对会话，失败计数跨对端共享）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PairingGate {
    failures: u32,
    cooldown_until_ms: Option<u64>,
    active: Option<ActivePairing>,
}

impl PairingGate {
    /// 新建闸门（无失败、无冷却、无会话）。
    #[must_use]
    pub const fn new() -> Self {
        Self {
            failures: 0,
            cooldown_until_ms: None,
            active: None,
        }
    }

    /// 不支持的配对方法一律 `accepted = false`（`02` §3.3：`Spake2Pake` 一期拒绝）。
    #[must_use]
    pub fn reject_unsupported_method(method: PairMethod) -> Option<PairingAction> {
        match method {
            PairMethod::Sas6 | PairMethod::Fingerprint => None,
            PairMethod::Spake2Pake => Some(PairingAction::RejectAndDisconnect {
                code: None,
                reason: Some("pairing method not supported in this build".to_owned()),
            }),
        }
    }

    /// 开始一次配对会话：派生并返回要显示的比对值。
    ///
    /// 冷却锁定期间或已有会话进行时拒绝（`PairingCooldownLocked` / `ProtocolViolation`）。
    pub fn begin(
        &mut self,
        peer_id: Hex64,
        input: &SasInput<'_>,
        method: PairMethod,
        role: PairingRole,
        now_ms: u64,
    ) -> Result<PairingAction, PairingError> {
        if let Some(remaining_ms) = self.cooldown_remaining_ms(now_ms) {
            return Err(PairingError::CooldownLocked { remaining_ms });
        }
        if let Some(active) = &self.active {
            return Err(PairingError::AlreadyPairing {
                peer_id: active.peer_id,
            });
        }
        let derivation: SasDerivation = derive_sas(
            input.exporter,
            &input.local_pubkey.to_bytes(),
            &input.peer_pubkey.to_bytes(),
        );
        let code = match method {
            PairMethod::Fingerprint => input.peer_pubkey.to_hex_string(),
            PairMethod::Sas6 | PairMethod::Spake2Pake => derivation.sas_text(),
        };
        self.active = Some(ActivePairing {
            peer_id,
            role,
            method,
            code,
            started_at_ms: now_ms,
            local_confirmed: false,
            peer_accepted: false,
        });
        Ok(PairingAction::ShowCode {
            code: self.display_code(),
        })
    }

    /// 本机用户确认比对值一致。
    pub fn confirm_local(&mut self, now_ms: u64) -> Result<PairingAction, PairingError> {
        let active = self.active_or_expire(now_ms)?;
        active.local_confirmed = true;
        Ok(if active.peer_accepted {
            PairingAction::TrustPeer {
                reply_accepted: true,
            }
        } else {
            PairingAction::AwaitPeer
        })
    }

    /// 本机用户判定比对值不一致：回 `SasMismatch` 并立即断开，失败计数 `+1`。
    pub fn report_local_mismatch(&mut self, now_ms: u64) -> Result<PairingAction, PairingError> {
        self.active_or_expire(now_ms)?;
        self.active = None;
        let mut action = PairingAction::RejectAndDisconnect {
            code: Some(ErrorCode::SasMismatch),
            reason: None,
        };
        if let Some(cooldown) = self.record_failure(now_ms) {
            action = cooldown;
        }
        Ok(action)
    }

    /// 收到对端 `PairRsp`：`accepted = false` 即对端判定不一致（断开并计数）；`accepted = true` 且本机
    /// 已确认 → 配对成功。
    pub fn peer_replied(
        &mut self,
        peer_id: &Hex64,
        accepted: bool,
        now_ms: u64,
    ) -> Result<PairingAction, PairingError> {
        let active = self.active_or_expire(now_ms)?;
        if active.peer_id != *peer_id {
            return Err(PairingError::WrongPeer {
                expected: active.peer_id,
            });
        }
        if !accepted {
            self.active = None;
            if let Some(cooldown) = self.record_failure(now_ms) {
                return Ok(cooldown);
            }
            return Ok(PairingAction::Disconnect {
                code: ErrorCode::SasMismatch,
            });
        }
        active.peer_accepted = true;
        Ok(if active.local_confirmed {
            PairingAction::TrustPeer {
                reply_accepted: false,
            }
        } else {
            PairingAction::AwaitPeer
        })
    }

    /// 配对成功落库后调用：清零失败计数并结束会话。
    pub fn completed(&mut self) {
        self.failures = 0;
        self.active = None;
    }

    /// 作废进行中的会话（断连、吊销、停机），不计失败。
    pub fn cancel(&mut self) {
        self.active = None;
    }

    /// 是否没有进行中的配对会话。
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.active.is_none()
    }

    /// 进行中的对端。
    #[must_use]
    pub const fn active_peer(&self) -> Option<&Hex64> {
        match &self.active {
            Some(active) => Some(&active.peer_id),
            None => None,
        }
    }

    /// 进行中的配对方法。
    #[must_use]
    pub const fn active_method(&self) -> Option<PairMethod> {
        match &self.active {
            Some(active) => Some(active.method),
            None => None,
        }
    }

    pub(crate) fn timeout_remaining_ms(&self, now_ms: u64) -> Option<u64> {
        self.active.as_ref().map(|active| {
            PAIRING_WAIT_TIMEOUT_MS.saturating_sub(now_ms.saturating_sub(active.started_at_ms))
        })
    }

    pub(crate) fn expire_if_due(&mut self, now_ms: u64) -> Option<Hex64> {
        let expired_peer = self.active.as_ref().and_then(|active| {
            (now_ms.saturating_sub(active.started_at_ms) >= PAIRING_WAIT_TIMEOUT_MS)
                .then_some(active.peer_id)
        });
        if expired_peer.is_some() {
            self.active = None;
        }
        expired_peer
    }

    /// 连续失败次数。
    #[must_use]
    pub const fn failures(&self) -> u32 {
        self.failures
    }

    /// 剩余冷却毫秒（未锁定为 `None`）。
    #[must_use]
    pub const fn cooldown_remaining_ms(&self, now_ms: u64) -> Option<u64> {
        match self.cooldown_until_ms {
            Some(until) if now_ms < until => Some(until - now_ms),
            _ => None,
        }
    }

    fn display_code(&self) -> String {
        match &self.active {
            Some(active) => active.code.clone(),
            None => String::new(),
        }
    }

    fn active_or_expire(&mut self, now_ms: u64) -> Result<&mut ActivePairing, PairingError> {
        let expired = match &self.active {
            Some(active) => now_ms.saturating_sub(active.started_at_ms) >= PAIRING_WAIT_TIMEOUT_MS,
            None => false,
        };
        if expired {
            self.active = None;
            return Err(PairingError::TimedOut);
        }
        self.active.as_mut().ok_or(PairingError::NoActivePairing)
    }

    /// 失败计数 `+1`；达到上限即进入冷却并返回 [`PairingAction::CooldownLocked`]。
    fn record_failure(&mut self, now_ms: u64) -> Option<PairingAction> {
        self.failures = self.failures.saturating_add(1);
        if self.failures < PAIRING_MAX_FAILURES {
            return None;
        }
        self.cooldown_until_ms = Some(now_ms.saturating_add(PAIRING_COOLDOWN_MS));
        Some(PairingAction::CooldownLocked {
            remaining_ms: PAIRING_COOLDOWN_MS,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORTER: &[u8; 32] = &[0x11; 32];
    const NOW: u64 = 1_000_000;

    fn key(byte: u8) -> Hex64 {
        Hex64::from_bytes([byte; 32])
    }

    /// 调用点沿用线协议口径：（对端公钥, 本机公钥, Exporter）。
    fn sas_input<'a>(
        peer_key: &'a Hex64,
        local: &'a Hex64,
        exporter: &'a [u8; 32],
    ) -> SasInput<'a> {
        SasInput {
            local_pubkey: local,
            peer_pubkey: peer_key,
            exporter,
        }
    }

    fn peer(byte: u8) -> Hex64 {
        gridyard_proto::control::hello::peer_id_from_pubkey(&[byte; 32])
    }

    fn show(code: &str) -> PairingAction {
        PairingAction::ShowCode {
            code: code.to_owned(),
        }
    }

    #[test]
    fn sas_matches_golden_vector_and_is_symmetric() {
        let (alice, bob) = (peer(0x01), peer(0x02));
        let mut a = PairingGate::new();
        let mut b = PairingGate::new();
        let shown_a = a
            .begin(
                bob,
                &sas_input(&key(0x02), &key(0x01), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Initiator,
                NOW,
            )
            .unwrap();
        let shown_b = b
            .begin(
                alice,
                &sas_input(&key(0x01), &key(0x02), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Responder,
                NOW,
            )
            .unwrap();
        // 02 §3.3 样例向量：exporter = 32×0x11、pk_a = 32×0x01、pk_b = 32×0x02 → SAS = 270005。
        assert_eq!(shown_a, show("270005"));
        assert_eq!(shown_a, shown_b);
        assert_eq!(a.active_peer(), Some(&bob));
        assert_eq!(a.active_method(), Some(PairMethod::Sas6));
        assert!(!a.is_idle());
    }

    #[test]
    fn initiator_waits_for_peer_then_trusts() {
        let bob = peer(0x02);
        let mut a = PairingGate::new();
        a.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Initiator,
            NOW,
        )
        .unwrap();
        assert_eq!(a.confirm_local(NOW + 10).unwrap(), PairingAction::AwaitPeer);
        assert_eq!(
            a.peer_replied(&bob, true, NOW + 20).unwrap(),
            PairingAction::TrustPeer {
                reply_accepted: false
            }
        );
        a.completed();
        assert!(a.is_idle());
        assert_eq!(a.failures(), 0);
    }

    #[test]
    fn responder_requires_peer_acceptance_before_trusting() {
        let alice = peer(0x01);
        let mut b = PairingGate::new();
        b.begin(
            alice,
            &sas_input(&key(0x01), &key(0x02), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        assert_eq!(b.confirm_local(NOW + 5).unwrap(), PairingAction::AwaitPeer);
        assert!(!b.is_idle());
        assert_eq!(
            b.peer_replied(&alice, true, NOW + 6).unwrap(),
            PairingAction::TrustPeer {
                reply_accepted: false
            }
        );
    }

    #[test]
    fn single_mismatch_rejects_and_disconnects_immediately() {
        let bob = peer(0x02);
        let mut a = PairingGate::new();
        a.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        assert_eq!(
            a.report_local_mismatch(NOW + 1).unwrap(),
            PairingAction::RejectAndDisconnect {
                code: Some(ErrorCode::SasMismatch),
                reason: None,
            }
        );
        assert!(a.is_idle());
        assert_eq!(a.failures(), 1);
        assert!(a.confirm_local(NOW + 2).is_err());
    }

    #[test]
    fn peer_reported_mismatch_disconnects_and_counts() {
        let bob = peer(0x02);
        let mut a = PairingGate::new();
        a.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Initiator,
            NOW,
        )
        .unwrap();
        a.confirm_local(NOW + 1).unwrap();
        assert_eq!(
            a.peer_replied(&bob, false, NOW + 2).unwrap(),
            PairingAction::Disconnect {
                code: ErrorCode::SasMismatch
            }
        );
        assert!(a.is_idle());
        assert_eq!(a.failures(), 1);
    }

    #[test]
    fn three_consecutive_failures_lock_for_60_seconds_globally() {
        let (bob, carol) = (peer(0x02), peer(0x03));
        let mut gate = PairingGate::new();
        for round in 0..PAIRING_MAX_FAILURES {
            gate.begin(
                bob,
                &sas_input(&key(0x02), &key(0x01), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Responder,
                NOW,
            )
            .unwrap();
            let action = gate.report_local_mismatch(NOW + 1).unwrap();
            if round + 1 < PAIRING_MAX_FAILURES {
                assert!(
                    matches!(action, PairingAction::RejectAndDisconnect { .. }),
                    "{action:?}"
                );
            } else {
                assert_eq!(
                    action,
                    PairingAction::CooldownLocked {
                        remaining_ms: PAIRING_COOLDOWN_MS
                    }
                );
            }
        }
        // 冷却期间：同一对端与更换身份的对端一律被拒（计数域为本机全局）。
        for other in [bob, carol] {
            assert_eq!(
                gate.begin(
                    other,
                    &sas_input(&key(0x02), &key(0x01), EXPORTER),
                    PairMethod::Sas6,
                    PairingRole::Initiator,
                    NOW + 2
                )
                .unwrap_err(),
                PairingError::CooldownLocked {
                    remaining_ms: PAIRING_COOLDOWN_MS - 1
                }
            );
        }
        assert_eq!(gate.failures(), PAIRING_MAX_FAILURES);
        // 冷却结束后可再次发起；失败计数在成功后清零。
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW + 1 + PAIRING_COOLDOWN_MS,
        )
        .unwrap();
        gate.confirm_local(NOW + 2 + PAIRING_COOLDOWN_MS).unwrap();
        gate.completed();
        assert_eq!(gate.failures(), 0);
        assert!(
            gate.cooldown_remaining_ms(NOW + 1 + PAIRING_COOLDOWN_MS)
                .is_none()
        );
    }

    #[test]
    fn success_resets_failure_counter() {
        let bob = peer(0x02);
        let mut gate = PairingGate::new();
        for _ in 0..PAIRING_MAX_FAILURES - 1 {
            gate.begin(
                bob,
                &sas_input(&key(0x02), &key(0x01), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Responder,
                NOW,
            )
            .unwrap();
            gate.report_local_mismatch(NOW + 1).unwrap();
        }
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        gate.confirm_local(NOW + 1).unwrap();
        gate.completed();
        // 若未清零，下一次失败即触发冷却。
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        assert!(matches!(
            gate.report_local_mismatch(NOW + 1).unwrap(),
            PairingAction::RejectAndDisconnect { .. }
        ));
        assert_eq!(gate.failures(), 1);
    }

    #[test]
    fn wait_timeout_expires_session_without_counting() {
        let bob = peer(0x02);
        let mut gate = PairingGate::new();
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        let late = NOW + PAIRING_WAIT_TIMEOUT_MS + 1;
        assert_eq!(
            gate.confirm_local(late).unwrap_err(),
            PairingError::TimedOut
        );
        assert!(gate.is_idle());
        assert_eq!(gate.failures(), 0);
        assert_eq!(
            gate.confirm_local(late).unwrap_err(),
            PairingError::NoActivePairing
        );
    }

    #[test]
    fn timeout_deadline_expires_silent_session_without_failure() {
        let bob = peer(0x02);
        let mut gate = PairingGate::new();
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Responder,
            NOW,
        )
        .unwrap();
        assert_eq!(
            gate.timeout_remaining_ms(NOW),
            Some(PAIRING_WAIT_TIMEOUT_MS)
        );
        assert_eq!(
            gate.timeout_remaining_ms(NOW + PAIRING_WAIT_TIMEOUT_MS),
            Some(0)
        );
        assert_eq!(gate.expire_if_due(NOW + PAIRING_WAIT_TIMEOUT_MS), Some(bob));
        assert!(gate.is_idle());
        assert_eq!(gate.failures(), 0);
        assert_eq!(gate.expire_if_due(NOW + PAIRING_WAIT_TIMEOUT_MS), None);
    }

    #[test]
    fn only_one_pairing_at_a_time_and_cancel_clears() {
        let (bob, carol) = (peer(0x02), peer(0x03));
        let mut gate = PairingGate::new();
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Initiator,
            NOW,
        )
        .unwrap();
        assert_eq!(
            gate.begin(
                carol,
                &sas_input(&key(0x03), &key(0x01), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Initiator,
                NOW
            )
            .unwrap_err(),
            PairingError::AlreadyPairing { peer_id: bob }
        );
        gate.cancel();
        assert!(gate.is_idle());
        assert!(
            gate.begin(
                carol,
                &sas_input(&key(0x03), &key(0x01), EXPORTER),
                PairMethod::Sas6,
                PairingRole::Initiator,
                NOW
            )
            .is_ok()
        );
    }

    #[test]
    fn reply_from_another_peer_is_rejected() {
        let (bob, carol) = (peer(0x02), peer(0x03));
        let mut gate = PairingGate::new();
        gate.begin(
            bob,
            &sas_input(&key(0x02), &key(0x01), EXPORTER),
            PairMethod::Sas6,
            PairingRole::Initiator,
            NOW,
        )
        .unwrap();
        assert_eq!(
            gate.peer_replied(&carol, true, NOW + 1).unwrap_err(),
            PairingError::WrongPeer { expected: bob }
        );
        assert_eq!(gate.active_peer(), Some(&bob));
    }

    #[test]
    fn active_mitm_shows_different_codes_on_both_ends() {
        // 两段独立 TLS 会话：Alice↔M 与 Bob↔M 的 Exporter 不同。
        let (alice, bob) = (peer(0x01), peer(0x02));
        let mitm_exporter_a = [0x21u8; 32];
        let mitm_exporter_b = [0x22u8; 32];
        let mut a = PairingGate::new();
        let mut b = PairingGate::new();
        let shown_a = a
            .begin(
                bob,
                &sas_input(&key(0xEE), &key(0x01), &mitm_exporter_a),
                PairMethod::Sas6,
                PairingRole::Initiator,
                NOW,
            )
            .unwrap();
        let shown_b = b
            .begin(
                alice,
                &sas_input(&key(0xEF), &key(0x02), &mitm_exporter_b),
                PairMethod::Sas6,
                PairingRole::Responder,
                NOW,
            )
            .unwrap();
        assert_ne!(shown_a, shown_b);
    }

    #[test]
    fn unsupported_method_is_rejected_with_accepted_false() {
        assert!(PairingGate::reject_unsupported_method(PairMethod::Sas6).is_none());
        assert!(PairingGate::reject_unsupported_method(PairMethod::Fingerprint).is_none());
        assert_eq!(
            PairingGate::reject_unsupported_method(PairMethod::Spake2Pake),
            Some(PairingAction::RejectAndDisconnect {
                code: None,
                reason: Some("pairing method not supported in this build".to_owned()),
            })
        );
    }

    #[test]
    fn fingerprint_method_shows_the_full_64_hex() {
        let bob = peer(0x02);
        let mut gate = PairingGate::new();
        assert_eq!(
            gate.begin(
                bob,
                &sas_input(&key(0x02), &key(0x01), EXPORTER),
                PairMethod::Fingerprint,
                PairingRole::Responder,
                NOW
            )
            .unwrap(),
            show(&key(0x02).to_hex_string())
        );
    }

    #[test]
    fn error_codes_map_to_the_catalog() {
        assert_eq!(
            PairingError::CooldownLocked { remaining_ms: 1 }.code(),
            ErrorCode::PairingCooldownLocked
        );
        assert_eq!(
            PairingError::AlreadyPairing { peer_id: peer(2) }.code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            PairingError::NoActivePairing.code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(PairingError::TimedOut.code(), ErrorCode::SasMismatch);
        assert_eq!(PAIRING_MAX_FAILURES, 3);
        assert_eq!(PAIRING_COOLDOWN_MS, 60_000);
    }
}
