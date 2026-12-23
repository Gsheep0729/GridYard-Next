// SPDX-License-Identifier: MIT OR Apache-2.0
//! 信任库裁决 → 传输层闸门的映射（`02` §3.1–§3.2，`03` §5）——纯逻辑，无 I/O。
//!
//! 对端公钥未进入 `trust_pins.json` 的 `TrustedMatch` 前，传输层只放行握手帧。映射必须 fail-closed：
//! 任何非 `Ok(())` 的授权结果都不得映射为 `TrustedMatch`。

use gridyard_net::api::{NotPairedDetail, TrustGate};
use gridyard_storage::{TrustBackendState, TrustError, TrustVisualState};

/// 把 `TrustHandle::authorize` 的回执映射为闸门裁决。
#[must_use]
pub fn gate_from_authorize(result: Result<(), TrustError>) -> TrustGate {
    match result {
        Ok(()) => TrustGate::TrustedMatch,
        Err(TrustError::Required { detail }) => TrustGate::NotPaired {
            detail: match detail {
                gridyard_storage::TrustRequiredDetail::Untrusted => NotPairedDetail::Untrusted,
                gridyard_storage::TrustRequiredDetail::Pending => NotPairedDetail::Pending,
                gridyard_storage::TrustRequiredDetail::Revoked => NotPairedDetail::Revoked,
            },
        },
        Err(TrustError::Mismatch | TrustError::MismatchPersistFailed) => TrustGate::TrustedMismatch,
        Err(TrustError::Corrupted | TrustError::Unavailable) => TrustGate::StoreCorrupt,
        // 畸形参数（例如非 64 位 hex 的公钥）不得放行：按未配对处理。
        Err(TrustError::InvalidArgument) => TrustGate::NotPaired {
            detail: NotPairedDetail::Untrusted,
        },
    }
}

/// 闸门裁决对应的 `TrustRequired` 细分（仅未受信时有意义）。
#[must_use]
pub const fn required_detail(gate: &TrustGate) -> Option<&'static str> {
    match gate {
        TrustGate::TrustedMatch => None,
        TrustGate::NotPaired { detail } => Some(match detail {
            NotPairedDetail::Untrusted => "Untrusted",
            NotPairedDetail::Pending => "Pending",
            NotPairedDetail::Revoked => "Revoked",
        }),
        TrustGate::TrustedMismatch => Some("Mismatch"),
        TrustGate::StoreCorrupt => Some("StoreCorrupt"),
    }
}

/// 后端条目态 → UI 视觉态名（`02` §2.4；仅呈现用，不是 wire 码）。
#[must_use]
pub const fn visual_state_name(state: TrustBackendState) -> &'static str {
    match state {
        TrustBackendState::NotPaired => "Untrusted",
        TrustBackendState::TrustedMatch => "Trusted",
        TrustBackendState::TrustedMismatch => "MismatchLocked",
    }
}

/// 条目视觉态名（含 `Pending` / `Revoked` 细分）。
#[must_use]
pub const fn entry_visual_state_name(state: TrustVisualState) -> &'static str {
    match state {
        TrustVisualState::Untrusted => "Untrusted",
        TrustVisualState::Pending => "Pending",
        TrustVisualState::Trusted => "Trusted",
        TrustVisualState::Revoked => "Revoked",
        TrustVisualState::MismatchLocked => "MismatchLocked",
    }
}

/// 闸门是否放行业务帧（仅 `TrustedMatch`）。
#[must_use]
pub const fn allows_business_frames(gate: &TrustGate) -> bool {
    matches!(gate, TrustGate::TrustedMatch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_storage::TrustRequiredDetail;

    #[test]
    fn only_ok_authorize_maps_to_trusted_match() {
        assert_eq!(gate_from_authorize(Ok(())), TrustGate::TrustedMatch);
        assert!(allows_business_frames(&TrustGate::TrustedMatch));
    }

    #[test]
    fn every_error_fails_closed() {
        let cases: [(TrustError, TrustGate); 6] = [
            (
                TrustError::Required {
                    detail: TrustRequiredDetail::Untrusted,
                },
                TrustGate::NotPaired {
                    detail: NotPairedDetail::Untrusted,
                },
            ),
            (
                TrustError::Required {
                    detail: TrustRequiredDetail::Pending,
                },
                TrustGate::NotPaired {
                    detail: NotPairedDetail::Pending,
                },
            ),
            (
                TrustError::Required {
                    detail: TrustRequiredDetail::Revoked,
                },
                TrustGate::NotPaired {
                    detail: NotPairedDetail::Revoked,
                },
            ),
            (TrustError::Mismatch, TrustGate::TrustedMismatch),
            (TrustError::Corrupted, TrustGate::StoreCorrupt),
            (
                TrustError::InvalidArgument,
                TrustGate::NotPaired {
                    detail: NotPairedDetail::Untrusted,
                },
            ),
        ];
        for (error, expected) in cases {
            let gate = gate_from_authorize(Err(error));
            assert_eq!(gate, expected);
            assert!(!allows_business_frames(&gate));
        }
        assert_eq!(
            gate_from_authorize(Err(TrustError::MismatchPersistFailed)),
            TrustGate::TrustedMismatch
        );
        assert_eq!(
            gate_from_authorize(Err(TrustError::Unavailable)),
            TrustGate::StoreCorrupt
        );
    }

    #[test]
    fn detail_and_visual_names_match_the_catalog() {
        assert_eq!(required_detail(&TrustGate::TrustedMatch), None);
        assert_eq!(
            required_detail(&TrustGate::NotPaired {
                detail: NotPairedDetail::Revoked
            }),
            Some("Revoked")
        );
        assert_eq!(
            required_detail(&TrustGate::TrustedMismatch),
            Some("Mismatch")
        );
        assert_eq!(
            required_detail(&TrustGate::StoreCorrupt),
            Some("StoreCorrupt")
        );
        assert_eq!(visual_state_name(TrustBackendState::NotPaired), "Untrusted");
        assert_eq!(
            visual_state_name(TrustBackendState::TrustedMatch),
            "Trusted"
        );
        assert_eq!(
            visual_state_name(TrustBackendState::TrustedMismatch),
            "MismatchLocked"
        );
        assert_eq!(
            entry_visual_state_name(TrustVisualState::Pending),
            "Pending"
        );
        assert_eq!(
            entry_visual_state_name(TrustVisualState::Revoked),
            "Revoked"
        );
    }
}
