//! The capture discipline: resolution never fetches; refresh populates the
//! store; later resolution is hermetic.

use crate::common;

use std::sync::Arc;

use common::*;
use helia_core::config::ExternalSection;
use helia_core::{ArgType, ExternRequest, ExternResult, ExternSpec, ReturnType, RunSpec, Symbol, Value};
use helia_external::http::{HttpClient, HttpOpts};
use helia_external::{Op, RefreshOpts, Request, Resolver};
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

fn client(mock: &helia_external::mock::MockServer) -> HttpClient {
    HttpClient::new(HttpOpts {
        rewrites: vec![("https://ncatlab.org".into(), mock.url().into())],
        rate_limit: std::time::Duration::ZERO,
        ..HttpOpts::default()
    })
}

fn field<'a>(v: &'a Value, k: &str) -> &'a Value {
    match v {
        Value::Record(r) => r.get(k).unwrap_or(&Value::None),
        _ => panic!("not a record"),
    }
}

#[test]
fn resolve_never_fetches_refresh_populates_hermetic_after() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(camino::Utf8Path::from_path(dir.path()).unwrap().join(".store")).unwrap();
    let cfg = ExternalSection::default();
    let mock = mock();
    let page = extern_req(&nlab_req("adjoint functor", Op::Page, None));
    let link = extern_req(&nlab_req("adjoint functor", Op::Link, None));

    // Build side: a missing snapshot is E-EXTERNAL-MISSING for pages, a
    // plain record for links, and no connection is attempted.
    let res = Resolver::new(store.clone(), cfg.clone());
    let h0 = res.current_hash(&page);
    let err = res.resolve(&page).unwrap_err();
    assert_eq!(err.code, "E-EXTERNAL-MISSING");
    assert!(err.notes.iter().any(|n| n.contains("helia external refresh nlab")), "{err:?}");
    let ExternResult::Json(l) = res.resolve(&link).unwrap() else { panic!() };
    assert_eq!(field(&l, "missing"), &Value::Bool(true));
    assert_eq!(res.take_missing().len(), 1);
    assert_eq!(mock.connections(), 0, "resolution must not touch the network");

    // Refresh fetches what resolution recorded, with our User-Agent.
    let items = helia_external::refresh_with(&store, &cfg, &client(&mock), &RefreshOpts::default()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].status, "fetched", "{items:?}");
    let seen = mock.seen();
    let pg = seen.iter().find(|s| s.path == "/nlab/show/adjoint+functor").unwrap();
    assert!(pg.header("user-agent").unwrap().starts_with("helia/"));
    assert!(seen.iter().any(|s| s.path == "/robots.txt"));

    // Now resolution succeeds and the dependency hash moved.
    assert_ne!(res.current_hash(&page), h0);
    let ExternResult::Json(v) = res.resolve(&page).unwrap() else { panic!() };
    assert_eq!(field(&v, "title-text"), &Value::str("adjoint functor"));
    assert_eq!(field(&v, "missing"), &Value::Bool(false));
    assert!(matches!(field(&v, "css"), Value::Str(s) if s.contains(".helia-ext-nlab")));

    // Hermetic: the server is gone, a fresh resolver on the same store works.
    let before = mock.connections();
    drop(mock);
    let res2 = Resolver::new(store.clone(), cfg.clone());
    assert!(res2.resolve(&page).is_ok());
    assert!(res2.resolve(&extern_req(&nlab_req("adjoint functor", Op::Page, Some("Idea")))).is_ok());
    assert!(before > 0);
    // gc keeps the snapshot.
    let roots = helia_external::gc_roots(&store);
    assert!(roots.len() >= 3);
}

#[test]
fn refresh_policy_and_conditional_requests() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(camino::Utf8Path::from_path(dir.path()).unwrap()).unwrap();
    let cfg = ExternalSection::default();
    let mock = mock();
    let res = Resolver::new(store.clone(), cfg.clone());
    let _ = res.resolve(&extern_req(&nlab_req("adjoint functor", Op::Page, None)));
    let c = client(&mock);
    assert_eq!(helia_external::refresh_with(&store, &cfg, &c, &RefreshOpts::default()).unwrap()[0].status, "fetched");
    // Fresh under `refresh: (days: 30)`: nothing is fetched.
    let n = mock.connections();
    assert_eq!(helia_external::refresh_with(&store, &cfg, &c, &RefreshOpts::default()).unwrap()[0].status, "fresh");
    assert_eq!(mock.connections(), n);
    // Forced refetch; later a stale snapshot revalidates with If-None-Match.
    assert_eq!(
        helia_external::refresh_with(&store, &cfg, &c, &RefreshOpts { force: true, ..Default::default() }).unwrap()[0]
            .status,
        "unchanged"
    );
    // Filters: another source is an error.
    assert!(
        helia_external::refresh_with(
            &store,
            &cfg,
            &c,
            &RefreshOpts { source: Some("nope".into()), ..Default::default() }
        )
        .is_err()
    );
    let st = helia_external::status(&store, &cfg);
    assert_eq!(st.len(), 1);
    assert!(!st[0].stale && st[0].fetched.is_some());
}

#[test]
fn robots_disallow_is_respected() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(camino::Utf8Path::from_path(dir.path()).unwrap()).unwrap();
    let cfg = ExternalSection::default();
    let mock = mock();
    mock.route("/robots.txt", helia_external::mock::Route::ok("text/plain", "User-agent: *\nDisallow: /nlab/\n"));
    let res = Resolver::new(store.clone(), cfg.clone());
    let _ = res.resolve(&extern_req(&nlab_req("adjoint functor", Op::Page, None)));
    let items = helia_external::refresh_with(&store, &cfg, &client(&mock), &RefreshOpts::default()).unwrap();
    assert_eq!(items[0].status, "failed");
    assert!(items[0].message.as_deref().unwrap().contains("robots.txt"));
    assert!(!mock.paths().contains(&"/nlab/show/adjoint+functor".to_string()));
}
