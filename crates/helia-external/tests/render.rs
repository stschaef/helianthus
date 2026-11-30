//! Themed rendering of extracted content through the normal backends.

use crate::common;

use common::*;
use helia_core::{Block, Content, EntryId, Symbol, Target};
use helia_external::extract::{self, Images};
use helia_testing::StubRenderCtx;

/// What `nlab.transclude(..)` builds (see `@base/external`).
fn transclusion(section: Option<&str>) -> Content {
    let src = nlab();
    let ex = extract::html(
        &src,
        "https://ncatlab.org/nlab/show/adjoint+functor",
        "https://ncatlab.org/nlab/show/adjoint+functor",
        &fixture_str("nlab-adjoint-functor.html"),
        Images::Link,
        section,
    )
    .unwrap();
    let css = helia_external::css::source_css("nlab", &src.theme);
    let style = || Block::Group {
        role: Symbol::new("ext-style"),
        attrs: vec![(Symbol::new("source"), "nlab".into()), (Symbol::new("css"), css.clone())],
        body: Content::Inline(vec![]),
    };
    Content::Block(vec![
        Block::Group {
            role: Symbol::new("ext"),
            attrs: vec![
                (Symbol::new("source"), "nlab".into()),
                (Symbol::new("class"), "helia-ext-nlab".into()),
                (Symbol::new("collapsible"), "true".into()),
                (Symbol::new("summary"), "nLab · adjoint functor".into()),
            ],
            body: Content::Block(vec![
                style(),
                Block::Group { role: Symbol::new("ext-body"), attrs: vec![], body: Content::Block(ex.blocks) },
            ]),
        },
        // A second use of the same source on the page.
        style(),
    ])
}

#[test]
fn html_themed_snapshot() {
    let ctx = StubRenderCtx::new(Target::Html);
    let page = helia_render::render_page(
        &transclusion(Some("Definition")),
        &EntryId::new("t"),
        &ctx,
        &helia_render::RenderOpts::default(),
    );
    let html = page.body_html;
    // One stylesheet per source per page, scoped.
    assert_eq!(html.matches("<style data-helia-ext=\"nlab\">").count(), 1, "{html}");
    assert!(html.contains(".helia-ext-nlab { --helia-ext-accent: #226622; --helia-ext-badge: \"nLab\"; }"));
    assert!(html.contains(".helia-ext-nlab .num_defn"));
    // The wrapper is a collapsible themed group; MathML is kept, sanitized.
    assert!(html.contains("class=\"helia-ext helia-ext-nlab helia-collapsible\""), "{html}");
    assert!(html.contains("<span class=\"helia-group-title\">nLab · adjoint functor</span>"));
    assert!(html.contains("<div class=\"helia-ext-html\" data-display=\"block\"><math"), "{html}");
    assert!(html.contains("class=\"helia-ext-div num_defn\""));
    assert!(!html.contains("<script"));
    insta::assert_snapshot!("nlab_definition_html", html);
}

#[test]
fn pdf_prints_text_fallback() {
    let ctx = StubRenderCtx::new(Target::Pdf);
    let (src, _diags) = helia_pdf::print_typst(
        &transclusion(Some("Definition")),
        &EntryId::new("t"),
        &ctx,
        &helia_pdf::PdfOpts::default(),
    );
    // No HTML, no CSS; MathML falls back to its TeX annotation as text.
    assert!(!src.contains("<math") && !src.contains("helia-ext-nlab {"), "{src}");
    assert!(src.contains("natural isomorphism"), "{src}");
    assert!(src.contains("simeq"), "{src}");
}
