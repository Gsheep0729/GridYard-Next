// SPDX-License-Identifier: MIT OR Apache-2.0
//! 集成测试共用工具：夹具读取、hex 与数值解析、确定性 PRNG。
#![allow(dead_code)]

use serde_json::Value;

/// 全部夹具的冻结标记。
pub const FROZEN: &str = "FROZEN (v1.1, 2026-12-20)";

/// 读取并解析一个夹具，同时断言顶层结构 `{ "schemaVersion": 1, "frozen": ... }`。
pub fn load(path: &str) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let doc: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {path}: {e}"));
    assert_eq!(doc["schemaVersion"], 1, "{path}: schemaVersion");
    assert_eq!(doc["frozen"], FROZEN, "{path}: frozen");
    doc
}

/// `doc["vectors"]`。
pub fn vectors(doc: &Value) -> &Vec<Value> {
    doc["vectors"]
        .as_array()
        .unwrap_or_else(|| panic!("missing vectors array"))
}

/// 严格小写 hex 解码。
pub fn hex_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    assert!(b.len().is_multiple_of(2), "odd hex length");
    fn val(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("non-lowercase-hex byte {c}"),
        }
    }
    b.chunks(2).map(|p| (val(p[0]) << 4) | val(p[1])).collect()
}

/// 小写 hex 编码。
pub fn hex_str(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 夹具中的 u64：JSON 整数或十进制字符串。
pub fn num(v: &Value) -> u64 {
    match v {
        Value::Number(n) => n.as_u64().unwrap_or_else(|| panic!("not a u64: {v}")),
        Value::String(s) => s
            .parse()
            .unwrap_or_else(|_| panic!("not a decimal string: {v}")),
        _ => panic!("not a number: {v}"),
    }
}

/// 夹具中的 u32。
pub fn num32(v: &Value) -> u32 {
    u32::try_from(num(v)).unwrap_or_else(|_| panic!("not a u32: {v}"))
}

/// `0x` 前缀十六进制或十进制字符串。
pub fn num_hex(s: &str) -> u64 {
    match s.strip_prefix("0x") {
        Some(h) => u64::from_str_radix(h, 16).unwrap_or_else(|_| panic!("bad hex {s}")),
        None => s.parse().unwrap_or_else(|_| panic!("bad decimal {s}")),
    }
}

/// `0x` 前缀十六进制 → `u16`。
pub fn num_hex16(s: &str) -> u16 {
    u16::try_from(num_hex(s)).unwrap_or_else(|_| panic!("not a u16: {s}"))
}

/// xorshift64*：小型确定性 PRNG（固定种子，不新增依赖）。
pub struct XorShift64Star {
    state: u64,
}

impl XorShift64Star {
    /// 以非零种子构造。
    pub fn new(seed: u64) -> Self {
        assert!(seed != 0, "xorshift seed must be non-zero");
        Self { state: seed }
    }

    /// 下一个 64 位随机数。
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// `[0, n)` 内的随机数。
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0);
        self.next_u64() % n
    }

    /// 随机字节（取高位，质量优于低位）。
    pub fn byte(&mut self) -> u8 {
        u8::try_from(self.next_u64() >> 56).unwrap()
    }

    /// 随机位位置 `[0, bits)`。
    pub fn bit(&mut self, bits: u64) -> u64 {
        self.below(bits)
    }

    /// `len` 个随机字节。
    pub fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
}
