//! The base-agenda task views (Today / This week / Overdue / Blocked /
//! Habits), repeating completion and the habit graph, under the node DOM
//! shim: `tests/agenda_views_test.mjs` against `base/assets/agenda.js`.

use std::process::Command;

use camino::Utf8PathBuf;

#[test]
fn agenda_task_views_under_a_dom_shim() {
    if !Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Copy as .mjs so node loads it as a module.
    let tmp = tempfile::tempdir().unwrap();
    let agenda = tmp.path().join("agenda.mjs");
    std::fs::copy(dir.join("../../base/assets/agenda.js"), &agenda).unwrap();
    let out = Command::new("node").arg(dir.join("tests/agenda_views_test.mjs")).arg(&agenda).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
}
