//! End to end: `helia build fixtures/slides` produces decks and scenes, scripts
//! only on pages that need them, reveal.js-compatible slide markup, static
//! scene frames, and PDFs with one page per slide (or per fragment step).

use camino::Utf8PathBuf;
use helia_build::{BuildOptions, Project, ProjectOptions};
use helia_core::EntryId;

fn esbuild() -> Option<Utf8PathBuf> {
    if let Ok(p) = std::env::var("HELIA_ESBUILD") {
        return Some(p.into());
    }
    let nix = Utf8PathBuf::from("/nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild");
    if nix.exists() { Some(nix) } else { None }
}

fn open() -> (tempfile::TempDir, Utf8PathBuf, Project) {
    let (tmp, root) = helia_testing::temp_fixture("slides");
    let project = Project::open_with(&root, ProjectOptions { esbuild: esbuild(), ..Default::default() }).unwrap();
    (tmp, root, project)
}

fn read(root: &Utf8PathBuf, page: &str) -> String {
    std::fs::read_to_string(root.join("output").join(page)).unwrap()
}

/// Number of pages in a PDF (page objects, not the page tree).
fn pdf_pages(bytes: &[u8]) -> usize {
    let count = |pat: &[u8]| {
        (0..bytes.len().saturating_sub(pat.len()))
            .filter(|&i| &bytes[i..i + pat.len()] == pat && bytes.get(i + pat.len()) != Some(&b's'))
            .count()
    };
    count(b"/Type/Page") + count(b"/Type /Page")
}

#[test]
fn builds_decks_and_scenes() {
    let (_tmp, root, mut project) = open();
    let r = project.build(None);
    let errors: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.diagnostic.is_error())
        .map(|d| format!("{:?}: {}", d.entry, d.diagnostic.message))
        .collect();
    assert!(errors.is_empty(), "{errors:#?}");
    assert_eq!(r.warnings, 0, "{:#?}", r.diagnostics);
    for id in ["sld-0001", "sld-0002", "sld-0003", "sld-0004", "sld-0005"] {
        assert!(root.join("output").join(format!("{id}.html")).exists(), "{id}");
    }
    // Scripts only where needed.
    let manifest = |page: &str| -> String {
        let html = read(&root, page);
        let i = html.find("id=\"helia-widgets\">").map(|i| i + 16);
        match i {
            Some(i) => html[i..i + html[i..].find("</script>").unwrap()].to_string(),
            None => String::new(),
        }
    };
    let deck_only = manifest("sld-0005.html");
    assert!(deck_only.contains("helia-slides") && !deck_only.contains("helia-scene"), "{deck_only}");
    let scenes_only = manifest("sld-0004.html");
    assert!(scenes_only.contains("helia-scene") && !scenes_only.contains("helia-slides"), "{scenes_only}");
    let both = manifest("sld-0001.html");
    assert!(both.contains("helia-scene") && both.contains("helia-slides"));
    // Bundles exist.
    let widgets: Vec<String> = std::fs::read_dir(root.join("output/widgets"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert!(widgets.iter().any(|w| w.starts_with("helia-scene-")), "{widgets:?}");
    assert!(widgets.iter().any(|w| w.starts_with("helia-slides-")), "{widgets:?}");
    // Every scene mount carries a complete static frame with client data.
    let deck = read(&root, "sld-0001.html");
    let mounts = deck.matches("data-widget=\"helia-scene\"").count();
    assert_eq!(mounts, 3, "proof twice, euclid once");
    assert_eq!(deck.matches("<metadata class=\"helia-scene-data\">").count(), 3);
    // Fragment binding: one marker per step of the bound proof scene.
    assert_eq!(deck.matches("class=\"helia-fragment fragment helia-scene-step\"").count(), 6);
    // The transcluding note mounts scenes and an inline deck.
    let note = read(&root, "sld-0003.html");
    assert!(note.contains("&quot;mode&quot;:&quot;inline&quot;"), "the transcluded deck is an inline player");
    assert!(note.matches("data-widget=\"helia-scene\"").count() >= 3);
}

/// The deck markup of the small deck: reveal.js structure, fragments from
/// `#pause` (also inside lists), notes, vertical stacks, columns.
#[test]
fn slide_markup_snapshot() {
    let (_tmp, root, mut project) = open();
    project.build(None);
    let html = read(&root, "sld-0005.html");
    let start = html.find("<div class=\"helia-widget\" data-widget=\"helia-slides\"").unwrap();
    let end = start + html[start..].find("</section> </div> </div> </div>").unwrap_or(html.len() - start - 1);
    let deck = helia_testing::normalize_html(&html[start..end]);
    insta::assert_snapshot!("small_deck", deck);
    // Structural checks independent of formatting.
    assert!(deck.contains("<div class=\"helia-reveal reveal\">"));
    assert!(deck.contains("<div class=\"helia-slides slides\">"));
    assert!(deck.contains("<section class=\"helia-slide stack\">"));
    assert!(deck.contains("<aside class=\"helia-notes notes\">Say hello.</aside>"));
    assert!(deck.contains("class=\"helia-fragment fragment fade-up\""));
    assert!(deck.contains("class=\"helia-slide title-slide\""));
}

#[test]
fn pdf_pages_per_slide_and_per_fragment() {
    let (_tmp, root, mut project) = open();
    let id = EntryId::new("sld-0005");
    let pdf = project.pdf(&id, None, None).unwrap_or_else(|d| panic!("{d:#?}"));
    // Title, First, Sub, Second.
    assert_eq!(pdf_pages(&pdf.bytes), 4);
    // One page per `#pause` step: First has two.
    let path = root.join("entries/sld-0005.hel");
    let src = std::fs::read_to_string(&path)
        .unwrap()
        .replace("date: \"2026-09-24\",", "date: \"2026-09-24\", pdf-fragments: true,");
    assert!(src.contains("pdf-fragments: true"));
    std::fs::write(&path, &src).unwrap();
    project.apply_changes(&[path]);
    let pdf = project.pdf(&id, None, None).unwrap();
    assert_eq!(pdf_pages(&pdf.bytes), 5);
    // The Pythagoras deck: scenes print their final frames as images.
    let deck = project.pdf(&EntryId::new("sld-0001"), None, None).unwrap_or_else(|d| panic!("{d:#?}"));
    assert_eq!(pdf_pages(&deck.bytes), 7, "title + 6 slides");
}

#[test]
fn build_pdf_exports_decks() {
    let (_tmp, root, mut project) = open();
    let r = project.build_with(None, &BuildOptions { pdf: true, ..Default::default() });
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    assert!(root.join("output/sld-0001.pdf").exists());
    assert!(root.join("output/sld-0002.pdf").exists());
    assert!(!root.join("output/sld-0004.pdf").exists(), "notes are not exported");
}
