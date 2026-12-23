// SPDX-License-Identifier: MIT OR Apache-2.0
//! 冻结路由表与 `HTTP` 边界中间件（规格 `04` §1.4、§1.6；`M3A-HTTP-TE-CL-001`）。
//!
//! # 路由表（冻结；其余路径 `404`）
//!
//! | 路由 | 方法 | 类别 | 凭据 | 约束 |
//! | :--- | :--- | :--- | :--- | :--- |
//! | `/` | GET | 只读导航 | 无 | 门户页，服务端注入完整 64-hex 指纹与终点声明 |
//! | `/panel.js` | GET | 静态 | 无 | 门户脚本 |
//! | `/health` | GET | 只读 | 无 | 健康检查，不含敏感信息 |
//! | `/pin` | POST | 带凭据 | `PIN` 请求体 | 体 ≤ `1024 B`、读体超时 `3 s` |
//! | `/authorized` | GET | 带凭据 | Bearer | 令牌有效性检查（`204` / `403` / `401`） |
//! | `/upload` | POST | 带凭据 | Bearer | `Content-Length` 必带且 `1..=4_000_000_000` |
//! | `/ws` | GET（Upgrade） | 带凭据 | 子协议令牌 | WebSocket |
//! | `/compat` | POST | 带凭据 | Bearer | **仅挂载于 HTTPS 路由**，另须 loopback、JSON 与确认串 |
//!
//! # 边界中间件（对全部请求生效，含 `404` / `405`）
//!
//! 1. 全路由拒绝任何 `Transfer-Encoding`（`(has_te && has_cl) || has_te`）→ `400` + `BadRequestTeHeader`
//!    + `Connection: close`，**零消费 PIN**（`hyper 1.x` 在 TE+CL 并存时会剥离 `Content-Length`，仅判
//!      `(has_te && has_cl)` 会被 `/upload TE+CL` 绕过）。
//! 2. `Host` 单值精确匹配（伪造 / 重复 / 缺失 → `403`）。
//! 3. `Origin` 单值精确匹配；`POST` 与 `/ws` 必带（→ `403`）。
//! 4. `Sec-Fetch-Site` 矩阵（`B2-D22`）：带凭据路由仅 `same-origin` 放行；只读导航 / 静态
//!    `same-origin` / `none` 放行；头缺失回落 `Origin` 校验。HTTP 兼容档在此回落时只读路由也必须带 `Origin`。
//! 5. 所有响应统一附 `Cache-Control: no-store` 与 `x-content-type-options: nosniff`。
//!
//! # 请求体边界（`/pin`、`/compat`）
//!
//! `Content-Length > 1024` 预检或流超限 → `413`；读体超时 `3 s` → `408`；流错 → `400`；均附
//! `Connection: close`。`POST /compat` 先验 loopback 对端 + Bearer（`403`）与 `application/json`
//! （`415`），再读体。`axum` 的默认体上限在此整体关闭，统一由本模块的有界读取负责。
//!
//! # 对外 `JSON` 契约（`WP-08` 前端对接点）
//!
//! - 全部 `u64` / `u16` 以**十进制字符串**下发（与 `DEC-021` 的 `u64` 口径一致）。
//! - 错误体恒为 `{"error_code": "<规范码>", "message": "<固定文案>", ...}`，绝不含 `detail`、路径或输入回显。
//! - `POST /pin` 请求体为 `JSON` 对象 `{"pin":"123456","fingerprint_first16":..,"fingerprint_last16":..}`；
//!   兼容裸 6 位数字文本体（等价于不携带核验输入）。
//! - `POST /compat` 请求体为 `{"enabled":true|false,"acknowledgement":"<确认串>"}`（`confirmation` 为别名）。

use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use gridyard_proto::ErrorCode;
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

use crate::auth::{PinOutcome, SessionDomain, TokenStatus, is_six_ascii_digits};
use crate::config::{
    COMPAT_CONFIRMATION_STRING, MAX_SMALL_BODY_BYTES, SESSION_ABSOLUTE_TIMEOUT_MS,
    SESSION_IDLE_TIMEOUT_MS, SMALL_BODY_TIMEOUT_MS,
};
use crate::error::PortalError;
use crate::node::{AuthRequest, PinReply, TierState, ask};
use crate::pages;
use crate::server::Peer;
use crate::upload::upload;
use crate::ws::ws;

/// 构造某一档（`HTTPS` / 兼容档）的路由：兼容档不挂载 `/compat`。
pub(crate) fn build_router(tier: TierState) -> Router {
    let mut router = Router::new()
        .route("/", get(index))
        .route("/panel.js", get(panel_js))
        .route("/health", get(health))
        .route("/pin", post(pin))
        .route("/authorized", get(authorized))
        .route("/upload", post(upload))
        .route("/ws", get(ws));
    if tier.domain == SessionDomain::Secure {
        router = router.route("/compat", post(compat_toggle));
    }
    router
        .layer(middleware::from_fn_with_state(tier.clone(), boundary))
        .layer(DefaultBodyLimit::disable())
        .with_state(tier)
}

// ---------------------------------------------------------------------------
// 边界中间件
// ---------------------------------------------------------------------------

async fn boundary(
    State(tier): State<TierState>,
    request: axum::extract::Request,
    next: Next,
) -> Response {
    let current = tier.boundary();
    if let Some(response) = reject_at_boundary(&current, &request) {
        return response;
    }
    let _tracked_request = tier.services.tracker.token();
    // next.run 可能停在慢体或认证请求：关闭当前监听即确定性丢弃该 HTTP 请求，返回 close 并拆流。
    // 上传半成品和阻塞作业均独占 RAII 守卫，取消不留下裸路径/句柄。
    let mut response = tokio::select! {
        biased;
        _ = tier.services.shutdown.cancelled() => reject(StatusCode::SERVICE_UNAVAILABLE, ErrorCode::IoError, "本地服务已停止", true),
        _ = tier.listener_stop.cancelled() => reject(StatusCode::SERVICE_UNAVAILABLE, ErrorCode::IoError, "本地服务已停止", true),
        response = next.run(request) => response,
    };
    secure_headers(response.headers_mut());
    response
}

/// 判定请求类别：带凭据（`POST /pin`、`POST /compat`、`POST /upload`、`GET /ws`、`GET /authorized`）
/// 或只读导航 / 静态。
fn is_credential_route(method: &axum::http::Method, path: &str) -> bool {
    matches!(path, "/pin" | "/compat" | "/upload" | "/ws" | "/authorized")
        || method == axum::http::Method::POST
}

fn reject_at_boundary(
    boundary: &crate::node::Boundary,
    request: &axum::extract::Request,
) -> Option<Response> {
    let headers = request.headers();
    // 1. M3A-HTTP-TE-CL-001：全路由拒绝任何 Transfer-Encoding，零消费 PIN。
    if headers.contains_key(header::TRANSFER_ENCODING) {
        return Some(reject(
            StatusCode::BAD_REQUEST,
            ErrorCode::BadRequestTeHeader,
            "请求头不合规，连接已关闭",
            true,
        ));
    }
    // 2. Host 单值精确匹配。
    let host = single_header(headers, "host");
    match host {
        Some(host) if boundary.allowed_hosts.iter().any(|allowed| allowed == host) => {}
        _ => {
            return Some(forbidden());
        }
    }
    // 3. Origin 单值精确匹配；POST 与 /ws 必带。
    let is_ws = request.uri().path() == "/ws";
    // HTTP 兼容档在 `Sec-Fetch-Site` 缺失时必须通过 `Origin` 必带回落校验（规格 04 §1.4）；
    // HTTPS 仍按通用矩阵仅要求 POST 与 /ws 必带 Origin。
    let origin_required = is_ws
        || request.method() == axum::http::Method::POST
        || (boundary.scheme == "http" && !headers.contains_key("sec-fetch-site"));
    let origin = match single_header(headers, "origin") {
        Some(origin) => Some(origin),
        None if headers.contains_key(header::ORIGIN) => return Some(forbidden()),
        None => None,
    };
    match origin {
        Some(origin)
            if boundary
                .allowed_origins
                .iter()
                .any(|allowed| allowed == origin) => {}
        Some(_) => return Some(forbidden()),
        None if origin_required => return Some(forbidden()),
        None => {}
    }
    // 4. Sec-Fetch-Site 矩阵（头缺失回落上面的 Origin 校验）。
    let mut values = headers.get_all("sec-fetch-site").iter();
    if let Some(value) = values.next() {
        if values.next().is_some() {
            return Some(forbidden());
        }
        let Ok(value) = value.to_str() else {
            return Some(forbidden());
        };
        let credential = is_credential_route(request.method(), request.uri().path());
        let allowed = value == "same-origin" || (!credential && value == "none");
        if !allowed {
            return Some(forbidden());
        }
    }
    None
}

/// 读取单值请求头：缺失、非 `UTF-8` 或重复一律 `None`（调用方按拒绝处理）。
pub(crate) fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut all = headers.get_all(name).iter();
    let first = all.next()?;
    if all.next().is_some() {
        return None;
    }
    first.to_str().ok()
}

/// 所有响应统一附加的安全头。
fn secure_headers(headers: &mut HeaderMap) {
    headers.insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
}

/// `403` + `HostOriginForbidden403`（文案不含「安全」字样，避免未核验会话出现该词）。
pub(crate) fn forbidden() -> Response {
    reject(
        StatusCode::FORBIDDEN,
        ErrorCode::HostOriginForbidden403,
        "请求来源未通过本地来源校验，已拒绝访问",
        false,
    )
}

/// 以规范码字符串构造错误响应（供 `gridyard-fs-atomic` 等外部来源的码）。
pub(crate) fn reject_code(
    status: StatusCode,
    code: &'static str,
    message: &str,
    close: bool,
) -> Response {
    let mut body = serde_json::Map::new();
    body.insert("error_code".to_owned(), json!(code));
    body.insert("message".to_owned(), json!(message));
    let mut response = (status, Json(serde_json::Value::Object(body))).into_response();
    secure_headers(response.headers_mut());
    if close {
        response.headers_mut().insert(
            header::CONNECTION,
            header::HeaderValue::from_static("close"),
        );
    }
    response
}

/// 固定文案的错误响应；`close = true` 时附 `Connection: close`。
pub(crate) fn reject(status: StatusCode, code: ErrorCode, message: &str, close: bool) -> Response {
    error_response(status, code, message, close, &[])
}

/// 带附加字段的错误响应（`extra` 仅允许下发非敏感的数字 / 布尔）。
pub(crate) fn error_response(
    status: StatusCode,
    code: ErrorCode,
    message: &str,
    close: bool,
    extra: &[(&'static str, serde_json::Value)],
) -> Response {
    let mut body = serde_json::Map::new();
    body.insert("error_code".to_owned(), json!(code.code()));
    body.insert("message".to_owned(), json!(message));
    for (key, value) in extra {
        body.insert((*key).to_owned(), value.clone());
    }
    let mut response = (status, Json(serde_json::Value::Object(body))).into_response();
    secure_headers(response.headers_mut());
    if close {
        response.headers_mut().insert(
            header::CONNECTION,
            header::HeaderValue::from_static("close"),
        );
    }
    response
}

// ---------------------------------------------------------------------------
// 有界请求体读取
// ---------------------------------------------------------------------------

/// 非上传请求体的读取错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyReadError {
    /// 读体超过 `3 s`。
    Timeout,
    /// `Content-Length` 预检或流式超限。
    TooLarge,
    /// 底层流错误。
    Stream,
}

impl BodyReadError {
    fn response(self) -> Response {
        let (status, code, message) = match self {
            Self::Timeout => (
                StatusCode::REQUEST_TIMEOUT,
                ErrorCode::BodyTimeout408,
                "请求超时，连接已关闭",
            ),
            Self::TooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                ErrorCode::BodyTooLarge413,
                "请求内容超过大小限制，已拒绝",
            ),
            Self::Stream => (
                StatusCode::BAD_REQUEST,
                ErrorCode::IoError,
                "请求体读取失败，连接已关闭",
            ),
        };
        reject(status, code, message, true)
    }
}

/// 手动有界读体：上限 `limit` 字节、整体超时 `timeout`；绝不聚合超限数据。
pub(crate) async fn read_bounded_body(
    body: Body,
    limit: usize,
    timeout: Duration,
) -> Result<Vec<u8>, BodyReadError> {
    let read = tokio::time::timeout(timeout, async {
        let mut stream = body.into_data_stream();
        let mut buffer = Vec::with_capacity(limit.min(1024));
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| BodyReadError::Stream)?;
            if chunk.len() > limit.saturating_sub(buffer.len()) {
                return Err(BodyReadError::TooLarge);
            }
            buffer.extend_from_slice(&chunk);
        }
        Ok(buffer)
    })
    .await;
    match read {
        Ok(result) => result,
        Err(_) => Err(BodyReadError::Timeout),
    }
}

/// 单值 `Content-Length`（重复 / 非法 → `None`）。
pub(crate) fn content_length(headers: &HeaderMap) -> Option<u64> {
    single_header(headers, "content-length")?
        .trim()
        .parse::<u64>()
        .ok()
}

/// `Content-Length` 预检：声明长度超过 `MAX_SMALL_BODY_BYTES` 即 `413`。
fn oversize_declared(headers: &HeaderMap) -> Option<Response> {
    content_length(headers)
        .filter(|length| *length > MAX_SMALL_BODY_BYTES as u64)
        .map(|_| BodyReadError::TooLarge.response())
}

/// `Bearer <64-hex>` 解析；缺失、重复、前缀不符或非 64 位 hex 一律 `None`。
pub(crate) fn bearer_token(headers: &HeaderMap) -> Option<[u8; 32]> {
    let value = single_header(headers, "authorization")?;
    let token = value.strip_prefix("Bearer ")?;
    crate::random::parse_hex32(token)
}

/// 单值 `Content-Type` 的媒体类型是否恰为 `mime`（参数忽略，大小写不敏感）。
fn is_media_type(headers: &HeaderMap, mime: &str) -> bool {
    single_header(headers, "content-type")
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case(mime))
}

// ---------------------------------------------------------------------------
// 处理器
// ---------------------------------------------------------------------------

async fn index(State(tier): State<TierState>) -> Response {
    pages::index_response(&tier)
}

async fn panel_js() -> Response {
    (
        [(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("text/javascript; charset=utf-8"),
        )],
        pages::PANEL_JS,
    )
        .into_response()
}

async fn health() -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "ok").into_response()
}

/// `POST /pin` 请求体。
#[derive(Debug, Default, Deserialize)]
struct PinRequest {
    /// 6 位十进制 `ASCII`。
    pin: String,
    /// 核验输入：首 16 位（可省略）。
    #[serde(default)]
    fingerprint_first16: Option<String>,
    /// 核验输入：末 16 位（可省略）。
    #[serde(default)]
    fingerprint_last16: Option<String>,
}

/// 解析 `/pin` 请求体：`JSON` 对象或裸 6 位数字文本。
fn parse_pin_request(bytes: &[u8]) -> Result<(String, Option<(String, String)>), ()> {
    let text = std::str::from_utf8(bytes).map_err(|_| ())?;
    let trimmed = text.trim();
    if is_six_ascii_digits(trimmed) {
        return Ok((trimmed.to_owned(), None));
    }
    let PinRequest {
        pin,
        fingerprint_first16,
        fingerprint_last16,
    } = serde_json::from_slice::<PinRequest>(bytes).map_err(|_| ())?;
    if !is_six_ascii_digits(&pin) {
        return Err(());
    }
    // 空白串视为未携带；只携带一半由 Actor 按不一致处理。
    let clean = |value: Option<String>| -> Option<String> {
        value
            .map(|raw| raw.trim().to_owned())
            .filter(|raw| !raw.is_empty())
    };
    let fingerprint = match (clean(fingerprint_first16), clean(fingerprint_last16)) {
        (None, None) => None,
        (first16, last16) => Some((first16.unwrap_or_default(), last16.unwrap_or_default())),
    };
    Ok((pin, fingerprint))
}

/// 把验证结果映射为响应（`400` / `401` / `423` / `403` / `200`）。
fn pin_outcome_response(tier: &TierState, reply: PinReply) -> Response {
    match reply.outcome {
        PinOutcome::Authorized { verified, .. } => {
            let token = reply.token_hex.unwrap_or_default();
            Json(json!({
                "token": token,
                "verified": verified,
                "session_idle_timeout_ms": SESSION_IDLE_TIMEOUT_MS.to_string(),
                "session_absolute_timeout_ms": SESSION_ABSOLUTE_TIMEOUT_MS.to_string(),
            }))
            .into_response()
        }
        PinOutcome::Malformed => reject(
            StatusCode::BAD_REQUEST,
            ErrorCode::PinInvalidOrWrong,
            "PIN 格式不正确，请输入 6 位数字",
            false,
        ),
        PinOutcome::FingerprintMismatch => fingerprint_mismatch_response(),
        PinOutcome::Wrong { remaining_attempts } => {
            let message = format!("PIN 不正确，还可以尝试 {remaining_attempts} 次");
            error_response(
                StatusCode::UNAUTHORIZED,
                ErrorCode::PinInvalidOrWrong,
                &message,
                false,
                &[("remaining_attempts", json!(remaining_attempts))],
            )
        }
        PinOutcome::Locked { locked_until_ms }
        | PinOutcome::JustLocked {
            locked_until_ms, ..
        } => {
            let now = tier.services.clock.now_ms();
            let retry_seconds = locked_until_ms.saturating_sub(now).div_ceil(1_000);
            let mut response = error_response(
                StatusCode::LOCKED,
                ErrorCode::PinLocked60s,
                "PIN 连续错误 5 次，已锁定 60 秒并作废当前令牌",
                false,
                &[
                    ("locked_until_ms", json!(locked_until_ms.to_string())),
                    ("retry_after_seconds", json!(retry_seconds.to_string())),
                ],
            );
            if let Ok(value) = header::HeaderValue::from_str(&retry_seconds.to_string()) {
                response.headers_mut().insert(header::RETRY_AFTER, value);
            }
            response
        }
    }
}

async fn pin(State(tier): State<TierState>, headers: HeaderMap, body: Body) -> Response {
    if let Some(response) = oversize_declared(&headers) {
        return response;
    }
    let bytes = match read_bounded_body(
        body,
        MAX_SMALL_BODY_BYTES,
        Duration::from_millis(SMALL_BODY_TIMEOUT_MS),
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(error) => return error.response(),
    };
    let Ok((pin_value, fingerprint)) = parse_pin_request(&bytes) else {
        return reject(
            StatusCode::BAD_REQUEST,
            ErrorCode::PinInvalidOrWrong,
            "PIN 格式不正确，请输入 6 位数字",
            false,
        );
    };
    let domain = tier.domain;
    let result = ask(&tier.services.requests, |reply| AuthRequest::VerifyPin {
        domain,
        pin: pin_value,
        fingerprint,
        reply,
    })
    .await;
    match result {
        Ok(Ok(reply)) => pin_outcome_response(&tier, reply),
        Ok(Err(error)) => internal_error_response(error),
        Err(error) => unavailable_response(error),
    }
}

async fn authorized(State(tier): State<TierState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return forbidden();
    };
    let domain = tier.domain;
    let reply = ask(&tier.services.requests, |reply| AuthRequest::CheckToken {
        domain,
        token,
        refresh: true,
        reply,
    })
    .await;
    match reply {
        Ok(reply) => match reply.status {
            TokenStatus::Valid { .. } => StatusCode::NO_CONTENT.into_response(),
            TokenStatus::Expired | TokenStatus::Revoked => session_expired_response(),
        },
        Err(error) => unavailable_response(error),
    }
}

/// `401` + `PortalSessionExpired`。
pub(crate) fn session_expired_response() -> Response {
    reject(
        StatusCode::UNAUTHORIZED,
        ErrorCode::PortalSessionExpired,
        "连接已过期或已被撤销，请重新输入 PIN",
        false,
    )
}

/// `403` + `CertificateFingerprintMismatch`（页面据此中断流程、禁用 PIN 输入与上传）。
pub(crate) fn fingerprint_mismatch_response() -> Response {
    reject(
        StatusCode::FORBIDDEN,
        ErrorCode::CertificateFingerprintMismatch,
        "证书指纹与桌面端显示不一致，连接可能被冒充，已停止",
        false,
    )
}

/// Actor 报告的内部错误 → `500`；`detail` 绝不下发。
pub(crate) fn internal_error_response(error: PortalError) -> Response {
    tracing::warn!(event = "portal.request.internal_error", error = %error);
    reject(
        StatusCode::INTERNAL_SERVER_ERROR,
        ErrorCode::IoError,
        "本地服务暂时不可用，请稍后重试",
        false,
    )
}

/// Actor 不可达（门户已停机）→ `503`。
pub(crate) fn unavailable_response(error: PortalError) -> Response {
    tracing::warn!(event = "portal.request.actor_unavailable", error = %error);
    reject(
        StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::IoError,
        "本地服务暂时不可用，请稍后重试",
        false,
    )
}

/// `POST /compat` 请求体。
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CompatRequest {
    /// `true` = 开启，`false` = 关闭。
    enabled: bool,
    /// 开启时的精确确认串。
    #[serde(default)]
    acknowledgement: Option<String>,
    /// `acknowledgement` 的别名。
    #[serde(default)]
    confirmation: Option<String>,
}

// 在读取请求体或咨询 Actor 前检查实际连接对端与单值 Bearer。
fn compat_credentials(peer: &Peer, headers: &HeaderMap) -> Option<[u8; 32]> {
    peer.0
        .ip()
        .is_loopback()
        .then(|| bearer_token(headers))
        .flatten()
}

async fn compat_toggle(
    State(tier): State<TierState>,
    ConnectInfo(peer): ConnectInfo<Peer>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    // 先验 loopback 对端 + Bearer（403），再验 JSON（415），最后才读体。
    let Some(token) = compat_credentials(&peer, &headers) else {
        return forbidden();
    };
    let reply = ask(&tier.services.requests, |reply| AuthRequest::CheckToken {
        domain: SessionDomain::Secure,
        token,
        refresh: true,
        reply,
    })
    .await;
    match reply {
        Ok(reply) if matches!(reply.status, TokenStatus::Valid { .. }) => {}
        Ok(_) => return forbidden(),
        Err(error) => return unavailable_response(error),
    }
    if !is_media_type(&headers, "application/json") {
        return reject(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            ErrorCode::UnsupportedMedia415,
            "请求内容格式不受支持，已拒绝",
            false,
        );
    }
    if let Some(response) = oversize_declared(&headers) {
        return response;
    }
    let bytes = match read_bounded_body(
        body,
        MAX_SMALL_BODY_BYTES,
        Duration::from_millis(SMALL_BODY_TIMEOUT_MS),
    )
    .await
    {
        Ok(bytes) => bytes,
        Err(error) => return error.response(),
    };
    let Ok(request) = serde_json::from_slice::<CompatRequest>(&bytes) else {
        return reject(
            StatusCode::BAD_REQUEST,
            ErrorCode::HostOriginForbidden403,
            "请求内容格式不正确，已拒绝",
            true,
        );
    };
    let confirmation = request
        .acknowledgement
        .or(request.confirmation)
        .filter(|value| value == COMPAT_CONFIRMATION_STRING);
    let result = ask(&tier.services.requests, |reply| AuthRequest::CompatToggle {
        enable: request.enabled,
        confirmation,
        reply,
    })
    .await;
    match result {
        Ok(Ok(status)) => Json(json!({
            "enabled": status.enabled,
            "port": status.port.map(|port| port.to_string()),
            "expires_at_ms": status.expires_at_ms.map(|value| value.to_string()),
        }))
        .into_response(),
        Ok(Err(error)) => match error.http_status() {
            Some(status) => {
                let message = if status == StatusCode::FORBIDDEN {
                    "请求来源未通过本地来源校验，已拒绝访问"
                } else {
                    "本地服务暂时不可用，请稍后重试"
                };
                reject(status, error.code, message, false)
            }
            None => internal_error_response(error),
        },
        Err(error) => unavailable_response(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compat_gate_requires_loopback_peer_and_single_bearer_before_body() {
        let mut headers = HeaderMap::new();
        let local = Peer("127.0.0.1:0".parse().expect("loopback peer"));
        let remote = Peer("192.168.50.20:0".parse().expect("LAN peer"));
        assert!(compat_credentials(&local, &headers).is_none());
        headers.insert(
            "authorization",
            format!("Bearer {}", "0".repeat(64))
                .parse()
                .expect("header"),
        );
        assert_eq!(compat_credentials(&local, &headers), Some([0; 32]));
        assert!(compat_credentials(&remote, &headers).is_none());
        headers.append(
            "authorization",
            format!("Bearer {}", "1".repeat(64))
                .parse()
                .expect("header"),
        );
        assert!(compat_credentials(&local, &headers).is_none());
    }

    use axum::extract::Request;
    use axum::http::Method;

    fn boundary() -> crate::node::Boundary {
        crate::node::Boundary::new(
            "https",
            vec!["127.0.0.1:8443".to_owned()],
            vec!["https://127.0.0.1:8443".to_owned()],
        )
    }

    fn request(method: Method, path: &str, headers: &[(&'static str, &str)]) -> Request {
        let mut builder = Request::builder().method(method).uri(path);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        builder.body(Body::empty()).expect("request")
    }

    const GOOD: [(&str, &str); 3] = [
        ("host", "127.0.0.1:8443"),
        ("origin", "https://127.0.0.1:8443"),
        ("sec-fetch-site", "same-origin"),
    ];

    #[test]
    fn boundary_accepts_valid_and_rejects_te_host_origin() {
        let boundary = boundary();
        assert!(
            reject_at_boundary(
                &boundary,
                &request(Method::GET, "/health", &[("host", "127.0.0.1:8443")])
            )
            .is_none()
        );
        assert!(reject_at_boundary(&boundary, &request(Method::GET, "/health", &GOOD)).is_none());
        // TE（含 TE+CL 并存）→ 400 + close。
        for extra in [
            vec![("transfer-encoding", "chunked")],
            vec![("transfer-encoding", "chunked"), ("content-length", "6")],
        ] {
            let mut headers: Vec<(&str, &str)> = GOOD.to_vec();
            headers.extend(extra);
            let response = reject_at_boundary(&boundary, &request(Method::POST, "/pin", &headers))
                .expect("rejected");
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
            assert_eq!(response.headers().get(header::CONNECTION).unwrap(), "close");
            assert_eq!(
                response.headers().get(header::CACHE_CONTROL).unwrap(),
                "no-store"
            );
        }
        // Host 伪造 / 缺失 / 重复 → 403。
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(Method::GET, "/health", &[("host", "evil:8443")])
            )
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            reject_at_boundary(&boundary, &request(Method::GET, "/health", &[]))
                .unwrap()
                .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(
                    Method::GET,
                    "/health",
                    &[("host", "127.0.0.1:8443"), ("host", "127.0.0.1:8443")]
                )
            )
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        // Origin 不匹配 / POST 缺失 → 403。
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(
                    Method::POST,
                    "/pin",
                    &[("host", "127.0.0.1:8443"), ("origin", "https://evil")]
                )
            )
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(Method::POST, "/pin", &[("host", "127.0.0.1:8443")])
            )
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(Method::GET, "/ws", &[("host", "127.0.0.1:8443")])
            )
            .unwrap()
            .status(),
            StatusCode::FORBIDDEN
        );
        // 只读路由 Origin 可省略；携带则须匹配。
        assert!(
            reject_at_boundary(
                &boundary,
                &request(Method::GET, "/", &[("host", "127.0.0.1:8443")])
            )
            .is_none()
        );
        assert!(
            reject_at_boundary(
                &boundary,
                &request(
                    Method::GET,
                    "/",
                    &[
                        ("host", "127.0.0.1:8443"),
                        ("origin", "https://127.0.0.1:8443")
                    ]
                )
            )
            .is_none()
        );
    }

    #[test]
    fn compat_requires_origin_when_sec_fetch_site_is_missing() {
        let boundary = crate::node::Boundary::new(
            "http",
            vec!["127.0.0.1:8443".to_owned()],
            vec!["https://127.0.0.1:8443".to_owned()],
        );
        let without_origin = request(Method::GET, "/health", &[("host", "127.0.0.1:8443")]);
        assert_eq!(
            reject_at_boundary(&boundary, &without_origin).map(|response| response.status()),
            Some(StatusCode::FORBIDDEN)
        );

        let with_origin = request(
            Method::GET,
            "/health",
            &[
                ("host", "127.0.0.1:8443"),
                ("origin", "http://127.0.0.1:8443"),
            ],
        );
        assert!(reject_at_boundary(&boundary, &with_origin).is_none());

        let explicit_none = request(
            Method::GET,
            "/health",
            &[("host", "127.0.0.1:8443"), ("sec-fetch-site", "none")],
        );
        assert!(reject_at_boundary(&boundary, &explicit_none).is_none());
    }

    #[test]
    fn sec_fetch_site_matrix() {
        let boundary = boundary();
        let check = |method: Method, path: &str, site: Option<&str>| -> Option<StatusCode> {
            let mut headers: Vec<(&str, &str)> = vec![("host", "127.0.0.1:8443")];
            if let Some(site) = site {
                headers.push(("sec-fetch-site", site));
            }
            if method == Method::POST || path == "/ws" {
                headers.push(("origin", "https://127.0.0.1:8443"));
            }
            reject_at_boundary(&boundary, &request(method, path, &headers))
                .map(|response| response.status())
        };
        // 带凭据路由。
        for (method, path) in [
            (Method::POST, "/pin"),
            (Method::POST, "/compat"),
            (Method::POST, "/upload"),
            (Method::GET, "/ws"),
            (Method::GET, "/authorized"),
        ] {
            assert_eq!(check(method.clone(), path, Some("same-origin")), None);
            assert_eq!(
                check(method.clone(), path, Some("none")),
                Some(StatusCode::FORBIDDEN)
            );
            assert_eq!(
                check(method.clone(), path, Some("same-site")),
                Some(StatusCode::FORBIDDEN)
            );
            assert_eq!(
                check(method.clone(), path, Some("cross-site")),
                Some(StatusCode::FORBIDDEN)
            );
            // 头缺失 → 放行：回落 `Origin` 校验，而 `check` 对 `POST` 与 `/ws` 已附带合法 `Origin`。
            // 规格 `04` §1.4 通用边界：「`Origin` 单值精确匹配，`POST` 与 `/ws` 必带」——`Origin` 只对
            // `POST` 与 `/ws` 必带；`Sec-Fetch-Site` 矩阵「带凭据」一行也只列 `POST /pin`、`POST /compat`、
            // `POST /upload`、`GET /ws`，不含 `GET /authorized`。规格 `02` §2.2 的 `HostOriginForbidden403`
            // 仅由「非法或重复 `Host`/`Origin`、`POST` 与 `/ws` 缺 `Origin`、`Sec-Fetch-Site` 不在放行矩阵、
            // 缺令牌或无 ACK」触发（Oracle #9 W6 / W7 同口径），`GET /authorized` 缺 `Origin` 不在其列。
            // 浏览器对同源 `GET` 不发 `Origin`：`src/panel.js:315` 的 `restoreSession`
            // （`fetch('/authorized', …)`）即此调用，若在此要求 `Origin`，带令牌的页面刷新将恒为 `403`。
            // `/ws` 缺 `Origin` 仍 `403`，见循环后的断言。
            let label = format!("头缺失 {method} {path}");
            assert_eq!(check(method, path, None), None, "{label}");
        }
        // 头缺失且 `Origin` 也缺失：`/ws` 必带 `Origin` → `403`；`GET /authorized` 不要求 `Origin`，边界放行
        // （令牌有效性由处理器裁决）。
        for (path, expected) in [("/ws", Some(StatusCode::FORBIDDEN)), ("/authorized", None)] {
            let status = reject_at_boundary(
                &boundary,
                &request(Method::GET, path, &[("host", "127.0.0.1:8443")]),
            )
            .map(|response| response.status());
            assert_eq!(status, expected, "头缺失且无 Origin GET {path}");
        }
        // `/authorized` 携带 `Origin` 则须精确匹配（单值）。
        assert_eq!(
            reject_at_boundary(
                &boundary,
                &request(
                    Method::GET,
                    "/authorized",
                    &[("host", "127.0.0.1:8443"), ("origin", "https://evil")]
                )
            )
            .map(|response| response.status()),
            Some(StatusCode::FORBIDDEN)
        );
        // 只读导航 / 静态。
        for path in ["/", "/health", "/panel.js"] {
            assert_eq!(check(Method::GET, path, Some("same-origin")), None);
            assert_eq!(check(Method::GET, path, Some("none")), None);
            assert_eq!(
                check(Method::GET, path, Some("same-site")),
                Some(StatusCode::FORBIDDEN)
            );
            assert_eq!(
                check(Method::GET, path, Some("cross-site")),
                Some(StatusCode::FORBIDDEN)
            );
            assert_eq!(check(Method::GET, path, None), None);
        }
        // 重复 Sec-Fetch-Site → 403。
        let duplicated = request(
            Method::GET,
            "/",
            &[
                ("host", "127.0.0.1:8443"),
                ("sec-fetch-site", "same-origin"),
                ("sec-fetch-site", "none"),
            ],
        );
        assert_eq!(
            reject_at_boundary(&boundary, &duplicated).unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn bounded_body_enforces_limit_timeout_and_stream_error() {
        let ok = read_bounded_body(Body::from("hello"), 16, Duration::from_secs(1)).await;
        assert_eq!(ok.as_ref().unwrap().as_slice(), b"hello");
        let stream = futures::stream::iter([
            Ok::<_, std::io::Error>(vec![b'x'; 600]),
            Ok(vec![b'y'; 500]),
        ]);
        let too_large =
            read_bounded_body(Body::from_stream(stream), 1024, Duration::from_secs(1)).await;
        assert_eq!(too_large, Err(BodyReadError::TooLarge));
        let pending = futures::stream::pending::<Result<Vec<u8>, std::io::Error>>();
        let timeout =
            read_bounded_body(Body::from_stream(pending), 1024, Duration::from_millis(30)).await;
        assert_eq!(timeout, Err(BodyReadError::Timeout));
        let broken = futures::stream::once(async { Err::<Vec<u8>, _>(std::io::Error::other("x")) });
        let stream_error =
            read_bounded_body(Body::from_stream(broken), 1024, Duration::from_secs(1)).await;
        assert_eq!(stream_error, Err(BodyReadError::Stream));
        assert_eq!(
            BodyReadError::Timeout.response().status(),
            StatusCode::REQUEST_TIMEOUT
        );
        assert_eq!(
            BodyReadError::TooLarge.response().status(),
            StatusCode::PAYLOAD_TOO_LARGE
        );
        assert_eq!(
            BodyReadError::Stream.response().status(),
            StatusCode::BAD_REQUEST
        );
    }

    #[test]
    fn pin_request_parsing() {
        assert_eq!(
            parse_pin_request(b"123456"),
            Ok(("123456".to_owned(), None))
        );
        assert_eq!(
            parse_pin_request(b" 123456\n"),
            Ok(("123456".to_owned(), None))
        );
        assert_eq!(
            parse_pin_request(
                br#"{"pin":"123456","fingerprint_first16":"ABCD","fingerprint_last16":"ef01"}"#
            ),
            Ok((
                "123456".to_owned(),
                Some(("ABCD".to_owned(), "ef01".to_owned()))
            ))
        );
        assert_eq!(
            parse_pin_request(br#"{"pin":"123456","fingerprint_first16":"  "}"#),
            Ok(("123456".to_owned(), None))
        );
        assert_eq!(
            parse_pin_request(br#"{"pin":"123456","fingerprint_first16":"aaaa"}"#),
            Ok((
                "123456".to_owned(),
                Some(("aaaa".to_owned(), String::new()))
            ))
        );
        for bad in [
            b"12345".as_slice(),
            b"1234567",
            b"12a456",
            b"{}",
            br#"{"pin":"12a456"}"#,
            br#"{"pin":123456}"#,
            b"\xff\xfe",
            b"{",
        ] {
            assert!(parse_pin_request(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn bearer_and_content_length_parsing() {
        let mut headers = HeaderMap::new();
        headers.insert("authorization", "Bearer 00".parse().expect("value"));
        assert!(bearer_token(&headers).is_none());
        headers.insert(
            "authorization",
            format!("Bearer {}", "0".repeat(64)).parse().expect("value"),
        );
        assert_eq!(bearer_token(&headers), Some([0_u8; 32]));
        headers.append("authorization", "Bearer x".parse().expect("value"));
        assert!(bearer_token(&headers).is_none());
        let mut headers = HeaderMap::new();
        headers.insert("content-length", " 42 ".parse().expect("value"));
        assert_eq!(content_length(&headers), Some(42));
        headers.append("content-length", "42".parse().expect("value"));
        assert_eq!(content_length(&headers), None);
    }
}
