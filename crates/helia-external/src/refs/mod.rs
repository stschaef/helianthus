//! Reference import: `helia ref add <arXiv|DOI|URL>...` and `helia ref import
//! FILE.bib` write entries of the base kind `reference`, fetching the PDF
//! when it is openly available.
//!
//! Resolvers, in order:
//!
//! 1. arXiv identifiers and `arxiv.org` URLs: the arXiv API (Atom); the PDF
//!    is always fetched from arXiv.
//! 2. DOIs (`doi:`, bare `10.x/y`, `doi.org` URLs) and URLs with a DOI in
//!    their path (ACM DL, Springer, Wiley, ...): Crossref, falling back to
//!    DOI content negotiation for BibTeX.
//! 3. Other URLs (IEEE Xplore, repositories, journal pages): the landing
//!    page's Highwire `citation_*` meta tags (and its DOI, then Crossref).
//! 4. `dblp:KEY`: the DBLP BibTeX record.
//!
//! PDFs: arXiv; a landing page's `citation_pdf_url` when it answers with a
//! PDF without authentication; Unpaywall only when `[references]
//! unpaywall-email` is configured; the open-access copies OpenAlex and
//! Semantic Scholar list, kept only when the PDF's first pages carry the
//! title (aggregators link wrong copies; checked with `pdftotext`, so
//! without it they are skipped). Nothing else: no cookies, no scraping, no
//! access-control workarounds. A response that is not a PDF (a login page)
//! means "no PDF".
//!
//! A new entry is finished as far as the sources allow: a missing abstract
//! from OpenAlex or Semantic Scholar (titles must agree), its authors linked
//! to person entries and its venue to a venue entry ([`link::Linker`], set
//! by the caller), new people and venues planned for what nothing matches.

pub mod arxiv;
pub mod bib;
pub mod bibliography;
pub mod crossref;
pub mod key;
pub mod landing;
pub mod link;

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;
use helia_core::{Config, Date};
use serde::{Deserialize, Serialize};

use crate::http::{HttpClient, HttpOpts};

/// The largest PDF the importer takes, and how long fetching one may take.
pub const PDF_MAX_BYTES: u64 = 100 << 20;
pub const PDF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);
/// The largest API answer or landing page it reads, and how long one may take.
pub const PAGE_MAX_BYTES: u64 = 8 << 20;
pub const PAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Bibliographic data of one work, before it becomes an entry.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RefRecord {
    pub entry_type: String,
    pub title: String,
    pub authors: Vec<String>,
    /// Each author's ORCID (bare `0000-0000-0000-0000`), when the source
    /// gives one; parallel to `authors` (shorter when absent).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub orcids: Vec<Option<String>>,
    pub editors: Vec<String>,
    pub year: Option<i32>,
    pub month: Option<u8>,
    pub container: Option<String>,
    pub publisher: Option<String>,
    pub volume: Option<String>,
    /// Issue (`"POPL"` for a PACMPL paper).
    pub number: Option<String>,
    pub pages: Option<String>,
    /// The conference, as Crossref's `event` gives it: acronym, then name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub event: Vec<String>,
    /// The venue entry's ID, once linked.
    pub venue: Option<String>,
    /// A venue another source names: `(id, short name)` (pldb's), tried
    /// first when linking.
    #[serde(skip)]
    pub venue_hint: Option<(String, String)>,
    /// The work's dblp key (`journals/pacmpl/WillseyNWFTP21`), when known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dblp_key: Option<String>,
    /// Awards (`Distinguished Paper`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub awards: Vec<String>,
    /// The work's pldb page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pldb: Option<String>,
    /// A legitimately open copy's URL (linked, not downloaded unless the PDF
    /// rules allow it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_url: Option<String>,
    pub doi: Option<String>,
    pub url: Option<String>,
    pub eprint: Option<String>,
    #[serde(rename = "abstract")]
    pub abstract_: Option<String>,
    /// The verbatim BibTeX item, when the source provided one.
    pub bibtex: Option<String>,
    /// PDF URLs to try (e.g. `citation_pdf_url`).
    pub pdf_candidates: Vec<String>,
    /// Extra BibTeX fields (`primaryclass`).
    pub extra: Vec<(String, String)>,
    /// Which resolver produced the record.
    pub source: String,
}

/// Service endpoints (overridable for tests and mirrors; `HELIA_HTTP_REWRITE`
/// works too).
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub arxiv_api: String,
    pub arxiv_pdf: String,
    pub crossref: String,
    pub doi: String,
    pub unpaywall: String,
    pub dblp: String,
    /// Reference-list sources for `helia ref bibliography`: Semantic
    /// Scholar's Graph API, OpenAlex, OpenCitations.
    pub semanticscholar: String,
    pub openalex: String,
    pub opencitations: String,
    /// pldb (`https://pldb.kirancodes.me/api`).
    pub pldb: String,
}

impl Default for Endpoints {
    /// Defaults, overridden by `HELIA_ARXIV_API`, `HELIA_ARXIV_PDF`,
    /// `HELIA_CROSSREF_API`, `HELIA_DOI_RESOLVER`, `HELIA_UNPAYWALL_API`,
    /// `HELIA_DBLP`.
    fn default() -> Self {
        let env = |k: &str, d: &str| {
            helia_core::naming::env_var(k).filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
        };
        Endpoints {
            arxiv_api: env("HELIA_ARXIV_API", "https://export.arxiv.org/api/query"),
            arxiv_pdf: env("HELIA_ARXIV_PDF", "https://arxiv.org/pdf"),
            crossref: env("HELIA_CROSSREF_API", "https://api.crossref.org"),
            doi: env("HELIA_DOI_RESOLVER", "https://doi.org"),
            unpaywall: env("HELIA_UNPAYWALL_API", "https://api.unpaywall.org/v2"),
            dblp: env("HELIA_DBLP", "https://dblp.org"),
            semanticscholar: env("HELIA_S2_API", "https://api.semanticscholar.org/graph/v1"),
            openalex: env("HELIA_OPENALEX_API", "https://api.openalex.org"),
            opencitations: env("HELIA_OPENCITATIONS_API", "https://api.opencitations.net"),
            pldb: env("HELIA_PLDB_API", "https://pldb.kirancodes.me/api"),
        }
    }
}

impl Endpoints {
    /// Every endpoint under one base URL (tests: a mock server).
    pub fn all_at(base: &str) -> Self {
        let b = base.trim_end_matches('/');
        Endpoints {
            arxiv_api: format!("{b}/arxiv/api/query"),
            arxiv_pdf: format!("{b}/arxiv/pdf"),
            crossref: format!("{b}/crossref"),
            doi: format!("{b}/doi"),
            unpaywall: format!("{b}/unpaywall/v2"),
            dblp: format!("{b}/dblp"),
            semanticscholar: format!("{b}/s2"),
            openalex: format!("{b}/openalex"),
            opencitations: format!("{b}/opencitations"),
            pldb: format!("{b}/pldb"),
        }
    }
}

/// What the project already has (for collision and duplicate checks).
#[derive(Clone, Debug, Default)]
pub struct Existing {
    /// Every entry ID and bibliography key.
    pub ids: BTreeSet<String>,
    /// Lowercased DOI -> entry ID.
    pub dois: BTreeMap<String, String>,
    /// arXiv ID (unversioned) -> entry ID.
    pub eprints: BTreeMap<String, String>,
}

/// Options of `ref add` / `ref import`.
#[derive(Clone, Debug, Default)]
pub struct AddOpts {
    /// Explicit key (ID) for a single `ref add`.
    pub key: Option<String>,
    /// Skip PDF download even when configured.
    pub no_pdf: bool,
    /// Write even when an entry with the same DOI/arXiv ID exists.
    pub force: bool,
    /// `ref import`: rename items whose key is taken instead of failing.
    pub rename: bool,
}

/// Outcome for one input.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Added {
    pub input: String,
    /// `created`, `exists` or `failed`.
    pub status: String,
    pub id: Option<String>,
    pub path: Option<String>,
    pub source: Option<String>,
    /// Asset name of the fetched PDF (`pdfs/<key>.pdf`).
    pub pdf: Option<String>,
    pub pdf_note: Option<String>,
    pub message: Option<String>,
    pub code: Option<String>,
    /// Each author and the person entry it was linked to (`created`: a new
    /// one); empty when linking is off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub authors: Vec<link::AuthorLink>,
    /// The venue entry's ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub venue: Option<String>,
    /// The venue entry is new.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub venue_created: bool,
    /// Where the abstract came from (`crossref`, `arxiv`, `openalex`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abstract_source: Option<String>,
    /// The pldb page, when pldb knows the work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pldb: Option<String>,
    /// Where pldb disagrees with the primary source (title, year, authors,
    /// venue): a sanity check.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mismatches: Vec<String>,
    /// The bibliography: `N works`, or why there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bibliography: Option<String>,
    /// What is left for a person to do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub todo: Vec<String>,
}

impl Added {
    fn failed(input: &str, code: &str, msg: String) -> Self {
        Added {
            input: input.into(),
            status: "failed".into(),
            message: Some(msg),
            code: Some(code.into()),
            ..Default::default()
        }
    }
}

/// What [`Importer::fetch`] found for one input, before anything is written:
/// a record ready to write, or the input's report (it exists, or failed).
pub struct Fetched {
    input: String,
    got: Result<Box<Prepared>, Added>,
}

impl Fetched {
    /// The input.
    pub fn input(&self) -> &str {
        &self.input
    }

    /// The bibliography fetched for the record (`[references]
    /// fetch-bibliography`), taken out: written beside the entry once it is.
    pub fn take_bibliography(&mut self) -> Option<Result<bibliography::Fetched, String>> {
        self.got.as_mut().ok().and_then(|p| p.bibliography.take())
    }
}

/// A resolved record filled in, its PDF fetched when one was asked for.
struct Prepared {
    rec: RefRecord,
    /// The record as its source gave it, for its BibTeX item (when it came
    /// without one).
    plain: Option<RefRecord>,
    /// What filling it in reported (pldb, the abstract's source).
    report: Added,
    todo: Vec<String>,
    /// The PDF's bytes, if found, and what was tried.
    pdf: Option<(Option<Vec<u8>>, String)>,
    bibliography: Option<Result<bibliography::Fetched, String>>,
}

/// The importer.
pub struct Importer<'a> {
    cfg: &'a Config,
    client: HttpClient,
    ep: Endpoints,
    existing: Existing,
    /// Links authors and venues to entries (set by the caller, which knows
    /// the project's people and venues).
    pub linker: Option<link::Linker>,
    /// The entry new references import the `reference` kind from (the
    /// project's own, when it declares one); `@base/reference` otherwise.
    pub kind_from: Option<String>,
}

impl<'a> Importer<'a> {
    pub fn new(cfg: &'a Config, existing: Existing) -> Self {
        // Documented APIs (arXiv, Crossref, DOI, Unpaywall) and the one page
        // the user named: not crawling, so robots.txt (which e.g.
        // export.arxiv.org uses to turn crawlers away from its API host) does
        // not apply; rate limits and the User-Agent do.
        //
        // Guarded: nothing on this machine or the local network is fetched,
        // whatever an answer or a redirect names; a PDF is at most 100 MiB
        // in 120 s, an API's answer or a landing page 8 MiB in 20 s.
        let opts = HttpOpts {
            respect_robots: false,
            guard: true,
            max_bytes: PDF_MAX_BYTES,
            timeout: PDF_TIMEOUT,
            ..HttpOpts::from_config(&cfg.external)
        };
        Self::with(cfg, HttpClient::new(opts), Endpoints::default(), existing)
    }

    pub fn with(cfg: &'a Config, client: HttpClient, ep: Endpoints, existing: Existing) -> Self {
        Importer { cfg, client, ep, existing, linker: None, kind_from: None }
    }

    pub fn client(&self) -> &HttpClient {
        &self.client
    }

    fn refs_dir(&self) -> Utf8PathBuf {
        let root = self.cfg.entry_roots().into_iter().next().unwrap_or_else(|| self.cfg.root.join("entries"));
        root.join(&self.cfg.references.dir)
    }

    fn pdf_dir(&self) -> (Utf8PathBuf, Utf8PathBuf) {
        let root = self.cfg.asset_roots().into_iter().next().unwrap_or_else(|| self.cfg.root.join("assets"));
        (root.join(&self.cfg.references.pdf_dir), self.cfg.references.pdf_dir.clone())
    }

    /// `GET url` as an API's answer or a page: [`PAGE_MAX_BYTES`] in
    /// [`PAGE_TIMEOUT`].
    fn get_page(&self, url: &str, accept: &str) -> Result<crate::http::Fetched, crate::http::HttpError> {
        self.client.get_bounded(url, &[("Accept", accept)], PAGE_MAX_BYTES, PAGE_TIMEOUT)
    }

    fn get_text(&self, url: &str, accept: &str) -> Result<String, String> {
        let f = self.get_page(url, accept).map_err(|e| e.0)?;
        if !f.ok() {
            return Err(format!("HTTP {} from {url}", f.status));
        }
        Ok(f.text())
    }

    /// `get_text` for the scholarly APIs, which throttle: a refusal (429), a
    /// server error or a dropped connection is retried after 5, 15 and 45 s.
    fn get_api(&self, url: &str) -> Result<String, String> {
        let mut wait = std::time::Duration::from_secs(5);
        let mut last = String::new();
        for _ in 0..4 {
            match self.get_page(url, "application/json") {
                Ok(f) if f.ok() => return Ok(f.text()),
                Ok(f) if f.status == 429 || f.status >= 500 => last = format!("HTTP {} from {url}", f.status),
                Ok(f) => return Err(format!("HTTP {} from {url}", f.status)),
                Err(e) => last = e.0,
            }
            std::thread::sleep(wait);
            wait *= 3;
        }
        Err(last)
    }

    /// A paper's bibliography, by its DOI or arXiv ID, merged from every
    /// source that has one: the publisher's list at Crossref, OpenAlex,
    /// Semantic Scholar and OpenCitations (bibliography::merge). The report
    /// gives each source's count and the number of references the publisher
    /// reports, for checking.
    pub fn bibliography(
        &self,
        doi: Option<&str>,
        arxiv_id: Option<&str>,
        title: Option<&str>,
        year: Option<i64>,
    ) -> Result<bibliography::Fetched, String> {
        use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode as enc};
        let arxiv_id = arxiv_id.map(arxiv::unversioned);
        if doi.is_none() && arxiv_id.is_none() {
            return Err("no DOI or arXiv ID".into());
        }
        let mut lists = Vec::new();
        let mut counts = Vec::new();
        let mut failed = Vec::new();
        let mut expected = None;
        let mut read = |source: &str, got: Result<Vec<bibliography::BibItem>, String>| match got {
            Ok(items) => {
                counts.push((source.to_string(), items.len()));
                lists.push(items);
            }
            Err(e) => failed.push((source.to_string(), e)),
        };
        // Crossref: the publisher's own list
        if let Some(d) = doi {
            let got = self.get_api(&format!("{}/works/{}", self.ep.crossref, d)).map(|t| {
                let (items, n) = bibliography::parse_crossref(&t);
                expected = n.filter(|n| *n > 0);
                items
            });
            read("crossref", got);
        }
        // OpenAlex: referenced works, then their DOIs, titles and years, 50 at a time
        let oa_id = match (doi, arxiv_id) {
            (Some(d), _) => format!("doi:{d}"),
            (None, Some(a)) => format!("doi:10.48550/arxiv.{a}"),
            _ => unreachable!(),
        };
        let got =
            self.get_api(&format!("{}/works/{}?select=referenced_works", self.ep.openalex, oa_id)).and_then(|t| {
                let ids = bibliography::parse_openalex_refs(&t);
                let mut items = Vec::new();
                for chunk in ids.chunks(50) {
                    let url = format!(
                        "{}/works?filter=openalex:{}&select=id,doi,title,publication_year&per-page=50",
                        self.ep.openalex,
                        chunk.join("|")
                    );
                    items.extend(bibliography::parse_openalex_works(&self.get_api(&url)?));
                }
                Ok(items)
            });
        read("openalex", got);
        // Semantic Scholar
        let paper = match (doi, arxiv_id) {
            (Some(d), _) => format!("DOI:{d}"),
            (None, Some(a)) => format!("arXiv:{a}"),
            _ => unreachable!(),
        };
        let url = format!(
            "{}/paper/{}/references?fields=title,year,externalIds&limit=1000",
            self.ep.semanticscholar,
            enc(&paper, NON_ALPHANUMERIC)
        );
        read("semanticscholar", self.get_api(&url).and_then(|t| bibliography::parse_s2(&t)));
        // OpenCitations (DOIs only)
        if let Some(d) = doi {
            let url = format!("{}/index/v2/references/doi:{}", self.ep.opencitations, d);
            read("opencitations", self.get_api(&url).map(|t| bibliography::parse_opencitations(&t)));
        }
        // the paper itself is not among what it cites
        let mut own = helia_core::works::work_keys(doi, arxiv_id, None, None);
        if let Some(t) = title.and_then(helia_core::works::title_words) {
            own.push(format!("title:{t}"));
        }
        let merged = bibliography::merge_except(lists, &own);
        let read = counts.iter().filter(|(_, n)| *n > 0).count();
        let items = bibliography::vet(merged, year, read);
        Ok(bibliography::Fetched { items, counts, expected, failed })
    }

    /// Resolve an input to a record (no files written).
    pub fn resolve(&self, input: &str) -> Result<RefRecord, String> {
        let input = input.trim();
        if let Some(id) = arxiv::parse_id(input) {
            return self.arxiv(&id);
        }
        if let Some(k) = input.strip_prefix("dblp:") {
            let text =
                self.get_text(&format!("{}/rec/{}.bib", self.ep.dblp, k.trim()), "application/x-bibtex, text/plain")?;
            let mut r = bib::parse_bib(&text)?.into_iter().next().map(|(_, r)| r).ok_or("DBLP returned no item")?;
            r.source = "dblp".into();
            r.dblp_key = Some(k.trim().to_string());
            return Ok(r);
        }
        if let Some(doi) = crossref::parse_doi(input) {
            return self.doi(&doi);
        }
        if input.starts_with("http://") || input.starts_with("https://") {
            if let Some(doi) = crossref::doi_in_url(input) {
                return self.doi(&doi);
            }
            let f = self.get_page(input, "text/html, application/xhtml+xml").map_err(|e| e.0)?;
            if !f.ok() {
                return Err(format!("HTTP {} from {input}", f.status));
            }
            if f.is_pdf() {
                return Err(format!("{input} is a PDF; give its landing page, DOI or arXiv ID"));
            }
            let l = landing::parse(&f.text(), &f.final_url);
            if let Some(doi) = &l.doi
                && let Ok(mut r) = self.doi(doi)
            {
                if let Some(lr) = &l.record {
                    merge_missing(&mut r, lr);
                }
                if let Some(p) = &l.pdf_url {
                    r.pdf_candidates.insert(0, p.clone());
                }
                r.source = "landing+crossref".into();
                return Ok(r);
            }
            let mut r = l.record.ok_or_else(|| format!("{input}: no DOI and no citation_* metadata on the page"))?;
            if let Some(p) = l.pdf_url {
                r.pdf_candidates.push(p);
            }
            r.source = "landing".into();
            if let Some(e) = r.eprint.clone().and_then(|e| arxiv::parse_id(&e)) {
                r.eprint = Some(arxiv::unversioned(&e).to_string());
            }
            return Ok(r);
        }
        Err(format!("`{input}` is not an arXiv ID, a DOI, a DBLP key or a URL"))
    }

    fn arxiv(&self, id: &str) -> Result<RefRecord, String> {
        let url = format!("{}?id_list={}", self.ep.arxiv_api, id);
        let xml = self.get_text(&url, "application/atom+xml")?;
        let mut r = arxiv::parse_atom(&xml, id)?;
        r.pdf_candidates.clear();
        r.source = "arxiv".into();
        Ok(r)
    }

    fn doi(&self, doi: &str) -> Result<RefRecord, String> {
        // arXiv DOIs resolve better through arXiv.
        if let Some(rest) = doi.to_ascii_lowercase().strip_prefix("10.48550/arxiv.")
            && let Some(id) = arxiv::parse_id(rest)
        {
            return self.arxiv(&id);
        }
        let url = format!("{}/works/{}", self.ep.crossref, doi);
        match self.get_text(&url, "application/json").and_then(|j| crossref::parse_work(&j)) {
            Ok(mut r) => {
                r.source = "crossref".into();
                Ok(r)
            }
            Err(e1) => {
                let text = self
                    .get_text(&format!("{}/{}", self.ep.doi, doi), "application/x-bibtex")
                    .map_err(|e2| format!("Crossref: {e1}; DOI content negotiation: {e2}"))?;
                let mut r = bib::parse_bib(&text)
                    .map_err(|e| format!("Crossref: {e1}; DOI BibTeX: {e}"))?
                    .into_iter()
                    .next()
                    .map(|(_, r)| r)
                    .ok_or_else(|| format!("Crossref: {e1}; DOI BibTeX: no item"))?;
                r.doi.get_or_insert_with(|| doi.to_string());
                r.source = "doi".into();
                Ok(r)
            }
        }
    }

    fn duplicate_of(&self, r: &RefRecord) -> Option<String> {
        r.doi
            .as_ref()
            .and_then(|d| self.existing.dois.get(&d.to_ascii_lowercase()))
            .or_else(|| r.eprint.as_ref().and_then(|e| self.existing.eprints.get(arxiv::unversioned(e))))
            .cloned()
    }

    /// `key`, when it names a reference entry an earlier `ref import` wrote
    /// from a BibTeX item with that key (its file embeds `@type{key,`): a
    /// re-import of an item without DOI or arXiv ID is then a duplicate.
    fn imported_bib_key(&self, key: &str) -> Option<String> {
        let dir = self.refs_dir();
        let src = std::fs::read_to_string(dir.join(key).join(format!("{key}.hel")))
            .or_else(|_| std::fs::read_to_string(dir.join(format!("{key}.hel"))))
            .or_else(|_| std::fs::read_to_string(self.refs_dir().join(format!("{key}.fx"))))
            .ok()?;
        src.contains(&format!("{{{key},")).then(|| key.to_string())
    }

    fn taken(&self) -> BTreeSet<String> {
        let mut t = self.existing.ids.clone();
        if let Ok(rd) = std::fs::read_dir(self.refs_dir()) {
            for e in rd.flatten() {
                if let Some(s) = e.file_name().to_str().and_then(helia_core::naming::entry_stem) {
                    t.insert(s.to_string());
                }
            }
        }
        t
    }

    /// `helia ref add INPUT`: [`Importer::fetch`], then [`Importer::commit`].
    pub fn add(&mut self, input: &str, opts: &AddOpts) -> Added {
        let fetched = self.fetch(input, opts);
        self.commit(fetched, opts)
    }

    /// The input's entry when it names an identifier the project has (an arXiv
    /// ID or a DOI): recognised before any request.
    fn known(&self, input: &str, opts: &AddOpts) -> Option<Added> {
        if opts.force {
            return None;
        }
        let id = if let Some(id) = arxiv::parse_id(input) {
            self.existing.eprints.get(arxiv::unversioned(&id)).cloned()
        } else if let Some(doi) = crossref::parse_doi(input).or_else(|| crossref::doi_in_url(input)) {
            self.existing.dois.get(&doi.to_ascii_lowercase()).cloned()
        } else {
            None
        }?;
        Some(Added {
            input: input.into(),
            status: "exists".into(),
            id: Some(id.clone()),
            message: Some(format!("already in the project as `{id}`")),
            ..Default::default()
        })
    }

    /// The work a record is, when the importer has it already.
    fn duplicate(&self, input: &str, rec: &RefRecord, opts: &AddOpts) -> Option<Added> {
        if opts.force {
            return None;
        }
        let id = self.duplicate_of(rec)?;
        Some(Added {
            input: input.into(),
            status: "exists".into(),
            id: Some(id.clone()),
            source: Some(rec.source.clone()),
            message: Some(format!("already in the project as `{id}`")),
            ..Default::default()
        })
    }

    /// The network's part of `helia ref add INPUT`, which writes nothing and
    /// needs nothing of the project but what the importer was made with:
    /// resolve the input, fill the record in (pldb, a missing abstract),
    /// fetch its PDF (unless `no_pdf`) and its bibliography (`[references]
    /// fetch-bibliography`). A caller holding the project's lock may let go
    /// of it meanwhile and [`Importer::commit`] the result once it holds it
    /// again.
    pub fn fetch(&self, input: &str, opts: &AddOpts) -> Fetched {
        if let Some(known) = self.known(input, opts) {
            return Fetched { input: input.into(), got: Err(known) };
        }
        let rec = match self.resolve(input) {
            Ok(r) => r,
            Err(e) => return Fetched { input: input.into(), got: Err(Added::failed(input, crate::codes::E_REF, e)) },
        };
        if let Some(dup) = self.duplicate(input, &rec, opts) {
            return Fetched { input: input.into(), got: Err(dup) };
        }
        let mut prepared = self.prepare(rec, opts);
        if self.cfg.references.fetch_bibliography {
            let r = &prepared.rec;
            let doi = r.doi.as_ref().map(|d| d.to_lowercase());
            prepared.bibliography =
                Some(self.bibliography(doi.as_deref(), r.eprint.as_deref(), Some(&r.title), r.year.map(i64::from)));
        }
        Fetched { input: input.into(), got: Ok(Box::new(prepared)) }
    }

    /// Fill a resolved record in and fetch its PDF: [`Importer::fetch`]'s
    /// requests after the input is resolved.
    fn prepare(&self, rec: RefRecord, opts: &AddOpts) -> Prepared {
        // The BibTeX item is made from the record as the source gave it, once
        // its ID is known.
        let plain = rec.bibtex.is_none().then(|| rec.clone());
        let mut rec = rec;
        let (report, todo) = self.fill_in(&mut rec);
        let pdf =
            (self.cfg.references.fetch_pdf && !opts.no_pdf && rec.source != "bibtex").then(|| self.fetch_pdf(&rec));
        Prepared { rec, plain, report, todo, pdf, bibliography: None }
    }

    /// Write what [`Importer::fetch`] found, checked again against the
    /// project as the importer has it now (made again, under the caller's
    /// lock): an input another request added meanwhile is `exists`, and the
    /// entry's key is chosen from the IDs taken now.
    pub fn commit(&mut self, fetched: Fetched, opts: &AddOpts) -> Added {
        let Fetched { input, got } = fetched;
        let prepared = match got {
            Ok(p) => p,
            Err(done) => return done,
        };
        if let Some(known) = self.known(&input, opts) {
            return known;
        }
        self.commit_prepared(&input, *prepared, opts.key.clone(), opts)
    }

    /// Write a resolved record: [`Importer::prepare`], then
    /// [`Importer::commit`]'s writing.
    pub fn add_record(&mut self, input: &str, rec: RefRecord, key: Option<String>, opts: &AddOpts) -> Added {
        if let Some(dup) = self.duplicate(input, &rec, opts) {
            return dup;
        }
        let prepared = self.prepare(rec, opts);
        self.commit_prepared(input, prepared, key, opts)
    }

    fn commit_prepared(&mut self, input: &str, prepared: Prepared, key: Option<String>, opts: &AddOpts) -> Added {
        let Prepared { mut rec, plain, report, mut todo, pdf, bibliography: _ } = prepared;
        if let Some(dup) = self.duplicate(input, &rec, opts) {
            return dup;
        }
        let taken = self.taken();
        let id = match key {
            Some(k) if taken.contains(&k) => {
                return Added::failed(
                    input,
                    helia_core::codes::E_ID_COLLISION,
                    format!("the key `{k}` is already an entry ID or bibliography key"),
                );
            }
            Some(k) => k,
            None => key::unique(&key::expand(&self.cfg.references.key_scheme, &rec), &taken),
        };
        if let Some(plain) = &plain {
            rec.bibtex = Some(bib::to_bibtex(&id, plain));
        }
        let finished = self.link(&id, &mut rec, report, &mut todo);
        match self.write(&id, &rec, input, pdf) {
            Ok((path, pdf, note)) => {
                self.existing.ids.insert(id.clone());
                if let Some(d) = &rec.doi {
                    self.existing.dois.insert(d.to_ascii_lowercase(), id.clone());
                }
                if let Some(e) = &rec.eprint {
                    self.existing.eprints.insert(arxiv::unversioned(e).to_string(), id.clone());
                }
                Added {
                    input: input.into(),
                    status: "created".into(),
                    id: Some(id),
                    path: Some(path.to_string()),
                    source: Some(rec.source.clone()),
                    pdf,
                    pdf_note: note,
                    todo,
                    ..finished
                }
            }
            Err(e) => Added::failed(input, crate::codes::E_REF, e),
        }
    }

    /// `helia ref import FILE.bib`.
    pub fn import_bib(&mut self, text: &str, opts: &AddOpts) -> Result<Vec<Added>, String> {
        let items = bib::parse_bib(text)?;
        let mut out = Vec::new();
        for (k, mut rec) in items {
            rec.source = "bibtex".into();
            let taken = self.taken();
            let key = if taken.contains(&k) {
                if !opts.force
                    && let Some(id) = self.duplicate_of(&rec).or_else(|| self.imported_bib_key(&k))
                {
                    out.push(Added {
                        input: k.clone(),
                        status: "exists".into(),
                        id: Some(id.clone()),
                        source: Some("bibtex".into()),
                        message: Some(format!("already in the project as `{id}`")),
                        ..Default::default()
                    });
                    continue;
                }
                if !opts.rename {
                    out.push(Added::failed(
                        &k,
                        helia_core::codes::E_ID_COLLISION,
                        format!("the key `{k}` is already an entry ID or bibliography key (use --rename)"),
                    ));
                    continue;
                }
                key::unique(&k, &taken)
            } else {
                k.clone()
            };
            let a = self.add_record(&k, rec, Some(key), opts);
            out.push(a);
        }
        Ok(out)
    }

    /// Fill in what the source left out, before the record is written: pldb's
    /// data (and where it disagrees), a missing abstract. Returns the report
    /// fields and what is left to do.
    fn fill_in(&self, rec: &mut RefRecord) -> (Added, Vec<String>) {
        let mut out = Added::default();
        let mut todo = Vec::new();
        if self.cfg.references.pldb_lookup
            && let Some(p) = self.pldb(rec)
        {
            out.mismatches = pldb_mismatches(rec, &p);
            apply_pldb(rec, &p);
            out.pldb.clone_from(&rec.pldb);
            if p.get("abstract").and_then(|a| a.as_str()).is_some_and(|a| !a.trim().is_empty()) {
                out.abstract_source = Some("pldb".into());
            }
        }
        match &rec.abstract_ {
            Some(a) if !a.trim().is_empty() => {
                if out.abstract_source.is_none() {
                    out.abstract_source = Some(rec.source.clone());
                }
            }
            _ if self.cfg.references.fetch_abstract && (rec.doi.is_some() || rec.eprint.is_some()) => {
                match self.find_abstract(rec) {
                    Some((a, src)) => {
                        rec.abstract_ = Some(a);
                        out.abstract_source = Some(src);
                    }
                    None => todo.push("no abstract found".into()),
                }
            }
            _ => todo.push("no abstract".into()),
        }
        (out, todo)
    }

    /// Link the record to the project, before it is written: the authors'
    /// person entries and the venue entry (`out`, `todo`: what
    /// [`Importer::fill_in`] reported).
    fn link(&mut self, id: &str, rec: &mut RefRecord, mut out: Added, todo: &mut Vec<String>) -> Added {
        if let Some(l) = self.linker.as_mut() {
            if l.link_people {
                let names = rec.authors.clone();
                for (i, name) in names.iter().enumerate() {
                    let orcid = rec.orcids.get(i).cloned().flatten();
                    if let Some(a) = l.author(name, orcid.as_deref(), id) {
                        rec.authors[i] = a.id.clone();
                        out.authors.push(a);
                    } else {
                        todo.push(format!("author `{name}` is not linked to a person"));
                    }
                }
            }
            if l.link_venues {
                match l.venue(rec, id) {
                    Ok((v, created)) => {
                        rec.venue = Some(v.clone());
                        out.venue = Some(v);
                        out.venue_created = created;
                    }
                    Err(why) => todo.push(format!("no venue: {why}")),
                }
            }
        }
        out
    }

    /// The work in pldb: by DOI, else dblp key, else a search for its exact
    /// title (and year, when both have one).
    fn pldb(&self, rec: &RefRecord) -> Option<serde_json::Value> {
        use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode as enc};
        let get = |url: String| -> Option<serde_json::Value> {
            let t = self.get_text(&url, "application/json").ok()?;
            serde_json::from_str::<serde_json::Value>(&t).ok().filter(|v| v.get("title").is_some())
        };
        if let Some(d) = &rec.doi
            && let Some(v) = get(format!("{}/doi/{}", self.ep.pldb, d))
        {
            return Some(v);
        }
        if let Some(k) = &rec.dblp_key
            && let Some(v) = get(format!("{}/paper/{}", self.ep.pldb, k))
        {
            return Some(v);
        }
        if rec.title.trim().is_empty() {
            return None;
        }
        let url = format!("{}/search?q={}&limit=5", self.ep.pldb, enc(&rec.title, NON_ALPHANUMERIC));
        let t = self.get_text(&url, "application/json").ok()?;
        let v: serde_json::Value = serde_json::from_str(&t).ok()?;
        let want = link::norm(&rec.title);
        v.get("results")?
            .as_array()?
            .iter()
            .find(|r| {
                r.get("title").and_then(|x| x.as_str()).is_some_and(|x| link::norm(x) == want)
                    && match (rec.year, r.get("year").and_then(|y| y.as_i64())) {
                        (Some(a), Some(b)) => a as i64 == b,
                        _ => true,
                    }
            })
            .cloned()
    }

    /// A missing abstract: OpenAlex (its inverted index), then Semantic
    /// Scholar; only when the source's title agrees with the record's.
    fn find_abstract(&self, rec: &RefRecord) -> Option<(String, String)> {
        let oa_id = match (&rec.doi, &rec.eprint) {
            (Some(d), _) => format!("doi:{d}"),
            (None, Some(a)) => format!("doi:10.48550/arxiv.{}", arxiv::unversioned(a)),
            _ => return None,
        };
        let url = format!("{}/works/{}?select=title,abstract_inverted_index", self.ep.openalex, oa_id);
        if let Ok(t) = self.get_text(&url, "application/json")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            && v.get("title").and_then(|x| x.as_str()).is_some_and(|x| link::titles_agree(x, &rec.title))
            && let Some(a) = v.get("abstract_inverted_index").and_then(inverted_abstract)
        {
            return Some((a, "openalex".into()));
        }
        let paper = match (&rec.doi, &rec.eprint) {
            (Some(d), _) => format!("DOI:{d}"),
            (None, Some(a)) => format!("arXiv:{}", arxiv::unversioned(a)),
            _ => return None,
        };
        let url = format!("{}/paper/{}?fields=title,abstract", self.ep.semanticscholar, paper);
        if let Ok(t) = self.get_text(&url, "application/json")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            && v.get("title").and_then(|x| x.as_str()).is_some_and(|x| link::titles_agree(x, &rec.title))
            && let Some(a) = v.get("abstract").and_then(|x| x.as_str()).map(str::trim).filter(|a| !a.is_empty())
        {
            return Some((a.to_string(), "semanticscholar".into()));
        }
        None
    }

    /// Open-access PDF locations OpenAlex and Semantic Scholar list for the
    /// record's DOI (only when their title agrees with the record's).
    fn aggregator_pdfs(&self, rec: &RefRecord) -> Vec<String> {
        let Some(doi) = &rec.doi else { return vec![] };
        let mut out = Vec::new();
        let url = format!("{}/works/doi:{}?select=title,best_oa_location,locations", self.ep.openalex, doi);
        if let Ok(t) = self.get_text(&url, "application/json")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            && v.get("title").and_then(|x| x.as_str()).is_some_and(|x| link::titles_agree(x, &rec.title))
        {
            let locs = std::iter::once(v.get("best_oa_location"))
                .chain(v.get("locations").and_then(|l| l.as_array()).into_iter().flatten().map(Some));
            for l in locs.flatten() {
                if l.get("is_oa").and_then(|x| x.as_bool()) == Some(true)
                    && let Some(u) = l.get("pdf_url").and_then(|x| x.as_str())
                {
                    out.push(u.to_string());
                }
            }
        }
        let url = format!("{}/paper/DOI:{}?fields=title,openAccessPdf", self.ep.semanticscholar, doi);
        if let Ok(t) = self.get_text(&url, "application/json")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
            && v.get("title").and_then(|x| x.as_str()).is_some_and(|x| link::titles_agree(x, &rec.title))
            && let Some(u) = v.get("openAccessPdf").and_then(|p| p.get("url")).and_then(|x| x.as_str())
            && !u.is_empty()
        {
            out.push(u.to_string());
        }
        out.dedup();
        out
    }

    /// The open-access PDF of a work already in the project (the daemon's
    /// `ref.fetch_pdf`): as for a new reference, plus, when it has no arXiv
    /// ID, the `citation_pdf_url` of its landing page (its DOI's, else its
    /// `url`; a `url` that is itself a PDF is tried as one). The bytes, and
    /// what was tried.
    pub fn find_pdf(&self, mut rec: RefRecord) -> (Option<Vec<u8>>, String) {
        if rec.eprint.is_none() {
            let page = rec.doi.as_ref().map(|d| format!("{}/{}", self.ep.doi, d)).or_else(|| rec.url.clone());
            if let Some(page) = page
                && let Ok(f) = self.client.get_bounded(&page, &[("Accept", "text/html")], PDF_MAX_BYTES, PDF_TIMEOUT)
                && f.ok()
            {
                if f.is_pdf() {
                    rec.pdf_candidates.push(page);
                } else if let Some(u) = landing::parse(&f.text(), &f.final_url).pdf_url {
                    rec.pdf_candidates.push(u);
                }
            }
        }
        self.fetch_pdf(&rec)
    }

    /// Try the PDF candidates; returns the bytes and where they came from.
    fn fetch_pdf(&self, rec: &RefRecord) -> (Option<Vec<u8>>, String) {
        let mut cands: Vec<String> = Vec::new();
        if let Some(e) = &rec.eprint {
            cands.push(format!("{}/{}", self.ep.arxiv_pdf, e));
        }
        cands.extend(rec.pdf_candidates.iter().cloned());
        if let (Some(email), Some(doi)) = (&self.cfg.references.unpaywall_email, &rec.doi)
            && !email.trim().is_empty()
        {
            let url = format!("{}/{}?email={}", self.ep.unpaywall, doi, email.trim());
            if let Ok(j) = self.get_text(&url, "application/json") {
                cands.extend(crossref::unpaywall_pdf(&j));
            }
        }
        let n = cands.len();
        // aggregators' copies (and pldb's open-access URL) are checked against the title
        let mut more = self.aggregator_pdfs(rec);
        more.extend(rec.pdf_url.clone());
        for c in more {
            if !cands.contains(&c) {
                cands.push(c);
            }
        }
        if cands.is_empty() {
            return (None, "no open-access PDF known".into());
        }
        let mut notes = Vec::new();
        for (i, c) in cands.into_iter().enumerate() {
            match self.client.get(&c, &[("Accept", "application/pdf")]) {
                Ok(f) if f.ok() && f.is_pdf() => {
                    if i >= n {
                        match pdf_has_title(&f.body, &rec.title) {
                            Some(true) => {}
                            Some(false) => {
                                notes.push(format!("{c} is another paper"));
                                continue;
                            }
                            None => {
                                notes.push(format!("{c}: not checked (no pdftotext), skipped"));
                                continue;
                            }
                        }
                    }
                    return (Some(f.body), format!("PDF from {c}"));
                }
                Ok(f) if f.ok() => notes.push(format!("{c} is not a PDF (access restricted?)")),
                Ok(f) => notes.push(format!("{c}: HTTP {}", f.status)),
                Err(e) => notes.push(e.0),
            }
        }
        (None, notes.join("; "))
    }

    /// Write the entry (and its PDF, `pdf`: what [`Importer::fetch_pdf`]
    /// found, when one was asked for).
    fn write(
        &self,
        id: &str,
        rec: &RefRecord,
        input: &str,
        pdf: Option<(Option<Vec<u8>>, String)>,
    ) -> Result<(Utf8PathBuf, Option<String>, Option<String>), String> {
        // each reference in its own directory, beside its bibliography:
        // refs/<id>/<id>.hel and refs/<id>/<id>.bib
        let flat = self.refs_dir().join(format!("{id}.hel"));
        if flat.exists() {
            return Err(format!("{flat} exists"));
        }
        let dir = self.refs_dir().join(id);
        std::fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
        let path = dir.join(format!("{id}.hel"));
        if path.exists() {
            return Err(format!("{path} exists"));
        }
        let (mut pdf_name, mut note) = (None, None);
        if let Some((bytes, n)) = pdf {
            note = Some(n);
            if let Some(b) = bytes {
                let (abs, rel) = self.pdf_dir();
                std::fs::create_dir_all(&abs).map_err(|e| format!("{abs}: {e}"))?;
                let file = abs.join(format!("{id}.pdf"));
                std::fs::write(&file, &b).map_err(|e| format!("{file}: {e}"))?;
                if let Ok(store) = helia_store::Store::open(self.cfg.store_dir()) {
                    let _ = store.put(&b);
                }
                pdf_name = Some(format!("{rel}/{id}.pdf"));
            }
        }
        let src = entry_source_from(id, rec, input, pdf_name.as_deref(), self.kind_from.as_deref());
        helia_store::atomic_write(&path, src.as_bytes()).map_err(|e| format!("{path}: {e}"))?;
        Ok((path, pdf_name, note))
    }
}

/// pldb's authors without dblp's homonym numbers (`Max Willsey 0001`).
fn pldb_authors(p: &serde_json::Value) -> Vec<String> {
    let num = regex_lite::Regex::new(r"\s+\d{4}$").unwrap();
    p.get("authors")
        .and_then(|a| a.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(|x| num.replace(x.trim(), "").to_string()).collect())
        .unwrap_or_default()
}

/// Where pldb disagrees with the record (before pldb's data is applied).
fn pldb_mismatches(rec: &RefRecord, p: &serde_json::Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = p.get("title").and_then(|x| x.as_str())
        && !link::titles_agree(t, &rec.title)
    {
        out.push(format!("title: `{}` vs pldb `{t}`", rec.title));
    }
    if let (Some(a), Some(b)) = (rec.year, p.get("year").and_then(|y| y.as_i64()))
        && a as i64 != b
    {
        out.push(format!("year: {a} vs pldb {b}"));
    }
    let theirs = pldb_authors(p);
    if !rec.authors.is_empty() && !theirs.is_empty() {
        let k = |v: &[String]| v.iter().map(|n| link::first_last(n)).collect::<Vec<_>>();
        if rec.authors.len() != theirs.len() {
            out.push(format!("authors: {} vs pldb {}", rec.authors.len(), theirs.len()));
        } else if k(&rec.authors) != k(&theirs) {
            let diff: Vec<String> = rec
                .authors
                .iter()
                .zip(&theirs)
                .filter(|(a, b)| link::first_last(a) != link::first_last(b))
                .map(|(a, b)| format!("{a} / {b}"))
                .collect();
            out.push(format!("author names: {}", diff.join(", ")));
        }
    }
    let series = regex_lite::Regex::new(link::SERIES).unwrap();
    if let (Some(c), Some(v)) = (&rec.container, p.get("venue_name").and_then(|x| x.as_str()))
        && !series.is_match(c.trim())
        && !rec.event.iter().any(|e| e.to_ascii_lowercase().contains(&v.to_ascii_lowercase()))
        && !c.to_ascii_lowercase().contains(&v.to_ascii_lowercase())
        && !c.to_ascii_lowercase().contains("proceedings of the acm on programming languages")
        && rec.number.as_deref().is_none_or(|n| !n.eq_ignore_ascii_case(v))
    {
        out.push(format!("venue: `{c}` vs pldb {v}"));
    }
    out
}

/// pldb's data preferred: authors (dblp's names; ORCIDs kept when they
/// line up), venue, abstract, awards, page and open-access URL.
fn apply_pldb(rec: &mut RefRecord, p: &serde_json::Value) {
    let s = |k: &str| p.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(str::to_string);
    let authors = pldb_authors(p);
    if !authors.is_empty() {
        if authors.len() != rec.authors.len() {
            rec.orcids.clear();
        }
        rec.authors = authors;
    }
    if let (Some(id), Some(name)) = (s("venue"), s("venue_name")) {
        rec.venue_hint = Some((id, name));
    }
    if let Some(a) = s("abstract") {
        rec.abstract_ = Some(a);
    }
    if let Some(a) = p.get("awards").and_then(|a| a.as_array()) {
        rec.awards = a.iter().filter_map(|x| x.as_str()).map(str::to_string).collect();
    }
    rec.pldb = s("page");
    rec.pdf_url = s("open_access_url");
    if rec.dblp_key.is_none() {
        rec.dblp_key = s("key");
    }
    if rec.year.is_none() {
        rec.year = p.get("year").and_then(|y| y.as_i64()).map(|y| y as i32);
    }
}

/// An abstract from OpenAlex's inverted index (word -> positions).
fn inverted_abstract(v: &serde_json::Value) -> Option<String> {
    let m = v.as_object()?;
    let mut words: Vec<(u64, &str)> = Vec::new();
    for (w, ps) in m {
        for p in ps.as_array()? {
            words.push((p.as_u64()?, w.as_str()));
        }
    }
    if words.is_empty() {
        return None;
    }
    words.sort();
    Some(words.into_iter().map(|(_, w)| w).collect::<Vec<_>>().join(" "))
}

/// Whether a PDF's first two pages carry `title` (the share of its longer
/// words found there, or its letters in a row): `None` without `pdftotext`.
pub fn pdf_has_title(pdf: &[u8], title: &str) -> Option<bool> {
    let dir = tempfile_dir()?;
    let path = dir.join(format!("helia-check-{}.pdf", std::process::id()));
    std::fs::write(&path, pdf).ok()?;
    let out = std::process::Command::new("pdftotext").args(["-l", "2"]).arg(&path).arg("-").output();
    let _ = std::fs::remove_file(&path);
    let out = out.ok().filter(|o| o.status.success())?;
    let text = link::norm(&String::from_utf8_lossy(&out.stdout));
    Some(text_has_title(&text, title))
}

/// `pdf_has_title` on extracted (normalised) text.
pub fn text_has_title(text: &str, title: &str) -> bool {
    const STOP: &[&str] = &[
        "a", "an", "the", "of", "and", "for", "in", "on", "with", "to", "by", "from", "via", "its", "is", "are", "as",
        "at", "or", "into",
    ];
    let t = link::norm(title);
    let letters: String = t.chars().filter(|c| *c != ' ').collect();
    if letters.len() >= 8 && text.replace(' ', "").contains(&letters) {
        return true;
    }
    let have: BTreeSet<&str> = text.split(' ').collect();
    let mut w: Vec<&str> = t.split(' ').filter(|x| x.len() > 2 && !STOP.contains(x)).collect();
    if w.is_empty() {
        w = t.split(' ').collect();
    }
    w.iter().filter(|x| have.contains(*x)).count() * 10 >= w.len() * 6
}

fn tempfile_dir() -> Option<std::path::PathBuf> {
    let d = std::env::temp_dir();
    d.is_dir().then_some(d)
}

/// Fill fields of `r` that are missing from `other`.
fn merge_missing(r: &mut RefRecord, other: &RefRecord) {
    let fill = |a: &mut Option<String>, b: &Option<String>| {
        if a.is_none() {
            a.clone_from(b);
        }
    };
    fill(&mut r.container, &other.container);
    fill(&mut r.publisher, &other.publisher);
    fill(&mut r.volume, &other.volume);
    fill(&mut r.pages, &other.pages);
    fill(&mut r.abstract_, &other.abstract_);
    fill(&mut r.eprint, &other.eprint);
    if r.authors.is_empty() {
        r.authors.clone_from(&other.authors);
    }
    if r.year.is_none() {
        r.year = other.year;
        r.month = other.month;
    }
}

/// The `.hel` source of a reference entry (the kind from `@base/reference`).
pub fn entry_source(id: &str, r: &RefRecord, input: &str, pdf: Option<&str>) -> String {
    entry_source_from(id, r, input, pdf, None)
}

/// [`entry_source`], importing the `reference` kind from `kind_from` (an
/// entry ID) when given.
pub fn entry_source_from(id: &str, r: &RefRecord, input: &str, pdf: Option<&str>, kind_from: Option<&str>) -> String {
    use helia_texmath::typst::{escape_markup, raw_block, str_lit, tex_text_to_markup};
    let mut f: Vec<String> = Vec::new();
    f.push(format!("title: [{}]", escape_markup(&r.title)));
    let et = if r.entry_type.is_empty() { "misc" } else { &r.entry_type };
    f.push(format!("entry-type: {}", str_lit(et)));
    if !r.authors.is_empty() {
        let a: Vec<String> = r.authors.iter().map(|x| str_lit(x)).collect();
        f.push(format!("author: ({}{})", a.join(", "), if a.len() == 1 { "," } else { "" }));
    }
    if !r.editors.is_empty() {
        let a: Vec<String> = r.editors.iter().map(|x| str_lit(x)).collect();
        f.push(format!("editor: ({}{})", a.join(", "), if a.len() == 1 { "," } else { "" }));
    }
    if let Some(y) = r.year {
        f.push(format!("year: {y}"));
    }
    if let Some(m) = r.month.filter(|m| (1..=12).contains(m)) {
        f.push(format!("month: {m}"));
    }
    for (k, v) in [
        ("container", &r.container),
        ("venue", &r.venue),
        ("publisher", &r.publisher),
        ("volume", &r.volume),
        ("number", &r.number),
        ("pages", &r.pages),
        ("doi", &r.doi),
        ("url", &r.url),
        ("eprint", &r.eprint),
        ("pldb", &r.pldb),
        ("pdf-url", &r.pdf_url),
    ] {
        if let Some(v) = v.as_deref().filter(|v| !v.trim().is_empty()) {
            f.push(format!("{k}: {}", str_lit(v)));
        }
    }
    if !r.awards.is_empty() {
        let a: Vec<String> = r.awards.iter().map(|x| str_lit(x)).collect();
        f.push(format!("awards: ({}{})", a.join(", "), if a.len() == 1 { "," } else { "" }));
    }
    if let Some(p) = pdf {
        f.push(format!("pdf: helia.asset({})", str_lit(p)));
    }
    if let Some(a) = r.abstract_.as_deref().filter(|a| !a.trim().is_empty()) {
        f.push(format!("abstract: [{}]", tex_text_to_markup(a)));
    }
    let bibtex = match &r.bibtex {
        Some(b) => b.trim().to_string(),
        None => bib::to_bibtex(id, r),
    };
    f.push(format!("bibtex: {}.text", raw_block("bibtex", &bibtex)));
    let today = Date::today();
    let origin = input.replace(['\n', '\r'], " ");
    let header = if r.source == "bibtex" {
        format!("// Imported by `helia ref import` (item `{origin}`) on {today}.")
    } else {
        format!(
            "// Imported by `helia ref add {origin}` on {today} (via {}).",
            if r.source.is_empty() { "manual" } else { &r.source }
        )
    };
    format!(
        "{header}\n#import {}: reference\n#show: reference\n#helia.meta(\n  {},\n)\n",
        str_lit(kind_from.unwrap_or("@base/reference")),
        f.join(",\n  ")
    )
}
