//! The inverted index, its incremental maintenance and its static files.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use helia_core::Hash;

use crate::text::{fold, safe_name, stem, words};
use crate::{Doc, date_key};

/// Version of the file format (`version` in the manifest).
pub const FORMAT_VERSION: u32 = 2;
/// Longest body text kept in a document file (for snippets), in characters.
/// The index itself covers the whole body.
pub const MAX_BODY_CHARS: usize = 20_000;
/// Below this many postings everything goes into one shard (`all`).
const SINGLE_SHARD_POSTINGS: usize = 6_000;
/// Shard prefix length (characters) above that size.
const PREFIX_LEN: usize = 2;
/// Number of document bundles (`search/d/<bucket>.js`): fixed, so a site
/// never has more document files than this, and a document's bucket depends
/// on its ID alone. At ~4 KB per document, 4000 entries make ~32 KB bundles,
/// small enough that loading one per displayed result stays cheap.
pub const BUCKETS: u32 = 512;

/// Field bits of a posting weight. The low five bits count body
/// occurrences (saturating at 31).
pub(crate) const W_TITLE: u8 = 128;
pub(crate) const W_HEADING: u8 = 64;
pub(crate) const W_META: u8 = 32;
pub(crate) const W_BODY: u8 = 31;

/// Options fixed per index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexOptions {
    /// Longest snippet, in characters (recorded in the manifest).
    pub snippet: usize,
    /// Ranking weight of a kind's entries, in percent (absent: 100). Recorded
    /// in the manifest, per kind and per document.
    pub kind_weights: BTreeMap<String, u32>,
}

impl Default for IndexOptions {
    fn default() -> Self {
        IndexOptions { snippet: 160, kind_weights: BTreeMap::new() }
    }
}

impl IndexOptions {
    /// The ranking weight of a document of `kind`, in percent.
    pub fn weight(&self, kind: &str) -> u32 {
        self.kind_weights.get(kind).copied().unwrap_or(100)
    }
}

/// What an [`Index::update`] recomputed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateLog {
    /// Everything was rebuilt (the set of documents or the options changed).
    pub full: bool,
    /// Documents whose terms and file were recomputed.
    pub docs: Vec<String>,
    /// Document bundles re-serialized.
    pub bundles: Vec<u32>,
    /// Shards re-serialized.
    pub shards: Vec<String>,
    /// Whether the manifest changed.
    pub manifest: bool,
}

impl UpdateLog {
    pub fn is_empty(&self) -> bool {
        !self.full && self.docs.is_empty() && self.bundles.is_empty() && self.shards.is_empty() && !self.manifest
    }
}

type File = (Arc<[u8]>, Hash);
type Terms = Arc<Vec<(String, u8)>>;
type PostingIter<'a> = Box<dyn Iterator<Item = (&'a String, &'a Vec<(u32, u8)>)> + 'a>;

/// The resident index of one profile.
#[derive(Default)]
pub struct Index {
    opts: IndexOptions,
    pub(crate) docs: Vec<Arc<Doc>>,
    terms: Vec<Arc<Vec<(String, u8)>>>,
    /// Term → postings `(doc number, weight)`, sorted by doc number.
    pub(crate) postings: BTreeMap<String, Vec<(u32, u8)>>,
    total: usize,
    pub(crate) prefix: usize,
    shards: BTreeMap<String, File>,
    /// Per document: its bucket and its JSON in the bundle.
    buckets: Vec<u32>,
    doc_json: Vec<Arc<str>>,
    /// Bucket → bundle file (non-empty buckets only).
    bundles: BTreeMap<u32, File>,
    manifest: Option<File>,
    /// `search/entries.js`: every page's title line, for the palette's fzf.
    entries: Option<File>,
}

/// Shard of a term: `all` for a single-shard index, the field name for a
/// filter term (`tag`, `kind`, `author`), else the first `prefix`
/// characters.
pub fn shard_key(term: &str, prefix: usize) -> String {
    if prefix == 0 {
        return "all".into();
    }
    if let Some(i) = term.find(':') {
        return term[..i].to_string();
    }
    term.chars().take(prefix).collect()
}

/// The terms of a document with their weights, sorted by term: stemmed
/// words (title, headings, tags/authors/venue/ID, body counts) and filter terms
/// (`tag:<folded tag>`, `kind:<folded kind>`, `author:<word>`, weight 0).
pub fn doc_terms(d: &Doc) -> Vec<(String, u8)> {
    let mut m: BTreeMap<String, u8> = BTreeMap::new();
    let bit = |text: &str, b: u8, m: &mut BTreeMap<String, u8>| {
        for w in words(text) {
            *m.entry(stem(&w)).or_default() |= b;
        }
    };
    bit(&d.title, W_TITLE, &mut m);
    for h in &d.headings {
        bit(&h.text, W_HEADING, &mut m);
    }
    for t in d.tags.iter().chain(&d.authors).chain(&d.venue) {
        bit(t, W_META, &mut m);
    }
    bit(&d.id, W_META, &mut m);
    for w in words(&d.body) {
        let e = m.entry(stem(&w)).or_default();
        if *e & W_BODY < W_BODY {
            *e += 1;
        }
    }
    for t in &d.tags {
        let f = fold(t);
        let f = f.trim();
        if !f.is_empty() {
            m.insert(format!("tag:{f}"), 0);
        }
    }
    let k = fold(&d.kind);
    if !k.trim().is_empty() {
        m.insert(format!("kind:{}", k.trim()), 0);
    }
    for a in &d.authors {
        for w in words(a) {
            m.insert(format!("author:{w}"), 0);
        }
    }
    m.into_iter().collect()
}

/// Bucket of a document: FNV-1a of its ID modulo [`BUCKETS`], so adding or
/// removing documents moves no other document.
pub fn bucket(id: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for b in id.bytes() {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h % BUCKETS
}

/// Authors per document in the entries file.
const ENTRY_AUTHORS: usize = 10;

fn short(h: &Hash) -> String {
    h.to_hex()[..8].to_string()
}

fn js_file(key: &str, json: &str) -> Arc<[u8]> {
    let mut s = String::with_capacity(json.len() + key.len() + 24);
    s.push_str("heliaSearchData(");
    s.push_str(&serde_json::to_string(key).unwrap_or_default());
    s.push(',');
    s.push_str(json);
    s.push_str(");\n");
    Arc::from(s.into_bytes())
}

fn file_of(key: &str, json: &str) -> File {
    let b = js_file(key, json);
    let h = Hash::of(&b);
    (b, h)
}

/// A document as its bundle holds it (body cut at [`MAX_BODY_CHARS`]).
fn doc_json(d: &Doc) -> Arc<str> {
    let body: String = if d.body.chars().count() > MAX_BODY_CHARS {
        d.body.chars().take(MAX_BODY_CHARS).collect()
    } else {
        d.body.clone()
    };
    let headings: Vec<serde_json::Value> =
        d.headings.iter().map(|h| serde_json::json!([h.text, h.anchor, h.level])).collect();
    let mut v = serde_json::json!({
        "id": d.id, "title": d.title, "kind": d.kind, "tags": d.tags, "authors": d.authors,
        "venue": d.venue, "date": d.date, "url": d.url, "headings": headings, "body": body,
    });
    // The formulas the (possibly cut) body still stands for: `[MathML or
    // null, source]` each, in order.
    let shown = body.chars().filter(|&c| c == crate::MATH_PLACEHOLDER).count();
    if shown > 0 {
        let math: Vec<serde_json::Value> =
            d.math.iter().take(shown).map(|f| serde_json::json!([f.html, f.src])).collect();
        v["math"] = serde_json::json!(math);
    }
    Arc::from(serde_json::to_string(&v).unwrap_or_default())
}

impl Index {
    pub fn new(opts: IndexOptions) -> Index {
        Index { opts, ..Default::default() }
    }

    /// The documents, sorted by ID (a document's number is its position).
    pub fn docs(&self) -> &[Arc<Doc>] {
        &self.docs
    }

    pub fn options(&self) -> &IndexOptions {
        &self.opts
    }

    /// Number of postings (all terms).
    pub fn postings_len(&self) -> usize {
        self.total
    }

    /// Shard prefix length (0: one shard).
    pub fn prefix(&self) -> usize {
        self.prefix
    }

    /// Bring the index up to date with `docs` (any order). Documents equal
    /// to the current ones (same `Arc`, or equal values) are not touched;
    /// only the shards holding terms of changed documents are
    /// re-serialized. A different set of IDs rebuilds everything.
    pub fn update(&mut self, opts: IndexOptions, mut docs: Vec<Arc<Doc>>) -> UpdateLog {
        docs.sort_by(|a, b| a.id.cmp(&b.id));
        docs.dedup_by(|a, b| a.id == b.id);
        let same_ids = self.manifest.is_some()
            && opts == self.opts
            && docs.len() == self.docs.len()
            && docs.iter().zip(&self.docs).all(|(a, b)| a.id == b.id);
        if !same_ids {
            self.opts = opts;
            return self.rebuild(docs);
        }
        let mut log = UpdateLog::default();
        let mut dirty: BTreeSet<String> = BTreeSet::new();
        let mut bundles: BTreeSet<u32> = BTreeSet::new();
        let mut changed_terms: Vec<(u32, Terms, Terms)> = vec![];
        for (i, d) in docs.into_iter().enumerate() {
            if Arc::ptr_eq(&d, &self.docs[i]) || *d == *self.docs[i] {
                continue;
            }
            let new = Arc::new(doc_terms(&d));
            let old = std::mem::replace(&mut self.terms[i], new.clone());
            self.doc_json[i] = doc_json(&d);
            bundles.insert(self.buckets[i]);
            log.docs.push(d.id.clone());
            self.docs[i] = d;
            changed_terms.push((i as u32, old, new));
        }
        if log.docs.is_empty() {
            return log;
        }
        for b in bundles {
            self.serialize_bundle(b);
            log.bundles.push(b);
        }
        let prefix_before = self.prefix;
        for (n, old, new) in &changed_terms {
            // Remove old postings, add new ones (both sorted by term).
            for (t, _) in old.iter() {
                if new.binary_search_by(|(x, _)| x.as_str().cmp(t)).is_ok() {
                    continue;
                }
                if let Some(list) = self.postings.get_mut(t)
                    && let Ok(p) = list.binary_search_by_key(n, |(d, _)| *d)
                {
                    list.remove(p);
                    self.total -= 1;
                    dirty.insert(t.clone());
                    if list.is_empty() {
                        self.postings.remove(t);
                    }
                }
            }
            for (t, w) in new.iter() {
                let list = self.postings.entry(t.clone()).or_default();
                match list.binary_search_by_key(n, |(d, _)| *d) {
                    Ok(p) => {
                        if list[p].1 != *w {
                            list[p].1 = *w;
                            dirty.insert(t.clone());
                        }
                    }
                    Err(p) => {
                        list.insert(p, (*n, *w));
                        self.total += 1;
                        dirty.insert(t.clone());
                    }
                }
            }
        }
        self.prefix = Self::prefix_for(self.total);
        if self.prefix != prefix_before {
            log.shards = self.serialize_all_shards();
        } else {
            let keys: BTreeSet<String> = dirty.iter().map(|t| shard_key(t, self.prefix)).collect();
            for k in keys {
                self.serialize_shard(&k);
                log.shards.push(k);
            }
        }
        self.entries = Some(self.entries_file());
        self.manifest = Some(self.manifest_file());
        log.manifest = true;
        log
    }

    fn prefix_for(total: usize) -> usize {
        if total < SINGLE_SHARD_POSTINGS { 0 } else { PREFIX_LEN }
    }

    fn rebuild(&mut self, docs: Vec<Arc<Doc>>) -> UpdateLog {
        self.terms = docs.iter().map(|d| Arc::new(doc_terms(d))).collect();
        self.buckets = docs.iter().map(|d| bucket(&d.id)).collect();
        self.doc_json = docs.iter().map(|d| doc_json(d)).collect();
        self.docs = docs;
        let mut members: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        for (i, b) in self.buckets.iter().enumerate() {
            members.entry(*b).or_default().push(i);
        }
        self.bundles = members.iter().map(|(b, ns)| (*b, self.bundle_file(*b, ns))).collect();
        self.postings.clear();
        self.total = 0;
        for (n, ts) in self.terms.iter().enumerate() {
            for (t, w) in ts.iter() {
                self.postings.entry(t.clone()).or_default().push((n as u32, *w));
                self.total += 1;
            }
        }
        self.prefix = Self::prefix_for(self.total);
        let shards = self.serialize_all_shards();
        self.entries = Some(self.entries_file());
        self.manifest = Some(self.manifest_file());
        UpdateLog {
            full: true,
            docs: self.docs.iter().map(|d| d.id.clone()).collect(),
            bundles: members.into_keys().collect(),
            shards,
            manifest: true,
        }
    }

    fn serialize_all_shards(&mut self) -> Vec<String> {
        self.shards.clear();
        let keys: BTreeSet<String> = self.postings.keys().map(|t| shard_key(t, self.prefix)).collect();
        for k in &keys {
            self.serialize_shard(k);
        }
        keys.into_iter().collect()
    }

    /// The terms of shard `key`, in order.
    fn shard_terms<'a>(&'a self, key: &str) -> PostingIter<'a> {
        if self.prefix == 0 {
            return Box::new(self.postings.iter());
        }
        let key = key.to_string();
        let start = key.clone();
        let want = key.clone();
        Box::new(
            self.postings
                .range(start..)
                .take_while(move |(t, _)| t.starts_with(key.as_str()))
                .filter(move |(t, _)| shard_key(t, PREFIX_LEN) == want),
        )
    }

    fn serialize_shard(&mut self, key: &str) {
        let mut s = String::from("{");
        let mut any = false;
        for (t, list) in self.shard_terms(key) {
            if any {
                s.push(',');
            }
            any = true;
            s.push_str(&serde_json::to_string(t).unwrap_or_default());
            s.push_str(":[");
            let mut prev = 0u32;
            for (i, (d, w)) in list.iter().enumerate() {
                if i > 0 {
                    s.push(',');
                }
                let _ = write!(s, "{},{}", d - prev, w);
                prev = *d;
            }
            s.push(']');
        }
        s.push('}');
        if any {
            let f = file_of(&format!("t/{key}"), &s);
            self.shards.insert(key.to_string(), f);
        } else {
            self.shards.remove(key);
        }
    }

    /// Bundle `b` as `{id: document, ...}` in ID order, from the cached
    /// document JSON of its members `ns`.
    fn bundle_file(&self, b: u32, ns: &[usize]) -> File {
        let mut s = String::from("{");
        for (k, &n) in ns.iter().enumerate() {
            if k > 0 {
                s.push(',');
            }
            s.push_str(&serde_json::to_string(&self.docs[n].id).unwrap_or_default());
            s.push(':');
            s.push_str(&self.doc_json[n]);
        }
        s.push('}');
        file_of(&format!("d/{b}"), &s)
    }

    fn serialize_bundle(&mut self, b: u32) {
        let ns: Vec<usize> = (0..self.docs.len()).filter(|&n| self.buckets[n] == b).collect();
        if ns.is_empty() {
            self.bundles.remove(&b);
        } else {
            let f = self.bundle_file(b, &ns);
            self.bundles.insert(b, f);
        }
    }

    /// The pages as fzf candidates, the way the Emacs client lists them:
    /// `[id, title, kind, tags, url, date, authors, venue]` per document, in
    /// `ids` order; at most [`ENTRY_AUTHORS`] authors (a paper with hundreds
    /// would match any query; the full-text index keeps them all).
    fn entries_file(&self) -> File {
        let rows: Vec<serde_json::Value> = self
            .docs
            .iter()
            .map(|d| {
                serde_json::json!([
                    d.id,
                    d.title,
                    d.kind,
                    d.tags,
                    d.url,
                    d.date,
                    &d.authors[..d.authors.len().min(ENTRY_AUTHORS)],
                    d.venue
                ])
            })
            .collect();
        file_of("entries", &serde_json::to_string(&rows).unwrap_or_default())
    }

    fn manifest_file(&self) -> File {
        let ids: Vec<&str> = self.docs.iter().map(|d| d.id.as_str()).collect();
        let bundles: serde_json::Map<String, serde_json::Value> =
            self.bundles.iter().map(|(b, (_, h))| (b.to_string(), serde_json::Value::String(short(h)))).collect();
        let dates: Vec<u32> = self.docs.iter().map(|d| date_key(d.date.as_deref())).collect();
        let shards: serde_json::Map<String, serde_json::Value> =
            self.shards.iter().map(|(k, (_, h))| (k.clone(), serde_json::Value::String(short(h)))).collect();
        let mut v = serde_json::json!({
            "version": FORMAT_VERSION, "n": self.docs.len(), "prefix": self.prefix,
            "snippet": self.opts.snippet, "ids": ids, "buckets": self.buckets, "bundles": bundles, "dates": dates,
            "shards": shards,
            "entries": self.entries.as_ref().map(|(_, h)| short(h)),
        });
        // Only when some kind is weighted, so unweighted indexes are unchanged.
        if !self.opts.kind_weights.is_empty() {
            let weights: Vec<u32> = self.docs.iter().map(|d| self.opts.weight(&d.kind)).collect();
            v["weights"] = serde_json::json!(weights);
            v["kindWeights"] = serde_json::json!(self.opts.kind_weights);
        }
        file_of("index", &serde_json::to_string(&v).unwrap_or_default())
    }

    /// Every file of the index as `(path under the output directory, bytes,
    /// hash)`: `search/index.js`, `search/entries.js`, `search/t/<key>.js`
    /// (keys through [`safe_name`]), `search/d/<bucket>.js` (at most
    /// [`BUCKETS`]). Bytes are cached; only what the last update changed was
    /// re-serialized.
    pub fn files(&self) -> Vec<(String, Arc<[u8]>, Hash)> {
        let mut out = Vec::with_capacity(self.bundles.len() + self.shards.len() + 2);
        if let Some((b, h)) = &self.manifest {
            out.push(("search/index.js".to_string(), b.clone(), *h));
        }
        if let Some((b, h)) = &self.entries {
            out.push(("search/entries.js".to_string(), b.clone(), *h));
        }
        for (k, (b, h)) in &self.shards {
            out.push((format!("search/t/{}.js", safe_name(k)), b.clone(), *h));
        }
        for (k, (b, h)) in &self.bundles {
            out.push((format!("search/d/{k}.js"), b.clone(), *h));
        }
        out
    }
}
