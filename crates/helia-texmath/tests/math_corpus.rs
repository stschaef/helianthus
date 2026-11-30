//! The math translation corpus (`fixtures/texmath/math-corpus.tsv`).

use std::path::Path;

use helia_texmath::{MacroTable, tex_to_typst};

fn typst_parse_errors(src: &str) -> Vec<String> {
    let root = typst_syntax::parse(src);
    let (errors, _) = root.errors_and_warnings();
    errors.into_iter().map(|e| e.message.to_string()).collect()
}

struct Case {
    line: usize,
    tex: String,
    expected: Result<String, String>,
}

fn corpus() -> Vec<Case> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/texmath/math-corpus.tsv");
    let text = std::fs::read_to_string(p).unwrap();
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let (tex, exp) = l.split_once('\t').unwrap_or_else(|| panic!("line {}: no tab", i + 1));
        let expected = match exp.strip_prefix("!katex ") {
            Some(r) => Err(r.to_string()),
            None => Ok(exp.to_string()),
        };
        out.push(Case { line: i + 1, tex: tex.to_string(), expected });
    }
    out
}

#[test]
fn corpus_has_at_least_100_formulas() {
    let c = corpus();
    assert!(c.len() >= 100, "{}", c.len());
    assert!(c.iter().filter(|c| c.expected.is_err()).count() >= 5);
}

#[test]
fn corpus_translations_match() {
    let m = MacroTable::new();
    let mut bad = Vec::new();
    for c in corpus() {
        let got = tex_to_typst(&c.tex, &m).map_err(|e| e.reason);
        let ok = match (&got, &c.expected) {
            (Ok(g), Ok(e)) => g == e,
            (Err(g), Err(e)) => g.contains(e.as_str()),
            _ => false,
        };
        if !ok {
            bad.push(format!("line {}: {:?}\n  expected {:?}\n  got      {:?}", c.line, c.tex, c.expected, got));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn translated_formulas_parse_as_typst_math() {
    for c in corpus() {
        if let Ok(e) = &c.expected {
            for doc in [format!("${e}$"), format!("$ {e} $"), format!("#helia.meta(title: [${e}$])")] {
                let errs = typst_parse_errors(&doc);
                assert!(errs.is_empty(), "line {}: {doc}: {errs:?}", c.line);
            }
        }
    }
}

/// When the typst CLI is installed, every translated formula also compiles
/// (catches unknown symbol names, which parse fine). Skipped otherwise.
#[test]
fn translated_formulas_compile_with_typst_cli() {
    let Ok(status) = std::process::Command::new("typst").arg("--version").output() else {
        eprintln!("typst CLI not found; skipping");
        return;
    };
    if !status.status.success() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut doc = String::new();
    for c in corpus() {
        if let Ok(e) = &c.expected {
            doc.push_str(&format!("$ {e} $\n\n"));
        }
    }
    let src = dir.path().join("corpus.typ");
    std::fs::write(&src, doc).unwrap();
    let out = std::process::Command::new("typst")
        .arg("compile")
        .arg(&src)
        .arg(dir.path().join("corpus.pdf"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}
