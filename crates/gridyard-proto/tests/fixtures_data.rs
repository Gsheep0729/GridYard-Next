// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格共享夹具 `data_chunk.v1.json` 与 `blake3_root.v1.json` 的逐向量断言（规格 01 §6、§7、§13）：
//! 子头、块长规则、两级哈希、`zstd` 解压防线（膨胀炸弹）与金标准 `body` 的解压互通。
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr
)]
#![forbid(unsafe_code)]

mod common;

use common::*;
use gridyard_proto::compress::{
    ChunkBody, compress_chunk, decompress_chunk, should_skip_compression,
};
use gridyard_proto::data::{
    ChunkAssembler, DataChunkHeader, RawDataChunk, blake3_root_from_hashes, chunk_count,
    expected_chunk_len, hash_file_chunks,
};
use gridyard_proto::error::ProtoError;
use gridyard_proto::frame::{Frame, MAX_DATA_PAYLOAD, PROTO_VER_1_0};
use gridyard_proto::json_scalar::Hex64;
use gridyard_proto::manifest::ManifestCore;
use gridyard_proto::msg_type::MsgType;
use serde_json::Value;

const DATA: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/data_chunk.v1.json"
);
const ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/blake3_root.v1.json"
);
const SUBHEADER: usize = 48;

fn code_of(e: &ProtoError) -> String {
    e.code().to_string()
}

/// 夹具中的块描述 → `(子头, 压缩标志, LAST_CHUNK 标志, 字节体)`。
struct ChunkSpec {
    header: DataChunkHeader,
    compressed: bool,
    last_chunk: bool,
    body: Vec<u8>,
}

fn spec(v: &Value, file_index: u32, golden_hash: Option<Hex64>) -> ChunkSpec {
    let body = hex_bytes(v["body"].as_str().unwrap());
    let flags = num_hex16(v["flags"].as_str().unwrap());
    let compressed = flags & 0x0001 != 0;
    let last_chunk = flags & 0x0002 != 0;
    let len = num32(&v["uncompressed_len"]);
    // 子头哈希优先级：向量显式指定（用于摘要不符向量）> 金标准 > 按明文实算。
    let hash = v
        .get("chunk_blake3")
        .map(|h| Hex64::from_hex(h.as_str().unwrap()).unwrap())
        .or(golden_hash)
        .unwrap_or_else(|| {
            let plaintext: Vec<u8> = if compressed {
                decompress_chunk(&body, len).unwrap_or_else(|_| body.clone())
            } else {
                body.clone()
            };
            DataChunkHeader::hash_of(&plaintext)
        });
    ChunkSpec {
        header: DataChunkHeader {
            file_index,
            uncompressed_offset: num(&v["offset"]),
            uncompressed_len: len,
            chunk_blake3: hash,
        },
        compressed,
        last_chunk,
        body,
    }
}

#[test]
fn data_chunk_vectors() {
    let doc = load(DATA);
    let (mut golden, mut positive, mut negative, mut bombs) = (0usize, 0, 0, 0);
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let input = &v["input"];
        let expect = &v["expect"];
        let size = num(&input["size"]);
        let chunk_size = num32(&input["chunk_size"]);
        let file_index = num32(&input["file_index"]);
        let assembler_index = num32(
            input
                .get("assembler_file_index")
                .unwrap_or(&input["file_index"]),
        );
        let golden_hash = expect
            .get("chunkBlake3")
            .map(|h| Hex64::from_hex(h.as_str().unwrap()).unwrap());
        let result = (|| -> Result<(Vec<u8>, Hex64, DataChunkHeader), ProtoError> {
            let mut assembler = ChunkAssembler::new(assembler_index, size, chunk_size)?;
            if let Some(prior) = input.get("prior").and_then(Value::as_array) {
                for p in prior {
                    let ps = spec(p, assembler_index, None);
                    let raw = RawDataChunk {
                        header: &ps.header,
                        compressed: ps.compressed,
                        last_chunk: ps.last_chunk,
                        body: &ps.body,
                    };
                    assembler
                        .ingest(&raw)
                        .unwrap_or_else(|e| panic!("{name}: prior chunk: {e}"));
                }
            }
            let cs = spec(input, file_index, golden_hash);
            let payload = chunk_payload(&cs);
            if let Some(fh) = expect.get("frameHeaderHex") {
                let frame =
                    Frame::encode(PROTO_VER_1_0, MsgType::DataChunk, flags_of(input), &payload)
                        .unwrap_or_else(|e| panic!("{name}: frame encode: {e}"));
                assert_eq!(
                    hex_str(&frame[..10]),
                    fh.as_str().unwrap(),
                    "{name}: frame header"
                );
                if let Some(sh) = expect.get("subheaderHex") {
                    assert_eq!(
                        hex_str(&frame[10..58]),
                        sh.as_str().unwrap(),
                        "{name}: subheader"
                    );
                }
                assert_eq!(frame.len(), 10 + 48 + cs.body.len());
            }
            let raw = RawDataChunk {
                header: &cs.header,
                compressed: cs.compressed,
                last_chunk: cs.last_chunk,
                body: &cs.body,
            };
            let plaintext = assembler.ingest(&raw)?;
            Ok((plaintext, assembler.root(), cs.header))
        })();
        if let Some(want) = expect.get("error") {
            let err = result.unwrap_err();
            assert_eq!(code_of(&err), want.as_str().unwrap(), "{name}");
            negative += 1;
            if name.starts_with("zstd") {
                bombs += 1;
            }
        } else {
            let (plaintext, root, header) =
                result.unwrap_or_else(|e| panic!("{name}: valid chunk rejected: {e}"));
            assert_eq!(
                u64::try_from(plaintext.len()).unwrap(),
                num(&expect["plaintextLen"]),
                "{name}"
            );
            if let Some(h) = &golden_hash {
                assert_eq!(header.chunk_blake3, *h, "{name}: chunk_blake3");
                assert_eq!(
                    DataChunkHeader::hash_of(&plaintext),
                    *h,
                    "{name}: hash of plaintext"
                );
            }
            if let Some(r) = expect.get("fileBlake3Root") {
                assert_eq!(
                    root.to_hex_string(),
                    r.as_str().unwrap(),
                    "{name}: file blake3_root"
                );
            }
            positive += 1;
        }
        if v["golden"] == Value::Bool(true) {
            golden += 1;
        }
    }
    // 合计 2 金标准 / 9 正向 / 35 负向（其中 zstd 相关 10 条）。
    assert_eq!((golden, positive, negative, bombs), (2, 9, 35, 10));
}

fn flags_of(input: &Value) -> u16 {
    num_hex16(input["flags"].as_str().unwrap())
}

fn chunk_payload(cs: &ChunkSpec) -> Vec<u8> {
    let mut payload = Vec::with_capacity(SUBHEADER + cs.body.len());
    payload.extend_from_slice(&cs.header.encode());
    payload.extend_from_slice(&cs.body);
    payload
}

#[test]
fn blake3_root_vectors() {
    let doc = load(ROOT);
    // manifest_id 样例：清单核心 JSON（250 B）→ BLAKE3。
    let mid = &doc["manifestId"];
    let input = mid["input"].as_str().unwrap();
    assert_eq!(input.len(), 250);
    let core = ManifestCore::from_json(input.as_bytes()).unwrap();
    assert_eq!(core.to_json().unwrap(), input.as_bytes());
    assert_eq!(
        core.manifest_id().unwrap().to_hex_string(),
        mid["expect"].as_str().unwrap()
    );
    assert_eq!(mid["golden"], Value::Bool(true));
    let (mut golden, mut positive, mut negative) = (1usize, 0usize, 0usize);
    for v in vectors(&doc) {
        let name = v["name"].as_str().unwrap();
        let chunk_size = num32(&v["input"]["chunk_size"]);
        let chunks: Vec<Vec<u8>> = v["input"]["chunks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| hex_bytes(c.as_str().unwrap()))
            .collect();
        let mut data = Vec::new();
        for c in &chunks {
            data.extend_from_slice(c);
        }
        let result = hash_file_chunks(&data, chunk_size);
        if let Some(want) = v["expect"].get("error") {
            assert_eq!(
                code_of(&result.unwrap_err()),
                want.as_str().unwrap(),
                "{name}"
            );
            negative += 1;
        } else {
            let (root, hashes) = result.unwrap_or_else(|e| panic!("{name}: {e}"));
            let want: Vec<Hex64> = v["expect"]["chunkBlake3"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| Hex64::from_hex(h.as_str().unwrap()).unwrap())
                .collect();
            assert_eq!(hashes, want, "{name}: chunk hashes");
            let want_root = v["expect"]["blake3Root"].as_str().unwrap();
            if want_root == "CONSISTENCY" {
                assert_eq!(
                    root,
                    blake3_root_from_hashes(&want),
                    "{name}: root composition"
                );
            } else {
                assert_eq!(root.to_hex_string(), want_root, "{name}: blake3_root");
            }
            // 块数与 ceil(size / chunk_size) 一致。
            assert_eq!(
                u64::try_from(hashes.len()).unwrap(),
                u64::from(chunk_count(u64::try_from(data.len()).unwrap(), chunk_size).unwrap()),
                "{name}: chunk count"
            );
            positive += 1;
            if v["golden"] == Value::Bool(true) {
                golden += 1;
            }
        }
    }
    assert_eq!((golden, positive, negative), (6, 6, 2));
}

#[test]
fn golden_zstd_body_interops() {
    // 规格 §13：gridyard_x64.zstd 的 body（29 B，zstd CLI v1.5.5 -1 产出）解压互通。
    let doc = load(DATA);
    let v = vectors(&doc)
        .iter()
        .find(|v| v["name"] == "gridyard_x64.zstd")
        .unwrap();
    let body = hex_bytes(v["input"]["body"].as_str().unwrap());
    assert_eq!(body.len(), 29);
    let plaintext = decompress_chunk(&body, 512).unwrap();
    assert_eq!(plaintext, b"GridYard".repeat(64));
    assert_eq!(
        DataChunkHeader::hash_of(&plaintext).to_hex_string(),
        v["expect"]["chunkBlake3"].as_str().unwrap()
    );
    assert_eq!(
        blake3_root_from_hashes(&[DataChunkHeader::hash_of(&plaintext)]).to_hex_string(),
        v["expect"]["fileBlake3Root"].as_str().unwrap()
    );
    // 本端 zstd 1 级压缩 → 本端解压：结果等价（压缩输出字节不是金标准）。
    let ours = compress_chunk(&plaintext).unwrap();
    assert!(matches!(ours, ChunkBody::Zstd(_)));
    assert_eq!(decompress_chunk(&ours.into_body(), 512).unwrap(), plaintext);
}

#[test]
fn zstd_bombs_never_over_allocate() {
    // 4 MiB 零的 zstd 帧（< 1 KiB）声称极小长度、以及声称大于实际长度：均 ProtocolViolation，
    // 且输出缓冲只按 uncompressed_len 分配（见 data_chunk 夹具的 zstd_* 向量）。
    let zeros = vec![0u8; 4_194_304];
    let body = match compress_chunk(&zeros).unwrap() {
        ChunkBody::Zstd(b) => b,
        ChunkBody::Raw(_) => panic!("zeros must compress"),
    };
    assert!(body.len() < 1_024);
    for claim in [0u32, 1, 16, 4_096, 65_536, 1_048_576, 4_194_303] {
        assert_eq!(
            code_of(&decompress_chunk(&body, claim).unwrap_err()),
            "ProtocolViolation",
            "claim {claim}"
        );
    }
    for claim in [4_194_305, u32::MAX] {
        assert_eq!(
            code_of(&decompress_chunk(&body, claim).unwrap_err()),
            "ProtocolViolation",
            "claim {claim}"
        );
    }
    let exact = decompress_chunk(&body, 4_194_304).unwrap();
    assert_eq!(exact, zeros);
    // 非法输入一律拒绝。
    for bad in [&b""[..], b"not zstd", b"\x28\xb5\x2f\xfd", &[0u8; 64][..]] {
        assert_eq!(
            code_of(&decompress_chunk(bad, 16).unwrap_err()),
            "ProtocolViolation"
        );
    }
    assert_eq!(u64::from(MAX_DATA_PAYLOAD), 48 + 4_194_304);
    assert_eq!(expected_chunk_len(70_000, 65_536, 65_536).unwrap(), 4_464);
}

#[test]
fn skip_list_and_fallback() {
    assert!(should_skip_compression("a/b/c.JPG", b""));
    assert!(should_skip_compression("plain.bin", b"\x89PNG\r\n\x1a\n"));
    assert!(!should_skip_compression("plain.bin", b"hello"));
    assert!(!should_skip_compression("photo.jpg.bak", b"hello"));
    assert!(should_skip_compression("x.ISO", &[0u8; 0x8006]));
    // 不可压缩数据回退原样；可压缩数据用 zstd。
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let random: Vec<u8> = (0..65_536)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            u8::try_from(state >> 56).unwrap()
        })
        .collect();
    assert!(matches!(
        compress_chunk(&random).unwrap(),
        ChunkBody::Raw(_)
    ));
    assert!(matches!(
        compress_chunk(&vec![0u8; 65_536]).unwrap(),
        ChunkBody::Zstd(_)
    ));
}
