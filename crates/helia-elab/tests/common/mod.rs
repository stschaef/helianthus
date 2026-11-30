//! Shared helpers for helia-elab integration tests.

use std::collections::BTreeSet;
use std::sync::Arc;

use helia_core::*;
use helia_testing::{StubHost, fixture_dir, load_fixture};

/// Source of a fixture entry.
pub fn fixture_src(project: &str, id: &str) -> String {
    load_fixture(project)
        .into_iter()
        .find(|(i, _, _)| i.as_str() == id)
        .map(|(_, _, s)| s)
        .unwrap_or_else(|| panic!("no fixture entry {id} in {project}"))
}

/// Labels declared in an entry (static scan), for `EntryInfo`.
pub fn labels_of(src: &str) -> BTreeSet<Label> {
    let mut out = BTreeSet::new();
    let mut rest = src;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        if let Some(j) = rest.find('>') {
            let l = &rest[..j];
            if !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')) {
                out.insert(Label::new(l));
            }
        }
    }
    out
}

/// A StubHost for `fixtures/minimal`: every entry, its titles and labels,
/// the assets, the capture, the `knuth84` reference, and min-0003's exports
/// (obtained by elaborating min-0003 first).
pub fn minimal_host() -> StubHost {
    let mut h = helia_testing::stub_host_for("minimal");
    let dir = fixture_dir("minimal");
    for (name, mime) in
        [("diagram.svg", "image/svg+xml"), ("tiny.pdf", "application/pdf"), ("counter.js", "text/javascript")]
    {
        let bytes = std::fs::read(dir.join("assets").join(name)).unwrap();
        h = h.with_asset(name, &bytes, mime);
    }
    let text = std::fs::read_to_string(dir.join("captured").join("hello.py")).unwrap();
    h.captures.push((
        CaptureRequest {
            source: CaptureSource("captured".into()),
            path: "hello.py".into(),
            rev: None,
            selector: Selector::default(),
            lang: None,
        },
        CaptureRecord {
            source: CaptureSource("captured".into()),
            path: "hello.py".into(),
            rev: None,
            commit: None,
            text: Arc::from(text.as_str()),
            hash: Hash::of(text.as_bytes()),
            stale: Some(false),
            url: Some("file:///captured/hello.py".into()),
            lang: Some("python".into()),
            start_line: 1,
        },
    ));
    for (id, _, src) in load_fixture("minimal") {
        let info = h.infos.entry(id.clone()).or_default();
        info.labels = labels_of(&src);
        info.title = Some(Content::text(id.as_str()));
    }
    h.infos.insert(
        EntryId::new("knuth84"),
        EntryInfo {
            id: EntryId::new("knuth84"),
            title: Some(Content::text("Literate Programming")),
            kind: Some(Symbol::new("reference")),
            labels: BTreeSet::new(),
            visibility: Some("public".into()),
        },
    );
    h.settings.insert("default-visibility".into(), Value::str("public"));
    // The base entries the minimal fixture imports (`@base/note` for the
    // recipe layout, `@base/theorem` for min-0009), with their kinds.
    for name in ["note", "theorem"] {
        let id = EntryId::new(format!("@base/{name}"));
        let src =
            std::fs::read_to_string(helia_testing::base_dir().join("entries").join(format!("{name}.hel"))).unwrap();
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        let errs: Vec<_> = m.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(errs.is_empty(), "{id} failed: {errs:#?}");
        for (k, v) in m.exports {
            if let Value::Func(f) = &v
                && let FuncRepr::Kind(spec) = &f.repr
            {
                h.kinds.insert(spec.name.clone(), spec.clone());
            }
            h.imports.insert((id.clone(), k), v);
        }
    }
    let src3 = fixture_src("minimal", "min-0003");
    let m3 = helia_elab::elaborate(&h, &EntryId::new("min-0003"), &src3, Pass::Facts);
    let errs: Vec<_> = m3.diagnostics.iter().filter(|d| d.is_error()).collect();
    assert!(errs.is_empty(), "min-0003 failed: {errs:#?}");
    for (k, v) in m3.exports {
        h.imports.insert((EntryId::new("min-0003"), k), v);
    }
    h
}

/// Errors (not warnings) of a module, rendered.
pub fn errors(m: &Module) -> Vec<String> {
    m.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.render_human(None)).collect()
}

/// Elaborate a snippet with a host, in pass 1.
pub fn elab1(h: &StubHost, src: &str) -> Module {
    helia_elab::elaborate(h, &EntryId::new("test"), src, Pass::Facts)
}

/// Elaborate a snippet with a host, in pass 2 (HTML).
pub fn elab2(h: &StubHost, src: &str) -> Module {
    helia_elab::elaborate(h, &EntryId::new("test"), src, Pass::Render { target: Target::Html })
}

/// The codes of all diagnostics.
pub fn codes_of(m: &Module) -> Vec<String> {
    m.diagnostics.iter().map(|d| d.code.to_string()).collect()
}

/// The text covered by a diagnostic's span.
pub fn span_text<'a>(src: &'a str, d: &Diagnostic) -> &'a str {
    let s = d.span.as_ref().expect("diagnostic has a span");
    &src[s.range.clone()]
}

/// Assert that `src` produces exactly one diagnostic, with `code`, whose span
/// covers exactly `expected` (first occurrence in `src`).
pub fn assert_diag(m: &Module, src: &str, code: &str, expected: &str) {
    let ds: Vec<&Diagnostic> = m.diagnostics.iter().filter(|d| d.code == code).collect();
    assert!(!ds.is_empty(), "expected {code}, got {:#?}", m.diagnostics);
    let d = ds[0];
    let got = span_text(src, d);
    assert_eq!(got, expected, "span of {code}: {d:?}");
}

pub mod project_host;
