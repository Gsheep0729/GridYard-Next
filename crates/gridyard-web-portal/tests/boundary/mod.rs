// SPDX-License-Identifier: MIT OR Apache-2.0
//! 路由边界的真实套接字集成测试（规格 `04` §1.4 通用边界与 `Sec-Fetch-Site` 矩阵；Oracle #9 W6 / W7）。
//!
//! 经真实 `TLS` / 明文套接字逐行手写请求头（[`crate::common::raw_request`]），在 `HTTPS` 档与兼容档明文
//! 端口上覆盖：`Host` 伪造 / 缺失 / 重复，`Origin` 缺失 / 不匹配 / 重复，`Sec-Fetch-Site` 在两类路由上的
//! 完整矩阵与重复头，以及全部响应（含 `404` / `405`）的 `no-store` + `nosniff`。
//!
//! 本模块取回的每一条响应都先经 [`send`] 核对恰有一个 `Cache-Control: no-store` 与一个
//! `X-Content-Type-Options: nosniff`，各用例因此只断言状态码与响应体。唯一不经 [`send`] 的是 hyper 在
//! 请求进入路由之前自行拒绝的畸形请求（[`hyper_rejections`]），按派单要求如实记录。

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use gridyard_web_portal::Portal;
use gridyard_web_portal::config::{
    COMPAT_CONFIRMATION_STRING, UPLOAD_FILE_NAME_HEADER, WS_SUBPROTOCOL,
    WS_TOKEN_SUBPROTOCOL_PREFIX,
};
use serde_json::{Value, json};

use crate::common::{HttpReply, Lab, RawRequest, TestResult, address, raw_request};

/// 边界拒绝的规范码（规格 `02` §2.2）：非法或重复的 `Host` / `Origin`、`POST` 与 `/ws` 缺 `Origin`、
/// `Sec-Fetch-Site` 不在放行矩阵。
const BOUNDARY_CODE: &str = "HostOriginForbidden403";
/// `Lab` 配置里除数值回环地址外唯一放行的 `Host` 名称（`host_local_name = "Desk.local"`）。
const LOCAL_NAME: &str = "desk.local";
/// RFC 6455 §1.3 的示例握手密钥：握手只要求 `Sec-WebSocket-Key` 存在。
const WS_SAMPLE_KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
/// `POST /upload` 放行列使用的请求体。
const UPLOAD_CONTENT: &[u8] = b"boundary upload content\n";

// ---------------------------------------------------------------------------
// 请求构造与统一核对
// ---------------------------------------------------------------------------

/// 一档门户的连接参数：`HTTPS` 档带证书，兼容档 `cert = None` 走明文 `TCP`。
#[derive(Clone, Copy)]
struct Tier<'a> {
    /// 实际监听端口（测试里由内核原子分配）。
    port: u16,
    /// `https` / `http`：决定本档放行的 `Origin` 形态。
    scheme: &'static str,
    /// `TLS` 证书 `DER`；`None` = 明文兼容档。
    cert: Option<&'a [u8]>,
}

impl Tier<'_> {
    /// `HTTPS` 档。
    fn https<'a>(port: u16, cert: &'a [u8]) -> Tier<'a> {
        Tier {
            port,
            scheme: "https",
            cert: Some(cert),
        }
    }

    /// 经公共句柄开启兼容档明文监听，回执其档参数。
    async fn compat(portal: &Portal) -> TestResult<Tier<'static>> {
        let status = portal
            .handle()
            .enable_compat_http(COMPAT_CONFIRMATION_STRING)
            .await?;
        Ok(Tier {
            port: status
                .port
                .ok_or_else(|| io::Error::other("compat status carries no port"))?,
            scheme: "http",
            cert: None,
        })
    }

    /// 本档合法的 `Host`：浏览器访问该端口时发送的数值回环地址。
    fn host(&self) -> String {
        address(self.port).to_string()
    }

    /// 本档自己的 `Origin`。
    fn origin(&self) -> String {
        format!("{}://{}", self.scheme, address(self.port))
    }

    /// 同一地址、另一档 `scheme` 的 `Origin`：在本档必须被拒。
    fn other_scheme_origin(&self) -> String {
        let scheme = if self.scheme == "https" {
            "http"
        } else {
            "https"
        };
        format!("{scheme}://{}", address(self.port))
    }

    /// 本档当前 `PIN`（`HTTPS` 档与兼容档各有一个 `PIN` 域）。
    async fn current_pin(&self, portal: &Portal) -> TestResult<String> {
        let handle = portal.handle();
        if self.cert.is_some() {
            Ok(handle.current_pin().await?)
        } else {
            Ok(handle.compat_pin().await?)
        }
    }
}

/// 请求头行：一行一条，原样写出；除构造时给出的行外不做任何默认填充。
#[derive(Clone)]
struct Head(Vec<String>);

impl Head {
    /// 该端口的合法 `Host` + `Connection: close`（读回一条响应后连接即关）。
    fn new(port: u16) -> Self {
        Self(vec![
            format!("Host: {}", address(port)),
            "Connection: close".to_owned(),
        ])
    }

    /// `GET /ws` 的真实握手请求头（`Connection: Upgrade`，故不带 `close`）；令牌子协议由调用方追加。
    fn websocket(port: u16) -> Self {
        Self(vec![
            format!("Host: {}", address(port)),
            "Connection: Upgrade".to_owned(),
            "Upgrade: websocket".to_owned(),
            "Sec-WebSocket-Version: 13".to_owned(),
            format!("Sec-WebSocket-Key: {WS_SAMPLE_KEY}"),
        ])
    }

    fn line(mut self, line: String) -> Self {
        self.0.push(line);
        self
    }

    /// `Origin: <本档 scheme>://127.0.0.1:port`。
    fn origin(self, tier: &Tier<'_>) -> Self {
        self.line(format!("Origin: {}", tier.origin()))
    }

    fn site(self, value: &str) -> Self {
        self.line(format!("Sec-Fetch-Site: {value}"))
    }

    fn bearer(self, token: &str) -> Self {
        self.line(format!("Authorization: Bearer {token}"))
    }

    /// 把 `Host` 行换成给定值（伪造 `Host`）。
    fn host(self, value: &str) -> Self {
        self.replace("host", format!("Host: {value}"))
    }

    fn without_host(self) -> Self {
        self.without("host")
    }

    fn without_origin(self) -> Self {
        self.without("origin")
    }

    fn without(mut self, name: &str) -> Self {
        self.0.retain(|line| !names(line, name));
        self
    }

    fn replace(mut self, name: &str, line: String) -> Self {
        self.0.retain(|line| !names(line, name));
        self.0.insert(0, line);
        self
    }

    fn lines(&self) -> &[String] {
        &self.0
    }
}

/// 请求头行 `line` 的名称是否为 `name`（大小写不敏感）。
fn names(line: &str, name: &str) -> bool {
    line.split_once(':')
        .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(name))
}

/// 响应头 `name` 的全部取值（名称大小写不敏感）。
fn header_values<'a>(headers: &'a str, name: &str) -> Vec<&'a str> {
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim())
        .collect()
}

/// 发出请求并取回响应。**每条**响应先核对恰有一个 `Cache-Control: no-store` 与一个
/// `X-Content-Type-Options: nosniff`（规格 `04` §1.4「响应统一附」）——所以本模块取回的任何响应，含
/// `404` / `405` / `101`，缺头都会在这里失败；各用例只断言状态码与响应体。
async fn send(
    tier: Tier<'_>,
    method: &str,
    path: &str,
    head: &Head,
    body: &[u8],
) -> TestResult<HttpReply> {
    let reply = raw_request(
        tier.port,
        tier.cert,
        &RawRequest {
            request_line: &format!("{method} {path} HTTP/1.1"),
            header_lines: head.lines(),
            body,
        },
    )
    .await?;
    for (name, expected) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
    ] {
        assert_eq!(
            header_values(&reply.headers, name),
            vec![expected],
            "{method} {path} → {}: every response must carry exactly one `{name}: {expected}`\n{}",
            reply.status,
            reply.headers
        );
    }
    Ok(reply)
}

/// 断言状态码（失败消息只带响应头，不带响应体）。
fn expect_status(reply: &HttpReply, status: u16, label: &str) -> TestResult {
    assert_eq!(
        reply.status, status,
        "{label}: expected {status}, got {}\n{}",
        reply.status, reply.headers
    );
    Ok(())
}

/// 断言响应体是 `{"error_code": ..}` 且码为 `code`（失败消息不回显响应体：`/pin` 的成功体里有令牌）。
fn expect_code(reply: &HttpReply, code: &str, label: &str) -> TestResult {
    let body: Value = serde_json::from_str(&reply.body)
        .map_err(|error| io::Error::other(format!("{label}: body is not JSON ({error})")))?;
    assert_eq!(body["error_code"], code, "{label}");
    Ok(())
}

/// 来源被拒的标准形态：`403` + `HostOriginForbidden403`。边界中间件与处理器里的 `forbidden()`
/// （`/authorized`、`/upload`、`/ws`、`/compat` 缺令牌）回的都是它。
fn expect_refused(reply: &HttpReply, label: &str) -> TestResult {
    expect_status(reply, 403, label)?;
    expect_code(reply, BOUNDARY_CODE, label)
}

// ---------------------------------------------------------------------------
// 零副作用的判据
// ---------------------------------------------------------------------------

/// 与「请求有没有改动门户状态」相关的内存计数。不含 `tracked_tasks`：连接任务的登记与注销取决于时序，
/// 与请求是否产生副作用无关。
#[derive(Debug, PartialEq, Eq)]
struct Counters {
    secure_sessions: usize,
    compat_sessions: usize,
    revoked_total: u64,
    in_flight_uploads: usize,
    secure_generation: u64,
    compat_generation: u64,
    failed_attempts: u32,
    locked_until_ms: Option<u64>,
    compat_enabled: bool,
}

impl Counters {
    async fn of(portal: &Portal) -> TestResult<Self> {
        let metrics = portal.test_control().metrics().await?;
        Ok(Self {
            secure_sessions: metrics.secure_sessions,
            compat_sessions: metrics.compat_sessions,
            revoked_total: metrics.revoked_total,
            in_flight_uploads: metrics.in_flight_uploads,
            secure_generation: metrics.secure_generation,
            compat_generation: metrics.compat_generation,
            failed_attempts: metrics.failed_attempts,
            locked_until_ms: metrics.locked_until_ms,
            compat_enabled: metrics.compat_enabled,
        })
    }
}

/// 接收目录下的条目名（排序后）：核对「被拒的请求没有落盘」。
fn listing(dir: &Path) -> TestResult<Vec<String>> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
        .collect::<io::Result<_>>()?;
    names.sort();
    Ok(names)
}

/// 等被丢弃的 `WS` 客户端在服务端注销（外层 2 s 有界）；之后才能断言「没有在线 `WS`」。
async fn wait_no_websockets(portal: &Portal) -> TestResult {
    tokio::time::timeout(Duration::from_secs(2), async {
        while portal.test_control().live_ws() != (0, 0) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| io::Error::other("the dropped WebSocket did not close on the server side"))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// 带凭据路由的 `Sec-Fetch-Site` 矩阵
// ---------------------------------------------------------------------------

/// 某一档上经 `POST /pin` 建立的会话：档参数与一个有效令牌。
#[derive(Clone)]
struct Session<'a> {
    tier: Tier<'a>,
    token: String,
}

/// 经浏览器同源形态的 `POST /pin`（合法 `Origin` + `Sec-Fetch-Site: same-origin`）在本档建立一个会话。
async fn authorize<'a>(portal: &Portal, tier: Tier<'a>) -> TestResult<Session<'a>> {
    let pin = tier.current_pin(portal).await?;
    let head = Head::new(tier.port)
        .origin(&tier)
        .site("same-origin")
        .line("Content-Type: application/json".to_owned());
    let reply = send(
        tier,
        "POST",
        "/pin",
        &head,
        json!({ "pin": pin }).to_string().as_bytes(),
    )
    .await?;
    expect_status(
        &reply,
        200,
        "authorize: POST /pin with valid boundary headers",
    )?;
    let body: Value = serde_json::from_str(&reply.body)?;
    let token = body["token"]
        .as_str()
        .ok_or_else(|| io::Error::other("authorize: pin reply carries no token"))?
        .to_owned();
    Ok(Session { tier, token })
}

/// 带凭据路由（规格 `04` §1.4 矩阵「带凭据」行）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Route {
    Pin,
    Upload,
    Compat,
    Ws,
    Authorized,
}

impl Route {
    /// 路由名（断言消息用）。
    fn label(self) -> &'static str {
        match self {
            Self::Pin => "POST /pin",
            Self::Upload => "POST /upload",
            Self::Compat => "POST /compat",
            Self::Ws => "GET /ws",
            Self::Authorized => "GET /authorized",
        }
    }

    /// 边界放行后处理器给出的状态码：签发令牌 / 落盘回执 / 完成握手升级 / 令牌有效。
    fn pass_status(self) -> u16 {
        match self {
            Self::Ws => 101,
            Self::Authorized => 204,
            _ => 200,
        }
    }
}

/// 一条「凭据有效」的带凭据请求：`/ws` 是真实握手请求；`Origin` 与 `Sec-Fetch-Site` 由调用方按被测列追加。
/// `/compat` 的请求体一旦被处理器接受就会开启明文档，所以它只用于被边界拒绝的列——放行列由 `controls` /
/// `lifecycle` 里同源 `POST /compat` 得到 `200` / `415` / `403` 的既有用例覆盖。
fn credential_request(
    session: &Session<'_>,
    route: Route,
    pin: &str,
    upload_name: &str,
) -> (&'static str, &'static str, Head, Vec<u8>) {
    let tier = session.tier;
    match route {
        Route::Pin => (
            "POST",
            "/pin",
            Head::new(tier.port).line("Content-Type: application/json".to_owned()),
            json!({ "pin": pin }).to_string().into_bytes(),
        ),
        Route::Upload => (
            "POST",
            "/upload",
            Head::new(tier.port)
                .bearer(&session.token)
                .line("Content-Type: application/octet-stream".to_owned())
                .line(format!("{UPLOAD_FILE_NAME_HEADER}: {upload_name}")),
            UPLOAD_CONTENT.to_vec(),
        ),
        Route::Compat => (
            "POST",
            "/compat",
            Head::new(tier.port)
                .bearer(&session.token)
                .line("Content-Type: application/json".to_owned()),
            json!({ "enabled": true, "acknowledgement": COMPAT_CONFIRMATION_STRING })
                .to_string()
                .into_bytes(),
        ),
        Route::Ws => (
            "GET",
            "/ws",
            Head::websocket(tier.port).line(format!(
                "Sec-WebSocket-Protocol: {WS_SUBPROTOCOL}, {WS_TOKEN_SUBPROTOCOL_PREFIX}{}",
                session.token
            )),
            Vec::new(),
        ),
        Route::Authorized => (
            "GET",
            "/authorized",
            Head::new(tier.port).bearer(&session.token),
            Vec::new(),
        ),
    }
}

/// 发出一条预期被边界拒绝的带凭据请求：除 `tweak` 改动的头之外全部合法（含有效凭据），所以只可能死在
/// 边界。核对 `403` + `HostOriginForbidden403`，以及零副作用——本档 `PIN` 未被消费、内存计数未变、
/// 接收目录未变、没有在线 `WS`。
async fn expect_credential_reject(
    portal: &Portal,
    session: &Session<'_>,
    lab: &Lab,
    route: Route,
    label: &str,
    tweak: impl FnOnce(Head) -> Head,
) -> TestResult {
    let pin = session.tier.current_pin(portal).await?;
    let (method, path, head, body) = credential_request(session, route, &pin, "rejected.bin");
    let files = listing(&lab.receive_dir())?;
    let before = Counters::of(portal).await?;
    let reply = send(
        session.tier,
        method,
        path,
        &tweak(head.origin(&session.tier)),
        &body,
    )
    .await?;
    expect_refused(&reply, label)?;
    assert_eq!(
        session.tier.current_pin(portal).await?,
        pin,
        "{label}: the PIN must not be consumed"
    );
    assert_eq!(
        Counters::of(portal).await?,
        before,
        "{label}: in-memory counters must not move"
    );
    assert_eq!(
        listing(&lab.receive_dir())?,
        files,
        "{label}: nothing may reach the receive directory"
    );
    assert_eq!(
        portal.test_control().live_ws(),
        (0, 0),
        "{label}: no WebSocket may be established"
    );
    Ok(())
}

/// 发出一条边界应放行的带凭据请求，并核对处理器确实跑到了——凭据有效时 `403` 只可能来自边界，所以看到
/// `/pin` 签发令牌、`/upload` 落盘、`/ws` 完成升级、`/authorized` 回 `204`，即证明边界放行。
async fn expect_credential_pass(
    portal: &Portal,
    session: &Session<'_>,
    lab: &Lab,
    route: Route,
    site: Option<&str>,
    upload_tag: &str,
    label: &str,
) -> TestResult {
    let pin = session.tier.current_pin(portal).await?;
    let name = format!("boundary-{upload_tag}.bin");
    let (method, path, head, body) = credential_request(session, route, &pin, &name);
    let head = match site {
        Some(site) => head.origin(&session.tier).site(site),
        None => head.origin(&session.tier),
    };
    let reply = send(session.tier, method, path, &head, &body).await?;
    expect_status(&reply, route.pass_status(), label)?;
    match route {
        Route::Pin => {
            let issued: Value = serde_json::from_str(&reply.body).map_err(|error| {
                io::Error::other(format!("{label}: body is not JSON ({error})"))
            })?;
            assert!(
                issued["token"]
                    .as_str()
                    .is_some_and(|token| token.len() == 64),
                "{label}: a fresh 64-hex token is issued"
            );
        }
        Route::Upload => {
            assert_eq!(
                fs::read(lab.receive_dir().join(&name))?,
                body,
                "{label}: the uploaded bytes reach the receive directory"
            );
        }
        Route::Ws => {
            assert_eq!(
                header_values(&reply.headers, "sec-websocket-protocol"),
                vec![WS_SUBPROTOCOL],
                "{label}: the upgrade selects the portal subprotocol"
            );
            wait_no_websockets(portal).await?;
        }
        Route::Authorized => assert!(reply.body.is_empty(), "{label}: 204 carries no body"),
        Route::Compat => return Err(io::Error::other("/compat has no pass column here").into()),
    }
    Ok(())
}

/// ③ / W7：带凭据路由的 `Sec-Fetch-Site` 矩阵（规格 `04` §1.4 表「带凭据」行），在给定的一档上逐路由核对：
/// `none` / `same-site` / `cross-site` → `403` 且零副作用；`same-origin` 放行；头缺失回落 `Origin` 校验
/// （请求带本档合法 `Origin` → 放行）。另钉「`POST` 与 `/ws` 必带 `Origin`」：即使 `Sec-Fetch-Site` 合法，
/// 缺 `Origin` 也是 `403`（`GET /authorized` 不在此列）。
async fn credential_matrix(portal: &Portal, session: &Session<'_>, lab: &Lab) -> TestResult {
    let pass_columns: [(Option<&str>, &str); 2] = [
        (Some("same-origin"), "same-origin"),
        (None, "without-site-header"),
    ];
    for route in [
        Route::Pin,
        Route::Upload,
        Route::Compat,
        Route::Ws,
        Route::Authorized,
    ] {
        for site in ["none", "same-site", "cross-site"] {
            let label = format!("{} Sec-Fetch-Site: {site}", route.label());
            expect_credential_reject(portal, session, lab, route, &label, |head| head.site(site))
                .await?;
        }
        if route != Route::Compat {
            for &(site, tag) in &pass_columns {
                let label = match site {
                    Some(site) => format!("{} Sec-Fetch-Site: {site}", route.label()),
                    None => format!("{} without Sec-Fetch-Site", route.label()),
                };
                expect_credential_pass(portal, session, lab, route, site, tag, &label).await?;
            }
        }
    }
    for route in [Route::Pin, Route::Upload, Route::Compat, Route::Ws] {
        let label = format!("{} without Origin", route.label());
        expect_credential_reject(portal, session, lab, route, &label, |head| {
            head.without_origin().site("same-origin")
        })
        .await?;
    }
    // `Origin` 一旦携带则须精确匹配：带凭据路由上凭据有效也不例外（单条、不重复，所以死因只能是不匹配）。
    for route in [
        Route::Pin,
        Route::Upload,
        Route::Compat,
        Route::Ws,
        Route::Authorized,
    ] {
        let label = format!("{} [mismatched Origin]", route.label());
        expect_credential_reject(portal, session, lab, route, &label, |head| {
            head.without_origin()
                .line("Origin: https://evil.example".to_owned())
                .site("same-origin")
        })
        .await?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 通用边界：`Host`、`Origin`、重复的 `Sec-Fetch-Site`
// ---------------------------------------------------------------------------

/// ① / W6：`Host` 伪造、缺失或重复一律在进入处理器之前被拒（`403` + `HostOriginForbidden403`），带凭据
/// 请求里的 `PIN` 不被消费。每种 `Host` 都以两种请求形态发出：地址栏导航（不带 `Origin`）与除 `Host` 外
/// 全部合法的 `POST /pin`（含正确的 `PIN`）。
async fn host_rules(portal: &Portal, tier: Tier<'_>) -> TestResult {
    let pin = tier.current_pin(portal).await?;
    let body = json!({ "pin": pin }).to_string();
    let before = Counters::of(portal).await?;

    // 对照：本档合法的两种 `Host`（数值回环地址、`<host>.local`，都带本档端口）放行。
    for host in [tier.host(), format!("{LOCAL_NAME}:{}", tier.port)] {
        let reply = send(
            tier,
            "GET",
            "/health",
            &Head::new(tier.port).host(&host).origin(&tier),
            b"",
        )
        .await?;
        expect_status(&reply, 200, &format!("GET /health [Host: {host}]"))?;
    }

    // 「另一端口」取监听端口翻转最低位：不依赖临时端口范围，恒不等于本档端口。
    let other_port = tier.port ^ 1;
    let forged: Vec<(&str, String)> = vec![
        ("a foreign name", format!("evil.example:{other_port}")),
        (
            "a foreign name on this port",
            format!("evil.example:{}", tier.port),
        ),
        ("the .local name without its port", LOCAL_NAME.to_owned()),
        (
            "the .local name on another port",
            format!("{LOCAL_NAME}:{other_port}"),
        ),
        (
            "the loopback address on another port",
            format!("127.0.0.1:{other_port}"),
        ),
        (
            "another loopback address",
            format!("127.0.0.2:{}", tier.port),
        ),
        (
            "localhost, which the allow list does not contain",
            format!("localhost:{}", tier.port),
        ),
        ("an empty value", String::new()),
    ];
    let mut shapes: Vec<(String, Head)> = forged
        .iter()
        .map(|(what, value)| (format!("Host: {what}"), Head::new(tier.port).host(value)))
        .collect();
    shapes.push((
        "Host: missing".to_owned(),
        Head::new(tier.port).without_host(),
    ));
    shapes.push((
        "Host: duplicated (identical valid values)".to_owned(),
        Head::new(tier.port).line(format!("Host: {}", tier.host())),
    ));
    shapes.push((
        "Host: duplicated (valid + forged)".to_owned(),
        Head::new(tier.port).line(format!("Host: evil.example:{other_port}")),
    ));
    for (what, head) in &shapes {
        let reply = send(tier, "GET", "/health", head, b"").await?;
        expect_refused(&reply, &format!("GET /health [{what}]"))?;
        let head = head
            .clone()
            .origin(&tier)
            .site("same-origin")
            .line("Content-Type: application/json".to_owned());
        let reply = send(tier, "POST", "/pin", &head, body.as_bytes()).await?;
        expect_refused(&reply, &format!("POST /pin [{what}]"))?;
    }
    // DNS 重绑定形态：`Host` 与 `Origin` 互相一致、`Sec-Fetch-Site` 也是 `same-origin`，只是都不是本机。
    // 能拦住它的只有 `Host` 白名单。
    let rebound = Head::new(tier.port).host(&format!("evil.example:{other_port}"));
    for (method, path, head) in [
        ("GET", "/health", rebound.clone().site("same-origin")),
        (
            "GET",
            "/authorized",
            rebound
                .clone()
                .line(format!(
                    "Origin: {}://evil.example:{other_port}",
                    tier.scheme
                ))
                .site("same-origin"),
        ),
        (
            "POST",
            "/pin",
            rebound
                .line(format!(
                    "Origin: {}://evil.example:{other_port}",
                    tier.scheme
                ))
                .site("same-origin")
                .line("Content-Type: application/json".to_owned()),
        ),
    ] {
        let reply = send(tier, method, path, &head, body.as_bytes()).await?;
        expect_refused(
            &reply,
            &format!("{method} {path} [DNS-rebinding shape: consistent foreign Host and Origin]"),
        )?;
    }

    assert_eq!(
        tier.current_pin(portal).await?,
        pin,
        "no refused request may consume the PIN"
    );
    assert_eq!(Counters::of(portal).await?, before);
    Ok(())
}

/// ② / W6：`POST` 与 `/ws` 必带 `Origin`——缺失即 `403`，且 `PIN` 未被消费（随后带 `Origin` 的正确 `PIN`
/// → `200`）；携带则须单值精确匹配（不匹配、重复、`null`、`scheme` 不符一律 `403`）。只读路由的 `Origin`
/// 可省略（浏览器对同源 `GET` 不发 `Origin`，`src/panel.js` 的 `restoreSession` 即此形态）→ `200`，携带
/// 则须匹配。
async fn origin_rules(portal: &Portal, tier: Tier<'_>) -> TestResult {
    let pin = tier.current_pin(portal).await?;
    let body = json!({ "pin": pin }).to_string();
    let before = Counters::of(portal).await?;
    let pin_head = |head: Head| head.line("Content-Type: application/json".to_owned());

    for (what, head) in [
        (
            "no Origin, Sec-Fetch-Site: same-origin",
            Head::new(tier.port).site("same-origin"),
        ),
        (
            "no Origin, Sec-Fetch-Site: none",
            Head::new(tier.port).site("none"),
        ),
        ("no Origin, no Sec-Fetch-Site", Head::new(tier.port)),
    ] {
        let label = format!("POST /pin [{what}]");
        let reply = send(tier, "POST", "/pin", &pin_head(head), body.as_bytes()).await?;
        expect_refused(&reply, &label)?;
        assert_eq!(
            tier.current_pin(portal).await?,
            pin,
            "{label}: the PIN must not be consumed"
        );
        assert_eq!(
            Counters::of(portal).await?,
            before,
            "{label}: in-memory counters must not move"
        );
    }

    let mismatches: Vec<(&str, String)> = vec![
        ("a foreign site", "https://evil.example".to_owned()),
        (
            "a foreign site with an explicit port",
            "https://evil.example:443".to_owned(),
        ),
        ("null, an opaque origin", "null".to_owned()),
        (
            "the other tier's scheme on the same address",
            tier.other_scheme_origin(),
        ),
        ("a trailing slash", format!("{}/", tier.origin())),
        (
            "another loopback address",
            format!("{}://127.0.0.2:{}", tier.scheme, tier.port),
        ),
    ];
    for (what, origin) in &mismatches {
        for path in ["/", "/health", "/panel.js"] {
            let head = Head::new(tier.port).line(format!("Origin: {origin}"));
            let label = format!("GET {path} [Origin: {what}]");
            let reply = send(tier, "GET", path, &head, b"").await?;
            expect_refused(&reply, &label)?;
        }
        let label = format!("POST /pin [Origin: {what}]");
        let head = pin_head(
            Head::new(tier.port)
                .line(format!("Origin: {origin}"))
                .site("same-origin"),
        );
        let reply = send(tier, "POST", "/pin", &head, body.as_bytes()).await?;
        expect_refused(&reply, &label)?;
        assert_eq!(
            tier.current_pin(portal).await?,
            pin,
            "{label}: the PIN must not be consumed"
        );
    }
    // 重复的 `Origin`（两条都合法 / 合法 + 伪造）同 `Host` 一样按「非单值」拒绝。
    for (what, head) in [
        (
            "duplicated, both valid",
            Head::new(tier.port).origin(&tier).origin(&tier),
        ),
        (
            "duplicated, valid + foreign",
            Head::new(tier.port)
                .origin(&tier)
                .line("Origin: https://evil.example".to_owned()),
        ),
    ] {
        let label = format!("GET /health [Origin: {what}]");
        let reply = send(tier, "GET", "/health", &head.clone(), b"").await?;
        expect_refused(&reply, &label)?;
        let label = format!("POST /pin [Origin: {what}]");
        let head = pin_head(head.site("same-origin"));
        let reply = send(tier, "POST", "/pin", &head, body.as_bytes()).await?;
        expect_refused(&reply, &label)?;
    }
    assert_eq!(
        tier.current_pin(portal).await?,
        pin,
        "no refused request may consume the PIN"
    );
    assert_eq!(Counters::of(portal).await?, before);

    // 随后带本档 `Origin` 的正确 `PIN` → `200`：此前的 `403` 没有动过 `PIN`，也没有计入失败次数。
    let head = pin_head(Head::new(tier.port).origin(&tier).site("same-origin"));
    let reply = send(tier, "POST", "/pin", &head, body.as_bytes()).await?;
    expect_status(&reply, 200, "POST /pin [valid Origin] after the refusals")?;

    // 只读路由：HTTPS 的缺失 `Sec-Fetch-Site` 回落允许省略 `Origin`；HTTP 兼容档在该回落分支
    // 必须带本档 `Origin`。显式 `Sec-Fetch-Site` 为 `none` / `same-origin` 时，两档都可省略 `Origin`。
    for path in ["/", "/health", "/panel.js"] {
        for (what, head, expected) in [
            (
                "no Origin, no Sec-Fetch-Site",
                Head::new(tier.port),
                if tier.scheme == "http" { 403 } else { 200 },
            ),
            (
                "valid Origin, no Sec-Fetch-Site",
                Head::new(tier.port).origin(&tier),
                200,
            ),
            (
                "no Origin, Sec-Fetch-Site: none",
                Head::new(tier.port).site("none"),
                200,
            ),
            (
                "no Origin, Sec-Fetch-Site: same-origin",
                Head::new(tier.port).site("same-origin"),
                200,
            ),
            (
                "valid Origin, Sec-Fetch-Site: same-origin",
                Head::new(tier.port).origin(&tier).site("same-origin"),
                200,
            ),
        ] {
            let label = format!("GET {path} [{what}]");
            let reply = send(tier, "GET", path, &head, b"").await?;
            if expected == 200 {
                expect_status(&reply, expected, &label)?;
            } else {
                expect_refused(&reply, &label)?;
            }
        }
    }
    Ok(())
}

/// ③：重复的 `Sec-Fetch-Site`（两条同名头，无论取值是否相同、各自是否合法）→ `403`；带凭据路由上
/// 即使凭据有效也一样，且零副作用。
async fn duplicated_sec_fetch_site(
    portal: &Portal,
    session: &Session<'_>,
    lab: &Lab,
) -> TestResult {
    for (first, second) in [
        ("same-origin", "same-origin"),
        ("same-origin", "none"),
        ("none", "none"),
        ("cross-site", "same-origin"),
    ] {
        let duplicated = |head: Head| head.site(first).site(second);
        let what = format!("Sec-Fetch-Site: {first} + Sec-Fetch-Site: {second}");
        let label = format!("GET /health [{what}]");
        let head = duplicated(Head::new(session.tier.port));
        let reply = send(session.tier, "GET", "/health", &head, b"").await?;
        expect_refused(&reply, &label)?;
        for route in [Route::Pin, Route::Authorized] {
            let label = format!("{} [{what}]", route.label());
            expect_credential_reject(portal, session, lab, route, &label, duplicated).await?;
        }
    }
    Ok(())
}

/// ③ / W7：只读导航 / 静态路由的 `Sec-Fetch-Site` 矩阵（规格 `04` §1.4 表「只读导航/静态」行）：
/// `same-origin` / `none` 放行；HTTP 兼容档在 `Sec-Fetch-Site` 缺失时必须带正确 `Origin` 才放行。
async fn read_only_matrix(tier: Tier<'_>) -> TestResult {
    for path in ["/", "/health", "/panel.js"] {
        for (what, head, allowed) in [
            (
                "no Sec-Fetch-Site, no Origin",
                Head::new(tier.port),
                tier.scheme != "http",
            ),
            (
                "no Sec-Fetch-Site, valid Origin",
                Head::new(tier.port).origin(&tier),
                true,
            ),
            (
                "Sec-Fetch-Site: none",
                Head::new(tier.port).site("none"),
                true,
            ),
            (
                "Sec-Fetch-Site: same-origin",
                Head::new(tier.port).site("same-origin"),
                true,
            ),
            (
                "Sec-Fetch-Site: same-origin + Origin",
                Head::new(tier.port).origin(&tier).site("same-origin"),
                true,
            ),
        ] {
            let label = format!("GET {path} [{what}]");
            let reply = send(tier, "GET", path, &head, b"").await?;
            if allowed {
                expect_status(&reply, 200, &label)?;
            } else {
                expect_refused(&reply, &label)?;
            }
        }
        for site in ["same-site", "cross-site"] {
            let label = format!("GET {path} [Sec-Fetch-Site: {site}]");
            let head = Head::new(tier.port).site(site);
            let reply = send(tier, "GET", path, &head, b"").await?;
            expect_refused(&reply, &label)?;
        }
    }
    let health_head = if tier.scheme == "http" {
        Head::new(tier.port).origin(&tier)
    } else {
        Head::new(tier.port)
    };
    let health = send(tier, "GET", "/health", &health_head, b"").await?;
    assert_eq!(health.body, "ok");
    // `HEAD` 与 `GET` 走同一条边界：响应带 `Content-Length` 却没有体（`raw_request` 对 `HEAD` 不读体）。
    let head = send(tier, "HEAD", "/health", &health_head, b"").await?;
    expect_status(&head, 200, "HEAD /health")?;
    assert_eq!(
        header_values(&head.headers, "content-length"),
        vec!["2"],
        "HEAD /health: the length is what the GET body would have"
    );
    assert!(
        head.body.is_empty(),
        "HEAD /health: the response has no body"
    );
    Ok(())
}

/// ⑤：未知路径 `404` 与未定义方法 `405` 同样经边界中间件返回，带 `no-store` + `nosniff`（由 [`send`]
/// 统一核对）。边界先于路由：这些请求若来源不合规，得到的是 `403` 而不是 `404` / `405`。
async fn routing_failures(tier: Tier<'_>) -> TestResult {
    let port = tier.port;
    let same_origin = Head::new(port).origin(&tier).site("same-origin");
    let missing_site_with_origin = if tier.scheme == "http" {
        Head::new(port).origin(&tier)
    } else {
        Head::new(port)
    };
    for (method, head) in [
        ("GET", missing_site_with_origin.clone()),
        ("GET", Head::new(port).site("none")),
        ("POST", same_origin.clone()),
    ] {
        for path in ["/nowhere", "/health/", "/pin/x"] {
            let label = format!("{method} {path} → 404");
            let reply = send(tier, method, path, &head, b"").await?;
            expect_status(&reply, 404, &label)?;
        }
    }
    for (method, path, head) in [
        ("POST", "/health", same_origin),
        ("GET", "/pin", missing_site_with_origin.clone()),
        ("PUT", "/authorized", Head::new(port).site("same-origin")),
        ("DELETE", "/", missing_site_with_origin.clone()),
        ("OPTIONS", "/panel.js", missing_site_with_origin.clone()),
    ] {
        let label = format!("{method} {path} → 405");
        let reply = send(tier, method, path, &head, b"").await?;
        expect_status(&reply, 405, &label)?;
    }
    for (method, path, head) in [
        ("GET", "/nowhere", Head::new(port).site("cross-site")),
        ("GET", "/nowhere", Head::new(port).host("evil.example:8443")),
        ("POST", "/health", Head::new(port).site("same-origin")),
        ("GET", "/pin", Head::new(port).site("none")),
        ("PUT", "/authorized", Head::new(port).site("none")),
    ] {
        let label = format!("{method} {path} [boundary runs before routing]");
        let reply = send(tier, method, path, &head, b"").await?;
        expect_refused(&reply, &label)?;
    }
    Ok(())
}

/// 派单括注的实测记录（hyper 1.13.1）：hyper 在请求进入路由之前**自行**拒绝的，只有它解析不了的请求
/// （这里用无法解析的请求行与未知版本号两例，`TLS` 与明文端口各发一遍），一律回 `400` 空体。这条响应由
/// hyper 生成、不经边界中间件，因此**不带** `no-store` / `nosniff`——下面如实钉住观察到的形态，它不是
/// 规格要求。派单举的「缺 `Host` 的 HTTP/1.1」实测并不在此列：hyper 不提前拒绝，请求照常进入边界，
/// 由 [`host_rules`] 断言为 `403`。
async fn hyper_rejections(tier: Tier<'_>) -> TestResult {
    for (what, request_line) in [
        ("an unparseable request line", "NOT a request"),
        ("an unknown HTTP version", "GET /health HTTP/1.9"),
    ] {
        let label = format!("{what} on the {} tier", tier.scheme);
        let reply = raw_request(
            tier.port,
            tier.cert,
            &RawRequest {
                request_line,
                header_lines: &[],
                body: b"",
            },
        )
        .await?;
        expect_status(&reply, 400, &label)?;
        for name in ["cache-control", "x-content-type-options"] {
            assert!(
                header_values(&reply.headers, name).is_empty(),
                "{label}: hyper's own error response does not come from the boundary middleware\n{}",
                reply.headers
            );
        }
        assert!(
            reply.body.is_empty(),
            "{label}: hyper's own 400 carries no body"
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

/// ① / Oracle W6：`Host` 伪造、缺失、重复（`HTTPS` 档）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_forgery_missing_or_duplication_is_refused_before_the_handler() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        host_rules(&portal, Tier::https(port, &cert)).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ② / Oracle W6：`Origin` 缺失、不匹配、重复，及只读路由可省略 `Origin`（`HTTPS` 档）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn origin_is_required_for_post_and_must_match_when_present() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        origin_rules(&portal, Tier::https(port, &cert)).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ③ / Oracle W7：只读导航 / 静态路由的 `Sec-Fetch-Site` 矩阵（`HTTPS` 档）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_only_routes_follow_the_sec_fetch_site_matrix() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        read_only_matrix(Tier::https(port, &cert)).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ③ / Oracle W7：带凭据路由（`/pin`、`/upload`、`/compat`、`/ws`、`/authorized`）的 `Sec-Fetch-Site` 矩阵与
/// 重复的 `Sec-Fetch-Site`（`HTTPS` 档）。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn credential_routes_follow_the_sec_fetch_site_matrix() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let https = Tier::https(portal.handle().info().await?.port, &cert);
        let session = authorize(&portal, https).await?;
        credential_matrix(&portal, &session, &lab).await?;
        duplicated_sec_fetch_site(&portal, &session, &lab).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ③：浏览器同源 `GET` 不带 `Origin`（`src/panel.js` 的 `restoreSession` 即此调用）——带有效令牌与
/// `Sec-Fetch-Site: same-origin` 的 `GET /authorized` 必须 `204`；HTTP 兼容档仅在 `Sec-Fetch-Site` 也缺失时
/// 额外要求 `Origin`。`Origin` 一旦携带则须匹配（不匹配 → 边界 `403`）；令牌缺失 / 无效则由处理器裁决。
async fn authorized_without_origin(portal: &Portal, session: &Session<'_>) -> TestResult {
    let tier = session.tier;
    let before = Counters::of(portal).await?;
    let bearer = Head::new(tier.port).bearer(&session.token);
    for (what, head, allowed) in [
        (
            "Sec-Fetch-Site: same-origin, no Origin",
            bearer.clone().site("same-origin"),
            true,
        ),
        (
            "no Sec-Fetch-Site, no Origin",
            bearer.clone(),
            tier.scheme != "http",
        ),
        (
            "no Sec-Fetch-Site + valid Origin",
            bearer.clone().origin(&tier),
            true,
        ),
        (
            "Sec-Fetch-Site: same-origin + valid Origin",
            bearer.clone().origin(&tier).site("same-origin"),
            true,
        ),
    ] {
        let label = format!("GET /authorized [{what}]");
        let reply = send(tier, "GET", "/authorized", &head, b"").await?;
        if allowed {
            expect_status(&reply, 204, &label)?;
            assert!(reply.body.is_empty(), "{label}: 204 carries no body");
        } else {
            expect_refused(&reply, &label)?;
        }
    }
    // 携带 Origin 则须匹配（边界 403，令牌有效也不例外）。
    let label = "GET /authorized [mismatched Origin]";
    let head = bearer
        .line("Origin: https://evil.example".to_owned())
        .site("same-origin");
    let reply = send(tier, "GET", "/authorized", &head, b"").await?;
    expect_refused(&reply, label)?;
    // 令牌缺失 / 不是 64 位 hex：边界放行（`same-origin`，`GET` 不要求 `Origin`），处理器回同一规范码。
    for (what, head) in [
        ("no token", Head::new(tier.port).site("same-origin")),
        (
            "a malformed token",
            Head::new(tier.port)
                .bearer("not-a-token")
                .site("same-origin"),
        ),
    ] {
        let label = format!("GET /authorized [{what}]");
        let reply = send(tier, "GET", "/authorized", &head, b"").await?;
        expect_refused(&reply, &label)?;
    }
    assert_eq!(
        Counters::of(portal).await?,
        before,
        "a token check neither issues nor revokes anything"
    );
    Ok(())
}

/// ③：`GET /authorized` 不带 `Origin` 的真实同源形态在 `HTTPS` 档上回 `204`（见 [`authorized_without_origin`]；
/// 明文端口由 `compat_plaintext_port_applies_the_full_boundary_matrix` 跑同一函数）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn authorized_without_origin_restores_a_valid_session() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let https = Tier::https(portal.handle().info().await?.port, &cert);
        let session = authorize(&portal, https).await?;
        authorized_without_origin(&portal, &session).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ④：兼容档明文端口同样受矩阵约束——派单点名的 `POST /pin` + `Sec-Fetch-Site: cross-site` → `403` +
/// `HostOriginForbidden403`，兼容档自己的 `PIN` 未被消费；随后合法的同源请求 → `200`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compat_plaintext_port_refuses_a_cross_site_pin_post() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let plain = Tier::compat(&portal).await?;
        let pin = plain.current_pin(&portal).await?;
        let body = json!({ "pin": pin }).to_string();
        let same_origin = Head::new(plain.port)
            .origin(&plain)
            .line("Content-Type: application/json".to_owned());
        let before = Counters::of(&portal).await?;
        assert!(before.compat_enabled);

        let label = "compat POST /pin [Sec-Fetch-Site: cross-site]";
        let reply = send(
            plain,
            "POST",
            "/pin",
            &same_origin.clone().site("cross-site"),
            body.as_bytes(),
        )
        .await?;
        expect_refused(&reply, label)?;
        assert_eq!(
            plain.current_pin(&portal).await?,
            pin,
            "{label}: the compat PIN must not be consumed"
        );
        assert_eq!(
            Counters::of(&portal).await?,
            before,
            "{label}: in-memory counters must not move"
        );

        let label = "compat POST /pin [Sec-Fetch-Site: same-origin]";
        let reply = send(
            plain,
            "POST",
            "/pin",
            &same_origin.site("same-origin"),
            body.as_bytes(),
        )
        .await?;
        expect_status(&reply, 200, label)?;
        let metrics = portal.test_control().metrics().await?;
        assert_eq!(metrics.compat_sessions, 1);
        assert_eq!(metrics.failed_attempts, 0);
        Ok(())
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ④（扩展）/ 规格 `04` §1.4「HTTP 兼容档同样适用本矩阵」：在明文端口上跑与 `HTTPS` 档同一套检查——
/// `Host`、`Origin`、两类路由的 `Sec-Fetch-Site` 矩阵、重复头、不带 `Origin` 的 `GET /authorized`、
/// `404` / `405`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compat_plaintext_port_applies_the_full_boundary_matrix() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let result: TestResult = async {
        let plain = Tier::compat(&portal).await?;
        host_rules(&portal, plain).await?;
        origin_rules(&portal, plain).await?;
        read_only_matrix(plain).await?;
        routing_failures(plain).await?;
        let session = authorize(&portal, plain).await?;
        credential_matrix(&portal, &session, &lab).await?;
        authorized_without_origin(&portal, &session).await?;
        duplicated_sec_fetch_site(&portal, &session, &lab).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// ⑤：`404` / `405` 带 `no-store` + `nosniff`，且边界先于路由（`HTTPS` 档；明文端口见上面的兼容档用例）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn not_found_and_method_not_allowed_carry_the_security_headers() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        routing_failures(Tier::https(port, &cert)).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}

/// 派单括注：hyper 在请求进入路由前自行拒绝的畸形请求，如实记录实际状态码（`400`），不硬凑 `403`；
/// `TLS` 与明文端口各验一遍。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_requests_rejected_by_hyper_before_routing_are_recorded_as_is() -> TestResult {
    let lab = Lab::new()?;
    let portal = lab.start().await?;
    let cert = lab.certificate()?;
    let result: TestResult = async {
        let port = portal.handle().info().await?.port;
        hyper_rejections(Tier::https(port, &cert)).await?;
        hyper_rejections(Tier::compat(&portal).await?).await
    }
    .await;
    let stopped = portal.shutdown().await;
    result?;
    stopped?;
    Ok(())
}
