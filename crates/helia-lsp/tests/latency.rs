//! T15 latency: diagnostics arrive within 100 ms of `didChange` on
//! `fixtures/synthetic-700` (asserted in release builds:
//! `cargo test --release -p helia-lsp --test latency -- --nocapture`).

use crate::common;

use std::time::{Duration, Instant};

use common::*;

#[test]
fn diagnostics_within_100ms_of_did_change() {
    helia_testing::pin_time();
    let src = helia_testing::fixture_dir("synthetic-700").join("project");
    if !src.join("helia.toml").exists() {
        eprintln!("fixtures/synthetic-700/project missing: run `node fixtures/synthetic-700/generate.mjs`");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = camino::Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    helia_testing::copy_dir(&src, &root);
    let mut entries: Vec<_> = std::fs::read_dir(root.join("entries"))
        .unwrap()
        .flatten()
        .map(|e| camino::Utf8PathBuf::from_path_buf(e.path()).unwrap())
        .filter(|p| p.extension() == Some("hel"))
        .collect();
    entries.sort();
    assert!(entries.len() >= 700);
    let path = entries[entries.len() / 2].clone();
    let text = std::fs::read_to_string(&path).unwrap();

    let t0 = Instant::now();
    let mut c = Client::start(&root);
    let u = c.open(&path, &text);
    c.diagnostics(&u, Some(1));
    eprintln!("open + first diagnostics (cold, 700 entries): {:?}", t0.elapsed());

    let mut times = Vec::new();
    for v in 2..=21 {
        let edited = if v % 2 == 0 {
            format!("{text}\nEdit {v}: see @missing-{v}.\n")
        } else {
            format!("{text}\nEdit {v}, plain prose.\n")
        };
        let t = Instant::now();
        c.change_full(&u, v, &edited);
        let d = c.diagnostics(&u, Some(v));
        times.push(t.elapsed());
        let dangling = d.iter().any(|d| d["code"] == "E-DANGLING-LINK");
        assert_eq!(dangling, v % 2 == 0, "version {v}: {d:?}");
    }
    times.sort();
    let median = times[times.len() / 2];
    let max = *times.last().unwrap();
    eprintln!("didChange -> publishDiagnostics on synthetic-700: median {median:?}, max {max:?}");
    if !cfg!(debug_assertions) {
        assert!(max < Duration::from_millis(100), "max latency {max:?} exceeds 100 ms (median {median:?})");
    }
    c.shutdown();
}
