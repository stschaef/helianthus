//! HTML validity (html5ever parse round-trip) and accessibility smoke tests
//! over the element corpus and a full transclusion page (T5).

use crate::common;

use common::*;
use helia_core::*;
use helia_render::{DocHead, RenderOpts, render_document, render_page};
use helia_testing::StubRenderCtx;
use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

fn parse(html: &str) -> RcDom {
    let opts = ParseOpts {
        tree_builder: html5ever::tree_builder::TreeBuilderOpts { exact_errors: true, ..Default::default() },
        tokenizer: html5ever::tokenizer::TokenizerOpts { exact_errors: true, ..Default::default() },
    };
    parse_document(RcDom::default(), opts).from_utf8().read_from(&mut html.as_bytes()).unwrap()
}

fn doc(body: &str) -> String {
    let head = DocHead {
        title: "Test <page>".into(),
        lang: None,
        css: vec!["/theme.css".into()],
        scripts: vec!["/runtime.js".into(), "/widgets/tetris.mjs".into()],
        base_url: Some("/".into()),
        meta: vec![("description".into(), "A \"test\"".into()), ("og:title".into(), "T".into())],
        ..Default::default()
    };
    render_document(&head, body)
}

fn full_page() -> String {
    let ctx = ctx().with_child("a", "Chapter A", blocks(vec![h(1, "A heading"), para("a body"), tr("b")])).with_child(
        "b",
        "Section B",
        blocks(vec![h(1, "B heading"), p(vec![t("b"), Inline::Footnote(Content::text("n"))])]),
    );
    let page = blocks(vec![
        h(1, "Root heading"),
        para("intro"),
        tr("a"),
        tr_with("b", TranscludeOpts { expanded: false, ..Default::default() }),
    ]);
    render_page(&page, &"root".into(), &ctx, &RenderOpts::default()).body_html
}

fn all_documents() -> Vec<(String, String)> {
    let ctx = ctx();
    let mut v: Vec<(String, String)> = corpus()
        .into_iter()
        .map(|(n, c)| (n.to_string(), doc(&render_page(&c, &"root".into(), &ctx, &RenderOpts::default()).body_html)))
        .collect();
    v.push(("full-page".into(), doc(&full_page())));
    v
}

#[test]
fn documents_parse_without_errors() {
    for (name, html) in all_documents() {
        let dom = parse(&html);
        let errors: Vec<_> = dom.errors.borrow().iter().map(|e| e.to_string()).collect();
        assert!(errors.is_empty(), "{name}: parse errors {errors:?}\n{html}");
    }
}

#[test]
fn document_shell() {
    let html = doc("<p>x</p>");
    assert!(html.starts_with("<!DOCTYPE html>\n<html lang=\"en\">"));
    assert!(html.contains("<title>Test &lt;page&gt;</title>"));
    // The sunflower favicon, inline.
    assert!(html.contains("<link rel=\"icon\" href=\"data:image/svg+xml,"), "{html}");
    assert!(html.contains("%F0%9F%8C%BB"), "{html}");
    assert!(html.contains("<meta property=\"og:title\" content=\"T\">"));
    assert!(html.contains("<meta name=\"description\" content=\"A &quot;test&quot;\">"));
    assert!(html.contains("<script defer src=\"/runtime.js\"></script>"));
    assert!(html.contains("<script type=\"module\" src=\"/widgets/tetris.mjs\"></script>"));
    assert!(html.contains("<base href=\"/\">"));
    let html = render_document(&DocHead { lang: Some("de".into()), ..Default::default() }, "");
    assert!(html.contains("<html lang=\"de\">"));
}

// ------------------------------------------------------------------ DOM walking

fn walk(h: &Handle, f: &mut dyn FnMut(&Handle)) {
    f(h);
    for c in h.children.borrow().iter() {
        walk(c, f);
    }
}

fn name(h: &Handle) -> Option<String> {
    match &h.data {
        NodeData::Element { name, .. } => Some(name.local.to_string()),
        _ => None,
    }
}

fn attr(h: &Handle, a: &str) -> Option<String> {
    match &h.data {
        NodeData::Element { attrs, .. } => {
            attrs.borrow().iter().find(|x| &*x.name.local == a).map(|x| x.value.to_string())
        }
        _ => None,
    }
}

fn text_of(h: &Handle) -> String {
    let mut s = String::new();
    walk(h, &mut |n| {
        if let NodeData::Text { contents } = &n.data {
            s.push_str(&contents.borrow());
        }
        if name(n).as_deref() == Some("img")
            && let Some(a) = attr(n, "alt")
        {
            s.push_str(&a);
        }
    });
    s
}

/// Effective heading level: `aria-level` if present, else the tag number.
fn heading_level(h: &Handle) -> Option<u32> {
    let n = name(h)?;
    let b = n.as_bytes();
    if b.len() == 2 && b[0] == b'h' && (b'1'..=b'6').contains(&b[1]) {
        let tag = u32::from(b[1] - b'0');
        Some(attr(h, "aria-level").and_then(|a| a.parse().ok()).unwrap_or(tag))
    } else {
        None
    }
}

#[test]
fn accessibility_smoke() {
    for (name_, html) in all_documents() {
        let dom = parse(&html);
        let mut prev = 1u32; // the layout's page title is h1
        walk(&dom.document, &mut |n| {
            if let Some(l) = heading_level(n) {
                assert!(l >= 2, "{name_}: body headings start at h2, got h{l}");
                assert!(l <= prev + 1, "{name_}: heading level jumps from {prev} to {l}\n{html}");
                prev = l;
            }
            match name(n).as_deref() {
                Some("img") => assert!(attr(n, "alt").is_some(), "{name_}: img without alt\n{html}"),
                Some("a") => {
                    let txt = text_of(n);
                    let label = attr(n, "aria-label").unwrap_or_default();
                    assert!(!txt.trim().is_empty() || !label.trim().is_empty(), "{name_}: link without text\n{html}");
                    assert!(attr(n, "href").is_some(), "{name_}: link without href");
                }
                Some("html") => assert!(attr(n, "lang").is_some()),
                _ => {}
            }
        });
    }
}

#[test]
fn transclusion_headings_are_hierarchical() {
    let dom = parse(&doc(&full_page()));
    let mut levels = vec![];
    walk(&dom.document, &mut |n| {
        if let Some(l) = heading_level(n) {
            levels.push(l);
        }
    });
    // Root heading (h2), A title (h2), A heading (h3), B title (h3), B heading
    // (h4), collapsed B title (h2), its heading (h3).
    assert_eq!(levels, vec![2, 2, 3, 3, 4, 2, 3]);
}

#[test]
fn deep_transclusion_uses_aria_level() {
    // Six levels of nesting push headings past h6.
    let mut ctx = StubRenderCtx::default();
    for i in 0..7 {
        let next = if i < 6 { vec![h(1, &format!("H{i}")), tr(&format!("e{}", i + 1))] } else { vec![para("leaf")] };
        ctx = ctx.with_child(&format!("e{i}"), &format!("E{i}"), blocks(next));
    }
    let r = render_page(&blocks(vec![tr("e0")]), &"root".into(), &ctx, &RenderOpts::default());
    let dom = parse(&doc(&r.body_html));
    assert!(dom.errors.borrow().is_empty());
    let mut prev = 1;
    walk(&dom.document, &mut |n| {
        if let Some(l) = heading_level(n) {
            assert!(l <= prev + 1);
            prev = l;
        }
    });
    assert!(prev > 6, "reached level {prev}");
    assert!(r.body_html.contains("aria-level=\"8\""));
}

#[test]
fn home_top_bar() {
    let head = DocHead { home: Some("home.html".into()), ..Default::default() };
    let html = render_document(&head, "<p>x</p>");
    let bar = "<body>\n<nav class=\"helia-topbar\"><a class=\"helia-home\" href=\"home.html\">\u{2302} Home</a></nav>\n<p>x</p>";
    assert!(html.contains(bar), "{html}");
    let html = render_document(&DocHead { home_current: true, ..head }, "");
    assert!(html.contains("href=\"home.html\" aria-current=\"page\""), "{html}");
    assert!(!render_document(&DocHead::default(), "").contains("helia-topbar"));
}

#[test]
fn top_bar_site_name_and_nav() {
    let head = DocHead {
        home: Some("home.html".into()),
        site_name: Some("Ada <L>".into()),
        nav: vec![
            helia_render::NavLink { label: "Papers".into(), url: "papers.html".into(), current: true },
            helia_render::NavLink { label: "CV".into(), url: "https://x.org/cv".into(), current: false },
        ],
        ..Default::default()
    };
    let html = render_document(&head, "");
    assert!(
        html.contains(
            "<nav class=\"helia-topbar\"><a class=\"helia-home\" href=\"home.html\">Ada &lt;L&gt;</a><ul class=\"helia-nav-links\"><li><a href=\"papers.html\" aria-current=\"page\">Papers</a></li><li><a href=\"https://x.org/cv\">CV</a></li></ul></nav>"
        ),
        "{html}"
    );
}

#[test]
fn top_bar_search_button_and_head_scripts() {
    let head = DocHead {
        home: Some("home.html".into()),
        search: true,
        head_scripts: vec!["early.js".into()],
        css: vec!["t.css".into()],
        ..Default::default()
    };
    let html = render_document(&head, "");
    assert!(html.contains("<button type=\"button\" class=\"helia-search-button\""), "{html}");
    assert!(
        html.find("helia-search-button").unwrap() < html.find("</nav>").unwrap(),
        "button inside the top bar: {html}"
    );
    let early = html.find("<script src=\"early.js\"></script>").expect("head script, not deferred");
    assert!(early < html.find("t.css").unwrap(), "head script before the stylesheets: {html}");
    let html = render_document(&DocHead { search: true, ..Default::default() }, "");
    assert!(html.contains("<nav class=\"helia-topbar\"><button"), "search alone still gets a top bar: {html}");
}
