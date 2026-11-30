//! Every diagnostic code helia-elab emits, triggered once with its span
//! asserted (T0). Codes covered elsewhere: E-UNSUPPORTED (subset.rs),
//! E-TYPE / E-ARITY / E-CATEGORY / E-STRATIFY / E-DANGLING-LINK /
//! E-UNRESOLVED-LABEL / E-SCHEMA / E-EXTERN-ARGS / E-QUERY-SHAPE (types.rs);
//! runtime variants of the type codes are also asserted here.

use crate::common;

use std::sync::Arc;

use common::*;
use helia_core::*;
use helia_testing::StubHost;

fn no_types() -> helia_elab::ElabOptions {
    helia_elab::ElabOptions { check_types: false, ..Default::default() }
}

fn run(h: &StubHost, src: &str, pass: Pass) -> Module {
    helia_elab::elaborate(h, &EntryId::new("test"), src, pass)
}

#[test]
fn e_syntax() {
    let src = "#let x = (1, 2";
    let m = elab1(&StubHost::new(), src);
    let d = m.diagnostics.iter().find(|d| d.code == codes::E_SYNTAX).expect("E-SYNTAX");
    assert!(d.span.as_ref().unwrap().range.end <= src.len());
    let src = "#{ let }";
    let m = elab1(&StubHost::new(), src);
    assert!(codes_of(&m).contains(&"E-SYNTAX".to_string()));
}

#[test]
fn e_unknown_name() {
    let src = "#let x = 1\n#nope + x";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_UNKNOWN_NAME, "nope");
    let src = "#calc.nope(1)";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_UNKNOWN_NAME, "nope");
}

#[test]
fn e_runtime() {
    let src = "#let xs = (1, 2)\n#xs.at(5)";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_RUNTIME, "xs.at(5)");
    let src = "#(1 / 0)";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_RUNTIME, "1 / 0");
    let src = "#assert(1 == 2, message: \"nope\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_RUNTIME, "assert(1 == 2, message: \"nope\")");
    // A runtime error does not abort the entry: later content survives.
    let src = "#(1 / 0)\n\nAfter the error.";
    let m = elab1(&StubHost::new(), src);
    assert!(m.body.plain_text().contains("After the error."));
    assert!(
        matches!(&m.body, Content::Block(b) if matches!(&b[0], Block::Paragraph(p) if matches!(p[0], Inline::Error { .. })))
    );
}

#[test]
fn runtime_type_codes() {
    let h = StubHost::new();
    let src = "#let f(x) = x + \"a\"\n#f(1)";
    let m = helia_elab::elaborate_with(&h, &EntryId::new("t"), src, Pass::Facts, &no_types());
    assert_diag(&m, src, codes::E_TYPE, "x + \"a\"");
    let src = "#let f(x, y) = x\n#f(1)";
    let m = helia_elab::elaborate_with(&h, &EntryId::new("t"), src, Pass::Facts, &no_types());
    assert_diag(&m, src, codes::E_ARITY, "f(1)");
    let src = "#let b = [= H]\n#emph(b)";
    let m = helia_elab::elaborate_with(&h, &EntryId::new("t"), src, Pass::Facts, &no_types());
    assert_diag(&m, src, codes::E_CATEGORY, "emph(b)");
}

#[test]
fn e_step_limit() {
    let src = "#while true {}";
    let m = elab1(&StubHost::new(), src);
    let d = m.diagnostics.iter().find(|d| d.code == codes::E_STEP_LIMIT).expect("E-STEP-LIMIT");
    assert!(src[d.span.clone().unwrap().range].starts_with("while true"));
    let src = "#let f(x) = f(x)\n#f(1)";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_STEP_LIMIT, "f(x)");
}

#[test]
fn e_import_and_cycles() {
    let h = StubHost::new().with_import("lib", "a", Value::Int(1));
    let src = "#import \"lib\": a, missing\n#a";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_IMPORT, "missing");
    let src = "#import \"nowhere\": *";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_IMPORT, "\"nowhere\"");
    let src = "#import 1: x";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_IMPORT, "1");
    let src = "#import \"test\": x";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_IMPORT_CYCLE, "\"test\"");
    let mut h2 = StubHost::new().with_import("loop", "x", Value::Int(1));
    h2.cyclic.push(EntryId::new("loop"));
    let src = "#import \"loop\": x";
    let m = elab1(&h2, src);
    assert_diag(&m, src, codes::E_IMPORT_CYCLE, "x");
}

#[test]
fn w_unused_import() {
    let h = StubHost::new().with_import("lib", "a", Value::Int(1)).with_import("lib", "b", Value::Int(2));
    let src = "#import \"lib\": a, b\n#a";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::W_UNUSED_IMPORT, "b");
    assert_eq!(m.diagnostics.iter().filter(|d| d.code == codes::W_UNUSED_IMPORT).count(), 1);
}

#[test]
fn e_unknown_kind() {
    let src = "#let k = helia.kind(name: \"k\", extends: \"ghost\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_UNKNOWN_KIND, "helia.kind(name: \"k\", extends: \"ghost\")");
}

#[test]
fn e_schema_in_declarations() {
    let src = "#let k = helia.kind(name: \"k\", fields: (x: (type: \"colour\")))";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_SCHEMA, "helia.kind(name: \"k\", fields: (x: (type: \"colour\")))");
}

#[test]
fn w_unknown_field_in_strict_mode() {
    let h = StubHost::new();
    let src = "#let k = helia.kind(name: \"k\", fields: (a: \"string\"))\n#show: k\n#helia.meta(a: \"x\", mystery: 1)";
    let opts = helia_elab::ElabOptions { strict: true, ..Default::default() };
    let m = helia_elab::elaborate_with(&h, &EntryId::new("t"), src, Pass::Facts, &opts);
    assert_diag(&m, src, codes::W_UNKNOWN_FIELD, "helia.meta(a: \"x\", mystery: 1)");
    // Not in normal mode; the field becomes a meta fact.
    let m = elab1(&h, src);
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    assert!(m.facts.iter().any(|f| f.relation.as_str() == "meta" && f.args[1] == Term::str("mystery")));
}

#[test]
fn e_transclude_cycle() {
    let src = "#helia.transclude(\"test\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_TRANSCLUDE_CYCLE, "helia.transclude(\"test\")");
    let src = "#include \"test\"";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_TRANSCLUDE_CYCLE, "include \"test\"");
}

#[test]
fn e_cite() {
    let h = StubHost::new().with_info("plain", "A plain note");
    let src = "#helia.cite(\"unknown-key\") and #helia.cite(\"plain\")";
    let m = elab2(&h, src);
    assert_diag(&m, src, codes::E_CITE, "helia.cite(\"unknown-key\")");
    assert_eq!(m.diagnostics.iter().filter(|d| d.code == codes::E_CITE).count(), 2);
}

#[test]
fn e_html_disallowed() {
    let mut h = StubHost::new();
    h.settings.insert("allow-html".into(), Value::Bool(false));
    let src = "#helia.html(\"b\", (:), [x])";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_HTML_DISALLOWED, "helia.html(\"b\", (:), [x])");
}

#[test]
fn e_extern_and_output() {
    let h = StubHost::new();
    let src = "#let e = helia.extern(name: \"e\", args: (a: \"colour\"), run: (command: \"x\"))";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_EXTERN, "helia.extern(name: \"e\", args: (a: \"colour\"), run: (command: \"x\"))");
    let mut h = StubHost::new();
    h.extern_fn = Some(Box::new(|_| Ok(ExternResult::Svg(Arc::from("<svg/>")))));
    let src = "#let e = helia.extern(name: \"e\", args: (a: \"string\"), returns: \"json\", run: (command: \"x\"))\n#e(\"q\")";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_EXTERN_OUTPUT, "e(\"q\")");
    // A failing data extern is reported at the call, with the host's code.
    let mut h = StubHost::new();
    h.extern_fn = Some(Box::new(|_| Err(Diagnostic::error(codes::E_EXTERN_TIMEOUT, "took too long"))));
    let src = "#let e = helia.extern(name: \"e\", args: (a: \"string\"), returns: \"text\", run: (command: \"x\"))\nBefore #e(\"q\") after.";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::E_EXTERN_TIMEOUT, "e(\"q\")");
}

#[test]
fn e_capture_and_stale() {
    let src = "#let c = helia.capture(\"repo\", \"missing.rs\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_CAPTURE, "helia.capture(\"repo\", \"missing.rs\")");
    let mut h = StubHost::new();
    let req = CaptureRequest {
        source: CaptureSource("repo".into()),
        path: "f.rs".into(),
        rev: None,
        selector: Selector::default(),
        lang: None,
    };
    h.captures.push((
        req,
        CaptureRecord {
            source: CaptureSource("repo".into()),
            path: "f.rs".into(),
            rev: None,
            commit: None,
            text: Arc::from("a\nb\nc\nd"),
            hash: Hash::of(b"f"),
            stale: Some(true),
            url: None,
            lang: Some("rust".into()),
            start_line: 10,
        },
    ));
    let src = "#let c = helia.capture(\"repo\", \"f.rs\")\n#c.code(lines: (2, 3))\n#c.code(lines: (9, 12))";
    let m = elab1(&h, src);
    assert_diag(&m, src, codes::W_STALE_CAPTURE, "helia.capture(\"repo\", \"f.rs\")");
    assert_diag(&m, src, codes::E_CAPTURE, "c.code(lines: (9, 12))");
    assert!(m.facts.iter().any(|f| f.relation.as_str() == "capture-stale"));
    // Lines are relative to the captured text; attributes are file lines.
    let Content::Block(b) = &m.body else { panic!() };
    let group = b.iter().find_map(|x| match x {
        Block::Group { attrs, body, .. } => Some((attrs.clone(), body.clone())),
        _ => None,
    });
    let (attrs, body) = group.expect("capture group");
    assert!(attrs.contains(&(Symbol::new("lines"), "11-12".to_string())), "{attrs:?}");
    assert_eq!(body, Content::Block(vec![Block::Raw { lang: Some("rust".into()), text: Arc::from("b\nc") }]));
}

#[test]
fn e_asset() {
    let src = "#image(\"nope.png\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_ASSET, "image(\"nope.png\")");
    let src = "#helia.asset(\"nope.png\")";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_ASSET, "helia.asset(\"nope.png\")");
}

#[test]
fn e_widget() {
    let src = "#helia.widget(\"w\", (f: x => x))";
    let m = elab1(&StubHost::new(), src);
    assert_diag(&m, src, codes::E_WIDGET, "helia.widget(\"w\", (f: x => x))");
}

#[test]
fn diagnostics_are_sorted_and_deduplicated() {
    let src = "#for i in range(3) { 1 / 0 }\n#nope";
    let m = run(&StubHost::new(), src, Pass::Facts);
    let starts: Vec<usize> = m.diagnostics.iter().map(|d| d.span.as_ref().unwrap().range.start).collect();
    let mut sorted = starts.clone();
    sorted.sort();
    assert_eq!(starts, sorted);
    assert_eq!(m.diagnostics.iter().filter(|d| d.code == codes::E_RUNTIME).count(), 1);
}

/// B-03: E-UNSUPPORTED names the rejected construct.
#[test]
fn e_unsupported_names_the_construct() {
    for (src, name) in [("#measure[x]", "measure"), ("#place[x]", "place"), ("#rect()", "rect")] {
        let m = elab1(&StubHost::new(), src);
        let d = m.diagnostics.iter().find(|d| d.code == codes::E_UNSUPPORTED).expect("E-UNSUPPORTED");
        assert!(d.message.contains(&format!("`{name}`")), "{}", d.message);
    }
}

/// B-09: `extends` may name a kind declared earlier in the same entry.
#[test]
fn extends_local_kind() {
    let src = "#let a = helia.kind(name: \"aa\")\n#let b = helia.kind(name: \"bb\", extends: \"aa\")\n";
    let m = elab1(&StubHost::new(), src);
    assert!(!codes_of(&m).contains(&"E-UNKNOWN-KIND".to_string()), "{:?}", m.diagnostics);
}

/// B-10: a Datalog error in `helia.query` is spanned at the call in the
/// entry (the program-relative range goes to a note).
#[test]
fn datalog_error_is_spanned_at_the_query_call() {
    let src = "#let r = helia.query(\"?X -: \")\n";
    let mut h = StubHost::new();
    h.query_fn = Some(Box::new(|_| {
        Err(Diagnostic::error(codes::E_DATALOG_PARSE, "bad").with_span(Span::new(EntryId::default(), 6..6)))
    }));
    let m = run(&h, src, Pass::Render { target: Target::Html });
    let d = m.diagnostics.iter().find(|d| d.code == codes::E_DATALOG_PARSE).expect("E-DATALOG-PARSE");
    let s = d.span.as_ref().expect("span");
    assert_eq!(s.entry.as_str(), "test", "{d:?}");
    assert!(s.range.start >= src.find("helia.query").unwrap(), "{d:?}");
}
