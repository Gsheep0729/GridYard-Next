// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-net` — GridYard 原生 P2P 传输层（`WP-04`，规格 `01` / `02` / `03`，`FROZEN v1.1`）。
//!
//! 纯传输 crate：无 UI、无 `tauri` / `wry`、无不安全代码、零公网出口。线编码、状态机与守卫全部
//! 复用 [`gridyard_proto`]；本 crate 只做真实 I/O 编排：
//!
//! | 模块 | 覆盖 |
//! | :--- | :--- |
//! | [`tls`] | `TransportStream`：`TLS 1.3` `RFC 7250` 双向 `RPK` 连接（`T0` 直连或 `T2` 中继腿之上） |
//! | [`config`] | `NetConfig` 与 `OPEN-03` 连通引擎参数初值 |
//! | [`api`] | 与组合根 `gridyard-core` 的唯一边界：[`NetCommand`] / [`NetEvent`] / [`NetHandle`] |
//! | [`error`] | [`NetError`]（规范错误码 + 脱敏说明） |
//! | `disco` | `UDP` 双脉冲发现：无流头 `10 B` 数据报、有界响应，只产出未认证候选线索 |
//! | `relay` | 临时 Peer Relay 宿主：双角色一次性 `HMAC` 票据、`TTL` / 配额、纯密文盲转发 |
//! | `r3` | `T4` 诊断：只导出本次授权范围内实测的 `UDP` / `TLS` 事实，不推断根因 |
//! | [`tap`] | `OutboundTap`：显式注入的出站明文帧记录器（默认 `None`，零记录） |
//! | [`NetNode`] | 节点组合根：监听、命令分发、事件回执、停机汇合 |
//! | [`audit`] | 测试 / 审计护栏（仅 `audit-guard` feature 或 `#[cfg(test)]`） |
//!
//! # 边界纪律
//!
//! - **信任闸门**：对端公钥未获 `TrustedMatch` 前，连接上只放行 `Hello` / `SessionOpen` /
//!   `SessionAccept` / `PairReq` / `PairRsp`；其余业务帧与 `FileData` / `Chat` 流头一律丢弃并计数，
//!   零投递。信任裁决不在此处落盘：节点以 [`api::NetEvent::AuthorizePeer`] 向组合根索取裁决。
//! - **`DEC-016` 端点侧守卫**：中继路径（本端层级或对端 `SessionOpen.path_tier` 任一为中继）拒开 /
//!   重置 `Chat` 流并丢弃聊天帧，由 [`gridyard_proto::chat_guard::RelayChatGuard`] 在连接级执行。
//! - **取消安全**：每个 `tokio::select!` 分支要么只调用保留部分读写进度的帧封装，要么在取消时
//!   确定性拆除受影响流；全部后台任务登记 `TaskTracker`，停机按「停接入 → 有界汇合」收敛。
//! - **零公网出口**：不做任何 `DNS` 解析，不访问 `STUN` / 公网中继；探测仅面向调用方显式给出的
//!   地址候选，包速率与单次超时受 [`config::EngineParams`] 约束。
//!
//! # 并发模型
//!
//! 节点内没有贯穿异步 I/O 的巨型 `Arc<Mutex<AppState>>`：命令分发（`node`）、每条连接的帧闸门与
//! 代次登记（`session`）、每个传输会话的收发流水线（`transfer`）、中继宿主与发现各自是独立任务，
//! 经有界 `mpsc` / `oneshot` 通信；文件 I/O 全部在 `spawn_blocking` 中执行。
//!
//! [`audit`]: crate::audit
//! [`NetNode`]: crate::NetNode

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod api;
#[cfg(any(test, feature = "audit-guard"))]
pub mod audit;
pub mod config;
pub mod error;
pub mod tls;

mod coord_client;
mod counters;
mod disco;
mod framing;
mod identity;
mod link;
mod node;
mod r3;
mod relay;
mod session;
pub mod tap;
mod tasks;
mod transfer;
mod util;

pub use api::{
    DiscoveredPeer, NetCommand, NetEvent, NetHandle, PeerId, SasExporter, TransferDecision,
    TransferStart, TrustGate,
};
pub use config::{EngineParams, NetConfig};
pub use error::NetError;
pub use node::NetNode;

pub use tls::TransportStream;
