//! The build-time service behind the in-process `external` extern.
//!
//! [`Resolver`] reads snapshots from the store and extracts them; it holds
//! no HTTP client and never touches the network. Every request is noted in
//! the store's `external-seen` namespace so `helia external refresh` knows
//! what to fetch.

use std::collections::BTreeSet;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, RwLock};

use helia_core::config::ExternalSection;
use helia_core::{Block, Content, Diagnostic, ExternRequest, ExternResult, Hash, RunSpec, Symbol, Value};
use helia_store::Store;

use crate::codes;
use crate::extract::{self, Ctx, Extracted, Images};
use crate::request::{Op, Request};
use crate::snapshot::{self, DocRecord};
use crate::wrap;

/// Whether an extern request is served by this crate.
pub fn is_external(req: &ExternRequest) -> bool {
    matches!(&req.spec.run, RunSpec::InProcess(n) if n.as_str() == crate::EXTERN_NAME)
}

/// The build-time resolver.
pub struct Resolver {
    store: Store,
    cfg: ExternalSection,
    /// Extraction memo: (raw hash, extraction hash, section) -> result.
    memo: Mutex<HashMap<Hash, Arc<Result<Extracted, String>>>>,
    /// Requests whose snapshot was missing, since the last `take_missing`.
    missing: Mutex<BTreeMap<Hash, Request>>,
    /// IDs of the wrapped pages the build materialized (`crate::wrap`).
    wrapped: RwLock<BTreeSet<String>>,
}

impl Resolver {
    pub fn new(store: Store, cfg: ExternalSection) -> Self {
        Resolver {
            store,
            cfg,
            memo: Mutex::new(HashMap::new()),
            missing: Mutex::new(BTreeMap::new()),
            wrapped: RwLock::new(BTreeSet::new()),
        }
    }

    /// The dependency hash of a request: the request key and the current
    /// snapshot record. Changes exactly when a refresh changed the snapshot.
    /// Wrapped pages count too: a link's answer depends on whether its page
    /// is wrapped, a page's content on which pages of its source are.
    pub fn current_hash(&self, req: &ExternRequest) -> Hash {
        let r = Request::from_extern(req).ok();
        let rec = r.as_ref().and_then(|r| self.store.lookup_keyed(snapshot::NS_DOC, &r.doc_key()));
        let rec_hex = rec.map(|h| h.to_hex()).unwrap_or_default();
        let wrap = r.as_ref().map(|r| self.wrap_key(r)).unwrap_or_default();
        Hash::of_parts([b"fx-external".as_slice(), req.key.as_bytes().as_slice(), rec_hex.as_bytes(), wrap.as_bytes()])
    }

    fn wrap_key(&self, r: &Request) -> String {
        let w = self.wrapped.read().unwrap();
        match r.op {
            Op::Link | Op::Wrap => w.contains(&wrap::virtual_id(&r.source.name, &r.page)).to_string(),
            Op::Page | Op::Entry => {
                let prefix = format!("{}{}", extract::slug(&r.source.name), wrap::SEP);
                w.iter().filter(|i| i.starts_with(&prefix)).cloned().collect::<Vec<_>>().join(" ")
            }
        }
    }

    /// Set the IDs of the wrapped pages (virtual entries) of this build.
    /// Returns whether the set changed.
    pub fn set_wrapped(&self, ids: BTreeSet<String>) -> bool {
        let mut w = self.wrapped.write().unwrap();
        if *w == ids {
            return false;
        }
        *w = ids;
        true
    }

    /// The IDs of the wrapped pages.
    pub fn wrapped(&self) -> BTreeSet<String> {
        self.wrapped.read().unwrap().clone()
    }

    /// The snapshot of a request's page and its extracted title text
    /// (for a virtual entry's source), if it has one.
    pub fn snapshot_title(&self, r: &Request) -> Option<(DocRecord, String)> {
        let (_, rec) = snapshot::doc(&self.store, &r.doc_key())?;
        let mut r = r.clone();
        r.section = None;
        r.sections = None;
        let title = match &*self.extract(&r, &rec) {
            Ok(ex) => ex.title_text.clone(),
            Err(_) => String::new(),
        };
        Some((rec, title))
    }

    /// Resolve a request: `(result, dependency hash)`.
    pub fn resolve_hashed(&self, req: &ExternRequest) -> (Result<ExternResult, Diagnostic>, Hash) {
        let hh = self.current_hash(req);
        (self.resolve(req), hh)
    }

    /// Resolve a request.
    pub fn resolve(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        let r = Request::from_extern(req)?;
        snapshot::note_seen(&self.store, &r);
        let key = r.doc_key();
        let Some((_, rec)) = snapshot::doc(&self.store, &key) else {
            self.missing.lock().unwrap().insert(key, r.clone());
            return match r.op {
                Op::Link => Ok(ExternResult::Json(self.value(&r, None, None))),
                Op::Wrap => Err(missing_diag(&r).with_note(format!(
                    "the wrapped page `{}` is not written until the page is fetched",
                    wrap::virtual_id(&r.source.name, &r.page)
                ))),
                Op::Page | Op::Entry => Err(missing_diag(&r)),
            };
        };
        let ex = self.extract_sections(&r, &rec);
        match (&ex, r.op) {
            (Ok(ex), _) => Ok(ExternResult::Json(self.value(&r, Some(&rec), Some(ex)))),
            (Err(_), Op::Link | Op::Wrap) => Ok(ExternResult::Json(self.value(&r, Some(&rec), None))),
            (Err(e), Op::Page | Op::Entry) => Err(Diagnostic::error(
                codes::E_EXTERNAL,
                format!("external source `{}`: page `{}`: {e}", r.source.name, r.page),
            )
            .with_note(format!("snapshot of {} fetched {}", rec.url, rec.fetched))),
        }
    }

    /// Requests seen without a snapshot since the last call.
    pub fn take_missing(&self) -> Vec<Request> {
        std::mem::take(&mut *self.missing.lock().unwrap()).into_values().collect()
    }

    /// Drop the extraction memo (after a refresh).
    pub fn clear(&self) {
        self.memo.lock().unwrap().clear();
    }

    /// The page, one section, or several sections in order (their blocks
    /// concatenated).
    fn extract_sections(&self, r: &Request, rec: &DocRecord) -> Result<Extracted, String> {
        let secs = match &r.sections {
            Some(s) if !s.is_empty() => s.clone(),
            _ => return (*self.extract(r, rec)).clone(),
        };
        let mut out: Option<Extracted> = None;
        for s in secs {
            let mut one = r.clone();
            one.sections = None;
            one.section = Some(s);
            let ex = (*self.extract(&one, rec)).clone()?;
            match &mut out {
                None => out = Some(ex),
                Some(o) => o.blocks.extend(ex.blocks),
            }
        }
        Ok(out.unwrap_or_default())
    }

    fn extract(&self, r: &Request, rec: &DocRecord) -> Arc<Result<Extracted, String>> {
        let images = Images::resolve(&r.source, self.cfg.allow_hotlink_images);
        let mkey = Hash::of_parts([
            rec.raw.as_bytes().as_slice(),
            r.source.extraction_hash().as_bytes().as_slice(),
            r.section.as_deref().unwrap_or("\u{0}").as_bytes(),
            r.page_url().as_bytes(),
            r.source.name.as_bytes(),
            format!("{images:?}").as_bytes(),
        ]);
        if let Some(x) = self.memo.lock().unwrap().get(&mkey) {
            return x.clone();
        }
        let x = Arc::new(self.extract_now(r, rec, images));
        self.memo.lock().unwrap().insert(mkey, x.clone());
        x
    }

    fn extract_now(&self, r: &Request, rec: &DocRecord, images: Images) -> Result<Extracted, String> {
        let raw = snapshot::raw(&self.store, rec).ok_or("the snapshot's raw bytes are missing from the store")?;
        let raw = String::from_utf8_lossy(&raw);
        let base_url = if r.source.format == "html" { rec.final_url.clone() } else { project_base(r) };
        let ctx = Ctx {
            src: &r.source,
            base: url::Url::parse(&base_url).ok(),
            page_url: r.page_url().to_string(),
            images,
            shift: (1, r.source.heading_level.clamp(1, 6)),
        };
        let ex = match r.source.format.as_str() {
            "html" => extract::html(&r.source, &base_url, r.page_url(), &raw, images, r.section.as_deref()),
            "forester-xml" => crate::forester::forester(&ctx, &raw),
            "helia-json" | "fx-json" => crate::forester::helia_json(&ctx, &raw),
            "json" => Ok(Extracted::default()),
            f => Err(format!("unknown format `{f}`")),
        }?;
        Ok(ex)
    }

    /// The record handed to the language.
    fn value(&self, r: &Request, rec: Option<&DocRecord>, ex: Option<&Extracted>) -> Value {
        let s = |x: &str| Value::str(x);
        let mut m: Vec<(&str, Value)> = vec![
            ("source", s(&r.source.name)),
            ("page", s(&r.page)),
            ("url", s(&r.url)),
            ("page-url", s(r.page_url())),
            ("missing", Value::Bool(rec.is_none())),
            ("fetched", rec.map(|d| s(&d.fetched)).unwrap_or(Value::None)),
            ("license", r.source.license.as_deref().map(s).unwrap_or(Value::None)),
            ("css", s(&crate::css::source_css(&r.source.name, &r.source.theme))),
            ("class", s(&format!("helia-ext-{}", extract::class_token(&r.source.name)))),
            ("section", r.section.as_deref().map(s).unwrap_or(Value::None)),
            (
                "sections-asked",
                match &r.sections {
                    Some(v) => Value::array(v.iter().map(|x| s(x))),
                    None => Value::None,
                },
            ),
            ("badge", s(r.source.theme.badge.as_deref().unwrap_or(&r.source.name))),
        ];
        // The page's virtual entry: its ID, and `entry` when it is wrapped
        // (and so exists).
        let vid = wrap::virtual_id(&r.source.name, &r.page);
        let wrapped = self.wrapped();
        m.push(("id", s(&vid)));
        m.push(("entry", if rec.is_some() && wrapped.contains(&vid) { s(&vid) } else { Value::None }));
        match ex {
            Some(ex) => {
                m.push(("title", ex.title.clone().map(|t| Value::content(Content::Inline(t))).unwrap_or(Value::None)));
                m.push(("title-text", s(&ex.title_text)));
                if matches!(r.op, Op::Page | Op::Entry) {
                    let mut blocks = ex.blocks.clone();
                    if let Some(d) = r.depth {
                        blocks = wrap::limit_depth(blocks, d);
                    }
                    wrap::rewrite_links(&mut blocks, &r.source.name, &wrapped);
                    let sections =
                        if r.op == Op::Entry { wrap::label_headings(&mut blocks) } else { ex.sections.clone() };
                    m.push(("excerpt", Value::content(Content::Block(extract::excerpt(&blocks, r.source.excerpt)))));
                    m.push(("content", Value::content(Content::Block(blocks))));
                    m.push((
                        "sections",
                        Value::array(
                            sections.iter().map(|(id, t)| {
                                Value::record([(Symbol::new("id"), s(id)), (Symbol::new("title"), s(t))])
                            }),
                        ),
                    ));
                    if r.source.format == "json"
                        && let Some(rec) = rec
                        && let Some(raw) = snapshot::raw(&self.store, rec)
                    {
                        m.push((
                            "data",
                            serde_json::from_slice::<serde_json::Value>(&raw)
                                .map(|j| Value::from_json(&j))
                                .unwrap_or(Value::None),
                        ));
                    }
                }
                let meta: Vec<(Symbol, Value)> = ex.meta.iter().map(|(k, v)| (Symbol::new(k), s(v))).collect();
                m.push(("meta", Value::record(meta)));
            }
            None => {
                m.push(("title", Value::None));
                m.push(("title-text", s("")));
                m.push(("meta", Value::record([])));
            }
        }
        Value::record(m.into_iter().map(|(k, v)| (Symbol::new(k), v)))
    }
}

/// Base URL of a remote project (for relative links in its trees).
fn project_base(r: &Request) -> String {
    let t = r.source.tree_url.clone().unwrap_or_else(|| r.url.clone());
    match t.find("{id}") {
        Some(i) => t[..i].to_string(),
        None => t,
    }
}

/// `E-EXTERNAL-MISSING` for a page never fetched.
pub fn missing_diag(r: &Request) -> Diagnostic {
    Diagnostic::error(
        codes::E_EXTERNAL_MISSING,
        format!("external page `{}` of source `{}` has not been fetched", r.page, r.source.name),
    )
    .with_note(format!("run `helia external refresh {} {:?}` (fetches {})", r.source.name, r.page, r.url))
    .with_note("or `helia build --fetch` with `[externs] allow-network = true`; builds never use the network")
}

/// A missing-snapshot placeholder block (for callers building content).
pub fn missing_block(r: &Request) -> Block {
    Block::Error { code: codes::E_EXTERNAL_MISSING.into(), message: missing_diag(r).message }
}
