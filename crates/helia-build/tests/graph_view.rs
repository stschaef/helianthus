//! The graph view, end to end: fixtures/graph
//! (fixtures/synthetic-700 plus a `@base/graph` page and an entry with the
//! neighbourhood panel), build-time props against `graph.json`, and the
//! `[graph] neighborhood` setting on a small temporary project.

use std::collections::BTreeSet;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{Project, ProjectOptions};
use serde_json::{Value, json};

fn open(root: &Utf8Path) -> Project {
    Project::open_with(root, ProjectOptions::default()).unwrap()
}

/// The props of the first mount element of `widget` in `html` (inline, or
/// from its sidecar under `out`).
fn props(html: &str, widget: &str, out: &Utf8Path) -> Value {
    let at = html.find(&format!("data-widget=\"{widget}\"")).unwrap_or_else(|| panic!("no {widget} mount"));
    let tag = &html[at..at + html[at..].find('>').unwrap()];
    if let Some(i) = tag.find("data-props-src=\"") {
        let src = &tag[i + 16..];
        let src = &src[..src.find('"').unwrap()];
        return serde_json::from_str(&std::fs::read_to_string(out.join(src)).unwrap()).unwrap();
    }
    let i = tag.find("data-props=\"").expect("data-props");
    let raw = &tag[i + 12..];
    let raw = &raw[..raw.find('"').unwrap()];
    let raw = raw
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    serde_json::from_str(&raw).unwrap()
}

fn page(out: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(out.join(format!("{id}.html"))).unwrap_or_else(|e| panic!("{id}.html: {e}"))
}

// ---------------------------------------------------------------- graph

/// fixtures/graph refers to ../synthetic-700: copy both side by side.
fn graph_fixture() -> (tempfile::TempDir, Utf8PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let dir = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    helia_testing::copy_dir(&helia_testing::fixture_dir("graph"), &dir.join("graph"));
    helia_testing::copy_dir(
        &helia_testing::fixture_dir("synthetic-700").join("project/entries"),
        &dir.join("synthetic-700/project/entries"),
    );
    (t, dir.join("graph"))
}

#[test]
fn graph_fixture_props_match_graph_json() {
    let (_t, root) = graph_fixture();
    let mut f = open(&root);
    let t0 = std::time::Instant::now();
    let r = f.build(None);
    eprintln!("fixtures/graph: {} pages in {:?}", r.pages, t0.elapsed());
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics.iter().filter(|d| d.diagnostic.is_error()).collect::<Vec<_>>());
    assert!(r.pages >= 702);
    let out = r.output.clone();
    let html = page(&out, "syn-gr01");
    assert!(html.contains("data-props-src=\"widgets/data/"), "700 nodes go to a sidecar");
    assert!(html.contains("\"base-graph\":\"widgets/base-graph-"), "the bundle is on the page");
    let p = props(&html, "base-graph", &out);
    assert_eq!(p["mode"], "full");
    assert_eq!(p["title"], "The synthetic project");
    let g: Value = serde_json::from_str(&std::fs::read_to_string(out.join("graph.json")).unwrap()).unwrap();
    let ids = |v: &Value| {
        v.as_array().unwrap().iter().map(|n| n["id"].as_str().unwrap().to_string()).collect::<BTreeSet<_>>()
    };
    assert_eq!(ids(&p["nodes"]), ids(&g["nodes"]), "the same entries as graph.json");
    let pe: BTreeSet<(String, String, String)> = p["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e[0].as_str().unwrap().into(), e[1].as_str().unwrap().into(), e[2].as_str().unwrap().into()))
        .collect();
    let ge: BTreeSet<(String, String, String)> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["from"] != e["to"])
        .map(|e| {
            (e["from"].as_str().unwrap().into(), e["to"].as_str().unwrap().into(), e["kind"].as_str().unwrap().into())
        })
        .collect();
    assert_eq!(pe, ge, "the same edges as graph.json");
    assert!(pe.len() > 1000);
    let n0 = p["nodes"].as_array().unwrap().iter().find(|n| n["id"] == "syn-0001").unwrap();
    assert_eq!(n0["kind"], "note");
    assert!(n0["tags"].as_array().unwrap().iter().any(|t| t == "cubical"));
    assert!(html.contains("<li><a class=\"helia-entry-link\" href=\"syn-0001.html\""), "static fallback list");

    // Neighbourhood: on for the entry with `graph: true`, off elsewhere.
    let nb = page(&out, "syn-gr02");
    assert!(nb.contains("helia-neighborhood"));
    let np = props(&nb, "base-graph", &out);
    assert_eq!(np["mode"], "neighborhood");
    assert_eq!(np["focus"], "syn-gr02");
    let nids = ids(&np["nodes"]);
    assert!(nids.contains("syn-0001") && nids.contains("syn-0002"), "1 hop");
    assert!(nids.len() > 3 && nids.len() <= 60, "2 hops, capped: {}", nids.len());
    let first = &np["nodes"][0];
    assert_eq!(first["id"], "syn-gr02");
    assert_eq!(first["title"], "A page with its neighbourhood");
    assert!(np["edges"].as_array().unwrap().iter().any(|e| e[0] == "syn-gr02" && e[1] == "syn-0001"));
    assert!(!page(&out, "syn-0001").contains("helia-neighborhood"), "off by default");

    // The widget's tick timing on this real graph (node, when installed).
    if Command::new("node").arg("--version").output().is_ok_and(|o| o.status.success()) {
        let tests = Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../helia-widgets/tests");
        let module = root.join("graph.mjs");
        std::fs::copy(Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../base/assets/graph.js"), &module)
            .unwrap();
        let o = Command::new("node")
            .arg(tests.join("graph_test.mjs").as_str())
            .arg(module.as_str())
            .arg(out.join("graph.json").as_str())
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert!(o.status.success(), "{stdout}\n{}", String::from_utf8_lossy(&o.stderr));
        assert!(stdout.contains("perf fixtures/graph graph.json"), "{stdout}");
        for l in stdout.lines().filter(|l| l.starts_with("perf")) {
            println!("{l}");
        }
    }
}

// ------------------------------------------------ neighbourhood setting

/// A three-entry project (a note linking a reference and another note) with
/// `[graph] neighborhood = <setting>`; `opt_out` adds `graph: false` to
/// nb-0003.
fn neighborhood_project(setting: &str, opt_out: bool) -> (tempfile::TempDir, Utf8PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    std::fs::create_dir_all(root.join("entries")).unwrap();
    let write = |p: &str, s: &str| std::fs::write(root.join(p), s).unwrap();
    write(
        "helia.toml",
        &format!(
            "[project]\nentries = [\"entries\"]\nstore = \".store\"\nid-prefix = \"nb\"\n\
             default-visibility = \"public\"\n\n[graph]\nneighborhood = {setting}\n"
        ),
    );
    write(
        "entries/nb-0001.hel",
        "#helia.meta(title: [Index])\n\nRead #helia.link(\"nb-0002\") and #helia.link(\"nb-0003\").\n",
    );
    write(
        "entries/nb-0002.hel",
        "#import \"@base/reference\": reference\n#show: reference\n\
         #helia.meta(title: [The Elements], entry-type: \"book\", author: (\"Euclid\",), year: 1908)\n",
    );
    let extra = if opt_out { ", graph: false" } else { "" };
    write("entries/nb-0003.hel", &format!("#helia.meta(title: [Reading notes]{extra})\n\nOn @nb-0002.\n"));
    (t, root)
}

#[test]
fn neighborhood_setting_by_kind() {
    let (_t, root) = neighborhood_project("[\"reference\"]", false);
    let mut f = open(&root);
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    let out = r.output.clone();
    // The panel on the reference only, with its incoming links as edges.
    let refp = page(&out, "nb-0002");
    assert!(refp.contains("helia-neighborhood"));
    let np = props(&refp, "base-graph", &out);
    assert_eq!(np["focus"], "nb-0002");
    assert!(np["edges"].as_array().unwrap().iter().any(|e| e == &json!(["nb-0001", "nb-0002", "link"])), "{np}");
    assert!(!page(&out, "nb-0001").contains("helia-neighborhood"));
    assert!(!page(&out, "nb-0003").contains("helia-neighborhood"));
}

#[test]
fn neighborhood_setting_and_opt_out() {
    let (_t, root) = neighborhood_project("true", true);
    let mut f = open(&root);
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    let out = r.output.clone();
    assert!(page(&out, "nb-0001").contains("helia-neighborhood"), "on for every page");
    assert!(page(&out, "nb-0002").contains("helia-neighborhood"));
    assert!(!page(&out, "nb-0003").contains("helia-neighborhood"), "graph: false opts out");
}
