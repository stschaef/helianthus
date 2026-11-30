//! T5.1: printer snapshots.

use crate::common;

use common::*;
use helia_core::{Block, Content, EntryId, codes};
use helia_pdf::{PdfOpts, print_typst};

#[test]
fn every_element_snapshot() {
    let f = every_element();
    let (src, diags) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    insta::assert_snapshot!(src);
    let mut warnings: Vec<_> = diags.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
    warnings.sort();
    insta::assert_snapshot!("every_element_diagnostics", warnings.join("\n"));
}

#[test]
fn three_levels_snapshot() {
    let f = three_levels();
    let (src, diags) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    assert!(diags.is_empty(), "{diags:?}");
    insta::assert_snapshot!(src);
}

#[test]
fn printing_is_stable() {
    let f = every_element();
    let a = print_typst(&f.page, &f.id, &f.ctx, &opts()).0;
    let b = print_typst(&f.page, &f.id, &f.ctx, &opts()).0;
    assert_eq!(a, b);
}

#[test]
fn depth_and_visibility() {
    let f = three_levels();
    let (all, _) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    assert!(all.contains("Great-grandchild C body text."));
    assert!(!all.contains("Private text."), "hidden child omitted");
    let (d1, _) = print_typst(&f.page, &f.id, &f.ctx, &PdfOpts { max_depth: Some(1), ..opts() });
    assert!(d1.contains("Child A body text."));
    assert!(!d1.contains("Grandchild B body text."), "grandchildren omitted at depth 1");
    // The link to lvl-b now falls back to its URL (the helper decides).
    assert!(d1.contains("https://example.net/lvl-b.html"));
}

#[test]
fn headings_shift_with_transclusion_depth() {
    let f = three_levels();
    let (src, _) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    assert!(src.contains("\n= Child A <entry-lvl-a>"), "{src}");
    assert!(src.contains("\n== Section in A <lvl-a:sec>"), "{src}");
    assert!(src.contains("\n== Grandchild B <entry-lvl-b>"));
    assert!(src.contains("\n=== Great-grandchild C <entry-lvl-c>"));
    assert!(src.contains("\n==== Heading in C"));
}

#[test]
fn preambles() {
    let f = three_levels();
    let (base, _) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    assert!(base.contains("// base preamble"));
    let o = PdfOpts {
        preamble: Some("#set text(size: 12pt)".into()),
        kind_preamble: Some("#set page(paper: \"us-letter\")".into()),
        ..opts()
    };
    let (custom, _) = print_typst(&f.page, &f.id, &f.ctx, &o);
    assert!(!custom.contains("// base preamble"));
    let fi = custom.find("// project preamble").unwrap();
    let ki = custom.find("// kind preamble").unwrap();
    assert!(fi < ki, "project preamble applies before the kind's");
    assert!(custom.contains("#let helia-link"), "support definitions are always present");
    assert_ne!(helia_pdf::cache_key(&base, &opts()), helia_pdf::cache_key(&custom, &o));
}

#[test]
fn fallback_diagnostics() {
    let f = every_element();
    let (src, diags) = print_typst(&f.page, &f.id, &f.ctx, &opts());
    // Widget with a slot prints the slot; without one, a placeholder naming it.
    assert!(src.contains("Counter fallback text."));
    assert!(src.contains("Interactive widget “tetris”: see #link(\"https://example.net/min-0001.html\")"));
    // helia.html prints its content and warns.
    assert!(src.contains("Raw HTML aside."));
    let w = |needle: &str| diags.iter().any(|d| d.code == codes::W_PDF_FALLBACK && d.message.contains(needle));
    assert!(w("helia.html <aside>"), "{diags:?}");
    assert!(w("tetris"));
    assert!(w("htmlgen"));
    assert!(src.contains("Generated HTML & more"));
    assert!(!w("counter"), "a widget with a slot needs no warning");
}

#[test]
fn escaping_is_robust() {
    let tricky = "#let x = 1; $math$ *b* _i_ `r` <l> @ref [c] ~ // c /* c */ \\ -- -? ===";
    let page = Content::Block(vec![para(tricky), para("= not a heading"), para("+ not enum"), para("3. not enum")]);
    let ctx = helia_testing::StubRenderCtx::new(helia_core::Target::Pdf);
    let (src, _) = print_typst(&page, &EntryId::new("e"), &ctx, &opts());
    let (_, errs) = match world().compile_pdf(&src, "2026-09-24T12:00:00".parse().unwrap()) {
        Ok(b) => (b, vec![]),
        Err(e) => (vec![], e),
    };
    assert!(errs.is_empty(), "{errs:?}\n{src}");
    let body = &src[src.find("#metadata(").unwrap()..];
    assert!(!body.contains("\n="), "{body}");
    assert!(!body.contains("\n+ "));
    assert!(!body.contains("\n3. "));
    let _ = Block::Rule;
}

#[test]
fn inline_whitespace_is_preserved() {
    let page = Content::Block(vec![p(vec![
        t("a"),
        helia_core::Inline::Emph(vec![t(" b ")]),
        t("c"),
        helia_core::Inline::Strong(vec![t("d")]),
        t(".e (f) [g]"),
    ])]);
    let ctx = helia_testing::StubRenderCtx::new(helia_core::Target::Pdf);
    let (src, _) = print_typst(&page, &EntryId::new("e"), &ctx, &opts());
    assert!(src.ends_with("a#emph[ b ]c#strong[d]\\.e (f) \\[g\\]\n"), "{src}");
}
