// SPDX-License-Identifier: MIT OR Apache-2.0
//! 数据帧（规格 01 §7）：`48 B` 子头、块长规则、两级 BLAKE3 哈希与逐块装配校验。
//!
//! `DataChunk` 载荷 = `file_index(u32) | uncompressed_offset(u64) | uncompressed_len(u32) | chunk_blake3(32)`
//! 再接字节体（原样或 `zstd`，由 `Flags.bit0` 标识）。`uncompressed_offset` 恒为未压缩偏移且
//! `offset % chunk_size == 0`；`uncompressed_len == min(chunk_size, size − offset)` 且 `≥ 1`；
//! `chunk_blake3 = BLAKE3(未压缩块)`；`blake3_root = BLAKE3(h0 ‖ h1 ‖ …)`，零字节文件取 `BLAKE3(空输入)`。

use core::convert::TryFrom;

use crate::compress;
use crate::error::ProtoError;
use crate::json_scalar::Hex64;

/// 默认块长（`1 MiB`）。
pub const DEFAULT_CHUNK_SIZE: u32 = 1_048_576;
/// 合法块长下限。
pub const MIN_CHUNK_SIZE: u32 = 65_536;
/// 合法块长上限（`4 MiB`）。
pub const MAX_CHUNK_SIZE: u32 = 4_194_304;
/// 块长必须是它的整数倍。
pub const CHUNK_SIZE_ALIGN: u32 = 4_096;
/// `DataChunk` 子头字节数。
pub const DATA_CHUNK_HEADER_LEN: usize = 48;

/// 校验块长：`65_536 ≤ chunk_size ≤ 4_194_304` 且为 `4096` 整数倍，否则 `ProtocolViolation`。
pub fn validate_chunk_size(chunk_size: u32) -> Result<(), ProtoError> {
    if !(MIN_CHUNK_SIZE..=MAX_CHUNK_SIZE).contains(&chunk_size)
        || !chunk_size.is_multiple_of(CHUNK_SIZE_ALIGN)
    {
        Err(ProtoError::violation("chunk_size"))
    } else {
        Ok(())
    }
}

/// 文件的块数 `ceil(size / chunk_size)`；零字节文件为 `0`。
pub fn chunk_count(size: u64, chunk_size: u32) -> Result<u32, ProtoError> {
    validate_chunk_size(chunk_size)?;
    let count = size.div_ceil(u64::from(chunk_size));
    u32::try_from(count).map_err(|_| ProtoError::violation("chunk_count"))
}

/// 位于 `offset`（`< size`）的块应有的未压缩长度 `min(chunk_size, size − offset)`。
///
/// 调用方须先保证 `offset < size` 且已对齐；否则返回 `ProtocolViolation`。
pub fn expected_chunk_len(size: u64, chunk_size: u32, offset: u64) -> Result<u32, ProtoError> {
    let remaining = size
        .checked_sub(offset)
        .ok_or_else(|| ProtoError::violation("chunk_offset_beyond_size"))?;
    if remaining == 0 {
        return Err(ProtoError::violation("chunk_offset_beyond_size"));
    }
    let len = remaining.min(u64::from(chunk_size));
    u32::try_from(len).map_err(|_| ProtoError::violation("chunk_len"))
}

/// `DataChunk` 的 `48 B` 子头。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataChunkHeader {
    /// 清单中的文件条目索引。
    pub file_index: u32,
    /// 未压缩偏移（`offset % chunk_size == 0`）。
    pub uncompressed_offset: u64,
    /// 未压缩长度。
    pub uncompressed_len: u32,
    /// `BLAKE3(未压缩块)`。
    pub chunk_blake3: Hex64,
}

impl DataChunkHeader {
    /// 大端 `48 B` 编码。
    pub fn encode(&self) -> [u8; DATA_CHUNK_HEADER_LEN] {
        let mut out = [0u8; DATA_CHUNK_HEADER_LEN];
        out[0..4].copy_from_slice(&self.file_index.to_be_bytes());
        out[4..12].copy_from_slice(&self.uncompressed_offset.to_be_bytes());
        out[12..16].copy_from_slice(&self.uncompressed_len.to_be_bytes());
        out[16..48].copy_from_slice(self.chunk_blake3.as_bytes());
        out
    }

    /// 解析定长 `48 B`；不足 → `ProtocolViolation`。
    pub fn decode(bytes: &[u8]) -> Result<Self, ProtoError> {
        let raw: [u8; DATA_CHUNK_HEADER_LEN] = bytes
            .get(..DATA_CHUNK_HEADER_LEN)
            .and_then(|s| <[u8; DATA_CHUNK_HEADER_LEN]>::try_from(s).ok())
            .ok_or_else(|| ProtoError::violation("data_chunk_len_below_subheader"))?;
        Ok(Self {
            file_index: u32::from_be_bytes([raw[0], raw[1], raw[2], raw[3]]),
            uncompressed_offset: u64::from_be_bytes([
                raw[4], raw[5], raw[6], raw[7], raw[8], raw[9], raw[10], raw[11],
            ]),
            uncompressed_len: u32::from_be_bytes([raw[12], raw[13], raw[14], raw[15]]),
            chunk_blake3: Hex64::from_bytes([
                raw[16], raw[17], raw[18], raw[19], raw[20], raw[21], raw[22], raw[23], raw[24],
                raw[25], raw[26], raw[27], raw[28], raw[29], raw[30], raw[31], raw[32], raw[33],
                raw[34], raw[35], raw[36], raw[37], raw[38], raw[39], raw[40], raw[41], raw[42],
                raw[43], raw[44], raw[45], raw[46], raw[47],
            ]),
        })
    }

    /// `BLAKE3(明文块)` 作为子头哈希。
    pub fn hash_of(plaintext: &[u8]) -> Hex64 {
        Hex64::from_bytes(*blake3::hash(plaintext).as_bytes())
    }
}

/// `blake3_root = BLAKE3(h0 ‖ h1 ‖ …)`：各块 `chunk_blake3` 的 `32 B` 原始字节按偏移升序拼接。
/// 空切片（零字节文件）即 `BLAKE3(空输入)`。
pub fn blake3_root_from_hashes(hashes: &[Hex64]) -> Hex64 {
    let mut hasher = blake3::Hasher::new();
    for h in hashes {
        hasher.update(h.as_bytes());
    }
    Hex64::from_bytes(*hasher.finalize().as_bytes())
}

/// 发送端便捷：按 `chunk_size` 切块计算整文件 `blake3_root` 与各块哈希。
///
/// 压缩输出字节不是金标准，本函数只依赖未压缩明文。
pub fn hash_file_chunks(data: &[u8], chunk_size: u32) -> Result<(Hex64, Vec<Hex64>), ProtoError> {
    validate_chunk_size(chunk_size)?;
    let cs = usize::try_from(chunk_size).map_err(|_| ProtoError::violation("chunk_size"))?;
    let mut hashes = Vec::with_capacity(data.len().div_ceil(cs).max(1));
    for chunk in data.chunks(cs) {
        hashes.push(DataChunkHeader::hash_of(chunk));
    }
    Ok((blake3_root_from_hashes(&hashes), hashes))
}

/// 单文件接收端逐块装配器：校验偏移连续、长度、对齐、哈希与 `LAST_CHUNK` 语义。
///
/// 任一校验失败返回错误且**不推进**内部状态（偏移与哈希链保持不变），由调用方令该条目 `FileFailed`。
#[derive(Debug)]
pub struct ChunkAssembler {
    file_index: u32,
    size: u64,
    chunk_size: u32,
    next_offset: u64,
    last_seen: bool,
    chunks: u32,
    hasher: blake3::Hasher,
}

impl ChunkAssembler {
    /// 为 `file_index` 对应的文件建立装配器；`chunk_size` 须合法。
    pub fn new(file_index: u32, size: u64, chunk_size: u32) -> Result<Self, ProtoError> {
        validate_chunk_size(chunk_size)?;
        Ok(Self {
            file_index,
            size,
            chunk_size,
            next_offset: 0,
            last_seen: false,
            chunks: 0,
            hasher: blake3::Hasher::new(),
        })
    }

    /// 已接收（未压缩）字节数，即下一块的期望偏移。
    pub const fn next_offset(&self) -> u64 {
        self.next_offset
    }

    /// 已接收块数。
    pub const fn chunks(&self) -> u32 {
        self.chunks
    }

    /// 是否已见到 `LAST_CHUNK`（零字节文件恒为 `false`，由 `FileEnd` 直接结束）。
    pub const fn is_complete(&self) -> bool {
        self.last_seen
    }

    /// 当前已拼接哈希链的 `blake3_root`（全部块到齐后等于整文件根）。
    pub fn root(&self) -> Hex64 {
        Hex64::from_bytes(*self.hasher.finalize().as_bytes())
    }

    /// 装配一块：返回解压后的明文。
    ///
    /// 校验次序：文件索引 → `LAST_CHUNK` 后再来块 → 偏移对齐 → 偏移连续 → 偏移越界 →
    /// 长度 → 解压防线 → 块哈希（`DigestMismatch`）→ `LAST_CHUNK` 标志 ⇔ `offset + len == size`。
    ///
    /// 任一校验失败返回错误且**不推进**内部状态（偏移与哈希链保持不变），由调用方令该条目 `FileFailed`。
    pub fn ingest(&mut self, chunk: &RawDataChunk<'_>) -> Result<Vec<u8>, ProtoError> {
        let RawDataChunk {
            header,
            compressed,
            last_chunk,
            body,
        } = chunk;
        let header = *header;
        if header.file_index != self.file_index {
            return Err(ProtoError::violation("chunk_file_index"));
        }
        if self.last_seen {
            return Err(ProtoError::violation("chunk_after_last_chunk"));
        }
        if header.uncompressed_offset % u64::from(self.chunk_size) != 0 {
            return Err(ProtoError::violation("chunk_offset_unaligned"));
        }
        if header.uncompressed_offset != self.next_offset {
            return Err(ProtoError::violation("chunk_offset_not_contiguous"));
        }
        if expected_chunk_len(self.size, self.chunk_size, header.uncompressed_offset)?
            != header.uncompressed_len
        {
            return Err(ProtoError::violation("chunk_len"));
        }
        let expected_len = usize::try_from(header.uncompressed_len)
            .map_err(|_| ProtoError::violation("chunk_len"))?;
        let plaintext = if *compressed {
            compress::decompress_chunk(body, header.uncompressed_len)?
        } else {
            if body.len() != expected_len {
                return Err(ProtoError::violation("chunk_body_len"));
            }
            body.to_vec()
        };
        if DataChunkHeader::hash_of(&plaintext) != header.chunk_blake3 {
            return Err(ProtoError::DigestMismatch);
        }
        let is_last = header
            .uncompressed_offset
            .checked_add(u64::from(header.uncompressed_len))
            .is_some_and(|end| end == self.size);
        if is_last != *last_chunk {
            return Err(ProtoError::violation("chunk_last_flag"));
        }
        self.hasher.update(header.chunk_blake3.as_bytes());
        self.next_offset += u64::from(header.uncompressed_len);
        self.last_seen = is_last;
        self.chunks += 1;
        Ok(plaintext)
    }
}

/// 一帧待装配的 `DataChunk`：子头、帧头两个标志位与字节体。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawDataChunk<'a> {
    /// `48 B` 子头。
    pub header: &'a DataChunkHeader,
    /// 帧头 `Flags.bit0`（`COMPRESSED_ZSTD`）。
    pub compressed: bool,
    /// 帧头 `Flags.bit1`（`LAST_CHUNK`）。
    pub last_chunk: bool,
    /// 字节体（原样或 `zstd`）。
    pub body: &'a [u8],
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Hex64 {
        Hex64::from_hex(s).unwrap()
    }

    #[test]
    fn golden_hashes() {
        // 规格 01 §13：empty_file / gridyard_1chunk / zeros_then_gridyard_2chunk / three_chunks。
        let (root, hashes) = hash_file_chunks(b"", 65_536).unwrap();
        assert!(hashes.is_empty());
        assert_eq!(
            root,
            hex("af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262")
        );
        let (root, hashes) = hash_file_chunks(b"GridYard", 65_536).unwrap();
        assert_eq!(
            hashes,
            vec![hex(
                "3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a"
            )]
        );
        assert_eq!(
            root,
            hex("7f5d5606988c0cfa9854bb6c97c1fc09e6740eff78cc8eb0c8d9607aa78ae009")
        );
        let zeros = vec![0u8; 65_536];
        let mut data = zeros.clone();
        data.extend_from_slice(b"GridYard");
        let (root, hashes) = hash_file_chunks(&data, 65_536).unwrap();
        assert_eq!(
            hashes,
            vec![
                hex("3bdeaf8f8e98780b318106aafdc3ca257f73df123d97b69112b26044c91a7d56"),
                hex("3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a"),
            ]
        );
        assert_eq!(
            root,
            hex("d9e3c6b8f81b203acec6df0008b7f52e322b77a3546fabb146406e6b1cc6a92f")
        );
        let mut data = zeros.clone();
        data.extend_from_slice(&zeros);
        data.extend_from_slice(b"01234");
        let (root, hashes) = hash_file_chunks(&data, 65_536).unwrap();
        assert_eq!(
            hashes[2],
            hex("61738610d7030aa376060653747979c62a629adefcc14f1713527414e71a3a69")
        );
        assert_eq!(
            root,
            hex("9201b021134d2cffe2aa9685e63023c3fdeed28645e11a0cc6c944a27fb69d43")
        );
    }

    #[test]
    fn chunk_size_rules() {
        for bad in [
            0,
            65_535,
            65_537,
            68_000,
            4_194_305,
            u32::MAX,
            4_096,
            61_440,
        ] {
            assert_eq!(
                validate_chunk_size(bad).unwrap_err().code(),
                crate::error_code::ErrorCode::ProtocolViolation,
                "{bad}"
            );
        }
        for good in [65_536, 69_632, 1_048_576, 4_194_304] {
            assert!(validate_chunk_size(good).is_ok(), "{good}");
        }
        assert_eq!(chunk_count(0, 65_536).unwrap(), 0);
        assert_eq!(chunk_count(1, 65_536).unwrap(), 1);
        assert_eq!(chunk_count(65_536, 65_536).unwrap(), 1);
        assert_eq!(chunk_count(65_537, 65_536).unwrap(), 2);
        assert_eq!(expected_chunk_len(70_000, 65_536, 65_536).unwrap(), 4_464);
    }

    #[test]
    fn golden_data_chunk_subheader() {
        let h = DataChunkHeader {
            file_index: 0,
            uncompressed_offset: 0,
            uncompressed_len: 8,
            chunk_blake3: hex("3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a"),
        };
        let enc = h.encode();
        let mut want = String::from("00000000");
        want.push_str("0000000000000000");
        want.push_str("00000008");
        want.push_str("3c33193062386381a119dca5ba4a9cec6861c9aecadfe165efc27a5a9486170a");
        assert_eq!(enc.to_vec(), hex::decode(&want).unwrap());
        assert_eq!(DataChunkHeader::decode(&enc).unwrap(), h);
        assert_eq!(
            DataChunkHeader::decode(&enc[..47]).unwrap_err().code(),
            crate::error_code::ErrorCode::ProtocolViolation
        );
    }

    mod hex {
        pub fn decode(s: &str) -> Result<Vec<u8>, ()> {
            let b = s.as_bytes();
            let mut out = Vec::with_capacity(b.len() / 2);
            for pair in b.chunks(2) {
                let hi = char::from(pair[0]).to_digit(16).ok_or(())?;
                let lo = char::from(pair[1]).to_digit(16).ok_or(())?;
                out.push(u8::try_from(hi * 16 + lo).map_err(|_| ())?);
            }
            Ok(out)
        }
    }
}
