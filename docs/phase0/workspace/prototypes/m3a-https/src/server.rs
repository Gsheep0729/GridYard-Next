// SPDX-License-Identifier: MIT OR Apache-2.0
#![forbid(unsafe_code)]

use axum::{
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Request, State, WebSocketUpgrade, ws::Message},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use p0_m3a_https::{Error, Result, Ready, Secrets, ACK, arguments, constant_eq, hex, invalid,
    json_private, new_secrets, private_new_dir, random_hex, required, write_private};
use rcgen::generate_simple_self_signed;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{fs::File, io::{self, Write}, net::SocketAddr, path::PathBuf,
    sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::{net::TcpListener, sync::{mpsc, oneshot, watch, Semaphore}};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

type AcceptedTls = (TlsStream<tokio::net::TcpStream>, SocketAddr);
struct TlsListener { addr: SocketAddr, accepted: mpsc::Receiver<AcceptedTls>, shutdown: CancellationToken }
impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<tokio::net::TcpStream>;
    type Addr = SocketAddr;
    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.accepted.recv().await {
            Some(item) => item,
            None => {
                self.shutdown.cancelled().await;
                std::future::pending().await
            }
        }
    }
    fn local_addr(&self) -> io::Result<SocketAddr> { Ok(self.addr) }
}

fn spawn_tls_acceptor(
    tcp: TcpListener,
    tls: TlsAcceptor,
    tx: mpsc::Sender<AcceptedTls>,
    shutdown: CancellationToken,
    tracker: TaskTracker,
) -> tokio::task::JoinHandle<()> {
    let slots = Arc::new(Semaphore::new(16));
    let handshake_tracker = tracker.clone();
    tracker.spawn(async move {
        loop {
            let incoming = tokio::select! {
                _ = shutdown.cancelled() => break,
                result = tcp.accept() => result,
            };
            let (tcp_stream, peer) = match incoming {
                Ok(pair) => pair,
                Err(_) => {
                    eprintln!("TCP accept failed");
                    tokio::select! {
                        _ = shutdown.cancelled() => break,
                        _ = tokio::time::sleep(Duration::from_millis(100)) => continue,
                    }
                }
            };
            let permit = match Arc::clone(&slots).try_acquire_owned() {
                Ok(permit) => permit,
                Err(_) => {
                    eprintln!("TLS handshake concurrency limit reached");
                    drop(tcp_stream);
                    continue;
                }
            };
            let acceptor = tls.clone();
            let sender = tx.clone();
            let stop = shutdown.clone();
            handshake_tracker.spawn(async move {
                let _permit = permit;
                let handshake = tokio::select! {
                    _ = stop.cancelled() => return,
                    outcome = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(tcp_stream)) => outcome,
                };
                let stream = match handshake {
                    Ok(Ok(stream)) => stream,
                    _ => {
                        eprintln!("TLS handshake rejected or timed out");
                        return;
                    }
                };
                tokio::select! {
                    _ = stop.cancelled() => {}
                    _ = sender.send((stream, peer)) => {}
                }
            });
        }
    })
}

#[derive(Clone)]
struct Peer(SocketAddr);
impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TlsListener>> for Peer {
    fn connect_info(stream: axum::serve::IncomingStream<'_, TlsListener>) -> Self {
        Self(*stream.remote_addr())
    }
}

struct Auth { secrets: Secrets, failures: u8, locked_until: Option<Instant> }
impl Auth {
    fn locked(&self) -> bool { self.locked_until.is_some_and(|until| Instant::now() < until) }
    fn authorized(&self, token: &str) -> bool { !self.locked() && constant_eq(token, &self.secrets.token) }
}
struct CompatCommand { enabled: bool, reply: oneshot::Sender<std::result::Result<Option<SocketAddr>, ()>> }
struct App {
    auth: Mutex<Auth>,
    secrets_file: PathBuf,
    uploads: PathBuf,
    upload_slot: Arc<Semaphore>,
    generation: watch::Sender<u64>,
    shutdown: CancellationToken,
    tracker: TaskTracker,
    compat: mpsc::Sender<CompatCommand>,
    fingerprint: String,
}
#[derive(Clone)]
struct Boundary { host: String, origin: String }

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut all = headers.get_all(name).iter();
    let first = all.next()?.to_str().ok()?;
    if all.next().is_some() { return None; }
    Some(first)
}

const NON_UPLOAD_BODY_TIMEOUT: Duration = Duration::from_secs(3);
const NON_UPLOAD_BODY_LIMIT: usize = 1024;

enum BodyReadError { Timeout, TooLarge, Stream }

fn with_security_headers(mut response: Response) -> Response {
    response.headers_mut().insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response.headers_mut().insert("x-content-type-options", header::HeaderValue::from_static("nosniff"));
    response
}

fn reject_with_close(status: StatusCode) -> Response {
    let mut response = status.into_response();
    response.headers_mut().insert(header::CONNECTION, header::HeaderValue::from_static("close"));
    with_security_headers(response)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(value) = single_header(headers, "content-type") else { return false; };
    let Some(media_type) = value.split(';').next() else { return false; };
    media_type.trim().eq_ignore_ascii_case("application/json")
}

async fn read_bounded_body(body: Body, limit: usize, timeout: Duration) -> std::result::Result<Vec<u8>, BodyReadError> {
    tokio::time::timeout(timeout, async {
        let mut stream = body.into_data_stream();
        let mut buf = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| BodyReadError::Stream)?;
            if chunk.len() > limit.saturating_sub(buf.len()) {
                return Err(BodyReadError::TooLarge);
            }
            buf.extend_from_slice(&chunk);
        }
        Ok(buf)
    })
    .await
    .map_err(|_| BodyReadError::Timeout)?
}

fn body_read_error_response(error: BodyReadError) -> Response {
    match error {
        BodyReadError::Timeout => reject_with_close(StatusCode::REQUEST_TIMEOUT),
        BodyReadError::TooLarge => reject_with_close(StatusCode::PAYLOAD_TOO_LARGE),
        BodyReadError::Stream => reject_with_close(StatusCode::BAD_REQUEST),
    }
}

async fn boundary(State(bound): State<Boundary>, request: Request, next: Next) -> Response {
    // RFC 9112 §6.3: hyper 1.x may strip Content-Length when Transfer-Encoding is present,
    // and /upload strictly requires Content-Length; reject Transfer-Encoding on every route.
    let has_te = request.headers().contains_key(header::TRANSFER_ENCODING);
    let has_cl = request.headers().contains_key(header::CONTENT_LENGTH);
    if (has_te && has_cl) || has_te {
        return reject_with_close(StatusCode::BAD_REQUEST);
    }
    let valid_host = single_header(request.headers(), "host") == Some(bound.host.as_str());
    let origin_present = request.headers().contains_key("origin");
    let valid_origin = !origin_present || single_header(request.headers(), "origin") == Some(bound.origin.as_str());
    let is_ws = request.uri().path() == "/ws";
    if !valid_host || !valid_origin || ((is_ws || request.method() == axum::http::Method::POST) && !origin_present) {
        return StatusCode::FORBIDDEN.into_response();
    }
    with_security_headers(next.run(request).await)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    single_header(headers, "authorization")?.strip_prefix("Bearer ")
}
fn authorized(app: &App, token: &str) -> std::result::Result<bool, StatusCode> {
    Ok(app.auth.lock().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.authorized(token))
}

// 六位 PIN 请求只容许十进制 ASCII；错误响应从不回显输入或秘密。
async fn pin(State(app): State<Arc<App>>, headers: HeaderMap, body: Body) -> Response {
    if single_header(&headers, "content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > NON_UPLOAD_BODY_LIMIT as u64)
    {
        return reject_with_close(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let bytes = match read_bounded_body(body, NON_UPLOAD_BODY_LIMIT, NON_UPLOAD_BODY_TIMEOUT).await {
        Ok(bytes) => bytes,
        Err(error) => return body_read_error_response(error),
    };
    if bytes.len() != 6 || !bytes.iter().all(u8::is_ascii_digit) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let body = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let result = (|| -> Result<Response> {
        let mut auth = app.auth.lock().map_err(|_| invalid("auth mutex poisoned"))?;
        if auth.locked() { return Ok(StatusCode::LOCKED.into_response()); }
        if auth.locked_until.take().is_some() { auth.failures = 0; }
        if constant_eq(body, &auth.secrets.pin) {
            auth.failures = 0;
            // 消费一次性 PIN，已发令牌在下一次锁定时失效。
            let mut next = new_secrets(auth.secrets.generation)?;
            while next.pin == auth.secrets.pin { next = new_secrets(auth.secrets.generation)?; }
            auth.secrets.pin = next.pin;
            json_private(&app.secrets_file, &auth.secrets)?;
            return Ok(Json(json!({"token": auth.secrets.token, "generation": auth.secrets.generation})).into_response());
        }
        auth.failures += 1;
        if auth.failures == 5 {
            let generation = auth.secrets.generation.checked_add(1).ok_or_else(|| invalid("generation overflow"))?;
            // 先内存失效旧令牌，再持久化；磁盘失败也不会放行旧令牌。
            auth.locked_until = Some(Instant::now() + Duration::from_secs(60));
            auth.secrets = new_secrets(generation)?;
            app.generation.send_replace(generation);
            json_private(&app.secrets_file, &auth.secrets)?;
            Ok(StatusCode::LOCKED.into_response())
        } else { Ok(StatusCode::UNAUTHORIZED.into_response()) }
    })();
    match result { Ok(reply) => reply, Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response() }
}

async fn token_check(State(app): State<Arc<App>>, headers: HeaderMap) -> Response {
    match bearer(&headers).map(|token| authorized(&app, token)) {
        Some(Ok(true)) => StatusCode::NO_CONTENT.into_response(),
        Some(Err(status)) => status.into_response(),
        _ => StatusCode::FORBIDDEN.into_response(),
    }
}

// 先关闭唯一拥有的真实 File，再 unlink；即使处理 future 被取消，Drop 仍执行相同清理。
struct Part { file: Option<File>, path: PathBuf }
impl Part {
    fn remove(&mut self) -> Result<()> {
        drop(self.file.take());
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}
impl Drop for Part {
    fn drop(&mut self) { if self.remove().is_err() { eprintln!("part cleanup failed"); } }
}

async fn upload(State(app): State<Arc<App>>, headers: HeaderMap, body: Body) -> Response {
    let token = match bearer(&headers) { Some(value) => value, None => return StatusCode::FORBIDDEN.into_response() };
    if !matches!(authorized(&app, token), Ok(true)) { return StatusCode::FORBIDDEN.into_response(); }
    let _slot = match Arc::clone(&app.upload_slot).try_acquire_owned() {
        Ok(slot) => slot, Err(_) => return StatusCode::TOO_MANY_REQUESTS.into_response(),
    };
    let length = match single_header(&headers, "content-length").and_then(|value| value.parse::<u64>().ok()) {
        Some(value) if (1..=4_000_000_000).contains(&value) => value,
        _ => return StatusCode::LENGTH_REQUIRED.into_response(),
    };
    let outcome = stream_to_disk(&app, token, length, body).await;
    match outcome {
        Ok(value) => Json(value).into_response(),
        Err(_) => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn stream_to_disk(app: &App, token: &str, length: u64, body: Body) -> Result<serde_json::Value> {
    let id = random_hex()?;
    let path = app.uploads.join(format!("{id}.part"));
    let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
    let mut part = Part { file: Some(file), path };
    let mut body = body.into_data_stream();
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    loop {
        let next = tokio::select! {
            _ = app.shutdown.cancelled() => return Err(invalid("server shutting down")),
            data = body.next() => data,
        };
        let Some(chunk) = next else { break; };
        let chunk = chunk?;
        if !authorized(app, token).map_err(|_| invalid("auth state unavailable"))? {
            return Err(invalid("token revoked"));
        }
        bytes = bytes.checked_add(u64::try_from(chunk.len())?).ok_or_else(|| invalid("length overflow"))?;
        if bytes > length { return Err(invalid("excess body")); }
        // 单个网络 chunk 的同步写在可阻塞区，File 始终由 Part 独占，不留下 detached 文件 IO。
        tokio::task::block_in_place(|| -> Result<()> {
            part.file.as_mut().ok_or_else(|| invalid("closed file"))?.write_all(&chunk)?;
            hash.update(&chunk);
            Ok(())
        })?;
    }
    if bytes != length { return Err(invalid("incomplete body")); }
    tokio::task::block_in_place(|| -> Result<()> {
        part.file.as_mut().ok_or_else(|| invalid("closed file"))?.sync_all()?;
        Ok(())
    })?;
    drop(part.file.take());
    let destination = app.uploads.join(format!("{id}.bin"));
    let auth = app.auth.lock().map_err(|_| invalid("auth state unavailable"))?;
    if !auth.authorized(token) { return Err(invalid("token revoked before publish")); }
    std::fs::hard_link(&part.path, &destination)?;
    part.remove()?;
    Ok(json!({"bytes":bytes, "sha256":hex(&hash.finalize()), "file":destination}))
}

async fn websocket(State(app): State<Arc<App>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let protocols = match single_header(&headers, "sec-websocket-protocol") {
        Some(value) => value.split(',').map(str::trim).collect::<Vec<_>>(),
        None => return StatusCode::FORBIDDEN.into_response(),
    };
    let token = protocols.iter().find_map(|v| v.strip_prefix("p0-token."));
    let Some(token) = token else { return StatusCode::FORBIDDEN.into_response(); };
    if !protocols.contains(&"p0") || !matches!(authorized(&app, token), Ok(true)) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let token = token.to_owned();
    let tracker = app.tracker.clone();
    ws.protocols(["p0"]).max_message_size(4096).on_upgrade(move |mut socket| async move {
        let _guard = tracker.token();
        let mut changed = app.generation.subscribe();
        loop {
            let message = tokio::select! {
                _ = app.shutdown.cancelled() => break,
                _ = changed.changed() => break,
                incoming = socket.recv() => incoming,
            };
            if !matches!(authorized(&app, &token), Ok(true)) { break; }
            match message {
                Some(Ok(Message::Text(value))) => {
                    if socket.send(Message::Text(value)).await.is_err() { break; }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            }
        }
        let _closed = tokio::time::timeout(Duration::from_millis(100), socket.close()).await;
    }).into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompatInput { enabled: bool, acknowledgement: String }
async fn compat(State(app): State<Arc<App>>, ConnectInfo(Peer(peer)): ConnectInfo<Peer>,
    headers: HeaderMap, body: Body) -> Response {
    if !peer.ip().is_loopback() || !matches!(bearer(&headers).map(|value| authorized(&app, value)), Some(Ok(true))) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !is_json_content_type(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if single_header(&headers, "content-length")
        .and_then(|value| value.parse::<u64>().ok())
        .is_some_and(|length| length > NON_UPLOAD_BODY_LIMIT as u64)
    {
        return reject_with_close(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let bytes = match read_bounded_body(body, NON_UPLOAD_BODY_LIMIT, NON_UPLOAD_BODY_TIMEOUT).await {
        Ok(bytes) => bytes,
        Err(error) => return body_read_error_response(error),
    };
    let input: CompatInput = match serde_json::from_slice(&bytes) {
        Ok(input) => input,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if input.enabled && input.acknowledgement != ACK { return StatusCode::FORBIDDEN.into_response(); }
    let (reply, result) = oneshot::channel();
    if app.compat.send(CompatCommand { enabled: input.enabled, reply }).await.is_err() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    match result.await {
        Ok(Ok(address)) => Json(json!({"http_address":address,"enabled":address.is_some()})).into_response(),
        _ => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn index(State(app): State<Arc<App>>) -> Html<String> {
    Html(include_str!("../panel.html").replace("FINGERPRINT_PLACEHOLDER", &app.fingerprint))
}
fn router(app: Arc<App>, bound: Boundary) -> Router {
    let mut routes = Router::new();
    if bound.origin.starts_with("https://") {
        routes = routes.route("/compat", post(compat));
    }
    routes.route("/panel.js", get(|| async {
        ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], include_str!("../panel.js"))
    })).route("/", get(index)).route("/health", get(|| async { "p0-m3a-https" }))
        .route("/pin", post(pin)).route("/authorized", get(token_check))
        .route("/upload", post(upload).layer(DefaultBodyLimit::disable()))
        .route("/ws", get(websocket))
        .layer(DefaultBodyLimit::max(1024))
        .layer(middleware::from_fn_with_state(bound, boundary)).with_state(app)
}

async fn stop_http(active: &mut Option<(CancellationToken, tokio::task::JoinHandle<io::Result<()>>)>) -> Result<()> {
    if let Some((stop, mut task)) = active.take() {
        stop.cancel();
        match tokio::time::timeout(Duration::from_secs(2), &mut task).await {
            Ok(joined) => { joined??; }
            Err(_) => { task.abort(); let _joined = task.await; return Err(invalid("HTTP shutdown timeout")); }
        }
    }
    Ok(())
}
async fn http_manager(app: Arc<App>, mut commands: mpsc::Receiver<CompatCommand>,
    mut ready: Ready, ready_file: PathBuf, requested: SocketAddr) -> Result<()> {
    let mut active = None;
    loop {
        let command = tokio::select! {
            _ = app.shutdown.cancelled() => break,
            command = commands.recv() => match command { Some(command) => command, None => break },
        };
        let result = async {
            if command.enabled && active.is_none() {
                let listener = TcpListener::bind(requested).await?;
                let address = listener.local_addr()?;
                let bound = Boundary { host: address.to_string(), origin: format!("http://{address}") };
                let stop = CancellationToken::new();
                let signal = stop.clone();
                let serve = axum::serve(listener, router(Arc::clone(&app), bound).into_make_service_with_connect_info::<SocketAddr>())
                    .with_graceful_shutdown(signal.cancelled_owned());
                active = Some((stop, app.tracker.spawn(async move { serve.await })));
                ready.http_enabled = true;
                ready.http_address = Some(address);
            } else if !command.enabled {
                stop_http(&mut active).await?;
                ready.http_enabled = false;
                ready.http_address = None;
            }
            json_private(&ready_file, &ready)?;
            Ok::<_, Error>(ready.http_address)
        }.await;
        let _sent = command.reply.send(result.map_err(|_| ()));
    }
    stop_http(&mut active).await
}

async fn signal() -> Result<()> {
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! { signal = tokio::signal::ctrl_c() => { signal?; }, _ = term.recv() => {} }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await?;
    Ok(())
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> Result<()> {
    let args = arguments()?;
    if args.keys().any(|key| !["--work-dir", "--address", "--http-address"].contains(&key.as_str())) {
        return Err(invalid("unknown server argument"));
    }
    let work = PathBuf::from(required(&args, "--work-dir")?);
    private_new_dir(&work)?;
    let requested: SocketAddr = args.get("--address").map(String::as_str).unwrap_or("127.0.0.1:0").parse()?;
    let http_address: SocketAddr = args.get("--http-address").map(String::as_str).unwrap_or("127.0.0.1:0").parse()?;
    if requested.ip().is_unspecified() || !http_address.ip().is_loopback() {
        return Err(invalid("no wildcard binding; HTTP compatibility limited to loopback"));
    }
    // bind 成功证明该 IP 属于本机；没有扫描或向未知端点建连。
    let tcp = TcpListener::bind(requested).await?;
    let address = tcp.local_addr()?;
    let certified = generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned(), "::1".to_owned(), address.ip().to_string()])?;
    let der = certified.cert.der().to_vec();
    let fingerprint = hex(&Sha256::digest(&der));
    let certificate = work.join("certificate.der");
    write_private(&certificate, &der)?;
    let key = certified.key_pair.serialize_der();
    let mut config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()?.with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(der)], PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key)))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let uploads = work.join("uploads");
    std::fs::create_dir(&uploads)?;
    let secrets_file = work.join("secrets.json");
    let secrets = new_secrets(0)?;
    json_private(&secrets_file, &secrets)?;
    let (generation, _) = watch::channel(0);
    let (compat, commands) = mpsc::channel(1);
    let shutdown = CancellationToken::new();
    let tracker = TaskTracker::new();
    let app = Arc::new(App { auth: Mutex::new(Auth { secrets, failures: 0, locked_until: None }),
        secrets_file: secrets_file.clone(), uploads: uploads.clone(), upload_slot: Arc::new(Semaphore::new(1)),
        generation, shutdown: shutdown.clone(), tracker: tracker.clone(), compat, fingerprint: fingerprint.clone() });
    let origin = format!("https://{address}");
    let ready = Ready { pid: std::process::id(), address, origin: origin.clone(), host: address.to_string(),
        fingerprint_sha256_der: fingerprint, certificate, uploads, secrets: secrets_file,
        http_enabled: false, http_address: None, stopped: None, tasks: None };
    let ready_file = work.join("ready.json");
    json_private(&ready_file, &ready)?;
    let stopped_ready_file = ready_file.clone();
    // 这是宿主侧核对页，和经网络返回的页面严格区分；页内不包含 PIN、token 或私钥。
    let owner = format!("<!doctype html><meta charset=utf-8><title>P0 本机证书</title><h1>仅 Phase 0 核对</h1><p>DER SHA-256（完整64位小写）</p><code>{}</code><p><a href=\"{}\">打开验证面板</a></p><p style=\"color:red\">HTTP兼容默认关闭。仅面板显式确认后启用；明文无防篡改加密，非 Secure Context。</p>", ready.fingerprint_sha256_der, ready.origin);
    write_private(&work.join("owner-panel.html"), owner.as_bytes())?;
    let http_app = Arc::clone(&app);
    let http = tracker.spawn(http_manager(http_app, commands, ready.clone(), ready_file, http_address));
    let (tls_tx, tls_rx) = mpsc::channel(16);
    let accept_task = spawn_tls_acceptor(
        tcp,
        TlsAcceptor::from(Arc::new(config)),
        tls_tx,
        shutdown.clone(),
        tracker.clone(),
    );
    let listener = TlsListener { addr: address, accepted: tls_rx, shutdown: shutdown.clone() };
    let service = router(app, Boundary { host: ready.host.clone(), origin });
    let serve = axum::serve(listener, service.into_make_service_with_connect_info::<Peer>())
        .with_graceful_shutdown(shutdown.clone().cancelled_owned());
    let mut https = tracker.spawn(async move { serve.await });
    println!("{}", json!({"event":"ready", "pid":ready.pid, "ready_file":work.join("ready.json"),
        "fingerprint_sha256_der":ready.fingerprint_sha256_der, "http_enabled":false}));
    let early = tokio::select! {
        outcome = &mut https => Some(outcome),
        outcome = signal() => { outcome?; None },
    };
    shutdown.cancel();
    if let Some(outcome) = early { outcome??; } else {
        tokio::time::timeout(Duration::from_secs(5), &mut https).await.map_err(|_| invalid("HTTPS drain timeout"))???;
    }
    tokio::time::timeout(Duration::from_secs(5), accept_task).await.map_err(|_| invalid("accept drain timeout"))??;
    http.await??;
    tracker.close();
    tokio::time::timeout(Duration::from_secs(5), tracker.wait()).await.map_err(|_| invalid("task drain timeout"))?;
    let tasks = tracker.len();
    let mut stopped_ready = ready;
    stopped_ready.stopped = Some(true);
    stopped_ready.tasks = Some(tasks);
    json_private(&stopped_ready_file, &stopped_ready)?;
    println!("{}", json!({"event":"stopped", "tasks":tasks}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, TcpListener>> for Peer {
        fn connect_info(stream: axum::serve::IncomingStream<'_, TcpListener>) -> Self {
            Self(*stream.remote_addr())
        }
    }

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) { let _ignored = std::fs::remove_dir_all(&self.0); }
    }

    async fn spawn_test_server() -> Result<(SocketAddr, Arc<App>, TempDir, CancellationToken, tokio::task::JoinHandle<io::Result<()>>)> {
        let dir = TempDir(std::env::temp_dir().join(format!("p0-m3a-unit-{}", random_hex()?)));
        std::fs::create_dir(&dir.0)?;
        let uploads = dir.0.join("uploads");
        std::fs::create_dir(&uploads)?;
        let secrets_file = dir.0.join("secrets.json");
        let secrets = new_secrets(0)?;
        json_private(&secrets_file, &secrets)?;
        let (generation, _) = watch::channel(0);
        let (compat, _commands) = mpsc::channel(1);
        let shutdown = CancellationToken::new();
        let tracker = TaskTracker::new();
        let app = Arc::new(App {
            auth: Mutex::new(Auth { secrets, failures: 0, locked_until: None }),
            secrets_file, uploads, upload_slot: Arc::new(Semaphore::new(1)),
            generation, shutdown: shutdown.clone(), tracker, compat,
            fingerprint: "0".repeat(64),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let bound = Boundary { host: addr.to_string(), origin: format!("https://{addr}") };
        let service = router(Arc::clone(&app), bound).into_make_service_with_connect_info::<Peer>();
        let stop = shutdown.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, service).with_graceful_shutdown(stop.cancelled_owned()).await
        });
        Ok((addr, app, dir, shutdown, task))
    }

    async fn raw_http(addr: SocketAddr, req: &[u8], stall: Option<Duration>) -> Result<(u16, String, Duration)> {
        let start = Instant::now();
        let mut stream = tokio::net::TcpStream::connect(addr).await?;
        stream.write_all(req).await?;
        stream.flush().await?;
        let _keep = if let Some(wait) = stall {
            tokio::time::timeout(wait, async {
                let mut tmp = [0u8; 4096];
                let mut out = Vec::new();
                while out.len() < 8192 {
                    let n = stream.read(&mut tmp).await?;
                    if n == 0 { break; }
                    out.extend_from_slice(&tmp[..n]);
                    if out.windows(4).any(|w| w == b"\r\n\r\n") { break; }
                }
                Ok::<_, io::Error>(out)
            }).await
        } else {
            let mut tmp = [0u8; 4096];
            let mut out = Vec::new();
            while out.len() < 8192 {
                let n = stream.read(&mut tmp).await?;
                if n == 0 { break; }
                out.extend_from_slice(&tmp[..n]);
                if out.windows(4).any(|w| w == b"\r\n\r\n") { break; }
            }
            Ok(Ok(out))
        };
        let elapsed = start.elapsed();
        let bytes = _keep.map_err(|_| invalid("client read timeout"))??;
        let head = String::from_utf8_lossy(&bytes).into_owned();
        let status: u16 = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .ok_or_else(|| invalid("missing HTTP status"))?
            .parse()?;
        Ok((status, head.to_ascii_lowercase(), elapsed))
    }

    fn check(cond: bool, msg: &str) -> Result<()> {
        if cond { Ok(()) } else { Err(invalid(msg)) }
    }

    #[tokio::test]
    async fn rejects_te_cl_and_non_upload_te_immediately() -> Result<()> {
        let (addr, app, _dir, shutdown, task) = spawn_test_server().await?;
        let (pin, token) = {
            let auth = app.auth.lock().map_err(|_| invalid("poison"))?;
            (auth.secrets.pin.clone(), auth.secrets.token.clone())
        };
        let origin = format!("https://{addr}");
        let reqs = [
            ("GET /health TE+CL", format!("GET /health HTTP/1.1\r\nHost: {addr}\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n")),
            ("POST /pin TE+CL incomplete", format!("POST /pin HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{pin}")),
            ("POST /pin TE only", format!("POST /pin HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n6\r\n{pin}\r\n0\r\n\r\n")),
            ("POST /upload TE+CL", format!("POST /upload HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Length: 6\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n0\r\n\r\n")),
        ];
        for (label, raw) in reqs {
            let (status, head, elapsed) = raw_http(addr, raw.as_bytes(), None).await?;
            check(status == 400, &format!("{label}: status={status} head={head}"))?;
            check(elapsed < Duration::from_millis(500), &format!("{label}: slow={elapsed:?}"))?;
            check(head.contains("cache-control: no-store"), &format!("{label}: missing no-store"))?;
            check(head.contains("x-content-type-options: nosniff"), &format!("{label}: missing nosniff"))?;
            check(head.contains("connection: close"), &format!("{label}: missing connection close"))?;
        }
        {
            let auth = app.auth.lock().map_err(|_| invalid("poison"))?;
            check(auth.secrets.pin == pin && auth.failures == 0, "PIN/failures mutated")?;
        }
        shutdown.cancel();
        task.await??;
        Ok(())
    }

    #[tokio::test]
    async fn enforces_body_timeout_limit_and_compat_auth_order() -> Result<()> {
        let (addr, app, _dir, shutdown, task) = spawn_test_server().await?;
        let (pin, token) = {
            let auth = app.auth.lock().map_err(|_| invalid("poison"))?;
            (auth.secrets.pin.clone(), auth.secrets.token.clone())
        };
        let origin = format!("https://{addr}");

        let over = format!("POST /pin HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Length: 1025\r\nConnection: close\r\n\r\n");
        let (status, _, elapsed) = raw_http(addr, over.as_bytes(), None).await?;
        check(status == 413 && elapsed < Duration::from_millis(500), "oversize /pin")?;

        let no_auth = format!("POST /compat HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{{");
        let (status, _, elapsed) = raw_http(addr, no_auth.as_bytes(), None).await?;
        check(status == 403 && elapsed < Duration::from_millis(500), "unauth /compat must reject before body wait")?;

        let wrong_ct = format!("POST /compat HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}");
        let (status, _, _) = raw_http(addr, wrong_ct.as_bytes(), None).await?;
        check(status == 415, "non-json /compat must return 415")?;

        let slow_pin = format!("POST /pin HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Length: 6\r\nConnection: close\r\n\r\n12");
        let (status, _, elapsed) = raw_http(addr, slow_pin.as_bytes(), Some(Duration::from_secs(5))).await?;
        check(status == 408 && elapsed < Duration::from_millis(4500), &format!("slow /pin: {status} {elapsed:?}"))?;

        let slow_compat = format!("POST /compat HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: 20\r\nConnection: close\r\n\r\n{{");
        let (status, _, elapsed) = raw_http(addr, slow_compat.as_bytes(), Some(Duration::from_secs(5))).await?;
        check(status == 408 && elapsed < Duration::from_millis(4500), &format!("slow /compat: {status} {elapsed:?}"))?;

        {
            let auth = app.auth.lock().map_err(|_| invalid("poison"))?;
            check(auth.secrets.pin == pin && auth.failures == 0, "PIN/failures mutated after timeout")?;
        }
        shutdown.cancel();
        task.await??;
        Ok(())
    }
}
