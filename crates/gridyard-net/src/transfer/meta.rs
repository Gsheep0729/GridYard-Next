// SPDX-License-Identifier: MIT OR Apache-2.0
//! 续传元数据 `.part.meta`（规格 `01` §11、`03` §2 目录布局）：不可变快照 + 无覆盖发布。
//!
//! # 落盘模型（实现细则，`T-011`）
//!
//! - 目录：`<app_data_dir>/staging/part-meta/`；文件名 `<meta_id 32 hex>.<seq 8 位十进制>.part.meta`，
//!   即「含随机后缀与单调序号并以 `.part.meta` 结尾」。
//! - **从不原地改写、从不覆盖式改名**：每次更新写临时文件 `<名>.tmp`（`create_new(true)` + `0600`）
//!   → `sync_all` → `gridyard_fs_atomic::publish_once` 发布到新序号名 → 成功后 `unlink` 上一快照。
//! - 文件格式：首行 `gridyard-part-meta.v1 <BLAKE3(body) hex>`，其后为 JSON 正文；解析时校验摘要
//!   （即「前缀校验」）。崩溃残留多份时取「序号最高且能通过校验」者，其余视为垃圾清理。
//! - 本 crate 不在 `replace_owned_state_file` 调用方白名单内，故**不**走该 API。
//!
//! 暂存配额 `10 GiB`、TTL `86400 s`，超限按 LRU 清理（`ResumeExpired`）。
//! 索引 [`StagingStore`] 为进程内异步互斥表：锁内只做 map 操作，文件 I/O 一律在锁外执行。

use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::api::PeerId;
use gridyard_fs_atomic::{
    CompatJournal, PublishError, Trace, publish_compat_journaled, publish_once,
    publish_with_avoidance,
};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{FixedHex, Hex64, SessionId, encode_hex_into, u64_decimal};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::error::NetError;
use crate::tasks::TaskOwner;
use crate::util::now_ms;

/// 续传元数据子目录（相对 `app_data_dir`）。
pub(crate) const STAGING_SUBDIR: &str = "staging/part-meta";
/// 暂存总配额默认值（`10 GiB`）。
pub(crate) const DEFAULT_QUOTA_BYTES: u64 = 10 << 30;
/// 暂存 TTL 默认值（`86400 s`）。
pub(crate) const DEFAULT_TTL_MS: u64 = 86_400_000;
/// 快照文件首行前缀。
const SNAPSHOT_MAGIC: &str = "gridyard-part-meta.v1";
/// `.part.meta` 统一后缀。
const META_SUFFIX: &str = ".part.meta";
/// 临时文件后缀（不以 `.part.meta` 结尾，扫描时不会被当作有效快照）。
const TEMP_SUFFIX: &str = ".tmp";
/// 单份快照文件大小上限（含首行；`4096` 条哈希约 `262 KiB`，留足余量）。
const MAX_SNAPSHOT_BYTES: u64 = 512 * 1024;
/// `name (n)` 目录避让上限（与文件一致）。
const MAX_DIR_AVOID: u32 = 64;

/// 续传元数据的内存索引键：`(session_id, manifest_id, file_index)`。
pub(crate) type MetaKey = (SessionId, Hex64, u32);

/// 元数据错误。
#[derive(Debug)]
pub(crate) enum MetaError {
    /// `.part.meta` 损坏或无法解析（规范码 `CorruptedMeta`；前缀校验失败为 `InvalidPrefix`）。
    Corrupted(&'static str),
    /// 底层 I/O 失败。
    Io(io::Error),
}

impl From<io::Error> for MetaError {
    fn from(value: io::Error) -> Self {
        MetaError::Io(value)
    }
}

impl MetaError {
    /// 对应规范错误码：前缀类原因为 `InvalidPrefix`，其余损坏为 `CorruptedMeta`。
    pub(crate) fn resume_code(&self) -> ErrorCode {
        match self {
            MetaError::Corrupted(reason) if reason.starts_with("prefix") => {
                ErrorCode::InvalidPrefix
            }
            MetaError::Corrupted(_) => ErrorCode::CorruptedMeta,
            MetaError::Io(error) => {
                let _ = error.kind();
                ErrorCode::IoError
            }
        }
    }
}

/// 一条续传记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PartMeta {
    /// 格式版本（恒为 `1`）。
    pub version: u32,
    /// 所属传输会话。
    pub session_id: SessionId,
    /// 清单核心摘要（绑定五元组之一）。
    pub manifest_id: Hex64,
    /// 文件条目索引。
    pub file_index: u32,
    /// 文件字节数。
    #[serde(with = "u64_decimal")]
    pub file_size: u64,
    /// 块长。
    pub chunk_size: u32,
    /// 整文件根哈希。
    pub blake3_root: Hex64,
    /// 记录随机标识（`32` 位小写 hex），即快照文件名前缀。
    pub meta_id: String,
    /// `.part` 文件绝对路径。
    pub part_path: String,
    /// 已校验的未压缩偏移（恒为 `chunk_size` 整数倍）。
    #[serde(with = "u64_decimal")]
    pub verified_offset: u64,
    /// 已校验各块的 `chunk_blake3`（按偏移升序）。
    pub chunk_hashes: Vec<Hex64>,
    /// 创建时刻（Unix 纪元毫秒）。
    #[serde(with = "u64_decimal")]
    pub created_at_ms: u64,
    /// 最近更新时刻（Unix 纪元毫秒，LRU 依据）。
    #[serde(with = "u64_decimal")]
    pub updated_at_ms: u64,
}

/// 生成 `32` 位小写 hex 随机串（`ring::rand::SystemRandom`，失败不降级为时间戳）。
pub(crate) fn random_hex32() -> Result<String, io::Error> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 16];
    rng.fill(&mut bytes)
        .map_err(|_| io::Error::other("rng unavailable"))?;
    let mut out = String::with_capacity(32);
    encode_hex_into(&bytes, &mut out);
    Ok(out)
}

/// 快照正式文件名。
pub(crate) fn snapshot_name(meta_id: &str, seq: u32) -> String {
    format!("{meta_id}.{seq:08}{META_SUFFIX}")
}

/// 编码一份快照文件内容（首行 `magic + 摘要`，其后 JSON 正文）。
pub(crate) fn encode_snapshot(meta: &PartMeta) -> Result<Vec<u8>, MetaError> {
    let body = serde_json::to_vec(meta).map_err(|_| MetaError::Corrupted("encode"))?;
    let digest = blake3::hash(&body);
    let mut hex = String::with_capacity(64);
    encode_hex_into(digest.as_bytes(), &mut hex);
    let mut out = Vec::with_capacity(body.len() + 96);
    out.extend_from_slice(SNAPSHOT_MAGIC.as_bytes());
    out.push(b' ');
    out.extend_from_slice(hex.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(&body);
    Ok(out)
}

/// 解析一份快照文件内容并校验摘要。
pub(crate) fn decode_snapshot(bytes: &[u8]) -> Result<PartMeta, MetaError> {
    let newline = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or(MetaError::Corrupted("missing_header"))?;
    let header =
        std::str::from_utf8(&bytes[..newline]).map_err(|_| MetaError::Corrupted("header_utf8"))?;
    let mut parts = header.split(' ');
    let (magic, digest_hex) = match (parts.next(), parts.next(), parts.next()) {
        (Some(m), Some(d), None) => (m, d),
        _ => return Err(MetaError::Corrupted("header_shape")),
    };
    if magic != SNAPSHOT_MAGIC {
        return Err(MetaError::Corrupted("header_magic"));
    }
    let want: [u8; 32] = FixedHex::<32>::from_hex(digest_hex)
        .map(|d| d.to_bytes())
        .ok_or(MetaError::Corrupted("header_digest"))?;
    let body = &bytes[newline + 1..];
    if blake3::hash(body).as_bytes() != &want {
        return Err(MetaError::Corrupted("digest_mismatch"));
    }
    let meta: PartMeta = serde_json::from_slice(body).map_err(|_| MetaError::Corrupted("json"))?;
    if meta.version != 1 {
        return Err(MetaError::Corrupted("version"));
    }
    Ok(meta)
}

/// 把 `PublishError` 映射为规范错误码。
pub(crate) fn publish_error_code(error: &PublishError) -> ErrorCode {
    match error {
        PublishError::Collision => ErrorCode::Collision,
        PublishError::DiskPublishUnsupportedFs => ErrorCode::DiskPublishUnsupportedFs,
        PublishError::UnsupportedPlatform => ErrorCode::UnsupportedPlatform,
        PublishError::Io(_) => ErrorCode::IoError,
        PublishError::PublishedButSourceRetained(_) => ErrorCode::PublishedButSourceRetained,
    }
}

/// 脱敏静态原因（供日志）。
pub(crate) fn publish_error_reason(error: &PublishError) -> &'static str {
    match error {
        PublishError::Collision => "publish_collision",
        PublishError::DiskPublishUnsupportedFs => "publish_unsupported_fs",
        PublishError::PublishedButSourceRetained(_) => "publish_source_retained",
        PublishError::UnsupportedPlatform => "publish_unsupported_platform",
        PublishError::Io(_) => "publish_io",
    }
}

/// 以 `create_new(true)` + `0600` 打开临时文件。
fn open_private_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// 写出一份新快照（阻塞）。
///
/// 临时文件 → `sync_all` → [`publish_once`] 到 `seq` 名 → 成功后 `unlink` 上一快照 `previous`。
/// 目标名已存在（崩溃残留的同序号快照）时以更高序号重试，**绝不覆盖**。返回新快照路径。
pub(crate) fn write_snapshot(
    dir: &Path,
    meta: &PartMeta,
    seq: u32,
    previous: Option<&Path>,
) -> Result<PathBuf, MetaError> {
    fs::create_dir_all(dir)?;
    let mut seq = seq;
    for _ in 0..16 {
        let bytes = encode_snapshot(meta)?;
        let temp_path = dir.join(format!(
            "{}.{}{TEMP_SUFFIX}",
            snapshot_name(&meta.meta_id, seq),
            random_hex32()?
        ));
        let write_result = (|| -> io::Result<()> {
            let mut file = open_private_new(&temp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()
        })();
        if let Err(err) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(MetaError::Io(err));
        }
        let final_path = dir.join(snapshot_name(&meta.meta_id, seq));
        let mut trace = Trace::default();
        match publish_once(&temp_path, &final_path, &mut trace) {
            Ok(()) => {
                if let Some(previous) = previous
                    && previous != final_path
                {
                    let _ = fs::remove_file(previous);
                }
                return Ok(final_path);
            }
            Err(PublishError::Collision) => {
                let _ = fs::remove_file(&temp_path);
                seq = seq.saturating_add(1);
            }
            Err(err) => {
                let _ = fs::remove_file(&temp_path);
                tracing::debug!(
                    target: "gridyard_net::meta",
                    reason = publish_error_reason(&err),
                    "part meta publish failed"
                );
                return Err(MetaError::Io(io::Error::other(publish_error_reason(&err))));
            }
        }
    }
    Err(MetaError::Corrupted("seq_exhausted"))
}

/// 读取并校验一份快照。
pub(crate) fn read_snapshot(path: &Path) -> Result<PartMeta, MetaError> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_SNAPSHOT_BYTES {
        return Err(MetaError::Corrupted("size"));
    }
    decode_snapshot(&fs::read(path)?)
}

/// 快照文件名解析结果。
#[derive(Debug, PartialEq, Eq)]
struct ParsedName {
    meta_id: String,
    seq: u32,
    temp: bool,
}

fn is_lowercase_hex(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn parse_name(name: &str) -> Option<ParsedName> {
    if let Some(stem) = name.strip_suffix(TEMP_SUFFIX) {
        let inner = parse_name(stem)?;
        return Some(ParsedName {
            meta_id: inner.meta_id,
            seq: inner.seq,
            temp: true,
        });
    }
    let stem = name.strip_suffix(META_SUFFIX)?;
    let (meta_id, seq) = stem.rsplit_once('.')?;
    if meta_id.len() != 32 || !is_lowercase_hex(meta_id) {
        return None;
    }
    Some(ParsedName {
        meta_id: meta_id.to_owned(),
        seq: seq.parse::<u32>().ok()?,
        temp: false,
    })
}

/// 目录扫描结果。
#[derive(Debug, Default)]
pub(crate) struct Scan {
    /// 每条记录的最高有效快照 `(路径, 记录)`。
    pub active: Vec<(PathBuf, PartMeta)>,
    /// 应删除的文件（旧序号、损坏、临时残留、无关文件）。
    pub garbage: Vec<PathBuf>,
}

/// 扫描暂存目录：每个 `meta_id` 取「序号最高且能通过校验」者，其余为垃圾。
pub(crate) fn scan_dir(dir: &Path) -> io::Result<Scan> {
    let mut by_meta: HashMap<String, Vec<(u32, PathBuf)>> = HashMap::new();
    let mut garbage = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            garbage.push(entry.path());
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        match parse_name(&name) {
            Some(parsed) if parsed.temp => garbage.push(entry.path()),
            Some(parsed) => by_meta
                .entry(parsed.meta_id)
                .or_default()
                .push((parsed.seq, entry.path())),
            None => garbage.push(entry.path()),
        }
    }
    let mut active = Vec::new();
    for (_, mut snapshots) in by_meta {
        snapshots.sort_by_key(|(seq, _)| *seq);
        let mut chosen: Option<(PathBuf, PartMeta)> = None;
        for (_, path) in snapshots.iter().rev() {
            if let Ok(meta) = read_snapshot(path) {
                chosen = Some((path.clone(), meta));
                break;
            }
        }
        for (_, path) in snapshots {
            if chosen.as_ref().is_none_or(|(p, _)| p != &path) {
                garbage.push(path);
            }
        }
        if let Some(chosen) = chosen {
            active.push(chosen);
        }
    }
    Ok(Scan { active, garbage })
}

/// 删除垃圾文件（尽力而为）。
pub(crate) fn remove_garbage(paths: impl IntoIterator<Item = PathBuf>) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

/// 删除一条暂存记录的全部文件（`.part` 与全部 `.part.meta` 快照）。
pub(crate) fn remove_entry_files(part_path: &Path, meta_dir: &Path, meta_id: &str) {
    let _ = fs::remove_file(part_path);
    if let Ok(entries) = fs::read_dir(meta_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if parse_name(&name).is_some_and(|p| p.meta_id == meta_id) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

/// 校验 `.part` 前缀与记录的块哈希逐块一致（规范码 `InvalidPrefix`）。
///
/// 顺序读取 `[0, verified_offset)`，按 `chunk_size` 切块重算 `BLAKE3` 并与 `chunk_hashes` 比对；
/// 通过后把 `.part` 截断到 `verified_offset`（丢弃快照之后未确认的尾部）。
pub(crate) fn verify_prefix(part_path: &Path, meta: &PartMeta) -> Result<(), MetaError> {
    let mut file = OpenOptions::new().read(true).write(true).open(part_path)?;
    if file.metadata()?.len() < meta.verified_offset {
        return Err(MetaError::Corrupted("prefix_short"));
    }
    let chunk =
        usize::try_from(meta.chunk_size).map_err(|_| MetaError::Corrupted("prefix_chunk_size"))?;
    let mut buffer = vec![0u8; chunk];
    let mut offset = 0u64;
    for want in &meta.chunk_hashes {
        let expected = usize::try_from(
            meta.file_size
                .saturating_sub(offset)
                .min(u64::from(meta.chunk_size)),
        )
        .map_err(|_| MetaError::Corrupted("prefix_length"))?;
        file.read_exact(&mut buffer[..expected])
            .map_err(|_| MetaError::Corrupted("prefix_short"))?;
        if blake3::hash(&buffer[..expected]).as_bytes() != want.as_bytes() {
            return Err(MetaError::Corrupted("prefix_digest"));
        }
        offset += expected as u64;
    }
    if offset != meta.verified_offset {
        return Err(MetaError::Corrupted("prefix_length"));
    }
    file.set_len(offset)?;
    file.sync_all()?;
    Ok(())
}

/// 索引中一条暂存记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StagedEntry {
    /// 索引键。
    pub key: MetaKey,
    /// 随机标识。
    pub meta_id: String,
    /// `.part` 路径。
    pub part_path: PathBuf,
    /// 当前有效快照路径。
    pub meta_path: PathBuf,
    /// 当前快照序号。
    pub seq: u32,
    /// 已校验的未压缩偏移。
    pub verified_offset: u64,
    /// 已校验各块哈希。
    pub chunk_hashes: Vec<Hex64>,
    /// 文件字节数。
    pub file_size: u64,
    /// 块长。
    pub chunk_size: u32,
    /// 整文件根哈希。
    pub blake3_root: Hex64,
    /// 最近更新时刻。
    pub updated_at_ms: u64,
}

impl StagedEntry {
    /// 由快照路径与记录构造。
    pub(crate) fn from_meta(meta_path: PathBuf, meta: PartMeta) -> Self {
        let key = (meta.session_id, meta.manifest_id, meta.file_index);
        let seq = meta_path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(parse_name)
            .map_or(0, |p| p.seq);
        Self {
            key,
            meta_id: meta.meta_id,
            part_path: PathBuf::from(meta.part_path),
            meta_path,
            seq,
            verified_offset: meta.verified_offset,
            chunk_hashes: meta.chunk_hashes,
            file_size: meta.file_size,
            chunk_size: meta.chunk_size,
            blake3_root: meta.blake3_root,
            updated_at_ms: meta.updated_at_ms,
        }
    }

    /// 转回可落盘的记录（`created_at_ms` 在索引中未单独保存，取最近更新时刻）。
    pub(crate) fn to_meta(&self) -> PartMeta {
        PartMeta {
            version: 1,
            session_id: self.key.0,
            manifest_id: self.key.1,
            file_index: self.key.2,
            file_size: self.file_size,
            chunk_size: self.chunk_size,
            blake3_root: self.blake3_root,
            meta_id: self.meta_id.clone(),
            part_path: self.part_path.to_string_lossy().into_owned(),
            verified_offset: self.verified_offset,
            chunk_hashes: self.chunk_hashes.clone(),
            created_at_ms: self.updated_at_ms,
            updated_at_ms: self.updated_at_ms,
        }
    }
}

/// Durable sender-side resume facts. Each generation is an immutable, no-overwrite file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SendResumeSnapshot {
    pub version: u32,
    pub session_id: SessionId,
    #[serde(with = "u64_decimal")]
    pub generation: u64,
    pub peer_id: PeerId,
    pub manifest_id: Hex64,
    pub files: Vec<SendResumeFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SendResumeFile {
    pub index: u32,
    pub rel_path: String,
    pub source_path: String,
    #[serde(with = "u64_decimal")]
    pub size: u64,
    #[serde(with = "u64_decimal")]
    pub mtime_ns: u64,
}

impl SendResumeSnapshot {
    pub(crate) fn from_plan(
        session_id: SessionId,
        generation: u64,
        peer_id: PeerId,
        plan: &super::plan::SendPlan,
    ) -> Self {
        Self {
            version: 1,
            session_id,
            generation,
            peer_id,
            manifest_id: plan.manifest_id(),
            files: plan
                .files
                .iter()
                .map(|file| SendResumeFile {
                    index: file.index,
                    rel_path: file.rel_path.clone(),
                    source_path: file.path.to_string_lossy().into_owned(),
                    size: file.stat.size,
                    mtime_ns: file.stat.mtime_ns,
                })
                .collect(),
        }
    }

    pub(crate) fn matches_plan(&self, plan: &super::plan::SendPlan) -> bool {
        self.version == 1
            && self.manifest_id == plan.manifest_id()
            && self.files.len() == plan.files.len()
            && self.files.iter().zip(&plan.files).all(|(old, current)| {
                old.index == current.index
                    && old.rel_path == current.rel_path
                    && old.source_path == current.path.to_string_lossy()
                    && old.size == current.stat.size
                    && old.mtime_ns == current.stat.mtime_ns
            })
    }
}

fn send_resume_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("staging/send-resume")
}

fn send_resume_path(dir: &Path, session_id: &SessionId, generation: u64) -> PathBuf {
    dir.join(format!(
        "{}.{}.resume",
        session_id.to_hex_string(),
        generation
    ))
}

pub(crate) async fn persist_send_resume(
    app_data_dir: &Path,
    snapshot: SendResumeSnapshot,
    owner: &TaskOwner,
) -> Result<(), NetError> {
    let dir = send_resume_dir(app_data_dir);
    blocking(owner, move || {
        fs::create_dir_all(&dir).map_err(|_| NetError::io("send_resume_dir_create_failed"))?;
        let bytes =
            serde_json::to_vec(&snapshot).map_err(|_| NetError::io("send_resume_encode_failed"))?;
        let path = send_resume_path(&dir, &snapshot.session_id, snapshot.generation);
        let mut file =
            open_private_new(&path).map_err(|_| NetError::io("send_resume_create_failed"))?;
        file.write_all(&bytes)
            .map_err(|_| NetError::io("send_resume_write_failed"))?;
        file.sync_all()
            .map_err(|_| NetError::io("send_resume_sync_failed"))?;
        sync_dir(&dir).map_err(|_| NetError::io("send_resume_dir_sync_failed"))?;
        Ok(())
    })
    .await
}

pub(crate) async fn load_send_resumes(
    app_data_dir: &Path,
    owner: &TaskOwner,
) -> Result<HashMap<SessionId, SendResumeSnapshot>, NetError> {
    let dir = send_resume_dir(app_data_dir);
    blocking(owner, move || {
        let mut latest = HashMap::new();
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(latest),
            Err(_) => return Err(NetError::io("send_resume_scan_failed")),
        };
        for entry in entries {
            let entry = entry.map_err(|_| NetError::io("send_resume_scan_failed"))?;
            if !entry
                .file_type()
                .map_err(|_| NetError::io("send_resume_scan_failed"))?
                .is_file()
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = name.strip_suffix(".resume") else {
                continue;
            };
            let Some((sid, generation)) = stem.split_once('.') else {
                continue;
            };
            let (Some(session_id), Ok(generation)) =
                (SessionId::from_hex(sid), generation.parse::<u64>())
            else {
                continue;
            };
            let metadata = entry
                .metadata()
                .map_err(|_| NetError::io("send_resume_read_failed"))?;
            if metadata.len() > 4 * 1024 * 1024 {
                continue;
            }
            let bytes =
                fs::read(entry.path()).map_err(|_| NetError::io("send_resume_read_failed"))?;
            let Ok(snapshot) = serde_json::from_slice::<SendResumeSnapshot>(&bytes) else {
                continue;
            };
            if snapshot.version != 1
                || snapshot.session_id != session_id
                || snapshot.generation != generation
            {
                continue;
            }
            if latest
                .get(&session_id)
                .is_none_or(|current: &SendResumeSnapshot| current.generation < generation)
            {
                latest.insert(session_id, snapshot);
            }
        }
        Ok(latest)
    })
    .await
}

pub(crate) async fn remove_send_resumes(
    app_data_dir: &Path,
    session_id: SessionId,
    owner: &TaskOwner,
) {
    let dir = send_resume_dir(app_data_dir);
    let _ = blocking(owner, move || {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{}.", session_id.to_hex_string()))
                {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        Ok(())
    })
    .await;
}

struct SessionLease {
    lease_id: u64,
    keys: HashSet<MetaKey>,
    /// 每文件预留上限（通常为文件大小）。已占配额按 `max(verified_offset, ceiling)` 计算，
    /// 避免在途写入被双重计数，同时阻止并发会话超订。
    ceilings: HashMap<MetaKey, u64>,
}

struct StagingState {
    entries: HashMap<MetaKey, StagedEntry>,
    leases: HashMap<SessionId, SessionLease>,
}

/// 活跃接收会话的暂存配额租约；释放或 `Drop` 时归还尚未落盘的预留字节。
pub(crate) struct StagingLease {
    store: Arc<StagingStore>,
    session_id: SessionId,
    lease_id: u64,
}

impl StagingLease {
    /// 某文件发布或丢弃后立即释放其预留上限与防淘汰标记。
    pub(crate) fn release_key(&self, key: &MetaKey) {
        let mut state = self.store.lock_state();
        if let Some(lease) = state.leases.get_mut(&self.session_id)
            && lease.lease_id == self.lease_id
        {
            lease.keys.remove(key);
            lease.ceilings.remove(key);
        }
    }
}

impl Drop for StagingLease {
    fn drop(&mut self) {
        let mut state = self.store.lock_state();
        if state
            .leases
            .get(&self.session_id)
            .is_some_and(|lease| lease.lease_id == self.lease_id)
        {
            state.leases.remove(&self.session_id);
        }
    }
}

/// 续传暂存索引（进程内，短同步锁；锁内绝不做文件 I/O，也不跨 `.await` 持有）。
pub(crate) struct StagingStore {
    dir: PathBuf,
    quota_bytes: u64,
    ttl_ms: u64,
    state: Mutex<StagingState>,
    next_lease_id: AtomicU64,
    /// 清理等阻塞删除任务登记到节点统一所有权树，保证停机时被显式 join。
    owner: Arc<TaskOwner>,
}

/// 在共享 [`TaskOwner`] 上以 `spawn_blocking` 运行一段阻塞文件 I/O，并登记进统一 join 账本。
pub(crate) async fn blocking<T, F>(owner: &TaskOwner, work: F) -> Result<T, NetError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, NetError> + Send + 'static,
{
    owner.blocking(work).await
}

fn active_charge(
    state: &StagingState,
    exclude_session: Option<SessionId>,
    skip_keys: &HashSet<MetaKey>,
) -> u64 {
    let mut leased_keys: HashSet<MetaKey> = HashSet::new();
    let mut total = 0u64;
    for (sid, lease) in &state.leases {
        if exclude_session == Some(*sid) {
            continue;
        }
        for (key, ceiling) in &lease.ceilings {
            leased_keys.insert(*key);
            let existing = state
                .entries
                .get(key)
                .map_or(0, |entry| entry.verified_offset);
            total = total.saturating_add((*ceiling).max(existing));
        }
    }
    for (key, entry) in &state.entries {
        if skip_keys.contains(key) || leased_keys.contains(key) {
            continue;
        }
        if exclude_session == Some(key.0) {
            continue;
        }
        total = total.saturating_add(entry.verified_offset);
    }
    total
}

impl StagingStore {
    fn lock_state(&self) -> std::sync::MutexGuard<'_, StagingState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 扫描暂存目录并按 TTL / 配额做一次启动清扫；返回 `(store, 被清理记录数)`。
    pub(crate) async fn open(
        app_data_dir: &Path,
        quota_bytes: u64,
        ttl_ms: u64,
        owner: Arc<TaskOwner>,
    ) -> Result<(Self, u64), NetError> {
        let dir = app_data_dir.join(STAGING_SUBDIR);
        let owner_for_store = Arc::clone(&owner);
        blocking(owner.as_ref(), move || {
            fs::create_dir_all(&dir).map_err(|_| NetError::io("staging_dir_create_failed"))?;
            let mut scan = scan_dir(&dir).map_err(|_| NetError::io("staging_scan_failed"))?;
            remove_garbage(std::mem::take(&mut scan.garbage));
            let now = now_ms();
            let mut evicted = 0u64;
            let mut metas: Vec<(PathBuf, PartMeta)> = scan.active;
            // TTL：超期的整条记录（`.part` + 全部快照）删除。
            metas.retain(|(_, meta)| {
                let expired = now.saturating_sub(meta.updated_at_ms) > ttl_ms;
                if expired {
                    remove_entry_files(Path::new(&meta.part_path), &dir, &meta.meta_id);
                    evicted += 1;
                }
                !expired
            });
            // 配额：LRU（最久未更新者优先）直至合计 ≤ quota。
            let mut total: u64 = metas.iter().map(|(_, m)| m.verified_offset).sum();
            metas.sort_by_key(|(_, m)| m.updated_at_ms);
            while total > quota_bytes {
                let Some((path, meta)) = metas.first().cloned() else {
                    break;
                };
                remove_entry_files(Path::new(&meta.part_path), &dir, &meta.meta_id);
                total = total.saturating_sub(meta.verified_offset);
                evicted += 1;
                metas.remove(0);
                let _ = path;
            }
            let map: HashMap<MetaKey, StagedEntry> = metas
                .into_iter()
                .map(|(path, meta)| (key_of(&meta), StagedEntry::from_meta(path, meta)))
                .collect();
            Ok((
                Self {
                    dir,
                    quota_bytes,
                    ttl_ms,
                    state: Mutex::new(StagingState {
                        entries: map,
                        leases: HashMap::new(),
                    }),
                    next_lease_id: AtomicU64::new(1),
                    owner: owner_for_store,
                },
                evicted,
            ))
        })
        .await
    }

    /// 暂存目录。
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// 查询一条暂存记录。
    pub(crate) async fn get(&self, key: &MetaKey) -> Option<StagedEntry> {
        self.lock_state().entries.get(key).cloned()
    }

    /// 插入或替换一条记录。
    pub(crate) async fn insert(&self, entry: StagedEntry) {
        self.lock_state().entries.insert(entry.key, entry);
    }

    /// 移除并返回一条记录。
    pub(crate) async fn remove(&self, key: &MetaKey) -> Option<StagedEntry> {
        self.lock_state().entries.remove(key)
    }

    /// Remove every unpublished entry owned by this session, keeping published user files.
    pub(crate) async fn remove_session(&self, session_id: &SessionId) {
        let victims = {
            let mut state = self.lock_state();
            state.leases.remove(session_id);
            let protected: HashSet<MetaKey> = state
                .leases
                .values()
                .flat_map(|lease| lease.keys.iter().copied())
                .collect();
            let keys: Vec<_> = state
                .entries
                .keys()
                .filter(|key| key.0 == *session_id && !protected.contains(key))
                .copied()
                .collect();
            keys.into_iter()
                .filter_map(|key| state.entries.remove(&key))
                .collect()
        };
        self.delete_entries(victims).await;
    }

    /// 当前暂存总字节数（已登记 `.part` 的 `verified_offset` 之和，单元测试观测辅助）。
    #[cfg(test)]
    pub(crate) async fn total_bytes(&self) -> u64 {
        self.lock_state()
            .entries
            .values()
            .map(|e| e.verified_offset)
            .sum()
    }

    /// 当前已占与活跃租约预留字节合计（单元测试观测辅助）。
    #[cfg(test)]
    pub(crate) async fn accounted_bytes(&self) -> u64 {
        let state = self.lock_state();
        active_charge(&state, None, &HashSet::new())
    }

    /// 为活跃接收会话原子申请配额租约并保护其条目免受其他会话淘汰。
    ///
    /// 若剔除全部非活跃可恢复条目后仍无法满足配额，则返回 `DiskFull` 且**不**删除任何条目。
    pub(crate) fn reserve_lease(
        self: &Arc<Self>,
        session_id: SessionId,
        keep: &[MetaKey],
        ceilings: HashMap<MetaKey, u64>,
        now: u64,
    ) -> Result<(StagingLease, Vec<StagedEntry>), NetError> {
        let mut state = self.lock_state();
        let mut protected: HashSet<MetaKey> = keep.iter().copied().collect();
        protected.extend(ceilings.keys().copied());
        for (sid, lease) in &state.leases {
            if *sid != session_id {
                protected.extend(lease.keys.iter().copied());
            }
        }
        let expired: HashSet<MetaKey> = state
            .entries
            .values()
            .filter(|e| {
                !protected.contains(&e.key) && now.saturating_sub(e.updated_at_ms) > self.ttl_ms
            })
            .map(|e| e.key)
            .collect();
        let mut this_session_charge = 0u64;
        for (key, ceiling) in &ceilings {
            let existing = state
                .entries
                .get(key)
                .filter(|_| !expired.contains(key))
                .map_or(0, |entry| entry.verified_offset);
            this_session_charge = this_session_charge.saturating_add((*ceiling).max(existing));
        }
        for (key, entry) in &state.entries {
            if key.0 == session_id && !ceilings.contains_key(key) && !expired.contains(key) {
                this_session_charge = this_session_charge.saturating_add(entry.verified_offset);
            }
        }
        let mut base_used = active_charge(&state, Some(session_id), &expired);
        let mut candidates: Vec<(u64, MetaKey, u64)> = state
            .entries
            .values()
            .filter(|e| !protected.contains(&e.key) && !expired.contains(&e.key))
            .map(|e| (e.updated_at_ms, e.key, e.verified_offset))
            .collect();
        candidates.sort();
        let mut evict_keys: Vec<MetaKey> = Vec::new();
        for (_, key, size) in candidates {
            if base_used.saturating_add(this_session_charge) <= self.quota_bytes {
                break;
            }
            base_used = base_used.saturating_sub(size);
            evict_keys.push(key);
        }
        if base_used.saturating_add(this_session_charge) > self.quota_bytes {
            return Err(NetError::new(ErrorCode::DiskFull, "staging_quota_exceeded"));
        }
        let mut victims: Vec<StagedEntry> = Vec::with_capacity(expired.len() + evict_keys.len());
        for key in expired {
            if let Some(entry) = state.entries.remove(&key) {
                victims.push(entry);
            }
        }
        for key in evict_keys {
            if let Some(entry) = state.entries.remove(&key) {
                victims.push(entry);
            }
        }
        let lease_id = self.next_lease_id.fetch_add(1, Ordering::Relaxed);
        let mut lease_keys: HashSet<MetaKey> = keep.iter().copied().collect();
        lease_keys.extend(ceilings.keys().copied());
        state.leases.insert(
            session_id,
            SessionLease {
                lease_id,
                keys: lease_keys,
                ceilings,
            },
        );
        Ok((
            StagingLease {
                store: Arc::clone(self),
                session_id,
                lease_id,
            },
            victims,
        ))
    }

    /// 为新到字节预留配额：先剔除超期记录，再按 LRU 剔除直至 `total + incoming ≤ quota`；
    /// `keep` 中的键与全部活跃租约键绝不剔除。无法满足配额时返回 `DiskFull` 且不删任何条目。
    #[cfg(test)]
    pub(crate) async fn reserve(
        &self,
        keep: &[MetaKey],
        incoming: u64,
        now: u64,
    ) -> Result<Vec<StagedEntry>, NetError> {
        let mut state = self.lock_state();
        let mut protected: HashSet<MetaKey> = keep.iter().copied().collect();
        for lease in state.leases.values() {
            protected.extend(lease.keys.iter().copied());
        }
        let expired: HashSet<MetaKey> = state
            .entries
            .values()
            .filter(|e| {
                !protected.contains(&e.key) && now.saturating_sub(e.updated_at_ms) > self.ttl_ms
            })
            .map(|e| e.key)
            .collect();
        let mut total = active_charge(&state, None, &expired);
        let mut candidates: Vec<(u64, MetaKey, u64)> = state
            .entries
            .values()
            .filter(|e| !protected.contains(&e.key) && !expired.contains(&e.key))
            .map(|e| (e.updated_at_ms, e.key, e.verified_offset))
            .collect();
        candidates.sort();
        let mut evict_keys: Vec<MetaKey> = Vec::new();
        for (_, key, size) in candidates {
            if total.saturating_add(incoming) <= self.quota_bytes {
                break;
            }
            total = total.saturating_sub(size);
            evict_keys.push(key);
        }
        if total.saturating_add(incoming) > self.quota_bytes {
            return Err(NetError::new(ErrorCode::DiskFull, "staging_quota_exceeded"));
        }
        let mut victims: Vec<StagedEntry> = Vec::with_capacity(expired.len() + evict_keys.len());
        for key in expired {
            if let Some(entry) = state.entries.remove(&key) {
                victims.push(entry);
            }
        }
        for key in evict_keys {
            if let Some(entry) = state.entries.remove(&key) {
                victims.push(entry);
            }
        }
        Ok(victims)
    }

    /// 删除一批受害记录的文件（阻塞 I/O，在锁外执行；登记到节点统一所有权树）。
    pub(crate) async fn delete_entries(&self, victims: Vec<StagedEntry>) {
        if victims.is_empty() {
            return;
        }
        let dir = self.dir.clone();
        let _ = self
            .owner
            .blocking(move || {
                for victim in victims {
                    remove_entry_files(&victim.part_path, &dir, &victim.meta_id);
                }
                Ok(())
            })
            .await;
    }
}

fn key_of(meta: &PartMeta) -> MetaKey {
    (meta.session_id, meta.manifest_id, meta.file_index)
}

/// 以追加方式重新打开既有 `.part`（续传）。
pub(crate) fn reopen_part(part_path: &Path) -> io::Result<File> {
    OpenOptions::new().append(true).open(part_path)
}

/// 发布结果（含是否走非原子兼容发布模式）。
pub(crate) struct PublishOutcome {
    /// 最终发布路径。
    pub path: PathBuf,
    /// `true` 表示走了 `publish_compat_journaled`（非原子可见，崩溃遗留须告警）。
    pub used_compat_mode: bool,
}

/// 按运行时开关发布暂存文件：
/// - `compat_publish_mode == false`（默认）：严格走 [`publish_with_avoidance`]，
///   不支持原子无覆盖的文件系统必须 fail-closed 返回 `DiskPublishUnsupportedFs`；
/// - `compat_publish_mode == true`：显式走 [`publish_compat_journaled`]（意图日志写入
///   `<app_data_dir>/compat-publish.journal`；非原子可见，崩溃遗留须告警）。
pub(crate) fn publish_entry_with_mode(
    part_path: &Path,
    dest_dir: &Path,
    desired_name: &str,
    compat_publish_mode: bool,
    app_data_dir: &Path,
) -> Result<PublishOutcome, PublishError> {
    if !compat_publish_mode {
        let mut trace = Trace::default();
        let path = publish_with_avoidance(part_path, dest_dir, desired_name, &mut trace)?;
        return Ok(PublishOutcome {
            path,
            used_compat_mode: false,
        });
    }
    let journal = CompatJournal::open(app_data_dir)?;
    let path = publish_compat_journaled(&journal, part_path, dest_dir, desired_name)?;
    Ok(PublishOutcome {
        path,
        used_compat_mode: true,
    })
}

/// 独占创建空目录（已存在则 `name (n)` 避让），返回最终目录路径。
pub(crate) fn create_empty_dir(dest_dir: &Path, desired_name: &str) -> io::Result<PathBuf> {
    for attempt in 0..=MAX_DIR_AVOID {
        let candidate = dest_dir.join(gridyard_fs_atomic::avoided_dir_name(desired_name, attempt));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "empty dir name avoidance exhausted",
    ))
}

/// 目录耐久化同步：Unix 刷新目录句柄，Windows 遵循 `fs-atomic` 的有记录平台边界。
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let _ = dir;
        return Ok(());
    }
    #[cfg(not(windows))]
    {
        File::open(dir)?.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let index = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "gridyard-net-unit-meta-{}-{tag}-{index}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn meta(id: u8, offset: u64) -> PartMeta {
        PartMeta {
            version: 1,
            session_id: SessionId::from_bytes([id; 16]),
            manifest_id: Hex64::from_bytes([id; 32]),
            file_index: 0,
            file_size: 1_048_576,
            chunk_size: 65_536,
            blake3_root: Hex64::default(),
            meta_id: random_hex32().unwrap(),
            part_path: "/tmp/x.part.00000000000000000000000000000000".to_owned(),
            verified_offset: offset,
            chunk_hashes: Vec::new(),
            created_at_ms: 1,
            updated_at_ms: 1,
        }
    }

    fn list(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn snapshot_round_trip_and_digest_check() {
        let m = meta(1, 65_536);
        let bytes = encode_snapshot(&m).unwrap();
        assert_eq!(decode_snapshot(&bytes).unwrap(), m);
        // 任意 1 位篡改 → 摘要不符 → CorruptedMeta。
        let mut tampered = bytes.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 0x01;
        assert_eq!(
            decode_snapshot(&tampered).unwrap_err().resume_code(),
            ErrorCode::CorruptedMeta
        );
        assert!(decode_snapshot(b"no newline here").is_err());
    }

    #[test]
    fn write_snapshot_publishes_new_seq_and_unlinks_previous() {
        let dir = TempDir::new("snapshot");
        let meta_dir = dir.path().join("part-meta");
        let mut m = meta(2, 0);
        let first = write_snapshot(&meta_dir, &m, 1, None).unwrap();
        assert!(first.exists());
        m.verified_offset = 65_536;
        let second = write_snapshot(&meta_dir, &m, 2, Some(&first)).unwrap();
        assert!(second.exists());
        assert!(!first.exists(), "previous snapshot must be unlinked");
        assert_eq!(read_snapshot(&second).unwrap().verified_offset, 65_536);
        let names = list(&meta_dir);
        assert_eq!(names.len(), 1);
        assert!(names[0].ends_with(".part.meta"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&second).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn write_snapshot_never_overwrites_existing_seq() {
        let dir = TempDir::new("nooverwrite");
        let meta_dir = dir.path().join("part-meta");
        let a = meta(3, 1);
        // 人为占用同 meta_id 的 seq 1（模拟崩溃残留）。
        let existing = meta_dir.join(snapshot_name(&a.meta_id, 1));
        fs::create_dir_all(&meta_dir).unwrap();
        fs::write(&existing, encode_snapshot(&a).unwrap()).unwrap();
        let original = fs::read(&existing).unwrap();
        let written = write_snapshot(&meta_dir, &a, 1, None).unwrap();
        assert_ne!(written, existing);
        assert_eq!(fs::read(&existing).unwrap(), original, "never overwritten");
        assert!(written.exists());
    }

    #[test]
    fn scan_picks_highest_valid_seq_and_marks_rest_garbage() {
        let dir = TempDir::new("scan");
        let meta_dir = dir.path().join("part-meta");
        let mut m = meta(4, 0);
        let id = m.meta_id.clone();
        write_snapshot(&meta_dir, &m, 1, None).unwrap();
        m.verified_offset = 131_072;
        write_snapshot(&meta_dir, &m, 3, None).unwrap();
        // seq 2：伪造为损坏（内容不匹配摘要）。
        let corrupt = meta_dir.join(snapshot_name(&id, 2));
        fs::write(&corrupt, b"garbage").unwrap();
        // 临时残留与无关文件。
        fs::write(meta_dir.join(format!("{}.00000005{TEMP_SUFFIX}", id)), b"t").unwrap();
        fs::write(meta_dir.join("unrelated.txt"), b"u").unwrap();
        let scan = scan_dir(&meta_dir).unwrap();
        assert_eq!(scan.active.len(), 1);
        assert_eq!(scan.active[0].1.verified_offset, 131_072);
        assert_eq!(scan.garbage.len(), 4);
        remove_garbage(scan.garbage);
        let names = list(&meta_dir);
        assert_eq!(names, vec![snapshot_name(&id, 3)]);
    }

    #[test]
    fn verify_prefix_detects_tamper_and_truncates_tail() {
        let dir = TempDir::new("prefix");
        let chunk_size = 65_536u32;
        let data: Vec<u8> = (0..(chunk_size as usize * 2 + 10))
            .map(|i| (i % 251) as u8)
            .collect();
        let part = dir.path().join("f.part.abcd");
        fs::write(&part, &data).unwrap();
        let hashes: Vec<Hex64> = data[..chunk_size as usize * 2]
            .chunks(chunk_size as usize)
            .map(|c| Hex64::from_bytes(*blake3::hash(c).as_bytes()))
            .collect();
        let mut m = meta(5, chunk_size as u64 * 2);
        m.chunk_size = chunk_size;
        m.file_size = data.len() as u64;
        m.chunk_hashes = hashes.clone();
        verify_prefix(&part, &m).unwrap();
        // 未确认尾部（10 B）被截断。
        assert_eq!(
            fs::metadata(&part).unwrap().len(),
            u64::from(chunk_size) * 2
        );
        // 1 位篡改 → InvalidPrefix。
        let mut tampered = data[..chunk_size as usize * 2].to_vec();
        tampered[70_000] ^= 0x80;
        fs::write(&part, &tampered).unwrap();
        assert_eq!(
            verify_prefix(&part, &m).unwrap_err().resume_code(),
            ErrorCode::InvalidPrefix
        );
        // `.part` 短于记录偏移 → InvalidPrefix。
        fs::write(&part, &data[..1000]).unwrap();
        assert_eq!(
            verify_prefix(&part, &m).unwrap_err().resume_code(),
            ErrorCode::InvalidPrefix
        );
    }

    #[tokio::test]
    async fn staging_store_sweeps_ttl_and_lru_quota() {
        let dir = TempDir::new("store");
        let app = dir.path().join("app");
        let meta_dir = app.join(STAGING_SUBDIR);
        fs::create_dir_all(&meta_dir).unwrap();
        let mut files = Vec::new();
        for i in 1..=3u8 {
            let part = dir.path().join(format!("p{i}.part.x"));
            fs::write(&part, vec![0u8; 1000]).unwrap();
            let mut m = meta(i, 1000);
            m.part_path = part.to_string_lossy().into_owned();
            m.updated_at_ms = now_ms() - u64::from(4 - i) * 1_000;
            write_snapshot(&meta_dir, &m, 1, None).unwrap();
            files.push(part);
        }
        // 配额 2500：LRU 剔除最旧一条（合计 3000 > 2500）。
        let owner = Arc::new(TaskOwner::new());
        let (store, evicted) = StagingStore::open(&app, 2_500, DEFAULT_TTL_MS, owner)
            .await
            .unwrap();
        assert_eq!(evicted, 1);
        assert!(
            !files[0].exists(),
            "oldest (updated earliest) is evicted first"
        );
        assert!(files[1].exists() && files[2].exists());
        assert_eq!(store.total_bytes().await, 2_000);
        // 运行期 reserve：再要求 1000 B，再剔除一条。
        let victims = store.reserve(&[], 1_000, now_ms()).await.unwrap();
        assert_eq!(victims.len(), 1);
        assert_eq!(victims[0].key.0, SessionId::from_bytes([2u8; 16]));
        store.delete_entries(victims).await;
        assert!(!files[1].exists());
        // TTL：把时钟推到未来 → 全部超期。
        let victims = store
            .reserve(&[], 0, now_ms() + DEFAULT_TTL_MS + 1)
            .await
            .unwrap();
        assert_eq!(victims.len(), 1);
        store.delete_entries(victims).await;
        assert!(!files[2].exists());
        assert_eq!(store.total_bytes().await, 0);
    }

    #[tokio::test]
    async fn staging_store_protects_active_lease_and_enforces_reservation_quota() {
        let dir = TempDir::new("lease-quota");
        let app = dir.path().join("app");
        let meta_dir = app.join(STAGING_SUBDIR);
        fs::create_dir_all(&meta_dir).unwrap();
        let now = now_ms();
        let part_a = dir.path().join("a.part.x");
        fs::write(&part_a, vec![0u8; 400]).unwrap();
        let mut ma = meta(1, 400);
        ma.file_size = 1_000;
        ma.part_path = part_a.to_string_lossy().into_owned();
        ma.updated_at_ms = now.saturating_sub(10_000);
        write_snapshot(&meta_dir, &ma, 1, None).unwrap();
        let key_a = key_of(&ma);

        let part_c = dir.path().join("c.part.x");
        fs::write(&part_c, vec![0u8; 800]).unwrap();
        let mut mc = meta(3, 800);
        mc.file_size = 800;
        mc.part_path = part_c.to_string_lossy().into_owned();
        mc.updated_at_ms = now.saturating_sub(5_000);
        write_snapshot(&meta_dir, &mc, 1, None).unwrap();

        let owner = Arc::new(TaskOwner::new());
        let (store, evicted) = StagingStore::open(&app, 2_000, DEFAULT_TTL_MS, owner)
            .await
            .unwrap();
        assert_eq!(evicted, 0);
        let store = Arc::new(store);

        // 会话 A 续传并持有活跃租约：尽管只有 400 B 已落盘，仍须按 1000 B 上限预留并免受淘汰。
        let (lease_a, victims_a) = store
            .reserve_lease(
                ma.session_id,
                &[key_a],
                HashMap::from([(key_a, 1_000)]),
                now,
            )
            .unwrap();
        assert!(victims_a.is_empty());
        assert_eq!(store.accounted_bytes().await, 1_800);

        // 会话 B 申请 1100 B：即使剔除非活跃 C (800 B)，A 的预留 (1000 B) + 1100 B = 2100 B > 2000 B，
        // 必须明确报错且不得误删 C 或活跃 A。
        let sid_b = SessionId::from_bytes([2u8; 16]);
        let key_b = (sid_b, Hex64::from_bytes([0xbb; 32]), 0);
        let err = store
            .reserve_lease(sid_b, &[key_b], HashMap::from([(key_b, 1_100)]), now)
            .err()
            .expect("over-quota reservation must fail");
        assert_eq!(err.code, ErrorCode::DiskFull);
        assert!(store.get(&key_a).await.is_some());
        assert!(store.get(&key_of(&mc)).await.is_some());

        // 会话 B 申请 1000 B：只淘汰非活跃 C，绝不淘汰更旧但持有租约的 A。
        let (lease_b, victims_b) = store
            .reserve_lease(sid_b, &[key_b], HashMap::from([(key_b, 1_000)]), now)
            .unwrap();
        assert_eq!(victims_b.len(), 1);
        assert_eq!(victims_b[0].key, key_of(&mc));
        assert!(store.get(&key_a).await.is_some());
        assert_eq!(store.accounted_bytes().await, 2_000);
        store.delete_entries(victims_b).await;

        // 释放 A 与 B 的租约后，预留归还，新会话可重新申请 1600 B。
        drop(lease_b);
        assert_eq!(store.accounted_bytes().await, 1_000);
        drop(lease_a);
        assert_eq!(store.accounted_bytes().await, 400);
        let sid_d = SessionId::from_bytes([4u8; 16]);
        let key_d = (sid_d, Hex64::from_bytes([0xdd; 32]), 0);
        let (_lease_d, victims_d) = store
            .reserve_lease(sid_d, &[key_d], HashMap::from([(key_d, 1_600)]), now)
            .unwrap();
        assert!(victims_d.is_empty());
        assert_eq!(store.accounted_bytes().await, 2_000);
    }

    #[test]
    fn empty_dir_creation_avoids_existing_names() {
        let dir = TempDir::new("dir");
        fs::create_dir(dir.path().join("empty")).unwrap();
        let created = create_empty_dir(dir.path(), "empty").unwrap();
        assert_eq!(
            created.file_name().and_then(|n| n.to_str()),
            Some("empty (1)")
        );
        // 同名文件占据目录名 → 视为冲突并避让。
        fs::write(dir.path().join("occupied"), b"x").unwrap();
        let created = create_empty_dir(dir.path(), "occupied").unwrap();
        assert_eq!(
            created.file_name().and_then(|n| n.to_str()),
            Some("occupied (1)")
        );
    }

    #[test]
    fn publish_entry_with_mode_defaults_atomic_and_switches_to_journaled_compat() {
        let dir = TempDir::new("compat-mode");
        let app_dir = dir.path().join("app");
        let dest_dir = dir.path().join("dest");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&dest_dir).unwrap();

        let (part1, mut f1) = gridyard_fs_atomic::create_staging(&dest_dir, "a.txt").unwrap();
        f1.write_all(b"atomic").unwrap();
        f1.sync_all().unwrap();
        drop(f1);
        let out1 = publish_entry_with_mode(&part1, &dest_dir, "a.txt", false, &app_dir).unwrap();
        assert!(!out1.used_compat_mode);
        assert_eq!(fs::read(&out1.path).unwrap(), b"atomic");
        assert!(
            !app_dir
                .join(gridyard_fs_atomic::compat_journal::JOURNAL_FILE_NAME)
                .exists(),
            "default atomic publish must not create compat journal"
        );

        let (part2, mut f2) = gridyard_fs_atomic::create_staging(&dest_dir, "a.txt").unwrap();
        f2.write_all(b"compat").unwrap();
        f2.sync_all().unwrap();
        drop(f2);
        let out2 = publish_entry_with_mode(&part2, &dest_dir, "a.txt", true, &app_dir).unwrap();
        assert!(out2.used_compat_mode);
        assert_eq!(
            out2.path.file_name().and_then(|n| n.to_str()),
            Some("a (1).txt")
        );
        assert_eq!(fs::read(&out2.path).unwrap(), b"compat");
        assert!(
            app_dir
                .join(gridyard_fs_atomic::compat_journal::JOURNAL_FILE_NAME)
                .exists(),
            "compat publish must use compat-publish.journal"
        );
        let journal = CompatJournal::open(&app_dir).unwrap();
        assert!(journal.scan_interrupted().unwrap().is_empty());
    }
}
