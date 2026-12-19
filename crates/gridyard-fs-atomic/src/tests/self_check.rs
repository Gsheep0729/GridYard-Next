// SPDX-License-Identifier: MIT OR Apache-2.0
//! 源码 grep 自证（与 CI 门禁同口径的文本检查；本文件自身用 `concat!` 拼接被检查的记号，
//! 以免自证代码自己命中门禁）。

use std::fs;
use std::path::{Path, PathBuf};

const GATE: &str = "#[cfg(any(test, feature = \"audit-guard\"))]";
/// 生产源码中禁止出现的记号（`AGENTS.md` §2.3 / §4.9；与 workspace 级 clippy 互为印证）。
const FORBIDDEN_IN_PRODUCTION: [&str; 9] = [
    ".unwrap()",
    ".expect(",
    "panic!(",
    "todo!(",
    "unimplemented!(",
    "dbg!(",
    "println!(",
    "eprintln!(",
    "process::exit(",
];

fn source_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

/// 全部源文件（含测试模块）。
fn all_sources() -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect(&source_dir(), &mut out);
    assert!(!out.is_empty());
    out
}

/// 生产源文件：`src/` 下除 `tests.rs` 与 `tests/` 目录之外的全部 `.rs`。
fn production_sources() -> Vec<PathBuf> {
    fn is_test_source(path: &Path) -> bool {
        path.file_name().is_some_and(|name| name == "tests.rs")
            || path
                .components()
                .any(|component| component.as_os_str() == "tests")
    }
    all_sources()
        .into_iter()
        .filter(|path| !is_test_source(path))
        .collect()
}

fn lines_of(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn overwrite_rename_appears_only_inside_replace_owned_state_file() {
    let token = concat!("fs", "::", "rename");
    let mut hits: Vec<(PathBuf, usize, String)> = Vec::new();
    for path in all_sources() {
        for (index, line) in lines_of(&path).iter().enumerate() {
            if line.contains(token) {
                hits.push((path.clone(), index, line.trim().to_owned()));
            }
        }
    }
    assert_eq!(
        hits.len(),
        1,
        "exactly one overwrite-rename call site is allowed in the whole crate: {hits:#?}"
    );
    let (path, index, _) = &hits[0];
    assert!(
        path.ends_with("src/lib.rs"),
        "the single overwrite-rename must live in lib.rs: {}",
        path.display()
    );
    let lines = lines_of(path);
    let start = lines
        .iter()
        .position(|line| line.contains("pub fn replace_owned_state_file("))
        .expect("replace_owned_state_file not found");
    let end = lines[start..]
        .iter()
        .position(|line| line == "}")
        .map(|offset| start + offset)
        .expect("closing brace of replace_owned_state_file not found");
    assert!(
        index > &start && index < &end,
        "overwrite-rename at line {} must sit inside replace_owned_state_file (lines {}..={})",
        index + 1,
        start + 1,
        end + 1
    );
}

#[test]
fn no_raw_extern_declarations_anywhere() {
    let extern_c = concat!("extern", ' ', '"', "C", '"');
    let extern_system = concat!("extern", ' ', '"', "system", '"');
    for path in all_sources() {
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains(extern_c),
            "raw {} declaration in {}",
            extern_c,
            path.display()
        );
        assert!(
            !text.contains(extern_system),
            "raw {} declaration in {}",
            extern_system,
            path.display()
        );
    }
}

#[test]
fn fault_injection_hooks_exist_only_behind_the_cfg_gate() {
    for path in production_sources() {
        if path.ends_with("fault_injection.rs") {
            continue;
        }
        let lines = lines_of(&path);
        for (index, line) in lines.iter().enumerate() {
            if !line.contains("fault_injection") {
                continue;
            }
            let gated = |back: usize| {
                index
                    .checked_sub(back)
                    .is_some_and(|at| lines[at].trim() == GATE)
            };
            let is_gated_declaration = line.trim() == "pub mod fault_injection;" && gated(1);
            let is_gated_call_site =
                line.contains("crate::fault_injection::") && (1..=3).any(gated);
            assert!(
                is_gated_declaration || is_gated_call_site,
                "ungated fault-injection reference at {}:{}: {line}",
                path.display(),
                index + 1
            );
        }
    }
}

#[test]
fn production_sources_contain_no_forbidden_tokens() {
    for path in production_sources() {
        for (index, line) in lines_of(&path).iter().enumerate() {
            for token in FORBIDDEN_IN_PRODUCTION {
                assert!(
                    !line.contains(token),
                    "forbidden `{token}` in production source {}:{}",
                    path.display(),
                    index + 1
                );
            }
        }
    }
}

#[test]
fn every_unsafe_block_or_impl_carries_a_safety_comment() {
    for path in production_sources() {
        let lines = lines_of(&path);
        for (index, line) in lines.iter().enumerate() {
            let is_unsafe = line.contains("unsafe {") || line.contains("unsafe impl ");
            if !is_unsafe {
                continue;
            }
            // 向上扫过连续的 `//` 注释行，必须能找到 SAFETY 说明。
            let mut cursor = index;
            let mut documented = false;
            while cursor > 0 {
                let previous = lines[cursor - 1].trim_start();
                if !previous.starts_with("//") {
                    break;
                }
                if previous.contains("SAFETY:") {
                    documented = true;
                    break;
                }
                cursor -= 1;
            }
            assert!(
                documented,
                "unsafe without // SAFETY: comment at {}:{}",
                path.display(),
                index + 1
            );
        }
    }
}
