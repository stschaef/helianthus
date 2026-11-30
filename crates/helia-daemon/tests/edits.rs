//! `edits.apply`: contract (params and results against
//! `schema/edits.apply.json`), conflicts, invalid params, and the HTTP path
//! the widget runtime uses (`api.propose` under `helia serve --allow-edit`).

use crate::common;

use common::*;
use helia_daemon::schema::{validate_params, validate_result};
use helia_daemon::{ClientError, DaemonOptions, HttpRequest};
use serde_json::{Value, json};

fn read(t: &TestDaemon, id: &str) -> String {
    std::fs::read_to_string(t.file(&format!("entries/{id}.hel"))).unwrap()
}

#[test]
fn edits_apply_contract() {
    let t = start("widgets-data", DaemonOptions::default());
    let mut c = t.client();
    let params = json!({
        "edits": {"helia-edits": 1, "site": "", "edits": [
            {"op": "set", "id": "wd-0020", "field": "status", "value": "done", "expected": "pending", "page": "wd-0003"},
            {"op": "create", "kind": "todo", "title": "From the daemon", "fields": {"due": "2026-10-03"}}
        ]}
    });
    validate_params("edits.apply", &params).unwrap();
    let before = read(&t, "wd-0020");
    let v = c.call("edits.apply", params).unwrap();
    validate_result("edits.apply", &v).unwrap_or_else(|e| panic!("{e:?}\n{v:#}"));
    assert_eq!(v["ok"], true);
    assert_eq!(v["applied"], 2);
    assert_eq!(v["results"][0]["status"], "applied");
    let created = v["results"][1]["id"].as_str().unwrap().to_string();
    assert!(created.starts_with("wd-"));
    assert_eq!(read(&t, "wd-0020"), before.replace("status: \"pending\"", "status: \"done\""));
    assert!(read(&t, &created).contains("due: \"2026-10-03\""));
    assert_eq!(v["paths"].as_array().unwrap().len(), 2);
    // The daemon's own view is up to date.
    let e = c.entry_get("wd-0020").unwrap();
    assert_eq!(e.meta["status"], "done");

    // Conflicts are results (ok: false), not errors; nothing is written.
    let v = c
        .call("edits.apply", json!({"edits": [{"op": "set", "id": "wd-0021", "field": "status", "value": "done", "expected": "pending"}]}))
        .unwrap();
    validate_result("edits.apply", &v).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["results"][0]["status"], "conflict");
    assert_eq!(v["results"][0]["actual"], "in-progress");
    assert!(read(&t, "wd-0021").contains("status: \"in-progress\""));
    // Positional params: (edits, force, dry_run).
    let v = c
        .call("edits.apply", json!([[{"op": "set", "id": "wd-0021", "field": "status", "value": "done", "expected": "pending"}], true, true]))
        .unwrap();
    validate_result("edits.apply", &v).unwrap();
    assert_eq!((v["ok"].clone(), v["dry_run"].clone(), v["applied"].clone()), (json!(true), json!(true), json!(1)));
    assert!(read(&t, "wd-0021").contains("status: \"in-progress\""), "dry run writes nothing");
    // Invalid edits are results too.
    let v = c.call("edits.apply", json!({"edits": [{"op": "frobnicate"}]})).unwrap();
    validate_result("edits.apply", &v).unwrap();
    assert_eq!(v["errors"], 1);

    // A malformed `edits` parameter is invalid params.
    match c.call("edits.apply", json!({"edits": "nope"})) {
        Err(ClientError::Rpc(e)) => assert_eq!(e.code, -32602, "{e:?}"),
        other => panic!("expected -32602, got {other:?}"),
    }
    match c.call("edits.apply", json!({})) {
        Err(ClientError::Rpc(e)) => assert_eq!(e.code, -32602, "{e:?}"),
        other => panic!("expected -32602, got {other:?}"),
    }
}

fn post(t: &TestDaemon, body: &Value, allow_edit: bool) -> (u16, Value) {
    let headers = vec![
        ("Host".to_string(), "127.0.0.1:1313".to_string()),
        ("Origin".to_string(), "http://127.0.0.1:1313".to_string()),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    let bytes = serde_json::to_vec(body).unwrap();
    let req = HttpRequest { method: "POST", path: "/api", headers: &headers, body: &bytes };
    let r = t.daemon.http_api(&req, allow_edit);
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

#[test]
fn edits_apply_over_http_as_the_widget_runtime_sends_it() {
    let t = start("widgets-data", DaemonOptions::default());
    // Exactly what runtime.js `propose` POSTs.
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "edits.apply",
                      "params": {"edits": [{"op": "set", "id": "wd-0012", "field": "reading", "value": "read", "expected": "to-read"}]}});
    let (status, v) = post(&t, &body, false);
    assert_eq!(status, 200);
    assert_eq!(v["error"]["code"], -32001, "refused without --allow-edit: {v}");
    assert!(read(&t, "wd-0012").contains("reading: \"to-read\""));
    let (status, v) = post(&t, &body, true);
    assert_eq!(status, 200);
    assert_eq!(v["result"]["ok"], true, "{v}");
    validate_result("edits.apply", &v["result"]).unwrap();
    assert!(read(&t, "wd-0012").contains("reading: \"read\""));
}
