//! Transclusion rendering: depth, heading shift, numbering, collapsed mode,
//! cycles (T5).

use crate::common;

use common::*;
use helia_core::*;
use helia_render::{RenderOpts, render_page};
use helia_testing::{StubRenderCtx, assert_snapshot, normalize_html};

fn project() -> StubRenderCtx {
    StubRenderCtx::default()
        .with_child("a", "Chapter A", blocks(vec![h(1, "A heading"), para("a body"), tr("b"), tr("c")]))
        .with_child("b", "Section B", blocks(vec![h(1, "B heading"), para("b body")]))
        .with_child("c", "Section C", blocks(vec![para("c body")]))
        .with_child("d", "Chapter D", blocks(vec![para("d body")]))
}

fn page() -> Content {
    blocks(vec![para("root intro"), tr("a"), tr("d")])
}

#[test]
fn nested_snapshot() {
    let r = render_page(&page(), &"root".into(), &project(), &RenderOpts::default());
    assert!(r.diagnostics.is_empty());
    assert_snapshot!("transclusion_nested", normalize_html(&r.body_html));
}

#[test]
fn heading_levels_follow_depth() {
    let r = render_page(&page(), &"root".into(), &project(), &RenderOpts::default());
    let html = &r.body_html;
    // depth 1: title h2, child's level-1 heading shifted to level 2 -> h3
    assert!(html.contains("<h2 class=\"helia-transclusion-title\" id=\"a\"><span class=\"helia-number\">1</span> <span class=\"helia-title\">Chapter A</span>"), "{html}");
    assert!(html.contains("<h3 class=\"helia-heading\">A heading</h3>"), "{html}");
    // depth 2: title h3, child's heading -> h4
    assert!(
        html.contains("<h3 class=\"helia-transclusion-title\" id=\"b\"><span class=\"helia-number\">1.1</span>"),
        "{html}"
    );
    assert!(html.contains("<h4 class=\"helia-heading\">B heading</h4>"), "{html}");
    assert!(html.contains("<span class=\"helia-number\">1.2</span>"), "{html}");
    assert!(html.contains("<span class=\"helia-number\">2</span>"), "{html}");
    assert!(html.contains("data-depth=\"2\""));
    assert!(html.contains("<a class=\"helia-slug\" href=\"/b.html\">b</a>"), "{html}");
}

#[test]
fn numbering_off() {
    let r = render_page(&page(), &"root".into(), &project(), &RenderOpts { numbering: false, ..Default::default() });
    assert!(!r.body_html.contains("helia-number"));
    let ctx = project();
    let p = blocks(vec![tr_with("a", TranscludeOpts { numbered: false, ..Default::default() }), tr("d")]);
    let r = render_page(&p, &"root".into(), &ctx, &RenderOpts::default());
    // `a` unnumbered; its children and `d` still count.
    assert!(
        r.body_html.contains("<h2 class=\"helia-transclusion-title\" id=\"a\"><span class=\"helia-title\">Chapter A"),
        "{}",
        r.body_html
    );
    assert!(
        r.body_html.contains("<span class=\"helia-number\">1</span> <span class=\"helia-title\">Chapter D"),
        "{}",
        r.body_html
    );
}

#[test]
fn collapsed_mode() {
    let p = blocks(vec![tr_with("d", TranscludeOpts { expanded: false, ..Default::default() })]);
    let r = render_page(&p, &"root".into(), &project(), &RenderOpts::default());
    assert!(r.body_html.contains("<details>\n"), "{}", r.body_html);
    assert!(!r.body_html.contains("<details open>"));
    assert!(r.body_html.contains("Chapter D"), "title stays visible");
    assert_snapshot!("transclusion_collapsed", normalize_html(&r.body_html));
}

#[test]
fn title_none_and_custom() {
    let p = blocks(vec![
        tr_with("c", TranscludeOpts { title: TitleOpt::None, ..Default::default() }),
        tr_with("d", TranscludeOpts { title: TitleOpt::Custom(vec![t("Custom")]), ..Default::default() }),
    ]);
    let r = render_page(&p, &"root".into(), &project(), &RenderOpts::default());
    assert_snapshot!("transclusion_titles", normalize_html(&r.body_html));
}

#[test]
fn explicit_level() {
    let p = blocks(vec![tr_with("b", TranscludeOpts { level: Some(3), ..Default::default() })]);
    let r = render_page(&p, &"root".into(), &project(), &RenderOpts::default());
    assert!(r.body_html.contains("<h4 class=\"helia-transclusion-title\" id=\"b\">"), "{}", r.body_html);
    assert!(r.body_html.contains("<h5 class=\"helia-heading\">B heading</h5>"), "{}", r.body_html);
}

#[test]
fn max_depth() {
    let r = render_page(&page(), &"root".into(), &project(), &RenderOpts { max_depth: Some(1), ..Default::default() });
    assert!(r.body_html.contains("Chapter A"));
    assert!(!r.body_html.contains("Section B"));
}

#[test]
fn cycle_is_an_error() {
    let ctx = StubRenderCtx::default().with_child("x", "X", blocks(vec![tr("y")])).with_child(
        "y",
        "Y",
        blocks(vec![tr("x")]),
    );
    let r = render_page(&blocks(vec![tr("x")]), &"root".into(), &ctx, &RenderOpts::default());
    assert_eq!(r.diagnostics.len(), 1);
    assert_eq!(r.diagnostics[0].code, codes::E_TRANSCLUDE_CYCLE);
    assert!(r.body_html.contains("class=\"helia-error\" data-code=\"E-TRANSCLUDE-CYCLE\""), "{}", r.body_html);
    assert!(r.body_html.contains("root -&gt; x -&gt; y -&gt; x"), "{}", r.body_html);
    // Self-transclusion.
    let r = render_page(&blocks(vec![tr("root")]), &"root".into(), &ctx, &RenderOpts::default());
    assert_eq!(r.diagnostics[0].code, codes::E_TRANSCLUDE_CYCLE);
}

#[test]
fn hidden_child_omitted_and_link_is_text() {
    let mut ctx = project();
    ctx.hidden.push("d".into());
    let page = blocks(vec![tr("d"), p(vec![Inline::EntryLink { id: "d".into(), label: None, body: None }])]);
    let r = render_page(&page, &"root".into(), &ctx, &RenderOpts::default());
    // Never the hidden entry's ID or title: a bare link renders empty.
    assert_eq!(normalize_html(&r.body_html), "<p><span class=\"helia-entry-link helia-unavailable\"></span></p>");
    // The author's own link text is kept.
    let body = Some(vec![Inline::Text("the chapter".into())]);
    let labelled = blocks(vec![p(vec![Inline::EntryLink { id: "d".into(), label: None, body }])]);
    let r = render_page(&labelled, &"root".into(), &ctx, &RenderOpts::default());
    assert_eq!(
        normalize_html(&r.body_html),
        "<p><span class=\"helia-entry-link helia-unavailable\">the chapter</span></p>"
    );
}

#[test]
fn labels_are_scoped_to_the_child() {
    let ctx = StubRenderCtx::default().with_child(
        "k",
        "K",
        blocks(vec![
            Block::Labelled { label: "thm".into(), body: Box::new(para("theorem")) },
            p(vec![Inline::LabelRef { label: "thm".into(), supplement: None }]),
        ]),
    );
    let root = blocks(vec![Block::Labelled { label: "thm".into(), body: Box::new(para("root thm")) }, tr("k")]);
    let r = render_page(&root, &"root".into(), &ctx, &RenderOpts::default());
    assert!(r.body_html.contains("<p id=\"thm\">root thm</p>"), "{}", r.body_html);
    assert!(r.body_html.contains("<p id=\"k:thm\">theorem</p>"), "{}", r.body_html);
    assert!(r.body_html.contains("href=\"#k:thm\""), "{}", r.body_html);
}

#[test]
fn footnotes_across_transclusions() {
    let ctx = StubRenderCtx::default().with_child(
        "f",
        "F",
        blocks(vec![p(vec![t("child"), Inline::Footnote(Content::text("child note"))])]),
    );
    let root = blocks(vec![p(vec![t("root"), Inline::Footnote(Content::text("root note"))]), tr("f")]);
    let r = render_page(&root, &"root".into(), &ctx, &RenderOpts::default());
    assert!(r.body_html.contains("id=\"fnref-1\""));
    assert!(r.body_html.contains("id=\"fnref-2\""));
    assert!(r.body_html.contains("id=\"fn-2\""));
}
