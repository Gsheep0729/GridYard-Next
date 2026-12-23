// SPDX-License-Identifier: MIT OR Apache-2.0
//! 句柄控制面集成测试：任务卡 W2-WebPortal「桌面锁事件回调 + 一键换 PIN/端口」（规格 04 §1.3、§1.5）。
//!
//! 经公共 `PortalHandle` 驱动真实门户 Actor 与回环 `HTTPS` / 明文监听：
//! `PortalHandle::rotate_pin`、`PortalHandle::change_port`、`PortalHandle::enable_compat_http`
//! 的回执、对真实路由的后果与桌面事件；另钉住桌面事件矩阵及其脱敏性（事件 `Debug` 文本不含 `PIN` 或令牌）。

use std::fs;
use std::io;
use std::time::Duration;

use gridyard_proto::ErrorCode;
use gridyard_web_portal::config::{
    COMPAT_CONFIRMATION_STRING, COMPAT_HTTP_MAX_MS, MAX_LISTEN_PORT, MIN_LISTEN_PORT,
    PIN_LOCK_DURATION_MS,
};
use gridyard_web_portal::{CompatStatus, Portal, PortalEvent, PortalInfo};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::common::{HttpReply, Lab, TestResult, address, connect_tls};

/// 一条测试请求。`port` 是 `TCP` 连接端口（恒为回环地址）；`host` 是 `Host` 头，换端口用例显式改成过期值。
struct Req<'a> {
    port: u16,
    method: &'a str,
    path: &'a str,
    host: String,
    /// `None` = 不带 `Origin`（浏览器对同源 `GET` 不发 `Origin`）。
    origin: Option<String>,
    token: Option<&'a str>,
    media: &'a str,
    extra: &'a [(&'a str, &'a str)],
    body: &'a [u8],
}

impl<'a> Req<'a> {
    /// 连接 `port` 并以其回环地址为 `Host` 的请求；其余取常见默认值。
    fn at(port: u16, method: &'a str, path: &'a str) -> Self {
        Self {
            port,
            method,
            path,
            host: address(port).to_string(),
            origin: None,
            token: None,
            media: "application/json",
            extra: &[],
            body: &[],
        }
    }
}

/// 组装请求头：恒带 `Sec-Fetch-Site: same-origin` 与 `Connection: close`。
fn head(req: &Req<'_>) -> String {
    let mut lines = vec![
        format!("{} {} HTTP/1.1", req.method, req.path),
        format!("Host: {}", req.host),
        "Sec-Fetch-Site: same-origin".to_owned(),
        "Connection: close".to_owned(),
    ];
    if let Some(origin) = &req.origin {
        lines.push(format!("Origin: {origin}"));
    }
    if let Some(token) = req.token {
        lines.push(format!("Authorization: Bearer {token}"));
    }
    lines.push(format!("Content-Type: {}", req.media));
    for (name, value) in req.extra {
        lines.push(format!("{name}: {value}"));
    }
    lines.push(format!("Content-Length: {}", req.body.len()));
    format!("{}\r\n\r\n", lines.join("\r\n"))
}

async fn read_reply(stream: &mut (impl AsyncRead + Unpin)) -> TestResult<HttpReply> {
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
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await?;
    Ok(HttpReply {
        status,
        headers,
        body: String::from_utf8(body)?,
    })
}

/// 发送请求并读回一条响应；`cert` 为 `None` 时走明文 `TCP`。
async fn send(req: &Req<'_>, cert: Option<&[u8]>) -> TestResult<HttpReply> {
    let mut bytes = head(req).into_bytes();
    bytes.extend_from_slice(req.body);
    tokio::time::timeout(Duration::from_secs(3), async {
        match cert {
            Some(cert) => {
                let mut tls = connect_tls(req.port, cert, "127.0.0.1").await?;
                tls.write_all(&bytes).await?;
                read_reply(&mut tls).await
            }
            None => {
                let mut tcp = TcpStream::connect(address(req.port)).await?;
                tcp.write_all(&bytes).await?;
                read_reply(&mut tcp).await
            }
        }
    })
    .await?
}

/// `127.0.0.1:port`，即浏览器访问该端口时发送的 `Host`。
fn host_of(port: u16) -> String {
    address(port).to_string()
}

/// 浏览器地址栏导航的 `GET /health`（不带 `Origin`）；`host` 是显式给定的 `Host` 头。
async fn health(port: u16, cert: &[u8], host: &str) -> TestResult<HttpReply> {
    send(
        &Req {
            host: host.to_owned(),
            ..Req::at(port, "GET", "/health")
        },
        Some(cert),
    )
    .await
}

/// `GET /health`，`Origin` 恒为当前监听端口的合法值：于是响应只取决于 `Host` 是否在白名单内。
async fn health_by_host(port: u16, cert: &[u8], host: &str) -> TestResult<HttpReply> {
    send(
        &Req {
            host: host.to_owned(),
            origin: Some(format!("https://{}", address(port))),
            ..Req::at(port, "GET", "/health")
        },
        Some(cert),
    )
    .await
}

async fn authorized(port: u16, cert: &[u8], token: &str) -> TestResult<u16> {
    Ok(send(
        &Req {
            token: Some(token),
            ..Req::at(port, "GET", "/authorized")
        },
        Some(cert),
    )
    .await?
    .status)
}

/// `POST /pin`；`cert` 为 `None` 时走明文（兼容档）。
async fn post_pin(port: u16, cert: Option<&[u8]>, body: &str) -> TestResult<HttpReply> {
    let scheme = if cert.is_some() { "https" } else { "http" };
    send(
        &Req {
            origin: Some(format!("{scheme}://{}", address(port))),
            body: body.as_bytes(),
            ..Req::at(port, "POST", "/pin")
        },
        cert,
    )
    .await
}

async fn upload(
    port: u16,
    cert: &[u8],
    token: &str,
    name: &str,
    content: &[u8],
) -> TestResult<HttpReply> {
    send(
        &Req {
            origin: Some(format!("https://{}", address(port))),
            token: Some(token),
            media: "application/octet-stream",
            extra: &[("X-GridYard-File-Name", name)],
            body: content,
            ..Req::at(port, "POST", "/upload")
        },
        Some(cert),
    )
    .await
}

/// 经 `POST /pin` 建立一个会话；`verified` 决定是否携带与本证书一致的分级指纹。回执（用掉的 `PIN`，令牌）。
async fn authorize(portal: &Portal, lab: &Lab, verified: bool) -> TestResult<(String, String)> {
    let handle = portal.handle();
    let info = handle.info().await?;
    let pin = handle.current_pin().await?;
    let fields = if verified {
        json!({
            "pin": pin,
            "fingerprint_first16": &info.fingerprint_hex[..16],
            "fingerprint_last16": &info.fingerprint_hex[48..],
        })
    } else {
        json!({ "pin": pin })
    };
    let reply = post_pin(info.port, Some(&lab.certificate()?), &fields.to_string()).await?;
    assert_eq!(reply.status, 200);
    let reply: Value = serde_json::from_str(&reply.body)?;
    assert_eq!(reply["verified"], verified);
    Ok((pin, token_of(&reply)?))
}

/// 与当前 `PIN` 不同的合法 `PIN`。
fn other_pin(current: &str) -> &'static str {
    if current == "000000" {
        "000001"
    } else {
        "000000"
    }
}

fn token_of(reply: &Value) -> TestResult<String> {
    let token = reply["token"]
        .as_str()
        .ok_or_else(|| io::Error::other("pin reply has no token"))?;
    if token.len() != 64
        || !token
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(io::Error::other("token is not 64 lower-case hex").into());
    }
    Ok(token.to_owned())
}

fn error_code(reply: &HttpReply) -> TestResult<String> {
    let body: Value = serde_json::from_str(&reply.body)?;
    Ok(body["error_code"]
        .as_str()
        .ok_or_else(|| io::Error::other("error_code missing"))?
        .to_owned())
}

/// 等待下一条桌面事件（外层 2 s 有界）。
async fn next_event(portal: &mut Portal) -> TestResult<PortalEvent> {
    Ok(tokio::time::timeout(Duration::from_secs(2), portal.events().recv()).await??)
}

/// 取走当前已排队的全部桌面事件。
fn drain_events(portal: &mut Portal) -> Vec<PortalEvent> {
    let mut events = Vec::new();
    while let Ok(event) = portal.events().try_recv() {
        events.push(event);
    }
    events
}

/// 事件 `Debug` 文本绝不含任何秘密；失败消息只报秘密的标签与事件变体名，不回显文本本身。
fn assert_no_secrets(events: &[PortalEvent], secrets: &[(&str, String)]) {
    for event in events {
        let text = format!("{event:?}");
        let variant = text.split([' ', '{']).next().unwrap_or_default();
        for (label, secret) in secrets {
            assert!(
                !text.contains(secret.as_str()),
                "Debug output of portal event {variant} contains the {label}"
            );
        }
    }
}

/// 取下一条桌面事件：先确认它不带任何秘密（这样随后的比对即使失败也不会回显秘密），再与 `expected` 比对。
async fn expect_event(
    portal: &mut Portal,
    expected: &PortalEvent,
    secrets: &[(&str, String)],
) -> TestResult<PortalEvent> {
    let event = next_event(portal).await?;
    assert_no_secrets(std::slice::from_ref(&event), secrets);
    assert_eq!(&event, expected);
    Ok(event)
}

/// 断言器自检：遇到 `Debug` 文本里带 `PIN` 的事件必须失败，否则事件矩阵测试里的脱敏断言是空的。
#[test]
fn the_secret_assertion_rejects_an_event_that_carries_a_pin() {
    let leaky = PortalEvent::Started {
        info: PortalInfo {
            urls: Vec::new(),
            fingerprint_hex: "ab123456cd".to_owned(),
            port: 8443,
            display_host: "desk.local".to_owned(),
        },
    };
    let secrets = [("PIN", "123456".to_owned())];
    assert_no_secrets(
        std::slice::from_ref(&leaky),
        &[("PIN", "654321".to_owned())],
    );
    let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_secrets(std::slice::from_ref(&leaky), &secrets);
    }));
    assert!(
        rejected.is_err(),
        "an event whose Debug output contains the PIN must fail the assertion"
    );
}

/// 任务卡 W2-WebPortal「一键换 PIN」：新 `PIN` ≠ 旧 `PIN`、旧 `PIN` 立即 `401`、已签发令牌仍 `204`、
/// 桌面收到 `ControlApplied`，且 `PIN` 与令牌不进入事件。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rotate_pin_invalidates_the_old_pin_keeps_sessions_and_reports_control_applied()
-> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let port = handle.info().await?.port;
        // 先用一个会话消费启动时的 PIN：此后的当前 PIN 尚未被消费，是「一键换 PIN」要作废的旧值。
        let (consumed_pin, token) = authorize(&portal, &lab, false).await?;
        let old_pin = handle.current_pin().await?;
        assert_ne!(old_pin, consumed_pin);
        drain_events(&mut portal);

        let new_pin = handle.rotate_pin().await?;
        assert_eq!(new_pin.len(), 6);
        assert!(new_pin.bytes().all(|byte| byte.is_ascii_digit()));
        assert_ne!(new_pin, old_pin);
        assert_eq!(handle.current_pin().await?, new_pin);

        let refused = post_pin(port, Some(&cert), &json!({ "pin": old_pin }).to_string()).await?;
        assert_eq!(refused.status, 401);
        assert_eq!(error_code(&refused)?, "PinInvalidOrWrong");
        let refused: Value = serde_json::from_str(&refused.body)?;
        assert_eq!(
            refused["remaining_attempts"], 4,
            "the old PIN counts as one wrong attempt"
        );
        assert_eq!(
            authorized(port, &cert, &token).await?,
            204,
            "issued tokens stay valid"
        );

        let fresh = post_pin(port, Some(&cert), &json!({ "pin": new_pin }).to_string()).await?;
        assert_eq!(fresh.status, 200, "the rotated PIN authorizes");
        let fresh: Value = serde_json::from_str(&fresh.body)?;
        let fresh_token = token_of(&fresh)?;
        assert_ne!(fresh_token, token);
        let metrics = portal.test_control().metrics().await?;
        assert_eq!(metrics.secure_sessions, 2);
        assert_eq!(metrics.failed_attempts, 0);
        assert_eq!(
            metrics.secure_generation, 0,
            "rotating the PIN is not a revocation"
        );

        let events = drain_events(&mut portal);
        assert_eq!(events.len(), 2);
        assert_no_secrets(
            &events,
            &[
                ("old PIN", old_pin),
                ("new PIN", new_pin),
                ("session token", token),
                ("session token", fresh_token),
            ],
        );
        let info = handle.info().await?;
        assert!(matches!(
            &events[0],
            PortalEvent::ControlApplied { info: event } if *event == info
        ));
        assert_eq!(
            events[1],
            PortalEvent::SessionAuthorized { verified: false }
        );
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 任务卡 W2-WebPortal「一键换端口」：`1024..=65535` 之外的端口回执错误且监听不变；`0` 由内核原子分配，
/// `Host` 白名单随实际端口改写，旧端口停监听，桌面收到 `ControlApplied`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn change_port_rebinds_atomically_and_rewrites_the_host_boundary() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let handle = portal.handle();
        let before = handle.info().await?;
        let old_port = before.port;
        assert_ne!(old_port, 0);
        let old_host = host_of(old_port);
        assert_eq!(health(old_port, &cert, &old_host).await?.status, 200);
        drain_events(&mut portal);

        for rejected in [80_u16, 1023] {
            let error = handle
                .change_port(rejected)
                .await
                .expect_err("privileged ports stay rejected");
            assert_eq!(error.code, ErrorCode::ProtocolViolation);
            assert_eq!(
                handle.info().await?,
                before,
                "a refused port changes nothing"
            );
        }
        assert_eq!(health(old_port, &cert, &old_host).await?.status, 200);
        assert!(
            drain_events(&mut portal).is_empty(),
            "a refused change emits no desktop event"
        );

        let changed = handle.change_port(0).await?;
        let new_port = changed.port;
        assert!(
            (MIN_LISTEN_PORT..=MAX_LISTEN_PORT).contains(&new_port),
            "the kernel-assigned port is reported back as the listening port"
        );
        assert_ne!(
            new_port, old_port,
            "the kernel handed back the port that was just released (ephemeral port collision)"
        );
        assert_eq!(handle.info().await?, changed);
        assert_eq!(
            changed.fingerprint_hex, before.fingerprint_hex,
            "changing the port keeps the certificate"
        );
        assert_eq!(changed.urls, vec![format!("https://{}", address(new_port))]);
        assert_eq!(changed.display_host, before.display_host);

        let new_host = host_of(new_port);
        assert_eq!(health(new_port, &cert, &new_host).await?.status, 200);
        assert!(
            TcpStream::connect(address(old_port)).await.is_err(),
            "the old port is no longer listening"
        );
        // 带与不带 Origin 的同源 GET 都只取决于 Host：新端口（数值地址或 <host>.local）放行，旧端口 403。
        for current in [&new_host, &format!("desk.local:{new_port}")] {
            assert_eq!(health(new_port, &cert, current).await?.status, 200);
            assert_eq!(health_by_host(new_port, &cert, current).await?.status, 200);
        }
        for stale in [&old_host, &format!("desk.local:{old_port}")] {
            let navigation = health(new_port, &cert, stale).await?;
            assert_eq!(
                navigation.status, 403,
                "a Host naming the old port is refused"
            );
            assert_eq!(error_code(&navigation)?, "HostOriginForbidden403");
            let with_origin = health_by_host(new_port, &cert, stale).await?;
            assert_eq!(with_origin.status, 403);
            assert_eq!(error_code(&with_origin)?, "HostOriginForbidden403");
        }

        let events = drain_events(&mut portal);
        assert_eq!(events.len(), 1, "one successful change, one desktop event");
        assert!(matches!(
            &events[0],
            PortalEvent::ControlApplied { info } if *info == changed
        ));

        // 再次下发当前端口是空操作：不重绑、不发事件。
        assert_eq!(handle.change_port(new_port).await?, changed);
        assert!(drain_events(&mut portal).is_empty());
        assert_eq!(health(new_port, &cert, &new_host).await?.status, 200);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 规格 04 §1.5 / 任务卡「仅精确确认串开启」「状态不落库」：句柄开启兼容档须精确确认串；错误确认串
/// 回执错误且不开启；开启状态不落盘，重启后恒关闭。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enable_compat_http_requires_the_exact_confirmation_and_never_survives_restart()
-> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let mut compat_port = 0_u16;
    let result: TestResult = async {
        let handle = portal.handle();
        let https_port = handle.info().await?.port;
        assert_eq!(handle.compat_status().await?, CompatStatus::disabled());
        assert!(handle.compat_pin().await.is_err());
        drain_events(&mut portal);

        let mut near_misses = vec![
            String::new(),
            COMPAT_CONFIRMATION_STRING.to_ascii_lowercase(),
            "I_ACKNOWLEDGE_NO_ENCRYPTION".to_owned(),
        ];
        for padding in [" ", "\n", "\t"] {
            near_misses.push(format!("{COMPAT_CONFIRMATION_STRING}{padding}"));
            near_misses.push(format!("{padding}{COMPAT_CONFIRMATION_STRING}"));
        }
        for confirmation in &near_misses {
            let error = handle
                .enable_compat_http(confirmation)
                .await
                .expect_err("only the exact confirmation string enables compat http");
            assert_eq!(error.code, ErrorCode::HostOriginForbidden403);
            assert_eq!(handle.compat_status().await?, CompatStatus::disabled());
            assert!(handle.compat_pin().await.is_err());
            assert!(!portal.test_control().metrics().await?.compat_enabled);
        }
        assert!(
            drain_events(&mut portal).is_empty(),
            "a refused confirmation emits no desktop event"
        );

        let began = portal.test_control().now_ms();
        let status = handle
            .enable_compat_http(COMPAT_CONFIRMATION_STRING)
            .await?;
        let finished = portal.test_control().now_ms();
        assert!(status.enabled);
        let port = status.port.expect("compat port");
        compat_port = port;
        let expires_at_ms = status.expires_at_ms.expect("compat expiry");
        assert!(
            expires_at_ms >= began.saturating_add(COMPAT_HTTP_MAX_MS)
                && expires_at_ms <= finished.saturating_add(COMPAT_HTTP_MAX_MS)
        );
        assert_eq!(handle.compat_status().await?, status);
        assert_eq!(
            handle
                .enable_compat_http(COMPAT_CONFIRMATION_STRING)
                .await?,
            status,
            "enabling twice keeps the first listener and deadline"
        );
        assert_eq!(
            send(&Req::at(port, "GET", "/health"), None).await?.status,
            200
        );

        let compat_pin = handle.compat_pin().await?;
        let https_pin = handle.current_pin().await?;
        assert_ne!(compat_pin, https_pin, "the compat tier keeps its own PIN");
        let cert = lab.certificate()?;
        // 两个 PIN 域互不沿用。
        assert_eq!(post_pin(port, None, &https_pin).await?.status, 401);
        assert_eq!(
            post_pin(https_port, Some(&cert), &compat_pin).await?.status,
            401
        );
        assert_eq!(
            health(https_port, &cert, &host_of(https_port))
                .await?
                .status,
            200
        );

        let stored = fs::read_to_string(lab.app_dir().join("secrets.json"))?;
        assert!(
            !stored.contains("compat"),
            "the enabled state never reaches disk"
        );

        // 首次开启恰好一条 CompatEnabled；幂等调用与被拒的跨域 PIN 尝试都不产生桌面事件。
        let events = drain_events(&mut portal);
        assert_eq!(events.len(), 1);
        assert_no_secrets(
            &events,
            &[
                ("compat PIN", compat_pin.clone()),
                ("HTTPS PIN", https_pin.clone()),
            ],
        );
        assert_eq!(
            events[0],
            PortalEvent::CompatEnabled {
                port,
                expires_at_ms,
            }
        );

        // 明文档用它自己的 PIN 授权；其后的事件同样不得带出任何 PIN 或令牌。
        let plaintext = post_pin(port, None, &compat_pin).await?;
        assert_eq!(plaintext.status, 200);
        let plaintext_token = token_of(&serde_json::from_str::<Value>(&plaintext.body)?)?;
        let events = drain_events(&mut portal);
        assert_no_secrets(
            &events,
            &[
                ("compat PIN", compat_pin),
                ("HTTPS PIN", https_pin),
                ("session token", plaintext_token),
            ],
        );
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;

    let stored = fs::read_to_string(lab.app_dir().join("secrets.json"))?;
    assert!(!stored.contains("compat"));
    let restarted = lab.start().await?;
    let after: TestResult = async {
        let handle = restarted.handle();
        assert_eq!(handle.compat_status().await?, CompatStatus::disabled());
        assert!(handle.compat_pin().await.is_err());
        assert!(!restarted.test_control().metrics().await?.compat_enabled);
        Ok(())
    }
    .await;
    let stopped = restarted.shutdown().await;
    after?;
    stopped?;
    let still_serving = compat_port != 0
        && send(&Req::at(compat_port, "GET", "/health"), None)
            .await
            .is_ok_and(|reply| reply.status == 200);
    assert!(
        !still_serving,
        "the previous plaintext port no longer serves the portal"
    );
    Ok(())
}

/// 任务卡 W2-WebPortal「桌面锁事件回调」：授权（未核验 / 已核验）、上传完成、`PIN` 锁定与锁定到期解锁
/// 都经 `portal.events()` 交付，且全部事件 `Debug` 文本不含任何 `PIN` 或令牌。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn desktop_events_deliver_authorization_lock_unlock_and_upload_without_secrets() -> TestResult
{
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let cert = lab.certificate()?;
    let mut secrets: Vec<(&str, String)> = Vec::new();
    let result: TestResult = async {
        let handle = portal.handle();
        let info = handle.info().await?;
        let port = info.port;
        let mut seen = Vec::new();

        let started = expect_event(
            &mut portal,
            &PortalEvent::Started { info: info.clone() },
            &secrets,
        )
        .await?;
        seen.push(started);

        let (unverified_pin, unverified_token) = authorize(&portal, &lab, false).await?;
        secrets.push(("boot PIN", unverified_pin));
        secrets.push(("session token", unverified_token));
        seen.push(
            expect_event(
                &mut portal,
                &PortalEvent::SessionAuthorized { verified: false },
                &secrets,
            )
            .await?,
        );

        let (verified_pin, verified_token) = authorize(&portal, &lab, true).await?;
        secrets.push(("PIN", verified_pin));
        secrets.push(("session token", verified_token.clone()));
        seen.push(
            expect_event(
                &mut portal,
                &PortalEvent::SessionAuthorized { verified: true },
                &secrets,
            )
            .await?,
        );

        let content: Vec<u8> = (0..3000_u32)
            .map(|index| u8::try_from(index % 251).unwrap_or(0))
            .collect();
        let receipt = upload(port, &cert, &verified_token, "controls.bin", &content).await?;
        assert_eq!(receipt.status, 200);
        let receipt: Value = serde_json::from_str(&receipt.body)?;
        let sha256_hex = format!("{:x}", Sha256::digest(&content));
        assert_eq!(fs::read(lab.receive_dir().join("controls.bin"))?, content);
        seen.push(
            expect_event(
                &mut portal,
                &PortalEvent::UploadCompleted {
                    file_name: "controls.bin".to_owned(),
                    bytes: 3000,
                    sha256_hex: sha256_hex.clone(),
                },
                &secrets,
            )
            .await?,
        );
        assert_eq!(receipt["sha256"], sha256_hex);

        let locked_pin = handle.current_pin().await?;
        secrets.push(("PIN", locked_pin.clone()));
        let wrong = other_pin(&locked_pin);
        let began = portal.test_control().now_ms();
        for expected in [401, 401, 401, 401, 423] {
            let reply = post_pin(port, Some(&cert), wrong).await?;
            assert_eq!(reply.status, expected);
        }
        let event = next_event(&mut portal).await?;
        assert_no_secrets(std::slice::from_ref(&event), &secrets);
        let PortalEvent::PinLocked { locked_until_ms } = event else {
            return Err(io::Error::other("the fifth wrong PIN must raise PinLocked").into());
        };
        assert!(locked_until_ms >= began.saturating_add(PIN_LOCK_DURATION_MS));
        assert!(locked_until_ms <= portal.test_control().now_ms() + PIN_LOCK_DURATION_MS);
        seen.push(PortalEvent::PinLocked { locked_until_ms });

        portal
            .test_control()
            .advance_clock_ms(PIN_LOCK_DURATION_MS + 1);
        seen.push(expect_event(&mut portal, &PortalEvent::PinUnlocked, &secrets).await?);
        let metrics = portal.test_control().metrics().await?;
        assert_eq!(metrics.locked_until_ms, None);
        assert_eq!(metrics.failed_attempts, 0);
        let unlocked_pin = handle.current_pin().await?;
        secrets.push(("PIN", unlocked_pin.clone()));
        assert_eq!(
            post_pin(port, Some(&cert), &unlocked_pin).await?.status,
            200,
            "a fresh PIN authorizes again after the lock expires"
        );
        seen.push(
            expect_event(
                &mut portal,
                &PortalEvent::SessionAuthorized { verified: false },
                &secrets,
            )
            .await?,
        );

        // Started、SessionAuthorized ×3、UploadCompleted、PinLocked、PinUnlocked；每条事件都对全部秘密复查一遍。
        assert_eq!(seen.len(), 7);
        assert_no_secrets(&seen, &secrets);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}
