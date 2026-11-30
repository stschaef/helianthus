//! Configuration (`docs/manual/configuration.md`): every key is shown to
//! have an effect. Test IDs: `S11-NN`.

use std::time::{Duration, Instant};

use helia_conformance::*;

const PUBLIC: &str = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n";

fn cfg(extra: &str) -> String {
    format!("{PUBLIC}{extra}")
}

/// Recursively copy a directory.
fn copy_dir(from: &Utf8Path, to: &Utf8Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in from.read_dir_utf8().unwrap().flatten() {
        let p = e.path();
        let dst = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(p, &dst);
        } else {
            std::fs::copy(p, &dst).unwrap();
        }
    }
}

// ------------------------------------------------------------------ file

/// S11-01 / Mconfig-01: every key has a default, so an empty file (and a
/// missing file) is valid: the built-in profile writes every entry to
/// `output/`.
#[test]
fn s11_01_empty_and_missing_config_are_valid() {
    let t = TestProject::new().config("").entry("helia-0001", "#helia.meta(title: [One])\n").build();
    let (run, d) = t.check_with(&[]);
    run.ok();
    d.assert_no_errors();
    t.build(&[]).ok();
    assert!(t.exists("output/helia-0001.html"), "{:?}", t.list("output"));
    // Default visibility is `private`.
    assert!(t.sidecar_facts("output", "helia-0001").has("visibility", &["helia-0001", "private"]));
    // Default id-prefix is `helia`.
    let r = t.helia(&["new", "--kind", "note"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "helia-0002");
    // A missing file means defaults for the library (the CLI, however,
    // locates the project root by its helia.toml and refuses without one).
    let t = TestProject::new().no_config().entry("helia-0001", "#helia.meta(title: [One])\n").build();
    let mut f = t.open();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    assert!(t.exists("output/helia-0001.html"));
    assert_eq!(t.helia(&["build"]).code, 2, "the CLI needs a helia.toml to find the root");
}

/// S11-02 / Mconfig-02: a malformed `helia.toml` (bad syntax, or a value of
/// the wrong type) is `E-CONFIG`, and commands fail.
#[test]
fn s11_02_malformed_config_is_e_config() {
    for bad in ["[project\n", "[project]\nentries = 3\n", "[serve]\nport = \"high\"\n"] {
        let t = TestProject::new().config(bad).entry("t-0001", "#helia.meta(title: [One])\n").build();
        for cmd in [&["build"][..], &["check"][..]] {
            let r = t.helia(cmd);
            assert_ne!(r.code, 0, "{bad:?} {cmd:?}: {r:?}");
            assert!(r.stderr.contains("E-CONFIG"), "{bad:?} {cmd:?}: {r:?}");
        }
        assert!(!t.exists("output"));
    }
}

/// S11-02: a configuration broken while a project is resident is reported as
/// `E-CONFIG` (the project keeps its last good configuration).
#[test]
fn s11_02_config_broken_while_resident() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n").build();
    let mut f = t.open();
    assert_eq!(f.build(None).errors, 0);
    t.write("helia.toml", "[project\n");
    f.apply_changes(&[t.path("helia.toml")]);
    let r = f.build(None);
    assert!(r.diagnostics.iter().any(|d| d.diagnostic.code == "E-CONFIG"), "{:#?}", r.diagnostics);
}

// ------------------------------------------------------------------ [project]

/// S11-03 / Mconfig-03: `[project] entries` lists several roots, each scanned
/// recursively for `.hel` files; directories outside the roots are ignored.
#[test]
fn s11_03_entries_multiple_recursive_roots() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nentries = [\"notes\", \"journal/entries\"]\n"))
        .file("notes/t-0001.hel", "#helia.meta(title: [One])\n")
        .file("notes/deep/er/t-0002.hel", "#helia.meta(title: [Two])\n")
        .file("journal/entries/2026/t-0003.hel", "#helia.meta(title: [Three])\n")
        .entry("t-0004", "#helia.meta(title: [Not scanned: entries/ is not a root])\n")
        .build();
    t.build(&[]).ok();
    let out = t.list("output");
    for id in ["t-0001", "t-0002", "t-0003"] {
        assert!(out.contains(&format!("{id}.html")), "{id}: {out:?}");
    }
    assert!(!out.contains(&"t-0004.html".to_string()), "{out:?}");
    // `helia new` writes into the first root.
    let r = t.helia(&["new", "--kind", "note", "--print-path"]);
    r.ok();
    // (entries/t-0004.hel is not under a root, so it does not count.)
    assert_eq!(Utf8Path::new(r.stdout.trim()), t.path("notes/t-0004.hel"));
}

/// S11-04 / Mconfig-04: `[project] assets` are the asset roots searched by
/// `helia.asset(name)` (several roots; default `assets`).
#[test]
fn s11_04_assets_roots() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nassets = [\"img\", \"static/files\"]\n"))
        .file("img/a.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .file("static/files/b.txt", "bee")
        .file("assets/c.txt", "not a root any more")
        .entry("t-0001", "#helia.meta(title: [One])\n#let a = helia.asset(\"a.svg\")\n#let b = helia.asset(\"b.txt\")\nA=#a.size B=#b.size END\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n#let c = helia.asset(\"c.txt\")\n")
        .build();
    let d = t.check();
    d.expect_at("E-ASSET", "error", "t-0002", &t.read("entries/t-0002.hel"), "helia.asset(\"c.txt\")");
    assert!(!d.0.iter().any(|x| x.code == "E-ASSET" && x.entry.as_deref() == Some("t-0001")), "{d:#?}");
    t.build(&[]);
    let text = html_text(&t.read("output/t-0001.html"));
    assert!(text.contains("A=41 B=3 END"), "{text}");
}

/// S11-05 / Mconfig-05: `[project] store` relocates the content-addressed
/// store.
#[test]
fn s11_05_store_location() {
    let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><g/></svg>";
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nstore = \"vault/objs\"\n"))
        .file("assets/p.svg", bytes)
        .entry("t-0001", "#helia.meta(title: [One])\n\n#image(\"p.svg\", alt: \"p\")\n")
        .build();
    t.build(&[]).ok();
    let hex = helia_core::Hash::of(bytes).to_hex();
    assert!(t.exists(&format!("vault/objs/objects/{}/{}", &hex[..2], &hex[2..])), "{:?}", t.list("vault"));
    assert!(!t.exists(".store"), "default store not created");
}

/// S11-06 / Mconfig-06: `[project] base-url` is used in feeds (RSS item
/// links) ...
#[test]
fn s11_06_base_url_in_feed() {
    let t = TestProject::new()
        .config(
            &cfg("[build]\nfeed = true\n")
                .replace("[project]\n", "[project]\nbase-url = \"https://example.net/site/\"\n"),
        )
        .entry("t-0001", "#helia.meta(title: [Dated], date: \"2026-01-01\")\n")
        .build();
    t.build(&[]).ok();
    let feed = t.read_json("output/feed.json");
    assert_eq!(feed["items"][0]["url"], "https://example.net/site/t-0001.html", "{feed}");
    assert_eq!(feed["home_page_url"], "https://example.net/site/", "{feed}");
    assert_eq!(feed["feed_url"], "https://example.net/site/feed.json", "{feed}");
}

/// S11-06 / Mconfig-06: ... and in PDF links to other entries.
#[test]
fn s11_06_base_url_in_pdf_links() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nbase-url = \"https://example.net/site\"\n"))
        .entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    let out = t.path("one.pdf");
    t.helia(&["pdf", "t-0001", "--out", out.as_str()]).ok();
    let bytes = std::fs::read(&out).unwrap();
    assert!(count(&String::from_utf8_lossy(&bytes), "https://example.net/site/t-0002.html") >= 1);
}

/// S11-07 / Mconfig-07: `[project] default-visibility` is the visibility of
/// entries that do not set one (default `private`), which profiles filter.
#[test]
fn s11_07_default_visibility() {
    let profiles = "[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out\"\n";
    let mk = |vis: Option<&str>| {
        let head = match vis {
            Some(v) => format!("[project]\nid-prefix = \"t\"\ndefault-visibility = \"{v}\"\n"),
            None => "[project]\nid-prefix = \"t\"\n".to_string(),
        };
        TestProject::new()
            .config(&format!("{head}{profiles}"))
            .entry("t-0001", "#helia.meta(title: [Unset])\n")
            .entry("t-0002", "#helia.meta(title: [Explicit], visibility: \"public\")\n")
            .build()
    };
    let t = mk(None);
    t.build(&["--profile", "public"]).ok();
    assert_eq!(t.list("out").iter().filter(|p| p.ends_with(".html")).collect::<Vec<_>>(), vec!["t-0002.html"]);
    let t = mk(Some("public"));
    t.build(&["--profile", "public"]).ok();
    assert!(t.exists("out/t-0001.html"));
    let t = mk(Some("draft"));
    t.build(&["--profile", "public"]).ok();
    assert!(!t.exists("out/t-0001.html"));
    t.build(&[]).ok();
    assert!(t.sidecar_facts("output", "t-0001").has("visibility", &["t-0001", "draft"]));
}

/// S11-08 / Mconfig-08: `[project] bibliography` lists BibTeX and hayagriva
/// YAML files; each item becomes a `reference` entry.
#[test]
fn s11_08_bibliography_bibtex_and_yaml() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nbibliography = [\"refs/a.bib\", \"refs/b.yml\"]\n"))
        .file(
            "refs/a.bib",
            "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n",
        )
        .file(
            "refs/b.yml",
            "lamport78:\n  type: article\n  title: Time, Clocks\n  author: Lamport, Leslie\n  date: 1978\n",
        )
        .entry("t-0001", "#helia.meta(title: [Cites])\n\n@knuth84 and @lamport78.\n")
        .build();
    t.check().assert_no_errors();
    t.build(&[]).ok();
    for id in ["knuth84", "lamport78"] {
        assert!(t.exists(&format!("output/{id}.html")), "{id}");
        assert!(t.sidecar_facts("output", id).has("kind", &[id, "reference"]), "{id}");
    }
}

/// S11-09 / Mconfig-09: `[project] citation-style` is the CSL style of
/// citations and reference lists (default `ieee`).
#[test]
fn s11_09_citation_style() {
    let mk = |style: &str| {
        TestProject::new()
            .config(&cfg("").replace("[project]\n", &format!("[project]\nbibliography = [\"r.bib\"]\n{style}")))
            .file(
                "r.bib",
                "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n",
            )
            .entry("t-0001", "#helia.meta(title: [Cites])\n\nAs in @knuth84.\n")
            .build()
    };
    let t = mk("");
    t.build(&[]).ok();
    assert!(t.read("output/t-0001.html").contains(">[1]</a>"), "ieee by default");
    let t = mk("citation-style = \"apa\"\n");
    t.build(&[]).ok();
    let h = t.read("output/t-0001.html");
    assert!(h.contains("(Knuth, 1984)"), "{h}");
    assert!(!h.contains(">[1]</a>"));
}

/// S11-10 / Mconfig-10: `[project] author` fills `$AUTHOR` in skeletons.
#[test]
fn s11_10_author_fills_skeletons() {
    let t =
        TestProject::new().config(&cfg("").replace("[project]\n", "[project]\nauthor = \"Ada Lovelace\"\n")).build();
    let r = t.helia(&["new", "--kind", "definition", "--title", "Thing", "--print-path"]);
    r.ok();
    let src = std::fs::read_to_string(r.stdout.trim()).unwrap();
    assert!(src.contains("Ada Lovelace"), "{src}");
    assert!(!src.contains("$AUTHOR"), "{src}");
}

/// S11-11 / Mconfig-11: `[project] base` points at another base library
/// directory; a project-local `base/` takes precedence.
#[test]
fn s11_11_base_override_and_local_precedence() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nbase = \"vendor/base\"\n"))
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .build();
    copy_dir(&base_dir(), &t.path("vendor/base"));
    let css = t.read("vendor/base/theme/theme.css");
    t.write("vendor/base/theme/theme.css", format!("/* VENDOR-BASE-MARK */\n{css}"));
    t.build(&[]).ok();
    assert!(t.read("output/helia/theme.css").contains("VENDOR-BASE-MARK"));
    // A project-local base/ overrides file by file.
    t.write("base/theme/theme.css", format!("/* LOCAL-BASE-MARK */\n{css}"));
    t.build(&[]).ok();
    let out = t.read("output/helia/theme.css");
    assert!(out.contains("LOCAL-BASE-MARK") && !out.contains("VENDOR-BASE-MARK"), "{}", &out[..200.min(out.len())]);
}

/// S11-11: `[project] base` also supplies base entries (kinds): a kind
/// redefined in the configured base is the one used.
#[test]
fn s11_11_base_override_supplies_kinds() {
    let t = TestProject::new()
        .config(&cfg("").replace("[project]\n", "[project]\nbase = \"vendor/base\"\n"))
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Do], status: \"pending\")\n")
        .build();
    copy_dir(&base_dir(), &t.path("vendor/base"));
    let todo = t.read("vendor/base/entries/todo.hel");
    let patched = todo.replacen("\"pending\", \"in-progress\"", "\"pending\", \"blocked\", \"in-progress\"", 1);
    assert_ne!(todo, patched, "fixture assumption: todo declares its status enum");
    t.write("vendor/base/entries/todo.hel", patched);
    t.write(
        "entries/t-0001.hel",
        "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Do], status: \"blocked\")\n",
    );
    t.check().assert_no_errors();
}

// ------------------------------------------------------------------ profiles

/// S11-12 / Mconfig-12: `[profiles.NAME] visibilities` and `output` select
/// what a build writes and where; `--profile NAME` selects one.
#[test]
fn s11_12_profile_visibilities_and_output() {
    let t = TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"site/pub\"\n[profiles.drafts]\nvisibilities = [\"public\", \"draft\"]\noutput = \"site/drafts\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [Pub], visibility: \"public\")\n")
        .entry("t-0002", "#helia.meta(title: [Draft], visibility: \"draft\")\n")
        .entry("t-0003", "#helia.meta(title: [Priv], visibility: \"private\")\n")
        .build();
    t.build(&["--profile", "public"]).ok();
    t.build(&["--profile", "drafts"]).ok();
    let pages = |d: &str| t.list(d).into_iter().filter(|p| p.ends_with(".html")).collect::<Vec<_>>();
    assert_eq!(pages("site/pub"), vec!["t-0001.html"]);
    assert_eq!(pages("site/drafts"), vec!["t-0001.html", "t-0002.html"]);
}

/// S11-13 / Mconfig-13: `[profiles.NAME] allow-html = false` makes
/// `helia.html` an error `E-HTML-DISALLOWED`; `true` (the default) allows it.
#[test]
fn s11_13_allow_html() {
    let src = "#helia.meta(title: [Raw])\n\n#helia.html(\"b\", (:), [bold words])\n";
    let t = TestProject::new()
        .config(&cfg(
            "[profiles.strict]\nallow-html = false\noutput = \"o-strict\"\n[profiles.loose]\noutput = \"o-loose\"\n",
        ))
        .entry("t-0001", src)
        .build();
    let (r, v) = t.build_json(&["--profile", "strict"]);
    r.code(1);
    let d = Diags::from_json(&v["diagnostics"]);
    d.expect_at("E-HTML-DISALLOWED", "error", "t-0001", src, "helia.html");
    let (r, _) = t.build_json(&["--profile", "loose"]);
    r.ok();
    assert!(t.read("o-loose/t-0001.html").contains("<b>bold words</b>"));
}

/// S11-14 / Mconfig-14: `unlink-hidden` (default `true`) renders links to
/// entries the profile does not write as plain text.
#[test]
fn s11_14_unlink_hidden_default_true() {
    let t = TestProject::new()
        .config(&cfg("[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out\"\n"))
        .entry("t-0001", "#helia.meta(title: [Pub])\n\nSee @t-0002 please.\n")
        .entry("t-0002", "#helia.meta(title: [Hidden], visibility: \"private\")\n")
        .build();
    // The link itself is `E-VISIBILITY`; what is written still names nothing hidden.
    t.build(&["--profile", "public"]).code(1);
    let h = t.read("out/t-0001.html");
    assert!(!h.contains("t-0002") && !h.contains("Hidden"), "{h}");
    assert!(html_text(&h).contains("See"), "{h}");
}

/// S11-14 / Mconfig-14: with `unlink-hidden = false`, links to entries the
/// profile does not write stay links.
#[test]
#[ignore = "NOT IMPLEMENTED: [profiles.NAME] unlink-hidden = false has no effect (Mconfig-14)"]
fn s11_14_unlink_hidden_false_keeps_links() {
    let t = TestProject::new()
        .config(&cfg("[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out\"\nunlink-hidden = false\n"))
        .entry("t-0001", "#helia.meta(title: [Pub])\n\nSee @t-0002 please.\n")
        .entry("t-0002", "#helia.meta(title: [Hidden], visibility: \"private\")\n")
        .build();
    t.build(&["--profile", "public"]).ok();
    let h = t.read("out/t-0001.html");
    assert!(h.contains("href=\"t-0002.html\""), "{h}");
}

/// S11-15 / Mconfig-15: default profile selection: `[build]
/// default-profile`, else `private` if defined, else a built-in profile
/// writing everything to `output/`.
#[test]
fn s11_15_default_profile_selection() {
    let profiles = "[profiles.public]\nvisibilities = [\"public\"]\noutput = \"o-public\"\n";
    let private = "[profiles.private]\noutput = \"o-private\"\n";
    let entries = |tf: TestProject| {
        tf.entry("t-0001", "#helia.meta(title: [Pub], visibility: \"public\")\n")
            .entry("t-0002", "#helia.meta(title: [Priv], visibility: \"private\")\n")
    };
    // default-profile wins.
    let t =
        entries(TestProject::new().config(&format!(
            "[project]\nid-prefix = \"t\"\n{profiles}{private}[build]\ndefault-profile = \"public\"\n"
        )))
        .build();
    let (_, v) = t.build_json(&[]);
    assert_eq!(v["profile"], "public");
    assert!(t.exists("o-public/t-0001.html") && !t.exists("o-private") && !t.exists("output"));
    // Else `private` if defined.
    let t = entries(TestProject::new().config(&format!("[project]\nid-prefix = \"t\"\n{profiles}{private}"))).build();
    let (_, v) = t.build_json(&[]);
    assert_eq!(v["profile"], "private");
    assert!(t.exists("o-private/t-0002.html") && !t.exists("o-public") && !t.exists("output"));
    // Else the built-in profile: everything to output/.
    let t = entries(TestProject::new().config(&format!("[project]\nid-prefix = \"t\"\n{profiles}"))).build();
    t.build(&[]).ok();
    assert!(t.exists("output/t-0001.html") && t.exists("output/t-0002.html") && !t.exists("o-public"));
    // --profile overrides.
    t.build(&["--profile", "public"]).ok();
    assert!(t.exists("o-public/t-0001.html") && !t.exists("o-public/t-0002.html"));
}

// ------------------------------------------------------------------ [build]

/// S11-16 / Mconfig-16: `[build] pretty-urls` writes `/<id>/` instead of
/// `/<id>.html` (layout and links).
#[test]
fn s11_16_pretty_urls() {
    let t = TestProject::new()
        .config(&cfg("[build]\npretty-urls = true\n"))
        .entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    t.build(&[]).ok();
    assert!(t.exists("output/t-0001/index.html") && t.exists("output/t-0001/facts.json"));
    assert!(!t.exists("output/t-0001.html"));
    assert!(t.read("output/t-0001/index.html").contains("href=\"/t-0002/\""));
    let g = t.read_json("output/graph.json");
    assert!(g["nodes"].as_array().unwrap().iter().any(|n| n["url"] == "/t-0001/"), "{g}");
}

/// S11-17 / Mconfig-17: `[build] feed` writes a JSON Feed 1.1 (default off;
/// `rss` is accepted as an older name of the key).
#[test]
fn s11_17_feed() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [Dated], date: \"2026-05-06\")\n").build();
    t.build(&[]).ok();
    assert!(!t.exists("output/feed.json"));
    t.write("helia.toml", cfg("[build]\nfeed = true\n"));
    t.build(&[]).ok();
    let feed = t.read_json("output/feed.json");
    assert_eq!(feed["version"], "https://jsonfeed.org/version/1.1", "{feed}");
    assert_eq!(feed["items"][0]["title"], "Dated", "{feed}");
    assert_eq!(feed["items"][0]["date_published"], "2026-05-06T00:00:00Z", "{feed}");
    assert!(!t.exists("output/rss.xml"));
    t.write("helia.toml", cfg("[build]\nrss = true\n"));
    t.build(&[]).ok();
    assert!(t.exists("output/feed.json"));
}

/// `[build] feed-digest`: one feed item per weekly reflection (`@base/weekly`),
/// holding the reflection and the entries dated after the previous one up to
/// its date (the first covers seven days); later entries wait, with
/// `W-FEED-REFLECTION` once the newest reflection is a week old.
#[test]
fn s11_17b_feed_digest_of_weekly_reflections() {
    let note = |t: &str, d: &str| format!("#helia.meta(title: [{t}], date: \"{d}\")\n\n{t} text.\n");
    let t = TestProject::new()
        .config(&cfg("[build]\nfeed = true\nfeed-digest = true\n"))
        .entry("t-0001", &note("Old", "2026-09-10"))
        .entry("t-0002", &note("Tensor", "2026-09-22"))
        .entry("t-0003", &note("Par", "2026-09-24"))
        .entry("t-0004", &note("Late", "2026-09-29"))
        .entry(
            "t-0005",
            "#import \"@base/weekly\": weekly\n#show: weekly\n#helia.meta(title: [Week one], date: \"2026-09-26\")\n\nMy reflection.\n",
        )
        .build();
    let r = t.helia_env(&["build"], &[("HELIA_TODAY", "2026-09-29")]);
    assert!(!r.stderr.contains("W-FEED-REFLECTION"), "{}", r.stderr);
    let feed = t.read_json("output/feed.json");
    let items = feed["items"].as_array().unwrap();
    assert_eq!(items.len(), 1, "{feed}");
    assert_eq!(items[0]["title"], "Week one");
    let html = items[0]["content_html"].as_str().unwrap();
    assert!(html.contains("My reflection.") && html.contains("Tensor text.") && html.contains("Par text."), "{html}");
    assert!(!html.contains("Old text.") && !html.contains("Late text."), "{html}");
    let page = t.read("output/t-0005.html");
    assert!(page.contains("Notes this week") && page.contains("t-0002.html"), "{page}");
    let r = t.helia_env(&["build"], &[("HELIA_TODAY", "2026-10-06")]);
    assert!(r.stderr.contains("W-FEED-REFLECTION") && r.stderr.contains("1 dated entry"), "{}", r.stderr);
}

// ------------------------------------------------------------------ [pdf], [theme]

/// S11-18 / Mconfig-18: `[pdf] preamble` names an entry whose exported
/// `preamble` (typst source) is printed before every export.
#[test]
fn s11_18_pdf_preamble() {
    let t = TestProject::new()
        .config(&cfg("[pdf]\npreamble = \"t-pre\"\n"))
        .entry(
            "t-pre",
            "#helia.meta(title: [Pre])\n#let preamble = \"#set document(keywords: (\\\"PREAMBLEMARK\\\",))\"\n",
        )
        .entry("t-0001", "#helia.meta(title: [One])\n\nBody.\n")
        .build();
    let out = t.path("a.pdf");
    t.helia(&["pdf", "t-0001", "--out", out.as_str()]).ok();
    assert!(String::from_utf8_lossy(&std::fs::read(&out).unwrap()).contains("PREAMBLEMARK"));
    // Without the key, no preamble.
    t.write("helia.toml", PUBLIC);
    t.helia(&["pdf", "t-0001", "--out", out.as_str()]).ok();
    assert!(!String::from_utf8_lossy(&std::fs::read(&out).unwrap()).contains("PREAMBLEMARK"));
}

/// S11-19 / Mconfig-19: `[theme] css` stylesheets are included after the
/// base theme (copied to the output and linked from every page).
#[test]
fn s11_19_theme_css() {
    let t = TestProject::new()
        .config(&cfg("[theme]\ncss = [\"theme/overrides.css\"]\n"))
        .file("theme/overrides.css", ":root { --helia-accent: #123456; }\n")
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .build();
    t.build(&[]).ok();
    assert_eq!(t.read("output/theme/overrides.css"), ":root { --helia-accent: #123456; }\n");
    let h = t.read("output/t-0001.html");
    let base = h.find("href=\"helia/theme.css\"").expect("base theme linked");
    let ours = h.find("href=\"theme/overrides.css\"").expect("override linked");
    assert!(base < ours, "overrides come after the base theme");
}

// ------------------------------------------------------------------ [externs]

fn bwrap_works() -> bool {
    std::process::Command::new("bwrap")
        .args(["--unshare-all", "--ro-bind", "/", "/", "true"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// S11-20 / Mconfig-20: `[externs] allow-network` lets externs that declare
/// `network: true` use the network (observable under the OS sandbox,
/// `HELIA_SANDBOX_STRICT=auto`: without it the sandbox unshares the network).
#[test]
fn s11_20_allow_network() {
    if !bwrap_works() {
        eprintln!("bwrap unavailable; skipping");
        return;
    }
    let host = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
    if host.lines().filter(|l| l.contains(':')).count() < 2 {
        eprintln!("host has no network interface besides lo; skipping");
        return;
    }
    let src = "#helia.meta(title: [Net])\n#let net = helia.extern(name: \"net\", args: (src: \"string\"), returns: \"text\",\n  run: (command: (\"fake-extern\", \"read:/proc/net/dev\"), read: (\"/proc\",), network: true, stdin: (src) => src, stdout: \"text\", timeout: 30))\nNET[#net(\"x\")]NET\n";
    let ifaces = |allow: bool| {
        let t = TestProject::new()
            .config(&cfg(&format!("[externs]\nallow-network = {allow}\n")))
            .entry("t-0001", src)
            .build();
        t.helia_env(&["build"], &[("HELIA_SANDBOX_STRICT", "auto")]).ok();
        let h = t.read("output/t-0001.html");
        let seg = h.split("NET[").nth(1).and_then(|s| s.split("]NET").next()).unwrap_or_else(|| panic!("{h}"));
        // Interface lines of /proc/net/dev: `  name: counters...`.
        // Text results keep their line breaks (`<br>` in HTML).
        seg.split("<br>")
            .flat_map(str::lines)
            .filter(|l| {
                l.split_once(':').is_some_and(|(name, _)| {
                    let n = name.trim();
                    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
                })
            })
            .count()
    };
    assert_eq!(ifaces(false), 1, "only lo without allow-network");
    assert!(ifaces(true) >= 2, "host interfaces with allow-network");
}

/// S11-21 / Mconfig-21: `[externs] concurrency` is the default per-extern
/// concurrency limit (1 serializes the runs; 4 runs them in parallel).
#[test]
fn s11_21_extern_concurrency() {
    let src = "#helia.meta(title: [Slow])\n#let slow = helia.extern(name: \"slow\", args: (src: \"string\"), returns: \"svg\",\n  run: (command: (\"fake-extern\", \"sleep:600\"), stdin: (src) => src, stdout: \"svg\", timeout: 30))\n#slow(\"a\") #slow(\"b\") #slow(\"c\")\n";
    let time = |n: usize| {
        let t =
            TestProject::new().config(&cfg(&format!("[externs]\nconcurrency = {n}\n"))).entry("t-0001", src).build();
        let mut f = t.open();
        let t0 = Instant::now();
        let r = f.build(None);
        let el = t0.elapsed();
        assert_eq!(r.externs_run, 3, "{:#?}", r.diagnostics);
        el
    };
    let serial = time(1);
    let parallel = time(4);
    assert!(serial >= Duration::from_millis(1800), "concurrency = 1 serializes: {serial:?}");
    assert!(parallel < Duration::from_millis(1700), "concurrency = 4 overlaps: {parallel:?}");
}

// ------------------------------------------------------------------ [captures], [highlight]

/// S11-22 / Mconfig-22: `[captures] forge-url` maps a capture source (as
/// written) to a URL template with `{commit}`, `{path}`, `{start}`, `{end}`,
/// used for the capture's `url`.
#[test]
fn s11_22_forge_url() {
    let t = TestProject::new()
        .config(&cfg("[captures]\nforge-url = { \"code\" = \"https://forge.example/r/blob/{commit}/{path}#L{start}-L{end}\" }\n"))
        .file("code/src/a.txt", "one\ntwo\nthree\n")
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let c = helia.capture(\"code\", \"src/a.txt\", lines: (2, 3))\nURL=#c.url END\n")
        .build();
    t.build(&[]).ok();
    let text = html_text(&t.read("output/t-0001.html"));
    assert!(text.contains("URL=https://forge.example/r/blob/HEAD/src/a.txt#L2-L3 END"), "{text}");
}

/// S11-23 / Mconfig-23: `[highlight] tree-sitter` refines highlighting with
/// the bundled tree-sitter grammar (Agda binders become parameters).
#[test]
fn s11_23_highlight_tree_sitter() {
    let sample = std::fs::read_to_string(workspace_root().join("fixtures/highlight/sample.agda")).unwrap();
    let src = format!("#helia.meta(title: [Agda])\n\n````agda\n{sample}````\n");
    let t = TestProject::new().entry("t-0001", &src).build();
    t.build(&[]).ok();
    assert_eq!(count(&t.read("output/t-0001.html"), "hl-parameter"), 0);
    t.write("helia.toml", cfg("[highlight]\ntree-sitter = [\"agda\"]\n"));
    t.build(&[]).ok();
    assert!(count(&t.read("output/t-0001.html"), "hl-parameter") > 0);
}

// ------------------------------------------------------------------ [serve]

/// S11-24 / Mconfig-24: `[serve] port` is the port of `helia serve` (when no
/// `--port` is given).
#[test]
fn s11_24_serve_port() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let t = TestProject::new()
        .config(&cfg(&format!("[serve]\nport = {port}\n")))
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .build();
    let mut c = t.cmd(&["serve", "--print-json"]);
    c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = c.spawn().unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        use std::io::BufRead;
        for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            let _ = tx.send(l);
        }
    });
    let t0 = Instant::now();
    let mut url = None;
    while url.is_none() && t0.elapsed() < Duration::from_secs(60) {
        if let Ok(l) = rx.recv_timeout(Duration::from_secs(60))
            && let Ok(v) = serde_json::from_str::<Value>(&l)
            && v["event"] == "serving"
        {
            url = v["url"].as_str().map(str::to_string);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let url = url.expect("serving event");
    assert!(url.contains(&format!(":{port}")), "{url}");
}

// ------------------------------------------------------------------ invalidation

/// A resident project for the S11-25 tests: a citing entry, a capturing
/// entry, an Agda entry and a plain entry. Returns the project after one
/// build (events drained).
fn s25_project(extra: &str) -> (TempProject, helia_build::Project) {
    let head = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"r.bib\"]\n";
    let t = TestProject::new()
        .config(&format!("{head}{extra}"))
        .file(
            "r.bib",
            "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n",
        )
        .file("code/a.txt", "x\ny\n")
        .entry("t-cite", "#helia.meta(title: [Cites])\n\nAs in @knuth84.\n")
        .entry("t-cap", "#helia.meta(title: [Cap])\n#let c = helia.capture(\"code\", \"a.txt\")\nURL=#c.url END\n")
        .entry("t-agda", "#helia.meta(title: [Agda])\n\n````agda\nf : (n : Nat) → Nat\nf n = n\n````\n")
        .entry("t-plain", "#helia.meta(title: [Plain])\n\nNothing configurable here.\n")
        .build();
    let mut f = t.open();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    events(&f);
    (t, f)
}

/// Rewrite helia.toml, rebuild, return the re-rendered (non-base) IDs.
fn s25_change(t: &TempProject, f: &mut helia_build::Project, toml: &str) -> Vec<String> {
    t.write("helia.toml", toml);
    f.apply_changes(&[t.path("helia.toml")]);
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    events_of(&events(f), "render")
}

const S25_HEAD: &str = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"r.bib\"]\n";

/// S11-25 / Mconfig-25: configuration is an input to the build graph;
/// changing a key invalidates what depends on it, not everything:
/// `citation-style` re-renders only citing entries and references.
#[test]
fn s11_25_citation_style_change_rerenders_citers_only() {
    let (t, mut f) = s25_project("");
    assert_eq!(s25_change(&t, &mut f, &format!("{S25_HEAD}citation-style = \"apa\"\n")), vec!["knuth84", "t-cite"]);
    assert!(t.read("output/t-cite.html").contains("(Knuth, 1984)"));
}

/// S11-25: `[captures] forge-url` re-renders only capturing entries, and
/// the resident result equals a clean build.
#[test]
fn s11_25_forge_url_change_rerenders_capturers_only() {
    let (t, mut f) = s25_project("");
    let toml = format!("{S25_HEAD}[captures]\nforge-url = {{ \"code\" = \"https://f.example/{{path}}\" }}\n");
    let rendered = s25_change(&t, &mut f, &toml);
    assert!(t.read("output/t-cap.html").contains("https://f.example/a.txt"), "stale url after a config change");
    assert_eq!(rendered, vec!["t-cap"]);
}

/// S11-25: `[highlight] tree-sitter` re-renders only entries with code in
/// the affected language, and the resident result equals a clean build.
#[test]
fn s11_25_tree_sitter_change_rerenders_agda_entries_only() {
    let (t, mut f) = s25_project("");
    let rendered = s25_change(&t, &mut f, &format!("{S25_HEAD}[highlight]\ntree-sitter = [\"agda\"]\n"));
    assert!(t.read("output/t-agda.html").contains("hl-parameter"), "stale highlighting after a config change");
    assert_eq!(rendered, vec!["t-agda"]);
}

/// S11-25: keys no page reads (`author`, `id-prefix`, `[serve]`,
/// `[externs] concurrency`) re-render nothing.
#[test]
fn s11_25_unread_keys_rerender_nothing() {
    let (t, mut f) = s25_project("");
    let none: Vec<String> = vec![];
    assert_eq!(s25_change(&t, &mut f, &format!("{S25_HEAD}author = \"Someone\"\n")), none);
    let head2 = S25_HEAD.replace("id-prefix = \"t\"", "id-prefix = \"zz\"");
    assert_eq!(s25_change(&t, &mut f, &format!("{head2}author = \"Someone\"\n")), none);
    assert_eq!(
        s25_change(&t, &mut f, &format!("{head2}author = \"Someone\"\n[serve]\nport = 9999\nedit-command = \"x\"\n")),
        none
    );
}

/// Mconfig-26: `[serve] edit-command`: the served site runs it to open an
/// entry in the editor (`{path}`, `{line}` substituted).
#[test]
#[ignore = "NOT IMPLEMENTED: [serve] edit-command is parsed but never used by helia serve (Mconfig-26)"]
fn mconfig_26_serve_edit_command() {
    // No endpoint or page hook exists that could run the command; the key
    // is read by nothing but the configuration parser.
    let t = TestProject::new()
        .config(&cfg("[serve]\nedit-command = \"touch EDITED-{line}\"\n"))
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .build();
    let s = t.serve(&[]);
    let page = http(&s.addr(), "GET", "/t-0001.html", &[], "");
    assert!(page.body.contains("edit"), "no edit affordance on served pages");
}

/// Every file under a directory with its bytes.
fn tree(dir: &Utf8Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut m = std::collections::BTreeMap::new();
    fn walk(root: &Utf8Path, d: &Utf8Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for e in d.read_dir_utf8().unwrap().flatten() {
            let p = e.path().to_owned();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().to_string(), std::fs::read(&p).unwrap());
            }
        }
    }
    walk(dir, dir, &mut m);
    m
}

/// S11-25 / S10-16: after each configuration change, a resident project's
/// output equals a clean build with that configuration (theme css,
/// default-visibility, base-url + feed, pretty-urls, citation-style,
/// allow-html, id-prefix).
#[test]
fn s11_25_resident_config_changes_equal_clean_builds() {
    let head = "[project]\nid-prefix = \"t\"\nbibliography = [\"r.bib\"]\n";
    let configs = [
        format!("{head}default-visibility = \"public\"\n"),
        format!("{head}default-visibility = \"public\"\n[theme]\ncss = [\"t.css\"]\n"),
        format!("{head}default-visibility = \"draft\"\n[theme]\ncss = [\"t.css\"]\n"),
        format!("{head}default-visibility = \"draft\"\nbase-url = \"https://x.example\"\n[build]\nfeed = true\n"),
        format!(
            "{head}default-visibility = \"draft\"\nbase-url = \"https://y.example\"\n[build]\nfeed = true\npretty-urls = true\n"
        ),
        format!("{head}default-visibility = \"draft\"\ncitation-style = \"apa\"\n[build]\npretty-urls = true\n"),
        format!(
            "{head}default-visibility = \"draft\"\ncitation-style = \"apa\"\n[profiles.p]\nallow-html = false\noutput = \"output\"\n[build]\ndefault-profile = \"p\"\n"
        ),
        format!("{}default-visibility = \"public\"\n", head.replace("\"t\"", "\"q\"")),
    ];
    let mk = |toml: &str| {
        TestProject::new()
            .config(toml)
            .file("t.css", "body { color: red; }\n")
            .file("r.bib", "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n")
            .entry("t-0001", "#helia.meta(title: [One], date: \"2026-01-01\")\n\nSee @t-0002 and @knuth84.\n")
            .entry("t-0002", "#helia.meta(title: [Two], visibility: \"public\", date: \"2026-02-02\")\n\n#helia.html(\"b\", (:), [raw])\n")
            .build()
    };
    let t = mk(&configs[0]);
    let mut f = t.open();
    f.build(None);
    for toml in &configs[1..] {
        t.write("helia.toml", toml);
        f.apply_changes(&[t.path("helia.toml")]);
        let _ = f.build(None);
        let clean = mk(toml);
        let _ = clean.build(&[]);
        let (a, b) = (tree(&t.path("output")), tree(&clean.path("output")));
        assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>(), "file lists differ after\n{toml}");
        for (k, v) in &a {
            assert!(
                v == &b[k],
                "{k} differs after\n{toml}\n--- resident\n{}\n--- clean\n{}",
                String::from_utf8_lossy(v),
                String::from_utf8_lossy(&b[k])
            );
        }
    }
}
