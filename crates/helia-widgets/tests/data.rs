//! The runtime's persistent-data API (device-local storage, the edit
//! outbox and its panel, write-back through `/api`, `data-props-src`)
//! under the node DOM shim: `tests/data_test.mjs`.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_widgets::RUNTIME_JS;

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn runtime_data_api_under_node() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap();
    let runtime = root.join("runtime.mjs");
    std::fs::write(&runtime, RUNTIME_JS).unwrap();
    let test = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data_test.mjs");
    let out = Command::new("node").arg(test.as_str()).arg(runtime.as_str()).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
}

#[test]
fn runtime_documents_the_api() {
    for s in ["mount(element, props, slot, api)", "api.local.get", "api.propose(edit)", "edits.apply", "data-props-src"]
    {
        assert!(RUNTIME_JS.contains(s), "runtime.js does not mention {s}");
    }
}
