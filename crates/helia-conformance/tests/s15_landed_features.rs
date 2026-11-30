//! Features that landed after the rest of this suite was written (the
//! landed features): site
//! search, Markdown/LaTeX export, external sources and reference import,
//! literate programming, typst packages, editor fragment preview, published
//! content. Test IDs: `X-*`. Only user-visible
//! guarantees from the manual pages and crate READMEs are checked, black-box
//! through the `helia` binary.

use helia_conformance::*;

// (Only the private entry links across: a public link to it would be
// `E-VISIBILITY`.)
const ZEBRA: &str = "#helia.meta(title: [Zebra facts], tags: (\"animals\",))\n\nThe quagga is extinct.\n\n= Stripes\n\nStripe pattern.\n";
const SECRET: &str = "#helia.meta(title: [Secret], visibility: \"private\")\n\nquagga secretword. Back to @t-0001.\n";
const PLAIN_TAGGED: &str = "#helia.meta(title: [Zebra], tags: (\"animals\",))\n\nThe quagga.\n";
const PUB_PROFILE: &str = "\n[profiles.pub]\nvisibilities = [\"public\"]\noutput = \"out-pub\"\n";

fn zebra() -> TempProject {
    TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}{PUB_PROFILE}"))
        .entry("t-0001", ZEBRA)
        .entry("t-0002", SECRET)
        .build()
}

fn ids(v: &serde_json::Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|h| h["id"].as_str().unwrap().to_string()).collect()
}

// ------------------------------------------------------------------ site search

/// X-search-01: every build writes the search index (`search/index.js`,
/// shards, document bundles by hash of the ID: t-0001's is
/// `search/d/445.js`, t-0002's `search/d/260.js`) and
/// `helia/search.{js,css}`; every page links the search script.
#[test]
fn x_search_01_index_written_and_linked() {
    let f = zebra();
    f.build(&[]).ok();
    for p in ["search/index.js", "search/d/445.js", "helia/search.js", "helia/search.css"] {
        assert!(f.exists(&format!("output/{p}")), "{p}: {:?}", f.list("output"));
    }
    assert!(f.read("output/search/index.js").starts_with("heliaSearchData("), "loadable from file://");
    assert!(f.read("output/t-0001.html").contains("helia/search.js"));
}

/// X-search-02: the index of a profile holds only the entries that profile
/// publishes (no private text leaks into `search/`), and `helia search
/// --profile` searches exactly that.
#[test]
fn x_search_02_profile_privacy() {
    let f = zebra();
    f.build(&["--profile", "pub"]).ok();
    assert_eq!(f.list("out-pub/search/d"), vec!["445.js".to_string()]);
    for p in f.list("out-pub") {
        let s = String::from_utf8_lossy(&f.read_bytes(&format!("out-pub/{p}"))).into_owned();
        assert!(!s.contains("secretword"), "{p} leaks private text");
    }
    let r = f.helia(&["search", "quagga", "--json", "--no-daemon", "--profile", "pub"]);
    r.ok();
    assert_eq!(ids(&r.json()), vec!["t-0001"]);
    let r = f.helia(&["search", "quagga", "--json", "--no-daemon"]);
    r.ok();
    let mut all = ids(&r.json());
    all.sort();
    assert_eq!(all, vec!["t-0001", "t-0002"], "the default profile writes every visibility");
}

/// X-search-03: the last query word also matches as a prefix; `tag:`
/// filters; hits carry id, title, url, snippet; heading hits deep-link.
#[test]
fn x_search_03_prefix_filters_and_hit_shape() {
    let f = zebra();
    let r = f.helia(&["search", "quag", "--json", "--no-daemon", "--profile", "pub"]);
    r.ok();
    let v = r.json();
    assert_eq!(ids(&v), vec!["t-0001"]);
    let h = &v[0];
    assert_eq!(h["title"], "Zebra facts");
    assert_eq!(h["url"], "t-0001.html");
    assert!(h["snippet"].as_str().unwrap().contains("quagga"), "{h}");
    let r = f.helia(&["search", "quagga tag:plants", "--json", "--no-daemon"]);
    r.ok();
    assert!(ids(&r.json()).is_empty(), "tag filter excludes");
    let r = f.helia(&["search", "stripes", "--json", "--no-daemon", "--profile", "pub"]);
    r.ok();
    let v = r.json();
    assert_eq!(v[0]["heading"]["text"], "Stripes", "{v}");
}

/// X-search-04: `[search] enabled = false` writes no index and no search
/// script; `exclude-tags` keeps tagged entries out of the index.
#[test]
fn x_search_04_config() {
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}\n[search]\nenabled = false\n"))
        .entry("t-0001", PLAIN_TAGGED)
        .build();
    f.build(&[]).ok();
    assert!(!f.exists("output/search"), "{:?}", f.list("output"));
    assert!(!f.read("output/t-0001.html").contains("search.js"));
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}\n[search]\nexclude-tags = [\"animals\"]\n"))
        .entry("t-0001", PLAIN_TAGGED)
        .entry("t-0002", "#helia.meta(title: [Plain])\n\nquagga too.\n")
        .build();
    f.build(&[]).ok();
    assert!(!f.exists("output/search/d/445.js") && f.exists("output/search/d/260.js"), "{:?}", f.list("output"));
}

// ------------------------------------------------------------------ export

/// X-export-01: `helia export ID --stdout` prints Markdown with YAML front
/// matter; `--to latex --fragment` prints a LaTeX body; headings map to
/// `#` / `\section`.
#[test]
fn x_export_01_single_entry() {
    let f = zebra();
    let r = f.helia(&["export", "t-0001", "--stdout", "--no-daemon"]);
    r.ok();
    let md = &r.stdout;
    assert!(md.starts_with("---\n") && md.contains("title: \"Zebra facts\"") && md.contains("id: \"t-0001\""), "{md}");
    assert!(md.contains("\n# Stripes\n") && md.contains("The quagga is extinct."), "{md}");
    let r = f.helia(&["export", "t-0001", "--to", "latex", "--fragment", "--stdout", "--no-daemon"]);
    r.ok();
    assert!(r.stdout.contains("\\section{Stripes}") && !r.stdout.contains("\\begin{document}"), "{}", r.stdout);
}

/// X-export-02: `helia export --all --out DIR` writes one file per entry the
/// profile writes, with working cross-links between them.
#[test]
fn x_export_02_all_with_cross_links() {
    let f = zebra();
    f.helia(&["export", "--all", "--out", "exp", "--no-daemon"]).ok();
    assert_eq!(f.list("exp"), vec!["t-0001.md".to_string(), "t-0002.md".to_string()]);
    assert!(f.read("exp/t-0002.md").contains("[Zebra facts](t-0001.md)"), "{}", f.read("exp/t-0002.md"));
    f.helia(&["export", "--all", "--to", "latex", "--out", "expl", "--no-daemon"]).ok();
    assert!(f.read("expl/t-0002.tex").contains("\\href{t-0001.tex}{Zebra facts}"));
    f.helia(&["export", "--all", "--out", "exp-pub", "--profile", "pub", "--no-daemon"]).ok();
    assert_eq!(f.list("exp-pub"), vec!["t-0001.md".to_string()], "private entries are not exported");
    assert!(!f.read("exp-pub/t-0001.md").contains("t-0002.md"), "no link to an unexported entry");
}

// ------------------------------------------------------------------ external sources, references

/// X-external-01: a transcluded external page without a snapshot is
/// `E-EXTERNAL-MISSING` at the call, with a note naming the refresh
/// command; builds never use the network; `helia external status` lists it.
#[test]
fn x_external_01_missing_snapshot() {
    let src = "#import \"@base/nlab\": nlab\n#helia.meta(title: [Ext])\n#nlab.transclude(\"adjoint functor\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    let e = d.expect_at("E-EXTERNAL-MISSING", "error", "t-0001", src, "nlab.transclude(\"adjoint functor\")");
    assert!(e.raw["notes"].to_string().contains("helia external refresh nlab"), "{e:?}");
    let r = f.helia(&["external", "status", "--no-daemon"]);
    r.ok();
    assert!(r.stdout.contains("adjoint functor") && r.stdout.contains("not fetched"), "{}", r.stdout);
}

/// X-ref-01: `helia ref import FILE.bib` writes one `reference` entry per
/// item under `entries/references/`, which checks cleanly; importing again
/// does not duplicate it.
#[test]
fn x_ref_01_bibtex_import() {
    let f = TestProject::new()
        .file("import.bib", "@article{knuth84,\n  author = {Donald E. Knuth},\n  title = {Literate Programming},\n  journal = {The Computer Journal},\n  year = {1984}\n}\n")
        .build();
    let r = f.helia(&["ref", "import", "import.bib", "--json", "--no-daemon"]);
    r.ok();
    assert_eq!(r.json()[0]["status"], "created", "{}", r.stdout);
    let src = f.read("entries/references/knuth84/knuth84.hel");
    assert!(src.contains("#show: reference") && src.contains("title: [Literate Programming]"), "{src}");
    f.check().assert_no_errors();
    // Even without a DOI to match, re-importing the same item is "already
    // in the project" (exit 0), not a key collision, and nothing is duplicated.
    let r = f.helia(&["ref", "import", "import.bib", "--json", "--no-daemon"]);
    assert_eq!(r.json()[0]["status"], "exists", "{}", r.stdout);
    r.ok();
    assert_eq!(f.list("entries/references"), vec!["knuth84/knuth84.hel".to_string()]);
}

/// X-content-01: with `[external] publish-content` (default on) every
/// written page has an `<id>.content.json` (`format: "helia-content"`,
/// `version: 1`) that `external-site(format: "helia")` consumes.
#[test]
fn x_content_01_published_content() {
    let f = zebra();
    f.build(&["--profile", "pub"]).ok();
    let v = f.read_json("out-pub/t-0001.content.json");
    assert_eq!(
        (v["format"].as_str(), v["version"].as_i64(), v["id"].as_str()),
        (Some("helia-content"), Some(1), Some("t-0001"))
    );
    assert_eq!(v["title_text"], "Zebra facts");
    assert_eq!(v["url"], "t-0001.html");
    assert!(!f.exists("out-pub/t-0002.content.json"));
}

// ------------------------------------------------------------------ literate programming

const LIT: &str = "#import \"@base/literate\": chunk\n#helia.meta(title: [Lit])\n#chunk(file: \"out/hello.py\")[```python\n<<body>>\n```]\n#chunk(name: \"body\")[```python\nprint(\"hi\")\n```]\n";

/// X-lit-01: `helia tangle` assembles root chunks (noweb references expanded)
/// under `<root>/tangle`; an unchanged file is reported `unchanged`.
#[test]
fn x_lit_01_tangle() {
    let f = TestProject::new().entry("t-0001", LIT).build();
    let r = f.helia(&["tangle", "--json", "--no-daemon", "--no-line-directives"]);
    r.ok();
    assert_eq!(r.json()["files"][0]["status"], "written", "{}", r.stdout);
    assert_eq!(f.read("tangle/out/hello.py"), "print(\"hi\")\n");
    let r = f.helia(&["tangle", "--json", "--no-daemon", "--no-line-directives"]);
    assert_eq!(r.json()["files"][0]["status"], "unchanged", "{}", r.stdout);
}

/// X-lit-02: line directives (`helia:begin ID CHUNK LINE` / `helia:end`) in the
/// language's comment syntax, on by default for Python.
#[test]
fn x_lit_02_line_directives() {
    let f = TestProject::new().entry("t-0001", LIT).build();
    f.helia(&["tangle", "--no-daemon"]).ok();
    let t = f.read("tangle/out/hello.py");
    assert!(t.lines().next().unwrap().starts_with("# helia:begin t-0001 "), "{t}");
    assert!(t.contains("print(\"hi\")") && t.contains("# helia:end t-0001 "), "{t}");
}

/// X-lit-03 / T0-E-TANGLE-UNDEFINED: a reference to an undefined chunk is
/// an error at the `<<name>>` reference.
#[test]
fn x_lit_03_undefined_chunk() {
    let src = "#import \"@base/literate\": chunk\n#helia.meta(title: [Lit])\n#chunk(file: \"a.py\")[```python\n<<nothere>>\n```]\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-TANGLE-UNDEFINED", "error", "t-0001", src, "<<nothere>>");
}

// ------------------------------------------------------------------ typst packages, preview

/// X-typst-01 / T0-E-PACKAGE: with the network off, a `@base/typst` island
/// importing a package that is not in the store is an immediate `E-PACKAGE`
/// naming the package and `helia typst fetch`.
#[test]
fn x_typst_01_missing_package_offline() {
    let src = "#import \"@base/typst\": typst\n#helia.meta(title: [Pkg])\n#typst(imports: (\"@preview/fletcher:0.5.8\": (\"diagram\",)), ```\n#diagram()\n```)\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    let e = d.expect_at("E-PACKAGE", "error", "t-0001", src, "typst(imports");
    assert!(e.message.contains("@preview/fletcher:0.5.8") && e.message.contains("helia typst fetch"), "{e:?}");
}

/// X-preview-01: `helia render-fragments FILE --json` lists the previewable
/// fragments (inline and display math) with byte ranges into the file and
/// an SVG each (what the Emacs preview consumes, no daemon needed).
#[test]
fn x_preview_01_render_fragments() {
    let src = "#helia.meta(title: [M])\n\nInline $x^2$ and\n\n$ sum_i i $\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let r = f.helia(&["render-fragments", "entries/t-0001.hel", "--json", "--no-daemon"]);
    r.ok();
    let v = r.json();
    let fr = v["fragments"].as_array().unwrap();
    let got: Vec<(&str, &str)> = fr
        .iter()
        .map(|x| {
            (
                x["kind"].as_str().unwrap(),
                &src[x["start"].as_u64().unwrap() as usize..x["end"].as_u64().unwrap() as usize],
            )
        })
        .collect();
    assert_eq!(got, vec![("math", "$x^2$"), ("display", "$ sum_i i $")]);
    assert!(fr.iter().all(|x| x["svg"].as_str().is_some_and(|s| s.starts_with("<svg"))));
}

/// X-lit-04 / T0-E-TANGLE-PATH: `file:` that is absolute or contains `..`.
#[test]
fn x_lit_04_tangle_path() {
    let src = "#import \"@base/literate\": chunk\n#helia.meta(title: [Lit])\n#chunk(file: \"../escape.py\")[```python\nx = 1\n```]\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    let e = d.expect("E-TANGLE-PATH", "error");
    assert_eq!(e.entry.as_deref(), Some("t-0001"), "{e:?}");
    assert!(e.line.is_some(), "has a position: {e:?}");
    assert!(!f.path("escape.py").exists());
    f.helia(&["tangle", "--no-daemon"]);
    assert!(!f.path("escape.py").exists(), "never written outside the output directory");
}

/// X-lit-05 / T0-E-TANGLE-FILE: two chunks claim one file.
#[test]
fn x_lit_05_tangle_file_claimed_twice() {
    let src = "#import \"@base/literate\": chunk\n#helia.meta(title: [Lit])\n#chunk(name: \"a\", file: \"x.py\")[```python\na = 1\n```]\n#chunk(name: \"b\", file: \"x.py\")[```python\nb = 1\n```]\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let e = f.check().expect("E-TANGLE-FILE", "error").clone();
    assert_eq!(e.entry.as_deref(), Some("t-0001"), "{e:?}");
}

/// X-lit-06 / T0-W-TANGLE-AFTER: `after:` naming an entry with no piece of
/// the chunk is a warning; the piece keeps its default place.
#[test]
fn x_lit_06_tangle_after_warning() {
    let src = "#import \"@base/literate\": chunk\n#helia.meta(title: [Lit])\n#chunk(name: \"m\", file: \"m.py\")[```python\na = 1\n```]\n#chunk(name: \"m\", after: \"t-0002\")[```python\nb = 2\n```]\n";
    let f = TestProject::new().entry("t-0001", src).entry("t-0002", "#helia.meta(title: [Other])\n").build();
    let e = f.check().expect("W-TANGLE-AFTER", "warning").clone();
    assert_eq!(e.entry.as_deref(), Some("t-0001"), "{e:?}");
    f.helia(&["tangle", "--no-daemon", "--no-line-directives"]).ok();
    assert_eq!(f.read("tangle/m.py"), "a = 1\nb = 2\n");
}

/// X-external-02 / T0-E-EXTERNAL: a malformed source declaration (a `select`
/// that is not a selector string) is `E-EXTERNAL` at the call that uses it.
/// A source declared without `url` is `E-EXTERNAL` there too.
#[test]
fn x_external_02_malformed_source() {
    let src = "#import \"@base/external\": external-source\n#helia.meta(title: [Ext])\n#let s = external-source(name: \"s\", url: p => \"https://x/\" + p, select: 3)\n#s.transclude(\"p\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-EXTERNAL", "error", "t-0001", src, "s.transclude(\"p\")");
    let src = "#import \"@base/external\": external-source\n#helia.meta(title: [Ext])\n#let s = external-source(name: \"s\")\n#s.transclude(\"p\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-EXTERNAL", "error", "t-0001", src, "s.transclude(\"p\")");
}
