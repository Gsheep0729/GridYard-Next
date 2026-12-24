// SPDX-License-Identifier: MIT OR Apache-2.0
//! `probe_no_overwrite_support`：真实文件系统为 `Supported`；原语不可用（故障注入）为 `Unsupported`；
//! 任何情形下目录内无残留临时文件。

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::io::Write;

#[cfg(target_os = "linux")]
use crate::fault_injection::{FaultPlan, Injected, with_fault_plan};
use crate::{Support, probe_no_overwrite_support};

use super::util::{TempDir, list};

#[cfg(unix)]
fn euid() -> u32 {
    // SAFETY: `geteuid` 无参数、无前置条件，只返回调用进程的有效用户 ID，不读写任何内存。
    unsafe { libc::geteuid() }
}

#[test]
fn probe_reports_supported_on_real_filesystem_without_residue() {
    let dir = TempDir::new();
    assert_eq!(probe_no_overwrite_support(dir.path()), Support::Supported);
    assert_eq!(list(dir.path()), Vec::<String>::new());
}

#[test]
fn probe_on_missing_directory_is_unsupported() {
    let dir = TempDir::new();
    let missing = dir.path().join("missing");
    assert_eq!(probe_no_overwrite_support(&missing), Support::Unsupported);
    assert!(!missing.exists());
    assert_eq!(list(dir.path()), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn probe_on_unwritable_directory_is_unsupported() {
    if euid() == 0 {
        let mut stderr = std::io::stderr().lock();
        stderr
            .write_all(b"SKIP: euid == 0 bypasses directory write permission; unwritable-directory case not applicable\n")
            .unwrap();
        return;
    }
    let dir = TempDir::new();
    let original = fs::metadata(dir.path()).unwrap().permissions();
    let mut restricted = original.clone();
    restricted.set_readonly(true);
    fs::set_permissions(dir.path(), restricted).unwrap();
    let support = probe_no_overwrite_support(dir.path());
    // 恢复原权限（而非笼统置回可写），保证断言失败时 TempDir 也能被清理。
    fs::set_permissions(dir.path(), original).unwrap();
    assert_eq!(support, Support::Unsupported);
    assert_eq!(list(dir.path()), Vec::<String>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn probe_reports_unsupported_when_primitive_is_unavailable_and_leaves_no_residue() {
    let no_downgrade = [libc::ENOSYS, libc::EPERM, libc::EXDEV, libc::EOPNOTSUPP];
    let link_unsupported = [
        libc::EPERM,
        libc::EXDEV,
        libc::EINVAL,
        libc::ENOSYS,
        libc::EOPNOTSUPP,
    ];
    for _ in 0..100 {
        let dir = TempDir::new();
        for errno in no_downgrade {
            let support = with_fault_plan(FaultPlan::rename_os(errno), || {
                probe_no_overwrite_support(dir.path())
            });
            assert_eq!(support, Support::Unsupported, "rename errno {errno}");
            assert_eq!(list(dir.path()), Vec::<String>::new());
        }
        for errno in link_unsupported {
            let plan = FaultPlan {
                rename: Some(Injected::Os(libc::EINVAL)),
                hard_link: Some(Injected::Os(errno)),
                unlink: None,
                owned_state_replace: None,
            };
            let support = with_fault_plan(plan, || probe_no_overwrite_support(dir.path()));
            assert_eq!(support, Support::Unsupported, "hard_link errno {errno}");
            assert_eq!(list(dir.path()), Vec::<String>::new());
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn probe_reports_supported_when_only_hard_link_fallback_is_available() {
    for _ in 0..100 {
        let dir = TempDir::new();
        let plan = FaultPlan {
            rename: Some(Injected::Os(libc::EINVAL)),
            hard_link: None,
            unlink: None,
            owned_state_replace: None,
        };
        let support = with_fault_plan(plan, || probe_no_overwrite_support(dir.path()));
        assert_eq!(support, Support::Supported);
        assert_eq!(list(dir.path()), Vec::<String>::new());
    }
}
