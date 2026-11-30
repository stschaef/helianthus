//! Performance targets (docs/manual/overview.md, docs/manual/build.md) and
//! benchmark thresholds, measured black-box
//! on `fixtures/synthetic-700` (copied to a temp dir) through the in-process
//! `Project` API (fair: excludes process startup), the `helia` CLI and the
//! daemon. Release-only:
//!
//! ```sh
//! cargo test --release -p helia-conformance --test perf -- --include-ignored --nocapture
//! ```
//!
//! (In debug builds the tests are ignored; run them with `--include-ignored`
//! to see the numbers without meaningful thresholds.) The tests are
//! serialized so they do not disturb each other's timings. See also
//! `crates/helia-build/tests/perf.rs` and `crates/helia-daemon/tests/perf.rs`.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use helia_conformance::*;

static SERIAL: Mutex<()> = Mutex::new(());

const COLD_MS: f64 = 3000.0;
const PROSE_MS: f64 = 50.0;
const TAG_MS: f64 = 150.0;
const LIST_MS: f64 = 5.0;

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

#[track_caller]
fn check(name: &str, v: f64, limit: f64) {
    println!("{name}: {v:.1} ms (threshold {limit} ms)");
    if !cfg!(debug_assertions) {
        assert!(v < limit, "{name}: {v:.1} ms exceeds {limit} ms");
    }
}

/// `fixtures/synthetic-700/project` as a temp project (None when the fixture
/// has not been generated).
fn synthetic() -> Option<TempProject> {
    let src = workspace_root().join("fixtures/synthetic-700/project");
    if !src.join("entries").is_dir() {
        eprintln!("fixtures/synthetic-700 not generated (node fixtures/synthetic-700/generate.mjs); skipping");
        return None;
    }
    let mut tf = TestProject::new().config(&std::fs::read_to_string(src.join("helia.toml")).unwrap());
    fn walk(root: &Utf8Path, d: &Utf8Path, tf: &mut TestProject) {
        for e in d.read_dir_utf8().unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, p, tf);
            } else if p.file_name() != Some("helia.toml") {
                let rel = p.strip_prefix(root).unwrap().to_string();
                *tf = std::mem::take(tf).file(&rel, std::fs::read(p).unwrap());
            }
        }
    }
    walk(&src, &src, &mut tf);
    Some(tf.build())
}

/// A synthetic-700 project whose store is warm (extern results such as math
/// cached, as the "externs cached" condition of the targets requires), with no output
/// and no resident state.
fn warm_synthetic() -> Option<TempProject> {
    let t = synthetic()?;
    let mut f = t.open();
    let r = f.build(Some("public"));
    assert_eq!(r.errors, 0, "{:#?}", &r.diagnostics[..r.diagnostics.len().min(5)]);
    drop(f);
    std::fs::remove_dir_all(t.path("output")).unwrap();
    Some(t)
}

/// T13-01 / S1-02 / S10-T2: cold build of 700 entries, externs cached,
/// under 3 s (in-process: `Project::open` + `build`).
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only perf test")]
fn t13_01_cold_build_700_in_process() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = warm_synthetic() else { return };
    let t0 = Instant::now();
    let mut f = t.open();
    let r = f.build(Some("public"));
    let el = t0.elapsed();
    assert_eq!(r.errors, 0);
    assert!(r.pages >= 700, "{} pages", r.pages);
    println!("  phases: {:?}", r.timings);
    check("cold build, synthetic-700, externs cached (in-process)", ms(el), COLD_MS);
}

/// T13-01 / S1-02: the same through the CLI (`helia build`), including process
/// startup.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only perf test")]
fn t13_01_cold_build_700_cli() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = warm_synthetic() else { return };
    let _ = helia_bin();
    let t0 = Instant::now();
    let r = t.helia(&["build", "--profile", "public"]);
    let el = t0.elapsed();
    r.ok();
    check("cold build, synthetic-700, externs cached (helia build)", ms(el), COLD_MS);
}

/// T13-02 / S1-01 / S10-T1: one prose edit reaches written HTML in under
/// 50 ms (best of five).
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only perf test")]
fn t13_02_prose_edit_under_50ms() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = synthetic() else { return };
    let mut f = t.open();
    assert_eq!(f.build(Some("public")).errors, 0);
    let rel = "entries/syn-00A0.hel";
    let out = t.path("output/public/syn-00A0.html");
    let mut best = f64::MAX;
    for i in 0..5 {
        let s = t.read(rel);
        let marker = format!("Conformance sentence number {i}.");
        t.write(rel, format!("{s}\n{marker}\n"));
        let t0 = Instant::now();
        f.apply_changes(&[t.path(rel)]);
        let r = f.build(Some("public"));
        let el = t0.elapsed();
        assert_eq!(r.errors, 0);
        assert!(std::fs::read_to_string(&out).unwrap().contains(&marker), "HTML written");
        best = best.min(ms(el));
    }
    check("one prose edit to written HTML", best, PROSE_MS);
}

/// T13-03: one tag edit affecting (at least) three query pages in under
/// 150 ms.
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only perf test")]
fn t13_03_tag_edit_three_query_pages_under_150ms() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = synthetic() else { return };
    // The tag listed by the most query pages (`?X -: tag ?X "<tag>"`).
    let mut per_tag: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for rel in t.list("entries") {
        let s = t.read(&format!("entries/{rel}"));
        if let Some(i) = s.find("?X -: tag ?X \\\"") {
            let rest = &s[i + 15..];
            let tag = &rest[..rest.find('\\').unwrap()];
            per_tag.entry(tag.to_string()).or_default().push(rel.trim_end_matches(".hel").to_string());
        }
    }
    let (tag, pages) = per_tag.iter().max_by_key(|(_, v)| v.len()).map(|(k, v)| (k.clone(), v.clone())).unwrap();
    assert!(pages.len() >= 3, "fixture: {tag:?} is listed by {} query pages", pages.len());
    let mut f = t.open();
    assert_eq!(f.build(Some("public")).errors, 0);
    // An entry that does not have the tag yet gets it.
    let target = t
        .list("entries")
        .into_iter()
        .map(|rel| format!("entries/{rel}"))
        .find(|rel| t.read(rel).contains("tags: (") && !t.read(rel).contains(&format!("\"{tag}\"")))
        .expect("an entry without the tag");
    let s = t.read(&target);
    t.write(&target, s.replacen("tags: (", &format!("tags: (\"{tag}\", "), 1));
    let t0 = Instant::now();
    f.apply_changes(&[t.path(&target)]);
    let r = f.build(Some("public"));
    let el = t0.elapsed();
    assert_eq!(r.errors, 0);
    let rebuilt: Vec<String> = r.rebuilt.iter().map(|e| e.to_string()).collect();
    let hit = pages.iter().filter(|p| rebuilt.contains(p)).count();
    assert!(hit >= 3, "query pages rewritten: {hit} of {pages:?}; rebuilt {rebuilt:?}");
    let id = Utf8Path::new(&target).file_stem().unwrap().to_string();
    assert!(t.read(&format!("output/public/{}.html", pages[0])).contains(&format!("{id}.html")));
    check("one tag edit affecting three query pages", ms(el), TAG_MS);
}

/// T13-04: daemon `entries.list` on 700 entries in under 5 ms (median of
/// round trips over the socket).
#[test]
#[cfg_attr(debug_assertions, ignore = "release-only perf test")]
fn t13_04_daemon_entries_list_under_5ms() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let Some(t) = synthetic() else { return };
    let mut d = t.daemon(&["--no-watch"]);
    let n = d.call("entries.list", json!({})).unwrap().as_array().map(Vec::len).unwrap_or(0);
    assert!(n >= 700, "{n} entries");
    for _ in 0..5 {
        d.call("entries.list", json!({})).unwrap();
    }
    let mut times: Vec<Duration> = (0..51)
        .map(|_| {
            let t0 = Instant::now();
            d.call("entries.list", json!({})).unwrap();
            t0.elapsed()
        })
        .collect();
    times.sort();
    check("daemon entries.list on 700 entries (median)", ms(times[times.len() / 2]), LIST_MS);
}
