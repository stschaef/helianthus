//! Conformance: modules, bibliography and citations, and syntax highlighting,
//! per the matching parts of `docs/manual/language.md` and
//! `crates/helia-highlight/README.md`. Test IDs: `S3.4-NN`, `S3.6-NN`, `S3.7-NN`.

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

const BIB: &str = "@article{knuth84,
  author = {Knuth, Donald E.},
  title = {Literate Programming},
  journal = {The Computer Journal},
  volume = {27},
  pages = {97--111},
  year = {1984},
}

@book{maclane71,
  author = {Mac Lane, Saunders},
  title = {Categories for the Working Mathematician},
  publisher = {Springer},
  year = {1971},
}
";

const YML: &str = "riehl16:
  type: book
  title: Category Theory in Context
  author: Riehl, Emily
  date: 2016
  publisher: Dover
";

fn bib_config(extra: &str) -> String {
    format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\", \"refs/refs.yml\"]\n{extra}")
}

fn bib_project(extra_cfg: &str) -> TestProject {
    TestProject::new().config(&bib_config(extra_cfg)).file("refs/refs.bib", BIB).file("refs/refs.yml", YML)
}

/// Build with `helia build` and require success.
#[track_caller]
fn built(f: &TempProject) {
    let r = f.build(&[]);
    r.ok();
}

/// Build in-process, return nothing but assert no errors; drain events.
#[track_caller]
fn api_build(f: &mut helia_build::Project) {
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
}

fn edit(t: &TempProject, f: &mut helia_build::Project, rel: &str, src: &str) {
    t.write(rel, src);
    f.apply_changes(&[t.path(rel)]);
}

/// Text with all whitespace removed (`html_text` puts spaces at tag edges).
fn flat(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The inner HTML of `<main>`-ish body: we simply use the page.
fn page(f: &TempProject, id: &str) -> String {
    f.read(&format!("output/{id}.html"))
}

/// The `<code ...>...</code>` element that follows the first `language-{lang}`.
fn code_of(html: &str, lang: &str) -> String {
    let needle = format!("language-{lang}\"");
    let i = html.find(&needle).unwrap_or_else(|| panic!("no {needle} in\n{html}"));
    let start = html[..i].rfind("<code").unwrap();
    let end = i + html[i..].find("</code>").unwrap() + "</code>".len();
    html[start..end].to_string()
}

// ================================================================== 3.4 Modules

/// S3.4-01, S3.4-02, Mlanguage-mod-01: an entry is a module; `#import "id": a, b`
/// imports the named definitions of another entry by ID.
#[test]
fn s3_4_01_import_named_definitions() {
    let f = TestProject::new()
        .entry("t-0001", "#let greet(n) = [Hello, #n!]\n#let answer = 42\n#let other = 1\n")
        .entry("t-0002", "#import \"t-0001\": greet, answer\n#greet(\"World\") The answer is #answer.\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "t-0002"));
    assert!(t.contains("Hello, World!"), "{t}");
    assert!(t.contains("The answer is 42."), "{t}");
}

/// S3.4-02: a name not imported is not in scope (named import is selective).
#[test]
fn s3_4_02_named_import_is_selective() {
    let f = TestProject::new()
        .entry("t-0001", "#let a = 1\n#let b = 2\n")
        .entry("t-0002", "#import \"t-0001\": a\n#a #b\n")
        .build();
    let d = f.check();
    assert!(!d.errors().is_empty(), "using a non-imported name must be an error: {d:#?}");
}

/// S3.4-03, Mlanguage-mod-01: `#import "id": *` imports all exports.
#[test]
fn s3_4_03_glob_import() {
    let f = TestProject::new()
        .entry("t-0001", "#let a = [Alpha]\n#let b(x) = [Beta #x]\n")
        .entry("t-0002", "#import \"t-0001\": *\n#a and #b(1)\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "t-0002"));
    assert!(t.contains("Alpha and Beta 1"), "{t}");
}

/// S3.4-04, Mlanguage-mod-02: a definition whose name starts with `_` is not
/// exported: a named import of it is `E-IMPORT`.
#[test]
fn s3_4_04_underscore_not_exported_named() {
    let src = "#import \"t-0001\": _secret\n#_secret\n";
    let f = TestProject::new().entry("t-0001", "#let _secret = 1\n#let public = 2\n").entry("t-0002", src).build();
    let d = f.check();
    d.expect_at("E-IMPORT", "error", "t-0002", src, "_secret");
}

/// S3.4-04: `*` does not bring `_`-prefixed definitions into scope.
#[test]
fn s3_4_04_underscore_not_exported_glob() {
    let f = TestProject::new()
        .entry("t-0001", "#let _secret = [S]\n#let public = [P]\n")
        .entry("t-0002", "#import \"t-0001\": *\n#public #_secret\n")
        .build();
    let d = f.check();
    assert!(!d.errors().is_empty(), "`_secret` must not be imported by `*`: {d:#?}");
    let f2 = TestProject::new()
        .entry("t-0001", "#let _secret = [S]\n#let public = [P]\n")
        .entry("t-0002", "#import \"t-0001\": *\n#public\n")
        .build();
    f2.check().assert_no_errors();
}

/// S3.4-05, Mlanguage-mod-03: definitions are values, so a macro entry can
/// export functions (higher order), kinds and data.
#[test]
fn s3_4_05_higher_order_kinds_and_data() {
    let lib = "#let twice(f) = x => f(f(x))\n\
               #let inc(x) = x + 1\n\
               #let table = (a: 1, b: (2, 3))\n\
               #let memo = helia.kind(name: \"memo\", extends: \"note\", fields: (topic: \"string\"))\n";
    let user = "#import \"t-0001\": twice, inc, table, memo\n\
                #show: memo\n\
                #helia.meta(title: [M], topic: \"x\")\n\
                Result #twice(inc)(1) and #table.b.at(1).\n";
    let f = TestProject::new().entry("t-0001", lib).entry("t-0002", user).build();
    f.check().assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "t-0002"));
    assert!(t.contains("Result 3 and 3."), "{t}");
    let facts = f.sidecar_facts("output", "t-0002");
    assert!(facts.has("kind", &["t-0002", "memo"]), "{:?}", facts.rel("kind"));
}

/// S3.4-06, Mlanguage-mod-04: `#include "id"` is transclusion sugar for
/// `helia.transclude("id")`: same `transclude` fact and the same body.
#[test]
fn s3_4_06_include_is_transclude() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Child])\nChild body text.\n")
        .entry("t-0002", "#helia.meta(title: [Via include])\n#include \"t-0001\"\n")
        .entry("t-0003", "#helia.meta(title: [Via transclude])\n#helia.transclude(\"t-0001\")\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    for id in ["t-0002", "t-0003"] {
        let facts = f.sidecar_facts("output", id);
        assert!(facts.has("transclude", &[id, "t-0001"]), "{id}: {:?}", facts.0);
        assert!(html_text(&page(&f, id)).contains("Child body text."), "{id}");
    }
    // Same shape: the transcluded element is identical in both pages.
    let seg = |id: &str| {
        let p = page(&f, id);
        let i = p.find("Child body text.").unwrap();
        let s = p[..i].rfind("<section").or_else(|| p[..i].rfind("<details")).unwrap_or(i);
        p[s..i].to_string()
    };
    assert_eq!(seg("t-0002"), seg("t-0003"));
}

/// S3.4-07: imports are recorded as `import(from, to, name)` facts
/// (docs/manual/facts-and-queries.md).
#[test]
fn s3_4_07_import_facts() {
    let f = TestProject::new()
        .entry("t-0001", "#let a = 1\n#let b = 2\n")
        .entry("t-0002", "#import \"t-0001\": a, b\n#a #b\n")
        .build();
    built(&f);
    let facts = f.sidecar_facts("output", "t-0002");
    assert!(facts.has("import", &["t-0002", "t-0001", "a"]), "{:?}", facts.rel("import"));
    assert!(facts.has("import", &["t-0002", "t-0001", "b"]), "{:?}", facts.rel("import"));
}

fn granular_project(user2_import: &str) -> TempProject {
    TestProject::new()
        .entry("t-0001", "#let a = [A1]\n#let b = [B1]\n")
        .entry("t-0002", &format!("#import \"t-0001\": {user2_import}\n#a\n"))
        .entry("t-0003", "#import \"t-0001\": b\n#b\n")
        .build()
}

/// S3.4-08, Mlanguage-mod-05: imports are dependency edges at definition
/// granularity: editing `b` in a macro entry re-elaborates only users of `b`.
#[test]
fn s3_4_08_definition_granular_invalidation() {
    let t = granular_project("a");
    let mut f = t.open();
    api_build(&mut f);
    events(&f);
    edit(&t, &mut f, "entries/t-0001.hel", "#let a = [A1]\n#let b = [B2]\n");
    api_build(&mut f);
    let ev = events(&f);
    let e1 = events_of(&ev, "elab1");
    let r = events_of(&ev, "render");
    assert!(e1.contains(&"t-0003".to_string()), "user of b re-elaborated: {ev:?}");
    assert!(!e1.contains(&"t-0002".to_string()), "user of a only must not re-elaborate: {ev:?}");
    assert!(!r.contains(&"t-0002".to_string()), "user of a only must not re-render: {ev:?}");
    assert!(!ev.contains(&"write:t-0002.html".to_string()), "{ev:?}");
    assert!(t.read("output/t-0003.html").contains("B2"));
}

/// S3.4-08: "only definitions actually referenced are dependencies" also for
/// a glob import: `import "lib": *` using only `a` does not depend on `b`.
#[test]
fn s3_4_08_glob_import_depends_only_on_referenced() {
    let t = granular_project("*");
    let mut f = t.open();
    api_build(&mut f);
    events(&f);
    edit(&t, &mut f, "entries/t-0001.hel", "#let a = [A1]\n#let b = [B2]\n");
    api_build(&mut f);
    let ev = events(&f);
    let e1 = events_of(&ev, "elab1");
    assert!(e1.contains(&"t-0003".to_string()), "{ev:?}");
    assert!(!events_of(&ev, "render").contains(&"t-0002".to_string()), "glob user of a only re-rendered: {ev:?}");
}

/// S3.4-08: editing the referenced definition does invalidate its user.
#[test]
fn s3_4_08_editing_used_definition_invalidates() {
    let t = granular_project("a");
    let mut f = t.open();
    api_build(&mut f);
    events(&f);
    edit(&t, &mut f, "entries/t-0001.hel", "#let a = [A2]\n#let b = [B1]\n");
    api_build(&mut f);
    let ev = events(&f);
    assert!(events_of(&ev, "render").contains(&"t-0002".to_string()), "{ev:?}");
    assert!(!events_of(&ev, "render").contains(&"t-0003".to_string()), "{ev:?}");
    assert!(t.read("output/t-0002.html").contains("A2"));
}

/// S3.4-09, Mlanguage-mod-06: import cycles are errors (`E-IMPORT-CYCLE`),
/// reported on each entry of the cycle at the import.
#[test]
fn s3_4_09_import_cycle() {
    let a = "#import \"t-0002\": b\n#let a = 1\n";
    let b = "#import \"t-0001\": a\n#let b = 2\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    let (r, d) = f.check_with(&[]);
    assert_ne!(r.code, 0);
    d.expect_at("E-IMPORT-CYCLE", "error", "t-0001", a, "b");
    d.expect_at("E-IMPORT-CYCLE", "error", "t-0002", b, "a");
    // A self-import is a cycle too.
    let s = "#import \"t-0003\": x\n#let x = 1\n";
    let f = TestProject::new().entry("t-0003", s).build();
    f.check().expect("E-IMPORT-CYCLE", "error");
}

/// S3.4-10, Mlanguage-mod-06: imported values are first-pass values, never
/// query results: a top-level `let` computed from a query is its pass-1
/// value (empty) when imported, while a function performing the query runs
/// it in the importer's own pass.
#[test]
fn s3_4_10_imported_values_are_first_pass() {
    let lib = "#helia.meta(title: [Lib])\n\
               #let n = helia.query(\"?X -: tag ?X \\\"x\\\"\").len()\n\
               #let count() = helia.query(\"?X -: tag ?X \\\"x\\\"\").len()\n\
               Lib sees N=#n.\n";
    let user = "#import \"t-0001\": n, count\nImported N=#n, called C=#count().\n";
    let f = TestProject::new()
        .entry("t-0001", lib)
        .entry("t-0002", user)
        .entry("t-0003", "#helia.meta(tags: (\"x\",))\nx\n")
        .entry("t-0004", "#helia.meta(tags: (\"x\",))\ny\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    assert!(html_text(&page(&f, "t-0001")).contains("Lib sees N=2."));
    let t = html_text(&page(&f, "t-0002"));
    assert!(t.contains("Imported N=0,"), "imported value is the first-pass value: {t}");
    assert!(t.contains("called C=2."), "{t}");
}

/// S3.4-11, Mlanguage-mod-07: `@base/<name>` imports the shipped base library.
#[test]
fn s3_4_11_base_prefix() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Buy flour], status: \"pending\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_no_errors();
    built(&f);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("kind", &["t-0001", "todo"]), "{:?}", facts.rel("kind"));
    assert!(facts.has("import", &["t-0001", "@base/todo", "todo"]), "{:?}", facts.rel("import"));
    // An unknown base entry is an import error.
    let bad = "#import \"@base/no-such-thing\": x\n";
    let f = TestProject::new().entry("t-0001", bad).build();
    f.check().expect("E-IMPORT", "error");
}

/// S3.4-12, Mlanguage-mod-07: a project-local `base/entries/<name>.hel`
/// overrides the shipped base entry of the same name, and adds new ones.
#[test]
fn s3_4_12_project_local_base_override() {
    let f = TestProject::new()
        .file("base/entries/shell.hel", "#let shell(x) = [LOCAL-SHELL #x]\n")
        .file("base/entries/mine.hel", "#let mine = [MINE]\n")
        .entry("t-0001", "#import \"@base/shell\": shell\n#import \"@base/mine\": mine\n#shell(1) #mine\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "t-0001"));
    assert!(t.contains("LOCAL-SHELL 1") && t.contains("MINE"), "{t}");
}

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            copy_dir(&p, &to.join(e.file_name()));
        } else {
            std::fs::copy(&p, to.join(e.file_name())).unwrap();
        }
    }
}

/// S3.4-13 (manual configuration.md): `[project] base` points at another base
/// library directory, used instead of the shipped one.
#[test]
fn s3_4_13_config_base_dir() {
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}base = \"mybase\"\n"))
        .entry("t-0001", "#import \"@base/shell\": shell\n#shell(1)\n")
        .build();
    copy_dir(base_dir().as_std_path(), f.path("mybase").as_std_path());
    f.write("mybase/entries/shell.hel", "#let shell(x) = [OTHER-BASE #x]\n");
    f.check().assert_no_errors();
    built(&f);
    assert!(html_text(&page(&f, "t-0001")).contains("OTHER-BASE 1"));
    // And the project-local base/ still takes precedence over `[project] base`.
    f.write("base/entries/shell.hel", "#let shell(x) = [LOCAL #x]\n");
    built(&f);
    assert!(html_text(&page(&f, "t-0001")).contains("LOCAL 1"));
}

/// S3.4-14: `#export("id", ..names)` imports the names and exports them from
/// this entry too; `#export("id")` does so for every export of `id`.
#[test]
fn s3_4_14_export_reexports() {
    let f = TestProject::new()
        .entry("t-0001", "#let a = [Alpha]\n#let b(x) = [Beta #x]\n#let c = [Gamma]\n")
        .entry("t-0002", "#export(\"t-0001\", \"a\", \"b\")\n#let d = [Delta]\nHere: #a\n")
        .entry("t-0003", "#import \"t-0002\": a, b, d\n#a #b(1) #d\n")
        .entry("t-0004", "#export(\"t-0001\")\n")
        .entry("t-0005", "#import \"t-0004\": *\n#a #c\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    assert!(html_text(&page(&f, "t-0002")).contains("Here: Alpha"));
    assert!(html_text(&page(&f, "t-0003")).contains("Alpha Beta 1 Delta"));
    assert!(html_text(&page(&f, "t-0005")).contains("Alpha Gamma"));
}

/// S3.4-14: a plain import is not re-exported, and `#export` of a missing name
/// is `E-IMPORT`.
#[test]
fn s3_4_14_export_only_explicit() {
    let f = TestProject::new()
        .entry("t-0001", "#let a = 1\n")
        .entry("t-0002", "#import \"t-0001\": a\n#a\n")
        .entry("t-0003", "#import \"t-0002\": a\n#a\n")
        .build();
    assert!(!f.check().errors().is_empty(), "a plain import must not be re-exported");
    let src = "#export(\"t-0001\", \"nope\")\n";
    let f = TestProject::new().entry("t-0001", "#let a = 1\n").entry("t-0002", src).build();
    f.check().expect_at("E-IMPORT", "error", "t-0002", src, "\"nope\"");
}

/// S3.4-14: editing a re-exported definition rebuilds the entries that use it
/// through the re-export.
#[test]
fn s3_4_14_export_incremental() {
    let t = TestProject::new()
        .entry("t-0001", "#let a = [One]\n")
        .entry("t-0002", "#export(\"t-0001\", \"a\")\n")
        .entry("t-0003", "#import \"t-0002\": a\n#a\n")
        .build();
    let mut f = t.open();
    api_build(&mut f);
    edit(&t, &mut f, "entries/t-0001.hel", "#let a = [Two]\n");
    api_build(&mut f);
    assert!(html_text(&page(&t, "t-0003")).contains("Two"));
}
/// Mlanguage-mod-08: the manual's module example (selected, glob, include).
#[test]
fn mlanguage_mod_08_manual_example() {
    let f = TestProject::new()
        .config("[project]\nid-prefix = \"sss\"\ndefault-visibility = \"public\"\n")
        .entry("ex-0042", "#let tikz(x) = [T #x]\n#let grammar-macros = (g: 1)\n")
        .entry("ex-0043", "Included body.\n")
        .entry(
            "sss-0001",
            "#import \"ex-0042\": tikz, grammar-macros   // selected definitions\n\
             #import \"ex-0042\": *                      // everything exported\n\
             #include \"ex-0043\"                        // transclusion: helia.transclude(\"ex-0043\")\n\
             #tikz(grammar-macros.g)\n",
        )
        .build();
    let d = f.check();
    d.assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "sss-0001"));
    assert!(t.contains("T 1") && t.contains("Included body."), "{t}");
}

// ================================================================== 3.6 Bibliography

/// S3.6-01, S3.6-02, S3.6-03: BibTeX and hayagriva YAML items become virtual
/// entries of kind `reference` with ID = citation key, with facts and a page.
#[test]
fn s3_6_01_bib_items_are_virtual_reference_entries() {
    let f = bib_project("").entry("t-0001", "Hello.\n").build();
    f.check().assert_no_errors();
    built(&f);
    for (key, title) in [
        ("knuth84", "Literate Programming"),
        ("maclane71", "Categories for the Working Mathematician"),
        ("riehl16", "Category Theory in Context"),
    ] {
        assert!(f.exists(&format!("output/{key}.html")), "{key} page; {:?}", f.list("output"));
        let facts = f.sidecar_facts("output", key);
        assert!(facts.has("entry", &[key]), "{key}");
        assert!(facts.has("kind", &[key, "reference"]), "{key}: {:?}", facts.rel("kind"));
        assert!(facts.has("title", &[key, title]), "{key}: {:?}", facts.rel("title"));
        assert!(html_text(&page(&f, key)).contains(title));
    }
    let facts = f.sidecar_facts("output", "knuth84");
    assert!(facts.has("author", &["knuth84", "Donald E. Knuth"]), "{:?}", facts.rel("author"));
}

/// S3.6-04, S3.6-05: `@key` in prose produces a citation inline element and a
/// `cites(entry, key)` fact; the label is rendered with the configured CSL
/// style (default `ieee`).
#[test]
fn s3_6_04_at_key_citation() {
    let f = bib_project("").entry("t-0001", "As shown by @knuth84 and @riehl16.\n").build();
    f.check().assert_no_errors();
    built(&f);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("cites", &["t-0001", "knuth84"]), "{:?}", facts.0);
    assert!(facts.has("cites", &["t-0001", "riehl16"]), "{:?}", facts.0);
    let p = page(&f, "t-0001");
    assert!(p.contains("<cite class=\"helia-cite\" data-entry=\"knuth84\""), "{p}");
    let t = html_text(&p);
    assert!(flat(&t).contains("Asshownby[1]and[2]."), "{t}");
}

/// S3.6-06: `helia.cite("key", supplement: [p. 3])` produces a citation and
/// a `cites` fact; the supplement is part of the citation.
#[test]
fn s3_6_06_helia_cite_with_supplement() {
    let f = bib_project("").entry("t-0001", "As shown by #helia.cite(\"knuth84\", supplement: [p. 3]).\n").build();
    f.check().assert_no_errors();
    built(&f);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("cites", &["t-0001", "knuth84"]), "{:?}", facts.0);
    let p = page(&f, "t-0001");
    let i = p.find("<cite class=\"helia-cite\" data-entry=\"knuth84\"").unwrap_or_else(|| panic!("{p}"));
    let cite = &p[i..i + p[i..].find("</cite>").unwrap()];
    assert!(html_text(cite).contains("p. 3"), "supplement shown in the citation: {cite}");
}

/// S3.6-07: citation style is a project option (`citation-style`).
#[test]
fn s3_6_07_citation_style_config() {
    let f = bib_project("citation-style = \"chicago-author-date\"\n").entry("t-0001", "See @knuth84.\n").build();
    f.check().assert_no_errors();
    built(&f);
    let t = html_text(&page(&f, "t-0001"));
    assert!(flat(&t).contains("See(Knuth1984)."), "{t}");
}

/// S3.6-08: the citation style has a per-entry override (`citation-style` meta).
#[test]
fn s3_6_08_citation_style_per_entry() {
    let f = bib_project("")
        .entry("t-0001", "#helia.meta(citation-style: \"chicago-author-date\")\nSee @knuth84.\n")
        .entry("t-0002", "See @knuth84.\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    let t1 = html_text(&page(&f, "t-0001"));
    assert!(flat(&t1).contains("See(Knuth1984)."), "{t1}");
    assert!(flat(&html_text(&page(&f, "t-0002"))).contains("See[1]."));
}

/// S3.6-09: virtual entries take part in links and backlinks: "what cites
/// this paper" is the paper's backlink list.
#[test]
fn s3_6_09_virtual_entries_backlinks() {
    let f = bib_project("")
        .entry("t-0001", "#helia.meta(title: [Citing note])\nSee @knuth84.\n")
        .entry("t-0002", "#helia.meta(title: [Linking note])\nSee #helia.link(\"maclane71\").\n")
        .entry(
            "t-0003",
            "#let rows = helia.query(\"?X -: backlink \\\"knuth84\\\" ?X\")\nBL=#rows.map(r => r.X).join(\",\").\n",
        )
        .build();
    f.check().assert_no_errors();
    built(&f);
    let facts = f.sidecar_facts("output", "t-0002");
    assert!(facts.has("link", &["t-0002", "maclane71"]), "{:?}", facts.0);
    assert!(page(&f, "t-0002").contains("href=\"maclane71.html\"") || page(&f, "t-0002").contains("maclane71.html"));
    let t = html_text(&page(&f, "t-0003"));
    assert!(t.contains("BL=t-0001."), "{t}");
    // The reference's page lists what cites it.
    assert!(html_text(&page(&f, "knuth84")).contains("Citing note"), "{}", html_text(&page(&f, "knuth84")));
    assert!(html_text(&page(&f, "maclane71")).contains("Linking note"));
    // And they are in graph.json.
    assert!(f.read("output/graph.json").contains("knuth84"));
}

/// S3.6-10: a reference entry may be written by hand with the same fields,
/// and is citable.
#[test]
fn s3_6_10_hand_written_reference() {
    let r = "#import \"@base/reference\": reference\n#show: reference\n\
             #helia.meta(title: [Hand Written Paper], author: (\"Ada Lovelace\",), year: 1843, entry-type: \"article\")\n";
    let f = TestProject::new()
        .entry("lovelace43", r)
        .entry("t-0001", "See @lovelace43 and #helia.cite(\"lovelace43\").\n")
        .build();
    let d = f.check();
    d.assert_no_errors();
    built(&f);
    let facts = f.sidecar_facts("output", "lovelace43");
    assert!(facts.has("kind", &["lovelace43", "reference"]), "{:?}", facts.rel("kind"));
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("cites", &["t-0001", "lovelace43"]), "{:?}", facts.0);
    assert!(page(&f, "t-0001").contains("data-entry=\"lovelace43\""));
}

/// S3.6-11: a bibliography key that collides with an entry ID is `E-ID-COLLISION`.
#[test]
fn s3_6_11_key_collision() {
    let f = bib_project("").entry("knuth84", "#helia.meta(title: [Not a reference])\n").build();
    let (r, d) = f.check_with(&[]);
    assert_ne!(r.code, 0);
    d.expect("E-ID-COLLISION", "error");
}

/// S3.6-12, Mlanguage-mod-09: an unknown citation key is `E-CITE`, spanned
/// at the citation (both `helia.cite` and a key that is not a reference).
#[test]
fn s3_6_12_unknown_key_e_cite() {
    let src = "See #helia.cite(\"nobody99\") here.\n";
    let f = bib_project("").entry("t-0001", src).entry("t-0002", "Plain.\n").build();
    let (r, d) = f.check_with(&[]);
    assert_ne!(r.code, 0);
    d.expect_at("E-CITE", "error", "t-0001", src, "nobody99");
    let src = "See #helia.cite(\"t-0002\") here.\n";
    let f = bib_project("").entry("t-0001", src).entry("t-0002", "Plain.\n").build();
    f.check().expect_at("E-CITE", "error", "t-0001", src, "t-0002");
}

/// S3.6-13, Mlanguage-mod-10: layouts render a per-entry reference list
/// (base layouts use `helia.references()`), formatted in the entry's style.
#[test]
fn s3_6_13_reference_list() {
    let f = bib_project("")
        .entry("t-0001", "See @maclane71 and @knuth84.\n")
        .entry("t-0002", "#let r = helia.references()\n#if r == none [NO-REFS] else [#r]\n")
        .entry("t-0003", "See @riehl16.\n#helia.references()\n")
        .build();
    f.check().assert_no_errors();
    built(&f);
    let p = html_text(&page(&f, "t-0001"));
    let i = p.find("Categories for the Working Mathematician").expect("reference list printed");
    let j = p.find("Literate Programming").expect("reference list printed");
    assert!(i < j, "ieee lists in citation order: {p}");
    assert!(p.contains("Springer"), "formatted through hayagriva: {p}");
    assert!(html_text(&page(&f, "t-0002")).contains("NO-REFS"), "nothing cited: none");
    assert!(html_text(&page(&f, "t-0003")).contains("Dover"));
}

/// S3.6-14: editing the bibliography re-renders the reference and its citers.
/// (Also covered by crates/helia-build/tests/incremental.rs::modify_a_bib_file.)
#[test]
fn s3_6_14_bib_edit_updates() {
    let t =
        bib_project("").entry("t-0001", "See @knuth84.\n#helia.references()\n").entry("t-0002", "No cites.\n").build();
    let mut f = t.open();
    api_build(&mut f);
    events(&f);
    edit(&t, &mut f, "refs/refs.bib", &BIB.replace("Literate Programming", "Illiterate Programming"));
    api_build(&mut f);
    let ev = events(&f);
    let r = events_of(&ev, "render");
    assert!(r.contains(&"knuth84".to_string()) && r.contains(&"t-0001".to_string()), "{ev:?}");
    assert!(!r.contains(&"t-0002".to_string()), "{ev:?}");
    assert!(t.read("output/t-0001.html").contains("Illiterate Programming"));
}

// ================================================================== 3.7 Highlighting

const RUST: &str = "```rust\nfn main() { let x = 42; }\n```\n";

/// S3.7-01, S3.7-02, Rhighlight-01: raw blocks with a language tag are
/// highlighted at build time into class-based HTML (`hl-*` classes, no
/// inline styles), keeping `class="language-x"` on `<code>`.
#[test]
fn s3_7_01_raw_block_highlighted_class_based() {
    let f = TestProject::new().entry("t-0001", RUST).build();
    built(&f);
    let code = code_of(&page(&f, "t-0001"), "rust");
    assert!(code.contains("<span class=\"hl-"), "{code}");
    assert!(code.contains("hl-rust"), "scope-derived classes: {code}");
    assert!(code.contains("hl-numeric"), "{code}");
    assert!(!code.contains("style="), "no inline styles: {code}");
    assert_eq!(flat(&html_text(&code)), "fnmain(){letx=42;}");
}

/// S3.7-03, Rhighlight-02: light and dark themes need no rebuild: one
/// `highlight.css` keyed on `prefers-color-scheme` and `data-theme`, linked
/// from every page.
#[test]
fn s3_7_03_theme_css_light_dark() {
    let f = TestProject::new().entry("t-0001", RUST).build();
    built(&f);
    let css = f.read("output/helia/highlight.css");
    assert!(css.contains("prefers-color-scheme: dark") || css.contains("prefers-color-scheme:dark"), "{css}");
    assert!(css.contains("data-theme=\"dark\"") || css.contains("data-theme=dark"), "{css}");
    assert!(css.contains("data-theme=\"light\"") || css.contains("data-theme=light"), "{css}");
    assert!(css.contains(".hl-"), "{css}");
    assert!(css.contains(".hl-hole"), "README: also styles .hl-hole");
    assert!(page(&f, "t-0001").contains("helia/highlight.css"));
}

/// S3.7-04, Rhighlight-03: `[highlight] tree-sitter = ["agda"]` enables the
/// tree-sitter refinement (binders become `hl-variable hl-parameter`);
/// without it the Agda lexer still highlights, with the same text.
#[test]
fn s3_7_04_tree_sitter_agda() {
    let agda = "```agda\nid : {A : Set} → A → A\nid x = x\n```\n";
    let with = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}\n[highlight]\ntree-sitter = [\"agda\"]\n"))
        .entry("t-0001", agda)
        .build();
    built(&with);
    let without = TestProject::new().entry("t-0001", agda).build();
    built(&without);
    let a = code_of(&page(&with, "t-0001"), "agda");
    let b = code_of(&page(&without, "t-0001"), "agda");
    assert!(b.contains("hl-keyword") || b.contains("hl-"), "lexer-only highlighting: {b}");
    assert!(b.contains("hl-sort") || b.contains("Set</span>"), "sorts classified: {b}");
    assert!(a.contains("hl-parameter"), "tree-sitter binders: {a}");
    assert!(!b.contains("hl-parameter"), "{b}");
    assert_eq!(html_text(&a), html_text(&b));
}

/// S3.7-05, Rhighlight-04: an unknown language renders plain escaped code with
/// the language attribute preserved; `text`/`plain` too.
#[test]
fn s3_7_05_unknown_language_plain() {
    let f = TestProject::new().entry("t-0001", "```nosuchlang\na < b && c\n```\n\n```text\nx < y\n```\n").build();
    built(&f);
    let p = page(&f, "t-0001");
    let code = code_of(&p, "nosuchlang");
    assert!(!code.contains("<span"), "{code}");
    assert!(code.contains("a &lt; b &amp;&amp; c"), "{code}");
    let code = code_of(&p, "text");
    assert!(!code.contains("<span"), "{code}");
}

/// Rhighlight-05: aliases (`rs`, `py`, `sh`, ...) and the typst engine
/// (`typ`, `helia`) highlight.
#[test]
fn rhighlight_05_aliases_and_typst() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "```rs\nlet x = 1;\n```\n\n```py\ndef f(): return 1\n```\n\n```sh\necho hi\n```\n\n\
             ```typ\n#let x = 1\n```\n\n```yml\na: 1\n```\n",
        )
        .build();
    built(&f);
    let p = page(&f, "t-0001");
    for l in ["rs", "py", "sh", "typ", "yml"] {
        assert!(code_of(&p, l).contains("<span class=\"hl-"), "{l}: {}", code_of(&p, l));
    }
}

/// S3.7-06: the same block highlights identically across entries and
/// rebuilds (deterministic; memoized per block hash — memo identity is covered by
/// crates/helia-highlight/tests/highlight.rs::memoization_returns_same_arc).
#[test]
fn s3_7_06_deterministic_across_entries() {
    let f = TestProject::new().entry("t-0001", RUST).entry("t-0002", &format!("Other.\n\n{RUST}")).build();
    built(&f);
    let a = code_of(&page(&f, "t-0001"), "rust");
    let b = code_of(&page(&f, "t-0002"), "rust");
    assert_eq!(a, b);
    built(&f);
    assert_eq!(code_of(&page(&f, "t-0001"), "rust"), a);
}

/// Rhighlight-06: Agda holes get the `hl-hole` class (lexer, no tree-sitter).
#[test]
fn rhighlight_06_agda_holes() {
    let f = TestProject::new().entry("t-0001", "```agda\nf : Nat\nf = {! !}\ng = ?\n```\n").build();
    built(&f);
    let code = code_of(&page(&f, "t-0001"), "agda");
    assert!(code.contains("hl-hole"), "{code}");
}

/// Mlanguage-mod-02: only top-level `let`s are exported (a `let` inside a
/// code block is local).
#[test]
fn mlanguage_mod_02_only_top_level_lets_exported() {
    let src = "#import \"t-0001\": inner\n#inner\n";
    let f = TestProject::new()
        .entry("t-0001", "#let outer = 1\n#{\n  let inner = 2\n  [#inner]\n}\n")
        .entry("t-0002", src)
        .build();
    f.check().expect_at("E-IMPORT", "error", "t-0002", src, "inner");
}

/// S3.7-01: inline raw with a language tag is highlighted as well.
#[test]
fn s3_7_01_inline_raw_highlighted() {
    let f = TestProject::new().entry("t-0001", "Call ```rust fn f() {}``` here.\n").build();
    built(&f);
    let code = code_of(&page(&f, "t-0001"), "rust");
    assert!(code.contains("<span class=\"hl-"), "{code}");
}
