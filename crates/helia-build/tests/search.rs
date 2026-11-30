//! Site search (crates/helia-search): the index each profile writes under
//! `search/`, profile isolation, the palette on every page, determinism,
//! the incremental event log, Rust/JS agreement on a built project, and the
//! e2e numbers on `fixtures/minimal` and `fixtures/synthetic-700`
//! (`cargo test --release -p helia-build --test search -- --nocapture` for
//! timings; thresholds are asserted in release builds only).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
use std::time::Instant;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{Event, Project, ProjectOptions};
use serde_json::{Value, json};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const SECRET: &str = "#helia.meta(title: [Secret xylophonist plans], tags: (\"food\",), visibility: \"private\")\n\n\
The quokkamancer hides here.\n";
const DRAFT: &str = "#helia.meta(title: [Draft zeugmatic notes], visibility: \"draft\")\n\nA draft body.\n";
const SECTIONS: &str = "#helia.meta(title: [Sectioned], visibility: \"public\", tags: (\"food\",))\n\n\
= Intro <intro>\n\nPlain words.\n\n= Unlabelled heading\n\nThe *batter* rests overnight.\n\n\
#helia.transclude(\"min-0005\")\n";

fn files_under(dir: &Utf8Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.to_owned()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = d.read_dir_utf8() else { continue };
        for e in rd.flatten() {
            let p = e.path().to_owned();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.insert(p.strip_prefix(dir).unwrap().to_string(), std::fs::read(&p).unwrap());
            }
        }
    }
    out
}

fn data(bytes: &[u8]) -> Value {
    let s = std::str::from_utf8(bytes).unwrap();
    assert!(s.starts_with("heliaSearchData(") && s.ends_with(");\n"));
    let body = &s["heliaSearchData(".len()..s.len() - 3];
    let comma = body.find(',').unwrap();
    serde_json::from_str(&body[comma + 1..]).unwrap()
}

/// Document `id` out of its bundle under `out`.
fn doc_data(out: &Utf8Path, id: &str) -> Value {
    let bundle = data(&std::fs::read(out.join(bundle_of(id))).unwrap());
    bundle[id].clone()
}

fn bundle_of(id: &str) -> String {
    format!("search/d/{}.js", helia_search::bucket(id))
}

fn manifest(out: &Utf8Path) -> Value {
    data(&std::fs::read(out.join("search/index.js")).unwrap())
}

fn minimal() -> (tempfile::TempDir, Utf8PathBuf) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-secret.hel"), SECRET).unwrap();
    std::fs::write(root.join("entries/sec-draft.hel"), DRAFT).unwrap();
    std::fs::write(root.join("entries/sec-sections.hel"), SECTIONS).unwrap();
    (t, root)
}

#[test]
fn index_per_profile_never_leaks_private_entries() {
    let (_t, root) = minimal();
    let mut f = Project::open_with(&root, opts()).unwrap();
    // (The fixture has helia.html, an error under `public`; pages are still written.)
    f.build(Some("public"));
    let rv = f.build(Some("private"));
    assert_eq!(rv.errors, 0, "{:#?}", rv.diagnostics);

    let public = root.join("output/public");
    let private = root.join("output/private");
    let mp = manifest(&public);
    let mv = manifest(&private);
    let ids =
        |m: &Value| m["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(!ids(&mp).iter().any(|i| i.starts_with("sec-secret") || i.starts_with("sec-draft")), "{mp}");
    assert!(ids(&mp).contains(&"sec-sections".to_string()));
    assert!(ids(&mv).contains(&"sec-secret".to_string()) && ids(&mv).contains(&"sec-draft".to_string()));
    assert_eq!(ids(&mp).len() + 2, ids(&mv).len());
    // No byte of the public output mentions the private entries' words or IDs.
    for (rel, bytes) in files_under(&public) {
        let s = String::from_utf8_lossy(&bytes);
        for needle in ["xylophonist", "quokkamancer", "zeugmatic", "sec-secret", "sec-draft"] {
            assert!(!s.contains(needle), "{rel} leaks {needle}");
        }
    }
    assert!(doc_data(&private, "sec-secret").is_object());
    // Every public page links the palette.
    let page = std::fs::read_to_string(public.join("min-0002.html")).unwrap();
    assert!(page.contains("<link rel=\"stylesheet\" href=\"helia/search.css\">"), "{page}");
    assert!(page.contains("<script defer src=\"helia/search.js\"></script>"));
    assert!(public.join("helia/search.js").is_file() && public.join("helia/search.css").is_file());

    // Rust search per profile.
    let hits = f.search("quokkamancer", 10, Some("public"));
    assert!(hits.is_empty());
    let hits = f.search("quokkamancer", 10, Some("private"));
    assert_eq!(hits.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["sec-secret"]);
}

#[test]
fn document_contents_headings_and_furniture() {
    let (_t, root) = minimal();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let out = root.join("output/public");
    let d = doc_data(&out, "sec-sections");
    assert_eq!(d["title"], "Sectioned");
    assert_eq!(d["kind"], "note");
    assert_eq!(d["tags"], json!(["food"]));
    assert_eq!(d["url"], "sec-sections.html");
    assert_eq!(d["headings"], json!([["Intro", "intro", 1], ["Unlabelled heading", null, 1]]));
    let body = d["body"].as_str().unwrap();
    assert_eq!(body, "Plain words. The batter rests overnight.");
    // min-0001: code is text; each formula is a placeholder with its source
    // and the page's MathML in `math`; no backlinks/definitions furniture.
    let d1 = doc_data(&out, "min-0001");
    let b1 = d1["body"].as_str().unwrap();
    assert!(!b1.contains("a^2 + b^2 = c^2") && b1.matches('\u{FFFC}').count() == 2, "{b1}");
    let math = d1["math"].as_array().unwrap();
    assert!(
        math.iter().any(|f| f[1] == "a^2 + b^2 = c^2" && f[0].as_str().is_some_and(|h| h.starts_with("<math"))),
        "{math:?}"
    );
    assert!(b1.contains("The footnote body."));
    assert!(!b1.contains("Backlinks") && !b1.contains("Related"), "{b1}");
    assert_eq!(d1["authors"], json!(["helia"]));
    assert_eq!(d1["date"], "2026-09-24");
    // Deep links to headings.
    let h = f.search("batter", 5, Some("public"));
    assert!(h.iter().any(|x| x.id == "sec-sections" && x.href == "sec-sections.html"), "{h:#?}");
    let h = f.search("unlabelled", 5, Some("public"));
    assert_eq!(h[0].href, "sec-sections.html#:~:text=Unlabelled%20heading");
    assert_eq!(h[0].heading.as_ref().unwrap().text, "Unlabelled heading");
    let h = f.search("intro", 5, Some("public"));
    assert!(h.iter().any(|x| x.id == "sec-sections" && x.href == "sec-sections.html#intro"), "{h:#?}");
    // Filters.
    let food: BTreeSet<String> = f.search("tag:food", 50, Some("public")).into_iter().map(|h| h.id).collect();
    assert!(food.contains("sec-sections") && food.contains("min-0002") && !food.contains("min-0001"), "{food:?}");
}

#[test]
fn config_excludes_and_disables() {
    let (_t, root) = minimal();
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(
        root.join("helia.toml"),
        format!("{toml}\n[search]\nexclude-kinds = [\"recipe\"]\nexclude-tags = [\"math\"]\nmax-snippet-length = 60\n"),
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let m = manifest(&root.join("output/public"));
    let ids: Vec<&str> = m["ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert!(!ids.contains(&"min-0007") && !ids.contains(&"min-0009"), "math-tagged entries excluded: {ids:?}");
    assert!(!ids.contains(&"min-0002"), "recipes excluded: {ids:?}");
    assert_eq!(m["snippet"], 60);

    // Disabled: no search files, no palette on pages; the old files are removed.
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), toml.replace("[search]\n", "[search]\nenabled = false\n")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let out = root.join("output/public");
    assert!(!out.join("search").exists() && !out.join("helia/search.js").exists());
    assert!(!std::fs::read_to_string(out.join("min-0001.html")).unwrap().contains("search.js"));
}

#[test]
fn clean_builds_are_byte_identical_and_incremental_equals_clean() {
    let (_t1, r1) = minimal();
    let (_t2, r2) = minimal();
    let mut a = Project::open_with(&r1, opts()).unwrap();
    a.build(Some("public"));
    let mut b = Project::open_with(&r2, opts()).unwrap();
    b.build(Some("public"));
    let sa = files_under(&r1.join("output/public/search"));
    assert!(sa.len() > 5);
    assert_eq!(sa, files_under(&r2.join("output/public/search")));
    // Edit, rebuild incrementally, compare with a clean build of the result.
    let p = r1.join("entries/min-0007.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{s}\nPancakes flip gloriously.\n")).unwrap();
    a.apply_changes(&[&p]);
    a.build(Some("public"));
    std::fs::write(r2.join("entries/min-0007.hel"), std::fs::read(&p).unwrap()).unwrap();
    std::fs::remove_dir_all(r2.join("output")).unwrap();
    let mut c = Project::open_with(&r2, opts()).unwrap();
    c.build(Some("public"));
    assert_eq!(files_under(&r1.join("output/public/search")), files_under(&r2.join("output/public/search")));
}

struct Split {
    search: BTreeSet<String>,
    writes: BTreeSet<String>,
    renders: BTreeSet<String>,
}

fn split(events: Vec<Event>) -> Split {
    let mut s = Split { search: BTreeSet::new(), writes: BTreeSet::new(), renders: BTreeSet::new() };
    for e in events {
        match e {
            Event::Search(k) => {
                s.search.insert(k);
            }
            Event::Write(p) => {
                s.writes.insert(p);
            }
            Event::Render(id) => {
                s.renders.insert(id.to_string());
            }
            _ => {}
        }
    }
    s
}

/// A prose edit re-extracts one document and re-serializes only the shards
/// of the changed terms; nothing else in `search/` is written.
fn assert_prose_edit_events(s: &Split, id: &str) {
    let docs: Vec<&String> = s.search.iter().filter(|k| k.starts_with("doc:")).collect();
    assert_eq!(docs, [&format!("doc:{id}")], "{:?}", s.search);
    assert!(s.search.contains("manifest") && !s.search.contains("index"), "{:?}", s.search);
    let shards: BTreeSet<String> =
        s.search.iter().filter_map(|k| k.strip_prefix("shard:")).map(|k| format!("search/t/{k}.js")).collect();
    let written: BTreeSet<String> = s.writes.iter().filter(|w| w.starts_with("search/")).cloned().collect();
    let mut expected = shards.clone();
    expected.insert(bundle_of(id));
    expected.insert("search/index.js".into());
    assert_eq!(written, expected);
}

#[test]
fn prose_edit_event_log() {
    let (_t, root) = minimal();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    f.take_events();
    let p = root.join("entries/min-0007.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, format!("{s}\nSyrup viscosity matters.\n")).unwrap();
    f.apply_changes(&[&p]);
    f.build(Some("public"));
    let s = split(f.take_events());
    assert_prose_edit_events(&s, "min-0007");
    assert_eq!(s.search.iter().filter(|k| k.starts_with("shard:")).count(), 1, "single-shard index: {:?}", s.search);
    // Identical re-save: nothing re-runs.
    std::fs::write(&p, std::fs::read(&p).unwrap()).unwrap();
    f.apply_changes(&[&p]);
    f.build(Some("public"));
    let s = split(f.take_events());
    assert!(s.search.is_empty() && !s.writes.iter().any(|w| w.starts_with("search/")), "{:?}", s.search);
    // Adding an entry rebuilds the index.
    std::fs::write(root.join("entries/sec-new.hel"), "#helia.meta(title: [New], visibility: \"public\")\n\nHi.\n")
        .unwrap();
    f.apply_changes(&[root.join("entries/sec-new.hel")]);
    f.build(Some("public"));
    let s = split(f.take_events());
    assert!(s.search.contains("index") && s.search.contains("doc:sec-new"), "{:?}", s.search);
}

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

/// Node's results for `queries` on a built `search/` directory (the engine
/// of base/theme/search.js with a file loader).
fn node_engine(dir: &Utf8Path, queries: &[&str], limit: usize) -> Vec<Value> {
    let script = helia_testing::workspace_root().join("crates/helia-search/tests/search_test.mjs");
    let qs: Vec<Value> = queries.iter().map(|q| json!({ "query": q, "limit": limit })).collect();
    let qf = dir.ancestors().nth(3).unwrap().join("queries.json");
    std::fs::write(&qf, serde_json::to_vec(&qs).unwrap()).unwrap();
    let out = Command::new("node").args([script.as_str(), "engine", dir.as_str(), qf.as_str()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

fn compare(f: &mut Project, profile: &str, dir: &Utf8Path, queries: &[&str]) -> Vec<Value> {
    let js = node_engine(dir, queries, 20);
    for (q, r) in queries.iter().zip(&js) {
        let rust: Vec<Value> = f
            .search(q, 20, Some(profile))
            .into_iter()
            .map(|h| json!({ "id": h.id, "score": h.score, "href": h.href, "snippet": h.snippet, "highlights": h.highlights }))
            .collect();
        assert_eq!(r["hits"], json!(rust), "query {q:?}");
    }
    js
}

#[test]
fn rust_and_js_agree_on_minimal() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let (_t, root) = minimal();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let t = Instant::now();
    f.build(Some("public"));
    let build_ms = t.elapsed().as_secs_f64() * 1e3;
    let dir = root.join("output/public/search");
    let queries = [
        "pancake",
        "pancakes flip",
        "tag:food",
        "tag:math pan",
        "kind:recipe",
        "author:helia",
        "sum",
        "batter",
        "blueb",
    ];
    let js = compare(&mut f, "public", &dir, &queries);
    assert!(!js[0]["hits"].as_array().unwrap().is_empty());
    let size: usize = files_under(&dir).values().map(Vec::len).sum();
    let n = manifest(&root.join("output/public"))["n"].as_u64().unwrap();
    println!("minimal: {n} documents, search/ {size} bytes, build {build_ms:.0} ms");
    for r in &js {
        println!(
            "  {:>14}: {} hits, first search loads {} bytes",
            r["query"].as_str().unwrap(),
            r["hits"].as_array().unwrap().len(),
            r["bytes"]
        );
    }
}

#[test]
fn synthetic_700_sizes_timings_and_events() {
    helia_testing::pin_time();
    let src = helia_testing::fixture_dir("synthetic-700/project");
    if !src.join("entries").is_dir() {
        eprintln!("synthetic-700 not generated; skipping");
        return;
    }
    let (_tmp, root) = helia_testing::temp_fixture("synthetic-700/project");
    let (_tmp2, off) = helia_testing::temp_fixture("synthetic-700/project");
    let toml = std::fs::read_to_string(off.join("helia.toml")).unwrap();
    std::fs::write(off.join("helia.toml"), format!("{toml}\n[search]\nenabled = false\n")).unwrap();
    for r in [&root, &off] {
        // Warm the store (math is cached there), then start from a clean output.
        let mut f = Project::open(r).unwrap();
        let rep = f.build(Some("public"));
        assert_eq!(rep.errors, 0);
        std::fs::remove_dir_all(r.join("output")).unwrap();
    }
    let cold = |r: &Utf8Path| {
        let t = Instant::now();
        let mut f = Project::open(r).unwrap();
        let rep = f.build(Some("public"));
        assert_eq!(rep.pages, 701);
        (f, t.elapsed().as_secs_f64() * 1e3)
    };
    let (mut f, cold_on) = cold(&root);
    let (mut g, cold_off) = cold(&off);

    let out = root.join("output/public");
    let files = files_under(&out.join("search"));
    let total: usize = files.values().map(Vec::len).sum();
    let shards: Vec<usize> = files.iter().filter(|(k, _)| k.starts_with("t/")).map(|(_, v)| v.len()).collect();
    let docs: usize = files.iter().filter(|(k, _)| k.starts_with("d/")).map(|(_, v)| v.len()).sum();
    let m = files["index.js"].len();
    println!(
        "synthetic-700 index: {} files, {total} bytes total; manifest {m} bytes; {} shards ({} bytes, max {}); {} document bundles ({docs} bytes)",
        files.len(),
        shards.len(),
        shards.iter().sum::<usize>(),
        shards.iter().max().unwrap(),
        files.keys().filter(|k| k.starts_with("d/")).count()
    );
    println!("cold build (warm store): {cold_on:.0} ms with search, {cold_off:.0} ms without");

    // Prose edits: best of five, with and without search; event log.
    // One prose edit (best of `n`); returns (total ms, search ms of that build).
    let prose = |f: &mut Project, r: &Utf8Path, check: bool, round: usize| {
        let p = r.join("entries/syn-00A0.hel");
        let mut best = (f64::MAX, 0.0);
        f.take_events();
        for i in 0..3 {
            let s = std::fs::read_to_string(&p).unwrap();
            std::fs::write(&p, format!("{s}\nAn extra sentence number {i}.\n")).unwrap();
            let t = Instant::now();
            f.apply_changes(&[&p]);
            let rep = f.build(Some("public"));
            let ms = t.elapsed().as_secs_f64() * 1e3;
            if ms < best.0 {
                best = (ms, rep.timings.search_ms);
            }
            let _ = round;
            let s = split(f.take_events());
            if check {
                assert_prose_edit_events(&s, "syn-00A0");
                assert!(s.renders.contains("syn-00A0"));
            }
        }
        best
    };
    // Interleaved rounds, so load on the machine affects both alike.
    let (mut on, mut off_ms, mut search_ms) = (f64::MAX, f64::MAX, f64::MAX);
    for round in 0..4 {
        let (a, s) = prose(&mut f, &root, true, round);
        let (b, _) = prose(&mut g, &off, false, round);
        if a < on {
            on = a;
        }
        off_ms = off_ms.min(b);
        search_ms = search_ms.min(s);
    }
    let prose_on = on;
    let prose_off = off_ms;
    println!(
        "one prose edit: {prose_on:.1} ms with search, {prose_off:.1} ms without (best of 12); search stage {search_ms:.2} ms"
    );
    let t = Instant::now();
    let hits = f.search("monad adjoint", 20, Some("public"));
    println!("Rust search 'monad adjoint': {} hits in {:.2} ms", hits.len(), t.elapsed().as_secs_f64() * 1e3);
    if !cfg!(debug_assertions) {
        // The search stage itself is cheap; the T13 budget applies when the
        // machine meets it without search (other load makes both slow).
        assert!(search_ms < 10.0, "search stage of a prose edit: {search_ms:.2} ms");
        if prose_off < 40.0 {
            assert!(prose_on < 50.0, "prose edit with search: {prose_on:.1} ms");
        }
        assert!(cold_on < 3000.0, "cold build with search: {cold_on:.0} ms");
    }

    if node_available() {
        let queries =
            ["monad", "monad adjoint", "tag:logic", "fibration sheaf proof", "interp", "syn-00a0", "extra sentence"];
        let js = compare(&mut f, "public", &out.join("search"), &queries);
        for r in &js {
            let bytes = r["bytes"].as_u64().unwrap();
            println!(
                "  first search {:>24}: {:>2} hits, loads {bytes} bytes in {} files ({:.1} ms in node)",
                r["query"].as_str().unwrap(),
                r["hits"].as_array().unwrap().len(),
                r["files"].as_array().unwrap().len(),
                r["ms"].as_f64().unwrap()
            );
            assert!(bytes < 200_000, "first search must load < 200 KB: {bytes}");
        }
    }
}
