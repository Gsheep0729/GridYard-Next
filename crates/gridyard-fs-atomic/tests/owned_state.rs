// SPDX-License-Identifier: MIT OR Apache-2.0
//! `replace_owned_state_file` 契约（`DEC-020` ②，`03` §7.4）：白名单内原子替换、越界拒绝零副作用。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use gridyard_fs_atomic::{StateFileError, replace_owned_state_file};

use common::{TempDir, list_sorted, snapshot};

const PINS: &str = "trust_pins.json";
const SECRETS: &str = "secrets.json";
const PART_META: &str = "staging/part-meta/ab12cd34ef56ab12cd34ef56ab12cd34.part.meta";

/// 全部调用经此一处：`replace_owned_state_file` 受 workspace 级 `disallowed_methods` 约束，
/// 仅本 crate 自身的契约测试可调用。
#[allow(
    clippy::disallowed_methods,
    reason = "DEC-020：仅为本 crate 对 replace_owned_state_file 自身契约（白名单原子替换与越界拒绝）的测试调用"
)]
fn replace(app_data_dir: &Path, path: &str, bytes: &[u8]) -> Result<(), StateFileError> {
    replace_owned_state_file(app_data_dir, Path::new(path), bytes)
}

fn app_dir() -> (TempDir, PathBuf) {
    let root = TempDir::new();
    let app = root.path().join("app");
    fs::create_dir(&app).unwrap();
    (root, app)
}

fn names_of(dir: &Path) -> Vec<String> {
    snapshot(dir).into_iter().map(|(path, _, _)| path).collect()
}

fn assert_bytes(path: &Path, expected: &[u8]) {
    assert_eq!(
        fs::read(path).unwrap().as_slice(),
        expected,
        "{}",
        path.display()
    );
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn replaces_whitelisted_owned_state_files_atomically_with_0600_and_no_leftovers() {
    let (_root, app) = app_dir();

    // 既有文件：更新（原子替换，权限收紧到 0600）。
    let pins = app.join(PINS);
    fs::write(&pins, b"{\"version\":1,\"pins\":{\"old\":true}}").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&pins, fs::Permissions::from_mode(0o664)).unwrap();
    }
    replace(&app, PINS, b"{\"version\":1,\"pins\":{\"new\":true}}").unwrap();
    assert_bytes(&pins, b"{\"version\":1,\"pins\":{\"new\":true}}");
    #[cfg(unix)]
    assert_eq!(mode_of(&pins), 0o600);

    // 首次创建。
    replace(&app, SECRETS, b"first").unwrap();
    assert_bytes(&app.join(SECRETS), b"first");
    replace(&app, SECRETS, b"rotated").unwrap();
    assert_bytes(&app.join(SECRETS), b"rotated");

    // 缺失的上级目录在全部校验通过之后才创建；`.part.meta` 位于子目录。
    replace(&app, PART_META, b"meta v1").unwrap();
    assert_bytes(&app.join(PART_META), b"meta v1");
    replace(&app, PART_META, b"meta v2").unwrap();
    assert_bytes(&app.join(PART_META), b"meta v2");

    // `compat-publish.journal` 亦属 DEC-022 白名单。
    replace(&app, "compat-publish.journal", b"").unwrap();
    assert_bytes(&app.join("compat-publish.journal"), b"");
    #[cfg(unix)]
    assert_eq!(mode_of(&app.join("compat-publish.journal")), 0o600);

    // 目录里只有这些文件：无残留临时文件（快照按目录层级逐级排序）。
    assert_eq!(
        names_of(&app),
        vec![
            "compat-publish.journal",
            SECRETS,
            "staging",
            "staging/part-meta",
            PART_META,
            PINS,
        ]
    );
    #[cfg(unix)]
    {
        assert_eq!(mode_of(&app.join(SECRETS)), 0o600);
        assert_eq!(mode_of(&app.join(PART_META)), 0o600);
        assert_eq!(mode_of(&app.join("staging")), 0o700);
        assert_eq!(mode_of(&app.join("staging/part-meta")), 0o700);
    }
}

/// 原子可见性：并发读者只会看到完整的旧内容或完整的新内容，绝不会读到半截。
#[test]
fn concurrent_readers_never_observe_a_partial_state_file() {
    let (_root, app) = app_dir();
    let old = vec![b'o'; 96 * 1024];
    let new = vec![b'n'; 96 * 1024];
    replace(&app, PINS, &old).unwrap();
    let target = app.join(PINS);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let mut observations = 0_u32;
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut observations = 0_u32;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let bytes = fs::read(&target).unwrap();
                assert!(
                    bytes == old || bytes == new,
                    "reader observed a partial file of {} bytes",
                    bytes.len()
                );
                observations += 1;
            }
            observations
        });
        for round in 0..200_u32 {
            let bytes: &[u8] = if round % 2 == 0 { &new } else { &old };
            replace(&app, PINS, bytes).unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        observations = reader.join().unwrap();
    });
    assert!(observations > 0);
    assert_eq!(names_of(&app), vec![PINS]);
}

#[test]
fn out_of_bounds_targets_are_rejected_with_zero_side_effects() {
    let (root, app) = app_dir();
    let outside = root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("sentinel.txt"), b"outside sentinel").unwrap();

    // 既有合法内容，供「前后一致」比对。
    fs::write(app.join(PINS), b"keep").unwrap();
    fs::write(app.join("plain.txt"), b"a regular file used as a prefix").unwrap();
    fs::create_dir(app.join("real-dir")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, app.join("link")).unwrap();
        // 末级是指向目录外的符号链接。
        std::os::unix::fs::symlink(outside.join("evil.json"), app.join(SECRETS)).unwrap();
        // 悬空符号链接作前缀。
        std::os::unix::fs::symlink(root.path().join("nowhere"), app.join("dangling")).unwrap();
    }

    let before_app = snapshot(&app);
    let before_outside = snapshot(&outside);

    let rejected = [
        "../x",
        "..",
        "a/../../b",
        "staging/../trust_pins.json",
        // 绝对路径
        "/tmp/trust_pins.json",
        // 空路径与当前目录
        "",
        ".",
        "./trust_pins.json",
        // 文件名不在白名单
        "report.docx",
        "trust_pins.json.bak",
        "mytrust_pins.json",
        "secrets.json.tmp",
        "staging/report.part",
        ".part.meta",
        "x.part.meta.tmp",
        "sub/report.docx",
        // 已存在的非目录前缀 / 末级是目录
        "plain.txt/trust_pins.json",
        "real-dir",
    ];
    for path in rejected {
        let outcome = replace(&app, path, b"ATTACK");
        match outcome {
            Err(StateFileError::OwnedStatePathRejected) => {}
            other => panic!("path {path:?}: expected OwnedStatePathRejected, got {other:?}"),
        }
        assert_eq!(
            outcome.unwrap_err().code(),
            "OwnedStatePathRejected",
            "path {path:?}"
        );
    }
    #[cfg(unix)]
    for path in [
        "link/trust_pins.json",
        "link/staging/x.part.meta",
        "link",
        "secrets.json",
        "dangling/trust_pins.json",
    ] {
        let outcome = replace(&app, path, b"ATTACK");
        match outcome {
            Err(StateFileError::OwnedStatePathRejected) => {}
            other => {
                panic!("symlink path {path:?}: expected OwnedStatePathRejected, got {other:?}")
            }
        }
    }

    // 零副作用：应用数据目录与目录外均前后一致，没有临时文件，也没有新建目录。
    assert_eq!(snapshot(&app), before_app);
    assert_eq!(snapshot(&outside), before_outside);
    assert_bytes(&app.join(PINS), b"keep");
    assert_bytes(&outside.join("sentinel.txt"), b"outside sentinel");
}

#[test]
fn final_component_must_not_be_a_directory() {
    let (_root, app) = app_dir();
    fs::create_dir(app.join(PINS)).unwrap();
    let before = snapshot(&app);
    assert!(matches!(
        replace(&app, PINS, b"x"),
        Err(StateFileError::OwnedStatePathRejected)
    ));
    assert_eq!(snapshot(&app), before);
}

#[test]
fn invalid_app_data_dir_is_rejected_without_creating_anything() {
    let root = TempDir::new();
    let file = root.path().join("not-a-dir");
    fs::write(&file, b"x").unwrap();
    assert!(matches!(
        replace(&file, PINS, b"x"),
        Err(StateFileError::OwnedStatePathRejected)
    ));
    assert_bytes(&file, b"x");
    let missing = root.path().join("missing");
    assert!(matches!(
        replace(&missing, PINS, b"x"),
        Err(StateFileError::OwnedStatePathRejected)
    ));
    assert!(!missing.exists());
    assert_eq!(list_sorted(root.path()), vec!["not-a-dir"]);
}

/// 非 UTF-8 的文件名同样被拒绝（白名单按精确文件名比较）。
#[cfg(unix)]
#[test]
fn non_utf8_file_name_is_rejected() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let (_root, app) = app_dir();
    let before = snapshot(&app);
    let path = PathBuf::from(OsStr::from_bytes(b"trust_pins\xff.json"));
    #[allow(
        clippy::disallowed_methods,
        reason = "DEC-020：仅为本 crate 对 replace_owned_state_file 自身契约的测试调用"
    )]
    let outcome = replace_owned_state_file(&app, &path, b"x");
    assert!(matches!(
        outcome,
        Err(StateFileError::OwnedStatePathRejected)
    ));
    assert_eq!(snapshot(&app), before);
}
