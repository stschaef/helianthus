//! End-to-end builds of the shared fixture projects with the real host:
//! `minimal` under both profiles, `base`, `kinds`, and (if present) the
//! converted real project.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn errors(r: &helia_build::BuildReport, f: &Project) -> Vec<String> {
    r.diagnostics.iter().filter(|d| d.is_error()).map(|d| f.render_diagnostic(d)).collect()
}

/// `(id, source)` of every entry file of a project.
fn sources(root: &camino::Utf8Path) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(root.join("entries"))
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_str()?.strip_suffix(".hel")?.to_string();
            Some((name, std::fs::read_to_string(e.path()).ok()?))
        })
        .collect();
    v.sort();
    v
}

#[test]
fn minimal_builds_under_both_profiles() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let srcs = sources(&root);
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    assert_eq!(r.errors, 0, "{:#?}", errors(&r, &f));
    assert_eq!(r.pages, srcs.len() + 1, "entries plus the bibliography item");
    let r = f.build(Some("public"));
    // `helia.html` is refused under public.
    let codes: Vec<&str> = r.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.diagnostic.code.as_ref()).collect();
    assert!(!codes.is_empty() && codes.iter().all(|c| *c == "E-HTML-DISALLOWED"), "{:#?}", errors(&r, &f));
    // Every public entry has a page.
    for (id, s) in &srcs {
        if s.contains("visibility: \"public\"") {
            assert!(root.join(format!("output/public/{id}.html")).is_file(), "{id}");
        }
    }
    assert!(root.join("output/public/knuth84.html").is_file());
    let html_user = srcs.iter().find(|(_, s)| s.contains("helia.html(\"aside\""));
    if let Some((id, _)) = html_user {
        let public = std::fs::read_to_string(root.join(format!("output/public/{id}.html"))).unwrap();
        assert!(!public.contains("<aside"), "raw HTML not emitted under public");
        let private = std::fs::read_to_string(root.join(format!("output/private/{id}.html"))).unwrap();
        assert!(private.contains("<aside"), "raw HTML allowed under private");
    }
    // Citations render through hayagriva and link to the virtual entry.
    for (id, s) in &srcs {
        if s.contains("cite(\"knuth84\"") || s.contains("@knuth84") {
            let page = std::fs::read_to_string(root.join(format!("output/private/{id}.html"))).unwrap();
            assert!(page.contains("helia-cite") && page.contains("knuth84.html"), "{id}");
        }
    }
    // The virtual reference entry gets the reference layout, with backlinks.
    let r = std::fs::read_to_string(root.join("output/private/knuth84.html")).unwrap();
    assert!(r.contains("helia-backlinks") && r.contains("helia-bib"), "{r}");
    // Widget scripts only on pages that mount widgets.
    for (id, _) in &srcs {
        let page = std::fs::read_to_string(root.join(format!("output/private/{id}.html"))).unwrap();
        assert_eq!(page.contains("data-widget="), page.contains("widgets/runtime.js"), "{id}");
    }
}

#[test]
fn visibility_filters_pages_and_links() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let p = root.join("entries/min-0003.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    assert!(s.contains("visibility: \"public\""));
    std::fs::write(&p, s.replace("visibility: \"public\"", "visibility: \"private\"")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(!root.join("output/public/min-0003.html").exists());
    let facts: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("output/public/facts.json")).unwrap()).unwrap();
    let own = facts["facts"].as_array().unwrap().iter().filter(|f| f["args"][0]["v"] == "min-0003").count();
    assert_eq!(own, 0, "hidden entries' facts are not published");
    let graph: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("output/public/graph.json")).unwrap()).unwrap();
    assert!(graph["nodes"].as_array().unwrap().iter().all(|n| n["id"] != "min-0003"));
    f.build(Some("private"));
    assert!(root.join("output/private/min-0003.html").exists());
}

#[test]
fn base_and_kinds_fixtures_build() {
    helia_testing::pin_time();
    // The base externs run their helper scripts in fake mode (base/README.md).
    let _tools = crate::tools::fake();
    for fixture in ["base", "kinds"] {
        let (_t, root) = helia_testing::temp_fixture(fixture);
        let mut f = Project::open_with(&root, opts()).unwrap();
        let r = f.build(None);
        let errs = errors(&r, &f);
        assert!(errs.is_empty(), "{fixture}: {errs:#?}");
        assert!(r.pages > 0, "{fixture}");
        let c = f.check(false);
        let cerrs: Vec<_> = c.diagnostics.iter().filter(|d| d.is_error()).collect();
        assert!(cerrs.is_empty(), "{fixture} check: {cerrs:#?}");
    }
}

#[test]
fn duplicate_ids_and_import_cycles_are_reported() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::create_dir_all(root.join("entries/sub")).unwrap();
    std::fs::write(root.join("entries/sub/min-0005.hel"), "#helia.meta(title: [Dup])\n").unwrap();
    std::fs::write(root.join("entries/cyc-a.hel"), "#import \"cyc-b\": b\n#let a = 1\n").unwrap();
    std::fs::write(root.join("entries/cyc-b.hel"), "#import \"cyc-a\": a\n#let b = 2\n").unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let c = f.check(false);
    let dup: Vec<_> = c.diagnostics.iter().filter(|d| d.diagnostic.code == "E-DUPLICATE-ID").collect();
    assert_eq!(dup.len(), 1, "{:#?}", c.diagnostics);
    assert_eq!(dup[0].path.as_deref(), Some("entries/sub/min-0005.hel"));
    let cyc: Vec<_> = c.diagnostics.iter().filter(|d| d.diagnostic.code == "E-IMPORT-CYCLE").collect();
    assert_eq!(cyc.len(), 2, "{:#?}", c.diagnostics);
    assert!(cyc[0].diagnostic.message.contains("cyc-a -> cyc-b -> cyc-a"), "{}", cyc[0].diagnostic.message);
    assert!(cyc.iter().all(|d| d.diagnostic.span.is_some()));
}

#[test]
fn bibliography_key_collision() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/knuth84.hel"), "#helia.meta(title: [Not a reference])\n").unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let c = f.check(false);
    assert!(c.diagnostics.iter().any(|d| d.diagnostic.code == "E-ID-COLLISION"), "{:#?}", c.diagnostics);
}

#[test]
fn pretty_urls_and_feed() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let cfg = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), cfg + "\n[build]\npretty-urls = true\nfeed = true\n").unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    assert_eq!(r.errors, 0);
    let out = root.join("output/private");
    assert!(out.join("min-0001/index.html").is_file());
    assert!(out.join("min-0001/facts.json").is_file());
    let page = std::fs::read_to_string(out.join("min-0002/index.html")).unwrap();
    assert!(page.contains("href=\"/min-0001/\""), "absolute pretty URLs");
    assert!(page.contains("href=\"/helia/theme.css\""));
    let feed = std::fs::read_to_string(out.join("feed.json")).unwrap();
    assert!(feed.contains("\"items\"") && feed.contains("/min-0001/\""), "{feed}");
}

#[test]
fn preview_and_api_surface() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let mut f = Project::open_with(&root, opts()).unwrap();
    let id = helia_core::EntryId::new("min-0002");
    let html = f.render_entry(&id, None).unwrap();
    assert!(html.contains("helia-transclusion") && !html.contains("<html"), "body only");
    let srcs = sources(&root);
    let linkers: Vec<helia_core::EntryId> = srcs
        .iter()
        .filter(|(_, s)| s.contains("@min-0001") || s.contains("link(\"min-0001\""))
        .map(|(i, _)| helia_core::EntryId::new(i))
        .collect();
    assert_eq!(f.backlinks(&helia_core::EntryId::new("min-0001")), linkers);
    let facts = f.entry_facts(&id).unwrap();
    assert!(facts.iter().any(|x| x.relation.as_str() == "kind"));
    let kinds = f.kinds();
    let recipe = kinds.iter().find(|k| k.name == "recipe").unwrap();
    assert_eq!(recipe.defined_in.as_ref().map(|d| d.as_str()), Some("min-0003"));
    assert!(kinds.iter().any(|k| k.name == "todo" && k.skeletons.contains_key("with-due")));
    let list = f.entries_list(
        &helia_build::ListFilter { tag: Some("fixture".into()), ..Default::default() },
        helia_build::SortKey::Title,
    );
    let mut ids: Vec<String> = list.iter().map(|e| e.id.to_string()).collect();
    ids.sort();
    let expected: Vec<String> =
        srcs.iter().filter(|(_, s)| s.contains("\"fixture\"")).map(|(i, _)| i.clone()).collect();
    assert_eq!(ids, expected);
    assert!(list.iter().all(|e| e.path.as_deref() == Some(&format!("entries/{}.hel", e.id))));
    let link = f.link_resolve("min-0001:intro", None);
    assert_eq!(link["exists"], true);
    assert_eq!(link["label_exists"], true);
    let st = f.status();
    assert_eq!(st.entries, srcs.len());
    assert_eq!(st.bibliography_entries, 1);
    let v = f.entry_get(&id).unwrap();
    assert!(v["source"].as_str().unwrap().contains("#show: recipe"));
}

#[test]
fn converted_real_forest_builds() {
    helia_testing::pin_time();
    let src = helia_testing::fixture_dir("forest-real");
    if !src.join("helia.toml").is_file() {
        eprintln!("fixtures/forest-real not present; skipping");
        return;
    }
    let (_t, root) = helia_testing::temp_fixture("forest-real");
    let mut f = Project::open_with(&root, opts()).unwrap();
    let t = std::time::Instant::now();
    let r = f.build(None);
    let mut by_code: std::collections::BTreeMap<String, usize> = Default::default();
    for d in r.diagnostics.iter().filter(|d| d.is_error()) {
        *by_code.entry(d.diagnostic.code.to_string()).or_default() += 1;
    }
    println!(
        "forest-real: {} entries, {} pages, {} errors, {} warnings in {:.0} ms; errors by code: {by_code:?}",
        r.entries,
        r.pages,
        r.errors,
        r.warnings,
        t.elapsed().as_secs_f64() * 1e3
    );
    for d in r.diagnostics.iter().filter(|d| d.is_error()).take(15) {
        println!("{}", f.render_diagnostic(d));
    }
    assert!(r.pages > 0);
}

#[test]
fn strict_check_after_build_in_one_process() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let p = root.join("entries/min-0005.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, s.replace("visibility: \"public\"", "visibility: \"public\", flavour: \"odd\"")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    assert_eq!(f.build(Some("private")).warnings, 0);
    let c = f.check(true);
    assert!(c.failed && c.diagnostics.iter().any(|d| d.diagnostic.code == "W-UNKNOWN-FIELD"), "{:#?}", c.diagnostics);
    assert_eq!(f.check(false).warnings, 0);
    assert_eq!(f.build(Some("private")).warnings, 0);
}

#[test]
fn build_pdf_exports_marked_kinds() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(
        root.join("entries/min-pdfk.hel"),
        "#let paper = helia.kind(name: \"paper\", pdf: (export: true))\n#helia.meta(title: [Kinds], visibility: \"public\")\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/min-pdfe.hel"),
        "#import \"min-pdfk\": paper\n#show: paper\n#helia.meta(title: [A paper], visibility: \"public\")\n\n= Introduction\n\nSome text with $x^2$.\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build_with(Some("private"), &helia_build::BuildOptions { pdf: true, ..Default::default() });
    assert_eq!(r.errors, 0, "{:#?}", errors(&r, &f));
    let pdf = std::fs::read(root.join("output/private/min-pdfe.pdf")).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    assert!(!root.join("output/private/min-0001.pdf").exists(), "only kinds with pdf.export");
    // A later build without --pdf removes it (it is no longer produced).
    f.build(Some("private"));
    assert!(!root.join("output/private/min-pdfe.pdf").exists());
}
