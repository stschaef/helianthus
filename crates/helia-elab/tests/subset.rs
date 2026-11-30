//! T1: parser boundary and subset conformance.
//!
//! - every supported construct (fixtures/elab/supported) elaborates in both
//!   passes without errors (the fixtures are self-checking with `assert`);
//! - every rejected construct (fixtures/elab/rejected) produces exactly one
//!   diagnostic, `E-UNSUPPORTED`, whose span covers the text named in the
//!   fixture's first line (`// span: TEXT`).

use crate::common;

use std::sync::Arc;

use common::*;
use helia_core::*;
use helia_testing::StubHost;

/// The host for fixtures/elab: other entries, a reference, assets, a capture,
/// query rows, and the exports of `elab-lib`.
pub fn elab_host() -> StubHost {
    let mut h = StubHost::new();
    for (id, _, src) in helia_testing::load_fixture("elab/supported") {
        h = h.with_entry(id.as_str(), &src);
        let info = h.infos.get_mut(&id).unwrap();
        info.labels = labels_of(&src);
    }
    h = h.with_info("elab-other", "Other");
    h.infos.get_mut(&EntryId::new("elab-other")).unwrap().labels.insert(Label::new("target"));
    h.infos.insert(
        EntryId::new("knuth84"),
        EntryInfo { id: EntryId::new("knuth84"), kind: Some(Symbol::new("reference")), ..Default::default() },
    );
    h = h.with_asset("pic.svg", b"<svg/>", "image/svg+xml").with_asset("doc.pdf", b"%PDF-1.4", "application/pdf");
    h.captures.push((
        CaptureRequest {
            source: CaptureSource("src".into()),
            path: "a.py".into(),
            rev: None,
            selector: Selector::default(),
            lang: None,
        },
        CaptureRecord {
            source: CaptureSource("src".into()),
            path: "a.py".into(),
            rev: None,
            commit: None,
            text: Arc::from("print(1)\nprint(2)\nprint(3)"),
            hash: Hash::of(b"a.py"),
            stale: Some(false),
            url: None,
            lang: Some("python".into()),
            start_line: 1,
        },
    ));
    h = h.with_query(
        "?X -: tag ?X \"t\"",
        Rows { columns: vec![Symbol::new("X")], rows: vec![vec![Term::Entry(EntryId::new("elab-other"))]] },
    );
    let lib = fixture_src("elab/supported", "elab-lib");
    let m = helia_elab::elaborate(&h, &EntryId::new("elab-lib"), &lib, Pass::Facts);
    assert!(errors(&m).is_empty(), "elab-lib: {:?}", errors(&m));
    for (k, v) in m.exports {
        h.imports.insert((EntryId::new("elab-lib"), k), v);
    }
    h
}

#[test]
fn supported_constructs_elaborate() {
    helia_testing::pin_time();
    let h = elab_host();
    let mut failures = Vec::new();
    let fixtures = helia_testing::load_fixture("elab/supported");
    assert!(fixtures.len() >= 50, "fixture corpus is missing");
    for (id, _, src) in fixtures {
        for pass in [Pass::Facts, Pass::Render { target: Target::Html }] {
            let m = helia_elab::elaborate(&h, &id, &src, pass);
            let bad: Vec<String> = m.diagnostics.iter().map(|d| d.render_human(Some(&src))).collect();
            if !bad.is_empty() {
                failures.push(format!("{id} {pass:?}:\n  {}", bad.join("\n  ")));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn rejected_constructs_report_unsupported() {
    let h = StubHost::new();
    let mut failures = Vec::new();
    let fixtures = helia_testing::load_fixture("elab/rejected");
    assert!(fixtures.len() >= 30, "fixture corpus is missing");
    for (id, _, src) in fixtures {
        let expected = src.lines().next().and_then(|l| l.strip_prefix("// span: ")).expect("span marker").to_string();
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        let ds = &m.diagnostics;
        let ok = ds.len() == 1 && ds[0].code == codes::E_UNSUPPORTED && span_text(&src, &ds[0]) == expected;
        if !ok {
            let got: Vec<String> = ds
                .iter()
                .map(|d| {
                    format!(
                        "{} `{}`: {}",
                        d.code,
                        d.span.as_ref().map(|s| &src[s.range.clone()]).unwrap_or(""),
                        d.message
                    )
                })
                .collect();
            failures.push(format!("{id}: expected E-UNSUPPORTED on `{expected}`, got {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
