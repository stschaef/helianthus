//! The showcase widgets in `base/assets` (base-library, base-agenda,
//! base-counter): each bundles cleanly with esbuild, and their behaviour is
//! checked by `widgets_test.mjs` under the DOM shim (via node). Without
//! esbuild the sources themselves (plain ES modules) are tested.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_store::Store;
use helia_widgets::WidgetBundler;

const WIDGETS: [&str; 3] = ["library", "agenda", "counter"];

fn assets_dir() -> Utf8PathBuf {
    Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../base/assets")
}

fn source(name: &str) -> Vec<u8> {
    let path = assets_dir().join(format!("{name}.js"));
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

#[test]
fn showcase_sources_bundle_without_errors() {
    let Some((_dir, b)) = setup() else {
        eprintln!("skipping: esbuild unavailable");
        return;
    };
    for name in WIDGETS {
        let bundle = b
            .bundle(&format!("base-{name}"), &format!("{name}.js"), &source(name))
            .unwrap_or_else(|d| panic!("{name}.js does not bundle: {}", d.message));
        let js = String::from_utf8(b.bundle_bytes(&bundle).unwrap()).unwrap();
        assert!(js.contains("export"), "{name}: ESM output");
        assert!(!js.contains("import "), "{name}: self-contained (no imports)");
    }
}

#[test]
fn showcase_widgets_under_a_dom_shim() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap();
    let bundler = setup();
    let mut args = vec![Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/widgets_test.mjs").to_string()];
    for name in WIDGETS {
        let path = root.join(format!("{name}.mjs"));
        let bytes = match &bundler {
            Some((_d, b)) => {
                let bundle = b
                    .bundle(&format!("base-{name}"), &format!("{name}.js"), &source(name))
                    .unwrap_or_else(|d| panic!("{name}.js does not bundle: {}", d.message));
                b.bundle_bytes(&bundle).unwrap()
            }
            None => source(name),
        };
        std::fs::write(&path, bytes).unwrap();
        args.push(path.to_string());
    }
    let out = Command::new("node").args(&args).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
}
