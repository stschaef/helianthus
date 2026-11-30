//! Richer tasks and clocking over the daemon: `entry.set` and `edits.apply`
//! completing a repeating todo (dates advanced, log appended, formatting
//! kept), the `clock.*` methods against their schemas (lifecycle, the
//! running clock surviving a daemon restart, stale clocks, reports), and
//! the Emacs client's ERT suite for clock commands (`clients/emacs/test/
//! helia-clock-test.el`, fake daemon) when Emacs is installed.

use crate::common;

use std::process::Command;

use common::*;
use helia_build::Project;
use helia_daemon::schema::{validate_params, validate_result};
use helia_daemon::{Daemon, DaemonOptions};
use serde_json::{Value, json};

const REP: &str = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(\n  title: [Weekly review],\n  status: \"pending\", // cycled by editors\n  scheduled: \"2026-09-18\",\n  repeat: \"+1w\",\n)\n\nBody.\n";

struct T {
    root: camino::Utf8PathBuf,
    socket: camino::Utf8PathBuf,
    daemon: Daemon,
    listener: Option<helia_daemon::Listener>,
    _dir: tempfile::TempDir,
}

impl T {
    fn client(&self) -> helia_daemon::Client {
        helia_daemon::Client::connect(&self.socket).expect("connect")
    }
    fn file(&self, rel: &str) -> camino::Utf8PathBuf {
        self.root.join(rel)
    }
}

/// A daemon on a temp copy of `widgets-data` with extra entries.
fn start_with(files: &[(&str, &str)]) -> T {
    helia_testing::pin_time();
    let (dir, root) = helia_testing::temp_fixture("widgets-data");
    for (rel, text) in files {
        std::fs::write(root.join(rel), text).unwrap();
    }
    let f = Project::open_with(&root, project_options()).expect("open project");
    let daemon = Daemon::start(f, DaemonOptions::default()).expect("start daemon");
    let socket = helia_daemon::default_socket(&root);
    let listener = daemon.listen(&socket).expect("listen");
    while !daemon.is_ready() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    T { root, socket, daemon, listener: Some(listener), _dir: dir }
}

fn call(c: &mut helia_daemon::Client, method: &str, params: Value) -> Value {
    validate_params(method, &params).unwrap_or_else(|e| panic!("{method} params: {e:?}"));
    let v = c.call(method, params).unwrap_or_else(|e| panic!("{method}: {e}"));
    validate_result(method, &v).unwrap_or_else(|e| panic!("{method} result: {e:?}\n{v:#}"));
    v
}

#[test]
fn entry_set_and_edits_apply_complete_repeating_todos() {
    let t = start_with(&[("entries/wd-rep1.hel", REP), ("entries/wd-rep2.hel", REP)]);
    let mut c = t.client();
    call(&mut c, "entry.set", json!({"id": "wd-rep1", "field": "status", "value": "done"}));
    let want = REP
        .replace("\"2026-09-18\"", "\"2026-09-25\"")
        .replace("  repeat: \"+1w\",\n", "  repeat: \"+1w\",\n  log: (\"2026-09-24T12:00\",),\n");
    assert_eq!(std::fs::read_to_string(t.file("entries/wd-rep1.hel")).unwrap(), want);
    let e = c.entry_get("wd-rep1").unwrap();
    assert_eq!(e.meta["status"], "pending", "the daemon's view is rebuilt");
    let v = call(
        &mut c,
        "edits.apply",
        json!({"edits": [{"op": "set", "id": "wd-rep2", "field": "status", "value": "done", "expected": "pending"}]}),
    );
    assert_eq!(v["applied"], 1);
    assert_eq!(std::fs::read_to_string(t.file("entries/wd-rep2.hel")).unwrap(), want);
    let rows = c.call("query.run", json!({"program": "?X -: scheduled ?X 2026-09-25\norder by ?X"})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2, "{rows}");
}

/// `entries.list` with `fields`: a todo's status and due as its `todo` fact
/// has them (the kind's default status; no due date is ""), any other field
/// from its metadata; a field the entry lacks is absent.
#[test]
fn entries_list_gives_the_fields_asked_for() {
    let todo = |meta: &str| format!("#import \"@base/todo\": todo\n#show: todo\n#helia.meta({meta})\n");
    let t = start_with(&[
        ("entries/wd-t1.hel", &todo("title: [A], status: \"in-progress\", due: \"2026-12-01\", priority: \"high\"")),
        ("entries/wd-t2.hel", &todo("title: [B]")),
        ("entries/wd-n1.hel", "#helia.meta(title: [N], priority: \"low\")\n"),
    ]);
    let mut c = t.client();
    let list =
        call(&mut c, "entries.list", json!({ "fields": ["status", "due", "priority"], "filter": { "text": "wd-" } }));
    let of = |id: &str| list.as_array().unwrap().iter().find(|e| e["id"] == id).unwrap()["fields"].clone();
    assert_eq!(of("wd-t1"), json!({ "status": "in-progress", "due": "2026-12-01", "priority": "high" }));
    assert_eq!(of("wd-t2"), json!({ "status": "pending", "due": "" }));
    assert_eq!(of("wd-n1"), json!({ "priority": "low" }));
    // Without `fields`, none.
    let list = call(&mut c, "entries.list", json!({}));
    assert!(list.as_array().unwrap().iter().all(|e| e.get("fields").is_none()));
}

#[test]
fn clock_methods_lifecycle_restart_and_reports() {
    let t = start_with(&[]);
    let mut c = t.client();
    let s = call(&mut c, "clock.status", json!({}));
    assert_eq!(s, json!({"running": false, "stale": false}));
    let e = c.call("clock.out", json!({})).unwrap_err();
    assert!(e.to_string().contains("no clock is running"), "{e}");
    let v = call(&mut c, "clock.in", json!({"id": "wd-0020", "at": "2026-09-24T09:00+02:00"}));
    assert_eq!((v["id"].as_str(), v["already"].as_bool()), (Some("wd-0020"), Some(false)));
    let s = call(&mut c, "clock.status", json!({}));
    assert_eq!((s["running"].as_bool(), s["id"].as_str()), (Some(true), Some("wd-0020")));
    // Restart the daemon: the running clock is still there.
    let root = t.root.clone();
    drop(c);
    drop(t.listener);
    t.daemon.stop_watching();
    let f = Project::open_with(&root, project_options()).unwrap();
    let d2 = Daemon::start(f, DaemonOptions::default()).unwrap();
    let sock2 = root.join(".helia/d2.sock");
    let _l2 = d2.listen(&sock2).unwrap();
    while !d2.is_ready() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut c = helia_daemon::Client::connect(&sock2).unwrap();
    assert_eq!(call(&mut c, "clock.status", json!({}))["id"], "wd-0020");
    let v = call(&mut c, "clock.in", json!({"id": "wd-0021", "at": "2026-09-24T10:00+02:00"}));
    assert_eq!(v["closed"]["minutes"], 60);
    let v = call(&mut c, "clock.out", json!({"at": "2026-09-24T10:30+02:00"}));
    assert_eq!((v["id"].as_str(), v["minutes"].as_i64()), (Some("wd-0021"), Some(30)));
    let src = std::fs::read_to_string(root.join("entries/wd-0020.hel")).unwrap();
    assert!(src.contains("clock: ((\"2026-09-24T09:00+02:00\", \"2026-09-24T10:00+02:00\"),)"), "{src}");
    let rows = c.call("query.run", json!({"program": "?X, ?M -: clock ?X ?S ?E ?M\norder by ?X"})).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 2, "facts rebuilt: {rows}");
    let r = call(&mut c, "clock.report", json!({"from": "2026-09-24", "to": "2026-09-24", "by": "entry"}));
    assert_eq!(r["total"], 90);
    assert_eq!(r["rows"][0]["key"], "wd-0020");
    let r = call(&mut c, "clock.report", json!({"range": "all", "by": "day"}));
    assert_eq!(r["rows"], json!([{"key": "2026-09-24", "minutes": 90}]));
    assert!(c.call("clock.report", json!({"by": "week"})).is_err(), "bad grouping");
    // A stale clock: refused clock-in, then cancelled.
    call(&mut c, "clock.in", json!({"id": "wd-0020", "at": "2026-09-22T08:00+02:00"}));
    let s = call(&mut c, "clock.status", json!({}));
    assert_eq!(s["stale"], true);
    assert!(c.call("clock.in", json!({"id": "wd-0021"})).unwrap_err().to_string().contains("stale"));
    let v = call(&mut c, "clock.cancel", json!({}));
    assert_eq!(v["cancelled"]["id"], "wd-0020");
    assert_eq!(call(&mut c, "clock.cancel", json!({})), json!({"cancelled": null}));
    d2.stop_watching();
}

#[test]
fn emacs_clock_commands_with_a_fake_daemon() {
    if !Command::new("emacs").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipping: emacs not installed");
        return;
    }
    let emacs = helia_testing::workspace_root().join("clients/emacs");
    let out = Command::new("emacs")
        .args(["-Q", "--batch", "-L", emacs.as_str(), "-l"])
        .arg(emacs.join("test/helia-clock-test.el"))
        .args(["-f", "ert-run-tests-batch-and-exit"])
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    assert!(text.contains("0 unexpected"), "{text}");
}
