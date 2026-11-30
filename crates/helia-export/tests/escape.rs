//! Escaping property tests: arbitrary text survives Markdown and LaTeX
//! escaping and reads back as the same text.

use helia_export::Flavor;
use helia_export::escape::{latex, latex_unescape, markdown};
use proptest::prelude::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Text of the first paragraph of `md`, as pulldown-cmark reads it.
fn paragraph_text(md: &str) -> String {
    let mut o = Options::empty();
    o.insert(Options::ENABLE_TABLES);
    o.insert(Options::ENABLE_FOOTNOTES);
    o.insert(Options::ENABLE_MATH);
    o.insert(Options::ENABLE_STRIKETHROUGH);
    let mut out = String::new();
    let mut depth = 0;
    for e in Parser::new_ext(md, o) {
        match e {
            Event::Start(Tag::Paragraph) => depth += 1,
            Event::End(TagEnd::Paragraph) => depth -= 1,
            Event::Text(t) if depth > 0 => out.push_str(&t),
            Event::Code(_) | Event::InlineMath(_) | Event::DisplayMath(_) | Event::Html(_) | Event::InlineHtml(_) => {
                out.push_str("<<markup>>")
            }
            Event::Start(
                Tag::Emphasis
                | Tag::Strong
                | Tag::Link { .. }
                | Tag::Strikethrough
                | Tag::Heading { .. }
                | Tag::List(_)
                | Tag::CodeBlock(_)
                | Tag::BlockQuote(_)
                | Tag::Table(_),
            ) => out.push_str("<<markup>>"),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            _ => {}
        }
    }
    out
}

fn text_strategy() -> impl Strategy<Value = String> {
    // Printable ASCII (all Markdown/LaTeX specials), some Latin-1 and
    // typographic characters; no leading/trailing spaces (Markdown trims
    // them) and no control characters.
    proptest::collection::vec(
        prop_oneof![
            8 => proptest::char::range(' ', '~'),
            1 => prop_oneof![Just('é'), Just('ü'), Just('ß'), Just('“'), Just('”'), Just('—'), Just('…')],
        ],
        1..60,
    )
    .prop_map(|v| v.into_iter().collect::<String>())
    .prop_filter("no edge spaces", |s| !s.starts_with(' ') && !s.ends_with(' '))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn markdown_gfm_round_trip(s in text_strategy()) {
        let md = markdown(&s, Flavor::Gfm, true);
        prop_assert_eq!(paragraph_text(&md), s, "escaped: {}", md);
    }

    #[test]
    fn markdown_pandoc_escapes_are_commonmark_safe(s in text_strategy()) {
        // Pandoc escapes a superset; CommonMark must still read the text.
        let md = markdown(&s, Flavor::Pandoc, true);
        prop_assert_eq!(paragraph_text(&md), s, "escaped: {}", md);
    }

    #[test]
    fn markdown_after_other_text(prefix in "[a-z]{1,5}", s in text_strategy()) {
        let md = format!("{prefix}{}", markdown(&s, Flavor::Gfm, false));
        prop_assert_eq!(paragraph_text(&md), format!("{prefix}{s}"), "escaped: {}", md);
    }

    #[test]
    fn latex_round_trip(s in text_strategy()) {
        let t = latex(&s);
        prop_assert_eq!(latex_unescape(&t), s.clone());
        // No unescaped specials remain.
        let stripped = t.replace("\\textbackslash{}", "").replace("\\textasciicircum{}", "").replace("\\textasciitilde{}", "")
            .replace("\\textless{}", "").replace("\\textgreater{}", "").replace("\\textbar{}", "").replace("\\textquotedbl{}", "")
            .replace("{}", "");
        let mut chars = stripped.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                let n = chars.next();
                prop_assert!(matches!(n, Some('{' | '}' | '$' | '&' | '#' | '_' | '%')), "bad escape in {}", t);
            } else {
                prop_assert!(!matches!(c, '{' | '}' | '$' | '&' | '#' | '_' | '%' | '^' | '~'), "unescaped {:?} in {}", c, t);
            }
        }
        // Ligature pairs are broken.
        prop_assert!(!t.contains("--") && !t.contains("''") && !t.contains("``"), "{}", t);
    }
}

#[test]
fn latex_math_symbols_in_text() {
    assert_eq!(latex("a → b ≤ c α"), "a \\ensuremath{\\to} b \\ensuremath{\\leq} c \\ensuremath{\\alpha}");
    assert_eq!(latex_unescape(&latex("a → b ≤ c α")), "a → b ≤ c α");
}

#[test]
fn markdown_line_start_markers() {
    for (s, want) in [
        ("- x", "\\- x"),
        ("+ x", "\\+ x"),
        ("1. x", "1\\. x"),
        ("# x", "\\# x"),
        ("12) x", "12\\) x"),
        ("    code", "code"),
    ] {
        assert_eq!(markdown(s, Flavor::Gfm, true), want);
    }
    assert_eq!(markdown("a - b", Flavor::Gfm, false), "a - b");
}
