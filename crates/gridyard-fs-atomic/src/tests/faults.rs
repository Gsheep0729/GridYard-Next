// SPDX-License-Identifier: MIT OR Apache-2.0
//! 不支持文件系统的负向矩阵（`03` §7.1、`02` §4，仅 Linux：errno 取自 `libc`）。
//!
//! 每个场景重复 [`ROUNDS`] 次，断言 **100%** fail-closed 返回 `DiskPublishUnsupportedFs`、
//! 哨兵字节零变化、接收目录除哨兵外**无任何新文件**（绝不覆写）、`.part` 原样保留。

use std::fs;

use crate::fault_injection::{FaultPlan, Injected, Primitive, with_fault_plan};
use crate::{PublishError, Trace, publish_once, publish_with_avoidance};

use super::util::{PART_BYTES, SENTINEL_BYTES, Scene, list, scene};

const ROUNDS: u32 = 100;
/// 改名原语返回这些 errno 时**不降级**（`03` §7.1：`ENOSYS` / 权限错不降级）。
const NO_DOWNGRADE_ERRNOS: [i32; 4] = [libc::ENOSYS, libc::EPERM, libc::EXDEV, libc::EOPNOTSUPP];
/// `EINVAL` 回退硬链后，硬链以这些 errno 失败即判定文件系统不支持。
const LINK_UNSUPPORTED_ERRNOS: [i32; 5] = [
    libc::EPERM,
    libc::EXDEV,
    libc::EINVAL,
    libc::ENOSYS,
    libc::EOPNOTSUPP,
];

fn bytes_of(path: &std::path::Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

/// 断言：哨兵零变化、除哨兵外无新文件、`.part` 原样保留。
fn assert_fail_closed_untouched(scene: &Scene) {
    assert_eq!(bytes_of(&scene.dest.join(scene.name)), SENTINEL_BYTES);
    assert_eq!(list(&scene.dest), vec![scene.name.to_owned()]);
    assert_eq!(bytes_of(&scene.part), PART_BYTES);
}

fn avoid(scene: &Scene, trace: &mut Trace) -> Result<std::path::PathBuf, PublishError> {
    publish_with_avoidance(&scene.part, &scene.dest, scene.name, trace)
}

fn expect_unsupported(result: Result<std::path::PathBuf, PublishError>, errno: i32) {
    match result {
        Err(PublishError::DiskPublishUnsupportedFs) => {}
        other => panic!("errno {errno}: expected DiskPublishUnsupportedFs, got {other:?}"),
    }
    assert_eq!(
        PublishError::DiskPublishUnsupportedFs.code(),
        "DiskPublishUnsupportedFs"
    );
}

#[test]
fn rename_no_downgrade_errnos_fail_closed_100_percent() {
    for errno in NO_DOWNGRADE_ERRNOS {
        for _ in 0..ROUNDS {
            let scene = scene();
            let mut trace = Trace::default();
            let result = with_fault_plan(FaultPlan::rename_os(errno), || avoid(&scene, &mut trace));
            expect_unsupported(result, errno);
            assert_fail_closed_untouched(&scene);
            // 不降级：只调用了一次改名原语，未走硬链回退，也未做任何 name (n) 避让。
            assert_eq!(trace.attempts.len(), 1);
            assert_eq!(trace.attempts[0].os_error, Some(errno));
            assert_eq!(trace.attempts[0].primitive, "renameat2(RENAME_NOREPLACE)");
            assert!(!trace.used_hard_link_fallback);
        }
    }
}

#[test]
fn einval_with_failing_hard_link_fails_closed_100_percent() {
    for errno in LINK_UNSUPPORTED_ERRNOS {
        for _ in 0..ROUNDS {
            let scene = scene();
            let mut trace = Trace::default();
            let plan = FaultPlan {
                rename: Some(Injected::Os(libc::EINVAL)),
                hard_link: Some(Injected::Os(errno)),
                unlink: None,
                owned_state_replace: None,
            };
            let result = with_fault_plan(plan, || avoid(&scene, &mut trace));
            expect_unsupported(result, errno);
            assert_fail_closed_untouched(&scene);
            assert_eq!(trace.attempts.len(), 2);
            assert_eq!(trace.attempts[0].os_error, Some(libc::EINVAL));
            assert_eq!(trace.attempts[1].primitive, "hard_link");
            assert_eq!(trace.attempts[1].os_error, Some(errno));
            assert!(trace.used_hard_link_fallback);
        }
    }
}

#[test]
fn unsupported_error_kind_fails_closed() {
    let plans = [
        // 改名原语直接报 ErrorKind::Unsupported。
        FaultPlan {
            rename: Some(Injected::Unsupported),
            hard_link: None,
            unlink: None,
            owned_state_replace: None,
        },
        // 改名原语报 EINVAL，回退硬链时报 ErrorKind::Unsupported。
        FaultPlan {
            rename: Some(Injected::Os(libc::EINVAL)),
            hard_link: Some(Injected::Unsupported),
            unlink: None,
            owned_state_replace: None,
        },
    ];
    for plan in plans {
        for _ in 0..ROUNDS {
            let scene = scene();
            let mut trace = Trace::default();
            let result = with_fault_plan(plan, || avoid(&scene, &mut trace));
            expect_unsupported(result, -1);
            assert_fail_closed_untouched(&scene);
        }
    }
}

#[test]
fn publish_once_surface_fails_closed_as_well() {
    let scene = scene();
    let mut trace = Trace::default();
    let result = with_fault_plan(FaultPlan::rename_os(libc::ENOSYS), || {
        publish_once(&scene.part, &scene.dest.join(scene.name), &mut trace)
    });
    assert!(matches!(
        result,
        Err(PublishError::DiskPublishUnsupportedFs)
    ));
    assert_fail_closed_untouched(&scene);
}

#[test]
fn collisions_in_fallback_path_report_collision_without_overwrite() {
    for _ in 0..ROUNDS {
        let scene = scene();
        let mut trace = Trace::default();
        let plan = FaultPlan {
            rename: Some(Injected::Os(libc::EINVAL)),
            hard_link: Some(Injected::Os(libc::EEXIST)),
            unlink: None,
            owned_state_replace: None,
        };

        let result = with_fault_plan(plan, || {
            publish_once(&scene.part, &scene.dest.join(scene.name), &mut trace)
        });
        match result {
            Err(PublishError::Collision) => {}
            other => panic!("expected Collision, got {other:?}"),
        }
        assert_fail_closed_untouched(&scene);
    }
}

#[test]
fn plain_eexist_reports_collision_without_fallback() {
    let scene = scene();
    let mut trace = Trace::default();
    let result = with_fault_plan(FaultPlan::rename_os(libc::EEXIST), || {
        publish_once(&scene.part, &scene.dest.join(scene.name), &mut trace)
    });
    assert!(matches!(result, Err(PublishError::Collision)));
    assert_fail_closed_untouched(&scene);
    assert_eq!(trace.attempts.len(), 1);
    assert!(!trace.used_hard_link_fallback);
}

#[test]
fn other_errnos_are_reported_as_io_without_fallback() {
    for errno in [libc::EACCES, libc::ENOENT, libc::EIO] {
        let scene = scene();
        let mut trace = Trace::default();
        let result = with_fault_plan(FaultPlan::rename_os(errno), || avoid(&scene, &mut trace));
        match result {
            Err(PublishError::Io(err)) => assert_eq!(err.raw_os_error(), Some(errno)),
            other => panic!("errno {errno}: expected Io, got {other:?}"),
        }
        assert_fail_closed_untouched(&scene);
        // 其余 errno 既不降级也不避让：仅一次改名原语调用。
        assert_eq!(trace.attempts.len(), 1);
        assert!(!trace.used_hard_link_fallback);
    }
}

#[test]
fn injection_is_thread_local_and_scoped() {
    let scene = scene();
    let outside = with_fault_plan(FaultPlan::rename_os(libc::ENOSYS), || {
        // 注入只在当前线程生效：另一线程看不到故障计划。
        let other = std::thread::spawn(|| {
            crate::fault_injection::next_failure(Primitive::Rename).is_none()
        });
        assert!(other.join().unwrap());
        crate::fault_injection::next_failure(Primitive::Rename).is_some()
    });
    assert!(outside);
    // 作用域结束后复原：真实原语可用。
    assert!(crate::fault_injection::next_failure(Primitive::Rename).is_none());
    let mut trace = Trace::default();
    let published =
        publish_with_avoidance(&scene.part, &scene.dest, scene.name, &mut trace).unwrap();
    assert_eq!(published, scene.dest.join("report (1).pdf"));
    assert_eq!(bytes_of(&published), PART_BYTES);
    assert_eq!(bytes_of(&scene.dest.join(scene.name)), SENTINEL_BYTES);
    assert!(!scene.part.exists());
}

#[test]
fn panic_inside_scope_restores_previous_plan() {
    let result = std::panic::catch_unwind(|| {
        with_fault_plan(FaultPlan::rename_os(libc::ENOSYS), || {
            panic!("boom");
        })
    });
    assert!(result.is_err());
    assert!(crate::fault_injection::next_failure(Primitive::Rename).is_none());
}
