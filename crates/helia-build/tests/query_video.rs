//! `@base/query` rows (expanded by default, each carrying its entry's date
//! for the in-page sort) and the `@base/video` embed.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

fn page(root: &camino::Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("output/private/{id}.html"))).unwrap_or_else(|e| panic!("{id}: {e}"))
}

#[test]
fn query_rows_are_expanded_and_sortable() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    let w = |id: &str, s: &str| std::fs::write(root.join(format!("entries/{id}.hel")), s).unwrap();
    w("qv-old", "#helia.meta(title: [Older], date: \"2020-01-02\", tags: (\"qv\",))\n\nOld body.\n");
    w("qv-new", "#helia.meta(title: [Newer], date: \"2024-05-06\", tags: (\"qv\",))\n\nNew body.\n");
    w("qv-undated", "#helia.meta(title: [Undated], tags: (\"qv\",))\n\nNo date.\n");
    w(
        "qv-list",
        "#import \"@base/query\": query-list\n#helia.meta(title: [List])\n\n#query-list(```\n?X -: tag ?X \"qv\"\norder by ?X\n```)\n",
    );
    w(
        "qv-folded",
        "#import \"@base/query\": query-list\n#helia.meta(title: [Folded])\n\n#query-list(```\n?X -: tag ?X \"qv\"\norder by ?X\n```, expanded: false)\n",
    );
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("private"));

    let list = page(&root, "qv-list");
    for (id, date) in [("qv-new", "20240506"), ("qv-old", "20200102"), ("qv-undated", "0")] {
        let item = format!("class=\"helia-query-item\" data-entry=\"{id}\" data-date=\"{date}\"");
        assert!(list.contains(&item), "missing {item}:\n{list}");
    }
    // Expanded by default: the transcluded bodies are open.
    let t = &list[list.find("data-entry=\"qv-new\"").unwrap()..];
    let t = &t[..t.find("</section>").unwrap()];
    assert!(t.contains("<details open>") && t.contains("New body."), "{t}");
    // `expanded: false` folds them.
    let folded = page(&root, "qv-folded");
    let t = &folded[folded.find("data-entry=\"qv-new\"").unwrap()..];
    let t = &t[..t.find("</section>").unwrap()];
    assert!(!t.contains("<details open>"), "{t}");
}

#[test]
fn video_embeds_through_the_widget() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(
        root.join("entries/qv-video.hel"),
        "#import \"@base/video\": video\n#helia.meta(title: [Talk])\n\n#video(\"https://www.youtube.com/watch?v=U8MI2a_BHHo\", title: \"LLL\")\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    let errs: Vec<_> = r
        .diagnostics
        .iter()
        .filter(|d| d.is_error() && d.entry.as_ref().is_some_and(|e| e.as_str() == "qv-video"))
        .collect();
    assert!(errs.is_empty(), "{errs:#?}");
    let p = page(&root, "qv-video");
    assert!(p.contains("data-widget=\"base-video\""), "{p}");
    // No raw iframe in the page: the widget builds it; the fallback is a link.
    assert!(!p.contains("<iframe"), "{p}");
    assert!(p.contains("href=\"https://www.youtube.com/watch?v=U8MI2a_BHHo\""), "{p}");
}
