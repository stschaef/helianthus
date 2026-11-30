//! `[math] html`: MathML math on site pages by default, typst's SVG on
//! request, with the per-formula SVG fallback.

use helia_build::Project;

const ENTRY: &str = "#helia.meta(title: [Math], visibility: \"public\")

Inline $a^2 + b^2 = c^2$ and $cancel(x)$.

$ sum_(i=1)^n i = (n(n+1))/2 $
";

fn build(extra_config: &str) -> (tempfile::TempDir, String, camino::Utf8PathBuf) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/mth-0001.hel"), ENTRY).unwrap();
    if !extra_config.is_empty() {
        let cfg = root.join("helia.toml");
        let text = std::fs::read_to_string(&cfg).unwrap();
        std::fs::write(&cfg, format!("{text}\n{extra_config}\n")).unwrap();
    }
    let mut f = Project::open(&root).unwrap();
    f.build(Some("public"));
    let out = root.join("output/public");
    let page = std::fs::read_to_string(out.join("mth-0001.html")).unwrap();
    (t, page, out)
}

#[test]
fn mathml_by_default_with_svg_fallback() {
    let (_t, page, out) = build("");
    assert!(page.contains("<span class=\"helia-math helia-math-inline helia-mathml\"><math><msup>"), "{page}");
    assert!(
        page.contains("<div class=\"helia-math helia-math-display helia-mathml\"><math display=\"block\">"),
        "{page}"
    );
    // `cancel` has no MathML: that formula alone is an SVG with its source as label.
    assert_eq!(page.matches("role=\"math\"").count(), 1, "{page}");
    assert!(page.contains("aria-label=\"cancel(x)\""), "{page}");
    // The theme ships the math font next to theme.css.
    let font = std::fs::read(out.join("helia/NewCMMath-Regular.otf")).unwrap();
    assert!(font.starts_with(b"OTTO"));
    let css = std::fs::read_to_string(out.join("helia/theme.css")).unwrap();
    assert!(css.contains("url(\"NewCMMath-Regular.otf\")") && css.contains("mtable.multiline-equation"));
}

#[test]
fn svg_on_request() {
    let (_t, page, out) = build("[math]\nhtml = \"svg\"");
    assert!(!page.contains("<math"), "{page}");
    assert_eq!(page.matches("role=\"math\"").count(), 3, "{page}");
    assert!(!out.join("helia/NewCMMath-Regular.otf").exists());
}

#[test]
fn switching_the_setting_rerenders() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/mth-0001.hel"), ENTRY).unwrap();
    let mut f = Project::open(&root).unwrap();
    f.build(Some("public"));
    let page = || std::fs::read_to_string(root.join("output/public/mth-0001.html")).unwrap();
    assert!(page().contains("<math"));
    let cfg = root.join("helia.toml");
    let text = std::fs::read_to_string(&cfg).unwrap();
    std::fs::write(&cfg, format!("{text}\n[math]\nhtml = \"svg\"\n")).unwrap();
    // The resident project picks the change up: the math is a render dependency.
    assert!(f.apply_changes(&["helia.toml"]));
    f.build(Some("public"));
    assert!(!page().contains("<math"), "{}", page());
}
