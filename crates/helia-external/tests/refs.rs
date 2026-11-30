//! `helia ref add` through every resolver path (mock endpoints), PDF policy,
//! key collisions, `helia ref import`, and one live smoke test.

use crate::common;

use camino::{Utf8Path, Utf8PathBuf};
use common::*;
use helia_core::Config;
use helia_external::http::{HttpClient, HttpOpts};
use helia_external::refs::{AddOpts, Endpoints, Existing, Importer};

fn project(extra: &str) -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
    std::fs::write(root.join("helia.toml"), format!("[project]\nid-prefix = \"t\"\n{extra}")).unwrap();
    std::fs::create_dir_all(root.join("entries")).unwrap();
    let cfg = Config::load(&root).unwrap();
    (dir, cfg)
}

fn importer<'a>(cfg: &'a Config, mock: &helia_external::mock::MockServer, existing: Existing) -> Importer<'a> {
    let m = mock.url().to_string();
    let client = HttpClient::new(HttpOpts {
        rewrites: vec![
            ("https://ieeexplore.ieee.org".into(), m.clone()),
            ("https://repo.example".into(), m.clone()),
            ("https://oa.example".into(), format!("{m}/oa")),
        ],
        rate_limit: std::time::Duration::ZERO,
        ..HttpOpts::default()
    });
    Importer::with(cfg, client, Endpoints::all_at(&m), existing)
}

fn read(root: &Utf8Path, rel: &str) -> String {
    std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

#[test]
fn arxiv_with_pdf() {
    let (_d, cfg) = project("");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    let a = imp.add("arXiv:2301.00001", &AddOpts::default());
    assert_eq!(a.status, "created", "{a:?}");
    assert_eq!(a.id.as_deref(), Some("lovelace2023graded"));
    assert_eq!(a.pdf.as_deref(), Some("pdfs/lovelace2023graded.pdf"));
    let src = read(&cfg.root, "entries/references/lovelace2023graded/lovelace2023graded.hel");
    for want in [
        "#show: reference",
        "title: [Graded Monads and Effect Systems for Everyone]",
        "author: (\"Ada Lovelace\", \"Émile Borel\")",
        "year: 2023",
        "month: 1",
        "eprint: \"2301.00001\"",
        "doi: \"10.1145/9999999\"",
        "pdf: helia.asset(\"pdfs/lovelace2023graded.pdf\")",
        "abstract: [We study graded monads. They are everywhere.]",
    ] {
        assert!(src.contains(want), "missing {want} in\n{src}");
    }
    // with a DOI, the BibTeX cites the published version, as publishers do
    assert!(!src.contains("archiveprefix = {arXiv}"), "{src}");
    assert!(std::fs::read(cfg.root.join("assets/pdfs/lovelace2023graded.pdf")).unwrap().starts_with(b"%PDF-"));
    // The generated entry parses as typst.
    assert!(typst_syntax::parse(&src).errors_and_warnings().0.is_empty());
    // Adding it again is a no-op (same arXiv ID).
    let again = imp.add("https://arxiv.org/abs/2301.00001v2", &AddOpts::default());
    assert_eq!(again.status, "exists");
    assert_eq!(again.id.as_deref(), Some("lovelace2023graded"));
}

#[test]
fn doi_via_crossref_with_unpaywall_pdf() {
    let (_d, cfg) = project("[references]\nunpaywall-email = \"me@example.org\"\n");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    let a = imp.add("doi:10.1145/3729281", &AddOpts::default());
    assert_eq!(a.status, "created", "{a:?}");
    assert_eq!(a.id.as_deref(), Some("schaefer2025intrinsic"));
    assert_eq!(a.source.as_deref(), Some("crossref"));
    assert!(a.pdf.is_some(), "{a:?}");
    let src = read(&cfg.root, "entries/references/schaefer2025intrinsic/schaefer2025intrinsic.hel");
    assert!(src.contains("entry-type: \"article\""));
    assert!(src.contains("container: \"Proceedings of the ACM on Programming Languages\""));
    assert!(src.contains("pages: \"1--30\""));
    assert!(src.contains("abstract: [We present a calculus for parsers & grammars.]"), "{src}");
    assert!(mock.paths().iter().any(|p| p.starts_with("/unpaywall/")));
}

#[test]
fn doi_without_unpaywall_email_never_asks_unpaywall() {
    let (_d, cfg) = project("");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    // An ACM DL URL: the DOI comes from the path; no landing page fetch.
    let a = imp.add("https://dl.acm.org/doi/10.1145/3729281", &AddOpts::default());
    assert_eq!(a.status, "created", "{a:?}");
    assert!(a.pdf.is_none());
    assert_eq!(a.pdf_note.as_deref(), Some("no open-access PDF known"));
    assert!(!mock.paths().iter().any(|p| p.starts_with("/unpaywall/") || p.contains("dl.acm")));
    assert!(!cfg.root.join("assets/pdfs").exists());
}

#[test]
fn landing_page_highwire_paywalled_pdf_is_not_taken() {
    let (_d, cfg) = project("");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    // IEEE: DOI from the page's metadata, then Crossref; citation_pdf_url
    // answers with a login page, so no PDF.
    let a = imp.add("https://ieeexplore.ieee.org/document/8785708", &AddOpts::default());
    assert_eq!(a.status, "created", "{a:?}");
    assert_eq!(a.source.as_deref(), Some("landing+crossref"));
    assert_eq!(a.id.as_deref(), Some("hopper2019categorical"));
    assert!(a.pdf.is_none());
    assert!(a.pdf_note.as_deref().unwrap().contains("not a PDF"), "{a:?}");
    let src = read(&cfg.root, "entries/references/hopper2019categorical/hopper2019categorical.hel");
    assert!(src.contains("entry-type: \"inproceedings\""));
    assert!(src.contains("doi: \"10.1109/LICS.2019.8785708\""));
}

#[test]
fn landing_page_without_doi_open_pdf() {
    let (_d, cfg) = project("");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    let a = imp.add("https://repo.example/repo/record/7", &AddOpts::default());
    assert_eq!(a.status, "created", "{a:?}");
    assert_eq!(a.source.as_deref(), Some("landing"));
    assert_eq!(a.id.as_deref(), Some("turing1936notes"));
    assert_eq!(a.pdf.as_deref(), Some("pdfs/turing1936notes.pdf"));
    let src = read(&cfg.root, "entries/references/turing1936notes/turing1936notes.hel");
    assert!(src.contains("author: (\"Alan Turing\", \"Alonzo Church\")"), "{src}");
    assert!(src.contains("container: \"Journal of Open Repositories\""));
    // --no-pdf.
    let (_d2, cfg2) = project("");
    let mut imp2 = importer(&cfg2, &mock, Existing::default());
    let b = imp2.add("https://repo.example/repo/record/7", &AddOpts { no_pdf: true, ..Default::default() });
    assert!(b.pdf.is_none() && b.pdf_note.is_none());
}

#[test]
fn doi_content_negotiation_fallback() {
    let (_d, cfg) = project("");
    let mock = mock();
    let mut imp = importer(&cfg, &mock, Existing::default());
    let a = imp.add("10.9999/only-bibtex", &AddOpts { no_pdf: true, ..Default::default() });
    assert_eq!(a.status, "created", "{a:?}");
    assert_eq!(a.source.as_deref(), Some("doi"));
    assert_eq!(a.id.as_deref(), Some("noether1921only"));
    let seen = mock.seen();
    let neg = seen.iter().find(|s| s.path == "/doi/10.9999/only-bibtex").unwrap();
    assert_eq!(neg.header("accept"), Some("application/x-bibtex"));
}

#[test]
fn key_collisions() {
    let (_d, cfg) = project("");
    let mock = mock();
    let existing = Existing { ids: ["lovelace2023graded".to_string()].into(), ..Default::default() };
    let mut imp = importer(&cfg, &mock, existing);
    // Generated keys step around taken IDs.
    let a = imp.add("2301.00001", &AddOpts { no_pdf: true, ..Default::default() });
    assert_eq!(a.id.as_deref(), Some("lovelace2023gradeda"));
    // An explicit key that is taken is E-ID-COLLISION.
    let b = imp.add(
        "doi:10.1145/3729281",
        &AddOpts { key: Some("lovelace2023graded".into()), no_pdf: true, ..Default::default() },
    );
    assert_eq!(b.status, "failed");
    assert_eq!(b.code.as_deref(), Some("E-ID-COLLISION"));
    // Unknown inputs fail cleanly.
    let c = imp.add("not an identifier", &AddOpts::default());
    assert_eq!(c.code.as_deref(), Some("E-REF"));
}

#[test]
fn import_bib() {
    // (lookups off: an item with a DOI would ask pldb, and OpenAlex for a missing abstract)
    let (_d, cfg) = project("[references]\nfetch-abstract = false\npldb-lookup = false\n");
    let mock = mock();
    let text = std::fs::read_to_string(fixtures().join("refs.bib")).unwrap();
    let existing = Existing { ids: ["maclane".to_string()].into(), ..Default::default() };
    let mut imp = importer(&cfg, &mock, existing.clone());
    let out = imp.import_bib(&text, &AddOpts::default()).unwrap();
    let st: Vec<(&str, &str)> = out.iter().map(|a| (a.input.as_str(), a.status.as_str())).collect();
    assert_eq!(st, [("moggi1991notions", "created"), ("wadler2023monads", "created"), ("maclane", "failed")]);
    assert_eq!(out[2].code.as_deref(), Some("E-ID-COLLISION"));
    let src = read(&cfg.root, "entries/references/wadler2023monads/wadler2023monads.hel");
    assert!(src.contains("author: (\"Philip Wadler\", \"Ada Lovelace\")"), "{src}");
    assert!(src.contains("eprint: \"2305.12345\""));
    assert!(src.contains("month: 5"));
    assert!(src.contains("@misc{wadler2023monads"), "{src}");
    let moggi = read(&cfg.root, "entries/references/moggi1991notions/moggi1991notions.hel");
    assert!(moggi.contains("container: \"Information and Computation\""), "{moggi}");
    assert!(moggi.contains("doi: \"10.1016/0890-5401(91)90052-4\""));
    // No network for a bib import (no PDF fetching; lookups off).
    assert_eq!(mock.connections(), 0);
    // --rename.
    let (_d2, cfg2) = project("");
    let mut imp2 = importer(&cfg2, &mock, existing);
    let out = imp2.import_bib(&text, &AddOpts { rename: true, ..Default::default() }).unwrap();
    assert_eq!(out[2].id.as_deref(), Some("maclanea"));
}

/// Live smoke test against the real arXiv and Crossref APIs (network).
#[test]
#[ignore]
fn live_arxiv_and_crossref() {
    let (_d, cfg) = project("");
    let mut imp = Importer::new(&cfg, Existing::default());
    let a = imp.add("arXiv:1706.03762", &AddOpts::default());
    eprintln!("{a:?}");
    assert_eq!(a.status, "created");
    assert!(a.id.as_deref().unwrap().starts_with("vaswani2017attention"));
    assert!(a.pdf.is_some());
    let b = imp.add("doi:10.1016/0890-5401(91)90052-4", &AddOpts { no_pdf: true, ..Default::default() });
    eprintln!("{b:?}");
    assert_eq!(b.status, "created");
    assert_eq!(b.id.as_deref(), Some("moggi1991notions"));
}

/// Re-importing a bib item without DOI or arXiv ID (whose key is now the
/// entry an earlier import wrote) is "exists", not E-ID-COLLISION.
#[test]
fn reimport_bib_without_doi_is_exists() {
    let (_d, cfg) = project("");
    let mock = mock();
    let text = "@book{knuth84, title = {The TeXbook}, author = {Donald Knuth}, year = {1984}}\n";
    let mut imp = importer(&cfg, &mock, Existing::default());
    let out = imp.import_bib(text, &AddOpts::default()).unwrap();
    assert_eq!(out[0].status, "created");
    let existing = Existing { ids: ["knuth84".to_string()].into(), ..Default::default() };
    let mut imp = importer(&cfg, &mock, existing);
    let out = imp.import_bib(text, &AddOpts::default()).unwrap();
    assert_eq!(out[0].status, "exists", "{:?}", out[0]);
    assert_eq!(out[0].id.as_deref(), Some("knuth84"));
}
