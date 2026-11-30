//! Structure edits on a real project (`fixtures/structure`): extract,
//! inline, refile and archive through `Project`, with dry runs, label and
//! reference rewriting, cross-entry breakage, ID allocation, the compiled
//! result staying diagnostic-free, and atomicity on write failures.

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::structure::{
    ArchiveMode, ArchiveRequest, ExtractRequest, HeadingSel, InlineRequest, RefileRequest, TranscludeSel, txn,
};
use helia_build::{Project, ProjectOptions};
use helia_core::{EntryId, Severity};

fn open() -> (tempfile::TempDir, Utf8PathBuf, Project) {
    helia_testing::pin_time(); // 2026-09-24
    let (t, root) = helia_testing::temp_fixture("structure");
    let f = Project::open_with(&root, ProjectOptions::default()).unwrap();
    (t, root, f)
}

fn read(root: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

fn snapshot(root: &Utf8Path) -> Vec<(String, String)> {
    let mut v = Vec::new();
    fn walk(d: &Utf8Path, root: &Utf8Path, v: &mut Vec<(String, String)>) {
        for e in d.read_dir_utf8().unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(p, root, v);
            } else {
                v.push((p.strip_prefix(root).unwrap().to_string(), std::fs::read_to_string(p).unwrap_or_default()));
            }
        }
    }
    walk(&root.join("entries"), root, &mut v);
    v.sort();
    v
}

fn errors(f: &mut Project) -> Vec<String> {
    let r = f.check(false);
    r.diagnostics
        .iter()
        .filter(|d| d.diagnostic.severity == Severity::Error)
        .map(|d| format!("{}: {}", d.entry.as_ref().map(|e| e.as_str()).unwrap_or("-"), d.diagnostic.message))
        .collect()
}

fn extract(id: &str, heading: &str, dry_run: bool) -> ExtractRequest {
    ExtractRequest {
        id: EntryId::new(id),
        heading: HeadingSel::parse(heading),
        kind: None,
        new_id: None,
        inherit_tags: false,
        rewrite_external: false,
        dry_run,
    }
}

#[test]
fn fixture_is_clean() {
    let (_t, _root, mut f) = open();
    assert_eq!(errors(&mut f), Vec::<String>::new());
}

#[test]
fn extract_dry_run_then_apply() {
    let (_t, root, mut f) = open();
    let before = snapshot(&root);
    let rep = f.extract_section(&extract("str-0001", "main", true)).unwrap();
    assert!(rep.dry_run && !rep.applied);
    assert_eq!(snapshot(&root), before, "a dry run writes nothing");
    // ID allocated like `helia new`: one past the largest.
    assert_eq!(rep.new_id.as_deref(), Some("str-0014"));
    assert_eq!(rep.files.len(), 2);
    assert!(rep.diff.contains("+++ b/entries/str-0014.hel"), "{}", rep.diff);
    assert!(rep.diff.contains("-== Main result <main>"));
    assert!(rep.diff.contains("+#helia.transclude(\"str-0014\", level: 2) <main>"));
    // The cross-entry reference to the moved label `proof` is reported.
    assert_eq!(rep.broken.len(), 1, "{:?}", rep.broken);
    assert_eq!(rep.broken[0].entry, "str-0002");
    assert_eq!(rep.broken[0].target, "str-0001:proof");
    assert_eq!(rep.broken[0].suggested, "str-0014:proof");
    assert_eq!(rep.broken[0].line, 3);

    let rep2 = f.extract_section(&extract("str-0001", "main", false)).unwrap();
    assert!(rep2.applied);
    assert_eq!(rep2.files, rep.files, "the preview is what gets applied");
    let src = read(&root, "str-0001");
    let child = read(&root, "str-0014");
    assert_eq!(
        child,
        "#import \"str-0003\": thm, pf\n#helia.meta(title: [Main result])\n\n\
#thm[Every project has a root.]   // a comment\nProof sketch in @proof; back to @str-0001:setup.\n\n\
/* a block\n   comment */\n= Proof <proof>\n  #pf[By induction.]\n"
    );
    assert!(src.contains("Intro: see @str-0014:proof and @setup."));
    assert!(src.contains("#helia.transclude(\"str-0014\", level: 2) <main>\n\n== Aside"));
    assert!(src.contains("  title: [Sections],    // odd spacing kept\n"), "comments and spacing are kept");
    assert!(src.contains("The end, see @main."), "the heading label stays on the transclusion");
    // The project sees the new entry; everything but the reported link resolves.
    assert!(f.entry_file(&EntryId::new("str-0014")).is_some());
    let errs = errors(&mut f);
    assert!(errs.iter().all(|e| e.starts_with("str-0002")), "{errs:?}");
    assert!(!errs.is_empty(), "str-0002's link to str-0001:proof is now broken");
}

#[test]
fn extract_rewrites_external_references_and_is_clean() {
    let (_t, root, mut f) = open();
    let mut req = extract("str-0001", "main", false);
    req.rewrite_external = true;
    req.inherit_tags = true;
    req.new_id = Some("str-main".into());
    let rep = f.extract_section(&req).unwrap();
    assert!(rep.broken.is_empty());
    assert!(rep.rewritten.iter().any(|r| r.entry == "str-0002" && r.to == "str-main:proof"));
    assert!(read(&root, "str-0002").contains("@str-main:proof and @str-0001:setup"));
    assert!(read(&root, "str-main").contains("#helia.meta(title: [Main result], tags: (\"demo\", \"structure\"))"));
    assert_eq!(errors(&mut f), Vec::<String>::new());
    // Given IDs must be new and valid.
    let mut again = extract("str-0001", "setup", true);
    again.new_id = Some("str-main".into());
    assert!(f.extract_section(&again).unwrap_err().message.contains("already exists"));
    again.new_id = Some("a b".into());
    assert!(f.extract_section(&again).is_err());
}

#[test]
fn extract_with_kind_by_line() {
    let (_t, root, mut f) = open();
    // Line 25 is inside `= Later` (line 24).
    let mut req = extract("str-0001", "27", false); // inside `= Later` (line 26)
    req.kind = Some("todo".into());
    let rep = f.extract_section(&req).unwrap();
    let id = rep.new_id.unwrap();
    let child = read(&root, &id);
    assert!(child.starts_with("#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Later])\n"), "{child}");
    assert!(child.contains("The end, see @str-0001:main."));
    assert!(read(&root, "str-0001").ends_with(&format!("#helia.transclude(\"{id}\")\n")));
    assert_eq!(errors(&mut f), Vec::<String>::new());
    // Unknown kinds and headings are refused.
    let mut bad = extract("str-0001", "setup", true);
    bad.kind = Some("nope".into());
    assert!(f.extract_section(&bad).is_err());
    assert!(f.extract_section(&extract("str-0001", "no-such", true)).unwrap_err().notes[0].contains("headings:"));
}

#[test]
fn extract_then_inline_round_trips_on_disk() {
    let (_t, root, mut f) = open();
    let before = snapshot(&root);
    for heading in ["setup", "main", "proof", "Aside", "Later"] {
        let rep = f.extract_section(&extract("str-0001", heading, false)).unwrap();
        let id = rep.new_id.unwrap();
        let rep = f
            .inline_transclusion(&InlineRequest {
                id: EntryId::new("str-0001"),
                transclusion: TranscludeSel::Child(id.clone()),
                delete_child: true,
                dry_run: false,
            })
            .unwrap();
        assert_eq!(rep.deleted.as_deref(), Some(id.as_str()), "{heading}: {:?}", rep.warnings);
        assert_eq!(snapshot(&root), before, "round trip of {heading}");
    }
    assert_eq!(errors(&mut f), Vec::<String>::new());
}

#[test]
fn inline_merges_imports_rewrites_and_keeps_referenced_child() {
    let (_t, root, mut f) = open();
    let req = |del, dry| InlineRequest {
        id: EntryId::new("str-0005"),
        transclusion: TranscludeSel::parse("6"),
        delete_child: del,
        dry_run: dry,
    };
    // str-0006 is referenced only by its parent: deletable.
    let rep = f.inline_transclusion(&req(true, true)).unwrap();
    assert_eq!(rep.deleted.as_deref(), Some("str-0006"));
    assert!(rep.files.iter().any(|c| c.action == "delete"));
    // Someone else links to the child: it is kept, with a warning.
    std::fs::write(root.join("entries/str-0007.hel"), "#helia.meta(title: [Other])\n\nSee @str-0006.\n").unwrap();
    f.apply_changes(&[root.join("entries/str-0007.hel")]);
    let rep = f.inline_transclusion(&req(true, false)).unwrap();
    assert_eq!(rep.deleted, None);
    assert!(rep.warnings.iter().any(|w| w.contains("str-0007")), "{:?}", rep.warnings);
    assert_eq!(
        read(&root, "str-0005"),
        "#import \"str-0003\": thm\n#helia.meta(title: [Parent])\n\n= Intro\nBefore.\n\n= Child *entry*\n\
Child body #thm[x] <kid>\n\n== Child section\nmore\n\nAfter, see @kid.\n"
    );
    assert!(root.join("entries/str-0006.hel").exists());
    assert_eq!(errors(&mut f), Vec::<String>::new());
    // Nothing left to inline.
    assert!(f.inline_transclusion(&req(false, true)).is_err());
}

#[test]
fn refile_after_heading_and_at_end() {
    let (_t, root, mut f) = open();
    let rep = f
        .refile_section(&RefileRequest {
            src: EntryId::new("str-0001"),
            heading: HeadingSel::parse("main"),
            dst: EntryId::new("str-0004"),
            after: Some(HeadingSel::parse("first")),
            rewrite_external: true,
            dry_run: false,
        })
        .unwrap();
    let dst = read(&root, "str-0004");
    assert_eq!(
        dst,
        "#import \"str-0003\": thm, pf\n#helia.meta(title: [Destination])\n\n= First <first>\nfirst text\n\n\
== Main result <main>\n#thm[Every project has a root.]   // a comment\nProof sketch in @proof; back to @str-0001:setup.\n\n\
/* a block\n   comment */\n=== Proof <proof>\n  #pf[By induction.]\n\n= Second\nsecond text\n"
    );
    let src = read(&root, "str-0001");
    assert!(src.contains("Intro: see @str-0004:proof and @setup."));
    assert!(src.contains("The end, see @str-0004:main."));
    assert!(!src.contains("Main result"));
    assert!(read(&root, "str-0002").contains("@str-0004:proof"));
    assert!(read(&root, "str-0002").contains("helia.link(\"str-0004:main\")"));
    assert!(rep.rewritten.len() >= 4);
    assert_eq!(errors(&mut f), Vec::<String>::new());
    // At the end: a level-1 section.
    f.refile_section(&RefileRequest {
        src: EntryId::new("str-0001"),
        heading: HeadingSel::parse("Aside"),
        dst: EntryId::new("str-0004"),
        after: None,
        rewrite_external: false,
        dry_run: false,
    })
    .unwrap();
    assert!(read(&root, "str-0004").ends_with("second text\n\n= Aside\nNothing to see.\n"));
    // Same entry, label clashes: refused.
    let same = RefileRequest {
        src: EntryId::new("str-0004"),
        heading: HeadingSel::parse("first"),
        dst: EntryId::new("str-0004"),
        after: None,
        rewrite_external: false,
        dry_run: true,
    };
    assert!(f.refile_section(&same).is_err());
}

#[test]
fn archive_dry_run_move_and_tag() {
    let (_t, root, mut f) = open();
    let before = snapshot(&root);
    let rep =
        f.archive_todos(&ArchiveRequest { older_than_days: Some(30), dry_run: true, ..Default::default() }).unwrap();
    assert_eq!(snapshot(&root), before);
    let ids: Vec<&str> = rep.todos.iter().map(|t| t.id.as_str()).collect();
    // str-0011 is cancelled but only 4 days old; str-0012 is pending.
    assert_eq!(ids, vec!["str-0010", "str-0013"]);
    assert_eq!(rep.todos[1].date.as_deref(), Some("2026-02-01"), "age from the completion log");
    // Everything done, moved.
    let rep = f.archive_todos(&ArchiveRequest::default()).unwrap();
    assert_eq!(rep.todos.len(), 3);
    assert!(root.join("entries/archive/str-0010.hel").exists());
    assert!(!root.join("entries/str-0010.hel").exists());
    assert_eq!(f.entry_file(&EntryId::new("str-0010")).unwrap(), root.join("entries/archive/str-0010.hel"));
    assert_eq!(errors(&mut f), Vec::<String>::new(), "links to archived todos still resolve");
    // Again: nothing to do. Tagging: in place.
    assert!(f.archive_todos(&ArchiveRequest::default()).unwrap().todos.is_empty());
    let rep = f.archive_todos(&ArchiveRequest { mode: ArchiveMode::Tag, ..Default::default() }).unwrap();
    assert_eq!(rep.todos.len(), 3);
    let t = std::fs::read_to_string(root.join("entries/archive/str-0010.hel")).unwrap();
    assert!(t.contains("tags: (\"chore\", \"archived\")"), "{t}");
    assert_eq!(errors(&mut f), Vec::<String>::new());
    assert!(
        f.archive_todos(&ArchiveRequest { mode: ArchiveMode::Tag, ..Default::default() }).unwrap().todos.is_empty()
    );
}

#[test]
fn failed_writes_change_nothing() {
    let (_t, root, mut f) = open();
    let before = snapshot(&root);
    for step in 0..4 {
        txn::inject_failure(Some(step));
        let r = f.extract_section(&extract("str-0001", "main", false));
        txn::inject_failure(None);
        let e = r.unwrap_err();
        assert!(e.message.contains("not applied"), "{}", e.message);
        assert_eq!(snapshot(&root), before, "step {step}");
    }
    // A real I/O error: the new entry cannot be created (read-only dir is
    // not portable to root; an existing file at the target path is).
    std::fs::write(root.join("entries/str-0014.helia.keep"), "x").unwrap();
    let mut req = extract("str-0001", "main", false);
    req.new_id = Some("str-0014".into());
    std::fs::create_dir_all(root.join("entries/str-0014.hel")).unwrap();
    let r = f.extract_section(&req);
    assert!(r.is_err());
    std::fs::remove_dir(root.join("entries/str-0014.hel")).unwrap();
    std::fs::remove_file(root.join("entries/str-0014.helia.keep")).unwrap();
    assert_eq!(snapshot(&root), before);
    // The project still works on the untouched files.
    assert!(f.extract_section(&extract("str-0001", "main", true)).is_ok());
}

#[test]
fn previews_use_the_editor_overlay() {
    let (_t, root, mut f) = open();
    let id = EntryId::new("str-0004");
    let text = format!("{}\n= Unsaved <u>\nnew\n", read(&root, "str-0004"));
    f.set_source(&id, &text);
    let rep = f.extract_section(&extract("str-0004", "u", true)).unwrap();
    assert!(rep.files[0].before.as_deref().unwrap().contains("Unsaved"));
    // Applying works from the file on disk, where the heading does not exist.
    assert!(f.extract_section(&extract("str-0004", "u", false)).is_err());
}
