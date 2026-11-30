//! T5.1: compilation, text extraction, links, determinism, caching, math
//! parity.

use crate::common;

use common::*;
use helia_core::{Block, Content, EntryId, Inline, Target, codes};
use helia_pdf::{PdfOpts, export_pdf, print_typst};

fn pdf_text(bytes: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).unwrap()
}

/// (external URIs, number of internal links) from link annotations.
fn links(bytes: &[u8]) -> (Vec<String>, usize) {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let mut uris = Vec::new();
    let mut internal = 0;
    for (_, pid) in doc.get_pages() {
        let page = doc.get_dictionary(pid).unwrap();
        let Ok(annots) = page.get(b"Annots") else { continue };
        let annots = match annots {
            lopdf::Object::Reference(r) => doc.get_object(*r).unwrap().as_array().unwrap().clone(),
            o => o.as_array().unwrap().clone(),
        };
        for a in annots {
            let dict = match &a {
                lopdf::Object::Reference(r) => doc.get_dictionary(*r).unwrap(),
                o => o.as_dict().unwrap(),
            };
            if dict.get(b"Subtype").and_then(|s| s.as_name()).ok() != Some(b"Link".as_slice()) {
                continue;
            }
            if dict.has(b"Dest") {
                internal += 1;
                continue;
            }
            let action = match dict.get(b"A") {
                Ok(lopdf::Object::Reference(r)) => doc.get_dictionary(*r).unwrap(),
                Ok(o) => o.as_dict().unwrap(),
                Err(_) => continue,
            };
            match action.get(b"S").and_then(|s| s.as_name()).unwrap() {
                b"URI" => uris.push(String::from_utf8_lossy(action.get(b"URI").unwrap().as_str().unwrap()).to_string()),
                b"GoTo" => internal += 1,
                _ => {}
            }
        }
    }
    (uris, internal)
}

fn export(f: &Fixture, o: &PdfOpts) -> helia_pdf::PdfOutput {
    helia_testing::pin_time();
    let (_t, store) = store();
    for a in &f.assets {
        store.put(a).unwrap();
    }
    export_pdf(world(), &store, &f.page, &f.id, &f.ctx, o).unwrap_or_else(|e| panic!("{e:#?}"))
}

#[test]
fn every_element_compiles_cleanly() {
    let f = every_element();
    let out = export(&f, &opts());
    assert!(out.bytes.starts_with(b"%PDF"));
    let typst: Vec<_> =
        out.diagnostics.iter().filter(|d| d.code == codes::E_TYPST || d.code == codes::E_PACKAGE).collect();
    assert!(typst.is_empty(), "typst diagnostics: {typst:#?}");
    let text = pdf_text(&out.bytes);
    for needle in [
        "Every element",
        "Headings and paragraphs",
        "The footnote body.",
        "Counter fallback text.",
        "Raw HTML aside.",
        "[1, p. 3]",
        "Knuth",
    ] {
        assert!(text.contains(needle), "{needle:?} missing from:\n{text}");
    }
}

#[test]
fn three_levels_text_and_order() {
    let f = three_levels();
    let out = export(&f, &opts());
    assert!(out.diagnostics.iter().all(|d| d.code != codes::E_TYPST), "{:#?}", out.diagnostics);
    let text = pdf_text(&out.bytes);
    let pos = |s: &str| text.find(s).unwrap_or_else(|| panic!("{s:?} missing from:\n{text}"));
    // Title and headings in document order, transcluded bodies, footnote.
    let order = [
        "Three levels",
        "Root body text.",
        "Child A",
        "Child A body text.",
        "Section in A",
        "Grandchild B",
        "Grandchild B body text.",
        "Great-grandchild C",
        "Heading in C",
    ];
    // Each needle must occur after the previous one.
    let mut at = 0;
    for s in order {
        let i = text[at..].find(s).unwrap_or_else(|| panic!("{s:?} not found after byte {at} in:\n{text}"));
        at += i + s.len();
    }
    pos("Footnote from child A.");
    assert!(!text.contains("Private text."));
}

#[test]
fn internal_and_external_links() {
    let f = three_levels();
    let out = export(&f, &opts());
    let (uris, internal) = links(&out.bytes);
    assert!(uris.contains(&"https://example.net/elsewhere.html".to_string()), "{uris:?}");
    assert!(!uris.iter().any(|u| u.contains("lvl-b")), "transcluded target is an internal link: {uris:?}");
    assert!(internal >= 2, "internal links to lvl-b and lvl-a:sec, got {internal}");
    // At depth 1 the lvl-b link becomes external.
    let out = export(&f, &PdfOpts { max_depth: Some(1), ..opts() });
    let (uris, _) = links(&out.bytes);
    assert!(uris.contains(&"https://example.net/lvl-b.html".to_string()), "{uris:?}");
    let text = pdf_text(&out.bytes);
    assert!(!text.contains("Grandchild B body text."));
}

#[test]
fn deterministic_and_cached() {
    let f = three_levels();
    let a = export(&f, &opts());
    let b = export(&f, &opts());
    assert!(!a.cached && !b.cached);
    assert_eq!(a.bytes, b.bytes, "byte-identical with HELIA_NOW pinned");
    // Same store: the second export is served from the cache.
    let (_t, store) = store();
    let first = export_pdf(world(), &store, &f.page, &f.id, &f.ctx, &opts()).unwrap();
    let second = export_pdf(world(), &store, &f.page, &f.id, &f.ctx, &opts()).unwrap();
    assert!(!first.cached && second.cached);
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(store.get(&second.store_hash).unwrap(), second.bytes);
    let key = helia_pdf::cache_key(&first.source, &opts());
    assert_eq!(store.lookup_keyed(helia_pdf::STORE_NS, &key), Some(first.store_hash));
}

#[test]
fn every_fixture_compiles_under_every_depth() {
    for f in [every_element(), three_levels()] {
        for depth in [None, Some(0), Some(1), Some(2)] {
            let out = export(&f, &PdfOpts { max_depth: depth, ..opts() });
            assert!(out.diagnostics.iter().all(|d| d.code != codes::E_TYPST), "{:#?}", out.diagnostics);
        }
    }
}

#[test]
fn missing_asset_is_a_fallback_not_an_error() {
    let f = every_element();
    let (_t, store) = store();
    // Assets not put in the store.
    let out = export_pdf(world(), &store, &f.page, &f.id, &f.ctx, &opts()).unwrap();
    assert!(
        out.diagnostics.iter().any(|d| d.code == codes::W_PDF_FALLBACK && d.message.contains("diagram.svg")),
        "{:#?}",
        out.diagnostics
    );
    assert!(out.diagnostics.iter().any(|d| d.code == codes::W_PDF_FALLBACK && d.message.contains("tiny.pdf")));
}

#[test]
fn typst_errors_surface() {
    let page = Content::Block(vec![Block::Island(helia_core::ExternRequest::new(
        helia_core::ExternSpec::typst_fragment(),
        vec![("src".into(), helia_core::Value::str("#undefined-thing"))],
        None,
    ))]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let (_t, store) = store();
    let errs = export_pdf(world(), &store, &page, &EntryId::new("e"), &ctx, &opts()).unwrap_err();
    assert!(errs.iter().any(|d| d.code == codes::E_TYPST), "{errs:?}");
}

#[test]
fn math_parity_with_html_path() {
    let text = std::fs::read_to_string(helia_testing::fixture_dir("externs").join("math-corpus.txt")).unwrap();
    let mut blocks = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let (src, block) = match l.strip_prefix("block:") {
            Some(b) => (b, true),
            None => (l, false),
        };
        // HTML path: the typst-math extern.
        let html_ok = world().render_math(src, block).is_ok();
        let b = if block {
            Block::Math { src: src.into() }
        } else {
            Block::Paragraph(vec![Inline::text("Inline "), Inline::Math { src: src.into() }, Inline::text(" math.")])
        };
        // PDF path: the same formula printed into a document.
        let page = Content::Block(vec![b.clone()]);
        let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
        let (src_doc, _) = print_typst(&page, &EntryId::new("m"), &ctx, &opts());
        let pdf = world().compile_pdf_with_warnings(&src_doc, "2026-09-24T12:00:00".parse().unwrap());
        match pdf {
            Ok((_, warnings)) => assert!(warnings.is_empty() || !html_ok, "{src}: {warnings:?}"),
            Err(e) => assert!(!html_ok, "{src}: PDF raised {e:?} but HTML did not"),
        }
        blocks.push(b);
    }
    // And the whole corpus in one document.
    let page = Content::Block(blocks);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let (src, _) = print_typst(&page, &EntryId::new("m"), &ctx, &opts());
    world().compile_pdf(&src, "2026-09-24T12:00:00".parse().unwrap()).unwrap();
}
