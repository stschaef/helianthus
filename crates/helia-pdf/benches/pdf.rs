//! T13: PDF export of a 20-page entry with transclusions, warm world, PDF
//! cache off (threshold: under 2 s).

#[path = "../tests/common/mod.rs"]
mod common;

use common::*;
use criterion::{Criterion, criterion_group, criterion_main};
use helia_core::{Block, Content, EnumItem, Inline, Target};
use helia_testing::StubRenderCtx;

fn chapter(n: usize) -> Content {
    let mut blocks = vec![];
    for s in 0..4 {
        blocks.push(h(1, &format!("Section {n}.{s}")));
        for k in 0..5 {
            blocks.push(p(vec![
                t(&format!("Paragraph {k} of section {n}.{s}. ")),
                t("Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. "),
                Inline::Math { src: format!("f_({k})(x) = sum_(i=0)^{n} a_i x^i").into() },
                t(" Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat."),
                Inline::Footnote(Content::text("A footnote.")),
            ]));
        }
        blocks.push(Block::Math { src: format!("integral_0^{n} g(t) dif t = G({n}) - G(0)").into() });
        blocks.push(Block::Enum {
            numbering: None,
            start: 1,
            tight: true,
            items: (0..4).map(|i| EnumItem { number: None, body: Content::text(format!("Item {i}")) }).collect(),
        });
        blocks.push(Block::Raw { lang: Some("rust".into()), text: "fn main() {\n    println!(\"hello\");\n}".into() });
    }
    Content::Block(blocks)
}

fn fixture() -> (Content, StubRenderCtx) {
    let mut ctx = StubRenderCtx::new(Target::Pdf).with_title("book", "A twenty page entry");
    let mut page = vec![header("A twenty page entry"), para("Introduction.")];
    for n in 0..10 {
        let id = format!("ch-{n}");
        ctx = ctx.with_child(&id, &format!("Chapter {n}"), chapter(n));
        page.push(tr(&id));
    }
    (Content::Block(page), ctx)
}

fn bench(c: &mut Criterion) {
    helia_testing::pin_time();
    let (page, ctx) = fixture();
    let id = "book".into();
    let world = world();
    let pages = {
        let (_t, store) = store();
        let out = helia_pdf::export_pdf(world, &store, &page, &id, &ctx, &opts()).unwrap();
        lopdf::Document::load_mem(&out.bytes).unwrap().get_pages().len()
    };
    eprintln!("benchmark document: {pages} pages");
    assert!(pages >= 20, "fixture must have at least 20 pages, has {pages}");
    let mut g = c.benchmark_group("pdf");
    g.sample_size(10);
    g.bench_function("export-20-pages-warm", |b| {
        b.iter(|| {
            let (_t, store) = store();
            let out = helia_pdf::export_pdf(world, &store, &page, &id, &ctx, &opts()).unwrap();
            assert!(!out.cached);
            std::hint::black_box(out.bytes.len())
        })
    });
    g.bench_function("print-only", |b| {
        b.iter(|| std::hint::black_box(helia_pdf::print_typst(&page, &id, &ctx, &opts())))
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
