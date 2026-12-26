// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-core` — 组合根（`WP-06`，规格 `03` §9 / `01` §10 / `02` §3.3，`FROZEN v1.1`）。
//!
//! Tokio Actor 组合根：以有界 `mpsc` + `oneshot` 统一编排 [`gridyard_storage`]（先取 `OS` 单实例锁 →
//! 信任库 → 历史库 → 兼容日志）、[`gridyard_net`] 与 [`gridyard_web_portal`]。前端只提交用户意图
//! （[`CoreCommand`]）并渲染脱敏状态快照（[`CoreEvent`]）；路径安全、接收授权、信任与配对裁决、
//! 会话终态裁决一律留在本 crate 与后端执行。
//!
//! | 模块 | 覆盖 |
//! | :--- | :--- |
//! | [`logging`] | 零依赖脱敏 `tracing` 层与 [`RedactingLogSink`]（`tracing-subscriber` 未缓存） |
//! | [`config`] / [`error`] | 启动配置与组合根错误 |
//! | [`dto`] | 脱敏 `Command` / `Event` 契约（`u64` 十进制字符串）与共享夹具 |
//! | [`pairing`] | 6 位 `SAS` 配对闸门（单错即断、连错 3 次冷却 `60 s`，`02` §3.3） |
//! | [`fanout`] | 12 选 10 隐私隔离群发调度与零披露审计（`01` §10） |
//! | [`trust_gate`] | 信任库裁决 → 传输层闸门（fail-closed） |
//! | [`ledger`] | 传输代次、续传与硬终态台账及存储行转换 |
//! | [`shutdown`] | 四阶段有序停机收据（时间戳严格单调、0 孤儿任务） |
//!
//! # 边界纪律
//!
//! - **零巨型锁**：禁止 `Arc<Mutex<AppState>>` 贯穿异步 `IO`，禁止跨 `.await` 持 `std::sync::Mutex`。
//! - **未受信零投递**：对端未入 `TrustedMatch` 前，严禁业务帧投递、通知与落库。
//! - **脱敏 `DTO`**：全部 `u64` 为十进制字符串；错误码严格取自 `gridyard_proto::ErrorCode`
//!   （与 `error_codes.v1.json` 夹具同一集合）。

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod config;
pub mod dto;
pub mod error;
pub mod fanout;
pub mod ledger;
pub mod logging;
pub mod pairing;
mod pairing_actor;
pub mod runtime;
pub mod shutdown;
pub mod trust_gate;
pub mod wave2;

pub use config::{CoreConfig, WebPortalSettings};
pub use dto::{
    BackupSummaryDto, BackupSummaryPreferencesDto, BroadcastBatch, BroadcastStartResult,
    CoreCommand, CoreEvent, DtoFile, DtoKnownPeer, DtoReceivedFile, DtoRecentConversation,
    DtoTarget, DtoTimelineFileItem, DtoTimelineItem, MAX_KNOWN_PEERS, MAX_PEER_ALIAS_BYTES,
    RelayInviteRoleDto, WebPortalAction,
};
pub use error::CoreError;
pub use fanout::{FanoutPlan, FanoutSession, FanoutTarget, Leakage};
pub use ledger::{
    IncomingRegistration, LedgerChange, SessionRecord, TransferLedger, rows, terminal_state_of,
    tier_of, web_recv_rows,
};
pub use logging::RedactingLogSink;
pub use pairing::{PairingAction, PairingError, PairingGate, PairingRole, SasInput};
pub use runtime::{
    CORE_CHANNEL_CAPACITY, CoreHandle, CoreRequest, CoreRuntime, DesktopStartOptions,
};
pub use shutdown::ShutdownReport;
