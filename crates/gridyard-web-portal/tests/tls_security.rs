// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格 04 §1.2/§1.4、Oracle #9 W1/W2：公共 PortalHandle + 真实 HTTPS/TLS + 磁盘字节。
//!
//! 测试不跳过证书校验、不禁用 DNS/SAN 检查：显式信任本次安装的公开自签证书，TCP 只连回环。

mod body_limits;
mod boundary;
mod common;
mod controls;
mod lifecycle;
mod upload_boundary;
mod ws_limits;

use std::fs;
use std::time::{Duration, Instant};

#[cfg(unix)]
use common::mode;
use common::{Lab, TestResult, address, connect_tls, record_metric, request};
use futures::StreamExt;
use gridyard_web_portal::PortalEvent;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn certificate_sans_and_grouped_fingerprint_match_the_live_tls_identity() -> TestResult {
    let lab = Lab::new()?;
    let mut config = lab.config();
    config.host_local_name = Some("Desk".to_owned());
    config.lan_addrs = [
        "127.0.0.1",
        "192.168.50.10",
        "10.10.0.8",
        "::1",
        "fd00::1234",
    ]
    .into_iter()
    .map(str::parse)
    .collect::<Result<_, _>>()?;
    let portal = gridyard_web_portal::start_portal(config).await?;
    let result: TestResult = async {
        let info = portal.handle().info().await?;
        assert_ne!(info.port, 0);
        assert_eq!(info.display_host, "desk.local");
        let certificate = lab.certificate()?;
        let expected_fingerprint = format!("{:x}", Sha256::digest(&certificate));
        assert_eq!(info.fingerprint_hex, expected_fingerprint);
        assert_eq!(expected_fingerprint.len(), 64);
        for name in [
            "127.0.0.1",
            "192.168.50.10",
            "10.10.0.8",
            "::1",
            "fd00::1234",
            "desk.local",
        ] {
            let tls = connect_tls(info.port, &certificate, name).await?;
            assert_eq!(tls.get_ref().1.peer_certificates().map(<[_]>::len), Some(1));
            assert_eq!(
                tls.get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|certs| certs.first())
                    .map(AsRef::as_ref),
                Some(certificate.as_slice())
            );
            drop(tls);
        }
        assert!(
            connect_tls(info.port, &certificate, "not-this-desktop.local")
                .await
                .is_err()
        );
        let page = request(info.port, &certificate, "GET", "/", "").await?;
        assert_eq!(page.status, 200);
        assert!(
            page.headers
                .to_ascii_lowercase()
                .contains("cache-control: no-store")
        );
        assert!(
            page.headers
                .to_ascii_lowercase()
                .contains("x-content-type-options: nosniff")
        );
        assert!(page.body.contains("加密·未核验"));
        assert!(page.body.contains("本地桌面端即本次 Web 互传终点"));
        let rendered = page
            .body
            .split("aria-label=\"完整 64 位证书指纹\">")
            .nth(1)
            .and_then(|text| text.split("<div class=\"gy-fp-legend\">").next())
            .expect("fingerprint region");
        assert_eq!(rendered.matches("class=\"fp-line\"").count(), 4);
        assert_eq!(rendered.matches("class=\"fp-a\"").count(), 4);
        assert_eq!(rendered.matches("class=\"fp-b\"").count(), 4);
        let mut displayed = String::new();
        for piece in rendered.split("<span class=\"fp-").skip(1) {
            let text = piece
                .split_once('>')
                .expect("span")
                .1
                .split('<')
                .next()
                .expect("span text");
            if text.len() == 4 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                displayed.push_str(text);
            }
        }
        assert_eq!(displayed, expected_fingerprint);
        let boot = page
            .body
            .split("id=\"gy-boot\" type=\"application/json\">")
            .nth(1)
            .and_then(|text| text.split("</script>").next())
            .expect("boot JSON");
        let boot: serde_json::Value = serde_json::from_str(boot)?;
        assert_eq!(boot["fingerprint"], expected_fingerprint);
        assert_eq!(boot["first16"], &expected_fingerprint[..16]);
        assert_eq!(boot["last16"], &expected_fingerprint[48..]);
        #[cfg(unix)]
        {
            assert_eq!(mode(&lab.key_path())?, 0o600);
            assert_eq!(mode(lab.key_path().parent().expect("key parent"))?, 0o700);
        }
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.2 / Oracle #9：重启复用证书；地址变化重签但永不替换私钥；旧核验输入被拒。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restarting_and_resigning_keep_private_key_bytes_and_require_the_new_fingerprint()
-> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let first_info = portal.handle().info().await?;
    let first_cert = lab.certificate()?;
    let key = fs::read(lab.key_path())?;
    let metadata = fs::metadata(lab.key_path())?;
    portal.shutdown().await?;

    let mut portal = lab.start().await?;
    let result: TestResult = async {
        let handle = portal.handle();
        let restarted_port = handle.info().await?.port;
        assert_eq!(
            handle.info().await?.fingerprint_hex,
            first_info.fingerprint_hex
        );
        assert_eq!(lab.certificate()?, first_cert);
        assert_eq!(fs::read(lab.key_path())?, key);
        let pin = handle.current_pin().await?;
        let authorized = request(
            restarted_port,
            &first_cert,
            "POST",
            "/pin",
            &json!({
                "pin": pin,
                "fingerprint_first16": &first_info.fingerprint_hex[..16],
                "fingerprint_last16": &first_info.fingerprint_hex[48..],
            })
            .to_string(),
        )
        .await?;
        assert_eq!(authorized.status, 200);
        let authorized: serde_json::Value = serde_json::from_str(&authorized.body)?;
        assert_eq!(authorized["verified"], true);
        let token = authorized["token"].as_str().expect("session token");
        let mut ws = connect_ws(restarted_port, &first_cert, token).await?;
        assert_eq!(next_ws_json(&mut ws).await?["verified"], true);
        let unchanged = handle
            .update_addresses(vec!["127.0.0.1".parse()?], Some("DESK.LOCAL".to_owned()))
            .await?;
        assert_eq!(unchanged.fingerprint_hex, first_info.fingerprint_hex);
        let changed = handle
            .update_addresses(
                vec![
                    "127.0.0.1".parse()?,
                    "10.42.0.9".parse()?,
                    "fd00::99".parse()?,
                ],
                Some("Desk.local".to_owned()),
            )
            .await?;
        assert_ne!(changed.fingerprint_hex, first_info.fingerprint_hex);
        assert_eq!(fs::read(lab.key_path())?, key);
        assert_eq!(
            fs::metadata(lab.key_path())?.modified()?,
            metadata.modified()?
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(lab.key_path())?.ino(), metadata.ino());
        }
        let new_cert = lab.certificate()?;
        let event = next_ws_json(&mut ws).await?;
        assert_eq!(event["type"], "certificate_changed");
        assert_eq!(event["fingerprint"], changed.fingerprint_hex);
        ws.close(None).await?;
        let mut reconnected = connect_ws(changed.port, &new_cert, token).await?;
        assert_eq!(
            next_ws_json(&mut reconnected).await?["verified"],
            false,
            "old certificate verification cannot carry over to a re-signed certificate"
        );
        reconnected.close(None).await?;
        assert_ne!(new_cert, first_cert);
        assert_eq!(
            format!("{:x}", Sha256::digest(&new_cert)),
            changed.fingerprint_hex
        );
        for name in ["127.0.0.1", "10.42.0.9", "fd00::99", "desk.local"] {
            let tls = connect_tls(changed.port, &new_cert, name).await?;
            assert_eq!(
                tls.get_ref()
                    .1
                    .peer_certificates()
                    .and_then(|certs| certs.first())
                    .map(AsRef::as_ref),
                Some(new_cert.as_slice())
            );
        }
        let mut saw_resign = false;
        while let Ok(event) = portal.events().try_recv() {
            if let PortalEvent::CertificateReSigned { fingerprint_hex } = event {
                assert_eq!(fingerprint_hex, changed.fingerprint_hex);
                saw_resign = true;
            }
        }
        assert!(saw_resign, "desktop receives the replacement fingerprint");
        let page = request(changed.port, &new_cert, "GET", "/", "").await?;
        assert!(page.body.contains(&changed.fingerprint_hex));
        let pin = handle.current_pin().await?;
        let stale = json!({
            "pin": pin,
            "fingerprint_first16": &first_info.fingerprint_hex[..16],
            "fingerprint_last16": &first_info.fingerprint_hex[48..],
        })
        .to_string();
        let refused = request(changed.port, &new_cert, "POST", "/pin", &stale).await?;
        assert_eq!(refused.status, 403);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&refused.body)?["error_code"],
            "CertificateFingerprintMismatch"
        );
        assert_eq!(handle.current_pin().await?, pin);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    let restarted = lab.start().await?;
    let after = restarted.handle().info().await?;
    assert_ne!(after.fingerprint_hex, first_info.fingerprint_hex); // 配置恢复旧 SAN 时会用同一私钥重签。
    assert_eq!(fs::read(lab.key_path())?, key);
    restarted.shutdown().await?;
    Ok(())
}

/// 04 §1.2 / W1-W2：不一致零消费 PIN、零签令牌；未核验与已核验绝不混淆。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fingerprint_tiers_refuse_mismatch_without_consuming_the_pin() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let handle = portal.handle();
        let info = handle.info().await?;
        let cert = lab.certificate()?;
        let pin = handle.current_pin().await?;
        let wrong_first = if info.fingerprint_hex.starts_with('0') { "1".repeat(16) } else { "0".repeat(16) };
        let wrong_last = if info.fingerprint_hex.ends_with('0') { "1".repeat(16) } else { "0".repeat(16) };
        for fields in [
            json!({"pin": pin, "fingerprint_first16": wrong_first, "fingerprint_last16": &info.fingerprint_hex[48..]}),
            json!({"pin": pin, "fingerprint_first16": &info.fingerprint_hex[..16], "fingerprint_last16": wrong_last}),
            json!({"pin": pin, "fingerprint_first16": &info.fingerprint_hex[..16]}),
        ] {
            let refused = request(info.port, &cert, "POST", "/pin", &fields.to_string()).await?;
            assert_eq!(refused.status, 403);
            let doc: serde_json::Value = serde_json::from_str(&refused.body)?;
            assert_eq!(doc["error_code"], "CertificateFingerprintMismatch");
            assert!(doc.get("token").is_none());
            assert_eq!(handle.current_pin().await?, pin);
            assert_eq!(portal.test_control().metrics().await?.secure_sessions, 0);
            assert_eq!(portal.test_control().metrics().await?.failed_attempts, 0);
        }
        let unverified = request(info.port, &cert, "POST", "/pin", &json!({"pin": pin}).to_string()).await?;
        assert_eq!(unverified.status, 200);
        let unverified: serde_json::Value = serde_json::from_str(&unverified.body)?;
        assert_eq!(unverified["verified"], false);
        let pin = handle.current_pin().await?;
        let verified = request(info.port, &cert, "POST", "/pin", &json!({
            "pin": pin,
            "fingerprint_first16": format!("{} {}", &info.fingerprint_hex[..8].to_ascii_uppercase(), &info.fingerprint_hex[8..16]),
            "fingerprint_last16": &info.fingerprint_hex[48..],
        }).to_string()).await?;
        assert_eq!(verified.status, 200);
        let verified: serde_json::Value = serde_json::from_str(&verified.body)?;
        assert_eq!(verified["verified"], true);
        assert_ne!(unverified["token"], verified["token"]);
        assert_eq!(portal.test_control().metrics().await?.secure_sessions, 2);
        Ok(())
    }.await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 简报 C.1：已有私钥只读复用、收紧权限；损坏私钥与非普通文件必须拒绝启动且不替换。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_key_is_exclusive_and_corrupt_key_or_directory_is_never_replaced() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    portal.shutdown().await?;
    let original = fs::read(lab.key_path())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(lab.key_path(), fs::Permissions::from_mode(0o644))?;
    }
    let reused = lab.start().await?;
    #[cfg(unix)]
    assert_eq!(mode(&lab.key_path())?, 0o600);
    assert_eq!(fs::read(lab.key_path())?, original);
    reused.shutdown().await?;
    fs::write(lab.key_path(), b"not a PKCS8 private key")?;
    assert!(lab.start().await.is_err());
    assert_eq!(fs::read(lab.key_path())?, b"not a PKCS8 private key");
    fs::remove_file(lab.key_path())?;
    fs::create_dir(lab.key_path())?;
    assert!(lab.start().await.is_err());
    assert!(lab.key_path().is_dir());
    assert_eq!(fs::read_dir(lab.key_path())?.count(), 0);
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn private_key_and_parent_directory_symlinks_are_rejected_without_side_effects() -> TestResult
{
    use std::os::unix::fs::symlink;
    let lab = Lab::new()?;
    let outside = Lab::new()?;
    let key_parent = lab.key_path().parent().expect("key parent").to_owned();
    fs::create_dir(&key_parent)?;
    let sentinel = outside.app_dir().join("sentinel.pem");
    fs::write(&sentinel, b"do not touch")?;
    symlink(&sentinel, lab.key_path())?;
    assert!(lab.start().await.is_err());
    assert_eq!(fs::read(&sentinel)?, b"do not touch");
    assert!(
        fs::symlink_metadata(lab.key_path())?
            .file_type()
            .is_symlink()
    );
    fs::remove_file(lab.key_path())?;
    fs::remove_dir(&key_parent)?;
    symlink(outside.app_dir(), &key_parent)?;
    assert!(lab.start().await.is_err());
    assert!(!outside.app_dir().join("tls-key.pem").exists());
    assert_eq!(fs::read(&sentinel)?, b"do not touch");
    Ok(())
}

/// 04 §1.4：15 条停滞握手不能阻塞第 16 条正常 HTTPS 请求；不减小生产 5 s 超时。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stalled_tls_handshakes_do_not_block_a_healthy_https_request() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let port = portal.info().port;
        let cert = lab.certificate()?;
        let mut stalled = Vec::new();
        for _ in 0..15 {
            stalled.push(TcpStream::connect(address(port)).await?);
        }
        let started = Instant::now();
        let response = tokio::time::timeout(
            Duration::from_secs(1),
            request(port, &cert, "GET", "/health", ""),
        )
        .await??;
        let elapsed = started.elapsed();
        assert_eq!(response.status, 200);
        assert!(elapsed < Duration::from_secs(1));
        drop(stalled);
        record_metric(
            "step2-tls-hol.json",
            &json!({
                "platform": std::env::consts::OS,
                "stalled_handshakes": 15,
                "healthy_https_elapsed_us": elapsed.as_micros().to_string(),
                "asserted_max_ms": 1000,
            }),
        )?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.4：16 槽硬上限；第 17 条连接即时关闭，全部慢握手约 5 s 到期后恢复接纳。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_handshake_slots_are_bounded_and_expire_after_five_seconds() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let port = portal.info().port;
        let cert = lab.certificate()?;
        let began = Instant::now();
        let mut stalled = Vec::new();
        for _ in 0..16 {
            stalled.push(TcpStream::connect(address(port)).await?);
        }
        let mut overflow = TcpStream::connect(address(port)).await?;
        let overflow_start = Instant::now();
        let mut byte = [0_u8; 1];
        let outcome =
            tokio::time::timeout(Duration::from_secs(1), overflow.read(&mut byte)).await?;
        assert!(
            matches!(outcome, Ok(0) | Err(_)),
            "17th connection must not wait for a handshake slot"
        );
        let overflow_elapsed = overflow_start.elapsed();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        for mut stream in stalled {
            let outcome = tokio::time::timeout_at(deadline, stream.read(&mut byte)).await?;
            assert!(
                matches!(outcome, Ok(0) | Err(_)),
                "unfinished TLS connections are deterministically closed"
            );
        }
        let expired_elapsed = began.elapsed();
        assert!(
            expired_elapsed >= Duration::from_millis(4800),
            "5 s production timeout must not be shortened"
        );
        let response = request(port, &cert, "GET", "/health", "").await?;
        assert_eq!(response.status, 200);
        record_metric(
            "step2-tls-slots.json",
            &json!({
                "platform": std::env::consts::OS,
                "handshake_limit": 16,
                "overflow_closed_us": overflow_elapsed.as_micros().to_string(),
                "sixteen_handshakes_expired_us": expired_elapsed.as_micros().to_string(),
                "configured_handshake_timeout_ms": 5000,
            }),
        )?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

// 浏览器 WS 公共边界：测试客户端仍使用真实 TLS 证书/SAN 校验，不安装危险 verifier。
type ClientWs = tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;

async fn connect_ws(port: u16, cert: &[u8], token: &str) -> TestResult<ClientWs> {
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
        format!(
            "gridyard-portal.v1, {}{token}",
            gridyard_web_portal::config::WS_TOKEN_SUBPROTOCOL_PREFIX,
        )
        .parse()?,
    );
    let (socket, _) = tokio::time::timeout(
        Duration::from_secs(2),
        tokio_tungstenite::client_async(request, tls),
    )
    .await??;
    Ok(socket)
}

async fn next_ws_json(socket: &mut ClientWs) -> TestResult<serde_json::Value> {
    let message = tokio::time::timeout(Duration::from_secs(1), socket.next())
        .await?
        .ok_or_else(|| std::io::Error::other("WS ended before application event"))??;
    Ok(serde_json::from_str(message.to_text()?)?)
}
