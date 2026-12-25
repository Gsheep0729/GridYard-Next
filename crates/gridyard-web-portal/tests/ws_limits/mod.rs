// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格 `04` §1.4；Oracle W13/W14：WebSocket 上限、子协议选择与日志/响应脱敏。
//!
//! 所有网络断言都经过真实回环 TLS 套接字；日志测试只在本测试二进制内安装一次手写
//! `tracing::Subscriber`，不引入 `tracing-subscriber`。

use std::fmt::Debug;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client::Response as WsResponse;
use tracing::field::{Field, Visit};
use tracing::span;
use tracing::{Event, Metadata, Subscriber};

use super::{ClientWs, next_ws_json};
use crate::common::{
    HttpReply, Lab, RawRequest, TestResult, address, connect, connect_tls, raw_request,
    read_http_reply,
};

const WS_SAMPLE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const ERROR_CODE_FORBIDDEN: &str = "HostOriginForbidden403";
const ERROR_CODE_PIN_WRONG: &str = "PinInvalidOrWrong";
const ERROR_CODE_PIN_LOCKED: &str = "PinLocked60s";
const ERROR_CODE_SESSION_EXPIRED: &str = "PortalSessionExpired";
const WS_PROTOCOL: &str = "gridyard-portal.v1";
const WS_TOKEN_PREFIX: &str = "gridyard-portal-token.v1.";

#[derive(Default)]
struct CapturedFields {
    values: Vec<String>,
}

impl Visit for CapturedFields {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.values.push(format!("{}={value:?}", field.name()));
    }
}

fn render_fields(fields: &[String]) -> String {
    if fields.is_empty() {
        String::new()
    } else {
        format!(" {}", fields.join(" "))
    }
}

/// 最小字段收集 Subscriber：只记录 metadata 名称和字段值，不输出到 stdout/stderr。
struct CapturingSubscriber {
    lines: Arc<Mutex<Vec<String>>>,
    next_span: AtomicU64,
}

impl CapturingSubscriber {
    fn new(lines: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            lines,
            next_span: AtomicU64::new(1),
        }
    }

    fn push(&self, line: String) {
        match self.lines.lock() {
            Ok(mut lines) => lines.push(line),
            Err(poisoned) => poisoned.into_inner().push(line),
        }
    }
}

impl Subscriber for CapturingSubscriber {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, attrs: &span::Attributes<'_>) -> span::Id {
        let mut fields = CapturedFields::default();
        attrs.record(&mut fields);
        self.push(format!(
            "span {}::{}{}",
            attrs.metadata().target(),
            attrs.metadata().name(),
            render_fields(&fields.values)
        ));
        span::Id::from_u64(self.next_span.fetch_add(1, Ordering::Relaxed).max(1))
    }

    fn record(&self, span: &span::Id, values: &span::Record<'_>) {
        let mut fields = CapturedFields::default();
        values.record(&mut fields);
        self.push(format!(
            "record span={}{}",
            span.into_u64(),
            render_fields(&fields.values)
        ));
    }

    fn record_follows_from(&self, span: &span::Id, follows: &span::Id) {
        self.push(format!(
            "follows span={} from={}",
            span.into_u64(),
            follows.into_u64()
        ));
    }

    fn event(&self, event: &Event<'_>) {
        let mut fields = CapturedFields::default();
        event.record(&mut fields);
        self.push(format!(
            "event {}::{}{}",
            event.metadata().target(),
            event.metadata().name(),
            render_fields(&fields.values)
        ));
    }

    fn enter(&self, span: &span::Id) {
        self.push(format!("enter span={}", span.into_u64()));
    }

    fn exit(&self, span: &span::Id) {
        self.push(format!("exit span={}", span.into_u64()));
    }
}

fn install_log_capture() -> TestResult<Arc<Mutex<Vec<String>>>> {
    let lines = Arc::new(Mutex::new(Vec::new()));
    tracing::subscriber::set_global_default(CapturingSubscriber::new(Arc::clone(&lines)))?;
    Ok(lines)
}

fn captured_lines(lines: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    match lines.lock() {
        Ok(lines) => lines.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

fn origin_headers(port: u16) -> Vec<String> {
    let host = address(port);
    vec![
        format!("Host: {host}"),
        format!("Origin: https://{host}"),
        "Sec-Fetch-Site: same-origin".to_owned(),
        "Connection: close".to_owned(),
    ]
}

async fn post_pin(port: u16, cert: &[u8], body: &str) -> TestResult<HttpReply> {
    let mut headers = origin_headers(port);
    headers.push("Content-Type: application/json".to_owned());
    raw_request(
        port,
        Some(cert),
        &RawRequest {
            request_line: "POST /pin HTTP/1.1",
            header_lines: &headers,
            body: body.as_bytes(),
        },
    )
    .await
}

fn token_from_pin_reply(reply: &HttpReply) -> TestResult<String> {
    let body: Value = serde_json::from_str(&reply.body)?;
    body["token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("PIN response did not contain a token").into())
}

async fn authorize(
    port: u16,
    cert: &[u8],
    pin: &str,
    fingerprint: Option<(&str, &str)>,
) -> TestResult<(HttpReply, String)> {
    let body = match fingerprint {
        Some((first16, last16)) => json!({
            "pin": pin,
            "fingerprint_first16": first16,
            "fingerprint_last16": last16,
        }),
        None => json!({ "pin": pin }),
    };
    let reply = post_pin(port, cert, &body.to_string()).await?;
    assert_eq!(reply.status, 200);
    let token = token_from_pin_reply(&reply)?;
    Ok((reply, token))
}

async fn upload_small(
    port: u16,
    cert: &[u8],
    token: &str,
    file_name: &str,
    content: &[u8],
) -> TestResult<HttpReply> {
    let host = address(port);
    let headers = vec![
        format!("Host: {host}"),
        format!("Origin: https://{host}"),
        "Sec-Fetch-Site: same-origin".to_owned(),
        "Connection: close".to_owned(),
        format!("Authorization: Bearer {token}"),
        "Content-Type: application/octet-stream".to_owned(),
        format!("X-GridYard-File-Name: {file_name}"),
    ];
    raw_request(
        port,
        Some(cert),
        &RawRequest {
            request_line: "POST /upload HTTP/1.1",
            header_lines: &headers,
            body: content,
        },
    )
    .await
}

async fn connect_ws_with_response(
    port: u16,
    cert: &[u8],
    protocol: &str,
    token: &str,
) -> TestResult<(ClientWs, WsResponse)> {
    let tls = connect_tls(port, cert, "127.0.0.1").await?;
    let mut request = format!("wss://{}/ws", address(port)).into_client_request()?;
    request
        .headers_mut()
        .insert("origin", format!("https://{}", address(port)).parse()?);
    request
        .headers_mut()
        .insert("sec-fetch-site", "same-origin".parse()?);
    request.headers_mut().insert(
        "sec-websocket-protocol",
        format!("{protocol}, {WS_TOKEN_PREFIX}{token}").parse()?,
    );
    Ok(tokio::time::timeout(
        Duration::from_secs(2),
        tokio_tungstenite::client_async(request, tls),
    )
    .await??)
}

async fn rejected_ws_handshake(
    port: u16,
    cert: &[u8],
    protocols: Option<&str>,
) -> TestResult<HttpReply> {
    let host = address(port);
    let mut headers = vec![
        format!("Host: {host}"),
        format!("Origin: https://{host}"),
        "Sec-Fetch-Site: same-origin".to_owned(),
        "Connection: Upgrade".to_owned(),
        "Upgrade: websocket".to_owned(),
        "Sec-WebSocket-Version: 13".to_owned(),
        format!("Sec-WebSocket-Key: {WS_SAMPLE_KEY}"),
    ];
    if let Some(protocols) = protocols {
        headers.push(format!("Sec-WebSocket-Protocol: {protocols}"));
    }
    let mut stream = connect(port, Some(cert)).await?;
    let mut request = b"GET /ws HTTP/1.1\r\n".to_vec();
    for header in headers {
        request.extend_from_slice(header.as_bytes());
        request.extend_from_slice(b"\r\n");
    }
    request.extend_from_slice(b"\r\n");
    stream.write_all(&request).await?;
    tokio::time::timeout(Duration::from_secs(2), read_http_reply(&mut stream, true)).await?
}

fn assert_error_body(
    reply: &HttpReply,
    status: u16,
    code: &str,
    allowed_extra: &[&str],
    secrets: &[&str],
    temporary_root: &str,
) -> TestResult {
    assert_eq!(reply.status, status);
    let value: Value = serde_json::from_str(&reply.body)?;
    let object = value
        .as_object()
        .ok_or_else(|| io::Error::other("error response body is not an object"))?;
    assert_eq!(object.get("error_code").and_then(Value::as_str), Some(code));
    assert!(object.contains_key("message"));
    for key in object.keys() {
        assert!(
            key == "error_code" || key == "message" || allowed_extra.contains(&key.as_str()),
            "unexpected error response field: {key}"
        );
    }
    for secret in secrets {
        assert!(
            !reply.body.contains(secret),
            "error response echoed a secret"
        );
    }
    for key in allowed_extra {
        if let Some(value) = object.get(*key) {
            let decimal_string = value.as_str().is_some_and(|text| {
                !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
            });
            assert!(
                value.is_number() || decimal_string,
                "extra field {key} must be numeric"
            );
        }
    }
    assert!(!reply.body.contains("detail"));
    if !temporary_root.is_empty() {
        assert!(!reply.body.contains(temporary_root));
    }
    assert!(!reply.body.contains("panicked"));
    assert!(!reply.body.contains("RUST_BACKTRACE"));
    Ok(())
}

async fn expect_close(socket: &mut ClientWs, code: u16) -> TestResult {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
    loop {
        let message = tokio::time::timeout_at(deadline, socket.next())
            .await?
            .ok_or_else(|| io::Error::other("WebSocket ended without a close frame"))??;
        match message {
            Message::Close(Some(frame)) => {
                assert_eq!(u16::from(frame.code), code);
                return Ok(());
            }
            Message::Close(None) => {
                return Err(io::Error::other("WebSocket close frame had no code").into());
            }
            // Upload progress/completion is a legitimate queued event. Keep reading until the
            // generation change's close frame arrives within the same bounded deadline.
            Message::Text(_) | Message::Ping(_) | Message::Pong(_) => {}
            Message::Binary(_) | Message::Frame(_) => {
                return Err(io::Error::other("WebSocket sent unexpected binary data").into());
            }
        }
    }
}

/// W13：握手响应只回选 `gridyard-portal.v1`，不得回显令牌子协议。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_limits_handshake_selects_only_the_server_protocol() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let info = portal.handle().info().await?;
        let pin = portal.handle().current_pin().await?;
        let (_, token) = authorize(info.port, &cert, &pin, None).await?;
        let (mut socket, response) =
            connect_ws_with_response(info.port, &cert, WS_PROTOCOL, &token).await?;
        let selected = response
            .headers()
            .get("sec-websocket-protocol")
            .ok_or_else(|| io::Error::other("WebSocket response omitted selected protocol"))?
            .to_str()?;
        assert_eq!(selected, WS_PROTOCOL);
        assert!(!selected.contains(&token));
        assert_eq!(next_ws_json(&mut socket).await?["verified"], false);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W13/W14：缺协议、只有令牌、两个令牌和夹带未知协议都在握手阶段返回 403，
/// 且错误体只含规范码、文案和允许的数字字段。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_limits_rejects_missing_or_malformed_subprotocols() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let temporary_root = lab
            .app_dir()
            .parent()
            .ok_or_else(|| io::Error::other("temporary root missing"))?
            .to_string_lossy()
            .into_owned();
        let port = portal.handle().info().await?.port;
        let pin = portal.handle().current_pin().await?;
        let (_, token_a) = authorize(port, &cert, &pin, None).await?;
        let token_b = format!("{WS_TOKEN_PREFIX}{}", "b".repeat(64));
        let two_tokens = format!("{WS_PROTOCOL}, {token_a}, {token_b}");
        let unknown_protocol = format!("{WS_PROTOCOL}, {token_a}, unknown.v9");
        for protocols in [
            None,
            Some(token_a.as_str()),
            Some(two_tokens.as_str()),
            Some(unknown_protocol.as_str()),
        ] {
            let reply = rejected_ws_handshake(port, &cert, protocols).await?;
            assert_error_body(
                &reply,
                403,
                ERROR_CODE_FORBIDDEN,
                &[],
                &[&token_a, &token_b],
                &temporary_root,
            )?;
        }
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W13：4097 B 文本帧在 1 s 内以 1008 关闭，二进制帧以 1003 关闭。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_limits_close_oversized_text_and_binary_frames() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let port = portal.handle().info().await?.port;
        let pin = portal.handle().current_pin().await?;
        let (_, token) = authorize(port, &cert, &pin, None).await?;

        let (mut text_socket, _) =
            connect_ws_with_response(port, &cert, WS_PROTOCOL, &token).await?;
        let _ = next_ws_json(&mut text_socket).await?;
        let text_started = Instant::now();
        text_socket
            .send(Message::Text("x".repeat(4097).into()))
            .await?;
        expect_close(&mut text_socket, 1008).await?;
        assert!(text_started.elapsed() <= Duration::from_secs(1));

        let (mut binary_socket, _) =
            connect_ws_with_response(port, &cert, WS_PROTOCOL, &token).await?;
        let _ = next_ws_json(&mut binary_socket).await?;
        let binary_started = Instant::now();
        binary_socket
            .send(Message::Binary(vec![0_u8; 1].into()))
            .await?;
        expect_close(&mut binary_socket, 1003).await?;
        assert!(binary_started.elapsed() <= Duration::from_secs(1));
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W14：完整门户流程的日志与错误响应均脱敏，且只在本测试二进制内安装一个 Subscriber。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_limits_full_flow_redacts_logs_and_error_responses() -> TestResult {
    let logs = install_log_capture()?;
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let temporary_root = lab
        .app_dir()
        .parent()
        .ok_or_else(|| io::Error::other("temporary root missing"))?
        .to_string_lossy()
        .into_owned();
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let handle = portal.handle();
        let info = handle.info().await?;
        let port = info.port;

        let unverified_pin = handle.current_pin().await?;
        let (_, unverified_token) = authorize(port, &cert, &unverified_pin, None).await?;
        let verified_pin = handle.current_pin().await?;
        let (_, verified_token) = authorize(
            port,
            &cert,
            &verified_pin,
            Some((&info.fingerprint_hex[..16], &info.fingerprint_hex[48..])),
        )
        .await?;

        let protocol_value = format!("{WS_PROTOCOL}, {WS_TOKEN_PREFIX}{verified_token}");
        let (mut socket, response) =
            connect_ws_with_response(port, &cert, WS_PROTOCOL, &verified_token).await?;
        let selected = response
            .headers()
            .get("sec-websocket-protocol")
            .ok_or_else(|| io::Error::other("selected protocol missing"))?
            .to_str()?;
        assert_eq!(selected, WS_PROTOCOL);
        assert_eq!(next_ws_json(&mut socket).await?["verified"], true);

        let content = b"small portal upload";
        let upload = upload_small(port, &cert, &verified_token, "ws-small.txt", content).await?;
        assert_eq!(upload.status, 200);
        let upload_body: Value = serde_json::from_str(&upload.body)?;
        assert_eq!(upload_body["bytes"], content.len().to_string());
        assert_eq!(upload_body["file"], "ws-small.txt");

        // Drain queued upload events deterministically before revoking so the WS task is idle.
        let mut saw_completed = false;
        for _ in 0..8 {
            let ev = next_ws_json(&mut socket).await?;
            if ev["type"] == "upload_completed" {
                saw_completed = true;
                break;
            }
        }
        assert!(saw_completed, "expected upload_completed WS event");

        let revoked = handle.revoke_all_sessions().await?;
        assert_eq!(revoked, 2);
        expect_close(&mut socket, 1008).await?;
        let authorized = post_authorized(port, &cert, &verified_token).await?;
        assert_error_body(
            &authorized,
            401,
            ERROR_CODE_SESSION_EXPIRED,
            &[],
            &[&verified_token],
            &temporary_root,
        )?;

        let lock_pin = handle.current_pin().await?;
        let wrong_pin = if lock_pin == "000000" {
            "000001"
        } else {
            "000000"
        };
        for expected in [401_u16, 401, 401, 401, 423] {
            let reply = post_pin(port, &cert, &json!({ "pin": wrong_pin }).to_string()).await?;
            let (code, allowed) = if expected == 423 {
                (
                    ERROR_CODE_PIN_LOCKED,
                    ["locked_until_ms", "retry_after_seconds"].as_slice(),
                )
            } else {
                (ERROR_CODE_PIN_WRONG, ["remaining_attempts"].as_slice())
            };
            assert_error_body(
                &reply,
                expected,
                code,
                allowed,
                &[
                    &unverified_pin,
                    &verified_pin,
                    &lock_pin,
                    wrong_pin,
                    &unverified_token,
                    &verified_token,
                ],
                &temporary_root,
            )?;
        }
        assert!(handle.revoke_all_sessions().await? <= 1);

        let revoked = rejected_ws_handshake(port, &cert, Some(&protocol_value)).await?;
        assert_error_body(
            &revoked,
            401,
            ERROR_CODE_SESSION_EXPIRED,
            &[],
            &[&verified_token, &protocol_value],
            &temporary_root,
        )?;

        let lines = captured_lines(&logs);
        assert!(
            !lines.is_empty(),
            "the full portal flow emitted no tracing events"
        );
        let forbidden_strings = [
            unverified_pin,
            verified_pin,
            lock_pin,
            wrong_pin.to_owned(),
            unverified_token,
            verified_token,
            protocol_value,
            temporary_root.clone(),
        ];
        for line in &lines {
            for secret in &forbidden_strings {
                assert!(
                    !line.contains(secret),
                    "captured log line contained a secret"
                );
            }
            assert!(!line.contains("panicked"));
            assert!(!line.contains("RUST_BACKTRACE"));
            assert!(!line.contains("backtrace"));
            assert!(!line.contains("detail"));
        }
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 规格 `04` §1.3：令牌闲置过期后，携带合法 WS 子协议的再次握手返回 `401 PortalSessionExpired`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ws_handshake_returns_401_for_expired_session() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let temporary_root = lab
        .app_dir()
        .parent()
        .ok_or_else(|| io::Error::other("temporary root missing"))?
        .to_string_lossy()
        .into_owned();
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let port = portal.handle().info().await?.port;
        let pin = portal.handle().current_pin().await?;
        let (_, token) = authorize(port, &cert, &pin, None).await?;
        portal.test_control().advance_clock_ms(900_001);

        let protocol_value = format!("{WS_PROTOCOL}, {WS_TOKEN_PREFIX}{token}");
        let expired = rejected_ws_handshake(port, &cert, Some(&protocol_value)).await?;
        assert_error_body(
            &expired,
            401,
            ERROR_CODE_SESSION_EXPIRED,
            &[],
            &[&token, &protocol_value],
            &temporary_root,
        )?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

async fn post_authorized(port: u16, cert: &[u8], token: &str) -> TestResult<HttpReply> {
    let host = address(port);
    let headers = vec![
        format!("Host: {host}"),
        format!("Origin: https://{host}"),
        "Sec-Fetch-Site: same-origin".to_owned(),
        "Connection: close".to_owned(),
        format!("Authorization: Bearer {token}"),
    ];
    raw_request(
        port,
        Some(cert),
        &RawRequest {
            request_line: "GET /authorized HTTP/1.1",
            header_lines: &headers,
            body: &[],
        },
    )
    .await
}
