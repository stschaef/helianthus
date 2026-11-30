//! Acceptance test on the author's real forest (`~/forest`, or `HELIA_REAL_FOREST`).
//! Skips when the forest is absent.
//!
//! - Every emitted file parses with typst-syntax with zero errors.
//! - Link, transclude and tag facts of the converted forest equal Forester's:
//!   against Forester's build output (`fixtures/forest-real/_forester`, or
//!   `HELIA_FORESTER_OUTPUT`) when it is at least as new as the sources, and
//!   always against the facts of the `.tree` sources.

use std::path::PathBuf;
use std::time::SystemTime;

use camino::Utf8PathBuf;
use forester_convert::{ConvertOpts, convert_forest, parity};

fn forest() -> Option<Utf8PathBuf> {
    let p = std::env::var("HELIA_REAL_FOREST")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("forest"));
    if p.join("trees").is_dir() { Utf8PathBuf::from_path_buf(p).ok() } else { None }
}

fn newest_mtime(dir: &std::path::Path, ext: &str) -> SystemTime {
    let mut best = SystemTime::UNIX_EPOCH;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == ext)
                && let Ok(m) = e.metadata().and_then(|m| m.modified())
            {
                best = best.max(m);
            }
        }
    }
    best
}

fn print_diff(label: &str, d: &parity::FactDiff) {
    for (what, set) in [
        ("only-converted link", &d.only_converted.links),
        ("only-converted transclude", &d.only_converted.transcludes),
        ("only-converted tag", &d.only_converted.tags),
        ("only-forester link", &d.only_forester.links),
        ("only-forester transclude", &d.only_forester.transcludes),
        ("only-forester tag", &d.only_forester.tags),
    ] {
        for (a, b) in set {
            eprintln!("{label}: {what}: {a} -> {b}");
        }
    }
}

#[test]
fn real_forest_converts_with_zero_parse_errors_and_fact_parity() {
    let Some(src) = forest() else {
        eprintln!("no real forest; skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let dst = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
    let report = convert_forest(&src, &dst, &ConvertOpts { skip_assets: true, ..ConvertOpts::default() }).unwrap();
    assert!(report.parse_errors.is_empty(), "{:#?}", report.parse_errors);
    assert!(report.tree_errors.is_empty(), "{:#?}", report.tree_errors);
    assert!(report.converted > 0);
    assert!(dst.join("helia.toml").exists() && dst.join("migration-report.md").exists());
    eprintln!(
        "real forest: {} trees, {} entries, math {} translated / {} flagged",
        report.converted,
        report.entries_written,
        report.math_translated,
        report.flagged_math.len()
    );

    let (converted, _) = parity::facts_from_helia_project(&dst.join("entries")).unwrap();

    // Against the sources, through Forester's semantics as ported here.
    let cfg = forester_convert::read_forester_config(&src);
    let (trees, _) = forester_convert::scan_trees(&src, &cfg).unwrap();
    let sources = trees.iter().map(|t| (t.id.clone(), std::fs::read_to_string(src.join(&t.path)).unwrap())).collect();
    let ids = trees.iter().map(|t| t.id.clone()).collect();
    let from_sources = parity::facts_from_trees(&sources);
    let d = parity::compare(&converted.restrict(&ids), &from_sources.restrict(&ids));
    print_diff("sources", &d);
    assert!(d.is_empty(), "fact differences against the sources");

    // Against Forester's own output, when it is current.
    let out = std::env::var("HELIA_FORESTER_OUTPUT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/forest-real/_forester"));
    if !out.join("forest.json").exists() {
        eprintln!("no Forester output at {}; skipping XML parity", out.display());
        return;
    }
    if newest_mtime(&out, "xml") < newest_mtime(src.join("trees").as_std_path(), "tree") {
        eprintln!("Forester output at {} is older than the sources; skipping XML parity", out.display());
        return;
    }
    let (forester, xml_ids) = parity::facts_from_forester_output(&Utf8PathBuf::from_path_buf(out).unwrap()).unwrap();
    let d = parity::compare(&converted.restrict(&xml_ids), &forester.restrict(&xml_ids));
    print_diff("forester-xml", &d);
    assert!(d.is_empty(), "fact differences against Forester's output");
}
