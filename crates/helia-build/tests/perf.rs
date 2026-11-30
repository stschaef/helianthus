//! Performance thresholds on `fixtures/synthetic-700` (regenerate
//! with `node fixtures/synthetic-700/generate.mjs`). Thresholds are asserted
//! in release builds (`cargo test --release -p helia-build --test perf --
//! --nocapture`); debug builds only print the numbers.

use std::time::Instant;

use helia_build::Project;

const COLD_MS: f64 = 3000.0;
const PROSE_MS: f64 = 50.0;
const TAG_MS: f64 = 150.0;

fn check(name: &str, ms: f64, limit: f64) {
    println!("{name}: {ms:.1} ms (threshold {limit} ms)");
    if !cfg!(debug_assertions) {
        assert!(ms < limit, "{name}: {ms:.1} ms exceeds {limit} ms");
    }
}

#[test]
fn synthetic_700_thresholds() {
    helia_testing::pin_time();
    let src = helia_testing::fixture_dir("synthetic-700/project");
    if !src.join("entries").is_dir() {
        eprintln!("synthetic-700 not generated; skipping");
        return;
    }
    let (_tmp, root) = helia_testing::temp_fixture("synthetic-700/project");
    // Warm the store (math is an in-process extern cached in the store).
    {
        let mut f = Project::open(&root).unwrap();
        let t = Instant::now();
        let r = f.build(Some("public"));
        println!(
            "first build (cold store): {:.1} ms, {} pages, {} errors",
            t.elapsed().as_secs_f64() * 1e3,
            r.pages,
            r.errors
        );
        assert_eq!(r.errors, 0, "{:#?}", &r.diagnostics[..r.diagnostics.len().min(5)]);
    }
    std::fs::remove_dir_all(root.join("output")).unwrap();
    // Cold build: new process state, warm store.
    let t = Instant::now();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let cold = t.elapsed().as_secs_f64() * 1e3;
    println!("  phases: {:?}", r.timings);
    check("cold build, synthetic-700, externs cached", cold, COLD_MS);
    assert_eq!(r.pages, 701);

    // One prose edit.
    let p = root.join("entries/syn-00A0.hel");
    let mut best = f64::MAX;
    for i in 0..5 {
        let s = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, format!("{s}\nAn extra sentence number {i}.\n")).unwrap();
        let t = Instant::now();
        f.apply_changes(&[&p]);
        let r = f.build(Some("public"));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        assert!(r.rebuilt.iter().any(|e| e.as_str() == "syn-00A0"));
        best = best.min(ms);
        if i == 0 {
            println!("  prose phases: {:?}", r.timings);
        }
    }
    check("one prose edit to written HTML", best, PROSE_MS);

    // One tag edit affecting (at least) three query pages: add a tag that
    // three query pages list.
    let mut per_tag: std::collections::BTreeMap<String, usize> = Default::default();
    for e in root.join("entries").read_dir_utf8().unwrap().flatten() {
        let s = std::fs::read_to_string(e.path()).unwrap();
        if let Some(i) = s.find("?X -: tag ?X \\\"") {
            let rest = &s[i + 15..];
            let tag = &rest[..rest.find('\\').unwrap()];
            *per_tag.entry(tag.to_string()).or_default() += 1;
        }
    }
    let (tag, n) = per_tag.iter().max_by_key(|(_, n)| **n).map(|(t, n)| (t.clone(), *n)).unwrap();
    println!("  tag {tag:?} is listed by {n} query pages");
    let p = root.join("entries/syn-00B0.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    let edited = s.replacen("tags: (", &format!("tags: (\"{tag}\", "), 1);
    assert_ne!(s, edited);
    std::fs::write(&p, edited).unwrap();
    let t = Instant::now();
    f.apply_changes(&[&p]);
    let r = f.build(Some("public"));
    let ms = t.elapsed().as_secs_f64() * 1e3;
    println!("  tag phases: {:?}; {} pages rewritten", r.timings, r.rebuilt.len());
    check("one tag edit affecting three query pages", ms, TAG_MS);
}
