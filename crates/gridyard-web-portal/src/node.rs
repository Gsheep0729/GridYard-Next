// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户 Actor 与按职责拆分的共享服务（规格 `04` §1.3–§1.5；`AGENTS.md` §2.3）。
//!
//! # 并发结构
//!
//! - **Actor 独占可变状态**：`PIN`、逐会话令牌表、失败计数、锁定、`generation`、证书与兼容档开关全部
//!   只在 [`run_actor`] 一个任务里被修改（[`AuthCore`] 无内部锁）。`HTTP` 处理器经有界 `mpsc`
//!   （[`AuthRequest`]）+ `oneshot` 请求状态变更或查询，组合根经 [`PortalCommand`] 下发控制命令。
//! - **只读共享面**（每个都是独立小对象，无巨型 `AppState` 锁）：`generation` 的 `watch` 通道（上传与
//!   `WS` 任务据此即时中止）、`TaskTracker`、广播通道、上传槽信号量。`generation` 另有小型异步发布闸门，
//!   将 `AuthCore` 代次失效 / `watch::Sender::send_replace` 与最终无覆盖文件发布线性化；watch 订阅读取仍零锁。
//! - **取消安全**：Actor 主循环的每个 `select!` 分支只 `recv()` / `changed()` / 等时钟；处理体一旦开始
//!   必然跑完（`select!` 不会中途取消已进入的分支体）。处理器侧的 `select!` 分支均为取消安全的
//!   `mpsc` / `watch` / `Body` 帧流，取消即走 `Part::drop` 确定性拆除。
//! - **不跨 `.await` 持 `std::sync::Mutex`**：本 crate 的 `std::sync::Mutex` 仅两处，均只用于极短的
//!   计数更新（无 `.await`，见 [`WsSessions`] 与 [`TaskAborts`] 的注释）。
//!
//! # 时限与代次口径（`F2` / `DEC-022`）
//!
//! - 会话时限（`15 min` 滑动 / `12 h` 绝对）只在请求开始处拒绝（`401 PortalSessionExpired`），
//!   **不中断**进行中的 `/upload`。
//! - 只有 `generation` 变化（显式吊销 / `PIN` 锁定 / 兼容档关闭）才会中止进行中的上传并关闭 `WS`：
//!   Actor 先在内存失效令牌并发布新 `generation`，再等待 `WS` 关闭（`≤ 100 ms`）与 `.part` 清理
//!   （`≤ 500 ms`），最后才落盘 `secrets.json`。

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gridyard_proto::ErrorCode;
use tokio::sync::{Semaphore, broadcast, mpsc, oneshot, watch};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::auth::{
    AuthCore, PinOutcome, SecretsDoc, SecretsLoaded, SessionDomain, SessionView, TokenStatus,
    normalize_hex, persist_secrets,
};
use crate::clock::Clock;
use crate::compat::{CompatServer, start_compat};
use crate::config::PortalInfo;
use crate::config::{
    COMPAT_CONFIRMATION_STRING, COMPAT_HTTP_MAX_MS, EVENT_CHANNEL_CAPACITY, HTTPS_STOP_BUDGET_MS,
    MAX_HOST_LOCAL_NAME_BYTES, MAX_LISTEN_PORT, MIN_LISTEN_PORT, PART_CLEANUP_MS, UPLOAD_SLOTS,
    WS_CLOSE_GRACE_MS, WS_EVENT_CHANNEL_CAPACITY,
};
use crate::error::PortalError;
use crate::handle::{CompatStatus, PortalCommand, PortalEvent, PortalHandle};
use crate::random::hex_encode;
use crate::server::{HttpsListener, start_https};
use crate::tls_cert::{TlsIdentity, TlsMaterial, canonical_san_list, should_resign};

/// 命令通道容量（组合根控制命令；满时发送方等待，绝不丢命令）。
pub(crate) const COMMAND_CAPACITY: usize = 32;
/// 处理器 → Actor 内部请求通道容量。
pub(crate) const REQUEST_CAPACITY: usize = 256;
/// 停机汇合超预算后，`abort` 已登记异步任务的收尾宽限（内部常量，非规格时限）。
const TASK_ABORT_GRACE_MS: u64 = 100;

/// `WS` 客户端事件的作用域：全体会话，或仅限某一会话（按令牌定位，不出现在载荷中）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WsScope {
    /// 广播给全部已连接会话。
    All,
    /// 仅发给当前安全域，避免 HTTP/HTTPS PIN 锁事件跨域串扰。
    Domain(SessionDomain),
    /// 仅发给持有该令牌的会话。
    Session([u8; 32]),
}

/// 推送给 `WS` 客户端的事件：已序列化的脱敏 `JSON` 文本 + 作用域。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WsEvent {
    /// 作用域。
    pub scope: WsScope,
    /// 脱敏 `JSON` 文本（绝不含 `PIN` / 令牌 / 绝对路径）。
    pub text: String,
}

/// 两个域各自的 `generation` 通道；发布闸门把代次更新与最终文件发布线性化。
#[derive(Debug)]
pub(crate) struct GenerationWatch {
    secure: watch::Sender<u64>,
    compat: watch::Sender<u64>,
    publish_gate: tokio::sync::Mutex<()>,
}

/// 同步代次更新或最终文件发布时持有的短期闸门；不得跨 `.await`。
pub(crate) struct GenerationUpdate<'a> {
    watch: &'a GenerationWatch,
    _guard: tokio::sync::MutexGuard<'a, ()>,
}

impl GenerationWatch {
    pub(crate) fn new(secure: u64, compat: u64) -> Self {
        Self {
            secure: watch::channel(secure).0,
            compat: watch::channel(compat).0,
            publish_gate: tokio::sync::Mutex::new(()),
        }
    }

    /// 异步侧在变更 AuthCore 代次前取得闸门，并在同一临界区发送 watch 更新。
    pub(crate) async fn synchronize(&self) -> GenerationUpdate<'_> {
        GenerationUpdate {
            watch: self,
            _guard: self.publish_gate.lock().await,
        }
    }

    /// 阻塞发布任务使用 `blocking_lock`，把代次复核与无覆盖发布放在同一临界区。
    pub(crate) fn synchronize_blocking(&self) -> GenerationUpdate<'_> {
        GenerationUpdate {
            watch: self,
            _guard: self.publish_gate.blocking_lock(),
        }
    }

    /// 订阅某域的 `generation` 变更（新订阅者以当前值为已见）。
    pub(crate) fn subscribe(&self, domain: SessionDomain) -> watch::Receiver<u64> {
        match domain {
            SessionDomain::Secure => self.secure.subscribe(),
            SessionDomain::Compat => self.compat.subscribe(),
        }
    }

    fn current_generation(&self, domain: SessionDomain) -> u64 {
        match domain {
            SessionDomain::Secure => *self.secure.borrow(),
            SessionDomain::Compat => *self.compat.borrow(),
        }
    }

    pub(crate) fn is_current(&self, domain: SessionDomain, expected_generation: u64) -> bool {
        self.current_generation(domain) == expected_generation
    }

    #[cfg(feature = "test-util")]
    pub(crate) fn current(&self, domain: SessionDomain) -> u64 {
        self.current_generation(domain)
    }
}

impl GenerationUpdate<'_> {
    /// 在取得闸门后同步通知该域的所有上传与 WS 订阅者。
    pub(crate) fn push(&self, domain: SessionDomain, generation: u64) {
        match domain {
            SessionDomain::Secure => {
                self.watch.secure.send_replace(generation);
            }
            SessionDomain::Compat => {
                self.watch.compat.send_replace(generation);
            }
        }
    }

    /// 只有在同一闸门仍观察到原代次时才执行发布闭包。
    pub(crate) fn publish_if_current<T>(
        &self,
        domain: SessionDomain,
        expected_generation: u64,
        publish: impl FnOnce() -> T,
    ) -> Option<T> {
        if self.watch.current_generation(domain) != expected_generation {
            return None;
        }
        Some(publish())
    }
}

/// 仅一个所有者的活动租约：即使处理器在接收 Actor 回执前取消，也会同步记录闲置起点。
#[derive(Debug)]
pub(crate) struct UploadLease {
    activity: Arc<crate::auth::UploadActivity>,
    clock: Arc<Clock>,
}

impl Drop for UploadLease {
    fn drop(&mut self) {
        self.activity.finish(self.clock.now_ms());
    }
}

/// 上传槽：单槽信号量 + 进行中计数（供 Actor 在代次变更后等待 `.part` 清理）。
#[derive(Debug)]
pub(crate) struct UploadSlot {
    /// 并发上传槽（`UPLOAD_SLOTS = 1`）。
    pub(crate) semaphore: Arc<Semaphore>,
    in_flight: watch::Sender<usize>,
}

impl UploadSlot {
    pub(crate) fn new() -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(UPLOAD_SLOTS)),
            in_flight: watch::channel(0).0,
        }
    }

    /// 登记一次进行中的上传（离开时经 [`UploadSlot::leave`] 注销）。
    pub(crate) fn enter(&self) {
        self.in_flight.send_modify(|count| *count += 1);
    }

    /// 注销一次进行中的上传；调用方保证 Part 先析构再注销。
    pub(crate) fn leave(&self) {
        self.in_flight
            .send_modify(|count| *count = count.saturating_sub(1));
    }

    /// 进行中的上传数。
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn in_flight(&self) -> usize {
        *self.in_flight.borrow()
    }

    /// 等待全部进行中的上传退出（`.part` 已由 `Part::drop` 清理）；超时返回 `false`。
    pub(crate) async fn wait_idle(&self, budget_ms: u64) -> bool {
        let mut receiver = self.in_flight.subscribe();
        if *receiver.borrow() == 0 {
            return true;
        }
        tokio::time::timeout(
            Duration::from_millis(budget_ms),
            receiver.wait_for(|count| *count == 0),
        )
        .await
        .is_ok_and(|changed| changed.is_ok())
    }
}

/// 两个域的在线 `WS` 连接数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct WsCounts {
    /// `HTTPS` 域在线连接数。
    pub(crate) secure: usize,
    /// 兼容档域在线连接数。
    pub(crate) compat: usize,
}

impl WsCounts {
    fn of(&self, domain: SessionDomain) -> usize {
        match domain {
            SessionDomain::Secure => self.secure,
            SessionDomain::Compat => self.compat,
        }
    }

    fn total(&self) -> usize {
        self.secure + self.compat
    }
}

/// `WS` 会话登记表：按域统计在线连接（供 Actor 在代次变更后显式等待关闭）。
///
/// 这是本 crate 唯一的 `std::sync::Mutex`：临界区只做一次整数加减与快照，**绝不**跨 `.await`
/// 持有，也绝不用于异步 `I/O`。
#[derive(Debug)]
pub(crate) struct WsSessions {
    counts: Mutex<WsCounts>,
    published: watch::Sender<WsCounts>,
}

/// 一次 `WS` 会话的登记凭证；析构即注销。
#[derive(Debug)]
pub(crate) struct WsRegistration {
    domain: SessionDomain,
    sessions: Arc<WsSessions>,
}

impl Drop for WsRegistration {
    fn drop(&mut self) {
        self.sessions.adjust(self.domain, -1);
    }
}

impl WsSessions {
    pub(crate) fn new() -> Self {
        Self {
            counts: Mutex::new(WsCounts::default()),
            published: watch::channel(WsCounts::default()).0,
        }
    }

    fn adjust(&self, domain: SessionDomain, delta: i64) {
        let mut counts = self
            .counts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let slot = match domain {
            SessionDomain::Secure => &mut counts.secure,
            SessionDomain::Compat => &mut counts.compat,
        };
        let next = i64::try_from(*slot).unwrap_or(i64::MAX) + delta;
        *slot = usize::try_from(next.max(0)).unwrap_or(0);
        let snapshot = *counts;
        drop(counts);
        self.published.send_replace(snapshot);
    }

    /// 登记一条新 `WS` 会话（须在握手响应前调用，使 Actor 的等待覆盖握手中的连接）。
    pub(crate) fn register(self: &Arc<Self>, domain: SessionDomain) -> WsRegistration {
        self.adjust(domain, 1);
        WsRegistration {
            domain,
            sessions: Arc::clone(self),
        }
    }

    /// 当前在线连接数快照。
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn counts(&self) -> WsCounts {
        *self.published.borrow()
    }

    /// 等待某域（`None` = 全部）在线 `WS` 归零；返回预算耗尽时仍在线的连接数（`0` = 全部已关闭）。
    pub(crate) async fn wait_idle(&self, domain: Option<SessionDomain>, budget_ms: u64) -> usize {
        let mut receiver = self.published.subscribe();
        let pending = |counts: &WsCounts| match domain {
            Some(domain) => counts.of(domain),
            None => counts.total(),
        };
        if pending(&receiver.borrow()) == 0 {
            return 0;
        }
        match tokio::time::timeout(
            Duration::from_millis(budget_ms),
            receiver.wait_for(|counts| pending(counts) == 0),
        )
        .await
        {
            Ok(Ok(_)) => 0,
            _ => pending(&self.published.borrow()),
        }
    }
}

/// 门户证书的只读视图（处理器只需指纹；私钥只留在 Actor 与 `rustls` 配置内）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CertificateView {
    /// 完整指纹（64 位小写 hex）。
    pub fingerprint_hex: String,
    /// 前 16 位。
    pub first16: String,
    /// 后 16 位。
    pub last16: String,
}

impl From<&TlsIdentity> for CertificateView {
    fn from(identity: &TlsIdentity) -> Self {
        Self {
            fingerprint_hex: identity.fingerprint_hex.clone(),
            first16: identity.first16().to_owned(),
            last16: identity.last16().to_owned(),
        }
    }
}

/// 路由边界（`Host` / `Origin` 精确匹配集与 scheme）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Boundary {
    /// 放行的 `Host` 精确值。
    pub allowed_hosts: Vec<String>,
    /// 放行的 `Origin` 精确值（`scheme://host`）。
    pub allowed_origins: Vec<String>,
    /// `https` / `http`。
    pub scheme: &'static str,
    /// `HTTPS` 门户访问地址（兼容档页「切回 HTTPS」入口）。
    pub https_urls: Vec<String>,
}

impl Boundary {
    pub(crate) fn new(
        scheme: &'static str,
        allowed_hosts: Vec<String>,
        https_urls: Vec<String>,
    ) -> Self {
        let allowed_origins = allowed_hosts
            .iter()
            .map(|host| format!("{scheme}://{host}"))
            .collect();
        Self {
            allowed_hosts,
            allowed_origins,
            scheme,
            https_urls,
        }
    }
}

/// 处理器可见的一档路由状态（`HTTPS` 或兼容档），随 Actor 的变更经 `watch` 原子替换。
#[derive(Clone)]
pub(crate) struct TierState {
    /// 共享服务。
    pub services: Services,
    /// 该档的令牌域。
    pub domain: SessionDomain,
    /// 该档当前边界。
    pub boundary: watch::Sender<Arc<Boundary>>,
    /// 仅当前监听代次取消，覆盖慢体与未授权请求。
    pub listener_stop: CancellationToken,
}

impl TierState {
    /// 当前边界的只读快照。
    pub(crate) fn boundary(&self) -> Arc<Boundary> {
        Arc::clone(&self.boundary.borrow())
    }
}

/// 后台异步任务的 `AbortHandle` 登记表。
///
/// `TaskTracker` 只有 `close()` / `wait()`，**没有 abort 能力**；停机预算超支时若只记录错误就
/// 退出 Actor，未响应取消的异步任务会继续存活（孤儿任务）。这里为每个登记的异步任务保存一个
/// 类型擦除的 `AbortHandle`，供 [`drain_tasks`] 在超预算后做确定性拆除。
///
/// 锁只在极短的 push / 遍历内持有，**不跨 `.await`**（不会成为异步 IO 的状态锁）。
#[derive(Debug, Default)]
pub(crate) struct TaskAborts {
    handles: Mutex<Vec<tokio::task::AbortHandle>>,
}

impl TaskAborts {
    fn prune_finished(handles: &mut Vec<tokio::task::AbortHandle>) {
        handles.retain(|handle| !handle.is_finished());
    }

    /// 登记一个已提交到 `TaskTracker` 的异步任务的 abort 句柄。
    pub(crate) fn register<T>(&self, handle: &tokio::task::JoinHandle<T>) {
        let mut handles = self
            .handles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_finished(&mut handles);
        if !handle.is_finished() {
            handles.push(handle.abort_handle());
        }
    }

    /// 中止全部已登记任务（`spawn_blocking` 已在运行时不可抢占，abort 仅在其尚未开始时生效）。
    pub(crate) fn abort_all(&self) {
        let mut handles = self
            .handles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_finished(&mut handles);
        for handle in handles.iter() {
            handle.abort();
        }
        Self::prune_finished(&mut handles);
    }

    /// 已登记且仍未完成的句柄数（停机日志与测试用）。
    pub(crate) fn len(&self) -> usize {
        let mut handles = self
            .handles
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Self::prune_finished(&mut handles);
        handles.len()
    }
}

/// 按职责拆分的共享服务（`Clone` 廉价；全部字段只读或自带同步，无巨型状态锁）。
#[derive(Clone)]
pub(crate) struct Services {
    /// 门户时钟（`test-util` 下可推进）。
    pub clock: Arc<Clock>,
    /// 处理器 → Actor 请求通道。
    pub requests: mpsc::Sender<AuthRequest>,
    /// 桌面事件广播。
    pub events: broadcast::Sender<PortalEvent>,
    /// `WS` 客户端事件广播。
    pub ws_events: broadcast::Sender<WsEvent>,
    /// 两域 `generation`。
    pub generation: Arc<GenerationWatch>,
    /// 上传槽。
    pub uploads: Arc<UploadSlot>,
    /// `WS` 登记表。
    pub ws_sessions: Arc<WsSessions>,
    /// 接收目录（已规范化）。
    pub receive_dir: Arc<PathBuf>,
    /// 应用数据目录（用于兼容发布意图日志 `compat-publish.journal`）。
    pub app_data_dir: Arc<PathBuf>,
    /// 兼容发布模式运行时开关（默认 `false` = 严格无覆盖原子发布 fail-closed）。
    pub compat_publish_mode: Arc<AtomicBool>,
    /// 当前证书只读视图。
    pub certificate: watch::Sender<Arc<CertificateView>>,
    /// 当前 `TLS` 服务端配置（仅握手任务订阅）。
    pub tls_config: watch::Sender<Arc<rustls::ServerConfig>>,
    /// `HTTP` 兼容档当前到期时刻（`None` = 未开启）；供 SSR 注入 `boot.compatExpiresAtMs`。
    pub compat_expires_at_ms: watch::Sender<Option<u64>>,
    /// 停机信号。
    pub shutdown: CancellationToken,
    /// 全部后台任务登记表。
    pub tracker: TaskTracker,
    /// 停机超预算时用于确定性拆除的异步任务 abort 句柄（见 [`TaskAborts`]）。
    pub aborts: Arc<TaskAborts>,
}

impl Services {
    /// 广播桌面事件（无订阅者时静默）。
    pub(crate) fn emit(&self, event: PortalEvent) {
        let _ = self.events.send(event);
    }

    /// 广播 `WS` 事件（无订阅者时静默）。
    pub(crate) fn emit_ws(&self, scope: WsScope, text: String) {
        let _ = self.ws_events.send(WsEvent { scope, text });
    }
}

/// 有界汇合全部后台任务（`budget` 为主控预算，生产恒为 [`HTTPS_STOP_BUDGET_MS`]）。
///
/// 超预算时不再只记录错误就退出：先 abort 已登记的异步任务，再在 [`TASK_ABORT_GRACE_MS`] 内二次
/// 汇合，避免未响应取消的异步任务在 Actor 退出后继续存活。`spawn_blocking` 任务一旦开始便不可
/// 抢占（`abort` 无效），其收尾仍由 `TaskTracker::wait` 观察；若二次汇合后仍有残留，如实报错并
/// 记录剩余数量，绝不以丢弃句柄代替汇合。
async fn drain_tasks(services: &Services, budget: Duration) -> Result<(), PortalError> {
    services.tracker.close();
    if tokio::time::timeout(budget, services.tracker.wait())
        .await
        .is_ok()
    {
        return Ok(());
    }
    tracing::error!(
        event = "portal.task_drain_timeout",
        remaining = services.tracker.len()
    );
    services.aborts.abort_all();
    match tokio::time::timeout(
        Duration::from_millis(TASK_ABORT_GRACE_MS),
        services.tracker.wait(),
    )
    .await
    {
        Ok(()) => tracing::warn!(
            event = "portal.task_drain_aborted",
            aborted = services.aborts.len()
        ),
        Err(_) => tracing::error!(
            event = "portal.task_drain_orphaned",
            remaining = services.tracker.len()
        ),
    }
    Err(PortalError::io("task drain timeout"))
}

/// 处理器 → Actor 的内部请求。
#[derive(Debug)]
pub(crate) enum AuthRequest {
    /// `POST /pin`。
    VerifyPin {
        /// 令牌域。
        domain: SessionDomain,
        /// 用户输入（恰 6 位时才会进入比对）。
        pin: String,
        /// 核验输入（首 16，末 16）；`None` = 未携带。
        fingerprint: Option<(String, String)>,
        /// 回执。
        reply: oneshot::Sender<Result<PinReply, PortalError>>,
    },
    /// 令牌检查。
    CheckToken {
        /// 令牌域。
        domain: SessionDomain,
        /// 令牌。
        token: [u8; 32],
        /// 是否刷新滑动闲置（仅应用层已认证请求 / `WS` 应用帧）。
        refresh: bool,
        /// 回执。
        reply: oneshot::Sender<TokenReply>,
    },
    /// 已验证上传请求登记自己的生命周期；返回 RAII 活动凭证，不延长绝对上限。
    BeginUpload {
        domain: SessionDomain,
        token: [u8; 32],
        reply: oneshot::Sender<Option<UploadLease>>,
    },
    /// `POST /compat`。
    CompatToggle {
        /// `true` = 开启，`false` = 关闭。
        enable: bool,
        /// 开启时的确认串。
        confirmation: Option<String>,
        /// 回执。
        reply: oneshot::Sender<Result<CompatStatus, PortalError>>,
    },
    /// 仅测试可用：读取内存计数。
    #[cfg(feature = "test-util")]
    Metrics {
        /// 回执。
        reply: oneshot::Sender<crate::test_support::PortalMetrics>,
    },
}

/// `POST /pin` 的回执。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PinReply {
    /// 验证结果。
    pub outcome: PinOutcome,
    /// 验证通过时的令牌（64 位小写 hex）。
    pub token_hex: Option<String>,
}

/// 令牌检查的回执。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TokenReply {
    /// 检查结果。
    pub status: TokenStatus,
    /// 有效时的会话视图（供 `WS` 任务排定自身的闲置截止）。
    pub session: Option<SessionView>,
}

/// 向 Actor 投递内部请求并等待回执；Actor 已停止时返回 [`PortalError::stopped`]。
pub(crate) async fn ask<T>(
    requests: &mpsc::Sender<AuthRequest>,
    make: impl FnOnce(oneshot::Sender<T>) -> AuthRequest,
) -> Result<T, PortalError> {
    let (reply, receiver) = oneshot::channel();
    requests
        .send(make(reply))
        .await
        .map_err(|_| PortalError::stopped())?;
    receiver.await.map_err(|_| PortalError::stopped())
}

/// 磁盘初始化产物（在阻塞线程池中完成后移交异步侧）。
pub(crate) struct DiskBoot {
    /// 已规范化的应用数据目录。
    pub app_data_dir: PathBuf,
    /// 已规范化的接收目录。
    pub receive_dir: PathBuf,
    /// 私钥 + 证书。
    pub material: TlsMaterial,
    /// 上次持久化状态。
    pub secrets: SecretsLoaded,
}

/// 启动前的磁盘准备：规范化目录、读取 `secrets.json`、加载 / 创建私钥、复用或签发证书。
/// 任何一步失败都在监听之前返回错误，不留下后台任务。
pub(crate) fn prepare_on_disk(
    config: &crate::config::PortalConfig,
) -> Result<DiskBoot, PortalError> {
    let app_data_dir = std::fs::canonicalize(&config.app_data_dir)
        .map_err(|_| PortalError::io("app data directory is not accessible"))?;
    if !app_data_dir.is_dir() {
        return Err(PortalError::io("app data directory is not a directory"));
    }
    let receive_dir = std::fs::canonicalize(&config.receive_dir)
        .map_err(|_| PortalError::io("receive directory is not accessible"))?;
    if !receive_dir.is_dir() {
        return Err(PortalError::io("receive directory is not a directory"));
    }
    let secrets = crate::auth::load_secrets(&app_data_dir)?;
    let stored = match &secrets {
        SecretsLoaded::Parsed(doc) => doc.certificate.clone(),
        _ => None,
    };
    let material = crate::tls_cert::load_or_create_identity(
        &app_data_dir,
        stored.as_ref(),
        &config.lan_addrs,
        config.host_local_name.as_deref(),
    )?;
    Ok(DiskBoot {
        app_data_dir,
        receive_dir,
        material,
        secrets,
    })
}

/// Actor 启动参数。
pub(crate) struct ActorBoot {
    /// 校验通过的原始配置（端口、地址、白名单）。
    pub config: crate::config::PortalConfig,
    /// 磁盘初始化产物。
    pub disk: DiskBoot,
    /// 共享服务。
    pub services: Services,
    /// `HTTPS` 档路由状态（供换端口 / 地址变化时替换边界）。
    pub https_tier: TierState,
    /// 命令通道接收端。
    pub command_rx: mpsc::Receiver<PortalCommand>,
    /// 内部请求通道接收端。
    pub request_rx: mpsc::Receiver<AuthRequest>,
    /// 鉴权状态机。
    pub auth: AuthCore,
    /// 已启动的 `HTTPS` 监听器。
    pub https: HttpsListener,
}

/// 门户 Actor 主任务：独占全部可变状态，直到停机命令 / 停机信号 / 全部句柄被丢弃。
pub(crate) async fn run_actor(boot: ActorBoot) {
    let mut actor = Actor::new(boot);
    let reply = actor.run().await;
    actor.shutdown(reply).await;
}

/// 组装对外信息：每个 `LAN IP` 一条 `https://<ip>:<port>`。
pub(crate) fn portal_info(
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
    fingerprint_hex: &str,
    port: u16,
) -> PortalInfo {
    PortalInfo {
        urls: lan_addrs
            .iter()
            .map(|ip| format!("https://{}", SocketAddr::new(*ip, port)))
            .collect(),
        fingerprint_hex: fingerprint_hex.to_owned(),
        port,
        display_host: host_local_name.map_or_else(
            || {
                lan_addrs
                    .first()
                    .map_or_else(|| "localhost".to_owned(), ToString::to_string)
            },
            crate::config::canonical_local_name,
        ),
    }
}

/// `HTTPS` 档边界：调用方白名单（端口改写）∪ 由 `LAN IP` / `<host>.local` 推导的 `Host`。
pub(crate) fn https_boundary_for(
    config: &crate::config::PortalConfig,
    lan_addrs: &[IpAddr],
    host_local_name: Option<&str>,
    port: u16,
) -> Arc<Boundary> {
    let hosts = config.effective_allowed_hosts(lan_addrs, host_local_name, port);
    let info = portal_info(lan_addrs, host_local_name, "", port);
    Arc::new(Boundary::new("https", hosts, info.urls))
}

/// 已启动的门户：控制句柄、初始对外信息与自 `Started` 起的事件流。
///
/// 由 [`start_portal`] 返回。`events` 已包含第一条 `Started { info }`；其后持续收到锁事件、吊销、
/// 上传结果、证书重签与兼容档开关。全部句柄被丢弃后门户自行停机。
#[derive(Debug)]
pub struct Portal {
    handle: PortalHandle,
    events: broadcast::Receiver<PortalEvent>,
    info: PortalInfo,
    /// 仅 `test-util`：时钟推进与内存计数。
    #[cfg(feature = "test-util")]
    test: crate::test_support::TestControl,
}

impl Portal {
    /// 控制句柄（可克隆给桌面 UI 的命令入口）。
    #[must_use]
    pub fn handle(&self) -> PortalHandle {
        self.handle.clone()
    }

    /// 启动时的对外信息（地址、指纹、端口）；之后的变化经 `ControlApplied` / `CertificateReSigned` 事件交付。
    #[must_use]
    pub fn info(&self) -> &PortalInfo {
        &self.info
    }

    /// 事件接收器（第一条即 `Started`）。
    pub fn events(&mut self) -> &mut broadcast::Receiver<PortalEvent> {
        &mut self.events
    }

    /// 有界停机（等价于 `handle().shutdown().await`）。
    pub async fn shutdown(&self) -> Result<(), PortalError> {
        self.handle.shutdown().await
    }

    /// 仅测试可用：时钟推进与内存计数（`test-util` feature）。
    #[cfg(feature = "test-util")]
    #[must_use]
    pub fn test_control(&self) -> &crate::test_support::TestControl {
        &self.test
    }
}

/// 启动本地 Web 门户。
///
/// 顺序：校验配置 → （阻塞线程池）规范化目录、读取 `secrets.json`、加载 / 创建私钥、复用或签发证书
/// → 绑定 `HTTPS` 端口 → 启动握手限流监听与门户 Actor → 广播 `Started`。任一步失败都在启动任何
/// 后台任务之前返回错误（绑定失败时不会残留任务）。
///
/// 必须在 Tokio 运行时内调用；上传分块同步写在多线程运行时经 `block_in_place`，单线程运行时亦可运行。
pub async fn start_portal(config: crate::config::PortalConfig) -> Result<Portal, PortalError> {
    config.validate()?;
    let clock = Arc::new(Clock::new());
    let actor_tasks = TaskTracker::new();
    let disk = {
        let config = config.clone();
        actor_tasks
            .spawn_blocking(move || prepare_on_disk(&config))
            .await
            .map_err(|_| PortalError::io("portal initialization task failed"))
            .and_then(|result| result)
    }?;
    let identity = disk.material.identity()?;
    let tls = identity.server_config()?;
    let now = clock.now_ms();
    let auth = match &disk.secrets {
        SecretsLoaded::Parsed(doc) => {
            let mut auth = AuthCore::new(doc.generation)?;
            auth.restore_persisted(doc, now);
            auth
        }
        SecretsLoaded::Corrupt | SecretsLoaded::Missing => AuthCore::new(0)?,
    };
    // 证书在开放监听前持久化；即使首次启动未收到任何请求就退出，重启仍复用原指纹。
    // 复用 auth::persist_secrets 的唯一 replace_owned_state_file 调用点，不替换 TLS 私钥。
    let doc = auth.to_secrets_doc(now, Some(disk.material.record.clone()));
    let already_persisted = match &disk.secrets {
        SecretsLoaded::Parsed(stored) => {
            auth.matches_persisted(stored) && stored.certificate == doc.certificate
        }
        SecretsLoaded::Missing | SecretsLoaded::Corrupt => false,
    };
    if !already_persisted {
        let app_data_dir = disk.app_data_dir.clone();
        actor_tasks
            .spawn_blocking(move || persist_secrets(&app_data_dir, &doc))
            .await
            .map_err(|_| PortalError::io("certificate persistence task failed"))??;
    }
    let (command_tx, command_rx) = mpsc::channel(COMMAND_CAPACITY);
    let (request_tx, request_rx) = mpsc::channel(REQUEST_CAPACITY);
    let (event_tx, events) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
    let services = Services {
        clock: Arc::clone(&clock),
        requests: request_tx.clone(),
        events: event_tx.clone(),
        ws_events: broadcast::channel(WS_EVENT_CHANNEL_CAPACITY).0,
        generation: Arc::new(GenerationWatch::new(
            auth.generation(SessionDomain::Secure),
            auth.generation(SessionDomain::Compat),
        )),
        uploads: Arc::new(UploadSlot::new()),
        ws_sessions: Arc::new(WsSessions::new()),
        receive_dir: Arc::new(disk.receive_dir.clone()),
        app_data_dir: Arc::new(disk.app_data_dir.clone()),
        compat_publish_mode: Arc::new(AtomicBool::new(false)),
        certificate: watch::channel(Arc::new(CertificateView::from(&identity))).0,
        tls_config: watch::channel(tls).0,
        compat_expires_at_ms: watch::channel(None).0,
        shutdown: CancellationToken::new(),
        tracker: TaskTracker::new(),
        aborts: Arc::new(TaskAborts::default()),
    };
    let config_for_boundary = config.clone();
    let boundary = https_boundary_for(
        &config_for_boundary,
        &config.lan_addrs,
        config.host_local_name.as_deref(),
        config.listen_port,
    );
    let https_tier = TierState {
        services: services.clone(),
        domain: SessionDomain::Secure,
        boundary: watch::channel(boundary).0,
        listener_stop: CancellationToken::new(),
    };
    let https = start_https(
        services.clone(),
        https_tier.clone(),
        SocketAddr::new(config.bind_ip, config.listen_port),
    )
    .await?;
    // 临时端口由内核分配；在发布实际端口和 Started 前同步路由 Host/Origin 边界。
    https_tier.boundary.send_replace(https_boundary_for(
        &config,
        &config.lan_addrs,
        config.host_local_name.as_deref(),
        https.port,
    ));
    let info = portal_info(
        &config.lan_addrs,
        config.host_local_name.as_deref(),
        &disk.material.record.fingerprint_hex,
        https.port,
    );
    // Actor 使用独立跟踪器，避免在排空网络跟踪器时等待自身；句柄停机显式等待 Actor 完成。
    #[cfg(feature = "test-util")]
    let test = crate::test_support::TestControl::new(&services, actor_tasks.clone());
    actor_tasks.spawn(run_actor(ActorBoot {
        config,
        disk,
        services,
        https_tier,
        command_rx,
        request_rx,
        auth,
        https,
    }));
    actor_tasks.close();
    let handle = PortalHandle::new(command_tx, event_tx.clone(), actor_tasks);
    let _ = event_tx.send(PortalEvent::Started { info: info.clone() });
    Ok(Portal {
        handle,
        events,
        info,
        #[cfg(feature = "test-util")]
        test,
    })
}

type ShutdownReply = Option<oneshot::Sender<Result<(), PortalError>>>;

struct Actor {
    config: crate::config::PortalConfig,
    services: Services,
    https_tier: TierState,
    command_rx: mpsc::Receiver<PortalCommand>,
    request_rx: mpsc::Receiver<AuthRequest>,
    auth: AuthCore,
    material: TlsMaterial,
    lan_addrs: Vec<IpAddr>,
    host_local_name: Option<String>,
    stored: Option<SecretsDoc>,
    https: Option<HttpsListener>,
    compat: Option<CompatServer>,
    compat_expires_at_ms: Option<u64>,
}

impl Actor {
    fn new(boot: ActorBoot) -> Self {
        let ActorBoot {
            config,
            disk,
            services,
            https_tier,
            command_rx,
            request_rx,
            auth,
            https,
        } = boot;
        match &disk.secrets {
            SecretsLoaded::Parsed(doc) => {
                tracing::info!(event = "portal.secrets.loaded", generation = doc.generation);
            }
            SecretsLoaded::Corrupt => {
                tracing::warn!(
                    event = "portal.secrets.corrupt",
                    "secrets.json unreadable; starting with fresh portal state"
                );
            }
            SecretsLoaded::Missing => {
                tracing::info!(event = "portal.secrets.missing");
            }
        }
        if disk.material.reused {
            tracing::info!(event = "portal.certificate.reused");
        } else {
            tracing::info!(event = "portal.certificate.signed");
        }
        Self {
            lan_addrs: config.lan_addrs.clone(),
            host_local_name: config.host_local_name.clone(),
            config: crate::config::PortalConfig {
                app_data_dir: disk.app_data_dir,
                ..config
            },
            services,
            https_tier,
            command_rx,
            request_rx,
            auth,
            material: disk.material,
            stored: None,
            https: Some(https),
            compat: None,
            compat_expires_at_ms: None,
        }
    }

    fn now_ms(&self) -> u64 {
        self.services.clock.now_ms()
    }

    fn https(&self) -> Result<&HttpsListener, PortalError> {
        self.https.as_ref().ok_or_else(PortalError::stopped)
    }

    fn info(&self) -> PortalInfo {
        let port = self
            .https()
            .map_or(self.config.listen_port, |https| https.port);
        portal_info(
            &self.lan_addrs,
            self.host_local_name.as_deref(),
            &self.material.record.fingerprint_hex,
            port,
        )
    }

    fn https_boundary(&self) -> Arc<Boundary> {
        let port = self
            .https()
            .map_or(self.config.listen_port, |https| https.port);
        https_boundary_for(
            &self.config,
            &self.lan_addrs,
            self.host_local_name.as_deref(),
            port,
        )
    }

    fn compat_status(&self) -> CompatStatus {
        match (&self.compat, self.compat_expires_at_ms) {
            (Some(server), Some(expires_at_ms)) => CompatStatus {
                enabled: true,
                port: Some(server.port),
                expires_at_ms: Some(expires_at_ms),
            },
            _ => CompatStatus::disabled(),
        }
    }

    /// 把当前状态落盘到 `secrets.json`（与上次落盘一致时跳过）。
    async fn persist(&mut self, reason: &'static str) -> Result<(), PortalError> {
        let now = self.now_ms();
        let doc = self
            .auth
            .to_secrets_doc(now, Some(self.material.record.clone()));
        let unchanged = self.stored.as_ref().is_some_and(|stored| {
            self.auth.matches_persisted(stored) && stored.certificate == doc.certificate
        });
        if unchanged {
            return Ok(());
        }
        let app_data_dir = self.config.app_data_dir.clone();
        let persisted = self
            .services
            .tracker
            .spawn_blocking(move || -> Result<SecretsDoc, PortalError> {
                persist_secrets(&app_data_dir, &doc)?;
                Ok(doc)
            })
            .await;
        match persisted {
            Ok(Ok(doc)) => {
                self.stored = Some(doc);
                tracing::debug!(event = "portal.secrets.persisted", reason);
                Ok(())
            }
            Ok(Err(error)) => {
                tracing::warn!(event = "portal.secrets.persist_failed", reason, error = %error);
                Err(error)
            }
            Err(_) => {
                let error = PortalError::io("secrets persistence task failed");
                tracing::warn!(event = "portal.secrets.persist_failed", reason, error = %error);
                Err(error)
            }
        }
    }

    /// 清理到期锁定并（对 `HTTPS` 域）落盘；返回本次解锁的域。
    async fn expire_locks(&mut self) -> Vec<SessionDomain> {
        let unlocked = self.auth.expire_locks(self.now_ms());
        if unlocked.is_empty() {
            return unlocked;
        }
        for domain in &unlocked {
            tracing::info!(event = "portal.pin.unlocked", domain = ?domain);
            if *domain == SessionDomain::Secure {
                self.services.emit(PortalEvent::PinUnlocked);
            }
            self.services.emit_ws(
                WsScope::Domain(*domain),
                r#"{"type":"pin_unlocked"}"#.to_owned(),
            );
        }
        if unlocked.contains(&SessionDomain::Secure)
            && let Err(error) = self.persist("pin unlocked").await
        {
            tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
        }
        unlocked
    }

    /// 已同步发布新 `generation` 后，在预算内等待 `WS` 关闭与 `.part` 清理。
    async fn wait_generation_idle(&self, domain: Option<SessionDomain>) {
        let remaining_ws = self
            .services
            .ws_sessions
            .wait_idle(domain, WS_CLOSE_GRACE_MS)
            .await;
        if remaining_ws > 0 {
            tracing::warn!(
                event = "portal.ws.close_grace_exceeded",
                remaining = remaining_ws
            );
        }
        if !self.services.uploads.wait_idle(PART_CLEANUP_MS).await {
            tracing::warn!(event = "portal.upload.cleanup_budget_exceeded");
        }
    }

    async fn run(&mut self) -> ShutdownReply {
        loop {
            // 时限优先于持续到达的控制/认证请求；已过期兼容档绝不被 biased 分支饿死。
            self.handle_deadline().await;
            let now = self.now_ms();
            let mut deadline = self.auth.next_deadline_ms(now);
            if let Some(expires) = self.compat_expires_at_ms
                && expires > now
            {
                deadline = Some(deadline.map_or(expires, |current| current.min(expires)));
            }
            tokio::select! {
                biased;
                _ = self.services.shutdown.cancelled() => return None,
                command = self.command_rx.recv() => match command {
                    Some(PortalCommand::Shutdown { reply }) => return Some(reply),
                    Some(command) => self.handle_command(command).await,
                    None => {
                        tracing::info!(event = "portal.handles_dropped");
                        return None;
                    }
                },
                request = self.request_rx.recv() => match request {
                    Some(request) => self.handle_request(request).await,
                    None => return None,
                },
                _ = self.services.clock.wait_until(deadline.unwrap_or(u64::MAX)), if deadline.is_some() => {
                    self.handle_deadline().await;
                }
            }
        }
    }

    async fn handle_deadline(&mut self) {
        self.expire_locks().await;
        let now = self.now_ms();
        if self
            .compat_expires_at_ms
            .is_some_and(|expires| now >= expires)
        {
            tracing::info!(event = "portal.compat.expired");
            if let Err(error) = self.disable_compat().await {
                tracing::warn!(event = "portal.compat.disable_failed", error = %error);
            }
        }
    }

    async fn handle_request(&mut self, request: AuthRequest) {
        match request {
            AuthRequest::VerifyPin {
                domain,
                pin,
                fingerprint,
                reply,
            } => {
                self.expire_locks().await;
                let now = self.now_ms();
                let certificate = Arc::clone(&self.services.certificate.borrow());
                let mut fingerprint = fingerprint;
                if domain == SessionDomain::Compat {
                    // 明文档永远不可能「已核验」：携带核验输入时与 HTTPS 证书比对，不一致即中断；
                    // 一致也不升级徽章。
                    if let Some((first16, last16)) = &fingerprint
                        && (normalize_hex(first16) != certificate.first16
                            || normalize_hex(last16) != certificate.last16)
                    {
                        let _ = reply.send(Ok(PinReply {
                            outcome: PinOutcome::FingerprintMismatch,
                            token_hex: None,
                        }));
                        return;
                    }
                    fingerprint = None;
                }
                let expected = (certificate.first16.as_str(), certificate.last16.as_str());
                let generation = Arc::clone(&self.services.generation);
                let update = generation.synchronize().await;
                let previous_generation = self.auth.generation(domain);
                let outcome = self.auth.verify_pin(
                    domain,
                    &pin,
                    fingerprint
                        .as_ref()
                        .map(|(first16, last16)| (first16.as_str(), last16.as_str())),
                    expected,
                    now,
                );
                let generation_changed = self.auth.generation(domain) != previous_generation;
                if generation_changed {
                    // 即使锁定后的 PIN 换发失败，已失效的代次也必须同步通知上传。
                    update.push(domain, self.auth.generation(domain));
                }
                drop(update);
                if generation_changed {
                    self.wait_generation_idle(Some(domain)).await;
                }
                let reply_value = match outcome {
                    Err(error) => Err(error),
                    Ok(outcome) => {
                        if outcome.is_lock_transition() {
                            let locked_until_ms = outcome.locked_until_ms().unwrap_or(now);
                            tracing::warn!(event = "portal.pin.locked", domain = ?domain, locked_until_ms);
                            if domain == SessionDomain::Secure
                                && let Err(error) = self.persist("pin locked").await
                            {
                                tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
                            }
                            if domain == SessionDomain::Secure {
                                self.services
                                    .emit(PortalEvent::PinLocked { locked_until_ms });
                            }
                            self.services.emit_ws(
                                WsScope::Domain(domain),
                                format!(r#"{{"type":"pin_locked","locked_until_ms":"{locked_until_ms}"}}"#),
                            );
                        }
                        // 失败计数与成功清零也耐久化，重启不能重置第 1–4 次失败；秘密 PIN/Token 仍仅内存。
                        if domain == SessionDomain::Secure
                            && matches!(
                                outcome,
                                PinOutcome::Wrong { .. } | PinOutcome::Authorized { .. }
                            )
                            && let Err(error) = self.persist("pin attempt changed").await
                        {
                            tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
                        }
                        let token_hex = match &outcome {
                            PinOutcome::Authorized { token, verified } => {
                                tracing::info!(event = "portal.session.authorized", domain = ?domain, verified);
                                self.services.emit(PortalEvent::SessionAuthorized {
                                    verified: *verified,
                                });
                                Some(hex_encode(token))
                            }
                            _ => None,
                        };
                        Ok(PinReply { outcome, token_hex })
                    }
                };
                let _ = reply.send(reply_value);
            }
            AuthRequest::CheckToken {
                domain,
                token,
                refresh,
                reply,
            } => {
                let now = self.now_ms();
                let status = self.auth.check_token(domain, &token, refresh, now);
                let session = match status {
                    TokenStatus::Valid { .. } => self.auth.session_view(domain, &token, now),
                    _ => None,
                };
                let _ = reply.send(TokenReply { status, session });
            }
            AuthRequest::BeginUpload {
                domain,
                token,
                reply,
            } => {
                let lease = self
                    .auth
                    .begin_upload(domain, &token)
                    .map(|activity| UploadLease {
                        activity,
                        clock: Arc::clone(&self.services.clock),
                    });
                // oneshot 接收端若已取消，send 的错误值也会 drop 租约，及时记录上传结束时刻。
                let _ = reply.send(lease);
            }
            AuthRequest::CompatToggle {
                enable,
                confirmation,
                reply,
            } => {
                let result = if enable {
                    if confirmation.as_deref() != Some(COMPAT_CONFIRMATION_STRING) {
                        Err(PortalError::new(
                            ErrorCode::HostOriginForbidden403,
                            "compat confirmation string mismatch",
                        ))
                    } else {
                        self.enable_compat().await
                    }
                } else {
                    self.disable_compat().await.map(|()| self.compat_status())
                };
                let _ = reply.send(result);
            }
            #[cfg(feature = "test-util")]
            AuthRequest::Metrics { reply } => {
                use crate::test_support::PortalMetrics;
                let (secure_sessions, compat_sessions) = self.auth.session_counts();
                let ws = self.services.ws_sessions.counts();
                let _ = reply.send(PortalMetrics {
                    secure_sessions,
                    compat_sessions,
                    revoked_total: self.auth.revoked_total(),
                    in_flight_uploads: self.services.uploads.in_flight(),
                    live_ws_secure: ws.secure,
                    live_ws_compat: ws.compat,
                    secure_generation: self.auth.generation(SessionDomain::Secure),
                    compat_generation: self.auth.generation(SessionDomain::Compat),
                    failed_attempts: self.auth.failed_attempts(SessionDomain::Secure),
                    locked_until_ms: self.auth.locked_until(SessionDomain::Secure, self.now_ms()),
                    compat_enabled: self.compat.is_some(),
                    tracked_tasks: self.services.tracker.len(),
                });
            }
        }
    }

    async fn handle_command(&mut self, command: PortalCommand) {
        match command {
            PortalCommand::Shutdown { reply } => {
                // 停机命令由主循环拦截；此处不可达，仍以确定性行为收尾（绝不 panic）。
                tracing::error!(event = "portal.shutdown_misrouted");
                let _ = reply.send(Err(PortalError::stopped()));
            }
            PortalCommand::Info { reply } => {
                let _ = reply.send(self.info());
            }
            PortalCommand::RevokeAllSessions { reply } => {
                let generation = Arc::clone(&self.services.generation);
                let update = generation.synchronize().await;
                let report = self.auth.revoke_all();
                update.push(SessionDomain::Secure, report.secure_generation);
                update.push(SessionDomain::Compat, report.compat_generation);
                drop(update);
                tracing::info!(
                    event = "portal.sessions.revoked",
                    count = report.secure_revoked + report.compat_revoked
                );
                self.wait_generation_idle(None).await;
                if let Err(error) = self.persist("sessions revoked").await {
                    tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
                }
                let info = self.info();
                self.services.emit(PortalEvent::ControlApplied { info });
                let _ = reply.send(report.secure_revoked.saturating_add(report.compat_revoked));
            }
            PortalCommand::RotatePin { reply } => {
                // 仅 Ok 时广播；Err 原样透传，闭包不读取 PIN 值。
                let result = self.auth.rotate_pin(SessionDomain::Secure).inspect(|_| {
                    tracing::info!(event = "portal.pin.rotated");
                    let info = self.info();
                    self.services.emit(PortalEvent::ControlApplied { info });
                });
                let _ = reply.send(result);
            }
            PortalCommand::CurrentPin { reply } => {
                let _ = reply.send(self.auth.current_pin(SessionDomain::Secure));
            }
            PortalCommand::CurrentCompatPin { reply } => {
                let result = if self.compat.is_some() {
                    self.auth.current_pin(SessionDomain::Compat)
                } else {
                    Err(PortalError::new(
                        ErrorCode::HostOriginForbidden403,
                        "compat http is not enabled",
                    ))
                };
                let _ = reply.send(result);
            }
            PortalCommand::ChangePort { port, reply } => {
                let _ = reply.send(self.change_port(port).await);
            }
            PortalCommand::UpdateAddresses {
                lan_addrs,
                host_local_name,
                reply,
            } => {
                let _ = reply.send(self.update_addresses(lan_addrs, host_local_name).await);
            }
            PortalCommand::EnableCompatHttp {
                confirmation,
                reply,
            } => {
                let result = if confirmation == COMPAT_CONFIRMATION_STRING {
                    self.enable_compat().await
                } else {
                    Err(PortalError::new(
                        ErrorCode::HostOriginForbidden403,
                        "compat confirmation string mismatch",
                    ))
                };
                let _ = reply.send(result);
            }
            PortalCommand::DisableCompatHttp { reply } => {
                let _ = reply.send(self.disable_compat().await);
            }
            PortalCommand::CompatStatus { reply } => {
                let _ = reply.send(self.compat_status());
            }
            PortalCommand::SetCompatPublishMode { enabled, reply } => {
                self.services
                    .compat_publish_mode
                    .store(enabled, Ordering::SeqCst);
                let _ = reply.send(());
            }
            PortalCommand::CompatPublishMode { reply } => {
                let _ = reply.send(self.services.compat_publish_mode.load(Ordering::SeqCst));
            }
        }
    }

    async fn enable_compat(&mut self) -> Result<CompatStatus, PortalError> {
        if self.compat.is_some() {
            return Ok(self.compat_status());
        }
        let expires_at_ms = self.now_ms().saturating_add(COMPAT_HTTP_MAX_MS);
        // 先建立独立 PIN / 令牌域，再开放明文监听；代次更新与最终发布共用闸门。
        let generation = Arc::clone(&self.services.generation);
        let update = generation.synchronize().await;
        let reset = self.auth.reset_compat_domain();
        update.push(
            SessionDomain::Compat,
            self.auth.generation(SessionDomain::Compat),
        );
        drop(update);
        if let Err(error) = reset {
            self.wait_generation_idle(Some(SessionDomain::Compat)).await;
            return Err(error);
        }
        let extra_hosts = self.config.allowed_hosts.clone();
        let lan_addrs = self.lan_addrs.clone();
        let host_local_name = self.host_local_name.clone();
        self.services
            .compat_expires_at_ms
            .send_replace(Some(expires_at_ms));
        let server = match start_compat(
            self.services.clone(),
            SocketAddr::new(self.config.bind_ip, self.config.compat_listen_port),
            move |port| {
                let mut hosts =
                    crate::config::allowed_hosts_for(&lan_addrs, host_local_name.as_deref(), port);
                hosts.extend(
                    extra_hosts
                        .iter()
                        .map(|host| crate::config::replace_host_port(host, port)),
                );
                hosts.sort();
                hosts.dedup();
                hosts
            },
            self.info().urls,
        )
        .await
        {
            Ok(server) => server,
            Err(error) => {
                self.services.compat_expires_at_ms.send_replace(None);
                return Err(error);
            }
        };
        self.compat = Some(server);
        self.compat_expires_at_ms = Some(expires_at_ms);
        let status = self.compat_status();
        tracing::info!(
            event = "portal.compat.enabled",
            port = status.port.unwrap_or(0)
        );
        if let Some(port) = status.port {
            self.services.emit(PortalEvent::CompatEnabled {
                port,
                expires_at_ms,
            });
        }
        self.services.emit_ws(
            WsScope::All,
            format!(
                r#"{{"type":"compat_enabled","port":"{}","expires_at_ms":"{expires_at_ms}"}}"#,
                status.port.unwrap_or(0)
            ),
        );
        Ok(status)
    }

    async fn disable_compat(&mut self) -> Result<(), PortalError> {
        let Some(server) = self.compat.take() else {
            self.compat_expires_at_ms = None;
            self.services.compat_expires_at_ms.send_replace(None);
            return Ok(());
        };
        // 先停止 accept 并在代次闸门内失效凭据，随后清理活动请求再等待 graceful shutdown。
        server.stop_accepting();
        self.compat_expires_at_ms = None;
        self.services.compat_expires_at_ms.send_replace(None);
        let generation = Arc::clone(&self.services.generation);
        let update = generation.synchronize().await;
        let reset = self.auth.reset_compat_domain();
        update.push(
            SessionDomain::Compat,
            self.auth.generation(SessionDomain::Compat),
        );
        drop(update);
        self.wait_generation_idle(Some(SessionDomain::Compat)).await;
        let stopped = server.stop().await;
        tracing::info!(event = "portal.compat.disabled");
        self.services.emit(PortalEvent::CompatDisabled);
        self.services
            .emit_ws(WsScope::All, r#"{"type":"compat_disabled"}"#.to_owned());
        reset?;
        stopped
    }

    /// 一键换端口。合法端口与 [`crate::config::PortalConfig::validate`] 同一口径：`1024..=65535`；
    /// 仅 `test-util`（默认关闭）在回环监听上另接受 `0`，由内核原子分配临时端口，集成测试因此不必
    /// 「先探后重绑」。生产构建恒拒绝 `0`。
    async fn change_port(&mut self, port: u16) -> Result<PortalInfo, PortalError> {
        #[cfg(feature = "test-util")]
        let ephemeral_test_listener = port == 0 && self.config.bind_ip.is_loopback();
        #[cfg(not(feature = "test-util"))]
        let ephemeral_test_listener = false;
        if !ephemeral_test_listener && !(MIN_LISTEN_PORT..=MAX_LISTEN_PORT).contains(&port) {
            return Err(PortalError::new(
                ErrorCode::ProtocolViolation,
                "invalid portal configuration: listen_port",
            ));
        }
        let old_port = self.https()?.port;
        if port == old_port {
            return Ok(self.info());
        }
        let stopped = self.stop_https().await;
        if let Err(error) = stopped {
            tracing::warn!(event = "portal.https.stop_failed", error = %error);
        }
        let services = self.services.clone();
        let https_tier = self.https_tier.clone();
        match start_https(
            services,
            https_tier,
            SocketAddr::new(self.config.bind_ip, port),
        )
        .await
        {
            Ok(listener) => {
                self.https = Some(listener);
                self.https_tier.boundary.send_replace(self.https_boundary());
                tracing::info!(event = "portal.port.changed", port);
                let info = self.info();
                self.services
                    .emit(PortalEvent::ControlApplied { info: info.clone() });
                Ok(info)
            }
            Err(error) => {
                // 回滚到原端口；回滚也失败则门户失去监听（后续调用返回 stopped / 不可达）。
                match start_https(
                    self.services.clone(),
                    self.https_tier.clone(),
                    SocketAddr::new(self.config.bind_ip, old_port),
                )
                .await
                {
                    Ok(listener) => {
                        self.https = Some(listener);
                        self.https_tier.boundary.send_replace(self.https_boundary());
                    }
                    Err(rollback_error) => {
                        tracing::error!(event = "portal.port.rollback_failed", error = %rollback_error);
                    }
                }
                Err(error)
            }
        }
    }

    async fn update_addresses(
        &mut self,
        lan_addrs: Vec<IpAddr>,
        host_local_name: Option<String>,
    ) -> Result<PortalInfo, PortalError> {
        let invalid = |what: &str| {
            PortalError::new(
                ErrorCode::ProtocolViolation,
                format!("invalid portal configuration: {what}"),
            )
        };
        if lan_addrs.is_empty() && host_local_name.is_none() {
            return Err(invalid("lan_addrs and host_local_name are both empty"));
        }
        if lan_addrs
            .iter()
            .any(|ip| ip.is_multicast() || ip.is_unspecified())
        {
            return Err(invalid("lan_addrs"));
        }
        if let Some(name) = &host_local_name
            && (name.is_empty()
                || name.len() > MAX_HOST_LOCAL_NAME_BYTES
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
                || name.starts_with('.')
                || name.ends_with('.')
                || name.contains(".."))
        {
            return Err(invalid("host_local_name"));
        }
        let sans = canonical_san_list(&lan_addrs, host_local_name.as_deref());
        self.https()?;
        let resigned = if should_resign(Some(&self.material.record), &sans) {
            let key_pkcs8_der = self.material.key_pkcs8_der.clone();
            let name = host_local_name.clone();
            let addrs = lan_addrs.clone();
            let record = self
                .services
                .tracker
                .spawn_blocking(move || {
                    crate::tls_cert::resign(&key_pkcs8_der, &addrs, name.as_deref())
                })
                .await
                .map_err(|_| PortalError::io("certificate resign task failed"))??;
            let identity = TlsIdentity {
                key_pkcs8_der: self.material.key_pkcs8_der.clone(),
                cert_der: record
                    .cert_der()
                    .ok_or_else(|| PortalError::io("stored certificate is not valid base64"))?,
                fingerprint_hex: record.fingerprint_hex.clone(),
            };
            let config = identity
                .server_config()
                .map_err(|_| PortalError::io("certificate and private key do not match"))?;
            self.auth.invalidate_certificate_verification();
            self.services.tls_config.send_replace(config);
            self.services
                .certificate
                .send_replace(Arc::new(CertificateView::from(&identity)));
            self.material.record = record;
            true
        } else {
            false
        };
        self.lan_addrs = lan_addrs;
        self.host_local_name = host_local_name;
        self.https_tier.boundary.send_replace(self.https_boundary());
        let info = self.info();
        if resigned {
            tracing::info!(event = "portal.certificate.resigned");
            self.services.emit(PortalEvent::CertificateReSigned {
                fingerprint_hex: info.fingerprint_hex.clone(),
            });
            if let Err(error) = self.persist("certificate resigned").await {
                tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
            }
        }
        self.services
            .emit(PortalEvent::ControlApplied { info: info.clone() });
        Ok(info)
    }

    async fn stop_https(&mut self) -> Result<(), PortalError> {
        match self.https.take() {
            Some(listener) => listener.stop().await,
            None => Ok(()),
        }
    }

    /// 停机序列：停止监听（兼容档 ≤ 2 s）→ 关闭全部 WS → 上传清理 → 汇合任务 → 落盘最终状态 → 回执。
    async fn shutdown(mut self, reply: ShutdownReply) {
        let started = std::time::Instant::now();
        self.services.shutdown.cancel();
        let generation = Arc::clone(&self.services.generation);
        let update = generation.synchronize().await;
        let report = self.auth.revoke_all();
        update.push(SessionDomain::Secure, report.secure_generation);
        update.push(SessionDomain::Compat, report.compat_generation);
        drop(update);
        let mut first_error: Option<PortalError> = None;
        let was_compat = self.compat.is_some();
        if let Some(server) = self.compat.take()
            && let Err(error) = server.stop().await
        {
            first_error.get_or_insert(error);
        }
        if let Some(listener) = self.https.take()
            && let Err(error) = listener.stop().await
        {
            first_error.get_or_insert(error);
        }
        let remaining_ws = self
            .services
            .ws_sessions
            .wait_idle(None, WS_CLOSE_GRACE_MS)
            .await;
        if remaining_ws > 0 {
            tracing::warn!(
                event = "portal.ws.close_grace_exceeded",
                remaining = remaining_ws
            );
        }
        if !self.services.uploads.wait_idle(PART_CLEANUP_MS).await {
            tracing::warn!(event = "portal.upload.cleanup_budget_exceeded");
        }
        if let Err(error) =
            drain_tasks(&self.services, Duration::from_millis(HTTPS_STOP_BUDGET_MS)).await
        {
            first_error.get_or_insert(error);
        }
        self.expire_locks().await;
        if let Err(error) = self.persist("shutdown").await {
            tracing::warn!(event = "portal.secrets.persist_failed", error = %error);
            first_error.get_or_insert(error);
        }
        if was_compat {
            self.services.emit(PortalEvent::CompatDisabled);
        }
        let result = match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        };
        tracing::info!(
            event = "portal.stopped",
            elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            tasks = self.services.tracker.len(),
        );
        self.services.emit(PortalEvent::Stopped);
        if let Some(reply) = reply {
            let _ = reply.send(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PIN_MAX_FAILURES;

    fn services() -> Services {
        let (requests, _request_rx) = mpsc::channel(REQUEST_CAPACITY);
        let directory = crate::testutil::TempDir::new("node-services");
        let tls = crate::tls_cert::load_or_create_identity(
            directory.path(),
            None,
            &[IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
            Some("test.local"),
        )
        .expect("test TLS material")
        .identity()
        .expect("test TLS identity")
        .server_config()
        .expect("complete test TLS server config");
        Services {
            clock: Arc::new(Clock::new()),
            requests,
            events: broadcast::channel(EVENT_CHANNEL_CAPACITY).0,
            ws_events: broadcast::channel(WS_EVENT_CHANNEL_CAPACITY).0,
            generation: Arc::new(GenerationWatch::new(0, 0)),
            uploads: Arc::new(UploadSlot::new()),
            ws_sessions: Arc::new(WsSessions::new()),
            receive_dir: Arc::new(PathBuf::new()),
            app_data_dir: Arc::new(directory.path().to_path_buf()),
            compat_publish_mode: Arc::new(AtomicBool::new(false)),
            certificate: watch::channel(Arc::new(CertificateView {
                fingerprint_hex: "0".repeat(64),
                first16: "0".repeat(16),
                last16: "0".repeat(16),
            }))
            .0,
            tls_config: watch::channel(tls).0,
            compat_expires_at_ms: watch::channel(None).0,
            shutdown: CancellationToken::new(),
            tracker: TaskTracker::new(),
            aborts: Arc::new(TaskAborts::default()),
        }
    }

    #[tokio::test]
    async fn drain_timeout_aborts_registered_tasks_instead_of_orphaning() {
        let services = services();
        // 模拟一个不响应 `shutdown` 取消的异步任务：只记录错误就退出会把它留成孤儿。
        let pending = services.tracker.spawn(std::future::pending::<()>());
        services.aborts.register(&pending);
        let result = drain_tasks(&services, Duration::from_millis(10)).await;
        assert!(result.is_err(), "超预算必须如实报错，不得静默成功");
        assert!(
            services.tracker.is_empty(),
            "abort 后二次汇合必须清零，不留孤儿任务"
        );
        assert!(pending.await.is_err(), "未响应取消的已登记任务必须被 abort");
    }

    #[tokio::test]
    async fn drain_within_budget_does_not_abort() {
        let services = services();
        let finished = services.tracker.spawn(async {});
        services.aborts.register(&finished);
        drain_tasks(&services, Duration::from_millis(1_000))
            .await
            .expect("预算内应正常汇合");
        assert!(services.tracker.is_empty());
        assert!(finished.await.is_ok(), "预算内完成的任务不得被 abort");
    }

    #[tokio::test]
    async fn task_aborts_prunes_finished_handles_and_stays_bounded() {
        let aborts = TaskAborts::default();
        for _ in 0..32 {
            let handle = tokio::spawn(async {});
            aborts.register(&handle);
            handle.await.expect("short task completes");
        }
        assert_eq!(
            aborts.len(),
            0,
            "completed tasks must be pruned immediately"
        );

        let pending = tokio::spawn(std::future::pending::<()>());
        aborts.register(&pending);
        assert_eq!(aborts.len(), 1);
        aborts.abort_all();
        assert!(pending.await.is_err());
        assert_eq!(aborts.len(), 0);
    }

    #[test]
    fn boundary_origins_derive_from_hosts() {
        let boundary = Boundary::new(
            "https",
            vec!["127.0.0.1:8443".to_owned(), "[::1]:8443".to_owned()],
            vec!["https://127.0.0.1:8443".to_owned()],
        );
        assert_eq!(
            boundary.allowed_origins,
            vec!["https://127.0.0.1:8443", "https://[::1]:8443"]
        );
        assert_eq!(boundary.scheme, "https");
    }

    #[tokio::test]
    async fn generation_watch_publishes_per_domain() {
        let watch = GenerationWatch::new(3, 9);
        let mut secure = watch.subscribe(SessionDomain::Secure);
        let mut compat = watch.subscribe(SessionDomain::Compat);
        let update = watch.synchronize().await;
        update.push(SessionDomain::Secure, 4);
        drop(update);
        assert!(secure.changed().await.is_ok());
        assert_eq!(*secure.borrow(), 4);
        assert_eq!(*compat.borrow(), 9);
        assert!(
            tokio::time::timeout(Duration::from_millis(20), compat.changed())
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn generation_change_before_publish_rejects_the_stale_upload() {
        let watch = GenerationWatch::new(3, 9);
        let update = watch.synchronize().await;
        update.push(SessionDomain::Secure, 4);
        let mut published = false;
        let result = update.publish_if_current(SessionDomain::Secure, 3, || {
            published = true;
        });
        assert!(result.is_none());
        assert!(!published);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn generation_publish_gate_holds_through_the_publish_callback() {
        let watch = Arc::new(GenerationWatch::new(3, 9));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();
        let publishing_watch = Arc::clone(&watch);
        let tracker = TaskTracker::new();
        let publisher = tracker.spawn_blocking(move || {
            let update = publishing_watch.synchronize_blocking();
            update.publish_if_current(SessionDomain::Secure, 3, || {
                entered_tx.send(()).expect("signal publish entry");
                continue_rx.recv().expect("release publish callback");
            })
        });

        entered_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("publisher enters guarded callback");
        assert!(watch.publish_gate.try_lock().is_err());
        assert_eq!(watch.current_generation(SessionDomain::Secure), 3);
        continue_tx.send(()).expect("release publisher");
        assert_eq!(publisher.await.expect("publisher task joins"), Some(()));
        tracker.close();
        tracker.wait().await;

        let update = watch.synchronize().await;
        update.push(SessionDomain::Secure, 4);
        assert_eq!(watch.current_generation(SessionDomain::Secure), 4);
    }

    #[tokio::test]
    async fn ws_registration_counts_and_wait_idle() {
        let sessions = Arc::new(WsSessions::new());
        assert_eq!(sessions.wait_idle(None, 50).await, 0);
        let first = sessions.register(SessionDomain::Secure);
        let second = sessions.register(SessionDomain::Compat);
        assert_eq!(sessions.wait_idle(Some(SessionDomain::Secure), 20).await, 1);
        drop(first);
        assert_eq!(
            sessions.wait_idle(Some(SessionDomain::Secure), 200).await,
            0
        );
        assert_eq!(sessions.wait_idle(None, 20).await, 1);
        drop(second);
        assert_eq!(sessions.wait_idle(None, 200).await, 0);
    }

    #[tokio::test]
    async fn upload_slot_tracks_in_flight() {
        let slot = UploadSlot::new();
        assert!(slot.wait_idle(10).await);
        slot.enter();
        assert!(!slot.wait_idle(20).await);
        slot.leave();
        assert!(slot.wait_idle(200).await);
        assert_eq!(slot.semaphore.available_permits(), UPLOAD_SLOTS);
    }

    #[test]
    fn certificate_view_splits_fingerprint() {
        let identity = TlsIdentity {
            key_pkcs8_der: vec![],
            cert_der: vec![],
            fingerprint_hex: "0123456789abcdef".repeat(4),
        };
        let view = CertificateView::from(&identity);
        assert_eq!(view.first16, "0123456789abcdef");
        assert_eq!(view.last16, "0123456789abcdef");
        assert_eq!(view.fingerprint_hex.len(), 64);
        let services = services();
        services.certificate.send_replace(Arc::new(view));
        assert_eq!(
            services.certificate.borrow().fingerprint_hex,
            identity.fingerprint_hex
        );
        assert_eq!(PIN_MAX_FAILURES, 5);
    }
}
