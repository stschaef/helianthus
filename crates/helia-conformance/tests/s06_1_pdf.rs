//! Conformance: PDF export, per `docs/manual/pdf.md` and the element
//! mapping of `crates/helia-pdf/README.md` (spot checks; the exhaustive printer
//! snapshots are `crates/helia-pdf/tests/*`). Test IDs: `S6.1-NN`.
//!
//! PDFs are inspected with `lopdf` (text extraction, link annotations, page
//! sizes), as in `crates/helia-pdf/tests/export.rs`.

use helia_conformance::*;
use helia_core::EntryId;

// ------------------------------------------------------------------ helpers

fn pdf_text(bytes: &[u8]) -> String {
    let doc = lopdf::Document::load_mem(bytes).expect("a parseable PDF");
    let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
    doc.extract_text(&pages).expect("text")
}

/// Text with all whitespace removed (typst may break or space words
/// differently from the source).
fn squeeze(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn has_text(bytes: &[u8], needle: &str) -> bool {
    squeeze(&pdf_text(bytes)).contains(&squeeze(needle))
}

fn deref<'a>(doc: &'a lopdf::Document, o: &'a lopdf::Object) -> &'a lopdf::Object {
    match o {
        lopdf::Object::Reference(r) => doc.get_object(*r).unwrap(),
        o => o,
    }
}

/// (external URIs, number of internal links) from link annotations.
fn links(bytes: &[u8]) -> (Vec<String>, usize) {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let mut uris = Vec::new();
    let mut internal = 0;
    for (_, pid) in doc.get_pages() {
        let page = doc.get_dictionary(pid).unwrap();
        let Ok(annots) = page.get(b"Annots") else { continue };
        for a in deref(&doc, annots).as_array().unwrap() {
            let dict = deref(&doc, a).as_dict().unwrap();
            if dict.get(b"Subtype").and_then(|s| s.as_name()).ok() != Some(b"Link".as_slice()) {
                continue;
            }
            if dict.has(b"Dest") {
                internal += 1;
                continue;
            }
            let Ok(action) = dict.get(b"A") else { continue };
            let action = deref(&doc, action).as_dict().unwrap();
            match action.get(b"S").and_then(|s| s.as_name()).unwrap() {
                b"URI" => uris.push(String::from_utf8_lossy(action.get(b"URI").unwrap().as_str().unwrap()).to_string()),
                b"GoTo" => internal += 1,
                _ => {}
            }
        }
    }
    (uris, internal)
}

/// (width, height) of the first page in points.
fn page_size(bytes: &[u8]) -> (f64, f64) {
    let doc = lopdf::Document::load_mem(bytes).unwrap();
    let (_, mut id) = doc.get_pages().into_iter().next().expect("a page");
    loop {
        let d = doc.get_dictionary(id).unwrap();
        if let Ok(mb) = d.get(b"MediaBox") {
            let v: Vec<f64> = deref(&doc, mb)
                .as_array()
                .unwrap()
                .iter()
                .map(|o| match deref(&doc, o) {
                    lopdf::Object::Integer(i) => *i as f64,
                    lopdf::Object::Real(r) => *r as f64,
                    o => panic!("MediaBox entry {o:?}"),
                })
                .collect();
            return (v[2] - v[0], v[3] - v[1]);
        }
        id = d.get(b"Parent").and_then(|p| p.as_reference()).expect("MediaBox or Parent");
    }
}

fn approx(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1.5 && (a.1 - b.1).abs() < 1.5
}

const A4: (f64, f64) = (595.28, 841.89);
const LETTER: (f64, f64) = (612.0, 792.0);

fn codes(ds: &[helia_core::Diagnostic]) -> Vec<String> {
    ds.iter().map(|d| d.code.to_string()).collect()
}

fn id(s: &str) -> EntryId {
    EntryId::new(s)
}

/// A three-level project: t-0001 transcludes t-0002, which transcludes t-0003.
fn three_levels() -> TestProject {
    TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Root title])\nRootbodytext.\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [Child title])\nChildbodytext.\n#helia.transclude(\"t-0003\")\n")
        .entry("t-0003", "#helia.meta(title: [Grand title])\nGrandbodytext.\n")
}

// ------------------------------------------------------------------ helia pdf

/// S6.1-01, S6.1-13: `helia pdf ID` produces a self-contained PDF, by default
/// `<ID>.pdf` in the working directory, or at `--out PATH`; the embedded
/// engine needs no subprocess (it works with an empty `PATH`).
#[test]
fn s6_1_01_helia_pdf_produces_a_pdf_without_subprocess() {
    let f = three_levels().build();
    let r = f.helia_env(&["pdf", "t-0001"], &[("PATH", "/nonexistent")]);
    r.ok();
    let bytes = f.read_bytes("t-0001.pdf");
    assert!(bytes.starts_with(b"%PDF"), "a PDF");
    assert!(r.stdout.trim().ends_with("t-0001.pdf"), "{r:?}");
    assert!(has_text(&bytes, "Root title") && has_text(&bytes, "Rootbodytext."));
    let r = f.helia(&["pdf", "t-0001", "--out", "sub.pdf"]);
    r.ok();
    assert!(f.read_bytes("sub.pdf").starts_with(b"%PDF"));
    // Self-contained: fonts are embedded.
    let doc = lopdf::Document::load_mem(&bytes).unwrap();
    let embedded = doc
        .objects
        .values()
        .any(|o| o.as_dict().is_ok_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3")));
    assert!(embedded, "fonts embedded");
    // An unknown entry fails.
    f.helia(&["pdf", "t-0999"]).code(1);
}

/// S6.1-11: transclusions are expanded (default depth unlimited); `--depth 1`
/// keeps children and drops grandchildren.
#[test]
fn s6_1_11_depth() {
    let f = three_levels().build();
    f.helia(&["pdf", "t-0001", "--out", "all.pdf"]).ok();
    let all = f.read_bytes("all.pdf");
    for s in ["Rootbodytext.", "Child title", "Childbodytext.", "Grand title", "Grandbodytext."] {
        assert!(has_text(&all, s), "{s:?} in:\n{}", pdf_text(&all));
    }
    let t = squeeze(&pdf_text(&all));
    assert!(t.find("Rootbodytext").unwrap() < t.find("Childbodytext").unwrap());
    assert!(t.find("Childbodytext").unwrap() < t.find("Grandbodytext").unwrap());
    f.helia(&["pdf", "t-0001", "--depth", "1", "--out", "d1.pdf"]).ok();
    let d1 = f.read_bytes("d1.pdf");
    assert!(has_text(&d1, "Childbodytext."), "{}", pdf_text(&d1));
    assert!(!has_text(&d1, "Grandbodytext.") && !has_text(&d1, "Grand title"), "{}", pdf_text(&d1));
}

/// S6.1-12: `--profile` respects visibility: transclusions of entries the
/// profile does not write are omitted.
#[test]
fn s6_1_12_profile() {
    let cfg = format!("{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n");
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0001", "#helia.meta(title: [Root])\nRootbodytext.\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [Hidden], visibility: \"private\")\nPrivatebodytext.\n")
        .build();
    f.helia(&["pdf", "t-0001", "--profile", "public", "--out", "pub.pdf"]).ok();
    let p = f.read_bytes("pub.pdf");
    assert!(has_text(&p, "Rootbodytext."));
    assert!(!has_text(&p, "Privatebodytext.") && !has_text(&p, "Hidden"), "{}", pdf_text(&p));
    f.helia(&["pdf", "t-0001", "--out", "all.pdf"]).ok();
    assert!(has_text(&f.read_bytes("all.pdf"), "Privatebodytext."), "no profile: not filtered");
}

/// S6.1-02, Rpdf-03, Mpdf-04: paragraphs, headings, lists, enums, terms,
/// quotes, tables, figures, footnotes, emphasis, strong, raw blocks map to
/// typst; groups and spans print their body; collapsed transclusions print
/// expanded.
#[test]
fn s6_1_02_element_mapping_text() {
    let src = "#helia.meta(title: [Elements])\n\
               = Headingword\n\
               Paraword with _emphword_ and *strongword*.\n\n\
               - listitemword\n\
               + enumitemword\n\
               / Termword: definitionword\n\n\
               #quote(block: true, attribution: [Quotesource])[Quoteword]\n\n\
               #table(columns: 2, [Cellone], [Celltwo])\n\n\
               #figure([Figbody], caption: [Captionword])\n\n\
               Text#footnote[Footnoteword].\n\n\
               ```python\nrawcodeword = 1\n```\n\
               #helia.group(\"box\", [Groupword])\n\
               #helia.span(\"tag\", [Spanword])\n\
               #helia.transclude(\"t-0002\", expanded: false)\n";
    let f = TestProject::new()
        .entry("t-0001", src)
        .entry("t-0002", "#helia.meta(title: [Folded])\nFoldedbodyword.\n")
        .build();
    let mut fo = f.open();
    let r = fo.pdf(&id("t-0001"), None, None).expect("pdf");
    assert!(r.diagnostics.iter().all(|d| !d.is_error()), "{:?}", r.diagnostics);
    for s in [
        "Headingword",
        "Paraword",
        "emphword",
        "strongword",
        "listitemword",
        "enumitemword",
        "Termword",
        "definitionword",
        "Quoteword",
        "Quotesource",
        "Cellone",
        "Celltwo",
        "Figbody",
        "Captionword",
        "Footnoteword",
        "rawcodeword",
        "Groupword",
        "Spanword",
        "Foldedbodyword",
    ] {
        assert!(has_text(&r.bytes, s), "{s:?} in:\n{}", pdf_text(&r.bytes));
    }
}

/// S6.1-03: entry links become links to the entry's public URL from
/// `base-url`, or internal references when the target is transcluded in the
/// same document.
#[test]
fn s6_1_03_entry_links() {
    let cfg = format!("{DEFAULT_CONFIG}base-url = \"https://ex.org\"\n");
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0001", "#helia.meta(title: [Root])\nOut @t-0003 and in @t-0002.\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [In])\nInside.\n")
        .entry("t-0003", "#helia.meta(title: [Out])\nOutside.\n")
        .build();
    f.helia(&["pdf", "t-0001", "--out", "l.pdf"]).ok();
    let (uris, internal) = links(&f.read_bytes("l.pdf"));
    assert!(uris.iter().any(|u| u == "https://ex.org/t-0003.html"), "{uris:?}");
    assert!(!uris.iter().any(|u| u.contains("t-0002")), "transcluded target is internal: {uris:?}");
    assert!(internal >= 1, "internal link to the transcluded entry");
}

/// S6.1-04, S6.1-05, Rpdf-04: extern results: `svg` embedded with `image`,
/// `text` as raw, `html` as its text content with `W-PDF-FALLBACK`.
#[test]
fn s6_1_04_extern_results() {
    let ext = |name: &str, mode: &str, ret: &str| {
        format!(
            "#let {name} = helia.extern(name: \"{name}\", args: (src: \"string\"), returns: \"{ret}\", run: (command: (\"fake-extern\", \"{mode}\"), stdin: (src) => src, stdout: \"{ret}\", timeout: 10, network: false), version: \"1\")\n"
        )
    };
    let src = format!(
        "#helia.meta(title: [Externs])\n{}{}{}\
         #fsvg(\"a\")\n\n#ftext(\"b\")\n\n#fhtml(\"Htmlextword\")\n",
        ext("fsvg", "svg", "svg"),
        ext("ftext", "text", "text"),
        ext("fhtml", "html", "html"),
    );
    let f = TestProject::new().entry("t-0001", &src).build();
    let mut fo = f.open();
    let rep = fo.build(None);
    assert_eq!(rep.errors, 0, "{:?}", rep.diagnostics);
    let r = fo.pdf(&id("t-0001"), None, None).expect("pdf");
    let text_hash = helia_core::Hash::of(b"b").to_hex();
    assert!(has_text(&r.bytes, &text_hash[..16]), "text result as raw: {}", pdf_text(&r.bytes));
    assert!(has_text(&r.bytes, "Htmlextword"), "html result as text: {}", pdf_text(&r.bytes));
    let fallbacks: Vec<_> = r.diagnostics.iter().filter(|d| d.code == "W-PDF-FALLBACK").collect();
    assert_eq!(fallbacks.len(), 1, "only the html result falls back: {:?}", r.diagnostics);
    // The svg result is embedded (no fallback, no error placeholder naming it).
    let t = pdf_text(&r.bytes);
    assert!(!t.contains("fsvg") && !t.contains("E-EXTERN"), "{t}");
    assert!(r.diagnostics.iter().all(|d| !d.is_error()), "{:?}", r.diagnostics);
}

/// S6.1-06: widgets render their slot content if any, else a placeholder
/// naming the widget (with a warning).
#[test]
fn s6_1_06_widgets() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [W])\n#helia.widget(\"counter\", (start: 1), [Slotfallbackword])\n")
        .entry("t-0002", "#helia.meta(title: [W2])\n#helia.widget(\"tetris\", (size: 3))\n")
        .build();
    let mut fo = f.open();
    let r = fo.pdf(&id("t-0001"), None, None).expect("pdf");
    assert!(has_text(&r.bytes, "Slotfallbackword"), "{}", pdf_text(&r.bytes));
    let r = fo.pdf(&id("t-0002"), None, None).expect("pdf");
    assert!(has_text(&r.bytes, "tetris"), "placeholder names the widget: {}", pdf_text(&r.bytes));
    assert!(codes(&r.diagnostics).contains(&"W-PDF-FALLBACK".to_string()), "{:?}", r.diagnostics);
}

/// S6.1-07: `helia.html` renders as its text content with `W-PDF-FALLBACK`.
#[test]
fn s6_1_07_helia_html_fallback() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [H])\n#helia.html(\"aside\", (class: \"n\"), [Asidetextword])\n")
        .build();
    let r = f.helia(&["pdf", "t-0001"]);
    r.ok();
    assert!(r.stderr.contains("W-PDF-FALLBACK"), "{r:?}");
    assert!(has_text(&f.read_bytes("t-0001.pdf"), "Asidetextword"));
}

/// S6.1-09: citations are formatted by hayagriva as in HTML, so the rendered
/// citation text agrees.
#[test]
fn s6_1_09_citations_agree_with_html() {
    let bib = "@book{knuth84,\n  author = {Knuth, Donald E.},\n  title = {The TeXbook},\n  publisher = {Addison-Wesley},\n  year = {1984},\n}\n";
    let cfg = format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\"]\ncitation-style = \"ieee\"\n");
    let f = TestProject::new()
        .config(&cfg)
        .file("refs/refs.bib", bib)
        .entry("t-0001", "#helia.meta(title: [C])\nAs shown in #cite(\"knuth84\").\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let i = page.find("<cite class=\"helia-cite\"").expect("citation in HTML");
    let cite = &page[i..i + page[i..].find("</cite>").unwrap()];
    let rendered = html_text(cite);
    assert!(!rendered.is_empty());
    f.helia(&["pdf", "t-0001"]).ok();
    let pdf = f.read_bytes("t-0001.pdf");
    assert!(has_text(&pdf, &rendered), "{rendered:?} in PDF text:\n{}", pdf_text(&pdf));
}

/// S6.1-10: image assets embed.
#[test]
fn s6_1_10_image_assets_embed() {
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\"><rect width=\"20\" height=\"20\" fill=\"red\"/></svg>";
    let f = TestProject::new()
        .file("assets/pic.svg", svg)
        .entry("t-0001", "#helia.meta(title: [I])\n#image(\"pic.svg\", alt: \"pic\")\n")
        .build();
    let mut fo = f.open();
    fo.build(None);
    let r = fo.pdf(&id("t-0001"), None, None).expect("pdf");
    assert!(
        !codes(&r.diagnostics).contains(&"W-PDF-FALLBACK".to_string()),
        "embedded, no fallback: {:?}",
        r.diagnostics
    );
}

/// S6.1-14: a kind's `pdf.preamble` sets page defaults (inherited from the
/// parent kind when unset: `note` supplies A4); a project-level preamble
/// (`[pdf] preamble` naming an entry exporting `preamble`) applies before it.
#[test]
fn s6_1_14_preambles() {
    let cfg = format!("{DEFAULT_CONFIG}\n[pdf]\npreamble = \"t-0009\"\n");
    let kinds = "#helia.meta(title: [Kinds])\n\
                 #let paper = helia.kind(name: \"paper\", pdf: (preamble: \"#set page(paper: \\\"us-letter\\\")\"))\n\
                 #let plain = helia.kind(name: \"plain\")\n";
    let tf = TestProject::new()
        .entry("t-0100", kinds)
        .entry("t-0001", "#import \"t-0100\": paper\n#show: paper\n#helia.meta(title: [Paper])\nP.\n")
        .entry("t-0002", "#import \"t-0100\": plain\n#show: plain\n#helia.meta(title: [Plain])\nQ.\n")
        .entry("t-0009", "#helia.meta(title: [Preamble])\n#let preamble = \"#set page(flipped: true)\"\n");
    // Without a project preamble: letter for paper, inherited A4 for plain.
    let f = tf.clone().build();
    f.helia(&["pdf", "t-0001", "--out", "a.pdf"]).ok();
    f.helia(&["pdf", "t-0002", "--out", "b.pdf"]).ok();
    assert!(approx(page_size(&f.read_bytes("a.pdf")), LETTER), "{:?}", page_size(&f.read_bytes("a.pdf")));
    assert!(approx(page_size(&f.read_bytes("b.pdf")), A4), "{:?}", page_size(&f.read_bytes("b.pdf")));
    // With the project preamble (flipped) printed before the kind's.
    let f = tf.config(&cfg).build();
    f.helia(&["pdf", "t-0001", "--out", "a.pdf"]).ok();
    f.helia(&["pdf", "t-0002", "--out", "b.pdf"]).ok();
    assert!(approx(page_size(&f.read_bytes("a.pdf")), (LETTER.1, LETTER.0)), "{:?}", page_size(&f.read_bytes("a.pdf")));
    assert!(approx(page_size(&f.read_bytes("b.pdf")), (A4.1, A4.0)), "{:?}", page_size(&f.read_bytes("b.pdf")));
}

/// S6.1-18, S6.1-19, Mpdf-02: the PDF uses the kind's `pdf.layout` when set
/// (else its layout); a layout can branch on `helia.target == "pdf"`.
#[test]
fn s6_1_18_pdf_layout_and_target() {
    let kinds = r#"#helia.meta(title: [Kinds])
#let tl(entry, body) = { if helia.target == "pdf" [TARGETPDFWORD] else [TARGETHTMLWORD]; body }
#let pl(entry, body) = { [PDFLAYOUTWORD]; body }
#let branchy = helia.kind(name: "branchy", layout: tl)
#let sep = helia.kind(name: "sep", layout: tl, pdf: (layout: pl))
"#;
    let f = TestProject::new()
        .entry("t-0100", kinds)
        .entry("t-0001", "#import \"t-0100\": branchy\n#show: branchy\n#helia.meta(title: [B])\nBodyone.\n")
        .entry("t-0002", "#import \"t-0100\": sep\n#show: sep\n#helia.meta(title: [S])\nBodytwo.\n")
        .build();
    f.build(&[]).ok();
    assert!(f.read("output/t-0001.html").contains("TARGETHTMLWORD"));
    assert!(
        f.read("output/t-0002.html").contains("TARGETHTMLWORD")
            && !f.read("output/t-0002.html").contains("PDFLAYOUTWORD")
    );
    f.helia(&["pdf", "t-0001", "--out", "a.pdf"]).ok();
    let a = f.read_bytes("a.pdf");
    assert!(has_text(&a, "TARGETPDFWORD") && !has_text(&a, "TARGETHTMLWORD"), "{}", pdf_text(&a));
    f.helia(&["pdf", "t-0002", "--out", "b.pdf"]).ok();
    let b = f.read_bytes("b.pdf");
    assert!(has_text(&b, "PDFLAYOUTWORD") && has_text(&b, "Bodytwo"), "{}", pdf_text(&b));
    assert!(!has_text(&b, "TARGETPDFWORD"), "pdf.layout replaces the page layout: {}", pdf_text(&b));
}

/// Mpdf-01 (Mrendering-02): the base layout drops its table of contents,
/// backlinks and related entries in PDF.
#[test]
fn mpdf_01_base_layout_drops_web_pieces() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Main], tags: (\"x\",), toc: true)\n= Sec <sec>\nMainbody.\n#helia.transclude(\"t-0002\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [Kid])\nKid body.\n")
        .entry("t-0003", "#helia.meta(title: [Linker], tags: (\"x\",))\nTo @t-0001.\n")
        // related shares a tag without a link (a linker is a backlink already)
        .entry("t-0004", "#helia.meta(title: [Sibling], tags: (\"x\",))\nApart.\n")
        .build();
    f.build(&[]).ok();
    let html = f.read("output/t-0001.html");
    assert!(
        html.contains("helia-backlinks") && html.contains("helia-related") && html.contains("helia-toc"),
        "sanity: HTML has them"
    );
    f.helia(&["pdf", "t-0001"]).ok();
    let t = pdf_text(&f.read_bytes("t-0001.pdf"));
    assert!(squeeze(&t).contains("Mainbody"));
    for s in ["Backlinks", "Related", "Contents", "Linker", "Sibling"] {
        assert!(!t.contains(s), "{s:?} in PDF:\n{t}");
    }
}

// ------------------------------------------------------------------ caching

/// S6.1-15, Rpdf-01: a PDF is cached in the store (namespace `pdf`) under the
/// hash of the printed source and preamble: re-export is free; a source or
/// preamble change misses.
#[test]
fn s6_1_15_cached_in_store() {
    let f = three_levels()
        .entry("t-0009", "#helia.meta(title: [Pre])\n#let preamble = \"#set page(flipped: true)\"\n")
        .build();
    {
        let mut fo = f.open();
        let a = fo.pdf(&id("t-0001"), None, None).expect("pdf");
        assert!(!a.cached, "first export compiles");
        assert!(a.path.starts_with(&f.root), "{}", a.path);
        assert_eq!(std::fs::read(&a.path).unwrap(), a.bytes, "the PDF lives in the store");
        let b = fo.pdf(&id("t-0001"), None, None).expect("pdf");
        assert!(b.cached, "re-export served from the store");
        assert_eq!(a.bytes, b.bytes);
        assert!(!f.list(".store/keys/pdf").is_empty(), "store namespace pdf: {:?}", f.list(".store"));
        // A change in the source misses.
        fo.set_source(&id("t-0003"), "#helia.meta(title: [Grand title])\nChangedgrand.\n");
        let c = fo.pdf(&id("t-0001"), None, None).expect("pdf");
        assert!(!c.cached);
        assert!(has_text(&c.bytes, "Changedgrand."));
    }
    // A fresh process: still cached (persistent store).
    let mut fo = f.open();
    let d = fo.pdf(&id("t-0002"), None, None).expect("pdf");
    assert!(!d.cached);
    let mut fo2 = f.open();
    assert!(fo2.pdf(&id("t-0002"), None, None).expect("pdf").cached, "cache survives the process");
    // Only the project preamble changes: miss.
    f.write("helia.toml", format!("{DEFAULT_CONFIG}\n[pdf]\npreamble = \"t-0009\"\n"));
    let mut fo3 = f.open();
    assert!(!fo3.pdf(&id("t-0002"), None, None).expect("pdf").cached, "preamble is part of the key");
}

/// Mpdf-03: the daemon's `entry.pdf` returns `{path, hash, size, cached,
/// diagnostics}` and serves a repeated export from the store.
#[test]
fn mpdf_03_daemon_entry_pdf_cached() {
    let f = three_levels().build();
    let mut d = f.daemon(&[]);
    let a = d.call("entry.pdf", json!({ "id": "t-0002" })).expect("entry.pdf");
    for k in ["path", "hash", "size", "cached", "diagnostics"] {
        assert!(a.get(k).is_some(), "{k} in {a}");
    }
    assert_eq!(a["cached"], false, "{a}");
    let b = d.call("entry.pdf", json!({ "id": "t-0002" })).expect("entry.pdf");
    assert_eq!(b["cached"], true, "{b}");
    assert_eq!(a["hash"], b["hash"]);
    let bytes = std::fs::read(a["path"].as_str().unwrap()).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    assert_eq!(a["size"].as_u64(), Some(bytes.len() as u64));
}

/// S6.1-16: exports are deterministic: with `HELIA_NOW` pinned the same entry
/// yields byte-identical PDFs (across projects and after clearing the store).
#[test]
fn s6_1_16_deterministic() {
    let a = three_levels().build();
    let b = three_levels().build();
    a.helia(&["pdf", "t-0001"]).ok();
    b.helia(&["pdf", "t-0001"]).ok();
    let pa = a.read_bytes("t-0001.pdf");
    assert_eq!(pa, b.read_bytes("t-0001.pdf"), "identical across projects");
    std::fs::remove_dir_all(a.root.join(".store")).unwrap();
    a.helia(&["pdf", "t-0001", "--out", "again.pdf"]).ok();
    assert_eq!(pa, a.read_bytes("again.pdf"), "identical after recompiling");
}

// ------------------------------------------------------------------ helia build --pdf

/// S6.1-17: `helia build --pdf` exports every entry whose kind sets
/// `pdf.export: true`, writing next to the HTML; plain `helia build` writes no
/// PDFs.
#[test]
fn s6_1_17_build_pdf_exports_marked_kinds() {
    let cfg = format!("{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n");
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0100", "#helia.meta(title: [K])\n#let paper = helia.kind(name: \"paper\", pdf: (export: true))\n")
        .entry("t-0001", "#import \"t-0100\": paper\n#show: paper\n#helia.meta(title: [Paper])\nPaperbody.\n")
        .entry("t-0002", "#helia.meta(title: [Note])\nNote.\n")
        .entry("t-0003", "#import \"t-0100\": paper\n#show: paper\n#helia.meta(title: [Secret paper], visibility: \"private\")\nS.\n")
        .build();
    f.build(&["--profile", "public"]).ok();
    assert!(!f.list("output/public").iter().any(|p| p.ends_with(".pdf")), "no PDFs without --pdf");
    f.build(&["--profile", "public", "--pdf"]).ok();
    let pdfs: Vec<String> = f.list("output/public").into_iter().filter(|p| p.ends_with(".pdf")).collect();
    assert_eq!(pdfs, vec!["t-0001.pdf".to_string()], "only the exported, written kind");
    assert!(f.exists("output/public/t-0001.html"));
    let bytes = f.read_bytes("output/public/t-0001.pdf");
    assert!(bytes.starts_with(b"%PDF") && has_text(&bytes, "Paperbody."));
}
