// SPDX-License-Identifier: MIT OR Apache-2.0
//! 节点生命周期、有界命令分发、T0/T2 建链与事实型 R3 探测。

use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use futures::FutureExt;
use futures::future::BoxFuture;
use futures::stream::{FuturesUnordered, StreamExt};
use gridyard_proto::ProtoError;
use gridyard_proto::control::{ChatMsg, ControlFrame, LinkTier};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::generation::SessionRegistry;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::state_machine::{TransferEvent, TransferState};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::api::{
    ConnectionInfo, NetCommand, NetEvent, NetHandle, PeerId, PeerTarget, TransferStart, TrustGate,
};
use crate::config::NetConfig;
use crate::error::NetError;
use crate::identity::Identity;
use crate::session::{Link, LinkCmd, Role, TransferLink, TransferPort};
use crate::tasks::TaskOwner;
use crate::tls::{RpkStream, TransportStream};
use crate::transfer::{self, SenderArgs, StagingStore};
use crate::util::{is_lan_or_loopback, now_ms};

const QUEUE: usize = 256;
const DRAIN_BUDGET: Duration = Duration::from_secs(2);
const MAX_TRANSFER_GENERATIONS: usize = 1024;

type ConnectReply = oneshot::Sender<Result<ConnectionInfo, NetError>>;

/// 每对端每进程的代次水位；CAS 原子完成检查及更新。
#[derive(Default)]
pub(crate) struct PeerCell {
    pub newest_gen: AtomicU64,
}

impl PeerCell {
    /// `None` 表示握手尚未完成，不能把两个未绑定值当成同一代连接。
    pub(crate) fn is_active_binding(&self, connection: Option<u64>, binding: Option<u64>) -> bool {
        connection.is_some_and(|generation| {
            generation != 0
                && binding == Some(generation)
                && generation == self.newest_gen.load(Ordering::SeqCst)
        })
    }

    pub(crate) fn next_proposal(&self) -> Result<u64, NetError> {
        self.newest_gen
            .load(Ordering::SeqCst)
            .checked_add(1)
            .ok_or_else(|| NetError::violation("connection_generation_exhausted"))
    }

    pub(crate) fn note_remote_highest(&self, highest: u64) {
        self.newest_gen.fetch_max(highest, Ordering::SeqCst);
    }

    pub(crate) fn observe_open(&self, proposed: u64) -> Result<(), ProtoError> {
        let mut highest = self.newest_gen.load(Ordering::SeqCst);
        loop {
            if proposed == 0 || proposed <= highest {
                return Err(ProtoError::NonMonotonicGeneration {
                    attempted: proposed,
                    highest,
                });
            }
            match self.newest_gen.compare_exchange(
                highest,
                proposed,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return Ok(()),
                Err(current) => highest = current,
            }
        }
    }
}

pub(crate) enum HubMsg {
    PlanReady {
        command: Box<NetCommand>,
        result: Result<transfer::SendPlan, NetError>,
    },
    TransportReady {
        stream: Box<RpkStream<TcpStream>>,
        scope: Option<CancellationToken>,
        role: Role,
        reply: Option<ConnectReply>,
    },
    ConnectFailed {
        peer_id: PeerId,
        error: NetError,
    },
    LinkReady {
        link_id: u64,
        peer_id: PeerId,
        conn_gen: u64,
        info: ConnectionInfo,
        cmd_tx: mpsc::Sender<LinkCmd>,
        cancel: CancellationToken,
    },
    LinkClosed {
        conn_gen: Option<u64>,
        link_id: u64,
        peer_id: PeerId,
        error: Option<NetError>,
    },
    TransferClosed {
        session_id: SessionId,
        generation: u64,
        terminal: bool,
    },
}

/// 节点级传输续传事实；只保存跨连接需要的已发布条目与中断标记。
#[derive(Debug, Clone, Default)]
pub(crate) struct TransferResumeState {
    /// 已在接收端无覆盖发布的条目序号。
    pub saved_entries: HashSet<u32>,
    /// 最近一次连接是否以可恢复中断结束。
    pub interrupted: bool,
}

/// 所有连接只共享不可变配置、短小索引和通信句柄，不共享跨 I/O 的巨型锁。
pub(crate) struct NodeCtx {
    pub coord: watch::Sender<Option<crate::coord_client::Route>>,
    pub config: NetConfig,
    device_name: watch::Receiver<String>,
    pub identity: Identity,
    pub listen_port: u16,
    pub staging: Arc<StagingStore>,
    pub tracker: Arc<TaskOwner>,
    pub cancel: CancellationToken,
    pub hub_tx: mpsc::Sender<HubMsg>,
    /// 按 `session_id` 共享传输状态机，保留跨连接的 `Interrupted` 与硬终态闸门。
    pub sessions: Arc<Mutex<SessionRegistry>>,
    /// 按 `session_id` 保存接收端已发布条目和可恢复中断事实；锁内只做 map 操作。
    pub transfer_resume: Arc<Mutex<HashMap<SessionId, TransferResumeState>>>,
    /// A session remains bound to its authenticated peer across interrupted connections.
    pub transfer_peers: Mutex<HashMap<SessionId, PeerId>>,
    event_tx: mpsc::Sender<NetEvent>,
    link_sequence: AtomicU64,
    pub(crate) probe_gate: tokio::sync::Semaphore,
    /// 兼容发布模式开关（默认 `false` = 严格无覆盖原子发布 fail-closed）。
    pub(crate) compat_publish_mode: Arc<AtomicBool>,
    /// 临时中继宿主会话级授权开关（默认取 `config.relay_host_enabled`，生产恒 `false`，不跨重启）。
    pub(crate) relay_host_authorized: Arc<AtomicBool>,
}

impl NodeCtx {
    /// Clone the current name before doing any network I/O.
    pub(crate) fn device_name(&self) -> String {
        self.device_name.borrow().clone()
    }

    /// 查询一个传输会话的跨连接续传事实。
    pub(crate) async fn transfer_resume_state(
        &self,
        session_id: &SessionId,
    ) -> Option<TransferResumeState> {
        self.transfer_resume.lock().await.get(session_id).cloned()
    }

    /// 登记传输会话开始或续传，保留已经发布的条目集合。
    pub(crate) async fn begin_transfer(&self, session_id: SessionId) {
        let mut states = self.transfer_resume.lock().await;
        let state = states.entry(session_id).or_default();
        state.interrupted = false;
    }

    /// 登记一个已无覆盖发布的条目。
    pub(crate) async fn note_saved_entry(&self, session_id: SessionId, file_index: u32) {
        self.transfer_resume
            .lock()
            .await
            .entry(session_id)
            .or_default()
            .saved_entries
            .insert(file_index);
    }

    /// 把在途会话提升为节点级可续传 `Interrupted` 事实。
    pub(crate) async fn mark_transfer_interrupted(&self, session_id: SessionId) {
        self.transfer_resume
            .lock()
            .await
            .entry(session_id)
            .or_default()
            .interrupted = true;
    }

    /// 硬终态清理可续传事实；共享 `SessionRegistry` 仍保留终态拒绝闸门。
    pub(crate) async fn clear_transfer_resume(&self, session_id: &SessionId) {
        self.transfer_resume.lock().await.remove(session_id);
    }

    pub(crate) fn next_link_id(&self) -> u64 {
        self.link_sequence.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) async fn emit(&self, event: NetEvent) {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => {},
            _ = self.event_tx.send(event) => {},
        }
    }

    pub(crate) async fn hub(&self, message: HubMsg) {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => {},
            _ = self.hub_tx.send(message) => {},
        }
    }
}

/// 节点拥有者；调用方必须保留它并显式调用 `shutdown()` 或 `wait()` 汇合。
#[must_use = "保留节点拥有者并显式 shutdown/wait，不能丢弃后台任务"]
pub struct NetNode {
    pub(crate) ctx: std::sync::Weak<NodeCtx>,
    pub(crate) coord_task: Option<JoinHandle<()>>,
    device_name: watch::Sender<String>,
    local_addr: SocketAddr,
    disco_local_addr: Option<SocketAddr>,
    peer_id: PeerId,
    local_pubkey: Hex64,
    cancel: CancellationToken,
    tracker: Arc<TaskOwner>,
    actor_tracker: TaskTracker,
    /// `Option` 以便反复 `shutdown_with_budget` 重试时不会二次 poll 已完成的 `JoinHandle`。
    actor: Option<JoinHandle<Result<(), NetError>>>,
}

async fn bind_discovery_socket(
    configured: SocketAddr,
    tcp_port: u16,
) -> Option<(UdpSocket, SocketAddr)> {
    let preferred = if configured.port() == 0 {
        SocketAddr::new(configured.ip(), tcp_port)
    } else {
        configured
    };
    match UdpSocket::bind(preferred).await {
        Ok(socket) => match socket.local_addr() {
            Ok(addr) => Some((socket, addr)),
            Err(_) => None,
        },
        Err(_) => {
            tracing::debug!(
                target: "gridyard_net::discovery",
                reason = "preferred_discovery_bind_failed",
                "retrying discovery on an ephemeral port"
            );
            let fallback = SocketAddr::new(preferred.ip(), 0);
            match UdpSocket::bind(fallback).await {
                Ok(socket) => match socket.local_addr() {
                    Ok(addr) => Some((socket, addr)),
                    Err(_) => None,
                },
                Err(_) => {
                    tracing::debug!(
                        target: "gridyard_net::discovery",
                        reason = "ephemeral_discovery_bind_failed",
                        "discovery listener unavailable"
                    );
                    None
                }
            }
        }
    }
}

impl NetNode {
    /// 加载身份和暂存索引、绑定监听并启动 Actor，返回拥有者、命令句柄和有界事件接收器。
    /// 端口为 `0` 时由 OS 分配；不执行 DNS 解析。此函数不获取组合根已持有的单实例锁。
    pub async fn start(
        config: NetConfig,
    ) -> Result<(Self, NetHandle, mpsc::Receiver<NetEvent>), NetError> {
        Self::start_with_resume_limits(
            config,
            transfer::meta::DEFAULT_QUOTA_BYTES,
            transfer::meta::DEFAULT_TTL_MS,
        )
        .await
    }

    /// 按宿主在启动时读回的续传配额及保留毫秒数打开暂存区，运行中不更改清理策略。
    pub async fn start_with_resume_limits(
        config: NetConfig,
        quota_bytes: u64,
        ttl_ms: u64,
    ) -> Result<(Self, NetHandle, mpsc::Receiver<NetEvent>), NetError> {
        Self::start_inner(config, None, quota_bytes, ttl_ms).await
    }

    /// 以显式有界发现宣告目标启动节点（仅允许回环 / LAN / IPv4 广播 / IPv6 链路本地组播）。
    pub async fn start_with_disco_targets(
        config: NetConfig,
        disco_targets: Vec<SocketAddr>,
    ) -> Result<(Self, NetHandle, mpsc::Receiver<NetEvent>), NetError> {
        if disco_targets.len() > crate::disco::MAX_DISCO_TARGETS
            || disco_targets.iter().any(|target| {
                target.port() == 0 || !crate::disco::is_allowed_disco_target(target.ip())
            })
        {
            return Err(NetError::violation("invalid_disco_targets"));
        }
        Self::start_inner(
            config,
            Some(disco_targets),
            transfer::meta::DEFAULT_QUOTA_BYTES,
            transfer::meta::DEFAULT_TTL_MS,
        )
        .await
    }

    async fn start_inner(
        config: NetConfig,
        explicit_disco_targets: Option<Vec<SocketAddr>>,
        quota_bytes: u64,
        ttl_ms: u64,
    ) -> Result<(Self, NetHandle, mpsc::Receiver<NetEvent>), NetError> {
        if config.device_name.len() > 64
            || !config.params.is_within_probe_politeness()
            || config
                .announced_addrs
                .iter()
                .any(|ip| !is_lan_or_loopback(*ip))
        {
            return Err(NetError::violation("invalid_net_config"));
        }
        let app = config.app_data_dir.clone();
        let cancel = CancellationToken::new();
        let owner = Arc::new(TaskOwner::new());
        let identity_app = app.clone();
        let identity_owner = Arc::clone(&owner);
        let identity = identity_owner
            .blocking(move || Identity::load_or_create(&identity_app).map(|(id, _)| id))
            .await?;
        let (staging, _) = StagingStore::open(
            &config.app_data_dir,
            quota_bytes,
            ttl_ms,
            Arc::clone(&owner),
        )
        .await?;
        let send_resume_snapshots = transfer::meta::load_send_resumes(&app, owner.as_ref()).await?;
        let listener = bind_listener(&config)?;
        let local_addr = listener
            .local_addr()
            .map_err(|_| NetError::io("listen_address_failed"))?;
        let (disco_socket, disco_local_addr) = match config.disco_bind {
            Some(configured) => match bind_discovery_socket(configured, local_addr.port()).await {
                Some((socket, addr)) => (Some(socket), Some(addr)),
                None => (None, None),
            },
            None => (None, None),
        };
        let peer_id = identity.peer_id();
        let local_pubkey = Hex64::from_bytes(identity.pubkey());
        let transfer_peers = send_resume_snapshots
            .iter()
            .map(|(session_id, snapshot)| (*session_id, snapshot.peer_id))
            .collect();
        let transfer_generations = send_resume_snapshots
            .iter()
            .map(|(session_id, snapshot)| (*session_id, snapshot.generation))
            .collect();
        let transfer_generation_order = send_resume_snapshots.keys().copied().collect();
        let (command_tx, command_rx) = mpsc::channel(QUEUE);
        let (event_tx, event_rx) = mpsc::channel(QUEUE);
        let (hub_tx, hub_rx) = mpsc::channel(QUEUE);
        let initial_relay_authorized = config.relay_host_enabled;
        let (device_name, name_rx) = watch::channel(config.device_name.clone());
        let ctx = Arc::new(NodeCtx {
            coord: watch::channel(None).0,
            device_name: name_rx,
            config,
            identity,
            listen_port: local_addr.port(),
            staging: Arc::new(staging),
            tracker: Arc::clone(&owner),
            cancel: cancel.clone(),
            hub_tx,
            sessions: Arc::new(Mutex::new(SessionRegistry::new())),
            transfer_resume: Arc::new(Mutex::new(HashMap::new())),
            transfer_peers: Mutex::new(transfer_peers),
            event_tx,
            link_sequence: AtomicU64::new(1),
            probe_gate: tokio::sync::Semaphore::new(1),
            compat_publish_mode: Arc::new(AtomicBool::new(false)),
            relay_host_authorized: Arc::new(AtomicBool::new(initial_relay_authorized)),
        });
        let disco = disco_socket.map(|socket| match explicit_disco_targets {
            Some(targets) => {
                crate::disco::spawn_discovery_with_targets(Arc::clone(&ctx), socket, targets)
            }
            None => crate::disco::spawn_discovery(Arc::clone(&ctx), socket),
        });
        let tracker = Arc::clone(&ctx.tracker);
        let actor_tracker = TaskTracker::new();
        let weak_ctx = Arc::downgrade(&ctx);
        let actor = actor_tracker.spawn(
            NodeActor {
                ctx,
                listener: Some(listener),
                disco,
                command_rx,
                hub_rx,
                peers: HashMap::new(),
                links: HashMap::new(),
                pending: HashMap::new(),
                connect_targets: HashMap::new(),
                connect_retries: HashMap::new(),
                attempting_since: HashMap::new(),
                transfers: HashMap::new(),
                transfer_generations,
                transfer_plans: HashMap::new(),
                transfer_snapshots: send_resume_snapshots,
                transfer_generation_order,
                relay_host: None,
            }
            .run(),
        );
        Ok((
            Self {
                ctx: weak_ctx,
                coord_task: None,
                device_name,
                local_addr,
                disco_local_addr,
                peer_id,
                local_pubkey,
                cancel,
                tracker,
                actor_tracker,
                actor: Some(actor),
            },
            NetHandle::new(command_tx),
            event_rx,
        ))
    }

    /// Apply the persisted device name to future discovery and connection handshakes.
    pub fn update_device_name(&self, name: String) -> Result<(), NetError> {
        if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
            return Err(NetError::violation("invalid_device_name"));
        }
        self.device_name.send_replace(name);
        Ok(())
    }

    /// 实际监听地址（通配地址需由调用方替换成选定 LAN/回环地址后告知对端）。
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// 实际绑定的 UDP 发现地址；未配置或两次有界绑定均失败时为 `None`。
    #[must_use]
    pub const fn disco_local_addr(&self) -> Option<SocketAddr> {
        self.disco_local_addr
    }

    /// 本机 Ed25519 公钥的 PeerId。
    pub const fn peer_id(&self) -> PeerId {
        self.peer_id
    }

    /// 本机原始 Ed25519 公钥（32 B）的 64-hex 表示，不包含私钥材料。
    #[must_use]
    pub const fn local_pubkey(&self) -> Hex64 {
        self.local_pubkey
    }

    /// 当前由节点网络任务追踪器登记的后台任务数（仅测试 / 审计构建可见）。
    #[cfg(any(test, feature = "audit-guard"))]
    #[must_use]
    pub fn live_task_count(&self) -> usize {
        self.tracker.len()
    }

    /// 停接入、取消并在默认预算（`DRAIN_BUDGET`，`2 s`）内显式汇合全部网络任务。
    /// 超预算会 abort 后如实报错，绝不把未汇合或强制拆除写为成功。
    pub async fn shutdown(&mut self) -> Result<(), NetError> {
        self.shutdown_with_budget(DRAIN_BUDGET).await
    }

    /// 停接入、取消并在给定预算内显式 join 节点 Actor 与全部网络任务。
    ///
    /// 正常收敛返回 `Ok(())`；预算耗尽时先 abort 可中断任务再汇合，随后返回明确
    /// [`NetError`]（`network_drain_exceeded_budget` 或 `blocking_tasks_not_joined`），
    /// 绝不 drop `JoinHandle`、绝不启动后台 reaper、绝不把 abort 写成成功。
    pub async fn shutdown_with_budget(&mut self, budget: Duration) -> Result<(), NetError> {
        let deadline = tokio::time::Instant::now() + budget;
        self.cancel.cancel();
        self.actor_tracker.close();
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let grace = crate::tasks::abort_join_grace(remaining);
        let actor_deadline = deadline.checked_sub(grace).unwrap_or(deadline);
        let outcome: Result<(), NetError> = match self.actor.take() {
            Some(mut handle) => match tokio::time::timeout_at(actor_deadline, &mut handle).await {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => Err(NetError::io("node_actor_join_failed")),
                Err(_) => {
                    // Actor 未在协作窗口内退出：确定性 abort 并在同一 deadline 的剩余窗口内 join。
                    handle.abort();
                    let abort_remaining =
                        deadline.saturating_duration_since(tokio::time::Instant::now());
                    if abort_remaining.is_zero()
                        || tokio::time::timeout(abort_remaining, &mut handle)
                            .await
                            .is_err()
                    {
                        self.actor = Some(handle);
                    }
                    Err(NetError::io("network_drain_exceeded_budget"))
                }
            },
            None => Ok(()),
        };
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if !remaining.is_zero() {
            let _ = tokio::time::timeout(remaining, self.actor_tracker.wait()).await;
        }
        let drained = self.tracker.drain_until(deadline).await;
        match (outcome, drained) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(error), _) => Err(error),
            (Ok(()), Err(error)) => Err(error),
        }
    }

    /// 在经 `NetCommand::Shutdown` 停机后，以默认预算显式 join 节点 Actor 与网络任务。
    pub async fn wait(mut self) -> Result<(), NetError> {
        self.shutdown_with_budget(DRAIN_BUDGET).await
    }
}

pub(crate) fn bind_listener(config: &NetConfig) -> Result<TcpListener, NetError> {
    for port in config.listen.candidate_ports() {
        // On macOS/Windows, binding `[::]:port` with `IPV6_V6ONLY = false` can succeed even when
        // `0.0.0.0:port` or `127.0.0.1:port` is already occupied, leaving IPv4 traffic routed to
        // the other socket instead of falling back to the next port.
        if port != 0 {
            if let Err(err) = std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
                && err.kind() == std::io::ErrorKind::AddrInUse
            {
                continue;
            }
            if let Err(err) = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                && err.kind() == std::io::ErrorKind::AddrInUse
            {
                continue;
            }
            // Windows 上反方向同样成立：已绑定的双栈 `[::]:port` 不阻止 `0.0.0.0:port` 绑定，
            // 而 IPv4 连接会交给更具体的 IPv4 套接字。再按真实绑定口径探测一次双栈占用，
            // 否则中继监听器会回退到 `0.0.0.0:port` 并接管主监听器的全部 IPv4 流量。
            if let Err(err) = probe_dual_stack_port(port)
                && err.kind() == std::io::ErrorKind::AddrInUse
            {
                continue;
            }
        }
        // 无 IPv6 的宿主才使用 IPv4；两个 socket 均为 safe socket2 API。
        for ipv6 in [true, false] {
            let attempt = (|| -> std::io::Result<TcpListener> {
                let domain = if ipv6 {
                    socket2::Domain::IPV6
                } else {
                    socket2::Domain::IPV4
                };
                let socket = socket2::Socket::new(
                    domain,
                    socket2::Type::STREAM,
                    Some(socket2::Protocol::TCP),
                )?;
                if ipv6 {
                    socket.set_only_v6(false)?;
                }
                socket.set_nonblocking(true)?;
                let address = if ipv6 {
                    SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))
                } else {
                    SocketAddr::from((Ipv4Addr::UNSPECIFIED, port))
                };
                socket.bind(&address.into())?;
                socket.listen(128)?;
                TcpListener::from_std(socket.into())
            })();
            if let Ok(listener) = attempt {
                return Ok(listener);
            }
        }
    }
    Err(NetError::io("listen_candidates_exhausted"))
}

/// 与 [`bind_listener`] 真实绑定同口径的双栈 `[::]:port` 占用探测：只绑定不监听，返回即释放。
/// 无 IPv6 的宿主返回非 `AddrInUse` 的错误，调用方按「未知」放行。
fn probe_dual_stack_port(port: u16) -> std::io::Result<()> {
    let socket = socket2::Socket::new(
        socket2::Domain::IPV6,
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )?;
    socket.set_only_v6(false)?;
    socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, port)).into())?;
    Ok(())
}

struct LiveLink {
    id: u64,
    info: ConnectionInfo,
    tx: mpsc::Sender<LinkCmd>,
    cancel: CancellationToken,
}

struct NodeActor {
    ctx: Arc<NodeCtx>,
    listener: Option<TcpListener>,
    disco: Option<crate::disco::DiscoHandle>,
    command_rx: mpsc::Receiver<NetCommand>,
    hub_rx: mpsc::Receiver<HubMsg>,
    peers: HashMap<PeerId, Arc<PeerCell>>,
    links: HashMap<PeerId, LiveLink>,
    pending: HashMap<PeerId, Vec<ConnectReply>>,
    connect_targets: HashMap<PeerId, PeerTarget>,
    connect_retries: HashMap<PeerId, u8>,
    /// 每个 peer 最近一次发起连接时的 `link_sequence` 快照；用于把上一连接迟到的
    /// `LinkClosed`（`link_id < since`）与新尝试区分开，避免误拒新回执（AGENTS §2.3）。
    attempting_since: HashMap<PeerId, u64>,
    transfers: HashMap<SessionId, CancellationToken>,
    transfer_generations: HashMap<SessionId, u64>,
    transfer_plans: HashMap<SessionId, transfer::SendPlan>,
    transfer_snapshots: HashMap<SessionId, transfer::meta::SendResumeSnapshot>,
    transfer_generation_order: std::collections::VecDeque<SessionId>,
    relay_host: Option<crate::relay::RelayHost>,
}

impl NodeActor {
    fn remember_generation(&mut self, session_id: SessionId, generation: u64) {
        if let Some(highest) = self.transfer_generations.get_mut(&session_id) {
            if generation > *highest {
                *highest = generation;
            }
            return;
        }
        self.transfer_generations.insert(session_id, generation);
        self.transfer_generation_order.push_back(session_id);
        while self.transfer_generation_order.len() > MAX_TRANSFER_GENERATIONS {
            let Some(evicted) = self.transfer_generation_order.pop_front() else {
                break;
            };
            self.transfer_generations.remove(&evicted);
            self.transfer_plans.remove(&evicted);
            if let Some(cancel) = self.transfers.remove(&evicted) {
                cancel.cancel();
            }
        }
    }

    async fn run(mut self) -> Result<(), NetError> {
        let mut shutdown_reply = None;
        while let Some(listener) = self.listener.as_ref() {
            tokio::select! {
                biased;
                _ = self.ctx.cancel.cancelled() => break,
                command = self.command_rx.recv() => match command {
                    Some(NetCommand::Shutdown { reply }) => { shutdown_reply = Some(reply); break; },
                    Some(command) => self.command(command).await,
                    None => break,
                },
                message = self.hub_rx.recv() => if let Some(message) = message { self.message(message).await; },
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => self.accept(stream),
                    Err(_) => { self.ctx.cancel.cancel(); break; },
                },
            }
        }
        self.command_rx.close();
        drop(self.listener.take());
        self.ctx.cancel.cancel();
        if let Some(host) = self.relay_host.take()
            && let Err(error) = host.stop().await
        {
            tracing::error!(target: "gridyard_net::node", error = %error, "relay host stop failed during node shutdown");
        }
        // 已不处理 hub：先关闭收端，确保连接收尾不被满队列阻塞。
        self.hub_rx.close();
        for replies in self.pending.into_values() {
            for reply in replies {
                let _ = reply.send(Err(NetError::io("node_stopped")));
            }
        }
        if let Some(reply) = shutdown_reply {
            let _ = reply.send(());
        }
        // 统一的任务汇合与超预算 abort 由 `NetNode::shutdown_with_budget` 通过共享 `TaskOwner`
        // 的 `drain` 负责；Actor 自身只负责停接入与取消，绝不再做无界等待。
        Ok(())
    }

    fn accept(&self, stream: TcpStream) {
        let ctx = Arc::clone(&self.ctx);
        self.ctx.tracker.spawn(async move {
            let port = stream.peer_addr().ok().map(|addr| addr.port());
            let handshake = crate::tls::accept(stream, ctx.identity.signing_key(), ctx.identity.pubkey(), LinkTier::Tier0Direct, port);
            let result = tokio::select! {
                biased;
                _ = ctx.cancel.cancelled() => return,
                result = tokio::time::timeout(ctx.config.params.candidate_connect_timeout, handshake) => result,
            };
            if let Ok(Ok(stream)) = result {
                ctx.hub(HubMsg::TransportReady {
                    stream: Box::new(stream),
                    role: Role::Responder, scope:None,
                    reply: None,
                })
                .await;
            }
        });
    }

    fn connect(&mut self, target: PeerTarget, reply: ConnectReply) {
        if let Some(link) = self.links.get(&target.peer_id) {
            let _ = reply.send(Ok(link.info.clone()));
            return;
        }
        let peer_id = target.peer_id;
        if let Some(replies) = self.pending.get_mut(&peer_id) {
            replies.push(reply);
            return;
        }
        self.attempting_since
            .insert(peer_id, self.ctx.link_sequence.load(Ordering::Relaxed));
        self.pending.insert(peer_id, vec![reply]);
        self.connect_targets.insert(peer_id, target.clone());
        self.connect_retries.insert(peer_id, 0);
        let ctx = Arc::clone(&self.ctx);
        self.ctx.tracker.spawn(async move {
            let result = connect_path(Arc::clone(&ctx), target).await;
            match result {
                Ok((stream, role, scope)) => {
                    ctx.hub(HubMsg::TransportReady {
                        stream: Box::new(stream),
                        role,
                        scope,
                        reply: None,
                    })
                    .await;
                }
                Err(error) => {
                    ctx.hub(HubMsg::ConnectFailed { peer_id, error }).await;
                }
            }
        });
    }

    async fn message(&mut self, message: HubMsg) {
        match message {
            HubMsg::PlanReady { command, result } => {
                self.command_prepared(*command, Some(result)).await;
            }
            HubMsg::TransportReady {
                stream,
                role,
                scope,
                reply,
            } => {
                let peer_id =
                    gridyard_proto::control::hello::peer_id_from_pubkey(&stream.peer_pubkey());
                if let Some(reply) = reply {
                    self.pending.entry(peer_id).or_default().push(reply);
                }
                let peer = self.peers.entry(peer_id).or_default();
                // Never persist UI-supplied candidates, a relay address or an inbound
                // ephemeral port. Carry only the winning outbound socket with its link.
                let direct_endpoint = match (role, stream.path_tier()) {
                    (Role::Initiator, LinkTier::Tier0Direct) => stream.peer_addr(),
                    _ => None,
                };
                if let Err(error) = Link::spawn(
                    Arc::clone(&self.ctx),
                    *stream,
                    role,
                    Arc::clone(peer),
                    scope,
                    direct_endpoint,
                ) {
                    self.reject_pending(peer_id, error);
                }
            }
            HubMsg::ConnectFailed { peer_id, error } => {
                self.attempting_since.remove(&peer_id);
                self.connect_targets.remove(&peer_id);
                self.connect_retries.remove(&peer_id);
                self.reject_pending(peer_id, error);
            }
            HubMsg::LinkReady {
                link_id,
                peer_id,
                conn_gen,
                info,
                cmd_tx,
                cancel,
            } => {
                if let Some(link) = self.links.get_mut(&peer_id)
                    && link.id == link_id
                    && link.info.conn_gen == conn_gen
                {
                    link.info = info;
                    return;
                }
                if self
                    .links
                    .get(&peer_id)
                    .is_some_and(|link| link.info.conn_gen >= conn_gen)
                {
                    cancel.cancel();
                    return;
                }
                if let Some(old) = self.links.insert(
                    peer_id,
                    LiveLink {
                        id: link_id,
                        info: info.clone(),
                        tx: cmd_tx,
                        cancel,
                    },
                ) {
                    old.cancel.cancel();
                }
                self.attempting_since.remove(&peer_id);
                self.connect_targets.remove(&peer_id);
                self.connect_retries.remove(&peer_id);
                if let Some(replies) = self.pending.remove(&peer_id) {
                    for reply in replies {
                        let _ = reply.send(Ok(info.clone()));
                    }
                }
                self.ctx.emit(NetEvent::ConnectionOpened { info }).await;
            }
            HubMsg::LinkClosed {
                conn_gen,
                link_id,
                peer_id,
                error,
            } => {
                // 上一连接迟到的关闭通知：当前无该 peer 的链路、已有新一轮连接在途，
                // 且该 `link_id` 早于本轮尝试的 `link_sequence` 快照 → 陈旧事件，丢弃，
                // 不得误拒新回执（AGENTS §2.3「跨连接旧事件按代次丢弃」）。
                let stale_previous = !self.links.contains_key(&peer_id)
                    && self.pending.contains_key(&peer_id)
                    && self
                        .attempting_since
                        .get(&peer_id)
                        .is_some_and(|since| link_id < *since);
                if stale_previous {
                    return;
                }
                if self
                    .links
                    .get(&peer_id)
                    .is_some_and(|link| link.id != link_id)
                {
                    return;
                }
                self.links.remove(&peer_id);
                self.attempting_since.remove(&peer_id);
                let retry = error
                    .as_ref()
                    .is_some_and(|error| error.code == ErrorCode::NonMonotonicGeneration)
                    && self.retry_stale_generation(peer_id);
                if !retry {
                    self.connect_targets.remove(&peer_id);
                    self.connect_retries.remove(&peer_id);
                    self.reject_pending(
                        peer_id,
                        error
                            .clone()
                            .unwrap_or_else(|| unavailable("connection_closed_before_ready")),
                    );
                }
                self.ctx
                    .emit(NetEvent::ConnectionClosed {
                        peer_id,
                        conn_gen,
                        error,
                    })
                    .await;
            }
            HubMsg::TransferClosed {
                session_id,
                generation,
                terminal,
            } => {
                if self
                    .transfer_generations
                    .get(&session_id)
                    .is_some_and(|highest| *highest == generation)
                {
                    self.transfers.remove(&session_id);
                    let state = self.ctx.sessions.lock().await.state(&session_id);
                    let interrupted = state == Some(TransferState::Interrupted);
                    let hard_terminal = state.is_some_and(TransferState::is_terminal);
                    // A sender can observe the link's queue closure just after Link::finish has
                    // moved the shared session to Interrupted. The sender-local error is then an
                    // I/O error rather than PeerDisconnected; the state machine is authoritative
                    // for whether the generation/plan may be resumed. A later hard-terminal
                    // state still wins over a stale close notification.
                    if (terminal && !interrupted) || hard_terminal {
                        self.transfer_generations.remove(&session_id);
                        self.transfer_plans.remove(&session_id);
                        self.transfer_generation_order
                            .retain(|id| *id != session_id);
                        self.ctx.clear_transfer_resume(&session_id).await;
                        self.transfer_snapshots.remove(&session_id);
                        transfer::meta::remove_send_resumes(
                            &self.ctx.config.app_data_dir,
                            session_id,
                            self.ctx.tracker.as_ref(),
                        )
                        .await;
                    }
                }
            }
        }
    }

    fn retry_stale_generation(&mut self, peer_id: PeerId) -> bool {
        if !self.pending.contains_key(&peer_id) || self.connect_retries.get(&peer_id) != Some(&0) {
            return false;
        }
        let Some(target) = self.connect_targets.get(&peer_id).cloned() else {
            return false;
        };
        self.connect_retries.insert(peer_id, 1);
        let ctx = Arc::clone(&self.ctx);
        self.ctx.tracker.spawn(async move {
            match connect_path(Arc::clone(&ctx), target).await {
                Ok((stream, role, scope)) => {
                    ctx.hub(HubMsg::TransportReady {
                        stream: Box::new(stream),
                        role,
                        scope,
                        reply: None,
                    })
                    .await;
                }
                Err(error) => ctx.hub(HubMsg::ConnectFailed { peer_id, error }).await,
            }
        });
        true
    }

    fn reject_pending(&mut self, peer_id: PeerId, error: NetError) {
        if let Some(replies) = self.pending.remove(&peer_id) {
            for reply in replies {
                let _ = reply.send(Err(error.clone()));
            }
        }
    }

    async fn command(&mut self, command: NetCommand) {
        let sources = match &command {
            NetCommand::SendTransfer { sources, .. }
            | NetCommand::SendTransferWithSession { sources, .. }
            | NetCommand::ResumeTransfer { sources, .. } => sources.clone(),
            _ => {
                self.command_prepared(command, None).await;
                return;
            }
        };
        let resume = match &command {
            NetCommand::ResumeTransfer { session_id, .. } => Some((
                self.transfer_plans.get(session_id).cloned(),
                self.transfer_snapshots.get(session_id).cloned(),
            )),
            _ => None,
        };
        let resuming = resume.is_some();
        let ctx = Arc::clone(&self.ctx);
        self.ctx.tracker.spawn(async move {
            let cancel = ctx.cancel.child_token();
            let result = ctx
                .tracker
                .blocking(move || {
                    if let Some((Some(previous), _)) = &resume
                        && previous
                            .files
                            .iter()
                            .any(|entry| !transfer::SendPlan::source_unchanged(entry))
                    {
                        return Err(NetError::new(
                            ErrorCode::ManifestMismatch,
                            "source_metadata_changed",
                        ));
                    }
                    let plan = match transfer::plan::build_plan_cancellable(
                        &sources,
                        gridyard_proto::data::DEFAULT_CHUNK_SIZE,
                        &cancel,
                    ) {
                        Ok(plan) => plan,
                        Err(error) if resuming && error.code != ErrorCode::PeerDisconnected => {
                            return Err(NetError::new(
                                ErrorCode::ManifestMismatch,
                                "source_manifest_changed",
                            ));
                        }
                        Err(error) => return Err(error),
                    };
                    if let Some((previous, snapshot)) = resume {
                        let manifest = previous
                            .as_ref()
                            .map(transfer::SendPlan::manifest_id)
                            .or_else(|| snapshot.as_ref().map(|snapshot| snapshot.manifest_id));
                        if manifest != Some(plan.manifest_id())
                            || snapshot
                                .as_ref()
                                .is_some_and(|snapshot| !snapshot.matches_plan(&plan))
                        {
                            return Err(NetError::new(
                                ErrorCode::ManifestMismatch,
                                "source_manifest_changed",
                            ));
                        }
                    }
                    Ok(plan)
                })
                .await;
            ctx.hub(HubMsg::PlanReady {
                command: Box::new(command),
                result,
            })
            .await;
        });
    }

    fn send_chat(
        &self,
        peer_id: PeerId,
        binding: Option<(u64, Option<u64>)>,
        body: String,
        reply: oneshot::Sender<Result<String, NetError>>,
    ) {
        let Some(link) = self.links.get(&peer_id) else {
            let _ = reply.send(Err(unavailable("connect_before_chat")));
            return;
        };
        if let Some((conn_gen, revision)) = binding
            && (link.info.conn_gen != conn_gen
                || link.info.path_tier.is_relay() != revision.is_some())
        {
            let _ = reply.send(Err(NetError::new(
                ErrorCode::StaleGeneration,
                "stale_chat_connection",
            )));
            return;
        }
        let id = match random_session_id() {
            Ok(id) => id.to_hex_string(),
            Err(error) => {
                let _ = reply.send(Err(error));
                return;
            }
        };
        let msg_id = format!(
            "{}-{}-{}-{}-{}",
            &id[..8],
            &id[8..12],
            &id[12..16],
            &id[16..20],
            &id[20..]
        );
        let message = ChatMsg {
            msg_id,
            utc_ms: now_ms(),
            content_type: "text/plain".to_owned(),
            body,
            reply_to: None,
        };
        if let Err(error) = link.tx.try_send(LinkCmd::OpenChat {
            message,
            relay_revision: binding.and_then(|(_, revision)| revision),
            reply,
        }) && let LinkCmd::OpenChat { reply, .. } = error.into_inner()
        {
            let _ = reply.send(Err(NetError::io("link_command_queue_unavailable")));
        }
    }

    async fn command_prepared(
        &mut self,
        command: NetCommand,
        mut prepared: Option<Result<transfer::SendPlan, NetError>>,
    ) {
        match command {
            NetCommand::Connect { target, reply } => self.connect(target, reply),
            NetCommand::DisconnectPeer { peer_id } => {
                if let Some(link) = self.links.remove(&peer_id) {
                    let (done_tx, done_rx) = oneshot::channel();
                    if link
                        .tx
                        .try_send(LinkCmd::GracefulClose { done: done_tx })
                        .is_ok()
                    {
                        let link_cancel = link.cancel.clone();
                        let ctx_cancel = self.ctx.cancel.clone();
                        self.ctx.tracker.spawn(async move {
                            tokio::select! {
                                biased;
                                _ = ctx_cancel.cancelled() => {},
                                _ = tokio::time::timeout(
                                    crate::link::GRACEFUL_CLOSE_TIMEOUT + Duration::from_millis(200),
                                    done_rx,
                                ) => {},
                            }
                            link_cancel.cancel();
                        });
                    } else {
                        link.cancel.cancel();
                    }
                }
                self.reject_pending(peer_id, unavailable("peer_disconnected_locally"));
            }
            NetCommand::RefreshTrust { peer_id, reply } => {
                let Some(link) = self.links.get(&peer_id) else {
                    // 链路不存在：不得静默成功，明确告知调用方无可用连接可重裁。
                    let _ = reply.send(Err(unavailable("connect_before_refresh_trust")));
                    return;
                };
                let (verdict_tx, verdict_rx) = oneshot::channel();
                if link
                    .tx
                    .try_send(LinkCmd::Reauthorize { reply: verdict_tx })
                    .is_err()
                {
                    // 控制队列已满或链路正在关闭：明确报错，绝不把命令入队当刷新成功。
                    let _ = reply.send(Err(NetError::io("refresh_trust_link_queue_unavailable")));
                    return;
                }
                // 在独立任务里 await 一次真实裁决结果，避免阻塞节点命令派发循环；
                // 只有裁决为 `TrustedMatch` 才回 `Ok(())`，其余一律映射为明确错误。
                self.ctx.tracker.spawn(async move {
                    let result = match verdict_rx.await {
                        Ok(Ok(TrustGate::TrustedMatch)) => Ok(()),
                        Ok(Ok(TrustGate::NotPaired { detail })) => {
                            Err(NetError::new(ErrorCode::TrustRequired, detail.as_str()))
                        }
                        Ok(Ok(TrustGate::TrustedMismatch)) => {
                            Err(NetError::new(ErrorCode::TrustMismatch, "trust_mismatch"))
                        }
                        Ok(Ok(TrustGate::StoreCorrupt)) => Err(NetError::new(
                            ErrorCode::TrustPinsCorrupted,
                            "trust_store_corrupt",
                        )),
                        Ok(Err(error)) => Err(error),
                        // 连接任务在给出裁决前退出（链路关闭/取消）：明确的失败回执。
                        Err(_) => Err(NetError::io("refresh_trust_link_closed")),
                    };
                    let _ = reply.send(result);
                });
            }
            NetCommand::SendPairReq {
                target,
                request,
                reply,
            } => {
                let _ =
                    reply.send(self.send_control(&target.peer_id, ControlFrame::PairReq(request)));
            }
            NetCommand::SendPairRsp {
                peer_id,
                response,
                reply,
            } => {
                let result = self
                    .send_control_confirmed(&peer_id, ControlFrame::PairRsp(response))
                    .await;
                let _ = reply.send(result);
            }
            NetCommand::SetRelayChatPolicy {
                peer_id,
                conn_gen,
                allow,
                reply,
            } => {
                let Some(link) = self.links.get(&peer_id) else {
                    let _ = reply.send(Err(unavailable("relay_connection_closed")));
                    return;
                };
                if conn_gen != link.info.conn_gen {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::StaleGeneration,
                        "stale_relay_connection",
                    )));
                    return;
                }
                if let Err(err) = link.tx.try_send(LinkCmd::SetRelayChatPolicy {
                    conn_gen,
                    allow,
                    reply,
                }) {
                    if !allow {
                        // 撤销不得被队列压力静默吞掉。
                        link.cancel.cancel();
                    }
                    if let LinkCmd::SetRelayChatPolicy { reply, .. } = err.into_inner() {
                        let _ = reply.send(Err(unavailable("relay_policy_queue")));
                    }
                }
            }
            NetCommand::SendChat {
                target,
                body,
                reply,
            } => {
                self.send_chat(target.peer_id, None, body, reply);
            }
            NetCommand::SendChatOnConnection {
                peer_id,
                conn_gen,
                relay_revision,
                body,
                reply,
            } => {
                self.send_chat(peer_id, Some((conn_gen, relay_revision)), body, reply);
            }
            NetCommand::SendTransfer {
                target,
                sources: _,
                reply,
            } => {
                let Some(link) = self.links.get(&target.peer_id) else {
                    let _ = reply.send(Err(unavailable("connect_before_transfer")));
                    return;
                };
                if link.info.trust != TrustGate::TrustedMatch {
                    let _ = reply.send(Err(NetError::new(ErrorCode::TrustRequired, "Untrusted")));
                    return;
                }
                let transfer_link = TransferLink {
                    cmd_tx: link.tx.clone(),
                    peer_id: target.peer_id,
                    path_tier: link.info.path_tier,
                };
                let plan = match prepared
                    .take()
                    .unwrap_or_else(|| Err(NetError::violation("missing_prepared_plan")))
                {
                    Ok(plan) => plan,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                let session_id = match random_session_id() {
                    Ok(id) => id,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                let snapshot = transfer::meta::SendResumeSnapshot::from_plan(
                    session_id,
                    1,
                    target.peer_id,
                    &plan,
                );
                if let Err(error) = transfer::meta::persist_send_resume(
                    &self.ctx.config.app_data_dir,
                    snapshot.clone(),
                    self.ctx.tracker.as_ref(),
                )
                .await
                {
                    let _ = reply.send(Err(error));
                    return;
                }
                self.transfer_snapshots.insert(session_id, snapshot);
                self.remember_generation(session_id, 1);
                self.ctx
                    .transfer_peers
                    .lock()
                    .await
                    .insert(session_id, target.peer_id);
                self.transfer_plans.insert(session_id, plan.clone());
                self.ctx.begin_transfer(session_id).await;
                let cancel = self.ctx.cancel.child_token();
                self.transfers.insert(session_id, cancel.clone());
                let ctx = Arc::clone(&self.ctx);
                self.ctx.tracker.spawn(async move {
                    let prepared = TransferPort::attach(&transfer_link, session_id, 1).await;
                    match prepared {
                        Ok(port) if !cancel.is_cancelled() => {
                            let _ = reply.send(Ok(session_id));
                            transfer::spawn_sender(
                                Arc::clone(&ctx),
                                SenderArgs {
                                    ctx: Arc::clone(&ctx),
                                    plan,
                                    port,
                                    cancel,
                                },
                            );
                        }
                        other => {
                            let error = match other {
                                Err(error) => error,
                                Ok(_) => NetError::io("transfer_cancelled_before_start"),
                            };
                            let _ = reply.send(Err(error));
                            ctx.hub(HubMsg::TransferClosed {
                                session_id,
                                generation: 1,
                                terminal: true,
                            })
                            .await;
                        }
                    }
                });
            }
            NetCommand::SendTransferWithSession {
                target,
                session_id,
                sources: _,
                reply,
            } => {
                if session_id.is_zero() {
                    let _ = reply.send(Err(NetError::violation("zero_session_id")));
                    return;
                }
                let known_state = self.ctx.sessions.lock().await.state(&session_id);
                if known_state.is_some_and(TransferState::is_terminal) {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::TerminalSession,
                        "terminal_transfer_session",
                    )));
                    return;
                }
                if known_state.is_some() || self.transfer_generations.contains_key(&session_id) {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::NonMonotonicGeneration,
                        "transfer_session_id_already_seen",
                    )));
                    return;
                }
                let Some(link) = self.links.get(&target.peer_id) else {
                    let _ = reply.send(Err(unavailable("connect_before_transfer")));
                    return;
                };
                if link.info.trust != TrustGate::TrustedMatch {
                    let _ = reply.send(Err(NetError::new(ErrorCode::TrustRequired, "Untrusted")));
                    return;
                }
                let transfer_link = TransferLink {
                    cmd_tx: link.tx.clone(),
                    peer_id: target.peer_id,
                    path_tier: link.info.path_tier,
                };
                let plan = match prepared
                    .take()
                    .unwrap_or_else(|| Err(NetError::violation("missing_prepared_plan")))
                {
                    Ok(plan) => plan,
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                let request = match plan.transfer_req(session_id, 1) {
                    Ok(request) => Arc::new(request),
                    Err(error) => {
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                let snapshot = transfer::meta::SendResumeSnapshot::from_plan(
                    session_id,
                    1,
                    target.peer_id,
                    &plan,
                );
                if let Err(error) = transfer::meta::persist_send_resume(
                    &self.ctx.config.app_data_dir,
                    snapshot.clone(),
                    self.ctx.tracker.as_ref(),
                )
                .await
                {
                    let _ = reply.send(Err(error));
                    return;
                }
                self.transfer_snapshots.insert(session_id, snapshot);
                self.remember_generation(session_id, 1);
                self.ctx
                    .transfer_peers
                    .lock()
                    .await
                    .insert(session_id, target.peer_id);
                self.transfer_plans.insert(session_id, plan.clone());
                self.ctx.begin_transfer(session_id).await;
                let cancel = self.ctx.cancel.child_token();
                self.transfers.insert(session_id, cancel.clone());
                let ctx = Arc::clone(&self.ctx);
                self.ctx.tracker.spawn(async move {
                    let prepared = TransferPort::attach(&transfer_link, session_id, 1).await;
                    match prepared {
                        Ok(port) if !cancel.is_cancelled() => {
                            let _ = reply.send(Ok(TransferStart {
                                session_id,
                                transfer_generation: 1,
                                request,
                            }));
                            transfer::spawn_sender(
                                Arc::clone(&ctx),
                                SenderArgs {
                                    ctx: Arc::clone(&ctx),
                                    plan,
                                    port,
                                    cancel,
                                },
                            );
                        }
                        other => {
                            let error = match other {
                                Err(error) => error,
                                Ok(_) => NetError::io("transfer_cancelled_before_start"),
                            };
                            let _ = reply.send(Err(error));
                            ctx.hub(HubMsg::TransferClosed {
                                session_id,
                                generation: 1,
                                terminal: true,
                            })
                            .await;
                        }
                    }
                });
            }
            NetCommand::ResumeTransfer {
                target,
                session_id,
                sources: _,
                reply,
            } => {
                let Some(link) = self.links.get(&target.peer_id) else {
                    let _ = reply.send(Err(unavailable("connect_before_transfer_resume")));
                    return;
                };
                if link.info.trust != TrustGate::TrustedMatch {
                    let _ = reply.send(Err(NetError::new(ErrorCode::TrustRequired, "Untrusted")));
                    return;
                }
                let current_state = self.ctx.sessions.lock().await.state(&session_id);
                if current_state.is_some_and(TransferState::is_terminal) {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::TerminalSession,
                        "terminal_transfer_session",
                    )));
                    return;
                }
                let Some(previous_generation) = self.transfer_generations.get(&session_id).copied()
                else {
                    let _ = reply.send(Err(unavailable("unknown_transfer_session")));
                    return;
                };
                let previous_plan = self.transfer_plans.get(&session_id).cloned();
                let previous_snapshot = self.transfer_snapshots.get(&session_id).cloned();
                if previous_plan.is_none() && previous_snapshot.is_none() {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::TerminalSession,
                        "terminal_transfer_session",
                    )));
                    return;
                }
                let resumable = self
                    .ctx
                    .transfer_resume_state(&session_id)
                    .await
                    .is_some_and(|state| state.interrupted)
                    || (current_state.is_none() && previous_snapshot.is_some());
                if !resumable {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::TerminalSession,
                        "terminal_transfer_session",
                    )));
                    return;
                }
                if self.transfers.contains_key(&session_id) {
                    let _ = reply.send(Err(unavailable("transfer_already_active")));
                    return;
                }
                let generation = match previous_generation.checked_add(1) {
                    Some(generation) => generation,
                    None => {
                        let _ =
                            reply.send(Err(NetError::violation("transfer_generation_exhausted")));
                        return;
                    }
                };
                let transfer_link = TransferLink {
                    cmd_tx: link.tx.clone(),
                    peer_id: target.peer_id,
                    path_tier: link.info.path_tier,
                };
                let plan = match prepared
                    .take()
                    .unwrap_or_else(|| Err(NetError::violation("missing_prepared_plan")))
                {
                    Ok(plan) => plan,
                    Err(error) => {
                        if error.code == ErrorCode::ManifestMismatch {
                            self.stop_transfer(
                                session_id,
                                Some(error.clone()),
                                Some(previous_generation),
                            )
                            .await;
                        }
                        let _ = reply.send(Err(error));
                        return;
                    }
                };
                let snapshot = transfer::meta::SendResumeSnapshot::from_plan(
                    session_id,
                    generation,
                    target.peer_id,
                    &plan,
                );
                if let Err(error) = transfer::meta::persist_send_resume(
                    &self.ctx.config.app_data_dir,
                    snapshot.clone(),
                    self.ctx.tracker.as_ref(),
                )
                .await
                {
                    let _ = reply.send(Err(error));
                    return;
                }
                self.transfer_snapshots.insert(session_id, snapshot);
                self.remember_generation(session_id, generation);
                self.transfer_plans.insert(session_id, plan.clone());
                self.ctx.begin_transfer(session_id).await;
                let cancel = self.ctx.cancel.child_token();
                self.transfers.insert(session_id, cancel.clone());
                let ctx = Arc::clone(&self.ctx);
                self.ctx.tracker.spawn(async move {
                    let prepared =
                        TransferPort::attach(&transfer_link, session_id, generation).await;
                    match prepared {
                        Ok(port) if !cancel.is_cancelled() => {
                            let _ = reply.send(Ok(session_id));
                            transfer::spawn_sender(
                                Arc::clone(&ctx),
                                SenderArgs {
                                    ctx: Arc::clone(&ctx),
                                    plan,
                                    port,
                                    cancel,
                                },
                            );
                        }
                        other => {
                            let error = match other {
                                Err(error) => error,
                                Ok(_) => NetError::io("transfer_cancelled_before_resume"),
                            };
                            let _ = reply.send(Err(error));
                            ctx.hub(HubMsg::TransferClosed {
                                session_id,
                                generation,
                                terminal: false,
                            })
                            .await;
                        }
                    }
                });
            }
            NetCommand::CancelTransfer { session_id, .. } => {
                let has_token = self.transfers.contains_key(&session_id);
                if let Some(cancel) = self.transfers.get(&session_id) {
                    cancel.cancel();
                }
                // `Interrupted` 会话已无可驱动状态推进的活跃传输任务；若 `TransferClosed`
                // 尚未清理 token，仅 `cancel()` 会丢取消。此处按共享状态权威裁决，命令路径
                // 必须自行把会话推进到 `Cancelled` 并清理暂存，避免取消丢失的时序竞态。
                let interrupted = self.ctx.sessions.lock().await.state(&session_id)
                    == Some(TransferState::Interrupted);
                if interrupted || !has_token {
                    self.stop_transfer(session_id, None, None).await;
                }
            }
            NetCommand::Probe { target, reply } => {
                let ctx = Arc::clone(&self.ctx);
                self.ctx.tracker.spawn(async move {
                    let _ = reply.send(crate::r3::probe(ctx, target).await);
                });
            }
            NetCommand::StartRelayHost { reply } => {
                if self
                    .relay_host
                    .as_ref()
                    .is_some_and(crate::relay::RelayHost::is_closed)
                    && let Some(host) = self.relay_host.take()
                {
                    let _ = host.stop().await;
                }
                let result = if let Some(host) = &self.relay_host {
                    Ok(host.info.clone())
                } else {
                    let prev = self.ctx.relay_host_authorized.swap(true, Ordering::SeqCst);
                    match crate::relay::RelayHost::start(Arc::clone(&self.ctx)) {
                        Ok(host) => {
                            let info = host.info.clone();
                            self.relay_host = Some(host);
                            Ok(info)
                        }
                        Err(err) => {
                            self.ctx.relay_host_authorized.store(prev, Ordering::SeqCst);
                            Err(err)
                        }
                    }
                };
                let changed_info = result.as_ref().ok().cloned();
                let _ = reply.send(result);
                if let Some(info) = changed_info {
                    self.ctx
                        .emit(NetEvent::RelayHostChanged { info: Some(info) })
                        .await;
                }
            }
            NetCommand::IssueRelayInvites {
                pairing_id,
                sender,
                receiver,
                reply,
            } => {
                let result = self
                    .issue_relay_invites(pairing_id, sender.peer_id, receiver.peer_id)
                    .await;
                let _ = reply.send(result);
            }
            NetCommand::JoinViaRelay { invite, reply } => {
                let ctx = Arc::clone(&self.ctx);
                self.ctx.tracker.spawn(async move {
                    match crate::relay::join(Arc::clone(&ctx), invite, LinkTier::Tier2PeerRelay)
                        .await
                    {
                        Ok((stream, role)) => {
                            ctx.hub(HubMsg::TransportReady {
                                stream: Box::new(stream),
                                role,
                                scope: None,
                                reply: Some(reply),
                            })
                            .await
                        }
                        Err(error) => {
                            let _ = reply.send(Err(error));
                        }
                    }
                });
            }
            NetCommand::StopRelayHost { reply } => {
                if let Some(host) = self.relay_host.take() {
                    let _ = host.stop().await;
                }
                self.ctx
                    .relay_host_authorized
                    .store(false, Ordering::SeqCst);
                let _ = reply.send(Ok(()));
                self.ctx
                    .emit(NetEvent::RelayHostChanged { info: None })
                    .await;
            }
            NetCommand::ProbePresence { targets, reply } => {
                let Some(disco) = self.disco.as_ref() else {
                    let _ = reply.send(());
                    return;
                };
                if let Err(err) = disco
                    .tx()
                    .try_send(crate::disco::DiscoCommand::PresenceRound { targets, reply })
                {
                    let reply = match err {
                        mpsc::error::TrySendError::Full(
                            crate::disco::DiscoCommand::PresenceRound { reply, .. },
                        )
                        | mpsc::error::TrySendError::Closed(
                            crate::disco::DiscoCommand::PresenceRound { reply, .. },
                        ) => Some(reply),
                        _ => None,
                    };
                    if let Some(reply) = reply {
                        let _ = reply.send(());
                    }
                }
            }
            NetCommand::SetCompatPublishMode { enabled, reply } => {
                self.ctx
                    .compat_publish_mode
                    .store(enabled, Ordering::SeqCst);
                let _ = reply.send(());
            }
            NetCommand::RescanPeers { reply } => {
                let Some(disco) = self.disco.as_ref() else {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::NoReachablePath,
                        "discovery_unavailable",
                    )));
                    return;
                };
                if let Err(err) = disco
                    .tx()
                    .try_send(crate::disco::DiscoCommand::Rescan { reply })
                {
                    let (error, reply) = match err {
                        mpsc::error::TrySendError::Full(crate::disco::DiscoCommand::Rescan {
                            reply,
                        }) => (
                            NetError::new(ErrorCode::NoReachablePath, "rate_limited"),
                            Some(reply),
                        ),
                        mpsc::error::TrySendError::Closed(crate::disco::DiscoCommand::Rescan {
                            reply,
                        }) => (
                            NetError::new(ErrorCode::NoReachablePath, "discovery_unavailable"),
                            Some(reply),
                        ),
                        _ => (
                            NetError::new(ErrorCode::NoReachablePath, "discovery_unavailable"),
                            None,
                        ),
                    };
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            NetCommand::InquirePeer {
                address,
                port,
                reply,
            } => {
                if !is_lan_or_loopback(address) || port == 0 {
                    let _ = reply.send(Err(NetError::violation("invalid_address")));
                    return;
                }
                let Some(disco) = self.disco.as_ref() else {
                    let _ = reply.send(Err(NetError::new(
                        ErrorCode::NoReachablePath,
                        "discovery_unavailable",
                    )));
                    return;
                };
                if let Err(err) = disco.tx().try_send(crate::disco::DiscoCommand::Inquire {
                    address,
                    port,
                    reply,
                }) {
                    let (error, reply) = match err {
                        mpsc::error::TrySendError::Full(crate::disco::DiscoCommand::Inquire {
                            reply,
                            ..
                        }) => (
                            NetError::new(ErrorCode::NoReachablePath, "rate_limited"),
                            Some(reply),
                        ),
                        mpsc::error::TrySendError::Closed(
                            crate::disco::DiscoCommand::Inquire { reply, .. },
                        ) => (
                            NetError::new(ErrorCode::NoReachablePath, "discovery_unavailable"),
                            Some(reply),
                        ),
                        _ => (
                            NetError::new(ErrorCode::NoReachablePath, "discovery_unavailable"),
                            None,
                        ),
                    };
                    if let Some(reply) = reply {
                        let _ = reply.send(Err(error));
                    }
                }
            }
            NetCommand::Shutdown { reply } => {
                self.ctx.cancel.cancel();
                let _ = reply.send(());
            }
        }
    }

    async fn stop_transfer(
        &mut self,
        session_id: SessionId,
        error: Option<NetError>,
        fallback_generation: Option<u64>,
    ) {
        let (generation, interrupted, missing_state, applied) = {
            let mut sessions = self.ctx.sessions.lock().await;
            let Some(generation) = sessions
                .highest_generation(&session_id)
                .or(fallback_generation)
            else {
                return;
            };
            let state = sessions.state(&session_id);
            if state.is_some_and(TransferState::is_terminal) {
                return;
            }
            let interrupted = state == Some(TransferState::Interrupted);
            let applied = if interrupted {
                sessions.machine_mut(&session_id).and_then(|machine| {
                    machine
                        .apply(if error.is_some() {
                            TransferEvent::Error
                        } else {
                            TransferEvent::Cancel
                        })
                        .ok()
                        .map(|applied| (applied.to, machine.counts()))
                })
            } else {
                None
            };
            (generation, interrupted, state.is_none(), applied)
        };
        let frame = if let Some(error) = error.as_ref() {
            ControlFrame::Error(gridyard_proto::control::ErrorFrame {
                session_id: Some(session_id),
                transfer_generation: Some(generation),
                error_code: error.code.clone(),
                detail: Some(error.detail.clone()),
            })
        } else {
            ControlFrame::Cancel(gridyard_proto::control::Cancel {
                session_id,
                transfer_generation: generation,
                reason: Some("cancelled_locally".to_owned()),
            })
        };
        let peer = self
            .ctx
            .transfer_peers
            .lock()
            .await
            .get(&session_id)
            .copied();
        if let Some(peer) = peer
            && let Some(link) = self.links.get(&peer)
        {
            let _ = link.tx.send(LinkCmd::StopTransfer { frame }).await;
        }
        if interrupted || missing_state {
            self.ctx.staging.remove_session(&session_id).await;
            self.ctx.clear_transfer_resume(&session_id).await;
            self.transfer_generations.remove(&session_id);
            self.transfer_plans.remove(&session_id);
            self.transfer_snapshots.remove(&session_id);
            transfer::meta::remove_send_resumes(
                &self.ctx.config.app_data_dir,
                session_id,
                self.ctx.tracker.as_ref(),
            )
            .await;
        }
        if let Some((state, counts)) = applied {
            self.ctx
                .emit(NetEvent::TransferChanged {
                    update: crate::api::TransferUpdate::StateChanged {
                        session_id,
                        state,
                        counts,
                        error,
                    },
                })
                .await;
        }
    }

    async fn issue_relay_invites(
        &self,
        pairing_id: SessionId,
        sender: PeerId,
        receiver: PeerId,
    ) -> Result<
        (
            gridyard_proto::control::RelayInvite,
            gridyard_proto::control::RelayInvite,
        ),
        NetError,
    > {
        if sender == receiver {
            return Err(NetError::violation("relay_endpoints_must_differ"));
        }
        let direct = |peer: &PeerId| -> Result<mpsc::Sender<LinkCmd>, NetError> {
            let link = self
                .links
                .get(peer)
                .ok_or_else(|| unavailable("relay_endpoint_not_connected"))?;
            if link.info.trust != TrustGate::TrustedMatch {
                return Err(NetError::new(ErrorCode::TrustRequired, "Untrusted"));
            }
            if link.info.path_tier != LinkTier::Tier0Direct {
                return Err(unavailable("relay_invites_require_direct_control"));
            }
            Ok(link.tx.clone())
        };
        let sender_tx = direct(&sender)?;
        let receiver_tx = direct(&receiver)?;
        let host = self
            .relay_host
            .as_ref()
            .ok_or_else(|| unavailable("relay_host_not_running"))?;
        let (sender, receiver) = host.issue(pairing_id).await?;
        let deliver = async {
            for (tx, invite) in [(sender_tx, sender.clone()), (receiver_tx, receiver.clone())] {
                let (reply, response) = oneshot::channel();
                tx.send(LinkCmd::SendRelayInvite { invite, reply })
                    .await
                    .map_err(|_| unavailable("relay_endpoint_closed"))?;
                response
                    .await
                    .map_err(|_| unavailable("relay_invite_reply_dropped"))??;
            }
            Ok((sender, receiver))
        };
        tokio::select! {
            biased;
            _ = self.ctx.cancel.cancelled() => Err(unavailable("relay_invites_cancelled")),
            result = tokio::time::timeout(Duration::from_secs(3), deliver) => result.map_err(|_| unavailable("relay_invite_delivery_timeout"))?,
        }
    }

    fn send_control(&self, peer: &PeerId, frame: ControlFrame) -> Result<(), NetError> {
        let link = self
            .links
            .get(peer)
            .ok_or_else(|| unavailable("peer_not_connected"))?;
        link.tx
            .try_send(LinkCmd::SendControl(frame))
            .map_err(|_| NetError::io("link_command_queue_unavailable"))
    }

    /// 完整写出控制帧后才回执，供发送方在该帧之后执行断连等终止动作。
    async fn send_control_confirmed(
        &self,
        peer: &PeerId,
        frame: ControlFrame,
    ) -> Result<(), NetError> {
        let link = self
            .links
            .get(peer)
            .ok_or_else(|| unavailable("peer_not_connected"))?;
        let (reply, written) = oneshot::channel();
        link.tx
            .send(LinkCmd::SendControlConfirmed { frame, reply })
            .await
            .map_err(|_| NetError::io("link_command_queue_unavailable"))?;
        written
            .await
            .map_err(|_| unavailable("confirmed_control_write_ack_dropped"))?
    }
}

fn unavailable(reason: &str) -> NetError {
    NetError::new(ErrorCode::NoReachablePath, reason)
}

fn ordered_candidates(addrs: &[SocketAddr]) -> Vec<SocketAddr> {
    let mut ipv6 = Vec::new();
    let mut ipv4 = Vec::new();
    for addr in addrs {
        if !is_lan_or_loopback(addr.ip()) {
            continue;
        }
        if addr.is_ipv6() {
            if !ipv6.contains(addr) {
                ipv6.push(*addr);
            }
        } else if !ipv4.contains(addr) {
            ipv4.push(*addr);
        }
    }
    let mut output = Vec::with_capacity(ipv6.len().saturating_add(ipv4.len()));
    let mut next_v6 = 0usize;
    let mut next_v4 = 0usize;
    let mut prefer_v6 = !ipv6.is_empty();
    while next_v6 < ipv6.len() || next_v4 < ipv4.len() {
        if prefer_v6 && next_v6 < ipv6.len() {
            output.push(ipv6[next_v6]);
            next_v6 += 1;
        } else if !prefer_v6 && next_v4 < ipv4.len() {
            output.push(ipv4[next_v4]);
            next_v4 += 1;
        } else if next_v6 < ipv6.len() {
            output.push(ipv6[next_v6]);
            next_v6 += 1;
        } else if next_v4 < ipv4.len() {
            output.push(ipv4[next_v4]);
            next_v4 += 1;
        }
        prefer_v6 = !prefer_v6;
    }
    output
}

pub(crate) async fn connect_happy_eyeballs(
    ctx: Arc<NodeCtx>,
    target: PeerTarget,
) -> Result<RpkStream<TcpStream>, NetError> {
    let candidates = ordered_candidates(&target.addrs);
    if candidates.is_empty() {
        return Err(unavailable("no_lan_candidate"));
    }
    let peer_id = target.peer_id;
    let mut attempts: FuturesUnordered<BoxFuture<'static, Result<RpkStream<TcpStream>, NetError>>> =
        FuturesUnordered::new();
    let started = tokio::time::Instant::now();
    let deadline = started + ctx.config.params.t0_total_budget;
    let mut next_index = 0usize;
    let mut launch_at = started;
    let mut last_error = None;
    loop {
        let now = tokio::time::Instant::now();
        if next_index < candidates.len() && now >= launch_at {
            let addr = candidates[next_index];
            next_index += 1;
            launch_at = now + ctx.config.params.happy_eyeballs_interval;
            let attempt_ctx = Arc::clone(&ctx);
            let attempt: BoxFuture<'static, Result<RpkStream<TcpStream>, NetError>> = async move {
                #[cfg(any(test, feature = "audit-guard"))]
                crate::audit::check_egress(crate::audit::EgressKind::TcpConnect, addr)
                    .map_err(|_| NetError::new(ErrorCode::NoReachablePath, "egress_forbidden"))?;
                let handshake = async {
                    let stream = TcpStream::connect(addr)
                        .await
                        .map_err(|_| NetError::io("tcp_connect_failed"))?;
                    let stream = crate::tls::connect(
                        stream,
                        attempt_ctx.identity.signing_key(),
                        attempt_ctx.identity.pubkey(),
                        None,
                        LinkTier::Tier0Direct,
                        Some(addr.port()),
                    )
                    .await?;
                    if gridyard_proto::control::hello::peer_id_from_pubkey(&stream.peer_pubkey())
                        != peer_id
                    {
                        return Err(NetError::new(
                            ErrorCode::TrustMismatch,
                            "target_peer_id_mismatch",
                        ));
                    }
                    Ok(stream)
                };
                tokio::time::timeout(
                    attempt_ctx.config.params.candidate_connect_timeout,
                    handshake,
                )
                .await
                .map_err(|_| NetError::io("candidate_connect_timeout"))?
            }
            .boxed();
            attempts.push(attempt);
            continue;
        }
        if attempts.is_empty() && next_index >= candidates.len() {
            return Err(last_error.unwrap_or_else(|| unavailable("no_direct_candidate_connected")));
        }
        tokio::select! {
            biased;
            _ = ctx.cancel.cancelled() => return Err(NetError::io("connect_cancelled")),
            _ = tokio::time::sleep_until(deadline) => return Err(unavailable("direct_connect_budget_exceeded")),
            result = attempts.next(), if !attempts.is_empty() => {
                match result {
                    Some(Ok(stream)) => return Ok(stream),
                    Some(Err(error)) => last_error = Some(error),
                    None => {}
                }
            }
            _ = tokio::time::sleep_until(launch_at), if next_index < candidates.len() => {}
        }
    }
}

pub(crate) async fn connect_path(
    ctx: Arc<NodeCtx>,
    target: PeerTarget,
) -> Result<(RpkStream<TcpStream>, Role, Option<CancellationToken>), NetError> {
    let directory = ctx.coord.borrow().clone();
    match connect_happy_eyeballs(Arc::clone(&ctx), target.clone()).await {
        Ok(stream) => Ok((stream, Role::Initiator, None)),
        Err(direct_error) => {
            let Some(invite) = target.relay else {
                if let Some(directory) = directory
                    && direct_error.code != ErrorCode::TrustMismatch
                {
                    return directory.connect(ctx, target.peer_id).await;
                }
                return Err(direct_error);
            };
            let (stream, role) = crate::relay::join(ctx, invite, LinkTier::Tier2PeerRelay).await?;
            if gridyard_proto::control::hello::peer_id_from_pubkey(&stream.peer_pubkey())
                != target.peer_id
            {
                return Err(NetError::new(
                    ErrorCode::TrustMismatch,
                    "relay_target_peer_id_mismatch",
                ));
            }
            Ok((stream, role, None))
        }
    }
}

fn random_session_id() -> Result<SessionId, NetError> {
    let id = transfer::meta::random_hex32().map_err(|_| NetError::io("session_rng_failed"))?;
    SessionId::from_hex(&id).ok_or_else(|| NetError::violation("session_id_encoding_failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridyard_proto::control::ControlMessage;
    use std::time::Instant;

    struct TestDir(std::path::PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "gridyard-net-node-{}-{}",
                std::process::id(),
                transfer::meta::random_hex32().unwrap()
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn config(&self) -> NetConfig {
            NetConfig {
                app_data_dir: self.0.clone(),
                device_name: "compile-checkpoint".to_owned(),
                listen: crate::config::ListenConfig { preferred_port: 0 },
                disco_bind: None,
                announced_addrs: vec![Ipv4Addr::LOCALHOST.into()],
                relay_host_enabled: false,
                params: crate::config::EngineParams::default(),
                outbound_tap: None,
            }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 回归：已绑定的双栈 `[::]:port` 必须视为占用。Windows 上 `0.0.0.0` / `127.0.0.1` 探测可与它共存，
    /// 否则第二个 `bind_listener`（中继宿主）会回退到 `0.0.0.0:port` 并接管主监听器的 IPv4 流量。
    #[tokio::test]
    async fn bind_listener_treats_dual_stack_occupant_as_taken() {
        let occupant = (|| -> std::io::Result<socket2::Socket> {
            let socket = socket2::Socket::new(
                socket2::Domain::IPV6,
                socket2::Type::STREAM,
                Some(socket2::Protocol::TCP),
            )?;
            socket.set_only_v6(false)?;
            socket.bind(&SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)).into())?;
            socket.listen(1)?;
            Ok(socket)
        })();
        // 宿主无 IPv6 时无从构造双栈占用者。
        let Ok(occupant) = occupant else {
            return;
        };
        let taken = occupant.local_addr().unwrap().as_socket().unwrap().port();
        let dir = TestDir::new();
        let mut config = dir.config();
        config.listen.preferred_port = taken;
        let listener = bind_listener(&config).unwrap();
        let bound = listener.local_addr().unwrap().port();
        assert_ne!(
            bound, taken,
            "dual-stack occupant shadowed by an IPv4 fallback"
        );
        assert!(
            bound > taken && bound <= taken.saturating_add(crate::config::LISTEN_FALLBACK_PORTS)
        );
    }

    #[tokio::test]
    async fn start_shutdown_joins_actor_and_preserves_identity() {
        let dir = TestDir::new();
        let (mut first, handle, _events) = NetNode::start(dir.config()).await.unwrap();
        let peer_id = first.peer_id();
        assert_ne!(first.local_addr().port(), 0);
        first.shutdown().await.unwrap();
        assert!(handle.command_tx().is_closed());
        let (mut second, _, _) = NetNode::start(dir.config()).await.unwrap();
        assert_eq!(second.peer_id(), peer_id);
        second.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn local_pubkey_is_raw_identity_key_and_hashes_to_peer_id() {
        let dir = TestDir::new();
        let (mut node, _, _) = NetNode::start(dir.config()).await.unwrap();
        let local_pubkey = node.local_pubkey();
        let (identity, _) = Identity::load_or_create(&dir.0).unwrap();
        assert_eq!(local_pubkey.to_bytes(), identity.pubkey());
        assert_eq!(
            node.peer_id(),
            gridyard_proto::control::hello::peer_id_from_pubkey(&local_pubkey.to_bytes())
        );
        node.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn udp_hello_discovery_emits_only_an_unauthenticated_candidate() {
        let dir = TestDir::new();
        let mut config = dir.config();
        config.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (mut node, _handle, mut events) = NetNode::start(config).await.unwrap();
        let disco_addr = node.disco_local_addr().unwrap();
        assert_eq!(disco_addr.port(), node.local_addr().port());
        let sender = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let key = [9u8; 32];
        let hello = gridyard_proto::control::Hello {
            proto_ver: gridyard_proto::frame::PROTO_VER_1_0,
            peer_id: gridyard_proto::control::hello::peer_id_from_pubkey(&key),
            pubkey: gridyard_proto::json_scalar::Hex64::from_bytes(key),
            device_name: "udp-candidate".to_owned(),
            tcp_port: 35_100,
            ipv6_addrs: vec![],
            is_reply: false,
            caps_bitmask: 0,
            quic_port: None,
        };
        let payload = hello.to_payload().unwrap();
        let packet = crate::framing::encode_datagram(
            gridyard_proto::frame::PROTO_VER_1_0,
            gridyard_proto::msg_type::MsgType::Hello,
            &payload,
        )
        .unwrap();
        let observed = tokio::time::timeout(Duration::from_secs(2), async {
            for _ in 0..32 {
                sender.send_to(&packet, disco_addr).await.unwrap();
                if let Ok(Some(NetEvent::PeerDiscovered { info })) =
                    tokio::time::timeout(Duration::from_millis(50), events.recv()).await
                {
                    return Some(info);
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            None
        })
        .await
        .unwrap();
        node.shutdown().await.unwrap();
        let info = observed.expect("UDP Hello must become a candidate event");
        assert_eq!(info.peer_id, hello.peer_id);
        assert_eq!(info.pubkey, hello.pubkey);
        assert_eq!(info.tcp_port, hello.tcp_port);
        assert_eq!(info.candidate_addrs.len(), 1);
        assert_eq!(
            info.candidate_addrs[0].ip(),
            sender.local_addr().unwrap().ip()
        );
    }

    #[tokio::test]
    async fn empty_candidate_connect_fails_and_probe_exports_tier4_facts() {
        let dir = TestDir::new();
        let (mut node, handle, _events) = NetNode::start(dir.config()).await.unwrap();
        let target = PeerTarget {
            peer_id: PeerId::from_bytes([0x77; 32]),
            addrs: Vec::new(),
            relay: None,
        };
        let (reply, response) = oneshot::channel();
        handle
            .command_tx()
            .send(NetCommand::Connect {
                target: target.clone(),
                reply,
            })
            .await
            .unwrap();
        let error = tokio::time::timeout(Duration::from_secs(2), response)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::NoReachablePath);
        let (reply, response) = oneshot::channel();
        handle
            .command_tx()
            .send(NetCommand::Probe { target, reply })
            .await
            .unwrap();
        let report = response.await.unwrap().unwrap();
        report.validate().unwrap();
        assert_eq!(
            report.selected_tier,
            gridyard_proto::control::PathTier::Tier4Unreachable
        );
        assert!(!report.connection_established);
        assert_eq!(
            report.retention_status,
            gridyard_proto::r3::RetentionStatus::Unknown
        );
        assert!(report.claimed_root_cause.is_null());
        assert!(!report.guesses_allowed);
        node.shutdown().await.unwrap();
    }

    async fn authorize_peers(mut events: mpsc::Receiver<NetEvent>) {
        while let Some(event) = events.recv().await {
            if let NetEvent::AuthorizePeer { reply, .. } = event {
                let _ = reply.send(TrustGate::TrustedMatch);
            }
        }
        std::future::pending::<()>().await;
    }

    #[tokio::test]
    async fn two_loopback_nodes_negotiate_real_rpk_and_join() {
        let a_dir = TestDir::new();
        let b_dir = TestDir::new();
        let (mut a, handle, a_events) = NetNode::start(a_dir.config()).await.unwrap();
        let (mut b, _b_handle, b_events) = NetNode::start(b_dir.config()).await.unwrap();
        let target = PeerTarget {
            peer_id: b.peer_id(),
            addrs: vec![SocketAddr::from((
                Ipv4Addr::LOCALHOST,
                b.local_addr().port(),
            ))],
            relay: None,
        };
        let expected = b.peer_id();
        let work = async {
            let (reply, response) = oneshot::channel();
            handle
                .command_tx()
                .send(NetCommand::Connect { target, reply })
                .await
                .unwrap();
            let info = response.await.unwrap().unwrap();
            assert_eq!(info.peer_id, expected);
            assert_eq!(info.trust, TrustGate::TrustedMatch);
            assert!(info.conn_gen > 0);
            assert_eq!(info.path_tier, LinkTier::Tier0Direct);
            a.shutdown().await.unwrap();
            b.shutdown().await.unwrap();
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(10), work) => result.unwrap(),
            _ = authorize_peers(a_events) => panic!("event service must not exit"),
            _ = authorize_peers(b_events) => panic!("event service must not exit"),
        }
    }

    #[tokio::test]
    async fn two_loopback_nodes_negotiate_real_rpk_over_ipv6() {
        let a_dir = TestDir::new();
        let b_dir = TestDir::new();
        let (mut a, handle, a_events) = NetNode::start(a_dir.config()).await.unwrap();
        let (mut b, _b_handle, b_events) = NetNode::start(b_dir.config()).await.unwrap();
        let target = PeerTarget {
            peer_id: b.peer_id(),
            addrs: vec![SocketAddr::from((
                Ipv6Addr::LOCALHOST,
                b.local_addr().port(),
            ))],
            relay: None,
        };
        let work = async {
            let (reply, response) = oneshot::channel();
            handle
                .command_tx()
                .send(NetCommand::Connect { target, reply })
                .await
                .unwrap();
            let info = response.await.unwrap().unwrap();
            assert_eq!(info.peer_id, b.peer_id());
            assert_eq!(info.path_tier, LinkTier::Tier0Direct);
            a.shutdown().await.unwrap();
            b.shutdown().await.unwrap();
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(10), work) => result.unwrap(),
            _ = authorize_peers(a_events) => panic!("event service must not exit"),
            _ = authorize_peers(b_events) => panic!("event service must not exit"),
        }
    }

    #[test]
    fn happy_eyeballs_orders_ipv6_and_ipv4_alternately() {
        let addrs = vec![
            SocketAddr::from((Ipv4Addr::LOCALHOST, 11)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 22)),
            SocketAddr::from((Ipv4Addr::LOCALHOST, 33)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, 44)),
        ];
        assert_eq!(
            ordered_candidates(&addrs),
            vec![
                SocketAddr::from((Ipv6Addr::LOCALHOST, 22)),
                SocketAddr::from((Ipv4Addr::LOCALHOST, 11)),
                SocketAddr::from((Ipv6Addr::LOCALHOST, 44)),
                SocketAddr::from((Ipv4Addr::LOCALHOST, 33)),
            ]
        );
    }

    #[test]
    fn chat_binding_rejects_half_open_and_superseded_connections() {
        let peer = PeerCell::default();
        assert!(!peer.is_active_binding(None, None));
        assert!(!peer.is_active_binding(Some(0), Some(0)));
        assert!(peer.observe_open(3).is_ok());
        assert!(!peer.is_active_binding(None, Some(3)));
        assert!(!peer.is_active_binding(Some(3), None));
        assert!(!peer.is_active_binding(Some(3), Some(2)));
        assert!(peer.is_active_binding(Some(3), Some(3)));
        assert!(peer.observe_open(4).is_ok());
        assert!(!peer.is_active_binding(Some(3), Some(3)));
        assert!(!peer.is_active_binding(Some(3), Some(4)));
        assert!(peer.is_active_binding(Some(4), Some(4)));
    }

    #[test]
    fn peer_generation_rejects_replay_and_overflow() {
        let peer = PeerCell::default();
        assert_eq!(peer.next_proposal().unwrap(), 1);
        peer.observe_open(1).unwrap();
        assert_eq!(peer.next_proposal().unwrap(), 2);
        assert!(matches!(
            peer.observe_open(1),
            Err(ProtoError::NonMonotonicGeneration { highest: 1, .. })
        ));
        peer.observe_open(u64::MAX).unwrap();
        assert!(peer.next_proposal().is_err());
    }

    // ---- P0-1 有界停机 / 任务所有权回归 ----

    /// 正常停机：已登记子任务在预算内收敛，返回 `Ok`、耗时 ≤ 2 s、0 残留任务。
    #[tokio::test]
    async fn normal_shutdown_joins_registered_tasks_within_budget() {
        let dir = TestDir::new();
        let (mut node, _handle, _events) = NetNode::start(dir.config()).await.unwrap();
        for _ in 0..4 {
            let _task = node
                .tracker
                .spawn(async { tokio::time::sleep(Duration::from_millis(10)).await });
        }
        assert!(node.live_task_count() >= 4);
        let started = Instant::now();
        node.shutdown().await.unwrap();
        assert!(started.elapsed() <= Duration::from_secs(2));
        assert_eq!(node.live_task_count(), 0);
    }

    /// 超预算报错：注入一个不可协作结束的任务，预算耗尽时先 abort 再显式 join；
    /// 必须返回明确错误、绝不写成成功，且最终 0 残留（abort 已 join，不留孤儿）。
    #[tokio::test]
    async fn over_budget_shutdown_aborts_and_reports_error_without_fake_zero_join() {
        let dir = TestDir::new();
        let (mut node, _handle, _events) = NetNode::start(dir.config()).await.unwrap();
        let _stuck = node.tracker.spawn(std::future::pending::<()>());
        assert_eq!(node.live_task_count(), 1);
        let started = Instant::now();
        let result = node.shutdown_with_budget(Duration::from_millis(80)).await;
        assert!(
            result.is_err(),
            "over-budget shutdown must not report success"
        );
        assert!(
            started.elapsed() <= Duration::from_millis(200),
            "over-budget shutdown must obey single monotonic deadline, elapsed={:?}",
            started.elapsed()
        );
        // abort 后异步任务被显式 join，不制造「0 汇合」假象。
        assert_eq!(node.live_task_count(), 0);
    }

    /// blocking 任务边界：不可抢占的阻塞任务即使预算耗尽也必须被显式等待，
    /// 绝不能 drop 并冒充 0 汇合；且单次调用严格受单一截止时间约束（绝不双倍睡眠）。
    #[tokio::test]
    async fn blocking_task_boundary_waits_instead_of_fake_zero_join() {
        let dir = TestDir::new();
        let (mut node, _handle, _events) = NetNode::start(dir.config()).await.unwrap();
        let (release, hold) = std::sync::mpsc::channel::<()>();
        let _blocking = node.tracker.spawn_blocking(move || {
            let _ = hold.recv();
        });
        // 首轮停机预算耗尽：阻塞任务无法 abort，必须在错误中如实暴露「未 join」。
        let started = Instant::now();
        let result = node.shutdown_with_budget(Duration::from_millis(120)).await;
        let elapsed = started.elapsed();
        assert!(result.is_err(), "blocking orphan must surface an error");
        assert!(
            elapsed < Duration::from_millis(200),
            "blocking shutdown must not sleep full budget twice, elapsed={elapsed:?}"
        );
        assert!(
            node.live_task_count() >= 1,
            "blocking task must remain tracked, not fake a zero join"
        );
        // 释放阻塞任务后，第二次有界停机必须显式 join 到 0 残留。
        release.send(()).unwrap();
        let drained = node.shutdown_with_budget(Duration::from_secs(2)).await;
        assert!(drained.is_ok(), "after release shutdown must converge");
        assert_eq!(node.live_task_count(), 0);
    }

    /// 真实双 NetNode 互相发现：不手工注入任何 UDP Hello 数据报，验证启动双脉冲宣告与单次回包。
    #[tokio::test]
    async fn dual_nodes_discover_each_other_without_manual_hello_injection() {
        let dir_a = TestDir::new();
        let dir_b = TestDir::new();
        let mut cfg_a = dir_a.config();
        cfg_a.device_name = "node-a".to_owned();
        cfg_a.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (mut node_a, _handle_a, mut events_a) = NetNode::start(cfg_a).await.unwrap();
        let disco_a = node_a.disco_local_addr().unwrap();

        let mut cfg_b = dir_b.config();
        cfg_b.device_name = "node-b".to_owned();
        cfg_b.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (mut node_b, _handle_b, mut events_b) =
            NetNode::start_with_disco_targets(cfg_b, vec![disco_a])
                .await
                .unwrap();

        async fn wait_for(
            events: &mut mpsc::Receiver<NetEvent>,
            expected: PeerId,
        ) -> Option<crate::api::DiscoveredPeer> {
            tokio::time::timeout(Duration::from_secs(1), async {
                while let Some(event) = events.recv().await {
                    if let NetEvent::PeerDiscovered { info } = event
                        && info.peer_id == expected
                    {
                        return Some(info);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten()
        }

        let (seen_by_a, seen_by_b) = tokio::join!(
            wait_for(&mut events_a, node_b.peer_id()),
            wait_for(&mut events_b, node_a.peer_id()),
        );
        let seen_by_a = seen_by_a.expect("node A must discover node B via startup Hello pulse");
        let seen_by_b = seen_by_b.expect("node B must discover node A via Hello reply");
        assert_eq!(seen_by_a.tcp_port, node_b.local_addr().port());
        assert_eq!(seen_by_b.tcp_port, node_a.local_addr().port());
        assert_eq!(seen_by_a.source, crate::api::DiscoverySource::Broadcast);
        assert_eq!(seen_by_b.source, crate::api::DiscoverySource::Broadcast);

        node_b.shutdown().await.unwrap();
        node_a.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn rescan_and_inquire_peer_enforce_lan_scope_peer_id_and_timeout() {
        let dir_a = TestDir::new();
        let dir_b = TestDir::new();
        let mut cfg_a = dir_a.config();
        cfg_a.device_name = "node-a".to_owned();
        cfg_a.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (mut node_a, handle_a, _events_a) = NetNode::start(cfg_a).await.unwrap();

        let mut cfg_b = dir_b.config();
        cfg_b.device_name = "node-b".to_owned();
        cfg_b.disco_bind = Some(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let (mut node_b, handle_b, mut events_b) = NetNode::start(cfg_b).await.unwrap();
        let disco_b = node_b.disco_local_addr().unwrap();

        // RescanPeers on node A succeeds immediately.
        let (reply, rx) = oneshot::channel();
        handle_a
            .command_tx()
            .send(NetCommand::RescanPeers { reply })
            .await
            .unwrap();
        assert!(rx.await.unwrap().is_ok());

        // InquirePeer rejects public IP, unspecified IP, and port 0.
        for (addr, port) in [
            ("8.8.8.8".parse::<std::net::IpAddr>().unwrap(), 35100),
            ("0.0.0.0".parse::<std::net::IpAddr>().unwrap(), 35100),
            ("127.0.0.1".parse::<std::net::IpAddr>().unwrap(), 0),
        ] {
            let (reply, rx) = oneshot::channel();
            handle_a
                .command_tx()
                .send(NetCommand::InquirePeer {
                    address: addr,
                    port,
                    reply,
                })
                .await
                .unwrap();
            let err = rx.await.unwrap().unwrap_err();
            assert_eq!(err.code, ErrorCode::ProtocolViolation);
            assert_eq!(err.detail, "invalid_address");
        }

        // The next discovery reply must use the committed name, without rotating identity.
        assert!(node_b.update_device_name("改名的电脑".to_owned()).is_ok());
        assert!(node_b.update_device_name("机".repeat(22)).is_err());
        // InquirePeer to node B returns DiscoverySource::Inquiry with matching peer_id.
        let (reply, rx) = oneshot::channel();
        handle_a
            .command_tx()
            .send(NetCommand::InquirePeer {
                address: disco_b.ip(),
                port: disco_b.port(),
                reply,
            })
            .await
            .unwrap();
        let found = tokio::time::timeout(Duration::from_secs(2), rx)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(found.peer_id, node_b.peer_id());
        assert_eq!(found.device_name, "改名的电脑");
        assert_eq!(found.tcp_port, node_b.local_addr().port());
        assert_eq!(found.source, crate::api::DiscoverySource::Inquiry);

        // Node B saw Node A's Hello packet.
        let b_seen = tokio::time::timeout(Duration::from_secs(1), async {
            while let Some(ev) = events_b.recv().await {
                if let NetEvent::PeerDiscovered { info } = ev
                    && info.peer_id == node_a.peer_id()
                {
                    return Some(info);
                }
            }
            None
        })
        .await
        .unwrap();
        assert!(b_seen.is_some());

        // InquirePeer to a silent loopback port times out cleanly with no_reply.
        let silent = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let silent_addr = silent.local_addr().unwrap();
        let (reply, rx) = oneshot::channel();
        handle_a
            .command_tx()
            .send(NetCommand::InquirePeer {
                address: silent_addr.ip(),
                port: silent_addr.port(),
                reply,
            })
            .await
            .unwrap();
        let err = tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(err.detail, "no_reply");

        // Node with disco_bind = None reports discovery_unavailable.
        let dir_c = TestDir::new();
        let mut cfg_c = dir_c.config();
        cfg_c.disco_bind = None;
        let (mut node_c, handle_c, _events_c) = NetNode::start(cfg_c).await.unwrap();
        let (reply, rx) = oneshot::channel();
        handle_c
            .command_tx()
            .send(NetCommand::RescanPeers { reply })
            .await
            .unwrap();
        assert_eq!(
            rx.await.unwrap().unwrap_err().detail,
            "discovery_unavailable"
        );
        let (reply, rx) = oneshot::channel();
        handle_c
            .command_tx()
            .send(NetCommand::InquirePeer {
                address: disco_b.ip(),
                port: disco_b.port(),
                reply,
            })
            .await
            .unwrap();
        assert_eq!(
            rx.await.unwrap().unwrap_err().detail,
            "discovery_unavailable"
        );

        let _ = handle_b;
        node_c.shutdown().await.unwrap();
        node_b.shutdown().await.unwrap();
        node_a.shutdown().await.unwrap();
    }

    /// 满 Hub 队列回归：生命周期结束通知（`LinkClosed` / `TransferClosed`）必须经取消感知可靠投递，
    /// 不得在 256 槽队列满时被静默丢弃。
    #[tokio::test]
    async fn full_hub_queue_delivers_link_and_transfer_closed_without_leak() {
        let dir = TestDir::new();
        let (hub_tx, mut hub_rx) = mpsc::channel(QUEUE);
        let (event_tx, _event_rx) = mpsc::channel(QUEUE);
        let cancel = CancellationToken::new();
        let owner = Arc::new(TaskOwner::new());
        let (staging, _) = StagingStore::open(
            &dir.0,
            transfer::meta::DEFAULT_QUOTA_BYTES,
            transfer::meta::DEFAULT_TTL_MS,
            Arc::clone(&owner),
        )
        .await
        .unwrap();
        let identity = Identity::load_or_create(&dir.0).unwrap().0;
        let ctx = Arc::new(NodeCtx {
            coord: watch::channel(None).0,
            device_name: watch::channel(dir.config().device_name).1,
            config: dir.config(),
            identity,
            listen_port: 35_100,
            staging: Arc::new(staging),
            tracker: Arc::clone(&owner),
            cancel: cancel.clone(),
            hub_tx: hub_tx.clone(),
            sessions: Arc::new(Mutex::new(SessionRegistry::new())),
            transfer_resume: Arc::new(Mutex::new(HashMap::new())),
            transfer_peers: Mutex::new(HashMap::new()),
            event_tx,
            link_sequence: AtomicU64::new(1),
            probe_gate: tokio::sync::Semaphore::new(1),
            compat_publish_mode: Arc::new(AtomicBool::new(false)),
            relay_host_authorized: Arc::new(AtomicBool::new(false)),
        });

        // 塞满全部 256 个 Hub 槽位。
        let peer_id = PeerId::from_bytes([0x55; 32]);
        let session_id = SessionId::from_bytes([0x66; 16]);
        for i in 0..QUEUE {
            hub_tx
                .try_send(HubMsg::ConnectFailed {
                    peer_id: PeerId::from_bytes([i as u8; 32]),
                    error: unavailable("filler"),
                })
                .expect("queue must accept up to QUEUE items");
        }
        assert!(
            hub_tx
                .try_send(HubMsg::LinkClosed {
                    conn_gen: None,
                    link_id: 1,
                    peer_id,
                    error: None,
                })
                .is_err()
        );

        let ctx_link = Arc::clone(&ctx);
        let link_task = tokio::spawn(async move {
            ctx_link
                .hub(HubMsg::LinkClosed {
                    conn_gen: None,
                    link_id: 7,
                    peer_id,
                    error: None,
                })
                .await;
        });
        let ctx_xfer = Arc::clone(&ctx);
        let xfer_task = tokio::spawn(async move {
            ctx_xfer
                .hub(HubMsg::TransferClosed {
                    session_id,
                    generation: 1,
                    terminal: false,
                })
                .await;
        });

        // 队列满时发送任务必须等待背压而不是丢弃通知。
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!link_task.is_finished() && !xfer_task.is_finished());

        // 排空后两条关闭通知均必须完整送达。
        let mut saw_link_closed = false;
        let mut saw_transfer_closed = false;
        tokio::time::timeout(Duration::from_secs(2), async {
            while !(saw_link_closed && saw_transfer_closed) {
                match hub_rx.recv().await.expect("hub channel must stay open") {
                    HubMsg::LinkClosed {
                        link_id: 7,
                        peer_id: pid,
                        ..
                    } if pid == peer_id => {
                        saw_link_closed = true;
                    }
                    HubMsg::TransferClosed {
                        session_id: sid,
                        generation: 1,
                        terminal: false,
                    } if sid == session_id => {
                        saw_transfer_closed = true;
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("both lifecycle close notices must arrive after backpressure clears");
        link_task.await.unwrap();
        xfer_task.await.unwrap();
        cancel.cancel();
        owner.drain(Duration::from_secs(1)).await.unwrap();
    }

    /// relay 宿主停机：宿主任务及其子任务纳入统一所有权；停机返回 `Ok` 且 0 残留。
    #[tokio::test]
    async fn relay_host_shutdown_joins_under_unified_ownership() {
        let dir = TestDir::new();
        let mut config = dir.config();
        config.relay_host_enabled = true;
        let (mut node, handle, _events) = NetNode::start(config).await.unwrap();
        let (reply, response) = oneshot::channel();
        handle
            .command_tx()
            .send(NetCommand::StartRelayHost { reply })
            .await
            .unwrap();
        let info = tokio::time::timeout(Duration::from_secs(2), response)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(info.addr.port() > 0);
        assert!(
            node.live_task_count() >= 1,
            "relay host registers a tracked task"
        );
        let started = Instant::now();
        node.shutdown_with_budget(Duration::from_secs(2))
            .await
            .unwrap();
        assert!(started.elapsed() <= Duration::from_secs(2));
        assert_eq!(node.live_task_count(), 0);
    }

    #[tokio::test]
    async fn relay_host_direct_start_without_authorization_is_denied() {
        let dir = TestDir::new();
        let owner = Arc::new(TaskOwner::new());
        let cancel = CancellationToken::new();
        let (hub_tx, _hub_rx) = mpsc::channel(QUEUE);
        let (event_tx, _event_rx) = mpsc::channel(QUEUE);
        let (staging, _) = StagingStore::open(
            &dir.0.join("staging"),
            transfer::meta::DEFAULT_QUOTA_BYTES,
            transfer::meta::DEFAULT_TTL_MS,
            Arc::clone(&owner),
        )
        .await
        .unwrap();
        let identity = Identity::load_or_create(&dir.0).unwrap().0;
        let ctx = Arc::new(NodeCtx {
            coord: watch::channel(None).0,
            device_name: watch::channel(dir.config().device_name).1,
            config: dir.config(),
            identity,
            listen_port: 35_100,
            staging: Arc::new(staging),
            tracker: Arc::clone(&owner),
            cancel,
            hub_tx,
            sessions: Arc::new(Mutex::new(SessionRegistry::new())),
            transfer_resume: Arc::new(Mutex::new(HashMap::new())),
            transfer_peers: Mutex::new(HashMap::new()),
            event_tx,
            link_sequence: AtomicU64::new(1),
            probe_gate: tokio::sync::Semaphore::new(1),
            compat_publish_mode: Arc::new(AtomicBool::new(false)),
            relay_host_authorized: Arc::new(AtomicBool::new(false)),
        });
        let err = match crate::relay::RelayHost::start(ctx) {
            Ok(_) => panic!("RelayHost::start must fail when relay_host_authorized is false"),
            Err(err) => err,
        };
        assert_eq!(err.code, ErrorCode::PermissionDenied);
        assert_eq!(err.detail, "relay_host_not_authorized");
    }
}
