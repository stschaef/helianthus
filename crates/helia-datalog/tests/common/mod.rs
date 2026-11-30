//! Shared test helpers.

pub mod synth;

use std::path::PathBuf;

use helia_core::{Date, Diagnostic, Hash, Rows};
use helia_datalog::{Engine, FactStore, textfmt};

pub const RULES_DL: &str = include_str!("../data/rules.dl");

pub fn today() -> Date {
    Date::new(2026, 9, 24).unwrap()
}

/// Engine with the draft base prelude loaded.
pub fn engine() -> Engine {
    let mut e = Engine::new();
    e.define_rules(Hash::of(RULES_DL.as_bytes()), RULES_DL).expect("rules.dl is valid");
    e
}

pub fn store(facts: &str) -> FactStore {
    textfmt::parse_facts(facts).expect("valid facts").into_iter().collect()
}

pub fn run(e: &Engine, s: &FactStore, q: &str) -> Result<Rows, Diagnostic> {
    e.run(s, q, None, today())
}

/// Rows rendered as `a b | c d` lines for compact table-driven assertions.
pub fn flat(rows: &Rows) -> Vec<String> {
    rows.rows.iter().map(|r| r.iter().map(textfmt::format_term).collect::<Vec<_>>().join(" ")).collect()
}

pub fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn sample_dir() -> PathBuf {
    workspace_root().join("fixtures/queries/sample")
}

/// All sample queries: (name, source), sorted by name.
pub fn sample_queries() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = std::fs::read_dir(sample_dir())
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
