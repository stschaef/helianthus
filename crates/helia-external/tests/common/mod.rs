//! Shared helpers: fixtures, source configurations like the base entries,
//! and a mock server serving `fixtures/external/http`.

use camino::Utf8PathBuf;
use helia_external::mock::{MockServer, Route};
use helia_external::request::{Op, Request, SourceConfig, Theme};

pub fn fixtures() -> Utf8PathBuf {
    Utf8PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/external")
}

pub fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join("http").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

pub fn fixture_str(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

/// `@base/nlab`'s configuration.
pub fn nlab() -> SourceConfig {
    SourceConfig {
        name: "nlab".into(),
        select: Some("#revision".into()),
        drop: [
            ".rightHandSide",
            ".maruku_toc",
            "h1#contents",
            ".webName",
            ".navigation",
            ".revisedby",
            ".noprint",
            "#footer",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        title: Some("#pageName".into()),
        license: Some("CC BY-SA 4.0".into()),
        refresh_days: Some(30),
        page_prefix: Some("https://ncatlab.org/nlab/show/".into()),
        theme: Theme {
            badge: Some("nLab".into()),
            accent: Some("#226622".into()),
            css: Some(".num_defn { border-left: 2px solid var(--helia-ext-accent) }".into()),
        },
        ..SourceConfig::default()
    }
}

/// `@base/wikipedia`'s configuration.
pub fn wikipedia() -> SourceConfig {
    SourceConfig {
        name: "wikipedia".into(),
        drop: [
            ".mwe-math-fallback-image-inline",
            ".mwe-math-fallback-image-display",
            "sup.mw-ref",
            ".mw-references-wrap",
            ".reflist",
            ".navbox",
            ".hatnote",
            ".metadata",
            ".noprint",
            ".mw-editsection",
            ".mw-empty-elt",
            ".shortdescription",
            ".sistersitebox",
            "[role=navigation]",
            "table.ambox",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        license: Some("CC BY-SA 4.0".into()),
        page_prefix: Some("https://en.wikipedia.org/wiki/".into()),
        theme: Theme { badge: Some("Wikipedia".into()), accent: Some("#3366cc".into()), css: None },
        ..SourceConfig::default()
    }
}

pub fn project_src() -> SourceConfig {
    SourceConfig {
        name: "jms".into(),
        format: "forester-xml".into(),
        math: "tex".into(),
        tree_url: Some("https://project.example/{id}/".into()),
        page_prefix: Some("https://project.example//".into()),
        theme: Theme { badge: Some("jms".into()), ..Theme::default() },
        ..SourceConfig::default()
    }
}

pub fn nlab_req(page: &str, op: Op, section: Option<&str>) -> Request {
    Request {
        op,
        source: nlab(),
        page: page.into(),
        url: format!("https://ncatlab.org/nlab/show/{}", page.replace(' ', "+")),
        page_url: None,
        section: section.map(str::to_string),
        sections: None,
        depth: None,
    }
}

/// A mock serving every fixture under the paths the tests use.
pub fn mock() -> MockServer {
    let m = MockServer::start();
    m.route(
        "/nlab/show/adjoint+functor",
        Route::ok("text/html; charset=utf-8", fixture("nlab-adjoint-functor.html")).header("ETag", "\"v1\""),
    );
    m.route(
        "/api/rest_v1/page/html/Adjoint_functors",
        Route::ok("text/html; charset=utf-8", fixture("wikipedia-adjoint-functors.html")),
    );
    m.route("/jms-0001/index.xml", Route::ok("application/xml", fixture("forester-jms-0001.xml")));
    m.route("/arxiv/api/query?id_list=2301.00001", Route::ok("application/atom+xml", fixture("arxiv-2301.00001.xml")));
    m.route("/arxiv/pdf/2301.00001", Route::ok("application/pdf", fixture("tiny.pdf")));
    m.route("/crossref/works/10.1145/3729281", Route::ok("application/json", fixture("crossref-10.1145-3729281.json")));
    m.route(
        "/crossref/works/10.1109/LICS.2019.8785708",
        Route::ok("application/json", fixture("crossref-10.1109-lics.2019.8785708.json")),
    );
    m.route(
        "/unpaywall/v2/10.1145/3729281?email=me@example.org",
        Route::ok("application/json", fixture("unpaywall-10.1145-3729281.json")),
    );
    m.route("/oa/paper.pdf", Route::ok("application/pdf", fixture("tiny.pdf")));
    m.route("/document/8785708", Route::ok("text/html", fixture("landing-ieee.html")));
    m.route("/stamp/stamp.jsp?arnumber=8785708", Route::ok("text/html", fixture("login.html")));
    m.route("/repo/record/7", Route::ok("text/html", fixture("landing-repo.html")));
    m.route("/files/open.pdf", Route::ok("application/pdf", fixture("tiny.pdf")));
    m.route(
        "/doi/10.9999/only-bibtex",
        Route::ok(
            "application/x-bibtex",
            "@article{x, title = {Only Via Content Negotiation}, author = {Noether, Emmy}, year = {1921}, journal = {Math. Ann.}, doi = {10.9999/only-bibtex}}",
        ),
    );
    m
}
