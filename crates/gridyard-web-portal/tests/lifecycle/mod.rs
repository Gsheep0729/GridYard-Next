// SPDX-License-Identifier: MIT OR Apache-2.0
//! 04 §1.3/§1.5/§1.7；Oracle W3–W5、W10–W13、#10：真实回环 HTTP/WS 与磁盘。

use std::fs;
use std::io;
use std::time::{Duration, Instant};

use futures::{SinkExt, StreamExt};
use gridyard_web_portal::{Portal, PortalEvent};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_tungstenite::tungstenite::Message;

#[cfg(unix)]
use crate::common::mode;
use crate::common::{HttpReply, Lab, TestResult, address, connect_tls, record_metric};
use crate::{connect_ws, next_ws_json};

async fn response(stream: &mut (impl AsyncRead + Unpin)) -> TestResult<HttpReply> {
    let mut bytes = Vec::new();
    while !bytes.ends_with(b"\r\n\r\n") {
        if bytes.len() >= 16384 {
            return Err(io::Error::other("oversized response headers").into());
        }
        bytes.push(stream.read_u8().await?);
    }
    let headers = String::from_utf8(bytes)?;
    let status: u16 = headers
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| io::Error::other("missing status"))?
        .parse()?;
    let length = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| value.trim().parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    if length > 65536 {
        return Err(io::Error::other("oversized test response body").into());
    }
    let mut bytes = vec![0; length];
    stream.read_exact(&mut bytes).await?;
    Ok(HttpReply {
        status,
        headers,
        body: String::from_utf8(bytes)?,
    })
}

fn head(
    port: u16,
    secure: bool,
    method: &str,
    path: &str,
    length: usize,
    token: Option<&str>,
    media: &str,
) -> String {
    let host = address(port);
    let scheme = if secure { "https" } else { "http" };
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: {scheme}://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nContent-Type: {media}\r\n{auth}Content-Length: {length}\r\n\r\n"
    )
}

async fn call(
    port: u16,
    cert: Option<&[u8]>,
    method: &str,
    path: &str,
    token: Option<&str>,
    media: &str,
    body: &str,
) -> TestResult<HttpReply> {
    let bytes = format!(
        "{}{body}",
        head(port, cert.is_some(), method, path, body.len(), token, media)
    );
    tokio::time::timeout(Duration::from_secs(3), async {
        match cert {
            Some(cert) => {
                let mut tls = connect_tls(port, cert, "127.0.0.1").await?;
                tls.write_all(bytes.as_bytes()).await?;
                response(&mut tls).await
            }
            None => {
                let mut tcp = TcpStream::connect(address(port)).await?;
                tcp.write_all(bytes.as_bytes()).await?;
                response(&mut tcp).await
            }
        }
    })
    .await?
}

async fn pin(port: u16, cert: Option<&[u8]>, value: &str) -> TestResult<HttpReply> {
    call(
        port,
        cert,
        "POST",
        "/pin",
        None,
        "application/json",
        &json!({"pin":value}).to_string(),
    )
    .await
}

async fn authorize(portal: &Portal, lab: &Lab) -> TestResult<String> {
    let reply = pin(
        portal.info().port,
        Some(&lab.certificate()?),
        &portal.handle().current_pin().await?,
    )
    .await?;
    assert_eq!(reply.status, 200);
    let value: Value = serde_json::from_str(&reply.body)?;
    let token = value["token"]
        .as_str()
        .ok_or_else(|| io::Error::other("pin reply has no token"))?
        .to_owned();
    assert_eq!(token.len(), 64);
    assert!(
        token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    Ok(token)
}

async fn check(portal: &Portal, lab: &Lab, token: &str) -> TestResult<u16> {
    Ok(call(
        portal.info().port,
        Some(&lab.certificate()?),
        "GET",
        "/authorized",
        Some(token),
        "application/json",
        "",
    )
    .await?
    .status)
}

fn parts(lab: &Lab) -> io::Result<Vec<std::path::PathBuf>> {
    Ok(fs::read_dir(lab.receive_dir())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(".part."))
        })
        .collect())
}

async fn wait_part(lab: &Lab, exists: bool) -> TestResult {
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            let paths = parts(lab)?;
            if if exists {
                paths
                    .iter()
                    .any(|path| fs::metadata(path).is_ok_and(|m| m.len() > 0))
            } else {
                paths.is_empty()
            } {
                return Ok::<(), io::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await??;
    Ok(())
}

async fn upload(portal: &Portal, lab: &Lab, token: &str) -> TestResult<TlsStream<TcpStream>> {
    let mut stream = connect_tls(portal.info().port, &lab.certificate()?, "127.0.0.1").await?;
    let request = head(
        portal.info().port,
        true,
        "POST",
        "/upload",
        65536,
        Some(token),
        "application/octet-stream",
    );
    let request = request.replacen(
        "Content-Length:",
        "X-GridYard-File-Name: lifecycle.bin\r\nContent-Length:",
        1,
    );
    stream.write_all(request.as_bytes()).await?;
    stream.write_all(&vec![0x5a; 4096]).await?;
    wait_part(lab, true).await?;
    Ok(stream)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn five_failures_lock_for_sixty_seconds_and_survive_restart() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let cert = lab.certificate()?;
    let original_pin = portal.handle().current_pin().await?;
    assert_eq!(original_pin.len(), 6);
    assert!(original_pin.bytes().all(|b| b.is_ascii_digit()));
    let token = authorize(&portal, &lab).await?;
    assert_ne!(portal.handle().current_pin().await?, original_pin);
    let current = portal.handle().current_pin().await?;
    let wrong = if current == "000000" {
        "000001"
    } else {
        "000000"
    };
    let began = portal.test_control().now_ms();
    for expected in [401, 401, 401, 401, 423] {
        assert_eq!(
            pin(portal.info().port, Some(&cert), wrong).await?.status,
            expected
        );
    }
    assert_eq!(check(&portal, &lab, &token).await?, 401);
    let stored: Value = serde_json::from_slice(&fs::read(lab.app_dir().join("secrets.json"))?)?;
    let until = stored["locked_until_ms"].as_u64().expect("lock time");
    assert!(until >= began + 60000);
    assert!(until <= portal.test_control().now_ms() + 60000);
    #[cfg(unix)]
    assert_eq!(mode(&lab.app_dir().join("secrets.json"))?, 0o600);
    let mut saw_lock = false;
    while let Ok(event) = portal.events().try_recv() {
        saw_lock |= matches!(event, PortalEvent::PinLocked { .. });
    }
    assert!(saw_lock);
    portal.shutdown().await?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let new_pin = portal.handle().current_pin().await?;
        assert_eq!(
            pin(portal.info().port, Some(&lab.certificate()?), &new_pin)
                .await?
                .status,
            423
        );
        assert_eq!(check(&portal, &lab, &token).await?, 401);
        portal.test_control().advance_clock_ms(59000);
        assert_eq!(
            pin(portal.info().port, Some(&lab.certificate()?), &new_pin)
                .await?
                .status,
            423
        );
        portal.test_control().advance_clock_ms(1001);
        assert_eq!(
            pin(portal.info().port, Some(&lab.certificate()?), &new_pin)
                .await?
                .status,
            200
        );
        let metric =
            json!({"failures":5,"lock_ms":60000,"restart_preserved":true,"clock":"test-util"});
        record_metric("step3-pin-lock.json", &metric)?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upload_is_idle_exempt_and_survives_absolute_expiry_but_new_requests_do_not() -> TestResult
{
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        let mut stream = upload(&portal, &lab, &token).await?;
        portal.test_control().advance_clock_ms(900001);
        assert_eq!(
            check(&portal, &lab, &token).await?,
            401,
            "in-flight upload must not refresh idle activity for new requests"
        );
        portal.test_control().advance_clock_ms(43200000);
        assert_eq!(
            check(&portal, &lab, &token).await?,
            401,
            "absolute deadline rejects new requests only"
        );
        stream.write_all(&vec![0x5a; 65536 - 4096]).await?;
        let reply = tokio::time::timeout(Duration::from_secs(2), response(&mut stream)).await??;
        assert_eq!(reply.status, 200);
        assert_eq!(
            fs::read(lab.receive_dir().join("lifecycle.bin"))?,
            vec![0x5a; 65536]
        );
        assert!(parts(&lab)?.is_empty());
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn absolute_expiry_rejects_new_requests_despite_recent_activity_without_aborting_upload()
-> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        // 每 14 min 发起一次认证请求，独立排除闲置超时：51 次活动抵达 11 h 54 min。
        for _ in 0..51 {
            portal.test_control().advance_clock_ms(840_000);
            assert_eq!(check(&portal, &lab, &token).await?, 204);
        }
        let mut stream = upload(&portal, &lab, &token).await?;
        portal.test_control().advance_clock_ms(360_001);
        assert_eq!(
            check(&portal, &lab, &token).await?,
            401,
            "12-hour absolute expiry applies even with recent authenticated activity"
        );
        stream.write_all(&vec![0x5a; 65536 - 4096]).await?;
        let reply = tokio::time::timeout(Duration::from_secs(2), response(&mut stream)).await??;
        assert_eq!(reply.status, 200);
        assert_eq!(
            fs::read(lab.receive_dir().join("lifecycle.bin"))?,
            vec![0x5a; 65536]
        );
        assert!(parts(&lab)?.is_empty());
        assert_eq!(check(&portal, &lab, &token).await?, 401);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn revocation_closes_websockets_and_cleans_a_stalled_upload() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        let cert = lab.certificate()?;
        let mut sockets = Vec::new();
        for _ in 0..3 {
            let mut ws = connect_ws(portal.info().port, &cert, &token).await?;
            next_ws_json(&mut ws).await?;
            sockets.push(ws);
        }
        let _stream = upload(&portal, &lab, &token).await?;
        let began = Instant::now();
        assert_eq!(portal.handle().revoke_all_sessions().await?, 1);
        for mut ws in sockets {
            let message = tokio::time::timeout(Duration::from_millis(100), ws.next()).await?;
            assert!(matches!(message, Some(Ok(Message::Close(_))) | None));
        }
        let closed = began.elapsed();
        assert!(closed <= Duration::from_millis(100));
        wait_part(&lab, false).await?;
        assert!(began.elapsed() <= Duration::from_millis(500));
        assert_eq!(check(&portal, &lab, &token).await?, 401);
        let metric = json!({
            "ws_count":3,
            "ws_closed_us":closed.as_micros().to_string(),
            "part_cleanup_us":began.elapsed().as_micros().to_string(),
        });
        record_metric("step3-revoke.json", &metric)?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pin_lock_invalidates_before_a_failed_persist_and_aborts_upload() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        let cert = lab.certificate()?;
        let mut ws = connect_ws(portal.info().port, &cert, &token).await?;
        next_ws_json(&mut ws).await?;
        let _stream = upload(&portal, &lab, &token).await?;
        let path = lab.app_dir().join("secrets.json");
        fs::remove_file(&path)?;
        fs::create_dir(&path)?; // 临时 app_data_dir 内模拟落盘失败，不触碰真实数据。
        let current = portal.handle().current_pin().await?;
        let wrong = if current == "000000" {
            "000001"
        } else {
            "000000"
        };
        let began = Instant::now();
        for expected in [401, 401, 401, 401, 423] {
            assert_eq!(
                pin(portal.info().port, Some(&cert), wrong).await?.status,
                expected
            );
        }
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(100), ws.next()).await?,
            Some(Ok(Message::Close(_))) | None
        ));
        wait_part(&lab, false).await?;
        assert!(began.elapsed() <= Duration::from_millis(500));
        assert_eq!(portal.test_control().metrics().await?.secure_sessions, 0);
        assert_eq!(
            call(
                portal.info().port,
                Some(&cert),
                "GET",
                "/authorized",
                Some(&token),
                "application/json",
                ""
            )
            .await?
            .status,
            401
        );
        fs::remove_dir(&path)?; // 恢复可写以便正常停机。
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

async fn compat(
    portal: &Portal,
    lab: &Lab,
    token: &str,
    body: &str,
    media: &str,
) -> TestResult<HttpReply> {
    call(
        portal.info().port,
        Some(&lab.certificate()?),
        "POST",
        "/compat",
        Some(token),
        media,
        body,
    )
    .await
}
const ENABLE: &str =
    r#"{"enabled":true,"acknowledgement":"I_ACKNOWLEDGE_NO_ENCRYPTION_AND_NO_SECURE_CONTEXT"}"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compat_is_explicit_isolated_expires_and_never_persists_enabled_state() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        assert!(!portal.handle().compat_status().await?.enabled);
        assert!(portal.handle().compat_pin().await.is_err());
        let cert = lab.certificate()?;
        let secure_token = authorize(&portal, &lab).await?;
        assert_eq!(
            call(
                portal.info().port,
                Some(&cert),
                "POST",
                "/compat",
                None,
                "application/json",
                ENABLE
            )
            .await?
            .status,
            403
        );
        assert_eq!(
            compat(&portal, &lab, &"0".repeat(64), ENABLE, "application/json")
                .await?
                .status,
            403
        );
        assert_eq!(
            compat(&portal, &lab, &secure_token, ENABLE, "text/plain")
                .await?
                .status,
            415
        );
        assert_eq!(
            compat(
                &portal,
                &lab,
                &secure_token,
                r#"{"enabled":true}"#,
                "application/json"
            )
            .await?
            .status,
            403
        );
        assert_eq!(
            compat(&portal, &lab, &secure_token, ENABLE, "application/json")
                .await?
                .status,
            200
        );
        let status = portal.handle().compat_status().await?;
        let port = status.port.expect("compat port");
        let https_pin = portal.handle().current_pin().await?;
        let http_pin = portal.handle().compat_pin().await?;
        assert_ne!(http_pin, https_pin);
        assert_eq!(pin(port, None, &https_pin).await?.status, 401);
        assert_eq!(
            pin(portal.info().port, Some(&cert), &http_pin)
                .await?
                .status,
            401
        );
        let reply = pin(port, None, &http_pin).await?;
        assert_eq!(reply.status, 200);
        let doc: Value = serde_json::from_str(&reply.body)?;
        let http_token = doc["token"].as_str().expect("HTTP token");
        assert_eq!(check(&portal, &lab, http_token).await?, 401);
        assert_eq!(
            call(
                port,
                None,
                "GET",
                "/authorized",
                Some(&secure_token),
                "application/json",
                ""
            )
            .await?
            .status,
            401
        );
        assert_eq!(
            call(
                port,
                None,
                "POST",
                "/compat",
                Some(http_token),
                "application/json",
                ENABLE
            )
            .await?
            .status,
            404
        );
        portal.test_control().advance_clock_ms(599000);
        assert!(portal.handle().compat_status().await?.enabled);
        portal.test_control().advance_clock_ms(1001);
        let began = Instant::now();
        // 持续有控制命令到达也不得饿死兼容档的绝对到期。
        tokio::time::timeout(Duration::from_secs(2), async {
            while portal.handle().compat_status().await?.enabled {
                tokio::task::yield_now().await;
            }
            Ok::<(), gridyard_web_portal::PortalError>(())
        })
        .await??;
        assert!(TcpStream::connect(address(port)).await.is_err());
        assert!(portal.handle().compat_pin().await.is_err());
        let text = fs::read_to_string(lab.app_dir().join("secrets.json"))?;
        for forbidden in ["compat", "token", "\"pin\""] {
            assert!(!text.contains(forbidden));
        }
        assert_eq!(
            compat(&portal, &lab, &secure_token, ENABLE, "application/json")
                .await?
                .status,
            200
        );
        let metric = json!({
            "max_ms":600000,
            "close_us":began.elapsed().as_micros().to_string(),
            "clock":"test-util",
        });
        record_metric("step3-compat-expiry.json", &metric)?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    let again = lab.start().await?;
    assert!(!again.handle().compat_status().await?.enabled);
    again.shutdown().await?;
    Ok(())
}

/// 时限仅应用层帧刷新；协议 ping/pong 不续命；12 h 即使有活动也拒绝。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn authenticated_activity_slides_idle_but_ping_pong_does_not_and_absolute_is_fixed()
-> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        let cert = lab.certificate()?;
        for _ in 0..2 {
            portal.test_control().advance_clock_ms(840000);
            assert_eq!(check(&portal, &lab, &token).await?, 204);
        }
        let mut ws = connect_ws(portal.info().port, &cert, &token).await?;
        next_ws_json(&mut ws).await?;
        portal.test_control().advance_clock_ms(840000);
        ws.send(Message::Ping(vec![1, 2, 3].into())).await?;
        assert!(matches!(
            tokio::time::timeout(Duration::from_secs(1), ws.next()).await?,
            Some(Ok(Message::Pong(_)))
        ));
        portal.test_control().advance_clock_ms(60001);
        assert_eq!(check(&portal, &lab, &token).await?, 401);
        let another = authorize(&portal, &lab).await?;
        for _ in 0..51 {
            portal.test_control().advance_clock_ms(840000);
            assert_eq!(check(&portal, &lab, &another).await?, 204);
        }
        portal.test_control().advance_clock_ms(360001);
        assert_eq!(check(&portal, &lab, &another).await?, 401);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn disabling_compat_with_an_active_upload_and_ws_is_prompt_and_does_not_block_https()
-> TestResult {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let secure_token = authorize(&portal, &lab).await?;
        assert_eq!(
            compat(&portal, &lab, &secure_token, ENABLE, "application/json")
                .await?
                .status,
            200
        );
        let port = portal
            .handle()
            .compat_status()
            .await?
            .port
            .expect("HTTP port");
        let reply = pin(port, None, &portal.handle().compat_pin().await?).await?;
        let doc: Value = serde_json::from_str(&reply.body)?;
        let http_token = doc["token"].as_str().expect("HTTP token");
        let mut request = format!("ws://{}/ws", address(port)).into_client_request()?;
        request
            .headers_mut()
            .insert("origin", format!("http://{}", address(port)).parse()?);
        request
            .headers_mut()
            .insert("sec-fetch-site", "same-origin".parse()?);
        request.headers_mut().insert(
            "sec-websocket-protocol",
            format!(
                "gridyard-portal.v1, {}{http_token}",
                gridyard_web_portal::config::WS_TOKEN_SUBPROTOCOL_PREFIX
            )
            .parse()?,
        );
        let (mut ws, _) =
            tokio_tungstenite::client_async(request, TcpStream::connect(address(port)).await?)
                .await?;
        assert!(matches!(ws.next().await, Some(Ok(Message::Text(_)))));
        let mut stream = TcpStream::connect(address(port)).await?;
        let header = head(
            port,
            false,
            "POST",
            "/upload",
            65536,
            Some(http_token),
            "application/octet-stream",
        )
        .replacen(
            "Content-Length:",
            "X-GridYard-File-Name: compat.bin\r\nContent-Length:",
            1,
        );
        stream.write_all(header.as_bytes()).await?;
        stream.write_all(&[0x33; 4096]).await?;
        wait_part(&lab, true).await?;
        let began = Instant::now();
        portal.handle().disable_compat_http().await?;
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(matches!(
            tokio::time::timeout(Duration::from_millis(100), ws.next()).await?,
            Some(Ok(Message::Close(_))) | None
        ));
        wait_part(&lab, false).await?;
        assert!(began.elapsed() < Duration::from_millis(500));
        assert!(TcpStream::connect(address(port)).await.is_err());
        assert_eq!(check(&portal, &lab, &secure_token).await?, 204);
        assert!(portal.handle().compat_pin().await.is_err());
        assert_eq!(
            compat(&portal, &lab, &secure_token, ENABLE, "application/json")
                .await?
                .status,
            200
        );
        let new_port = portal
            .handle()
            .compat_status()
            .await?
            .port
            .expect("new HTTP port");
        assert_eq!(
            call(
                new_port,
                None,
                "GET",
                "/authorized",
                Some(http_token),
                "application/json",
                ""
            )
            .await?
            .status,
            401
        );
        let metric =
            json!({"closed_with_ws_and_upload_us":began.elapsed().as_micros().to_string()});
        record_metric("step3-compat-active-close.json", &metric)?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_and_last_handle_drop_explicitly_drain_actor_and_network_tasks() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let token = authorize(&portal, &lab).await?;
    let mut ws = connect_ws(portal.info().port, &lab.certificate()?, &token).await?;
    next_ws_json(&mut ws).await?;
    let _upload = upload(&portal, &lab, &token).await?;
    let control = portal.test_control().clone();
    assert!(control.tracked_tasks() >= 3);
    let port = portal.info().port;
    let began = Instant::now();
    portal.shutdown().await?;
    let shutdown_us = began.elapsed().as_micros().to_string();
    assert!(began.elapsed() <= Duration::from_secs(2));
    assert_eq!(control.tracked_tasks(), 0);
    assert!(parts(&lab)?.is_empty());
    assert!(TcpStream::connect(address(port)).await.is_err());
    let again = lab.start().await?;
    let control = again.test_control().clone();
    let port = again.info().port;
    drop(again);
    tokio::time::timeout(Duration::from_secs(2), control.wait_stopped()).await?;
    assert_eq!(control.tracked_tasks(), 0);
    assert!(TcpStream::connect(address(port)).await.is_err());
    let metric = json!({"shutdown_us":shutdown_us,"orphan_tasks":0});
    record_metric("step3-shutdown.json", &metric)?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_wrong_pins_are_serialized_and_prior_failures_survive_restart() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let current = portal.handle().current_pin().await?;
    let wrong = if current == "000000" {
        "000001"
    } else {
        "000000"
    };
    for _ in 0..4 {
        assert_eq!(
            pin(portal.info().port, Some(&cert), wrong).await?.status,
            401
        );
    }
    portal.shutdown().await?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let current = portal.handle().current_pin().await?;
        let wrong = if current == "000000" {
            "000001"
        } else {
            "000000"
        };
        let outcomes = futures::future::join_all(
            (0..6).map(|_| pin(portal.info().port, Some(cert.as_slice()), wrong)),
        )
        .await;
        for outcome in outcomes {
            assert_eq!(outcome?.status, 423);
        }
        assert_eq!(portal.test_control().metrics().await?.failed_attempts, 5);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn completion_idle_time_is_per_session_even_after_a_different_session_uploads() -> TestResult
{
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        let mut first = upload(&portal, &lab, &token).await?;
        portal.test_control().advance_clock_ms(900001);
        first.write_all(&vec![0x5a; 65536 - 4096]).await?;
        assert_eq!(response(&mut first).await?.status, 200);
        let other = authorize(&portal, &lab).await?;
        let second = upload(&portal, &lab, &other).await?;
        assert_eq!(
            check(&portal, &lab, &token).await?,
            204,
            "each session keeps its own upload completion activity"
        );
        drop(second);
        wait_part(&lab, false).await?;
        portal.test_control().advance_clock_ms(900001);
        assert_eq!(check(&portal, &lab, &token).await?, 401);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_cancels_slow_pin_request_bodies_before_the_network_deadline() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let mut client = connect_tls(portal.info().port, &lab.certificate()?, "127.0.0.1").await?;
    client
        .write_all(
            head(
                portal.info().port,
                true,
                "POST",
                "/pin",
                16,
                None,
                "application/json",
            )
            .as_bytes(),
        )
        .await?;
    client.write_all(b"{").await?;
    tokio::time::sleep(Duration::from_millis(10)).await;
    let began = Instant::now();
    portal.shutdown().await?;
    assert!(began.elapsed() < Duration::from_secs(2));
    assert_eq!(portal.test_control().tracked_tasks(), 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn locking_http_pin_does_not_close_or_relabel_https_sessions() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let token = authorize(&portal, &lab).await?;
        assert_eq!(
            compat(&portal, &lab, &token, ENABLE, "application/json")
                .await?
                .status,
            200
        );
        let http_port = portal
            .handle()
            .compat_status()
            .await?
            .port
            .expect("HTTP port");
        let mut ws = connect_ws(portal.info().port, &lab.certificate()?, &token).await?;
        next_ws_json(&mut ws).await?;
        let http_pin = portal.handle().compat_pin().await?;
        let wrong = if http_pin == "000000" {
            "000001"
        } else {
            "000000"
        };
        for expected in [401, 401, 401, 401, 423] {
            assert_eq!(pin(http_port, None, wrong).await?.status, expected);
        }
        assert_eq!(check(&portal, &lab, &token).await?, 204);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), ws.next())
                .await
                .is_err(),
            "HTTP PIN lock events must not leak into HTTPS sessions"
        );
        ws.close(None).await?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}
