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
const COMPAT_BAR: &str = r#"<aside class="bar bar-compat" role="alert">
<strong>警告：当前为明文 HTTP 兼容档</strong>
<ul>
<li>非 Secure Context：浏览器加密接口（<code>crypto.subtle</code>）不可用。</li>
<li>文件与 PIN 以明文在局域网内传输，无加密。</li>
<li>存在中间人（MITM）与窃听风险。</li>
</ul>
<p>本模式最多开启 10 分钟，到点自动关闭。<a id="back-to-https" href="__HTTPS_URL__">立即关闭并切回 HTTPS</a></p>
</aside>"#;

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
    let boot = json!({
        "mode": if https { "https" } else { "http" },
        "fingerprint": fingerprint,
        "first16": certificate.first16,
        "last16": certificate.last16,
        "httpsUrls": boundary.https_urls,
        "idleTimeoutMs": crate::config::SESSION_IDLE_TIMEOUT_MS.to_string(),
    });
    let boot_text = boot.to_string();
    let compat_bar = COMPAT_BAR.replace("__HTTPS_URL__", &https_url);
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
            "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self' ws: wss:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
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
        assert!(COMPAT_BAR.contains("立即关闭并切回 HTTPS"));
        assert!(COMPAT_BAR.contains("crypto.subtle"));
        assert!(COMPAT_BAR.contains("明文"));
        assert!(COMPAT_BAR.contains("窃听"));
        assert!(INDEX_HTML.contains("__BOOT__") && INDEX_HTML.contains("__COMPAT_BAR__"));
        assert!(PANEL_JS.contains("CertificateFingerprintMismatch"));
        assert!(PANEL_JS.contains("gridyard-portal.v1"));
    }
}
