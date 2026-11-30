//! Generated tag pages (`[tags] pages = true`): every tag an entry carries
//! gets a page `tag-<name>` of the project's tag kind, unless an entry of that
//! ID exists; public only when a public entry carries the tag.

use camino::Utf8Path;
use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const TAG_KIND: &str = r#"#helia.meta(title: [Tag kind])
#let tag = helia.kind(
  name: "tag",
  extends: "note",
  fields: (name: (type: "string", optional: true)),
  layout: (entry, body) => {
    let n = entry.meta.at("name", default: "")
    [TAGPAGE-#n]
    for r in helia.query("?X -: tag ?X \"" + n + "\"\norder by ?X") [ CARRIER-#r.X]
  },
)
"#;

fn entry(tags: &[&str], vis: &str) -> String {
    let tags: Vec<String> = tags.iter().map(|t| format!("\"{t}\"")).collect();
    format!("#helia.meta(title: [T], tags: ({},), visibility: \"{vis}\")\n\nBody.\n", tags.join(", "))
}

fn setup() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), toml + "\n[tags]\npages = true\n").unwrap();
    std::fs::write(root.join("entries/tag-kind.hel"), TAG_KIND).unwrap();
    std::fs::write(root.join("entries/tp-pub.hel"), entry(&["shared", "pubonly"], "public")).unwrap();
    std::fs::write(root.join("entries/tp-priv.hel"), entry(&["shared", "privonly"], "private")).unwrap();
    (t, root)
}

fn read(root: &Utf8Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_default()
}

fn all_output(dir: &Utf8Path) -> String {
    let mut s = String::new();
    for e in walkdir(dir) {
        s.push_str(&String::from_utf8_lossy(&std::fs::read(&e).unwrap_or_default()));
    }
    s
}

fn walkdir(dir: &Utf8Path) -> Vec<camino::Utf8PathBuf> {
    let mut out = vec![];
    for e in dir.read_dir_utf8().into_iter().flatten().flatten() {
        let p = e.path().to_owned();
        if p.is_dir() { out.extend(walkdir(&p)) } else { out.push(p) }
    }
    out
}

#[test]
fn tag_pages_list_carriers_and_follow_visibility() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    assert!(!r.diagnostics.iter().any(|d| d.is_error()), "{:?}", r.diagnostics);
    let shared = read(&root, "output/private/tag-shared.html");
    assert!(shared.contains("TAGPAGE-shared"), "{shared}");
    assert!(shared.contains("CARRIER-tp-priv") && shared.contains("CARRIER-tp-pub"), "{shared}");
    assert!(read(&root, "output/private/tag-privonly.html").contains("TAGPAGE-privonly"));
    // the header chip links to the generated page
    assert!(read(&root, "output/private/tp-pub.html").contains("href=\"tag-shared.html\""));

    // Public: the shared tag's page lists only the public carrier; a tag only
    // private entries carry has no page, and its name appears nowhere.
    let r = f.build(Some("public"));
    // (the fixture's min-0001 uses helia.html, disallowed in its public profile)
    let ours = |d: &&helia_build::EntryDiagnostic| {
        d.entry.as_ref().is_some_and(|e| e.as_str().starts_with("tp-") || e.as_str().starts_with("tag-"))
    };
    assert!(!r.diagnostics.iter().filter(ours).any(|d| d.is_error()), "{:?}", r.diagnostics);
    let shared = read(&root, "output/public/tag-shared.html");
    assert!(shared.contains("CARRIER-tp-pub") && !shared.contains("tp-priv"), "{shared}");
    assert!(!root.join("output/public/tag-privonly.html").exists());
    assert!(!all_output(&root.join("output/public")).contains("privonly"), "a private-only tag leaked");
}

#[test]
fn a_hand_written_tag_page_wins() {
    let (_t, root) = setup();
    std::fs::write(root.join("entries/tag-shared.hel"), "#helia.meta(title: [Shared])\n\nHANDWRITTEN\n").unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    assert!(!r.diagnostics.iter().any(|d| d.is_error()), "{:?}", r.diagnostics);
    let page = read(&root, "output/private/tag-shared.html");
    assert!(page.contains("HANDWRITTEN") && !page.contains("TAGPAGE"), "{page}");
    assert!(!f.tag_pages().iter().any(|i| i.as_str() == "tag-shared"));
}

#[test]
fn tag_pages_follow_edits_incrementally() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("private"));
    assert!(!root.join("output/private/tag-fresh.html").exists());
    let p = root.join("entries/tp-pub.hel");
    std::fs::write(&p, entry(&["shared", "pubonly", "fresh"], "public")).unwrap();
    f.apply_changes(std::slice::from_ref(&p));
    f.build(Some("private"));
    assert!(read(&root, "output/private/tag-fresh.html").contains("CARRIER-tp-pub"));
    std::fs::write(&p, entry(&["shared"], "public")).unwrap();
    f.apply_changes(std::slice::from_ref(&p));
    f.build(Some("private"));
    assert!(!f.tag_pages().iter().any(|i| i.as_str() == "tag-fresh" || i.as_str() == "tag-pubonly"));
    assert!(!root.join("output/private/tag-fresh.html").exists(), "the page of a tag nothing carries is removed");
}

#[test]
fn off_by_default() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/tp-pub.hel"), entry(&["shared"], "public")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("private"));
    assert!(f.tag_pages().is_empty());
    assert!(!root.join("output/private/tag-shared.html").exists());
}
