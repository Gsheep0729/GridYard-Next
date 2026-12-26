// SPDX-License-Identifier: MIT OR Apache-2.0
//! `WebSocket` 端点 `GET /ws`（规格 `04` §1.4「WebSocket」，`B2-D23`）。
//!
//! - **子协议**：客户端须同时提供 `gridyard-portal.v1` 与恰一个 `gridyard-portal-token.v1.<token>`
//!   （浏览器无法为 `WS` 设自定义头，令牌只能经子协议承载）；服务端只回选 [`WS_SUBPROTOCOL`]，
//!   绝不回显令牌子协议。令牌按前缀解析、`64-hex` 严格校验后查本域令牌表；缺失 / 格式错误返回
//!   `403 HostOriginForbidden403`，已过期 / 已吊销返回 `401 PortalSessionExpired`。日志**绝不**记录
//!   `Sec-WebSocket-Protocol` 原值。
//! - **消息上限**：`max_message_size(4096)` 且单帧同限；超限即拒收并关闭。
//! - **代次变更**：本域 `generation` 一变（显式吊销 / `PIN` 锁定 / 兼容档关闭），旧连接在
//!   `≤ WS_CLOSE_GRACE_MS` 内关闭；会话登记在握手响应之前，Actor 的等待覆盖握手中的连接。
//! - **会话时限**：仅应用层已认证帧（`JSON` 文本帧）刷新滑动闲置；协议层 `ping/pong` 不刷新。
//!   闲置或绝对上限到期后关闭（`1008`）。时限检查只针对新帧，不影响别处进行中的上传。
//! - **下行事件**：服务端推送有界的脱敏 `JSON` 状态事件（会话状态、上传进度、锁定、兼容档），
//!   按作用域过滤——上传类事件只发给持有该令牌的会话，绝不向他 会话披露文件名。

use std::time::Duration;

use axum::extract::State;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::Response;
use tokio::sync::watch;

use crate::auth::{SessionDomain, SessionView, TokenStatus};
use crate::config::{
    SESSION_ABSOLUTE_TIMEOUT_MS, SESSION_IDLE_TIMEOUT_MS, WS_CLOSE_HANDSHAKE_MS,
    WS_MAX_MESSAGE_BYTES, WS_SUBPROTOCOL, WS_TOKEN_SUBPROTOCOL_PREFIX,
};
use crate::node::{
    AuthRequest, CertificateView, Services, TierState, WsRegistration, WsScope, ask,
};
use crate::random::parse_hex32;
use crate::routes::single_header;

/// 关闭码：策略要求（会话失效 / 代次变更 / 非法帧）。
const CLOSE_POLICY: u16 = 1008;
/// 关闭码：不支持的数据类型（二进制帧）。
const CLOSE_UNSUPPORTED: u16 = 1003;
/// 关闭码：服务端离开（停机）。
const CLOSE_GOING_AWAY: u16 = 1001;

/// 解析 `Sec-WebSocket-Protocol`：必须恰含 [`WS_SUBPROTOCOL`] 与一个令牌子协议，其余一律 `None`。
fn parse_subprotocols(value: &str) -> Option<[u8; 32]> {
    let mut token: Option<[u8; 32]> = None;
    let mut saw_protocol = false;
    for item in value.split(',') {
        let item = item.trim();
        if item == WS_SUBPROTOCOL {
            if saw_protocol {
                return None;
            }
            saw_protocol = true;
        } else {
            // 无令牌前缀的未知子协议：`?` 使整个函数返回 None。
            let raw = item.strip_prefix(WS_TOKEN_SUBPROTOCOL_PREFIX)?;
            if token.is_some() {
                return None;
            }
            token = Some(parse_hex32(raw)?);
        }
    }
    if !saw_protocol {
        return None;
    }
    token
}

fn in_scope(scope: &WsScope, token: &[u8; 32], domain: SessionDomain) -> bool {
    match scope {
        WsScope::All => true,
        WsScope::Domain(owner) => *owner == domain,
        WsScope::Session(owner) => owner == token,
    }
}

/// 客户端应用帧：必须是带字符串 `type` 的 `JSON` 对象（≤ [`WS_MAX_MESSAGE_BYTES`]）。
fn is_application_frame(text: &str) -> bool {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(serde_json::Value::Object(object)) => {
            object.get("type").is_some_and(serde_json::Value::is_string)
        }
        _ => false,
    }
}

/// `GET /ws`。
pub(crate) async fn ws(
    State(tier): State<TierState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    // 日志脱敏：绝不记录 Sec-WebSocket-Protocol 原值（其中承载令牌）。
    let Some(protocols) = single_header(&headers, "sec-websocket-protocol") else {
        return crate::routes::forbidden();
    };
    let Some(token) = parse_subprotocols(protocols) else {
        return crate::routes::forbidden();
    };
    let generation = tier.services.generation.subscribe(tier.domain);
    let certificate = tier.services.certificate.subscribe();
    let domain = tier.domain;
    let checked = ask(&tier.services.requests, |reply| AuthRequest::CheckToken {
        domain,
        token,
        refresh: true,
        reply,
    })
    .await;
    let session = match checked {
        Ok(reply) => match reply.status {
            TokenStatus::Valid { .. } => match reply.session {
                Some(session) => session,
                None => return crate::routes::forbidden(),
            },
            TokenStatus::Expired | TokenStatus::Revoked => {
                return crate::routes::session_expired_response();
            }
        },
        Err(error) => return crate::routes::unavailable_response(error),
    };
    // 握手响应之前即登记：Actor 的关闭等待与 TaskTracker 汇合都覆盖握手中的连接。
    let boot = WsSessionBoot {
        services: tier.services.clone(),
        generation,
        certificate,
        domain: tier.domain,
        token,
        registration: tier.services.ws_sessions.register(tier.domain),
        view: session,
    };
    // TaskTracker 凭证在握手响应之前领取并随闭包移动：升级失败时随闭包释放，成功时持到会话结束。
    let tracker_token = tier.services.tracker.token();
    upgrade
        .protocols([WS_SUBPROTOCOL])
        .max_message_size(WS_MAX_MESSAGE_BYTES)
        .max_frame_size(WS_MAX_MESSAGE_BYTES)
        .on_upgrade(move |socket| async move {
            let _tracker_token = tracker_token;
            run_session(socket, boot).await
        })
}

/// 一次 `WS` 会话任务独占的全部资源（在握手响应之前 组装，使登记与 TaskTracker 覆盖握手中的连接）。
struct WsSessionBoot {
    services: Services,
    generation: watch::Receiver<u64>,
    certificate: watch::Receiver<std::sync::Arc<CertificateView>>,
    domain: SessionDomain,
    token: [u8; 32],
    registration: WsRegistration,
    view: SessionView,
}

enum SendOutcome {
    Sent,
    /// 在真正开始写入 `socket.send` 前就已观测到取消或代次变更：流仍完整，可安全发送 Close 帧。
    AbortedBeforeWrite {
        shutdown: bool,
    },
    /// `socket.send` 已开始后才被取消、超时或报错：可能处于半帧态，必须立即拆除，禁止再写。
    StreamTornDown,
}

async fn send_close_frame(socket: &mut WebSocket, close_code: u16) {
    let _ = tokio::time::timeout(
        Duration::from_millis(WS_CLOSE_HANDSHAKE_MS),
        socket.send(Message::Close(Some(CloseFrame {
            code: close_code,
            reason: "portal session ended".into(),
        }))),
    )
    .await;
}

async fn send_frame(
    socket: &mut WebSocket,
    services: &Services,
    generation: &mut watch::Receiver<u64>,
    message: Message,
) -> SendOutcome {
    if services.shutdown.is_cancelled() {
        return SendOutcome::AbortedBeforeWrite { shutdown: true };
    }
    if generation.has_changed().unwrap_or(true) {
        return SendOutcome::AbortedBeforeWrite { shutdown: false };
    }
    tokio::select! {
        biased;
        _ = services.shutdown.cancelled() => SendOutcome::StreamTornDown,
        _ = generation.changed() => SendOutcome::StreamTornDown,
        result = tokio::time::timeout(Duration::from_millis(WS_CLOSE_HANDSHAKE_MS), socket.send(message)) => {
            if matches!(result, Ok(Ok(()))) {
                SendOutcome::Sent
            } else {
                SendOutcome::StreamTornDown
            }
        }
    }
}

async fn run_session(mut socket: WebSocket, boot: WsSessionBoot) {
    let WsSessionBoot {
        services,
        mut generation,
        mut certificate,
        domain,
        token,
        registration,
        mut view,
    } = boot;
    let _registration = registration;
    let mut events = services.ws_events.subscribe();
    let mut close_code = CLOSE_POLICY;
    let initial = format!(
        r#"{{"type":"session","verified":{},"session_idle_timeout_ms":"{}","session_absolute_timeout_ms":"{}"}}"#,
        view.verified, SESSION_IDLE_TIMEOUT_MS, SESSION_ABSOLUTE_TIMEOUT_MS
    );
    match send_frame(
        &mut socket,
        &services,
        &mut generation,
        Message::Text(initial.into()),
    )
    .await
    {
        SendOutcome::Sent => {}
        SendOutcome::AbortedBeforeWrite { shutdown } => {
            if shutdown {
                close_code = CLOSE_GOING_AWAY;
            }
            send_close_frame(&mut socket, close_code).await;
            return;
        }
        SendOutcome::StreamTornDown => return,
    }
    loop {
        let deadline = view
            .last_active_ms
            .saturating_add(SESSION_IDLE_TIMEOUT_MS)
            .min(view.created_ms.saturating_add(SESSION_ABSOLUTE_TIMEOUT_MS));
        tokio::select! {
            biased;
            _ = services.shutdown.cancelled() => {
                close_code = CLOSE_GOING_AWAY;
                break;
            }
            _ = generation.changed() => {
                break;
            }
            changed = certificate.changed(), if domain == SessionDomain::Secure => {
                if changed.is_err() {
                    break;
                }
                view.verified = false;
                let fingerprint = certificate.borrow_and_update().fingerprint_hex.clone();
                let text = serde_json::json!({
                    "type": "certificate_changed",
                    "fingerprint": fingerprint,
                }).to_string();
                // 有界发送；写入前已取消/变代则转入正常 Close 帧，写入中取消则立即拆除。
                match send_frame(&mut socket, &services, &mut generation, Message::Text(text.into())).await {
                    SendOutcome::Sent => {}
                    SendOutcome::AbortedBeforeWrite { shutdown } => {
                        if shutdown {
                            close_code = CLOSE_GOING_AWAY;
                        }
                        break;
                    }
                    SendOutcome::StreamTornDown => return,
                }
            }
            incoming = socket.recv() => match incoming {
                None | Some(Err(_)) => break,
                Some(Ok(Message::Close(_))) => break,
                Some(Ok(Message::Text(text))) => {
                    // 仅应用层已认证帧刷新滑动闲置；协议层 ping/pong 走下面的忽略分支。
                    if !is_application_frame(&text) {
                        break;
                    }
                    let checked = tokio::select! {
                        biased;
                        _ = services.shutdown.cancelled() => return,
                        _ = generation.changed() => return,
                        result = ask(&services.requests, |reply| AuthRequest::CheckToken { domain, token, refresh: true, reply }) => result,
                    };
                    match checked {
                        Ok(reply) => match reply.session {
                            Some(session) => view = session,
                            None => break,
                        },
                        Err(_) => break,
                    }
                }
                Some(Ok(Message::Binary(_))) => {
                    close_code = CLOSE_UNSUPPORTED;
                    break;
                }
                Some(Ok(Message::Ping(_))) | Some(Ok(Message::Pong(_))) => {}
            },
            event = events.recv() => match event {
                Ok(event) if in_scope(&event.scope, &token, domain) => {
                    match send_frame(&mut socket, &services, &mut generation, Message::Text(event.text.into())).await {
                        SendOutcome::Sent => {}
                        SendOutcome::AbortedBeforeWrite { shutdown } => {
                            if shutdown {
                                close_code = CLOSE_GOING_AWAY;
                            }
                            break;
                        }
                        SendOutcome::StreamTornDown => return,
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            _ = services.clock.wait_until(deadline) => {
                // 闲置 / 绝对上限到期：只影响本 WS（新帧），别处进行中的上传不受影响。
                let checked = tokio::select! {
                    biased;
                    _ = services.shutdown.cancelled() => return,
                    _ = generation.changed() => return,
                    result = ask(&services.requests, |reply| AuthRequest::CheckToken { domain, token, refresh: false, reply }) => result,
                };
                match checked {
                    Ok(reply) => match reply.session {
                        Some(session) => view = session,
                        None => break,
                    },
                    Err(_) => break,
                }
            },
        }
    }
    send_close_frame(&mut socket, close_code).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token_protocol(index: u8) -> String {
        format!(
            "{WS_TOKEN_SUBPROTOCOL_PREFIX}{}",
            crate::random::hex_encode(&[index; 32])
        )
    }

    #[test]
    fn subprotocols_require_both_and_exactly_one_token() {
        let token = parse_hex32(&crate::random::hex_encode(&[7_u8; 32])).expect("token");
        assert_eq!(
            parse_subprotocols(&format!("{}, {}", WS_SUBPROTOCOL, token_protocol(7))),
            Some(token)
        );
        assert_eq!(
            parse_subprotocols(&format!("{},{}", token_protocol(7), WS_SUBPROTOCOL)),
            Some(token)
        );
        assert!(parse_subprotocols(WS_SUBPROTOCOL).is_none());
        assert!(parse_subprotocols(&token_protocol(7)).is_none());
        let two_tokens = format!(
            "{WS_SUBPROTOCOL}, {}, {}",
            token_protocol(7),
            token_protocol(8)
        );
        assert!(parse_subprotocols(&two_tokens).is_none());
        let short = format!("{WS_SUBPROTOCOL}, gridyard-portal-token.v1.zzzz");
        assert!(parse_subprotocols(&short).is_none());
        let extra = format!("{WS_SUBPROTOCOL}, other.v9, {}", token_protocol(7));
        assert!(parse_subprotocols(&extra).is_none());
        assert!(parse_subprotocols("").is_none());
    }

    #[test]
    fn application_frames_must_be_json_objects() {
        assert!(is_application_frame(r#"{"type":"ping"}"#));
        assert!(!is_application_frame("ping"));
        assert!(!is_application_frame(r#"["type"]"#));
        assert!(!is_application_frame(r#"{"type":1}"#));
        assert!(!is_application_frame(""));
    }

    #[test]
    fn scope_matching() {
        let token = [9_u8; 32];
        assert!(in_scope(&WsScope::All, &token, SessionDomain::Secure));
        assert!(in_scope(
            &WsScope::Session(token),
            &token,
            SessionDomain::Secure
        ));
        assert!(!in_scope(
            &WsScope::Session([8_u8; 32]),
            &token,
            SessionDomain::Secure
        ));
    }
}
