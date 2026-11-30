//! Actions (crates/helia-build/src/actions.rs) on `fixtures/actions`:
//! discovery and facts, evaluation of every op to edits, parameter
//! coercion, dry-run previews, permission gating, templated creation,
//! composition (`seq`, nested actions, `bind`/`$name`), `ref.add` against
//! the mock server, and outbox action invocations applied later by `helia
//! apply` against a project that changed in between.

use camino::Utf8PathBuf;
use helia_build::actions::{Gate, Refused, RunOptions};
use helia_build::{ApplyOptions, FieldValue, Project, ProjectOptions};
use helia_core::EntryId;
use helia_external::mock::{MockServer, Route};
use serde_json::{Map, Value, json};

fn project() -> (tempfile::TempDir, Utf8PathBuf, Project) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("actions");
    let f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    (t, root, f)
}

fn params(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn read(root: &Utf8PathBuf, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

const EDIT: Gate = Gate { allow_edit: true, allow_network: true };
const READ_ONLY: Gate = Gate { allow_edit: false, allow_network: false };

fn run(f: &mut Project, name: &str, p: Value, dry: bool) -> helia_build::actions::ActionReport {
    f.run_action(name, &params(p), EDIT, &RunOptions { dry_run: dry, ..Default::default() })
        .expect("not refused")
        .unwrap_or_else(|d| panic!("{name}: {}", d.message))
}

#[test]
fn discovery_and_facts() {
    let (_t, _r, mut f) = project();
    let names: Vec<String> = f.actions().into_iter().map(|a| a.name).collect();
    for n in ["add-paper", "add-todo", "bump", "log", "new-meeting", "plan", "sneaky", "broken", "weird"] {
        assert!(names.contains(&n.to_string()), "{n} missing from {names:?}");
    }
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
    let bump = f.action_info("bump").unwrap();
    assert_eq!((bump.entry.as_str(), bump.permission.as_str()), ("ac-0004", "edit"));
    assert_eq!(bump.params[0].ty, "entry");
    assert_eq!(bump.params[1].default, json!(1));
    assert!(bump.params[1].optional, "a default makes a parameter optional");
    let paper = f.action_info("add-paper").unwrap();
    assert_eq!((paper.entry.as_str(), paper.permission.as_str()), ("@base/actions", "network"));
    // Facts: action(entry, name).
    let rows = f.query("?N -: action \"ac-0004\" ?N").unwrap();
    assert_eq!(rows.rows.len(), 8);
    assert_eq!(f.query("?E -: action ?E \"add-paper\"").unwrap().rows.len(), 1);
}

#[test]
fn a_project_action_shadows_the_base_one() {
    let (_t, root, _) = project();
    std::fs::write(
        root.join("entries/ac-0009.hel"),
        "#let add-paper = helia.action(name: \"add-paper\", params: (id: \"string\"), permission: \"create\", run: p => (op: \"create\", kind: \"note\", title: p.id))\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    let a = f.action_info("add-paper").unwrap();
    assert_eq!((a.entry.as_str(), a.permission.as_str()), ("ac-0009", "create"));
    assert_eq!(f.actions().iter().filter(|a| a.name == "add-paper").count(), 1);
}

#[test]
fn each_op_evaluates_to_edits() {
    let (_t, _r, mut f) = project();
    let (_, e) = f.eval_action("add-todo", &params(json!({"title": "Buy milk", "due": "2026-10-02"}))).unwrap();
    assert_eq!(
        e,
        vec![
            json!({"op": "create", "kind": "todo", "title": "Buy milk", "fields": {"due": "2026-10-02", "priority": "medium"}})
        ]
    );
    // `none` fields are dropped.
    let (_, e) = f.eval_action("add-todo", &params(json!({"title": "T"}))).unwrap();
    assert_eq!(e[0]["fields"], json!({"priority": "medium"}));
    let (_, e) = f.eval_action("bump", &params(json!({"id": "ac-0001", "by": "5"}))).unwrap();
    assert_eq!(e, vec![json!({"op": "set", "id": "ac-0001", "field": "count", "value": 6, "expected": 1})]);
    let (_, e) = f.eval_action("log", &params(json!({"id": "ac-0001", "text": "hi"}))).unwrap();
    assert_eq!(e, vec![json!({"op": "append", "id": "ac-0001", "text": "- hi"})]);
    let (_, e) = f.eval_action("new-meeting", &params(json!({"title": "Sync", "topic": "LL"}))).unwrap();
    assert_eq!(e[0]["vars"], json!({"TOPIC": "LL"}));
    assert_eq!(e[0]["bind"], "m");
    let (_, e) = f.eval_action("add-paper", &params(json!({"id": "doi:10.1/x", "reading": "to-read"}))).unwrap();
    assert_eq!(
        e,
        vec![
            json!({"op": "ref.add", "id": "doi:10.1/x", "bind": "paper"}),
            json!({"op": "set", "id": "$paper", "field": "reading", "value": "to-read"}),
        ]
    );
    // Composition: seq + a nested action, flattened.
    let (_, e) = f.eval_action("plan", &params(json!({"title": "Write", "tags": "a, b"}))).unwrap();
    assert_eq!(e.len(), 2);
    assert_eq!(e[0]["op"], "create");
    assert_eq!(e[0]["fields"]["priority"], "high");
    assert_eq!(e[1], json!({"op": "set", "id": "ac-0001", "field": "tags", "value": ["a", "b"]}));
}

#[test]
fn parameter_errors() {
    let (_t, _r, mut f) = project();
    let err = |f: &mut Project, n: &str, p: Value| f.eval_action(n, &params(p)).unwrap_err().message;
    assert!(err(&mut f, "nope", json!({})).contains("unknown action `nope`"));
    assert!(err(&mut f, "add-todo", json!({})).contains("missing parameter `title`"));
    assert!(err(&mut f, "add-todo", json!({"title": "x", "color": "red"})).contains("unknown parameter `color`"));
    assert!(err(&mut f, "add-todo", json!({"title": "x", "due": "tomorrow"})).contains("not a date"));
    assert!(err(&mut f, "bump", json!({"id": "ac-0001", "by": "lots"})).contains("not an integer"));
    assert!(err(&mut f, "bump", json!({"id": "zz-9999"})).contains("no entry `zz-9999`"));
    assert!(err(&mut f, "broken", json!({})).contains("boom"));
    assert!(err(&mut f, "weird", json!({})).contains("unknown edit op \"delete\""));
}

#[test]
fn dry_runs_preview_and_write_nothing() {
    let (_t, root, mut f) = project();
    let before = read(&root, "ac-0001");
    let r = run(&mut f, "new-meeting", json!({"title": "Sync", "topic": "LL"}), true);
    assert!(r.report.ok && r.report.dry_run);
    assert_eq!(r.report.applied, 2);
    assert!(r.report.results.iter().all(|x| x.status == "ok"));
    assert!(r.render().contains("create meeting \"Sync\" bind $m"), "{}", r.render());
    assert_eq!(read(&root, "ac-0001"), before);
    assert!(!root.join("entries/ac-0005.hel").exists());
    // Conflicts show in previews too.
    let r = run(&mut f, "add-todo", json!({"title": "Existing todo"}), true);
    assert!(!r.report.ok);
    assert_eq!(r.report.results[0].status, "conflict");
}

#[test]
fn applying_set_create_append_and_templates() {
    let (_t, root, mut f) = project();
    let r = run(&mut f, "bump", json!({"id": "ac-0001", "by": 2}), false);
    assert!(r.report.ok, "{}", r.render());
    assert!(read(&root, "ac-0001").contains("count: 3"));
    // Evaluated against the current project: bumping again reads 3.
    run(&mut f, "bump", json!({"id": "ac-0001"}), false);
    assert!(read(&root, "ac-0001").contains("count: 4"));

    let r = run(&mut f, "add-todo", json!({"title": "Buy milk", "due": "2026-10-02"}), false);
    let id = r.report.results[0].id.clone().unwrap();
    let src = read(&root, &id);
    assert!(
        src.contains("title: [Buy milk]")
            && src.contains("due: \"2026-10-02\"")
            && src.contains("priority: \"medium\""),
        "{src}"
    );

    run(&mut f, "log", json!({"id": "ac-0001", "text": "first"}), false);
    run(&mut f, "log", json!({"id": "ac-0001", "text": "second"}), false);
    let src = read(&root, "ac-0001");
    assert!(src.ends_with("Things that happened:\n\n- first\n\n- second\n"), "{src:?}");

    // Templated create from the kind's skeleton, body, `$m` in later text.
    let r = run(&mut f, "new-meeting", json!({"title": "Sync", "topic": "Proof *nets*"}), false);
    assert!(r.report.ok, "{}", r.render());
    let mid = r.report.results[0].id.clone().unwrap();
    let src = read(&root, &mid);
    assert!(src.contains("#show: meeting"), "{src}");
    assert!(
        src.contains("topic: \"Proof \\*nets\\*\"") || src.contains("Proof \\*nets\\*"),
        "vars are markup-escaped: {src}"
    );
    assert!(src.contains("Agenda for Proof \\*nets\\* on 2026-09-24."), "{src}");
    assert!(src.trim_end().ends_with("Notes: none yet."), "{src}");
    assert!(read(&root, "ac-0001").contains(&format!("#helia.link(\"{mid}\")")));
    // The project sees the new entries.
    assert_eq!(f.get(&EntryId::new(&mid), Some("title")).unwrap(), json!("Sync"));
}

#[test]
fn permissions_are_enforced() {
    let (_t, root, mut f) = project();
    // Declared permission must cover the produced ops.
    let r = run(&mut f, "sneaky", json!({}), false);
    assert!(!r.report.ok);
    assert!(r.report.results[0].message.as_deref().unwrap().contains("needs permission edit"));
    assert!(read(&root, "ac-0001").contains("count: 1"));
    // A read-only caller (HTTP without --allow-edit) may preview, not write.
    let o = RunOptions::default();
    match f.run_action("bump", &params(json!({"id": "ac-0001"})), READ_ONLY, &o) {
        Err(Refused(m)) => assert!(m.contains("--allow-edit"), "{m}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    let dry = RunOptions { dry_run: true, ..Default::default() };
    assert!(f.run_action("bump", &params(json!({"id": "ac-0001"})), READ_ONLY, &dry).unwrap().unwrap().report.ok);
    // Network actions need [actions] allow-network.
    match f.run_action("add-paper", &params(json!({"id": "arXiv:2301.00001"})), EDIT, &o) {
        Err(Refused(m)) => assert!(m.contains("allow-network"), "{m}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    // ... also when invoked from an edits file.
    let r = f.apply_edits(
        &[json!({"op": "action", "name": "add-paper", "params": {"id": "arXiv:2301.00001"}})],
        ApplyOptions::default(),
    );
    assert!(!r.ok && r.results[0].message.as_deref().unwrap().contains("allow-network"), "{r:?}");
    let r = f.apply_edits(&[json!({"op": "ref.add", "id": "arXiv:2301.00001"})], ApplyOptions::default());
    assert!(!r.ok && r.results[0].message.as_deref().unwrap().contains("allow-network"), "{r:?}");
}

fn arxiv_mock() -> MockServer {
    let m = MockServer::start();
    let http = helia_testing::workspace_root().join("fixtures/external/http");
    m.route(
        "/arxiv/api/query?id_list=2301.00001",
        Route::ok("application/atom+xml", std::fs::read(http.join("arxiv-2301.00001.xml")).unwrap()),
    );
    m.route("/arxiv/pdf/2301.00001", Route::ok("application/pdf", std::fs::read(http.join("tiny.pdf")).unwrap()));
    m
}

#[test]
fn add_paper_runs_ref_add_then_sets_fields() {
    let (_t, root, _) = project();
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[actions]\nallow-network = true\n")).unwrap();
    let mut f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    let m = arxiv_mock();
    let o = RunOptions { endpoints: Some(helia_external::refs::Endpoints::all_at(m.url())), ..Default::default() };
    let p = params(json!({"id": "arXiv:2301.00001", "reading": "to-read", "tags": "logic, monads"}));
    // Preview first: no network.
    let dry = RunOptions { dry_run: true, ..o.clone() };
    let r = f.run_action("add-paper", &p, EDIT, &dry).unwrap().unwrap();
    assert!(r.report.ok && r.edits.len() == 3);
    assert_eq!(m.connections(), 0, "dry runs never touch the network");
    let r = f.run_action("add-paper", &p, EDIT, &o).unwrap().unwrap();
    assert!(r.report.ok, "{}", r.render());
    assert_eq!(r.report.results[0].id.as_deref(), Some("lovelace2023graded"));
    assert_eq!(r.report.results[1].id.as_deref(), Some("lovelace2023graded"));
    let src =
        std::fs::read_to_string(root.join("entries/references/lovelace2023graded/lovelace2023graded.hel")).unwrap();
    assert!(src.contains("reading: \"to-read\""), "{src}");
    assert!(src.contains("tags: (\"logic\", \"monads\")"), "{src}");
    assert!(src.contains("pdf: helia.asset(\"pdfs/lovelace2023graded.pdf\")"), "{src}");
    // Again: ref.add finds it (unchanged) and `$paper` still resolves.
    let p2 = params(json!({"id": "arXiv:2301.00001", "reading": "read"}));
    let r = f.run_action("add-paper", &p2, EDIT, &o).unwrap().unwrap();
    assert!(r.report.ok, "{}", r.render());
    assert_eq!(r.report.results[0].status, "unchanged");
    assert!(
        std::fs::read_to_string(root.join("entries/references/lovelace2023graded/lovelace2023graded.hel"))
            .unwrap()
            .contains("reading: \"read\"")
    );
    // A failing ref.add stops the batch.
    let r = f
        .run_action("add-paper", &params(json!({"id": "arXiv:2999.99999", "reading": "read"})), EDIT, &o)
        .unwrap()
        .unwrap();
    assert!(!r.report.ok);
    assert_eq!(r.report.results[0].status, "error");
    assert_eq!(r.report.results[1].status, "ok", "skipped");
}

#[test]
fn outbox_invocations_are_evaluated_when_applied() {
    let (_t, root, mut f) = project();
    // What the widget runtime downloads: invocations, not evaluated edits.
    let doc = json!({"helia-edits": 1, "site": "https://example.net/", "edits": [
        {"op": "action", "name": "bump", "params": {"id": "ac-0001", "by": 10}, "page": "ac-0001", "widget": "counter"},
        {"op": "action", "name": "add-todo", "params": {"title": "From the outbox"}},
        {"op": "set", "id": "ac-0002", "field": "status", "value": "done", "expected": "pending"}
    ]});
    // Meanwhile the project changed: the count is now 5.
    f.set(&EntryId::new("ac-0001"), "count", FieldValue::Expr("5".into())).unwrap();
    let dry = f.apply_edits_json(&doc, ApplyOptions { dry_run: true, force: false }).unwrap();
    assert!(dry.ok && dry.applied == 3, "{dry:?}");
    assert!(read(&root, "ac-0001").contains("count: 5"));
    let r = f.apply_edits_json(&doc, ApplyOptions::default()).unwrap();
    assert!(r.ok, "{}", r.render());
    assert!(read(&root, "ac-0001").contains("count: 15"), "evaluated against the current count");
    assert_eq!(r.results.len(), 3);
    assert!(read(&root, "ac-0002").contains("status: \"done\""));
    let created = r.results[1].id.clone().unwrap();
    assert!(read(&root, &created).contains("From the outbox"));
    // Applying the same file again: the todo exists (conflict), nothing written.
    let again = f.apply_edits_json(&doc, ApplyOptions::default()).unwrap();
    assert!(!again.ok);
    assert!(again.results.iter().any(|x| x.status == "conflict"));
    assert!(read(&root, "ac-0001").contains("count: 15"));
    // An invocation of an action that no longer exists is an error result.
    let r = f.apply_edits(&[json!({"op": "action", "name": "gone", "params": {}})], ApplyOptions::default());
    assert!(!r.ok && r.results[0].message.as_deref().unwrap().contains("unknown action `gone`"));
    // Plain batches keep the old behaviour.
    let r =
        f.apply_edits(&[json!({"op": "set", "id": "ac-0001", "field": "count", "value": 15})], ApplyOptions::default());
    assert!(r.ok && r.unchanged == 1);
}

#[test]
fn bind_references_and_their_errors() {
    let (_t, root, mut f) = project();
    let r = f.apply_edits(
        &[
            json!({"op": "create", "kind": "todo", "title": "Bound", "bind": "t"}),
            json!({"op": "set", "id": "$t", "field": "priority", "value": "low"}),
            json!({"op": "append", "id": "$t", "text": "See also #helia.link(\"$t\")."}),
        ],
        ApplyOptions::default(),
    );
    assert!(r.ok, "{}", r.render());
    let id = r.results[0].id.clone().unwrap();
    let src = read(&root, &id);
    assert!(src.contains("priority: \"low\""), "{src}");
    assert!(src.contains(&format!("See also #helia.link(\"{id}\").")), "{src}");
    let r = f.apply_edits(&[json!({"op": "set", "id": "$nope", "field": "x", "value": 1})], ApplyOptions::default());
    assert!(!r.ok && r.results[0].message.as_deref().unwrap().contains("does not name an earlier edit"));
    let r = f.apply_edits(&[json!({"op": "append", "id": "zz-0001", "text": "x"})], ApplyOptions::default());
    assert!(!r.ok && r.results[0].message.as_deref().unwrap().contains("no project entry"));
    // Validation is all-or-nothing: a bad second edit blocks the first.
    let before = read(&root, "ac-0001");
    let r = f.apply_edits(
        &[json!({"op": "append", "id": "ac-0001", "text": "x"}), json!({"op": "create", "kind": "nokind"})],
        ApplyOptions::default(),
    );
    assert!(!r.ok);
    assert_eq!(read(&root, "ac-0001"), before);
}

#[test]
fn malformed_declarations_are_diagnostics() {
    let (_t, root, _) = project();
    let cases = [
        ("helia.action(run: p => none)", "needs `name:`"),
        ("helia.action(name: \"a b\", run: p => none)", "invalid action name"),
        ("helia.action(name: \"a\")", "needs `run:`"),
        ("helia.action(name: \"a\", permission: \"root\", run: p => none)", "`permission:`"),
        ("helia.action(name: \"a\", params: (x: \"blob\"), run: p => none)", "unknown type"),
        ("helia.action(name: \"a\", params: (x: 3), run: p => none)", "expected a type name"),
        ("helia.setting(\"password\")", "unknown setting"),
    ];
    for (i, (src, _)) in cases.iter().enumerate() {
        std::fs::write(root.join(format!("entries/ac-01{i:02}.hel")), format!("#let x = {src}\n")).unwrap();
    }
    std::fs::write(root.join("entries/ac-0200.hel"), "#helia.setting(\"contact-email\")\n").unwrap();
    let mut f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    for (i, (src, want)) in cases.iter().enumerate() {
        let d = f.diagnostics(Some(&EntryId::new(format!("ac-01{i:02}"))));
        assert!(d.iter().any(|d| d.diagnostic.message.contains(want)), "{src}: {d:?}");
    }
    assert!(f.diagnostics(Some(&EntryId::new("ac-0200"))).iter().all(|d| !d.diagnostic.is_error()));
    // Malformed declarations are not actions.
    assert_eq!(f.actions().iter().filter(|a| a.name == "a").count(), 0);
}
