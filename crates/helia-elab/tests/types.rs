//! T3: type inference.
//!
//! - golden inferred types of every top-level binding (insta snapshots);
//! - negative tests for each guarantee of the type checker;
//! - the stratification check (`E-STRATIFY`);
//! - a soundness spot check over the fixture corpus.

use crate::common;

use common::*;
use helia_core::*;
use helia_testing::StubHost;

fn types_of(src: &str) -> String {
    let h = StubHost::new();
    let (types, diags) = helia_elab::infer(&h, &EntryId::new("types"), src);
    let mut out = String::new();
    for (k, t) in &types {
        out.push_str(&format!("{k}: {t}\n"));
    }
    for d in diags {
        out.push_str(&format!("! {} {}\n", d.code, d.message));
    }
    out
}

macro_rules! golden {
    ($name:ident) => {
        #[test]
        fn $name() {
            let src = fixture_src("elab/types", stringify!($name));
            helia_testing::assert_snapshot!(types_of(&src));
        }
    };
}

golden!(scalars);
golden!(collections);
golden!(records);
golden!(content);
golden!(functions);
golden!(helia);

// ------------------------------------------------------------------ negative

fn infer_diags(src: &str) -> Vec<Diagnostic> {
    helia_elab::infer(&StubHost::new(), &EntryId::new("t"), src).1
}

fn assert_static(src: &str, code: &str, span: &str) {
    let ds = infer_diags(src);
    let d = ds.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("expected {code} for {src:?}, got {ds:#?}"));
    assert_eq!(span_text(src, d), span, "span of {code} in {src:?}");
}

#[test]
fn block_content_in_inline_slot() {
    assert_static("#let b = [= Heading]\n#emph(b)", codes::E_CATEGORY, "b");
    assert_static("#strong[- item]", codes::E_CATEGORY, "[- item]");
    assert_static("#let f(x) = emph(x)\n#f([= H])", codes::E_CATEGORY, "[= H]");
    assert_static("= #heading[x]", codes::E_CATEGORY, "= #heading[x]");
    assert_static("#helia.link(\"a\", [= x])", codes::E_CATEGORY, "[= x]");
}

#[test]
fn arity_errors() {
    assert_static("#let f(x, y) = x\n#f(1)", codes::E_ARITY, "f(1)");
    assert_static("#let f(x) = x\n#f(1, 2)", codes::E_ARITY, "f(1, 2)");
    assert_static("#let f(x) = x\n#f(1, z: 2)", codes::E_ARITY, "f(1, z: 2)");
    assert_static("#calc.pow(2)", codes::E_ARITY, "calc.pow(2)");
    assert_static("#(1, 2).map((a, b) => a)", codes::E_ARITY, "(1, 2).map((a, b) => a)");
}

#[test]
fn argument_type_errors() {
    assert_static("#let f(r) = r.name\n#f((age: 1))", codes::E_TYPE, "(age: 1)");
    assert_static("#let f(x) = x.a\n#f(1)", codes::E_TYPE, "1");
    assert_static("#(1 + \"a\")", codes::E_TYPE, "1 + \"a\"");
    assert_static("#let r = (a: 1)\n#r.b", codes::E_TYPE, "r.b");
    assert_static("#\"s\".nope()", codes::E_TYPE, "\"s\".nope()");
    assert_static("#let f(x) = not x\n#f(1)", codes::E_TYPE, "1");
    assert_static("#{ 1; 2 }", codes::E_TYPE, "2");
    assert_static("#calc.abs(\"a\")", codes::E_TYPE, "\"a\"");
}

#[test]
fn query_shape_is_checked() {
    let src = "#let rows = helia.query(\"?X -: entry ?X\", (X: \"entry-ref\"))\n#for r in rows [#r.Y]";
    assert_static(src, codes::E_TYPE, "r.Y");
    // With the declared column, no error.
    assert!(
        infer_diags("#let rows = helia.query(\"?X -: e ?X\", (X: \"entry-ref\"))\n#for r in rows [#r.X]").is_empty()
    );
    // Runtime: rows that violate the declared shape.
    let h = StubHost::new()
        .with_query("?X -: e ?X", Rows { columns: vec![Symbol::new("X")], rows: vec![vec![Term::Int(1)]] });
    let src = "#let rows = helia.query(\"?X -: e ?X\", (X: \"entry-ref\"))";
    let m = elab2(&h, src);
    assert_diag(&m, src, codes::E_QUERY_SHAPE, "helia.query(\"?X -: e ?X\", (X: \"entry-ref\"))");
}

#[test]
fn dangling_links_and_labels() {
    let h = StubHost::new().with_info("exists", "Exists");
    let src = "@missing and #helia.link(\"exists:nolabel\") and @nolocal-label-here";
    let m = elab2(&h, src);
    assert_diag(&m, src, codes::E_DANGLING_LINK, "@missing");
    assert_diag(&m, src, codes::E_UNRESOLVED_LABEL, "helia.link(\"exists:nolabel\")");
}

#[test]
fn schema_violations() {
    let h = StubHost::new();
    let src = "#let k = helia.kind(name: \"k\", fields: (status: (enum: (\"a\", \"b\")), due: (type: \"date\")))\n#show: k\n#helia.meta(status: \"c\", due: \"2026-01-01\")";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_SCHEMA, "helia.meta(status: \"c\", due: \"2026-01-01\")");
    let src = "#let k = helia.kind(name: \"k\", fields: (due: (type: \"date\")))\n#show: k\nBody";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_SCHEMA, "k");
}

#[test]
fn extern_argument_errors() {
    let h = StubHost::new();
    let decl = "#let e = helia.extern(name: \"e\", args: (src: \"string\"), returns: \"svg\", run: (command: \"x\"))\n";
    for (call, span) in
        [("#e(1)", "e(1)"), ("#e()", "e()"), ("#e(\"a\", \"b\")", "e(\"a\", \"b\")"), ("#e(nope: 1)", "e(nope: 1)")]
    {
        let src = format!("{decl}{call}");
        let m = elab1(&h, &src);
        assert_diag(&m, &src, codes::E_EXTERN_ARGS, span);
    }
}

// ------------------------------------------------------------------ stratification

#[test]
fn stratification() {
    let h = StubHost::new();
    let src = "#let n = helia.query(\"?X -: entry ?X\").len()\n#helia.meta(title: [T], tags: (str(n),))";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_STRATIFY, "(str(n),)");
    // Control dependence.
    let src = "#let rows = helia.backlinks()\n#if rows.len() > 0 { helia.meta(tags: (\"popular\",)) }";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_STRATIFY, "helia.meta(tags: (\"popular\",))");
    // Through a helper function.
    let src = "#let count() = helia.query(\"?X -: e ?X\").len()\n#helia.meta(count: count())";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_STRATIFY, "count()");
    // A layout function that queries is fine (it is not called here).
    let src =
        "#let layout(entry, body) = { helia.backlinks(); body }\n#let k = helia.kind(name: \"k\", layout: layout)";
    let m = elab1(&h, src);
    assert!(!codes_of(&m).contains(&codes::E_STRATIFY.to_string()), "{:#?}", m.diagnostics);
    // Queries in the body are fine.
    let src = "#helia.meta(title: [T])\n#for r in helia.query(\"?X -: e ?X\") [#r]";
    assert!(elab1(&h, src).diagnostics.is_empty());
}

// ------------------------------------------------------------------ soundness

/// Every entry of the fixture corpus that elaborates without errors must
/// also type-check without errors (no false positives), and an entry that
/// type-checks must not raise a type error at runtime.
#[test]
fn soundness_spot_check() {
    helia_testing::pin_time();
    let mut corpus: Vec<(String, String)> = Vec::new();
    for f in ["minimal", "elab/supported", "kinds", "elab/types"] {
        for (id, _, src) in helia_testing::load_fixture(f) {
            if !id.as_str().starts_with("kin-bad") {
                corpus.push((id.to_string(), src));
            }
        }
    }
    for e in std::fs::read_dir(helia_testing::base_dir().join("entries")).unwrap().flatten() {
        corpus.push((e.path().display().to_string(), std::fs::read_to_string(e.path()).unwrap()));
    }
    // Plus well-typed programs exercising runtime paths.
    for p in [
        "#let f(x) = x * 2\n#f(3)",
        "#let xs = (1, 2)\n#xs.map(x => x + 1)",
        "#let r = (a: 1)\n#r.a",
        "#let g(f) = f(1)\n#g(x => x)",
    ] {
        corpus.push(("prog".into(), p.into()));
    }
    let h = common::project_host::ProjectHost::for_fixture("kinds");
    let mut failures = Vec::new();
    for (id, src) in &corpus {
        let (_, tdiags) = helia_elab::infer(&h, &EntryId::new(id.as_str()), src);
        let opts = helia_elab::ElabOptions { check_types: false, ..Default::default() };
        let m = helia_elab::elaborate_with(&h, &EntryId::new(id.as_str()), src, Pass::Facts, &opts);
        let runtime_type_errors: Vec<&Diagnostic> =
            m.diagnostics.iter().filter(|d| matches!(d.code.as_ref(), "E-TYPE" | "E-ARITY" | "E-CATEGORY")).collect();
        if tdiags.is_empty() && !runtime_type_errors.is_empty() {
            failures.push(format!("{id}: type-checks but fails at runtime: {runtime_type_errors:?}"));
        }
        let runtime_ok = !m.diagnostics.iter().any(|d| d.is_error());
        if runtime_ok && !tdiags.is_empty() {
            failures.push(format!("{id}: false positive(s): {tdiags:?}"));
        }
    }
    assert!(corpus.len() > 60);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// B-02: `helia.link` takes a label value (`<id:label>`) as well as a string.
#[test]
fn helia_link_accepts_a_label() {
    assert!(infer_diags("#helia.link(<t-0002:sec>)").is_empty());
    assert!(infer_diags("#helia.link(\"t-0002\", [x])").is_empty());
}

/// B-16: a type test (`type(x) == str`) makes `x` accept several types; the
/// matching branch sees the tested type. Both calls are well typed.
#[test]
fn type_test_narrows_instead_of_constraining() {
    let src = "#let code(c) = if type(c) == str { c.len() } else { c.text }\n#let a = code(\"x\")\n#let b = code(raw(\"y\"))\n#let r(range: \"week\") = if type(range) == dictionary { range.at(\"from\") } else { range }\n#let d = r(range: (from: \"a\", to: \"b\"))\n";
    let out = types_of(src);
    assert!(!out.contains("! "), "{out}");
    // Negative: without a type test the same body is still an error.
    let bad = types_of("#let code(c) = c.len() + c.text\n#let a = code(\"x\")\n");
    assert!(bad.contains("! E-TYPE"), "{bad}");
}
