//! `helia extract`, `helia inline`, `helia refile`, `helia archive` on temp copies of
//! `fixtures/structure`: dry runs print diffs and write nothing, applied
//! edits round-trip and leave a clean project, errors exit 1, and the
//! commands go through a running daemon when there is one.

use camino::Utf8Path;

use super::*;

fn structure() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    helia_testing::temp_fixture("structure")
}

fn read(root: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

#[test]
fn extract_dry_run_apply_and_inline_back() {
    let (_t, root) = structure();
    let orig = sources(&root);
    let o = helia(&root, &["--no-daemon", "extract", "str-0001", "--heading", "main", "--dry-run"]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.contains("+++ b/entries/str-0014.hel"), "{out}");
    assert!(out.contains("+#helia.transclude(\"str-0014\", level: 2) <main>"));
    assert!(out.contains("breaks entries/") || out.contains("breaks /"), "{out}");
    assert!(out.contains("would create"));
    assert_eq!(sources(&root), orig);

    let o = helia(
        &root,
        &["--no-daemon", "extract", "str-0001", "--heading", "main", "--id", "str-main", "--rewrite-links"],
    );
    code(&o, 0);
    assert!(stdout(&o).contains("new entry str-main"));
    assert!(read(&root, "str-main").starts_with("#import \"str-0003\": thm, pf\n#helia.meta(title: [Main result])"));
    code(&helia(&root, &["--no-daemon", "check"]), 0);

    // JSON report; inline by child ID. str-0002 now links to str-main, so
    // the child is kept.
    let o =
        helia(&root, &["--no-daemon", "inline", "str-0001", "--transclusion", "str-main", "--delete-child", "--json"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["op"], "inline");
    assert!(v["deleted"].is_null());
    assert!(v["warnings"][0].as_str().unwrap().contains("str-0002"));
    assert_eq!(read(&root, "str-0001"), orig.iter().find(|(i, _)| i == "str-0001").unwrap().1);
}

#[test]
fn refile_and_errors() {
    let (_t, root) = structure();
    let o = helia(
        &root,
        &["--no-daemon", "refile", "str-0001", "--heading", "Aside", "--to", "str-0004", "--after", "first"],
    );
    code(&o, 0);
    assert!(stdout(&o).contains("did modify"));
    assert!(read(&root, "str-0004").contains("= First <first>\nfirst text\n\n== Aside\nNothing to see.\n\n= Second"));
    code(&helia(&root, &["--no-daemon", "check"]), 0);
    let o = helia(&root, &["--no-daemon", "extract", "str-0001", "--heading", "nope"]);
    code(&o, 1);
    assert!(stderr(&o).contains("E-STRUCTURE") && stderr(&o).contains("headings:"), "{}", stderr(&o));
    let o = helia(&root, &["--no-daemon", "inline", "str-0004", "--transclusion", "3"]);
    code(&o, 1);
    let o = helia(&root, &["--no-daemon", "archive", "--older-than", "soon"]);
    code(&o, 1);
}

#[test]
fn archive_dry_run_then_apply() {
    let (_t, root) = structure();
    let o = helia(&root, &["--no-daemon", "archive", "--older-than", "30d", "--dry-run"]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.contains("would archive str-0010 [done] Old done (2026-01-10)"), "{out}");
    assert!(out.contains("would archive str-0013"));
    assert!(!out.contains("str-0011") && !out.contains("str-0012"));
    assert!(root.join("entries/str-0010.hel").exists());
    let o = helia(&root, &["--no-daemon", "archive", "--mode", "both"]);
    code(&o, 0);
    assert!(root.join("entries/archive/str-0011.hel").exists());
    assert!(std::fs::read_to_string(root.join("entries/archive/str-0011.hel")).unwrap().contains("\"archived\""));
    code(&helia(&root, &["--no-daemon", "check"]), 0);
    let o = helia(&root, &["--no-daemon", "archive"]);
    assert!(stdout(&o).contains("nothing to do"));
}

#[test]
fn goes_through_a_running_daemon() {
    let (_t, root) = structure();
    helia_testing::pin_time();
    let f = helia_build::Project::open(&root).unwrap();
    let d = helia_daemon::Daemon::start(f, helia_daemon::DaemonOptions::default()).unwrap();
    let _l = d.listen(helia_daemon::default_socket(&root)).unwrap();
    while !d.is_ready() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let o = cmd(&root, &["extract", "str-0001", "--heading", "setup", "--dry-run"])
        .env("HELIA_VERBOSE", "1")
        .output()
        .unwrap();
    code(&o, 0);
    assert!(stderr(&o).contains("using the daemon"), "{}", stderr(&o));
    assert!(stdout(&o).contains("+++ b/entries/str-0014.hel"));
    let o = cmd(&root, &["extract", "str-0001", "--heading", "setup"]).output().unwrap();
    code(&o, 0);
    // The daemon rebuilt: it knows the new entry.
    let mut c = helia_daemon::Client::connect(helia_daemon::default_socket(&root)).unwrap();
    let e = c.call("entry.get", serde_json::json!({ "id": "str-0014" })).unwrap();
    assert_eq!(e["id"], "str-0014");
}
