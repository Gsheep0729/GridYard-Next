// SPDX-License-Identifier: MIT OR Apache-2.0
//! 公共门户边界测试：临时目录、仅数字回环 TCP、显式信任本次自签证书的 TLS 客户端。

#![allow(dead_code, reason = "独立集成测试目标只复用公共助手的一个子集")]

use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine;
use gridyard_web_portal::{Portal, PortalConfig, start_portal};
use rustls::pki_types::{CertificateDer, ServerName};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, client::TlsStream};

pub type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

pub struct Lab {
    root: PathBuf,
}

impl Lab {
    pub fn new() -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let root = std::env::temp_dir().join(format!(
                "gridyard-web-portal-tls-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
            ));
            match fs::create_dir(&root) {
                Ok(()) => {
                    let lab = Self { root };
                    fs::create_dir(lab.app_dir())?;
                    fs::create_dir(lab.receive_dir())?;
                    return Ok(lab);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }

    pub fn app_dir(&self) -> PathBuf {
        self.root.join("app")
    }

    pub fn receive_dir(&self) -> PathBuf {
        self.root.join("receive")
    }

    pub fn key_path(&self) -> PathBuf {
        self.app_dir().join("web-portal/tls-key.pem")
    }

    pub fn config(&self) -> PortalConfig {
        PortalConfig {
            app_data_dir: self.app_dir(),
            receive_dir: self.receive_dir(),
            bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            listen_port: 0, // 所有真实监听均由 127.0.0.1:0 原子分配，不预占后重绑端口。
            compat_listen_port: 0,
            lan_addrs: vec![IpAddr::V4(Ipv4Addr::LOCALHOST)],
            host_local_name: Some("Desk.local".to_owned()),
            allowed_hosts: Vec::new(),
        }
    }

    pub async fn start(&self) -> TestResult<Portal> {
        Ok(start_portal(self.config()).await?)
    }

    /// 证书是公开材料；不把私钥或 PIN/Token 引入客户端信任配置。
    pub fn certificate(&self) -> TestResult<Vec<u8>> {
        let doc: Value = serde_json::from_slice(&fs::read(self.app_dir().join("secrets.json"))?)?;
        let encoded = doc["certificate"]["cert_der_base64"]
            .as_str()
            .ok_or_else(|| io::Error::other("persisted public certificate missing"))?;
        Ok(base64::engine::general_purpose::STANDARD.decode(encoded)?)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub fn address(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

pub fn tls_connector(cert_der: &[u8]) -> TestResult<TlsConnector> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(cert_der.to_vec()))?;
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

pub async fn connect_tls(
    port: u16,
    cert_der: &[u8],
    name: &str,
) -> TestResult<TlsStream<TcpStream>> {
    let tcp = TcpStream::connect(address(port)).await?;
    // TCP 始终连数字回环地址；name 仅交给 rustls 做真实 SAN 校验，绝不触发 DNS 查询。
    let name = ServerName::try_from(name.to_owned())?;
    // 握手预算放宽到 10 s：CI 的 2 核 runner 上大量 4-worker 测试并发，握手本身只需
    // 毫秒级，2 s 的紧上界会在高负载下把调度抖动误判为 `Elapsed` 假失败。W9 上传用例
    // `same_name_upload_avoids_collision_without_overwrite` 在 CI 上即因测试侧 tokio
    // 超时到期而失败，这里统一放宽该组紧预算。
    Ok(tokio::time::timeout(
        Duration::from_secs(10),
        tls_connector(cert_der)?.connect(name, tcp),
    )
    .await??)
}

pub struct HttpReply {
    pub status: u16,
    pub body: String,
    pub headers: String,
}

pub async fn request(
    port: u16,
    cert_der: &[u8],
    method: &str,
    path: &str,
    body: &str,
) -> TestResult<HttpReply> {
    // 外层预算覆盖「握手 + 写请求 + 读响应」，放宽到 15 s 以免在慢 runner 上因调度
    // 抖动误触发 `Elapsed`（真正的超时语义由被测服务端的 3 s 等内部预算断言）。
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut tls = connect_tls(port, cert_der, "127.0.0.1").await?;
        let host = address(port);
        tls.write_all(
            format!(
                "{method} {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nSec-Fetch-Site: same-origin\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len(),
            )
            .as_bytes(),
        )
        .await?;
        let mut raw = Vec::new();
        while !raw.ends_with(b"\r\n\r\n") {
            if raw.len() >= 16_384 {
                return Err(io::Error::other("response headers too large").into());
            }
            raw.push(tls.read_u8().await?);
        }
        let headers = String::from_utf8(raw)?;
        let status = headers
            .split_whitespace()
            .nth(1)
            .ok_or_else(|| io::Error::other("response status missing"))?
            .parse()?;
        let length = headers
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
            .ok_or_else(|| io::Error::other("response length missing"))?
            .1
            .trim()
            .parse::<usize>()?;
        if length > 524_288 {
            return Err(io::Error::other("response body too large for test client").into());
        }
        let mut raw = vec![0; length];
        tls.read_exact(&mut raw).await?;
        Ok(HttpReply {
            status,
            body: String::from_utf8(raw)?,
            headers,
        })
    })
    .await?
}

/// 原始请求：请求行与其后的全部请求头由调用方逐行给出。
///
/// [`raw_request`] 只在末尾补一行 `Content-Length`；`Host`、`Origin`、`Sec-Fetch-Site` 是否出现、出现几次、
/// 取什么值全由 `request_line` 与 `header_lines` 决定，助手不做任何默认填充（[`request`] 则恒带 `Origin`
/// 与 `Sec-Fetch-Site: same-origin`，测不了边界拒绝）。
#[derive(Debug, Clone, Copy)]
pub struct RawRequest<'a> {
    /// 请求行（方法、请求目标、版本），不含行尾 `CRLF`，原样写出。
    pub request_line: &'a str,
    /// 请求头行（不含行尾 `CRLF`），逐行原样写出。
    pub header_lines: &'a [String],
    /// 请求体。
    pub body: &'a [u8],
}

/// 可读又可写的已建立连接：`TLS` 与明文 `TCP` 的公共抽象（`Rust` 的 trait object 只能带一个非自动
/// trait，`AsyncRead + AsyncWrite` 不能直接写成 `dyn`）。
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// 一条已建立的门户连接：`TLS` 或明文 `TCP`，统一成一种类型交给调用方。
pub type Wire = Pin<Box<dyn Stream>>;

/// 连接门户端口，连接本身交给调用方：`cert` 为 `Some` 时走 `TLS`（复用 [`connect_tls`]，`SNI` 与证书
/// 校验照常），为 `None` 时连明文 `TCP`（兼容档）。
///
/// [`raw_request`] 适合「一次写完、读回一条响应」的用例。需要掌握写入节奏的用例——慢体、只发请求头、
/// 分块传输——用本函数拿到连接后自行写入，再用 [`read_http_reply`] 读回响应。
pub async fn connect(port: u16, cert: Option<&[u8]>) -> TestResult<Wire> {
    Ok(match cert {
        Some(cert) => Box::pin(connect_tls(port, cert, "127.0.0.1").await?),
        None => Box::pin(TcpStream::connect(address(port)).await?),
    })
}

/// 在已建立的连接上读回一条响应：逐字节读到响应头结束（不吞响应体），再按 `Content-Length` 读体。
///
/// 没有 `Content-Length` 的响应（如 `204`、`101`）按零长度体处理；`with_body = false` 时一律不读体
/// （`HEAD` 的响应带 `Content-Length` 却没有体）。调用方自行决定外层超时。
pub async fn read_http_reply(
    stream: &mut (impl AsyncRead + Unpin),
    with_body: bool,
) -> TestResult<HttpReply> {
    let mut raw = Vec::new();
    while !raw.ends_with(b"\r\n\r\n") {
        if raw.len() >= 16_384 {
            return Err(io::Error::other("response headers too large").into());
        }
        raw.push(stream.read_u8().await?);
    }
    let headers = String::from_utf8(raw)?;
    let status = headers
        .split_whitespace()
        .nth(1)
        .ok_or_else(|| io::Error::other("response status missing"))?
        .parse()?;
    let length = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
        .map(|(_, value)| value.trim().parse::<usize>())
        .transpose()?
        .unwrap_or(0);
    if length > 524_288 {
        return Err(io::Error::other("response body too large for test client").into());
    }
    let mut raw = vec![0; if with_body { length } else { 0 }];
    stream.read_exact(&mut raw).await?;
    Ok(HttpReply {
        status,
        body: String::from_utf8(raw)?,
        headers,
    })
}

/// 经真实套接字发出一条原始请求并读回响应：`cert` 为 `Some` 时走 `TLS`（复用 [`connect_tls`]，
/// `SNI` 与证书校验照常），为 `None` 时连明文 `TCP`（兼容档）。
///
/// `HEAD` 的响应带 `Content-Length` 却没有体，按无体读取。
pub async fn raw_request(
    port: u16,
    cert: Option<&[u8]>,
    request: &RawRequest<'_>,
) -> TestResult<HttpReply> {
    let mut bytes = request.request_line.as_bytes().to_vec();
    bytes.extend_from_slice(b"\r\n");
    for line in request.header_lines {
        bytes.extend_from_slice(line.as_bytes());
        bytes.extend_from_slice(b"\r\n");
    }
    bytes.extend_from_slice(format!("Content-Length: {}\r\n\r\n", request.body.len()).as_bytes());
    bytes.extend_from_slice(request.body);
    let head_only = request
        .request_line
        .split_whitespace()
        .next()
        .is_some_and(|method| method.eq_ignore_ascii_case("HEAD"));
    // 同 [`request`]：放宽到 15 s，避免慢 runner 上把调度抖动误判为超时。
    tokio::time::timeout(Duration::from_secs(15), async {
        let mut wire = connect(port, cert).await?;
        wire.write_all(&bytes).await?;
        read_http_reply(&mut wire, !head_only).await
    })
    .await?
}

#[cfg(unix)]
pub fn mode(path: &Path) -> io::Result<u32> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(path)?.permissions().mode() & 0o777)
}

pub fn record_metric(name: &str, value: &Value) -> TestResult {
    let directory =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/p1-meta/t011/w2-portal");
    fs::create_dir_all(&directory)?;
    fs::write(directory.join(name), serde_json::to_vec_pretty(value)?)?;
    Ok(())
}
