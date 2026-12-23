// SPDX-License-Identifier: MIT OR Apache-2.0
//! 12 选 10 隐私隔离群发调度（`01` §10，`P0-M4` 实测口径）——纯逻辑，无 I/O。
//!
//! - 群发共享一次准备清单；每个目标**独立** `session_id`、独立授权、独立进度与终态、独立传输任务。
//! - 离线目标自动跳过，且**不虚造历史**（计划里只登记被跳过的对端，不产生任何会话行）。
//! - 发往任一接收方的全部报文与 UI 状态严禁携带群发总量或其他接收者标识：[`audit_outbound`] 对
//!   「某目标实际收到的全部明文」做零披露审计（其他对端的 `peer_id` / 公钥 / 地址 / 设备名、以及任何
//!   群组规模类字段）。`manifest_id = BLAKE3(清单核心)` 不含 `session_id` 与代次，同内容群发时各目标
//!   的 `manifest_id` 可以相同，隔离不以 `manifest_id` 互异为判据。

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;

use gridyard_proto::json_scalar::{Hex64, SessionId};

/// 单次群发最多选中的接收方数量。
pub const FANOUT_MAX_SELECTED: usize = 10;

/// 群发候选目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanoutTarget {
    /// 对端标识。
    pub peer_id: Hex64,
    /// 对端公钥（设备身份）。
    pub pubkey: Hex64,
    /// 设备名。
    pub device_name: String,
    /// 直连候选地址。
    pub addresses: Vec<SocketAddr>,
    /// 是否可达（离线目标自动跳过）。
    pub reachable: bool,
}

/// 群发计划：选中的目标（保持调用方顺序）与被跳过的离线对端。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FanoutPlan {
    /// 选中的目标（至多 [`FANOUT_MAX_SELECTED`] 个）。
    pub selected: Vec<FanoutTarget>,
    /// 因离线被跳过的对端（不产生任何历史）。
    pub skipped: Vec<Hex64>,
    /// 因超出上限未选入的在线对端。
    pub overflow: Vec<Hex64>,
}

/// 每个目标独立的传输会话。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanoutSession {
    /// 目标。
    pub target: FanoutTarget,
    /// 该目标独占的会话标识。
    pub session_id: SessionId,
}

/// 零披露审计结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Leakage {
    /// 泄露的其他对端标识。
    pub leaked_ids: Vec<String>,
    /// 泄露的其他对端地址。
    pub leaked_addrs: Vec<String>,
    /// 泄露的其他设备名。
    pub leaked_names: Vec<String>,
    /// 泄露群组规模的字段名。
    pub leaked_group_fields: Vec<String>,
}

impl Leakage {
    /// 是否零披露。
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.leaked_ids.is_empty()
            && self.leaked_addrs.is_empty()
            && self.leaked_names.is_empty()
            && self.leaked_group_fields.is_empty()
    }
}

/// 单个 `session_id` 的有界取随机尝试次数。
const MAX_SESSION_ID_ATTEMPTS: usize = 8;

/// 疑似披露群组规模的字段名（协议帧内不得出现）。
const GROUP_FIELD_MARKERS: &[&str] = &[
    "\"targets\"",
    "\"recipients\"",
    "\"receivers\"",
    "\"fanout\"",
    "\"broadcast\"",
    "\"group_size\"",
    "\"peer_count\"",
    "\"recipient_count\"",
    "\"batch\"",
    "\"selected\"",
    "\"skipped\"",
];

/// 制定群发计划：可达目标按调用方顺序选入至多 [`FANOUT_MAX_SELECTED`] 个；离线目标跳过。
#[must_use]
pub fn plan_fanout(candidates: Vec<FanoutTarget>) -> FanoutPlan {
    let mut plan = FanoutPlan::default();
    let mut seen = HashSet::new();
    for candidate in candidates {
        if !seen.insert(candidate.peer_id) {
            continue;
        }
        if !candidate.reachable {
            plan.skipped.push(candidate.peer_id);
        } else if plan.selected.len() < FANOUT_MAX_SELECTED {
            plan.selected.push(candidate);
        } else {
            plan.overflow.push(candidate.peer_id);
        }
    }
    plan
}

/// 为每个选中目标分配**两两不同**的 `session_id`。
///
/// # Errors
///
/// 随机源产出的标识发生碰撞（概率可忽略）或随机源失效时返回错误，绝不退化为可预测标识。
pub fn assign_sessions(
    plan: &FanoutPlan,
    mut random_session_id: impl FnMut() -> Result<[u8; 16], &'static str>,
) -> Result<Vec<FanoutSession>, &'static str> {
    let mut used = HashSet::new();
    let mut sessions = Vec::with_capacity(plan.selected.len());
    for target in &plan.selected {
        let mut session_id = None;
        for _ in 0..MAX_SESSION_ID_ATTEMPTS {
            let bytes = random_session_id()?;
            if bytes == [0u8; 16] {
                return Err("random source produced the all-zero session id");
            }
            let candidate = SessionId::from_bytes(bytes);
            if used.insert(candidate) {
                session_id = Some(candidate);
                break;
            }
        }
        // 有界重试后仍碰撞：绝不退化为可预测或复用标识。
        let session_id = session_id.ok_or("random source kept producing colliding session ids")?;
        sessions.push(FanoutSession {
            target: target.clone(),
            session_id,
        });
    }
    Ok(sessions)
}

/// 对「发往 `session` 目标的全部明文」做零披露审计。
///
/// `outbound` 应包含该连接上实际发出的全部控制帧 `JSON` 与流头之外的任何文本；`all_names` 为全部候选
/// 对端（含未选中与离线者）的设备名。命中任一项即记入 [`Leakage`]。
#[must_use]
pub fn audit_outbound(
    session: &FanoutSession,
    all_peers: &[FanoutTarget],
    outbound: &str,
) -> Leakage {
    let mut leakage = Leakage::default();
    let lowered = outbound.to_ascii_lowercase();
    for peer in all_peers {
        if peer.peer_id == session.target.peer_id {
            continue;
        }
        if lowered.contains(&peer.peer_id.to_hex_string()) {
            leakage.leaked_ids.push(peer.peer_id.to_hex_string());
        }
        if lowered.contains(&peer.pubkey.to_hex_string()) {
            leakage.leaked_ids.push(peer.pubkey.to_hex_string());
        }
        for address in &peer.addresses {
            if lowered.contains(&address.to_string().to_ascii_lowercase())
                || lowered.contains(&address.ip().to_string())
            {
                leakage.leaked_addrs.push(address.to_string());
            }
        }
        if !peer.device_name.is_empty() && outbound.contains(&peer.device_name) {
            leakage.leaked_names.push(peer.device_name.clone());
        }
    }
    for marker in GROUP_FIELD_MARKERS {
        if lowered.contains(marker) {
            leakage
                .leaked_group_fields
                .push(marker.trim_matches('"').to_owned());
        }
    }
    leakage.leaked_ids.sort();
    leakage.leaked_ids.dedup();
    leakage.leaked_addrs.sort();
    leakage.leaked_addrs.dedup();
    leakage.leaked_names.sort();
    leakage.leaked_names.dedup();
    leakage
}

/// 群发目标一览（供 UI 显示的脱敏视图：只有每个目标自己的标识，不含群组总量）。
#[must_use]
pub fn isolated_view(session: &FanoutSession) -> HashMap<&'static str, String> {
    let mut view = HashMap::new();
    view.insert("peer_id", session.target.peer_id.to_hex_string());
    view.insert("session_id", session.session_id.to_hex_string());
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::control::hello::peer_id_from_pubkey;

    fn target(index: u8, reachable: bool) -> FanoutTarget {
        FanoutTarget {
            peer_id: peer_id_from_pubkey(&[index; 32]),
            pubkey: Hex64::from_bytes([index; 32]),
            device_name: format!("LAB-PC-{index:02}"),
            addresses: vec![
                format!("192.168.1.{index}:35100")
                    .parse()
                    .unwrap_or_else(|_| "127.0.0.1:35100".parse().unwrap()),
            ],
            reachable,
        }
    }

    fn candidates() -> Vec<FanoutTarget> {
        (1..=12u8)
            .map(|index| target(index, index != 11 && index != 12))
            .collect()
    }

    fn deterministic_ids() -> impl FnMut() -> Result<[u8; 16], &'static str> {
        let mut next = 1u8;
        move || {
            let mut bytes = [0u8; 16];
            bytes[15] = next;
            next += 1;
            Ok(bytes)
        }
    }

    #[test]
    fn twelve_candidates_select_ten_and_skip_two_offline() {
        let plan = plan_fanout(candidates());
        assert_eq!(plan.selected.len(), FANOUT_MAX_SELECTED);
        assert_eq!(
            plan.skipped,
            vec![target(11, false).peer_id, target(12, false).peer_id]
        );
        assert!(plan.overflow.is_empty());
        // 保持调用方顺序。
        assert_eq!(plan.selected[0].peer_id, target(1, true).peer_id);
        assert_eq!(plan.selected[9].peer_id, target(10, true).peer_id);
    }

    #[test]
    fn twelve_online_candidates_overflow_two_without_history() {
        let plan = plan_fanout((1..=12u8).map(|index| target(index, true)).collect());
        assert_eq!(plan.selected.len(), FANOUT_MAX_SELECTED);
        assert_eq!(
            plan.overflow,
            vec![target(11, true).peer_id, target(12, true).peer_id]
        );
        assert!(plan.skipped.is_empty());
    }

    #[test]
    fn every_target_gets_a_pairwise_distinct_session_id() {
        let plan = plan_fanout(candidates());
        let sessions = assign_sessions(&plan, deterministic_ids()).unwrap();
        assert_eq!(sessions.len(), FANOUT_MAX_SELECTED);
        let ids: HashSet<SessionId> = sessions.iter().map(|session| session.session_id).collect();
        assert_eq!(ids.len(), FANOUT_MAX_SELECTED);
        for (session, selected) in sessions.iter().zip(&plan.selected) {
            assert_eq!(session.target, *selected);
            assert!(!session.session_id.is_zero());
        }
    }

    #[test]
    fn session_id_collision_is_bounded_and_never_reused() {
        let plan = plan_fanout(candidates());
        // 恒定随机源：首个标识被接受，第二个必然碰撞 → 有界重试后显式失败。
        let ids = assign_sessions(&plan, || Ok([7u8; 16]));
        assert_eq!(
            ids.unwrap_err(),
            "random source kept producing colliding session ids"
        );
    }

    #[test]
    fn session_id_zero_and_source_failure_are_rejected() {
        let plan = plan_fanout(candidates());
        let zero = assign_sessions(&plan, || Ok([0u8; 16]));
        assert_eq!(
            zero.unwrap_err(),
            "random source produced the all-zero session id"
        );
        let failing = assign_sessions(&plan, || Err("entropy source unavailable"));
        assert_eq!(failing.unwrap_err(), "entropy source unavailable");
    }

    #[test]
    fn audit_is_clean_for_isolated_outbound_and_catches_every_leak_kind() {
        let all = candidates();
        let plan = plan_fanout(all.clone());
        let sessions = assign_sessions(&plan, deterministic_ids()).unwrap();
        // 某目标实际收到的全部明文：只含它自己的标识与共享清单。
        let clean = format!(
            "{{\"proto_ver\":512,\"peer_id\":\"{}\",\"tcp_port\":35100}}",
            target(1, true).peer_id.to_hex_string()
        );
        for session in &sessions {
            let own = clean.replace(
                &target(1, true).peer_id.to_hex_string(),
                &session.target.peer_id.to_hex_string(),
            );
            assert!(audit_outbound(session, &all, &own).is_clean());
        }
        // 逐类泄露都必须被审计命中。
        let session = &sessions[0];
        let other = &all[9];
        let leak_id = audit_outbound(
            session,
            &all,
            &format!("{{\"peer_id\":\"{}\"}}", other.peer_id.to_hex_string()),
        );
        assert_eq!(leak_id.leaked_ids, vec![other.peer_id.to_hex_string()]);
        let leak_key = audit_outbound(session, &all, &other.pubkey.to_hex_string());
        assert_eq!(leak_key.leaked_ids, vec![other.pubkey.to_hex_string()]);
        let leak_addr = audit_outbound(session, &all, "via 192.168.1.10:35100");
        assert_eq!(leak_addr.leaked_addrs, vec!["192.168.1.10:35100"]);
        let leak_name = audit_outbound(session, &all, "to LAB-PC-10");
        assert_eq!(leak_name.leaked_names, vec!["LAB-PC-10".to_owned()]);
        let leak_group = audit_outbound(session, &all, r#"{"recipients":10}"#);
        assert_eq!(
            leak_group.leaked_group_fields,
            vec!["recipients".to_owned()]
        );
        assert!(!leak_group.is_clean());
        // 未选中的离线对端同样零可见。
        let leak_offline = audit_outbound(session, &all, &all[10].peer_id.to_hex_string());
        assert_eq!(
            leak_offline.leaked_ids,
            vec![all[10].peer_id.to_hex_string()]
        );
    }

    #[test]
    fn isolated_view_only_contains_the_targets_own_identity() {
        let all = candidates();
        let plan = plan_fanout(all.clone());
        let sessions = assign_sessions(&plan, deterministic_ids()).unwrap();
        for session in &sessions {
            let view = isolated_view(session);
            assert_eq!(view.len(), 2);
            assert_eq!(view["peer_id"], session.target.peer_id.to_hex_string());
            assert_eq!(view["session_id"], session.session_id.to_hex_string());
            for other in &all {
                if other.peer_id != session.target.peer_id {
                    assert!(
                        !view
                            .values()
                            .any(|value| value.contains(&other.peer_id.to_hex_string()))
                    );
                }
            }
        }
    }
}
