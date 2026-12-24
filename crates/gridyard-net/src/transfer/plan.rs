// SPDX-License-Identifier: MIT OR Apache-2.0
//! 发送计划（规格 `01` §6 清单、§11 源变更防线）。
//!
//! 遍历 [`TransferSource`]：拒绝符号链接，`root_name` / `rel_path` 经 `validate_component` /
//! `validate_rel_path` 校验（不安全 → `UnsafePath`）；默认 `chunk_size = 1 MiB`；逐文件计算两级哈希
//! （`chunk_blake3` 列表 + `blake3_root`）；`manifest_id = BLAKE3(清单核心)`；记录每个源文件的
//! `(size, mtime_ns)`（只留本地，不入 wire）供续传重开前校验。
//!
//! 单个源：`root_name` 取文件 / 目录名，条目 `rel_path` 以之为前缀（单文件时 `rel_path == root_name`）。
//! 多个源：须位于同一父目录，按目录语义发送，`root_name` 取父目录名，各条目 `rel_path` 为
//! `<父目录名>/<源名>/...`。全部 I/O 为阻塞式，调用方须在 `spawn_blocking` 中执行。

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use gridyard_proto::data::{blake3_root_from_hashes, chunk_count};
use gridyard_proto::error_code::ErrorCode;
use gridyard_proto::json_scalar::{Hex64, SessionId};
use gridyard_proto::manifest::{
    ManifestCore, ManifestDir, ManifestFile, validate_component, validate_rel_path,
};

use crate::api::TransferSource;
use crate::error::NetError;
use tokio_util::sync::CancellationToken;

/// 源文件的本地面貌：`(size, mtime_ns)`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceStat {
    /// 字节数。
    pub size: u64,
    /// 纳秒级修改时刻。
    pub mtime_ns: u64,
}

/// 清单中的一个文件条目及其本地信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalEntry {
    /// 条目索引。
    pub index: u32,
    /// 相对归一化路径。
    pub rel_path: String,
    /// 源文件绝对路径。
    pub path: PathBuf,
    /// 字节数。
    pub size: u64,
    /// 块长。
    pub chunk_size: u32,
    /// 整文件根哈希。
    pub blake3_root: Hex64,
    /// 各块哈希（按偏移升序）。
    pub chunk_hashes: Vec<Hex64>,
    /// 本地面貌。
    pub stat: SourceStat,
    /// 是否应跳过压缩（后缀或魔数命中已压缩格式）。
    pub skip_compression: bool,
}

/// 发送计划。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SendPlan {
    /// 清单核心。
    pub core: ManifestCore,
    /// 文件条目（与 `core.files` 同序）。
    pub files: Vec<LocalEntry>,
    /// 发送源（原样保存，供续传时比对）。
    pub sources: Vec<TransferSource>,
}

impl SendPlan {
    /// `manifest_id = BLAKE3(清单核心 JSON)`（清单已校验，序列化不会失败；失败按全零处理并在
    /// 打开帧校验时暴露）。
    pub(crate) fn manifest_id(&self) -> Hex64 {
        self.core.manifest_id().unwrap_or_default()
    }

    /// 构造打开帧（`session_id` 与代次由调用方给出）。
    pub(crate) fn transfer_req(
        &self,
        session_id: SessionId,
        generation: u64,
    ) -> Result<gridyard_proto::control::TransferReq, NetError> {
        let request = gridyard_proto::control::TransferReq {
            session_id,
            transfer_generation: generation,
            manifest_id: self.manifest_id(),
            is_directory: self.core.is_directory,
            root_name: self.core.root_name.clone(),
            empty_dirs: self.core.empty_dirs.clone(),
            total_files: self.core.total_files,
            total_bytes: self.core.total_bytes,
            files: self.core.files.clone(),
        };
        Ok(request)
    }

    /// 某条目当前的 `(size, mtime_ns)` 是否与清单创建时一致。
    pub(crate) fn source_unchanged(entry: &LocalEntry) -> bool {
        fs::symlink_metadata(&entry.path)
            .ok()
            .filter(|meta| meta.is_file() && !meta.file_type().is_symlink())
            .is_some_and(|meta| {
                meta.len() == entry.stat.size && mtime_ns(&meta) == entry.stat.mtime_ns
            })
    }
}

fn io(context: &'static str) -> NetError {
    NetError::io(context)
}

fn unsafe_path(reason: &'static str) -> NetError {
    NetError::new(ErrorCode::UnsafePath, reason)
}

fn mtime_ns(meta: &fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

fn check_cancel(cancel: &CancellationToken) -> Result<(), NetError> {
    if cancel.is_cancelled() {
        Err(NetError::new(ErrorCode::PeerDisconnected, "plan_cancelled"))
    } else {
        Ok(())
    }
}

fn read_full(
    file: &mut File,
    buf: &mut [u8],
    cancel: &CancellationToken,
) -> Result<usize, NetError> {
    let mut filled = 0usize;
    while filled < buf.len() {
        check_cancel(cancel)?;
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(io("source_read_failed")),
        }
    }
    Ok(filled)
}

/// 逐块计算两级哈希；同时判定是否应跳过压缩。
fn hash_file(
    path: &Path,
    chunk_size: u32,
    cancel: &CancellationToken,
) -> Result<(Vec<Hex64>, Hex64, bool), NetError> {
    let mut file = File::open(path).map_err(|_| io("source_open_failed"))?;
    let mut head = vec![0u8; gridyard_proto::compress::HEAD_PROBE_LEN];
    let head_len = read_full(&mut file, &mut head, cancel)?;
    head.truncate(head_len);
    let skip_compression =
        gridyard_proto::compress::should_skip_compression(&path.to_string_lossy(), &head);
    let mut file = File::open(path).map_err(|_| io("source_open_failed"))?;
    let mut buffer = vec![0u8; chunk_size as usize];
    let mut hashes = Vec::new();
    loop {
        let filled = read_full(&mut file, &mut buffer, cancel)?;
        if filled == 0 {
            break;
        }
        hashes.push(Hex64::from_bytes(
            *blake3::hash(&buffer[..filled]).as_bytes(),
        ));
        if filled < buffer.len() {
            break;
        }
    }
    let root = blake3_root_from_hashes(&hashes);
    Ok((hashes, root, skip_compression))
}

fn stat_of(path: &Path) -> Result<SourceStat, NetError> {
    let meta = fs::symlink_metadata(path).map_err(|_| io("source_stat_failed"))?;
    if meta.file_type().is_symlink() {
        return Err(unsafe_path("symlink_not_allowed"));
    }
    if !meta.is_file() {
        return Err(unsafe_path("not_a_regular_file"));
    }
    Ok(SourceStat {
        size: meta.len(),
        mtime_ns: mtime_ns(&meta),
    })
}

fn component_name(path: &Path) -> Result<String, NetError> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| unsafe_path("missing_file_name"))?;
    validate_component(name).map_err(unsafe_path)?;
    Ok(name.to_owned())
}

fn source_parts(source: &TransferSource) -> (PathBuf, bool) {
    match source {
        TransferSource::File { path } => (path.clone(), false),
        TransferSource::Directory { path } => (path.clone(), true),
    }
}

/// 递归收集目录下的文件与空目录（`rel` 为相对该目录的路径，根为空串）。
fn walk(
    root: &Path,
    rel: &str,
    files: &mut Vec<(String, PathBuf)>,
    empty_dirs: &mut Vec<String>,
    cancel: &CancellationToken,
) -> Result<(), NetError> {
    check_cancel(cancel)?;
    let mut entries: Vec<(std::ffi::OsString, PathBuf, bool)> = Vec::new();
    for entry in fs::read_dir(root).map_err(|_| io("source_read_dir_failed"))? {
        check_cancel(cancel)?;
        let entry = entry.map_err(|_| io("source_read_dir_failed"))?;
        let meta = fs::symlink_metadata(entry.path()).map_err(|_| io("source_stat_failed"))?;
        if meta.file_type().is_symlink() {
            return Err(unsafe_path("symlink_not_allowed"));
        }
        entries.push((entry.file_name(), entry.path(), meta.is_dir()));
    }
    if entries.is_empty() {
        empty_dirs.push(rel.to_owned());
        return Ok(());
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, path, is_dir) in entries {
        let name = name.to_str().ok_or_else(|| unsafe_path("non_utf8_name"))?;
        validate_component(name).map_err(unsafe_path)?;
        let child = if rel.is_empty() {
            name.to_owned()
        } else {
            format!("{rel}/{name}")
        };
        if is_dir {
            walk(&path, &child, files, empty_dirs, cancel)?;
        } else if path.is_file() {
            files.push((child, path));
        } else {
            return Err(unsafe_path("not_a_regular_file"));
        }
    }
    Ok(())
}

/// 构建发送计划（阻塞；在 `spawn_blocking` 中调用）。
#[cfg(test)]
pub(crate) fn build_plan(
    sources: &[TransferSource],
    chunk_size: u32,
) -> Result<SendPlan, NetError> {
    build_plan_cancellable(sources, chunk_size, &CancellationToken::new())
}

pub(crate) fn build_plan_cancellable(
    sources: &[TransferSource],
    chunk_size: u32,
    cancel: &CancellationToken,
) -> Result<SendPlan, NetError> {
    check_cancel(cancel)?;
    gridyard_proto::data::validate_chunk_size(chunk_size)?;
    if sources.is_empty() {
        return Err(NetError::violation("no_sources"));
    }
    // 根集合：`(源名, 路径, 是否目录)`；`root_name` 与「是否多源」决定条目前缀。
    let (root_name, is_directory, roots): (String, bool, Vec<(String, PathBuf, bool)>) =
        match sources {
            [single] => {
                let (path, is_dir) = source_parts(single);
                let name = component_name(&path)?;
                (name.clone(), is_dir, vec![(name, path, is_dir)])
            }
            many => {
                let mut parents = Vec::new();
                for source in many {
                    let (path, _) = source_parts(source);
                    parents.push(
                        path.parent()
                            .map(Path::to_path_buf)
                            .ok_or_else(|| NetError::violation("multi_source_parent_unknown"))?,
                    );
                }
                if parents.windows(2).any(|w| w[0] != w[1]) {
                    return Err(NetError::violation("multi_source_same_parent_required"));
                }
                let root_name = component_name(&parents[0])?;
                let mut roots = Vec::new();
                let mut seen = Vec::new();
                for source in many {
                    let (path, is_dir) = source_parts(source);
                    let name = component_name(&path)?;
                    if seen.contains(&name) {
                        return Err(NetError::violation("multi_source_duplicate_root"));
                    }
                    seen.push(name.clone());
                    roots.push((name, path, is_dir));
                }
                (root_name, true, roots)
            }
        };
    let multi = sources.len() > 1;
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    let mut empty_dirs: Vec<String> = Vec::new();
    for (name, path, is_dir) in roots {
        check_cancel(cancel)?;
        if is_dir {
            if !path.is_dir() {
                return Err(unsafe_path("not_a_directory"));
            }
            let mut sub_files = Vec::new();
            let mut sub_empty = Vec::new();
            walk(&path, "", &mut sub_files, &mut sub_empty, cancel)?;
            let prefix = |rel: &str| {
                let rel = rel.trim_start_matches('/');
                match (multi, rel.is_empty()) {
                    (true, true) => format!("{root_name}/{name}"),
                    (true, false) => format!("{root_name}/{name}/{rel}"),
                    (false, true) => name.clone(),
                    (false, false) => format!("{name}/{rel}"),
                }
            };
            for (rel, file_path) in sub_files {
                files.push((prefix(&rel), file_path));
            }
            for rel in sub_empty {
                empty_dirs.push(prefix(&rel));
            }
        } else {
            let rel = if multi {
                format!("{root_name}/{name}")
            } else {
                name.clone()
            };
            files.push((rel, path));
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    empty_dirs.sort();
    let mut local_files = Vec::with_capacity(files.len());
    let mut manifest_files = Vec::with_capacity(files.len());
    let mut total_bytes = 0u64;
    for (position, (rel_path, path)) in files.iter().enumerate() {
        check_cancel(cancel)?;
        validate_rel_path(rel_path).map_err(unsafe_path)?;
        let index = u32::try_from(position).map_err(|_| NetError::violation("too_many_entries"))?;
        let stat = stat_of(path)?;
        let (chunk_hashes, blake3_root, skip_compression) = hash_file(path, chunk_size, cancel)?;
        if stat_of(path)? != stat {
            // 扫描期间源已变化：拒绝，避免带着不一致的清单上线路。
            return Err(io("source_changed_during_scan"));
        }
        let expected = chunk_count(stat.size, chunk_size).unwrap_or(u32::MAX);
        if u64::from(expected) != chunk_hashes.len() as u64 {
            return Err(io("source_size_changed_during_scan"));
        }
        total_bytes = total_bytes
            .checked_add(stat.size)
            .ok_or_else(|| NetError::violation("total_bytes_overflow"))?;
        manifest_files.push(ManifestFile {
            index,
            rel_path: rel_path.clone(),
            size: stat.size,
            blake3_root,
            chunk_size,
        });
        local_files.push(LocalEntry {
            index,
            rel_path: rel_path.clone(),
            path: path.clone(),
            size: stat.size,
            chunk_size,
            blake3_root,
            chunk_hashes,
            stat,
            skip_compression,
        });
    }
    let manifest_dirs: Vec<ManifestDir> = empty_dirs
        .into_iter()
        .enumerate()
        .map(|(position, rel_path)| {
            validate_rel_path(&rel_path).map_err(unsafe_path)?;
            let index = u32::try_from(files.len() + position)
                .map_err(|_| NetError::violation("too_many_entries"))?;
            Ok(ManifestDir { index, rel_path })
        })
        .collect::<Result<_, NetError>>()?;
    let total_files =
        u32::try_from(local_files.len()).map_err(|_| NetError::violation("too_many_entries"))?;
    let core = ManifestCore {
        is_directory,
        root_name,
        empty_dirs: manifest_dirs,
        total_files,
        total_bytes,
        files: manifest_files,
    };
    core.validate()?;
    let plan = SendPlan {
        core,
        files: local_files,
        sources: sources.to_vec(),
    };
    // 清单 JSON 必须 ≤ 1 MiB（条目数隐含上限）。
    plan.transfer_req(SessionId::from_bytes([1u8; 16]), 1)?;
    Ok(plan)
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
                "gridyard-net-unit-plan-{}-{tag}-{index}",
                std::process::id()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, bytes: &[u8]) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn directory_plan_hashes_and_empty_dirs() {
        let dir = TempDir::new("dir");
        let root = dir.0.join("docs");
        write(&root.join("b.txt"), b"GridYard");
        write(&root.join("a.bin"), &[7u8; 70_000]);
        fs::create_dir_all(root.join("empty")).unwrap();
        let plan = build_plan(&[TransferSource::Directory { path: root.clone() }], 65_536).unwrap();
        assert!(plan.core.is_directory);
        assert_eq!(plan.core.root_name, "docs");
        assert_eq!(plan.core.total_files, 2);
        assert_eq!(plan.core.total_bytes, 70_008);
        // 文件按 rel_path 排序，索引从 0 起；空目录排在文件之后。
        assert_eq!(plan.files[0].rel_path, "docs/a.bin");
        assert_eq!(plan.files[1].rel_path, "docs/b.txt");
        assert_eq!(plan.core.empty_dirs.len(), 1);
        assert_eq!(plan.core.empty_dirs[0].index, 2);
        assert_eq!(plan.core.empty_dirs[0].rel_path, "docs/empty");
        let (root_hash, hashes) =
            gridyard_proto::data::hash_file_chunks(b"GridYard", 65_536).unwrap();
        assert_eq!(plan.files[1].blake3_root, root_hash);
        assert_eq!(plan.files[1].chunk_hashes, hashes);
        assert_eq!(plan.files[0].chunk_hashes.len(), 2);
        assert_eq!(
            plan.files[0].blake3_root,
            blake3_root_from_hashes(&plan.files[0].chunk_hashes)
        );
        assert!(SendPlan::source_unchanged(&plan.files[0]));
    }

    #[test]
    fn single_file_plan_and_manifest_id() {
        let dir = TempDir::new("file");
        let file = dir.0.join("GridYard");
        write(&file, b"GridYard");
        let plan = build_plan(&[TransferSource::File { path: file }], 65_536).unwrap();
        assert!(!plan.core.is_directory);
        assert_eq!(plan.core.root_name, "GridYard");
        assert_eq!(plan.files[0].rel_path, "GridYard");
        // The frozen §7 two-level root is BLAKE3(chunk_hash), not the chunk hash itself.
        assert_eq!(
            plan.manifest_id().to_hex_string(),
            "a0a9fb79a04e1173fa1ce8d0cd30d056d7d06c1ed99e34ab9309e09578c5d8ae"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_rejected() {
        let dir = TempDir::new("unsafe");
        let root = dir.0.join("d");
        write(&root.join("ok.txt"), b"x");
        std::os::unix::fs::symlink(root.join("ok.txt"), root.join("link.txt")).unwrap();
        let error = build_plan(&[TransferSource::Directory { path: root }], 65_536).unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsafePath);
    }

    #[cfg(not(windows))]
    #[test]
    fn unsafe_reserved_names_are_rejected() {
        let dir2 = TempDir::new("unsafe2");
        let bad = dir2.0.join("CON");
        write(&bad, b"x");
        let error = build_plan(&[TransferSource::File { path: bad }], 65_536).unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsafePath);
    }

    #[cfg(windows)]
    #[test]
    fn unsafe_reserved_names_are_rejected() {
        let error = build_plan(
            &[TransferSource::File {
                path: PathBuf::from(r"\\.\CON"),
            }],
            65_536,
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::UnsafePath);
    }

    #[test]
    fn multi_source_requires_same_parent_and_prefixes_with_parent_name() {
        let dir = TempDir::new("multi");
        let parent = dir.0.join("parent");
        write(&parent.join("a.txt"), b"aa");
        write(&parent.join("sub").join("b.txt"), b"bb");
        let outside = dir.0.join("outside.txt");
        write(&outside, b"o");
        let plan = build_plan(
            &[
                TransferSource::File {
                    path: parent.join("a.txt"),
                },
                TransferSource::Directory {
                    path: parent.join("sub"),
                },
            ],
            65_536,
        )
        .unwrap();
        assert_eq!(plan.core.root_name, "parent");
        assert!(plan.core.is_directory);
        assert_eq!(plan.files[0].rel_path, "parent/a.txt");
        assert_eq!(plan.files[1].rel_path, "parent/sub/b.txt");
        let error = build_plan(
            &[
                TransferSource::File {
                    path: parent.join("a.txt"),
                },
                TransferSource::File { path: outside },
            ],
            65_536,
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::ProtocolViolation);
    }

    #[test]
    fn source_change_detection() {
        let dir = TempDir::new("change");
        let file = dir.0.join("f");
        write(&file, b"hello");
        let plan = build_plan(&[TransferSource::File { path: file.clone() }], 65_536).unwrap();
        assert!(SendPlan::source_unchanged(&plan.files[0]));
        write(&file, b"hello world");
        assert!(!SendPlan::source_unchanged(&plan.files[0]));
    }
}
