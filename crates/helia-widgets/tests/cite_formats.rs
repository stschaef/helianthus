//! The built-in `helia-cite-formats` widget (`base/widgets/cite-formats.js`,
//! the "Cite" panel of reference pages) under the node DOM shim:
//! `tests/cite_formats_test.mjs`. Skipped when node is unavailable.

use std::process::Command;

use camino::Utf8PathBuf;

#[test]
fn cite_formats_widget_under_dom_shim() {
    if !Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipping: node unavailable");
        return;
    }
    let dir = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // The shipped module is the source itself (built-in widgets are not bundled).
    let src = dir.join("../../base/widgets/cite-formats.js");
    assert_eq!(helia_widgets::builtin_source("helia-cite-formats").as_deref(), Some(helia_widgets::CITE_FORMATS_JS));
    assert!(helia_widgets::BUILTIN_WIDGETS.contains(&"helia-cite-formats"));
    let out =
        Command::new("node").arg(dir.join("tests/cite_formats_test.mjs").as_str()).arg(src.as_str()).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success() && stdout.contains("all ok"), "stdout:\n{stdout}\nstderr:\n{stderr}");
}
