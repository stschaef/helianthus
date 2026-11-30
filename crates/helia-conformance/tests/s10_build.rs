//! Build model and incrementality scenarios as black-box conformance tests,
//! per `docs/manual/build.md` and the output/event claims of
//! `crates/helia-build/README.md`. Test IDs: `S10-NN`.
//!
//! The exhaustive exact-event-set incrementality suite is
//! `crates/helia-build/tests/incremental.rs` (fixture `fixtures/build/incr`);
//! these tests re-check each property on tiny purpose-written projects.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

/// Open in-process, build once (asserting no errors) and drain events.
fn open_built(t: &TempProject) -> helia_build::Project {
    let mut f = t.open();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    events(&f);
    f
}

/// Write a file and tell the project.
fn edit(t: &TempProject, f: &mut helia_build::Project, rel: &str, text: &str) {
    t.write(rel, text);
    f.apply_changes(&[t.path(rel)]);
}

/// Rebuild and return the (sorted, deduplicated) event keys.
fn rebuild(f: &mut helia_build::Project) -> Vec<String> {
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    events(f)
}

fn set(v: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = v.iter().map(|s| s.to_string()).collect();
    v.sort();
    v
}

/// Writes of non-global files (pages and sidecars), for comparisons.
fn writes(evs: &[String]) -> Vec<String> {
    events_of(evs, "write")
}

fn queries(evs: &[String]) -> usize {
    evs.iter().filter(|e| e.starts_with("query:")).count()
}

/// Every file under a directory with its bytes.
fn tree(dir: &Utf8Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Utf8Path, d: &Utf8Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in d.read_dir_utf8().unwrap().flatten() {
            let p = e.path().to_owned();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.insert(p.strip_prefix(root).unwrap().to_string(), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(dir, dir, &mut m);
    m
}

#[track_caller]
fn assert_same_tree(a: &Utf8Path, b: &Utf8Path) {
    let (ta, tb) = (tree(a), tree(b));
    assert_eq!(ta.keys().collect::<Vec<_>>(), tb.keys().collect::<Vec<_>>(), "file lists differ");
    for (k, v) in &ta {
        assert!(
            v == &tb[k],
            "{k} differs:\n--- a\n{}\n--- b\n{}",
            String::from_utf8_lossy(v),
            String::from_utf8_lossy(&tb[k])
        );
    }
}

/// A project exercising queries, tags, links, transclusion, imports, math,
/// an asset, a bibliography and a kind (used by the determinism tests).
fn rich_project() -> TestProject {
    TestProject::new()
        .config(
            "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"refs.bib\"]\n[build]\nfeed = true\n",
        )
        .file(
            "refs.bib",
            "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n@article{lamport, author = {Leslie Lamport}, title = {Time}, journal = {CACM}, year = {1978}}\n",
        )
        .file("assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"3\" fill=\"red\"/></svg>")
        .entry("t-macros", "#helia.meta(title: [Macros])\n#let greet(n) = [Hello, #n!]\n#let other(n) = emph(n)\n")
        .entry(
            "t-0001",
            "#import \"t-macros\": greet\n#helia.meta(title: [One], tags: (\"a\", \"b\"), date: \"2026-01-02\")\n\n#greet(\"x\") $x^2$ see @t-0002 and @knuth84.\n",
        )
        .entry(
            "t-0002",
            "#helia.meta(title: [Two], tags: (\"a\",), date: \"2026-03-04\")\n\n= Part <part>\n\n#image(\"pic.svg\", alt: \"pic\")\n\n#helia.transclude(\"t-0003\")\n",
        )
        .entry("t-0003", "#helia.meta(title: [Three], tags: (\"b\",))\n\nCites @lamport and @t-0002:part.\n")
        .entry(
            "t-0004",
            "#helia.meta(title: [Index])\n#let rows = helia.query(\"?X -: tag ?X \\\"a\\\" order by ?X\")\n#for r in rows [- #helia.link(r.X)\n]\n#let bs = helia.query(\"?X -: backlink ?X \\\"t-0002\\\" order by ?X\")\n#for r in bs [- back #helia.link(r.X)\n]\n",
        )
        .entry(
            "t-0005",
            "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Do it], status: \"pending\", due: \"2026-10-01\")\n\nA todo with #helia.link(\"t-0001\")[a link].\n",
        )
}

// ------------------------------------------------------------------ early cutoff

/// S10-01 / Mbuild-03 / T12-early-cutoff: re-saving a file with identical
/// contents re-executes only its parse.
#[test]
fn s10_01_identical_resave_reruns_only_parse() {
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One], tags: (\"a\",))\n\nText, see @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\n#helia.transclude(\"t-0001\")\n")
        .build();
    let mut f = open_built(&t);
    let src = t.read("entries/t-0001.hel");
    edit(&t, &mut f, "entries/t-0001.hel", &src);
    let ev = rebuild(&mut f);
    let ours: Vec<&String> = ev.iter().filter(|e| !e.contains(":@")).collect();
    assert_eq!(ours, vec!["parse:t-0001"], "{ev:?}");
}

/// S10-02 / Rbuild-05: every node hashes its output; downstream reruns only
/// when an input hash changed: editing text above a definition (not the
/// definition itself) re-elaborates the defining entry but none of its
/// importers (function values are hashed without spans).
#[test]
fn s10_02_early_cutoff_on_unchanged_definition_hash() {
    let t = TestProject::new()
        .entry("t-lib", "#helia.meta(title: [Lib])\n#let greet(n) = [Hello, #n!]\n")
        .entry("t-0001", "#import \"t-lib\": greet\n#helia.meta(title: [One])\n\n#greet(\"x\")\n")
        .build();
    let mut f = open_built(&t);
    edit(
        &t,
        &mut f,
        "entries/t-lib.hel",
        "// a new comment line\n#helia.meta(title: [Lib])\n\n#let greet(n) = [Hello, #n!]\n",
    );
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "elab1"), set(&["t-lib"]), "{ev:?}");
    assert!(!events_of(&ev, "elab2").contains(&"t-0001".to_string()), "{ev:?}");
    assert!(!events_of(&ev, "render").contains(&"t-0001".to_string()), "{ev:?}");
}

// ------------------------------------------------------------------ T12 scenarios

/// S10-03 / T12-prose: editing prose only re-elaborates and re-renders that
/// entry (its transcluders re-render); no facts or queries re-run.
#[test]
fn s10_03_prose_edit_touches_only_that_entry() {
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One], tags: (\"a\",))\n\nOld prose.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\n#helia.transclude(\"t-0001\")\n")
        .entry("t-0003", "#helia.meta(title: [Three])\n\nUnrelated, links @t-0001.\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-0001.hel", "#helia.meta(title: [One], tags: (\"a\",))\n\nNew prose.\n");
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "elab1"), set(&["t-0001"]));
    assert_eq!(events_of(&ev, "elab2"), set(&["t-0001"]));
    assert_eq!(events_of(&ev, "render"), set(&["t-0001", "t-0002"]));
    // Pages, the edited entry's published content (`[external]
    // publish-content`), and its search document plus the index and the
    // shard it lives in (`[search]`; t-0001's document bundle is
    // `search/d/445.js`). t-0002's content.json holds the transclusion by
    // reference, so it is unchanged.
    assert_eq!(
        writes(&ev),
        set(&[
            "search/d/445.js",
            "search/index.js",
            "search/t/all.js",
            "t-0001.content.json",
            "t-0001.html",
            "t-0002.html"
        ]),
        "{ev:?}"
    );
    assert!(events_of(&ev, "facts").is_empty() && queries(&ev) == 0, "{ev:?}");
    assert!(t.read("output/t-0002.html").contains("New prose."));
}

/// S10-04 / Mbuild-04: relations carry hashes; editing a note that changes
/// no tags leaves every tag query cached (no query re-executes, the query
/// page is not re-elaborated) ...
#[test]
fn s10_04_non_tag_edit_leaves_tag_queries_cached() {
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One], tags: (\"a\",))\n\nText.\n")
        .entry("t-0002", "#helia.meta(title: [Two], tags: (\"a\",))\n\nText.\n")
        .entry(
            "t-q",
            "#helia.meta(title: [Q])\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\" order by ?X\") [- #helia.link(r.X)\n]\n",
        )
        .build();
    let mut f = open_built(&t);
    // Prose and even a new link (a `link` fact, not a `tag` fact).
    edit(&t, &mut f, "entries/t-0001.hel", "#helia.meta(title: [One], tags: (\"a\",))\n\nOther text, see @t-0002.\n");
    let ev = rebuild(&mut f);
    assert!(!ev.iter().any(|e| e.starts_with("query:") && e.contains("tag")), "{ev:?}");
    assert!(!events_of(&ev, "elab2").contains(&"t-q".to_string()), "{ev:?}");
}

/// S10-05 / T12-add-tag: ... while adding a tag re-runs the tag query and
/// re-renders the query page.
#[test]
fn s10_05_tag_edit_reruns_tag_queries() {
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One], tags: (\"a\",))\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .entry("t-0003", "#helia.meta(title: [Bystander], tags: (\"c\",))\n")
        .entry(
            "t-q",
            "#helia.meta(title: [Q])\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\" order by ?X\") [- #helia.link(r.X)\n]\n",
        )
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-0002.hel", "#helia.meta(title: [Two], tags: (\"a\",))\n");
    let ev = rebuild(&mut f);
    assert!(queries(&ev) > 0, "{ev:?}");
    assert_eq!(events_of(&ev, "facts"), set(&["t-0002"]));
    let e2 = events_of(&ev, "elab2");
    assert!(e2.contains(&"t-q".to_string()) && e2.contains(&"t-0002".to_string()), "{ev:?}");
    // (t-0001 now shares tag "a" with t-0002, so its `related` list changes.)
    assert!(!e2.contains(&"t-0003".to_string()), "{ev:?}");
    assert!(t.read("output/t-q.html").contains("href=\"t-0002.html\""));
}

/// S10-06 / Mbuild-05 / T12-add-link: `backlink` is keyed by target, so a
/// new link from A to B changes B's page and nothing else: only A and B are
/// re-elaborated (second pass), re-rendered and rewritten.
#[test]
fn s10_06_new_link_changes_only_source_and_target() {
    let t = TestProject::new()
        .entry("t-000A", "#helia.meta(title: [A])\n\nNo links yet.\n")
        .entry("t-000B", "#helia.meta(title: [B])\n\nTarget.\n")
        .entry("t-000C", "#helia.meta(title: [C])\n\nLinks to @t-000B already.\n")
        .entry("t-000D", "#helia.meta(title: [D])\n\nBystander linking @t-000A.\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-000A.hel", "#helia.meta(title: [A])\n\nNow links @t-000B.\n");
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "elab1"), set(&["t-000A"]), "{ev:?}");
    assert_eq!(events_of(&ev, "elab2"), set(&["t-000A", "t-000B"]), "{ev:?}");
    assert_eq!(events_of(&ev, "render"), set(&["t-000A", "t-000B"]), "{ev:?}");
    let pages: Vec<String> = writes(&ev).into_iter().filter(|w| w.ends_with(".html")).collect();
    assert_eq!(pages, set(&["t-000A.html", "t-000B.html"]), "{ev:?}");
    let b = t.read("output/t-000B.html");
    assert!(b.contains("href=\"t-000A.html\""), "backlink shown on B: {b}");
}

/// S10-07 / Mbuild-06 / T12-macro: import edges are per definition, not per
/// module: changing one macro re-elaborates only the entries importing it;
/// changing a macro used by no one re-elaborates only its entry.
#[test]
fn s10_07_import_edges_are_per_definition() {
    let lib = |g: &str, h: &str| {
        format!("#helia.meta(title: [Lib])\n#let greet(n) = [{g}, #n!]\n#let bye(n) = [{h}, #n.]\n#let unused(x) = x\n")
    };
    let t = TestProject::new()
        .entry("t-lib", &lib("Hello", "Bye"))
        .entry("t-0001", "#import \"t-lib\": greet\n#helia.meta(title: [One])\n\n#greet(\"x\")\n")
        .entry("t-0002", "#import \"t-lib\": greet\n#helia.meta(title: [Two])\n\n#greet(\"y\")\n")
        .entry("t-0003", "#import \"t-lib\": bye\n#helia.meta(title: [Three])\n\n#bye(\"z\")\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-lib.hel", &lib("Hi", "Bye"));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "elab1"), set(&["t-lib", "t-0001", "t-0002"]), "{ev:?}");
    assert!(t.read("output/t-0001.html").contains("Hi, x!"));
    edit(&t, &mut f, "entries/t-lib.hel", &lib("Hi", "Bye").replace("#let unused(x) = x", "#let unused(x) = (x, x)"));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "elab1"), set(&["t-lib"]), "{ev:?}");
}

/// S10-08 / T12-kind-layout: changing a kind's layout re-renders the kind's
/// entry and exactly the entries of that kind.
#[test]
fn s10_08_kind_layout_change_rerenders_its_entries() {
    let kind = |txt: &str| {
        format!(
            "#import \"@base/note\": page-layout\n#helia.meta(title: [Memo kind])\n#let memo-layout(entry, body) = page-layout(entry, body, extra: helia.group(\"memo\", [{txt}]))\n#let memo = helia.kind(name: \"memo\", extends: \"note\", layout: memo-layout)\n"
        )
    };
    let t = TestProject::new()
        .entry("t-kind", &kind("Memo."))
        .entry("t-0001", "#import \"t-kind\": memo\n#show: memo\n#helia.meta(title: [M1])\n")
        .entry("t-0002", "#helia.meta(title: [Plain])\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-kind.hel", &kind("Memorandum."));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-kind", "t-0001"]), "{ev:?}");
    assert!(t.read("output/t-0001.html").contains("Memorandum."));
}

/// S10-09 / T12-config: changing a configuration key unrelated to rendering
/// (`[serve] port`, `[serve] edit-command`) re-executes nothing; a rendering
/// key (`[build] pretty-urls`) re-renders every page.
#[test]
fn s10_09_config_changes_invalidate_only_dependents() {
    let base = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n";
    let t = TestProject::new()
        .config(&format!("{base}[serve]\nport = 1313\n"))
        .entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "helia.toml", &format!("{base}[serve]\nport = 4000\nedit-command = \"vi +{{line}} {{path}}\"\n"));
    let ev = rebuild(&mut f);
    for kind in ["elab1", "elab2", "render", "write"] {
        assert!(events_of(&ev, kind).is_empty(), "{kind} re-executed: {ev:?}");
    }
    assert_eq!(queries(&ev), 0);
    edit(&t, &mut f, "helia.toml", &format!("{base}[serve]\nport = 4000\n[build]\npretty-urls = true\n"));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-0001", "t-0002"]), "{ev:?}");
    assert!(t.exists("output/t-0001/index.html"));
}

/// S10-10 / T12-asset: asset bytes are an input: touching an asset
/// re-renders exactly the entries using it (and copies the new
/// content-addressed file).
#[test]
fn s10_10_asset_bytes_are_an_input() {
    let t = TestProject::new()
        .file("assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"red\"/></svg>")
        .entry("t-0001", "#helia.meta(title: [One])\n\n#image(\"pic.svg\", alt: \"p\")\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"blue\"/></svg>");
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-0001"]), "{ev:?}");
    let hex = helia_core::Hash::of(t.read("assets/pic.svg").as_bytes()).to_hex();
    assert!(t.exists(&format!("output/assets/{hex}.svg")));
    // Touching without changing bytes re-executes nothing.
    edit(&t, &mut f, "assets/pic.svg", &t.read("assets/pic.svg"));
    let ev = rebuild(&mut f);
    assert!(events_of(&ev, "render").is_empty() && events_of(&ev, "elab1").is_empty(), "{ev:?}");
}

/// S10-11 / T12-bib: bibliography files are an input: modifying one entry
/// of a bib file re-renders that reference and its citers only.
#[test]
fn s10_11_bibliography_is_an_input() {
    let bib = |t: &str| {
        format!(
            "@book{{knuth84, author = {{Donald Knuth}}, title = {{{t}}}, year = {{1984}}, publisher = {{AW}}}}\n@book{{other, author = {{A B}}, title = {{Other}}, year = {{2000}}, publisher = {{P}}}}\n"
        )
    };
    let t = TestProject::new()
        .config("[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"refs.bib\"]\n")
        .file("refs.bib", bib("The TeXbook"))
        .entry("t-0001", "#helia.meta(title: [Cites])\n\nAs in @knuth84.\n")
        .entry("t-0002", "#helia.meta(title: [Cites other])\n\nAs in @other.\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "refs.bib", &bib("The METAFONTbook"));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["knuth84", "t-0001"]), "{ev:?}");
    assert!(t.read("output/t-0001.html").contains("METAFONTbook"));
}

/// S10-12 / T12-capture: captured files are an input: touching a captured
/// file re-renders the capturing entry only.
#[test]
fn s10_12_captured_files_are_an_input() {
    let t = TestProject::new()
        .file("code/a.txt", "first line\nsecond line\n")
        .entry("t-0001", "#helia.meta(title: [Cap])\n#let c = helia.capture(\"code\", \"a.txt\")\n#c.code()\n")
        .entry("t-0002", "#helia.meta(title: [Other])\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "code/a.txt", "first line, changed\nsecond line\n");
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-0001"]), "{ev:?}");
    assert!(t.read("output/t-0001.html").contains("first line, changed"));
}

/// S10-13 / T12-add-entry / T12-delete-entry: adding an entry that links to
/// X re-renders the new entry and X; deleting an entry others link to gives
/// diagnostics on the linkers only and removes its page.
#[test]
fn s10_13_add_and_delete_entries() {
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\nLinks @t-0001.\n")
        .entry("t-0003", "#helia.meta(title: [Three])\n")
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-0004.hel", "#helia.meta(title: [Four])\n\nLinks @t-0003.\n");
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-0003", "t-0004"]), "{ev:?}");
    std::fs::remove_file(t.path("entries/t-0001.hel")).unwrap();
    f.apply_changes(&[t.path("entries/t-0001.hel")]);
    let r = f.build(None);
    let ev = events(&f);
    let linkers: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.diagnostic.code == "E-DANGLING-LINK")
        .filter_map(|d| d.entry.as_ref().map(|e| e.to_string()))
        .collect();
    assert_eq!(linkers, vec!["t-0002"], "{:#?}", r.diagnostics);
    assert!(events_of(&ev, "remove").contains(&"t-0001.html".to_string()), "{ev:?}");
    assert!(!t.exists("output/t-0001.html"));
}

/// S10-14 / T12-query-program: editing a query program re-renders only the
/// entry running it.
#[test]
fn s10_14_edit_query_program() {
    let q = |ord: &str| {
        format!(
            "#helia.meta(title: [Q])\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\" order by ?X{ord}\") [- #helia.link(r.X)\n]\n"
        )
    };
    let t = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One], tags: (\"a\",))\n")
        .entry("t-0002", "#helia.meta(title: [Two], tags: (\"a\",))\n")
        .entry("t-q", &q(""))
        .build();
    let mut f = open_built(&t);
    edit(&t, &mut f, "entries/t-q.hel", &q(" desc"));
    let ev = rebuild(&mut f);
    assert_eq!(events_of(&ev, "render"), set(&["t-q"]), "{ev:?}");
    let h = t.read("output/t-q.html");
    assert!(h.find("t-0002.html").unwrap() < h.find("t-0001.html").unwrap());
}

// ------------------------------------------------------------------ determinism

/// S10-15 / Mbuild-08 / T12-determinism: two clean builds produce
/// byte-identical output directories (pages, sidecars, facts.json,
/// graph.json, feed.json, assets, manifest).
#[test]
fn s10_15_clean_builds_are_byte_identical() {
    let a = rich_project().build();
    let b = rich_project().build();
    a.build(&[]).ok();
    b.build(&[]).ok();
    // Absolute temp paths never appear in output, so the trees compare
    // directly.
    assert_same_tree(&a.path("output"), &b.path("output"));
    // A second clean build in the same directory is identical too.
    let before = tree(&a.path("output"));
    std::fs::remove_dir_all(a.path("output")).unwrap();
    a.build(&[]).ok();
    assert!(before == tree(&a.path("output")));
}

/// S10-16 / T12-determinism: an incremental build after a sequence of edits
/// equals a clean build of the final sources.
#[test]
fn s10_16_incremental_equals_clean() {
    let t = rich_project().build();
    let mut f = open_built(&t);
    let steps: Vec<(&str, Option<&str>)> = vec![
        ("entries/t-0003.hel", Some("#helia.meta(title: [Three!], tags: (\"a\",))\n\nNow links @t-0001.\n")),
        (
            "entries/t-macros.hel",
            Some("#helia.meta(title: [Macros])\n#let greet(n) = [Howdy, #n!]\n#let other(n) = emph(n)\n"),
        ),
        ("entries/t-0006.hel", Some("#helia.meta(title: [Six], tags: (\"b\",))\n\nNew, see @t-0002:part.\n")),
        (
            "refs.bib",
            Some(
                "@book{knuth84, author = {Donald E. Knuth}, title = {The TeXbook}, year = {1986}, publisher = {AW}}\n@article{lamport, author = {Leslie Lamport}, title = {Time}, journal = {CACM}, year = {1978}}\n",
            ),
        ),
        ("assets/pic.svg", Some("<svg xmlns=\"http://www.w3.org/2000/svg\"><circle r=\"4\" fill=\"blue\"/></svg>")),
        ("entries/t-0005.hel", None),
        (
            "entries/t-0001.hel",
            Some(
                "#import \"t-macros\": greet\n#helia.meta(title: [One], tags: (\"b\",), date: \"2026-01-05\")\n\n#greet(\"y\") see @t-0006.\n",
            ),
        ),
    ];
    for (rel, text) in steps {
        match text {
            Some(s) => t.write(rel, s),
            None => std::fs::remove_file(t.path(rel)).unwrap(),
        }
        f.apply_changes(&[t.path(rel)]);
        let r = f.build(None);
        assert_eq!(r.errors, 0, "after {rel}: {:#?}", r.diagnostics);
    }
    // A clean copy of the final sources.
    let clean = TestProject::new().build();
    for rel in t.list("entries") {
        clean.write(&format!("entries/{rel}"), t.read_bytes(&format!("entries/{rel}")));
    }
    for rel in ["helia.toml", "refs.bib", "assets/pic.svg"] {
        clean.write(rel, t.read_bytes(rel));
    }
    clean.build(&[]).ok();
    assert_same_tree(&t.path("output"), &clean.path("output"));
}

/// S10-17 / Mbuild-08: query results, facts and sidecars have a stable
/// order (sorted), independent of file creation order.
#[test]
fn s10_17_ordering_independent_of_creation_order() {
    let mk = |order: &[&str]| {
        let mut tf = TestProject::new().entry(
            "t-q",
            "#helia.meta(title: [Q])\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\"\") [- #helia.link(r.X)\n]\n",
        );
        for id in order {
            tf = tf.entry(id, "#helia.meta(title: [X], tags: (\"a\", \"z\", \"b\"))\n");
        }
        tf.build()
    };
    let a = mk(&["t-0003", "t-0001", "t-0002"]);
    let b = mk(&["t-0002", "t-0003", "t-0001"]);
    a.build(&[]).ok();
    b.build(&[]).ok();
    for rel in ["output/t-q.html", "output/facts.json", "output/graph.json", "output/t-0001.json"] {
        assert_eq!(a.read(rel), b.read(rel), "{rel}");
    }
}

// ------------------------------------------------------------------ today

/// S10-18 / Mbuild-09: `helia.date.today()` is the one exception to
/// determinism: it is recorded in the sidecar (`today`) of entries that use
/// it (and only those); when the date changes, exactly those entries (and
/// entries whose queries mention `today`) are re-rendered.
#[test]
fn s10_18_today_recorded_and_rerendered_on_date_change() {
    let t = TestProject::new()
        // Count pages and sidecars only (search and content.json have their own rows).
        .config(&format!("{DEFAULT_CONFIG}\n[search]\nenabled = false\n\n[external]\npublish-content = false\n"))
        .entry("t-0001", "#helia.meta(title: [Today])\n\nIt is #helia.date.today().display() today.\n")
        .entry(
            "t-0002",
            "#helia.meta(title: [Overdue])\n#for r in helia.query(\"?X -: date ?X ?D, ?D < today order by ?X\") [- #helia.link(r.X)\n]\n",
        )
        .entry("t-0003", "#helia.meta(title: [Dated], date: \"2026-09-24\")\n\nNo today here.\n")
        .build();
    t.build(&[]).ok();
    assert_eq!(t.read_json("output/t-0001.json")["today"], "2026-09-24");
    assert!(t.read_json("output/t-0003.json").get("today").is_none(), "only entries using today record it");
    assert!(t.read("output/t-0001.html").contains("2026-09-24"));
    assert!(!t.read("output/t-0002.html").contains("t-0003.html"), "2026-09-24 < today is false");
    // Same date, new process: nothing is rewritten.
    let (r, v) = t.build_json(&[]);
    r.ok();
    assert_eq!(v["written"], 0, "{v}");
    // The next day: exactly the pages of t-0001 (uses today) and t-0002
    // (query mentions today), and their sidecars, change.
    let before3 = (t.read("output/t-0003.html"), t.read("output/t-0003.json"));
    let r = t.helia_env(&["build", "--json"], &[("HELIA_TODAY", "2026-09-25")]);
    r.ok();
    let v = r.json();
    assert_eq!(v["written"], 4, "t-0001.html, t-0001.json, t-0002.html, t-0002.json: {v}");
    assert_eq!(t.read_json("output/t-0002.json")["today"], "2026-09-25", "a query mentioning today records it too");
    assert_eq!(before3, (t.read("output/t-0003.html"), t.read("output/t-0003.json")));
    assert_eq!(t.read_json("output/t-0001.json")["today"], "2026-09-25");
    assert!(t.read("output/t-0001.html").contains("2026-09-25"));
    assert!(t.read("output/t-0002.html").contains("t-0003.html"), "query re-run with the new date");
}

// ------------------------------------------------------------------ output layout

/// Rbuild-01: the output layout: `<id>.html`, `<id>.json`, `graph.json`,
/// `facts.json`, `assets/<hash>.<ext>`, `helia/theme.css`, `helia/highlight.css`,
/// `helia/runtime.js`, `.helia-manifest`, plus (since site search and external
/// sources landed) `helia/search.{js,css}`, `search/**` and `<id>.content.json`; no `widgets/` when no page uses a widget;
/// no `feed.json` without `[build] feed`.
#[test]
fn rbuild_01_output_layout() {
    let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    let t = TestProject::new()
        .file("assets/p.svg", bytes)
        .entry("t-0001", "#helia.meta(title: [One])\n\n#image(\"p.svg\", alt: \"p\") see @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\n#helia.transclude(\"t-0001\")\n")
        .build();
    t.build(&[]).ok();
    let hex = helia_core::Hash::of(bytes).to_hex();
    let expect = [
        ".helia-manifest".to_string(),
        format!("assets/{hex}.svg"),
        "facts.json".into(),
        "graph.json".into(),
        "helia/NewCMMath-Regular.otf".into(),
        "helia/fzf.js".into(),
        "helia/highlight.css".into(),
        "helia/runtime.js".into(),
        "helia/search.css".into(),
        "helia/search.js".into(),
        "helia/theme.css".into(),
        // the document bundles of t-0002 and t-0001
        "search/d/260.js".into(),
        "search/d/445.js".into(),
        "search/entries.js".into(),
        "search/index.js".into(),
        "search/t/all.js".into(),
        "t-0001.content.json".into(),
        "t-0001.html".into(),
        "t-0001.json".into(),
        "t-0002.content.json".into(),
        "t-0002.html".into(),
        "t-0002.json".into(),
    ];
    assert_eq!(t.list("output"), expect.to_vec());
    // The manifest lists exactly the produced files.
    let manifest = t.read("output/.helia-manifest");
    for f in expect.iter().filter(|f| *f != ".helia-manifest") {
        assert!(manifest.lines().any(|l| l.trim() == f), "{f} missing from manifest:\n{manifest}");
    }
    // Sidecar shape.
    let sc = t.read_json("output/t-0001.json");
    assert_eq!(sc["id"], "t-0001");
    assert!(sc["facts"].as_array().unwrap().iter().any(|f| f["relation"] == "link"));
}

/// Rbuild-02: `graph.json` holds nodes and link/transclude/cites edges among
/// written entries; `facts.json` holds the facts of written entries.
#[test]
fn rbuild_02_graph_and_facts_json() {
    let t = TestProject::new()
        .config("[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"r.bib\"]\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out\"\n")
        .file("r.bib", "@book{k, author = {A B}, title = {T}, year = {2000}, publisher = {P}}\n")
        .entry("t-0001", "#helia.meta(title: [One])\n\nSee @t-0002 and @k.\n\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .entry("t-0003", "#helia.meta(title: [Hidden], visibility: \"private\")\n\nSee @t-0001.\n")
        .build();
    t.build(&["--profile", "public"]).ok();
    let g = t.read_json("out/graph.json");
    let nodes: Vec<&str> = g["nodes"].as_array().unwrap().iter().filter_map(|n| n["id"].as_str()).collect();
    assert!(nodes.contains(&"t-0001") && nodes.contains(&"t-0002"), "{g}");
    assert!(!nodes.contains(&"t-0003"), "unwritten entries are not nodes: {g}");
    let edges: Vec<(String, String, String)> = g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (e["from"].as_str().unwrap().into(), e["to"].as_str().unwrap().into(), e["kind"].as_str().unwrap().into())
        })
        .collect();
    assert!(edges.contains(&("t-0001".into(), "t-0002".into(), "link".into())), "{edges:?}");
    assert!(edges.contains(&("t-0001".into(), "t-0002".into(), "transclude".into())), "{edges:?}");
    assert!(edges.contains(&("t-0001".into(), "k".into(), "cites".into())), "{edges:?}");
    assert!(!edges.iter().any(|e| e.1 == "t-0003"), "{edges:?}");
    let facts = Facts::from_json(&t.read_json("out/facts.json")["facts"]);
    let owners: std::collections::BTreeSet<String> =
        facts.0.iter().filter_map(|(_, a)| a.first().map(term_text)).filter(|o| o.starts_with("t-")).collect();
    assert!(owners.contains("t-0001") && owners.contains("t-0002"), "{owners:?}");
    assert!(!owners.contains("t-0003"), "only facts of written entries: {owners:?}");
    assert!(!t.read("out/facts.json").contains("t-0003"), "no fact names an unwritten entry");
}

/// Rbuild-03: `.helia-manifest` is used to delete files an earlier build
/// produced and this one did not, also from a new process; files the build
/// never produced are left alone.
#[test]
fn rbuild_03_manifest_deletes_stale_outputs() {
    let t = TestProject::new()
        .file("assets/p.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\n#image(\"p.svg\", alt: \"p\")\n")
        .build();
    t.build(&[]).ok();
    t.write("output/mine.txt", "a file the user put there");
    assert!(t.list("output").iter().any(|p| p.starts_with("assets/")));
    t.remove("entries/t-0002.hel");
    let (r, v) = t.build_json(&[]);
    r.ok();
    assert!(v["removed"].as_u64().unwrap() >= 3, "{v}");
    let out = t.list("output");
    assert!(!out.iter().any(|p| p.starts_with("t-0002") || p.starts_with("assets/")), "{out:?}");
    assert!(out.contains(&"mine.txt".to_string()), "foreign files are kept: {out:?}");
    assert!(!t.read("output/.helia-manifest").contains("t-0002"));
}

/// Rbuild-04: `Project::take_events()` reports `Parse`, `Elab1`, `Facts`,
/// `Query`, `Elab2`, `Render`, `Write` (and `Remove`, `ExternStart`,
/// `ExternDone`) for what re-executed.
#[test]
fn rbuild_04_event_log_kinds() {
    let t = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [One], tags: (\"a\",))\n#let slow = helia.extern(name: \"slow\", args: (src: \"string\"), returns: \"svg\", run: (command: (\"fake-extern\", \"svg\"), stdin: (src) => src, stdout: \"svg\", timeout: 30))\n#slow(\"x\")\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\"\") [#r.X]\n",
        )
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .build();
    let mut f = t.open();
    f.build(None);
    let ev = events(&f);
    for k in ["parse:", "elab1:", "facts:", "query:", "elab2:", "render:", "write:", "extern-start:", "extern-done:"] {
        assert!(ev.iter().any(|e| e.starts_with(k)), "no {k} event in {ev:?}");
    }
    std::fs::remove_file(t.path("entries/t-0002.hel")).unwrap();
    f.apply_changes(&[t.path("entries/t-0002.hel")]);
    f.build(None);
    assert!(events(&f).iter().any(|e| e == "remove:t-0002.html"));
}

// ------------------------------------------------------------------ daemon, watch

/// S10-19 / Mbuild-10: `helia build` is a client that connects to a running
/// daemon, or runs the compiler in-process when there is none.
#[test]
fn s10_19_helia_build_uses_running_daemon_or_in_process() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n").build();
    let sock_env = t.root.join(".helia/d.sock");
    let env = [("HELIA_NO_DAEMON", "0"), ("HELIA_DAEMON_SOCKET", sock_env.as_str()), ("HELIA_VERBOSE", "1")];
    let r = t.helia_env(&["build"], &env);
    r.ok();
    assert!(r.stderr.contains("no daemon at"), "{r:?}");
    assert!(t.exists("output/t-0001.html"));
    let mut d = t.daemon(&[]);
    std::fs::remove_dir_all(t.path("output")).unwrap();
    let r = t.helia_env(&["build"], &env);
    r.ok();
    assert!(r.stderr.contains("using the daemon at"), "{r:?}");
    assert!(t.exists("output/t-0001.html"));
    let st = d.call("daemon.stats", json!({}));
    if let Ok(st) = st {
        assert!(st.to_string().contains("builds"), "{st}");
    }
}

/// A spawned `helia serve --no-server --print-json` or `helia build --watch`.
struct Watch {
    child: Child,
    lines: Receiver<String>,
}

impl Watch {
    fn spawn(t: &TempProject, args: &[&str]) -> Watch {
        let mut c = t.cmd(args);
        c.stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = c.spawn().expect("spawn");
        let out = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Watch { child, lines: rx }
    }

    fn wait(&self, what: &str, pred: impl Fn(&str) -> bool) -> String {
        let t0 = Instant::now();
        let limit = Duration::from_secs(60);
        loop {
            let left = limit.saturating_sub(t0.elapsed());
            match self.lines.recv_timeout(left) {
                Ok(l) if pred(&l) => return l,
                Ok(_) => {}
                Err(_) => panic!("timed out waiting for {what}"),
            }
        }
    }

    fn event(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        let l = self.wait(what, |l| serde_json::from_str::<Value>(l).is_ok_and(|v| pred(&v)));
        serde_json::from_str(&l).unwrap()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn rebuilt_with(t: &TempProject, w: &Watch, rel: &str, text: &str, id: Option<&str>) -> Value {
    t.write(rel, text);
    let path = t.path(rel);
    w.event(&format!("rebuilt after editing {rel}"), |v| {
        v["event"] == "rebuilt"
            && v["changed"].as_array().is_some_and(|a| a.iter().any(|p| p.as_str() == Some(path.as_str())))
            && id.is_none_or(|id| v["ids"].as_array().is_some_and(|a| a.iter().any(|x| x == id)))
    })
}

/// S10-20 / Mbuild-11: watchers cover the entries roots, asset
/// directories, bibliography files, configuration and captured paths
/// (including captured paths outside the project); `helia serve --no-server
/// --print-json` emits a `rebuilt` event for each.
#[test]
fn s10_20_watchers_cover_all_inputs() {
    let outside = tempfile::tempdir().unwrap();
    // Resolved, as the project is: the watcher reports `/private/var/..`
    // for macOS's `/var/..`.
    let outside = Utf8Path::from_path(outside.path()).unwrap().canonicalize_utf8().unwrap();
    std::fs::write(outside.join("ext.txt"), "outside v1\n").unwrap();
    let cfg = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nentries = [\"entries\", \"more\"]\nbibliography = [\"refs.bib\"]\n";
    let t = TestProject::new()
        .config(cfg)
        .file("refs.bib", "@book{k, author = {A B}, title = {Old}, year = {2000}, publisher = {P}}\n")
        .file("assets/p.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"red\"/></svg>")
        .entry("t-0001", "#helia.meta(title: [One])\n\nCites @k.\n")
        .file("more/sub/t-0002.hel", "#helia.meta(title: [Two])\n\n#image(\"p.svg\", alt: \"p\")\n")
        .entry(
            "t-0003",
            &format!("#helia.meta(title: [Cap])\n#let c = helia.capture(\"{outside}\", \"ext.txt\")\n#c.code()\n"),
        )
        .build();
    let w = Watch::spawn(&t, &["serve", "--no-server", "--print-json"]);
    let ready = w.event("ready", |v| v["event"] == "ready");
    assert_eq!(ready["errors"], 0, "{ready}");
    // Entries root (second root, nested directory).
    rebuilt_with(
        &t,
        &w,
        "more/sub/t-0002.hel",
        "#helia.meta(title: [Two!])\n\n#image(\"p.svg\", alt: \"p\")\n",
        Some("t-0002"),
    );
    // Asset directory.
    rebuilt_with(
        &t,
        &w,
        "assets/p.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\"><rect fill=\"blue\"/></svg>",
        Some("t-0002"),
    );
    // Bibliography file.
    rebuilt_with(
        &t,
        &w,
        "refs.bib",
        "@book{k, author = {A B}, title = {New}, year = {2000}, publisher = {P}}\n",
        Some("t-0001"),
    );
    assert!(t.read("output/t-0001.html").contains("New"));
    // Configuration.
    rebuilt_with(&t, &w, "helia.toml", &format!("{cfg}[build]\npretty-urls = true\n"), Some("t-0001"));
    assert!(t.exists("output/t-0001/index.html"));
    // A captured path outside the project.
    std::fs::write(outside.join("ext.txt"), "outside v2\n").unwrap();
    let path = outside.join("ext.txt");
    w.event("rebuilt after editing the captured file", |v| {
        v["event"] == "rebuilt"
            && v["changed"].as_array().is_some_and(|a| a.iter().any(|p| p.as_str() == Some(path.as_str())))
    });
    assert!(t.read("output/t-0003/index.html").contains("outside v2"));
}

/// S10-21 / Mbuild-11: `helia build --watch` keeps rebuilding on changes.
#[test]
fn s10_21_build_watch_rebuilds_on_change() {
    let t = TestProject::new().entry("t-0001", "#helia.meta(title: [One])\n\nOld.\n").build();
    let w = Watch::spawn(&t, &["build", "--watch"]);
    w.wait("initial build", |l| l.starts_with("built "));
    t.write("entries/t-0001.hel", "#helia.meta(title: [One])\n\nNew text from the watcher test.\n");
    let l = w.wait("rebuild", |l| l.starts_with("built "));
    assert!(!l.contains("(0 written"), "{l}");
    assert!(t.read("output/t-0001.html").contains("New text from the watcher test."));
}

// ------------------------------------------------------------------ effects

/// S10-22 / Mbuild-07 / T12-effects: externs run in parallel after
/// elaboration; pages that do not need a pending extern are written before
/// it finishes (event order).
#[test]
fn s10_22_pages_not_needing_slow_extern_written_first() {
    let t = TestProject::new()
        .entry(
            "t-ext",
            "#helia.meta(title: [Ext])\n#let slow = helia.extern(name: \"slow\", args: (src: \"string\"), returns: \"svg\", run: (command: (\"fake-extern\", \"sleep:800\"), stdin: (src) => src, stdout: \"svg\", timeout: 30))\n",
        )
        .entry("t-0001", "#import \"t-ext\": slow\n#helia.meta(title: [Slow])\n\n#slow(\"x\")\n")
        .entry("t-0002", "#helia.meta(title: [Fast])\n")
        .build();
    let mut f = t.open();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    let ev = f.take_events();
    use helia_build::Event;
    let pos = |p: &dyn Fn(&Event) -> bool| ev.iter().position(p).unwrap_or_else(|| panic!("{ev:#?}"));
    let fast = pos(&|e| matches!(e, Event::Write(p) if p == "t-0002.html"));
    let done = pos(&|e| matches!(e, Event::ExternDone(_)));
    let slow = pos(&|e| matches!(e, Event::Write(p) if p == "t-0001.html"));
    assert!(fast < done && done < slow, "{ev:#?}");
    assert!(!t.read("output/t-0001.html").contains("helia-pending"));
}

/// Mconfig: `[profiles.NAME] fact-files = false` writes neither `<id>.json`
/// nor `facts.json` (a site for readers needs neither); the default writes
/// both.
#[test]
fn s10_profile_without_fact_files() {
    let cfg = format!("{DEFAULT_CONFIG}\n[profiles.lean]\noutput = \"lean\"\nfact-files = false\n");
    let t = TestProject::new()
        .config(&cfg)
        .entry("t-0001", "#helia.meta(title: [A])\n\nSee #helia.link(\"t-0002\").\n")
        .entry("t-0002", "#helia.meta(title: [B])\n\nB.\n")
        .build();
    t.build_json(&[]).0.ok();
    t.build_json(&["--profile", "lean"]).0.ok();
    for f in ["t-0001.json", "t-0002.json", "facts.json"] {
        assert!(t.exists(&format!("output/{f}")), "default profile: {f}");
        assert!(!t.exists(&format!("lean/{f}")), "fact-files = false: {f}");
    }
    assert!(t.exists("lean/t-0001.html") && t.exists("lean/graph.json"));
    // A second build of the profile keeps them out.
    t.build_json(&["--profile", "lean"]).0.ok();
    assert!(!t.exists("lean/facts.json") && !t.exists("lean/t-0001.json"));
}
