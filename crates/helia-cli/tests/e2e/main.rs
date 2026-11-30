//! End-to-end tests of every `helia` command on temp copies of
//! `fixtures/minimal`, asserting exit codes, stdout shape and filesystem
//! effects.

mod actions;
mod build;
mod crypt;
mod daemon;
mod edit;
mod export;
mod external;
mod misc;
mod preview;
mod search;
mod serve;
mod structure;
mod tasks;
mod typst_packages;
mod widgets_data;

use std::process::{Command, Output, Stdio};

use camino::{Utf8Path, Utf8PathBuf};

pub fn helia_bin() -> &'static str {
    env!("CARGO_BIN_EXE_helia")
}

/// PATH with the fake-extern binary first (the minimal fixture's extern
/// runs `fake-extern`).
pub fn path_env() -> String {
    let fake = helia_testing::fake_extern_path();
    format!("{}:{}", fake.parent().unwrap(), std::env::var("PATH").unwrap_or_default())
}

pub fn cmd(root: &Utf8Path, args: &[&str]) -> Command {
    helia_testing::pin_time();
    let mut c = Command::new(helia_bin());
    c.args(args)
        .current_dir(root)
        .env("PATH", path_env())
        .env("HELIA_TODAY", "2026-09-24")
        .env("HELIA_NOW", "2026-09-24T12:00:00")
        .stdin(Stdio::null());
    c
}

pub fn helia(root: &Utf8Path, args: &[&str]) -> Output {
    cmd(root, args).output().expect("run helia")
}

pub fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

#[track_caller]
pub fn code(o: &Output, expected: i32) {
    assert_eq!(o.status.code(), Some(expected), "stdout:\n{}\nstderr:\n{}", stdout(o), stderr(o));
}

pub fn minimal() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::temp_fixture("minimal")
}

/// IDs of the fixture's entry files (sorted).
pub fn entry_ids(root: &Utf8Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(root.join("entries"))
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".hel")).map(str::to_string))
        .collect();
    v.sort();
    v
}

/// Entry sources by ID.
pub fn sources(root: &Utf8Path) -> Vec<(String, String)> {
    entry_ids(root)
        .into_iter()
        .map(|id| {
            let s = std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap();
            (id, s)
        })
        .collect()
}

/// Bibliography keys of `refs/*.bib`.
pub fn bib_keys(root: &Utf8Path) -> Vec<String> {
    let mut keys = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root.join("refs")) {
        for e in rd.flatten() {
            let s = std::fs::read_to_string(e.path()).unwrap_or_default();
            for part in s.split('@').skip(1) {
                if let Some((_, rest)) = part.split_once('{')
                    && let Some((key, _)) = rest.split_once(',')
                {
                    keys.push(key.trim().to_string());
                }
            }
        }
    }
    keys
}

/// Pages a private build writes: every entry plus every bibliography item.
pub fn page_count(root: &Utf8Path) -> usize {
    entry_ids(root).len() + bib_keys(root).len()
}

/// The next ID `helia new` allocates.
pub fn next_id(root: &Utf8Path) -> String {
    let ids = entry_ids(root);
    helia_build::edit::next_id("min", ids.iter().map(String::as_str))
}

/// 1-based line and column of the first occurrence of `needle`.
pub fn line_col(src: &str, needle: &str) -> Option<(usize, usize)> {
    let pos = src.find(needle)?;
    let before = &src[..pos];
    let line = before.matches('\n').count() + 1;
    let col = pos - before.rfind('\n').map(|i| i + 1).unwrap_or(0) + 1;
    Some((line, col))
}
