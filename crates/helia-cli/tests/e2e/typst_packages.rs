//! Typst packages in `@base/typst` islands, end to end on a temp copy of
//! `fixtures/typst-packages` (fletcher commutative diagrams, a cetz drawing,
//! physica math): offline failure, `helia typst fetch`, `helia build`, a cached
//! rebuild and `helia pdf`. The registry part skips when the network is
//! unreachable or `HELIA_OFFLINE=1`.

use std::time::{Duration, Instant};

use super::*;

fn fixture() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::temp_fixture("typst-packages")
}

#[test]
fn missing_packages_fail_fast_with_the_fetch_hint() {
    let (_t, root) = fixture();
    let t0 = Instant::now();
    let o = helia(&root, &["build"]);
    let took = t0.elapsed();
    let err = stderr(&o);
    assert!(took < Duration::from_secs(30), "offline build must not hang ({took:?})");
    assert!(err.contains("E-PACKAGE"), "{err}");
    assert!(err.contains("@preview/fletcher:0.5.8") && err.contains("helia typst fetch"), "{err}");
    // The page is still written, with error placeholders for the islands.
    let page = std::fs::read_to_string(root.join("output/pkg-0001.html")).unwrap();
    assert!(page.contains("helia-island helia-error"), "island error placeholders");
    assert!(page.contains("A commutative square"), "rest of the page rendered");
}

#[test]
fn fetch_then_build_renders_package_diagrams() {
    if std::env::var("HELIA_OFFLINE").is_ok_and(|v| v == "1") {
        eprintln!("HELIA_OFFLINE=1: skipping");
        return;
    }
    let (_t, root) = fixture();
    let o = helia(&root, &["typst", "fetch"]);
    if !o.status.success() {
        eprintln!("cannot reach the typst registry, skipping:\n{}", stderr(&o));
        return;
    }
    let out = stdout(&o);
    for p in ["@preview/cetz:0.4.2", "@preview/fletcher:0.5.8", "@preview/physica:0.9.8"] {
        assert!(out.contains(p), "fetched {p}: {out}");
    }
    // fletcher's own cetz dependency came along.
    let cetz_versions = std::fs::read_dir(root.join(".store/typst-packages/preview/cetz")).unwrap().count();
    assert!(cetz_versions >= 2, "fletcher's cetz dependency fetched");

    let t0 = Instant::now();
    let o = helia(&root, &["build"]);
    let cold = t0.elapsed();
    code(&o, 0);
    let page = std::fs::read_to_string(root.join("output/pkg-0001.html")).unwrap();
    assert_eq!(page.matches("<svg class=\"helia-typst-svg\"").count(), 7, "seven package islands");
    assert_eq!(page.matches("class=\"helia-island helia-svg\"").count(), 7);
    assert!(!page.contains("helia-island helia-error"), "no island errors");
    assert!(page.contains("currentColor") && !page.contains("#000000"), "themed with currentColor");

    // A rebuild after touching the entry re-renders the page from cached
    // extern results.
    let entry = root.join("entries/pkg-0001.hel");
    let src = std::fs::read_to_string(&entry).unwrap();
    std::fs::write(&entry, src.replace("The square commutes", "This square commutes")).unwrap();
    let t1 = Instant::now();
    let o = helia(&root, &["build"]);
    let warm = t1.elapsed();
    code(&o, 0);
    let page = std::fs::read_to_string(root.join("output/pkg-0001.html")).unwrap();
    assert!(page.contains("This square commutes"));
    assert_eq!(page.matches("<svg class=\"helia-typst-svg\"").count(), 7);
    eprintln!("typst-packages fixture: cold build {cold:?}, rebuild {warm:?}");
    assert!(warm < cold, "cached rebuild ({warm:?}) faster than the cold build ({cold:?})");

    // PDF export typesets the islands with the same packages.
    let o = helia(&root, &["pdf", "pkg-0001", "--out", "pkg.pdf"]);
    code(&o, 0);
    let pdf = std::fs::read(root.join("pkg.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert!(pdf.len() > 20_000, "diagrams embedded ({} bytes)", pdf.len());
}
