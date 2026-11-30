//! `convert_forest` end to end on a small forest built from the fixtures.

use std::path::Path;

use camino::{Utf8Path, Utf8PathBuf};
use forester_convert::{ConvertOpts, convert_forest, detect_id_prefix, parity};

fn build_forest(root: &Utf8Path) {
    let cases = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    std::fs::create_dir_all(root.join("trees/public")).unwrap();
    std::fs::create_dir_all(root.join("assets/pdfs")).unwrap();
    std::fs::write(root.join("assets/headshot.jpeg"), b"jpeg").unwrap();
    std::fs::write(root.join("assets/pdfs/jacobs-1999.pdf"), b"pdf").unwrap();
    std::fs::write(
        root.join("forest.toml"),
        "[forest]\ntrees = [\"trees\"]\nassets = [\"assets\"]\nurl = \"https://example.net\"\n",
    )
    .unwrap();
    for e in std::fs::read_dir(&cases).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "tree") {
            let name = p.file_name().unwrap().to_str().unwrap();
            // Put a few trees under public/.
            let dir = if name.starts_with('f') { "trees/public" } else { "trees" };
            std::fs::copy(&p, root.join(dir).join(name)).unwrap();
        }
    }
    std::fs::write(root.join("trees/xyz-0001.tree"), "\\title{One}\\p{#{\\color{red} x}}").unwrap();
    std::fs::write(root.join("trees/xyz-0002.tree"), "\\title{Two}\\p{[One](xyz-0001)}").unwrap();
    std::fs::write(root.join("trees/broken.tree"), "\\title{Broken}\\p{unclosed").unwrap();
    std::fs::write(root.join("trees/#lock.tree#"), "").unwrap();
}

#[test]
fn converts_a_forest() {
    let tmp = tempfile::tempdir().unwrap();
    let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    let src = base.join("src");
    let dst = base.join("dst");
    build_forest(&src);
    let report = convert_forest(&src, &dst, &ConvertOpts::default()).unwrap();

    assert!(report.parse_errors.is_empty(), "{:?}", report.parse_errors);
    assert_eq!(report.tree_errors.len(), 1);
    assert_eq!(report.tree_errors[0].tree, "broken");
    assert_eq!(report.id_prefix, "xyz");
    assert!(report.macro_trees.contains(&"fixture-macros".to_string()));
    assert_eq!(report.assets_copied, 2);
    assert!(dst.join("assets/pdfs/jacobs-1999.pdf").exists());
    assert!(dst.join("entries/public/frontmatter.hel").exists());
    assert!(dst.join("entries/subtree-1.hel").exists());
    // The broken tree becomes a stub that still parses.
    let stub = std::fs::read_to_string(dst.join("entries/broken.hel")).unwrap();
    assert!(stub.contains("migrate-error") && forester_convert::typst_parse_errors(&stub).is_empty());
    // Public trees get public visibility.
    let fm = std::fs::read_to_string(dst.join("entries/public/figure.hel")).unwrap();
    assert!(fm.contains("visibility: \"public\""), "{fm}");
    // Converted entries use the `helia.*` namespace, never the deprecated `forest.*`.
    assert!(fm.contains("#helia.meta("), "{fm}");
    for e in walkdir_hel(&dst.join("entries")) {
        let s = std::fs::read_to_string(&e).unwrap();
        assert!(!s.contains("forest."), "{e}: {s}");
    }

    // helia.toml is a valid configuration, and the Forester forest.toml was
    // not copied.
    assert!(!dst.join("forest.toml").exists());
    let toml = std::fs::read_to_string(dst.join("helia.toml")).unwrap();
    assert!(toml.contains("[project]"), "{toml}");
    let cfg = helia_core::Config::parse(&toml, &dst).unwrap();
    assert_eq!(cfg.project.id_prefix, "xyz");
    assert_eq!(cfg.project.base_url.as_deref(), Some("https://example.net"));
    assert!(cfg.profiles.contains_key("public") && cfg.profiles.contains_key("private"));

    let md = std::fs::read_to_string(dst.join("migration-report.md")).unwrap();
    assert!(md.contains("# Forester migration report") && md.contains("xyz-0001"));

    // W-MIGRATE-MATH diagnostics point at the fallback call in the entry.
    let diags = report.diagnostics();
    let w: Vec<_> = diags.iter().filter(|d| d.code == forester_convert::W_MIGRATE_MATH).collect();
    assert_eq!(w.len(), report.flagged_math.len());
    let d = w.iter().find(|d| d.span.as_ref().is_some_and(|s| s.entry.as_str() == "xyz-0001")).unwrap();
    let span = d.span.as_ref().unwrap();
    let text = std::fs::read_to_string(dst.join("entries/xyz-0001.hel")).unwrap();
    assert_eq!(&text[span.range.clone()], "#katex(\"\\\\color {red} x\")");
    assert!(diags.iter().any(|d| d.code == helia_core::codes::E_SYNTAX));

    // Fact parity against the sources.
    let (converted, _) = parity::facts_from_helia_project(&dst.join("entries")).unwrap();
    assert!(converted.links.contains(&("xyz-0002".into(), "xyz-0001".into())));
    assert!(converted.transcludes.contains(&("subtree".into(), "subtree-named".into())));
    assert!(!converted.transcludes.iter().any(|(_, b)| b == "subtree-1"), "anonymous splits fold into the parent");
}

#[test]
fn id_prefix_detection() {
    assert_eq!(detect_id_prefix(["sss-0001", "sss-00A2", "home", "abc-0001"]), Some("sss".into()));
    assert_eq!(detect_id_prefix(["home", "index"]), None);
}

/// Every `.hel` file under `dir`, recursively.
fn walkdir_hel(dir: &Utf8Path) -> Vec<Utf8PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = Utf8PathBuf::from_path_buf(e.unwrap().path()).unwrap();
        if p.is_dir() {
            out.extend(walkdir_hel(&p));
        } else if p.extension() == Some("hel") {
            out.push(p);
        }
    }
    out
}
