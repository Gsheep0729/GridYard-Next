// SPDX-License-Identifier: MIT OR Apache-2.0
//! 逐块 `zstd` 压缩与解压防线（规格 01 §7，`B2-D08`）。
//!
//! - 中继路径默认 `zstd` **1 级**；由发送端逐块决定并以 `Flags.bit0` 如实标识；
//! - **跳过名单**：文件后缀或文件头魔数命中已压缩格式时整文件不压缩；
//! - **逐块回退**：某块压缩后长度 `≥` 未压缩长度 → 原样发送（`Flags.bit0=0`），永不膨胀；
//! - **解压防线**：以 `uncompressed_len` 为输出上限解压；解压失败或输出长度 `≠ uncompressed_len`
//!   （含超过，防压缩炸弹）→ `ProtocolViolation`。输出缓冲恰好按 `uncompressed_len` 分配，
//!   绝不按帧体大小预分配大缓冲。
//!
//! 压缩输出字节不是金标准（随 `zstd` 库版本可变），契约只约束解压结果与长度。

use crate::data::MAX_CHUNK_SIZE;
use crate::error::ProtoError;

/// 压缩级别（`zstd` 1 级）。
pub const ZSTD_LEVEL: i32 = 1;
/// ISO 镜像魔数所在偏移。
pub const ISO_MAGIC_OFFSET: usize = 0x8001;
/// 判定全部魔数所需的最少文件头字节数（覆盖 `0x8001` 处的 ISO 魔数）。
pub const HEAD_PROBE_LEN: usize = ISO_MAGIC_OFFSET + 5;

/// 已压缩格式后缀（大小写不敏感）。
pub const PRECOMPRESSED_SUFFIXES: [&str; 29] = [
    ".zip", ".jar", ".apk", ".rar", ".7z", ".gz", ".bz2", ".xz", ".zst", ".lz4", ".jpg", ".jpeg",
    ".png", ".gif", ".webp", ".heic", ".mp3", ".aac", ".ogg", ".opus", ".flac", ".m4a", ".mp4",
    ".mkv", ".mov", ".webm", ".avi", ".pdf", ".iso",
];

/// 文件起始（偏移 0）魔数。
const MAGIC_AT_ZERO: [&[u8]; 15] = [
    b"\x50\x4b\x03\x04",         // zip
    b"\x52\x61\x72\x21\x1a\x07", // rar
    b"\x37\x7a\xbc\xaf\x27\x1c", // 7z
    b"\x1f\x8b",                 // gzip
    b"\x42\x5a\x68",             // bzip2
    b"\xfd\x37\x7a\x58\x5a\x00", // xz
    b"\x28\xb5\x2f\xfd",         // zstd
    b"\x04\x22\x4d\x18",         // lz4
    b"\xff\xd8\xff",             // jpeg
    b"\x89\x50\x4e\x47",         // png
    b"\x47\x49\x46\x38",         // gif
    b"\x66\x4c\x61\x43",         // flac
    b"\x4f\x67\x67\x53",         // ogg
    b"\x49\x44\x33",             // mp3 (ID3)
    b"\x25\x50\x44\x46",         // pdf
];

fn matches_at(head: &[u8], offset: usize, magic: &[u8]) -> bool {
    head.len() >= offset + magic.len() && &head[offset..offset + magic.len()] == magic
}

/// `DataChunk` 的字节体：原样或 `zstd`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunkBody {
    /// 原样明文（`Flags.bit0 = 0`）。
    Raw(Vec<u8>),
    /// `zstd` 压缩体（`Flags.bit0 = 1`）。
    Zstd(Vec<u8>),
}

impl ChunkBody {
    /// 该体对应的 `Flags.bit0` 取值（`FLAG_COMPRESSED_ZSTD` 或 `0`）。
    pub const fn flag(&self) -> u16 {
        match self {
            ChunkBody::Raw(_) => 0,
            ChunkBody::Zstd(_) => crate::frame::FLAG_COMPRESSED_ZSTD,
        }
    }

    /// 取出字节体。
    pub fn into_body(self) -> Vec<u8> {
        match self {
            ChunkBody::Raw(b) | ChunkBody::Zstd(b) => b,
        }
    }

    /// 字节体长度。
    pub fn len(&self) -> usize {
        match self {
            ChunkBody::Raw(b) | ChunkBody::Zstd(b) => b.len(),
        }
    }

    /// 是否为空体。
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 压缩一块明文：压缩后 `≥` 原长即回退原样（永不膨胀）。
pub fn compress_chunk(plaintext: &[u8]) -> Result<ChunkBody, ProtoError> {
    let mut compressor = zstd::bulk::Compressor::new(ZSTD_LEVEL)
        .map_err(|_| ProtoError::violation("zstd_context"))?;
    let compressed = compressor
        .compress(plaintext)
        .map_err(|_| ProtoError::violation("zstd_compress"))?;
    if compressed.len() >= plaintext.len() {
        Ok(ChunkBody::Raw(plaintext.to_vec()))
    } else {
        Ok(ChunkBody::Zstd(compressed))
    }
}

/// 解压防线：输出缓冲恰好 `uncompressed_len` 字节；失败或长度不符 → `ProtocolViolation`。
///
/// `uncompressed_len` 必须已通过块长校验（`1..=MAX_CHUNK_SIZE`）；本函数再次兜底，绝不按帧体大小分配。
pub fn decompress_chunk(body: &[u8], uncompressed_len: u32) -> Result<Vec<u8>, ProtoError> {
    if uncompressed_len == 0 || uncompressed_len > MAX_CHUNK_SIZE {
        return Err(ProtoError::violation("chunk_len"));
    }
    let cap = usize::try_from(uncompressed_len).map_err(|_| ProtoError::violation("chunk_len"))?;
    let mut decompressor =
        zstd::bulk::Decompressor::new().map_err(|_| ProtoError::violation("zstd_context"))?;
    let out = decompressor
        .decompress(body, cap)
        .map_err(|_| ProtoError::violation("zstd_decompress"))?;
    if out.len() != cap {
        return Err(ProtoError::violation("zstd_length_mismatch"));
    }
    Ok(out)
}

/// 文件后缀是否命中跳过名单（大小写不敏感）。
pub fn has_precompressed_suffix(rel_path: &str) -> bool {
    let lower = rel_path.to_ascii_lowercase();
    PRECOMPRESSED_SUFFIXES.iter().any(|s| lower.ends_with(s))
}

/// 文件头魔数是否命中跳过名单。`head` 为文件起始字节；短于 [`HEAD_PROBE_LEN`] 时跳过 ISO 判定。
pub fn has_precompressed_magic(head: &[u8]) -> bool {
    if MAGIC_AT_ZERO.iter().any(|m| matches_at(head, 0, m)) {
        return true;
    }
    // 容器判定：RIFF + WEBP/WAVE；ftyp（mp4/m4a/mov/heic）；MP3 帧同步。
    matches_at(head, 0, b"RIFF") && (matches_at(head, 8, b"WEBP") || matches_at(head, 8, b"WAVE"))
        || matches_at(head, 4, b"ftyp")
        || matches_at(head, 0, b"\xff\xfb")
        || matches_at(head, 0, b"\xff\xf3")
        || matches_at(head, 0, b"\xff\xf2")
        || matches_at(head, ISO_MAGIC_OFFSET, b"CD001")
}

/// 整文件是否应跳过压缩：后缀或魔数任一命中即为 `true`。
pub fn should_skip_compression(rel_path: &str, head: &[u8]) -> bool {
    has_precompressed_suffix(rel_path) || has_precompressed_magic(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 按接收端口径还原明文：`bit0=1` 才解压，原样体直接返回。
    fn rt(body: ChunkBody, len: u32) -> Vec<u8> {
        match &body {
            ChunkBody::Zstd(_) => decompress_chunk(&body.into_body(), len).unwrap(),
            ChunkBody::Raw(_) => body.into_body(),
        }
    }

    #[test]
    fn compress_round_trip_and_fallback() {
        let text = b"GridYard".repeat(64);
        let body = compress_chunk(&text).unwrap();
        assert!(matches!(body, ChunkBody::Zstd(_)));
        assert_eq!(rt(body, 512), text);
        // 不可压缩数据：回退原样。
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let random: Vec<u8> = (0..4_096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                u8::try_from(state >> 56).unwrap()
            })
            .collect();
        let body = compress_chunk(&random).unwrap();
        assert!(matches!(body, ChunkBody::Raw(_)));
        assert_eq!(rt(body, 4_096), random);
        // 空明文永不膨胀。
        let body = compress_chunk(b"").unwrap();
        assert!(matches!(body, ChunkBody::Raw(_)));
    }

    #[test]
    fn bomb_defences() {
        use crate::error_code::ErrorCode;
        let zeros = vec![0u8; 4_194_304];
        let bomb = match compress_chunk(&zeros).unwrap() {
            ChunkBody::Zstd(b) => b,
            ChunkBody::Raw(_) => panic!("zeros must compress"),
        };
        assert!(bomb.len() < 1_024);
        // 声称极小的 uncompressed_len → 解压超限 → ProtocolViolation。
        assert_eq!(
            decompress_chunk(&bomb, 16).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(&bomb, 1_048_576).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        // 声称大于实际解压长度 → 长度不符 → ProtocolViolation。
        let small = compress_chunk(&[7u8; 16]).unwrap().into_body();
        assert_eq!(
            decompress_chunk(&small, 1_024).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(&small, 65_536).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        // 非法输入与越界长度。
        assert_eq!(
            decompress_chunk(b"not zstd", 16).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(b"", 0).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(&bomb, 0).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(&bomb, u32::MAX).unwrap_err().code(),
            ErrorCode::ProtocolViolation
        );
        assert_eq!(
            decompress_chunk(&bomb, MAX_CHUNK_SIZE + 1)
                .unwrap_err()
                .code(),
            ErrorCode::ProtocolViolation
        );
        // 精确长度才成功。
        let out = decompress_chunk(&bomb, 4_194_304).unwrap();
        assert_eq!(out.len(), 4_194_304);
        assert!(out.iter().all(|&b| b == 0));
    }

    #[test]
    fn skip_list() {
        for name in [
            "a.ZIP", "b.jpeg", "c.tar.GZ", "d.mp4", "e.webp", "f.PDF", "g.iso", "h.heic", "i.opus",
        ] {
            assert!(has_precompressed_suffix(name), "{name}");
        }
        for name in [
            "a.txt",
            "b.zipx",
            "zip",
            "dir.zip/file.txt",
            "report.pdfsummary",
        ] {
            assert!(!has_precompressed_suffix(name), "{name}");
        }
        let mut head = vec![0u8; HEAD_PROBE_LEN];
        assert!(!has_precompressed_magic(&head));
        for magic in [
            &b"PK\x03\x04"[..],
            b"Rar!\x1a\x07",
            b"7z\xbc\xaf\x27\x1c",
            b"\x1f\x8b",
            b"BZh",
            b"\xfd7zXZ\x00",
            b"\x28\xb5\x2f\xfd",
            b"\x04\"M\x18",
            b"\xff\xd8\xff",
            b"\x89PNG",
            b"GIF8",
            b"fLaC",
            b"OggS",
            b"ID3",
            b"\xff\xfb",
            b"\xff\xf3",
            b"\xff\xf2",
            b"%PDF",
        ] {
            let mut h = vec![0u8; 16];
            h[..magic.len()].copy_from_slice(magic);
            assert!(has_precompressed_magic(&h), "{magic:?}");
        }
        let mut riff = b"RIFF\x04\x00\x00\x00WEBP".to_vec();
        assert!(has_precompressed_magic(&riff));
        riff[8..12].copy_from_slice(b"WAVE");
        assert!(has_precompressed_magic(&riff));
        riff[8..12].copy_from_slice(b"AVI ");
        assert!(!has_precompressed_magic(&riff));
        let ftyp = b"\x00\x00\x00\x18ftypisom".to_vec();
        assert!(has_precompressed_magic(&ftyp));
        head[ISO_MAGIC_OFFSET..].copy_from_slice(b"CD001");
        assert!(has_precompressed_magic(&head));
        assert!(!has_precompressed_magic(&head[..HEAD_PROBE_LEN - 1]));
        assert!(should_skip_compression("x.iso", b""));
    }
}
