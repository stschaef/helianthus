//! Reference search: arXiv, Crossref, OpenAlex, Semantic Scholar and DBLP
//! queried in parallel, merged (DOI, arXiv ID, normalized title) and
//! ranked. Behind `helia ref search` and the daemon's `ref.search`; mirrored
//! in JavaScript by `base/assets/paper-search.js` (same URLs, parsers,
//! merge and ranking; both are tested on `fixtures/external/search/`).
//!
//! Politeness: one request per source per search, the client's per-host
//! rate limit and User-Agent, and a `mailto` for the Crossref and OpenAlex
//! polite pools only when `[references] contact-email` is configured.

use std::collections::BTreeSet;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value as J;

use crate::http::HttpClient;

/// Every source, in the order results are reported.
pub const SOURCES: &[&str] = &["arxiv", "crossref", "openalex", "semanticscholar", "dblp"];
/// Sources whose APIs send CORS headers (the widget queries them directly).
pub const CORS_SOURCES: &[&str] = &["crossref", "openalex", "semanticscholar"];
/// Merge priority: earlier sources' metadata wins.
pub const MERGE_ORDER: &[&str] = &["crossref", "openalex", "semanticscholar", "dblp", "arxiv"];
const S2_FIELDS: &str = "title,authors,venue,year,abstract,externalIds,citationCount,openAccessPdf,url";

/// API base URLs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchEndpoints {
    pub arxiv: String,
    pub crossref: String,
    pub openalex: String,
    pub semanticscholar: String,
    pub dblp: String,
}

impl Default for SearchEndpoints {
    /// The real services, overridden by `HELIA_ARXIV_API`, `HELIA_CROSSREF_API`,
    /// `HELIA_OPENALEX_API`, `HELIA_S2_API`, `HELIA_DBLP`.
    fn default() -> Self {
        let env = |k: &str, d: &str| {
            helia_core::naming::env_var(k).filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
        };
        SearchEndpoints {
            arxiv: env("HELIA_ARXIV_API", "https://export.arxiv.org/api/query"),
            crossref: env("HELIA_CROSSREF_API", "https://api.crossref.org"),
            openalex: env("HELIA_OPENALEX_API", "https://api.openalex.org"),
            semanticscholar: env("HELIA_S2_API", "https://api.semanticscholar.org"),
            dblp: env("HELIA_DBLP", "https://dblp.org"),
        }
    }
}

impl SearchEndpoints {
    /// Every endpoint under one base URL (tests: a mock server):
    /// `/arxiv/api/query`, `/crossref`, `/openalex`, `/s2`, `/dblp`.
    pub fn all_at(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        SearchEndpoints {
            arxiv: format!("{b}/arxiv/api/query"),
            crossref: format!("{b}/crossref"),
            openalex: format!("{b}/openalex"),
            semanticscholar: format!("{b}/s2"),
            dblp: format!("{b}/dblp"),
        }
    }

    fn get(&self, source: &str) -> &str {
        match source {
            "arxiv" => &self.arxiv,
            "crossref" => &self.crossref,
            "openalex" => &self.openalex,
            "semanticscholar" => &self.semanticscholar,
            _ => &self.dblp,
        }
    }
}

/// Options of [`search`].
#[derive(Clone, Debug)]
pub struct SearchOpts {
    /// Results per source, and of the merged list.
    pub limit: usize,
    /// Sources to ask (default: all).
    pub sources: Vec<String>,
    /// `[references] contact-email`: `mailto` for Crossref and OpenAlex.
    pub contact: Option<String>,
    /// The current year (recency ranking).
    pub year: i32,
    pub endpoints: SearchEndpoints,
}

impl Default for SearchOpts {
    fn default() -> Self {
        SearchOpts {
            limit: 10,
            sources: SOURCES.iter().map(|s| s.to_string()).collect(),
            contact: None,
            year: helia_core::Date::today().year,
            endpoints: SearchEndpoints::default(),
        }
    }
}

/// One search result.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hit {
    pub title: String,
    pub authors: Vec<String>,
    pub venue: Option<String>,
    pub year: Option<i32>,
    #[serde(rename = "abstract")]
    pub abstract_: Option<String>,
    pub doi: Option<String>,
    pub arxiv: Option<String>,
    pub url: Option<String>,
    /// An open-access PDF (never a paywalled link).
    pub pdf: Option<String>,
    pub citations: Option<i64>,
    pub sources: Vec<String>,
    /// What `ref.add` (the `add-paper` action) takes: `doi:..`, else
    /// `arXiv:..`, else the URL.
    #[serde(default)]
    pub input: String,
    #[serde(default)]
    pub score: f64,
}

/// How one source answered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceStatus {
    pub name: String,
    /// `ok` or `error`.
    pub status: String,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub ms: u64,
}

/// The result of [`search`] (`ref.search`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SearchResult {
    pub query: String,
    pub hits: Vec<Hit>,
    pub sources: Vec<SourceStatus>,
}

// ------------------------------------------------------------------ helpers

fn enc(s: &str) -> String {
    // encodeURIComponent.
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    percent_encoding::utf8_percent_encode(s, SET).to_string()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.map(|x| squash(&x)).filter(|x| !x.is_empty())
}

fn js_str(v: Option<&J>) -> Option<String> {
    match v? {
        J::String(s) => Some(s.clone()),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn js_int(v: Option<&J>) -> Option<i64> {
    match v? {
        J::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        J::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn first(v: Option<&J>) -> Option<&J> {
    match v? {
        J::Array(a) => a.first(),
        other => Some(other),
    }
}

/// An arXiv ID without `arXiv:` and its version suffix.
pub fn unversioned(id: &str) -> String {
    let t = id.trim();
    let t = if t.len() >= 6 && t[..6].eq_ignore_ascii_case("arxiv:") { &t[6..] } else { t };
    match t.rfind('v') {
        Some(i) if i + 1 < t.len() && t[i + 1..].chars().all(|c| c.is_ascii_digit()) => t[..i].to_string(),
        _ => t.to_string(),
    }
}

fn arxiv_from_url(u: &str) -> Option<String> {
    let lower = u.to_ascii_lowercase();
    let i = lower.find("arxiv.org/abs/").map(|i| i + 14).or_else(|| lower.find("arxiv.org/pdf/").map(|i| i + 14))?;
    let rest = &u[i..];
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.strip_suffix(".pdf").unwrap_or(rest);
    (!rest.is_empty()).then(|| unversioned(rest))
}

/// NFKD, combining marks dropped, lowercase, every run of other
/// non-alphanumerics one space, trimmed.
pub fn norm(s: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    let mut out = String::new();
    let mut space = false;
    for c in s.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)) {
        if c.is_alphanumeric() {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.extend(c.to_lowercase());
        } else {
            space = true;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn hit(
    source: &str,
    title: Option<String>,
    authors: Vec<String>,
    venue: Option<String>,
    year: Option<i64>,
    abstract_: Option<String>,
    doi: Option<String>,
    arxiv: Option<String>,
    url: Option<String>,
    pdf: Option<String>,
    citations: Option<i64>,
) -> Hit {
    Hit {
        title: squash(&title.unwrap_or_default()),
        authors: authors.iter().map(|a| squash(a)).filter(|a| !a.is_empty()).collect(),
        venue: non_empty(venue),
        year: year.map(|y| y as i32),
        abstract_: non_empty(abstract_),
        doi: doi.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
        arxiv: arxiv.map(|a| unversioned(&a)).filter(|a| !a.is_empty()),
        url: url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()),
        pdf: pdf.map(|u| u.trim().to_string()).filter(|u| !u.is_empty()),
        citations,
        sources: vec![source.to_string()],
        input: String::new(),
        score: 0.0,
    }
}

// --------------------------------------------------------------------- URLs

/// The request URL of one source.
pub fn build_url(source: &str, query: &str, limit: usize, contact: Option<&str>, ep: &SearchEndpoints) -> String {
    let base = ep.get(source).trim_end_matches('/');
    let q = query.trim();
    let mailto = contact.filter(|c| !c.is_empty()).map(|c| format!("&mailto={}", enc(c))).unwrap_or_default();
    match source {
        "arxiv" => {
            let toks: Vec<String> = q.split_whitespace().map(|t| format!("all:{}", enc(t))).collect();
            format!("{base}?search_query={}&start=0&max_results={limit}", toks.join("+AND+"))
        }
        "crossref" => format!("{base}/works?query.bibliographic={}&rows={limit}{mailto}", enc(q)),
        "openalex" => format!("{base}/works?search={}&per-page={limit}{mailto}", enc(q)),
        "semanticscholar" => {
            format!("{base}/graph/v1/paper/search?query={}&limit={limit}&fields={S2_FIELDS}", enc(q))
        }
        _ => format!("{base}/search/publ/api?q={}&format=json&h={limit}", enc(q)),
    }
}

// ------------------------------------------------------------------ parsers

/// Hits of an arXiv Atom feed.
pub fn parse_arxiv(xml: &str) -> Result<Vec<Hit>, String> {
    const ATOM: &str = "http://www.w3.org/2005/Atom";
    const ARXIV: &str = "http://arxiv.org/schemas/atom";
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("bad XML: {e}"))?;
    let mut out = Vec::new();
    for entry in doc.root_element().children().filter(|n| n.has_tag_name((ATOM, "entry"))) {
        let text = |ns: &str, name: &str| {
            entry.children().find(|n| n.has_tag_name((ns, name))).and_then(|n| n.text()).map(squash)
        };
        let id_url = text(ATOM, "id").unwrap_or_default();
        if id_url.contains("api/errors") {
            continue;
        }
        let id = id_url.find("/abs/").map(|i| unversioned(&id_url[i + 5..])).unwrap_or_default();
        let authors = entry
            .children()
            .filter(|n| n.has_tag_name((ATOM, "author")))
            .filter_map(|a| a.children().find(|n| n.has_tag_name((ATOM, "name"))).and_then(|n| n.text()).map(squash))
            .collect();
        let year = text(ATOM, "published").and_then(|p| p.get(0..4).and_then(|y| y.parse().ok()));
        let pdf = entry
            .children()
            .find(|n| n.has_tag_name((ATOM, "link")) && n.attribute("title") == Some("pdf"))
            .and_then(|n| n.attribute("href"))
            .map(str::to_string);
        let venue = text(ARXIV, "journal_ref").or_else(|| Some("arXiv".into()));
        out.push(hit(
            "arxiv",
            text(ATOM, "title"),
            authors,
            venue,
            year,
            text(ATOM, "summary"),
            text(ARXIV, "doi"),
            (!id.is_empty()).then(|| id.clone()),
            (!id.is_empty()).then(|| format!("https://arxiv.org/abs/{id}")),
            pdf,
            None,
        ));
    }
    Ok(out)
}

fn parse_json(text: &str) -> Result<J, String> {
    serde_json::from_str(text).map_err(|e| format!("bad JSON: {e}"))
}

/// Hits of a Crossref `/works` response.
pub fn parse_crossref(text: &str) -> Result<Vec<Hit>, String> {
    let v = parse_json(text)?;
    let items = v.pointer("/message/items").and_then(J::as_array).cloned().unwrap_or_default();
    Ok(items
        .iter()
        .map(|it| {
            let authors = it
                .get("author")
                .and_then(J::as_array)
                .map(|a| {
                    a.iter()
                        .map(|p| {
                            let g = js_str(p.get("given"));
                            let f = js_str(p.get("family"));
                            match (g, f) {
                                (Some(g), Some(f)) => format!("{g} {f}"),
                                (g, f) => f.or_else(|| js_str(p.get("name"))).or(g).unwrap_or_default(),
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            let year = ["published-print", "published-online", "issued"]
                .iter()
                .find_map(|k| js_int(it.get(*k).and_then(|d| d.pointer("/date-parts/0/0"))));
            let doi = js_str(it.get("DOI"));
            hit(
                "crossref",
                js_str(first(it.get("title"))),
                authors,
                js_str(first(it.get("container-title"))),
                year,
                js_str(it.get("abstract")).map(|a| crate::refs::crossref::strip_tags(&a)),
                doi.clone(),
                None,
                doi.map(|d| format!("https://doi.org/{d}")).or_else(|| js_str(it.get("URL"))),
                None,
                js_int(it.get("is-referenced-by-count")),
            )
        })
        .collect())
}

/// Hits of an OpenAlex `/works` response.
pub fn parse_openalex(text: &str) -> Result<Vec<Hit>, String> {
    let v = parse_json(text)?;
    let results = v.get("results").and_then(J::as_array).cloned().unwrap_or_default();
    Ok(results
        .iter()
        .map(|r| {
            let pl = r.get("primary_location").filter(|x| x.is_object());
            let landing = pl.and_then(|p| js_str(p.get("landing_page_url")));
            let doi = js_str(r.get("doi")).map(|d| {
                let l = d.to_ascii_lowercase();
                ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/"]
                    .iter()
                    .find(|p| l.starts_with(*p))
                    .map(|p| d[p.len()..].to_string())
                    .unwrap_or(d)
            });
            let mut arxiv = landing.as_deref().and_then(arxiv_from_url);
            if arxiv.is_none()
                && let Some(ls) = r.get("locations").and_then(J::as_array)
            {
                arxiv = ls.iter().find_map(|l| js_str(l.get("landing_page_url")).as_deref().and_then(arxiv_from_url));
            }
            let is_oa = r.pointer("/open_access/is_oa").and_then(J::as_bool).unwrap_or(false);
            let abstract_ = r.get("abstract_inverted_index").and_then(J::as_object).map(|idx| {
                let mut words: Vec<(u64, &str)> = Vec::new();
                for (w, ps) in idx {
                    for p in ps.as_array().into_iter().flatten() {
                        if let Some(p) = p.as_u64() {
                            words.push((p, w.as_str()));
                        }
                    }
                }
                words.sort_by_key(|(p, _)| *p);
                words.dedup_by_key(|(p, _)| *p);
                words.iter().map(|(_, w)| *w).collect::<Vec<_>>().join(" ")
            });
            hit(
                "openalex",
                js_str(r.get("display_name")).or_else(|| js_str(r.get("title"))),
                r.get("authorships")
                    .and_then(J::as_array)
                    .map(|a| a.iter().map(|x| js_str(x.pointer("/author/display_name")).unwrap_or_default()).collect())
                    .unwrap_or_default(),
                pl.and_then(|p| js_str(p.pointer("/source/display_name"))),
                js_int(r.get("publication_year")),
                abstract_,
                doi.clone(),
                arxiv,
                landing.or_else(|| doi.map(|d| format!("https://doi.org/{d}"))),
                if is_oa { js_str(r.pointer("/best_oa_location/pdf_url")) } else { None },
                js_int(r.get("cited_by_count")),
            )
        })
        .collect())
}

/// Hits of a Semantic Scholar `/graph/v1/paper/search` response.
pub fn parse_s2(text: &str) -> Result<Vec<Hit>, String> {
    let v = parse_json(text)?;
    let data = v.get("data").and_then(J::as_array).cloned().unwrap_or_default();
    Ok(data
        .iter()
        .map(|p| {
            hit(
                "semanticscholar",
                js_str(p.get("title")),
                p.get("authors")
                    .and_then(J::as_array)
                    .map(|a| a.iter().map(|x| js_str(x.get("name")).unwrap_or_default()).collect())
                    .unwrap_or_default(),
                js_str(p.get("venue")),
                js_int(p.get("year")),
                js_str(p.get("abstract")),
                js_str(p.pointer("/externalIds/DOI")),
                js_str(p.pointer("/externalIds/ArXiv")),
                js_str(p.get("url")),
                js_str(p.pointer("/openAccessPdf/url")),
                js_int(p.get("citationCount")),
            )
        })
        .collect())
}

/// Hits of a DBLP `/search/publ/api?format=json` response.
pub fn parse_dblp(text: &str) -> Result<Vec<Hit>, String> {
    let v = parse_json(text)?;
    let hits = match v.pointer("/result/hits/hit") {
        Some(J::Array(a)) => a.clone(),
        Some(o @ J::Object(_)) => vec![o.clone()],
        _ => vec![],
    };
    Ok(hits
        .iter()
        .map(|h| {
            let info = h.get("info").cloned().unwrap_or(J::Null);
            let authors = match info.pointer("/authors/author") {
                Some(J::Array(a)) => a.clone(),
                Some(o) => vec![o.clone()],
                None => vec![],
            };
            let ee = js_str(first(info.get("ee")));
            let title = squash(&js_str(info.get("title")).unwrap_or_default());
            let title = title.strip_suffix('.').map(str::to_string).unwrap_or(title);
            hit(
                "dblp",
                Some(title),
                authors
                    .iter()
                    .map(|a| match a {
                        J::String(s) => s.clone(),
                        o => js_str(o.get("text")).unwrap_or_default(),
                    })
                    .collect(),
                js_str(first(info.get("venue"))),
                js_int(info.get("year")),
                None,
                js_str(info.get("doi")),
                ee.as_deref().and_then(arxiv_from_url),
                ee.clone().or_else(|| js_str(info.get("url"))),
                None,
                None,
            )
        })
        .collect())
}

/// Parse one source's response.
pub fn parse(source: &str, text: &str) -> Result<Vec<Hit>, String> {
    match source {
        "arxiv" => parse_arxiv(text),
        "crossref" => parse_crossref(text),
        "openalex" => parse_openalex(text),
        "semanticscholar" => parse_s2(text),
        "dblp" => parse_dblp(text),
        other => Err(format!("unknown source {other:?}")),
    }
}

// ---------------------------------------------------------- merge and rank

fn keys_of(h: &Hit) -> Vec<String> {
    let mut k = Vec::new();
    if let Some(d) = &h.doi {
        k.push(format!("doi:{}", d.to_lowercase()));
    }
    if let Some(a) = &h.arxiv {
        k.push(format!("arxiv:{}", unversioned(a)));
    }
    let t = norm(&h.title);
    if t.chars().count() >= 3 {
        k.push(format!("title:{t}"));
    }
    k
}

/// `doi:..`, else `arXiv:..`, else the URL.
pub fn input_of(h: &Hit) -> String {
    match (&h.doi, &h.arxiv, &h.url) {
        (Some(d), _, _) => format!("doi:{d}"),
        (None, Some(a), _) => format!("arXiv:{a}"),
        (None, None, Some(u)) => u.clone(),
        _ => String::new(),
    }
}

/// Merge hits (in processing order) that share a DOI, an arXiv ID or a
/// normalized title: first non-empty wins, the longest author list, the
/// largest citation count, the union of sources.
pub fn dedupe(hits: Vec<Hit>) -> Vec<Hit> {
    let mut groups: Vec<(BTreeSet<String>, Hit)> = Vec::new();
    for h in hits {
        let ks = keys_of(&h);
        match groups.iter_mut().find(|(g, _)| ks.iter().any(|k| g.contains(k))) {
            None => groups.push((ks.into_iter().collect(), h)),
            Some((g, m)) => {
                g.extend(ks);
                if m.title.is_empty() {
                    m.title = h.title.clone();
                }
                macro_rules! fill {
                    ($($f:ident),*) => { $( if m.$f.is_none() { m.$f = h.$f.clone(); } )* };
                }
                fill!(venue, year, abstract_, url, doi, arxiv, pdf);
                if h.authors.len() > m.authors.len() {
                    m.authors = h.authors.clone();
                }
                if let Some(c) = h.citations {
                    m.citations = Some(m.citations.map_or(c, |x| x.max(c)));
                }
                for s in h.sources {
                    if !m.sources.contains(&s) {
                        m.sources.push(s);
                    }
                }
            }
        }
    }
    groups
        .into_iter()
        .map(|(_, mut h)| {
            h.input = input_of(&h);
            h
        })
        .collect()
}

/// Score and sort (score desc, year desc with none last, title asc);
/// scores rounded to 3 decimals.
pub fn rank(hits: Vec<Hit>, query: &str, current_year: i32) -> Vec<Hit> {
    let qn = norm(query);
    let qt: BTreeSet<&str> = qn.split(' ').filter(|t| !t.is_empty()).collect();
    let mut scored: Vec<Hit> = hits
        .into_iter()
        .map(|mut h| {
            let tn = norm(&h.title);
            let tt: BTreeSet<&str> = tn.split(' ').filter(|t| !t.is_empty()).collect();
            let common = qt.iter().filter(|t| tt.contains(*t)).count();
            let mut s = if tn == qn {
                100.0
            } else if !qn.is_empty() && tn.contains(&qn) {
                40.0
            } else {
                0.0
            };
            s += 30.0 * common as f64 / qt.len().max(1) as f64;
            s += 10.0 * (1.0 + h.citations.unwrap_or(0).max(0) as f64).log10();
            if let Some(y) = h.year.filter(|y| *y != 0) {
                s += (5.0 - (current_year - y) as f64 / 4.0).clamp(0.0, 5.0);
            }
            s += 2.0 * (h.sources.len() as f64 - 1.0);
            if h.pdf.is_some() {
                s += 1.0;
            }
            h.score = s;
            h
        })
        .collect();
    scored.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| match (a.year, b.year) {
                (Some(x), Some(y)) => y.cmp(&x),
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, None) => std::cmp::Ordering::Equal,
            })
            .then_with(|| a.title.cmp(&b.title))
    });
    for h in &mut scored {
        h.score = (h.score * 1000.0).round() / 1000.0;
    }
    scored
}

/// Merge per-source results (any order) and rank them.
pub fn merge(per_source: Vec<(String, Vec<Hit>)>, query: &str, limit: usize, year: i32) -> Vec<Hit> {
    let mut all = Vec::new();
    for src in MERGE_ORDER {
        for (s, hits) in &per_source {
            if s == src {
                all.extend(hits.iter().cloned());
            }
        }
    }
    let mut out = rank(dedupe(all), query, year);
    out.truncate(limit);
    out
}

/// Query the sources in parallel (one request each), merge and rank.
pub fn search(client: &HttpClient, query: &str, opts: &SearchOpts) -> SearchResult {
    let query_t = query.trim().to_string();
    let wanted: Vec<&str> = SOURCES.iter().copied().filter(|s| opts.sources.iter().any(|x| x == s)).collect();
    let outcomes: Vec<(String, Result<Vec<Hit>, String>, u64)> = if query_t.is_empty() {
        vec![]
    } else {
        std::thread::scope(|sc| {
            let handles: Vec<_> = wanted
                .iter()
                .map(|src| {
                    let src = src.to_string();
                    let url = build_url(&src, &query_t, opts.limit, opts.contact.as_deref(), &opts.endpoints);
                    sc.spawn(move || {
                        let t = Instant::now();
                        let accept = if src == "arxiv" { "application/atom+xml" } else { "application/json" };
                        let r = client.get_robots(&url, &[("Accept", accept)], false).map_err(|e| e.0).and_then(|f| {
                            if f.ok() { parse(&src, &f.text()) } else { Err(format!("HTTP {}", f.status)) }
                        });
                        (src, r, t.elapsed().as_millis() as u64)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().expect("search thread")).collect()
        })
    };
    let mut statuses = Vec::new();
    let mut per_source = Vec::new();
    for (src, r, ms) in outcomes {
        match r {
            Ok(hits) => {
                statuses.push(SourceStatus {
                    name: src.clone(),
                    status: "ok".into(),
                    count: hits.len(),
                    error: None,
                    ms,
                });
                per_source.push((src, hits));
            }
            Err(e) => statuses.push(SourceStatus { name: src, status: "error".into(), count: 0, error: Some(e), ms }),
        }
    }
    SearchResult { hits: merge(per_source, &query_t, opts.limit, opts.year), query: query_t, sources: statuses }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_and_ids() {
        assert_eq!(norm("  Linear  Logic. "), "linear logic");
        assert_eq!(norm("Luís Caires—Session-types!"), "luis caires session types");
        assert_eq!(norm("Ǆ"), "dz");
        assert_eq!(unversioned("arXiv:2301.00001v2"), "2301.00001");
        assert_eq!(unversioned("math/0101001"), "math/0101001");
        assert_eq!(arxiv_from_url("https://arxiv.org/pdf/2405.12345v1.pdf").as_deref(), Some("2405.12345"));
        assert_eq!(arxiv_from_url("https://example.org/x"), None);
        assert_eq!(enc("a b&c/é"), "a%20b%26c%2F%C3%A9");
    }

    #[test]
    fn urls() {
        let ep = SearchEndpoints::all_at("http://m");
        assert_eq!(
            build_url("arxiv", "linear logic", 5, None, &ep),
            "http://m/arxiv/api/query?search_query=all:linear+AND+all:logic&start=0&max_results=5"
        );
        assert_eq!(
            build_url("crossref", "a b", 3, None, &ep),
            "http://m/crossref/works?query.bibliographic=a%20b&rows=3"
        );
        assert_eq!(
            build_url("crossref", "a", 3, Some("me@x.org"), &ep),
            "http://m/crossref/works?query.bibliographic=a&rows=3&mailto=me%40x.org"
        );
        assert_eq!(
            build_url("openalex", "a", 3, Some("me@x.org"), &ep),
            "http://m/openalex/works?search=a&per-page=3&mailto=me%40x.org"
        );
        assert!(!build_url("semanticscholar", "a", 3, Some("me@x.org"), &ep).contains("mailto"));
        assert!(!build_url("dblp", "a", 3, Some("me@x.org"), &ep).contains("mailto"));
        assert_eq!(build_url("dblp", "a", 3, None, &ep), "http://m/dblp/search/publ/api?q=a&format=json&h=3");
    }

    fn hit_t(title: &str, doi: Option<&str>, arxiv: Option<&str>, src: &str) -> Hit {
        Hit {
            title: title.into(),
            doi: doi.map(Into::into),
            arxiv: arxiv.map(Into::into),
            sources: vec![src.into()],
            ..Default::default()
        }
    }

    #[test]
    fn dedupe_by_each_key_and_transitively() {
        let hits = vec![
            hit_t("A study", Some("10.1/X"), None, "crossref"),
            hit_t("A study (preprint)", Some("10.1/x"), Some("2301.1"), "openalex"),
            hit_t("Different title", None, Some("2301.1v3"), "arxiv"),
            hit_t("Another one", None, None, "dblp"),
            hit_t("another   ONE!", None, None, "semanticscholar"),
            hit_t("ab", None, None, "dblp"),
            hit_t("ab", None, None, "arxiv"),
        ];
        let out = dedupe(hits);
        assert_eq!(out.len(), 4, "{out:#?}");
        assert_eq!(out[0].sources, vec!["crossref", "openalex", "arxiv"]);
        assert_eq!(out[0].title, "A study");
        assert_eq!(out[0].arxiv.as_deref(), Some("2301.1"));
        assert_eq!(out[0].input, "doi:10.1/X");
        assert_eq!(out[1].sources, vec!["dblp", "semanticscholar"]);
        assert_eq!(out[2].title, "ab");
        assert_eq!(out[3].title, "ab", "titles shorter than 3 characters never merge");
    }

    #[test]
    fn merge_fills_and_maxes() {
        let mut a = hit_t("T", Some("10.1/a"), None, "crossref");
        a.citations = Some(3);
        a.authors = vec!["X".into()];
        let mut b = hit_t("T", Some("10.1/a"), None, "semanticscholar");
        b.citations = Some(9);
        b.authors = vec!["X".into(), "Y".into()];
        b.pdf = Some("https://p/x.pdf".into());
        b.venue = Some("V".into());
        let out = dedupe(vec![a, b]);
        assert_eq!(out[0].citations, Some(9));
        assert_eq!(out[0].authors.len(), 2);
        assert_eq!(out[0].pdf.as_deref(), Some("https://p/x.pdf"));
        assert_eq!(out[0].venue.as_deref(), Some("V"));
    }

    #[test]
    fn ranking_signals() {
        let mut exact = hit_t("Linear logic", None, None, "crossref");
        exact.year = Some(1987);
        let mut cited = hit_t("On linear logic and more", None, None, "crossref");
        cited.citations = Some(999);
        let mut recent = hit_t("On linear logic and more", None, None, "crossref");
        recent.year = Some(2026);
        let unrelated = hit_t("Something else", None, None, "crossref");
        let out = rank(vec![unrelated, recent, cited, exact], "linear logic", 2026);
        let titles: Vec<_> = out.iter().map(|h| (h.title.as_str(), h.score)).collect();
        assert_eq!(out[0].title, "Linear logic", "{titles:?}");
        assert_eq!(out[1].citations, Some(999), "{titles:?}");
        assert_eq!(out[2].year, Some(2026));
        assert_eq!(out[3].score, 0.0);
        // Ties: year desc (none last), then title.
        let t = rank(vec![hit_t("b", None, None, "x"), hit_t("a", None, None, "x")], "zzz", 2026);
        assert_eq!(t[0].title, "a");
    }
}
