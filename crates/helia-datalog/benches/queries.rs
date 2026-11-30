//! T13: all sample queries against a deterministic ~700-entry
//! synthetic fact set, with the base prelude. Threshold: well under 100 ms
//! for the whole batch.

use std::hint::black_box;
use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};
use helia_core::{Date, Hash};
use helia_datalog::{Engine, FactStore};

#[path = "../tests/common/synth.rs"]
mod synth;

const RULES_DL: &str = include_str!("../tests/data/rules.dl");

fn queries() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/queries/sample");
    let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
        .expect("fixtures/queries/sample")
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.extension()? == "dl")
                .then(|| (p.file_stem().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap()))
        })
        .collect();
    out.sort();
    out
}

fn setup() -> (Engine, FactStore, Vec<(String, String)>) {
    let mut engine = Engine::new();
    engine.define_rules(Hash::of(RULES_DL.as_bytes()), RULES_DL).unwrap();
    let store: FactStore = synth::project(700).into_iter().collect();
    (engine, store, queries())
}

fn bench(c: &mut Criterion) {
    let (engine, store, queries) = setup();
    let today = Date::new(2026, 9, 24).unwrap();
    assert_eq!(queries.len(), 30);
    c.bench_function("sample_queries_all_700", |b| {
        b.iter(|| {
            for (_, q) in &queries {
                black_box(engine.run(&store, q, None, today).unwrap());
            }
        })
    });
    c.bench_function("sample_queries_all_700_cold_cache", |b| {
        b.iter(|| {
            engine.clear_cache();
            for (_, q) in &queries {
                black_box(engine.run(&store, q, None, today).unwrap());
            }
        })
    });
    // 700 per-entry `related` queries (one per page) share one evaluation.
    let ids: Vec<String> = (0..700).map(|i| format!("ex-{i:04X}")).collect();
    c.bench_function("related_per_entry_x700", |b| {
        b.iter(|| {
            for id in &ids {
                let q = format!("?Y -: related \"{id}\" ?Y");
                black_box(engine.run(&store, &q, None, today).unwrap());
            }
        })
    });
    c.bench_function("sample_queries_memo_keys_700", |b| {
        b.iter(|| {
            for (_, q) in &queries {
                black_box(engine.memo_key(&store, q, today).unwrap());
            }
        })
    });
    let mut g = c.benchmark_group("prelude_700");
    for q in ["?X -: orphan ?X", "?A, ?B -: ancestor ?A ?B", "?A, ?B -: related ?A ?B", "?T, ?F -: backlink ?T ?F"] {
        g.bench_function(q, |b| {
            b.iter(|| {
                engine.clear_cache();
                black_box(engine.run(&store, q, None, today).unwrap())
            })
        });
    }
    g.finish();
    c.bench_function("store_build_700", |b| {
        let facts = synth::project(700);
        b.iter(|| black_box(facts.iter().cloned().collect::<FactStore>()))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
