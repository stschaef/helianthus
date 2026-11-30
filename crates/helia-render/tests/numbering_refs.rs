//! Figure numbering, label references to numbered targets, table cell spans
//! and tight labelled list items (regressions from the markup parity suite,
//! `helia-elab/tests/markup_parity.rs`).

use crate::common;

use common::*;
use helia_core::*;
use helia_render::{RenderOpts, render_page};

fn render(c: Content) -> String {
    let opts = RenderOpts { collapsible: false, ..RenderOpts::default() };
    render_page(&c, &"root".into(), &ctx(), &opts).body_html
}

fn labelled(l: &str, b: Block) -> Block {
    Block::Labelled { label: Label::new(l), body: Box::new(b) }
}

fn lref(l: &str, supp: Option<&str>) -> Inline {
    Inline::LabelRef { label: Label::new(l), supplement: supp.map(|s| vec![t(s)]) }
}

fn figure(body: Content, cap: &str) -> Block {
    Block::Figure { body, caption: Some(vec![t(cap)]), kind: None }
}

#[test]
fn figures_are_numbered_per_kind() {
    let table = Block::Table { columns: 1, header: None, rows: vec![vec![Content::text("x")]] };
    let html = render(blocks(vec![
        figure(blocks(vec![para("a")]), "first"),
        figure(blocks(vec![table]), "tbl"),
        figure(blocks(vec![Block::Raw { lang: None, text: "x".into() }]), "code"),
        figure(blocks(vec![para("b")]), "second"),
    ]));
    for want in [
        "Figure\u{a0}1</span>: first",
        "Table\u{a0}1</span>: tbl",
        "Listing\u{a0}1</span>: code",
        "Figure\u{a0}2</span>: second",
    ] {
        assert!(html.contains(want), "missing {want:?} in\n{html}");
    }
    // Numbering off: plain captions.
    let off = RenderOpts { collapsible: false, numbering: false, ..RenderOpts::default() };
    let plain = render_page(&blocks(vec![figure(blocks(vec![para("a")]), "cap")]), &"root".into(), &ctx(), &off);
    assert!(plain.body_html.contains("<figcaption>cap</figcaption>"), "{}", plain.body_html);
}

#[test]
fn references_print_supplement_and_number() {
    let heading = Block::Heading { level: 1, body: vec![t("Intro")], numbering: Some("1.".into()), outlined: true };
    let html = render(blocks(vec![
        // A reference before its target resolves too.
        p(vec![lref("fig", None)]),
        labelled("intro", heading),
        labelled("fig", figure(blocks(vec![para("x")]), "cap")),
        p(vec![lref("intro", None), t(" "), lref("intro", Some("Chapter")), t(" "), lref("nothing", None)]),
    ]));
    assert!(html.contains("href=\"#fig\">Figure\u{a0}1</a>"), "{html}");
    assert!(html.contains("href=\"#intro\">Section\u{a0}1</a>"), "{html}");
    assert!(html.contains("href=\"#intro\">Chapter\u{a0}1</a>"), "{html}");
    // No numbered target: the label text, as before.
    assert!(html.contains("href=\"#nothing\">nothing</a>"), "{html}");
    assert!(!html.contains('\u{F8F0}') && !html.contains('\u{F8F1}'), "placeholder leaked: {html}");
}

#[test]
fn table_cells_keep_spans() {
    let cell = |span: &str, n: &str, s: &str| {
        Content::Block(vec![Block::Group {
            role: "table-cell".into(),
            attrs: vec![(span.into(), n.into())],
            body: Content::text(s),
        }])
    };
    let html = render(blocks(vec![Block::Table {
        columns: 2,
        header: Some(vec![cell("colspan", "2", "wide")]),
        rows: vec![vec![cell("rowspan", "2", "tall"), Content::text("a")], vec![Content::text("b")]],
    }]));
    assert!(html.contains("<th scope=\"col\" colspan=\"2\">wide</th>"), "{html}");
    assert!(html.contains("<td rowspan=\"2\">tall</td><td>a</td>"), "{html}");
    assert!(!html.contains("helia-table-cell"), "span groups must not print as groups: {html}");
}

#[test]
fn tight_labelled_item_stays_tight() {
    let html = render(blocks(vec![Block::List {
        marker: None,
        tight: true,
        items: vec![Content::Block(vec![labelled("l", para("item"))])],
    }]));
    assert!(html.contains("<li><span class=\"helia-anchor\" id=\"l\">item</span></li>"), "{html}");
}

#[test]
fn inline_raw_keeps_line_breaks_and_quote_body_is_unwrapped() {
    let html = render(blocks(vec![
        p(vec![Inline::RawSpan { lang: None, text: "a\nb".into() }]),
        Block::Quote { attribution: None, body: blocks(vec![para("To be.")]) },
    ]));
    assert!(html.contains(">a<br>b</code>"), "{html}");
    assert!(html.contains("<blockquote>\nTo be.</blockquote>"), "{html}");
}

/// B-01: a citation's supplement stays inside the rendered CSL label.
#[test]
fn cite_supplement_is_kept_with_a_rendered_label() {
    let cite = |r: &str| Inline::Cite { key: "k".into(), supplement: Some(vec![t("p. 3")]), rendered: Some(r.into()) };
    let out = render(blocks(vec![p(vec![cite("[1]"), t(" "), cite("(Knuth 1984)")])]));
    assert!(out.contains("[1, p. 3]"), "{out}");
    assert!(out.contains("(Knuth 1984, p. 3)"), "{out}");
}
