//! Reference pages show their citation data: the "Cite" section (the
//! `helia-cite-formats` widget over a BibTeX + hayagriva YAML fallback with
//! copy attributes), `<id>.bib` / `<id>.yml` next to the page, the library
//! widget's BibTeX equal to the page's, reference lists linking to the
//! reference pages, and deterministic output.

use camino::Utf8Path;
use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const ENTRIES: &[(&str, &str)] = &[
    (
        "lovelace1843",
        r#"#import "@base/reference": reference
#show: reference
#helia.meta(title: [Notes & Sketches: 100% on \$x\_1\$ \#1], entry-type: "article", author: ("Ada Lovelace",), year: 1843, container: "Scientific Memoirs", volume: "3", pages: "666-731", doi: "10.1000/ada")
"#,
    ),
    (
        "verbatim-ref",
        r#"#import "@base/reference": reference
#show: reference
#helia.meta(title: [From the Source], entry-type: "book", bibtex: "@book{Some_Key_1990,\n  title = {From the Source},\n  publisher = {Pub},\n  year = {1990}\n}")
"#,
    ),
    (
        "cite-lib",
        r#"#import "@base/library": library
#helia.meta(title: [Library])
#library()
"#,
    ),
];

fn setup() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("minimal");
    for (id, src) in ENTRIES {
        std::fs::write(root.join(format!("entries/{id}.hel")), src).unwrap();
    }
    (t, root)
}

fn read(p: &Utf8Path) -> String {
    std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The "Cite" section of a page: from its opening div through the
/// download line.
fn cite_section(page: &str) -> String {
    let start = page.find("<div class=\"helia-cite helia-collapsible\">").expect("Cite section");
    let rest = &page[start..];
    let end = rest.find("<div class=\"helia-cite-files\">").expect("download line");
    let end = end + rest[end..].find("</div>").unwrap() + "</div>".len();
    rest[..end].to_string()
}

#[test]
fn reference_pages_show_citation_data() {
    let (_t, root) = setup();
    let mut f = Project::open_with(&root, opts()).unwrap();
    let r = f.build(Some("private"));
    let errs: Vec<String> = r
        .diagnostics
        .iter()
        .filter(|d| d.is_error() && d.diagnostic.code.as_ref() != "E-WIDGET")
        .map(|d| f.render_diagnostic(d))
        .collect();
    assert!(errs.is_empty(), "{errs:#?}");
    let out = root.join("output/private");

    // Hand-written reference: generated BibTeX (escaped), hayagriva YAML.
    let page = read(&out.join("lovelace1843.html"));
    let cite = cite_section(&page);
    assert!(cite.contains("data-widget=\"helia-cite-formats\""), "{cite}");
    assert!(cite.contains("data-format=\"bibtex\" data-copy=\"true\""), "{cite}");
    assert!(cite.contains("data-format=\"hayagriva\""), "{cite}");
    assert!(cite.contains("data-copy=\"@lovelace1843\""), "{cite}");
    assert!(
        cite.contains(
            "<details>\n<summary class=\"helia-group-summary\"><span class=\"helia-group-title\">hayagriva YAML (typst)"
        ),
        "YAML collapsed: {cite}"
    );
    assert!(cite.contains("href=\"lovelace1843.bib\"") && cite.contains("href=\"lovelace1843.yml\""), "{cite}");
    assert!(page.contains("widgets/helia-cite-formats-"), "widget bundle linked");
    insta::assert_snapshot!("cite_section_lovelace", cite);

    let bib = read(&out.join("lovelace1843.bib"));
    assert_eq!(
        bib,
        "@article{lovelace1843,\n  author = {Ada Lovelace},\n  title = {Notes \\& Sketches: 100\\% on \\$x\\_1\\$ \\#1},\n  journal = {Scientific Memoirs},\n  year = {1843},\n  volume = {3},\n  pages = {666--731},\n  doi = {10.1000/ada}\n}\n"
    );
    let yml = read(&out.join("lovelace1843.yml"));
    let lib = helia_extern::Bibliography::from_yaml(&yml).expect("the .yml parses with hayagriva");
    assert!(lib.contains("lovelace1843"));
    // The widget props carry exactly the file contents.
    let props_at = page.find("data-props=\"").unwrap() + "data-props=\"".len();
    let props_end = props_at + page[props_at..].find('"').unwrap();
    let props: serde_json::Value = serde_json::from_str(&unescape(&page[props_at..props_end])).unwrap();
    assert_eq!(props["bibtex"].as_str().unwrap().trim(), bib.trim());
    assert_eq!(props["hayagriva"].as_str().unwrap(), yml);
    assert_eq!(props["key"], "lovelace1843");

    // A verbatim `bibtex` field is shown re-keyed to the entry ID.
    let vb = read(&out.join("verbatim-ref.bib"));
    assert_eq!(vb, "@book{verbatim-ref,\n  title = {From the Source},\n  publisher = {Pub},\n  year = {1990}\n}\n");
    assert!(read(&out.join("verbatim-ref.yml")).starts_with("verbatim-ref:\n"));

    // Bibliography virtual entries get the same section and files.
    let k = read(&out.join("knuth84.html"));
    assert!(cite_section(&k).contains("@article{knuth84,"));
    assert!(read(&out.join("knuth84.bib")).starts_with("@article{knuth84,\n"));
    assert!(helia_extern::Bibliography::from_yaml(&read(&out.join("knuth84.yml"))).is_ok());

    // The library widget copies the same BibTeX the pages show.
    let libpage = read(&out.join("cite-lib.html"));
    let at = libpage.find("data-widget=\"base-library\"").expect("library mount");
    let p0 = at + libpage[at..].find("data-props=\"").unwrap() + "data-props=\"".len();
    let p1 = p0 + libpage[p0..].find('"').unwrap();
    let lp: serde_json::Value = serde_json::from_str(&unescape(&libpage[p0..p1])).unwrap();
    let rows = lp["rows"].as_array().unwrap();
    for id in ["lovelace1843", "verbatim-ref", "knuth84"] {
        let row = rows.iter().find(|r| r["id"] == id).unwrap_or_else(|| panic!("{id} in library"));
        assert_eq!(row["bibtex"].as_str().unwrap().trim(), read(&out.join(format!("{id}.bib"))).trim(), "{id}");
    }

    // Reference lists link each item to its reference page.
    let citing = std::fs::read_dir(root.join("entries"))
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let s = std::fs::read_to_string(e.path()).ok()?;
            (s.contains("@knuth84") || s.contains("cite(\"knuth84\"")).then(|| e.path())
        })
        .next()
        .expect("a fixture entry citing knuth84");
    let id = citing.file_stem().unwrap().to_str().unwrap();
    let p = read(&out.join(format!("{id}.html")));
    let item = &p[p.find("<div class=\"helia-reference\" data-key=\"knuth84\"").expect("reference item")..];
    let item = &item[..item.find("</div>").unwrap()];
    assert!(item.contains("<a class=\"helia-entry-link\" href=\"knuth84.html\""), "{item}");

    // Deterministic: a fresh build of a copy writes identical files.
    let (_t2, root2) = setup();
    let mut f2 = Project::open_with(&root2, opts()).unwrap();
    f2.build(Some("private"));
    let out2 = root2.join("output/private");
    for file in ["lovelace1843.bib", "lovelace1843.yml", "knuth84.bib", "knuth84.yml", "lovelace1843.html"] {
        assert_eq!(read(&out.join(file)), read(&out2.join(file)), "{file}");
    }

    // Export of every reference, and a query-selected subset.
    let all = f.references_cite_data(Some("private"), None).unwrap();
    let keys: Vec<&str> = all.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["knuth84", "lovelace1843", "verbatim-ref"]);
    let sub = f.references_cite_data(Some("private"), Some("?X -: author ?X \"Ada Lovelace\"")).unwrap();
    assert_eq!(sub.len(), 1);
    assert_eq!(sub[0].bibtex.trim(), bib.trim());
}
