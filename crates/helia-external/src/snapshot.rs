//! Snapshots in the content store (committed with the project, so a second
//! machine builds hermetically).
//!
//! | Namespace | Key | Object |
//! |---|---|---|
//! | `external-doc` | `doc_key(source, url)` | [`DocRecord`] JSON |
//! | `external-seen` | `doc_key(source, url)` | [`SeenRecord`] JSON |
//!
//! The raw fetched bytes are a plain object referenced by the record
//! (`DocRecord::raw`). Extraction (select, drop, conversion) happens at
//! build time from the raw bytes, so changing a source's `select` or `drop`
//! needs no network. Builds write only `external-seen` (what pages were
//! asked for, so `helia external refresh` knows what to fetch); only refresh
//! writes `external-doc`.

use std::collections::BTreeSet;

use helia_core::{Date, Hash};
use helia_store::Store;
use serde::{Deserialize, Serialize};

use crate::request::{Request, SourceConfig, doc_key};

pub const NS_DOC: &str = "external-doc";
pub const NS_SEEN: &str = "external-seen";

/// A stored snapshot of one fetched document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DocRecord {
    pub source: String,
    pub page: String,
    pub url: String,
    /// URL after redirects.
    pub final_url: String,
    /// Date of the last successful fetch (or not-modified revalidation).
    pub fetched: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Hash of the raw bytes object (as stored: compressed when `encoding`
    /// is set).
    pub raw: Hash,
    /// Size of the fetched document (uncompressed).
    pub bytes: u64,
    /// `gzip` when the stored object is compressed (documents over
    /// [`COMPRESS_OVER`] bytes, so committed stores stay small).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
    /// Hash of the uncompressed bytes, when `encoding` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plain: Option<Hash>,
}

/// Documents larger than this are stored gzip-compressed.
pub const COMPRESS_OVER: usize = 32 * 1024;

impl DocRecord {
    pub fn fetched_date(&self) -> Option<Date> {
        self.fetched.parse().ok()
    }

    /// Hash of the fetched bytes (uncompressed).
    pub fn content_hash(&self) -> Hash {
        self.plain.unwrap_or(self.raw)
    }
}

/// A request some build asked for (what `refresh` fetches).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SeenRecord {
    pub source: String,
    pub page: String,
    pub url: String,
    pub page_url: Option<String>,
    pub format: String,
    pub refresh_days: Option<u32>,
    #[serde(default)]
    pub robots: Option<bool>,
}

impl SeenRecord {
    pub fn of(req: &Request) -> Self {
        SeenRecord {
            source: req.source.name.clone(),
            page: req.page.clone(),
            url: req.url.clone(),
            page_url: req.page_url.clone(),
            format: req.source.format.clone(),
            refresh_days: req.source.refresh_days,
            robots: (!req.source.robots).then_some(false),
        }
    }
    pub fn key(&self) -> Hash {
        doc_key(&self.source, &self.url)
    }
}

/// Load the snapshot record of a document, if any.
pub fn doc(store: &Store, key: &Hash) -> Option<(Hash, DocRecord)> {
    let h = store.lookup_keyed(NS_DOC, key)?;
    let rec = serde_json::from_slice(&store.get(&h)?).ok()?;
    Some((h, rec))
}

/// The raw bytes of a snapshot.
pub fn raw(store: &Store, rec: &DocRecord) -> Option<Vec<u8>> {
    let b = store.get(&rec.raw)?;
    match rec.encoding.as_deref() {
        Some("gzip") => {
            use std::io::Read;
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(b.as_slice()).read_to_end(&mut out).ok()?;
            Some(out)
        }
        _ => Some(b),
    }
}

/// Save a snapshot (raw bytes + record). `raw` is the fetched document;
/// documents over [`COMPRESS_OVER`] bytes are stored gzip-compressed (the
/// record's `raw`, `bytes`, `encoding` and `plain` are set here).
pub fn save_doc(store: &Store, rec: &DocRecord, raw: &[u8]) -> std::io::Result<Hash> {
    let mut rec = rec.clone();
    rec.bytes = raw.len() as u64;
    if raw.len() > COMPRESS_OVER {
        use std::io::Write;
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        enc.write_all(raw)?;
        let z = enc.finish()?;
        rec.raw = store.put(&z)?;
        rec.encoding = Some("gzip".into());
        rec.plain = Some(Hash::of(raw));
    } else {
        rec.raw = store.put(raw)?;
        rec.encoding = None;
        rec.plain = None;
    }
    let json = serde_json::to_vec_pretty(&rec).unwrap_or_default();
    store.put_keyed(NS_DOC, &doc_key(&rec.source, &rec.url), &json)
}

/// Record that a build asked for `req` (idempotent; writes only when new or
/// changed).
pub fn note_seen(store: &Store, req: &Request) {
    let rec = SeenRecord::of(req);
    let key = rec.key();
    let json = serde_json::to_vec_pretty(&rec).unwrap_or_default();
    if store.get_keyed(NS_SEEN, &key).as_deref() == Some(json.as_slice()) {
        return;
    }
    let _ = store.put_keyed(NS_SEEN, &key, &json);
}

/// Every recorded request, sorted by (source, page).
pub fn seen(store: &Store) -> Vec<SeenRecord> {
    let mut out: Vec<SeenRecord> = store
        .keyed_objects(NS_SEEN)
        .into_iter()
        .filter_map(|h| store.get(&h))
        .filter_map(|b| serde_json::from_slice(&b).ok())
        .collect();
    out.sort_by(|a, b| (&a.source, &a.page, &a.url).cmp(&(&b.source, &b.page, &b.url)));
    out.dedup();
    out
}

/// Every stored snapshot record.
pub fn docs(store: &Store) -> Vec<DocRecord> {
    let mut out: Vec<DocRecord> = store
        .keyed_objects(NS_DOC)
        .into_iter()
        .filter_map(|h| store.get(&h))
        .filter_map(|b| serde_json::from_slice(&b).ok())
        .collect();
    out.sort_by(|a, b| (&a.source, &a.page).cmp(&(&b.source, &b.page)));
    out
}

/// Store objects that must survive `helia gc`: snapshot records, their raw
/// bytes, and the seen records.
pub fn gc_roots(store: &Store) -> BTreeSet<Hash> {
    let mut out = store.keyed_objects(NS_DOC);
    out.extend(store.keyed_objects(NS_SEEN));
    for d in docs(store) {
        out.insert(d.raw);
    }
    out
}

/// Whether a snapshot is due for refresh under `days` (None: never stale).
pub fn is_stale(rec: &DocRecord, days: Option<u32>, today: Date) -> bool {
    match (days, rec.fetched_date()) {
        (Some(d), Some(f)) => f.days_until(today) >= d as i64,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// A source's refresh policy, falling back to the project default.
pub fn refresh_days(src: &SourceConfig, default: u32) -> u32 {
    src.refresh_days.unwrap_or(default)
}
