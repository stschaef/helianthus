//! Every base-library and fixture entry parses; structural lints.

use std::path::Path;

use helia_base_tests::*;
use typst_syntax::{SyntaxNode, ast};

/// The base kinds (docs/manual/kinds.md).
const BASE_KINDS: &[&str] = &[
    "note",
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "proof",
    "example",
    "remark",
    "reference",
    "daily",
    "weekly",
    "journal",
    "todo",
    "widget",
    "extern-preamble",
    "index",
];

/// The base externs: (entry, extern names).
const BASE_EXTERNS: &[(&str, &[&str])] = &[
    ("latex", &["latex"]),
    ("katex", &["katex"]),
    ("graphviz", &["graphviz"]),
    ("shell", &["shell"]),
    ("python", &["python", "python-json"]),
    ("agda-check", &["agda-check"]),
    ("typst", &["typst"]),
];

/// Skeleton placeholders (docs/manual/kinds.md).
const PLACEHOLDERS: &[&str] = &["TITLE", "DATE", "DATETIME", "AUTHOR", "ID", "CURSOR"];

/// Functions of typst the evaluator rejects (docs/manual/language.md, "Rejected").
const REJECTED_CALLS: &[&str] =
    &["state", "counter", "measure", "place", "layout", "locate", "query", "bibliography", "plugin", "read", "page"];

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A skeleton with its placeholders substituted, as `helia new` would.
fn instantiate(sk: &str) -> String {
    sk.replace("$TITLE", "A title")
        .replace("$DATETIME", "2026-09-24T12:00:00")
        .replace("$DATE", "2026-09-24")
        .replace("$AUTHOR", "helia")
        .replace("$ID", "helia-0001")
        .replace("$CURSOR", "")
}

fn assert_all_parse(dir: &Path, min: usize) {
    let files = helia_files(dir);
    assert!(files.len() >= min, "expected at least {min} .hel files under {}, found {}", dir.display(), files.len());
    let mut failures = Vec::new();
    for f in &files {
        let src = read(f);
        for e in syntax_errors(&src) {
            failures.push(format!("{}:{e}", f.display()));
        }
        for (i, sk) in skeletons(&src).iter().enumerate() {
            if sk.lines().find(|l| !l.trim().is_empty()).is_some_and(|l| l.starts_with(char::is_whitespace)) {
                failures.push(format!(
                    "{} skeleton #{i}: indented (align the closing fence with the content)\n{sk}",
                    f.display()
                ));
            }
            for e in syntax_errors(&instantiate(sk)) {
                failures.push(format!("{} skeleton #{i}: {e}\n{sk}", f.display()));
            }
        }
    }
    assert!(failures.is_empty(), "syntax errors:\n{}", failures.join("\n"));
}

#[test]
fn base_entries_parse() {
    assert_all_parse(&base_entries(), BASE_KINDS.len() + BASE_EXTERNS.len());
}

#[test]
fn kind_fixtures_parse() {
    assert_all_parse(&repo_root().join("fixtures/kinds"), 5);
}

#[test]
fn base_fixtures_parse() {
    assert_all_parse(&repo_root().join("fixtures/base"), BASE_KINDS.len());
}

#[test]
fn every_base_kind_is_exported_under_its_name() {
    for k in BASE_KINDS {
        let p = base_entries().join(format!("{k}.hel"));
        let src = read(&p);
        assert!(src.contains(&format!("#let {k} = helia.kind(")), "{}: no `#let {k} = helia.kind(`", p.display());
        assert!(src.contains(&format!("name: \"{k}\"")), "{}: kind is not named {k:?}", p.display());
        if *k != "note" {
            assert!(src.contains("extends: \"note\""), "{}: base kinds extend note", p.display());
        }
    }
}

#[test]
fn every_base_extern_is_declared() {
    for (entry, names) in BASE_EXTERNS {
        let p = base_entries().join(format!("{entry}.hel"));
        let src = read(&p);
        for n in *names {
            assert!(src.contains(&format!("name: \"{n}\"")), "{}: extern {n:?} not declared", p.display());
        }
        assert!(src.contains("helia.extern("), "{}", p.display());
    }
}

#[test]
fn extern_commands_exist_in_base_bin() {
    for f in helia_files(&base_entries()) {
        let src = read(&f);
        let mut rest = src.as_str();
        while let Some(i) = rest.find("command: (\"") {
            rest = &rest[i + "command: (\"".len()..];
            let cmd = &rest[..rest.find('"').unwrap()];
            let script = base_bin().join(cmd);
            assert!(script.is_file(), "{}: command {cmd:?} has no script in base/bin", f.display());
        }
    }
}

#[test]
fn skeletons_apply_their_kind_and_use_known_placeholders() {
    for k in BASE_KINDS {
        let p = base_entries().join(format!("{k}.hel"));
        let src = read(&p);
        let sks = skeletons(&src);
        assert!(!sks.is_empty(), "{}: no skeletons", p.display());
        for sk in &sks {
            if *k != "note" {
                assert!(
                    sk.contains(&format!("#import \"@base/{k}\": {k}")),
                    "{}: skeleton does not import {k}:\n{sk}",
                    p.display()
                );
                assert!(sk.contains(&format!("#show: {k}")), "{}: skeleton does not apply {k}:\n{sk}", p.display());
            }
            assert!(sk.contains("$CURSOR"), "{}: skeleton has no $CURSOR:\n{sk}", p.display());
            for (i, _) in sk.match_indices('$') {
                let name: String = sk[i + 1..].chars().take_while(|c| c.is_ascii_uppercase()).collect();
                if !name.is_empty() {
                    assert!(PLACEHOLDERS.contains(&name.as_str()), "{}: unknown placeholder ${name}", p.display());
                }
            }
        }
    }
}

#[test]
fn base_layouts_do_not_use_raw_html() {
    for f in helia_files(&base_entries()) {
        let src = read(&f);
        assert!(
            !src.contains("helia.html("),
            "{}: base layouts must not use helia.html (refused under public)",
            f.display()
        );
    }
}

fn rejected_constructs(src: &str) -> Vec<String> {
    fn walk(n: &SyntaxNode, out: &mut Vec<String>) {
        if n.cast::<ast::Contextual>().is_some() {
            out.push("context".into());
        }
        if let Some(call) = n.cast::<ast::FuncCall>()
            && let ast::Expr::Ident(id) = call.callee()
            && REJECTED_CALLS.contains(&id.get().as_str())
        {
            out.push(format!("{}(..)", id.get()));
        }
        if let Some(set) = n.cast::<ast::SetRule>()
            && let ast::Expr::Ident(id) = set.target()
            && !["heading", "enum", "list", "raw", "text", "document"].contains(&id.get().as_str())
        {
            out.push(format!("set {}", id.get()));
        }
        for c in n.children() {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(&typst_syntax::parse(src), &mut out);
    // Names the file defines itself (e.g. a widget mount called `counter`) shadow typst's.
    out.retain(|c| !c.strip_suffix("(..)").is_some_and(|n| src.contains(&format!("#let {n}("))));
    out
}

#[test]
fn no_constructs_the_evaluator_rejects() {
    let mut files = helia_files(&base_entries());
    files.extend(helia_files(&repo_root().join("fixtures/kinds")));
    files.extend(helia_files(&repo_root().join("fixtures/base")));
    let mut bad = Vec::new();
    for f in files {
        // The PDF preamble is raw typst for the embedded engine, not an entry:
        // raw blocks are not walked as code, so `#set page` inside them is fine.
        for c in rejected_constructs(&read(&f)) {
            bad.push(format!("{}: {c}", f.display()));
        }
    }
    assert!(bad.is_empty(), "unsupported constructs:\n{}", bad.join("\n"));
}

#[test]
fn rules_file_documents_every_derived_relation() {
    let rules = read(&repo_root().join("base/rules.dl"));
    for rel in ["backlink", "ancestor", "related", "orphan"] {
        assert!(rules.contains(&format!("\n{rel} ?")), "base/rules.dl does not define {rel}");
        assert!(rules.contains(&format!("% {rel}(")), "base/rules.dl does not document {rel}");
    }
}

#[test]
fn syntax_errors_are_reported() {
    assert!(!syntax_errors("#let x = (").is_empty());
    assert!(syntax_errors("#let x = (1, 2)\n= Heading\n").is_empty());
    assert_eq!(
        skeletons("#let s = ```\n  #helia.meta(title: [x])\n  ```"),
        vec!["#helia.meta(title: [x])".to_string()]
    );
}
