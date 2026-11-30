//! Contract tests: every method, called over the socket on a temp
//! copy of `fixtures/minimal`, returns a result that validates against its
//! schema file (and every request sent validates against the params
//! schema); notifications validate against `notifications.json`; the
//! JSON-RPC envelope (errors, batches, notifications, framings) behaves as
//! documented.

use crate::common;

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use common::*;
use helia_daemon::protocol::{METHODS, codes};
use helia_daemon::{Client, ClientError, DaemonOptions, schema};
use serde_json::{Value, json};

/// Call and validate params and result against the schemas.
fn checked(c: &mut Client, method: &str, params: Value, seen: &mut BTreeSet<String>) -> Value {
    if let Err(e) = schema::validate_params(method, &params) {
        panic!("{method} params {params} violate the schema: {e:#?}");
    }
    let v = c.call(method, params.clone()).unwrap_or_else(|e| panic!("{method} {params}: {e}"));
    if let Err(e) = schema::validate_result(method, &v) {
        panic!("{method} result violates the schema: {e:#?}\n{}", serde_json::to_string_pretty(&v).unwrap());
    }
    seen.insert(method.to_string());
    v
}

#[test]
fn every_method_matches_its_schema() {
    let t = start("minimal", DaemonOptions::default());
    let mut c = t.client();
    let mut seen = BTreeSet::new();
    let mut s = |m: &str, p: Value| checked(&mut c, m, p, &mut seen);

    let list = s("entries.list", json!({}));
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|e| e["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"min-0001") && ids.windows(2).all(|w| w[0] <= w[1]), "{ids:?}");
    let project_entries = list.as_array().unwrap().iter().filter(|e| e["id"].as_str().unwrap().starts_with("min-"));
    assert!(project_entries.clone().count() >= 9);
    assert!(project_entries.into_iter().all(|e| e["path"].as_str().is_some_and(|p| p.starts_with("entries/"))));
    let recipes = s("entries.list", json!({ "filter": { "kind": "recipe" }, "sort": "title" }));
    assert!(recipes.as_array().unwrap().iter().all(|e| e["kind"] == "recipe"));
    s("entries.list", json!({ "filter": { "text": "PANCAKE", "include_base": true }, "sort": "mtime" }));

    let e = s("entry.get", json!({ "id": "min-0001" }));
    assert_eq!(e["id"], "min-0001");
    assert!(e["source"].as_str().unwrap().contains("helia.meta"));
    s("entry.get", json!(["min-0002"]));

    let facts = s("entry.facts", json!({ "id": "min-0001" }));
    assert!(facts.as_array().unwrap().iter().any(|f| f["relation"] == "title"));

    let back = s("entry.backlinks", json!({ "id": "min-0001" }));
    assert!(back.as_array().unwrap().iter().all(Value::is_string));

    let html = s("entry.render", json!({ "id": "min-0001" }));
    assert!(html["html"].as_str().unwrap().contains('<'));
    s("entry.render", json!({ "id": "min-0005", "profile": "public" }));

    let pdf = s("entry.pdf", json!({ "id": "min-0005" }));
    assert!(std::path::Path::new(pdf["path"].as_str().unwrap()).is_file());
    assert!(pdf["size"].as_u64().unwrap() > 0);

    let md = s("entry.export", json!({ "id": "min-0007", "format": "md", "opts": { "math": "tex" } }));
    assert!(md["text"].as_str().unwrap().contains("$$"), "{md}");
    let tex = s("entry.export", json!(["min-0005", "latex", { "fragment": true }]));
    assert!(tex["text"].as_str().unwrap().contains("\\cite[p.~3]{knuth84}"), "{tex}");
    assert!(tex["bib"].as_str().unwrap().contains("@article{knuth84"));

    let created = s("entry.create", json!({ "kind": "note", "title": "Contract", "fields": { "tags": "contract" } }));
    let new_id = created["id"].as_str().unwrap().to_string();
    let text = std::fs::read_to_string(created["path"].as_str().unwrap()).unwrap();
    assert!(text.contains("Contract"));
    if let Some(cur) = created["cursor"].as_u64() {
        assert!(cur as usize <= text.len());
    }
    s("entry.create", json!({ "kind": "note", "skeleton": {}, "fields": { "title": "Emacs style" } }));

    let set = s("entry.set", json!({ "id": new_id, "field": "status", "value": "done" }));
    assert_eq!(set["changed"], true);
    let set = s("entry.set", json!({ "id": new_id, "field": "status", "value": "done" }));
    assert_eq!(set["changed"], false, "same value: file untouched");
    s("entry.set", json!([new_id, "rank", "3", true]));

    let all = s("entry.diagnostics", json!({}));
    assert!(all.is_array());
    s("entry.diagnostics", json!({ "id": "min-0001" }));

    let src = std::fs::read_to_string(t.file("entries/min-0005.hel")).unwrap();
    let broken =
        s("entry.source.set", json!({ "id": "min-0005", "text": format!("{src}\n#nonexistent-function()\n") }));
    assert_eq!(broken["overlay"], true);
    assert!(!broken["diagnostics"].as_array().unwrap().is_empty(), "{broken}");
    let got = s("entry.get", json!({ "id": "min-0005" }));
    assert_eq!(got["overlay"], true);
    assert!(got["source"].as_str().unwrap().contains("nonexistent-function"));
    assert_eq!(std::fs::read_to_string(t.file("entries/min-0005.hel")).unwrap(), src, "nothing written");
    let fixed = s("entry.source.clear", json!({ "id": "min-0005" }));
    assert_eq!(fixed["overlay"], false);
    assert!(fixed["diagnostics"].as_array().unwrap().iter().all(|d| d["severity"] != "error"), "{fixed}");

    let link = s("link.resolve", json!({ "text": "min-0001:intro" }));
    assert_eq!(link["exists"], true);
    let missing = s("link.resolve", json!({ "text": "nope-9999", "from": "min-0001" }));
    assert_eq!(missing["exists"], false);

    // Header edits as byte ranges, nothing written; the configuration.
    let src = std::fs::read_to_string(t.file("entries/min-0007.hel")).unwrap();
    let e = s("meta.edit", json!({ "text": src, "add_tag": "breakfast" }));
    assert_eq!(e["tags"], json!(["math", "food"]));
    let edit = &e["edits"][0];
    let (a, b) = (edit["start"].as_u64().unwrap() as usize, edit["end"].as_u64().unwrap() as usize);
    let new = format!("{}{}{}", &src[..a], edit["text"].as_str().unwrap(), &src[b..]);
    assert!(new.contains("tags: (\"math\", \"food\", \"breakfast\")"), "{new}");
    let e = s("meta.edit", json!({ "text": src, "field": "visibility", "value": "private", "id": "min-0007" }));
    assert_eq!(e["value"], "\"public\"");
    assert_eq!(e["edits"][0]["text"], "rivate");
    let e = s("meta.edit", json!(["#helia.meta(title: [T])", "visibility"]));
    assert!(e["meta"] == json!(true) && e["value"].is_null() && e["edits"] == json!([]));
    assert_eq!(std::fs::read_to_string(t.file("entries/min-0007.hel")).unwrap(), src, "nothing written");
    let cfg = s("config.get", json!({}));
    assert_eq!(cfg["root"], t.root.as_str());
    assert!(cfg["references"]["pdf_dir"].is_string());
    let listed = s("entries.list", json!({ "fields": ["visibility", "nonesuch"], "filter": { "tag": "math" } }));
    let rows = listed.as_array().unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|r| r["fields"] == json!({ "visibility": "public" })), "{listed}");

    let kinds = s("kinds.list", json!({}));
    let note = kinds.as_array().unwrap().iter().find(|k| k["name"] == "note").expect("note kind");
    assert!(note["skeletons"].is_object());

    let rows = s("query.run", json!({ "program": "?X, ?T -: tag ?X \"math\", title ?X ?T\norder by ?X" }));
    let rows = rows.as_array().unwrap();
    assert!(!rows.is_empty());
    assert!(rows[0]["X"]["id"].is_string(), "entry refs are objects: {}", rows[0]);
    s("query.run", json!({ "program": "?X -: tag ?X \"math\"", "shape": { "X": "entry-ref" }, "profile": "public" }));
    let text = s("query.run", json!({ "program": "?X -: tag ?X \"math\"", "format": "text", "shape": {} }));
    assert!(text.as_str().unwrap().contains("rows"));
    let hits = s("search.run", json!({ "query": "pancake", "limit": 5 }));
    assert!(hits.as_array().is_some_and(|h| !h.is_empty() && h.len() <= 5), "{hits}");
    s("search.run", json!(["tag:math pan", null, "public"]));

    let caps = s("capture.refresh", json!({}));
    assert!(caps.is_array());

    let sub = s("watch.subscribe", json!({}));
    assert_eq!(sub, json!({ "subscribed": true, "ready": true }));
    s("watch.unsubscribe", json!({}));

    let st = s("build.status", json!({}));
    assert!(st["daemon"]["requests"].as_u64().unwrap() > 10);
    assert_eq!(st["daemon"]["socket"], json!(t.socket.as_str()));

    let b = s("build.run", json!({ "profile": "public" }));
    assert_eq!(b["profile"], "public");
    s("build.run", json!({}));

    let chk = s("check.run", json!({ "strict": false }));
    assert!(chk["entries"].as_u64().unwrap() >= 9);

    s("gc", json!({}));

    let fr = s("render.fragments", json!({ "id": "min-0007", "color": "#112233", "scale": 1.5 }));
    let src = std::fs::read_to_string(t.file("entries/min-0007.hel")).unwrap();
    let items = fr["fragments"].as_array().unwrap();
    assert!(items.len() >= 10);
    for f in items {
        let (a, b) = (f["start"].as_u64().unwrap() as usize, f["end"].as_u64().unwrap() as usize);
        assert!(src[a..b].starts_with('$') && src[a..b].ends_with('$'), "{f}");
        assert!(f["svg"].as_str().unwrap().contains("#112233"));
    }
    s("render.fragments", json!(["min-0009", ["math"]]));
    s("render.fragments", json!({ "id": { "text": "$a$ and $ b $" }, "stream": true }));
    let m = s("render.math", json!({ "src": "x^2", "block": false, "color": "#abcdef" }));
    assert!(m["svg"].as_str().unwrap().contains("#abcdef"));
    let closed = s("render.close", json!({ "buffer": "min-0007" }));
    assert_eq!(closed["closed"], true);

    // External sources and reference import (no network: nothing recorded,
    // an unresolvable input, a local bib file).
    assert_eq!(s("external.status", json!({})), json!([]));
    assert_eq!(s("external.refresh", json!({})), json!([]));
    let added = s("ref.add", json!({ "inputs": ["not an identifier"], "no_pdf": true }));
    assert_eq!(added[0]["status"], "failed");
    let bib = t.file("contract.bib");
    std::fs::write(&bib, "@book{contractbook, title = {A Book}, author = {Doe, Jane}, year = {2020}}\n").unwrap();
    let imported = s("ref.import", json!({ "file": bib.as_str() }));
    assert_eq!(imported[0]["status"], "created");
    // A reference's PDF from a local file (no network; tests/e2e in helia-cli fetch).
    let pdf = t.file("contract.pdf");
    std::fs::write(&pdf, b"%PDF-1.4 contract").unwrap();
    let got = s("ref.fetch_pdf", json!({ "id": "contractbook", "from": pdf.as_str() }));
    assert_eq!((got["status"].clone(), got["pdf"].clone()), (json!("fetched"), json!("pdfs/contractbook.pdf")));
    assert_eq!(s("ref.fetch_pdf", json!({ "id": "contractbook" }))["status"], "exists");

    // Widget edits (dry run; full coverage in tests/edits.rs).
    let r = s(
        "edits.apply",
        json!({ "edits": [{"op": "set", "id": "min-0001", "field": "tags", "value": ["x"]}], "dry_run": true }),
    );
    assert_eq!(r["dry_run"], true);

    // Literate tangling (the minimal project has no chunks).
    let tangled = s("tangle.run", json!({ "dry_run": true }));
    let ch = s("chunk.eval", json!({ "id": "min-0001", "line": 1 }));
    assert_eq!((ch["found"].clone(), ch["evaluated"].clone()), (json!(false), json!(false)));
    assert_eq!(tangled["files"], json!([]));
    assert_eq!(tangled["errors"], 0);

    // Actions and reference search (no network: a dry run of the base
    // add-paper action; a search asking no source). Full coverage in
    // tests/actions.rs.
    let actions = s("action.list", json!({}));
    assert!(actions.as_array().unwrap().iter().any(|a| a["name"] == "add-paper" && a["permission"] == "network"));
    let r = s("action.run", json!({ "name": "add-paper", "params": { "id": "arXiv:2301.00001" }, "dry_run": true }));
    assert_eq!((r["ok"].clone(), r["edits"][0]["op"].clone()), (json!(true), json!("ref.add")));
    let found = s("ref.search", json!({ "query": "linear logic", "sources": [] }));
    assert_eq!(found["hits"], json!([]));

    // Clocking (full coverage in tests/tasks.rs).
    assert_eq!(s("clock.status", json!({}))["running"], false);
    let c_in = s("clock.in", json!({ "id": "min-0001", "at": "2026-09-24T11:00+02:00" }));
    assert_eq!(c_in["already"], false);
    let c_out = s("clock.out", json!({ "at": "2026-09-24T11:20+02:00" }));
    assert_eq!(c_out["minutes"], 20);
    assert_eq!(s("clock.report", json!({ "range": "all", "by": "entry" }))["total"], 20);
    assert_eq!(s("clock.cancel", json!({})), json!({ "cancelled": null }));

    // Structure edits, as dry runs (full coverage in tests/structure.rs).
    let x = s("entry.extract", json!({ "id": "min-0001", "heading": "intro", "dry_run": true }));
    assert_eq!((x["applied"].clone(), x["files"].as_array().unwrap().len()), (json!(false), 2));
    let x = s("entry.inline", json!({ "id": "min-0002", "transclusion": "min-0008", "dry_run": true }));
    assert_eq!(x["op"], "inline");
    let x = s("entry.refile", json!({ "id": "min-0001", "heading": "intro", "to": "min-0003", "dry_run": true }));
    assert_eq!(x["op"], "refile");
    assert_eq!(s("todos.archive", json!({ "older_than": "30d", "dry_run": true }))["op"], "archive");

    // Encryption (full coverage in tests/encryption.rs).
    let (key_text, public) = helia_crypt::generate_identity();
    let key = t.root.join(".helia-test-identity.txt");
    std::fs::write(&key, key_text).unwrap();
    let toml = std::fs::read_to_string(t.root.join("helia.toml")).unwrap();
    std::fs::write(
        t.root.join("helia.toml"),
        format!("{toml}\n[encryption]\nrecipients = [\"{public}\"]\nidentity = \"{key}\"\n"),
    )
    .unwrap();
    std::fs::write(t.root.join("entries/min-0200.hel"), "#helia.meta(title: [Secret])\nBody.\n").unwrap();
    let st = s("encryption.status", json!({}));
    assert_eq!(st["identity_ok"], true);
    let ch = s("encryption.encrypt", json!({ "ids": ["min-0200"] }));
    assert_eq!(ch[0]["to"], "entries/min-0200.hel.age");
    let dec = s("encryption.decrypt", json!({ "id": "min-0200" }));
    assert_eq!(dec["text"], "#helia.meta(title: [Secret])\nBody.\n");
    let sv =
        s("encryption.save", json!({ "path": "entries/min-0200.hel.age", "text": "#helia.meta(title: [Secret 2])\n" }));
    assert_eq!(sv["id"], "min-0200");
    assert_eq!(s("encryption.rekey", json!({})).as_array().unwrap().len(), 1);
    assert_eq!(s("encryption.status", json!({}))["entries"][0]["title"], "Secret 2");

    let all: BTreeSet<String> = METHODS.iter().map(|m| m.name.to_string()).collect();
    let missing: Vec<_> = all.difference(&seen).collect();
    assert!(missing.is_empty(), "methods without a contract test: {missing:?}");
}

#[test]
fn notifications_match_their_schema() {
    let t = start("minimal", DaemonOptions::default());
    let mut c = t.client();
    c.subscribe().unwrap();
    // A request-driven rebuild, then a watch-driven one with a diagnostic.
    c.entry_set("min-0005", "status", "done").unwrap();
    let p = t.file("entries/min-0004.hel");
    let src = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{src}\n#undefined-thing-xyz\n")).unwrap();
    let mut methods = BTreeSet::new();
    let mut causes = BTreeSet::new();
    let mut diag_for_0004 = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while !(causes.contains("watch") && diag_for_0004) {
        assert!(std::time::Instant::now() < deadline, "saw {methods:?} {causes:?}");
        let Some(n) = c.next_notification(Some(Duration::from_secs(60))).unwrap() else { continue };
        if let Err(e) = schema::validate_notification(&n.method, &n.params) {
            panic!("{} violates the schema: {e:#?}\n{}", n.method, n.params);
        }
        if let Some(b) = n.build_event() {
            causes.insert(b.cause.clone());
        }
        if let Some(d) = n.diagnostics_event()
            && d.id.as_deref() == Some("min-0004")
        {
            assert!(!d.items.is_empty());
            assert_eq!(d.path.as_deref(), Some("entries/min-0004.hel"));
            diag_for_0004 = true;
        }
        methods.insert(n.method);
    }
    assert!(causes.contains("request"), "{causes:?}");
    // Fixing the file clears the entry's diagnostics.
    std::fs::write(&p, &src).unwrap();
    loop {
        let n = c.next_notification(Some(Duration::from_secs(60))).unwrap().expect("a notification");
        if let Some(d) = n.diagnostics_event()
            && d.id.as_deref() == Some("min-0004")
        {
            assert!(d.items.is_empty(), "{d:?}");
            break;
        }
    }
}

#[test]
fn envelope_errors_batches_and_framings() {
    let t = start("minimal", DaemonOptions { watch: false, ..Default::default() });
    let r = t.raw(r#"{"jsonrpc":"2.0","id":1,"method":"no.such"}"#);
    assert_eq!(r["error"]["code"], codes::METHOD_NOT_FOUND);
    assert_eq!(r["id"], 1);
    let r = t.raw(r#"{"jsonrpc":"2.0","id":"a","method":"entry.get","params":{}}"#);
    assert_eq!(r["error"]["code"], codes::INVALID_PARAMS);
    assert_eq!(r["id"], "a");
    let r = t.raw(r#"{"jsonrpc":"2.0","id":2,"method":"entry.get","params":{"id":"nope-0000"}}"#);
    assert_eq!(r["error"]["code"], codes::NOT_FOUND);
    assert_eq!(r["error"]["data"]["id"], "nope-0000");
    let r = t.raw(r#"{"jsonrpc":"2.0","id":3,"method":"query.run","params":{"program":"?X -: ("}}"#);
    assert_eq!(r["error"]["code"], codes::HELIA_ERROR);
    assert!(r["error"]["data"]["code"].as_str().unwrap().starts_with("E-"));
    assert!(r["error"]["data"]["rendered"].as_str().unwrap().contains("error["));
    let r = t.raw(r#"{"jsonrpc":"2.0","id":4,"method":"entry.create","params":{"kind":"no-such-kind"}}"#);
    assert_eq!(r["error"]["code"], codes::HELIA_ERROR);
    assert_eq!(r["error"]["data"]["code"], "E-UNKNOWN-KIND");
    let r = t.raw("{not json");
    assert_eq!(r["error"]["code"], codes::PARSE_ERROR);
    assert_eq!(r["id"], Value::Null);
    let r = t.raw(r#"{"id":5,"method":"build.status"}"#);
    assert_eq!(r["error"]["code"], codes::INVALID_REQUEST);
    let r = t.raw("[]");
    assert_eq!(r["error"]["code"], codes::INVALID_REQUEST);
    let r = t.raw(r#"{"jsonrpc":"2.0","id":6,"method":"entry.get","params":["min-0001","extra"]}"#);
    assert_eq!(r["error"]["code"], codes::INVALID_PARAMS);

    // A batch with a notification (no answer), a success and an error.
    let r = t.raw(
        r#"[{"jsonrpc":"2.0","method":"build.status"},{"jsonrpc":"2.0","id":7,"method":"kinds.list"},{"jsonrpc":"2.0","id":8,"method":"nope"}]"#,
    );
    let arr = r.as_array().unwrap();
    assert_eq!(arr.len(), 2);
    assert_eq!(arr[0]["id"], 7);
    assert!(arr[0]["result"].is_array());
    assert_eq!(arr[1]["error"]["code"], codes::METHOD_NOT_FOUND);

    // A lone notification gets no answer; the next request still does.
    let mut s = UnixStream::connect(&t.socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    s.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"build.status\"}\n{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"kinds.list\"}\n")
        .unwrap();
    let mut rd = BufReader::new(s.try_clone().unwrap());
    let mut line = String::new();
    rd.read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["id"], 9);

    // Content-Length framing on the same connection; answered in kind.
    let body = br#"{"jsonrpc":"2.0","id":10,"method":"link.resolve","params":{"text":"min-0001"}}"#;
    write!(s, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    s.write_all(body).unwrap();
    let mut head = String::new();
    rd.read_line(&mut head).unwrap();
    assert!(head.starts_with("Content-Length: "), "{head:?}");
    let n: usize = head["Content-Length: ".len()..].trim().parse().unwrap();
    let mut blank = String::new();
    rd.read_line(&mut blank).unwrap();
    assert_eq!(blank, "\r\n");
    let mut buf = vec![0; n];
    rd.read_exact(&mut buf).unwrap();
    let v: Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(v["result"]["exists"], true);

    // The typed client in Content-Length mode, and batches.
    let mut c = t.client().with_framing(helia_daemon::Framing::ContentLength);
    assert!(c.link_resolve("min-0001", None).unwrap().exists);
    let r = c.batch(&[("kinds.list", json!({})), ("entry.get", json!({"id": "nope"}))]).unwrap();
    assert!(r[0].is_ok());
    assert_eq!(r[1].as_ref().unwrap_err().code, codes::NOT_FOUND);
    match c.entry_get("nope") {
        Err(ClientError::Rpc(e)) => assert_eq!(e.code, codes::NOT_FOUND),
        other => panic!("{other:?}"),
    }
}

#[test]
fn socket_lifecycle() {
    let mut t = start("minimal", DaemonOptions { watch: false, build: false, ..Default::default() });
    let meta = std::fs::metadata(&t.socket).unwrap();
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(meta.permissions().mode() & 0o777, 0o600, "socket is private");
    assert_eq!(helia_daemon::probe(&t.socket), helia_daemon::SocketState::Live);
    // A second listener on a live socket is refused.
    let err = t.daemon.listen(&t.socket).err().expect("refused");
    assert_eq!(err.kind(), std::io::ErrorKind::AddrInUse);
    // Closing removes the socket.
    t.listener.take().unwrap().close();
    assert!(!t.socket.exists());
    assert_eq!(helia_daemon::probe(&t.socket), helia_daemon::SocketState::Absent);
    // A stale socket file (nobody listening) is replaced.
    drop(std::os::unix::net::UnixListener::bind(&t.socket).unwrap());
    assert!(t.socket.exists());
    assert_eq!(helia_daemon::probe(&t.socket), helia_daemon::SocketState::Stale);
    let l = t.daemon.listen(&t.socket).expect("stale socket replaced");
    let mut c = t.client();
    assert!(c.kinds_list().unwrap().iter().any(|k| k.name == "note"));
    drop(l);
    assert!(!t.socket.exists());
}
