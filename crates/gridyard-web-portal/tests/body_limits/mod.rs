// SPDX-License-Identifier: MIT OR Apache-2.0
//! 请求头与请求体边界的真实套接字集成测试（规格 `04` §1.4 / §1.6；Oracle #9 W8 / W9）。
//!
//! 使用真实 TLS / 明文 TCP 连接和手写 HTTP/1.1 字节验证边界。有效 `Transfer-Encoding: chunked`
//! 请求由 hyper 解析后交给应用边界；hyper 自己无法解析的非 chunked / 非 HTTP/1.1 `TE` 则单独记录。

use std::io;
use std::time::{Duration, Instant};

use gridyard_web_portal::Portal;
use gridyard_web_portal::config::{
    COMPAT_CONFIRMATION_STRING, UPLOAD_FILE_NAME_HEADER, WS_SUBPROTOCOL,
    WS_TOKEN_SUBPROTOCOL_PREFIX,
};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use crate::common::{
    HttpReply, Lab, RawRequest, TestResult, address, connect, raw_request, read_http_reply,
    record_metric,
};

const TE_CODE: &str = "BadRequestTeHeader";
const SIZE_CODE: &str = "BodyTooLarge413";
const TIMEOUT_CODE: &str = "BodyTimeout408";
const WS_SAMPLE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

/// 把请求行、原始请求头与线上请求体拼成 HTTP/1.1 字节；不自动补任何头。
fn wire_request(method: &str, path: &str, headers: &[String], body: &[u8]) -> Vec<u8> {
    let mut bytes = format!("{method} {path} HTTP/1.1\r\n").into_bytes();
    for header in headers {
        bytes.extend_from_slice(header.as_bytes());
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(b"\r\n");
    bytes.extend_from_slice(body);
    bytes
}

/// 经真实 TLS / 明文套接字发送原始字节并读回一条响应。
async fn exchange(
    port: u16,
    cert: Option<&[u8]>,
    method: &str,
    path: &str,
    headers: &[String],
    body: &[u8],
    timeout: Duration,
) -> TestResult<HttpReply> {
    let bytes = wire_request(method, path, headers, body);
    tokio::time::timeout(timeout, async {
        let mut stream = connect(port, cert).await?;
        stream.write_all(&bytes).await?;
        read_http_reply(&mut stream, true).await
    })
    .await?
}

fn header_values<'a>(reply: &'a HttpReply, name: &str) -> Vec<&'a str> {
    reply
        .headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| key.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
        .collect()
}

/// 错误响应的状态、规范码、关闭连接标记與全局安全头。
fn expect_error(
    reply: &HttpReply,
    status: u16,
    code: &str,
    label: &str,
    connection_close: bool,
) -> TestResult {
    assert_eq!(reply.status, status, "{label}: unexpected HTTP status");
    let body: Value = serde_json::from_str(&reply.body).map_err(|error| {
        io::Error::other(format!("{label}: error response is not JSON ({error})"))
    })?;
    assert_eq!(body["error_code"], code, "{label}: unexpected error code");
    assert_eq!(
        header_values(reply, "cache-control"),
        ["no-store"],
        "{label}: response must contain exactly one no-store header"
    );
    assert_eq!(
        header_values(reply, "x-content-type-options"),
        ["nosniff"],
        "{label}: response must contain exactly one nosniff header"
    );
    if connection_close {
        assert_eq!(
            header_values(reply, "connection"),
            ["close"],
            "{label}: response must close the connection"
        );
    }
    Ok(())
}

fn origin_headers(port: u16, scheme: &str) -> Vec<String> {
    let host = address(port);
    vec![
        format!("Host: {host}"),
        format!("Origin: {scheme}://{host}"),
        "Sec-Fetch-Site: same-origin".to_owned(),
    ]
}

/// 用正确 PIN 取得一个有效 HTTPS Bearer。错误消息不含请求体、PIN 或令牌。
async fn authorize_https(portal: &Portal, lab: &Lab) -> TestResult<String> {
    let handle = portal.handle();
    let port = handle.info().await?.port;
    let pin = handle.current_pin().await?;
    let body = json!({ "pin": pin }).to_string();
    let mut headers = origin_headers(port, "https");
    headers.push("Content-Type: application/json".to_owned());
    let reply = raw_request(
        port,
        Some(&lab.certificate()?),
        &RawRequest {
            request_line: "POST /pin HTTP/1.1",
            header_lines: &headers,
            body: body.as_bytes(),
        },
    )
    .await?;
    assert_eq!(reply.status, 200, "initial valid PIN must authorize");
    let response: Value = serde_json::from_str(&reply.body)?;
    response["token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("authorized response has no token").into())
}

fn bearer(token: &str) -> String {
    format!("Authorization: Bearer {token}")
}

/// ① / Oracle W8：每条 HTTPS 路由（含仅 HTTPS 挂载的 `/compat`）都拒绝 `TE: chunked` 与 TE+CL；`/pin` 的有效凭据在此测试中不使用。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn transfer_encoding_is_refused_on_every_https_route() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        let token = authorize_https(&portal, &lab).await?;
        let pin_before = handle.current_pin().await?;
        let chunk_end = b"0\r\n\r\n";
        let mut routes: Vec<(&str, &str, Vec<String>)> = Vec::new();

        for path in ["/health", "/panel.js", "/"] {
            routes.push(("GET", path, vec![format!("Host: {}", address(port))]));
        }
        routes.push((
            "GET",
            "/authorized",
            vec![format!("Host: {}", address(port)), bearer(&token)],
        ));
        let mut upload = origin_headers(port, "https");
        upload.extend([
            bearer(&token),
            "Content-Type: application/octet-stream".to_owned(),
            format!("{UPLOAD_FILE_NAME_HEADER}: rejected.bin"),
        ]);
        routes.push(("POST", "/upload", upload));
        routes.push((
            "GET",
            "/ws",
            vec![
                format!("Host: {}", address(port)),
                format!("Origin: https://{}", address(port)),
                "Sec-Fetch-Site: same-origin".to_owned(),
                "Connection: Upgrade".to_owned(),
                "Upgrade: websocket".to_owned(),
                "Sec-WebSocket-Version: 13".to_owned(),
                format!("Sec-WebSocket-Key: {WS_SAMPLE_KEY}"),
                format!(
                    "Sec-WebSocket-Protocol: {WS_SUBPROTOCOL}, {WS_TOKEN_SUBPROTOCOL_PREFIX}{token}"
                ),
            ],
        ));
        let mut pin = origin_headers(port, "https");
        pin.push("Content-Type: application/json".to_owned());
        routes.push(("POST", "/pin", pin));
        let mut compat = origin_headers(port, "https");
        compat.extend([bearer(&token), "Content-Type: application/json".to_owned()]);
        routes.push(("POST", "/compat", compat));

        for (method, path, base) in routes {
            for with_content_length in [false, true] {
                let mut headers = base.clone();
                if with_content_length {
                    // CL 刻意先于 TE：复现 hyper 会剥离 Content-Length 的歧义请求形态。
                    headers.push("Content-Length: 6".to_owned());
                }
                headers.push("Transfer-Encoding: chunked".to_owned());
                let label = format!(
                    "{method} {path} TE{}",
                    if with_content_length { "+ CL" } else { "" }
                );
                let reply = exchange(
                    port,
                    Some(&cert),
                    method,
                    path,
                    &headers,
                    chunk_end,
                    Duration::from_secs(3),
                )
                .await?;
                expect_error(&reply, 400, TE_CODE, &label, true)?;
            }
        }
        assert!(
            handle.current_pin().await? == pin_before,
            "TE requests must not consume the current PIN"
        );
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W8 原始探测 `te_cl_get_health`：Content-Length 在 Transfer-Encoding 之前时也必须由应用拒收。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn te_cl_get_health() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        let headers = vec![
            format!("Host: {}", address(port)),
            "Content-Length: 6".to_owned(),
            "Transfer-Encoding: chunked".to_owned(),
        ];
        let reply = exchange(
            port,
            Some(&cert),
            "GET",
            "/health",
            &headers,
            b"0\r\n\r\n",
            Duration::from_secs(3),
        )
        .await?;
        expect_error(&reply, 400, TE_CODE, "te_cl_get_health", true)?;

        // 反向头顺序同样必须命中应用边界，而不是只依赖 hyper 的 CL 剥离副作用。
        let reversed = vec![
            format!("Host: {}", address(port)),
            "Transfer-Encoding: chunked".to_owned(),
            "Content-Length: 6".to_owned(),
        ];
        let reply = exchange(
            port,
            Some(&cert),
            "GET",
            "/health",
            &reversed,
            b"0\r\n\r\n",
            Duration::from_secs(3),
        )
        .await?;
        expect_error(
            &reply,
            400,
            TE_CODE,
            "te_cl_get_health (reversed headers)",
            true,
        )
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W8 / `te_cl_smuggle_pin`：只有一个裸 PIN 字节串而没有完整 chunk 时，边界仍必须立即拒收且不读体。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn te_cl_smuggle_pin() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        let pin = handle.current_pin().await?;
        let mut headers = origin_headers(port, "https");
        headers.extend([
            "Content-Type: application/json".to_owned(),
            "Content-Length: 6".to_owned(),
            "Transfer-Encoding: chunked".to_owned(),
        ]);
        let reply = exchange(
            port,
            Some(&cert),
            "POST",
            "/pin",
            &headers,
            pin.as_bytes(),
            Duration::from_secs(3),
        )
        .await?;
        expect_error(&reply, 400, TE_CODE, "te_cl_smuggle_pin", true)?;
        assert!(
            handle.current_pin().await? == pin,
            "smuggled PIN must remain usable"
        );
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// W8 / `te_cl_complete_chunk_pin`：完整 chunked 请求体携带当前正确 PIN 仍被拒收，随后普通请求可消费该 PIN。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn te_cl_complete_chunk_pin() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        let pin = handle.current_pin().await?;
        let mut headers = origin_headers(port, "https");
        headers.extend([
            "Content-Type: application/json".to_owned(),
            "Content-Length: 6".to_owned(),
            "Transfer-Encoding: chunked".to_owned(),
        ]);
        let chunked_pin = format!("6\r\n{pin}\r\n0\r\n\r\n");
        let reply = exchange(
            port,
            Some(&cert),
            "POST",
            "/pin",
            &headers,
            chunked_pin.as_bytes(),
            Duration::from_secs(3),
        )
        .await?;
        expect_error(&reply, 400, TE_CODE, "te_cl_complete_chunk_pin", true)?;
        assert!(
            handle.current_pin().await? == pin,
            "complete TE body must not consume PIN"
        );

        let body = json!({ "pin": pin }).to_string();
        let mut normal_headers = origin_headers(port, "https");
        normal_headers.push("Content-Type: application/json".to_owned());
        let accepted = raw_request(
            port,
            Some(&cert),
            &RawRequest {
                request_line: "POST /pin HTTP/1.1",
                header_lines: &normal_headers,
                body: body.as_bytes(),
            },
        )
        .await?;
        assert_eq!(
            accepted.status, 200,
            "the PIN rejected by TE must still authorize"
        );
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ② / W9：只发一字节的 16 字节 `/pin` 请求在生产 3 s 超时点返回 `408`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn slow_pin_body_times_out_at_three_seconds() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        let pin = handle.current_pin().await?;
        let mut headers = origin_headers(port, "https");
        headers.extend([
            "Content-Type: application/json".to_owned(),
            "Content-Length: 16".to_owned(),
        ]);
        let mut stream = connect(port, Some(&cert)).await?;
        let request_head = wire_request("POST", "/pin", &headers, b"");
        // 只写到头部结束，再单独写 1 字节；声明的剩余 15 字节永不发送。
        stream.write_all(&request_head).await?;
        let began = Instant::now();
        stream.write_all(b"{").await?;
        let reply =
            tokio::time::timeout(Duration::from_secs(6), read_http_reply(&mut stream, true))
                .await??;
        let elapsed = began.elapsed();
        expect_error(&reply, 408, TIMEOUT_CODE, "slow POST /pin body", true)?;
        assert!(
            elapsed >= Duration::from_millis(2_800),
            "the production 3 s body timeout must not be shortened"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "the stalled body should close shortly after its 3 s deadline"
        );
        assert!(
            handle.current_pin().await? == pin,
            "a timed-out body must not consume PIN"
        );
        let metric = json!({
            "platform": std::env::consts::OS,
            "declared_content_length_bytes": 16,
            "sent_body_bytes": 1,
            "elapsed_ms": elapsed.as_millis().to_string(),
            "configured_timeout_ms": 3000,
        });
        record_metric("step4-slow-body.json", &metric)?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ③ / W9：`Content-Length: 1025` 对 `/pin` 与持有效 Bearer / JSON 的 `/compat` 都在读体前立即 `413`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn oversized_pin_and_compat_bodies_are_rejected_before_reading() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        let token = authorize_https(&portal, &lab).await?;
        let pin = handle.current_pin().await?;

        let mut pin_headers = origin_headers(port, "https");
        pin_headers.extend([
            "Content-Type: application/json".to_owned(),
            "Content-Length: 1025".to_owned(),
        ]);
        let began = Instant::now();
        let reply = exchange(
            port,
            Some(&cert),
            "POST",
            "/pin",
            &pin_headers,
            b"",
            Duration::from_secs(2),
        )
        .await?;
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "oversized /pin precheck is immediate"
        );
        expect_error(&reply, 413, SIZE_CODE, "oversized POST /pin", true)?;
        assert!(
            handle.current_pin().await? == pin,
            "oversize precheck must not consume PIN"
        );

        let mut compat_headers = origin_headers(port, "https");
        compat_headers.extend([
            bearer(&token),
            "Content-Type: application/json".to_owned(),
            "Content-Length: 1025".to_owned(),
        ]);
        let began = Instant::now();
        let reply = exchange(
            port,
            Some(&cert),
            "POST",
            "/compat",
            &compat_headers,
            b"",
            Duration::from_secs(2),
        )
        .await?;
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "oversized /compat precheck is immediate after valid Bearer and media type"
        );
        expect_error(&reply, 413, SIZE_CODE, "oversized POST /compat", true)
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ④：兼容档明文端口的 `/compat` 未挂载，但全局边界仍先拒绝 TE（含 TE+CL）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn compat_port_refuses_transfer_encoding_on_compat_route() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let handle = portal.handle();
        let secure_token = authorize_https(&portal, &lab).await?;
        let compat = handle
            .enable_compat_http(COMPAT_CONFIRMATION_STRING)
            .await?;
        let port = compat
            .port
            .ok_or_else(|| io::Error::other("compat enabled without a listener port"))?;
        let pin = handle.compat_pin().await?;
        let body = json!({ "pin": pin }).to_string();
        let mut pin_headers = origin_headers(port, "http");
        pin_headers.push("Content-Type: application/json".to_owned());
        let pin_reply = raw_request(
            port,
            None,
            &RawRequest {
                request_line: "POST /pin HTTP/1.1",
                header_lines: &pin_headers,
                body: body.as_bytes(),
            },
        )
        .await?;
        assert_eq!(
            pin_reply.status, 200,
            "compat PIN authorizes a valid plaintext session"
        );
        let compat_reply: Value = serde_json::from_str(&pin_reply.body)?;
        let token = compat_reply["token"]
            .as_str()
            .ok_or_else(|| io::Error::other("compat PIN response has no token"))?;
        assert!(
            token != secure_token,
            "compat and HTTPS token domains are isolated"
        );
        let pin_after_compat_authorization = handle.compat_pin().await?;

        for with_content_length in [false, true] {
            let mut headers = origin_headers(port, "http");
            headers.extend([bearer(token), "Content-Type: application/json".to_owned()]);
            if with_content_length {
                headers.push("Content-Length: 6".to_owned());
            }
            headers.push("Transfer-Encoding: chunked".to_owned());
            let label = if with_content_length {
                "compat POST /compat TE + CL"
            } else {
                "compat POST /compat TE"
            };
            let reply = exchange(
                port,
                None,
                "POST",
                "/compat",
                &headers,
                b"0\r\n\r\n",
                Duration::from_secs(3),
            )
            .await?;
            expect_error(&reply, 400, TE_CODE, label, true)?;
        }
        assert!(
            handle.compat_pin().await? == pin_after_compat_authorization,
            "TE must not alter compat PIN"
        );
        assert!(handle.compat_status().await?.enabled);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}
