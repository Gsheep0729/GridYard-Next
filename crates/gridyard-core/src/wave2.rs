// SPDX-License-Identifier: MIT OR Apache-2.0
//! Wave 2 核心辅助逻辑：`GYR1-` 整串邀请无填充 Base64url 编码、B18/B16 接收目录边界校验与只读定位解析。
//!
//! - **零 `unsafe`**：仅使用标准库只读路径/元数据检查与纯 Rust 字节编码。
//! - **零磁盘写/删副作用**：绝不调用 `create_dir_all` / `remove_file` / `remove_dir`。
//! - **零秘密日志**：绝不打印 `GYR1-`、`ticket_id`、`mac_hex` 或用户绝对路径。

use std::path::{Component, Path, PathBuf};

use gridyard_proto::control::{RelayInvite, RelayRole};
use gridyard_proto::error_code::ErrorCode;
use gridyard_storage::{ItemState, SessionDirection};
use serde::Serialize;

use crate::error::CoreError;

const B64URL_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

#[derive(Serialize)]
struct RelayInviteWire<'a> {
    relay_addr: &'a str,
    session_id: String,
    ticket_id: &'a str,
    role: &'static str,
    expires_at_ms: String,
    mac_hex: String,
}

fn base64url_nopad_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, remainder) = input.as_chunks::<3>();
    for chunk in chunks {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        out.push(char::from(B64URL_ALPHABET[((n >> 18) & 63) as usize]));
        out.push(char::from(B64URL_ALPHABET[((n >> 12) & 63) as usize]));
        out.push(char::from(B64URL_ALPHABET[((n >> 6) & 63) as usize]));
        out.push(char::from(B64URL_ALPHABET[(n & 63) as usize]));
    }
    match remainder {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(char::from(B64URL_ALPHABET[((n >> 18) & 63) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 12) & 63) as usize]));
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(char::from(B64URL_ALPHABET[((n >> 18) & 63) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 12) & 63) as usize]));
            out.push(char::from(B64URL_ALPHABET[((n >> 6) & 63) as usize]));
        }
        _ => {}
    }
    out
}

/// 将完整 [`RelayInvite`] 编码为 `"GYR1-" + base64url_nopad(紧凑 JSON)` 六字段整串（`DEC-026` B9）。
pub fn encode_relay_invite_code(invite: &RelayInvite) -> Result<String, CoreError> {
    let role = match invite.ticket.role {
        RelayRole::Sender => "sender",
        RelayRole::Receiver => "receiver",
    };
    let wire = RelayInviteWire {
        relay_addr: &invite.relay_addr,
        session_id: invite.ticket.session_id.to_hex_string(),
        ticket_id: &invite.ticket.ticket_id,
        role,
        expires_at_ms: invite.ticket.expires_at_ms.to_string(),
        mac_hex: invite.ticket.mac_hex.to_hex_string(),
    };
    let json = serde_json::to_vec(&wire)
        .map_err(|_| CoreError::new(ErrorCode::CodecError, "relay invite encode failed"))?;
    Ok(format!("GYR1-{}", base64url_nopad_encode(&json)))
}

/// B18 / B16 单文件存在性检查结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskPresence {
    /// 证实为当前接收目录内与记录类型一致的普通文件或目录，路径未被换成链接。
    Present,
    /// 已确认普通目录下缺少指定条目（不含悬空链接）。
    Missing,
    /// 路径非法、越界逃逸、方向非接收或 `final_name` 缺失/非法。
    UnsafeOrInvalid,
    /// 元数据读取因权限等原因不确定（`ClearMissingReceivedRecords` 必须保守跳过）。
    Unreadable,
}

fn is_single_safe_file_name(name: &str) -> bool {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\\')
        || name.contains('\0')
    {
        return false;
    }
    let mut comps = Path::new(name).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

fn safe_rel_parent(rel_path: &str) -> Option<PathBuf> {
    if rel_path.contains('\0') || rel_path.contains('\\') {
        return None;
    }
    let path = Path::new(rel_path);
    if path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    let Some(parent) = path.parent() else {
        return Some(clean);
    };
    for comp in parent.components() {
        match comp {
            // 单独 push 时不能让嵌在中间的 Windows 盘符前缀重置根目录。
            Component::Normal(seg) if Path::new(seg).file_name() == Some(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(clean)
}

#[cfg(any(windows, test))]
fn split_windows_verbatim_and_norm(raw: &str) -> Option<(bool, Vec<&str>)> {
    if raw.contains('\0') {
        return None;
    }
    let (is_unc, rest) = if let Some(after) = raw.strip_prefix(r"\\?\UNC\") {
        (true, after)
    } else if let Some(after) = raw.strip_prefix(r"\\?\") {
        (false, after)
    } else if let Some(after) = raw.strip_prefix(r"\\") {
        (true, after)
    } else {
        (false, raw)
    };
    let mut segs = Vec::new();
    for seg in rest.split(['\\', '/']) {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return None;
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        return None;
    }
    Some((is_unc, segs))
}

#[cfg(any(windows, test))]
fn is_strictly_inside_windows_str(root: &str, target: &str) -> bool {
    let (Some((root_unc, root_segs)), Some((target_unc, target_segs))) = (
        split_windows_verbatim_and_norm(root),
        split_windows_verbatim_and_norm(target),
    ) else {
        return false;
    };
    if root_unc != target_unc || target_segs.len() <= root_segs.len() {
        return false;
    }
    root_segs
        .iter()
        .zip(target_segs.iter())
        .all(|(r, t)| r.eq_ignore_ascii_case(t))
}

fn is_strictly_inside_canonical_dir(canonical_receive_dir: &Path, canonical_target: &Path) -> bool {
    let direct = canonical_target != canonical_receive_dir
        && canonical_target.strip_prefix(canonical_receive_dir).is_ok();
    #[cfg(windows)]
    {
        if direct {
            return true;
        }
        canonical_receive_dir
            .to_str()
            .zip(canonical_target.to_str())
            .is_some_and(|(root_str, target_str)| {
                is_strictly_inside_windows_str(root_str, target_str)
            })
    }
    #[cfg(not(windows))]
    {
        direct
    }
}

/// 在当前已规范化的 `receive_dir` 边界内只读解析单个已保存接收项路径（零写盘）。
pub fn resolve_item_inside_receive_dir(
    canonical_receive_dir: &Path,
    direction: SessionDirection,
    item_state: ItemState,
    rel_path: &str,
    final_name: Option<&str>,
) -> Result<PathBuf, DiskPresence> {
    resolve_received_entry(
        canonical_receive_dir,
        direction,
        item_state,
        rel_path,
        final_name,
    )
    .map(|(path, _)| path)
}

/// B16 定位和 B18 列表、清理均核对入库类型，DEC-028a 另行排除目录记录。
pub(crate) fn resolve_received_path(
    canonical_receive_dir: &Path,
    direction: SessionDirection,
    item_state: ItemState,
    rel_path: &str,
    final_name: Option<&str>,
    recorded_directory: bool,
) -> Result<PathBuf, DiskPresence> {
    let (path, meta) = resolve_received_entry(
        canonical_receive_dir,
        direction,
        item_state,
        rel_path,
        final_name,
    )?;
    if meta.is_dir() != recorded_directory {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    Ok(path)
}

fn resolve_received_entry(
    canonical_receive_dir: &Path,
    direction: SessionDirection,
    item_state: ItemState,
    rel_path: &str,
    final_name: Option<&str>,
) -> Result<(PathBuf, std::fs::Metadata), DiskPresence> {
    if !matches!(
        direction,
        SessionDirection::Recv | SessionDirection::WebRecv
    ) {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    if item_state != ItemState::Saved {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    let Some(name) = final_name else {
        return Err(DiskPresence::UnsafeOrInvalid);
    };
    if !is_single_safe_file_name(name) {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    let Some(rel_parent) = safe_rel_parent(rel_path) else {
        return Err(DiskPresence::UnsafeOrInvalid);
    };
    let mut candidate = canonical_receive_dir.to_path_buf();
    for component in &rel_parent {
        candidate.push(component);
        if !checked_entry(&candidate)?.is_dir() {
            return Err(DiskPresence::UnsafeOrInvalid);
        }
    }
    candidate.push(name);
    let meta = checked_entry(&candidate)?;
    if !meta.is_file() && !meta.is_dir() {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    let target = std::fs::canonicalize(&candidate).map_err(|_| DiskPresence::Unreadable)?;
    if target != candidate || !is_strictly_inside_canonical_dir(canonical_receive_dir, &target) {
        return Err(DiskPresence::UnsafeOrInvalid);
    }
    Ok((target, meta))
}

/// 逐段查元数据，不跟随链接。只有父目录仍可确认时，才能把缺失交给批量清理。
fn checked_entry(path: &Path) -> Result<std::fs::Metadata, DiskPresence> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Err(DiskPresence::UnsafeOrInvalid),
        Ok(meta) => Ok(meta),
        Err(err)
            if err.kind() == std::io::ErrorKind::NotFound
                && path.parent().is_some_and(|parent| {
                    parent.is_dir() && parent.canonicalize().is_ok_and(|p| p == parent)
                }) =>
        {
            Err(DiskPresence::Missing)
        }
        Err(_) => Err(DiskPresence::Unreadable),
    }
}

/// 只读检查普通文件接收项是否存在于当前 `receive_dir` 边界内。
#[must_use]
pub fn check_item_disk_presence(
    canonical_receive_dir: Option<&Path>,
    direction: SessionDirection,
    item_state: ItemState,
    rel_path: &str,
    final_name: Option<&str>,
) -> DiskPresence {
    check_recorded_disk_presence(
        canonical_receive_dir,
        direction,
        item_state,
        rel_path,
        final_name,
        false,
    )
}

pub(crate) fn check_recorded_disk_presence(
    canonical_receive_dir: Option<&Path>,
    direction: SessionDirection,
    item_state: ItemState,
    rel_path: &str,
    final_name: Option<&str>,
    recorded_directory: bool,
) -> DiskPresence {
    let Some(root) = canonical_receive_dir else {
        return DiskPresence::Unreadable;
    };
    match resolve_received_path(
        root,
        direction,
        item_state,
        rel_path,
        final_name,
        recorded_directory,
    ) {
        Ok(_) => DiskPresence::Present,
        Err(status) => status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::control::{RelayInvite, RelayRole, RelayTicket};
    use gridyard_proto::json_scalar::{Hex64, SessionId};

    #[test]
    fn encode_relay_invite_produces_compact_unpadded_gyr1() {
        let invite = RelayInvite {
            relay_addr: "192.168.1.10:35200".to_owned(),
            ticket: RelayTicket {
                session_id: SessionId::from_bytes([0x11; 16]),
                ticket_id: "22".repeat(16),
                role: RelayRole::Sender,
                expires_at_ms: 1_766_200_060_000,
                mac_hex: Hex64::from_bytes([0xab; 32]),
            },
        };
        let code = encode_relay_invite_code(&invite).expect("encode invite");
        assert!(code.starts_with("GYR1-"));
        assert!(!code.contains('='));
        assert!(code.len() >= 260 && code.len() <= 362, "len={}", code.len());
    }

    #[test]
    fn safe_rel_parent_rejects_backslash_abs_and_nul() {
        #[cfg(windows)]
        assert!(safe_rel_parent("nested/C:other/a.txt").is_none());
        assert!(safe_rel_parent(r"..\outside\a.txt").is_none());
        assert!(safe_rel_parent(r"sub\..\a.txt").is_none());
        assert!(safe_rel_parent("/abs/a.txt").is_none());
        assert!(safe_rel_parent("a\0b").is_none());
        assert_eq!(
            safe_rel_parent("nested/sub/file.pdf"),
            Some(PathBuf::from("nested/sub"))
        );
    }

    #[test]
    fn windows_verbatim_and_case_insensitive_boundary_checks() {
        assert!(is_strictly_inside_windows_str(
            r"\\?\C:\Recv",
            r"\\?\C:\Recv\sub\a.pdf"
        ));
        assert!(is_strictly_inside_windows_str(
            r"C:\Recv",
            r"\\?\C:\Recv\a.pdf"
        ));
        assert!(is_strictly_inside_windows_str(
            r"\\?\c:\Recv",
            r"\\?\C:\recv\A.pdf"
        ));
        assert!(is_strictly_inside_windows_str(
            r"\\?\UNC\srv\sh\recv",
            r"\\?\UNC\SRV\SH\recv\a.pdf"
        ));
        assert!(!is_strictly_inside_windows_str(
            r"\\?\C:\Recv",
            r"\\?\C:\Recv"
        ));
        assert!(!is_strictly_inside_windows_str(
            r"\\?\C:\Recv",
            r"\\?\C:\Recv2\a.pdf"
        ));
        assert!(!is_strictly_inside_windows_str(
            r"\\?\C:\Recv",
            r"\\?\UNC\C\Recv\a.pdf"
        ));
        assert!(!is_strictly_inside_windows_str(
            r"\\?\C:\Recv",
            r"\\?\C:\Recv\..\Recv2\a.pdf"
        ));
    }
}
