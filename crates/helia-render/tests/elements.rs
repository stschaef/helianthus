//! Snapshot HTML for every element (T5), plus totality, determinism and
//! behavior checks on individual elements.

use crate::common;

use std::collections::BTreeSet;

use common::*;
use helia_core::content::Walk;
use helia_core::*;
use helia_render::{RenderOpts, render_body, render_fragment, render_page};
use helia_testing::{assert_snapshot, normalize_html};

fn block_variant(b: &Block) -> &'static str {
    match b {
        Block::Paragraph(_) => "Paragraph",
        Block::Heading { .. } => "Heading",
        Block::List { .. } => "List",
        Block::Enum { .. } => "Enum",
        Block::Terms { .. } => "Terms",
        Block::Quote { .. } => "Quote",
        Block::Raw { .. } => "Raw",
        Block::Math { .. } => "Math",
        Block::Figure { .. } => "Figure",
        Block::Table { .. } => "Table",
        Block::Transclude { .. } => "Transclude",
        Block::Transcluded { .. } => "Transcluded",
        Block::Island(_) => "Island",
        Block::Widget { .. } => "Widget",
        Block::Html { .. } => "Html",
        Block::Pdf { .. } => "Pdf",
        Block::Image { .. } => "Image",
        Block::FootnoteDef { .. } => "FootnoteDef",
        Block::Group { .. } => "Group",
        Block::Labelled { .. } => "Labelled",
        Block::Rule => "Rule",
        Block::Error { .. } => "Error",
    }
}

fn inline_variant(i: &Inline) -> &'static str {
    match i {
        Inline::Text(_) => "Text",
        Inline::Emph(_) => "Emph",
        Inline::Strong(_) => "Strong",
        Inline::RawSpan { .. } => "RawSpan",
        Inline::Link { .. } => "Link",
        Inline::EntryLink { .. } => "EntryLink",
        Inline::LabelRef { .. } => "LabelRef",
        Inline::Cite { .. } => "Cite",
        Inline::Math { .. } => "Math",
        Inline::Island(_) => "Island",
        Inline::Widget { .. } => "Widget",
        Inline::Footnote(_) => "Footnote",
        Inline::FootnoteRef(_) => "FootnoteRef",
        Inline::Image { .. } => "Image",
        Inline::Html { .. } => "Html",
        Inline::Span { .. } => "Span",
        Inline::Break => "Break",
        Inline::Error { .. } => "Error",
    }
}

const ALL_BLOCKS: usize = 22;
const ALL_INLINES: usize = 18;

#[test]
fn corpus_is_total() {
    let mut bs = BTreeSet::new();
    let mut is = BTreeSet::new();
    for (_, mut c) in corpus() {
        c.walk_blocks(&mut |b| {
            bs.insert(block_variant(b));
        });
        c.walk_inlines(&mut |i| {
            is.insert(inline_variant(i));
        });
    }
    assert_eq!(bs.len(), ALL_BLOCKS, "block variants covered: {bs:?}");
    assert_eq!(is.len(), ALL_INLINES, "inline variants covered: {is:?}");
}

/// One snapshot of the whole element corpus, each element under a header.
#[test]
fn snapshot_every_element() {
    let ctx = ctx();
    let mut out = String::new();
    for (name, c) in corpus() {
        out.push_str(&format!("=== {name}\n{}\n", normalize_html(&render_body(&c, &ctx))));
    }
    assert_snapshot!("elements", out);
}

#[test]
fn deterministic() {
    let ctx = ctx();
    for (name, c) in corpus() {
        let a = render_page(&c, &"root".into(), &ctx, &RenderOpts::default());
        let b = render_page(&c.clone(), &"root".into(), &ctx, &RenderOpts::default());
        assert_eq!(a.body_html, b.body_html, "{name}");
        assert_eq!(a.pending, b.pending, "{name}");
    }
}

#[test]
fn headings_shift_by_one_and_clamp() {
    let ctx = ctx();
    let html = render_body(&blocks(vec![h(1, "a"), h(5, "b"), h(7, "c")]), &ctx);
    assert!(html.contains("<h2 class=\"helia-heading\">a</h2>"), "{html}");
    assert!(html.contains("<h6 class=\"helia-heading\">b</h6>"), "{html}");
    assert!(html.contains("<h6 class=\"helia-heading\" aria-level=\"8\">c</h6>"), "{html}");
}

#[test]
fn labelled_heading_gets_id() {
    let ctx = ctx();
    let c = blocks(vec![Block::Labelled { label: "intro".into(), body: Box::new(h(1, "Intro")) }]);
    assert!(render_body(&c, &ctx).contains("id=\"intro\""));
}

#[test]
fn math_pending_is_recorded() {
    let ctx = ctx();
    let r = render_fragment(&blocks(vec![Block::Math { src: "a <b".into() }]), &ctx, &RenderOpts::default());
    assert!(r.has_math);
    assert_eq!(r.pending.len(), 1);
    assert_eq!(r.pending[0].key, ExternRequest::typst_math("a <b", true).key);
    assert!(r.body_html.contains("<code>a &lt;b</code>"), "{}", r.body_html);
}

#[test]
fn islands_pending_dedup() {
    let ctx = ctx();
    let slow = req("slow", ReturnType::Svg, false, "p");
    let c = blocks(vec![Block::Island(slow.clone()), para("x"), Block::Island(slow.clone())]);
    let r = render_fragment(&c, &ctx, &RenderOpts::default());
    assert_eq!(r.pending.len(), 1);
    assert!(!r.has_math);
}

#[test]
fn widgets_collected() {
    let ctx = ctx();
    let c = blocks(vec![
        Block::Widget { name: "a".into(), props: Value::None, slot: None },
        p(vec![Inline::Widget { name: "b".into(), props: Value::None, slot: None }]),
    ]);
    let r = render_fragment(&c, &ctx, &RenderOpts::default());
    assert_eq!(r.widgets, BTreeSet::from([Symbol::new("a"), Symbol::new("b")]));
    assert!(r.body_html.contains("data-props=\"null\""));
}

#[test]
fn html_disallowed_by_profile() {
    let mut ctx = ctx();
    ctx.allow_html = false;
    let c = blocks(vec![Block::Html { tag: "div".into(), attrs: vec![], body: blocks(vec![para("inside")]) }]);
    let r = render_fragment(&c, &ctx, &RenderOpts::default());
    assert_eq!(normalize_html(&r.body_html), "<p>inside</p>");
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, codes::E_HTML_DISALLOWED);
    assert!(r.diagnostics[0].is_error());
}

#[test]
fn html_tag_not_in_allowlist() {
    let ctx = ctx();
    let c = blocks(vec![Block::Html { tag: "script".into(), attrs: vec![], body: Content::text("alert(1)") }]);
    let r = render_fragment(&c, &ctx, &RenderOpts::default());
    assert!(!r.body_html.contains("<script"), "{}", r.body_html);
    assert_eq!(r.diagnostics[0].code, codes::E_HTML_DISALLOWED);
    // Inline position refuses block tags.
    let c = blocks(vec![p(vec![Inline::Html { tag: "div".into(), attrs: vec![], body: vec![t("x")] }])]);
    let r = render_fragment(&c, &ctx, &RenderOpts::default());
    assert_eq!(normalize_html(&r.body_html), "<p>x</p>");
}

#[test]
fn html_attrs_filtered() {
    let ctx = ctx();
    let c = blocks(vec![p(vec![Inline::Html {
        tag: "a".into(),
        attrs: vec![
            ("href".into(), "javascript:alert(1)".into()),
            ("onmouseover".into(), "x()".into()),
            ("class".into(), "c".into()),
        ],
        body: vec![t("x")],
    }])]);
    let html = render_body(&c, &ctx);
    assert_eq!(normalize_html(&html), "<p><a class=\"c\">x</a></p>");
}

#[test]
fn nested_links_are_flattened() {
    let ctx = ctx();
    let c = blocks(vec![p(vec![Inline::Link {
        url: "https://a.org".into(),
        body: vec![Inline::EntryLink { id: "target".into(), label: None, body: None }],
    }])]);
    let html = render_body(&c, &ctx);
    assert_eq!(html.matches("<a ").count(), 1, "{html}");
}

#[test]
fn download_spans_are_links() {
    let ctx = ctx();
    let span = |attrs: Vec<(&str, &str)>| Inline::Span {
        role: "download".into(),
        attrs: attrs.into_iter().map(|(k, v)| (Symbol::new(k), v.to_string())).collect(),
        body: vec![t("Download")],
    };
    let html = |i: Inline| normalize_html(&render_body(&blocks(vec![p(vec![i])]), &ctx));
    // A safe `href` and a file name (its last path component): a download link.
    assert_eq!(
        html(span(vec![("href", "assets/ab.pdf"), ("download", "pdfs/paper.pdf")])),
        "<p><a class=\"helia-download\" download=\"paper.pdf\" href=\"assets/ab.pdf\">Download</a></p>"
    );
    // No file name, or an unsafe address: a plain span.
    assert!(!html(span(vec![("href", "assets/ab.pdf")])).contains("<a "));
    assert!(!html(span(vec![("href", "javascript:x"), ("download", "x.pdf")])).contains("<a "));
    // Inside another link: no nested anchor.
    let nested =
        Inline::Link { url: "https://a.org".into(), body: vec![span(vec![("href", "a.pdf"), ("download", "a.pdf")])] };
    assert_eq!(html(nested).matches("<a ").count(), 1);
}

#[test]
fn inline_page_is_wrapped() {
    let ctx = ctx();
    let r = render_page(&Content::text("hi"), &"root".into(), &ctx, &RenderOpts::default());
    assert_eq!(r.body_html, "<p>hi</p>\n");
}

#[test]
fn footnotes_collected_on_page() {
    let ctx = ctx();
    let page = blocks(vec![p(vec![
        t("a"),
        Inline::Footnote(Content::text("first")),
        Inline::Footnote(Content::text("second")),
    ])]);
    let r = render_page(&page, &"root".into(), &ctx, &RenderOpts::default());
    assert_snapshot!("footnotes_page", normalize_html(&r.body_html));
    let r = render_page(&page, &"root".into(), &ctx, &RenderOpts { footnotes: false, ..Default::default() });
    assert!(!r.body_html.contains("helia-footnotes"));
}

#[test]
fn group_elements() {
    let ctx = ctx();
    for role in ["header", "nav", "aside", "footer", "section", "main", "article"] {
        let c = blocks(vec![Block::Group { role: role.into(), attrs: vec![], body: Content::text("x") }]);
        assert_eq!(normalize_html(&render_body(&c, &ctx)), format!("<{role} class=\"helia-{role}\">x</{role}>"));
    }
    let c = blocks(vec![Block::Group {
        role: "rail".into(),
        attrs: vec![
            ("id".into(), "r".into()),
            ("href".into(), "javascript:x".into()),
            ("weird key!".into(), "v".into()),
        ],
        body: Content::text("x"),
    }]);
    assert_eq!(
        normalize_html(&render_body(&c, &ctx)),
        "<div class=\"helia-rail\" data-weirdkey=\"v\" id=\"r\">x</div>"
    );
}

#[test]
fn raw_uses_highlighter() {
    let ctx = ctx();
    let c = blocks(vec![Block::Raw { lang: Some("rust".into()), text: "a<b".into() }]);
    let html = render_body(&c, &ctx);
    assert_eq!(
        html,
        "<details class=\"helia-code\" open><summary class=\"helia-code-summary\"><span class=\"helia-code-lang\">rust</span> \u{b7} \
         <span class=\"helia-code-lines\">1 line</span></summary><pre class=\"helia-raw\"><code class=\"language-rust\">\
         <span class=\"hl hl-rust\">a&lt;b</span></code></pre></details>\n"
    );
    // Without collapsible blocks: the bare <pre>.
    let r = render_fragment(&c, &ctx, &RenderOpts { collapsible: false, ..Default::default() });
    assert_eq!(
        r.body_html,
        "<pre class=\"helia-raw\"><code class=\"language-rust\"><span class=\"hl hl-rust\">a&lt;b</span></code></pre>\n"
    );
}

#[test]
fn raw_summary_counts_lines() {
    let ctx = ctx();
    let c = blocks(vec![Block::Labelled {
        label: "code".into(),
        body: Box::new(Block::Raw { lang: None, text: "a\nb\nc\n".into() }),
    }]);
    let html = render_body(&c, &ctx);
    assert!(html.starts_with("<details class=\"helia-code\" open id=\"code\">"), "{html}");
    assert!(
        html.contains(
            "<span class=\"helia-code-lang\">text</span> \u{b7} <span class=\"helia-code-lines\">3 lines</span>"
        ),
        "{html}"
    );
}

#[test]
fn headings_form_nested_sections() {
    let ctx = ctx();
    let c = blocks(vec![para("lead"), h(1, "A"), para("a"), h(2, "A.1"), para("a1"), h(1, "B"), para("b")]);
    let html = normalize_html(&render_body(&c, &ctx));
    let shape: String = html
        .split('<')
        .filter_map(|t| {
            let name = t.split([' ', '>']).next().unwrap_or("");
            match name {
                "section" | "/section" | "p" | "h2" | "h3" => Some(format!("<{name}>")),
                _ => None,
            }
        })
        .collect();
    assert_eq!(shape, "<p><section><h2><p><section><h3><p></section></section><section><h2><p></section>", "{html}");
    assert!(html.contains("<section class=\"helia-heading-section\" data-level=\"1\">"), "{html}");
    assert!(html.contains("<summary class=\"helia-heading-summary\"><h2 class=\"helia-heading\">A</h2>"), "{html}");
    // Off: plain headings.
    let r = render_fragment(&c, &ctx, &RenderOpts { collapsible: false, ..Default::default() });
    assert!(!r.body_html.contains("<section") && !r.body_html.contains("<details"), "{}", r.body_html);
}

#[test]
fn header_groups_do_not_form_sections() {
    let ctx = ctx();
    for (role, attrs) in [("header", vec![]), ("body", vec![("sections".into(), "false".into())])] {
        let c =
            blocks(vec![Block::Group { role: role.into(), attrs, body: blocks(vec![h(1, "Title"), para("meta")]) }]);
        let html = render_body(&c, &ctx);
        assert!(!html.contains("helia-heading-section"), "{role}: {html}");
        assert!(!html.contains("data-sections"), "{role}: {html}");
    }
}

#[test]
fn collapsible_groups() {
    let ctx = ctx();
    // A leading heading becomes the summary.
    let c = blocks(vec![Block::Group {
        role: "backlinks".into(),
        attrs: vec![("collapsible".into(), "true".into())],
        body: blocks(vec![h(1, "Backlinks"), para("x"), h(1, "More"), para("y")]),
    }]);
    let html = normalize_html(&render_body(&c, &ctx));
    assert!(
        html.starts_with(
            "<div class=\"helia-backlinks helia-collapsible\">\n<details open>\n<summary class=\"helia-group-summary\">\
             <h2 class=\"helia-heading\">Backlinks</h2>\n</summary>\n<div class=\"helia-group-body\">\n<p>x</p>\n\
             <section class=\"helia-heading-section\" data-level=\"1\">"
        ),
        "{html}"
    );
    assert!(!html.contains("data-collapsible"), "{html}");
    // `summary` text, closed with open: "false"; `title` and the role as fallbacks.
    for (attrs, summary, open) in [
        (vec![("summary", "Sum"), ("open", "false")], "Sum", false),
        (vec![("title", "Tip")], "Tip", true),
        (vec![], "Related things", true),
    ] {
        let mut a: Vec<(Symbol, String)> = attrs.iter().map(|(k, v)| (Symbol::new(*k), v.to_string())).collect();
        a.push(("collapsible".into(), "yes".into()));
        let c = blocks(vec![Block::Group { role: "related-things".into(), attrs: a, body: blocks(vec![para("x")]) }]);
        let html = render_body(&c, &ctx);
        assert!(html.contains(&format!("<span class=\"helia-group-title\">{summary}</span>")), "{html}");
        assert_eq!(html.contains("<details open>"), open, "{html}");
    }
    // `collapsible: "false"` and inline bodies are not collapsible.
    let c = blocks(vec![Block::Group {
        role: "x".into(),
        attrs: vec![("collapsible".into(), "false".into())],
        body: blocks(vec![para("x")]),
    }]);
    assert!(!render_body(&c, &ctx).contains("<details"));
}

#[test]
fn env_transclusion_titles() {
    let ctx = ctx();
    let env = |numbered: &str| Block::Transcluded {
        id: "target".into(),
        title: Some(vec![t("Kleene")]),
        expanded: true,
        numbered: true,
        depth: 1,
        body: blocks(vec![Block::Group {
            role: "env".into(),
            attrs: vec![("label".into(), "Theorem".into()), ("numbered".into(), numbered.into())],
            body: blocks(vec![para("x")]),
        }]),
    };
    let r = render_page(
        &blocks(vec![env("true"), env("false"), env("true")]),
        &"root".into(),
        &ctx,
        &RenderOpts::default(),
    );
    let labels: Vec<&str> = r
        .body_html
        .split("<span class=\"helia-env-label\">")
        .skip(1)
        .map(|s| &s[..s.find("</span>").unwrap()])
        .collect();
    assert_eq!(labels, ["Theorem 1.", "Theorem.", "Theorem 2."], "{}", r.body_html);
}

#[test]
fn trusted_island_passes_through() {
    let r = req("trusted-svg", ReturnType::Svg, true, "x");
    let raw = "<svg><script>ok()</script></svg>";
    let ctx = ctx().with_extern(&r, Ok(ExternResult::Svg(raw.into())));
    let html = render_body(&blocks(vec![Block::Island(r)]), &ctx);
    assert!(html.contains(raw), "{html}");
}

/// Every `helia-*` class the printer emits is styled by the base theme.
#[test]
fn theme_styles_every_emitted_class() {
    let ctx = ctx();
    let mut classes = BTreeSet::new();
    for (_, c) in corpus() {
        let html = render_page(&c, &"root".into(), &ctx, &RenderOpts::default()).body_html;
        for part in html.split("class=\"").skip(1) {
            let v = &part[..part.find('"').unwrap()];
            for cl in v.split_whitespace().filter(|c| c.starts_with("helia-")) {
                classes.insert(cl.to_string());
            }
        }
    }
    // Groups/spans named by the corpus itself (helia-meta, helia-header, helia-tag, ..)
    // are covered too since the theme styles the layout roles.
    let missing: Vec<_> = classes.iter().filter(|c| !helia_render::THEME_CSS.contains(&format!(".{c}"))).collect();
    assert!(missing.is_empty(), "classes without theme rules: {missing:?}");
    assert!(!helia_render::RUNTIME_JS.contains("helia-theme-toggle"), "no theme toggle");
}
