//! Wrapped pages at the resolver level: several sections, depth, the
//! whole-page `entry` request (labelled headings, rewritten source links),
//! the `entry` field of links, dependency hashes, compressed snapshots.

use crate::common;

use std::sync::Arc;

use common::*;
use helia_core::config::ExternalSection;
use helia_core::{
    ArgType, Block, Content, ExternRequest, ExternResult, ExternSpec, Inline, ReturnType, RunSpec, Symbol, Value,
};
use helia_external::snapshot::{self, DocRecord};
use helia_external::{Op, Request, Resolver, wrap};
use helia_store::Store;

fn extern_req(r: &Request) -> ExternRequest {
    let spec = Arc::new(ExternSpec {
        name: "external".into(),
        args: vec![("request".into(), ArgType::Json)],
        returns: ReturnType::Json,
        run: RunSpec::InProcess("external".into()),
        version: "external-1".into(),
        trusted: false,
        concurrency: None,
    });
    let v = Value::from_json(&serde_json::to_value(r).unwrap());
    ExternRequest::new(spec, vec![(Symbol::new("request"), v)], None)
}

/// A store with the trimmed real nLab snapshots of "monad" and "Kleisli
/// category".
fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(camino::Utf8Path::from_path(dir.path()).unwrap().join(".store")).unwrap();
    for (page, file) in [("monad", "nlab-monad.html"), ("Kleisli category", "nlab-kleisli-category.html")] {
        let r = nlab_req(page, Op::Page, None);
        let raw = fixture(file);
        let rec = DocRecord {
            source: "nlab".into(),
            page: page.into(),
            url: r.url.clone(),
            final_url: r.url.clone(),
            fetched: "2026-09-25".into(),
            status: 200,
            content_type: Some("text/html".into()),
            etag: None,
            last_modified: None,
            raw: helia_core::Hash::of(&raw),
            bytes: raw.len() as u64,
            encoding: None,
            plain: None,
        };
        snapshot::save_doc(&store, &rec, &raw).unwrap();
    }
    (dir, store)
}

fn resolve(res: &Resolver, r: &Request) -> Value {
    match res.resolve(&extern_req(r)) {
        Ok(ExternResult::Json(v)) => v,
        other => panic!("{other:?}"),
    }
}

fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Record(r) => r.get(k).unwrap_or(&Value::None),
        _ => panic!("not a record"),
    }
}

fn content(v: &Value, k: &str) -> Content {
    match field(v, k) {
        Value::Content(c) => (**c).clone(),
        other => panic!("{k}: {other:?}"),
    }
}

fn headings(c: &Content) -> Vec<(u8, String)> {
    let mut out = Vec::new();
    let mut c = c.clone();
    use helia_core::content::Walk;
    c.walk_blocks(&mut |b| {
        if let Block::Heading { level, body, .. } = b {
            out.push((*level, Content::Inline(body.clone()).plain_text()));
        }
    });
    out
}

#[test]
fn several_sections_in_order_with_depth() {
    let (_d, store) = store();
    let res = Resolver::new(store, ExternalSection::default());
    let mut r = nlab_req("monad", Op::Page, None);
    r.source.heading_level = 1;
    r.sections = Some(vec!["Definition".into(), "idea".into()]);
    let v = resolve(&res, &r);
    let hs = headings(&content(&v, "content"));
    assert_eq!(
        hs,
        vec![
            (1, "Definition".into()),
            (2, "Monads".into()),
            (2, "Algebras/modules over a monad".into()),
            (1, "Idea".into())
        ],
        "in the order asked, each section's top heading at level 1"
    );
    r.depth = Some(1);
    let hs = headings(&content(&resolve(&res, &r), "content"));
    assert_eq!(hs, vec![(1, "Definition".into()), (1, "Idea".into())], "depth 1: no subsections");
    let text = content(&resolve(&res, &r), "content").plain_text();
    assert!(!text.contains("bicategory"), "subsection bodies dropped too");
    r.sections = Some(vec!["Idea".into(), "Definition".into()]);
    let hs = headings(&content(&resolve(&res, &r), "content"));
    assert_eq!(hs, vec![(1, "Idea".into()), (1, "Definition".into())]);
    // An unknown section is E-EXTERNAL.
    r.sections = Some(vec!["Idea".into(), "Nope".into()]);
    let e = res.resolve(&extern_req(&r)).unwrap_err();
    assert_eq!(e.code, "E-EXTERNAL");
}

#[test]
fn entry_request_labels_headings_and_rewrites_wrapped_links() {
    let (_d, store) = store();
    let res = Resolver::new(store, ExternalSection::default());
    let link = nlab_req("Kleisli category", Op::Link, None);
    let h0 = res.current_hash(&extern_req(&link));
    assert_eq!(field(&resolve(&res, &link), "entry"), &Value::None, "not wrapped yet");
    assert_eq!(field(&resolve(&res, &link), "id"), &Value::str("nlab--kleisli-category"));

    assert!(res.set_wrapped(["nlab--kleisli-category".to_string(), "nlab--monad".to_string()].into()));
    assert!(!res.set_wrapped(["nlab--kleisli-category".to_string(), "nlab--monad".to_string()].into()));
    assert_ne!(res.current_hash(&extern_req(&link)), h0, "a link's answer depends on the wrapped set");
    assert_eq!(field(&resolve(&res, &link), "entry"), &Value::str("nlab--kleisli-category"));

    let e = wrap::entry_request(&nlab_req("Kleisli category", Op::Wrap, Some("Idea")));
    assert_eq!((e.op, e.section.clone(), e.source.heading_level), (Op::Entry, None, 1));
    let v = resolve(&res, &e);
    let c = content(&v, "content");
    // Headings are labelled (anchors, table of contents) and outlined.
    let mut labels = Vec::new();
    let mut c2 = c.clone();
    use helia_core::content::Walk;
    c2.walk_blocks(&mut |b| {
        if let Block::Labelled { label, body } = b
            && let Block::Heading { outlined, .. } = &**body
        {
            assert!(outlined);
            labels.push(label.to_string());
        }
    });
    assert_eq!(&labels[..4], ["kleisli-category", "idea", "definition", "in-terms-of-free-algebras"]);
    let secs = match field(&v, "sections") {
        Value::Array(a) => a.len(),
        _ => 0,
    };
    assert_eq!(secs, labels.len());
    // Source links to wrapped pages are entry links; others stay external;
    // links to an anchor keep the original.
    let mut entry_links = Vec::new();
    let mut ext_links = Vec::new();
    c2.walk_inlines(&mut |i| match i {
        Inline::EntryLink { id, .. } => entry_links.push(id.to_string()),
        Inline::Link { url, .. } => ext_links.push(url.clone()),
        _ => {}
    });
    assert!(entry_links.iter().any(|i| i == "nlab--monad"), "{entry_links:?}");
    assert!(ext_links.iter().any(|u| u.ends_with("/nlab/show/Eilenberg-Moore+category")));
    assert!(ext_links.iter().any(|u| u.contains("adjoint+functor#RelationToMonads")), "{ext_links:?}");
}

#[test]
fn wrap_of_a_missing_page_is_an_error_naming_the_entry() {
    let (_d, store) = store();
    let res = Resolver::new(store, ExternalSection::default());
    let e = res.resolve(&extern_req(&nlab_req("functor", Op::Wrap, None))).unwrap_err();
    assert_eq!(e.code, "E-EXTERNAL-MISSING");
    assert!(e.notes.iter().any(|n| n.contains("nlab--functor")), "{:?}", e.notes);
    // A link to it is not an error.
    assert!(res.resolve(&extern_req(&nlab_req("functor", Op::Link, None))).is_ok());
}

#[test]
fn virtual_source_is_a_typst_entry_of_kind_external_page() {
    let (_d, store) = store();
    let res = Resolver::new(store, ExternalSection::default());
    let r = nlab_req("Kleisli category", Op::Wrap, None);
    let (rec, title) = res.snapshot_title(&r).unwrap();
    assert_eq!(title, "Kleisli category");
    let src = wrap::virtual_source(&r, &title, &rec);
    assert!(src.contains("#show: external-page"), "{src}");
    assert!(src.contains("title: [#\"Kleisli category\"]"));
    assert!(src.contains("visibility: \"public\""));
    assert!(src.contains("tags: (\"external\", \"nlab\")"));
    assert!(src.contains("\"op\": \"entry\""));
}

#[test]
fn large_snapshots_are_stored_compressed() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(camino::Utf8Path::from_path(dir.path()).unwrap().join(".store")).unwrap();
    let raw = fixture_str("nlab-monad.html").repeat(3).into_bytes();
    let rec = DocRecord {
        source: "nlab".into(),
        page: "monad".into(),
        url: "https://ncatlab.org/nlab/show/monad".into(),
        final_url: "https://ncatlab.org/nlab/show/monad".into(),
        fetched: "2026-09-25".into(),
        status: 200,
        content_type: None,
        etag: None,
        last_modified: None,
        raw: helia_core::Hash::of(&raw),
        bytes: 0,
        encoding: None,
        plain: None,
    };
    snapshot::save_doc(&store, &rec, &raw).unwrap();
    let (_, saved) = snapshot::doc(&store, &helia_external::request::doc_key("nlab", &rec.url)).unwrap();
    assert_eq!(saved.encoding.as_deref(), Some("gzip"));
    assert_eq!(saved.bytes, raw.len() as u64);
    assert_eq!(saved.content_hash(), helia_core::Hash::of(&raw));
    assert!(store.get(&saved.raw).unwrap().len() < raw.len() / 3);
    assert_eq!(snapshot::raw(&store, &saved).unwrap(), raw);
}
