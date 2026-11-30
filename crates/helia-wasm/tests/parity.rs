//! Parity: the playground pipeline prints the same page bodies as helia-build,
//! natively and (when `base/assets/helia.wasm` and node are available) as
//! WebAssembly under node.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use helia_core::EntryId;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/parity")
}

fn input() -> helia_wasm::Input {
    let mut entries = BTreeMap::new();
    for e in std::fs::read_dir(fixture().join("entries")).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "hel") {
            let id = p.file_stem().unwrap().to_string_lossy().into_owned();
            entries.insert(id, std::fs::read_to_string(&p).unwrap());
        }
    }
    let mut i = helia_wasm::Input { entries, today: Some("2026-09-24".into()), ..Default::default() };
    i.config.default_visibility = "public".into();
    i.config.id_prefix = "par".into();
    i
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst);
        } else {
            std::fs::copy(&src, &dst).unwrap();
        }
    }
}

#[test]
fn native_playground_matches_helia_build() {
    let input = input();
    let out = helia_wasm::compile(&input);
    let errors: Vec<_> = out.diagnostics.iter().filter(|d| d.severity == "error").collect();
    assert!(errors.is_empty(), "{errors:#?}");

    let tmp = tempfile::tempdir().unwrap();
    copy_dir(&fixture(), tmp.path());
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    let mut project = helia_build::Project::open(&root).expect("open parity project");
    assert_eq!(out.pages.len(), input.entries.len());
    for id in input.entries.keys() {
        let built = project.render_entry(&EntryId::new(id), None).expect("render");
        let ours = &out.pages[id];
        if built != *ours {
            let (a, b): (Vec<&str>, Vec<&str>) = (built.lines().collect(), ours.lines().collect());
            let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            panic!(
                "{id}: pages differ at line {}:\n helia-build:   {:?}\n playground: {:?}",
                i + 1,
                a.get(i),
                b.get(i)
            );
        }
    }
    // The facts of the user entries match helia-build's.
    let mut built: Vec<String> = vec![];
    for id in input.entries.keys() {
        built.extend(
            project.entry_facts(&EntryId::new(id)).unwrap_or_default().iter().map(|f| helia_wasm::fact_out(f).text),
        );
    }
    let mut ours: Vec<String> = out.facts.iter().map(|f| f.text.clone()).collect();
    built.sort();
    ours.sort();
    assert_eq!(built, ours);
}

#[test]
fn wasm_matches_native() {
    let wasm = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../base/assets/helia.wasm");
    if !wasm.exists() {
        eprintln!("skipped: {} not built (demos/build.sh wasm)", wasm.display());
        return;
    }
    if std::process::Command::new("node").arg("--version").output().is_err() {
        eprintln!("skipped: node not found");
        return;
    }
    let input = input();
    let native = helia_wasm::compile(&input);
    let tmp = tempfile::tempdir().unwrap();
    let json = serde_json::json!({
        "entries": input.entries,
        "today": "2026-09-24",
        "config": { "default-visibility": "public", "id-prefix": "par" },
    });
    let path = tmp.path().join("input.json");
    std::fs::write(&path, json.to_string()).unwrap();
    let o = std::process::Command::new("node")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/run_wasm.mjs"))
        .arg(&wasm)
        .arg(&path)
        .output()
        .expect("node");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let ours: serde_json::Value = serde_json::from_slice(&o.stdout).expect("json");
    let native = serde_json::to_value(&native).unwrap();
    for (id, html) in native["pages"].as_object().unwrap() {
        assert_eq!(
            &ours["pages"][id], html,
            "page {id}: wasm differs from native (stale helia.wasm? run demos/build.sh wasm)"
        );
    }
    assert_eq!(ours["facts"], native["facts"]);
    assert_eq!(ours["diagnostics"], native["diagnostics"]);
}

#[test]
fn highlighter_preserves_text() {
    let src = "#let f(x) = [*#x*] // c\n= H <l>\n$a^2$ `raw` @ref";
    let html = helia_wasm::highlight_entry(src);
    let text = html
        .split('<')
        .map(|s| s.split_once('>').map(|(_, t)| t).unwrap_or(s))
        .collect::<String>()
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    assert_eq!(text, src);
}

#[test]
fn bad_input_is_an_error_object() {
    let out = helia_wasm::compile_json("{not json");
    assert!(out.starts_with("{\"error\":"), "{out}");
}
