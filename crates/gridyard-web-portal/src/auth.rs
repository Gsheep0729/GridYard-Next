// SPDX-License-Identifier: MIT OR Apache-2.0
//! `PIN` / 逐会话令牌 / 锁定 / 会话时限的纯状态机，以及 `secrets.json` 编解码
//! （规格 `04` §1.3；`03` §2、§7.4）。
//!
//! # 状态机（无锁、无 `I/O`，仅由门户 Actor 独占持有）
//!
//! - 两个**独立域**：[`SessionDomain::Secure`]（`HTTPS`）与 [`SessionDomain::Compat`]（明文兼容档），
//!   各有独立的一次性 `PIN`、独立令牌表、独立失败计数、独立锁定与独立 `generation`。两域的 `PIN` /
//!   令牌互不通用（`Oracle W12`）。
//! - **一次性 `PIN`**：验证成功即消费旧 `PIN` 并换发新 `PIN`（新 ≠ 旧）。非 6 位 `ASCII` 数字按
//!   `Malformed` 拒绝且**不计入**失败次数（对真实 `PIN` 零信息量）。
//! - **分级指纹**：核验输入两者齐全且一致 → 会话 `verified = true`；不携带 → `verified = false`；
//!   携带但不一致（或只携带一半）→ [`PinOutcome::FingerprintMismatch`]，**不消费 `PIN`、不签发令牌、
//!   不计失败**。`verified` 只由此处的核验输入决定，`PIN` 成功本身绝不使徽章升级（`Oracle W2`）。
//! - **5 错锁定**：连续错 `5` 次 → `locked_until = now + 60 s`、`generation + 1`、令牌表清空并换发
//!   新 `PIN`。锁定窗口内即使 `PIN` 正确也被拒（`423`）。到期后失败计数清零。
//! - **会话时限**（`F2` / `DEC-022`）：`15 min` 逐会话滑动闲置（`check_token(refresh = true)` 刷新）
//!   + `12 h` 绝对上限。过期只在**请求开始**处拒绝；上传活动登记只记录完成时刻，不续期新请求，
//!     也不因过期而中断上传；只有 `generation` 变化（显式吊销 / `PIN` 锁定 / 兼容档关闭）才会。
//!
//! # `secrets.json`（全 crate 唯一 `replace_owned_state_file()` 调用点）
//!
//! 只持久化跨重启仍需保持的最小状态：`generation`、`failed_attempts`、`locked_until_ms`（锁定窗口内
//! 重启仍为锁定态，`Oracle W3`）与证书描述（见 [`crate::tls_cert`]）。
//! **`PIN` 永不落盘**：6 位空间仅 `10^6`，无慢 `KDF` 的任何哈希都能被离线穷举，落盘哈希不提供实质
//! 保护，故每次启动直接换发新 `PIN`（桌面端经句柄读取）。**令牌永不落盘**：令牌表纯内存，重启即全部
//! 失效。文件**不含任何兼容档字段**（兼容档开启状态不落库，`03` §3.4）。文件经
//! `replace_owned_state_file()` 原子替换，权限 `0600`；**既存文件在加载时若权限宽于 `0600` 就地
//! 收紧**（与私钥同一纪律，避免「内容未变 → 跳过落盘」把宽权限文件留在磁盘上）。文件缺失 / 损坏 /
//! 版本不符 → 以全新状态启动
//! 并在首次变更时覆盖（内存状态始终是唯一权威；落盘失败只记录脱敏告警，不回滚内存状态）。

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use gridyard_proto::ErrorCode;
use serde::{Deserialize, Serialize};

use crate::config::{
    PIN_LOCK_DURATION_MS, PIN_MAX_FAILURES, SESSION_ABSOLUTE_TIMEOUT_MS, SESSION_IDLE_TIMEOUT_MS,
};
use crate::error::PortalError;
use crate::random::{constant_time_eq, generate_pin, generate_pin_excluding, generate_token};
use crate::tls_cert::CertificateRecord;

/// 应用数据目录下的门户状态文件名。
pub const SECRETS_FILE: &str = "secrets.json";
/// `secrets.json` 结构版本。
pub const SECRETS_VERSION: u32 = 1;
/// `secrets.json` 读取上限（防御异常超大文件）。
pub const MAX_SECRETS_BYTES: u64 = 65_536;
/// `secrets.json` 的 `Unix` 权限位（规格 `03` §2 目录树：`secrets.json` 为 `0600`）。
#[cfg(unix)]
const SECRETS_FILE_MODE: u32 = 0o600;
/// `PIN` 位数。
const PIN_DIGITS: usize = 6;

/// 令牌所属的安全域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum SessionDomain {
    /// `HTTPS` 门户（持久化 `generation` 与锁定状态）。
    Secure,
    /// 明文 `HTTP` 兼容档（纯内存，关闭即清空）。
    Compat,
}

/// 会话的可下发视图（不含令牌）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SessionView {
    /// 是否经分级指纹核验。
    pub verified: bool,
    /// 创建时刻（Unix 纪元毫秒）。
    pub created_ms: u64,
    /// 最近活动时刻（Unix 纪元毫秒）。
    pub last_active_ms: u64,
}

/// 逐会话令牌表的一行。
#[derive(Debug, Clone)]
struct Session {
    created_ms: u64,
    last_active_ms: u64,
    generation: u64,
    verified: bool,
    upload: Option<Arc<UploadActivity>>,
}

/// 每会话的上传生命周期；0 表示仍在上传，完成标记由 RAII 同步写入，不依赖可能阻塞的 Actor 队列。
#[derive(Debug)]
pub(crate) struct UploadActivity {
    finished_ms: AtomicU64,
}

impl UploadActivity {
    fn new() -> Self {
        Self {
            finished_ms: AtomicU64::new(0),
        }
    }

    pub(crate) fn finish(&self, now_ms: u64) {
        self.finished_ms.store(now_ms.max(1), Ordering::Release);
    }
}

/// 单个域的鉴权状态。
#[derive(Debug)]
struct DomainAuth {
    pin: String,
    failed_attempts: u32,
    locked_until_ms: Option<u64>,
    generation: u64,
    sessions: HashMap<[u8; 32], Session>,
}

impl DomainAuth {
    fn fresh(generation: u64) -> Result<Self, PortalError> {
        Ok(Self {
            pin: generate_pin()?,
            failed_attempts: 0,
            locked_until_ms: None,
            generation,
            sessions: HashMap::new(),
        })
    }

    fn locked_at(&self, now_ms: u64) -> Option<u64> {
        match self.locked_until_ms {
            Some(until) if now_ms < until => Some(until),
            _ => None,
        }
    }
}

/// 门户鉴权状态机（Actor 独占，无内部锁）。
#[derive(Debug)]
pub(crate) struct AuthCore {
    secure: DomainAuth,
    compat: DomainAuth,
    revoked_total: u64,
}

/// `POST /pin` 的验证结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PinOutcome {
    /// 验证通过：已签发逐会话令牌，`verified` 仅由分级指纹核验决定。
    Authorized {
        /// 新签发的 `256-bit` 令牌。
        token: [u8; 32],
        /// 是否已核验指纹。
        verified: bool,
    },
    /// 非 6 位 `ASCII` 数字（`400`）。
    Malformed,
    /// 核验输入与本证书指纹不一致或只携带一半（`403`，不消费 `PIN`）。
    FingerprintMismatch,
    /// 锁定窗口内（`423`）。
    Locked {
        /// 解锁时刻（Unix 纪元毫秒）。
        locked_until_ms: u64,
    },
    /// `PIN` 错误（`401`）。
    Wrong {
        /// 剩余尝试次数。
        remaining_attempts: u32,
    },
    /// 本次错误恰好触达上限：已锁定并轮换令牌（`423` + 锁事件）。
    JustLocked {
        /// 解锁时刻（Unix 纪元毫秒）。
        locked_until_ms: u64,
        /// 本次被作废的会话数。
        revoked_sessions: u64,
    },
}

impl PinOutcome {
    /// 本次验证是否触发了锁定（调用方须据此执行 `generation` 变更的后续动作）。
    #[must_use]
    pub const fn is_lock_transition(self) -> bool {
        matches!(self, Self::JustLocked { .. })
    }

    /// 锁定相关的解锁时刻。
    #[must_use]
    pub const fn locked_until_ms(self) -> Option<u64> {
        match self {
            Self::Locked { locked_until_ms }
            | Self::JustLocked {
                locked_until_ms, ..
            } => Some(locked_until_ms),
            _ => None,
        }
    }
}

// 不以 HashMap::insert 覆盖旧会话；随机碰撞只做有界重试，不泄露令牌。
fn unique_token(
    first: &HashMap<[u8; 32], Session>,
    second: &HashMap<[u8; 32], Session>,
) -> Result<[u8; 32], PortalError> {
    for _ in 0..64 {
        let token = generate_token()?;
        if !first.contains_key(&token) && !second.contains_key(&token) {
            return Ok(token);
        }
    }
    Err(PortalError::io("session token generation exhausted"))
}

/// 令牌检查结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TokenStatus {
    /// 令牌有效（已按需刷新闲置时钟）。
    Valid {
        /// 是否已核验指纹。
        verified: bool,
    },
    /// 会话已因 `15 min` 闲置或 `12 h` 绝对上限过期（已从表中移除）。
    Expired,
    /// 令牌不存在或已被吊销 / 锁定 / 兼容档关闭作废。
    Revoked,
}

/// 一次性吊销两个域全部会话的报告。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RevokeReport {
    /// `HTTPS` 域被吊销的会话数。
    pub secure_revoked: u64,
    /// 兼容档域被吊销的会话数。
    pub compat_revoked: u64,
    /// `HTTPS` 域的新 `generation`。
    pub secure_generation: u64,
    /// 兼容档域的新 `generation`。
    pub compat_generation: u64,
}

/// `secrets.json` 文档。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SecretsDoc {
    /// 结构版本（恒为 [`SECRETS_VERSION`]）。
    pub version: u32,
    /// `HTTPS` 域当前 `generation`。
    pub generation: u64,
    /// 连续错 `PIN` 次数。
    pub failed_attempts: u32,
    /// 锁定截止时刻（未锁定为 `None`）。
    pub locked_until_ms: Option<u64>,
    /// 写入时刻（Unix 纪元毫秒）。
    pub saved_at_ms: u64,
    /// 当前证书描述（公开信息，用于重启后复用以保持指纹不变）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub certificate: Option<CertificateRecord>,
}

/// `secrets.json` 读取结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SecretsLoaded {
    /// 文件不存在（全新启动）。
    Missing,
    /// 文件存在但不可解析 / 版本不符 / 超限：以全新状态启动并覆盖。
    Corrupt,
    /// 成功解析。
    Parsed(SecretsDoc),
}

impl AuthCore {
    /// 以全新状态启动（两域各签发新 `PIN`；`generation` 由调用方给定）。
    pub(crate) fn new(secure_generation: u64) -> Result<Self, PortalError> {
        let secure = DomainAuth::fresh(secure_generation)?;
        let mut compat = DomainAuth::fresh(0)?;
        if compat.pin == secure.pin {
            compat.pin = generate_pin_excluding(&[&secure.pin])?;
        }
        Ok(Self {
            secure,
            compat,
            revoked_total: 0,
        })
    }

    fn domain(&self, domain: SessionDomain) -> &DomainAuth {
        match domain {
            SessionDomain::Secure => &self.secure,
            SessionDomain::Compat => &self.compat,
        }
    }

    fn domain_mut(&mut self, domain: SessionDomain) -> &mut DomainAuth {
        match domain {
            SessionDomain::Secure => &mut self.secure,
            SessionDomain::Compat => &mut self.compat,
        }
    }

    /// 当前 `PIN`（仅供桌面端显示；绝不进入事件与日志）。
    pub(crate) fn current_pin(&self, domain: SessionDomain) -> Result<String, PortalError> {
        Ok(self.domain(domain).pin.clone())
    }

    /// 一键换 `PIN`：新 `PIN` ≠ 旧 `PIN`，旧 `PIN` 立即作废；不改变锁定与令牌。
    pub(crate) fn rotate_pin(&mut self, domain: SessionDomain) -> Result<String, PortalError> {
        let pin = generate_pin_excluding(&[&self.secure.pin, &self.compat.pin])?;
        self.domain_mut(domain).pin = pin.clone();
        Ok(pin)
    }

    /// 域的连续失败次数。
    #[cfg(feature = "test-util")]
    pub(crate) fn failed_attempts(&self, domain: SessionDomain) -> u32 {
        self.domain(domain).failed_attempts
    }

    /// 域当前 `generation`。
    pub(crate) fn generation(&self, domain: SessionDomain) -> u64 {
        self.domain(domain).generation
    }

    /// 域的锁定截止时刻（未锁定或已到期为 `None`）。
    pub(crate) fn locked_until(&self, domain: SessionDomain, now_ms: u64) -> Option<u64> {
        self.domain(domain).locked_at(now_ms)
    }

    /// 最早的待处理时刻：两域中仍有效的锁定截止（供 Actor 排定解锁定时）。
    pub(crate) fn next_deadline_ms(&self, now_ms: u64) -> Option<u64> {
        [SessionDomain::Secure, SessionDomain::Compat]
            .into_iter()
            .filter_map(|domain| self.locked_until(domain, now_ms))
            .min()
    }

    /// 清理已到期的锁定；返回「本次恰好从未锁定变为解锁」的域（调用方据此广播 `PinUnlocked`）。
    pub(crate) fn expire_locks(&mut self, now_ms: u64) -> Vec<SessionDomain> {
        let mut unlocked = Vec::new();
        for domain in [SessionDomain::Secure, SessionDomain::Compat] {
            let auth = self.domain_mut(domain);
            if let Some(until) = auth.locked_until_ms
                && now_ms >= until
            {
                auth.locked_until_ms = None;
                auth.failed_attempts = 0;
                unlocked.push(domain);
            }
        }
        unlocked
    }

    /// 验证 `POST /pin`。`expected` 为本证书指纹的首 16 / 末 16 位。
    pub(crate) fn verify_pin(
        &mut self,
        domain: SessionDomain,
        pin: &str,
        fingerprint: Option<(&str, &str)>,
        expected: (&str, &str),
        now_ms: u64,
    ) -> Result<PinOutcome, PortalError> {
        // 分级指纹先于一切：不一致即中断，不消费 PIN、不签发令牌、不计失败。
        if let Some((first16, last16)) = fingerprint
            && (normalize_hex(first16) != normalize_hex(expected.0)
                || normalize_hex(last16) != normalize_hex(expected.1))
        {
            return Ok(PinOutcome::FingerprintMismatch);
        }
        if !is_six_ascii_digits(pin) {
            return Ok(PinOutcome::Malformed);
        }
        let verified = fingerprint.is_some();
        // 只借用当前域，令牌清表与撤销计数仍可按顺序更新不同字段。
        let (auth, other) = match domain {
            SessionDomain::Secure => (&mut self.secure, &self.compat),
            SessionDomain::Compat => (&mut self.compat, &self.secure),
        };
        if let Some(locked_until_ms) = auth.locked_at(now_ms) {
            return Ok(PinOutcome::Locked { locked_until_ms });
        }
        if !constant_time_eq(pin.as_bytes(), auth.pin.as_bytes()) {
            let attempts = auth.failed_attempts.saturating_add(1);
            if attempts < PIN_MAX_FAILURES {
                auth.failed_attempts = attempts;
                return Ok(PinOutcome::Wrong {
                    remaining_attempts: PIN_MAX_FAILURES - attempts,
                });
            }
            // 触达上限：先内存失效全部令牌（generation + 1、清表），再换发新 PIN。
            let locked_until_ms = now_ms.saturating_add(PIN_LOCK_DURATION_MS);
            auth.failed_attempts = PIN_MAX_FAILURES;
            auth.locked_until_ms = Some(locked_until_ms);
            auth.generation = auth.generation.checked_add(1).ok_or_else(|| {
                PortalError::new(ErrorCode::IoError, "generation counter exhausted")
            })?;
            let revoked = u64::try_from(auth.sessions.len()).unwrap_or(u64::MAX);
            auth.sessions.clear();
            self.revoked_total = self.revoked_total.saturating_add(revoked);
            let pin = generate_pin_excluding(&[&auth.pin, &other.pin])?;
            auth.pin = pin;
            return Ok(PinOutcome::JustLocked {
                locked_until_ms,
                revoked_sessions: revoked,
            });
        }
        // 一次性 PIN：验证成功立即消费并换发新 PIN，失败计数清零。
        auth.failed_attempts = 0;
        let new_pin = generate_pin_excluding(&[&auth.pin, &other.pin])?;
        let token = unique_token(&auth.sessions, &other.sessions)?;
        auth.pin = new_pin;
        auth.sessions.insert(
            token,
            Session {
                created_ms: now_ms,
                last_active_ms: now_ms,
                generation: auth.generation,
                verified,
                upload: None,
            },
        );
        Ok(PinOutcome::Authorized { token, verified })
    }

    /// 检查令牌。`refresh = true` 表示本次是应用层已认证请求 / `WS` 应用帧，刷新滑动闲置；
    /// 上传分块与协议层 `ping/pong` 不得传 `true`。
    pub(crate) fn check_token(
        &mut self,
        domain: SessionDomain,
        token: &[u8; 32],
        refresh: bool,
        now_ms: u64,
    ) -> TokenStatus {
        let key = *token;
        let auth = self.domain_mut(domain);
        if auth.locked_at(now_ms).is_some() {
            auth.sessions.clear();
            return TokenStatus::Revoked;
        }
        let Some(session) = auth.sessions.get_mut(&key) else {
            return TokenStatus::Revoked;
        };
        if session.generation != auth.generation {
            auth.sessions.remove(&key);
            return TokenStatus::Revoked;
        }
        if let Some(activity) = &session.upload {
            let finished_ms = activity.finished_ms.load(Ordering::Acquire);
            if finished_ms != 0 {
                // 只登记上传结束时刻；进行中上传不为其他请求刷新闲置，已认证应用活动仍按 refresh 处理。
                session.last_active_ms = session.last_active_ms.max(finished_ms);
                session.upload = None;
            }
        }
        if now_ms.saturating_sub(session.created_ms) >= SESSION_ABSOLUTE_TIMEOUT_MS
            || now_ms.saturating_sub(session.last_active_ms) >= SESSION_IDLE_TIMEOUT_MS
        {
            auth.sessions.remove(&key);
            self.revoked_total = self.revoked_total.saturating_add(1);
            return TokenStatus::Expired;
        }
        if refresh {
            session.last_active_ms = now_ms;
        }
        TokenStatus::Valid {
            verified: session.verified,
        }
    }

    /// 只对已认证且仍存在的会话登记上传；不重复时限检查，绝对上限在请求开始处已检查。
    pub(crate) fn begin_upload(
        &mut self,
        domain: SessionDomain,
        token: &[u8; 32],
    ) -> Option<Arc<UploadActivity>> {
        let session = self.domain_mut(domain).sessions.get_mut(token)?;
        let activity = Arc::new(UploadActivity::new());
        session.upload = Some(Arc::clone(&activity));
        Some(activity)
    }

    /// 会话视图（供 `WS` 任务计算自身的闲置截止；不存在返回 `None`）。
    pub(crate) fn session_view(
        &mut self,
        domain: SessionDomain,
        token: &[u8; 32],
        now_ms: u64,
    ) -> Option<SessionView> {
        match self.check_token(domain, token, false, now_ms) {
            TokenStatus::Valid { verified } => {
                self.domain(domain)
                    .sessions
                    .get(token)
                    .map(|session| SessionView {
                        verified,
                        created_ms: session.created_ms,
                        last_active_ms: session.last_active_ms,
                    })
            }
            _ => None,
        }
    }

    /// 重签后旧证书的人工核验结果不可沿用；保留令牌与 generation，不中断进行中的上传。
    pub(crate) fn invalidate_certificate_verification(&mut self) {
        for session in self.secure.sessions.values_mut() {
            session.verified = false;
        }
    }

    /// 一键吊销全部 Web 会话：两域 `generation + 1` + 令牌表清空。
    pub(crate) fn revoke_all(&mut self) -> RevokeReport {
        let (secure_revoked, compat_revoked) = (
            u64::try_from(self.secure.sessions.len()).unwrap_or(u64::MAX),
            u64::try_from(self.compat.sessions.len()).unwrap_or(u64::MAX),
        );
        self.secure.sessions.clear();
        self.compat.sessions.clear();
        self.secure.generation = self.secure.generation.saturating_add(1);
        self.compat.generation = self.compat.generation.saturating_add(1);
        self.revoked_total = self
            .revoked_total
            .saturating_add(secure_revoked)
            .saturating_add(compat_revoked);
        RevokeReport {
            secure_revoked,
            compat_revoked,
            secure_generation: self.secure.generation,
            compat_generation: self.compat.generation,
        }
    }

    /// 兼容档开启 / 关闭 / 到期：作废其全部 `PIN` 与令牌（新 `PIN`、`generation + 1`、清表、清锁）。
    pub(crate) fn reset_compat_domain(&mut self) -> Result<u64, PortalError> {
        let revoked = u64::try_from(self.compat.sessions.len()).unwrap_or(u64::MAX);
        self.compat.sessions.clear();
        self.compat.generation = self.compat.generation.saturating_add(1);
        self.compat.failed_attempts = 0;
        self.compat.locked_until_ms = None;
        self.compat.pin = generate_pin_excluding(&[&self.secure.pin, &self.compat.pin])?;
        self.revoked_total = self.revoked_total.saturating_add(revoked);
        Ok(revoked)
    }

    /// 会话数（`HTTPS` 域，兼容档域）。
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn session_counts(&self) -> (usize, usize) {
        (self.secure.sessions.len(), self.compat.sessions.len())
    }

    /// 累计被吊销 / 作废的会话数（仅测试可用计数）。
    #[cfg(any(test, feature = "test-util"))]
    pub(crate) fn revoked_total(&self) -> u64 {
        self.revoked_total
    }

    /// 导出需持久化的状态。`certificate` 由调用方注入（本模块不持有证书）。
    pub(crate) fn to_secrets_doc(
        &self,
        now_ms: u64,
        certificate: Option<CertificateRecord>,
    ) -> SecretsDoc {
        SecretsDoc {
            version: SECRETS_VERSION,
            generation: self.secure.generation,
            failed_attempts: self.secure.failed_attempts,
            locked_until_ms: self.secure.locked_until_ms,
            saved_at_ms: now_ms,
            certificate,
        }
    }

    /// 由持久化状态恢复 `HTTPS` 域的 `generation` / 失败计数 / 锁定；`PIN` 一律新签发。
    pub(crate) fn restore_persisted(&mut self, doc: &SecretsDoc, now_ms: u64) {
        self.secure.generation = doc.generation;
        self.secure.failed_attempts = if doc.failed_attempts <= PIN_MAX_FAILURES {
            doc.failed_attempts
        } else {
            PIN_MAX_FAILURES
        };
        self.secure.locked_until_ms = match doc.locked_until_ms {
            Some(until) if now_ms < until && self.secure.failed_attempts >= PIN_MAX_FAILURES => {
                Some(until)
            }
            _ => None,
        };
        if doc.locked_until_ms.is_some_and(|until| now_ms >= until) {
            self.secure.failed_attempts = 0;
        }
    }

    /// 当前持久化状态是否仍与 `doc` 一致（一致则无需重写文件）。
    pub(crate) fn matches_persisted(&self, doc: &SecretsDoc) -> bool {
        doc.version == SECRETS_VERSION
            && doc.generation == self.secure.generation
            && doc.failed_attempts == self.secure.failed_attempts
            && doc.locked_until_ms == self.secure.locked_until_ms
    }
}

/// `PIN` 是否恰为 6 位 `ASCII` 数字。
#[must_use]
pub fn is_six_ascii_digits(pin: &str) -> bool {
    pin.len() == PIN_DIGITS && pin.bytes().all(|byte| byte.is_ascii_digit())
}

/// 核验输入规范化：去 `ASCII` 空白、转小写（抄录自已分组展示的指纹可含空格）。
pub(crate) fn normalize_hex(input: &str) -> String {
    input
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .map(|byte| byte.to_ascii_lowercase() as char)
        .collect()
}

/// 读取并解析 `secrets.json`（不存在 / 损坏均不视为致命：返回对应状态供调用方记录）。
pub(crate) fn load_secrets(app_data_dir: &Path) -> Result<SecretsLoaded, PortalError> {
    if !fs::metadata(app_data_dir).is_ok_and(|metadata| metadata.is_dir()) {
        return Err(PortalError::io("app data directory is not accessible"));
    }
    let path = app_data_dir.join(SECRETS_FILE);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SecretsLoaded::Missing);
        }
        Err(_) => return Err(PortalError::io("secrets.json is not accessible")),
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Ok(SecretsLoaded::Corrupt);
    }
    // 既存文件权限可能被外部放宽（复制、备份还原、`umask` 变化）：加载即收紧为 `0600`，
    // 与 `tls_cert::tighten_key_mode` 同一纪律。否则「内容未变 → 跳过 persist」会让宽权限文件
    // 一直留在磁盘上（规格 `03` §2 要求 `0600`）。收紧失败按 `I/O` 错误 fail-closed。
    tighten_secrets_mode(&path)?;
    if meta.len() > MAX_SECRETS_BYTES {
        return Ok(SecretsLoaded::Corrupt);
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(_) => return Err(PortalError::io("secrets.json is not readable")),
    };
    match serde_json::from_slice::<SecretsDoc>(&bytes) {
        Ok(doc) if doc.version == SECRETS_VERSION => Ok(SecretsLoaded::Parsed(doc)),
        _ => Ok(SecretsLoaded::Corrupt),
    }
}

/// 把既存 `secrets.json` 的 `Unix` 权限收紧为 `0600`（`Unix` 之外为无操作，依赖用户目录 `ACL`）。
#[cfg(unix)]
fn tighten_secrets_mode(path: &Path) -> Result<(), PortalError> {
    use std::os::unix::fs::PermissionsExt;
    let meta = fs::metadata(path).map_err(|_| PortalError::io("secrets.json is not readable"))?;
    if meta.permissions().mode() & 0o777 != SECRETS_FILE_MODE {
        let mut permissions = meta.permissions();
        permissions.set_mode(SECRETS_FILE_MODE);
        fs::set_permissions(path, permissions)
            .map_err(|_| PortalError::io("cannot tighten secrets.json mode"))?;
    }
    Ok(())
}

/// 非 `Unix`：不改造 `ACL`，由用户目录既有权限模型约束。
#[cfg(not(unix))]
fn tighten_secrets_mode(_path: &Path) -> Result<(), PortalError> {
    Ok(())
}

/// 把门户状态原子落盘到 `<app_data_dir>/secrets.json`（`0600`）——**全 crate 唯一**
/// `replace_owned_state_file()` 调用点（`DEC-020` 授权扩展，仅限该白名单文件；绝不用于用户发布目标
/// 或 `web-portal/tls-key.pem`）。
pub(crate) fn persist_secrets(app_data_dir: &Path, doc: &SecretsDoc) -> Result<(), PortalError> {
    let bytes = serde_json::to_vec(doc)
        .map_err(|_| PortalError::io("secrets.json serialization failed"))?;
    #[allow(
        clippy::disallowed_methods,
        reason = "DEC-020 授权扩展：gridyard-web-portal 仅允许经 replace_owned_state_file 原子替换应用数据目录内的 secrets.json（全 crate 唯一调用点）"
    )]
    let written =
        gridyard_fs_atomic::replace_owned_state_file(app_data_dir, Path::new(SECRETS_FILE), &bytes);
    written.map_err(|_| PortalError::io("secrets.json persistence failed"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    const EXPECTED: (&str, &str) = ("0123456789abcdef", "fedcba9876543210");

    fn authorized(core: &mut AuthCore, domain: SessionDomain, now: u64) -> ([u8; 32], bool) {
        let pin = core.current_pin(domain).expect("pin");
        match core
            .verify_pin(domain, &pin, None, EXPECTED, now)
            .expect("verify")
        {
            PinOutcome::Authorized { token, verified } => (token, verified),
            other => panic!("expected authorized, got {other:?}"),
        }
    }

    /// 与当前 PIN 必不相同 的固定错误 PIN。
    fn wrong_pin(core: &AuthCore, domain: SessionDomain) -> String {
        if core.current_pin(domain).expect("pin") == "000000" {
            "000001".to_owned()
        } else {
            "000000".to_owned()
        }
    }

    #[test]
    fn success_consumes_pin_and_rotates() {
        let mut core = AuthCore::new(0).expect("core");
        let old = core.current_pin(SessionDomain::Secure).expect("pin");
        let (token, verified) = authorized(&mut core, SessionDomain::Secure, 1_000);
        assert!(!verified);
        assert_eq!(token.len(), 32);
        let new = core.current_pin(SessionDomain::Secure).expect("pin");
        assert_ne!(new, old);
        assert!(matches!(
            core.verify_pin(SessionDomain::Secure, &old, None, EXPECTED, 1_001),
            Ok(PinOutcome::Wrong {
                remaining_attempts: 4
            })
        ));
        // 旧 PIN 重放计为一次错误；再成功认证后应重置失败计数（04 §1.3）。
        let _ = authorized(&mut core, SessionDomain::Secure, 1_001);
        // 成功后失败计数清零：再错 1 次仍是 4 次剩余。
        assert!(matches!(
            core.verify_pin(
                SessionDomain::Secure,
                &wrong_pin(&core, SessionDomain::Secure),
                None,
                EXPECTED,
                1_002
            ),
            Ok(PinOutcome::Wrong {
                remaining_attempts: 4
            })
        ));
        assert_eq!(
            core.current_pin(SessionDomain::Compat).expect("pin").len(),
            6
        );
    }

    #[test]
    fn malformed_pin_is_rejected_without_counting() {
        let mut core = AuthCore::new(0).expect("core");
        for _ in 0..10 {
            for bad in ["", "12345", "1234567", "12a456", "１２３４５６", "12345\n"] {
                assert_eq!(
                    core.verify_pin(SessionDomain::Secure, bad, None, EXPECTED, 0),
                    Ok(PinOutcome::Malformed)
                );
            }
        }
        assert_eq!(core.generation(SessionDomain::Secure), 0);
        assert!(core.locked_until(SessionDomain::Secure, 0).is_none());
        let pin = core.current_pin(SessionDomain::Secure).expect("pin");
        assert!(matches!(
            core.verify_pin(SessionDomain::Secure, &pin, None, EXPECTED, 0),
            Ok(PinOutcome::Authorized { .. })
        ));
    }

    #[test]
    fn fingerprint_tiers() {
        let mut core = AuthCore::new(0).expect("core");
        let pin = core.current_pin(SessionDomain::Secure).expect("pin");
        // 只携带一半 → 视为不一致。
        assert_eq!(
            core.verify_pin(
                SessionDomain::Secure,
                &pin,
                Some((EXPECTED.0, "")),
                EXPECTED,
                0
            ),
            Ok(PinOutcome::FingerprintMismatch)
        );
        assert_eq!(
            core.verify_pin(
                SessionDomain::Secure,
                &pin,
                Some(("0000000000000000", EXPECTED.1)),
                EXPECTED,
                0
            ),
            Ok(PinOutcome::FingerprintMismatch)
        );
        // 不一致后 PIN 未被消费、未计失败：仍可用正确核验输入通过。
        let spaced = format!(
            "{}  {}",
            &EXPECTED.0[..8],
            EXPECTED.0[8..].to_ascii_uppercase()
        );
        match core
            .verify_pin(
                SessionDomain::Secure,
                &pin,
                Some((&spaced, EXPECTED.1)),
                EXPECTED,
                0,
            )
            .expect("verify")
        {
            PinOutcome::Authorized { verified, .. } => assert!(verified),
            other => panic!("expected authorized, got {other:?}"),
        }
        assert_ne!(core.current_pin(SessionDomain::Secure).expect("pin"), pin);
    }

    #[test]
    fn five_failures_lock_rotate_and_unlock() {
        let mut core = AuthCore::new(7).expect("core");
        let (token, _) = authorized(&mut core, SessionDomain::Secure, 0);
        let pin_before_lock = core.current_pin(SessionDomain::Secure).expect("pin");
        for remaining in (1..PIN_MAX_FAILURES).rev() {
            let wrong = wrong_pin(&core, SessionDomain::Secure);
            assert!(matches!(
                core.verify_pin(SessionDomain::Secure, &wrong, None, EXPECTED, 10).expect("verify"),
                PinOutcome::Wrong { remaining_attempts: r } if r == remaining
            ));
        }
        let wrong = wrong_pin(&core, SessionDomain::Secure);
        match core
            .verify_pin(SessionDomain::Secure, &wrong, None, EXPECTED, 20)
            .expect("verify")
        {
            PinOutcome::JustLocked {
                locked_until_ms,
                revoked_sessions,
            } => {
                assert_eq!(locked_until_ms, 20 + PIN_LOCK_DURATION_MS);
                assert_eq!(revoked_sessions, 1);
            }
            other => panic!("expected lock, got {other:?}"),
        }
        assert_eq!(core.generation(SessionDomain::Secure), 8);
        assert_eq!(
            core.check_token(SessionDomain::Secure, &token, false, 21),
            TokenStatus::Revoked
        );
        assert_eq!(core.revoked_total(), 1);
        // 锁定即换发新 PIN。
        let right = core.current_pin(SessionDomain::Secure).expect("pin");
        assert_ne!(right, pin_before_lock);
        // 锁定期间正确 PIN 仍被拒，且不计失败。
        assert!(matches!(
            core.verify_pin(SessionDomain::Secure, &right, None, EXPECTED, 30),
            Ok(PinOutcome::Locked { locked_until_ms }) if locked_until_ms == 20 + PIN_LOCK_DURATION_MS
        ));
        assert_eq!(core.next_deadline_ms(30), Some(20 + PIN_LOCK_DURATION_MS));
        assert!(core.expire_locks(20 + PIN_LOCK_DURATION_MS - 1).is_empty());
        assert_eq!(
            core.expire_locks(20 + PIN_LOCK_DURATION_MS),
            vec![SessionDomain::Secure]
        );
        assert_eq!(core.next_deadline_ms(20 + PIN_LOCK_DURATION_MS), None);
        assert!(matches!(
            core.verify_pin(
                SessionDomain::Secure,
                &right,
                None,
                EXPECTED,
                20 + PIN_LOCK_DURATION_MS
            ),
            Ok(PinOutcome::Authorized { .. })
        ));
    }

    #[test]
    fn session_timeouts_and_refresh() {
        let mut core = AuthCore::new(0).expect("core");
        let (token, _) = authorized(&mut core, SessionDomain::Secure, 1_000);
        let valid = TokenStatus::Valid { verified: false };
        assert_eq!(
            core.check_token(
                SessionDomain::Secure,
                &token,
                false,
                1_000 + SESSION_IDLE_TIMEOUT_MS - 1
            ),
            valid
        );
        assert_eq!(
            core.check_token(
                SessionDomain::Secure,
                &token,
                false,
                1_000 + SESSION_IDLE_TIMEOUT_MS
            ),
            TokenStatus::Expired
        );
        let (token, _) = authorized(&mut core, SessionDomain::Secure, 1_000);
        // 已认证请求刷新闲置：两次各 14 min 的活动后仍有效。
        assert_eq!(
            core.check_token(SessionDomain::Secure, &token, true, 1_000 + 840_000),
            valid
        );
        assert_eq!(
            core.check_token(SessionDomain::Secure, &token, true, 1_000 + 1_680_000),
            valid
        );
        // 12 h 绝对上限：仅取决于创建时刻，刷新无用。
        assert_eq!(
            core.check_token(
                SessionDomain::Secure,
                &token,
                true,
                1_000 + SESSION_ABSOLUTE_TIMEOUT_MS
            ),
            TokenStatus::Expired
        );
        assert_eq!(
            core.check_token(SessionDomain::Secure, &token, false, 1_001),
            TokenStatus::Revoked
        );
    }

    #[test]
    fn in_flight_upload_does_not_extend_idle_timeout_for_new_requests() {
        for refresh in [false, true] {
            let mut core = AuthCore::new(0).expect("core");
            let (token, _) = authorized(&mut core, SessionDomain::Secure, 0);
            let activity = core
                .begin_upload(SessionDomain::Secure, &token)
                .expect("authorized session accepts upload");
            let view = core
                .session_view(SessionDomain::Secure, &token, SESSION_IDLE_TIMEOUT_MS - 1)
                .expect("session is still valid before idle deadline");
            assert_eq!(
                view.last_active_ms, 0,
                "passive checks never count as activity"
            );
            assert_eq!(
                core.check_token(
                    SessionDomain::Secure,
                    &token,
                    refresh,
                    SESSION_IDLE_TIMEOUT_MS + 1
                ),
                TokenStatus::Expired
            );
            activity.finish(SESSION_IDLE_TIMEOUT_MS + 2);
            assert_eq!(
                core.check_token(
                    SessionDomain::Secure,
                    &token,
                    false,
                    SESSION_IDLE_TIMEOUT_MS + 2
                ),
                TokenStatus::Revoked,
                "upload completion never resurrects an expired session"
            );
        }
    }

    #[test]
    fn authenticated_activity_during_upload_still_slides_idle() {
        let mut core = AuthCore::new(0).expect("core");
        let (token, _) = authorized(&mut core, SessionDomain::Secure, 0);
        let _activity = core
            .begin_upload(SessionDomain::Secure, &token)
            .expect("upload");
        assert_eq!(
            core.check_token(
                SessionDomain::Secure,
                &token,
                true,
                SESSION_IDLE_TIMEOUT_MS - 1
            ),
            TokenStatus::Valid { verified: false }
        );
        let view = core
            .session_view(SessionDomain::Secure, &token, SESSION_IDLE_TIMEOUT_MS + 1)
            .expect("authenticated activity refreshed the session");
        assert_eq!(view.last_active_ms, SESSION_IDLE_TIMEOUT_MS - 1);
    }

    #[test]
    fn domains_are_independent_and_revoke_clears_both() {
        let mut core = AuthCore::new(0).expect("core");
        let (secure_token, _) = authorized(&mut core, SessionDomain::Secure, 0);
        let (compat_token, _) = authorized(&mut core, SessionDomain::Compat, 0);
        assert_eq!(
            core.check_token(SessionDomain::Compat, &secure_token, false, 1),
            TokenStatus::Revoked
        );
        assert_eq!(
            core.check_token(SessionDomain::Secure, &compat_token, false, 1),
            TokenStatus::Revoked
        );
        let valid = TokenStatus::Valid { verified: false };
        assert_eq!(
            core.check_token(SessionDomain::Secure, &secure_token, false, 1),
            valid
        );
        assert_eq!(
            core.check_token(SessionDomain::Compat, &compat_token, false, 1),
            valid
        );
        let report = core.revoke_all();
        assert_eq!(
            (
                report.secure_revoked,
                report.compat_revoked,
                report.secure_generation,
                report.compat_generation
            ),
            (1, 1, 1, 1)
        );
        assert_eq!(
            core.check_token(SessionDomain::Secure, &secure_token, false, 2),
            TokenStatus::Revoked
        );
        assert_eq!(
            core.check_token(SessionDomain::Compat, &compat_token, false, 2),
            TokenStatus::Revoked
        );
        assert_eq!(core.session_counts(), (0, 0));
    }

    #[test]
    fn compat_domain_reset_voids_pin_and_tokens() {
        let mut core = AuthCore::new(0).expect("core");
        let (compat_token, _) = authorized(&mut core, SessionDomain::Compat, 0);
        let (secure_token, _) = authorized(&mut core, SessionDomain::Secure, 0);
        let pin = core.current_pin(SessionDomain::Compat).expect("pin");
        assert_eq!(core.reset_compat_domain().expect("reset"), 1);
        assert_ne!(core.current_pin(SessionDomain::Compat).expect("pin"), pin);
        assert_eq!(
            core.check_token(SessionDomain::Compat, &compat_token, false, 1),
            TokenStatus::Revoked
        );
        // HTTPS 域不受影响。
        assert_eq!(
            core.check_token(SessionDomain::Secure, &secure_token, false, 1),
            TokenStatus::Valid { verified: false }
        );
    }

    #[test]
    fn rotate_pin_keeps_sessions() {
        let mut core = AuthCore::new(0).expect("core");
        let (token, _) = authorized(&mut core, SessionDomain::Secure, 0);
        let pin = core.current_pin(SessionDomain::Secure).expect("pin");
        let new = core.rotate_pin(SessionDomain::Secure).expect("rotate");
        assert_ne!(new, pin);
        assert_eq!(core.current_pin(SessionDomain::Secure).expect("pin"), new);
        assert!(matches!(
            core.verify_pin(SessionDomain::Secure, &pin, None, EXPECTED, 1),
            Ok(PinOutcome::Wrong { .. })
        ));
        assert_eq!(
            core.check_token(SessionDomain::Secure, &token, false, 1),
            TokenStatus::Valid { verified: false }
        );
    }

    #[test]
    fn secrets_persist_restore_and_restart_lock() {
        let dir = TempDir::new("secrets");
        assert_eq!(
            load_secrets(dir.path()).expect("load"),
            SecretsLoaded::Missing
        );
        let mut core = AuthCore::new(3).expect("core");
        for _ in 0..PIN_MAX_FAILURES {
            let _ = core.verify_pin(
                SessionDomain::Secure,
                &wrong_pin(&core, SessionDomain::Secure),
                None,
                EXPECTED,
                5_000,
            );
        }
        assert!(core.locked_until(SessionDomain::Secure, 5_000).is_some());
        let doc = core.to_secrets_doc(5_000, None);
        assert_eq!(doc.locked_until_ms, Some(5_000 + PIN_LOCK_DURATION_MS));
        assert_eq!(doc.generation, 4);
        persist_secrets(dir.path(), &doc).expect("persist");
        let path = dir.path().join(SECRETS_FILE);
        #[cfg(unix)]
        assert_eq!(crate::testutil::mode_of(&path), 0o600);
        let SecretsLoaded::Parsed(loaded) = load_secrets(dir.path()).expect("load") else {
            panic!("expected parsed secrets");
        };
        assert_eq!(loaded, doc);
        let text = fs::read_to_string(&path).expect("text");
        for forbidden in [
            "\"pin",
            "token",
            "compat",
            "acknowledg",
            dir.path().to_string_lossy().as_ref(),
        ] {
            assert!(
                !text.contains(forbidden),
                "secrets.json must not contain {forbidden}"
            );
        }
        // 锁定窗口内重启：保持锁定；PIN 为新签发（旧 PIN 在内存中已随进程消失）。
        let mut restarted = AuthCore::new(0).expect("core");
        restarted.restore_persisted(&loaded, 5_000 + 1_000);
        assert_eq!(
            restarted.locked_until(SessionDomain::Secure, 5_000 + 1_000),
            Some(5_000 + PIN_LOCK_DURATION_MS)
        );
        let right = restarted.current_pin(SessionDomain::Secure).expect("pin");
        assert!(matches!(
            restarted.verify_pin(SessionDomain::Secure, &right, None, EXPECTED, 6_000),
            Ok(PinOutcome::Locked { .. })
        ));
        assert!(restarted.matches_persisted(&loaded));
        // 锁定窗口外重启：不再锁定。
        let mut later = AuthCore::new(0).expect("core");
        later.restore_persisted(&loaded, 5_000 + PIN_LOCK_DURATION_MS);
        assert_eq!(
            later.locked_until(SessionDomain::Secure, 5_000 + PIN_LOCK_DURATION_MS),
            None
        );
        assert!(!later.matches_persisted(&loaded));
        assert_eq!(later.generation(SessionDomain::Secure), 4);
        assert_eq!(later.generation(SessionDomain::Compat), 0);
    }

    #[cfg(unix)]
    #[test]
    fn load_secrets_tightens_wide_existing_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("secrets-wide-mode");
        let doc = AuthCore::new(2).expect("core").to_secrets_doc(1_000, None);
        persist_secrets(dir.path(), &doc).expect("persist");
        let path = dir.path().join(SECRETS_FILE);
        // 模拟外部渠道（复制 / 备份还原 / 放宽的 umask）留下的宽权限文件。
        let mut wide = fs::metadata(&path).expect("meta").permissions();
        wide.set_mode(0o644);
        fs::set_permissions(&path, wide).expect("chmod");
        assert_eq!(crate::testutil::mode_of(&path), 0o644);
        // 即使内容与内存状态一致（`matches_persisted` 命中、不会再写盘），加载也必须收紧权限。
        let SecretsLoaded::Parsed(loaded) = load_secrets(dir.path()).expect("load") else {
            panic!("expected parsed secrets");
        };
        assert_eq!(loaded, doc);
        let mut restarted = AuthCore::new(0).expect("core");
        restarted.restore_persisted(&loaded, 2_000);
        assert!(
            restarted.matches_persisted(&loaded),
            "内容一致时 node 侧会跳过 persist，权限只能靠加载时收紧"
        );
        assert_eq!(crate::testutil::mode_of(&path), 0o600);
    }

    #[test]
    fn corrupt_secrets_recover_as_fresh() {
        let dir = TempDir::new("secrets-corrupt");
        fs::write(dir.path().join(SECRETS_FILE), b"{ not json").expect("write");
        assert_eq!(
            load_secrets(dir.path()).expect("load"),
            SecretsLoaded::Corrupt
        );
        fs::write(
            dir.path().join(SECRETS_FILE),
            br#"{"version":99,"generation":1,"failed_attempts":0,"locked_until_ms":null,"saved_at_ms":0}"#,
        )
        .expect("write");
        assert_eq!(
            load_secrets(dir.path()).expect("load"),
            SecretsLoaded::Corrupt
        );
        // 目录冒充文件 → 损坏。
        let other = TempDir::new("secrets-dir");
        fs::create_dir(other.path().join(SECRETS_FILE)).expect("mkdir");
        assert_eq!(
            load_secrets(other.path()).expect("load"),
            SecretsLoaded::Corrupt
        );
        // 不存在的 app_data_dir → 不可达（不静默当作缺失）。
        let missing = other.path().join("nope");
        assert!(load_secrets(&missing).is_err());
    }
}
