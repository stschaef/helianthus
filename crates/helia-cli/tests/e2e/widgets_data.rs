//! Widget persistent data on `fixtures/widgets-data`: `helia apply` (edits
//! from the outbox), `calendar.ics` (build and `helia calendar export`),
//! large-props sidecars, and which pages load widget scripts.

use std::process::Command;

use serde_json::{Value, json};

use crate::*;

fn fixture() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::temp_fixture("widgets-data")
}

fn src(root: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

fn write_edits(root: &Utf8Path, name: &str, v: &Value) -> String {
    let p = root.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).unwrap();
    p.to_string()
}

fn apply(root: &Utf8Path, args: &[&str]) -> std::process::Output {
    let mut a = vec!["--no-daemon", "apply"];
    a.extend_from_slice(args);
    helia(root, &a)
}

#[test]
fn apply_sets_and_creates_preserving_formatting() {
    let (_t, root) = fixture();
    let before_20 = src(&root, "wd-0020");
    let before_10 = src(&root, "wd-0010");
    let ids_before = entry_ids(&root);
    // The document the outbox panel downloads.
    let file = write_edits(
        &root,
        "helia-edits.json",
        &json!({
            "helia-edits": 1,
            "site": "https://example.net/project/",
            "edits": [
                {"op": "set", "id": "wd-0020", "field": "status", "value": "done", "expected": "pending",
                 "page": "wd-0003", "widget": "base-agenda"},
                {"op": "set", "id": "wd-0010", "field": "rating", "value": 4, "expected": 5},
                {"op": "set", "id": "wd-0010", "field": "tags", "value": ["automata", "classic", "logic"],
                 "expected": ["automata", "classic"]},
                {"op": "set", "id": "wd-0012", "field": "reading", "value": "reading", "expected": "to-read"},
                {"op": "set", "id": "wd-0013", "field": "notes", "value": "Read with \"care\"; see §2.", "expected": null},
                {"op": "set", "id": "wd-0021", "field": "status", "value": "in-progress", "expected": "in-progress"},
                {"op": "create", "kind": "todo", "title": "Buy *milk*",
                 "fields": {"status": "pending", "due": "2026-10-01", "priority": "low"}}
            ]
        }),
    );
    let o = apply(&root, &[&file]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.contains("applied 6 edits, 1 unchanged, 0 conflicts, 0 errors"), "{out}");

    // Only the target fields changed.
    let after_20 = src(&root, "wd-0020");
    assert_eq!(after_20, before_20.replace("status: \"pending\"", "status: \"done\""));
    let after_10 = src(&root, "wd-0010");
    assert_eq!(
        after_10,
        before_10
            .replace("  rating: 5,", "  rating: 4,")
            .replace("tags: (\"automata\", \"classic\")", "tags: (\"automata\", \"classic\", \"logic\")")
    );
    assert!(src(&root, "wd-0012").contains("reading: \"reading\","));
    assert!(src(&root, "wd-0013").contains("notes: \"Read with \\\"care\\\"; see §2.\""), "{}", src(&root, "wd-0013"));

    // The created todo.
    let ids_after = entry_ids(&root);
    assert_eq!(ids_after.len(), ids_before.len() + 1);
    let new_id = ids_after.iter().find(|i| !ids_before.contains(i)).unwrap();
    let s = src(&root, new_id);
    assert!(s.contains("#show: todo") && s.contains("title: [Buy \\*milk\\*]"), "{s}");
    assert!(s.contains("due: \"2026-10-01\"") && s.contains("priority: \"low\""), "{s}");

    let o = helia(&root, &["--no-daemon", "get", "wd-0020", "status"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "done");
    let o = helia(&root, &["--no-daemon", "check"]);
    code(&o, 0);

    // Applying the same file again: every set is now a conflict (the
    // fields no longer have their `expected` values) and the create
    // duplicates a title; nothing is written.
    let snapshot = sources(&root);
    let o = apply(&root, &[&file]);
    code(&o, 1);
    let err = stderr(&o);
    assert!(err.contains("already exists"), "{err}");
    assert!(err.contains("(nothing written)"), "{err}");
    assert_eq!(sources(&root), snapshot);
}

#[test]
fn apply_refuses_conflicts_unless_forced() {
    let (_t, root) = fixture();
    let before = sources(&root);
    // The page was built when wd-0020 was in progress; the project says pending.
    let file = write_edits(
        &root,
        "e.json",
        &json!([
            {"op": "set", "id": "wd-0024", "field": "priority", "value": "high", "expected": "low"},
            {"op": "set", "id": "wd-0020", "field": "status", "value": "done", "expected": "in-progress"}
        ]),
    );
    let o = apply(&root, &[&file, "--json"]);
    code(&o, 1);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["ok"], false);
    assert_eq!(v["conflicts"], 1);
    assert_eq!(v["applied"], 0);
    assert_eq!(v["results"][0]["status"], "ok");
    assert_eq!(v["results"][1]["status"], "conflict");
    assert_eq!(v["results"][1]["expected"], "in-progress");
    assert_eq!(v["results"][1]["actual"], "pending");
    assert!(v["results"][1]["message"].as_str().unwrap().contains("changed since the page was built"));
    assert_eq!(sources(&root), before, "all-or-nothing: the valid edit was not applied either");

    let o = apply(&root, &[&file]);
    code(&o, 1);
    assert!(stderr(&o).contains("use --force"), "{}", stderr(&o));

    // Dry run with --force: reports, writes nothing.
    let o = apply(&root, &[&file, "--force", "--dry-run"]);
    code(&o, 0);
    assert!(stdout(&o).contains("would apply 2 edits"), "{}", stdout(&o));
    assert_eq!(sources(&root), before);

    let o = apply(&root, &[&file, "--force"]);
    code(&o, 0);
    assert!(src(&root, "wd-0020").contains("status: \"done\""));
    assert!(src(&root, "wd-0024").contains("priority: \"high\""));
}

#[test]
fn apply_rejects_bad_edits_with_clear_errors() {
    let (_t, root) = fixture();
    let before = sources(&root);
    let file = write_edits(
        &root,
        "bad.json",
        &json!({"edits": [
            {"op": "delete", "id": "wd-0020"},
            {"op": "set", "id": "wd-9999", "field": "status", "value": "done"},
            {"op": "set", "id": "wd-0020", "field": "status", "value": "finished"},
            {"op": "set", "id": "wd-0020", "field": "due", "value": "next week"},
            {"op": "set", "id": "wd-0010", "field": "rating", "value": "five"},
            {"op": "set", "id": "wd-0020", "field": "bad field", "value": 1},
            {"op": "create", "kind": "nonsense", "title": "x"},
            {"op": "create", "kind": "todo", "title": "ok", "fields": {"priority": "urgent"}},
            {"op": "set", "id": "@base/todo", "field": "title", "value": "x"},
            {"op": "set", "id": "wd-0021", "field": "priority", "value": "high"}
        ]}),
    );
    let o = apply(&root, &[&file]);
    code(&o, 1);
    let err = stderr(&o);
    for needle in [
        "edit 1: error: delete: unknown op \"delete\"",
        "edit 2: error: set wd-9999 status: no project entry `wd-9999`",
        "\"finished\" is not one of pending, in-progress, done, cancelled",
        "\"next week\" is not a date",
        "field `rating`: expected a number",
        "invalid field name \"bad field\"",
        "unknown kind `nonsense`",
        "field `priority`: \"urgent\" is not one of low, medium, high",
        "`@base/todo` is a base library entry",
        "edit 10: set wd-0021 priority (ok)",
        "9 errors (nothing written)",
    ] {
        assert!(err.contains(needle), "missing {needle:?} in:\n{err}");
    }
    assert_eq!(sources(&root), before);

    // Not JSON / not an edit list: usage errors (exit 2).
    std::fs::write(root.join("junk.json"), "{not json").unwrap();
    let o = apply(&root, &["junk.json"]);
    code(&o, 2);
    assert!(stderr(&o).contains("not JSON"), "{}", stderr(&o));
    std::fs::write(root.join("str.json"), "\"hello\"").unwrap();
    let o = apply(&root, &["str.json"]);
    code(&o, 2);
    assert!(stderr(&o).contains("expected an array of edits"), "{}", stderr(&o));
    let o = apply(&root, &["missing.json"]);
    code(&o, 2);
}

fn build(root: &Utf8Path) {
    let o = helia(root, &["--no-daemon", "build"]);
    code(&o, 0);
}

fn calendar_path(root: &Utf8Path) -> Utf8PathBuf {
    root.join("output/public/calendar.ics")
}

#[test]
fn calendar_ics_snapshot_and_rfc5545_shape() {
    let (_t, root) = fixture();
    build(&root);
    let ics = std::fs::read_to_string(calendar_path(&root)).expect("calendar.ics written");

    // RFC 5545: CRLF line endings, lines folded at 75 octets.
    assert!(ics.ends_with("END:VCALENDAR\r\n"));
    assert!(!ics.replace("\r\n", "").contains('\n'), "bare LF");
    for line in ics.split("\r\n") {
        assert!(line.len() <= 75, "{} octets: {line:?}", line.len());
    }
    let unfolded = ics.replace("\r\n ", "");
    // Escaping of TEXT values.
    assert!(unfolded.contains("SUMMARY:Call Ana\\; bring notes\\, slides and the draft\r\n"), "{unfolded}");
    assert!(unfolded.contains("DUE:20260924T143000\r\n"));
    assert!(unfolded.contains("with ünïcödé too\r\n"));
    // Status and priority mapping, stable UIDs, entry URLs.
    assert!(unfolded.contains(
        "UID:wd-0020@example.net\r\nDTSTAMP:20260924T120000Z\r\nSUMMARY:Write the minimality proof\r\nDUE;VALUE=DATE:20260920\r\nSTATUS:NEEDS-ACTION\r\nPRIORITY:1\r\nCATEGORIES:math\r\nURL:https://example.net/project/wd-0020.html\r\n"
    ), "{unfolded}");
    assert!(unfolded.contains("UID:wd-0021@example.net") && unfolded.contains("STATUS:IN-PROCESS\r\nPRIORITY:5"));
    // Not exported: done/cancelled (include-done = false), no due date,
    // private entries, journal entries (not selected by the query).
    for absent in ["wd-0022", "wd-0023", "wd-0024", "wd-0027", "wd-0031"] {
        assert!(!unfolded.contains(&format!("UID:{absent}@")), "{absent} exported");
    }
    // The daily entry, selected by `[calendar] query`, as an all-day event.
    assert!(unfolded.contains("BEGIN:VEVENT\r\nUID:wd-0030@example.net\r\nDTSTAMP:20260924T120000Z\r\nSUMMARY:2026-09-24\r\nDTSTART;VALUE=DATE:20260924\r\n"), "{unfolded}");
    assert!(unfolded.contains("X-WR-CALNAME:Widget fixture\r\n"));

    // Snapshot (HELIA_BLESS=1 regenerates).
    let snap = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/widgets-data/expected/calendar.ics");
    if std::env::var_os("HELIA_BLESS").is_some() {
        std::fs::create_dir_all(snap.parent().unwrap()).unwrap();
        std::fs::write(&snap, &ics).unwrap();
    }
    let want = std::fs::read_to_string(&snap).expect("snapshot (run with HELIA_BLESS=1)");
    assert_eq!(ics, want, "calendar.ics differs from {snap}");

    // Deterministic: a clean rebuild writes identical bytes, and `helia
    // calendar export` prints the same file.
    std::fs::remove_dir_all(root.join("output")).unwrap();
    build(&root);
    assert_eq!(std::fs::read_to_string(calendar_path(&root)).unwrap(), ics);
    let o = helia(&root, &["--no-daemon", "calendar", "export"]);
    code(&o, 0);
    assert_eq!(stdout(&o), ics);

    // --include-done adds the done and cancelled todos; --query replaces
    // the configured query.
    let o =
        helia(&root, &["--no-daemon", "calendar", "export", "--include-done", "--query", "?X -: kind ?X \"journal\""]);
    code(&o, 0);
    let all = stdout(&o).replace("\r\n ", "");
    assert!(all.contains("UID:wd-0022@example.net") && all.contains("STATUS:COMPLETED"));
    assert!(all.contains("STATUS:CANCELLED"));
    assert!(all.contains("UID:wd-0031@example.net") && !all.contains("UID:wd-0030@example.net"));
    // The private profile sees the private todo.
    let o = helia(&root, &["--no-daemon", "calendar", "export", "--profile", "private"]);
    code(&o, 0);
    assert!(stdout(&o).contains("UID:wd-0027@example.net"));

    // A status change through `helia apply` shows up in the next build.
    let file = write_edits(
        &root,
        "e.json",
        &json!([{"op": "set", "id": "wd-0021", "field": "status", "value": "done", "expected": "in-progress"}]),
    );
    code(&apply(&root, &[&file]), 0);
    build(&root);
    let after = std::fs::read_to_string(calendar_path(&root)).unwrap();
    assert!(!after.contains("UID:wd-0021@"));
}

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn widget_pages_scripts_and_props_sidecar() {
    let (_t, root) = fixture();
    build(&root);
    let out = root.join("output/public");
    let page = |id: &str| std::fs::read_to_string(out.join(format!("{id}.html"))).unwrap();

    // Only pages that mount a widget load the runtime, and only their bundles.
    let plain = page("wd-0005");
    assert!(!plain.contains("widgets/runtime.js") && !plain.contains("helia-widgets"), "{plain}");
    let agenda = page("wd-0003");
    assert!(agenda.contains("<script type=\"module\" src=\"widgets/runtime.js\"></script>"));
    assert!(agenda.contains("widgets/base-agenda-") && !agenda.contains("widgets/base-library-"));
    let library = page("wd-0002");
    assert!(library.contains("widgets/base-library-") && !library.contains("widgets/base-agenda-"));
    let counter = page("wd-0004");
    assert!(counter.contains("widgets/base-counter-"));
    assert!(counter.contains("data-props=\"{&quot;start&quot;:5,&quot;entry&quot;:&quot;wd-0004&quot;,&quot;field&quot;:&quot;count&quot;,&quot;label&quot;:&quot;count&quot;}\""), "{counter}");

    // The library's props (every reference) exceed the fixture's 1024-byte
    // limit: they live in a sidecar.
    let src_attr = library
        .split("data-widget=\"base-library\" data-props-src=\"")
        .nth(1)
        .map(|r| &r[..r.find('"').unwrap()])
        .expect("library mount element uses data-props-src");
    assert!(src_attr.starts_with("widgets/data/") && src_attr.ends_with(".json"), "{src_attr}");
    assert!(!library.contains("data-widget=\"base-library\" data-props=\""));
    let data: Value = serde_json::from_str(&std::fs::read_to_string(out.join(src_attr)).unwrap()).unwrap();
    let rows = data["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 6, "{data}");
    let kleene = rows.iter().find(|r| r["id"] == "wd-0010").unwrap();
    assert_eq!(kleene["reading"], "read");
    assert_eq!(kleene["rating"], 5);
    assert_eq!(kleene["tags"], json!(["automata", "classic"]));
    assert_eq!(kleene["author"], json!(["S. C. Kleene"]));
    assert_eq!(kleene["title"], "Representation of events in nerve nets and finite automata");
    let pdf = kleene["pdf"].as_str().expect("pdf of the reference");
    assert!(pdf.starts_with("assets/") && pdf.ends_with(".pdf") && out.join(pdf).is_file(), "{pdf}");
    assert!(rows.iter().find(|r| r["id"] == "wd-0011").unwrap().get("pdf").is_none());
    // Small props (the counter's, asserted above) stay inline.
    assert!(!counter.contains("data-props-src"));
    let manifest = std::fs::read_to_string(out.join(".helia-manifest")).unwrap();
    assert!(manifest.lines().any(|l| l == src_attr), "sidecar listed in the manifest");
    assert!(manifest.lines().any(|l| l == "calendar.ics"));

    // The real runtime and bundle mount the library from the sidecar.
    if node_available() {
        let script = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/e2e/sidecar_test.mjs");
        let o = Command::new("node")
            .args([
                script.as_str(),
                out.as_str(),
                "wd-0002.html",
                "base-library",
                "Derivatives of regular expressions",
                "6 of 6",
            ])
            .output()
            .unwrap();
        assert!(o.status.success(), "node failed\nstdout:\n{}\nstderr:\n{}", stdout(&o), stderr(&o));
        let v: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
        assert_eq!(v["props_src"], src_attr);
        assert!(v["fetched"][0].as_str().unwrap().ends_with(src_attr));
        let o = Command::new("node")
            .args([
                script.as_str(),
                out.as_str(),
                "wd-0003.html",
                "base-agenda",
                "Write the minimality proof",
                "overdue",
            ])
            .output()
            .unwrap();
        assert!(o.status.success(), "node failed\nstdout:\n{}\nstderr:\n{}", stdout(&o), stderr(&o));
    } else {
        eprintln!("skipping the node part: node not installed");
    }

    // Deterministic output: a clean rebuild is byte-identical.
    let snapshot = |dir: &Utf8Path| -> Vec<(String, Vec<u8>)> {
        let mut v = Vec::new();
        for e in walk(dir) {
            v.push((e.strip_prefix(dir).unwrap().to_string(), std::fs::read(&e).unwrap()));
        }
        v.sort();
        v
    };
    let first = snapshot(&out);
    std::fs::remove_dir_all(root.join("output")).unwrap();
    build(&root);
    assert!(first == snapshot(&out), "clean rebuilds differ");
}

fn walk(dir: &Utf8Path) -> Vec<Utf8PathBuf> {
    let mut out = Vec::new();
    for e in dir.read_dir_utf8().unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(walk(e.path()));
        } else {
            out.push(e.path().to_owned());
        }
    }
    out
}
