// SPDX-License-Identifier: MIT OR Apache-2.0
//! 清单核心与 `manifest_id`（规格 01 §6），以及 `rel_path` 安全性校验（`UnsafePath`）。
//!
//! `manifest_id = BLAKE3(清单核心 JSON)`：清单核心为 `TransferReq` 去除 `session_id`、
//! `transfer_generation`、`manifest_id` 三字段后的 serde 紧凑序列化结果（结构体字段序固定，
//! `files`/`empty_dirs` 按 `index` 升序；`u64` 为十进制字符串）。

use core::convert::TryFrom;

use serde::{Deserialize, Serialize};

use crate::error::ProtoError;
use crate::json_scalar::{Hex64, u64_decimal};

/// 清单中空目录条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestDir {
    /// 会话内唯一的条目索引。
    pub index: u32,
    /// 相对归一化路径。
    pub rel_path: String,
}

/// 清单中文件条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    /// 会话内唯一的条目索引。
    pub index: u32,
    /// 相对归一化路径。
    pub rel_path: String,
    /// 文件字节数（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub size: u64,
    /// 整文件 `blake3_root`。
    pub blake3_root: Hex64,
    /// 块长（`65_536..=4_194_304` 且 `4096` 整数倍）。
    pub chunk_size: u32,
}

/// 清单核心：`TransferReq` 去除 `session_id`/`transfer_generation`/`manifest_id` 后的部分。
///
/// 字段序即哈希输入序：`is_directory, root_name, empty_dirs, total_files, total_bytes, files`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestCore {
    /// 是否为目录传输。
    pub is_directory: bool,
    /// 根条目名称（单文件名或目录名）。
    pub root_name: String,
    /// 空目录条目（按 `index` 升序）。
    pub empty_dirs: Vec<ManifestDir>,
    /// 必须等于 `files.len()`。
    pub total_files: u32,
    /// 全部文件 `size` 之和（十进制字符串）。
    #[serde(with = "u64_decimal")]
    pub total_bytes: u64,
    /// 文件条目（按 `index` 升序）。
    pub files: Vec<ManifestFile>,
}

impl ManifestCore {
    /// 清单核心 JSON（紧凑、无空白）。
    pub fn to_json(&self) -> Result<Vec<u8>, ProtoError> {
        serde_json::to_vec(self).map_err(ProtoError::Codec)
    }

    /// 由清单核心 JSON 解析。
    pub fn from_json(json: &[u8]) -> Result<Self, ProtoError> {
        serde_json::from_slice(json).map_err(ProtoError::Codec)
    }

    /// `manifest_id = BLAKE3(清单核心 JSON)`。
    pub fn manifest_id(&self) -> Result<Hex64, ProtoError> {
        let json = self.to_json()?;
        Ok(Hex64::from_bytes(*blake3::hash(&json).as_bytes()))
    }

    /// 清单校验（规格 01 §6）：计数、索引唯一、`chunk_size`、`rel_path`/`root_name` 安全性。
    pub fn validate(&self) -> Result<(), ProtoError> {
        if u32::try_from(self.files.len()).ok() != Some(self.total_files) {
            return Err(ProtoError::violation("total_files"));
        }
        let mut total = 0u64;
        for file in &self.files {
            total = total
                .checked_add(file.size)
                .ok_or_else(|| ProtoError::violation("total_bytes"))?;
        }
        if total != self.total_bytes {
            return Err(ProtoError::violation("total_bytes"));
        }
        validate_component(&self.root_name).map_err(|r| ProtoError::UnsafePath { reason: r })?;
        let mut seen = std::collections::HashSet::with_capacity(
            self.files.len().saturating_add(self.empty_dirs.len()),
        );
        for file in &self.files {
            if !seen.insert(file.index) {
                return Err(ProtoError::violation("duplicate_index"));
            }
            crate::data::validate_chunk_size(file.chunk_size)?;
            validate_rel_path(&file.rel_path).map_err(|r| ProtoError::UnsafePath { reason: r })?;
        }
        for dir in &self.empty_dirs {
            if !seen.insert(dir.index) {
                return Err(ProtoError::violation("duplicate_index"));
            }
            validate_rel_path(&dir.rel_path).map_err(|r| ProtoError::UnsafePath { reason: r })?;
        }
        Ok(())
    }

    /// 按 `index` 查找文件条目。
    pub fn find_file(&self, index: u32) -> Option<&ManifestFile> {
        self.files.iter().find(|f| f.index == index)
    }

    /// 按 `index` 查找空目录条目。
    pub fn find_dir(&self, index: u32) -> Option<&ManifestDir> {
        self.empty_dirs.iter().find(|d| d.index == index)
    }
}

/// `rel_path` 总长上限（实现取值：`16 × 255 B` 分量并留余量）。
pub const MAX_REL_PATH_BYTES: usize = 4_096;
/// 单个路径分量长度上限（实现取值：主流文件系统名长上限）。
pub const MAX_COMPONENT_BYTES: usize = 255;

/// 校验相对归一化路径：无 `..`、无绝对路径、无平台保留名、归一化后不逃逸根目录。
///
/// 失败时返回静态原因标识符（供 `UnsafePath` 的脱敏日志使用）。
pub fn validate_rel_path(path: &str) -> Result<(), &'static str> {
    let bytes = path.as_bytes();
    if bytes.is_empty() {
        return Err("empty");
    }
    if bytes.len() > MAX_REL_PATH_BYTES {
        return Err("too_long");
    }
    let first = bytes[0];
    if first == b'/' || first == b'\\' {
        return Err("absolute");
    }
    // Windows 盘符（`C:`）、UNC 与设备路径前缀。
    if bytes.len() >= 2 && bytes[1] == b':' && first.is_ascii_alphabetic() {
        return Err("absolute");
    }
    for component in path.split(['/', '\\']) {
        check_component(component)?;
    }
    Ok(())
}

/// 校验单个名称（文件名或目录名，不含分隔符）。
pub fn validate_component(name: &str) -> Result<(), &'static str> {
    if name.contains(['/', '\\']) {
        return Err("separator_in_name");
    }
    check_component(name)
}

fn check_component(component: &str) -> Result<(), &'static str> {
    if component.is_empty() {
        return Err("empty_component");
    }
    if component == "." || component == ".." {
        return Err("dot_component");
    }
    let bytes = component.as_bytes();
    if bytes.len() > MAX_COMPONENT_BYTES {
        return Err("too_long");
    }
    if bytes.iter().any(|&c| c < 0x20 || c == 0x7f) {
        return Err("bad_char");
    }
    if bytes
        .iter()
        .any(|&c| c.is_ascii() && b"<>:\"|?*".contains(&c))
    {
        return Err("bad_char");
    }
    if bytes.ends_with(b" ") || bytes.ends_with(b".") {
        return Err("trailing_space_or_dot");
    }
    let stem = component.split('.').next().unwrap_or(component);
    if is_windows_device_name(stem) {
        return Err("device_name");
    }
    Ok(())
}

/// Windows 保留设备名（大小写不敏感；`COM`/`LPT` 后接一位数字或上标数字 `¹²³`）。
fn is_windows_device_name(stem: &str) -> bool {
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let digit = |s: &str| -> bool {
        let mut chars = s.chars();
        matches!((chars.next(), chars.next()), (Some(c), None) if matches!(c, '0'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'))
    };
    upper.strip_prefix("COM").is_some_and(digit) || upper.strip_prefix("LPT").is_some_and(digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOLDEN: &[u8] = br#"{"is_directory":false,"root_name":"GridYard","empty_dirs":[],"total_files":1,"total_bytes":"8","files":[{"index":0,"rel_path":"GridYard","size":"8","blake3_root":"3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a","chunk_size":65536}]}"#;

    #[test]
    fn rejects_unsafe_paths() {
        for bad in [
            "",
            "/etc/passwd",
            "\\UNC\\share",
            "C:win",
            "a//b",
            "a/./b",
            "a/../b",
            "..",
            ".",
            "a/",
            "a\\",
            "CON",
            "nul.txt",
            "com1",
            "LPT9.log",
            "trailing.",
            "trailing ",
            "a<b",
            "a|b",
            "a?b",
            "a*b",
            "a\"b",
            "a:b",
            "x\0y",
            "COM¹",
        ] {
            assert!(validate_rel_path(bad).is_err(), "{bad:?} must be rejected");
        }
        for good in [
            "GridYard",
            "dir/sub/file.txt",
            "报告 2026.pdf",
            ".hidden",
            "a..b",
            "COM10",
            "a.b.c",
        ] {
            assert!(validate_rel_path(good).is_ok(), "{good:?} must be accepted");
        }
        assert!(validate_component("a/b").is_err());
        assert!(validate_component("dir").is_ok());
        assert!(validate_component("").is_err());
    }

    #[test]
    fn manifest_id_golden() {
        // 规格 01 §13：清单核心 JSON（250 B）→ manifest_id。
        assert_eq!(GOLDEN.len(), 250);
        let core = ManifestCore::from_json(GOLDEN).unwrap();
        assert_eq!(core.to_json().unwrap(), GOLDEN);
        assert_eq!(
            core.manifest_id().unwrap().to_hex_string(),
            "00f5f598d206368d02a2df44eb62a914c9f497646522479c26a90c9fdcce95b4"
        );
        assert!(core.validate().is_ok());
    }

    #[test]
    fn manifest_validation_rules() {
        use crate::error_code::ErrorCode;
        let core = ManifestCore::from_json(GOLDEN).unwrap();
        let mut bad = core.clone();
        bad.total_files = 2;
        assert_eq!(
            bad.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let mut bad = core.clone();
        bad.total_bytes = 9;
        assert_eq!(
            bad.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let mut bad = core.clone();
        bad.files[0].chunk_size = 65_535;
        assert_eq!(
            bad.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let mut bad = core.clone();
        bad.files[0].rel_path = "../escape".into();
        assert_eq!(bad.validate().unwrap_err().code(), ErrorCode::UnsafePath);
        let mut bad = core.clone();
        bad.root_name = "CON".into();
        assert_eq!(bad.validate().unwrap_err().code(), ErrorCode::UnsafePath);
        let mut bad = core.clone();
        bad.empty_dirs = vec![ManifestDir {
            index: 0,
            rel_path: "d".into(),
        }];
        assert_eq!(
            bad.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
    }
}
