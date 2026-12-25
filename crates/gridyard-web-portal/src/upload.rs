// SPDX-License-Identifier: MIT OR Apache-2.0
//! 流式上传落盘（规格 `04` §1.7；`03` §7 的 `gridyard-fs-atomic` 契约）。
//!
//! 流水线：Bearer 校验 → `Content-Length`（`1..=4_000_000_000`，否则 `411`）→ 单槽
//! `Semaphore(1)`（并发 → `429`）→ 文件名取自 `X-GridYard-File-Name`（百分号编码 `UTF-8`，经与
//! `publish_with_avoidance` 同款的安全校验，非法 → `400`）→ `create_staging` 独占创建 `.part` →
//! `axum::body::Body` 数据流**逐块直写** `.part`（绝不在内存聚合请求体，`RSS` 增量受控）→ 每写入一个
//! 网络分块前复核本域 `generation` 未变（显式吊销 / `PIN` 锁定 / 兼容档关闭即中止）→ `sync_all` →
//! `publish_with_avoidance` 无覆盖发布（`name (n)` 避让；`DiskPublishUnsupportedFs` 时删除未发布
//! `.part`、零覆盖）→ 返回 `{ bytes, sha256, file }`（`file` 仅最终文件名，不含绝对路径）。
//!
//! # `F2` 口径（`DEC-022`）
//!
//! 会话时限（`15 min` 滑动 / `12 h` 绝对）只在**请求开始**处检查，进行中的上传不会因时限被中断；
//! 上传分块不刷新滑动闲置。只有 `generation` 变化或门户停机才会中止，中止后由 [`Part::drop`]
//! 同步关闭句柄并 `unlink`（`≤ 500 ms`）。
//!
//! # 分块同步写
//!
//! `create_staging` 返回的是 `std::fs::File`，分块写入（≤ 数十 `KiB`，进页缓存）在多线程运行时经
//! `block_in_place` 执行、单线程运行时直接执行；`sync_all` 与发布（含 `fsync`）在阻塞线程池执行。
//! 文件句柄自始至终由本任务的 [`Part`] 独占，不留 detached 文件 `I/O`。

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Body;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Json, extract::State};
use futures::StreamExt;
use gridyard_fs_atomic::{
    CompatJournal, PublishError, Trace, create_staging, publish_compat_journaled_cancellable,
    publish_with_avoidance,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use crate::auth::TokenStatus;
use crate::config::{
    MAX_UPLOAD_BYTES, MAX_UPLOAD_FILE_NAME_BYTES, UPLOAD_FILE_NAME_HEADER,
    UPLOAD_PROGRESS_INTERVAL_BYTES,
};
use crate::error::PortalError;
use crate::node::{AuthRequest, GenerationWatch, TierState, UploadSlot, WsScope, ask};
use crate::random::hex_encode;
use crate::routes::{
    bearer_token, content_length, forbidden, reject, reject_code, session_expired_response,
    unavailable_response,
};

/// 解码后的文件名不安全（`400` + `UnsafePath`）。
const UNSAFE_NAME_MESSAGE: &str = "文件名不安全，已拒收";
/// 本地保存失败的固定文案（不含路径与底层错误文本）。
const STORAGE_FAILURE_MESSAGE: &str = "本地保存失败，未写入任何文件";

/// 进行中的上传登记；析构即注销（在 [`Part`] 之后析构，保证注销时 `.part` 已清理）。
struct InFlight(Arc<UploadSlot>, Option<crate::node::UploadLease>);

impl Drop for InFlight {
    fn drop(&mut self) {
        drop(self.1.take());
        self.0.leave();
    }
}

/// 未发布的 `.part`：独占持有句柄与路径。任何退出路径（长度不符 / 断连 / 取消 / 失败 / future 被丢弃）
/// 都经 [`Part::drop`] 同步关闭句柄并 `unlink`；发布成功后经 [`Part::published`] 放弃清理责任。
struct Part {
    file: Option<File>,
    path: PathBuf,
    owned: bool,
}

impl Part {
    /// 关闭句柄并删除 `.part`；返回是否已不存在（删除失败只记录脱敏告警）。
    fn remove(&mut self) -> bool {
        drop(self.file.take());
        self.owned = false;
        match std::fs::remove_file(&self.path) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(error) => {
                tracing::warn!(event = "portal.upload.part_cleanup_failed", kind = ?error.kind());
                false
            }
        }
    }

    /// 已成功发布：路径归用户所有，不再清理。
    fn published(mut self) {
        self.file = None;
        self.owned = false;
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.owned {
            self.remove();
        }
    }
}

/// 解析并校验上传文件名（`X-GridYard-File-Name`：百分号编码的 `UTF-8`）。
///
/// 与 `publish_with_avoidance` 同款安全校验：空、`.`、`..`、含 `/` 或 `\`、内嵌 `NUL` 一律拒绝；
/// 另拒绝控制字符与超过 [`MAX_UPLOAD_FILE_NAME_BYTES`] 的名字。
pub(crate) fn upload_file_name(headers: &HeaderMap) -> Option<String> {
    let mut values = headers.get_all(UPLOAD_FILE_NAME_HEADER).iter();
    let raw = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let decoded = percent_decode_ascii(raw.as_bytes())?;
    let name = String::from_utf8(decoded).ok()?;
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > MAX_UPLOAD_FILE_NAME_BYTES
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
    {
        return None;
    }
    Some(name)
}

/// 严格百分号解码：输入必须是可见 `ASCII`（`0x21..=0x7E`），`%XX` 为十六进制转义。
fn percent_decode_ascii(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        let byte = input[index];
        match byte {
            b'%' => {
                let hi = (input.get(index + 1).copied()).and_then(hex_value)?;
                let lo = (input.get(index + 2).copied()).and_then(hex_value)?;
                out.push((hi << 4) | lo);
                index += 3;
            }
            0x21..=0x7e => {
                out.push(byte);
                index += 1;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// 把网络分块同步写入 `.part`：多线程运行时经 `block_in_place`，单线程运行时直接写。
fn write_chunk(file: &mut Option<File>, chunk: &[u8]) -> io::Result<()> {
    let file = file
        .as_mut()
        .ok_or_else(|| io::Error::other("part file already closed"))?;
    let flavor = tokio::runtime::Handle::current().runtime_flavor();
    if flavor == tokio::runtime::RuntimeFlavor::MultiThread {
        tokio::task::block_in_place(|| file.write_all(chunk))
    } else {
        file.write_all(chunk)
    }
}

/// 上传失败：给客户端的响应 + 是否需要广播 `UploadAborted`（规范码）与清理耗时。
struct UploadFailure {
    response: Response,
    event_code: Option<&'static str>,
    cleanup_ms: u64,
}

fn storage_failure(code: &'static str, close: bool) -> UploadFailure {
    let message = if code == "PublishedButSourceRetained" {
        "文件已写入目标目录，但临时文件未能移除，请人工核查"
    } else {
        STORAGE_FAILURE_MESSAGE
    };
    UploadFailure {
        response: reject_code(StatusCode::INTERNAL_SERVER_ERROR, code, message, close),
        event_code: Some(code),
        cleanup_ms: 0,
    }
}

/// `I/O` 错误种类 → 规范码。
fn io_error_code(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::StorageFull => "DiskFull",
        io::ErrorKind::PermissionDenied => "PermissionDenied",
        _ => "IoError",
    }
}

/// 把 `PublishError` 映射为规范码（`DiskFull` / `PermissionDenied` / `DiskPublishUnsupportedFs` /
/// `Collision` / `IoError` …）。
fn publish_error_code(error: &PublishError) -> &'static str {
    error.code()
}

/// 仅当上传开始时捕获的代次仍当前时执行最终发布。
///
/// - 默认 `compat_publish_mode == false`：严格走 [`publish_with_avoidance`]（fail-closed）；
/// - 显式开启 `compat_publish_mode == true`：走 [`publish_compat_journaled_cancellable`]（意图日志在
///   `app_data_dir/compat-publish.journal`；非原子可见，崩溃遗留须告警）。长文件分块复制在
///   [`GenerationWatch`] 闸门之外执行，仅最终 `(4)` 删除 `.part`、`(5)` `sync_dir` 与清除意图
///   记录持短闸门，避免大文件/慢盘阻塞吊销、PIN 锁定、HTTP 到期与停机。
#[allow(clippy::too_many_arguments)]
fn publish_part_if_current(
    generation_watch: &GenerationWatch,
    domain: crate::auth::SessionDomain,
    expected_generation: u64,
    part: Part,
    receive_dir: &std::path::Path,
    app_data_dir: &std::path::Path,
    compat_publish_mode: bool,
    name: &str,
    check_cancelled: impl FnMut() -> Result<(), PublishError>,
) -> Result<Option<(PathBuf, bool)>, PublishError> {
    publish_part_if_current_with_hook(
        generation_watch,
        domain,
        expected_generation,
        part,
        receive_dir,
        app_data_dir,
        compat_publish_mode,
        name,
        check_cancelled,
        || {},
    )
}

#[allow(clippy::too_many_arguments)]
fn publish_part_if_current_with_hook(
    generation_watch: &GenerationWatch,
    domain: crate::auth::SessionDomain,
    expected_generation: u64,
    mut part: Part,
    receive_dir: &std::path::Path,
    app_data_dir: &std::path::Path,
    compat_publish_mode: bool,
    name: &str,
    mut check_cancelled: impl FnMut() -> Result<(), PublishError>,
    mut on_compat_poll: impl FnMut(),
) -> Result<Option<(PathBuf, bool)>, PublishError> {
    if !compat_publish_mode {
        let update = generation_watch.synchronize_blocking();
        let result = update
            .publish_if_current(domain, expected_generation, || {
                // 取锁可能等待正在进行的吊销；停机/监听关闭须在取得闸门后再次复核。
                check_cancelled()?;
                let path =
                    publish_with_avoidance(&part.path, receive_dir, name, &mut Trace::default())?;
                Ok((path, false))
            })
            .transpose();
        return match result {
            Ok(Some(outcome)) => {
                part.published();
                Ok(Some(outcome))
            }
            Ok(None) => Ok(None),
            Err(error @ PublishError::PublishedButSourceRetained(_)) => {
                part.owned = false;
                Err(error)
            }
            Err(error) => Err(error),
        };
    }

    // 兼容发布长复制在全局代次闸门外执行，让吊销 / PIN 锁定 / 到期 / 停机立即推进代次。
    check_cancelled()?;
    if !generation_watch.is_current(domain, expected_generation) {
        return Ok(None);
    }
    let journal = CompatJournal::open(app_data_dir)?;
    let check_cancelled = std::cell::RefCell::new(check_cancelled);
    let cancel_error: std::cell::RefCell<Option<PublishError>> = std::cell::RefCell::new(None);
    let mut entered_commit = false;
    let result = publish_compat_journaled_cancellable(
        &journal,
        &part.path,
        receive_dir,
        name,
        || {
            on_compat_poll();
            if let Err(error) = (check_cancelled.borrow_mut())() {
                *cancel_error.borrow_mut() = Some(error);
                return true;
            }
            !generation_watch.is_current(domain, expected_generation)
        },
        |commit| {
            let update = generation_watch.synchronize_blocking();
            update
                .publish_if_current(domain, expected_generation, || {
                    if let Err(error) = (check_cancelled.borrow_mut())() {
                        *cancel_error.borrow_mut() = Some(error);
                        return None;
                    }
                    entered_commit = true;
                    Some(commit())
                })
                .flatten()
        },
    );
    match result {
        Ok(Some(path)) => {
            part.published();
            Ok(Some((path, true)))
        }
        Ok(None) => {
            if let Some(error) = cancel_error.into_inner() {
                Err(error)
            } else {
                Ok(None)
            }
        }
        Err(error @ PublishError::PublishedButSourceRetained(_)) => {
            // 目标已完整发布但源 .part 保留，按契约不删除源 .part，交由上层显式上报。
            part.owned = false;
            Err(error)
        }
        Err(error) => {
            if entered_commit {
                // 已进入不可回退的提交阶段（源 .part 可能已删除或刻意保留待核查），不在 Drop 再次 unlink。
                part.owned = false;
            }
            Err(error)
        }
    }
}

/// 流式落盘主流程。
async fn stream_to_disk(
    tier: &TierState,
    token: [u8; 32],
    length: u64,
    body: Body,
    generation: &mut watch::Receiver<u64>,
    expected_generation: u64,
    name: &str,
) -> Result<serde_json::Value, UploadFailure> {
    let services = &tier.services;
    let receive_dir = Arc::clone(&services.receive_dir);
    let staged_name = name.to_owned();
    let staged = services
        .tracker
        .spawn_blocking(move || {
            let (path, file) = create_staging(&receive_dir, &staged_name)?;
            Ok::<Part, io::Error>(Part {
                file: Some(file),
                path,
                owned: true,
            })
        })
        .await
        .map_err(|_| PortalError::io("staging task failed"));
    let mut part = match staged {
        Ok(Ok(staged)) => staged,
        Ok(Err(error)) => {
            tracing::warn!(event = "portal.upload.staging_failed", kind = ?error.kind());
            return Err(storage_failure(io_error_code(&error), false));
        }
        Err(error) => {
            tracing::warn!(event = "portal.upload.staging_failed", error = %error);
            return Err(storage_failure("IoError", false));
        }
    };
    let mut stream = body.into_data_stream();
    let mut hasher = Sha256::new();
    let mut bytes: u64 = 0;
    let mut next_progress = UPLOAD_PROGRESS_INTERVAL_BYTES;
    let mut abort_code: Option<&'static str> = None;
    loop {
        let chunk = tokio::select! {
            biased;
            _ = services.shutdown.cancelled() => {
                abort_code = Some("IoError");
                break;
            }
            changed = generation.changed() => {
                // 代次变化（显式吊销 / PIN 锁定 / 兼容档关闭）：确定性拆除，绝不继续读写。
                let _ = changed;
                abort_code = Some("PortalSessionExpired");
                break;
            }
            chunk = stream.next() => match chunk {
                Some(Ok(chunk)) => chunk,
                Some(Err(_)) => {
                    abort_code = Some("PeerDisconnected");
                    break;
                }
                None => break,
            },
        };
        let chunk_len = u64::try_from(chunk.len()).unwrap_or(u64::MAX);
        if bytes.saturating_add(chunk_len) > length {
            abort_code = Some("ProtocolViolation");
            break;
        }
        if let Err(error) = write_chunk(&mut part.file, &chunk) {
            tracing::warn!(event = "portal.upload.write_failed", kind = ?error.kind());
            abort_code = Some(io_error_code(&error));
            break;
        }
        hasher.update(&chunk);
        bytes += chunk_len;
        if bytes >= next_progress {
            services.emit_ws(
                WsScope::Session(token),
                format!(r#"{{"type":"upload_progress","bytes":"{bytes}","total":"{length}"}}"#),
            );
            next_progress += UPLOAD_PROGRESS_INTERVAL_BYTES;
        }
    }
    if abort_code.is_none() && bytes != length {
        // 连接在声明长度前结束：按对端中断处理。
        abort_code = Some("PeerDisconnected");
    }
    if let Some(code) = abort_code {
        // 显式、同步地清理并计时（Drop 仍会兜底）。
        let started = Instant::now();
        let cleaned = part.remove();
        let cleanup_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(event = "portal.upload.aborted", code, cleanup_ms, cleaned);
        let close = matches!(code, "PortalSessionExpired");
        let response = match code {
            "PortalSessionExpired" => {
                let mut response = session_expired_response();
                response.headers_mut().insert(
                    header::CONNECTION,
                    header::HeaderValue::from_static("close"),
                );
                response
            }
            "PeerDisconnected" | "ProtocolViolation" => {
                let error_code = if code == "PeerDisconnected" {
                    gridyard_proto::ErrorCode::PeerDisconnected
                } else {
                    gridyard_proto::ErrorCode::ProtocolViolation
                };
                reject(
                    StatusCode::BAD_REQUEST,
                    error_code,
                    "上传数据不完整，未写入任何文件",
                    close,
                )
            }
            _ => reject_code(
                StatusCode::INTERNAL_SERVER_ERROR,
                code,
                STORAGE_FAILURE_MESSAGE,
                close,
            ),
        };
        return Err(UploadFailure {
            response,
            event_code: Some(code),
            cleanup_ms,
        });
    }
    // 完成：sync_all（阻塞线程池）→ 关闭 → 发布前复核代次 → 无覆盖发布。
    let synced = services
        .tracker
        .spawn_blocking(move || -> io::Result<Part> {
            part.file
                .as_ref()
                .ok_or_else(|| io::Error::other("part file already closed"))?
                .sync_all()?;
            part.file = None;
            Ok(part)
        })
        .await
        .map_err(|_| PortalError::io("fsync task failed"))
        .and_then(|result| result.map_err(PortalError::from));
    let mut part = match synced {
        Ok(part) => part,
        Err(error) => {
            tracing::warn!(event = "portal.upload.fsync_failed", error = %error);
            return Err(storage_failure("IoError", false));
        }
    };
    if generation.has_changed().unwrap_or(true) {
        tracing::info!(event = "portal.upload.aborted_before_publish");
        part.remove();
        let mut response = session_expired_response();
        response.headers_mut().insert(
            header::CONNECTION,
            header::HeaderValue::from_static("close"),
        );
        return Err(UploadFailure {
            response,
            event_code: Some("PortalSessionExpired"),
            cleanup_ms: 0,
        });
    }
    let receive_dir = Arc::clone(&services.receive_dir);
    let app_data_dir = Arc::clone(&services.app_data_dir);
    let compat_publish_mode = services
        .compat_publish_mode
        .load(std::sync::atomic::Ordering::SeqCst);
    let publish_name = name.to_owned();
    let generation_watch = Arc::clone(&services.generation);
    let domain = tier.domain;
    let shutdown = services.shutdown.clone();
    let listener_stop = tier.listener_stop.clone();
    let published = services
        .tracker
        .spawn_blocking(move || {
            publish_part_if_current(
                &generation_watch,
                domain,
                expected_generation,
                part,
                &receive_dir,
                &app_data_dir,
                compat_publish_mode,
                &publish_name,
                || {
                    if shutdown.is_cancelled() || listener_stop.is_cancelled() {
                        Err(PublishError::Io(io::Error::other(
                            "upload canceled before publish",
                        )))
                    } else {
                        Ok(())
                    }
                },
            )
        })
        .await
        .map_err(|_| PortalError::io("publish task failed"));
    let (final_path, used_compat_mode) = match published {
        Ok(Ok(Some(outcome))) => outcome,
        Ok(Ok(None)) => {
            tracing::info!(event = "portal.upload.aborted_before_publish");
            let mut response = session_expired_response();
            response.headers_mut().insert(
                header::CONNECTION,
                header::HeaderValue::from_static("close"),
            );
            return Err(UploadFailure {
                response,
                event_code: Some("PortalSessionExpired"),
                cleanup_ms: 0,
            });
        }
        Ok(Err(error)) => {
            // fail-closed：删除未发布的 `.part`（PublishedButSourceRetained 除外），零覆盖。
            tracing::warn!(
                event = "portal.upload.publish_failed",
                code = publish_error_code(&error)
            );
            return Err(storage_failure(publish_error_code(&error), false));
        }
        Err(error) => {
            tracing::warn!(event = "portal.upload.publish_failed", error = %error);
            return Err(storage_failure("IoError", false));
        }
    };
    let file_name = final_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_owned());
    let sha256_hex = hex_encode(&hasher.finalize());
    let mut receipt = serde_json::Map::new();
    receipt.insert("bytes".to_owned(), json!(bytes.to_string()));
    receipt.insert("sha256".to_owned(), json!(sha256_hex));
    receipt.insert("file".to_owned(), json!(file_name));
    if used_compat_mode {
        tracing::warn!(
            event = "portal.upload.compat_publish_used",
            non_atomic = true,
            "portal upload published via non-atomic compat mode; check compat journal on crash"
        );
        receipt.insert("compat_publish".to_owned(), json!(true));
        receipt.insert(
            "non_atomic_warning".to_owned(),
            json!("已使用兼容发布模式（非原子可见，崩溃遗留须人工核查）"),
        );
    }
    Ok(serde_json::Value::Object(receipt))
}

/// `POST /upload`。
pub(crate) async fn upload(
    State(tier): State<TierState>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return forbidden();
    };
    // 代次订阅先于令牌检查：令牌检查通过后代次再有任何变化都能在此观察 到。
    let mut generation = tier.services.generation.subscribe(tier.domain);
    let expected_generation = *generation.borrow();
    let domain = tier.domain;
    let checked = ask(&tier.services.requests, |reply| AuthRequest::CheckToken {
        domain,
        token,
        refresh: true,
        reply,
    })
    .await;
    match checked {
        Ok(reply) if matches!(reply.status, TokenStatus::Valid { .. }) => {}
        Ok(_) => return session_expired_response(),
        Err(error) => return unavailable_response(error),
    }
    let Some(length) =
        content_length(&headers).filter(|length| (1..=MAX_UPLOAD_BYTES).contains(length))
    else {
        return reject(
            StatusCode::LENGTH_REQUIRED,
            gridyard_proto::ErrorCode::LengthRequired411,
            "上传请求缺少有效的长度信息，已拒绝",
            false,
        );
    };
    let Ok(_slot) = Arc::clone(&tier.services.uploads.semaphore).try_acquire_owned() else {
        return reject(
            StatusCode::TOO_MANY_REQUESTS,
            gridyard_proto::ErrorCode::UploadBusy429,
            "当前已有上传进行中，请稍后重试",
            false,
        );
    };
    let Some(name) = upload_file_name(&headers) else {
        return reject(
            StatusCode::BAD_REQUEST,
            gridyard_proto::ErrorCode::UnsafePath,
            UNSAFE_NAME_MESSAGE,
            false,
        );
    };
    let activity = match ask(&tier.services.requests, |reply| AuthRequest::BeginUpload {
        domain,
        token,
        reply,
    })
    .await
    {
        Ok(Some(activity)) => activity,
        Ok(None) => return session_expired_response(),
        Err(error) => return unavailable_response(error),
    };
    tier.services.uploads.enter();
    let _in_flight = InFlight(Arc::clone(&tier.services.uploads), Some(activity));
    if generation.has_changed().unwrap_or(true) {
        // 令牌检查与本登记之间发生了代次变更：未创建任何 .part，直接按吊销处理。
        return session_expired_response();
    }
    let started = Instant::now();
    match stream_to_disk(
        &tier,
        token,
        length,
        body,
        &mut generation,
        expected_generation,
        &name,
    )
    .await
    {
        Ok(receipt) => {
            let bytes = length;
            let sha256_hex = receipt["sha256"].as_str().unwrap_or_default().to_owned();
            let file_name = receipt["file"].as_str().unwrap_or_default().to_owned();
            tracing::info!(
                event = "portal.upload.completed",
                bytes,
                elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
            );
            tier.services
                .emit(crate::handle::PortalEvent::UploadCompleted {
                    file_name: file_name.clone(),
                    bytes,
                    sha256_hex: sha256_hex.clone(),
                });
            tier.services.emit_ws(
                WsScope::Session(token),
                format!(r#"{{"type":"upload_completed","file":{},"bytes":"{bytes}","sha256":"{sha256_hex}"}}"#, serde_json::to_string(&file_name).unwrap_or_else(|_| "\"\"".to_owned())),
            );
            (StatusCode::OK, Json(receipt)).into_response()
        }
        Err(failure) => {
            let mut response = failure.response;
            if let Some(code) = failure.event_code {
                tier.services
                    .emit(crate::handle::PortalEvent::UploadAborted {
                        error_code: code,
                        cleanup_ms: failure.cleanup_ms,
                    });
            }
            response
                .headers_mut()
                .entry(header::CONNECTION)
                .or_insert(header::HeaderValue::from_static("close"));
            response
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::SessionDomain;
    use futures::FutureExt;
    use std::time::Duration;
    use tokio_util::task::TaskTracker;

    fn headers_with(name: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(UPLOAD_FILE_NAME_HEADER, name.parse().expect("value"));
        headers
    }

    #[test]
    fn file_name_is_percent_decoded_and_validated() {
        assert_eq!(
            upload_file_name(&headers_with("report.pdf")).as_deref(),
            Some("report.pdf")
        );
        assert_eq!(
            upload_file_name(&headers_with("%E6%8A%A5%E5%91%8A.pdf")).as_deref(),
            Some("报告.pdf")
        );
        assert_eq!(
            upload_file_name(&headers_with("a%20b.txt")).as_deref(),
            Some("a b.txt")
        );
        // 「报」= `E6 8A A5`（完整三字节序列）→ 合法。
        assert_eq!(
            upload_file_name(&headers_with("%E6%8A%A5")).as_deref(),
            Some("报")
        );
        let long = "x".repeat(256);
        for bad in [
            "",
            ".",
            "..",
            "a/b",
            "a\\b",
            "%00",
            "a%0Ab",
            // 「报」的截断序列（`E6 8A`，不完整 `UTF-8`）。
            "%E6%8A",
            "%zz",
            "%2",
            "%2G",
            " line",
            "line ",
            long.as_str(),
        ] {
            assert!(upload_file_name(&headers_with(bad)).is_none(), "{bad:?}");
        }
        let mut duplicated = headers_with("ok.txt");
        duplicated.append(UPLOAD_FILE_NAME_HEADER, "twice".parse().expect("value"));
        assert!(upload_file_name(&duplicated).is_none());
        assert!(upload_file_name(&HeaderMap::new()).is_none());
        let max = "y".repeat(MAX_UPLOAD_FILE_NAME_BYTES);
        assert_eq!(
            upload_file_name(&headers_with(&max)).as_deref(),
            Some(max.as_str())
        );
        // 非 ASCII 原始字节（未经百分号编码）→ 拒绝。
        let mut raw = HeaderMap::new();
        raw.insert(
            UPLOAD_FILE_NAME_HEADER,
            axum::http::HeaderValue::from_bytes("é.txt".as_bytes()).expect("value"),
        );
        assert!(upload_file_name(&raw).is_none());
    }

    #[tokio::test]
    async fn part_removes_file_on_drop() {
        let dir = crate::testutil::TempDir::new("part");
        let (path, file) = create_staging(dir.path(), "note.txt").expect("staging");
        file.sync_all().expect("sync");
        let part = Part {
            file: Some(file),
            path: path.clone(),
            owned: true,
        };
        drop(part);
        assert!(!path.exists());
        // 发布后的 Part 不清理。
        let (path, file) = create_staging(dir.path(), "note.txt").expect("staging");
        let mut part = Part {
            file: Some(file),
            path: path.clone(),
            owned: true,
        };
        part.remove();
        assert!(!path.exists());
        part.published();
    }

    /// 在真实 fs-atomic 发布前暂停：代次检查通过后，吊销也不能插入到最终发布之前。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn revocation_cannot_interleave_after_the_final_generation_check() {
        let dir = crate::testutil::TempDir::new("publish-revoke");
        let (path, mut file) = create_staging(dir.path(), "final.bin").expect("staging");
        file.write_all(b"complete bytes")
            .expect("write complete part");
        file.sync_all().expect("sync complete part");
        drop(file);
        let part = Part {
            file: None,
            path,
            owned: true,
        };
        let watch = Arc::new(GenerationWatch::new(3, 9));
        let tracker = TaskTracker::new();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let mut entered_tx = Some(entered_tx);
        let (continue_tx, continue_rx) = std::sync::mpsc::channel();
        let publishing_watch = Arc::clone(&watch);
        let receive_dir = dir.path().to_owned();
        let publisher = tracker.spawn_blocking(move || {
            publish_part_if_current(
                &publishing_watch,
                SessionDomain::Secure,
                3,
                part,
                &receive_dir,
                &receive_dir,
                false,
                "final.bin",
                move || {
                    if let Some(tx) = entered_tx.take() {
                        tx.send(()).expect("enter final publish window");
                    }
                    continue_rx
                        .recv_timeout(Duration::from_secs(2))
                        .expect("release final publish window");
                    Ok(())
                },
            )
        });
        tokio::time::timeout(Duration::from_secs(1), entered_rx)
            .await
            .expect("publisher reaches final check")
            .expect("publisher signals");

        // now_or_never 确实轮询吊销的取锁请求，不依赖 sleep 或调度概率。
        let mut revoke = std::pin::pin!(watch.synchronize());
        let blocked = match revoke.as_mut().now_or_never() {
            Some(update) => {
                // 回归失败路径：若发布闸门被过早释放，则先完成吊销，再允许真实发布继续。
                update.push(SessionDomain::Secure, 4);
                drop(update);
                continue_tx
                    .send(())
                    .expect("allow final publish after revoke");
                false
            }
            None => {
                continue_tx.send(()).expect("allow final publish");
                let update = revoke.await;
                update.push(SessionDomain::Secure, 4);
                drop(update);
                true
            }
        };
        let published = publisher
            .await
            .expect("join publish task")
            .expect("publish succeeds");
        tracker.close();
        tracker.wait().await;
        assert!(
            blocked,
            "revocation must wait through the final publish call"
        );
        assert!(published.is_some());
        assert_eq!(
            std::fs::read(dir.path().join("final.bin")).expect("final bytes"),
            b"complete bytes"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn revocation_winning_the_publish_gate_cleans_part_without_a_final_file() {
        let dir = crate::testutil::TempDir::new("revoke-publish");
        let (path, file) = create_staging(dir.path(), "final.bin").expect("staging");
        file.sync_all().expect("sync complete part");
        drop(file);
        let part = Part {
            file: None,
            path: path.clone(),
            owned: true,
        };
        let watch = Arc::new(GenerationWatch::new(3, 9));
        let update = watch.synchronize().await;
        update.push(SessionDomain::Secure, 4);
        let tracker = TaskTracker::new();
        let publishing_watch = Arc::clone(&watch);
        let receive_dir = dir.path().to_owned();
        let publisher = tracker.spawn_blocking(move || {
            publish_part_if_current(
                &publishing_watch,
                SessionDomain::Secure,
                3,
                part,
                &receive_dir,
                &receive_dir,
                false,
                "final.bin",
                || Ok(()),
            )
        });
        let started = Instant::now();
        drop(update);
        assert!(
            tokio::time::timeout(Duration::from_millis(500), publisher)
                .await
                .expect("part cleanup meets budget")
                .expect("join publish task")
                .expect("stale publish is not an IO failure")
                .is_none()
        );
        assert!(started.elapsed() <= Duration::from_millis(500));
        assert!(!path.exists());
        assert!(!dir.path().join("final.bin").exists());
        tracker.close();
        tracker.wait().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn write_chunk_appends_bytes() {
        let dir = crate::testutil::TempDir::new("chunk");
        let (path, file) = create_staging(dir.path(), "bin.dat").expect("staging");
        let mut slot = Some(file);
        write_chunk(&mut slot, b"abc").expect("write");
        write_chunk(&mut slot, b"def").expect("write");
        drop(slot);
        assert_eq!(std::fs::read(&path).expect("read"), b"abcdef");
        let mut closed = None;
        assert!(write_chunk(&mut closed, b"x").is_err());
    }

    #[test]
    fn compat_publish_mode_uses_journal_and_avoids_overwrite() {
        let dir = crate::testutil::TempDir::new("upload-compat");
        let app_dir = dir.path().join("app");
        let recv_dir = dir.path().join("recv");
        std::fs::create_dir_all(&app_dir).expect("app");
        std::fs::create_dir_all(&recv_dir).expect("recv");
        std::fs::write(recv_dir.join("doc.txt"), b"existing").expect("seed");

        let (path, mut file) = create_staging(&recv_dir, "doc.txt").expect("staging");
        file.write_all(b"uploaded-via-compat").expect("write");
        file.sync_all().expect("sync");
        drop(file);
        let part = Part {
            file: None,
            path,
            owned: true,
        };
        let watch = GenerationWatch::new(1, 1);
        let (final_path, used_compat) = publish_part_if_current(
            &watch,
            SessionDomain::Secure,
            1,
            part,
            &recv_dir,
            &app_dir,
            true,
            "doc.txt",
            || Ok(()),
        )
        .expect("publish ok")
        .expect("published");
        assert!(used_compat);
        assert_eq!(
            final_path.file_name().and_then(|n| n.to_str()),
            Some("doc (1).txt")
        );
        assert_eq!(
            std::fs::read(recv_dir.join("doc.txt")).expect("orig"),
            b"existing"
        );
        assert_eq!(
            std::fs::read(&final_path).expect("compat file"),
            b"uploaded-via-compat"
        );
        assert!(
            app_dir
                .join(gridyard_fs_atomic::compat_journal::JOURNAL_FILE_NAME)
                .exists()
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn compat_copy_does_not_hold_generation_gate_and_cancels_on_revocation_or_expiry() {
        for domain in [SessionDomain::Secure, SessionDomain::Compat] {
            let dir = crate::testutil::TempDir::new("compat-gate-free");
            let app_dir = dir.path().join("app");
            let recv_dir = dir.path().join("recv");
            std::fs::create_dir_all(&app_dir).expect("app");
            std::fs::create_dir_all(&recv_dir).expect("recv");

            let (path, mut file) = create_staging(&recv_dir, "slow.bin").expect("staging");
            file.write_all(&vec![
                0x5a_u8;
                gridyard_fs_atomic::COMPAT_COPY_CHUNK_BYTES * 2 + 64
            ])
            .expect("write");
            file.sync_all().expect("sync");
            drop(file);
            let part = Part {
                file: None,
                path: path.clone(),
                owned: true,
            };
            let watch = Arc::new(GenerationWatch::new(3, 9));
            let expected = match domain {
                SessionDomain::Secure => 3,
                SessionDomain::Compat => 9,
            };
            let tracker = TaskTracker::new();
            let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
            let mut entered_tx = Some(entered_tx);
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let mut polls = 0_usize;
            let publishing_watch = Arc::clone(&watch);
            let publish_recv = recv_dir.clone();
            let publish_app = app_dir.clone();
            let publisher = tracker.spawn_blocking(move || {
                publish_part_if_current_with_hook(
                    &publishing_watch,
                    domain,
                    expected,
                    part,
                    &publish_recv,
                    &publish_app,
                    true,
                    "slow.bin",
                    || Ok(()),
                    move || {
                        polls += 1;
                        if polls == 4 {
                            if let Some(tx) = entered_tx.take() {
                                tx.send(()).expect("signal mid-copy");
                            }
                            release_rx
                                .recv_timeout(Duration::from_secs(2))
                                .expect("release mid-copy");
                        }
                    },
                )
            });

            tokio::time::timeout(Duration::from_secs(1), entered_rx)
                .await
                .expect("copy reached chunk boundary")
                .expect("signal received");

            // 模拟吊销 / PIN 锁定（Secure）或 HTTP 兼容档到期（Compat）：必须立即拿到闸门。
            let started = Instant::now();
            let update = tokio::time::timeout(Duration::from_millis(200), watch.synchronize())
                .await
                .expect("compat copy must NOT block generation gate");
            update.push(domain, expected + 1);
            drop(update);
            assert!(started.elapsed() < Duration::from_millis(200));

            release_tx.send(()).expect("resume copy");
            let outcome = tokio::time::timeout(Duration::from_secs(1), publisher)
                .await
                .expect("publisher cancels promptly")
                .expect("join publish task")
                .expect("stale generation returns Ok(None)");
            assert!(outcome.is_none());
            assert!(!recv_dir.join("slow.bin").exists());
            assert!(!path.exists(), "Part::drop must clean up .part");
            let journal = CompatJournal::open(&app_dir).expect("journal");
            assert!(journal.scan_interrupted().expect("scan").is_empty());
            tracker.close();
            tracker.wait().await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn compat_copy_cancels_promptly_on_shutdown_without_publishing() {
        let dir = crate::testutil::TempDir::new("compat-shutdown");
        let app_dir = dir.path().join("app");
        let recv_dir = dir.path().join("recv");
        std::fs::create_dir_all(&app_dir).expect("app");
        std::fs::create_dir_all(&recv_dir).expect("recv");

        let (path, mut file) = create_staging(&recv_dir, "stop.bin").expect("staging");
        file.write_all(&vec![
            0x33_u8;
            gridyard_fs_atomic::COMPAT_COPY_CHUNK_BYTES * 2 + 16
        ])
        .expect("write");
        file.sync_all().expect("sync");
        drop(file);
        let part = Part {
            file: None,
            path: path.clone(),
            owned: true,
        };
        let watch = Arc::new(GenerationWatch::new(1, 1));
        let shutdown = tokio_util::sync::CancellationToken::new();
        let copy_shutdown = shutdown.clone();
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let mut entered_tx = Some(entered_tx);
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let mut polls = 0_usize;
        let tracker = TaskTracker::new();
        let publishing_watch = Arc::clone(&watch);
        let publish_recv = recv_dir.clone();
        let publish_app = app_dir.clone();
        let publisher = tracker.spawn_blocking(move || {
            publish_part_if_current_with_hook(
                &publishing_watch,
                SessionDomain::Secure,
                1,
                part,
                &publish_recv,
                &publish_app,
                true,
                "stop.bin",
                || {
                    if copy_shutdown.is_cancelled() {
                        Err(PublishError::Io(io::Error::other("shutdown")))
                    } else {
                        Ok(())
                    }
                },
                move || {
                    polls += 1;
                    if polls == 4 {
                        if let Some(tx) = entered_tx.take() {
                            tx.send(()).expect("signal mid-copy");
                        }
                        release_rx
                            .recv_timeout(Duration::from_secs(2))
                            .expect("release mid-copy");
                    }
                },
            )
        });

        tokio::time::timeout(Duration::from_secs(1), entered_rx)
            .await
            .expect("copy reached chunk boundary")
            .expect("signal received");
        let started = Instant::now();
        shutdown.cancel();
        let update = tokio::time::timeout(Duration::from_millis(200), watch.synchronize())
            .await
            .expect("shutdown path must acquire gate promptly");
        drop(update);
        release_tx.send(()).expect("resume copy");
        let result = tokio::time::timeout(Duration::from_secs(1), publisher)
            .await
            .expect("publisher stops promptly")
            .expect("join publish task");
        assert!(started.elapsed() < Duration::from_secs(1));
        assert!(matches!(result, Err(PublishError::Io(_))));
        assert!(!recv_dir.join("stop.bin").exists());
        assert!(!path.exists());
        let journal = CompatJournal::open(&app_dir).expect("journal");
        assert!(journal.scan_interrupted().expect("scan").is_empty());
        tracker.close();
        tracker.wait().await;
    }
}
