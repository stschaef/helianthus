//! T8 (highlight half): snapshots per bundled language, unknown languages,
//! memoization, determinism, and the generated theme CSS.

use std::path::PathBuf;
use std::sync::Arc;

use helia_highlight::{DEFAULT_DARK_THEME, DEFAULT_LIGHT_THEME, Highlighter, theme_css};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn sample(file: &str) -> String {
    let path = workspace_root().join("fixtures/highlight").join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn ts_highlighter() -> Highlighter {
    Highlighter::new(&["agda".to_string()])
}

/// (snapshot name, language tag, fixture file)
const SAMPLES: &[(&str, &str, &str)] = &[
    ("rust", "rust", "sample.rs"),
    ("python", "python", "sample.py"),
    ("haskell", "haskell", "sample.hs"),
    ("typescript", "typescript", "sample.ts"),
    ("bash", "bash", "sample.sh"),
    ("json", "json", "sample.json"),
    ("toml", "toml", "sample.toml"),
    ("typst", "typst", "sample.typ"),
    ("helia", "helia", "sample.hel"),
    ("agda_tree_sitter", "agda", "sample.agda"),
];

#[test]
fn snapshot_each_bundled_language() {
    let h = ts_highlighter();
    for (name, lang, file) in SAMPLES {
        assert!(h.supports(lang), "{lang} should be supported");
        let html = h.highlight(lang, &sample(file));
        assert!(!html.contains("style="), "{lang}: no inline styles");
        assert!(html.contains("class=\"hl-"), "{lang}: has hl- classes");
        insta::assert_snapshot!(*name, html.as_ref());
    }
}

#[test]
fn snapshot_agda_lexer_only() {
    // Without `[highlight] tree-sitter = ["agda"]` the hand-written lexer runs.
    let h = Highlighter::new(&[]);
    let html = h.highlight("agda", &sample("sample.agda"));
    for class in [
        "hl-keyword",
        "hl-comment",
        "hl-preprocessor",
        "hl-string",
        "hl-numeric",
        "hl-hole",
        "hl-storage hl-type",
        "hl-entity hl-name hl-function",
    ] {
        assert!(html.contains(class), "missing {class}");
    }
    insta::assert_snapshot!("agda_lexer", html.as_ref());
}

#[test]
fn agda_tree_sitter_keeps_lexical_classes() {
    let html = ts_highlighter().highlight("agda", &sample("sample.agda"));
    for class in ["hl-keyword", "hl-comment", "hl-string", "hl-hole", "hl-preprocessor"] {
        assert!(html.contains(class), "missing {class}");
    }
}

fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

#[test]
fn highlighting_preserves_text() {
    let h = ts_highlighter();
    for (_, lang, file) in SAMPLES {
        let src = sample(file);
        assert_eq!(strip_tags(&h.highlight(lang, &src)), src, "{lang}");
    }
    let src = sample("sample.agda");
    assert_eq!(strip_tags(&Highlighter::new(&[]).highlight("agda", &src)), src);
}

#[test]
fn unknown_language_is_escaped_plain_text() {
    let h = Highlighter::default();
    let html = h.highlight("no-such-lang", "a < b && \"c\" > 'd'\n");
    assert_eq!(html.as_ref(), "a &lt; b &amp;&amp; &quot;c&quot; &gt; &#39;d&#39;\n");
    assert!(!h.supports("no-such-lang"));
    assert_eq!(h.highlight("", "<x>").as_ref(), "&lt;x&gt;");
}

#[test]
fn memoization_returns_same_arc() {
    let h = Highlighter::default();
    let a = h.highlight("rust", "fn main() {}");
    let b = h.highlight("rust", "fn main() {}");
    assert!(Arc::ptr_eq(&a, &b));
    let c = h.highlight("python", "fn main() {}");
    assert!(!Arc::ptr_eq(&a, &c));
}

#[test]
fn deterministic_across_instances_and_threads() {
    let src = sample("sample.agda");
    let expected = ts_highlighter().highlight("agda", &src);
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let src = src.clone();
            std::thread::spawn(move || ts_highlighter().highlight("agda", &src).to_string())
        })
        .collect();
    for h in handles {
        assert_eq!(h.join().unwrap(), expected.as_ref());
    }
    let rs = sample("sample.rs");
    assert_eq!(Highlighter::default().highlight("rust", &rs), Highlighter::default().highlight("rust", &rs));
}

/// Keeps `base/theme/highlight.css` (linked by the base theme) in sync with
/// the generator: rewrites it when it differs.
#[test]
fn base_theme_highlight_css_is_current() {
    let css = theme_css(DEFAULT_LIGHT_THEME, DEFAULT_DARK_THEME);
    let path = workspace_root().join("base/theme/highlight.css");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(css.as_str()) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &css).unwrap();
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), css);
}
