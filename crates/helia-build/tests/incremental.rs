//! Incrementality. For each edit scenario, the exact sets of
//! re-executed first passes, second passes, renders and writes are asserted
//! from the event log. Fixture: `fixtures/build/incr`.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use helia_build::{BuildReport, Event, Project};

struct H {
    _tmp: tempfile::TempDir,
    root: Utf8PathBuf,
    f: Project,
}

#[derive(Debug, Default)]
struct Ev {
    parse: BTreeSet<String>,
    elab1: BTreeSet<String>,
    facts: BTreeSet<String>,
    queries: usize,
    elab2: BTreeSet<String>,
    render: BTreeSet<String>,
    write: BTreeSet<String>,
    remove: BTreeSet<String>,
}

fn split(events: Vec<Event>) -> Ev {
    let mut e = Ev::default();
    for ev in events {
        match ev {
            Event::Parse(i) => {
                e.parse.insert(i.to_string());
            }
            Event::Elab1(i) => {
                e.elab1.insert(i.to_string());
            }
            Event::Facts(i) => {
                e.facts.insert(i.to_string());
            }
            Event::Query(_) => e.queries += 1,
            Event::Elab2(i) => {
                e.elab2.insert(i.to_string());
            }
            Event::Render(i) => {
                e.render.insert(i.to_string());
            }
            // The search index has its own expectations (tests/search.rs).
            Event::Write(p) if p.starts_with("search/") => {}
            Event::Write(p) => {
                e.write.insert(p);
            }
            Event::Remove(p) if p.starts_with("search/") => {}
            Event::Remove(p) => {
                e.remove.insert(p);
            }
            _ => {}
        }
    }
    e
}

fn set(v: &[&str]) -> BTreeSet<String> {
    v.iter().map(|s| s.to_string()).collect()
}

impl H {
    fn new() -> H {
        helia_testing::pin_time();
        let (tmp, root) = helia_testing::temp_fixture("build/incr");
        let mut f = Project::open(&root).unwrap();
        let r = f.build(None);
        assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
        f.take_events();
        H { _tmp: tmp, root, f }
    }

    fn edit(&mut self, rel: &str, change: impl FnOnce(String) -> String) {
        let p = self.root.join(rel);
        let old = std::fs::read_to_string(&p).unwrap_or_default();
        std::fs::write(&p, change(old)).unwrap();
        self.f.apply_changes(&[p]);
    }

    fn build(&mut self) -> (BuildReport, Ev) {
        let r = self.f.build(None);
        (r, split(self.f.take_events()))
    }
}

#[track_caller]
fn check(ev: &Ev, elab1: &[&str], elab2: &[&str], render: &[&str], write: &[&str]) {
    assert_eq!(ev.elab1, set(elab1), "elab1 in {ev:#?}");
    assert_eq!(ev.elab2, set(elab2), "elab2 in {ev:#?}");
    assert_eq!(ev.render, set(render), "render in {ev:#?}");
    assert_eq!(ev.write, set(write), "write in {ev:#?}");
}

#[test]
fn edit_prose_only() {
    let mut h = H::new();
    h.edit("entries/inc-0005.hel", |s| s + "\nMore prose.\n");
    let (_, ev) = h.build();
    assert_eq!(ev.parse, set(&["inc-0005"]));
    assert!(ev.facts.is_empty() && ev.queries == 0, "{ev:#?}");
    // inc-0006 transcludes inc-0005: only its render re-runs.
    check(&ev, &["inc-0005"], &["inc-0005"], &["inc-0005", "inc-0006"], &["inc-0005.html", "inc-0006.html"]);
}

#[test]
fn early_cutoff_identical_save() {
    let mut h = H::new();
    h.edit("entries/inc-0005.hel", |s| s);
    let (_, ev) = h.build();
    assert_eq!(ev.parse, set(&["inc-0005"]));
    check(&ev, &[], &[], &[], &[]);
    assert!(ev.facts.is_empty() && ev.queries == 0);
}

#[test]
fn add_a_tag() {
    let mut h = H::new();
    h.edit("entries/inc-0007.hel", |s| s.replace("title: [Note 7]", "title: [Note 7], tags: (\"beta\",)"));
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-0007"]));
    assert!(ev.queries > 0, "tag queries re-run");
    check(
        &ev,
        &["inc-0007"],
        &["inc-0007"],
        &["inc-0007"],
        &["inc-0007.html", "inc-0007.json", "facts.json", "graph.json"],
    );
}

#[test]
fn add_a_link() {
    let mut h = H::new();
    h.edit("entries/inc-0011.hel", |s| s + "\nSee @inc-0012.\n");
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-0011"]));
    // Only B's page re-renders besides A (backlinks and related of B changed).
    check(
        &ev,
        &["inc-0011"],
        &["inc-0011", "inc-0012"],
        &["inc-0011", "inc-0012"],
        &["inc-0011.html", "inc-0012.html", "inc-0011.json", "facts.json", "graph.json"],
    );
}

#[test]
fn change_a_macro_used_by_ten_entries() {
    let mut h = H::new();
    h.edit("entries/inc-macros.hel", |s| s.replace("[Hello, #name!]", "[Hi, #name!]"));
    let (_, ev) = h.build();
    let users: Vec<String> = (1..=10).map(|i| format!("inc-{i:04}")).collect();
    let users: Vec<&str> = users.iter().map(String::as_str).collect();
    let mut e1 = users.clone();
    e1.push("inc-macros");
    let pages: Vec<String> = e1.iter().map(|u| format!("{u}.html")).collect();
    let pages: Vec<&str> = pages.iter().map(String::as_str).collect();
    assert!(ev.facts.is_empty(), "{ev:#?}");
    // The macro entry's own page lists its definitions (with sources), so it
    // re-renders too.
    check(&ev, &e1, &e1, &e1, &pages);
}

#[test]
fn change_a_macro_used_by_no_one() {
    let mut h = H::new();
    h.edit("entries/inc-macros.hel", |s| s.replace("#let unused(x) = x", "#let unused(x) = (x, x)"));
    let (_, ev) = h.build();
    // Only the defining entry: its page lists its definitions.
    check(&ev, &["inc-macros"], &["inc-macros"], &["inc-macros"], &["inc-macros.html"]);
}

#[test]
fn change_a_kinds_layout() {
    let mut h = H::new();
    h.edit("entries/inc-kind.hel", |s| s.replace("[Memo.]", "[Memorandum.]"));
    let (_, ev) = h.build();
    check(
        &ev,
        &["inc-kind", "inc-0008", "inc-0009"],
        &["inc-kind", "inc-0008", "inc-0009"],
        &["inc-kind", "inc-0008", "inc-0009"],
        &["inc-kind.html", "inc-0008.html", "inc-0009.html"],
    );
}

#[test]
fn change_an_unrelated_config_key() {
    let mut h = H::new();
    h.edit("helia.toml", |s| s.replace("port = 1313", "port = 4000"));
    let (_, ev) = h.build();
    check(&ev, &[], &[], &[], &[]);
    assert_eq!(ev.queries, 0);
}

#[test]
fn touch_a_captured_file() {
    let mut h = H::new();
    h.edit("captured/code.txt", |s| s.replace("first line", "first line, changed"));
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-cap"]));
    check(&ev, &["inc-cap"], &["inc-cap"], &["inc-cap"], &["inc-cap.html", "inc-cap.json", "facts.json"]);
    // Touching without changing bytes re-executes nothing.
    h.edit("captured/code.txt", |s| s);
    let (_, ev) = h.build();
    check(&ev, &[], &[], &[], &[]);
}

#[test]
fn pin_a_capture() {
    let mut h = H::new();
    let repo = h.root.join("repo");
    let out = helia_testing::run_script("make-git-repo.sh", &[repo.as_str()]);
    let c1 = out.split_whitespace().next().unwrap().to_string();
    // Start unpinned on the repository's working copy.
    h.edit("entries/inc-cap.hel", |s| {
        s.replace("helia.capture(\"captured\", \"code.txt\")", "helia.capture(\"repo\", \"src/Main.agda\")")
    });
    let (r, _) = h.build();
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    // Pin it.
    h.edit("entries/inc-cap.hel", |s| s.replace("\"src/Main.agda\")", &format!("\"src/Main.agda\", rev: \"{c1}\")")));
    let (r, ev) = h.build();
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    check(&ev, &["inc-cap"], &["inc-cap"], &["inc-cap"], &["inc-cap.html", "inc-cap.json", "facts.json"]);
    // A pinned capture ignores later commits to the repository.
    std::fs::write(repo.join("README"), "changed\n").unwrap();
    h.f.apply_changes(&[repo.join("README")]);
    let (_, ev) = h.build();
    check(&ev, &[], &[], &[], &[]);
}

#[test]
fn modify_a_bib_file() {
    let mut h = H::new();
    h.edit("refs/refs.bib", |s| s.replace("title = {A Book}", "title = {A Better Book}"));
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["ref1"]));
    check(
        &ev,
        &[],
        &["ref1", "inc-cite"],
        &["ref1", "inc-cite"],
        // The citation files next to the reference page change too.
        &["ref1.html", "ref1.json", "ref1.bib", "ref1.yml", "inc-cite.html", "facts.json", "graph.json"],
    );
}

#[test]
fn touch_an_asset() {
    let mut h = H::new();
    h.edit("assets/pic.svg", |s| s.replace("red", "blue"));
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-asset"]));
    assert_eq!(ev.elab1, set(&["inc-asset"]));
    assert_eq!(ev.elab2, set(&["inc-asset"]));
    assert_eq!(ev.render, set(&["inc-asset"]));
    let w: Vec<&String> = ev.write.iter().filter(|p| !p.starts_with("assets/")).collect();
    assert_eq!(w, [".helia-manifest", "facts.json", "inc-asset.html", "inc-asset.json"], "{ev:#?}");
    assert_eq!(ev.write.iter().filter(|p| p.starts_with("assets/")).count(), 1, "new asset copied");
    assert_eq!(ev.remove.len(), 1, "old asset removed: {ev:#?}");
}

#[test]
fn edit_a_query_program() {
    let mut h = H::new();
    h.edit("entries/inc-query.hel", |s| s.replace("order by ?X", "order by ?X desc"));
    let (_, ev) = h.build();
    assert!(ev.facts.is_empty());
    check(&ev, &["inc-query"], &["inc-query"], &["inc-query"], &["inc-query.html"]);
}

#[test]
fn edit_an_imported_rule_set() {
    let mut h = H::new();
    h.edit("entries/inc-rules.hel", |s| s.replace("tag ?X \"alpha\"", "tag ?X \"alpha\", not prefix ?X \"inc-q\""));
    let (_, ev) = h.build();
    assert!(ev.facts.is_empty());
    check(
        &ev,
        &["inc-rules", "inc-rq"],
        &["inc-rules", "inc-rq"],
        &["inc-rules", "inc-rq"],
        &["inc-rules.html", "inc-rq.html"],
    );
}

#[test]
fn add_an_entry() {
    let mut h = H::new();
    std::fs::write(h.root.join("entries/inc-0013.hel"), "#helia.meta(title: [New])\n\nLinks to @inc-0001.\n").unwrap();
    h.f.apply_changes(&[h.root.join("entries/inc-0013.hel")]);
    let (_, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-0013"]));
    check(
        &ev,
        &["inc-0013"],
        &["inc-0013", "inc-0001"],
        &["inc-0013", "inc-0001"],
        &["inc-0013.html", "inc-0013.json", "inc-0001.html", "facts.json", "graph.json", ".helia-manifest"],
    );
}

#[test]
fn delete_an_entry_others_link_to() {
    let mut h = H::new();
    h.edit("entries/inc-0011.hel", |s| s + "\nSee @inc-0012.\n");
    h.edit("entries/inc-0010.hel", |s| s + "\nAlso #helia.link(\"inc-0012\")[the target].\n");
    let (r, _) = h.build();
    assert_eq!(r.errors, 0);
    std::fs::remove_file(h.root.join("entries/inc-0012.hel")).unwrap();
    h.f.apply_changes(&[h.root.join("entries/inc-0012.hel")]);
    let (r, ev) = h.build();
    assert_eq!(ev.facts, set(&["inc-0012"]));
    // `@inc-0012` consulted the target's existence in the first pass.
    assert_eq!(ev.elab1, set(&["inc-0011"]));
    assert_eq!(ev.elab2, set(&["inc-0010", "inc-0011"]));
    assert_eq!(ev.remove, set(&["inc-0012.html", "inc-0012.json"]));
    // Diagnostics on the linkers only.
    let dangling: BTreeSet<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.diagnostic.code == helia_core::codes::E_DANGLING_LINK)
        .filter_map(|d| d.entry.as_ref().map(|e| e.to_string()))
        .collect();
    assert_eq!(dangling, set(&["inc-0010", "inc-0011"]));
    assert_eq!(r.errors, 2, "{:#?}", r.diagnostics);
}

#[test]
fn unrelated_files_and_directory_events() {
    let mut h = H::new();
    std::fs::write(h.root.join("NOTES.txt"), "scratch").unwrap();
    assert!(!h.f.apply_changes(&[h.root.join("NOTES.txt")]), "unrelated files are ignored");
    // A directory of new entries appearing at once (one directory event).
    std::fs::create_dir_all(h.root.join("entries/sub")).unwrap();
    std::fs::write(h.root.join("entries/sub/inc-0020.hel"), "#helia.meta(title: [Sub])\n\nSee @inc-0001.\n").unwrap();
    assert!(h.f.apply_changes(&[h.root.join("entries/sub")]));
    let (r, ev) = h.build();
    assert_eq!(r.errors, 0);
    assert!(ev.elab1.contains("inc-0020") && ev.write.contains("inc-0020.html"), "{ev:#?}");
    // ... and disappearing.
    std::fs::remove_dir_all(h.root.join("entries/sub")).unwrap();
    assert!(h.f.apply_changes(&[h.root.join("entries/sub")]));
    let (_, ev) = h.build();
    assert!(ev.remove.contains("inc-0020.html"), "{ev:#?}");
}
