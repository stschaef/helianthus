//! End to end: `helia build fixtures/demos` (the playground, STLC and LL(1)
//! pages and their slide decks) builds without errors or warnings, each page
//! loads only the widgets it uses, and the decks carry compiled scenes.

use camino::Utf8PathBuf;
use helia_build::{Project, ProjectOptions};

fn esbuild() -> Option<Utf8PathBuf> {
    if let Ok(p) = std::env::var("HELIA_ESBUILD") {
        return Some(p.into());
    }
    let nix = Utf8PathBuf::from("/nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild");
    if nix.exists() { Some(nix) } else { None }
}

/// The widget manifest of a page (`<script id="helia-widgets">`), or "".
fn manifest(html: &str) -> &str {
    match html.find("id=\"helia-widgets\">") {
        Some(i) => {
            let s = &html[i + 16..];
            &s[..s.find("</script>").unwrap()]
        }
        None => "",
    }
}

#[test]
fn demos_project_builds() {
    let (_tmp, root) = helia_testing::temp_fixture("demos");
    let mut project = Project::open_with(&root, ProjectOptions { esbuild: esbuild(), ..Default::default() }).unwrap();
    let r = project.build(None);
    let errors: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.diagnostic.is_error())
        .map(|d| format!("{:?}: {}", d.entry, d.diagnostic.message))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(r.warnings, 0, "{:#?}", r.diagnostics);

    let page = |id: &str| std::fs::read_to_string(root.join("output").join(format!("{id}.html"))).unwrap();
    for (id, widget) in [("playground", "base-playground"), ("stlc", "stlc"), ("ll1", "ll1")] {
        let html = page(id);
        assert!(manifest(&html).contains(widget), "{id}: {}", manifest(&html));
    }
    assert!(!manifest(&page("stlc")).contains("ll1"));
    assert!(!manifest(&page("index")).contains("stlc"));

    // Decks: slides, three compiled scenes each (fragment-driven), and the
    // live widget on the last slide.
    for (id, widget, titles) in [
        ("stlc-slides", "stlc", &["A derivation, goal by goal", "Evaluation", "Capture"][..]),
        ("ll1-slides", "ll1", &["FIRST", "FOLLOW", "The parse"][..]),
    ] {
        let html = page(id);
        let m = manifest(&html);
        assert!(m.contains("helia-slides") && m.contains("helia-scene") && m.contains(widget), "{id}: {m}");
        assert_eq!(html.matches("helia-scene-data").count(), 3, "{id}");
        assert!(html.matches("class=\"helia-slide").count() >= 8, "{id}");
        assert!(html.contains("helia-scene-step"), "{id}: fragment markers");
        for t in titles {
            assert!(html.contains(t), "{id}: slide {t}");
        }
    }
    // Scene math was typeset at build time (no scene warnings: a `tex` that
    // typst cannot lay out is reported there and shown as source text).
    for id in ["stlc-slides", "ll1-slides"] {
        assert!(!page(id).contains("\"warnings\":[\""), "{id}: scene warnings");
    }

    // The index lists every demo page and deck, not the widget declarations.
    let index = page("index");
    let index = &index[..index.find("<footer").unwrap_or(index.len())];
    for id in ["playground", "stlc", "ll1", "stlc-slides", "ll1-slides"] {
        assert!(index.contains(&format!("{id}.html")), "index links {id}");
    }
    assert!(!index.contains("stlc-widget.html"));
}
