//! Purpose, constraints and concepts: `docs/manual/overview.md` and
//! `docs/manual/concepts.md`. Performance constraints (S1-01,
//! S1-02) live in `tests/perf.rs`.

use helia_conformance::*;

fn page(f: &TempProject, id: &str) -> String {
    f.read(&format!("output/{id}.html"))
}

// ------------------------------------------------------------------ section 1

/// S1-04 / Moverview-02: extensibility without predeclaration: a new kind, a
/// foreign renderer (extern) and a new relation are declared in ordinary
/// entries and work without any compiler change.
#[test]
fn s1_04_kinds_externs_relations_declared_in_entries() {
    let f = TestProject::new()
        .entry(
            "t-kind",
            r#"#import "@base/note": page-layout
#helia.meta(title: [Recipe kind])
#let recipe-layout(entry, body) = page-layout(entry, body, extra: helia.group("recipe", [Bon appetit.]))
#let recipe = helia.kind(
  name: "recipe",
  extends: "note",
  fields: (serves: (type: "number", default: 2)),
  relations: (serves: ("serves",)),
  layout: recipe-layout,
)
#let shout = helia.extern(name: "shout", args: (src: "string"), returns: "text",
  run: (command: ("fake-extern", "text"), stdin: (src) => src, stdout: "text", timeout: 30))
"#,
        )
        .entry(
            "t-0001",
            "#import \"t-kind\": recipe, shout\n#show: recipe\n#helia.meta(title: [Soup], serves: 4)\n\nExtern: #shout(\"abc\")\n",
        )
        .build();
    f.build(&[]).ok();
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("kind", &["t-0001", "recipe"]), "{:?}", facts.0);
    assert!(facts.has("serves", &["t-0001", "4"]), "user-declared relation: {:?}", facts.0);
    let html = page(&f, "t-0001");
    assert!(html_text(&html).contains("Bon appetit."), "kind layout applied: {html}");
    let out = helia_core::Hash::of(b"abc").to_hex();
    assert!(html.contains(&out), "extern (fake-extern text: blake3 of stdin) ran: {html}");
    assert!(!html.contains("helia-error"), "{html}");
}

/// S1-05 / Moverview-03: `$...$` is typst math with no annotation (the
/// built-in island).
#[test]
fn s1_05_dollar_math_is_typst_math() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [M])\n\nInline $x^2 + 1$ and\n\n$ sum_(i=1)^n i $\n")
        .build();
    f.build(&[]).ok();
    let html = page(&f, "t-0001");
    assert!(html.contains("helia-math"), "{html}");
    assert!(html.contains("<math"), "typst math renders to MathML by default: {html}");
}

/// S1-07 / Moverview-05: portability: any entry, with its transclusions,
/// exports to a self-contained PDF through the embedded typst engine.
#[test]
fn s1_07_any_entry_exports_to_pdf() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Parent])\n\nParent text.\n\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [Child])\n\nChild text with $a + b$.\n")
        .build();
    let out = f.root.join("p.pdf");
    let r = f.helia(&["pdf", "t-0001", "--out", out.as_str()]);
    r.ok();
    let bytes = std::fs::read(&out).expect("pdf written");
    assert!(bytes.starts_with(b"%PDF-"), "not a PDF");
    assert!(bytes.len() > 1000);
}

// ------------------------------------------------------------------ section 2

/// S2-01 / S2-02 / Mconcepts-01: a project is a directory with entries and
/// `helia.toml`; an entry is a file with extension `.hel` (other files under
/// the entries root are not entries).
#[test]
fn s2_02_entries_are_helia_files() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\n")
        .file("entries/t-0002.md", "# not an entry\n")
        .file("entries/t-0003.typ", "= not an entry\n")
        .file("entries/README", "nothing\n")
        .build();
    f.build(&[]).ok();
    let out = f.list("output");
    assert!(out.contains(&"t-0001.html".to_string()));
    assert!(
        !out.iter().any(|p| p.starts_with("t-0002") || p.starts_with("t-0003") || p.starts_with("README")),
        "{out:?}"
    );
    let q = f.helia(&["query", "?X -: entry ?X", "--json"]);
    q.ok();
    assert!(!q.stdout.contains("t-0002") && !q.stdout.contains("t-0003"), "{}", q.stdout);
}

/// S2-03 / S2-06 / Mconcepts-02: the ID is the file-name stem; directories
/// under the entries root are organizational only and do not affect the ID
/// (output path, sidecar, links).
#[test]
fn s2_06_subdirectories_do_not_affect_ids() {
    let f = TestProject::new()
        .file("entries/a/b/c/t-00AB.hel", "#helia.meta(title: [Deep])\n\nDeep entry.\n")
        .file("entries/x/t-0001.hel", "#helia.meta(title: [Top])\n\nSee @t-00AB.\n")
        .build();
    f.build(&[]).ok();
    assert!(f.exists("output/t-00AB.html"), "{:?}", f.list("output"));
    assert!(!f.exists("output/a/b/c/t-00AB.html"));
    assert_eq!(f.read_json("output/t-00AB.json")["id"], "t-00AB");
    let top = page(&f, "t-0001");
    assert!(top.contains("href=\"t-00AB.html\""), "{top}");
    let facts = f.sidecar_facts("output", "t-00AB");
    assert!(facts.has("path", &["t-00AB", "entries/a/b/c/t-00AB.hel"]), "{:?}", facts.0);
    // Moving the file to another directory keeps its identity.
    std::fs::create_dir_all(f.path("entries/elsewhere")).unwrap();
    std::fs::rename(f.path("entries/a/b/c/t-00AB.hel"), f.path("entries/elsewhere/t-00AB.hel")).unwrap();
    f.build(&[]).ok();
    assert!(page(&f, "t-0001").contains("href=\"t-00AB.html\""));
    assert!(f.exists("output/t-00AB.html"));
}

/// S2-07 / Mconcepts-03: two files with the same ID anywhere under the
/// entries roots are a build error `E-DUPLICATE-ID`.
#[test]
fn s2_07_duplicate_ids_are_a_build_error() {
    let f = TestProject::new()
        .file("entries/one/t-0001.hel", "#helia.meta(title: [First])\n")
        .file("entries/two/t-0001.hel", "#helia.meta(title: [Second])\n")
        .build();
    let d = f.check();
    let dup = d.expect("E-DUPLICATE-ID", "error");
    assert_eq!(dup.entry.as_deref(), Some("t-0001"));
    let b = f.build(&[]);
    b.code(1);
    assert!(b.stdout.contains("E-DUPLICATE-ID") || b.stderr.contains("E-DUPLICATE-ID"), "{b:?}");
}

/// S2-07: duplicates across two configured entry roots are also an error.
#[test]
fn s2_07_duplicate_ids_across_entry_roots() {
    let f = TestProject::new()
        .config("[project]\nentries = [\"entries\", \"more\"]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n")
        .entry("t-0001", "#helia.meta(title: [First])\n")
        .file("more/t-0001.hel", "#helia.meta(title: [Second])\n")
        .build();
    f.check().expect("E-DUPLICATE-ID", "error");
}

/// S2-04 / Mconcepts-04: `helia new` names the file by ID at creation: the
/// configured prefix and a base-36 counter (after `-0009` comes `-000A`,
/// after `-000Z` comes `-0010`), in the (first) entries root.
#[test]
fn s2_04_helia_new_prefix_and_base36_counter() {
    let f = TestProject::new().config("[project]\nid-prefix = \"zz\"\n").build();
    let r = f.helia(&["new", "--kind", "note", "--title", "First"]);
    r.ok();
    assert_eq!(r.stdout.trim(), "zz-0001");
    assert!(f.exists("entries/zz-0001.hel"));
    f.write("entries/sub/zz-0009.hel", "#helia.meta(title: [Nine])\n");
    let r = f.helia(&["new", "--kind", "note", "--title", "Ten"]);
    assert_eq!(r.stdout.trim(), "zz-000A", "{r:?}");
    f.write("entries/zz-000Z.hel", "#helia.meta(title: [Z])\n");
    let r = f.helia(&["new", "--kind", "note", "--title", "Next"]);
    assert_eq!(r.stdout.trim(), "zz-0010", "{r:?}");
    let r = f.helia(&["new", "--kind", "note", "--print-path"]);
    r.ok();
    assert_eq!(Utf8Path::new(r.stdout.trim()), f.path("entries/zz-0011.hel"), "{r:?}");
    // IDs with another prefix do not advance the counter.
    f.write("entries/other-00ZZ.hel", "#helia.meta(title: [Other])\n");
    let r = f.helia(&["new", "--kind", "note"]);
    assert_eq!(r.stdout.trim(), "zz-0012", "{r:?}");
}

/// S2-05 / S2-08 / Mconcepts-05: files are never renamed; titles are free
/// text and carry no identity (changing a title keeps the file, ID and links;
/// equal titles are fine).
#[test]
fn s2_08_titles_carry_no_identity() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Same title])\n\nSee @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Same title])\n")
        .build();
    f.check().assert_no_errors();
    f.build(&[]).ok();
    f.write("entries/t-0002.hel", "#helia.meta(title: [A completely new title])\n");
    let r = f.helia(&["set", "t-0002", "title", "Yet another"]);
    r.ok();
    f.build(&[]).ok();
    assert_eq!(f.list("entries"), vec!["t-0001.hel", "t-0002.hel"]);
    let html = page(&f, "t-0001");
    assert!(html.contains("href=\"t-0002.html\""), "{html}");
    assert!(f.exists("output/t-0002.html"));
}

/// S2-09 / Mconcepts-06: a label `<name>` on a block is addressable from
/// other entries as `<id:name>` (`@id:name` in prose, `helia.link("id:name")`).
#[test]
fn s2_09_labels_addressable_as_id_colon_name() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\n\n= Intro <intro>\n\nText.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\nSee @t-0001:intro and #helia.link(\"t-0001:intro\")[there].\n")
        .build();
    f.check().assert_no_errors();
    f.build(&[]).ok();
    let two = page(&f, "t-0002");
    assert_eq!(count(&two, "href=\"t-0001.html#intro\""), 2, "{two}");
    let one = page(&f, "t-0001");
    assert!(one.contains("id=\"intro\""), "anchor on the labelled block: {one}");
    assert!(f.sidecar_facts("output", "t-0001").has("label", &["t-0001", "intro"]));
}

/// S2-09: a reference to a label that does not exist is diagnosed.
#[test]
fn s2_09_unknown_label_is_diagnosed() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\n\n= Intro <intro>\n")
        .entry("t-0002", "#helia.meta(title: [Two])\n\nSee @t-0001:nope.\n")
        .build();
    let d = f.check();
    assert!(d.0.iter().any(|x| x.entry.as_deref() == Some("t-0002")), "no diagnostic for a dangling label: {d:#?}");
}

/// S2-10 / Mconcepts-07: an entry without `#show: kind` is a `note`.
#[test]
fn s2_10_entry_without_kind_is_a_note() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [Plain])\n").build();
    f.build(&[]).ok();
    assert!(f.sidecar_facts("output", "t-0001").has("kind", &["t-0001", "note"]));
}

/// S2-11 / Mconcepts-08: facts are tuples extracted from the elaborated
/// source (`tag("t-0001", "algebra")`), never from rendered output: text
/// that merely renders like a link produces no `link` fact.
#[test]
fn s2_11_facts_from_source_not_output() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [One], tags: (\"algebra\",))\n\n`@t-0002` in raw text, and a real link @t-0003.\n",
        )
        .entry("t-0002", "#helia.meta(title: [Two])\n")
        .entry("t-0003", "#helia.meta(title: [Three])\n")
        .build();
    f.build(&[]).ok();
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("tag", &["t-0001", "algebra"]));
    assert!(facts.has("link", &["t-0001", "t-0003"]));
    assert!(!facts.has("link", &["t-0001", "t-0002"]), "{:?}", facts.0);
}

/// S2-12 / Mconcepts-09: a query is a Datalog program run by the host and
/// returned to the language as data (an array of dictionaries keyed by
/// variable).
#[test]
fn s2_12_query_returns_array_of_dicts() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [A], tags: (\"x\",))\n")
        .entry("t-0002", "#helia.meta(title: [B], tags: (\"x\",))\n")
        .entry(
            "t-0003",
            "#helia.meta(title: [Q])\n#let rows = helia.query(\"?E -: tag ?E \\\"x\\\" order by ?E\")\nTYPE=#type(rows); LEN=#rows.len(); #for r in rows [ROW:#type(r):#r.keys().join(\",\") END ]\n",
        )
        .build();
    f.build(&[]).ok();
    let t = html_text(&page(&f, "t-0003")).replace(' ', "");
    assert!(t.contains("TYPE=array"), "{t}");
    assert!(t.contains("LEN=2"), "{t}");
    assert_eq!(count(&t, "ROW:dictionary:EEND"), 2, "{t}");
}

/// S2-13 / Mconcepts-10: an extern's result is cached by content hash: an
/// unchanged call does not run the command again, even in a new process.
#[test]
fn s2_13_extern_results_cached_by_content_hash() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            r#"#helia.meta(title: [E])
#let ext = helia.extern(name: "ext", args: (src: "string"), returns: "svg",
  run: (command: ("fake-extern", "svg"), stdin: (src) => src, stdout: "svg", timeout: 30))
#ext("one") #ext("two") #ext("one")
"#,
        )
        .build();
    // (Extern commands run with a cleared environment, so FAKE_EXTERN_LOG
    // does not reach them; the build report counts runs.)
    let (r, v) = f.build_json(&[]);
    r.ok();
    assert_eq!(v["externs_run"], 2, "one run per distinct input: {v}");
    let (r, v) = f.build_json(&[]);
    r.ok();
    assert_eq!(v["externs_run"], 0, "cached across processes: {v}");
}

/// S2-14 / Mconcepts-11: an asset is a binary file addressed by content hash.
#[test]
fn s2_14_assets_addressed_by_content_hash() {
    let bytes = b"<svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/></svg>";
    let f = TestProject::new()
        .file("assets/pic.svg", bytes)
        .entry("t-0001", "#helia.meta(title: [A])\n#let a = helia.asset(\"pic.svg\")\nHASH=#a.hash END\n")
        .build();
    f.build(&[]).ok();
    let hex = helia_core::Hash::of(bytes).to_hex();
    let t = html_text(&page(&f, "t-0001"));
    assert!(t.contains(&format!("HASH={hex} END")), "{t}");
    assert!(f.exists(&format!("output/assets/{hex}.svg")), "{:?}", f.list("output"));
}

/// S2-15 / Mconcepts-12: references are entries of kind `reference`
/// generated from a bibliography file; citations are links to them.
#[test]
fn s2_15_references_from_bibliography_and_citations_link() {
    let f = TestProject::new()
        .config("[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\nbibliography = [\"refs.bib\"]\n")
        .file(
            "refs.bib",
            "@book{knuth84, author = {Donald Knuth}, title = {The TeXbook}, year = {1984}, publisher = {AW}}\n",
        )
        .entry("t-0001", "#helia.meta(title: [Cites])\n\nAs in @knuth84.\n")
        .build();
    f.build(&[]).ok();
    assert!(f.exists("output/knuth84.html"));
    assert!(f.sidecar_facts("output", "knuth84").has("kind", &["knuth84", "reference"]));
    let html = page(&f, "t-0001");
    assert!(html.contains("href=\"knuth84.html\""), "{html}");
    assert!(f.sidecar_facts("output", "t-0001").has("cites", &["t-0001", "knuth84"]));
}
