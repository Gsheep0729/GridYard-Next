// SPDX-License-Identifier: MIT OR Apache-2.0
//! Oracle W15：独立进程中的大流上传 RSS 增量实测。
//!
//! 该文件是独立的集成测试目标，因此 Cargo 会在单独进程中运行它，避免同一测试进程中其他用例
//! 抬高 `VmHWM`。测试客户端与门户服务端仍位于同一进程；指标文件会如实记录这一测量口径。

#![cfg(target_os = "linux")]

mod common;

use std::fs;
use std::io;
use std::time::Instant;

use common::{Lab, RawRequest, TestResult, address, connect, read_http_reply, record_metric};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

const MIB: usize = 1024 * 1024;
const UPLOAD_BYTES: usize = 128 * MIB;
const RSS_INCREMENT_LIMIT_KIB: u64 = 64 * 1024;
const UPLOAD_FILE_NAME: &str = "rss-upload.bin";

fn proc_status_kib(field: &str) -> TestResult<u64> {
    let status = fs::read_to_string("/proc/self/status")?;
    status
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name != field {
                return None;
            }
            value.split_whitespace().next()?.parse().ok()
        })
        .ok_or_else(|| io::Error::other(format!("{field} missing from /proc/self/status")).into())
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

async fn authorize(portal: &gridyard_web_portal::Portal, cert: &[u8]) -> TestResult<String> {
    let port = portal.info().port;
    let pin = portal.handle().current_pin().await?;
    let mut headers = origin_headers(port);
    headers.push("Content-Type: application/json".to_owned());
    let body = json!({"pin": pin}).to_string();
    let request = RawRequest {
        request_line: "POST /pin HTTP/1.1",
        header_lines: &headers,
        body: body.as_bytes(),
    };
    let reply = common::raw_request(port, Some(cert), &request).await?;
    if reply.status != 200 {
        return Err(
            io::Error::other(format!("PIN authorization returned {}", reply.status)).into(),
        );
    }
    let value: Value = serde_json::from_str(&reply.body)?;
    value["token"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("authorization response has no token").into())
}

fn upload_head(port: u16, token: &str, length: usize) -> Vec<u8> {
    let host = address(port);
    format!(
        "POST /upload HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nContent-Type: application/octet-stream\r\nX-GridYard-File-Name: {UPLOAD_FILE_NAME}\r\nContent-Length: {length}\r\n\r\n"
    )
    .into_bytes()
}

/// W15：同一 1 MiB 缓冲区循环发送 128 MiB，进程级 RSS 高水位增量不得超过 64 MiB。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn streaming_upload_keeps_process_rss_increment_bounded() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let cert = lab.certificate()?;
        let token = authorize(&portal, &cert).await?;
        let rss_before_kib = proc_status_kib("VmRSS")?;
        let chunk = vec![0x5a; MIB];
        let started = Instant::now();
        let mut stream = connect(portal.info().port, Some(&cert)).await?;
        stream
            .write_all(&upload_head(portal.info().port, &token, UPLOAD_BYTES))
            .await?;
        for _ in 0..(UPLOAD_BYTES / MIB) {
            stream.write_all(&chunk).await?;
        }
        let reply = tokio::time::timeout(
            std::time::Duration::from_secs(60),
            read_http_reply(&mut stream, true),
        )
        .await??;
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let hwm_after_kib = proc_status_kib("VmHWM")?;
        let delta_kib = hwm_after_kib.saturating_sub(rss_before_kib);
        let delta_bytes = delta_kib.saturating_mul(1024);

        assert_eq!(reply.status, 200);
        let receipt: Value = serde_json::from_str(&reply.body)?;
        assert_eq!(receipt["bytes"], UPLOAD_BYTES.to_string());
        assert_eq!(receipt["file"], UPLOAD_FILE_NAME);
        assert_eq!(
            fs::metadata(lab.receive_dir().join(UPLOAD_FILE_NAME))?.len(),
            u64::try_from(UPLOAD_BYTES)?
        );
        assert!(
            delta_kib <= RSS_INCREMENT_LIMIT_KIB,
            "process RSS increment was {delta_kib} KiB ({delta_bytes} bytes), limit is {} KiB",
            RSS_INCREMENT_LIMIT_KIB
        );

        record_metric(
            "step4-upload-rss.json",
            &json!({
                "platform": std::env::consts::OS,
                "bytes": UPLOAD_BYTES,
                "rss_before_kib": rss_before_kib,
                "hwm_after_kib": hwm_after_kib,
                "delta_kib": delta_kib,
                "delta_bytes": delta_bytes,
                "elapsed_ms": elapsed_ms,
                "limit_bytes": RSS_INCREMENT_LIMIT_KIB * 1024,
                "measurement_scope": "whole process, including the same-process test client",
                "size_scope": "128 MiB, not 3 GiB",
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
