//! The `base-paper-search` widget (`base/assets/paper-search.js`) and the
//! runtime's action additions (`api.served`, `api.call`, `api.action`,
//! action records in the outbox), under the node DOM shim:
//! `tests/paper_search_test.mjs` and `tests/actions_test.mjs`. The widget
//! bundles cleanly with esbuild when it is available (and the bundle is
//! what node tests); otherwise the plain ES module source is tested.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_store::Store;
use helia_widgets::{RUNTIME_JS, WidgetBundler};

fn manifest_dir() -> Utf8PathBuf {
    Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn source() -> Vec<u8> {
    let path = manifest_dir().join("../../base/assets/paper-search.js");
    std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// A temp store and a bundler if esbuild can be found; otherwise `None`.
fn setup() -> Option<(tempfile::TempDir, WidgetBundler)> {
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(dir.path().join(".store")).unwrap();
    let store = Store::open(root).unwrap();
    let probe = WidgetBundler::new(store.clone(), None);
    if let Err(d) = probe.bundle("probe", "probe.js", b"export default function mount(){}") {
        eprintln!("esbuild unavailable: {}", d.message);
        return None;
    }
    Some((dir, WidgetBundler::new(store, None)))
}

fn run_node(script: &str, args: &[&Utf8Path]) {
    let mut cmd = Command::new("node");
    cmd.arg(manifest_dir().join("tests").join(script).as_str());
    for a in args {
        cmd.arg(a.as_str());
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{script}: node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
}

#[test]
fn paper_search_bundles_without_errors() {
    let Some((_dir, b)) = setup() else {
        eprintln!("skipping: esbuild unavailable");
        return;
    };
    let bundle = b
        .bundle("base-paper-search", "paper-search.js", &source())
        .unwrap_or_else(|d| panic!("paper-search.js does not bundle: {}", d.message));
    let js = String::from_utf8(b.bundle_bytes(&bundle).unwrap()).unwrap();
    assert!(js.contains("export"), "ESM output");
    assert!(!js.contains("import "), "self-contained (no imports)");
}

#[test]
fn paper_search_widget_under_a_dom_shim() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap();
    let runtime = root.join("runtime.mjs");
    std::fs::write(&runtime, RUNTIME_JS).unwrap();
    let widget = root.join("paper-search.mjs");
    let bytes = match setup() {
        Some((_d, b)) => {
            let bundle = b
                .bundle("base-paper-search", "paper-search.js", &source())
                .unwrap_or_else(|d| panic!("paper-search.js does not bundle: {}", d.message));
            b.bundle_bytes(&bundle).unwrap()
        }
        None => source(),
    };
    std::fs::write(&widget, bytes).unwrap();
    run_node("paper_search_test.mjs", &[&runtime, &widget]);
}

#[test]
fn runtime_actions_under_node() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap();
    let runtime = root.join("runtime.mjs");
    std::fs::write(&runtime, RUNTIME_JS).unwrap();
    run_node("actions_test.mjs", &[&runtime]);
}

#[test]
fn runtime_documents_the_action_api() {
    for s in [
        "api.served",
        "api.call(method, params)",
        "api.action(name, params",
        "action.run",
        "{op: \"action\", name, params, page, widget}",
    ] {
        assert!(RUNTIME_JS.contains(s), "runtime.js does not mention {s}");
    }
}
