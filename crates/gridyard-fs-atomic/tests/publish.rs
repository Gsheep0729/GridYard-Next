// SPDX-License-Identifier: MIT OR Apache-2.0
//! 黑盒契约测试：`name (n)` 命名与避让上限、暂存文件创建、能力探测、兼容发布模式与意图日志。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use gridyard_fs_atomic::{
    COMPAT_COPY_CHUNK_BYTES, CompatIntent, CompatJournal, MAX_NAME_AVOID_ATTEMPTS, PublishError,
    Support, Trace, avoided_dir_name, avoided_file_name, create_staging,
    probe_no_overwrite_support, publish_compat_journaled, publish_once, publish_with_avoidance,
};

use common::{TempDir, list_sorted, payload, sha256_hex};

fn read(path: &Path) -> Vec<u8> {
    fs::read(path).unwrap()
}

fn assert_bytes(path: &Path, expected: &[u8]) {
    assert_eq!(
        fs::read(path).unwrap().as_slice(),
        expected,
        "content of {}",
        path.display()
    );
}

/// 在 `dir` 内写一个 `.part` 暂存文件，返回路径。
fn write_part(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    let path = dir.join(format!("{name}.part.0123456789abcdef0123456789abcdef"));
    fs::write(&path, bytes).unwrap();
    path
}

fn large_bytes(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len);
    let mut seed = 1_u32;
    while out.len() < len {
        out.extend(payload(seed));
        seed += 1;
    }
    out.truncate(len);
    out
}

/// 在 `dest` 内预占 `count` 个名字：原名 `name`、`name (1)` … `name (count-1)`。
fn occupy(dest: &Path, name: &str, count: u32) {
    for attempt in 0..count {
        fs::write(dest.join(avoided_file_name(name, attempt)), b"occupied").unwrap();
    }
}

#[test]
fn sha256_implementation_matches_standard_vectors() {
    for (input, expected) in [
        (
            &b""[..],
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            &b"abc"[..],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        ),
        (
            &b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"[..],
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ] {
        assert_eq!(sha256_hex(input), expected);
    }
    let million_a = vec![b'a'; 1_000_000];
    assert_eq!(
        sha256_hex(&million_a),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn avoidance_naming_preserves_extension_and_handles_dotfiles() {
    let cases = [
        ("report.pdf", 0, "report.pdf"),
        ("report.pdf", 1, "report (1).pdf"),
        ("report.pdf", 64, "report (64).pdf"),
        ("archive.tar.gz", 1, "archive (1).tar.gz"),
        ("archive.TAR.GZ", 2, "archive (2).TAR.GZ"),
        ("data.tar.bz2", 1, "data (1).tar.bz2"),
        ("backup.tar.zst", 3, "backup (3).tar.zst"),
        ("photo.jpeg", 1, "photo (1).jpeg"),
        // 只在最后一个扩展名前插入序号。
        ("v1.2.final.txt", 1, "v1.2.final (1).txt"),
        (".gitignore", 1, ".gitignore (1)"),
        (".hidden.gz", 1, ".hidden (1).gz"),
        ("README", 0, "README"),
        ("README", 7, "README (7)"),
        ("trailing.", 1, "trailing. (1)"),
    ];
    for (input, attempt, expected) in cases {
        assert_eq!(
            avoided_file_name(input, attempt),
            expected,
            "file: {input} #{attempt}"
        );
    }
    assert_eq!(avoided_dir_name("my.dir", 0), "my.dir");
    assert_eq!(avoided_dir_name("my.dir", 1), "my.dir (1)");
    assert_eq!(avoided_dir_name("photos", 12), "photos (12)");
}

#[test]
fn publish_once_reports_collision_without_overwrite_and_records_trace() {
    let root = TempDir::new();
    let staging = root.path().join("staging");
    let dest = root.path().join("dest");
    fs::create_dir(&staging).unwrap();
    fs::create_dir(&dest).unwrap();
    let part = write_part(&staging, "report.pdf", b"new content");
    fs::write(dest.join("report.pdf"), b"existing").unwrap();

    let mut trace = Trace::default();
    let outcome = publish_once(&part, &dest.join("report.pdf"), &mut trace);
    assert!(matches!(outcome, Err(PublishError::Collision)));
    assert_eq!(outcome.unwrap_err().code(), "Collision");
    assert_bytes(&dest.join("report.pdf"), b"existing");
    assert_eq!(trace.attempts.len(), 1);
    assert!(!trace.attempts[0].primitive.is_empty());
    assert!(trace.attempts[0].os_error.is_some());
    assert_eq!(trace.attempts[0].candidate, dest.join("report.pdf"));
    assert!(!trace.used_hard_link_fallback);
    assert!(part.exists());

    // 发布到空闲名：成功，暂存源消失，内容完整。
    let mut trace = Trace::default();
    publish_once(&part, &dest.join("fresh.pdf"), &mut trace).unwrap();
    assert_bytes(&dest.join("fresh.pdf"), b"new content");
    assert!(!part.exists());
    assert_eq!(trace.attempts.len(), 1);
    assert_eq!(trace.attempts[0].os_error, None);
    assert_eq!(list_sorted(&dest), vec!["fresh.pdf", "report.pdf"]);
}

#[test]
fn publish_once_rejects_identical_source_and_destination() {
    let root = TempDir::new();
    let path = write_part(root.path(), "report.pdf", b"content");
    let mut trace = Trace::default();
    let outcome = publish_once(&path, &path, &mut trace);
    match outcome {
        Err(PublishError::Io(err)) => assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput),
        other => panic!("expected Io(InvalidInput), got {other:?}"),
    }
    assert!(path.exists());
    assert!(trace.attempts.is_empty());
}

/// 目录源（信任库修复把占位目录整体隔离）：无文件数据可刷，Windows 不得因无法以写权限
/// 打开目录而把这条修复路径判成不可恢复。
#[test]
fn publish_once_moves_a_directory_source_without_flushing_it() {
    let root = TempDir::new();
    let source = root.path().join("trust_pins.json");
    fs::create_dir_all(source.join("keep")).unwrap();
    fs::write(source.join("keep/note.txt"), b"user data").unwrap();
    let destination = root.path().join("trust_pins.json.corrupt.1.0");

    let mut trace = Trace::default();
    publish_once(&source, &destination, &mut trace).unwrap();

    assert!(!source.exists());
    assert!(destination.join("keep/note.txt").is_file());
    assert_bytes(&destination.join("keep/note.txt"), b"user data");
    assert_eq!(trace.attempts.len(), 1);
    assert_eq!(trace.attempts[0].os_error, None);
}

#[test]
fn unsafe_desired_names_are_rejected_before_touching_the_filesystem() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let part = write_part(root.path(), "report.pdf", b"content");
    for name in [
        "",
        ".",
        "..",
        "../escape",
        "sub/report.pdf",
        "sub\\report.pdf",
        "nul\0byte",
    ] {
        let mut trace = Trace::default();
        match publish_with_avoidance(&part, &dest, name, &mut trace) {
            Err(PublishError::Io(err)) => assert_eq!(
                err.kind(),
                std::io::ErrorKind::InvalidInput,
                "name {name:?}"
            ),
            other => panic!("name {name:?}: expected Io(InvalidInput), got {other:?}"),
        }
        assert!(
            trace.attempts.is_empty(),
            "name {name:?} must not reach the kernel"
        );
        assert_eq!(
            create_staging(&dest, name).err().map(|err| err.kind()),
            Some(std::io::ErrorKind::InvalidInput),
            "name {name:?}"
        );
        let journal = CompatJournal::open(root.path()).unwrap();
        match publish_compat_journaled(&journal, &part, &dest, name) {
            Err(PublishError::Io(err)) => assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput),
            other => panic!("compat name {name:?}: expected Io(InvalidInput), got {other:?}"),
        }
    }
    assert_eq!(list_sorted(&dest), Vec::<String>::new());
    assert!(part.exists());
}

#[test]
fn avoidance_cap_reports_collision_after_exactly_64_avoid_attempts() {
    let root = TempDir::new();
    let staging = root.path().join("staging");
    fs::create_dir(&staging).unwrap();
    // 扩展名与无扩展名两种。
    for name in ["report.pdf", "README"] {
        let dest = root.path().join(format!("full-{name}"));
        fs::create_dir(&dest).unwrap();
        // 预置 name、name (1) … name (64)：原名加 64 次避让全部撞上。
        occupy(&dest, name, MAX_NAME_AVOID_ATTEMPTS + 1);
        let before = list_sorted(&dest);
        let part = write_part(&staging, name, b"content");

        let mut trace = Trace::default();
        let outcome = publish_with_avoidance(&part, &dest, name, &mut trace);
        assert!(
            matches!(outcome, Err(PublishError::Collision)),
            "{name}: {outcome:?}"
        );
        // 第 0 次原名 + 恰 64 次避让 = 65 次，全部以「已存在」告终。
        let attempts = usize::try_from(MAX_NAME_AVOID_ATTEMPTS).unwrap() + 1;
        assert_eq!(trace.attempts.len(), attempts, "{name}");
        assert!(
            trace
                .attempts
                .iter()
                .all(|attempt| attempt.os_error.is_some()),
            "{name}"
        );
        assert_eq!(
            trace.attempts.last().unwrap().candidate,
            dest.join(avoided_file_name(name, MAX_NAME_AVOID_ATTEMPTS))
        );
        // 源与目录均未被改动。
        assert!(part.exists());
        assert_eq!(list_sorted(&dest), before);
        assert!(
            before
                .iter()
                .all(|entry| read(&dest.join(entry)).as_slice() == b"occupied".as_slice()),
            "{name}: occupied files must be untouched"
        );
        fs::remove_file(part).unwrap();
    }
}

#[test]
fn the_64th_avoid_attempt_is_still_allowed() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    // 预置 name … name (63)：第 64 次避让 name (64) 仍空闲，必须成功。
    occupy(&dest, "report.pdf", MAX_NAME_AVOID_ATTEMPTS);
    let part = write_part(root.path(), "report.pdf", b"content");
    let mut trace = Trace::default();
    let published = publish_with_avoidance(&part, &dest, "report.pdf", &mut trace).unwrap();
    assert_eq!(published, dest.join("report (64).pdf"));
    assert_bytes(&published, b"content");
    assert!(!part.exists());
    assert_eq!(
        trace.attempts.len(),
        usize::try_from(MAX_NAME_AVOID_ATTEMPTS).unwrap() + 1
    );
}

#[test]
fn create_staging_is_exclusive_random_and_in_the_destination_directory() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    let mut names = Vec::new();
    for index in 1..=4_u32 {
        let (path, mut file) = create_staging(&dest, "report.pdf").unwrap();
        assert_eq!(path.parent(), Some(dest.as_path()));
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let suffix = name
            .strip_prefix("report.pdf.part.")
            .unwrap_or_else(|| panic!("unexpected staging name {name}"));
        assert_eq!(suffix.len(), 32, "{name}");
        assert!(
            suffix
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()),
            "{name}"
        );
        assert!(!names.contains(&name), "staging name repeated: {name}");
        names.push(name);
        file.write_all(&payload(index)).unwrap();
    }
    assert!(names.iter().all(|name| dest.join(name).exists()));
    // 已存在的暂存文件绝不被复用或截断。
    let (_, mut file) = create_staging(&dest, "report.pdf").unwrap();
    file.write_all(b"later").unwrap();
    for (index, name) in names.iter().enumerate() {
        assert_eq!(
            read(&dest.join(name)),
            payload(u32::try_from(index).unwrap() + 1)
        );
    }
    assert_eq!(list_sorted(&dest).len(), 5);
}

#[test]
fn probe_reports_supported_and_leaves_no_temporary_files() {
    let root = TempDir::new();
    let nested = root.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("existing.txt"), b"keep").unwrap();
    assert_eq!(probe_no_overwrite_support(&nested), Support::Supported);
    assert_eq!(list_sorted(&nested), vec!["existing.txt"]);
    assert_bytes(&nested.join("existing.txt"), b"keep");
    // 多次探测同样无残留。
    for _ in 0..8 {
        assert_eq!(probe_no_overwrite_support(&nested), Support::Supported);
    }
    assert_eq!(list_sorted(&nested), vec!["existing.txt"]);
}

#[test]
fn compat_publish_copies_completely_and_removes_the_part() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    // 跨多个 1 MiB 块且带非整块尾部。
    let bytes = large_bytes(2 * COMPAT_COPY_CHUNK_BYTES + 12_345);
    let part = write_part(&dest, "report.pdf", &bytes);
    let journal = CompatJournal::open(root.path()).unwrap();
    let published = publish_compat_journaled(&journal, &part, &dest, "report.pdf").unwrap();
    assert_eq!(published, dest.join("report.pdf"));
    assert_bytes(&published, &bytes);
    assert!(!part.exists());
    assert_eq!(list_sorted(&dest), vec!["report.pdf"]);
}

#[test]
fn compat_publish_avoids_existing_names_and_keeps_them_untouched() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("report.pdf"), b"original").unwrap();
    let part = write_part(&dest, "report.pdf", b"new");
    let journal = CompatJournal::open(root.path()).unwrap();
    let published = publish_compat_journaled(&journal, &part, &dest, "report.pdf").unwrap();
    assert_eq!(published, dest.join("report (1).pdf"));
    assert_bytes(&published, b"new");
    assert_bytes(&dest.join("report.pdf"), b"original");
    assert!(!part.exists());
    assert_eq!(list_sorted(&dest), vec!["report (1).pdf", "report.pdf"]);
}

#[test]
fn compat_publish_reports_collision_at_the_cap_and_keeps_the_part() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    occupy(&dest, "report.pdf", MAX_NAME_AVOID_ATTEMPTS + 1);
    let part = write_part(&dest, "report.pdf", b"new");
    let journal = CompatJournal::open(root.path()).unwrap();
    let outcome = publish_compat_journaled(&journal, &part, &dest, "report.pdf");
    assert!(matches!(outcome, Err(PublishError::Collision)));
    assert!(part.exists());
    assert_eq!(
        list_sorted(&dest).len(),
        usize::try_from(MAX_NAME_AVOID_ATTEMPTS).unwrap() + 2
    );
}

#[test]
fn compat_publish_runtime_error_removes_half_product_and_keeps_the_part() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    // 源无法当作文件读取（这里是一个目录）：复制阶段必然出错。
    let source = dest.join("report.pdf.part.0123456789abcdef0123456789abcdef");
    fs::create_dir(&source).unwrap();
    let journal = CompatJournal::open(root.path()).unwrap();
    let outcome = publish_compat_journaled(&journal, &source, &dest, "report.pdf");
    match outcome {
        Err(PublishError::Io(_)) => {}
        other => panic!("expected Io, got {other:?}"),
    }
    assert!(source.exists(), "the .part must be kept for retry");
    assert_eq!(
        list_sorted(&dest),
        vec!["report.pdf.part.0123456789abcdef0123456789abcdef"]
    );
}

#[test]
fn journal_scan_reports_interrupted_copy_and_never_deletes_user_files() {
    let root = TempDir::new();
    let app = root.path().join("app");
    let dest = root.path().join("dest");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dest).unwrap();

    // 模拟「复制中途崩溃」：只落了意图、目标名下是半成品、.part 仍在。
    let part = write_part(
        &dest,
        "report.pdf",
        b"the complete content that never arrived",
    );
    let target = dest.join("report.pdf");
    fs::write(&target, b"half-writ").unwrap();
    let intent = CompatIntent {
        id: "ab12cd34ef56ab12cd34ef56ab12cd34".to_owned(),
        target: target.clone(),
        part: part.clone(),
        len: u64::try_from(read(&part).len()).unwrap(),
    };
    let journal = CompatJournal::open(&app).unwrap();
    assert!(app.join("compat-publish.journal").is_file());
    journal.record(&intent).unwrap();

    let interrupted = journal.scan_interrupted().unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].intent, intent);
    // 未被自动删除：目标名与 .part 都还在，内容原样。
    assert_bytes(&target, b"half-writ");
    assert!(part.exists());

    // 目标名不存在、或 .part 已不在：均不算中断。
    let gone_target = CompatIntent {
        id: "00000000000000000000000000000001".to_owned(),
        target: dest.join("absent.bin"),
        part: part.clone(),
        len: 1,
    };
    let gone_part = CompatIntent {
        id: "00000000000000000000000000000002".to_owned(),
        target: target.clone(),
        part: dest.join("removed.part"),
        len: 1,
    };
    journal.record(&gone_target).unwrap();
    journal.record(&gone_part).unwrap();
    let interrupted = journal.scan_interrupted().unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].intent, intent);

    // 清除记录只动日志，不动用户侧文件。
    journal.clear(&intent.id).unwrap();
    assert!(journal.scan_interrupted().unwrap().is_empty());
    assert_bytes(&target, b"half-writ");
    assert!(part.exists());
    assert_eq!(
        list_sorted(&dest),
        vec![
            "report.pdf",
            "report.pdf.part.0123456789abcdef0123456789abcdef"
        ]
    );
}

#[test]
fn journal_reader_skips_empty_and_torn_lines_and_clear_keeps_other_lines() {
    let root = TempDir::new();
    let journal = CompatJournal::open(root.path()).unwrap();
    let intent = CompatIntent {
        id: "ffeeddccbbaa99887766554433221100".to_owned(),
        target: root.path().join("target.bin"),
        part: root.path().join("target.part"),
        len: 42,
    };
    fs::write(&intent.target, b"x").unwrap();
    fs::write(&intent.part, b"y").unwrap();
    journal.record(&intent).unwrap();
    // 人为写入：空行、崩溃撕裂的半行、带未知字段的行。
    let mut file = OpenOptions::new().append(true).open(&journal.path).unwrap();
    file.write_all(b"\n{\"id\":\"torn\", \"tar\n{\"id\":\"x\",\"target\":\"a\",\"part\":\"b\",\"len\":1,\"extra\":true}\n")
        .unwrap();
    drop(file);

    let interrupted = journal.scan_interrupted().unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].intent, intent);

    journal.clear(&intent.id).unwrap();
    let text = fs::read_to_string(&journal.path).unwrap();
    assert!(
        text.contains("torn"),
        "clear must only drop the named record"
    );
    assert!(
        text.contains("extra"),
        "clear must only drop the named record"
    );
    assert!(journal.scan_interrupted().unwrap().is_empty());
    // 清除不存在的 ID、或日志不存在：无事可做。
    journal.clear("does-not-exist").unwrap();
    let absent = CompatJournal {
        path: root.path().join("absent").join("compat-publish.journal"),
    };
    absent.clear("nope").unwrap();
    assert!(absent.scan_interrupted().unwrap().is_empty());
    // 文件名被篡改的句柄会被拒绝，防止与 replace_owned_state_file 脱节。
    let tampered = CompatJournal {
        path: root.path().join("tampered.journal"),
    };
    assert!(matches!(tampered.clear("nope"), Err(PublishError::Io(_))));
}

#[test]
fn journaled_compat_publish_records_then_clears_its_intent() {
    let root = TempDir::new();
    let app = root.path().join("app");
    let dest = root.path().join("dest");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dest).unwrap();
    let journal = CompatJournal::open(&app).unwrap();
    let bytes = large_bytes(COMPAT_COPY_CHUNK_BYTES + 7);
    let part = write_part(&dest, "report.pdf", &bytes);

    let published = publish_compat_journaled(&journal, &part, &dest, "report.pdf").unwrap();
    assert_eq!(published, dest.join("report.pdf"));
    assert_bytes(&published, &bytes);
    assert!(!part.exists());
    assert!(journal.scan_interrupted().unwrap().is_empty());
    assert!(
        !fs::read_to_string(&journal.path)
            .unwrap()
            .contains("\"target\"")
    );
    assert_eq!(list_sorted(&dest), vec!["report.pdf"]);
}

#[test]
fn journaled_compat_publish_avoids_without_leaving_intents() {
    let root = TempDir::new();
    let app = root.path().join("app");
    let dest = root.path().join("dest");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dest).unwrap();
    fs::write(dest.join("report.pdf"), b"original").unwrap();
    let journal = CompatJournal::open(&app).unwrap();
    let part = write_part(&dest, "report.pdf", b"new");
    let published = publish_compat_journaled(&journal, &part, &dest, "report.pdf").unwrap();
    assert_eq!(published, dest.join("report (1).pdf"));
    assert_bytes(&dest.join("report.pdf"), b"original");
    assert!(journal.scan_interrupted().unwrap().is_empty());
}

#[test]
fn journaled_compat_publish_aborts_before_any_side_effect_when_record_fails() {
    let root = TempDir::new();
    let dest = root.path().join("dest");
    fs::create_dir(&dest).unwrap();
    // 让「记意图」失败：日志路径是一个目录，无法追加写入。
    let journal_path = root.path().join("journal-is-a-directory");
    fs::create_dir(&journal_path).unwrap();
    let journal = CompatJournal { path: journal_path };
    let part = write_part(&dest, "report.pdf", b"new");

    let outcome = publish_compat_journaled(&journal, &part, &dest, "report.pdf");
    assert!(matches!(outcome, Err(PublishError::Io(_))), "{outcome:?}");
    // 目标名未被创建，.part 原样保留。
    assert_eq!(
        list_sorted(&dest),
        vec!["report.pdf.part.0123456789abcdef0123456789abcdef"]
    );
    assert!(part.exists());
}

#[test]
fn journaled_compat_publish_runtime_error_clears_its_intent_and_keeps_the_part() {
    let root = TempDir::new();
    let app = root.path().join("app");
    let dest = root.path().join("dest");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dest).unwrap();
    let journal = CompatJournal::open(&app).unwrap();
    let source = dest.join("report.pdf.part.0123456789abcdef0123456789abcdef");
    fs::create_dir(&source).unwrap();

    let outcome = publish_compat_journaled(&journal, &source, &dest, "report.pdf");
    assert!(matches!(outcome, Err(PublishError::Io(_))), "{outcome:?}");
    assert!(source.exists());
    assert!(journal.scan_interrupted().unwrap().is_empty());
    assert_eq!(
        list_sorted(&dest),
        vec!["report.pdf.part.0123456789abcdef0123456789abcdef"]
    );
}

#[cfg(unix)]
#[test]
fn journal_is_created_owner_only_and_a_loosened_journal_is_tightened() {
    fn mode(path: &Path) -> u32 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::metadata(path).unwrap().permissions().mode() & 0o777
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            0
        }
    }
    let root = TempDir::new();
    let app = root.path().join("app");
    fs::create_dir(&app).unwrap();
    let path = app.join("compat-publish.journal");
    // 新建即 0600：日志含用户接收目录内的路径，不随进程 umask 放宽
    CompatJournal::open(&app).unwrap();
    assert_eq!(mode(&path), 0o600);
    // 此前以宽权限创建的旧日志：打开即收紧，内容不变
    let mut loose = fs::metadata(&path).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        loose.set_mode(0o666);
    }
    fs::set_permissions(&path, loose).unwrap();
    fs::write(&path, b"kept\n").unwrap();
    CompatJournal::open(&app).unwrap();
    assert_eq!(mode(&path), 0o600);
    assert_eq!(read(&path), b"kept\n");
}

#[test]
fn oversized_journal_is_rejected_and_never_rewritten() {
    let root = TempDir::new();
    let journal = CompatJournal::open(root.path()).unwrap();
    let mut file = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&journal.path)
        .unwrap();
    let block = [b'{'; 8192];
    for _ in 0..1024 {
        file.write_all(&block).unwrap();
    }
    drop(file);
    // 8 MiB，远超 1 MiB 上限：扫描与清除都报错，文件字节原样
    let Err(PublishError::Io(error)) = journal.scan_interrupted() else {
        panic!("expected the oversized journal to be rejected")
    };
    assert!(
        error.to_string().contains("exceeds the size limit"),
        "{error}"
    );
    let extra_intent = CompatIntent {
        id: "ff00ff00ff00ff00ff00ff00ff00ff00".to_owned(),
        target: root.path().join("x.bin"),
        part: root.path().join("x.bin.part"),
        len: 1,
    };
    let Err(PublishError::Io(record_err)) = journal.record(&extra_intent) else {
        panic!("expected record() on oversized journal to be rejected")
    };
    assert!(
        record_err.to_string().contains("exceeds the size limit"),
        "{record_err}"
    );
    assert!(matches!(journal.clear("any"), Err(PublishError::Io(_))));
    assert_eq!(fs::metadata(&journal.path).unwrap().len(), 8 * 1024 * 1024);
}
