//! `action.list`, `action.run` and `ref.search`: contract (schemas),
//! dry runs, permission gating over the socket and over HTTP (with and
//! without `--allow-edit`, `[actions] allow-network`), outbox invocations
//! through `edits.apply`, and the paper-search "Add" flow (`action.run`
//! add-paper → `ref.add`) and `ref.search` against the mock server.

use crate::common;

use common::*;
use helia_daemon::schema::{validate_params, validate_result};
use helia_daemon::{ClientError, DaemonOptions, HttpRequest};
use helia_external::mock::{MockServer, Route};
use serde_json::{Value, json};

fn post(t: &TestDaemon, method: &str, params: Value, allow_edit: bool) -> Value {
    validate_params(method, &params).unwrap_or_else(|e| panic!("{method} {params}: {e:?}"));
    let headers = vec![
        ("Host".to_string(), "127.0.0.1:1313".to_string()),
        ("Origin".to_string(), "http://127.0.0.1:1313".to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let bytes = serde_json::to_vec(&body).unwrap();
    let req = HttpRequest { method: "POST", path: "/api", headers: &headers, body: &bytes };
    let r = t.daemon.http_api(&req, allow_edit);
    assert_eq!(r.status, 200);
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    if let Some(res) = v.get("result") {
        validate_result(method, res).unwrap_or_else(|e| panic!("{method}: {e:?}\n{res:#}"));
    }
    v
}

fn read(t: &TestDaemon, id: &str) -> String {
    std::fs::read_to_string(t.file(&format!("entries/{id}.hel"))).unwrap()
}

fn allow_network(t: &TestDaemon) {
    let p = t.file("helia.toml");
    let toml = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{toml}\n[actions]\nallow-network = true\n")).unwrap();
}

#[test]
fn socket_contract_and_errors() {
    let t = start("actions", DaemonOptions::default());
    let mut c = t.client();
    let list = c.call("action.list", json!({})).unwrap();
    validate_result("action.list", &list).unwrap();
    let names: Vec<&str> = list.as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"bump") && names.contains(&"add-paper"), "{names:?}");

    let p = json!({"name": "bump", "params": {"id": "ac-0001", "by": 4}, "dry_run": true});
    validate_params("action.run", &p).unwrap();
    let r = c.call("action.run", p).unwrap();
    validate_result("action.run", &r).unwrap_or_else(|e| panic!("{e:?}\n{r:#}"));
    assert_eq!((r["ok"].clone(), r["dry_run"].clone()), (json!(true), json!(true)));
    assert_eq!(r["edits"], json!([{"op": "set", "id": "ac-0001", "field": "count", "value": 5, "expected": 1}]));
    assert!(read(&t, "ac-0001").contains("count: 1"));
    // Positional params; the socket may write.
    let r = c.call("action.run", json!(["bump", {"id": "ac-0001"}])).unwrap();
    validate_result("action.run", &r).unwrap();
    assert_eq!(r["applied"], 1);
    assert!(read(&t, "ac-0001").contains("count: 2"));
    // The daemon's view follows.
    assert_eq!(c.entry_get("ac-0001").unwrap().meta["count"], 2);

    let code = |c: &mut helia_daemon::Client, p: Value| match c.call("action.run", p) {
        Err(ClientError::Rpc(e)) => e.code,
        other => panic!("expected an RPC error, got {other:?}"),
    };
    assert_eq!(code(&mut c, json!({"name": "nope"})), -32602);
    assert_eq!(code(&mut c, json!({"name": "bump", "params": {"id": "ac-0001", "by": "x"}})), -32602);
    assert_eq!(code(&mut c, json!({"name": "bump", "params": "x"})), -32602);
    assert_eq!(code(&mut c, json!({"name": "broken"})), -32000);
    // Network actions need [actions] allow-network, even on the socket.
    assert_eq!(code(&mut c, json!({"name": "add-paper", "params": {"id": "arXiv:2301.00001"}})), -32001);
    // Permission violations and conflicts are results.
    let r = c.call("action.run", json!({"name": "sneaky"})).unwrap();
    validate_result("action.run", &r).unwrap();
    assert_eq!(r["ok"], false);
}

#[test]
fn http_gating() {
    let t = start("actions", DaemonOptions::default());
    let p = json!({"name": "add-todo", "params": {"title": "Over HTTP"}});
    // Read-only server: a writing run is refused, a dry run is fine.
    let v = post(&t, "action.run", p.clone(), false);
    assert_eq!(v["error"]["code"], -32001, "{v}");
    let mut dry = p.clone();
    dry["dry_run"] = json!(true);
    let v = post(&t, "action.run", dry, false);
    assert_eq!(v["result"]["ok"], true, "{v}");
    assert!(post(&t, "action.list", json!({}), false)["result"].as_array().unwrap().len() >= 9);
    // --allow-edit: applied.
    let v = post(&t, "action.run", p, true);
    assert_eq!(v["result"]["ok"], true, "{v}");
    let id = v["result"]["results"][0]["id"].as_str().unwrap().to_string();
    assert!(read(&t, &id).contains("Over HTTP"));
    // Network action under --allow-edit without the config flag: refused.
    let paper = json!({"name": "add-paper", "params": {"id": "arXiv:2301.00001"}});
    let v = post(&t, "action.run", paper, true);
    assert_eq!(v["error"]["code"], -32001, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("allow-network"));
    // Outbox invocations through edits.apply (what `helia apply` sends).
    let v = post(
        &t,
        "edits.apply",
        json!({"edits": [{"op": "action", "name": "bump", "params": {"id": "ac-0001", "by": 9}}]}),
        true,
    );
    assert_eq!(v["result"]["ok"], true, "{v}");
    assert!(read(&t, "ac-0001").contains("count: 10"));
}

fn fixture(dir: &str, name: &str) -> Vec<u8> {
    std::fs::read(helia_testing::workspace_root().join("fixtures/external").join(dir).join(name)).unwrap()
}

/// The paper-search widget's flows: `ref.search` (served, read-only) and
/// "Add" → `action.run add-paper` → `ref.add`, all against the mock server.
/// (One test: it points the HELIA_* endpoint variables at the mock.)
#[test]
fn paper_search_flows_against_the_mock() {
    let m = MockServer::start();
    m.route("/crossref/works?*", Route::ok("application/json", fixture("search", "crossref.json")));
    m.route("/openalex/works?*", Route::ok("application/json", fixture("search", "openalex.json")));
    m.route("/s2/graph/v1/paper/search?*", Route::ok("application/json", fixture("search", "s2.json")));
    m.route("/dblp/search/publ/api?*", Route::ok("application/json", fixture("search", "dblp.json")));
    m.route(
        "/arxiv/api/query?search_query=all:linear+AND+all:logic&start=0&max_results=10",
        Route::ok("application/atom+xml", fixture("search", "arxiv.xml")),
    );
    m.route(
        "/arxiv/api/query?id_list=2301.00001",
        Route::ok("application/atom+xml", fixture("http", "arxiv-2301.00001.xml")),
    );
    m.route("/arxiv/pdf/2301.00001", Route::ok("application/pdf", fixture("http", "tiny.pdf")));
    let b = m.url().to_string();
    // SAFETY: the only test in this binary reading these variables.
    unsafe {
        std::env::set_var("HELIA_ARXIV_API", format!("{b}/arxiv/api/query"));
        std::env::set_var("HELIA_ARXIV_PDF", format!("{b}/arxiv/pdf"));
        std::env::set_var("HELIA_CROSSREF_API", format!("{b}/crossref"));
        std::env::set_var("HELIA_OPENALEX_API", format!("{b}/openalex"));
        std::env::set_var("HELIA_S2_API", format!("{b}/s2"));
        std::env::set_var("HELIA_DBLP", format!("{b}/dblp"));
        // The guarded reference importer may reach this mock, and nothing else here.
        std::env::set_var(helia_external::http::LOOPBACK_ALLOW_ENV, b.trim_start_matches("http://"));
    }
    let t = start("actions", DaemonOptions::default());
    let p = t.file("helia.toml");
    let toml = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{toml}\n[external]\nrate-limit-ms = 0\n")).unwrap();

    // ref.search over HTTP without --allow-edit (what the served widget sends).
    let v = post(&t, "ref.search", json!({"query": "linear logic", "limit": 10}), false);
    let hits = v["result"]["hits"].as_array().unwrap_or_else(|| panic!("{v}"));
    let titles: Vec<&str> = hits.iter().map(|h| h["title"].as_str().unwrap()).collect();
    assert_eq!(
        titles,
        [
            "Linear logic",
            "Session Types as Linear Logic Propositions",
            "Linear Logic for Resource Semantics",
            "Proof Nets Revisited"
        ],
        "{v:#}"
    );
    assert!(m.paths().iter().all(|p| !p.contains("mailto")));
    // With a contact email: mailto for Crossref and OpenAlex only.
    std::fs::write(
        &p,
        format!("{toml}\n[external]\nrate-limit-ms = 0\n[references]\ncontact-email = \"me@example.org\"\n"),
    )
    .unwrap();
    post(
        &t,
        "ref.search",
        json!({"query": "linear logic", "sources": ["crossref", "openalex", "semanticscholar"]}),
        false,
    );
    let mailtos: Vec<String> = m.paths().into_iter().filter(|p| p.contains("mailto=me%40example.org")).collect();
    assert_eq!(mailtos.len(), 2, "{mailtos:?}");

    // "Add": read-only server refuses; --allow-edit without the network
    // flag refuses; with it, ref.add runs and the paper is written.
    let add = json!({"name": "add-paper", "params": {"id": "arXiv:2301.00001", "reading": "to-read"}});
    assert_eq!(post(&t, "action.run", add.clone(), false)["error"]["code"], -32001);
    assert_eq!(post(&t, "action.run", add.clone(), true)["error"]["code"], -32001);
    allow_network(&t);
    let v = post(&t, "action.run", add.clone(), true);
    assert_eq!(v["result"]["ok"], true, "{v:#}");
    assert_eq!(v["result"]["results"][0]["id"], "lovelace2023graded");
    let src = std::fs::read_to_string(t.file("entries/references/lovelace2023graded/lovelace2023graded.hel")).unwrap();
    assert!(src.contains("reading: \"to-read\"") && src.contains("pdf: helia.asset("), "{src}");
    assert!(t.file("assets/pdfs/lovelace2023graded.pdf").exists());
    // The outbox form (static site, applied later by `helia apply`).
    let v = post(
        &t,
        "edits.apply",
        json!({"edits": [{"op": "action", "name": "add-paper", "params": {"id": "arXiv:2301.00001", "reading": "read"}, "page": "ac-0001", "widget": "base-paper-search"}]}),
        true,
    );
    assert_eq!(v["result"]["ok"], true, "{v:#}");
    assert!(
        std::fs::read_to_string(t.file("entries/references/lovelace2023graded/lovelace2023graded.hel"))
            .unwrap()
            .contains("reading: \"read\"")
    );
}
