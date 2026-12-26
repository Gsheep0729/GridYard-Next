// SPDX-License-Identifier: MIT OR Apache-2.0
//! DEC-029. Each request owns its TCP stream. Dropping a timed out or cancelled
//! attempt closes the whole connection, so a partial frame is never reused.
//! The directory is an untrusted source of hints, never a source of trust.
use crate::{
    NetError, NetEvent, NetNode, PeerId,
    api::{DiscoveredPeer, DiscoverySource},
    node::{HubMsg, NodeCtx},
    relay,
    session::Role,
    tls::{RpkStream, TransportStream},
    util::{is_lan_or_loopback, now_ms},
};
use gridyard_proto::{
    control::{
        ControlMessage, Coord, LinkTier, RelayInvite, RelayRole, hello::peer_id_from_pubkey,
    },
    error_code::ErrorCode,
    json_scalar::{Hex64, encode_hex_into, u64_decimal},
    msg_type::MsgType,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    net::TcpStream,
    sync::{Semaphore, mpsc, oneshot},
    time::{Instant, timeout},
};
use tokio_util::sync::CancellationToken;

type Tunnel = (RpkStream<TcpStream>, Role, Option<CancellationToken>);
type Issue = (PeerId, oneshot::Sender<Result<RelayInvite, NetError>>);

/// No secret in the shared routing table. Only the single directory actor owns the token.
#[derive(Clone)]
pub(crate) struct Route {
    issues: mpsc::Sender<Issue>,
    cancel: CancellationToken,
    addr: SocketAddr,
    capacity: Arc<Semaphore>,
}

fn unavailable() -> NetError {
    NetError::new(ErrorCode::NoReachablePath, "coord_unavailable")
}

impl Route {
    pub(crate) async fn connect(self, ctx: Arc<NodeCtx>, peer: PeerId) -> Result<Tunnel, NetError> {
        let _permit = self.capacity.try_acquire().map_err(|_| unavailable())?;
        let (tx, rx) = oneshot::channel();
        self.issues
            .try_send((peer, tx))
            .map_err(|_| unavailable())?;
        let invite = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(unavailable()),
            result = timeout(Duration::from_secs(5), rx) => {
                result.map_err(|_| unavailable())?.map_err(|_| unavailable())??
            }
        };
        self.join(ctx, peer, invite, RelayRole::Sender).await
    }

    async fn join(
        &self,
        ctx: Arc<NodeCtx>,
        peer: PeerId,
        mut invite: RelayInvite,
        expected: RelayRole,
    ) -> Result<Tunnel, NetError> {
        if peer == ctx.identity.peer_id() || peer.is_zero() || invite.ticket.role != expected {
            return Err(NetError::violation("coord_invite_binding"));
        }
        // A wildcard listener can advertise an unspecified address. In all
        // cases dial only the exact address entered by this user.
        invite.relay_addr = self.addr.to_string();
        let (stream, role) = tokio::select! {
            biased;
            _ = self.cancel.cancelled() => return Err(unavailable()),
            result = relay::join(ctx, invite, LinkTier::Tier3ServerRelay) => result?,
        };
        if peer_id_from_pubkey(&stream.peer_pubkey()) != peer {
            return Err(NetError::new(
                ErrorCode::TrustMismatch,
                "coord_identity_mismatch",
            ));
        }
        Ok((stream, role, Some(self.cancel.child_token())))
    }

    fn accept(&self, ctx: &Arc<NodeCtx>, pending: Pending) {
        let Ok(permit) = self.capacity.clone().try_acquire_owned() else {
            return;
        };
        let route = self.clone();
        let node = ctx.clone();
        ctx.tracker.spawn(async move {
            let _permit = permit;
            if let Ok((stream, role, scope)) = route
                .join(
                    node.clone(),
                    pending.peer_id,
                    pending.invite,
                    RelayRole::Receiver,
                )
                .await
            {
                // Reuse NodeActor -> Link -> AuthorizePeer exactly as for direct TLS.
                node.hub(HubMsg::TransportReady {
                    stream: Box::new(stream),
                    role,
                    scope,
                    reply: None,
                })
                .await;
            }
        });
    }
}

#[derive(Deserialize)]
struct Pending {
    peer_id: PeerId,
    invite: RelayInvite,
}
#[derive(Deserialize)]
struct Entry {
    peer_id: PeerId,
    device_name: String,
    addrs: Vec<String>,
    #[serde(with = "u64_decimal")]
    expires_at_ms: u64,
}

struct Client {
    ctx: Arc<NodeCtx>,
    generation: u64,
    partition: String,
    auth_token: Option<String>,
    route: Route,
    issues: mpsc::Receiver<Issue>,
    online: HashSet<PeerId>,
    renew_at: Instant,
    list_at: Instant,
    stamp: u64,
}

impl NetNode {
    /// Replace the optional T3 client. Validate before disturbing the old route.
    /// None disables coordination and cancels connections tied to this configuration.
    pub async fn configure_coord_server(
        &mut self,
        generation: u64,
        addr: Option<SocketAddr>,
        partition: String,
        auth_token: Option<String>,
    ) -> Result<(), NetError> {
        if let Some(socket) = addr
            && (socket.port() == 0
                || !is_lan_or_loopback(socket.ip())
                || matches!(socket,SocketAddr::V6(v6) if v6.scope_id()!=0)
                || partition.is_empty()
                || partition.len() > 64
                || !partition
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                || auth_token
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || s.len() > 256))
        {
            return Err(NetError::violation("invalid_coord_config"));
        }
        let ctx = self.ctx.upgrade().ok_or_else(unavailable)?;
        if let Some(route) = ctx.coord.send_replace(None) {
            route.cancel.cancel();
        }
        if let Some(handle) = self.coord_task.take() {
            handle
                .await
                .map_err(|_| NetError::io("coord_join_failed"))?;
        }
        if let Some(addr) = addr {
            let (issues, rx) = mpsc::channel(8);
            let route = Route {
                issues,
                cancel: ctx.cancel.child_token(),
                addr,
                capacity: Arc::new(Semaphore::new(8)),
            };
            ctx.coord.send_replace(Some(route.clone()));
            let client = Client {
                ctx: ctx.clone(),
                generation,
                partition,
                auth_token,
                route,
                issues: rx,
                online: HashSet::new(),
                renew_at: Instant::now(),
                list_at: Instant::now(),
                stamp: 0,
            };
            self.coord_task = Some(ctx.tracker.spawn(client.run()));
        }
        Ok(())
    }
}

impl Client {
    async fn run(mut self) {
        let cancel = self.route.cancel.clone();
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {},
            _ = self.serve() => {},
        }
        self.issues.close();
        // The enclosing TaskOwner joins this actor on node shutdown.
        let _ = timeout(
            Duration::from_millis(400),
            self.request("unregister", "unregister_ok", None),
        )
        .await;
    }

    async fn serve(&mut self) {
        let mut poll_at = Instant::now();
        let mut backoff = 1u64;
        let mut reported = None;
        loop {
            tokio::select! {
                biased;
                _ = tokio::time::sleep_until(poll_at) => {
                    let error = self.refresh().await.err().map(|e| {
                        if e.code == ErrorCode::PermissionDenied {
                            "permission_denied"
                        } else {
                            "unavailable"
                        }
                    });
                    if reported != Some(error) {
                        self.ctx.emit(NetEvent::CoordStatus {
                            generation: self.generation,
                            error,
                        }).await;
                        reported = Some(error);
                    }
                    if error.is_none() {
                        poll_at = (Instant::now() + Duration::from_secs(1)).min(self.renew_at);
                        backoff = 1;
                    } else {
                        self.online.clear();
                        self.renew_at = Instant::now();
                        poll_at = Instant::now() + Duration::from_secs(backoff);
                        backoff = (backoff * 2).min(30);
                    }
                }
                issue = self.issues.recv() => {
                    let Some((peer, reply)) = issue else { return };
                    if reply.is_closed() { continue; }
                    let result = if self.online.contains(&peer) {
                        self.issue(peer).await
                    } else {
                        Err(unavailable())
                    };
                    let _ = reply.send(result);
                }
            }
        }
    }

    async fn issue(&mut self, peer: PeerId) -> Result<RelayInvite, NetError> {
        let msg = self
            .request("issue_relay", "relay_pair", Some(peer))
            .await?;
        decode(&msg, "sender")
    }

    async fn refresh(&mut self) -> Result<(), NetError> {
        if Instant::now() >= self.renew_at {
            let msg = self.request("register", "register_ok", None).await?;
            if decode::<Hex64>(&msg, "peer_id")? != self.ctx.identity.peer_id() {
                return Err(unavailable());
            }
            let ttl = decode::<String>(&msg, "ttl_ms")?
                .parse::<u64>()
                .map_err(|_| unavailable())?;
            self.renew_at = Instant::now() + Duration::from_millis((ttl / 2).clamp(500, 60_000));
            self.list_at = Instant::now();
        }
        if Instant::now() >= self.list_at {
            let msg = self.request("list", "peers", None).await?;
            let entries: Vec<Entry> = decode(&msg, "peers")?;
            self.online.clear();
            self.list_at = Instant::now() + Duration::from_secs(3);
            for entry in entries {
                if entry.peer_id == self.ctx.identity.peer_id()
                    || entry.peer_id.is_zero()
                    || entry.expires_at_ms <= now_ms()
                    || entry.device_name.is_empty()
                    || entry.device_name.len() > 128
                    || entry.device_name.chars().any(char::is_control)
                    || entry.addrs.len() > 16
                {
                    continue;
                }
                self.online.insert(entry.peer_id);
                let candidate_addrs: Vec<_> = entry
                    .addrs
                    .iter()
                    .filter_map(|s| s.parse::<SocketAddr>().ok())
                    .filter(|a| a.port() > 0 && is_lan_or_loopback(a.ip()))
                    .collect();
                let Some(addr) = candidate_addrs.first() else {
                    continue;
                };
                let info = DiscoveredPeer {
                    peer_id: entry.peer_id,
                    pubkey: Hex64::default(),
                    device_name: entry.device_name,
                    tcp_port: addr.port(),
                    candidate_addrs,
                    observed_at_ms: now_ms(),
                    source: DiscoverySource::Directory,
                };
                self.ctx
                    .emit(NetEvent::DirectoryPeer {
                        generation: self.generation,
                        info,
                    })
                    .await;
            }
        }
        let msg = self
            .request("poll_invites", "pending_invites", None)
            .await?;
        let pending: Vec<Pending> = decode(&msg, "invites")?;
        if pending.len() > 8 {
            return Err(unavailable());
        }
        for item in pending {
            self.route.accept(&self.ctx, item);
        }
        Ok(())
    }

    async fn request(
        &mut self,
        op: &str,
        expected: &str,
        target: Option<PeerId>,
    ) -> Result<Coord, NetError> {
        timeout(Duration::from_secs(2), self.exchange(op, expected, target))
            .await
            .map_err(|_| unavailable())?
    }

    async fn exchange(
        &mut self,
        op: &str,
        expected: &str,
        target: Option<PeerId>,
    ) -> Result<Coord, NetError> {
        let addr = self.route.addr;
        #[cfg(any(test, feature = "audit-guard"))]
        crate::audit::check_egress(crate::audit::EgressKind::TcpConnect, addr)
            .map_err(|_| unavailable())?;
        let mut socket = TcpStream::connect(addr).await?;
        let id = &self.ctx.identity;
        let peer = id.peer_id();
        let mut request = Coord {
            op: op.to_owned(),
            payload: serde_json::Map::new(),
        };
        let fields = &mut request.payload;
        fields.insert("partition".into(), json!(self.partition));
        fields.insert("peer_id".into(), json!(peer));
        if let Some(token) = &self.auth_token {
            fields.insert("auth_token".into(), json!(token));
        }
        let context = match (op, target) {
            ("register", _) => {
                let name = self.ctx.device_name();
                let local = socket.local_addr()?.ip();
                let mut ips = self.ctx.config.announced_addrs.clone();
                if is_lan_or_loopback(local) && !ips.contains(&local) {
                    ips.insert(0, local);
                }
                let addrs: Vec<_> = ips
                    .iter()
                    .take(16)
                    .map(|ip| SocketAddr::new(*ip, self.ctx.listen_port).to_string())
                    .collect();
                fields.insert("device_name".into(), json!(name));
                fields.insert("addrs".into(), json!(addrs));
                serde_json::to_vec(&(name, addrs)).map_err(|_| unavailable())?
            }
            ("issue_relay", Some(peer)) => {
                fields.insert("target_peer_id".into(), json!(peer));
                serde_json::to_vec(&(peer, Value::Null)).map_err(|_| unavailable())?
            }
            _ => Vec::new(),
        };
        self.stamp = now_ms().max(self.stamp.saturating_add(1));
        let message = pop_message(op, &self.partition, peer, self.stamp, &context);
        let signature = id
            .signing_key()
            .key
            .choose_scheme(&[rustls::SignatureScheme::ED25519])
            .ok_or_else(unavailable)?
            .sign(&message)
            .map_err(|_| unavailable())?;
        let mut hex = String::new();
        encode_hex_into(&signature, &mut hex);
        fields.insert(
            "pop".into(),
            json!({
                "public_key": Hex64::from_bytes(id.pubkey()),
                "signature": hex,
                "timestamp_ms": self.stamp.to_string(),
            }),
        );
        relay::send_message(&mut socket, &request).await?;
        let payload = relay::read_preface(&mut socket, MsgType::Coord)
            .await
            .map_err(|err| {
                if err.code == ErrorCode::PermissionDenied {
                    NetError::new(ErrorCode::PermissionDenied, "coord_permission_denied")
                } else {
                    unavailable()
                }
            })?;
        let response = Coord::from_payload(&payload, &[0; 32]).map_err(|_| unavailable())?;
        if response.op != expected
            || response.payload.get("partition").and_then(Value::as_str) != Some(&self.partition)
        {
            return Err(unavailable());
        }
        Ok(response)
    }
}

fn decode<T: serde::de::DeserializeOwned>(msg: &Coord, key: &str) -> Result<T, NetError> {
    T::deserialize(msg.payload.get(key).ok_or_else(unavailable)?).map_err(|_| unavailable())
}

// Same length-delimited transcript as gridyard_server::directory::directory_pop_message.
// The real-server integration test checks wire parity without a server dependency.
fn pop_message(op: &str, partition: &str, peer: PeerId, stamp: u64, context: &[u8]) -> Vec<u8> {
    fn field(buf: &mut Vec<u8>, bytes: &[u8]) {
        buf.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        buf.extend_from_slice(bytes);
    }
    let mut buf = Vec::new();
    for value in [
        b"GridYard-Directory-PoP-v1".as_slice(),
        op.as_bytes(),
        partition.as_bytes(),
        peer.as_bytes(),
    ] {
        field(&mut buf, value);
    }
    buf.extend_from_slice(&stamp.to_be_bytes());
    field(&mut buf, context);
    buf
}
