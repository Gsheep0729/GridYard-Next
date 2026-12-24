// SPDX-License-Identifier: MIT OR Apache-2.0
//! 硬链回退分支（仅 `cfg(test)` 的故障注入能在支持 `renameat2` 的真实文件系统上进入）：
//! 成功路径与 `PublishedButSourceRetained`。

use std::fs;
use std::io::Write;
use std::path::Path;

use crate::fault_injection::{FaultPlan, Injected, with_fault_plan};
use crate::{PublishError, Trace, publish_once};

use super::util::{PART_BYTES, SENTINEL_BYTES, Scene, list, scene};

const FRESH: &str = "fresh.pdf";

fn bytes_of(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

/// 改名原语返回 `EINVAL`（规格允许回退的分支），其余真实执行；`unlink` 可选注入。
fn einval_fallback(unlink: Option<Injected>) -> FaultPlan {
    FaultPlan {
        rename: Some(Injected::Os(libc::EINVAL)),
        hard_link: None,
        unlink,
        owned_state_replace: None,
    }
}

/// 断言目标已发布且内容正确、哨兵零变化。
fn assert_published(scene: &Scene) {
    assert_eq!(bytes_of(&scene.dest.join(FRESH)).as_slice(), PART_BYTES);
    assert_eq!(
        bytes_of(&scene.dest.join(scene.name)).as_slice(),
        SENTINEL_BYTES
    );
    assert_eq!(list(&scene.dest), vec![FRESH, "report.pdf"]);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn hard_link_fallback_publishes_without_overwrite_when_rename_is_unavailable() {
    let scene = scene();
    let mut trace = Trace::default();
    let outcome = with_fault_plan(einval_fallback(None), || {
        publish_once(&scene.part, &scene.dest.join(FRESH), &mut trace)
    });
    outcome.unwrap();
    // 真实的 `link` + `unlink`：目标内容完整，暂存源被删除。
    assert_published(&scene);
    assert!(!scene.part.exists());
    assert!(trace.used_hard_link_fallback);
    let primitives: Vec<&str> = trace.attempts.iter().map(|a| a.primitive).collect();
    assert_eq!(
        primitives,
        vec![
            crate::platform::RENAME_PRIMITIVE,
            "hard_link",
            "unlink(staging)"
        ]
    );
    assert_eq!(trace.attempts[0].os_error, Some(libc::EINVAL));
    assert_eq!(trace.attempts[1].os_error, None);
    assert_eq!(trace.attempts[2].os_error, None);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn injected_unlink_failure_reports_published_but_source_retained() {
    let scene = scene();
    let mut trace = Trace::default();
    let outcome = with_fault_plan(einval_fallback(Some(Injected::Os(libc::EACCES))), || {
        publish_once(&scene.part, &scene.dest.join(FRESH), &mut trace)
    });
    match outcome {
        Err(PublishError::PublishedButSourceRetained(err)) => {
            assert_eq!(err.raw_os_error(), Some(libc::EACCES));
        }
        other => panic!("expected PublishedButSourceRetained, got {other:?}"),
    }
    // 目标已存在且内容正确，绝未被回滚删除；暂存源保留。
    assert_published(&scene);
    assert_eq!(bytes_of(&scene.part).as_slice(), PART_BYTES);
    assert!(trace.used_hard_link_fallback);
    let last = trace.attempts.last().unwrap();
    assert_eq!(last.primitive, "unlink(staging)");
    assert_eq!(last.os_error, Some(libc::EACCES));
}

#[cfg(unix)]
fn euid() -> u32 {
    // SAFETY: `geteuid` 无参数、无前置条件，只返回调用进程的有效用户 ID，不读写任何内存。
    unsafe { libc::geteuid() }
}

/// 用真实的权限位让 `unlink` 失败：暂存目录置只读后，`link` 仍可成功（只需目标目录可写），
/// 而删除暂存源返回 `EACCES`。`euid == 0` 时内核绕过目录写权限，该用例跳过并如实说明。
#[cfg(unix)]
#[test]
fn read_only_staging_dir_yields_published_but_source_retained_from_real_unlink() {
    if euid() == 0 {
        let mut stderr = std::io::stderr().lock();
        stderr
            .write_all(b"SKIP: euid == 0 bypasses directory write permission; read-only staging case not applicable\n")
            .unwrap();
        return;
    }
    let scene = scene();
    let original = fs::metadata(&scene.staging).unwrap().permissions();
    let mut restricted = original.clone();
    restricted.set_readonly(true);
    fs::set_permissions(&scene.staging, restricted).unwrap();

    let mut trace = Trace::default();
    let outcome = with_fault_plan(einval_fallback(None), || {
        publish_once(&scene.part, &scene.dest.join(FRESH), &mut trace)
    });

    // 先恢复原权限（而非笼统置回可写），保证断言失败时 TempDir 也能被清理。
    fs::set_permissions(&scene.staging, original).unwrap();

    match outcome {
        Err(PublishError::PublishedButSourceRetained(err)) => {
            assert_eq!(err.raw_os_error(), Some(libc::EACCES));
        }
        other => panic!("expected PublishedButSourceRetained, got {other:?}"),
    }
    assert_published(&scene);
    assert_eq!(bytes_of(&scene.part).as_slice(), PART_BYTES);
    assert!(trace.used_hard_link_fallback);
    assert_eq!(trace.attempts.last().unwrap().os_error, Some(libc::EACCES));
}
