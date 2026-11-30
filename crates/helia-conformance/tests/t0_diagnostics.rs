//! T0: every diagnostic code of `helia_core::codes` triggered end to end through
//! a public surface, asserting code + severity + span (every diagnostic code has at least one
//! test that triggers it and asserts the span).
//!
//! Surfaces: `helia check --json` / `helia build --json` on a tiny project where the
//! code can appear there; otherwise `helia query` stderr (Datalog codes, spans
//! into the program), `helia pdf` stderr (`E-PACKAGE`, `W-PDF-FALLBACK`),
//! and `helia.toml` errors (`E-CONFIG`). Severities follow docs/manual/rendering.md (dangling links,
//! unresolved labels, unknown kinds, schema violations and transclusion
//! cycles are errors; unknown fields, unused imports, empty queries and stale
//! captures are warnings) and the `E-`/`W-` prefix otherwise.
//!
//! Where a diagnostic legitimately carries no span (project-level problems:
//! duplicate IDs, ID collisions, missing bibliography files, configuration
//! errors), the test asserts what the docs promise instead (entry/path, the
//! position inside `helia.toml`, ...) and says so. Test IDs: `T0-<CODE>`.

use helia_conformance::*;

/// `helia check --json` on a project with the single entry `t-0001`.
fn check1(src: &str) -> Diags {
    TestProject::new().entry("t-0001", src).build().check()
}

/// `helia build --json` diagnostics of a project with the single entry `t-0001`.
fn build1(src: &str) -> Diags {
    let f = TestProject::new().entry("t-0001", src).build();
    let (_, v) = f.build_json(&[]);
    Diags::from_json(&v["diagnostics"])
}

/// An extern `e` running `fake-extern MODE` returning `ret`.
fn fake_extern(ret: &str, mode: &str, extra: &str) -> String {
    format!(
        "#let e = helia.extern(name: \"e\", args: (src: \"string\"), returns: \"{ret}\", \
         run: (command: (\"fake-extern\", \"{mode}\"), stdin: src => src, stdout: \"{ret}\"{extra}))\n"
    )
}

// ------------------------------------------------------------ syntax & language

/// T0-E-SYNTAX: a parse error is `E-SYNTAX` spanned at the offending token.
#[test]
fn t0_e_syntax() {
    let src = "#helia.meta(title: [A])\n#let x = (1, 2\n";
    check1(src).expect_at("E-SYNTAX", "error", "t-0001", src, "(1, 2");
}

/// T0-E-UNSUPPORTED: a typst construct outside the subset (`set page`) is
/// `E-UNSUPPORTED` naming the construct, spanned at it.
#[test]
fn t0_e_unsupported() {
    let src = "#set page(width: 10pt)\nText.\n";
    let ds = check1(src);
    let d = ds.expect_at("E-UNSUPPORTED", "error", "t-0001", src, "page");
    assert!(d.message.contains("page"), "names the construct: {}", d.message);
}

/// T0-E-TYPE: a type error (method on an integer) spanned at the call.
#[test]
fn t0_e_type() {
    let src = "#let x = 1\n#x.foo()\n";
    check1(src).expect_at("E-TYPE", "error", "t-0001", src, "x.foo()");
}

/// T0-E-ARITY: a missing positional argument, spanned at the call.
#[test]
fn t0_e_arity() {
    let src = "#let f(x, y) = x\n#f(1)\n";
    check1(src).expect_at("E-ARITY", "error", "t-0001", src, "f(1)");
}

/// T0-E-UNKNOWN-NAME: an unbound variable, spanned at the name.
#[test]
fn t0_e_unknown_name() {
    let src = "#helia.meta(title: [A])\nHello #nope.\n";
    check1(src).expect_at("E-UNKNOWN-NAME", "error", "t-0001", src, "nope");
}

/// T0-E-RUNTIME: an out-of-bounds index, spanned at the expression.
#[test]
fn t0_e_runtime() {
    let src = "#let x = (1, 2).at(5)\n";
    check1(src).expect_at("E-RUNTIME", "error", "t-0001", src, "(1, 2).at(5)");
}

/// T0-E-CATEGORY: block content in an inline-only slot.
#[test]
fn t0_e_category() {
    let src = "#emph([= H])\n";
    check1(src).expect_at("E-CATEGORY", "error", "t-0001", src, "[= H]");
}

/// T0-E-STEP-LIMIT: unbounded recursion exhausts the evaluation budget.
#[test]
fn t0_e_step_limit() {
    let src = "#let f(n) = f(n + 1)\n#f(1)\n";
    check1(src).expect_at("E-STEP-LIMIT", "error", "t-0001", src, "f(n + 1)");
}

// ------------------------------------------------------------ modules

/// T0-E-IMPORT: importing from an entry that does not exist, spanned at the
/// entry ID string.
#[test]
fn t0_e_import() {
    let src = "#import \"t-0099\": *\n";
    let ds = check1(src);
    let d = ds.expect_at("E-IMPORT", "error", "t-0001", src, "\"t-0099\"");
    assert!(d.message.contains("t-0099"), "{}", d.message);
}

/// T0-E-IMPORT-CYCLE: two entries importing each other; each gets the
/// error, spanned on its import.
#[test]
fn t0_e_import_cycle() {
    let a = "#import \"t-0002\": b\n#let a = 1\n#b\n";
    let b = "#import \"t-0001\": a\n#let b = 2\n#a\n";
    let ds = TestProject::new().entry("t-0001", a).entry("t-0002", b).build().check();
    ds.expect_at("E-IMPORT-CYCLE", "error", "t-0001", a, "b\n");
    ds.expect_at("E-IMPORT-CYCLE", "error", "t-0002", b, "a\n");
}

// ------------------------------------------------------------ project semantics

/// T0-E-DANGLING-LINK: `@t-0009` names no entry (an error).
#[test]
fn t0_e_dangling_link() {
    let src = "#helia.meta(title: [A])\nSee @t-0009 here.\n";
    check1(src).expect_at("E-DANGLING-LINK", "error", "t-0001", src, "@t-0009");
}

/// T0-E-UNRESOLVED-LABEL: a link to a label the entry does not have
/// (an error).
#[test]
fn t0_e_unresolved_label() {
    let src = "#helia.meta(title: [A])\n#helia.link(\"t-0001:nolabel\")[x]\n";
    check1(src).expect_at("E-UNRESOLVED-LABEL", "error", "t-0001", src, "helia.link(\"t-0001:nolabel\")");
}

/// T0-E-UNKNOWN-KIND: a kind extending a kind nobody declares (an
/// error).
#[test]
fn t0_e_unknown_kind() {
    let src = "#let k = helia.kind(name: \"k\", extends: \"ghost\")\n";
    check1(src).expect_at("E-UNKNOWN-KIND", "error", "t-0001", src, "helia.kind(name: \"k\", extends: \"ghost\")");
}

/// T0-E-SCHEMA: an enum field outside its values (an error).
#[test]
fn t0_e_schema() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], status: \"bogus\")\n";
    check1(src).expect_at("E-SCHEMA", "error", "t-0001", src, "helia.meta(title: [T], status: \"bogus\")");
}

/// T0-E-TRANSCLUDE-CYCLE: an entry transcluding itself (an error).
#[test]
fn t0_e_transclude_cycle() {
    let src = "#helia.meta(title: [A])\n#helia.transclude(\"t-0001\")\n";
    check1(src).expect_at("E-TRANSCLUDE-CYCLE", "error", "t-0001", src, "helia.transclude(\"t-0001\")");
}

/// T0-E-TRANSCLUDE-CYCLE (cross-entry): a cycle through two entries must be
/// spanned too (diagnostics carry a source span).
#[test]
fn t0_e_transclude_cycle_cross_entry_span() {
    let a = "#helia.meta(title: [A])\n#helia.transclude(\"t-0002\")\n";
    let b = "#helia.meta(title: [B])\n#helia.transclude(\"t-0001\")\n";
    let ds = TestProject::new().entry("t-0001", a).entry("t-0002", b).build().check();
    ds.expect_at("E-TRANSCLUDE-CYCLE", "error", "t-0001", a, "helia.transclude(\"t-0002\")");
    ds.expect_at("E-TRANSCLUDE-CYCLE", "error", "t-0002", b, "helia.transclude(\"t-0001\")");
}

/// T0-E-STRATIFY: metadata depending on a query result (the example of
/// facts-and-queries.md#stratification), spanned at the dependent value.
#[test]
fn t0_e_stratify() {
    let src = "#let n = helia.query(\"?X -: entry ?X\").len()\n#helia.meta(title: [Count], tags: (str(n),))\n";
    check1(src).expect_at("E-STRATIFY", "error", "t-0001", src, "(str(n),)");
}

/// T0-E-DUPLICATE-ID: two files with the same ID under the entries root.
/// Project-level: no source span; the diagnostic names the entry and the
/// file that is ignored (concepts.md: "a build error").
#[test]
fn t0_e_duplicate_id() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [A])\n")
        .file("entries/sub/t-0001.hel", "#helia.meta(title: [B])\n")
        .build();
    let (r, ds) = f.check_with(&[]);
    assert_eq!(r.code, 1);
    let d = ds.expect("E-DUPLICATE-ID", "error");
    assert_eq!(d.entry.as_deref(), Some("t-0001"));
    assert!(d.path.as_deref().is_some_and(|p| p.ends_with("t-0001.hel")), "{d:#?}");
    assert!(d.message.contains("entries/t-0001.hel") && d.message.contains("entries/sub/t-0001.hel"), "{}", d.message);
}

/// T0-E-ID-COLLISION: a bibliography key equal to an entry ID. No source
/// span (the key lives in a .bib file); attributed to the colliding entry.
#[test]
fn t0_e_id_collision() {
    let f = TestProject::new()
        .config("[project]\nid-prefix = \"t\"\nbibliography = [\"refs/r.bib\"]\n")
        .entry("knuth84", "#helia.meta(title: [Not a reference])\n")
        .file("refs/r.bib", KNUTH_BIB)
        .build();
    let d = f.check().expect("E-ID-COLLISION", "error").clone();
    assert_eq!(d.entry.as_deref(), Some("knuth84"));
    assert_eq!(d.path.as_deref(), Some("entries/knuth84.hel"));
}

const KNUTH_BIB: &str = "@book{knuth84,\n  title = {The TeXbook},\n  author = {Knuth, Donald},\n  year = {1984},\n  publisher = {Addison-Wesley}\n}\n";

/// T0-E-CITE: an unknown citation key, spanned at the citation.
#[test]
fn t0_e_cite() {
    let src = "#helia.meta(title: [A])\nAs #helia.cite(\"nokey\") shows.\n";
    check1(src).expect_at("E-CITE", "error", "t-0001", src, "helia.cite(\"nokey\")");
}

/// T0-E-HTML-DISALLOWED: `helia.html` under a profile with
/// `allow-html = false`, in `helia check` (default profile) and `helia build`.
#[test]
fn t0_e_html_disallowed() {
    let src = "#helia.meta(title: [A])\nText #helia.html(\"b\", (:), [x]) end\n";
    let f = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n\
             [profiles.public]\nvisibilities = [\"public\"]\nallow-html = false\n\
             [build]\ndefault-profile = \"public\"\n",
        )
        .entry("t-0001", src)
        .build();
    let needle = "helia.html(\"b\", (:), [x])";
    f.check().expect_at("E-HTML-DISALLOWED", "error", "t-0001", src, needle);
    let (_, v) = f.build_json(&["--profile", "public"]);
    Diags::from_json(&v["diagnostics"]).expect_at("E-HTML-DISALLOWED", "error", "t-0001", src, needle);
}

/// T0-E-QUERY-SHAPE: a declared shape column the query does not return.
#[test]
fn t0_e_query_shape() {
    let src = "#let r = helia.query(\"?X -: entry ?X\", (Y: \"entry-ref\"))\n#r\n";
    check1(src).expect_at("E-QUERY-SHAPE", "error", "t-0001", src, "helia.query(");
}

// ------------------------------------------------------------ datalog

/// The `helia query` error on stderr: `error[CODE]: msg` then `  --> :L:C`
/// (a span into the program: facts-and-queries.md#errors).
fn query_err(program: &str) -> Run {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [A])\n").build();
    let r = f.helia(&["query", program]);
    assert_eq!(r.code, 1, "{r:?}");
    r
}

/// T0-E-DATALOG-PARSE: a syntax error, spanned into the program (`helia query`).
#[test]
fn t0_e_datalog_parse() {
    let r = query_err("?X -: ");
    assert!(r.stderr.contains("error[E-DATALOG-PARSE]"), "{}", r.stderr);
    assert!(r.stderr.contains(":1:7"), "span at the end of the program: {}", r.stderr);
}

/// T0-E-DATALOG-PARSE (in an entry): a parse error in `helia.query` must
/// be located in the entry's source, with a line and column.
#[test]
fn t0_e_datalog_parse_in_entry() {
    let src = "#helia.meta(title: [A])\n#let r = helia.query(\"?X -: \")\n";
    check1(src).expect_at("E-DATALOG-PARSE", "error", "t-0001", src, "\"?X -: \"");
}

/// T0-E-DATALOG-UNSAFE: a variable bound only under negation.
#[test]
fn t0_e_datalog_unsafe() {
    let r = query_err("p ?X <- not q ?X\n?X -: p ?X");
    assert!(r.stderr.contains("error[E-DATALOG-UNSAFE]"), "{}", r.stderr);
    assert!(r.stderr.contains("?X"), "{}", r.stderr);
    assert!(r.stderr.contains(":1:9"), "span at `not q ?X`: {}", r.stderr);
}

/// T0-E-DATALOG-UNSTRATIFIABLE: recursion through negation.
#[test]
fn t0_e_datalog_unstratifiable() {
    let r = query_err("p ?X <- entry ?X, not q ?X\nq ?X <- entry ?X, not p ?X\n?X -: p ?X");
    assert!(r.stderr.contains("error[E-DATALOG-UNSTRATIFIABLE]"), "{}", r.stderr);
    assert!(r.stderr.contains("  --> :"), "has a span into the program: {}", r.stderr);
}

// ------------------------------------------------------------ effects

/// T0-E-EXTERN: a failing extern (nonzero exit). helia-build README: an
/// `E-EXTERN` diagnostic "spanned at the first call of the extern".
#[test]
fn t0_e_extern() {
    let src = format!("{}Before #e(\"q\") after #e(\"r\")\n", fake_extern("svg", "fail", ""));
    let ds = build1(&src);
    ds.expect_at("E-EXTERN", "error", "t-0001", &src, "e(\"q\")");
    // `helia check` reports data externs (text/json) at every call.
    let src = format!("{}Before #e(\"q\") after #e(\"r\")\n", fake_extern("text", "fail", ""));
    let ds = check1(&src);
    ds.expect_at("E-EXTERN", "error", "t-0001", &src, "e(\"q\")");
    ds.expect_at("E-EXTERN", "error", "t-0001", &src, "e(\"r\")");
}

/// T0-E-EXTERN (span heuristic): the "first call" must be a call of the
/// extern, not an identifier that merely ends with its name.
#[test]
fn t0_e_extern_span_is_a_call() {
    let src = format!("{}#let note(x) = x\n#note[hi] and #e(\"q\")\n", fake_extern("svg", "fail", ""));
    build1(&src).expect_at("E-EXTERN", "error", "t-0001", &src, "e(\"q\")");
}

/// T0-E-EXTERN-TIMEOUT: an extern exceeding `run.timeout`.
#[test]
fn t0_e_extern_timeout() {
    let src = format!("{}#e(\"q\")\n", fake_extern("text", "sleep:3000", ", timeout: 1"));
    check1(&src).expect_at("E-EXTERN-TIMEOUT", "error", "t-0001", &src, "e(\"q\")");
}

/// T0-E-EXTERN-OUTPUT: malformed output (invalid UTF-8 for a json extern).
#[test]
fn t0_e_extern_output() {
    let src = format!("{}#e(\"q\")\n", fake_extern("json", "garbage", ""));
    check1(&src).expect_at("E-EXTERN-OUTPUT", "error", "t-0001", &src, "e(\"q\")");
}

/// T0-E-EXTERN-ARGS: an argument of the wrong type at a call site.
#[test]
fn t0_e_extern_args() {
    let src = format!("{}#e(1)\n", fake_extern("svg", "svg", ""));
    check1(&src).expect_at("E-EXTERN-ARGS", "error", "t-0001", &src, "e(1)");
}

/// T0-E-SANDBOX: an extern argv naming a path outside its scratch directory
/// and declared read paths.
#[test]
fn t0_e_sandbox() {
    let src = format!("{}#e(\"q\")\n", fake_extern("text", "read:/etc/passwd", ""));
    check1(&src).expect_at("E-SANDBOX", "error", "t-0001", &src, "e(\"q\")");
}

/// T0-E-TYPST: an error in the in-process typst extern, spanned at the call.
#[test]
fn t0_e_typst() {
    let src = "#let ty = helia.extern(name: \"ty\", args: (src: \"string\"), returns: \"svg\", run: \"typst\")\n\
               Here #ty(\"#undefined-fn(1)\") end\n";
    let ds = build1(src);
    let d = ds.expect_at("E-TYPST", "error", "t-0001", src, "ty(\"#undefined-fn(1)\")");
    assert!(d.message.contains("undefined-fn"), "{}", d.message);
}

/// T0-E-TYPST (math): an error in `$...$` math (the `typst-math` extern)
/// must be spanned at the math island.
#[test]
fn t0_e_typst_math_span() {
    let src = "Math $a #undefined-fn(1) b$ here\n";
    check1(src).expect_at("E-TYPST", "error", "t-0001", src, "$a #undefined-fn(1) b$");
}

/// T0-E-PACKAGE: a missing typst package with network off is an immediate
/// `E-PACKAGE` naming the package and suggesting `helia typst fetch` (helia-extern
/// README). Surface: `helia pdf` (the PDF's typst source is compiled by the
/// embedded engine). No span: the position is in the printed typst source.
#[test]
fn t0_e_package() {
    let src = "#helia.meta(title: [P])\n\
               #let ty = helia.extern(name: \"ty\", args: (src: \"string\"), returns: \"svg\", run: \"typst\")\n\
               Here #ty(\"#import \\\"@preview/definitely-missing:0.1.0\\\": *\nhi\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let r = f.helia(&["pdf", "t-0001"]);
    assert_eq!(r.code, 1, "{r:?}");
    assert!(r.stderr.contains("error[E-PACKAGE]"), "{}", r.stderr);
    assert!(r.stderr.contains("@preview/definitely-missing:0.1.0"), "{}", r.stderr);
    assert!(r.stderr.contains("helia typst fetch"), "{}", r.stderr);
}

/// T0-E-PACKAGE (HTML build): the same missing package in `helia build` must
/// be `E-PACKAGE` (externs.md: "a missing package with network off is a
/// diagnostic (`E-PACKAGE`)"), spanned at the call.
#[test]
fn t0_e_package_in_build() {
    let src = "#let ty = helia.extern(name: \"ty\", args: (src: \"string\"), returns: \"svg\", run: \"typst\")\n\
               Here #ty(\"#import \\\"@preview/definitely-missing:0.1.0\\\": *\nhi\")\n";
    build1(src).expect_at("E-PACKAGE", "error", "t-0001", src, "ty(");
}

/// T0-E-CAPTURE: a capture of a source that does not exist.
#[test]
fn t0_e_capture() {
    let src = "#let c = helia.capture(\"repo\", \"x.rs\")\n";
    check1(src).expect_at("E-CAPTURE", "error", "t-0001", src, "helia.capture(\"repo\", \"x.rs\")");
}

/// T0-E-ASSET: an image that is not under the asset roots.
#[test]
fn t0_e_asset() {
    let src = "#image(\"nope.png\")\n";
    check1(src).expect_at("E-ASSET", "error", "t-0001", src, "image(\"nope.png\")");
}

/// T0-E-WIDGET: widget props that are not JSON-representable.
#[test]
fn t0_e_widget() {
    let src = "#helia.widget(\"w\", (f: x => x))\n";
    check1(src).expect_at("E-WIDGET", "error", "t-0001", src, "helia.widget(\"w\", (f: x => x))");
}

/// T0-E-CONFIG: an invalid `helia.toml` is fatal (helia-cli README: exit 2)
/// and reported on stderr with the position inside `helia.toml` (no entry
/// span: the error is not in an entry).
#[test]
fn t0_e_config() {
    let f =
        TestProject::new().config("[project]\nid-prefix = 3\n").entry("t-0001", "#helia.meta(title: [A])\n").build();
    for args in [&["check", "--json"][..], &["build"][..]] {
        let r = f.helia(args);
        assert_eq!(r.code, 2, "{args:?}: {r:?}");
        assert!(r.stderr.contains("error[E-CONFIG]"), "{}", r.stderr);
        assert!(r.stderr.contains("helia.toml") && r.stderr.contains("line 2, column 13"), "{}", r.stderr);
    }
}

/// T0-E-IO: a configured bibliography file that does not exist. Project
/// level: no entry, no span; the message names the file.
#[test]
fn t0_e_io() {
    let f = TestProject::new()
        .config("[project]\nid-prefix = \"t\"\nbibliography = [\"refs/missing.bib\"]\n")
        .entry("t-0001", "#helia.meta(title: [A])\n")
        .build();
    let (r, ds) = f.check_with(&[]);
    assert_eq!(r.code, 1);
    let d = ds.expect("E-IO", "error");
    assert!(d.message.contains("refs/missing.bib"), "{}", d.message);
    assert_eq!(d.entry, None);
}

// ------------------------------------------------------------ warnings

/// T0-W-UNKNOWN-FIELD: a field the kind does not declare. Emitted under
/// `helia check --strict` only (helia-elab README: `strict` turns on
/// `W-UNKNOWN-FIELD`), where it fails the check.
#[test]
fn t0_w_unknown_field() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], mystery: 1)\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let (r, ds) = f.check_with(&["--strict"]);
    assert_eq!(r.code, 1, "--strict fails on warnings");
    ds.expect_at("W-UNKNOWN-FIELD", "warning", "t-0001", src, "mystery: 1");
}

/// T0-W-UNUSED-IMPORT: an imported name that is never used; a warning, so
/// plain `helia check` exits 0.
#[test]
fn t0_w_unused_import() {
    let src = "#import \"t-0002\": a\nNo use.\n";
    let f = TestProject::new().entry("t-0001", src).entry("t-0002", "#let a = 1\n").build();
    let (r, ds) = f.check_with(&[]);
    ds.expect_at("W-UNUSED-IMPORT", "warning", "t-0001", src, "a\n");
    assert_eq!(r.code, 0, "warnings do not fail a plain check: {ds:#?}");
}

/// T0-W-EMPTY-QUERY: rendering.md: "empty query result in a layout
/// that expects rows" is a warning.
#[test]
#[ignore = "NOT IMPLEMENTED: W-EMPTY-QUERY is never emitted anywhere (T0-W-EMPTY-QUERY)"]
fn t0_w_empty_query() {
    let kind = "#let lay(entry, body) = {\n  let rows = helia.query(\"?X -: tag ?X \\\"nothing\\\"\", (X: \"entry-ref\"))\n  \
                body\n  for r in rows [- #helia.link(r.X)]\n}\n\
                #let k = helia.kind(name: \"k\", layout: lay)\n";
    let user = "#import \"t-0001\": k\n#show: k\n#helia.meta(title: [U])\n";
    let ds = TestProject::new().entry("t-0001", kind).entry("t-0002", user).build().check();
    let d = ds.expect("W-EMPTY-QUERY", "warning");
    if d.entry.as_deref() == Some("t-0001") {
        ds.expect_at("W-EMPTY-QUERY", "warning", "t-0001", kind, "helia.query(");
    }
}

/// T0-W-STALE-CAPTURE: a pinned git capture whose working copy has drifted
/// from the stored snapshot (captures.md: a warning).
#[test]
fn t0_w_stale_capture() {
    let f = TestProject::new().file("repo/f.rs", "fn a() {}\n").build();
    let repo = f.path("repo");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .current_dir(&repo)
            .output()
    };
    let Ok(o) = git(&["init", "-q"]) else {
        eprintln!("git not available: skipping");
        return;
    };
    assert!(o.status.success());
    git(&["add", "f.rs"]).unwrap();
    assert!(git(&["commit", "-qm", "x"]).unwrap().status.success());
    let commit = String::from_utf8(git(&["rev-parse", "HEAD"]).unwrap().stdout).unwrap().trim().to_string();
    f.write("repo/f.rs", "fn b() {}\n");
    let src = format!("#let c = helia.capture(\"repo\", \"f.rs\", rev: \"{commit}\")\n#c.code()\n");
    f.write("entries/t-0001.hel", &src);
    let (r, ds) = f.check_with(&[]);
    ds.expect_at("W-STALE-CAPTURE", "warning", "t-0001", &src, "helia.capture(");
    assert_eq!(r.code, 0, "a warning: {ds:#?}");
}

/// T0-W-PDF-FALLBACK: `helia.html` in a PDF export prints its text with a
/// warning (pdf.md). Surface: `helia pdf` stderr; the warning carries
/// no span (the printer works on content trees, which have none).
#[test]
fn t0_w_pdf_fallback() {
    let src = "#helia.meta(title: [P])\n#helia.html(\"aside\", (:), [Raw aside])\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let r = f.helia(&["pdf", "t-0001"]);
    assert_eq!(r.code, 0, "a warning only: {r:?}");
    assert!(r.stderr.contains("warning[W-PDF-FALLBACK]"), "{}", r.stderr);
    assert!(r.stderr.contains("aside"), "{}", r.stderr);
    assert!(f.exists("t-0001.pdf"), "{r:?}");
}
