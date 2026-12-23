// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(dead_code, reason = "不同集成测试只使用此公共边界测试夹具的部分方法")]

/// 双节点文件传输用例的共用辅助（`transfer_tamper` / `transfer_partial_failure` 使用）。
pub mod transfer;

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use std::time::Duration;

use gridyard_net::api::{
    ConnectionInfo, NetCommand, NotPairedDetail, PeerTarget, TransferSource, TransferUpdate,
};
use gridyard_net::config::{EngineParams, ListenConfig};
use gridyard_net::tap::OutboundTap;
use gridyard_net::{NetConfig, NetEvent, NetHandle, NetNode, TrustGate};
use gridyard_proto::control::RelayInvite;
use gridyard_proto::json_scalar::SessionId;
use gridyard_proto::state_machine::TransferState;
use tokio::sync::{mpsc, oneshot};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

/// 单条观察 / 单次建连 / 单次命令回执的等待上限。
const WAIT: Duration = Duration::from_secs(3);
/// 等待会话走到目标状态的总体上限（其间要消费沿途的全部事件）。
const AWAIT_STATE: Duration = Duration::from_secs(15);

/// 集成测试捕获到的一条 `tracing` 事件（只保留 `gridyard_net::*` 目标）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedEvent {
    /// 级别。
    pub level: tracing::Level,
    /// 目标（事件宏的 `target = …`）。
    pub target: String,
    /// 消息正文。
    pub message: String,
    /// 其余字段 `(名称, 渲染值)`，按声明顺序。
    pub fields: Vec<(String, String)>,
}

impl CapturedEvent {
    /// 整行渲染（级别、目标、消息与全部字段），用于脱敏断言。
    #[must_use]
    pub fn render(&self) -> String {
        let mut line = format!("{} {}: {}", self.level, self.target, self.message);
        for (name, value) in &self.fields {
            let _ = write!(line, " {name}={value}");
        }
        line
    }

    /// 指定字段的渲染值。
    #[must_use]
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(field, _)| field == name)
            .map(|(_, value)| value.as_str())
    }
}

/// 测试用最小 `tracing` 订阅者：把 `gridyard_net::*` 事件收集进内存（`tracing-subscriber` 未缓存）。
///
/// 只在 `tracing::subscriber::with_default` 的作用域内、且事件与订阅者在**同一线程**派发时可见：
/// 配合单线程 Tokio runtime（`Builder::new_current_thread`）使用，见 `tests/chat_relay_policy.rs`。
#[derive(Clone, Default)]
pub struct EventCapture {
    events: Arc<std::sync::Mutex<Vec<CapturedEvent>>>,
}

impl EventCapture {
    /// 已捕获事件的快照。
    #[must_use]
    pub fn events(&self) -> Vec<CapturedEvent> {
        self.events.lock().unwrap().clone()
    }
}

struct EventVisitor {
    message: Option<String>,
    fields: Vec<(String, String)>,
}

impl tracing::field::Visit for EventVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        let mut rendered = String::new();
        // 写入 `String` 永不失败。
        let _ = write!(rendered, "{value:?}");
        if field.name() == "message" {
            self.message = Some(rendered);
        } else {
            self.fields.push((field.name().to_owned(), rendered));
        }
    }
}

impl tracing::Subscriber for EventCapture {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target().starts_with("gridyard_net::")
    }

    fn new_span(&self, _attrs: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut visitor = EventVisitor {
            message: None,
            fields: Vec::new(),
        };
        event.record(&mut visitor);
        let captured = CapturedEvent {
            level: *event.metadata().level(),
            target: event.metadata().target().to_owned(),
            message: visitor.message.take().unwrap_or_default(),
            fields: visitor.fields,
        };
        self.events.lock().unwrap().push(captured);
    }

    fn enter(&self, _span: &tracing::span::Id) {}

    fn exit(&self, _span: &tracing::span::Id) {}
}

pub struct Dir(pub PathBuf);
impl Dir {
    pub fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "gridyard-net-t0-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn config(&self) -> NetConfig {
        NetConfig {
            app_data_dir: self.0.clone(),
            device_name: "T0-loopback".to_owned(),
            listen: ListenConfig { preferred_port: 0 },
            disco_bind: None,
            announced_addrs: vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()],
            relay_host_enabled: false,
            params: EngineParams::default(),
            outbound_tap: None,
        }
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
pub enum Observed {
    Open(ConnectionInfo),
    Closed(Option<gridyard_net::NetError>),
    Chat(String),
    Discovered(gridyard_net::DiscoveredPeer),
    Pair,
    Offer,
    /// 传输状态变化 / 进度（`NetEvent::TransferChanged`）。
    Transfer(TransferUpdate),
    /// 收到中继宿主经直连控制流投递的邀请（`NetEvent::RelayInvited`）。
    RelayInvited(RelayInvite),
}

/// 传输更新所属的会话。
fn session_of(update: &TransferUpdate) -> &SessionId {
    match update {
        TransferUpdate::StateChanged { session_id, .. }
        | TransferUpdate::Progress { session_id, .. }
        | TransferUpdate::Resumed { session_id, .. }
        | TransferUpdate::ItemSaved { session_id, .. } => session_id,
    }
}

/// 事件循环对 `TransferOffered` 的固定答复：`Some` 即受理到该目录，`None` 即拒收。
///
/// 该值在构造时一次性移入事件循环任务、此后只读，不需要 `Arc<Mutex>`。
type AcceptDir = Option<PathBuf>;

pub struct Node {
    pub owner: NetNode,
    pub handle: NetHandle,
    pub tap: Arc<OutboundTap>,
    pub observed: mpsc::Receiver<Observed>,
    pub trust: Arc<AtomicU8>,
    stop: CancellationToken,
    tasks: TaskTracker,
    _dir: Dir,
}
impl Node {
    pub async fn start(trust_value: u8) -> Self {
        Self::build(trust_value, None, |_| {}).await
    }
    /// 可接收传输的节点：对每一条 `TransferOffered` 都回固定的
    /// `TransferDecision::Accept { dest_dir }`（未受理前接收目录零 `.part`）。
    pub async fn accepting(trust_value: u8, dest_dir: impl Into<PathBuf>) -> Self {
        Self::build(trust_value, Some(dest_dir.into()), |_| {}).await
    }
    pub async fn configured(trust_value: u8, configure: impl FnOnce(&mut NetConfig)) -> Self {
        Self::build(trust_value, None, configure).await
    }
    async fn build(
        trust_value: u8,
        accept_dir: AcceptDir,
        configure: impl FnOnce(&mut NetConfig),
    ) -> Self {
        let dir = Dir::new();
        let mut config = dir.config();
        configure(&mut config);
        let tap = Arc::new(OutboundTap::new());
        config.outbound_tap = Some(Arc::clone(&tap));
        let (owner, handle, mut events) = NetNode::start(config).await.unwrap();
        let (tx, observed) = mpsc::channel(256);
        let trust = Arc::new(AtomicU8::new(trust_value));
        let verdict = Arc::clone(&trust);
        let stop = CancellationToken::new();
        let stopped = stop.clone();
        let tasks = TaskTracker::new();
        tasks.spawn(async move {
            loop {
                let event = tokio::select! {
                    biased;
                    _ = stopped.cancelled() => return,
                    event = events.recv() => match event { Some(event) => event, None => return },
                };
                let observation = match event {
                    NetEvent::AuthorizePeer { reply, .. } => {
                        let trust = match verdict.load(Ordering::SeqCst) {
                            0 => TrustGate::NotPaired {
                                detail: NotPairedDetail::Untrusted,
                            },
                            1 => TrustGate::TrustedMatch,
                            2 => TrustGate::NotPaired {
                                detail: NotPairedDetail::Pending,
                            },
                            3 => TrustGate::NotPaired {
                                detail: NotPairedDetail::Revoked,
                            },
                            4 => TrustGate::TrustedMismatch,
                            _ => TrustGate::StoreCorrupt,
                        };
                        let _ = reply.send(trust);
                        continue;
                    }
                    NetEvent::ChatReceived { message, reply, .. } => {
                        let _ = reply.send(gridyard_proto::control::ChatAckStatus::Delivered);
                        Observed::Chat(message.body)
                    }
                    NetEvent::ConnectionOpened { info } => Observed::Open(info),
                    NetEvent::ConnectionClosed { error, .. } => Observed::Closed(error),
                    NetEvent::PeerDiscovered { info } => Observed::Discovered(info),
                    NetEvent::PairFrameReceived { .. } => Observed::Pair,
                    NetEvent::TransferOffered { reply, .. } => {
                        let decision = match accept_dir.as_ref() {
                            Some(dest_dir) => gridyard_net::TransferDecision::Accept {
                                dest_dir: dest_dir.clone(),
                            },
                            None => gridyard_net::TransferDecision::Reject {
                                error_code: gridyard_proto::error_code::ErrorCode::PermissionDenied,
                                reason: None,
                            },
                        };
                        let _ = reply.send(decision);
                        Observed::Offer
                    }
                    NetEvent::TransferChanged { update } => Observed::Transfer(update),
                    NetEvent::RelayInvited { invite, .. } => Observed::RelayInvited(invite),
                    _ => continue,
                };
                tokio::select! {
                    biased;
                    _ = stopped.cancelled() => return,
                    _ = tx.send(observation) => {},
                }
            }
        });
        Self {
            owner,
            handle,
            tap,
            observed,
            trust,
            stop,
            tasks,
            _dir: dir,
        }
    }
    /// 经回环 `IPv4` 直连（`T0`）`peer`，返回其建连目标；回执等待有界。
    pub async fn connect(&self, peer: &Node) -> PeerTarget {
        let target = PeerTarget {
            peer_id: peer.owner.peer_id(),
            addrs: vec![SocketAddr::new(
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                peer.owner.local_addr().port(),
            )],
            relay: None,
        };
        let (reply, response) = oneshot::channel();
        self.handle
            .command_tx()
            .send(NetCommand::Connect {
                target: target.clone(),
                reply,
            })
            .await
            .unwrap();
        let info = tokio::time::timeout(WAIT, response)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(info.peer_id, target.peer_id);
        target
    }
    /// 向 `target` 发起传输，返回新建的 `session_id`（`transfer_generation = 1`）；回执等待有界。
    pub async fn send_transfer(
        &self,
        target: PeerTarget,
        sources: Vec<TransferSource>,
    ) -> SessionId {
        let (reply, response) = oneshot::channel();
        self.handle
            .command_tx()
            .send(NetCommand::SendTransfer {
                target,
                sources,
                reply,
            })
            .await
            .unwrap();
        tokio::time::timeout(WAIT, response)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    }
    pub async fn next(&mut self) -> Observed {
        tokio::time::timeout(WAIT, self.observed.recv())
            .await
            .unwrap()
            .unwrap()
    }
    /// 节点的应用数据目录（续传元数据 `.part.meta` 在其 `staging/part-meta/` 下）。
    pub fn app_data_dir(&self) -> &std::path::Path {
        &self._dir.0
    }
    /// 等待 `session_id` 的状态机停下来：走到 `wanted`、或**先进入任一硬终态**即返回，返回沿途收集到的
    /// 该会话全部传输更新（含终点那一条）；其他会话与非传输事件被消费后丢弃。提前停在别的终态时不在这里
    /// 断言——由调用方连同两侧观测一起比对。整体等待有界；连接先关闭或等待超时则失败。
    pub async fn await_state(
        &mut self,
        session_id: &SessionId,
        wanted: TransferState,
    ) -> Vec<TransferUpdate> {
        let mut seen = Vec::new();
        let reached = tokio::time::timeout(AWAIT_STATE, async {
            loop {
                match self.observed.recv().await {
                    Some(Observed::Transfer(update)) if session_of(&update) == session_id => {
                        let stopped = matches!(
                            &update,
                            TransferUpdate::StateChanged { state, .. }
                                if *state == wanted || state.is_terminal()
                        );
                        seen.push(update);
                        if stopped {
                            break;
                        }
                    }
                    Some(Observed::Closed(error)) => {
                        panic!("connection closed before {wanted:?}: {error:?}; updates so far: {seen:#?}")
                    }
                    Some(_) => {}
                    None => panic!(
                        "event receiver closed before {wanted:?}; updates so far: {seen:#?}"
                    ),
                }
            }
        })
        .await;
        assert!(
            reached.is_ok(),
            "timed out waiting for {wanted:?}; updates so far: {seen:#?}"
        );
        seen
    }
    pub async fn shutdown(mut self) {
        self.owner.shutdown().await.unwrap();
        self.stop.cancel();
        self.tasks.close();
        tokio::time::timeout(Duration::from_secs(2), self.tasks.wait())
            .await
            .unwrap();
    }
}
