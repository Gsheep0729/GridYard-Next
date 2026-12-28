// SPDX-License-Identifier: MIT OR Apache-2.0
//! 规格 `04` §1.7；Oracle W9/W15：上传边界的真实 TLS 套接字集成测试。
//!
//! 每个用例都通过真实回环 TLS 连接发送 HTTP/1.1 字节，验证流式落盘、无覆盖避让、
//! 长度/路径边界、单上传槽以及对端断连清理。

use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gridyard_web_portal::config::UPLOAD_FILE_NAME_HEADER;
use gridyard_web_portal::{Portal, PortalEvent};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::common::{
    HttpReply, Lab, RawRequest, TestResult, address, connect, raw_request, read_http_reply,
    record_metric,
};

const ONE_MIB: usize = 1_048_576;
const LENGTH_REQUIRED_CODE: &str = "LengthRequired411";
const UPLOAD_BUSY_CODE: &str = "UploadBusy429";
const UNSAFE_PATH_CODE: &str = "UnsafePath";

fn deterministic_bytes(length: usize, seed: u8) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(length);
    for index in 0..length {
        let low = (index as u64).to_le_bytes()[0];
        bytes.push(seed.wrapping_add(low));
    }
    bytes
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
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

async fn authorize(portal: &Portal, cert: &[u8]) -> TestResult<String> {
    let port = portal.info().port;
    let pin = portal.handle().current_pin().await?;
    let mut headers = origin_headers(port);
    headers.push("Content-Type: application/json".to_owned());
    let body = json!({"pin": pin}).to_string();
    let reply = raw_request(
        port,
        Some(cert),
        &RawRequest {
            request_line: "POST /pin HTTP/1.1",
            header_lines: &headers,
            body: body.as_bytes(),
        },
    )
    .await?;
    assert_eq!(reply.status, 200, "the current PIN must authorize");
    let value: Value = serde_json::from_str(&reply.body)?;
    let token = value["token"]
        .as_str()
        .ok_or_else(|| io::Error::other("authorization response has no token"))?
        .to_owned();
    assert_eq!(token.len(), 64, "the bearer token must be 256-bit hex");
    Ok(token)
}

fn upload_head(
    port: u16,
    token: &str,
    file_name: Option<&str>,
    content_length: Option<u64>,
) -> Vec<u8> {
    let host = address(port);
    let mut head = format!(
        "POST /upload HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/octet-stream\r\n"
    )
    .into_bytes();
    if let Some(file_name) = file_name {
        head.extend_from_slice(format!("{UPLOAD_FILE_NAME_HEADER}: {file_name}\r\n").as_bytes());
    }
    if let Some(content_length) = content_length {
        head.extend_from_slice(format!("Content-Length: {content_length}\r\n").as_bytes());
    }
    head.extend_from_slice(b"\r\n");
    head
}

async fn upload_bytes(
    portal: &Portal,
    cert: &[u8],
    token: &str,
    file_name: &str,
    bytes: &[u8],
) -> TestResult<HttpReply> {
    let mut stream = connect(portal.info().port, Some(cert)).await?;
    let length = u64::try_from(bytes.len())?;
    stream
        .write_all(&upload_head(
            portal.info().port,
            token,
            Some(file_name),
            Some(length),
        ))
        .await?;
    stream.write_all(bytes).await?;
    // 1 MiB 上传在慢的 2 核 Windows runner 上要经历 TLS 解密 + 落盘 + fsync + 无覆盖改名，
    // Windows Defender 实时扫描会明显拖慢首写；把读取预算从 10 s 放宽到 30 s，避免把慢 IO
    // 误判为失败（CI 曾报 `Elapsed`）。
    tokio::time::timeout(Duration::from_secs(30), read_http_reply(&mut stream, true)).await?
}

async fn upload_without_body(
    portal: &Portal,
    cert: &[u8],
    token: &str,
    file_name: Option<&str>,
    content_length: Option<u64>,
) -> TestResult<HttpReply> {
    let mut stream = connect(portal.info().port, Some(cert)).await?;
    stream
        .write_all(&upload_head(
            portal.info().port,
            token,
            file_name,
            content_length,
        ))
        .await?;
    tokio::time::timeout(Duration::from_secs(3), read_http_reply(&mut stream, true)).await?
}

fn part_paths(lab: &Lab) -> io::Result<Vec<PathBuf>> {
    Ok(fs::read_dir(lab.receive_dir())?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(".part."))
        })
        .collect())
}

async fn wait_for_parts(lab: &Lab, exists: bool) -> TestResult {
    tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            let paths = part_paths(lab)?;
            let matched = if exists {
                paths
                    .iter()
                    .any(|path| fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0))
            } else {
                paths.is_empty()
            };
            if matched {
                return Ok::<(), io::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await??;
    Ok(())
}

fn assert_error(reply: &HttpReply, status: u16, code: &str) -> TestResult {
    assert_eq!(reply.status, status);
    let body: Value = serde_json::from_str(&reply.body)?;
    assert_eq!(body["error_code"], code);
    Ok(())
}

async fn wait_upload_completed(portal: &mut Portal) -> TestResult<(String, u64, String)> {
    // 30 s：等待服务端在 fsync + 无覆盖改名之后发出 `UploadCompleted` 事件；慢 runner 上
    // 落盘/杀毒扫描可能远超原来的 5 s 预算，导致 W9 用例在 CI 上 `Elapsed`。
    Ok(tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let event = portal
                .events()
                .recv()
                .await
                .map_err(|error| io::Error::other(error.to_string()))?;
            if let PortalEvent::UploadCompleted {
                file_name,
                bytes,
                sha256_hex,
            } = event
            {
                return Ok::<(String, u64, String), io::Error>((file_name, bytes, sha256_hex));
            }
        }
    })
    .await??)
}

async fn wait_upload_aborted(portal: &mut Portal) -> TestResult<(String, u64)> {
    Ok(tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            let event = portal
                .events()
                .recv()
                .await
                .map_err(|error| io::Error::other(error.to_string()))?;
            if let PortalEvent::UploadAborted {
                error_code,
                cleanup_ms,
            } = event
            {
                return Ok::<(String, u64), io::Error>((error_code.to_owned(), cleanup_ms));
            }
        }
    })
    .await??)
}

/// 04 §1.7 / W9：1 MiB 上传返回十进制字节数、本地 SHA-256 与最终文件名，并发出完成事件。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn successful_upload_returns_receipt_and_upload_completed() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        let content = deterministic_bytes(ONE_MIB, 0x31);
        let expected_sha256 = sha256_hex(&content);
        let reply = upload_bytes(&portal, &cert, &token, "note.txt", &content).await?;
        assert_eq!(reply.status, 200);
        let receipt: Value = serde_json::from_str(&reply.body)?;
        assert_eq!(receipt["bytes"], "1048576");
        assert_eq!(receipt["sha256"], expected_sha256);
        assert_eq!(receipt["file"], "note.txt");
        assert_eq!(fs::read(lab.receive_dir().join("note.txt"))?, content);
        assert!(part_paths(&lab)?.is_empty());

        let (file_name, bytes, sha256_hex) = wait_upload_completed(&mut portal).await?;
        assert_eq!(file_name, "note.txt");
        assert_eq!(bytes, 1_048_576);
        assert_eq!(sha256_hex, expected_sha256);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.7 / W9：同名上传使用 `name (1)` 无覆盖避让，两份内容均保持原样。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_name_upload_avoids_collision_without_overwrite() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        let first = deterministic_bytes(ONE_MIB, 0x11);
        let second = deterministic_bytes(ONE_MIB, 0xa7);
        let first_sha256 = sha256_hex(&first);
        let second_sha256 = sha256_hex(&second);
        assert_eq!(
            upload_bytes(&portal, &cert, &token, "note.txt", &first)
                .await?
                .status,
            200
        );
        let _ = wait_upload_completed(&mut portal).await?;
        let second_reply = upload_bytes(&portal, &cert, &token, "note.txt", &second).await?;
        assert_eq!(second_reply.status, 200);
        let receipt: Value = serde_json::from_str(&second_reply.body)?;
        assert_eq!(receipt["bytes"], "1048576");
        assert_eq!(receipt["sha256"], second_sha256);
        assert_eq!(receipt["file"], "note (1).txt");
        let first_path = lab.receive_dir().join("note.txt");
        let second_path = lab.receive_dir().join("note (1).txt");
        assert_eq!(fs::read(first_path)?, first);
        assert_eq!(fs::read(second_path)?, second);
        assert_ne!(first_sha256, second_sha256);
        assert!(part_paths(&lab)?.is_empty());
        let _ = wait_upload_completed(&mut portal).await?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.4 / §1.7 / W9：缺失、零值和超过上限的 `Content-Length` 都返回 411。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn upload_length_boundaries_return_length_required() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        for (label, file_name, content_length) in [
            ("missing", Some("missing.txt"), None),
            ("zero", Some("zero.txt"), Some(0)),
            ("over_max", Some("over-max.txt"), Some(4_000_000_001)),
        ] {
            let reply =
                upload_without_body(&portal, &cert, &token, file_name, content_length).await?;
            assert_error(&reply, 411, LENGTH_REQUIRED_CODE)?;
            assert!(
                part_paths(&lab)?.is_empty(),
                "{label} must not create a part"
            );
        }
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.7 / W9：A 已有 `.part` 时 B 收到 429；A 完成清理后 B 可成功重试。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_upload_is_busy_until_first_completes() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token_a = authorize(&portal, &cert).await?;
        let token_b = authorize(&portal, &cert).await?;
        let content_a = deterministic_bytes(ONE_MIB, 0x42);
        let content_b = deterministic_bytes(32 * 1024, 0x93);
        let mut stream_a = connect(portal.info().port, Some(&cert)).await?;
        stream_a
            .write_all(&upload_head(
                portal.info().port,
                &token_a,
                Some("first.bin"),
                Some(u64::try_from(content_a.len())?),
            ))
            .await?;
        stream_a.write_all(&content_a[..64 * 1024]).await?;
        wait_for_parts(&lab, true).await?;

        let busy =
            upload_without_body(&portal, &cert, &token_b, Some("second.bin"), Some(1)).await?;
        assert_error(&busy, 429, UPLOAD_BUSY_CODE)?;

        stream_a.write_all(&content_a[64 * 1024..]).await?;
        let completed_a = tokio::time::timeout(
            Duration::from_secs(10),
            read_http_reply(&mut stream_a, true),
        )
        .await??;
        assert_eq!(completed_a.status, 200);
        wait_for_parts(&lab, false).await?;
        assert_eq!(fs::read(lab.receive_dir().join("first.bin"))?, content_a);
        let _ = wait_upload_completed(&mut portal).await?;

        let retry = upload_bytes(&portal, &cert, &token_b, "second.bin", &content_b).await?;
        assert_eq!(retry.status, 200);
        let receipt: Value = serde_json::from_str(&retry.body)?;
        assert_eq!(receipt["file"], "second.bin");
        assert_eq!(receipt["bytes"], "32768");
        assert_eq!(fs::read(lab.receive_dir().join("second.bin"))?, content_b);
        assert!(part_paths(&lab)?.is_empty());
        let _ = wait_upload_completed(&mut portal).await?;
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.7 / W9：路径分隔符、`..` 与缺失文件名头都返回 `UnsafePath` 且不落盘。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unsafe_upload_file_names_are_rejected_without_new_files() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        for (label, file_name) in [
            ("slash", Some("a%2Fb")),
            ("dotdot", Some("..")),
            ("missing", None),
        ] {
            let mut stream = connect(portal.info().port, Some(&cert)).await?;
            stream
                .write_all(&upload_head(portal.info().port, &token, file_name, Some(1)))
                .await?;
            stream.write_all(b"x").await?;
            let reply =
                tokio::time::timeout(Duration::from_secs(3), read_http_reply(&mut stream, true))
                    .await??;
            assert_error(&reply, 400, UNSAFE_PATH_CODE)?;
            wait_for_parts(&lab, false).await?;
            assert!(
                fs::read_dir(lab.receive_dir())?.next().is_none(),
                "{label} must not add anything to the receive directory"
            );
        }
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 04 §1.7 / W15：直接丢弃上传 TLS 流后以 `PeerDisconnected` 中止，并在 500 ms 内清理 `.part`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropping_upload_tls_stream_aborts_and_cleans_part() -> TestResult {
    let lab = Lab::new()?;
    let mut portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        let content = deterministic_bytes(ONE_MIB, 0x6d);
        let mut stream = connect(portal.info().port, Some(&cert)).await?;
        stream
            .write_all(&upload_head(
                portal.info().port,
                &token,
                Some("aborted.bin"),
                Some(u64::try_from(content.len())?),
            ))
            .await?;
        stream.write_all(&content[..64 * 1024]).await?;
        wait_for_parts(&lab, true).await?;

        let dropped_at = Instant::now();
        drop(stream);
        let (error_code, event_cleanup_ms) = wait_upload_aborted(&mut portal).await?;
        let elapsed_ms = dropped_at.elapsed().as_millis().to_string();
        assert_eq!(error_code, "PeerDisconnected");
        assert!(dropped_at.elapsed() <= Duration::from_millis(500));
        wait_for_parts(&lab, false).await?;
        assert!(part_paths(&lab)?.is_empty());
        record_metric(
            "step4-upload-abort.json",
            &json!({
                "platform": std::env::consts::OS,
                "configured_cleanup_ms": 500,
                "elapsed_ms": elapsed_ms,
                "event_cleanup_ms": event_cleanup_ms.to_string(),
                "error_code": error_code,
                "part_removed": true,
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

/// 兼容发布模式端到端 TLS 上传回归：返回 `compat_publish: true` 与非原子警示，日志无中断残留。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compat_publish_upload_succeeds_with_non_atomic_warning_and_clean_journal() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        portal.handle().set_compat_publish_mode(true).await?;
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        let content = deterministic_bytes(128 * 1024, 0x42);
        let reply = upload_bytes(&portal, &cert, &token, "compat.bin", &content).await?;
        assert_eq!(reply.status, 200);
        let body: Value = serde_json::from_str(&reply.body)?;
        assert_eq!(body["file"], "compat.bin");
        assert_eq!(body["compat_publish"], true);
        assert!(
            body["non_atomic_warning"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert_eq!(fs::read(lab.receive_dir().join("compat.bin"))?, content);
        let journal = gridyard_fs_atomic::CompatJournal::open(&lab.app_dir())?;
        assert!(journal.scan_interrupted()?.is_empty());
        assert!(part_paths(&lab)?.is_empty());
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}
