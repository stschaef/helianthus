//! MathML math for site pages: `TypstWorld::render_math_html` and its
//! per-formula SVG fallback.

use std::sync::OnceLock;

use helia_extern::{MathMarkup, TypstOpts, TypstWorld};

fn world() -> &'static TypstWorld {
    static W: OnceLock<TypstWorld> = OnceLock::new();
    W.get_or_init(|| TypstWorld::new(TypstOpts::default()))
}

fn mathml(src: &str, block: bool) -> String {
    match world().render_math_html(src, block, true).unwrap() {
        MathMarkup::MathMl(m) => m,
        MathMarkup::Svg(_) => panic!("{src:?} fell back to SVG: {:?}", world().render_mathml_uncached(src, block)),
    }
}

fn falls_back(src: &str) -> bool {
    matches!(world().render_math_html(src, false, true).unwrap(), MathMarkup::Svg(_))
}

#[test]
fn corpus_is_mathml() {
    let text = std::fs::read_to_string(helia_testing::fixture_dir("externs").join("math-corpus.txt")).unwrap();
    let mut fallbacks = vec![];
    for l in text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let (src, block) = match l.strip_prefix("block:") {
            Some(b) => (b, true),
            None => (l, false),
        };
        match world().render_mathml_uncached(src, block) {
            Ok(m) => {
                assert!(m.starts_with(if block { "<math display=\"block\">" } else { "<math>" }), "{m}");
                assert!(m.ends_with("</math>"), "{m}");
            }
            Err(why) => fallbacks.push(format!("{src}: {why}")),
        }
    }
    // `overline(z)` is the corpus's one construct typst's MathML drops.
    assert_eq!(fallbacks.len(), 1, "{fallbacks:#?}");
    assert!(fallbacks[0].starts_with("overline(z): warning: overline was ignored"), "{fallbacks:?}");
}

#[test]
fn inline_and_block_shapes() {
    assert_eq!(mathml("x + 1", false), "<math><mi>𝑥</mi><mo>+</mo><mn>1</mn></math>");
    let b = mathml("sum_(i=1)^n i = (n(n+1))/2", true);
    assert!(b.starts_with("<math display=\"block\"><munderover>"), "{b}");
    assert!(b.contains("<mfrac>"), "{b}");
    // Short delimiters do not stretch; tall ones do.
    assert!(mathml("f(x)", false).contains("<mo stretchy=\"false\">(</mo>"));
    assert!(!mathml("(a/b)", false).contains("stretchy=\"false\">("));
}

#[test]
fn fallback_rule() {
    // Warned about and dropped by typst's HTML export.
    for src in ["cancel(x)", "overline(z)", "#place(dx: 2pt)[x] y", "#rotate(45deg)[x]"] {
        assert!(falls_back(src), "{src}");
    }
    // HTML (not MathML) inside the formula.
    for src in ["#link(\"https://example.org\")[x]", "#underline[x]", "#box(stroke: 1pt)[y]"] {
        assert!(falls_back(src), "{src}");
    }
    // Styling the HTML export drops silently.
    assert!(falls_back("#text(fill: red)[x] + y"));
    // Text that merely mentions such a word stays MathML.
    assert!(!falls_back("x \"text\" y"));
    // Imports and code keep working, as in the SVG path.
    mathml("#let n = 2; x^#n", false);
}

#[test]
fn errors_come_from_the_svg_path() {
    let e = world().render_math_html("#undefined-function(1)", false, true).unwrap_err();
    let s = world().render_math("#undefined-function(1)", false).unwrap_err();
    assert_eq!(e.message, s.message);
}

#[test]
fn svg_mode_is_unchanged() {
    let w = world();
    assert_eq!(
        w.render_math_html("x + 1", false, false).unwrap(),
        MathMarkup::Svg(w.render_math("x + 1", false).unwrap())
    );
}

/// The theme carries typst's equation CSS verbatim; this fails when a typst
/// upgrade changes it (update `base/theme/theme.css`).
#[test]
fn theme_has_typst_equation_css() {
    let css = world().mathml_css().expect("typst adds equation CSS to documents with math");
    let theme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../base/theme/theme.css")).unwrap();
    let begin = theme.find("/* BEGIN typst equation CSS").unwrap();
    let body = &theme[begin..theme.find("/* END typst equation CSS */").unwrap()];
    let body = &body[body.find("*/").unwrap() + 2..];
    assert_eq!(body.trim(), css.trim());
}
