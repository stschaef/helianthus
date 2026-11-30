//! Site search: the per-profile index (`helia-search`) fed from first-pass
//! data, its files under `search/` (plus `helia/search.js`, `helia/search.css`),
//! and [`Project::search`] for `helia search` and the daemon's `search.run`.
//!
//! The index depends only on the first pass of the entries a profile
//! publishes (title, kind, tags, authors, date, body before the layout)
//! and on the profile's URLs, so it never waits for the second pass. A
//! document is re-extracted only when its entry's first-pass memo was
//! replaced; the index then re-serializes only the shards holding terms of
//! changed documents (events `Search("doc:<id>")`, `Search("shard:<key>")`,
//! `Search("manifest")`, `Search("index")` for a full rebuild).

use std::collections::HashMap;
use std::sync::Arc;

use helia_core::{EntryId, Hash, Term};
use helia_search::{Doc, Hit, Index, IndexOptions};

use crate::ctx::ProfileCtx;
use crate::deps::h;
use crate::output::Writer;
use crate::project::{P1, Project};
use crate::types::Event;

/// A search document with its inputs: the entry's first pass, and the
/// author and venue entries its names came from (visible?, first pass).
pub(crate) struct DocMemo {
    p1: Arc<P1>,
    deps: Vec<(EntryId, bool, Option<Arc<P1>>)>,
    doc: Option<Arc<Doc>>,
}

/// The resident search state of one profile.
#[derive(Default)]
pub(crate) struct SearchState {
    /// Hash of the configuration the documents were made under.
    key: Option<Hash>,
    index: Index,
    /// Per entry: its document (`None`: excluded) and what it was made from.
    docs: HashMap<EntryId, DocMemo>,
    /// Milliseconds the last `search_files` took.
    pub(crate) last_ms: f64,
}

fn texts(p: &P1, rel: &str) -> Vec<String> {
    p.facts
        .iter()
        .filter(|f| f.relation.as_str() == rel)
        .filter_map(|f| f.args.get(1).and_then(Term::as_text).map(str::to_string))
        .collect()
}

fn meta_text(p: &P1, key: &str) -> Option<String> {
    p.facts
        .iter()
        .find(|f| f.relation.as_str() == "meta" && f.args.get(1).and_then(Term::as_text) == Some(key))
        .and_then(|f| f.args.get(2).and_then(Term::as_text).map(str::to_string))
}

impl Project {
    /// The title of entry `id` when the profile publishes it, else `id`
    /// itself when no such entry exists (a plain name); `None` for an entry
    /// the profile does not publish (neither its title nor its ID reaches a
    /// public index).
    fn search_name(&self, prof: &ProfileCtx, id: &str) -> Option<String> {
        let eid = EntryId::new(id);
        if !prof.is_visible(&eid) {
            return (!self.slots.contains_key(&eid)).then(|| id.to_string());
        }
        let name = self
            .slots
            .get(&eid)
            .and_then(|s| s.p1())
            .and_then(|p| p.info.title.as_ref().map(|t| t.plain_text()))
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| id.to_string());
        Some(name)
    }

    /// The names an entry's document shows for its `author` ids and its
    /// `venue` (the venue's title, then its `name` meta when published),
    /// venue parts last. Compared on every update, so a renamed person or
    /// venue re-extracts the documents that cite it.
    fn search_names(&self, prof: &ProfileCtx, p: &P1) -> Vec<String> {
        let mut out: Vec<String> = texts(p, "author").iter().filter_map(|a| self.search_name(prof, a)).collect();
        if let Some(v) = meta_text(p, "venue") {
            let eid = EntryId::new(&v);
            out.extend(self.search_name(prof, &v));
            if prof.is_visible(&eid)
                && let Some(n) = self.slots.get(&eid).and_then(|s| s.p1()).and_then(|vp| meta_text(&vp, "name"))
                && out.last() != Some(&n)
            {
                out.push(n);
            }
        }
        out
    }

    fn search_doc(&self, prof: &ProfileCtx, id: &EntryId, p: &P1, names: &[String]) -> Option<Doc> {
        let kind = p.info.kind.as_ref().map(|k| k.as_str().to_string()).unwrap_or_else(|| "note".into());
        let cfg = &self.config.search;
        if cfg.exclude_kinds.contains(&kind) {
            return None;
        }
        let tags = texts(p, "tag");
        if tags.iter().any(|t| cfg.exclude_tags.contains(t)) {
            return None;
        }
        let url = self.url_of(prof, id, false)?;
        let date =
            p.facts.iter().find(|f| f.relation.as_str() == "date").and_then(|f| f.args.get(1)).map(|t| match t {
                Term::Date(d) => d.to_string(),
                Term::DateTime(d) => d.to_string(),
                other => other.as_text().map(str::to_string).unwrap_or_else(|| other.to_string()),
            });
        let title = p.info.title.as_ref().map(|t| t.plain_text()).unwrap_or_default();
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = helia_search::extract::extract(&p.module.body);
        let n_authors =
            texts(p, "author").iter().filter(|a| self.search_name(prof, a).is_some()).count().min(names.len());
        Some(Doc {
            id: id.to_string(),
            title,
            kind,
            tags,
            authors: names[..n_authors].to_vec(),
            venue: names[n_authors..].to_vec(),
            date,
            url,
            headings: text.headings,
            body: text.body,
            math: text.math.into_iter().map(|(src, block)| self.search_formula(src, block)).collect(),
        })
    }

    /// A formula of a search document with the MathML its page shows, when
    /// the extern cache has it (the page was rendered first; search never
    /// runs an extern).
    fn search_formula(&self, src: String, block: bool) -> helia_search::Formula {
        let html = match self.runner.cached(&helia_core::ExternRequest::typst_math_mathml(&src, block)) {
            Some(helia_core::ExternResult::Html(h)) if h.starts_with("<math") => Some(h.to_string()),
            _ => None,
        };
        helia_search::Formula { src, block, html }
    }

    fn search_key(&self) -> Hash {
        h(&(&self.config.search, self.config.build.pretty_urls))
    }

    /// Bring the profile's index up to date (logging what re-ran) and hand
    /// it to `f`.
    pub(crate) fn with_search_index<R>(&self, prof: &ProfileCtx, f: impl FnOnce(&Index) -> R) -> R {
        let key = self.search_key();
        let mut all = self.search_state.lock();
        let st = all.entry(prof.name.clone()).or_default();
        if st.key != Some(key) {
            *st = SearchState { key: Some(key), ..Default::default() };
        }
        let mut ids: Vec<&EntryId> = prof.visible.iter().collect();
        ids.sort();
        let mut docs = Vec::with_capacity(ids.len());
        // Unchanged while the entry's first pass and those of the entries
        // its names come from are (pointer-)equal, with the same visibility.
        let current = |id: &EntryId, vis: bool, p: &Option<Arc<P1>>| {
            prof.is_visible(id) == vis
                && (!vis
                    || match (self.slots.get(id).and_then(|s| s.p1()), p) {
                        (Some(a), Some(b)) => Arc::ptr_eq(&a, b),
                        (None, None) => true,
                        _ => false,
                    })
        };
        let mut live = std::collections::HashSet::with_capacity(ids.len());
        for id in ids {
            let Some(p1) = self.slots.get(id).and_then(|s| s.p1()) else { continue };
            live.insert(id);
            if let Some(m) = st.docs.get(id)
                && Arc::ptr_eq(&m.p1, &p1)
                && m.deps.iter().all(|(e, vis, p)| current(e, *vis, p))
                // a formula not rendered yet is looked up again
                && m.doc.as_ref().is_none_or(|d| d.math.iter().all(|f| f.html.is_some()))
            {
                docs.extend(m.doc.clone());
                continue;
            }
            let names = self.search_names(prof, &p1);
            let deps = texts(&p1, "author")
                .into_iter()
                .chain(meta_text(&p1, "venue"))
                .map(|a| {
                    let e = EntryId::new(&a);
                    let vis = prof.is_visible(&e);
                    let p = self.slots.get(&e).and_then(|s| s.p1());
                    (e, vis, p)
                })
                .collect();
            let doc = self.search_doc(prof, id, &p1, &names).map(Arc::new);
            if doc.is_some() {
                self.log(Event::Search(format!("doc:{id}")));
            }
            docs.extend(doc.clone());
            st.docs.insert(id.clone(), DocMemo { p1, deps, doc });
        }
        if st.docs.len() != live.len() {
            st.docs.retain(|id, _| live.contains(id));
        }
        let opts = IndexOptions {
            snippet: self.config.search.max_snippet_length.max(20),
            kind_weights: self.config.search.kind_weights.clone(),
        };
        let log = st.index.update(opts, docs);
        if log.full {
            self.log(Event::Search("index".into()));
        }
        for k in &log.shards {
            self.log(Event::Search(format!("shard:{k}")));
        }
        if log.manifest {
            self.log(Event::Search("manifest".into()));
        }
        f(&st.index)
    }

    /// Add the search files of this build to `files` (nothing when
    /// `[search] enabled = false`; files of an earlier build are then
    /// removed through the manifest).
    pub(crate) fn search_files(&self, w: &mut Writer, prof: &ProfileCtx, files: &mut Vec<(String, Arc<[u8]>)>) {
        if !self.config.search.enabled {
            return;
        }
        let read = |rel: &str, fallback: &str| -> Arc<[u8]> {
            match self.base.file(rel).and_then(|p| std::fs::read(p).ok()) {
                Some(b) => Arc::from(b),
                None => Arc::from(fallback.as_bytes()),
            }
        };
        files.push(("helia/search.js".into(), read("theme/search.js", helia_search::SEARCH_JS)));
        files.push(("helia/search.css".into(), read("theme/search.css", helia_search::SEARCH_CSS)));
        files.push(("helia/fzf.js".into(), read("theme/fzf.js", helia_search::FZF_JS)));
        // One stat for the directory instead of one per file: when the
        // manifest this state last wrote is still on disk, files whose hash
        // matches the state are kept without touching them (a removed
        // output directory falls back to per-file checks).
        let t0 = std::time::Instant::now();
        let trusted = w.state.files.contains_key("search/index.js") && w.dir.join("search/index.js").is_file();
        self.with_search_index(prof, |index| {
            for (rel, bytes, hash) in index.files() {
                if w.state.files.get(&rel) == Some(&hash) {
                    if trusted {
                        w.produced.insert(rel);
                        w.unchanged += 1;
                        continue;
                    }
                    if w.keep(&rel) {
                        continue;
                    }
                }
                files.push((rel, bytes));
            }
        });
        if let Some(st) = self.search_state.lock().get_mut(&prof.name) {
            st.last_ms = t0.elapsed().as_secs_f64() * 1e3;
        }
    }

    /// Search the entries a profile publishes (`None`: the default
    /// profile), with the same index and ranking as the site's palette.
    pub fn search(&mut self, query: &str, limit: usize, profile: Option<&str>) -> Vec<Hit> {
        self.analyze();
        let prof = self.profile_ctx(profile);
        self.with_search_index(&prof, |index| index.search(query, limit))
    }
}
