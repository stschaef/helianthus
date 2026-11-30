//! The `base-graph` widget (`base/assets/graph.js`) under node
//! and the DOM shim: `tests/graph_test.mjs` (layout determinism, tick timing
//! on 700 nodes, filters, mounting). The widget bundles cleanly with esbuild
//! when it is available (and the bundle is what node tests); otherwise the
//! plain ES module source is tested.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_store::Store;
use helia_widgets::WidgetBundler;

fn manifest_dir() -> Utf8PathBuf {
    Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn source(file: &str) -> Vec<u8> {
    let path = manifest_dir().join("../../base/assets").join(file);
    std::fs::read(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// The widget module to test: the esbuild bundle when esbuild is found,
/// else the source. Returns (temp dir, module path, bundled?).
fn module(name: &str, file: &str) -> (tempfile::TempDir, Utf8PathBuf, bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap().to_path_buf();
    let store = Store::open(root.join(".store")).unwrap();
    let b = WidgetBundler::new(store, None);
    let esbuild = b.bundle("probe", "probe.js", b"export default function mount(){}").is_ok();
    let (bytes, bundled) = if esbuild {
        let bundle =
            b.bundle(name, file, &source(file)).unwrap_or_else(|d| panic!("{file} does not bundle: {}", d.message));
        let js = b.bundle_bytes(&bundle).unwrap();
        assert!(String::from_utf8_lossy(&js).contains("export"), "ESM output");
        (js, true)
    } else {
        eprintln!("esbuild unavailable; testing the source");
        (source(file), false)
    };
    let path = root.join(file.replace(".js", ".mjs"));
    std::fs::write(&path, bytes).unwrap();
    (dir, path, bundled)
}

fn run_node(script: &str, args: &[&str]) -> String {
    let mut cmd = Command::new("node");
    cmd.arg(manifest_dir().join("tests").join(script).as_str());
    cmd.args(args);
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{script}: node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
    stdout
}

#[test]
fn graph_widget_under_node() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let (_dir, path, bundled) = module("base-graph", "graph.js");
    let out = run_node("graph_test.mjs", &[path.as_str()]);
    // Timing lines, visible with --nocapture.
    for l in out.lines().filter(|l| l.starts_with("perf")) {
        println!("{l} (bundled: {bundled})");
    }
}
