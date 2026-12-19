// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-proto` — GridYard 协议 v2（`docs/specs/01-proto-v2-wire-and-ack.md`、
//! `docs/specs/02-error-codes-and-trust-states.md`，均 `FROZEN (v1.0, 2026-12-19)`）。
//!
//! 纯逻辑 crate：`10 B` 帧头与定长 `31 B` `GYS2` 流头编解码、`MsgType` 码表、`Hello` 宽松协商、
//! `Len` 先检再分配、两级 BLAKE3 校验、逐块 `zstd` 与防炸弹解压、字符串错误码、四阶段 ACK 状态机、
//! 端点侧 `DEC-016` 守卫、SAS 派生与 R3 诊断模型。无网络 I/O、无 UI、无 `tokio`、无不安全代码。
//!
//! # 模块 → 规格章节
//!
//! | 模块 | 覆盖 |
//! | :--- | :--- |
//! | [`error_code`] / [`error`] | 02 §2.1–§2.2（53 个规范码与编码规则） |
//! | [`json_scalar`] | 01 §1.4（JSON 标量规则） |
//! | [`msg_type`] / [`frame`] | 01 §2、§4（帧头、解码次序与载荷上限、27 码位） |
//! | [`stream_header`] | 01 §3（流头、`StreamKind`、R1–R5、两级 `generation`） |
//! | [`control`] / [`manifest`] | 01 §5–§6（`Hello` 协商、控制帧字段契约、`manifest_id`） |
//! | [`data`] / [`compress`] | 01 §7（子头、块长、两级哈希、`zstd` 与解压防线） |
//! | [`generation`] | 01 §8（四条硬拒绝不变量与登记表） |
//! | [`state_machine`] | 01 §9–§10（18 行转移表、三段计数） |
//! | [`chat_guard`] / [`gate`] | 01 §3 R4–R5 与 §12（`DEC-016` 端点侧守卫） |
//! | [`sas`] | 02 §3.3（6 位 SAS 派生） |
//! | [`r3`] | 02 §5（R3 诊断 Schema） |
//!
//! 共享 JSON 契约夹具位于 `tests/fixtures/`（规格 01 §13 / 02 §6），由集成测试逐向量断言。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod chat_guard;
pub mod compress;
pub mod control;
pub mod data;
pub mod error;
pub mod error_code;
pub mod frame;
pub mod gate;
pub mod generation;
pub mod json_scalar;
pub mod manifest;
pub mod msg_type;
pub mod r3;
pub mod sas;
pub mod state_machine;
pub mod stream_header;

pub use error::ProtoError;
pub use error_code::{ALIASES, ErrorCode, ErrorLayer, resolve_alias};
pub use json_scalar::{FixedHex, Hex64, SessionId};
