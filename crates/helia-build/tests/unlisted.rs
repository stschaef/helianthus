//! Unlisted entries (`[project] unlisted-tags`, or the tag "unlisted"): built
//! and reachable by link, but left out of listings (query-list, related,
//! backlinks, index pages) unless a listing asks for them.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn page(root: &camino::Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("output/private/{id}.html"))).unwrap_or_else(|e| panic!("{id}: {e}"))
}

const HUMAN: &str = "#helia.meta(title: [Human note], tags: (\"shared\",))\n\nWritten by hand.\n";
const AGENT: &str = "#helia.meta(title: [Agent log], tags: (\"shared\", \"agent-authored\"))\n\nSee @un-human.\n";
// Listed, shares the tag, and is not linked from the agent log: related to it.
const OTHER: &str = "#helia.meta(title: [Other note], tags: (\"shared\",))\n\nAlso by hand.\n";
const MARKED: &str = "#helia.meta(title: [Scratch], tags: (\"shared\", \"unlisted\"))\n\nScratch.\n";

fn listing(extra: &str) -> String {
    format!(
        "#import \"@base/query\": query-list\n#helia.meta(title: [Listing])\n\n#query-list(```\n?X -: tag ?X \"shared\"\norder by ?X\n```, each: r => [ROW-#r.X ]{extra})\n"
    )
}

fn index(extra: &str) -> String {
    format!(
        "#import \"@base/index\": index\n#show: index\n#helia.meta(title: [Shared], of-tag: \"shared\", sort: \"id\"{extra})\n"
    )
}

#[test]
fn unlisted_entries_are_left_out_of_listings() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(
        root.join("helia.toml"),
        toml.replacen("[project]\n", "[project]\nunlisted-tags = [\"agent-authored\"]\n", 1),
    )
    .unwrap();
    let w = |id: &str, s: &str| std::fs::write(root.join(format!("entries/{id}.hel")), s).unwrap();
    w("un-human", HUMAN);
    w("un-agent", AGENT);
    w("un-marked", MARKED);
    w("un-other", OTHER);
    w("un-list", &listing(""));
    w("un-list-all", &listing(", include-unlisted: true"));
    w("un-index", &index(""));
    w("un-index-all", &index(", include-unlisted: true"));
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    let ours: Vec<_> = r
        .diagnostics
        .iter()
        .filter(|d| d.is_error() && d.entry.as_ref().is_some_and(|e| e.as_str().starts_with("un-")))
        .collect();
    assert!(ours.is_empty(), "{ours:#?}");

    // query-list
    let list = page(&root, "un-list");
    assert!(list.contains("ROW-un-human"), "{list}");
    assert!(!list.contains("ROW-un-agent") && !list.contains("ROW-un-marked"), "{list}");
    let all = page(&root, "un-list-all");
    assert!(all.contains("ROW-un-agent") && all.contains("ROW-un-marked"), "{all}");

    // index pages
    let idx = page(&root, "un-index");
    assert!(
        idx.contains("un-human.html") && !idx.contains("un-agent.html") && !idx.contains("un-marked.html"),
        "{idx}"
    );
    let idx = page(&root, "un-index-all");
    assert!(idx.contains("un-agent.html") && idx.contains("un-marked.html"), "{idx}");

    // related and backlinks of a listed entry skip unlisted ones
    let human = page(&root, "un-human");
    let footer = &human[human.find("<footer").unwrap_or(0)..];
    assert!(!footer.contains("un-agent") && !footer.contains("un-marked"), "{footer}");

    // the unlisted entry's page is built, and relates to listed entries (not to
    // un-human, which its body links to: related leaves linked entries out)
    let agent = page(&root, "un-agent");
    let footer = &agent[agent.find("<footer").unwrap_or(0)..];
    assert!(footer.contains("un-other.html") && !footer.contains("un-human.html"), "{footer}");
}
