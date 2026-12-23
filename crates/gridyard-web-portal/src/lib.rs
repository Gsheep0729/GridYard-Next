// SPDX-License-Identifier: MIT OR Apache-2.0
//! `gridyard-web-portal` — 本地 Web 门户**服务端契约**（`WP-05`，规格 `04` §1 / `02` §2.2，`FROZEN v1.1`）。
//!
//! 只交付 `HTTP` / `WS` 层与流式端点：`axum 0.8` + `rcgen 0.13` + `rustls 0.23` 本地自签 `HTTPS`
//! （私钥持久化）、分级指纹核验、一次性 6 位 `PIN` 与逐会话 `256-bit` 令牌、冻结路由表、
//! `M3A-HTTP-TE-CL-001` 全路由拒 `Transfer-Encoding`、`gridyard-portal.v1` 子协议 `WS`、
//! `10 min` 限时 `HTTP` 兼容档，以及经 `gridyard-fs-atomic` 的无覆盖流式落盘。手机门户前端页面随
//! `WP-08`（`Phase 1-β`）落地，本 crate 只含最小可用的服务端注入页面。
//!
//! # 模块 → 规格章节
//!
//! | 模块 | 覆盖 |
//! | :--- | :--- |
//! | [`config`] / [`error`] | `04` §1.3–§1.7 常量；`02` §2.2 `portal-auth` 规范码 |
//! | [`clock`] | 时限口径（`test-util` 下可注入推进） |
//! | `tls_cert` | `04` §1.2；`03` §2 `web-portal/tls-key.pem` |
//! | `auth` | `04` §1.3；`03` §7.4 `secrets.json` |
//! | `node` | 门户 Actor、共享服务、[`start_portal`] / [`Portal`] |
//! | `server` / `compat` | `04` §1.4 `TLS` 握手限流；§1.5 兼容档监听 |
//! | `routes` / `pages` | `04` §1.1、§1.2、§1.4、§1.6 |
//! | `upload` / `ws` | `04` §1.7；§1.4 WebSocket |
//!
//! # 边界纪律
//!
//! - **终点诚实**：本地桌面端自身即 Web 互传的应用层终点；一期不支持浏览器断点续传。
//! - **零泄露**：任何响应、页面与日志不得出现 `Debug` 字符串、堆栈回溯、内部函数名、环境变量、
//!   `PIN` / `Token` / 私钥或私有绝对路径；日志必须脱敏 `Sec-WebSocket-Protocol` 与 `Bearer`。
//! - **原子发布**：落盘只走 `gridyard-fs-atomic`（`name (n)` 避让与 `DiskPublishUnsupportedFs`
//!   fail-closed），严禁 `hard_link + remove` 直调。
//! - **自有状态文件**：`secrets.json` 经 `replace_owned_state_file()` 原子替换（`DEC-020` 授权扩展，
//!   调用点带 `#[allow(clippy::disallowed_methods, reason = "DEC-020 …")]`，全 crate 唯一）；`web-portal/tls-key.pem`
//!   不在该 API 白名单内（`Oracle S5(c)` 要求拒绝），只做一次 `create_new(true)` + `0600` + `fsync`
//!   的独占创建，私钥永不替换（`IP` 变化重签时沿用同一私钥）。
//! - **取消安全**：全部后台任务登记 `TaskTracker`；`select!` 分支取消安全或确定性拆除流；
//!   停机时 `2 s` 内有界停监听并汇合，0 孤儿任务。
//! - **核壳解耦**：本 crate 不依赖任何 `GUI` crate；所有裁决（路径、来源、凭据、覆盖避让）留在 `Rust` 后端。
//!
//! # 快速上手（`gridyard-core` 集成）
//!
//! ```no_run
//! use gridyard_web_portal::{PortalConfig, PortalEvent, start_portal};
//!
//! # async fn demo() -> Result<(), gridyard_web_portal::PortalError> {
//! let config = PortalConfig {
//!     app_data_dir: "/home/me/.local/share/gridyard".into(),
//!     listen_port: 8443,
//!     bind_ip: "0.0.0.0".parse().expect("ip"),
//!     receive_dir: "/home/me/Downloads/GridYard".into(),
//!     allowed_hosts: vec![],
//!     lan_addrs: vec!["192.168.1.20".parse().expect("ip")],
//!     host_local_name: Some("desk".to_owned()),
//!     compat_listen_port: 8080,
//! };
//! let mut portal = start_portal(config).await?;
//! let info = portal.info().clone();               // 地址、完整 64-hex 指纹、端口
//! let handle = portal.handle();                    // 可克隆给桌面 UI
//! let pin = handle.current_pin().await?;           // 仅供桌面端显示
//! // 读取当前 PIN 之后立即从内存丢弃 `pin`，不要写入日志或事件。
//! while let Ok(event) = portal.events().recv().await {
//!     match event {
//!         PortalEvent::PinLocked { locked_until_ms } => { /* 桌面锁事件回调 */ }
//!         PortalEvent::UploadCompleted { file_name, bytes, .. } => { /* 通知 */ }
//!         PortalEvent::Stopped => break,
//!         _ => {}
//!     }
//! }
//! # let _ = (info, pin);
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod clock;
pub mod config;
pub mod error;
pub mod handle;

mod auth;
mod compat;
mod node;
mod pages;
mod random;
mod routes;
mod server;
mod tls_cert;
mod upload;
mod ws;

#[cfg(feature = "test-util")]
pub mod test_support;

#[cfg(test)]
pub(crate) mod testutil;

pub use config::{PortalConfig, PortalInfo};
pub use error::PortalError;
pub use handle::{CompatStatus, PortalEvent, PortalHandle};
pub use node::{Portal, start_portal};
