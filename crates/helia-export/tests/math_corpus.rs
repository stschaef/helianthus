//! The typst-math → TeX translator.
//!
//! - `math-corpus.tsv`: typst <TAB> expected TeX (or `!untranslatable
//!   <reason>`), at least 150 formulas.
//! - Round trips with helia-texmath's TeX → typst translator, over
//!   `fixtures/texmath/math-corpus.tsv` and every formula of the real
//!   project's Forester build (`fixtures/forest-real/_forester`): TeX₀ →
//!   typst₁ → TeX₁ → typst₂ → TeX₂ must reach a fixpoint (TeX₁ = TeX₂), and
//!   TeX₁ is compared with TeX₀ after normalization.
//! - With pdflatex (`$PATH` / `$HELIA_TEX_BIN`), every translated formula of
//!   the corpus compiles in one document.

use crate::common;

use std::path::Path;

use helia_export::math::{typst_to_tex, typst_to_tex_display};

fn corpus() -> Vec<(usize, String, Result<String, String>)> {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/math-corpus.tsv")).unwrap();
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.starts_with('#') && !l.trim().is_empty())
        .map(|(i, l)| {
            let (typ, tex) = l.split_once('\t').unwrap_or_else(|| panic!("line {}: no tab", i + 1));
            let exp = match tex.strip_prefix("!untranslatable ") {
                Some(r) => Err(r.to_string()),
                None => Ok(tex.to_string()),
            };
            (i + 1, typ.to_string(), exp)
        })
        .collect()
}

#[test]
fn corpus_is_large_enough() {
    let c = corpus();
    assert!(c.len() >= 150, "{}", c.len());
    assert!(c.iter().filter(|c| c.2.is_err()).count() >= 3);
}

#[test]
fn corpus_translations_match() {
    let mut bad = Vec::new();
    for (line, typ, exp) in corpus() {
        let got = typst_to_tex(&typ).map(|t| t.tex).map_err(|e| e.reason);
        let ok = match (&got, &exp) {
            (Ok(g), Ok(e)) => g == e,
            (Err(g), Err(e)) => g.contains(e.as_str()),
            _ => false,
        };
        if !ok {
            bad.push(format!("line {line}: {typ:?}\n  expected {exp:?}\n  got      {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn display_wraps_multiline() {
    let t = typst_to_tex_display("f(x) &= (x + 1)^2 \\ &= x^2 + 2x + 1").unwrap();
    assert_eq!(t.tex, "\\begin{aligned}\nf(x) & = (x + 1)^2 \\\\\n& = x^2 + 2x + 1\n\\end{aligned}");
    let g = typst_to_tex_display("a \\ b").unwrap();
    assert!(g.tex.starts_with("\\begin{gathered}"));
    assert_eq!(typst_to_tex_display("x").unwrap().tex, "x");
}

/// Normalize TeX for loose comparison: drop spaces and grouping braces,
/// unify synonyms helia-texmath and this translator spell differently.
fn norm(s: &str) -> String {
    let mut s = s.to_string();
    for (a, b) in [
        ("\\colonequals", "\\coloneqq"),
        ("\\mathopen{}", ""),
        ("\\mathclose{}", ""),
        ("\\le ", "\\leq "),
        ("\\ge ", "\\geq "),
        ("\\to", "\\rightarrow"),
        ("\\rightarrow", "→"),
        ("\\lvert", "|"),
        ("\\rvert", "|"),
        ("\\vert", "|"),
        ("\\land", "\\wedge"),
        ("\\lor", "\\vee"),
        ("\\lnot", "\\neg"),
        ("\\ne ", "\\neq "),
        ("\\dots", "\\ldots"),
        ("\\ldotss", "\\ldots"),
        ("~", "\\ "),
        ("\\left", ""),
        ("\\right", ""),
        ("\\texttt", "\\mathtt"),
        ("\\textsf", "\\mathsf"),
        ("\\mathrm", "\\text"),
        ("\\textrm", "\\text"),
        ("\\operatorname", "\\text"),
    ] {
        s = s.replace(a, b);
    }
    s.chars().filter(|c| !c.is_whitespace() && *c != '{' && *c != '}').collect()
}

struct Trip {
    total: usize,
    typst_ok: usize,
    fixpoint: usize,
    loose_equal: usize,
    failures: Vec<String>,
}

fn round_trip(formulas: &[String]) -> Trip {
    let m = helia_texmath::MacroTable::new();
    let mut t = Trip { total: 0, typst_ok: 0, fixpoint: 0, loose_equal: 0, failures: vec![] };
    for tex0 in formulas {
        let Ok(typ1) = helia_texmath::tex_to_typst(tex0, &m) else { continue };
        t.total += 1;
        let tex1 = match typst_to_tex_display(&typ1) {
            Ok(x) => x.tex,
            Err(e) => {
                t.failures.push(format!("typst→tex failed ({}): {tex0:?} → {typ1:?}", e.reason));
                continue;
            }
        };
        t.typst_ok += 1;
        let Ok(typ2) = helia_texmath::tex_to_typst(&tex1, &m) else {
            t.failures.push(format!("tex₁ not re-translatable: {tex0:?} → {typ1:?} → {tex1:?}"));
            continue;
        };
        match typst_to_tex_display(&typ2) {
            Ok(x) if strip_ws(&x.tex) == strip_ws(&tex1) => t.fixpoint += 1,
            Ok(x) => t.failures.push(format!(
                "no fixpoint: {tex0:?}\n  typst₁ {typ1:?}\n  tex₁ {tex1:?}\n  typst₂ {typ2:?}\n  tex₂ {:?}",
                x.tex
            )),
            Err(e) => t.failures.push(format!("typst₂ failed ({}): {typ2:?}", e.reason)),
        }
        if norm(&tex1) == norm(tex0) {
            t.loose_equal += 1;
        }
    }
    t
}

fn report(name: &str, t: &Trip) {
    eprintln!(
        "{name}: {} formulas, {} translated back, {} at a fixpoint, {} equal to the source after normalization",
        t.total, t.typst_ok, t.fixpoint, t.loose_equal
    );
}

#[test]
fn round_trip_texmath_corpus() {
    let p = helia_testing::workspace_root().join("fixtures/texmath/math-corpus.tsv");
    let text = std::fs::read_to_string(p).unwrap();
    let formulas: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split_once('\t').filter(|(_, e)| !e.starts_with("!katex")).map(|(t, _)| t.to_string()))
        .collect();
    let t = round_trip(&formulas);
    report("fixtures/texmath/math-corpus.tsv", &t);
    assert!(t.total >= 100);
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

/// Every TeX formula of the real project (Forester's XML output, after macro
/// expansion).
fn forester_formulas() -> Vec<String> {
    let dir = helia_testing::workspace_root().join("fixtures/forest-real/_forester");
    let re =
        regex_lite::Regex::new(r#"(?s)<fr:tex display="(?:inline|block)"><!\[CDATA\[(.*?)\]\]></fr:tex>"#).unwrap();
    let mut out = std::collections::BTreeSet::new();
    let Ok(rd) = std::fs::read_dir(dir.as_std_path()) else { return vec![] };
    for e in rd.flatten() {
        let Ok(x) = std::fs::read_to_string(e.path().join("index.xml")) else { continue };
        for c in re.captures_iter(&x) {
            out.insert(c[1].to_string());
        }
    }
    out.into_iter().collect()
}

#[test]
fn round_trip_real_forest() {
    let formulas = forester_formulas();
    if formulas.is_empty() {
        eprintln!("no Forester output; skipping");
        return;
    }
    let t = round_trip(&formulas);
    report("real project", &t);
    assert!(t.total >= 200, "{}", t.total);
    assert!(t.failures.is_empty(), "{}", t.failures.join("\n"));
}

#[test]
fn corpus_compiles_with_pdflatex() {
    if common::pdflatex().is_none() {
        eprintln!("pdflatex not found (set HELIA_TEX_BIN); skipping");
        return;
    }
    let mut body = String::new();
    let mut project = forester_formulas();
    project.truncate(2000);
    let m = helia_texmath::MacroTable::new();
    let mut sources: Vec<String> = corpus().into_iter().filter(|c| c.2.is_ok()).map(|c| c.1).collect();
    sources.extend(project.iter().filter_map(|t| helia_texmath::tex_to_typst(t, &m).ok()));
    for s in &sources {
        let Ok(t) = typst_to_tex_display(s) else { continue };
        // Raw Unicode (よ) needs lualatex; optional packages may be missing.
        if !t.tex.is_ascii() || t.tex.contains("cancel") || t.tex.contains("\\mathscr") {
            continue;
        }
        body.push_str(&format!("\\[\n{}\n\\]\n", t.tex));
    }
    let doc = format!(
        "\\documentclass{{article}}\n\\usepackage[T1]{{fontenc}}\n\\usepackage{{{},amsthm,graphicx}}\n{}\\begin{{document}}\n{body}\\end{{document}}\n",
        helia_export::math::LATEX_PACKAGES.join(","),
        helia_export::math::LATEX_PROVIDES
    );
    if let Err(log) = common::compile_latex(&doc, &Default::default(), None) {
        let tail: Vec<&str> = log.lines().rev().take(30).collect();
        panic!("{}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"));
    }
}

fn strip_ws(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
