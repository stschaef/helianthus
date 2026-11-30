//! Profile isolation: queries evaluated for a page under a
//! profile see only the facts of entries visible under that profile (plus
//! the base library and the bibliography), so a public page never lists a
//! private entry, not even as plain text.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const INDEX: &str = "#helia.meta(title: [Shared index], visibility: \"public\")

#let _rows = helia.query(```
?X -: tag ?X \"shared\"
order by ?X
```)
#for r in _rows [
  - ROW-#r.X
]
";

const PUBLIC: &str = "#helia.meta(title: [Open notes], tags: (\"shared\",), visibility: \"public\")\n\nPublic body.\n";

fn private(vis: &str) -> String {
    format!(
        "#helia.meta(title: [Secret plans], tags: (\"shared\",), visibility: \"{vis}\")\n\nSee #helia.link(\"sec-open\").\n"
    )
}

fn page(root: &camino::Utf8Path, profile: &str, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("output/{profile}/{id}.html"))).unwrap()
}

#[test]
fn public_queries_do_not_see_private_entries() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-index.hel"), INDEX).unwrap();
    std::fs::write(root.join("entries/sec-open.hel"), PUBLIC).unwrap();
    let secret = root.join("entries/sec-hidden.hel");
    std::fs::write(&secret, private("private")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();

    let r = f.build(Some("public"));
    assert!(!r.rebuilt.iter().any(|id| id.as_str() == "sec-hidden"));
    let index = page(&root, "public", "sec-index");
    assert!(index.contains("ROW-sec-open"), "public entries are listed: {index}");
    assert!(!index.contains("sec-hidden"), "a private entry leaked into a public query: {index}");
    // Backlinks (a derived relation) are filtered too.
    let open = page(&root, "public", "sec-open");
    assert!(!open.contains("Secret plans") && !open.contains("sec-hidden"), "private backlink leaked: {open}");

    // The private profile sees everything.
    f.build(Some("private"));
    let index = page(&root, "private", "sec-index");
    assert!(index.contains("ROW-sec-open") && index.contains("ROW-sec-hidden"), "{index}");
    assert!(page(&root, "private", "sec-open").contains("Secret plans"));

    // Publishing the entry makes it appear; hiding it again removes it
    // (incrementally, in the same process).
    std::fs::write(&secret, private("public")).unwrap();
    f.apply_changes(std::slice::from_ref(&secret));
    f.build(Some("public"));
    assert!(page(&root, "public", "sec-index").contains("ROW-sec-hidden"));
    assert!(page(&root, "public", "sec-open").contains("Secret plans"));
    std::fs::write(&secret, private("private")).unwrap();
    f.apply_changes(std::slice::from_ref(&secret));
    f.build(Some("public"));
    assert!(!page(&root, "public", "sec-index").contains("sec-hidden"));
    assert!(!page(&root, "public", "sec-open").contains("Secret plans"));

    // A clean public build agrees with the incremental one.
    let mut clean = Project::open_with(&root, opts()).unwrap();
    std::fs::remove_dir_all(root.join("output/public")).unwrap();
    clean.build(Some("public"));
    assert!(!page(&root, "public", "sec-index").contains("sec-hidden"));

    // Previews of a hidden entry still work and may see it; previews of
    // public entries under the public profile do not see hidden entries.
    let html = clean.render_entry(&helia_core::EntryId::new("sec-index"), Some("public")).unwrap();
    assert!(!html.contains("sec-hidden"), "{html}");
    let html = clean.render_entry(&helia_core::EntryId::new("sec-hidden"), Some("public")).unwrap();
    assert!(html.contains("sec-open"), "{html}");
}

#[test]
fn build_diagnostics_count_only_what_the_profile_publishes() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    // A private entry with an error; a private library with an error that a
    // public entry imports from.
    std::fs::write(
        root.join("entries/sec-broken.hel"),
        "#helia.meta(title: [Broken draft], visibility: \"private\")\n\n#undefined-in-draft\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/sec-lib.hel"),
        "#helia.meta(title: [Private lib], visibility: \"private\")\n#let helper = 1\n#undefined-in-lib\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/sec-user.hel"),
        "#import \"sec-lib\": helper\n#helia.meta(title: [Uses lib], visibility: \"public\")\n\n#helper\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let ids = |r: &helia_build::BuildReport| -> Vec<String> {
        r.diagnostics.iter().filter(|d| d.is_error()).filter_map(|d| d.entry.as_ref().map(|e| e.to_string())).collect()
    };
    let public = f.build(Some("public"));
    let pub_ids = ids(&public);
    assert!(!pub_ids.iter().any(|e| e == "sec-broken"), "unpublished entry reported: {pub_ids:?}");
    assert!(pub_ids.iter().any(|e| e == "sec-lib"), "an imported (unpublished) library matters: {pub_ids:?}");
    let private = f.build(Some("private"));
    let priv_ids = ids(&private);
    assert!(priv_ids.iter().any(|e| e == "sec-broken") && priv_ids.iter().any(|e| e == "sec-lib"), "{priv_ids:?}");
    // `check` reports everything regardless of profile.
    let check = f.check(false);
    assert!(check.diagnostics.iter().any(|d| d.entry.as_ref().is_some_and(|e| e.as_str() == "sec-broken")));
    // Removing the published importer makes the library irrelevant to public.
    std::fs::remove_file(root.join("entries/sec-user.hel")).unwrap();
    f.apply_changes(&[root.join("entries/sec-user.hel")]);
    let public = f.build(Some("public"));
    assert!(!ids(&public).iter().any(|e| e.starts_with("sec-")), "{:?}", ids(&public));
}

/// B-21: an unknown profile name is `E-CONFIG` and writes nothing (it used to
/// fall back to the built-in profile, publishing private entries to `output/`).
#[test]
fn unknown_profile_is_an_error_and_writes_nothing() {
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-hidden.hel"), private("private")).unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("pubic"));
    assert_eq!(r.errors, 1);
    assert_eq!(r.diagnostics[0].diagnostic.code, "E-CONFIG");
    assert!(r.diagnostics[0].diagnostic.message.contains("`public`"), "{:?}", r.diagnostics);
    assert!(!root.join("output/sec-hidden.html").exists());
}

/// B-06: `#set text(lang: ..)` sets the page's `<html lang>`.
#[test]
fn set_text_lang_sets_html_lang() {
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-de.hel"), "#helia.meta(title: [De])\n#set text(lang: \"de\")\nHallo.\n")
        .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    assert!(page(&root, "public", "sec-de").contains("<html lang=\"de\">"));
}

/// Private is infective: a public entry that links to, transcludes, cites or
/// imports a private one is `E-VISIBILITY`, in every build (the check runs
/// against all profiles, so the private build already reports what would
/// break the public one).
#[test]
fn public_entries_cannot_depend_on_private_ones() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-hidden.hel"), private("private")).unwrap();
    std::fs::write(
        root.join("entries/sec-lib.hel"),
        "#helia.meta(title: [Lib], visibility: \"private\")\n#let x = 1\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/sec-pub.hel"),
        "#import \"sec-lib\": x\n#helia.meta(title: [Pub], visibility: \"public\")\n\n\
         See @sec-hidden and #x.\n\n#helia.transclude(\"sec-hidden\")\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/sec-ok.hel"),
        "#helia.meta(title: [Ok], visibility: \"private\")\n\nSee @sec-pub.\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    for profile in ["private", "public"] {
        let r = f.build(Some(profile));
        let vis: Vec<String> = r
            .diagnostics
            .iter()
            .filter(|d| d.diagnostic.code == "E-VISIBILITY")
            .map(|d| format!("{} {}", d.entry.as_ref().unwrap(), d.diagnostic.message))
            .collect();
        assert!(vis.iter().all(|m| m.starts_with("sec-pub ")), "{profile}: {vis:?}");
        for what in ["links to `sec-hidden`", "transcludes `sec-hidden`", "imports `sec-lib`"] {
            assert!(vis.iter().any(|m| m.contains(what)), "{profile}: no `{what}` in {vis:?}");
        }
    }
    // Publishing the targets clears the errors (incrementally).
    for (file, src) in [
        ("entries/sec-hidden.hel", private("public")),
        ("entries/sec-lib.hel", "#helia.meta(title: [Lib], visibility: \"public\")\n#let x = 1\n".to_string()),
    ] {
        std::fs::write(root.join(file), src).unwrap();
        f.apply_changes(&[root.join(file)]);
    }
    let r = f.build(Some("public"));
    assert!(!r.diagnostics.iter().any(|d| d.diagnostic.code == "E-VISIBILITY"), "{:?}", r.diagnostics);
}

/// Nothing a profile publishes names an entry it does not write: not the
/// page (no `data-entry`, no ID as link text), not the sidecar, `facts.json`
/// or `content.json`, and not a query over the facts, even where the public
/// entry states a fact about the private one (a link, or metadata naming
/// it by a plain string).
#[test]
fn public_outputs_never_name_private_entries() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-hidden.hel"), private("private")).unwrap();
    std::fs::write(
        root.join("entries/sec-pub.hel"),
        "#helia.meta(title: [Pub], visibility: \"public\", advisor: \"sec-hidden\")\n\n\
         See #helia.link(\"sec-hidden\")[the plans] and #helia.link(\"sec-hidden\").\n",
    )
    .unwrap();
    std::fs::write(
        root.join("entries/sec-index.hel"),
        "#helia.meta(title: [Index], visibility: \"public\")\n\n\
         #for r in helia.query(```\n?X ?Y -: link ?X ?Y\n```) [\n  - LINK-#(r.X)-#(r.Y)\n]\n\
         #for r in helia.query(```\n?X ?Y -: meta ?X \"advisor\" ?Y\n```) [\n  - META-#(r.X)-#(r.Y)\n]\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("public"));
    let out = root.join("output/public");
    for file in ["sec-pub.html", "sec-pub.json", "sec-pub.content.json", "facts.json", "sec-index.html"] {
        let Ok(s) = std::fs::read_to_string(out.join(file)) else { continue };
        assert!(!s.contains("sec-hidden"), "{file} names the private entry: {s}");
    }
    let pub_page = page(&root, "public", "sec-pub");
    assert!(pub_page.contains("the plans"), "a link's own text stays: {pub_page}");
    // The private build still has it all.
    f.build(Some("private"));
    let index = page(&root, "private", "sec-index");
    assert!(index.contains("LINK-sec-pub-sec-hidden") && index.contains("META-sec-pub-sec-hidden"), "{index}");
}

/// A public page listing entries from a query may link what the query
/// returns: under each profile its queries see only what that profile
/// writes, so such a link never reaches a private entry and is not
/// `E-VISIBILITY` (in the private build either).
#[test]
fn query_listings_in_public_pages_are_not_visibility_errors() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/sec-hidden.hel"), private("private")).unwrap();
    std::fs::write(root.join("entries/sec-open.hel"), PUBLIC).unwrap();
    std::fs::write(
        root.join("entries/sec-index.hel"),
        "#helia.meta(title: [Index], visibility: \"public\")\n\n\
         #for r in helia.query(```\n?X -: tag ?X \"shared\"\n```) [\n  - #helia.link(r.X)\n]\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    for profile in ["private", "public"] {
        let r = f.build(Some(profile));
        assert!(!r.diagnostics.iter().any(|d| d.diagnostic.code == "E-VISIBILITY"), "{profile}: {:?}", r.diagnostics);
    }
    let index = page(&root, "public", "sec-index");
    assert!(index.contains("sec-open") && !index.contains("sec-hidden") && !index.contains("Secret"), "{index}");
}

/// facts.json holds only facts stated by entries the profile writes: a private
/// kind module's `kind-of("its-kind", ..)` (whose first argument is a string,
/// not an entry) stays out of the public one.
#[test]
fn public_facts_json_has_no_facts_of_private_entries() {
    helia_testing::pin_time();
    let (_t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(
        root.join("entries/sec-kindmod.hel"),
        "#helia.meta(title: [Kind module], visibility: \"private\")\n\
         #let secretkind = helia.kind(name: \"secretkind\", extends: \"note\")\n",
    )
    .unwrap();
    let mut f = Project::open_with(&root, opts()).unwrap();
    f.build(Some("private"));
    let private = std::fs::read_to_string(root.join("output/private/facts.json")).unwrap();
    assert!(private.contains("secretkind"), "the private build states it: {private}");
    f.build(Some("public"));
    let public = std::fs::read_to_string(root.join("output/public/facts.json")).unwrap();
    assert!(!public.contains("secretkind") && !public.contains("sec-kindmod"), "{public}");
}
