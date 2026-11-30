//! T11: bundling keyed by source hash, cache hits, E-WIDGET diagnostics,
//! page script tags, and the mount runtime under a DOM (via node).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Hash, Symbol, codes};
use helia_store::Store;
use helia_widgets::{RUNTIME_FILE, RUNTIME_JS, STORE_NS, WidgetBundle, WidgetBundler, page_scripts};

fn counter_source() -> Vec<u8> {
    std::fs::read(helia_testing::fixture_dir("widgets").join("counter.tsx")).unwrap()
}

fn temp_store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(dir.path().join(".store")).unwrap();
    (dir, Store::open(root).unwrap())
}

/// A temp store and a bundler (with a zero run count) if esbuild can be
/// found; otherwise `None` and the calling test is skipped.
fn setup() -> Option<(tempfile::TempDir, Store, WidgetBundler)> {
    let (dir, store) = temp_store();
    let probe = WidgetBundler::new(store.clone(), None);
    if let Err(d) = probe.bundle("probe", "probe.js", b"export default function mount(){}") {
        eprintln!("skipping: esbuild unavailable: {}", d.message);
        return None;
    }
    Some((dir, store.clone(), WidgetBundler::new(store, None)))
}

#[test]
fn bundle_is_keyed_by_source_hash_and_cached() {
    let Some((_dir, store, b)) = setup() else { return };
    let src = counter_source();
    let first = b.bundle("counter", "counter.tsx", &src).unwrap();
    assert_eq!(b.esbuild_runs(), 1);
    assert_eq!(first.name.as_str(), "counter");
    assert_eq!(first.file, format!("widgets/counter-{}.js", &first.hash.to_hex()[..8]));
    assert_eq!(store.lookup_keyed(STORE_NS, &first.source_key), Some(first.hash));
    let js = String::from_utf8(b.bundle_bytes(&first).unwrap()).unwrap();
    assert!(js.contains("export{") || js.contains("export {"), "ESM output: {js}");
    assert!(!js.contains("interface Props"), "types are stripped");

    // Second call on the same bundler: cache hit, esbuild not re-run.
    let again = b.bundle("counter", "counter.tsx", &src).unwrap();
    assert_eq!(again, first);
    assert_eq!(b.esbuild_runs(), 1);

    // A fresh bundler whose esbuild does not exist still hits the cache.
    let broken = WidgetBundler::new(store.clone(), Some("/nonexistent/esbuild".into()));
    assert_eq!(broken.bundle("counter", "counter.tsx", &src).unwrap(), first);
    assert_eq!(broken.esbuild_runs(), 0);

    // A different source is a different key and needs esbuild.
    let mut changed = src.clone();
    changed.extend_from_slice(b"\n// changed\n");
    let d = broken.bundle("counter", "counter.tsx", &changed).unwrap_err();
    assert_eq!(d.code, codes::E_WIDGET);
    assert!(d.message.contains("cannot run esbuild"), "{}", d.message);
    let other = b.bundle("counter", "counter.tsx", &changed).unwrap();
    assert_ne!(other.source_key, first.source_key);
    assert_eq!(b.esbuild_runs(), 2);
}

#[test]
fn bundling_is_deterministic_across_stores() {
    let Some((_d1, _s1, b1)) = setup() else { return };
    let Some((_d2, _s2, b2)) = setup() else { return };
    let src = counter_source();
    let x = b1.bundle("counter", "counter.tsx", &src).unwrap();
    let y = b2.bundle("counter", "counter.tsx", &src).unwrap();
    assert_eq!(x, y);
    assert_eq!(b1.bundle_bytes(&x), b2.bundle_bytes(&y));
}

#[test]
fn esbuild_errors_are_e_widget_with_message() {
    let Some((_dir, _store, b)) = setup() else { return };
    let d = b.bundle("bad", "bad.ts", b"let = ;").unwrap_err();
    assert_eq!(d.code, codes::E_WIDGET);
    assert!(d.message.contains("widget `bad`"), "{}", d.message);
    assert!(d.message.contains("Unexpected"), "esbuild's message is included: {}", d.message);
    assert!(d.message.contains("bad.ts"), "{}", d.message);
}

#[test]
fn unsupported_extension_is_e_widget() {
    let (_dir, store) = temp_store();
    let b = WidgetBundler::new(store, Some("/nonexistent/esbuild".into()));
    let d = b.bundle("w", "w.css", b"body{}").unwrap_err();
    assert_eq!(d.code, codes::E_WIDGET);
    assert!(d.message.contains("unsupported source"));
}

#[test]
fn missing_esbuild_is_e_widget() {
    let (_dir, store) = temp_store();
    let b = WidgetBundler::new(store, Some("/nonexistent/esbuild".into()));
    let d = b.bundle("w", "w.js", b"export default () => {}").unwrap_err();
    assert_eq!(d.code, codes::E_WIDGET);
}

#[cfg(unix)]
#[test]
fn esbuild_timeout_is_e_widget() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, store) = temp_store();
    let fake = dir.path().join("slow-esbuild");
    std::fs::write(&fake, "#!/bin/sh\nexec sleep 10\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let b = WidgetBundler::new(store, Some(Utf8PathBuf::from_path_buf(fake).unwrap()))
        .with_timeout(Duration::from_millis(300));
    // Another test thread forking while `fake` is still open for writing
    // makes exec fail with ETXTBSY; retry that transient error.
    let (d, start) = loop {
        let start = std::time::Instant::now();
        let d = b.bundle("slow", "slow.js", b"export default () => {}").unwrap_err();
        if !d.message.contains("Text file busy") {
            break (d, start);
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(d.code, codes::E_WIDGET);
    assert!(d.message.contains("timed out"), "{}", d.message);
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn fake_bundle(name: &str) -> WidgetBundle {
    let hash = Hash::of(name.as_bytes());
    WidgetBundle {
        name: Symbol::new(name),
        hash,
        source_key: Hash::of(b"src"),
        file: helia_widgets::bundle_file(name, &hash),
    }
}

#[test]
fn page_scripts_only_for_pages_that_use_widgets() {
    let counter = fake_bundle("counter");
    let tetris = fake_bundle("tetris");
    let bundles: BTreeMap<Symbol, WidgetBundle> =
        [(counter.name.clone(), counter.clone()), (tetris.name.clone(), tetris.clone())].into();

    let uses: BTreeSet<Symbol> = [Symbol::new("counter")].into();
    let tags = page_scripts(&uses, &bundles, "../");
    let html = tags.join("\n");
    assert!(html.contains(&format!("<link rel=\"modulepreload\" href=\"../{}\">", counter.file)), "{html}");
    assert!(html.contains(&format!("\"counter\":\"../{}\"", counter.file)), "{html}");
    assert!(html.contains(&format!("<script type=\"module\" src=\"../{RUNTIME_FILE}\"></script>")), "{html}");
    assert!(html.contains("<script type=\"application/json\" id=\"helia-widgets\">"));
    assert!(!html.contains(&tetris.file), "only widgets the page uses: {html}");
    assert_eq!(tags.len(), 3);

    let none: BTreeSet<Symbol> = BTreeSet::new();
    assert!(page_scripts(&none, &bundles, "../").is_empty());

    // A used widget without a bundle is left out of the manifest.
    let unknown: BTreeSet<Symbol> = [Symbol::new("ghost")].into();
    let tags = page_scripts(&unknown, &bundles, "/");
    assert_eq!(tags[0], "<script type=\"application/json\" id=\"helia-widgets\">{}</script>");
    assert_eq!(tags.len(), 2);
}

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

#[test]
fn runtime_mounts_under_a_dom_shim() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(dir.path()).unwrap();
    let runtime = root.join("runtime.mjs");
    std::fs::write(&runtime, RUNTIME_JS).unwrap();

    let mut args = vec![
        Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/runtime_test.mjs").to_string(),
        runtime.to_string(),
    ];
    // With esbuild, also mount a real bundle through the runtime's own import.
    if let Some((_d, _s, b)) = setup() {
        let bundle = b.bundle("counter", "counter.tsx", &counter_source()).unwrap();
        let path = root.join(format!("counter-{}.mjs", &bundle.hash.to_hex()[..8]));
        std::fs::write(&path, b.bundle_bytes(&bundle).unwrap()).unwrap();
        args.push(path.to_string());
    }
    let out = Command::new("node").args(&args).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    assert!(stdout.contains("all ok"), "{stdout}");
    if args.len() == 3 {
        assert!(stdout.contains("real dynamic import"), "{stdout}");
    }
}
