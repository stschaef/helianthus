//! `helia external refresh [SOURCE] [PAGE]`: fetch the pages builds asked for
//! and snapshot them into the store.

use helia_core::config::ExternalSection;
use helia_core::{Date, Diagnostic, Hash};
use helia_store::Store;
use serde::{Deserialize, Serialize};

use crate::codes;
use crate::http::{HttpClient, HttpOpts};
use crate::snapshot::{self, DocRecord, SeenRecord};

/// Options of a refresh.
#[derive(Clone, Debug, Default)]
pub struct RefreshOpts {
    /// Only this source.
    pub source: Option<String>,
    /// Only this page (of `source`).
    pub page: Option<String>,
    /// Refetch even when the snapshot is fresh.
    pub force: bool,
    /// Only pages with no snapshot at all.
    pub missing_only: bool,
}

/// What happened to one page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshItem {
    pub source: String,
    pub page: String,
    pub url: String,
    /// `fetched`, `updated`, `unchanged`, `not-modified`, `fresh`, `failed`.
    pub status: String,
    pub message: Option<String>,
}

impl RefreshItem {
    /// Whether the snapshot changed.
    pub fn changed(&self) -> bool {
        matches!(self.status.as_str(), "fetched" | "updated")
    }
}

/// Fetch every recorded request matching `opts`.
pub fn refresh(store: &Store, cfg: &ExternalSection, opts: &RefreshOpts) -> Result<Vec<RefreshItem>, Diagnostic> {
    refresh_with(store, cfg, &HttpClient::new(HttpOpts::from_config(cfg)), opts)
}

/// [`refresh`] with a given client (tests).
pub fn refresh_with(
    store: &Store,
    cfg: &ExternalSection,
    client: &HttpClient,
    opts: &RefreshOpts,
) -> Result<Vec<RefreshItem>, Diagnostic> {
    let today = Date::today();
    let mut todo: Vec<SeenRecord> = snapshot::seen(store)
        .into_iter()
        .filter(|s| opts.source.as_deref().is_none_or(|x| x == s.source))
        .filter(|s| opts.page.as_deref().is_none_or(|p| p == s.page || p == s.url))
        .collect();
    todo.dedup_by(|a, b| a.source == b.source && a.url == b.url);
    if todo.is_empty() {
        if let (Some(src), Some(page)) = (&opts.source, &opts.page) {
            return Err(Diagnostic::error(
                codes::E_EXTERNAL,
                format!("no entry refers to page `{page}` of source `{src}`"),
            )
            .with_note(
                "refresh fetches the pages builds asked for: reference the page, run `helia build`, then refresh",
            ));
        }
        if let Some(src) = &opts.source
            && !snapshot::seen(store).iter().any(|s| &s.source == src)
        {
            return Err(Diagnostic::error(codes::E_EXTERNAL, format!("no entry uses the external source `{src}`")));
        }
    }
    let mut out = Vec::new();
    for s in todo {
        let key = s.key();
        let old = snapshot::doc(store, &key).map(|(_, r)| r);
        let item = |status: &str, message: Option<String>| RefreshItem {
            source: s.source.clone(),
            page: s.page.clone(),
            url: s.url.clone(),
            status: status.into(),
            message,
        };
        if opts.missing_only && old.is_some() {
            continue;
        }
        let days = Some(s.refresh_days.unwrap_or(cfg.refresh_days));
        if let Some(o) = &old
            && !opts.force
            && !snapshot::is_stale(o, days, today)
        {
            out.push(item("fresh", Some(format!("fetched {}", o.fetched))));
            continue;
        }
        let accept = match s.format.as_str() {
            "forester-xml" => "application/xml, text/xml;q=0.9, */*;q=0.1",
            "helia-json" | "fx-json" | "json" => "application/json, */*;q=0.1",
            _ => "text/html, application/xhtml+xml;q=0.9, */*;q=0.1",
        };
        let mut headers = vec![("Accept", accept)];
        let etag;
        let lm;
        if let Some(o) = &old
            && !opts.force
        {
            if let Some(e) = &o.etag {
                etag = e.clone();
                headers.push(("If-None-Match", etag.as_str()));
            }
            if let Some(l) = &o.last_modified {
                lm = l.clone();
                headers.push(("If-Modified-Since", lm.as_str()));
            }
        }
        match client.get_robots(&s.url, &headers, s.robots.unwrap_or(true)) {
            Ok(f) if f.status == 304 => {
                if let Some(mut o) = old.clone() {
                    o.fetched = today.to_string();
                    let raw = snapshot::raw(store, &o).unwrap_or_default();
                    save(store, &o, &raw)?;
                }
                out.push(item("not-modified", None));
            }
            Ok(f) if f.ok() => {
                let raw_hash = Hash::of(&f.body);
                let unchanged = old.as_ref().is_some_and(|o| o.content_hash() == raw_hash);
                let rec = DocRecord {
                    source: s.source.clone(),
                    page: s.page.clone(),
                    url: s.url.clone(),
                    final_url: f.final_url.clone(),
                    fetched: today.to_string(),
                    status: f.status,
                    content_type: f.content_type.clone(),
                    etag: f.etag.clone(),
                    last_modified: f.last_modified.clone(),
                    raw: raw_hash,
                    bytes: f.body.len() as u64,
                    encoding: None,
                    plain: None,
                };
                save(store, &rec, &f.body)?;
                out.push(item(
                    if unchanged {
                        "unchanged"
                    } else if old.is_some() {
                        "updated"
                    } else {
                        "fetched"
                    },
                    None,
                ));
            }
            Ok(f) => out.push(item("failed", Some(format!("HTTP {} from {}", f.status, f.final_url)))),
            Err(e) => out.push(item("failed", Some(e.0))),
        }
    }
    Ok(out)
}

fn save(store: &Store, rec: &DocRecord, raw: &[u8]) -> Result<(), Diagnostic> {
    snapshot::save_doc(store, rec, raw)
        .map(|_| ())
        .map_err(|e| Diagnostic::error(helia_core::codes::E_IO, format!("store: {e}")))
}

/// One line per recorded page: snapshot status.
#[derive(Clone, Debug, Serialize)]
pub struct StatusItem {
    pub source: String,
    pub page: String,
    pub url: String,
    pub fetched: Option<String>,
    pub stale: bool,
    pub bytes: Option<u64>,
}

/// Snapshot status of every page builds asked for.
pub fn status(store: &Store, cfg: &ExternalSection) -> Vec<StatusItem> {
    let today = Date::today();
    snapshot::seen(store)
        .into_iter()
        .map(|s| {
            let d = snapshot::doc(store, &s.key()).map(|(_, r)| r);
            StatusItem {
                stale: d
                    .as_ref()
                    .is_none_or(|d| snapshot::is_stale(d, Some(s.refresh_days.unwrap_or(cfg.refresh_days)), today)),
                fetched: d.as_ref().map(|d| d.fetched.clone()),
                bytes: d.as_ref().map(|d| d.bytes),
                source: s.source,
                page: s.page,
                url: s.url,
            }
        })
        .collect()
}
