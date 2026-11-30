//! T13: typst-math corpus, 2000 formulas, warm world, render memo off
//! (threshold: under 1 s).

use criterion::{Criterion, criterion_group, criterion_main};
use helia_extern::{TypstOpts, TypstWorld};

fn corpus_2000() -> Vec<(String, bool)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/externs/math-corpus.txt");
    let base: Vec<(String, bool)> = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix("block:") {
            Some(b) => (b.to_string(), true),
            None => (l.to_string(), false),
        })
        .collect();
    // 2000 distinct formulas: the corpus with varying subscripted terms.
    (0..2000)
        .map(|i| {
            let (s, b) = &base[i % base.len()];
            (format!("{s} + x_({i})"), *b)
        })
        .collect()
}

fn bench(c: &mut Criterion) {
    let corpus = corpus_2000();
    let world = TypstWorld::new(TypstOpts::default());
    // Warm the world: fonts parsed, library evaluated, formulas seen once.
    for (s, b) in &corpus {
        world.render_math_uncached(s, *b).unwrap();
    }
    let mut g = c.benchmark_group("typst-math");
    g.sample_size(10);
    g.bench_function("corpus-2000-warm", |bch| {
        bch.iter(|| {
            for (s, b) in &corpus {
                std::hint::black_box(world.render_math_uncached(s, *b).unwrap());
            }
        })
    });
    g.bench_function("corpus-2000-fresh-world", |bch| {
        bch.iter(|| {
            let w = TypstWorld::new(TypstOpts::default());
            for (s, b) in corpus.iter().take(200) {
                std::hint::black_box(w.render_math_uncached(s, *b).unwrap());
            }
        })
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
