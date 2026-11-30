//! Literate programming end to end on `fixtures/literate`: chunk facts,
//! tangling (output and `Project::tangle`), only-changed writes, line
//! directives and detangling, tangle diagnostics with spans, runner pages,
//! and, when Agda is installed, type-checking, semantic highlighting and
//! error mapping. Tools that are missing make the corresponding test pass
//! with a note (Agda: `agda` on PATH or `HELIA_AGDA`).

use std::process::Command;

use camino::Utf8Path;
use helia_build::{Project, TangleRequest};
use helia_core::{EntryId, Term};

fn have_agda() -> bool {
    let a = std::env::var("HELIA_AGDA").unwrap_or_else(|_| "agda".into());
    Command::new(a).arg("--version").output().is_ok_and(|o| o.status.success())
}

fn read(p: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

fn open(root: &Utf8Path) -> Project {
    Project::open(root).unwrap()
}

const GREET: &str = "module Greet where

open import Agda.Builtin.Nat
open import Agda.Builtin.String
open import Agda.Builtin.Unit
open import Agda.Builtin.IO
open import Agda.Builtin.Bool

postulate putStrLn : String → IO ⊤
{-# COMPILE JS putStrLn = s => cb => { process.stdout.write(s + \"\\n\"); cb(0); } #-}

postulate showNat : Nat → String
{-# COMPILE JS showNat = n => n.toString() #-}

greet : Nat → String
greet n = primStringAppend \"hello, \" (primStringAppend (showNat n) \"!\")

double : Nat → Nat
double zero = zero
double (suc n) = suc (suc (double n))

main : IO ⊤
main = putStrLn (greet (double 21))
";

#[test]
fn facts_output_and_runner_pages() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = open(&root);
    let r = f.build(Some("public"));
    // Without zig the C runner's build step fails, and without Agda the Agda
    // runner's (a diagnostic; the page renders).
    let agda = have_agda();
    let errs: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.is_error())
        .filter(|d| !d.diagnostic.message.contains("c-wasm"))
        .filter(|d| agda || !d.diagnostic.message.contains("agda-js"))
        .map(|d| f.render_diagnostic(d))
        .collect();
    assert!(errs.is_empty(), "{errs:#?}");

    // Facts.
    let facts = f.entry_facts(&EntryId::new("lit-0001")).unwrap();
    let chunk: Vec<_> = facts.iter().filter(|x| x.relation.as_str() == "chunk").collect();
    assert_eq!(chunk.len(), 2, "{chunk:#?}");
    assert_eq!(chunk.iter().filter_map(|x| x.args.get(1).and_then(Term::as_text)).collect::<Vec<_>>().len(), 2);
    assert!(chunk.iter().any(|x| x.args.get(3).and_then(Term::as_text) == Some("Greet.agda")));
    let refs: Vec<&str> = facts
        .iter()
        .filter(|x| x.relation.as_str() == "chunk-ref")
        .filter_map(|x| x.args.get(2).and_then(Term::as_text))
        .collect();
    assert_eq!(refs, vec!["double", "imports", "io"]);
    let body = facts.iter().find(|x| x.relation.as_str() == "chunk-body").unwrap();
    // chunk-body(entry, hash, anchor, line, after, text): the first code line of the file chunk is line 11.
    assert_eq!(body.args.get(3), Some(&Term::Int(11)), "{body:?}");

    // The tangled tree is part of the site.
    let out = root.join("output/public");
    assert_eq!(read(out.join("tangle/Greet.agda")), GREET);
    let sh = read(out.join("tangle/bin/count.sh"));
    assert!(sh.contains("# helia:begin lit-0005 chunk-lit-0005-bin-count-sh "), "{sh}");
    let sh_plain: Vec<&str> = sh.lines().filter(|l| !l.trim_start().starts_with("# helia:")).collect();
    assert_eq!(sh_plain, vec!["#!/bin/sh", "set -eu", "echo \"counting $1\"", "echo \"lines: $(wc -l < \"$1\")\""]);
    let index = read(out.join("tangle/index.html"));
    for file in ["Greet.agda", "fib.js", "shout.c", "bin/count.sh"] {
        assert!(index.contains(&format!("href=\"{file}\"")), "{file} in {index}");
    }
    assert!(index.contains("href=\"../lit-0002.html#chunk-lit-0002-double\""), "{index}");

    // Chunk rendering: header, anchors, noweb links across entries.
    let p1 = read(out.join("lit-0001.html"));
    assert!(p1.contains("id=\"chunk-lit-0001-greet-agda\""));
    assert!(p1.contains("href=\"lit-0002.html#chunk-lit-0002-double\""), "noweb ref links to the defining entry");
    let p2 = read(out.join("lit-0002.html"));
    assert!(p2.contains("continues"), "the second piece of ⟨imports⟩ links back");
    assert!(p2.contains("used in"));

    // Runners: script tags only where a runner is mounted.
    assert!(p1.contains("data-widget=\"helia-runner\""));
    assert!(p1.contains("\"helia-runner\":\"widgets/helia-runner-"), "manifest entry");
    let p3 = read(out.join("lit-0003.html"));
    assert!(p3.contains("data-widget=\"helia-runner\"") && p3.contains("&quot;engine&quot;:&quot;js&quot;"));
    assert!(p3.contains("&quot;autorun&quot;:true"));
    let p6 = read(out.join("lit-0006.html"));
    assert!(!p6.contains("helia-runner"), "no runner scripts on pages without runners");
    assert!(p6.contains("Greet.agda"), "tangled-files() lists the files");
    let bundle = std::fs::read_dir(out.join("widgets"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("helia-runner-"))
        .expect("helia-runner bundle");
    let js = read(bundle.path());
    assert!(js.contains("heliaRunnerWorker") && !js.contains("__HELIA_RUNNER_WORKER__"));
}

#[test]
fn tangle_writes_only_changed_files() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = open(&root);
    let r = f.tangle(&TangleRequest::default());
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    assert_eq!(r.out, root.join("tangle"));
    assert_eq!((r.written, r.unchanged), (4, 0));
    assert_eq!(read(root.join("tangle/Greet.agda")), GREET);
    let fib = read(root.join("tangle/fib.js"));
    assert!(fib.contains("// helia:begin lit-0003 chunk-lit-0003-fib "), "line directives on for js");
    assert!(fib.contains("  console.log(`fib(${i}) = ${fib(i)}`);"), "indentation of <<print>>: {fib}");

    let t_agda = std::fs::metadata(root.join("tangle/Greet.agda")).unwrap().modified().unwrap();
    let r = f.tangle(&TangleRequest::default());
    assert_eq!((r.written, r.unchanged), (0, 4));

    // Edit one chunk: only its file is rewritten.
    let p = root.join("entries/lit-0003.hel");
    std::fs::write(&p, read(&p).replace("0n, 1n", "0n, 1n /* seeds */")).unwrap();
    f.apply_changes(&[&p]);
    let r = f.tangle(&TangleRequest::default());
    assert_eq!((r.written, r.unchanged), (1, 3));
    assert_eq!(r.files.iter().find(|x| x.status == "written").unwrap().path, "fib.js");
    assert_eq!(std::fs::metadata(root.join("tangle/Greet.agda")).unwrap().modified().unwrap(), t_agda);

    // Selected files, dry run, other directory.
    let r = f.tangle(&TangleRequest {
        out: Some("elsewhere".into()),
        files: vec!["shout.c".into()],
        dry_run: true,
        ..Default::default()
    });
    assert_eq!(r.files.len(), 1);
    assert_eq!(r.files[0].status, "dry-run");
    assert!(!root.join("elsewhere").exists());
}

#[test]
fn line_directives_and_detangle() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = open(&root);
    let r = f.tangle(&TangleRequest { line_directives: Some(true), ..Default::default() });
    assert_eq!(r.errors, 0);
    let path = root.join("tangle/Greet.agda");
    let text = read(&path);
    assert!(text.starts_with("-- helia:begin lit-0001 chunk-lit-0001-greet-agda 11\nmodule Greet where\n"), "{text}");
    // Edit a line that comes from lit-0002 and one from lit-0001.
    let edited = text
        .replace("double (suc n) = suc (suc (double n))", "double (suc n) = suc (suc (double n)) -- by recursion")
        .replace("main = putStrLn (greet (double 21))", "main = putStrLn (greet (double 20))");
    std::fs::write(&path, edited).unwrap();
    let d = f.detangle(&path, false);
    assert_eq!(d.errors, 0, "{:#?}", d.diagnostics);
    let mut ids: Vec<&str> = d.entries.iter().map(|e| e.entry.as_str()).collect();
    ids.sort();
    assert_eq!(ids, vec!["lit-0001", "lit-0002"]);
    assert!(
        read(root.join("entries/lit-0002.hel")).contains("double (suc n) = suc (suc (double n)) -- by recursion\n```]")
    );
    assert!(read(root.join("entries/lit-0001.hel")).contains("main = putStrLn (greet (double 20))\n```]"));
    // The project picked up the edit: tangling again reproduces the edited file.
    let r = f.tangle(&TangleRequest { line_directives: Some(true), ..Default::default() });
    assert_eq!(r.unchanged, 4, "{:#?}", r.files);

    // Without directives there is nothing to detangle.
    f.tangle(&TangleRequest { line_directives: Some(false), ..Default::default() });
    let d = f.detangle(&path, true);
    assert!(d.errors > 0);
    assert_eq!(d.diagnostics[0].diagnostic.code, "E-DETANGLE");
}

#[test]
fn tangle_diagnostics_have_spans() {
    let _tools = crate::tools::real();
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    std::fs::write(
        root.join("entries/bad-0001.hel"),
        "#import \"@base/literate\": chunk\n\
         #chunk(file: \"bad.py\")[```python\nprint(1)\n<<nope>>\n<<loop>>\n```]\n\
         #chunk(name: \"loop\")[```python\n<<loop>>\n```]\n\
         #chunk(name: \"double\")[```python\nclash\n```]\n\
         #chunk(name: \"x\")[no raw block here]\n",
    )
    .unwrap();
    let mut f = open(&root);
    let c = f.check(false);
    let find = |code: &str| {
        c.diagnostics
            .iter()
            .find(|d| d.diagnostic.code == code && d.entry.as_ref().map(EntryId::as_str) == Some("bad-0001"))
            .unwrap_or_else(|| panic!("no {code}: {:#?}", c.diagnostics))
    };
    let src = read(root.join("entries/bad-0001.hel"));
    let text_at = |d: &helia_build::EntryDiagnostic| {
        let r = d.diagnostic.span.as_ref().unwrap().range.clone();
        src[r].to_string()
    };
    assert_eq!(text_at(find("E-TANGLE-UNDEFINED")), "<<nope>>");
    assert_eq!(text_at(find("E-TANGLE-CYCLE")), "<<loop>>");
    assert!(find("E-CHUNK").diagnostic.message.contains("raw block"));
    // The conflict is reported on the later piece (lit-0002 sorts after bad-0001).
    let lang = c.diagnostics.iter().find(|d| d.diagnostic.code == "E-TANGLE-LANG").expect("E-TANGLE-LANG");
    assert_eq!(lang.entry.as_ref().map(EntryId::as_str), Some("lit-0002"));
    assert!(
        lang.diagnostic.message.contains("<<double>>") && lang.diagnostic.message.contains("bad-0001"),
        "{}",
        lang.diagnostic.message
    );
    // The same diagnostics from `helia tangle`.
    let r = f.tangle(&TangleRequest { dry_run: true, ..Default::default() });
    let codes: Vec<&str> = r.diagnostics.iter().map(|d| d.diagnostic.code.as_ref()).collect();
    for c in ["E-TANGLE-UNDEFINED", "E-TANGLE-CYCLE", "E-TANGLE-LANG"] {
        assert!(codes.contains(&c), "{codes:?}");
    }
    assert!(r.errors >= 3);
}

#[test]
fn agda_tangled_module_typechecks() {
    let _tools = crate::tools::real();
    if !have_agda() {
        eprintln!("agda not found; skipping");
        return;
    }
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = open(&root);
    let r = f.tangle(&TangleRequest::default());
    assert_eq!(r.errors, 0);
    let agda = std::env::var("HELIA_AGDA").unwrap_or_else(|_| "agda".into());
    let o = Command::new(agda).arg("Greet.agda").current_dir(root.join("tangle")).output().unwrap();
    assert!(o.status.success(), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// The `chunk-code` HTML of a chunk on a page, with Agda's offsets replaced
/// by `N` so the snapshot survives unrelated edits.
fn chunk_code(page: &str, anchor: &str) -> String {
    let start = page.find(&format!("id=\"{anchor}\"")).unwrap();
    let code = page[start..].find("<div class=\"helia-chunk-code").unwrap() + start;
    let end = page[code..].find("</div>").unwrap() + code + 6;
    let s = &page[code..end];
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    let mut prev_dash = false;
    while let Some(c) = chars.next() {
        if prev_dash && c.is_ascii_digit() {
            while chars.peek().is_some_and(|d| d.is_ascii_digit()) {
                chars.next();
            }
            out.push('N');
            prev_dash = false;
            continue;
        }
        prev_dash = c == '-';
        out.push(c);
    }
    out
}

#[test]
fn agda_semantic_highlighting_and_error_mapping() {
    let _tools = crate::tools::real();
    if !have_agda() {
        eprintln!("agda not found; skipping");
        return;
    }
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("literate");
    let mut f = open(&root);
    let r = f.build(Some("public"));
    let errs: Vec<_> = r
        .diagnostics
        .iter()
        .filter(|d| d.is_error() && !d.diagnostic.message.contains("c-wasm"))
        .map(|d| f.render_diagnostic(d))
        .collect();
    assert!(errs.is_empty(), "{errs:#?}");
    let out = root.join("output/public");
    let p1 = read(out.join("lit-0001.html"));
    let p2 = read(out.join("lit-0002.html"));
    assert!(p1.contains("✓ checked"), "check status on the chunk header");
    // `double` used in lit-0001 links to its definition in lit-0002.
    assert!(p1.contains("href=\"lit-0002.html#agda-greet-"), "cross-entry definition links");
    assert!(p2.contains("class=\"helia-tok hl-function agda-Function\" id=\"agda-greet-"), "definition sites have ids");
    insta::assert_snapshot!("agda_double_chunk", chunk_code(&p2, "chunk-lit-0002-double"));

    // The Agda→JS artifact is in the output and runs.
    let js: Vec<_> = std::fs::read_dir(out.join("assets"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".js"))
        .collect();
    assert_eq!(js.len(), 1, "one Agda→JS artifact");
    assert!(p1.contains(&format!("assets/{}", js[0].file_name().to_string_lossy())), "the page links the artifact");
    let o = Command::new("node").arg(js[0].path()).output();
    if let Ok(o) = o {
        assert_eq!(String::from_utf8_lossy(&o.stdout), "hello, 42!\n");
    }

    // A type error is reported on the chunk's line and shown with the chunk.
    let p = root.join("entries/lit-0002.hel");
    std::fs::write(&p, read(&p).replace("double zero = zero", "double zero = suc")).unwrap();
    f.apply_changes(&[&p]);
    let c = f.check(false);
    let d = c
        .diagnostics
        .iter()
        .find(|d| d.diagnostic.code == "E-CHUNK-CHECK")
        .unwrap_or_else(|| panic!("{:#?}", c.diagnostics));
    assert_eq!(d.entry.as_ref().map(EntryId::as_str), Some("lit-0002"));
    let src = read(&p);
    assert_eq!(&src[d.diagnostic.span.as_ref().unwrap().range.clone()], "double zero = suc");
    let r = f.build(Some("public"));
    assert!(r.errors > 0);
    let p2 = read(out.join("lit-0002.html"));
    assert!(p2.contains("✗ does not check") && p2.contains("helia-chunk-error-line"));
}
