//! Contract tests of the structure-edit methods (`entry.extract`,
//! `entry.inline`, `entry.refile`, `todos.archive`) on a temp copy of
//! `fixtures/structure`: results validate against the schemas, dry runs
//! write nothing, applied edits rebuild (a `rebuilt` notification with
//! cause `request`), bad params are -32602, refused edits are HELIA errors,
//! mutations need `--allow-edit` over HTTP.

use crate::common;

use std::collections::BTreeSet;

use common::*;
use helia_daemon::protocol::codes;
use helia_daemon::{CallCtx, ClientError, DaemonOptions, schema};
use serde_json::{Value, json};

fn call(t: &TestDaemon, method: &str, params: Value) -> Value {
    schema::validate_params(method, &params).unwrap_or_else(|e| panic!("{method} {params}: {e:#?}"));
    let v = t.client().call(method, params.clone()).unwrap_or_else(|e| panic!("{method} {params}: {e}"));
    schema::validate_result(method, &v).unwrap_or_else(|e| panic!("{method}: {e:#?}\n{v:#}"));
    v
}

fn read(t: &TestDaemon, id: &str) -> String {
    std::fs::read_to_string(t.file(&format!("entries/{id}.hel"))).unwrap()
}

#[test]
fn extract_inline_refile_archive_over_the_socket() {
    let t = start("structure", DaemonOptions::default());
    let orig = read(&t, "str-0001");

    // Dry run: a plan, nothing written.
    let v = call(&t, "entry.extract", json!({ "id": "str-0001", "heading": "main", "dry_run": true }));
    assert_eq!(v["new_id"], "str-0014");
    assert_eq!(v["broken"][0]["entry"], "str-0002");
    assert!(v["diff"].as_str().unwrap().contains("+#helia.transclude(\"str-0014\", level: 2) <main>"));
    assert_eq!(read(&t, "str-0001"), orig);
    assert!(!t.file("entries/str-0014.hel").exists());

    // Apply (positional params), with a rebuild the next query sees.
    let v = call(&t, "entry.extract", json!(["str-0001", "main", null, "str-main", false, false, false]));
    assert_eq!(v["applied"], true);
    assert!(t.file("entries/str-main.hel").exists());
    let facts = t.client().call("entry.facts", json!({ "id": "str-0001" })).unwrap();
    assert!(facts.as_array().unwrap().iter().any(|f| f["relation"] == "transclude"), "rebuilt after the edit");
    let diags = t.client().call("check.run", json!({})).unwrap();
    assert_eq!(diags["errors"], 1, "only the reported broken link: {diags:#}");

    // Inline back, deleting the child: the original text returns.
    let v = call(
        &t,
        "entry.inline",
        json!({ "id": "str-0001", "transclusion": { "child": "str-main" }, "delete_child": true }),
    );
    assert_eq!(v["deleted"], "str-main");
    assert_eq!(read(&t, "str-0001"), orig);
    assert!(!t.file("entries/str-main.hel").exists());

    // Refile after a heading.
    let v =
        call(&t, "entry.refile", json!({ "id": "str-0001", "heading": "Aside", "to": "str-0004", "after": "first" }));
    assert_eq!(v["files"].as_array().unwrap().len(), 2);
    assert!(read(&t, "str-0004").contains("== Aside\nNothing to see.\n"));

    // Archive: dry run lists, apply moves.
    let v = call(&t, "todos.archive", json!({ "dry_run": true }));
    let ids: BTreeSet<&str> = v["todos"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(ids, BTreeSet::from(["str-0010", "str-0011", "str-0013"]));
    let v = call(&t, "todos.archive", json!({ "older_than": 30, "mode": "both" }));
    assert_eq!(v["todos"].as_array().unwrap().len(), 2);
    assert!(t.file("entries/archive/str-0010.hel").exists());
    let e = t.client().call("entry.get", json!({ "id": "str-0010" })).unwrap();
    assert!(e["path"].as_str().unwrap().ends_with("archive/str-0010.hel"), "{e}");
}

#[test]
fn errors_and_permissions() {
    let t = start("structure", DaemonOptions::default());
    let mut c = t.client();
    let code = |r: Result<Value, ClientError>| match r {
        Err(ClientError::Rpc(e)) => e.code,
        other => panic!("expected an RPC error, got {other:?}"),
    };
    assert_eq!(code(c.call("entry.extract", json!({ "id": "str-0001" }))), codes::INVALID_PARAMS);
    assert_eq!(code(c.call("entry.extract", json!({ "id": "str-0001", "heading": [1] }))), codes::INVALID_PARAMS);
    assert_eq!(code(c.call("todos.archive", json!({ "older_than": "soon" }))), codes::INVALID_PARAMS);
    assert_eq!(code(c.call("todos.archive", json!({ "mode": "shred" }))), codes::INVALID_PARAMS);
    assert_eq!(code(c.call("entry.extract", json!({ "id": "str-0001", "heading": "nope" }))), codes::HELIA_ERROR);
    assert_eq!(code(c.call("entry.inline", json!({ "id": "str-0001", "transclusion": 3 }))), codes::HELIA_ERROR);
    assert_eq!(
        code(c.call("entry.refile", json!({ "id": "str-0001", "heading": "main", "to": "nope-1" }))),
        codes::HELIA_ERROR
    );
    // Over HTTP without --allow-edit, mutating methods are refused.
    let ctx = CallCtx::http(false);
    let r = t.daemon.handle_value(
        json!({ "jsonrpc": "2.0", "id": 1, "method": "entry.extract", "params": { "id": "str-0001", "heading": "main", "dry_run": true } }),
        &ctx,
    );
    assert_eq!(r.unwrap()["error"]["code"], codes::FORBIDDEN);
}
