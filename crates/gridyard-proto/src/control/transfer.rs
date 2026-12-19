// SPDX-License-Identifier: MIT OR Apache-2.0
//! 传输会话控制帧（规格 01 §4 码表与 §6 字段契约）。
//!
//! 传输会话级帧均在消息体携带 `session_id` + `transfer_generation`；`(session_id, generation)` 的
//! 单调与防复活校验在 [`crate::generation::SessionRegistry`] 执行，字段级约束在此校验。
//! 代次一律 `u64` 十进制字符串；`session_id`/哈希为小写 hex；`Option` 字段默认不序列化。

use serde::{Deserialize, Serialize};

use super::ControlMessage;
use crate::error::ProtoError;
use crate::error_code::ErrorCode;
use crate::json_scalar::{Hex64, SessionId, u64_decimal};
use crate::manifest::{ManifestCore, ManifestDir, ManifestFile};
use crate::msg_type::MsgType;

fn require_nonzero_session(session_id: &SessionId) -> Result<(), ProtoError> {
    if session_id.is_zero() {
        Err(ProtoError::violation("zero_session_id"))
    } else {
        Ok(())
    }
}

/// 为携带 `session_id` + `transfer_generation` 的帧实现 [`ControlMessage`]。
macro_rules! session_frame {
    ($variant:ident, $ty:ty, |$this:ident| $extra:expr) => {
        impl ControlMessage for $ty {
            const MSG_TYPE: MsgType = MsgType::$variant;

            fn validate(&self) -> Result<(), ProtoError> {
                require_nonzero_session(&self.session_id)?;
                let $this = self;
                $extra
            }

            fn transfer_binding(&self) -> Option<(SessionId, u64)> {
                Some((self.session_id, self.transfer_generation))
            }
        }
    };
}

/// `TransferReq`（`S→R`）：打开或重开传输会话（阶段①）。
///
/// `manifest_id = BLAKE3(清单核心 JSON)`，清单核心即 [`Self::core`]。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferReq {
    /// 传输会话标识（16 B CSPRNG，非零）。
    pub session_id: SessionId,
    /// 传输级代次（严格大于该会话已见最高值）。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单核心的 BLAKE3。
    pub manifest_id: Hex64,
    /// 是否为目录传输。
    pub is_directory: bool,
    /// 根条目名称。
    pub root_name: String,
    /// 空目录条目。
    pub empty_dirs: Vec<ManifestDir>,
    /// 必须等于 `files.len()`。
    pub total_files: u32,
    /// 全部文件 `size` 之和。
    #[serde(with = "u64_decimal")]
    pub total_bytes: u64,
    /// 文件条目。
    pub files: Vec<ManifestFile>,
}

impl TransferReq {
    /// 清单核心（去除 `session_id`、`transfer_generation`、`manifest_id`）。
    pub fn core(&self) -> ManifestCore {
        ManifestCore {
            is_directory: self.is_directory,
            root_name: self.root_name.clone(),
            empty_dirs: self.empty_dirs.clone(),
            total_files: self.total_files,
            total_bytes: self.total_bytes,
            files: self.files.clone(),
        }
    }

    /// 按清单核心重新计算的 `manifest_id`。
    pub fn computed_manifest_id(&self) -> Result<Hex64, ProtoError> {
        self.core().manifest_id()
    }

    /// 清单校验：`manifest_id` 一致、计数、索引唯一、`chunk_size`、路径安全。
    ///
    /// 失败码即 `TransferRsp{accepted:false}` 应携带的 `error_code`
    /// （`ProtocolViolation` 或 `UnsafePath`）。
    pub fn validate_manifest(&self) -> Result<(), ProtoError> {
        let core = self.core();
        core.validate()?;
        if core.manifest_id()? != self.manifest_id {
            return Err(ProtoError::violation("manifest_id"));
        }
        Ok(())
    }
}

session_frame!(TransferReq, TransferReq, |_this| Ok(()));

/// 续传偏移条目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResumeOffset {
    /// 清单中的文件条目索引。
    pub file_index: u32,
    /// 已校验的未压缩偏移。
    #[serde(with = "u64_decimal")]
    pub verified_uncompressed_offset: u64,
}

/// `TransferRsp`（`R→S`）：受理或拒绝；续传时携带 `resume_offsets`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferRsp {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 是否受理；`accepted=false` → `Rejected`。
    pub accepted: bool,
    /// `accepted=false` 时必填。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 续传偏移。
    #[serde(default)]
    pub resume_offsets: Vec<ResumeOffset>,
}

session_frame!(TransferRsp, TransferRsp, |this| {
    if !this.accepted && this.error_code.is_none() {
        return Err(ProtoError::violation("transfer_rsp_missing_error_code"));
    }
    super::check_max_bytes(
        this.reason.as_deref(),
        super::MAX_REASON_BYTES,
        "transfer_rsp_reason_too_long",
    )
});

/// `FileOffer`（`S→R`）：单文件条目开始；须与清单同 `file_index` 条目逐字段一致。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileOffer {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单中的文件条目索引。
    pub file_index: u32,
    /// 相对归一化路径。
    pub rel_path: String,
    /// 文件字节数。
    #[serde(with = "u64_decimal")]
    pub size: u64,
    /// 整文件 `blake3_root`。
    pub blake3_root: Hex64,
    /// 块长。
    pub chunk_size: u32,
}

session_frame!(FileOffer, FileOffer, |this| {
    crate::data::validate_chunk_size(this.chunk_size)
});

/// `EmptyDirOffer`（`S→R`）：空目录条目；零数据块。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmptyDirOffer {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单中的空目录条目索引。
    pub file_index: u32,
    /// 相对归一化路径。
    pub rel_path: String,
}

session_frame!(EmptyDirOffer, EmptyDirOffer, |_this| Ok(()));

/// `FileEnd`（`S→R`）：该文件全部数据块已发出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEnd {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单中的文件条目索引。
    pub file_index: u32,
    /// 须等于 `ceil(size / chunk_size)`。
    pub chunk_count: u32,
}

session_frame!(FileEnd, FileEnd, |_this| Ok(()));

/// `FileVerifyAck`（`R→S`）：阶段③回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileVerifyAck {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单中的条目索引。
    pub file_index: u32,
    /// 仅在无覆盖原子发布且目录项可见后为 `true`；`false` 与 `FileFailed` 同义处理。
    pub verified: bool,
    /// 可选错误码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

session_frame!(FileVerifyAck, FileVerifyAck, |this| {
    super::check_max_bytes(
        this.reason.as_deref(),
        super::MAX_REASON_BYTES,
        "file_verify_ack_reason_too_long",
    )
});

/// `FileFailed`（`R→S`）：单条目失败 → 会话 `Failed`，已发布条目保留。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileFailed {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 清单中的条目索引。
    pub file_index: u32,
    /// 失败错误码。
    pub error_code: ErrorCode,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

session_frame!(FileFailed, FileFailed, |this| {
    super::check_max_bytes(
        this.reason.as_deref(),
        super::MAX_REASON_BYTES,
        "file_failed_reason_too_long",
    )
});

/// `TransferDone`（`S→R`）：全部条目阶段③完成后发出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferDone {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
}

session_frame!(TransferDone, TransferDone, |_this| Ok(()));

/// `TransferDoneAck`（`R→S`）：阶段④唯一终点；空目录亦必经。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransferDoneAck {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 对端是否已完整保存。
    pub ok: bool,
    /// 可选错误码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ErrorCode>,
}

session_frame!(TransferDoneAck, TransferDoneAck, |_this| Ok(()));

/// `Cancel`（双向）：→ `Cancelled`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cancel {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

session_frame!(Cancel, Cancel, |this| {
    super::check_max_bytes(
        this.reason.as_deref(),
        super::MAX_REASON_BYTES,
        "cancel_reason_too_long",
    )
});

/// `Reject`（`R→S`）：受理后用户拒收 → `Rejected`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reject {
    /// 传输会话标识。
    pub session_id: SessionId,
    /// 传输级代次。
    #[serde(with = "u64_decimal")]
    pub transfer_generation: u64,
    /// 可选原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

session_frame!(Reject, Reject, |this| {
    super::check_max_bytes(
        this.reason.as_deref(),
        super::MAX_REASON_BYTES,
        "reject_reason_too_long",
    )
});

/// `Error`（双向）：会话级或连接级致命错误。
///
/// 连接级错误 `session_id` 与 `transfer_generation` 两者皆缺；`detail` 不得含秘密、Token 或私有绝对路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErrorFrame {
    /// 可选传输会话标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// 可选传输级代次。
    #[serde(
        default,
        with = "crate::json_scalar::u64_decimal_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub transfer_generation: Option<u64>,
    /// 错误码。
    pub error_code: ErrorCode,
    /// 可选细节（脱敏）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl ControlMessage for ErrorFrame {
    const MSG_TYPE: MsgType = MsgType::Error;

    fn validate(&self) -> Result<(), ProtoError> {
        match (self.session_id, self.transfer_generation) {
            (Some(sid), Some(_)) if sid.is_zero() => {
                return Err(ProtoError::violation("zero_session_id"));
            }
            (Some(_), None) | (None, Some(_)) => {
                return Err(ProtoError::violation("error_frame_partial_binding"));
            }
            _ => {}
        }
        super::check_max_bytes(
            self.detail.as_deref(),
            super::MAX_DETAIL_BYTES,
            "error_detail_too_long",
        )
    }

    fn transfer_binding(&self) -> Option<(SessionId, u64)> {
        Some((self.session_id?, self.transfer_generation?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "000102030405060708090a0b0c0d0e0f";
    const ROOT: &str = "3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a";

    fn req() -> TransferReq {
        serde_json::from_str(&format!(
            r#"{{"session_id":"{SID}","transfer_generation":"3","manifest_id":"00f5f598d206368d02a2df44eb62a914c9f497646522479c26a90c9fdcce95b4","is_directory":false,"root_name":"GridYard","empty_dirs":[],"total_files":1,"total_bytes":"8","files":[{{"index":0,"rel_path":"GridYard","size":"8","blake3_root":"{ROOT}","chunk_size":65536}}]}}"#
        ))
        .unwrap()
    }

    #[test]
    fn transfer_req_manifest_id() {
        let r = req();
        assert!(r.validate_manifest().is_ok());
        assert_eq!(
            r.computed_manifest_id().unwrap().to_hex_string(),
            "00f5f598d206368d02a2df44eb62a914c9f497646522479c26a90c9fdcce95b4"
        );
        let mut bad = r.clone();
        bad.files[0].rel_path = "a/../b".into();
        assert_eq!(
            bad.validate_manifest().unwrap_err().code(),
            ErrorCode::UnsafePath
        );
        let mut bad = r.clone();
        bad.manifest_id = Hex64::default();
        assert_eq!(
            bad.validate_manifest().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let rp = [0u8; 32];
        let zero = serde_json::to_vec(&TransferReq {
            session_id: SessionId::default(),
            ..r.clone()
        })
        .unwrap();
        assert_eq!(
            TransferReq::from_payload(&zero, &rp).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        // 非 Hello 帧：未知字段 → CodecError。
        let unknown = format!(
            r#"{{"session_id":"{SID}","transfer_generation":"3","manifest_id":"00f5f598d206368d02a2df44eb62a914c9f497646522479c26a90c9fdcce95b4","is_directory":false,"root_name":"GridYard","empty_dirs":[],"total_files":1,"total_bytes":"8","files":[],"extra":1}}"#
        );
        let err = TransferReq::from_payload(unknown.as_bytes(), &rp).unwrap_err();
        assert_eq!(err.code(), ErrorCode::CodecError);
    }

    #[test]
    fn transfer_rsp_rules() {
        let rp = [0u8; 32];
        let ok: TransferRsp = serde_json::from_str(&format!(
            r#"{{"session_id":"{SID}","transfer_generation":"3","accepted":true,"resume_offsets":[{{"file_index":0,"verified_uncompressed_offset":"65536"}}]}}"#
        ))
        .unwrap();
        assert!(ok.validate().is_ok());
        let json: serde_json::Value = serde_json::to_value(&ok).unwrap();
        assert_eq!(
            json["resume_offsets"][0]["verified_uncompressed_offset"],
            "65536"
        );
        let missing: TransferRsp = serde_json::from_str(&format!(
            r#"{{"session_id":"{SID}","transfer_generation":"3","accepted":false}}"#
        ))
        .unwrap();
        assert_eq!(
            missing.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let payload = missing.to_payload();
        assert_eq!(payload.unwrap_err().code(), ErrorCode::ProtocolViolation);
        let err = TransferRsp::from_payload(br#"{"session_id":"x"}"#, &rp).unwrap_err();
        assert_eq!(err.code(), ErrorCode::ProtocolViolation);
        let err = TransferRsp::from_payload(br#"{"session_id":5}"#, &rp).unwrap_err();
        assert_eq!(err.code(), ErrorCode::CodecError);
    }

    #[test]
    fn error_frame_binding_rules() {
        let e: ErrorFrame =
            serde_json::from_str(r#"{"error_code":"NonMonotonicGeneration","detail":"7"}"#)
                .unwrap();
        assert!(e.validate().is_ok());
        assert_eq!(e.transfer_binding(), None);
        let e: ErrorFrame = serde_json::from_str(&format!(
            r#"{{"session_id":"{SID}","transfer_generation":"3","error_code":"DigestMismatch"}}"#
        ))
        .unwrap();
        assert_eq!(e.transfer_binding().map(|b| b.1), Some(3));
        let e: ErrorFrame =
            serde_json::from_str(&format!(r#"{{"session_id":"{SID}","error_code":"X"}}"#)).unwrap();
        assert_eq!(
            e.validate().unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        let err = ErrorFrame::from_payload(br#"{"error_code":""}"#, &[0u8; 32]).unwrap_err();
        assert_eq!(err.code(), ErrorCode::ProtocolViolation);
    }
}
