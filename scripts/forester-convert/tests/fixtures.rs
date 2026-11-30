//! Fixture `.tree` files for every converted construct, with checked-in
//! expected `.hel` output (`tests/cases/<name>.hel`).
//!
//! Set `HELIA_BLESS=1` to rewrite the expected files after reviewing a change.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use forester_convert::{ConvertCtx, convert_tree_full, typst_parse_errors};

fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cases")
}

fn sources() -> HashMap<String, String> {
    let mut m = HashMap::new();
    for e in std::fs::read_dir(cases_dir()).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "tree") {
            let id = p.file_stem().unwrap().to_str().unwrap().to_string();
            m.insert(id, std::fs::read_to_string(&p).unwrap());
        }
    }
    m
}

fn ctx(sources: &HashMap<String, String>) -> ConvertCtx {
    let mut ctx = ConvertCtx::new(sources.clone());
    ctx.macro_trees.insert("fixture-macros".into());
    ctx.macro_trees.insert("fixture-preamble".into());
    ctx
}

/// All entries of one tree, joined with headers.
fn render(id: &str, sources: &HashMap<String, String>) -> (String, forester_convert::TreeOutput) {
    let ctx = ctx(sources);
    let out = convert_tree_full(id, &sources[id], &ctx).unwrap();
    let mut s = String::new();
    for (k, (eid, text)) in out.entries.iter().enumerate() {
        if k > 0 || out.entries.len() > 1 {
            s.push_str(&format!("// ==== entry {eid}.hel ====\n"));
        }
        s.push_str(text);
    }
    (s, out)
}

#[test]
fn fixtures_match_expected() {
    let srcs = sources();
    let bless = std::env::var_os("HELIA_BLESS").is_some();
    let mut ids: Vec<&String> = srcs.keys().collect();
    ids.sort();
    let mut failures = Vec::new();
    for id in ids {
        let (got, _) = render(id, &srcs);
        let path = cases_dir().join(format!("{id}.hel"));
        if bless {
            std::fs::write(&path, &got).unwrap();
            continue;
        }
        let want = std::fs::read_to_string(&path).unwrap_or_default();
        if got != want {
            failures.push(format!("--- {id}.hel: expected\n{want}\n--- got\n{got}"));
        }
    }
    assert!(failures.is_empty(), "fixture mismatches (HELIA_BLESS=1 to update):\n{}", failures.join("\n"));
}

#[test]
fn every_fixture_entry_parses() {
    let srcs = sources();
    let ctx = ctx(&srcs);
    for (id, src) in &srcs {
        let out = convert_tree_full(id, src, &ctx).unwrap();
        for (eid, text) in &out.entries {
            let errs = typst_parse_errors(text);
            assert!(errs.is_empty(), "{eid}: {errs:?}\n{text}");
        }
    }
}

#[test]
fn untranslatable_math_is_flagged() {
    let srcs = sources();
    let (text, out) = render("math", &srcs);
    let reasons: Vec<&str> = out.stats.flagged.iter().map(|f| f.reason.as_str()).collect();
    assert_eq!(out.stats.flagged.len(), 2, "{reasons:?}");
    assert!(reasons.iter().any(|r| r.contains("tikzcd")));
    assert!(text.contains("#import \"@base/katex\": katex"));
    assert!(text.contains("\"migrate-math\""));
    assert!(text.contains("#tex(\"\\\\begin {tikzcd}"), "{text}");
    assert!(text.contains("#katex(\"\\\\color {red} x\")"), "{text}");
    assert!(text.contains("#import \"@base/latex\": tex"));
    assert!(out.stats.flagged.iter().all(|f| f.tree == "math" && f.line > 0));
}

#[test]
fn subtrees_are_split() {
    let srcs = sources();
    let (_, out) = render("subtree", &srcs);
    let ids: Vec<String> = out.entries.iter().map(|(i, _)| i.to_string()).collect();
    assert_eq!(ids, vec!["subtree", "subtree-named", "subtree-1", "subtree-2", "subtree-3"]);
    let root = &out.entries[0].1;
    assert!(root.contains("#helia.transclude(\"subtree-named\")"));
    assert!(root.contains("#helia.transclude(\"subtree-1\")"));
    let proof = &out.entries.iter().find(|(i, _)| i.as_str() == "subtree-3").unwrap().1;
    assert!(proof.contains("#show: proof"), "{proof}");
    // Anonymous subtrees inherit author and date.
    assert!(out.entries[2].1.contains("author: \"stevenschaefer\""));
}

#[test]
fn status_becomes_todo_field() {
    let srcs = sources();
    let (a, _) = render("todo", &srcs);
    assert!(a.contains("#show: todo") && a.contains("status: \"in-progress\"") && a.contains("due: \"2026-10-01\""));
    assert!(a.contains("priority: \"high\""));
    let (b, _) = render("todo-meta", &srcs);
    assert!(b.contains("#show: todo") && b.contains("status: \"done\"") && b.contains("visibility: \"private\""));
}

#[test]
fn queries_convert_to_the_helia_dialect() {
    let srcs = sources();
    let (q, _) = render("query", &srcs);
    assert!(q.contains("tag ?X \"todo\",\n  kind ?X \"definition\",\n  not tag ?X \"icebox\""), "{q}");
    assert!(q.contains("active ?X <- tag ?X \"urgent\""));
    assert!(q.contains("link ?X \"markup\"") && q.contains("limit 5"));
    assert!(q.contains("meta ?X \"taxon\" \"person\""));
}

#[test]
fn macro_entries_export_functions() {
    let srcs = sources();
    let (m, _) = render("fixture-macros", &srcs);
    assert!(m.contains("#let prn(x) = [$lr(( #x ))$]"), "{m}");
    assert!(m.contains("#let lto(a, b) = [$#a scripts(⊸)_L #b$]"), "{m}");
    assert!(m.contains("#let inv = [$\"\"^(- 1)$]"), "{m}");
    assert!(m.contains("#let citek(uid) = [#helia.link(uid)"), "{m}");
    // Macros that create subtrees or put a parameter in raw LaTeX stay comments.
    assert!(m.contains("// \\proof (not converted"));
    assert!(m.contains("// \\tikzfig (not converted"));
    let (u, _) = render("math", &srcs);
    assert!(u.contains("#import \"fixture-macros\": *"));
}

#[test]
fn convert_tree_rejects_bad_syntax() {
    let ctx = ConvertCtx::new(HashMap::new());
    let err = forester_convert::convert_tree("bad", "\\p{unclosed", &ctx).unwrap_err();
    assert_eq!(err.code, helia_core::codes::E_SYNTAX);
}
