// SPDX-License-Identifier: MIT OR Apache-2.0
//! `trust_pins.json` 物理隔离信任库与四态信任状态机（`03` §5；`02` §2.2、§3）。
//!
//! - **物理隔离**：独立文件、`0600`、独立 Actor 线程（[`TRUST_QUEUE_CAPACITY`] 有界通道），与历史库
//!   Actor 没有共享状态；历史库的损坏隔离全程不读不写本文件。停机与历史库 Actor 同一口径：置停机
//!   标志 → 哨兵排队 → 排空哨兵之前的命令 → 显式 `join`；迟到请求一律回执 `TrustPinsCorrupted`
//!   （fail-closed，零放行）。
//! - **严格加载 fail-closed**：文件不存在 → 首次创建空表（同目录临时文件 `create_new(true)` +
//!   `0600` → `write_all` → `sync_all` → [`gridyard_fs_atomic::publish_once`] 无覆盖发布）；截断、
//!   JSON 损坏、`version != 1`、条目形态不符、超过 [`MAX_TRUST_PINS_BYTES`] 或无法安全写入 →
//!   `StoreCorruptOrUnreadable`，此后一切信任请求返回 `TrustPinsCorrupted`；**严禁视作空表重建覆盖**。
//! - **更新流程**：既有文件经 `gridyard_fs_atomic` 的 `replace_owned_state_file` 原子替换（`DEC-020`
//!   全仓唯一调用点）；任一步失败清理本次临时文件。
//! - **比对**：钉扎与呈交公钥均由 hex 解码为 32 B 后用 `ring::constant_time` 比对；解码失败按不匹配。
//! - **转移表**（`02` §3.2 的 9 行）：
//!
//!   | # | 事件 | 实现 |
//!   | :--- | :--- | :--- |
//!   | 1 | `NotPaired`/`Untrusted` 发起或收到 `PairReq` → `Pending` | `set_pin(Pending)`（记录对方公钥，未写信任） |
//!   | 2 | `Pending` 比对一致且用户确认 → `TrustedMatch` | `set_pin(Trusted)`：仅当条目为 `Pending` 且公钥与记录一致 |
//!   | 3 | `Pending` 比对不一致或超时 → `NotPaired` | `set_pin(Untrusted)` |
//!   | 4 | `TrustedMatch` 用户显式吊销 → `Revoked` | `revoke`（保留吊销记录） |
//!   | 5 | `TrustedMatch` 呈交公钥不符 → `TrustedMismatch` | `authorize`：先置内存锁定，再落盘 |
//!   | 6 | `TrustedMismatch` 落盘失败 | `TrustMismatchPersistFailed`，内存保持锁定；此后原正确公钥仍 `TrustMismatch` |
//!   | 7 | `TrustedMismatch` 带外核验 + 二次确认 → `Revoked` | `revoke`（禁止 `TrustedMismatch → TrustedMatch` 直通） |
//!   | 8 | `NotPaired`/`Revoked` 重新发起配对 → `Pending` | `set_pin(Pending)` |
//!   | 9 | `StoreCorruptOrUnreadable` 任何业务请求 | 一律 `TrustPinsCorrupted`；仅显式「备份并修复」可退出 |

use std::collections::BTreeMap;
use std::fs::{self};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use gridyard_fs_atomic::{PublishError, Trace, publish_once};
// 03 §5 / 02 §3.2 指名 `ring::constant_time::verify_slices_are_equal`。ring 0.17.14 已把该模块标记为
// deprecated（"To be removed. Internal function…"）；冻结规格未变，故按规格使用并在此局部豁免，
// 待总架构师经 DECISION-REGISTER 裁定替代方案。
#[allow(
    deprecated,
    reason = "DEC-022：Cargo.toml 钉死 ring = \"=0.17.14\"，保留 BoringSSL CRYPTO_memcmp"
)]
use ring::constant_time::verify_slices_are_equal;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

use crate::actor::ActorLink;
use crate::corrupt;
use crate::error::TrustError;
use crate::string_enum::string_enum;
use crate::util::{
    TRUST_PINS_NAME, create_temp_exclusive, decode_hex32, is_lower_hex, path_exists, random_hex32,
};

/// 信任库 Actor 的有界队列容量（`03` §5）。
pub const TRUST_QUEUE_CAPACITY: usize = 32;
/// `trust_pins.json` 读取上限（`1 MiB`，`03` §5）。
pub const MAX_TRUST_PINS_BYTES: usize = 1_048_576;
/// 临时文件名的独占创建尝试上限（`03` §5：`MAX_TMP_CREATE_ATTEMPTS`）。
pub const MAX_TMP_CREATE_ATTEMPTS: u32 = 4;
/// `trust_pins.json` 的唯一受支持版本。
pub const TRUST_PINS_VERSION: u32 = 1;

/// Actor 线程名（≤ 15 字节，便于在 `/proc` 中核对无孤儿线程）。
const ACTOR_THREAD_NAME: &str = "gy-trust-actor";
/// 临时文件名前缀：`.trust_pins.tmp.<pid>.<seq>.<32hex>`。
const TEMP_PREFIX: &str = ".trust_pins.tmp.";

/// 临时文件名中的进程级序号。
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

string_enum! {
    /// `trust_pins.json` 条目态（`03` §5）。
    pub enum TrustState {
        /// 未信任（`NotPaired`）。
        Untrusted = "Untrusted",
        /// 配对确认中（`NotPaired`）。
        Pending = "Pending",
        /// 已信任。
        Trusted = "Trusted",
        /// 已吊销（`NotPaired`，保留吊销记录）。
        Revoked = "Revoked",
    }
}

impl TrustState {
    /// 非信任条目态对应的 `detail`。
    fn required_detail(self) -> crate::error::TrustRequiredDetail {
        match self {
            Self::Pending => crate::error::TrustRequiredDetail::Pending,
            Self::Revoked => crate::error::TrustRequiredDetail::Revoked,
            Self::Untrusted | Self::Trusted => crate::error::TrustRequiredDetail::Untrusted,
        }
    }
}

/// 后端授权四态中的三条对端级状态（`ADR-001` §1.2；第四态 `StoreCorruptOrUnreadable` 是库级
/// 状态，以 [`TrustError::Corrupted`] 表达）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustBackendState {
    /// 未配对（无记录、`Untrusted`、`Pending`、`Revoked`）。
    NotPaired,
    /// 已信任且公钥匹配。
    TrustedMatch,
    /// 公钥错配，已锁定。
    TrustedMismatch,
}

/// UI 视觉态（`02` §2.4，仅呈现用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustVisualState {
    /// 未信任。
    Untrusted,
    /// 配对确认中。
    Pending,
    /// 已信任。
    Trusted,
    /// 已吊销。
    Revoked,
    /// 错配锁定。
    MismatchLocked,
}

/// `trust_pins.json` 中的一条钉扎记录（也是对外快照）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrustEntry {
    /// 对端标识：64 位小写 hex（与 `pins` 的键相同）。
    pub peer_id: String,
    /// 钉扎公钥：64 位小写 hex（32 B）。
    pub spki_hex: String,
    /// 条目态。
    pub state: TrustState,
    /// 错配锁定标志。
    pub mismatch_locked: bool,
}

impl TrustEntry {
    /// 后端授权状态。
    #[must_use]
    pub const fn backend_state(&self) -> TrustBackendState {
        match (self.mismatch_locked, self.state) {
            (true, _) => TrustBackendState::TrustedMismatch,
            (false, TrustState::Trusted) => TrustBackendState::TrustedMatch,
            (false, _) => TrustBackendState::NotPaired,
        }
    }

    /// UI 视觉态。
    #[must_use]
    pub const fn visual_state(&self) -> TrustVisualState {
        match (self.mismatch_locked, self.state) {
            (true, _) => TrustVisualState::MismatchLocked,
            (false, TrustState::Trusted) => TrustVisualState::Trusted,
            (false, TrustState::Pending) => TrustVisualState::Pending,
            (false, TrustState::Revoked) => TrustVisualState::Revoked,
            (false, TrustState::Untrusted) => TrustVisualState::Untrusted,
        }
    }
}

/// `trust_pins.json` 文件结构（`deny_unknown_fields`；`pins` 为 `BTreeMap`，按 `peer_id` 排序以
/// 保证确定性序列化）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinFileSchema {
    /// 版本，必须为 `1`。
    pub version: u32,
    /// 钉扎记录。
    pub pins: BTreeMap<String, TrustEntry>,
}

/// 打开时信任库的状态（打开报告）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustStatus {
    /// 已严格加载（或已首次创建）。
    Healthy,
    /// 加载/解析/版本/长度失败或无法安全写入：一切信任请求被阻断，仅显式「备份并修复」可退出。
    StoreCorruptOrUnreadable {
        /// 不含路径的原因说明。
        detail: String,
    },
}

/// 信任库 Actor 处理的命令（内部协议；全部经 [`TrustHandle`] 的方法构造）。
pub(crate) enum TrustCommand {
    /// 写入条目态（按转移表校验）。
    SetPin {
        peer_id: String,
        spki_hex: String,
        state: TrustState,
        reply: oneshot::Sender<Result<(), TrustError>>,
    },
    /// 授权检查。
    Authorize {
        peer_id: String,
        presented_spki_hex: String,
        reply: oneshot::Sender<Result<(), TrustError>>,
    },
    /// 吊销信任。
    Revoke {
        peer_id: String,
        reply: oneshot::Sender<Result<(), TrustError>>,
    },
    /// 只读快照。
    Inspect {
        reply: oneshot::Sender<Result<Vec<TrustEntry>, TrustError>>,
    },
    /// 显式「备份并修复」：隔离损坏文件并重建空表。
    Repair {
        reply: oneshot::Sender<Result<Option<String>, TrustError>>,
    },
    /// 停机哨兵：排在其后的命令一律不执行。由 [`ActorLink::close`] 排入队列尾部。
    Shutdown,
}

impl TrustCommand {
    /// 是否为停机哨兵。
    fn is_shutdown(&self) -> bool {
        matches!(self, Self::Shutdown)
    }

    /// 不执行、直接以错误回执（覆盖全部携带回执通道的命令）。
    fn reject(self, error: TrustError) {
        macro_rules! reject {
            ($($variant:ident),* $(,)?) => {
                match self {
                    $(Self::$variant { reply, .. } => {
                        let _ = reply.send(Err(error));
                    })*
                    Self::Shutdown => {}
                }
            };
        }
        reject!(SetPin, Authorize, Revoke, Inspect, Repair);
    }
}

/// 信任库 Actor 的 Tokio 侧句柄；所有方法都是异步请求，返回值即 Actor 的回执。
pub struct TrustHandle {
    link: ActorLink<TrustCommand>,
}

impl TrustHandle {
    pub(crate) fn new(sender: mpsc::Sender<TrustCommand>) -> Self {
        Self {
            link: ActorLink::new(sender, || TrustCommand::Shutdown),
        }
    }

    /// 停机：置停机标志并把停机哨兵排到队尾（Actor 排空哨兵之前的命令后退出，迟到请求不受理）。
    pub(crate) fn close(&self) {
        self.link.close();
    }

    async fn request<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<Result<T, TrustError>>) -> TrustCommand,
    ) -> Result<T, TrustError> {
        let (reply, receiver) = oneshot::channel();
        {
            // 发送端克隆只在入队期间存活，绝不跨「等待回执」持有。
            let Some(sender) = self.link.sender() else {
                return Err(TrustError::Unavailable);
            };
            sender
                .send(build(reply))
                .await
                .map_err(|_| TrustError::Unavailable)?;
        }
        // 回执通道被丢弃（停机后的迟到请求，或 Actor 未经回执即终止）：fail-closed。
        receiver.await.map_err(|_| TrustError::Unavailable)?
    }

    /// 按转移表写入条目态（`03` §5 命令 `SetPin`）。
    pub async fn set_pin(
        &self,
        peer_id: String,
        spki_hex: String,
        state: TrustState,
    ) -> Result<(), TrustError> {
        self.request(move |reply| TrustCommand::SetPin {
            peer_id,
            spki_hex,
            state,
            reply,
        })
        .await
    }

    /// 授权检查（`03` §5 命令 `Authorize`）：仅 `TrustedMatch` 放行。
    pub async fn authorize(
        &self,
        peer_id: String,
        presented_spki_hex: String,
    ) -> Result<(), TrustError> {
        self.request(move |reply| TrustCommand::Authorize {
            peer_id,
            presented_spki_hex,
            reply,
        })
        .await
    }

    /// 吊销信任（`03` §5 命令 `Revoke`；转移表第 4、7 行）。
    pub async fn revoke(&self, peer_id: String) -> Result<(), TrustError> {
        self.request(move |reply| TrustCommand::Revoke { peer_id, reply })
            .await
    }

    /// 全部钉扎记录的只读快照（按 `peer_id` 排序）；库处于 `StoreCorruptOrUnreadable` 时返回
    /// [`TrustError::Corrupted`]。
    pub async fn inspect(&self) -> Result<Vec<TrustEntry>, TrustError> {
        self.request(|reply| TrustCommand::Inspect { reply }).await
    }

    /// 显式「备份并修复」（转移表第 9 行的唯一出口）：仅当库处于 `StoreCorruptOrUnreadable` 时，
    /// 把损坏文件隔离为 `trust_pins.json.corrupt.<ts_ms>.<seq>` 后重建空表，返回隔离文件名。
    /// 上层必须先让用户把原文件备份到别处。库健康时无事可做，返回 `None`。
    pub async fn repair_after_backup(&self) -> Result<Option<String>, TrustError> {
        self.request(|reply| TrustCommand::Repair { reply }).await
    }
}

/// 信任库的运行期状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Condition {
    /// 正常。
    Healthy,
    /// 加载失败（`StoreCorruptOrUnreadable`）：只读历史、阻断全部信任，仅修复可退出。
    Corrupt,
    /// 最近一次落盘失败：已锁定的对端保持 `TrustMismatch`，已信任的对端禁放行，直到再次写入成功。
    PersistFailed,
}

/// Unix 下拒绝跟随符号链接并防 FIFO 阻塞的 `O_NOFOLLOW | O_NONBLOCK` 标志（纯常量，避免为 `gridyard-storage` 引入 `libc` 依赖）。
#[cfg(unix)]
const fn unix_open_flags() -> Option<i32> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        #[cfg(any(target_arch = "aarch64", target_arch = "arm"))]
        {
            Some(0o100_000 | 0o4_000)
        }
        #[cfg(any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
        ))]
        {
            Some(0o400_000 | 0o4_000)
        }
        #[cfg(not(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
        )))]
        {
            None
        }
    }
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    ))]
    {
        Some(0x0100 | 0x0004)
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly",
    )))]
    {
        None
    }
}

/// 单写信任库；只由信任库 Actor 线程持有并变更。
pub(crate) struct TrustStore {
    app_data_dir: PathBuf,
    path: PathBuf,
    schema: PinFileSchema,
    /// 文件已在磁盘上（此后更新走原子替换；否则走无覆盖首发）。
    file_exists: bool,
    condition: Condition,
}

impl TrustStore {
    /// 严格加载；任何失败都进入 `StoreCorruptOrUnreadable`（原因码 `TrustPinsCorrupted`），
    /// 绝不视作空表重建覆盖。
    pub(crate) fn load(app_data_dir: &Path) -> (Self, TrustStatus) {
        let path = app_data_dir.join(TRUST_PINS_NAME);
        let mut store = Self {
            app_data_dir: app_data_dir.to_path_buf(),
            path,
            schema: empty_schema(),
            file_exists: false,
            condition: Condition::Healthy,
        };
        match store.load_inner() {
            Ok(()) => (store, TrustStatus::Healthy),
            Err(detail) => {
                store.become_corrupt();
                (store, TrustStatus::StoreCorruptOrUnreadable { detail })
            }
        }
    }

    fn load_inner(&mut self) -> Result<(), String> {
        self.file_exists =
            path_exists(&self.path).map_err(|_| "cannot inspect the trust store file")?;
        if !self.file_exists {
            // 文件不存在：首次创建空表。
            return self
                .persist()
                .map_err(|_| "cannot create the initial trust store file".to_owned());
        }
        self.schema = self.parse_file()?;
        Ok(())
    }

    fn become_corrupt(&mut self) {
        self.schema = empty_schema();
        self.condition = Condition::Corrupt;
    }

    /// 读取（带上限、拒绝符号链接/非常规文件、Unix 下收紧过宽权限至 `0600`）并严格解析磁盘文件。
    fn parse_file(&self) -> Result<PinFileSchema, String> {
        let path_meta =
            fs::symlink_metadata(&self.path).map_err(|_| "cannot inspect the trust store file")?;
        if !path_meta.file_type().is_file() {
            return Err("the trust store path is not a regular file".to_owned());
        }
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let Some(flags) = unix_open_flags() else {
                return Err("unsupported Unix target for safe trust store open".to_owned());
            };
            options.custom_flags(flags);
        }
        let file = options
            .open(&self.path)
            .map_err(|_| "cannot read the trust store file")?;
        let meta = file
            .metadata()
            .map_err(|_| "cannot inspect the trust store file")?;
        if !meta.file_type().is_file() {
            return Err("the trust store path is not a regular file".to_owned());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode() & 0o7777;
            if mode & 0o7177 != 0 {
                file.set_permissions(fs::Permissions::from_mode(0o600))
                    .map_err(|_| "cannot tighten permissions on the trust store file")?;
                let verified = file
                    .metadata()
                    .map_err(|_| "cannot inspect the trust store file")?;
                if verified.permissions().mode() & 0o7177 != 0 {
                    return Err("the trust store file permissions are too permissive".to_owned());
                }
            }
        }
        let mut limited = file.take(u64::try_from(MAX_TRUST_PINS_BYTES).unwrap_or(u64::MAX) + 1);
        let mut bytes = Vec::new();
        limited
            .read_to_end(&mut bytes)
            .map_err(|_| "cannot read the trust store file")?;
        if bytes.len() > MAX_TRUST_PINS_BYTES {
            return Err("the trust store file exceeds the size limit".to_owned());
        }
        let schema: PinFileSchema = serde_json::from_slice(&bytes)
            .map_err(|_| "the trust store file is not valid JSON or has unknown fields")?;
        if schema.version != TRUST_PINS_VERSION {
            return Err("the trust store file has an unsupported version".to_owned());
        }
        for (key, entry) in &schema.pins {
            if key != &entry.peer_id
                || !is_lower_hex(&entry.peer_id, 64)
                || !is_lower_hex(&entry.spki_hex, 64)
            {
                return Err("a pin entry is malformed".to_owned());
            }
        }
        Ok(schema)
    }

    fn serialize(&self) -> Result<Vec<u8>, io::Error> {
        let mut bytes = serde_json::to_vec_pretty(&self.schema)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// 把内存中的表落盘。文件尚不存在时走无覆盖首发；既有文件走应用自有状态文件的原子替换。
    fn persist(&mut self) -> Result<(), TrustError> {
        let bytes = self.serialize().map_err(|_| TrustError::Corrupted)?;
        if !self.file_exists {
            match Self::write_initial(&self.app_data_dir, &self.path, &bytes) {
                Ok(()) => self.file_exists = true,
                // 首发撞上既有文件：仅当其内容与内存中的表完全一致才采纳，否则 fail-closed。
                // （此时 `bytes` 即当前内存表的序列化，二者一致意味着磁盘已是最新，无需再写。）
                Err(PublishError::Collision) => {
                    let adopted = fs::read(&self.path).is_ok_and(|existing| existing == bytes);
                    if !adopted {
                        return Err(TrustError::Corrupted);
                    }
                    self.file_exists = true;
                }
                Err(_) => return Err(TrustError::Corrupted),
            }
            self.condition = Condition::Healthy;
            return Ok(());
        }
        // DEC-020：既有文件更新走 replace_owned_state_file —— 全 crate 唯一调用点。
        #[allow(
            clippy::disallowed_methods,
            reason = "DEC-020：应用数据目录自有状态文件 trust_pins.json，非用户发布目标"
        )]
        let replaced = gridyard_fs_atomic::replace_owned_state_file(
            &self.app_data_dir,
            Path::new(TRUST_PINS_NAME),
            &bytes,
        );
        replaced.map_err(|_| TrustError::Corrupted)?;
        self.condition = Condition::Healthy;
        Ok(())
    }

    /// 首次创建：同目录临时文件（`create_new(true)` + `0600`）→ `write_all` → `sync_all` →
    /// 无覆盖发布；任一步失败清理本次临时文件。
    fn write_initial(app_data_dir: &Path, path: &Path, bytes: &[u8]) -> Result<(), PublishError> {
        let pid = std::process::id();
        let (temporary, mut file) =
            create_temp_exclusive(app_data_dir, MAX_TMP_CREATE_ATTEMPTS, || {
                let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
                Ok(format!("{TEMP_PREFIX}{pid}.{seq}.{}", random_hex32()?))
            })
            .map_err(PublishError::Io)?;
        let written = file.write_all(bytes).and_then(|()| file.sync_all());
        drop(file);
        let published = match written {
            Err(error) => Err(PublishError::Io(error)),
            Ok(()) => publish_once(&temporary, path, &mut Trace::default()),
        };
        if let Err(error) = published {
            // 发布已成功（仅目录 fsync 失败）时临时路径已不存在，删除失败可忽略；
            // 硬链已发布而源未清理时，删除的只是源链接，目标保留。
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        Ok(())
    }

    fn check_writable_condition(&self) -> Result<(), TrustError> {
        if matches!(self.condition, Condition::Corrupt) {
            Err(TrustError::Corrupted)
        } else {
            Ok(())
        }
    }

    /// 转移表驱动的条目写入。
    fn set_pin(
        &mut self,
        peer_id: &str,
        spki_hex: &str,
        requested: TrustState,
    ) -> Result<(), TrustError> {
        self.check_writable_condition()?;
        if !is_lower_hex(peer_id, 64) || !is_lower_hex(spki_hex, 64) {
            return Err(TrustError::InvalidArgument);
        }
        let current = self.schema.pins.get(peer_id).cloned();
        match requested {
            // 第 2 行：仅 Pending（或同一公钥的幂等重确认）可转 Trusted；锁定态与其他条目态一律拒绝。
            TrustState::Trusted => match &current {
                Some(entry) if entry.mismatch_locked => return Err(TrustError::Mismatch),
                Some(entry) if matches!(entry.state, TrustState::Pending | TrustState::Trusted) => {
                    if !keys_equal(&entry.spki_hex, spki_hex) {
                        return Err(TrustError::Mismatch);
                    }
                }
                Some(entry) => {
                    return Err(TrustError::Required {
                        detail: entry.state.required_detail(),
                    });
                }
                None => {
                    return Err(TrustError::Required {
                        detail: crate::error::TrustRequiredDetail::Untrusted,
                    });
                }
            },
            // 第 1、8 行：未配对 / 吊销 / 配对中 → Pending；已信任的同一公钥保持 Trusted（幂等），
            // 已信任却呈交不同公钥 = 试图静默换钥，拒绝且不改动任何状态。
            TrustState::Pending => match &current {
                Some(entry) if entry.mismatch_locked => return Err(TrustError::Mismatch),
                Some(entry) if entry.state == TrustState::Trusted => {
                    if !keys_equal(&entry.spki_hex, spki_hex) {
                        return Err(TrustError::Mismatch);
                    }
                    return Ok(());
                }
                _ => {}
            },
            // 第 3 行（Pending → Untrusted）与第 4 行（吊销保留记录）：非锁定态均可。
            TrustState::Untrusted | TrustState::Revoked => {
                if current.as_ref().is_some_and(|entry| entry.mismatch_locked) {
                    // 锁定态只能经 Revoke（第 7 行）退出，不得经 Untrusted 抹掉锁定。
                    if requested == TrustState::Untrusted {
                        return Err(TrustError::Mismatch);
                    }
                }
            }
        }
        let next = TrustEntry {
            peer_id: peer_id.to_owned(),
            spki_hex: spki_hex.to_owned(),
            state: requested,
            mismatch_locked: false,
        };
        self.schema.pins.insert(peer_id.to_owned(), next);
        if self.persist().is_err() {
            // 落盘失败：内存回滚到与磁盘一致，库进入「最近一次落盘失败」的 fail-closed 状态。
            self.restore(peer_id, current);
            self.condition = Condition::PersistFailed;
            return Err(TrustError::Corrupted);
        }
        Ok(())
    }

    /// 授权检查（转移表第 5、6、9 行）。
    fn authorize(&mut self, peer_id: &str, presented_spki_hex: &str) -> Result<(), TrustError> {
        if matches!(self.condition, Condition::Corrupt) {
            return Err(TrustError::Corrupted);
        }
        let Some(entry) = self.schema.pins.get(peer_id) else {
            return Err(TrustError::Required {
                detail: crate::error::TrustRequiredDetail::Untrusted,
            });
        };
        if entry.mismatch_locked {
            // 第 6 行：锁定态即使呈交原正确公钥也不放行。
            return Err(TrustError::Mismatch);
        }
        if entry.state != TrustState::Trusted {
            return Err(TrustError::Required {
                detail: entry.state.required_detail(),
            });
        }
        if matches!(self.condition, Condition::PersistFailed) {
            // 最近一次落盘失败：错配锁定无法持久化，已信任的对端一律禁放行。
            return Err(TrustError::MismatchPersistFailed);
        }
        if keys_equal(&entry.spki_hex, presented_spki_hex) {
            return Ok(());
        }
        // 第 5 行：先置内存锁定，再落盘。
        if let Some(entry) = self.schema.pins.get_mut(peer_id) {
            entry.mismatch_locked = true;
        }
        match self.persist() {
            Ok(()) => Err(TrustError::Mismatch),
            // 第 6 行：落盘失败返回 TrustMismatchPersistFailed，内存保持锁定。
            Err(_) => {
                self.condition = Condition::PersistFailed;
                Err(TrustError::MismatchPersistFailed)
            }
        }
    }

    /// 吊销（转移表第 4、7 行）：任何条目态（含锁定态）都可转 `Revoked`，并清除锁定。
    fn revoke(&mut self, peer_id: &str) -> Result<(), TrustError> {
        self.check_writable_condition()?;
        if !is_lower_hex(peer_id, 64) {
            return Err(TrustError::InvalidArgument);
        }
        let Some(previous) = self.schema.pins.get(peer_id).cloned() else {
            return Ok(());
        };
        let revoked = TrustEntry {
            state: TrustState::Revoked,
            mismatch_locked: false,
            ..previous.clone()
        };
        self.schema.pins.insert(peer_id.to_owned(), revoked);
        if self.persist().is_err() {
            self.restore(peer_id, Some(previous));
            self.condition = Condition::PersistFailed;
            return Err(TrustError::Corrupted);
        }
        Ok(())
    }

    fn inspect(&self) -> Result<Vec<TrustEntry>, TrustError> {
        if matches!(self.condition, Condition::Corrupt) {
            return Err(TrustError::Corrupted);
        }
        Ok(self.schema.pins.values().cloned().collect())
    }

    /// 显式「备份并修复」（转移表第 9 行的唯一出口）。
    fn repair(&mut self) -> Result<Option<String>, TrustError> {
        if !matches!(self.condition, Condition::Corrupt) {
            return Ok(None);
        }
        let quarantined = corrupt::quarantine_single(&self.app_data_dir, TRUST_PINS_NAME)
            .map_err(|_| TrustError::Corrupted)?;
        self.schema = empty_schema();
        self.file_exists = false;
        self.persist().map_err(|_| TrustError::Corrupted)?;
        self.condition = Condition::Healthy;
        Ok(quarantined
            .files
            .first()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned()))
    }

    fn handle(&mut self, command: TrustCommand) {
        match command {
            // 哨兵在 Actor 循环中即被截下，不会到达这里；不执行任何状态变更。
            TrustCommand::Shutdown => {}
            TrustCommand::SetPin {
                peer_id,
                spki_hex,
                state,
                reply,
            } => {
                let _ = reply.send(self.set_pin(&peer_id, &spki_hex, state));
            }
            TrustCommand::Authorize {
                peer_id,
                presented_spki_hex,
                reply,
            } => {
                let _ = reply.send(self.authorize(&peer_id, &presented_spki_hex));
            }
            TrustCommand::Revoke { peer_id, reply } => {
                let _ = reply.send(self.revoke(&peer_id));
            }
            TrustCommand::Inspect { reply } => {
                let _ = reply.send(self.inspect());
            }
            TrustCommand::Repair { reply } => {
                let _ = reply.send(self.repair());
            }
        }
    }

    fn restore(&mut self, peer_id: &str, previous: Option<TrustEntry>) {
        match previous {
            Some(previous) => {
                self.schema.pins.insert(peer_id.to_owned(), previous);
            }
            None => {
                self.schema.pins.remove(peer_id);
            }
        }
    }
}

/// 把钉扎与呈交公钥都解码为 32 B 后做常量时间比对；任一解码失败按不匹配处理（fail-closed）。
#[allow(
    deprecated,
    reason = "DEC-022：Cargo.toml 钉死 ring = \"=0.17.14\"，保留 BoringSSL CRYPTO_memcmp"
)]
fn keys_equal(pinned_hex: &str, presented_hex: &str) -> bool {
    let pinned = decode_hex32(pinned_hex);
    let presented = decode_hex32(presented_hex);
    let both = match (pinned, presented) {
        (Some(pinned), Some(presented)) => Some((pinned, presented)),
        _ => None,
    };
    match both {
        Some((pinned, presented)) => verify_slices_are_equal(&pinned, &presented).is_ok(),
        None => false,
    }
}

fn empty_schema() -> PinFileSchema {
    PinFileSchema {
        version: TRUST_PINS_VERSION,
        pins: BTreeMap::new(),
    }
}

/// 信任库 Actor 线程退出时的收据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrustExit {
    /// 最终钉扎记录数。
    pub pins: usize,
    /// 退出时是否仍处于「最近一次落盘失败」。
    pub persist_failed: bool,
    /// 退出时是否仍处于 `StoreCorruptOrUnreadable`。
    pub corrupt: bool,
}

/// 启动独立信任库 Actor（`03` §5 `spawn_trust_actor`）：专用线程独占 [`TrustStore`]，排空停机哨兵
/// 之前的队列后退出。
pub(crate) fn spawn_trust_actor(
    mut receiver: mpsc::Receiver<TrustCommand>,
    mut store: TrustStore,
) -> io::Result<JoinHandle<TrustExit>> {
    std::thread::Builder::new()
        .name(ACTOR_THREAD_NAME.to_owned())
        .spawn(move || {
            // 依序处理停机哨兵之前的全部命令（FIFO 排空），见到哨兵即停。
            while let Some(command) = receiver.blocking_recv() {
                if command.is_shutdown() {
                    break;
                }
                store.handle(command);
            }
            // 哨兵之后仍滞留在队列里的迟到请求：明确回执拒绝，零放行。
            while let Ok(command) = receiver.try_recv() {
                command.reject(TrustError::Unavailable);
            }
            TrustExit {
                pins: store.schema.pins.len(),
                persist_failed: matches!(store.condition, Condition::PersistFailed),
                corrupt: matches!(store.condition, Condition::Corrupt),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::TrustRequiredDetail;
    use crate::util::test_support::TestDir;

    const PEER_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const PEER_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const PEER_C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
    const KEY_A1: &str = "ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01ab01";
    const KEY_A2: &str = "cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02cd02";
    const KEY_B: &str = "ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03ef03";

    fn temp_dir(tag: &str) -> TestDir {
        TestDir::new("trust", tag).unwrap()
    }

    fn load(dir: &Path) -> (TrustStore, TrustStatus) {
        TrustStore::load(dir)
    }

    fn trusted(store: &mut TrustStore, peer: &str, key: &str) {
        store.set_pin(peer, key, TrustState::Pending).unwrap();
        store.set_pin(peer, key, TrustState::Trusted).unwrap();
    }

    #[test]
    fn first_creation_is_0600_deterministic_and_sorted() {
        let dir = temp_dir("create");
        let (mut store, status) = load(&dir);
        assert_eq!(status, TrustStatus::Healthy);
        let path = dir.join(TRUST_PINS_NAME);
        let initial = fs::read(&path).unwrap();
        assert_eq!(
            String::from_utf8(initial).unwrap(),
            "{\n  \"version\": 1,\n  \"pins\": {}\n}\n"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        // 乱序写入后文件仍按 peer_id 排序
        store.set_pin(PEER_C, KEY_B, TrustState::Pending).unwrap();
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        store.set_pin(PEER_B, KEY_B, TrustState::Pending).unwrap();
        let text = String::from_utf8(fs::read(&path).unwrap()).unwrap();
        let (a, b, c) = (
            text.find(PEER_A).unwrap(),
            text.find(PEER_B).unwrap(),
            text.find(PEER_C).unwrap(),
        );
        assert!(a < b && b < c);
        let parsed: PinFileSchema = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(parsed.pins.len(), 3);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".trust_pins.tmp.")
            })
            .count();
        assert_eq!(leftovers, 0);
        // 重新打开幂等
        let (reloaded, status) = load(&dir);
        assert_eq!(status, TrustStatus::Healthy);
        assert_eq!(reloaded.schema, store.schema);
    }

    #[test]
    fn four_states_zero_pass_through() {
        let dir = temp_dir("four");
        let (mut store, _) = load(&dir);
        let code = |result: Result<(), TrustError>| result.unwrap_err().code();

        // 未配对
        assert_eq!(code(store.authorize(PEER_A, KEY_A1)), "TrustRequired");
        assert!(matches!(
            store.authorize(PEER_A, KEY_A1),
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Untrusted
            })
        ));
        // Pending
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        assert!(matches!(
            store.authorize(PEER_A, KEY_A1),
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Pending
            })
        ));
        // Trusted：匹配放行
        store.set_pin(PEER_A, KEY_A1, TrustState::Trusted).unwrap();
        store.authorize(PEER_A, KEY_A1).unwrap();
        // Revoked
        store.revoke(PEER_A).unwrap();
        assert!(matches!(
            store.authorize(PEER_A, KEY_A1),
            Err(TrustError::Required {
                detail: TrustRequiredDetail::Revoked
            })
        ));
        // 重新配对后信任，然后错配 → 锁定
        store.set_pin(PEER_A, KEY_A2, TrustState::Pending).unwrap();
        store.set_pin(PEER_A, KEY_A2, TrustState::Trusted).unwrap();
        assert_eq!(code(store.authorize(PEER_A, KEY_A1)), "TrustMismatch");
        let entries = store.inspect().unwrap();
        assert!(entries[0].mismatch_locked);
        assert_eq!(
            entries[0].backend_state(),
            TrustBackendState::TrustedMismatch
        );
        assert_eq!(entries[0].visual_state(), TrustVisualState::MismatchLocked);
        // 锁定后原正确公钥仍是 TrustMismatch
        assert_eq!(code(store.authorize(PEER_A, KEY_A2)), "TrustMismatch");
        // 落盘了锁定
        let parsed: PinFileSchema =
            serde_json::from_slice(&fs::read(dir.join(TRUST_PINS_NAME)).unwrap()).unwrap();
        assert!(parsed.pins[PEER_A].mismatch_locked);
        // 锁定态不得直通 Trusted，也不得经 Pending/Untrusted 绕过
        assert_eq!(
            code(store.set_pin(PEER_A, KEY_A2, TrustState::Trusted)),
            "TrustMismatch"
        );
        assert_eq!(
            code(store.set_pin(PEER_A, KEY_A1, TrustState::Pending)),
            "TrustMismatch"
        );
        assert_eq!(
            code(store.set_pin(PEER_A, KEY_A1, TrustState::Untrusted)),
            "TrustMismatch"
        );
        // 第 7 行：带外核验后吊销 → Revoked（清除锁定）
        store.revoke(PEER_A).unwrap();
        assert_eq!(
            store.inspect().unwrap()[0].visual_state(),
            TrustVisualState::Revoked
        );
        // 第 8 行：重新发起配对 → Pending → Trusted
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        assert_eq!(
            store.inspect().unwrap()[0].visual_state(),
            TrustVisualState::Pending
        );
        store.set_pin(PEER_A, KEY_A1, TrustState::Trusted).unwrap();
        store.authorize(PEER_A, KEY_A1).unwrap();
    }

    #[test]
    fn transition_table_rejects_shortcuts() {
        let dir = temp_dir("table");
        let (mut store, _) = load(&dir);
        let err = |result: Result<(), TrustError>| result.unwrap_err();

        // 非 Pending 不得直接置 Trusted
        assert_eq!(
            err(store.set_pin(PEER_A, KEY_A1, TrustState::Trusted)),
            TrustError::Required {
                detail: TrustRequiredDetail::Untrusted
            }
        );
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        // Pending 记录的公钥与确认时不一致
        assert_eq!(
            err(store.set_pin(PEER_A, KEY_A2, TrustState::Trusted)),
            TrustError::Mismatch
        );
        assert_eq!(store.inspect().unwrap()[0].state, TrustState::Pending);
        assert!(!store.inspect().unwrap()[0].mismatch_locked);
        // 已吊销不得直接置 Trusted
        store.set_pin(PEER_A, KEY_A1, TrustState::Revoked).unwrap();
        assert_eq!(
            err(store.set_pin(PEER_A, KEY_A1, TrustState::Trusted)),
            TrustError::Required {
                detail: TrustRequiredDetail::Revoked
            }
        );
        // 已信任的同一公钥再次发起配对：幂等，保持 Trusted
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        store.set_pin(PEER_A, KEY_A1, TrustState::Trusted).unwrap();
        store.set_pin(PEER_A, KEY_A1, TrustState::Pending).unwrap();
        assert_eq!(store.inspect().unwrap()[0].state, TrustState::Trusted);
        // 已信任却经配对呈交不同公钥：拒绝，不改动任何状态
        assert_eq!(
            err(store.set_pin(PEER_A, KEY_A2, TrustState::Pending)),
            TrustError::Mismatch
        );
        assert_eq!(store.inspect().unwrap()[0].spki_hex, KEY_A1);
        assert!(!store.inspect().unwrap()[0].mismatch_locked);
        // 输入校验
        assert_eq!(
            err(store.set_pin("short", KEY_A1, TrustState::Pending)),
            TrustError::InvalidArgument
        );
        assert_eq!(
            err(store.set_pin(PEER_A, &KEY_A1.to_uppercase(), TrustState::Pending)),
            TrustError::InvalidArgument
        );
        assert_eq!(err(store.revoke("nothex")), TrustError::InvalidArgument);
        // 吊销不存在的对端：无事可做
        store.revoke(PEER_B).unwrap();
        assert!(
            store
                .inspect()
                .unwrap()
                .iter()
                .all(|entry| entry.peer_id != PEER_B)
        );
    }

    #[test]
    fn decode_failure_counts_as_mismatch() {
        assert!(keys_equal(KEY_A1, KEY_A1));
        assert!(!keys_equal(KEY_A1, KEY_A2));
        assert!(!keys_equal(KEY_A1, &KEY_A1.to_uppercase()));
        assert!(!keys_equal(KEY_A1, "zz"));
        assert!(!keys_equal("", ""));
        let dir = temp_dir("decode");
        let (mut store, _) = load(&dir);
        trusted(&mut store, PEER_A, KEY_A1);
        assert_eq!(
            store.authorize(PEER_A, "not-hex").unwrap_err(),
            TrustError::Mismatch
        );
        assert!(store.inspect().unwrap()[0].mismatch_locked);
    }

    #[cfg(unix)]
    #[test]
    fn mismatch_persist_failure_keeps_memory_lock_and_forbids_pass_through() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("persist");
        let (mut store, _) = load(&dir);
        trusted(&mut store, PEER_A, KEY_A1);
        trusted(&mut store, PEER_B, KEY_B);
        store.set_pin(PEER_C, KEY_B, TrustState::Pending).unwrap();
        let mut read_only = fs::metadata(&dir).unwrap().permissions();
        read_only.set_mode(0o555);
        fs::set_permissions(&dir, read_only).unwrap();

        // 错配 → 先置内存锁定 → 落盘失败
        assert_eq!(
            store.authorize(PEER_A, KEY_A2).unwrap_err(),
            TrustError::MismatchPersistFailed
        );
        // 内存保持锁定：原正确公钥仍是 TrustMismatch
        assert_eq!(
            store.authorize(PEER_A, KEY_A1).unwrap_err(),
            TrustError::Mismatch
        );
        // 其他已信任对端禁放行；非信任条目如实拒绝
        assert_eq!(
            store.authorize(PEER_B, KEY_B).unwrap_err(),
            TrustError::MismatchPersistFailed
        );
        assert_eq!(
            store.authorize(PEER_C, KEY_B).unwrap_err(),
            TrustError::Required {
                detail: TrustRequiredDetail::Pending
            }
        );
        // 磁盘未被改动（仍无锁定）
        let on_disk: PinFileSchema =
            serde_json::from_slice(&fs::read(dir.join(TRUST_PINS_NAME)).unwrap()).unwrap();
        assert!(!on_disk.pins[PEER_A].mismatch_locked);
        // 此时普通写入也失败：回滚并保持 fail-closed
        assert_eq!(
            store
                .set_pin(PEER_C, KEY_B, TrustState::Trusted)
                .unwrap_err(),
            TrustError::Corrupted
        );
        assert_eq!(store.inspect().unwrap()[2].state, TrustState::Pending);

        let mut writable = fs::metadata(&dir).unwrap().permissions();
        writable.set_mode(0o755);
        fs::set_permissions(&dir, writable).unwrap();
        // 吊销可以落盘 → 库恢复 Healthy
        store.revoke(PEER_A).unwrap();
        assert_eq!(
            store.authorize(PEER_A, KEY_A1).unwrap_err(),
            TrustError::Required {
                detail: TrustRequiredDetail::Revoked
            }
        );
        store.authorize(PEER_B, KEY_B).unwrap();
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".trust_pins.tmp.")
                    || entry
                        .as_ref()
                        .unwrap()
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".trust_pins.json.tmp.")
            })
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn corrupt_forms_fail_closed_are_never_overwritten_and_repair_quarantines() {
        let dir = temp_dir("corrupt");
        let path = dir.join(TRUST_PINS_NAME);
        let valid = {
            let (mut store, _) = load(&dir);
            trusted(&mut store, PEER_A, KEY_A1);
            fs::read(&path).unwrap()
        };
        let mut forms: Vec<(&str, Vec<u8>)> = Vec::new();
        forms.push(("truncated", valid[..valid.len() / 2].to_vec()));
        forms.push(("empty", Vec::new()));
        forms.push(("garbage", b"{broken".to_vec()));
        forms.push(("version 2", b"{\"version\":2,\"pins\":{}}".to_vec()));
        forms.push((
            "unknown field",
            b"{\"version\":1,\"pins\":{},\"extra\":1}".to_vec(),
        ));
        forms.push((
            "entry key mismatch",
            format!("{{\"version\":1,\"pins\":{{\"{PEER_B}\":{{\"peer_id\":\"{PEER_A}\",\"spki_hex\":\"{KEY_A1}\",\"state\":\"Trusted\",\"mismatch_locked\":false}}}}}}").into_bytes(),
        ));
        forms.push((
            "uppercase key",
            format!("{{\"version\":1,\"pins\":{{\"{PEER_A}\":{{\"peer_id\":\"{PEER_A}\",\"spki_hex\":\"{}\" ,\"state\":\"Trusted\",\"mismatch_locked\":false}}}}}}", KEY_A1.to_uppercase()).into_bytes(),
        ));
        forms.push(("oversize", vec![b' '; MAX_TRUST_PINS_BYTES + 1]));
        forms.push(("wrong array", b"[]".to_vec()));
        for (name, bytes) in &forms {
            fs::write(&path, bytes).unwrap();
            let (mut store, status) = load(&dir);
            assert!(
                matches!(status, TrustStatus::StoreCorruptOrUnreadable { .. }),
                "{name}: {status:?}"
            );
            // 一切信任请求被阻断，零放行
            assert_eq!(
                store.authorize(PEER_A, KEY_A1).unwrap_err(),
                TrustError::Corrupted
            );
            assert_eq!(
                store
                    .set_pin(PEER_A, KEY_A1, TrustState::Pending)
                    .unwrap_err(),
                TrustError::Corrupted
            );
            assert_eq!(store.revoke(PEER_A).unwrap_err(), TrustError::Corrupted);
            assert_eq!(store.inspect().unwrap_err(), TrustError::Corrupted);
            // 文件 100% 未被覆盖
            assert_eq!(&fs::read(&path).unwrap(), bytes, "{name}");
            // 显式备份并修复：隔离 + 重建
            let quarantined = store.repair().unwrap().unwrap();
            assert!(
                quarantined.starts_with("trust_pins.json.corrupt."),
                "{name}: {quarantined}"
            );
            assert_eq!(fs::read(dir.join(&quarantined)).unwrap(), *bytes);
            assert_eq!(store.inspect().unwrap().len(), 0);
            assert_eq!(
                fs::read(&path).unwrap(),
                b"{\n  \"version\": 1,\n  \"pins\": {}\n}\n"
            );
            assert_eq!(store.repair().unwrap(), None);
            trusted(&mut store, PEER_A, KEY_A1);
            store.authorize(PEER_A, KEY_A1).unwrap();
        }
    }

    #[test]
    fn keys_equal_handles_all_zero_and_partial() {
        assert!(keys_equal(&"0".repeat(64), &"0".repeat(64)));
        assert!(!keys_equal(&"0".repeat(64), &"0".repeat(63)));
        assert!(!keys_equal(
            &"0".repeat(64),
            &format!("0{}", "f".repeat(63))
        ));
    }
}
