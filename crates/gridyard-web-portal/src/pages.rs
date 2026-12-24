// SPDX-License-Identifier: MIT OR Apache-2.0
//! 门户页（`GET /`）与门户脚本（`GET /panel.js`）——服务端注入的最小可用页面
//! （规格 `04` §1.1、§1.2、§1.5；真实门户前端随 `WP-08` 落地）。
//!
//! - **终点诚实**：页面顶部固定标注「本地桌面端即本次 Web 互传终点」。
//! - **分级指纹**：服务端注入完整 `64-hex` 指纹（`4 行 × 4 组 × 4 字符`，零截断，首 16 / 末 16 高亮）
//!   与首 16 / 末 16 核验输入；客户端比对在 [`PANEL_JS`] 内完成。核验不一致显示
//!   `CertificateFingerprintMismatch`、中断流程并禁用 `PIN` 输入与上传（`WEB-TLS-02`）；未核验会话
//!   全程只标「加密·未核验」，`PIN` 成功**不**升级徽章（`Oracle W2`）。本页面的全部文案不含
//!   「安全」二字。
//! - **HTTP 兼容档**：明文档页面顶部常驻不可自动消失的红 / 琥珀警示条，披露三条风险
//!   （非 Secure Context、明文局域网传输无加密、存在 MITM 与窃听风险），并提供
//!   「立即关闭并切回 HTTPS」的静态入口（指向 `HTTPS` 门户地址；实际关闭须在桌面端或回环对端经
//!   `POST /compat` 完成）。徽章恒为「明文 HTTP · 未加密」。
//! - 页面只提交用户意图（`PIN` / 文件 / 核验输入）并渲染脱敏状态；全部裁决在 `Rust` 后端。
//! - `/` 响应附内容策略（`CSP`）：脚本仅同源、禁止嵌入（`frame-ancestors 'none'`）。

use axum::body::Body;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::Response;
use serde_json::json;

use crate::auth::SessionDomain;
use crate::node::TierState;

/// 门户脚本（同源静态资源，不含任何密钥或会话数据）。
pub const PANEL_JS: &str = include_str!("panel.js");

/// 门户页模板（`__BOOT__` 为服务端注入的 `JSON` 启动数据；`__BADGE__` / `__VERIFY__` / `__COMPAT_BAR__`
/// 按档位替换）。
const INDEX_HTML: &str = include_str!("index.html");

/// 徽章文案：`HTTPS` 且未核验。
const BADGE_UNVERIFIED: &str = "加密·未核验";
/// 徽章文案：明文兼容档。
const BADGE_PLAINTEXT: &str = "明文 HTTP · 未加密";
/// 兼容档警示条（`__HTTPS_URL__` 为「切回 HTTPS」入口）。
const COMPAT_BAR: &str = r#"<aside class="bar bar-compat" id="compat-bar" role="alert">
<strong>警告：当前为明文 HTTP 兼容档</strong>
<ul>
<li>非 Secure Context：浏览器加密接口（<code>crypto.subtle</code>）不可用。</li>
<li>文件与 PIN 以明文在局域网内传输，无加密。</li>
<li>存在中间人（MITM）与窃听风险。</li>
</ul>
<p>本模式最多开启 10 分钟，到点自动关闭。<a id="back-to-https" href="__HTTPS_URL__">切回 HTTPS（关闭兼容档请在桌面端操作）</a></p>
</aside>"#;

fn escape_json_for_script(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        match ch {
            '<' => out.push_str(r"\u003c"),
            '>' => out.push_str(r"\u003e"),
            '&' => out.push_str(r"\u0026"),
            '\u{2028}' => out.push_str(r"\u2028"),
            '\u{2029}' => out.push_str(r"\u2029"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_html_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// `/`：按档位渲染门户页（`HTTPS` 含指纹核验；兼容档含常驻警示条）。
pub(crate) fn index_response(tier: &TierState) -> Response {
    let https = tier.domain == SessionDomain::Secure;
    let certificate = tier.services.certificate.borrow();
    let fingerprint = &certificate.fingerprint_hex;
    let boundary = tier.boundary();
    let https_url = boundary
        .https_urls
        .first()
        .cloned()
        .unwrap_or_else(|| "https://localhost/".to_owned());
    let fingerprint_html = render_fingerprint(fingerprint);
    let mut boot_obj = serde_json::Map::new();
    boot_obj.insert(
        "mode".to_owned(),
        json!(if https { "https" } else { "http_compat" }),
    );
    boot_obj.insert("fingerprint".to_owned(), json!(fingerprint));
    boot_obj.insert("first16".to_owned(), json!(certificate.first16));
    boot_obj.insert("last16".to_owned(), json!(certificate.last16));
    boot_obj.insert("httpsUrls".to_owned(), json!(boundary.https_urls));
    boot_obj.insert(
        "idleTimeoutMs".to_owned(),
        json!(crate::config::SESSION_IDLE_TIMEOUT_MS.to_string()),
    );
    if !https && let Some(expires_at_ms) = *tier.services.compat_expires_at_ms.borrow() {
        boot_obj.insert(
            "compatExpiresAtMs".to_owned(),
            json!(expires_at_ms.to_string()),
        );
    }
    let boot_text = escape_json_for_script(&serde_json::Value::Object(boot_obj).to_string());
    let compat_bar = COMPAT_BAR.replace("__HTTPS_URL__", &escape_html_attr(&https_url));
    let html = INDEX_HTML
        .replace("__BOOT__", &boot_text)
        .replace(
            "__BADGE__",
            if https { BADGE_UNVERIFIED } else { BADGE_PLAINTEXT },
        )
        .replace("__FINGERPRINT__", &fingerprint_html)
        .replace(
            "__VERIFY_HIDDEN__",
            if https { "" } else { " hidden" },
        )
        .replace(
            "__COMPAT_BAR__",
            if https {
                r#"<aside class="bar bar-compat" id="compat-bar" hidden>
<strong>警告：明文 HTTP 兼容档已开启</strong>
<p>局域网内的其他设备可经明文 HTTP 访问本机。<button id="close-compat" type="button">立即关闭并切回 HTTPS</button></p>
<p id="close-compat-status"></p>
</aside>"#
            } else {
                &compat_bar
            },
        );
    let mut response = Response::new(Body::from(html));
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; img-src data:; connect-src 'self' ws: wss:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// 把 `64-hex` 渲染为 `4 行 × 4 组 × 4 字符`，首 16 与末 16 分别高亮（零截断）。
fn render_fingerprint(fingerprint: &str) -> String {
    let mark = |index: usize, chunk: &str| -> String {
        let class = if index < 16 {
            "fp-a"
        } else if index >= 48 {
            "fp-b"
        } else {
            "fp-m"
        };
        format!("<span class=\"{class}\">{chunk}</span>")
    };
    let mut lines = Vec::with_capacity(4);
    for line in 0..4 {
        let mut groups = Vec::with_capacity(4);
        for group in 0..4 {
            let start = line * 16 + group * 4;
            if let Some(chunk) = fingerprint.get(start..start + 4) {
                groups.push(mark(start, chunk));
            }
        }
        lines.push(format!(
            "<div class=\"fp-line\">{}</div>",
            groups.join("<span class=\"fp-gap\"> </span>")
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_rendered_complete_and_highlighted() {
        let fingerprint: String = (0..64)
            .map(|index| char::from(b"0123456789abcdef"[index % 16]))
            .collect();
        let html = render_fingerprint(&fingerprint);
        assert_eq!(html.matches("fp-line").count(), 4);
        assert_eq!(html.matches("fp-a").count(), 4);
        assert_eq!(html.matches("fp-b").count(), 4);
        assert_eq!(html.matches("fp-m").count(), 8);
        let mut text = String::new();
        let mut rest = html.as_str();
        while let Some(start) = rest.find('>') {
            let after = &rest[start + 1..];
            let Some(end) = after.find('<') else {
                break;
            };
            let piece = &after[..end];
            if piece.len() == 4 {
                text.push_str(piece);
            }
            rest = &after[end..];
        }
        assert_eq!(text, fingerprint);
    }

    #[test]
    fn page_copy_never_claims_safety() {
        for text in [
            INDEX_HTML,
            PANEL_JS,
            BADGE_UNVERIFIED,
            BADGE_PLAINTEXT,
            COMPAT_BAR,
        ] {
            assert!(
                !text.contains("安全"),
                "portal copy must not contain the banned word"
            );
        }
        assert!(INDEX_HTML.contains("本地桌面端即本次 Web 互传终点"));
        assert!(COMPAT_BAR.contains("id=\"compat-bar\""));
        assert!(COMPAT_BAR.contains("切回 HTTPS"));
        assert!(COMPAT_BAR.contains("crypto.subtle"));
        assert!(COMPAT_BAR.contains("明文"));
        assert!(COMPAT_BAR.contains("窃听"));
        assert!(INDEX_HTML.contains("__BOOT__") && INDEX_HTML.contains("__COMPAT_BAR__"));
        assert!(PANEL_JS.contains("CertificateFingerprintMismatch"));
        assert!(PANEL_JS.contains("gridyard-portal.v1"));
        assert!(!INDEX_HTML.contains("\\u5b89\\u5168"));
        // 仅允许运行期 scrubCopy 纵深兜底正则 `/\u5b89\u5168/g` 最多出现一次。
        let escaped_count = PANEL_JS.matches("\\u5b89\\u5168").count();
        assert!(escaped_count <= 1);
        if escaped_count == 1 {
            assert!(PANEL_JS.contains("/\\u5b89\\u5168/g"));
        }
    }

    #[test]
    fn http_compat_boot_uses_http_compat_mode_and_expiry() {
        assert_eq!(
            escape_html_attr("https://127.0.0.1:8443/?a=1&b=\"x\""),
            "https://127.0.0.1:8443/?a=1&amp;b=&quot;x&quot;"
        );
        let dir = crate::testutil::TempDir::new("pages-boot");
        let receive = dir.path().join("recv");
        std::fs::create_dir_all(&receive).expect("mkdir");
        let services = crate::node::Services {
            clock: std::sync::Arc::new(crate::clock::Clock::new()),
            requests: tokio::sync::mpsc::channel(1).0,
            events: tokio::sync::broadcast::channel(1).0,
            ws_events: tokio::sync::broadcast::channel(1).0,
            generation: std::sync::Arc::new(crate::node::GenerationWatch::new(0, 0)),
            uploads: std::sync::Arc::new(crate::node::UploadSlot::new()),
            ws_sessions: std::sync::Arc::new(crate::node::WsSessions::new()),
            receive_dir: std::sync::Arc::new(receive),
            app_data_dir: std::sync::Arc::new(dir.path().to_path_buf()),
            compat_publish_mode: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            certificate: tokio::sync::watch::channel(std::sync::Arc::new(
                crate::node::CertificateView {
                    fingerprint_hex: "0".repeat(64),
                    first16: "0".repeat(16),
                    last16: "0".repeat(16),
                },
            ))
            .0,
            tls_config: tokio::sync::watch::channel(
                crate::tls_cert::load_or_create_identity(
                    dir.path(),
                    None,
                    &[std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
                    Some("test.local"),
                )
                .expect("tls")
                .identity()
                .expect("id")
                .server_config()
                .expect("cfg"),
            )
            .0,
            compat_expires_at_ms: tokio::sync::watch::channel(Some(1_766_200_600_000)).0,
            shutdown: tokio_util::sync::CancellationToken::new(),
            tracker: tokio_util::task::TaskTracker::new(),
            aborts: std::sync::Arc::new(crate::node::TaskAborts::default()),
        };
        let tier = TierState {
            services,
            domain: SessionDomain::Compat,
            boundary: tokio::sync::watch::channel(std::sync::Arc::new(crate::node::Boundary::new(
                "http",
                vec!["127.0.0.1:8080".to_owned()],
                vec!["https://127.0.0.1:8443/".to_owned()],
            )))
            .0,
            listener_stop: tokio_util::sync::CancellationToken::new(),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("rt");
        let resp = index_response(&tier);
        let body = rt
            .block_on(axum::body::to_bytes(resp.into_body(), 2 * 1024 * 1024))
            .expect("body");
        let html = String::from_utf8(body.to_vec()).expect("utf8");
        assert!(html.contains(r#""mode":"http_compat""#));
        assert!(html.contains(r#""compatExpiresAtMs":"1766200600000""#));
        assert!(html.contains(r#"id="compat-bar""#));
        assert!(!html.contains("安全"));
    }
}
