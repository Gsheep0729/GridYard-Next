// SPDX-License-Identifier: MIT OR Apache-2.0
//! 零依赖脱敏日志层（`WP-06`）。
//!
//! `tracing-subscriber` 未缓存且禁止联网拉取：本模块直接实现 [`tracing::Subscriber`]，把事件格式化为
//! 单行文本并**先脱敏再落盘**。脱敏覆盖（单测逐类样本断言）：
//!
//! - `Sec-WebSocket-Protocol` / `sec-websocket-protocol` 头的值（含 `gridyard-portal-token.v1.<token>`）；
//! - `Authorization: Bearer <token>` 与裸 `Bearer <token>`；
//! - `PIN`（`pin=123456`、`"pin":"123456"`、`PIN 123456` 等形态）与配对 `SAS`；
//! - `256-bit` 令牌与 `TLS Exporter`（敏感字段名命中即整值替换）；
//! - `Ed25519` / `TLS` 私钥（`PEM` 块、`PKCS#8`、私钥 hex 字段）；
//! - 用户主目录绝对路径（`/home/<user>`、`/Users/<user>`、`/root`、`C:\Users\<user>`）。
//!
//! 双保险：事件字段先按**字段名**判定（命中即整值 [`REDACTED`]），再把整行送入 [`redact`] 按**内容
//! 模式**就地抹除，因此即使调用方把秘密拼进了自由文本也不会落盘。

use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span;
use tracing::{Event, Metadata, Subscriber};

/// 敏感值的统一占位文本。
pub const REDACTED: &str = "[REDACTED]";
/// 私钥块的统一占位文本。
pub const REDACTED_PRIVATE_KEY: &str = "[REDACTED PRIVATE KEY]";
/// 用户主目录绝对路径的统一占位文本。
pub const REDACTED_HOME_PATH: &str = "[REDACTED HOME PATH]";
/// 承载令牌的 `WS` 子协议前缀。
const WS_TOKEN_PREFIX: &str = "gridyard-portal-token.v1.";
/// 裸 `GYR1-` 中继邀请整串前缀（误传入日志文本时同样就地抹除）。
const RELAY_INVITE_PREFIX: &str = "GYR1-";
/// `Bearer` 之后凭据的最小长度（更短的按普通词处理）。
const MIN_CREDENTIAL_CHARS: usize = 8;

/// 脱敏日志的落点（文件、内存、系统日志由宿主注入）。
///
/// 实现必须是非阻塞、线程安全的；写入失败的处置由实现决定（吞掉错误，绝不能 `panic`）。
pub trait RedactingLogSink: Send + Sync {
    /// 写入一行已脱敏的日志（不含行尾换行）。
    fn write_line(&self, line: &str);
}

/// 字段名是否敏感（命中即整值替换）。
#[must_use]
pub fn is_sensitive_field(name: &str) -> bool {
    let lower = name.trim().trim_matches('"').to_ascii_lowercase();
    SENSITIVE_FIELDS.contains(&lower.as_str())
        || SENSITIVE_SUFFIXES
            .iter()
            .any(|suffix| lower.ends_with(suffix))
}

/// 全文脱敏：对一行（或一段）文本就地抹除秘密，返回新字符串。
///
/// 幂等：`redact(redact(x)) == redact(x)`。非敏感内容（字节数、`blake3` 根哈希、重试计数、
/// 公钥证书 `PEM`、错误码）原样保留。
#[must_use]
pub fn redact(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        // 1) PEM 块：仅私钥块抹除；公钥 / 证书块原样保留。
        if starts_with_ignore_case(rest, "-----BEGIN ") {
            if let Some(block_end) = pem_block_end(rest) {
                let block = &rest[..block_end];
                out.push_str(if contains_ignore_case(block, "PRIVATE KEY") {
                    REDACTED_PRIVATE_KEY
                } else {
                    block
                });
                rest = &rest[block_end..];
                continue;
            }
            let line_end = line_end(rest);
            if contains_ignore_case(&rest[..line_end], "PRIVATE KEY") {
                // An unterminated private-key block has no trustworthy boundary. Fail closed for
                // the remainder of the event so its body cannot be emitted as ordinary text.
                out.push_str(REDACTED_PRIVATE_KEY);
                rest = "";
                continue;
            }
        }
        // 2) 用户主目录绝对路径。
        if let Some(len) = home_path_len(rest) {
            out.push_str(REDACTED_HOME_PATH);
            rest = &rest[len..];
            continue;
        }
        // 3) 标识符 / 字段名 / `Bearer` / 令牌子协议。
        if is_word_start(rest.as_bytes()[0]) {
            let word_len = word_len(rest);
            let word = &rest[..word_len];
            let after = &rest[word_len..];
            if word_len > WS_TOKEN_PREFIX.len() && starts_with_ignore_case(word, WS_TOKEN_PREFIX) {
                out.push_str(WS_TOKEN_PREFIX);
                out.push_str(REDACTED);
                rest = after;
                continue;
            }
            if word_len > RELAY_INVITE_PREFIX.len()
                && starts_with_ignore_case(word, RELAY_INVITE_PREFIX)
            {
                let payload = &word[RELAY_INVITE_PREFIX.len()..];
                let b64_len = payload
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                    .count();
                if b64_len >= MIN_CREDENTIAL_CHARS {
                    out.push_str(REDACTED);
                    rest = &rest[RELAY_INVITE_PREFIX.len() + b64_len..];
                    continue;
                }
            }
            if word.eq_ignore_ascii_case("bearer")
                && let Some((gap, credential)) = split_bearer_credential(after)
            {
                out.push_str(word);
                out.push_str(&after[..gap]);
                out.push_str(REDACTED);
                rest = &after[gap + credential..];
                continue;
            }
            if is_sensitive_field(word)
                && let Some(assignment) = Assignment::parse(word, after)
            {
                out.push_str(word);
                if assignment.redact_value {
                    out.push_str(&after[..assignment.value_start]);
                    out.push_str(REDACTED);
                    if let Some(quote) = assignment.value_quote {
                        out.push(quote as char);
                    }
                } else {
                    out.push_str(&after[..assignment.consumed]);
                }
                rest = &after[assignment.consumed..];
                continue;
            }
            out.push_str(word);
            rest = after;
            continue;
        }
        // 4) 其余字符原样复制。
        let mut chars = rest.chars();
        if let Some(ch) = chars.next() {
            out.push(ch);
            rest = chars.as_str();
        }
    }
    out
}

/// 整值视为敏感的字段名（小写比较；HTTP 头风格与字段风格等价）。
const SENSITIVE_FIELDS: &[&str] = &[
    "pin",
    "new_pin",
    "old_pin",
    "current_pin",
    "pin_code",
    "one_time_pin",
    "token",
    "token_hex",
    "access_token",
    "session_token",
    "auth_token",
    "coord_token",
    "bearer_token",
    "authorization",
    "proxy_authorization",
    "proxy-authorization",
    "secret",
    "client_secret",
    "secret_key",
    "private_key",
    "privatekey",
    "private-key",
    "pkcs8",
    "pkcs8_der",
    "key_pair",
    "keypair",
    "key_hex",
    "key_der",
    "key_pem",
    "identity_key",
    "identity_key_hex",
    "ed25519_key",
    "signing_key",
    "tls_key",
    "tls_key_pem",
    "tls_key_der",
    "mac",
    "mac_hex",
    "exporter",
    "export_keying_material",
    "sas_exporter",
    "sas",
    "sas_text",
    "sas_code",
    "password",
    "passwd",
    "cookie",
    "set_cookie",
    "sec-websocket-protocol",
    "sec_websocket_protocol",
    "spake2_msg",
    "key_confirm_mac",
    "api_key",
    "ticket_id",
    "invite_code",
];

/// 以这些后缀结尾的字段名同样整值视为敏感。
const SENSITIVE_SUFFIXES: &[&str] = &[
    "_token",
    "-token",
    "_pin",
    "-pin",
    "_secret",
    "-secret",
    "_password",
    "-password",
    "private_key",
    "private-key",
];

/// 允许空白作分隔符的字段名（形如 `PIN 123456`）。
const SPACE_SEPARATED_KEYS: &[&str] = &["pin", "new_pin", "old_pin", "current_pin", "sas"];

/// 取值延伸到整行末尾的字段名（认证头的值含「方案 + 空格 + 凭据」）。
const WHOLE_REST_KEYS: &[&str] = &[
    "authorization",
    "proxy_authorization",
    "proxy-authorization",
];

/// 敏感字段名之后的赋值片段。
struct Assignment {
    /// 值的起始偏移（相对字段名之后的文本）。
    value_start: usize,
    /// 共消耗的字节数（相对字段名之后的文本）。
    consumed: usize,
    /// 值被引号包裹时的引号字节。
    value_quote: Option<u8>,
    /// `false` 表示值已是脱敏占位文本，原样保留（幂等）。
    redact_value: bool,
}

impl Assignment {
    /// 解析 `word` 之后的 `key=value` / `"key":"value"` / `PIN 123456`；不是赋值返回 `None`。
    fn parse(word: &str, after: &str) -> Option<Self> {
        let lower = word.to_ascii_lowercase();
        let space_separated = SPACE_SEPARATED_KEYS.contains(&lower.as_str());
        let whole_rest = WHOLE_REST_KEYS.contains(&lower.as_str());
        let bytes = after.as_bytes();
        let mut idx = 0usize;
        idx += leading_spaces(bytes, idx);
        let gap = idx;
        // JSON 键的闭合引号：`"pin":"…"`。
        if matches!(bytes.get(idx), Some(b'"') | Some(b'\'')) {
            idx += 1;
            idx += leading_spaces(bytes, idx);
        }
        let has_separator = matches!(bytes.get(idx), Some(b'=') | Some(b':'));
        if has_separator {
            idx += 1;
            idx += leading_spaces(bytes, idx);
        } else if !(space_separated && gap > 0) {
            return None;
        }
        let value_quote = match bytes.get(idx) {
            Some(quote @ (b'"' | b'\'')) => {
                idx += 1;
                Some(*quote)
            }
            _ => None,
        };
        let value_start = idx;
        for marker in [REDACTED_PRIVATE_KEY, REDACTED_HOME_PATH, REDACTED] {
            if after[value_start..].starts_with(marker) {
                return Some(Self {
                    value_start,
                    consumed: value_start + marker.len(),
                    value_quote: None,
                    redact_value: false,
                });
            }
        }
        let value_end = value_end(bytes, idx, value_quote, whole_rest);
        if value_end == value_start {
            return None;
        }
        // 空白分隔形式（`PIN 123456`）只在值恰为 6 位数字时判定为秘密，避免误伤 `PIN wrong`。
        if !has_separator && !is_six_digits(&bytes[value_start..value_end]) {
            return None;
        }
        let closed =
            value_quote.is_none_or(|quote| bytes.get(value_end.wrapping_sub(1)) == Some(&quote));
        Some(Self {
            value_start,
            consumed: value_end,
            value_quote: value_quote.filter(|_| closed),
            redact_value: true,
        })
    }
}

fn is_six_digits(bytes: &[u8]) -> bool {
    bytes.len() == 6 && bytes.iter().all(u8::is_ascii_digit)
}

/// 值的结束偏移：引号包裹则到闭合引号（含，引号内空白与结构符不终止）；否则到首个空白 / 结构符 /
/// 引号（认证头的值延伸到行尾）。
fn value_end(bytes: &[u8], start: usize, value_quote: Option<u8>, whole_rest: bool) -> usize {
    let mut idx = start;
    loop {
        match bytes.get(idx) {
            None => return idx,
            // Skip an escaped quote together with its escape, including JSON credentials.
            Some(b'\\') if value_quote.is_some() && idx + 1 < bytes.len() => idx += 2,
            Some(&byte) if Some(byte) == value_quote => return idx + 1,
            Some(b',') | Some(b';') | Some(b')') | Some(b']') | Some(b'}') | Some(b'"')
            | Some(b'\'')
                if value_quote.is_none() =>
            {
                return idx;
            }
            Some(&byte) if byte.is_ascii_whitespace() => {
                if value_quote.is_none() && !(whole_rest && matches!(byte, b' ' | b'\t')) {
                    return idx;
                }
                idx += 1;
            }
            Some(_) => idx += 1,
        }
    }
}

fn leading_spaces(bytes: &[u8], start: usize) -> usize {
    let mut idx = start;
    while matches!(bytes.get(idx), Some(b' ') | Some(b'\t')) {
        idx += 1;
    }
    idx - start
}

/// `Bearer` 之后的（空白长度, 凭据长度）；没有凭据（或已是占位文本）返回 `None`。
fn split_bearer_credential(after: &str) -> Option<(usize, usize)> {
    let gap = leading_spaces(after.as_bytes(), 0);
    if gap == 0 {
        return None;
    }
    let credential = &after[gap..];
    for marker in [REDACTED_PRIVATE_KEY, REDACTED_HOME_PATH, REDACTED] {
        if credential.starts_with(marker) {
            return None;
        }
    }
    let end = value_end(after.as_bytes(), gap, None, false);
    (end - gap >= MIN_CREDENTIAL_CHARS).then_some((gap, end - gap))
}

/// PEM 块的结束偏移（含结尾的 `-----`）；未闭合返回 `None`。
fn pem_block_end(rest: &str) -> Option<usize> {
    let label_start = "-----BEGIN ".len();
    let label_end = rest.get(label_start..)?.find("-----")? + label_start;
    let label = &rest[label_start..label_end];
    if label.contains(['\n', '\r']) {
        return None;
    }
    let footer = format!("-----END {label}-----");
    let end_tag = find_ignore_case(&rest[label_end + 5..], &footer)? + label_end + 5;
    Some(end_tag + footer.len())
}

/// 到行尾（不含换行）的字节数。
fn line_end(rest: &str) -> usize {
    rest.find('\n').unwrap_or(rest.len())
}

/// 主目录路径 token 的长度；不是主目录返回 `None`。
fn home_path_len(rest: &str) -> Option<usize> {
    let prefix_len = if rest.starts_with("/home/") {
        6
    } else if rest.starts_with("/Users/") {
        7
    } else if rest.starts_with("/root") {
        5
    } else if rest.len() >= 9
        && rest.as_bytes()[0].is_ascii_alphabetic()
        && rest[1..3].eq_ignore_ascii_case(":\\")
        && rest[3..9].eq_ignore_ascii_case("users\\")
    {
        9
    } else {
        return None;
    };
    let bytes = rest.as_bytes();
    if prefix_len > 5 {
        // `/home/<user>`、`/Users/<user>`、`C:\Users\<user>`：用户段不得为空（首字符须是名字字符）。
        if !matches!(bytes.get(prefix_len), Some(byte) if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
        {
            return None;
        }
    } else {
        // `/root`：其后必须是路径分隔符、结构符、空白或结尾（排除 `/rootkit`）。
        match bytes.get(prefix_len) {
            None | Some(b'/') | Some(b'"') | Some(b'\'') | Some(b',') | Some(b';') | Some(b')')
            | Some(b']') => {}
            Some(byte) if byte.is_ascii_whitespace() => {}
            Some(_) => return None,
        }
    }
    Some(value_end(bytes, 0, None, false))
}

fn is_word_start(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn word_len(rest: &str) -> usize {
    rest.char_indices()
        .find(|(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.')))
        .map_or(rest.len(), |(idx, _)| idx)
}

fn starts_with_ignore_case(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    bytes.len() >= needle.len() && bytes[..needle.len()].eq_ignore_ascii_case(needle)
}

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    find_ignore_case(haystack, needle).is_some()
}

fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    let bytes = haystack.as_bytes();
    let needle = needle.as_bytes();
    let limit = bytes.len().checked_sub(needle.len())?;
    (0..=limit).find(|&idx| bytes[idx..idx + needle.len()].eq_ignore_ascii_case(needle))
}

/// 事件字段收集器：字段名敏感即整值替换，其余值按内容模式脱敏。
#[derive(Debug, Default)]
struct FieldCollector {
    message: Option<String>,
    fields: Vec<(String, String)>,
}

impl Visit for FieldCollector {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        let rendered = if is_sensitive_field(field.name()) {
            REDACTED.to_owned()
        } else {
            redact(&format_args_value(value))
        };
        if field.name() == "message" {
            self.message = Some(rendered.trim_matches('"').to_owned());
        } else {
            self.fields.push((field.name().to_owned(), rendered));
        }
    }
}

fn format_args_value(value: &dyn fmt::Debug) -> String {
    let mut buffer = String::new();
    // 写入 `String` 永不失败。
    let _ = write!(buffer, "{value:?}");
    buffer
}

/// 零依赖脱敏 `tracing` 订阅者（仅处理事件；不维护 span 层级）。
pub struct RedactingSubscriber {
    sink: Arc<dyn RedactingLogSink>,
    max_level: LevelFilter,
    sequence: AtomicU64,
}

impl RedactingSubscriber {
    /// 以给定落点与最高级别构造（例如 `LevelFilter::INFO`）。
    #[must_use]
    pub fn new(sink: Arc<dyn RedactingLogSink>, max_level: LevelFilter) -> Self {
        Self {
            sink,
            max_level,
            sequence: AtomicU64::new(0),
        }
    }

    /// 安装为进程全局默认订阅者；重复安装返回 [`LoggingError::AlreadyInstalled`]。
    pub fn install_global(self) -> Result<(), LoggingError> {
        tracing::subscriber::set_global_default(self).map_err(|_| LoggingError::AlreadyInstalled)
    }

    /// 把事件格式化为单行文本（先按字段名、再按整行内容脱敏）。
    #[must_use]
    pub fn format_event(&self, event: &Event<'_>) -> String {
        let mut collector = FieldCollector::default();
        event.record(&mut collector);
        let metadata = event.metadata();
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let mut line = String::with_capacity(160);
        // 写入 `String` 永不失败。
        let _ = write!(
            line,
            "{} seq={} {} {}: ",
            unix_time_ms(),
            sequence,
            metadata.level(),
            metadata.target()
        );
        if let Some(message) = &collector.message {
            let _ = write!(line, "{message}");
        }
        for (name, value) in &collector.fields {
            let _ = write!(line, " {name}={value}");
        }
        redact(&line)
    }
}

impl Subscriber for RedactingSubscriber {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= self.max_level
    }

    fn new_span(&self, _attrs: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }

    fn record(&self, _span: &span::Id, _values: &span::Record<'_>) {}

    fn record_follows_from(&self, _span: &span::Id, _follows: &span::Id) {}

    fn event(&self, event: &Event<'_>) {
        let line = self.format_event(event);
        self.sink.write_line(&line);
    }

    fn enter(&self, _span: &span::Id) {}

    fn exit(&self, _span: &span::Id) {}
}

impl fmt::Debug for RedactingSubscriber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedactingSubscriber")
            .field("max_level", &self.max_level)
            .finish_non_exhaustive()
    }
}

/// 日志层错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoggingError {
    /// 进程全局默认订阅者已被安装过。
    AlreadyInstalled,
}

impl fmt::Display for LoggingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyInstalled => {
                f.write_str("a global default trace dispatcher is already installed")
            }
        }
    }
}

impl std::error::Error for LoggingError {}

/// Unix 纪元毫秒（时钟早于纪元时为 `0`）。
#[must_use]
pub fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// 写入标准错误的落点（不经 `eprintln!` 宏，受 `clippy::print_stderr` 约束）。
#[derive(Debug, Clone, Copy, Default)]
pub struct StderrLogSink;

impl RedactingLogSink for StderrLogSink {
    fn write_line(&self, line: &str) {
        use std::io::Write;
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        let _ = stderr.write_all(b"\n");
        let _ = stderr.flush();
    }
}

/// 写入内存缓冲的落点（测试与桌面诊断视图）。
#[derive(Debug, Default)]
pub struct MemoryLogSink {
    lines: Arc<Mutex<Vec<String>>>,
}

impl MemoryLogSink {
    /// 新建空缓冲。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 已写入的行快照。
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        self.lock().clone()
    }

    /// 清空缓冲。
    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> MutexGuard<'_, Vec<String>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl RedactingLogSink for MemoryLogSink {
    fn write_line(&self, line: &str) {
        self.lock().push(line.to_owned());
    }
}

/// 以闭包为落点（宿主接系统日志、文件等）。
pub struct FnLogSink<F>
where
    F: Fn(&str) + Send + Sync,
{
    write: F,
}

impl<F> FnLogSink<F>
where
    F: Fn(&str) + Send + Sync,
{
    /// 以写入闭包构造。
    pub const fn new(write: F) -> Self {
        Self { write }
    }
}

impl<F> RedactingLogSink for FnLogSink<F>
where
    F: Fn(&str) + Send + Sync,
{
    fn write_line(&self, line: &str) {
        (self.write)(line);
    }
}

impl<F> fmt::Debug for FnLogSink<F>
where
    F: Fn(&str) + Send + Sync,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("FnLogSink")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const KEY_HEX: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const PKCS8_PEM: &str =
        "-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIKLj\n-----END PRIVATE KEY-----";
    const CERT_PEM: &str = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----";

    fn t(input: &str) -> String {
        input.replace("{T}", TOKEN).replace("{K}", KEY_HEX)
    }

    #[test]
    fn redacts_websocket_protocol_header_and_subprotocol_token() {
        assert_eq!(
            redact(&t(
                "Sec-WebSocket-Protocol: gridyard-portal.v1, gridyard-portal-token.v1.{T}"
            )),
            "Sec-WebSocket-Protocol: [REDACTED], gridyard-portal-token.v1.[REDACTED]"
        );
        assert_eq!(
            redact(&t(
                r#"headers={"sec-websocket-protocol":"gridyard-portal-token.v1.{T}"}"#
            )),
            r#"headers={"sec-websocket-protocol":"[REDACTED]"}"#
        );
        assert_eq!(
            redact(&t("sec_websocket_protocol=gridyard-portal-token.v1.{T}")),
            "sec_websocket_protocol=[REDACTED]"
        );
        assert_eq!(
            redact(&t(
                r#"protocols=["gridyard-portal.v1", "gridyard-portal-token.v1.{T}"]"#
            )),
            r#"protocols=["gridyard-portal.v1", "gridyard-portal-token.v1.[REDACTED]"]"#
        );
        assert_eq!(
            redact(&t("gridyard-portal-token.v1.{T}")),
            "gridyard-portal-token.v1.[REDACTED]"
        );
    }

    #[test]
    fn redacts_bearer_credentials() {
        assert_eq!(
            redact(&t("Authorization: Bearer {T}")),
            "Authorization: [REDACTED]"
        );
        assert_eq!(
            redact(&t("authorization=Bearer {T}")),
            "authorization=[REDACTED]"
        );
        assert_eq!(
            redact(&t("Proxy-Authorization: Basic dXNlcjpwYXNz")),
            "Proxy-Authorization: [REDACTED]"
        );
        assert_eq!(
            redact(&t("saw bearer {T} on /authorized")),
            "saw bearer [REDACTED] on /authorized"
        );
        assert_eq!(redact(&t("Bearer {T}")), "Bearer [REDACTED]");
        // 过短的普通词不误伤。
        assert_eq!(redact("Bearer token scheme"), "Bearer token scheme");
    }

    #[test]
    fn redacts_coord_credentials() {
        for field in ["auth_token", "coord_token"] {
            let marker = "temporary-coordination-secret";
            assert!(!redact(&format!(r#"{{"{field}":"quoted\"{marker}"}}"#)).contains(marker));
            for line in [
                format!("{field}={marker}"),
                format!(r#"{{"{field}":"{marker}"}}"#),
            ] {
                assert!(!redact(&line).contains(marker));
            }
        }
    }

    #[test]
    fn redacts_pin_in_every_form() {
        assert_eq!(redact("pin=123456"), "pin=[REDACTED]");
        assert_eq!(redact(r#"{"pin":"123456"}"#), r#"{"pin":"[REDACTED]"}"#);
        assert_eq!(redact("PIN 123456 accepted"), "PIN [REDACTED] accepted");
        assert_eq!(redact("new_pin: 654321"), "new_pin: [REDACTED]");
        assert_eq!(redact("x-pin: 123456"), "x-pin: [REDACTED]");
        assert_eq!(
            redact("one_time_pin = \"000000\""),
            "one_time_pin = \"[REDACTED]\""
        );
        // 非敏感的 6 位数字与 PIN 相关计数保留。
        assert_eq!(
            redact("bytes=123456 pin_attempts=2 PIN wrong (4 left)"),
            "bytes=123456 pin_attempts=2 PIN wrong (4 left)"
        );
    }

    #[test]
    fn redacts_private_keys() {
        assert_eq!(redact(PKCS8_PEM), REDACTED_PRIVATE_KEY);
        assert_eq!(
            redact(
                "key: -----BEGIN OPENSSH PRIVATE KEY-----\nb3Blbg\n-----END OPENSSH PRIVATE KEY-----\nafter"
            ),
            "key: [REDACTED PRIVATE KEY]\nafter"
        );
        // 未闭合的私钥块没有可信边界，主体和其后的事件文本必须全部脱敏。
        assert_eq!(
            redact("-----BEGIN ED25519 PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIKLj\nnext"),
            REDACTED_PRIVATE_KEY
        );
        assert_eq!(redact(&t("key_hex={K}")), "key_hex=[REDACTED]");
        assert_eq!(
            redact("pkcs8: 3041020104300506032b657004220420"),
            "pkcs8: [REDACTED]"
        );
        assert_eq!(
            redact(&t("identity_key_hex = {K}")),
            "identity_key_hex = [REDACTED]"
        );
        assert_eq!(
            redact("tls_key_pem=\"-----BEGIN PRIVATE KEY-----\""),
            "tls_key_pem=\"[REDACTED]\""
        );
        // 公钥与证书 PEM 保留。
        assert_eq!(redact(CERT_PEM), CERT_PEM);
    }

    #[test]
    fn truncated_private_key_never_exposes_any_body_or_mismatched_footer() {
        for label in [
            "PRIVATE KEY",
            "ED25519 PRIVATE KEY",
            "RSA PRIVATE KEY",
            "ENCRYPTED PRIVATE KEY",
        ] {
            for suffix in ["", "\n-----END CERTIFICATE-----\nmore-key-body"] {
                let input =
                    format!("prefix -----BEGIN {label}-----\r\nMC4CAQAwBQYDK2VwBCIEIKLj{suffix}");
                let redacted = redact(&input);
                assert_eq!(redacted, format!("prefix {REDACTED_PRIVATE_KEY}"));
                assert!(!redacted.contains("MC4CAQAwBQYDK2VwBCIEIKLj"));
                assert_eq!(redact(&redacted), redacted);
            }
        }
    }

    #[test]
    fn subscriber_does_not_write_unterminated_private_key_body_to_sink() {
        let sink = Arc::new(MemoryLogSink::new());
        let subscriber = RedactingSubscriber::new(sink.clone(), LevelFilter::INFO);
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!(
                "load failed: -----BEGIN ED25519 PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEIKLj\nnext"
            );
        });

        let lines = sink.lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains(REDACTED_PRIVATE_KEY), "{}", lines[0]);
        assert!(
            lines[0].ends_with("load failed: [REDACTED PRIVATE KEY]"),
            "{}",
            lines[0]
        );
    }

    #[test]
    fn redacts_tokens_exporter_and_sas() {
        assert_eq!(redact(&t("token={T}")), "token=[REDACTED]");
        assert_eq!(
            redact(&t(r#"{"token":"{T}"}"#)),
            r#"{"token":"[REDACTED]"}"#
        );
        assert_eq!(
            redact(&t("session_token: {T}")),
            "session_token: [REDACTED]"
        );
        assert_eq!(redact(&t("exporter={T}")), "exporter=[REDACTED]");
        assert_eq!(redact("sas=270005"), "sas=[REDACTED]");
        assert_eq!(redact("sas_text=\"270005\""), "sas_text=\"[REDACTED]\"");
        assert_eq!(redact("sas_exporter=[REDACTED]"), "sas_exporter=[REDACTED]");
    }

    #[test]
    fn redacts_home_directory_paths() {
        assert_eq!(redact("/home/alice/secret.txt"), REDACTED_HOME_PATH);
        assert_eq!(
            redact("receive_dir=/home/alice/docs, ok"),
            "receive_dir=[REDACTED HOME PATH], ok"
        );
        assert_eq!(
            redact("src=/Users/bob/lib.rs)"),
            "src=[REDACTED HOME PATH])"
        );
        assert_eq!(redact("root=/root/x"), "root=[REDACTED HOME PATH]");
        assert_eq!(
            redact(r#"win="C:\Users\carol\docs""#),
            "win=\"[REDACTED HOME PATH]\""
        );
        // 非主目录路径与相似前缀保留。
        assert_eq!(
            redact("/tmp/gridyard-core-42-0/x /rootkit /home/ /rootless"),
            "/tmp/gridyard-core-42-0/x /rootkit /home/ /rootless"
        );
    }

    #[test]
    fn keeps_non_sensitive_content_intact() {
        let line = "blake3_root=af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262 \
                    bytes=1048576 elapsed_ms=12.5 code=DigestMismatch pin_attempts=2 secrets_on_disk=0 \
                    peer_id=9515049071ed913149a80d3bb7891fcd4c6c1e3d14ad878939a80f9b9a91e08c";
        assert_eq!(redact(line), line);
        assert_eq!(redact(""), "");
        assert_eq!(
            redact("配置错误：目标目录不可写"),
            "配置错误：目标目录不可写"
        );
    }

    #[test]
    fn redaction_is_idempotent() {
        for sample in [
            t("Sec-WebSocket-Protocol: gridyard-portal-token.v1.{T}"),
            t("Authorization: Bearer {T}"),
            t("pin=123456"),
            t(r#"{"pin":"123456","attempts":1}"#),
            t(PKCS8_PEM),
            t("key_hex={K}"),
            t("/home/alice/x.txt"),
            t("token=[REDACTED]"),
            t("Bearer [REDACTED]"),
            t("PIN [REDACTED]"),
        ] {
            let once = redact(&sample);
            assert_eq!(redact(&once), once, "not idempotent for {sample:?}");
        }
    }

    #[test]
    fn sensitive_field_matrix() {
        for name in [
            "pin",
            "PIN",
            "new_pin",
            "Token",
            "session_token",
            "Authorization",
            "proxy-authorization",
            "secret",
            "private_key",
            "pkcs8",
            "tls_key_pem",
            "mac_hex",
            "exporter",
            "sas",
            "password",
            "cookie",
            "Sec-WebSocket-Protocol",
            "spake2_msg",
            "\"token\"",
            "x-pin",
            "client_secret",
        ] {
            assert!(is_sensitive_field(name), "{name} must be sensitive");
        }
        for name in [
            "bytes",
            "pin_attempts",
            "error",
            "code",
            "peer_id",
            "session_id",
            "file_index",
            "elapsed_ms",
            "blake3_root",
            "spki_hex",
            "secrets_count",
            "tokens_revoked",
            "pinned",
            "key_name",
        ] {
            assert!(!is_sensitive_field(name), "{name} must not be sensitive");
        }
    }

    #[test]
    fn subscriber_redacts_fields_messages_and_respects_level() {
        let sink = Arc::new(MemoryLogSink::new());
        let subscriber = RedactingSubscriber::new(sink.clone(), LevelFilter::INFO);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                pin = "123456",
                token = TOKEN,
                bytes = 42u64,
                path = "/home/alice/incoming",
                "ws upgrade {} for /home/alice",
                format!("gridyard-portal-token.v1.{TOKEN}")
            );
            tracing::debug!(pin = "123456", "filtered");
            tracing::warn!(error = "DiskFull", key_hex = KEY_HEX, "upload failed");
        });
        let lines = sink.lines();
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].contains(" INFO ") && lines[0].contains(": ws upgrade "),
            "{}",
            lines[0]
        );
        assert!(
            lines[0].ends_with(
                "ws upgrade gridyard-portal-token.v1.[REDACTED] for [REDACTED HOME PATH] \
                 pin=[REDACTED] token=[REDACTED] bytes=42 path=\"[REDACTED HOME PATH]\""
            ),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].ends_with("upload failed error=\"DiskFull\" key_hex=[REDACTED]"),
            "{}",
            lines[1]
        );
        assert!(lines[0].contains("seq=1") && lines[1].contains("seq=2"));
        for line in &lines {
            assert!(!line.contains(TOKEN));
            assert!(!line.contains("123456"));
            assert!(!line.contains(KEY_HEX));
            assert!(!line.contains("/home/alice"));
        }
    }

    #[test]
    fn fn_sink_and_memory_sink_share_the_contract() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let writer = seen.clone();
        let sink = FnLogSink::new(move |line: &str| {
            writer
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(line.to_owned());
        });
        sink.write_line("a");
        sink.write_line("b");
        assert_eq!(
            *seen.lock().unwrap_or_else(PoisonError::into_inner),
            vec!["a".to_owned(), "b".to_owned()]
        );
        let memory = MemoryLogSink::new();
        memory.write_line("x");
        assert_eq!(memory.lines(), vec!["x".to_owned()]);
        memory.clear();
        assert!(memory.lines().is_empty());
    }

    #[test]
    fn unix_time_ms_is_monotonic_non_decreasing() {
        let first = unix_time_ms();
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(unix_time_ms() >= first);
        assert!(first > 1_700_000_000_000);
    }

    #[test]
    fn redacts_relay_invite_ticket_id_and_invite_code_without_hurting_normal_text() {
        for name in ["ticket_id", "TICKET_ID", "invite_code", "INVITE_CODE"] {
            assert!(is_sensitive_field(name), "{name} must be sensitive");
        }
        for name in ["device_name", "relay_addr", "role"] {
            assert!(!is_sensitive_field(name), "{name} must not be sensitive");
        }

        let invite = "GYR1-eyJyZWxheV9hZGRyIjoiMTkyLjE2OC4xLjE6OTA5MCIsInRpY2tldF9pZCI6IjAxMjMifQ";
        let lower_invite = invite.to_ascii_lowercase();
        let samples = [
            (format!("issued {invite}"), format!("issued {REDACTED}")),
            (
                format!("issued {lower_invite}."),
                format!("issued {REDACTED}."),
            ),
            (
                format!(r#"{{"invite":"{invite}"}}"#),
                format!(r#"{{"invite":"{REDACTED}"}}"#),
            ),
            (
                "ticket_id=0123456789abcdef0123456789abcdef".to_owned(),
                format!("ticket_id={REDACTED}"),
            ),
            (
                r#"invite_code="SECRET-CODE-99""#.to_owned(),
                format!(r#"invite_code="{REDACTED}""#),
            ),
        ];
        for (input, expected) in samples {
            let once = redact(&input);
            assert_eq!(once, expected, "input={input}");
            assert_eq!(redact(&once), once, "idempotency failed for {input}");
            assert!(!once.contains(invite));
            assert!(!once.contains("0123456789abcdef0123456789abcdef"));
            assert!(!once.contains("SECRET-CODE-99"));
        }

        let benign = "device_name=室友笔记本 note=normal GYR1-ok peer=abcdef01";
        assert_eq!(redact(benign), benign);

        let sink = Arc::new(MemoryLogSink::new());
        let subscriber = RedactingSubscriber::new(sink.clone(), LevelFilter::INFO);
        tracing::subscriber::with_default(subscriber, || {
            tracing::info!(
                ticket_id = "0123456789abcdef0123456789abcdef",
                invite_code = invite,
                device_name = "AliceLaptop",
                "relay join failed with {invite}"
            );
        });
        let lines = sink.lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("ticket_id=[REDACTED]"), "{}", lines[0]);
        assert!(lines[0].contains("invite_code=[REDACTED]"), "{}", lines[0]);
        assert!(lines[0].contains("relay join failed with [REDACTED]"));
        assert!(lines[0].contains("AliceLaptop"), "{}", lines[0]);
        assert!(!lines[0].contains(invite));
    }
}
