//! The formulas of helia-texmath's math corpus (`fixtures/texmath/math-corpus.tsv`
//! in the repository root) that fall back to `katex`, through the converter.
//! The translations themselves are tested in `crates/helia-texmath`.

use std::collections::HashMap;
use std::path::Path;

use forester_convert::{ConvertCtx, convert_tree_full, typst_parse_errors};

/// The TeX of every corpus line expected to fall back (`!katex reason`).
fn flagged_corpus() -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/texmath/math-corpus.tsv");
    let text = std::fs::read_to_string(p).unwrap();
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let (tex, exp) = l.split_once('\t').unwrap_or_else(|| panic!("line {}: no tab", i + 1));
        if exp.starts_with("!katex ") {
            out.push(tex.to_string());
        }
    }
    out
}

/// Flagged formulas become `katex` calls in converted entries, the entry is
/// tagged `migrate-math`, and every site is in the report.
#[test]
fn flagged_formulas_fall_back_and_are_reported() {
    let flagged = flagged_corpus();
    assert!(flagged.len() >= 5, "{}", flagged.len());
    let mut body = String::from("\\title{Flagged}\n");
    for tex in &flagged {
        body.push_str(&format!("\\p{{#{{{tex}}}}}\n"));
    }
    let ctx = ConvertCtx::new(HashMap::new());
    let out = convert_tree_full("flagged", &body, &ctx).unwrap();
    assert_eq!(out.stats.flagged.len(), flagged.len());
    let text = &out.entries[0].1;
    assert!(typst_parse_errors(text).is_empty(), "{text}");
    assert!(text.contains("\"migrate-math\""));
    for (k, f) in out.stats.flagged.iter().enumerate() {
        assert_eq!(f.line as usize, k + 2);
    }
}
