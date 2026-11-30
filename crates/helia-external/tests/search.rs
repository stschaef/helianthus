//! Reference search (`helia ref search`, daemon `ref.search`): every source
//! against canned responses (`fixtures/external/search/`) on the mock
//! server, merging and ranking, politeness (mailto only when configured),
//! failing sources, and one live smoke test (`--ignored`).

use helia_external::http::{HttpClient, HttpOpts};
use helia_external::mock::{MockServer, Route};
use helia_external::search::{self, SearchEndpoints, SearchOpts};

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(helia_testing::workspace_root().join("fixtures/external/search").join(name)).unwrap()
}

/// A mock serving every source.
pub fn mock_all() -> MockServer {
    let m = MockServer::start();
    m.route("/arxiv/api/query?*", Route::ok("application/atom+xml", fixture("arxiv.xml")));
    m.route("/crossref/works?*", Route::ok("application/json", fixture("crossref.json")));
    m.route("/openalex/works?*", Route::ok("application/json", fixture("openalex.json")));
    m.route("/s2/graph/v1/paper/search?*", Route::ok("application/json", fixture("s2.json")));
    m.route("/dblp/search/publ/api?*", Route::ok("application/json", fixture("dblp.json")));
    m
}

fn client() -> HttpClient {
    HttpClient::new(HttpOpts { rate_limit: std::time::Duration::ZERO, ..HttpOpts::default() })
}

fn opts(m: &MockServer) -> SearchOpts {
    SearchOpts { limit: 10, year: 2026, endpoints: SearchEndpoints::all_at(m.url()), ..SearchOpts::default() }
}

#[test]
fn parsers_read_each_api() {
    let s = |f: &str| String::from_utf8(fixture(f)).unwrap();
    let a = search::parse_arxiv(&s("arxiv.xml")).unwrap();
    assert_eq!(a.len(), 2);
    assert_eq!(a[0].title, "Linear Logic for Resource Semantics");
    assert_eq!(a[0].arxiv.as_deref(), Some("2301.00001"));
    assert_eq!(a[0].doi.as_deref(), Some("10.1145/3729281"));
    assert_eq!(a[0].authors, vec!["Ada Lovelace", "Alan Turing"]);
    assert_eq!(a[0].year, Some(2023));
    assert_eq!(a[0].venue.as_deref(), Some("Proc. ACM Program. Lang. 9 (2025)"));
    assert_eq!(a[0].pdf.as_deref(), Some("http://arxiv.org/pdf/2301.00001v2"));
    assert_eq!(a[1].venue.as_deref(), Some("arXiv"));

    let c = search::parse_crossref(&s("crossref.json")).unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(c[0].year, Some(2025));
    assert_eq!(c[0].citations, Some(12));
    assert_eq!(c[0].abstract_.as_deref(), Some("We study linear logic as a logic of resources."));
    assert_eq!(c[0].pdf, None, "Crossref links are not known to be open access");
    assert_eq!(c[1].url.as_deref(), Some("https://doi.org/10.1016/0304-3975(87)90045-4"));

    let o = search::parse_openalex(&s("openalex.json")).unwrap();
    assert_eq!(o[0].doi.as_deref(), Some("10.1016/0304-3975(87)90045-4"));
    assert_eq!(o[0].abstract_.as_deref(), Some("The linear logic paper."));
    assert!(o[0].pdf.as_deref().unwrap().ends_with("/pdf"));
    assert_eq!(o[1].pdf, None);
    assert_eq!(o[1].authors, vec!["Luís Caires", "Frank Pfenning"]);

    let p = search::parse_s2(&s("s2.json")).unwrap();
    assert_eq!(p[0].arxiv.as_deref(), Some("2301.00001"));
    assert_eq!(p[0].citations, Some(15));
    assert_eq!(p[1].doi, None);

    let d = search::parse_dblp(&s("dblp.json")).unwrap();
    assert_eq!(d[0].title, "Linear Logic");
    assert_eq!(d[0].authors, vec!["Jean-Yves Girard"]);
    assert_eq!(d[0].year, Some(1987));
    assert_eq!(d[1].arxiv.as_deref(), Some("2405.12345"));

    assert!(search::parse_crossref("not json").is_err());
    assert!(search::parse_arxiv("<feed").is_err());
}

#[test]
fn search_merges_and_ranks_all_sources() {
    let m = mock_all();
    let r = search::search(&client(), "linear logic", &opts(&m));
    assert!(r.sources.iter().all(|s| s.status == "ok"), "{:?}", r.sources);
    assert_eq!(r.sources.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), search::SOURCES);
    let titles: Vec<(&str, f64)> = r.hits.iter().map(|h| (h.title.as_str(), h.score)).collect();
    assert_eq!(
        titles,
        vec![
            ("Linear logic", 172.161),
            ("Session Types as Linear Logic Propositions", 97.928),
            ("Linear Logic for Resource Semantics", 91.791),
            ("Proof Nets Revisited", 7.5),
        ]
    );
    let girard = &r.hits[0];
    assert_eq!(girard.sources, vec!["crossref", "openalex", "dblp"]);
    assert_eq!(girard.citations, Some(5200));
    assert_eq!(girard.input, "doi:10.1016/0304-3975(87)90045-4");
    let res = &r.hits[2];
    assert_eq!(res.sources, vec!["crossref", "semanticscholar", "arxiv"]);
    assert_eq!(res.pdf.as_deref(), Some("https://arxiv.org/pdf/2301.00001"));
    assert_eq!(res.year, Some(2025));
    assert_eq!(res.arxiv.as_deref(), Some("2301.00001"));
    assert_eq!(r.hits[1].input, "https://example.org/caires-pfenning");
    assert_eq!(r.hits[3].input, "arXiv:2405.12345");
    // One request per source, in parallel; no mailto without a contact.
    let paths = m.paths();
    assert_eq!(paths.len(), 5, "{paths:?}");
    assert!(paths.iter().all(|p| !p.contains("mailto")), "{paths:?}");
    let seen = m.seen();
    assert!(seen.iter().all(|s| s.header("user-agent").is_some_and(|u| u.contains("helia"))));
}

#[test]
fn contact_email_only_when_configured() {
    let m = mock_all();
    let o = SearchOpts { contact: Some("me@example.org".into()), ..opts(&m) };
    search::search(&client(), "linear logic", &o);
    let paths = m.paths();
    let with: Vec<&String> = paths.iter().filter(|p| p.contains("mailto=me%40example.org")).collect();
    assert_eq!(with.len(), 2, "Crossref and OpenAlex only: {paths:?}");
    assert!(with.iter().all(|p| p.starts_with("/crossref") || p.starts_with("/openalex")));
}

#[test]
fn failing_sources_and_subsets() {
    let m = MockServer::start();
    m.route("/crossref/works?*", Route::ok("application/json", fixture("crossref.json")));
    m.route("/openalex/works?*", Route::status(503));
    m.route("/s2/graph/v1/paper/search?*", Route::ok("application/json", "{oops"));
    let o = SearchOpts { sources: vec!["crossref".into(), "openalex".into(), "semanticscholar".into()], ..opts(&m) };
    let r = search::search(&client(), "linear logic", &o);
    let st: Vec<(&str, &str)> = r.sources.iter().map(|s| (s.name.as_str(), s.status.as_str())).collect();
    assert_eq!(st, vec![("crossref", "ok"), ("openalex", "error"), ("semanticscholar", "error")]);
    assert_eq!(r.sources[1].error.as_deref(), Some("HTTP 503"));
    assert_eq!(r.hits.len(), 2);
    assert!(m.paths().iter().all(|p| !p.starts_with("/arxiv") && !p.starts_with("/dblp")));
    // Limit applies to the merged list; empty queries ask nobody.
    let r = search::search(&client(), "linear logic", &SearchOpts { limit: 1, ..o.clone() });
    assert_eq!(r.hits.len(), 1);
    let before = m.connections();
    let r = search::search(&client(), "   ", &o);
    assert!(r.hits.is_empty() && r.sources.is_empty());
    assert_eq!(m.connections(), before);
}

/// Live: the real APIs (run with `--ignored`; needs network).
#[test]
#[ignore]
fn live_search_smoke() {
    let c = HttpClient::new(HttpOpts::default());
    let o = SearchOpts { limit: 5, endpoints: SearchEndpoints::default(), ..SearchOpts::default() };
    let r = search::search(&c, "Linear logic Girard", &o);
    for s in &r.sources {
        eprintln!(
            "{}: {} ({} hits, {} ms){}",
            s.name,
            s.status,
            s.count,
            s.ms,
            s.error.as_deref().map(|e| format!(": {e}")).unwrap_or_default()
        );
    }
    for h in &r.hits {
        eprintln!("{:>8.3} {} ({:?}) [{}] {}", h.score, h.title, h.year, h.sources.join(","), h.input);
    }
    assert!(r.sources.iter().filter(|s| s.status == "ok").count() >= 3, "{:?}", r.sources);
    assert!(!r.hits.is_empty());
}
