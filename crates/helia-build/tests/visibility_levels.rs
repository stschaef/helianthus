//! Declared visibility levels (`[visibilities.<name>] above = [..]`): a
//! profile built for a level writes that level and the levels below it, and
//! nothing it publishes names an entry of any other level: not its ID, its
//! title, its text or a tag only such entries carry.

use camino::Utf8Path;
use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

/// public < shared < collab, public < other; private above them all.
const LEVELS: &str = r#"
[visibilities.shared]
above = ["public"]
[visibilities.collab]
above = ["shared"]
[visibilities.other]
above = ["public"]

[profiles.shared]
visibility = "shared"
output = "output/shared"
[profiles.collab]
visibility = "collab"
output = "output/collab"
[profiles.other]
visibility = "other"
output = "output/other"

[tags]
pages = true

[build]
feed = true
"#;

const TAG_KIND: &str = r#"#helia.meta(title: [Tag kind], visibility: "public")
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

const INDEX: &str = "#helia.meta(title: [Index], visibility: \"public\")

#for r in helia.query(```
?X -: tag ?X \"tgall\"
order by ?X
```) [
  - ROW-#r.X #helia.link(r.X)
]
";

/// An entry of level `vis`: its ID, title, body and one tag carry the
/// level's marker, so any leak of it is found by searching for the marker.
fn entry(vis: &str, extra: &str) -> String {
    format!(
        "#helia.meta(title: [Title QQ{vis}], tags: (\"tgall\", \"tg{vis}\"), visibility: \"{vis}\", date: \"2026-09-2{day}\")\n\n\
         Body QQ{vis}. #link(helia.asset(\"lv-{vis}.svg\").url)[its file]\n{extra}\n",
        day = 1 + vis.len() % 3,
    )
}

const ALL: &[&str] = &["public", "shared", "collab", "other", "draft", "private"];

fn setup() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    // the fixture's private profile lists the built-in levels, and a written
    // list is exact: build it for `private` instead, so it writes every level
    let toml = toml.replace("visibilities = [\"public\", \"draft\", \"private\"]", "visibility = \"private\"");
    assert!(toml.contains("visibility = \"private\""));
    std::fs::write(root.join("helia.toml"), toml + LEVELS).unwrap();
    std::fs::write(root.join("entries/tag-kind.hel"), TAG_KIND).unwrap();
    std::fs::write(root.join("entries/lv-index.hel"), INDEX).unwrap();
    for vis in ALL {
        // each links down the order where it has something below it
        let extra = match *vis {
            "shared" | "other" | "draft" => "See @lv-public.",
            "collab" => "See @lv-shared and @lv-public.\n\n#helia.transclude(\"lv-shared\")",
            "private" => "See @lv-collab, @lv-other and @lv-draft.",
            _ => "",
        };
        std::fs::write(root.join(format!("entries/lv-{vis}.hel")), entry(vis, extra)).unwrap();
        let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><text>ASSETQQ{vis}</text></svg>");
        std::fs::write(root.join(format!("assets/lv-{vis}.svg")), svg).unwrap();
    }
    (t, root)
}

fn all_output(dir: &Utf8Path) -> String {
    let mut s = String::new();
    for e in dir.read_dir_utf8().into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            s.push_str(&all_output(p));
        } else {
            s.push_str(&format!("\n== {p}\n"));
            s.push_str(&String::from_utf8_lossy(&std::fs::read(p).unwrap_or_default()));
        }
    }
    s
}

/// Nothing in `dir` mentions the level `vis`: not its entry's ID, title or
/// text, its tag, or its asset. Compared without case: the search index
/// lowercases its terms.
#[track_caller]
fn assert_no_trace(dir: &Utf8Path, profile: &str, vis: &str) {
    let out = all_output(dir).to_lowercase();
    for needle in [format!("qq{vis}"), format!("lv-{vis}"), format!("tg{vis}")] {
        assert!(!out.contains(&needle), "{profile} leaks `{needle}` in {}", where_in(&out, &needle));
    }
    for gone in [format!("lv-{vis}.html"), format!("tag-tg{vis}.html"), format!("lv-{vis}.json")] {
        assert!(!dir.join(&gone).exists(), "{profile} writes {gone}");
    }
}

/// Every level's entry is in `dir` in full: page, text, asset, feed item,
/// search terms.
#[track_caller]
fn assert_present(dir: &Utf8Path, profile: &str, vis: &str) {
    let out = all_output(dir);
    assert!(dir.join(format!("lv-{vis}.html")).exists(), "{profile} does not write lv-{vis}");
    assert!(out.contains(&format!("Body QQ{vis}")), "{profile}: no text of lv-{vis}");
    assert!(out.contains(&format!("ASSETQQ{vis}")), "{profile}: no asset of lv-{vis}");
    let feed = std::fs::read_to_string(dir.join("feed.json")).unwrap_or_default();
    assert!(feed.contains(&format!("Title QQ{vis}")), "{profile}: lv-{vis} is not in the feed");
    assert!(out.to_lowercase().contains(&format!("\"qq{vis}\"")), "{profile}: lv-{vis} is not in the search index");
}

/// The file of `out` in which `needle` first occurs.
fn where_in(out: &str, needle: &str) -> String {
    let at = out.find(needle).unwrap_or(0);
    let file = out[..at].rfind("\n== ").map(|i| out[i + 4..].lines().next().unwrap_or("")).unwrap_or("");
    let from = out[..at].char_indices().rev().nth(80).map(|(i, _)| i).unwrap_or(0);
    format!("{file}: ..{}..", &out[from..out.len().min(at + needle.len() + 40)].replace('\n', " "))
}

#[test]
fn a_profile_writes_its_level_and_below_and_names_nothing_else() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let cases: &[(&str, &str, &[&str])] = &[
        ("public", "output/public", &["public"]),
        ("shared", "output/shared", &["public", "shared"]),
        ("collab", "output/collab", &["public", "shared", "collab"]),
        ("other", "output/other", &["public", "other"]),
        ("private", "output/private", ALL),
    ];
    for (profile, dir, writes) in cases {
        let r = f.build(Some(profile));
        let ours = |d: &&helia_build::EntryDiagnostic| {
            d.entry.as_ref().is_some_and(|e| e.as_str().starts_with("lv-") || e.as_str().starts_with("tag-"))
        };
        let errs: Vec<_> = r.diagnostics.iter().filter(ours).filter(|d| d.is_error()).collect();
        assert!(errs.is_empty(), "{profile}: {errs:?}");
        let out = all_output(&root.join(dir));
        for vis in ALL {
            let page = root.join(dir).join(format!("lv-{vis}.html"));
            let tag_page = root.join(dir).join(format!("tag-tg{vis}.html"));
            if writes.contains(vis) {
                assert_present(&root.join(dir), profile, vis);
                assert!(out.contains(&format!("ROW-lv-{vis}")), "{profile}: lv-{vis} missing from the query listing");
                assert!(tag_page.exists(), "{profile}: no page for the tag of {vis} entries");
            } else {
                assert!(!page.exists(), "{profile} writes lv-{vis}");
                assert_no_trace(&root.join(dir), profile, vis);
            }
        }
        // the tag every level carries: its page lists exactly what the profile writes
        let all = std::fs::read_to_string(root.join(dir).join("tag-tgall.html")).unwrap();
        for vis in ALL {
            assert_eq!(all.contains(&format!("CARRIER-lv-{vis}")), writes.contains(vis), "{profile}/{vis}: {all}");
        }
    }
}

/// The same outputs from a fresh project per profile (nothing carried over
/// from a build of a higher level in the same process or store).
#[test]
fn a_clean_build_of_a_level_agrees() {
    let (_t, root) = setup();
    Project::open_with(&root, opts()).unwrap().build(Some("private"));
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("shared"));
    for vis in ["public", "shared"] {
        assert_present(&root.join("output/shared"), "shared", vis);
    }
    for vis in ["collab", "other", "draft", "private"] {
        assert_no_trace(&root.join("output/shared"), "shared", vis);
    }
}

/// One process building from the top down: a lower level's build takes
/// nothing from the higher one built just before it (caches, the store).
#[test]
fn building_down_the_order_in_one_process_leaks_nothing() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let down: &[(&str, &[&str])] = &[
        ("private", ALL),
        ("collab", &["public", "shared", "collab"]),
        ("shared", &["public", "shared"]),
        ("other", &["public", "other"]),
        ("public", &["public"]),
    ];
    // twice: the second round finds every output directory already written
    for round in 0..2 {
        for (profile, writes) in down {
            f.build(Some(profile));
            let dir = root.join(format!("output/{profile}"));
            for vis in ALL {
                if writes.contains(vis) {
                    assert_present(&dir, &format!("{profile} (round {round})"), vis);
                } else {
                    assert_no_trace(&dir, &format!("{profile} (round {round})"), vis);
                }
            }
        }
    }
}

/// Raising an entry's level takes it out of the lower sites on the next
/// (incremental) build: its page, asset, feed item and search terms go, and
/// lowering it brings them back.
#[test]
fn raising_a_level_removes_the_entry_from_lower_builds() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let p = root.join("entries/lv-moved.hel");
    let moved =
        |vis: &str| entry(vis, "").replace(&format!("QQ{vis}"), "QQmoved").replace(&format!("tg{vis}"), "tgmoved");
    let write = |f: &mut Project, vis: &str| {
        std::fs::write(&p, moved(vis)).unwrap();
        std::fs::write(
            root.join("assets/lv-moved.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"><text>ASSETQQmoved</text></svg>",
        )
        .unwrap();
        std::fs::write(&p, moved(vis).replace(&format!("lv-{vis}.svg"), "lv-moved.svg")).unwrap();
        f.apply_changes(std::slice::from_ref(&p));
    };
    let has = |profile: &str| {
        let dir = root.join(format!("output/{profile}"));
        let out = all_output(&dir).to_lowercase();
        let any = out.contains("qqmoved") || out.contains("lv-moved") || out.contains("tgmoved");
        let all = dir.join("lv-moved.html").exists() && out.contains("body qqmoved") && out.contains("assetqqmoved");
        assert!(any == all, "{profile}: lv-moved is half there: {}", where_in(&out, "moved"));
        all
    };
    for (vis, shared, collab) in [
        ("shared", true, true),
        ("collab", false, true),
        ("private", false, false),
        ("collab", false, true),
        ("shared", true, true),
        ("other", false, false),
    ] {
        write(&mut f, vis);
        f.build(Some("shared"));
        f.build(Some("collab"));
        f.build(Some("public"));
        assert_eq!(has("shared"), shared, "lv-moved at {vis}, shared site");
        assert_eq!(has("collab"), collab, "lv-moved at {vis}, collab site");
        assert!(!has("public"), "lv-moved at {vis}, public site");
    }
}

/// An entry may not name (link, transclude, import) an entry of a level
/// that some profile writing it leaves out: up the order, or across it.
#[test]
fn naming_an_entry_above_or_beside_is_an_error() {
    let (_t, root) = setup();
    std::fs::write(root.join("entries/lv-up.hel"), entry("shared", "See @lv-collab.")).unwrap();
    std::fs::write(root.join("entries/lv-across.hel"), entry("other", "See @lv-shared.")).unwrap();
    std::fs::write(root.join("entries/lv-down.hel"), entry("collab", "See @lv-shared.")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    let vis: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.diagnostic.code == "E-VISIBILITY")
        .map(|d| format!("{} {}", d.entry.as_ref().unwrap(), d.diagnostic.message))
        .collect();
    assert_eq!(vis.len(), 2, "{vis:?}");
    assert!(vis.iter().any(|m| m.starts_with("lv-up ") && m.contains("`lv-collab`, which is collab")), "{vis:?}");
    assert!(vis.iter().any(|m| m.starts_with("lv-across ") && m.contains("`lv-shared`, which is shared")), "{vis:?}");
}

#[test]
fn an_undeclared_level_is_an_error_and_is_never_written() {
    let (_t, root) = setup();
    std::fs::write(root.join("entries/lv-typo.hel"), entry("colab", "")).unwrap();
    // under a kind (whose `visibility` field lists the levels) as well
    let kinded = entry("colab", "").replace("#helia.meta(", "#import \"@base/note\": note\n#show: note\n#helia.meta(");
    std::fs::write(root.join("entries/lv-typo2.hel"), kinded).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let check = f.check(false);
    for id in ["lv-typo", "lv-typo2"] {
        let d: Vec<_> =
            check.diagnostics.iter().filter(|d| d.entry.as_ref().is_some_and(|e| e.as_str() == id)).collect();
        assert!(d.iter().any(|d| d.is_error() && d.diagnostic.message.contains("colab")), "{id}: {d:?}");
    }
    for (profile, dir) in [("private", "output/private"), ("collab", "output/collab"), ("public", "output/public")] {
        f.build(Some(profile));
        for id in ["lv-typo", "lv-typo2"] {
            assert!(
                !root.join(dir).join(format!("{id}.html")).exists(),
                "{profile} writes {id}, of an undeclared level"
            );
        }
        assert!(!all_output(&root.join(dir)).contains("QQcolab"), "{profile} leaks the entry");
    }
}
