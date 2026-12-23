// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户句柄、事件与兼容档状态——组合根（`gridyard-core`）控制门户的唯一入口。
//!
//! 句柄方法全部是异步请求：内部经有界 `mpsc` 把 [`PortalCommand`] 交给门户 Actor，`oneshot` 回执。
//! 门户向外的状态变化（`PIN` 锁定 / 解锁、吊销、上传结果、证书重签、兼容档开关）经
//! `tokio::sync::broadcast` 以 [`PortalEvent`] 广播，桌面端据此呈现锁事件与警示条。
//!
//! # 使用要点
//!
//! - [`PortalHandle::subscribe`] 的接收器只能收到**订阅之后**的事件；`Started` 事件随
//!   [`crate::Portal::events`] 一并交付。
//! - 全部句柄克隆被丢弃后门户自行停机（命令通道关闭）。
//! - 句柄方法在门户停机后一律返回 [`PortalError::stopped`]，绝不 panic。

use std::net::IpAddr;

use tokio::sync::{broadcast, mpsc, oneshot};

use crate::config::PortalInfo;
use crate::error::PortalError;

/// `HTTP` 兼容档状态（开启状态**不落库**，重启后恒为关闭）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatStatus {
    /// 是否正在监听明文 `HTTP`。
    pub enabled: bool,
    /// 明文监听端口。
    pub port: Option<u16>,
    /// 到期自动关闭时刻（Unix 纪元毫秒）。
    pub expires_at_ms: Option<u64>,
}

impl CompatStatus {
    /// 兼容档关闭时的状态。
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            enabled: false,
            port: None,
            expires_at_ms: None,
        }
    }
}

/// 门户向桌面端 / 测试广播的事件（全部脱敏：绝不含 `PIN` 数值、令牌、私钥或绝对路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalEvent {
    /// 门户已启动 / 换端口后的对外信息。
    Started {
        /// 对外信息。
        info: PortalInfo,
    },
    /// 证书重签（`IP` 变化，私钥不变）；须重新核对指纹。
    CertificateReSigned {
        /// 新指纹（64 位小写 hex）。
        fingerprint_hex: String,
    },
    /// 连续错 `PIN` 达上限：锁定 `60 s` 并轮换令牌（桌面锁事件回调）。
    PinLocked {
        /// 解锁时刻（Unix 纪元毫秒）。
        locked_until_ms: u64,
    },
    /// 锁定到期。
    PinUnlocked,
    /// 某会话通过 `PIN` 验证并获发令牌（一次性 `PIN` 已消费并换发新 `PIN`，新值经句柄读取）。
    /// `verified` 仅在分级指纹核验一致时为 `true`；为 `false` 的会话全程标「加密·未核验」。
    SessionAuthorized {
        /// 是否已核验指纹。
        verified: bool,
    },
    /// 桌面端一键换 `PIN` / 换端口 / 一键吊销已完成。
    ControlApplied {
        /// 变化后的对外信息。
        info: PortalInfo,
    },
    /// 一次上传完成并已无覆盖发布。
    UploadCompleted {
        /// 最终文件名（含 `name (n)` 避让）。
        file_name: String,
        /// 字节数。
        bytes: u64,
        /// 内容 `SHA-256`（64 位小写 hex）。
        sha256_hex: String,
    },
    /// 上传中止（断连 / 吊销 / `PIN` 锁定 / 失败）；`.part` 已在 `≤ 500 ms` 内清理。
    UploadAborted {
        /// 规范错误码。
        error_code: &'static str,
        /// 清理耗时（毫秒）。
        cleanup_ms: u64,
    },
    /// `HTTP` 兼容档已开启（仅 `HTTPS` 路由 `POST /compat` 精确确认后）。
    CompatEnabled {
        /// 明文端口。
        port: u16,
        /// 到期时刻（Unix 纪元毫秒）。
        expires_at_ms: u64,
    },
    /// `HTTP` 兼容档已关闭（到期自动 / 手动 / 停机）。
    CompatDisabled,
    /// 门户已停止监听。
    Stopped,
}

/// 组合根发给门户 Actor 的命令（由 [`PortalHandle`] 的方法构造，业务代码不直接使用）。
#[derive(Debug)]
pub enum PortalCommand {
    /// 一键吊销全部 Web 会话：`generation + 1` + 令牌轮换 + `WS_CLOSE_GRACE_MS` 内关闭全部 `WS`。
    RevokeAllSessions {
        /// 回执被吊销的会话数。
        reply: oneshot::Sender<u64>,
    },
    /// 一键换 `PIN`（新 `PIN` ≠ 旧 `PIN`；旧 `PIN` 立即作废）。
    RotatePin {
        /// 回执新的当前 `PIN`（仅供桌面端显示）。
        reply: oneshot::Sender<Result<String, PortalError>>,
    },
    /// 读取当前 `PIN`（仅供桌面端显示）。
    CurrentPin {
        /// 回执。
        reply: oneshot::Sender<Result<String, PortalError>>,
    },
    /// 读取兼容档当前 `PIN`（仅供桌面端在兼容档开启期间显示；兼容档关闭时回执错误）。
    CurrentCompatPin {
        /// 回执。
        reply: oneshot::Sender<Result<String, PortalError>>,
    },
    /// 读取当前对外信息。
    Info {
        /// 回执。
        reply: oneshot::Sender<PortalInfo>,
    },
    /// 一键换端口：有界停监听后以新端口重启（私钥不变，证书按需重签）。
    ChangePort {
        /// 新端口（`1024..=65535`）；仅 `test-util` 在回环监听上另接受 `0`（内核原子分配）。
        port: u16,
        /// 回执新的对外信息。
        reply: oneshot::Sender<Result<PortalInfo, PortalError>>,
    },
    /// 本机地址变化：按新 `LAN IP` / `<host>.local` 重签证书（同一私钥）并刷新 `Host` 白名单与访问地址。
    UpdateAddresses {
        /// 新的全部 `LAN IP`。
        lan_addrs: Vec<IpAddr>,
        /// 新的 `<host>.local`（`None` 表示不再写入 `SAN`）。
        host_local_name: Option<String>,
        /// 回执新的对外信息。
        reply: oneshot::Sender<Result<PortalInfo, PortalError>>,
    },
    /// 开启 `HTTP` 兼容档（须精确确认串；独立 `PIN` / 令牌域；`COMPAT_HTTP_MAX_MS` 到点自动关闭）。
    EnableCompatHttp {
        /// 精确确认串。
        confirmation: String,
        /// 回执兼容档状态。
        reply: oneshot::Sender<Result<CompatStatus, PortalError>>,
    },
    /// 手动关闭 `HTTP` 兼容档并作废其全部 `PIN` / 令牌。
    DisableCompatHttp {
        /// 回执。
        reply: oneshot::Sender<Result<(), PortalError>>,
    },
    /// 查询兼容档状态。
    CompatStatus {
        /// 回执。
        reply: oneshot::Sender<CompatStatus>,
    },
    /// 运行期切换兼容发布模式开关（默认关闭；仅显式开启后才走 `publish_compat_journaled`）。
    SetCompatPublishMode {
        /// `true` = 开启非原子兼容发布（写意图日志），`false` = 恢复默认无覆盖原子发布。
        enabled: bool,
        /// 回执。
        reply: oneshot::Sender<()>,
    },
    /// 查询当前兼容发布模式开关。
    CompatPublishMode {
        /// 回执。
        reply: oneshot::Sender<bool>,
    },
    /// 有界停机：停止监听（兼容档 `≤ 2 s`）→ 汇合全部任务 → 落盘最终 `secrets.json`。
    Shutdown {
        /// 回执。
        reply: oneshot::Sender<Result<(), PortalError>>,
    },
}

/// 门户的 Tokio 侧句柄。
#[derive(Debug, Clone)]
pub struct PortalHandle {
    pub(crate) command_tx: mpsc::Sender<PortalCommand>,
    pub(crate) event_tx: broadcast::Sender<PortalEvent>,
    actor_tasks: tokio_util::task::TaskTracker,
}

impl PortalHandle {
    /// 由门户启动函数构造时注入命令通道。
    pub(crate) fn new(
        command_tx: mpsc::Sender<PortalCommand>,
        event_tx: broadcast::Sender<PortalEvent>,
        actor_tasks: tokio_util::task::TaskTracker,
    ) -> Self {
        Self {
            command_tx,
            event_tx,
            actor_tasks,
        }
    }

    /// 命令通道（供组合根直接投递）。
    #[must_use]
    pub const fn command_tx(&self) -> &mpsc::Sender<PortalCommand> {
        &self.command_tx
    }

    /// 订阅门户事件（只收到订阅之后的事件；慢消费者收到 `RecvError::Lagged`）。
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<PortalEvent> {
        self.event_tx.subscribe()
    }

    async fn send<T>(
        &self,
        make: impl FnOnce(oneshot::Sender<T>) -> PortalCommand,
    ) -> Result<T, PortalError> {
        let (reply, receiver) = oneshot::channel();
        self.command_tx
            .send(make(reply))
            .await
            .map_err(|_| PortalError::stopped())?;
        receiver.await.map_err(|_| PortalError::stopped())
    }

    /// 当前对外信息（地址、指纹、端口）。
    pub async fn info(&self) -> Result<PortalInfo, PortalError> {
        self.send(|reply| PortalCommand::Info { reply }).await
    }

    /// 一键吊销全部 Web 会话；回执被吊销的会话数。
    pub async fn revoke_all_sessions(&self) -> Result<u64, PortalError> {
        self.send(|reply| PortalCommand::RevokeAllSessions { reply })
            .await
    }

    /// 一键换 `PIN`；回执新的当前 `PIN`（仅供桌面端显示，绝不进入日志 / 事件）。
    /// 旧 `PIN` 立即作废，既有会话令牌与锁定状态不变；完成后广播 [`PortalEvent::ControlApplied`]。
    pub async fn rotate_pin(&self) -> Result<String, PortalError> {
        self.send(|reply| PortalCommand::RotatePin { reply })
            .await?
    }

    /// 读取当前 `PIN`（仅供桌面端显示，绝不进入日志 / 事件）。
    pub async fn current_pin(&self) -> Result<String, PortalError> {
        self.send(|reply| PortalCommand::CurrentPin { reply })
            .await?
    }

    /// 读取兼容档当前 `PIN`（兼容档关闭时回执错误）。
    pub async fn compat_pin(&self) -> Result<String, PortalError> {
        self.send(|reply| PortalCommand::CurrentCompatPin { reply })
            .await?
    }

    /// 一键换端口：有界停监听后以新端口重启（私钥不变）；回执新的对外信息，实际换到不同端口时
    /// 广播 [`PortalEvent::ControlApplied`]。`port` 须在 `1024..=65535`，否则回执 `ProtocolViolation`
    /// 且监听不变；仅 `test-util` 在回环监听上另接受 `0`（内核原子分配，生产构建恒拒绝）。
    pub async fn change_port(&self, port: u16) -> Result<PortalInfo, PortalError> {
        self.send(|reply| PortalCommand::ChangePort { port, reply })
            .await?
    }

    /// 本机地址变化：重签证书（同一私钥）并刷新 `Host` 白名单与访问地址。
    pub async fn update_addresses(
        &self,
        lan_addrs: Vec<IpAddr>,
        host_local_name: Option<String>,
    ) -> Result<PortalInfo, PortalError> {
        self.send(|reply| PortalCommand::UpdateAddresses {
            lan_addrs,
            host_local_name,
            reply,
        })
        .await?
    }

    /// 开启 `HTTP` 兼容档（`confirmation` 须恰为 `COMPAT_CONFIRMATION_STRING`，否则回执
    /// `HostOriginForbidden403` 且不开启）；已开启时原样返回当前状态，首次开启后广播
    /// [`PortalEvent::CompatEnabled`]。
    pub async fn enable_compat_http(
        &self,
        confirmation: &str,
    ) -> Result<CompatStatus, PortalError> {
        self.send(|reply| PortalCommand::EnableCompatHttp {
            confirmation: confirmation.to_owned(),
            reply,
        })
        .await?
    }

    /// 手动关闭 `HTTP` 兼容档并作废其全部 `PIN` / 令牌。
    pub async fn disable_compat_http(&self) -> Result<(), PortalError> {
        self.send(|reply| PortalCommand::DisableCompatHttp { reply })
            .await?
    }

    /// 查询兼容档状态。
    pub async fn compat_status(&self) -> Result<CompatStatus, PortalError> {
        self.send(|reply| PortalCommand::CompatStatus { reply })
            .await
    }

    /// 切换上传落盘的兼容发布模式开关（默认关闭 fail-closed）。
    pub async fn set_compat_publish_mode(&self, enabled: bool) -> Result<(), PortalError> {
        self.send(|reply| PortalCommand::SetCompatPublishMode { enabled, reply })
            .await
    }

    /// 查询上传落盘的兼容发布模式开关。
    pub async fn compat_publish_mode(&self) -> Result<bool, PortalError> {
        self.send(|reply| PortalCommand::CompatPublishMode { reply })
            .await
    }

    /// 有界停机；回执即「已停监听、任务全部汇合、最终 `secrets.json` 已落盘」的回执。
    /// 停机后全部句柄方法返回 [`PortalError::stopped`]。
    pub async fn shutdown(&self) -> Result<(), PortalError> {
        let result = self.send(|reply| PortalCommand::Shutdown { reply }).await?;
        self.actor_tasks.wait().await;
        result
    }
}
