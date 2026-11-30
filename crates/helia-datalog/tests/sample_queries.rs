//! T4: sample queries in the new dialect (`fixtures/queries/sample/*.dl`),
//! covering the shapes a real project uses (tag, kind and status filters,
//! local rules, negation, aggregates, date arithmetic, ordering, limits), run
//! against an invented fact set (`fixtures/queries/sample/sample.facts`) with
//! the base prelude. Expected rows are insta snapshots, reviewed by hand.

use crate::common;

use common::*;
use helia_datalog::textfmt;

#[test]
fn sample_queries_snapshot() {
    let facts = std::fs::read_to_string(sample_dir().join("sample.facts")).unwrap();
    let store = store(&facts);
    let engine = engine();
    let queries = sample_queries();
    assert_eq!(queries.len(), 30, "one fixture per sample query");
    for (name, src) in queries {
        let rows = run(&engine, &store, &src).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut settings = insta::Settings::clone_current();
        settings.set_snapshot_suffix(name.clone());
        settings.set_description(src.clone());
        settings.set_prepend_module_to_snapshot(false);
        settings.bind(|| insta::assert_snapshot!("sample", textfmt::format_rows(&rows)));
    }
}

#[test]
fn sample_queries_on_synthetic_project() {
    let store: helia_datalog::FactStore = synth::project(700).into_iter().collect();
    let engine = engine();
    let mut nonempty = 0;
    for (name, src) in sample_queries() {
        let rows = run(&engine, &store, &src).unwrap_or_else(|e| panic!("{name}: {e}"));
        if !rows.is_empty() {
            nonempty += 1;
        }
    }
    // The synthetic vocabulary matches the sample one closely enough that
    // almost every query has answers.
    assert!(nonempty >= 20, "only {nonempty} queries had answers");
}
