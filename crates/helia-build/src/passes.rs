//! First and second pass computations and the phase drivers.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use helia_core::{
    AssetRecord, Content, Date, Diagnostic, EntryId, EntryInfo, Fact, Hash, Label, Module, Pass, Symbol, Target, Term,
    Value, codes,
};
use helia_elab::ElabOptions;
use rayon::prelude::*;

use crate::ctx::{Ctx, ElabHost, ProfileCtx};
use crate::deps::{Dep, h, value_hash};
use crate::project::{P1, P2, Project, Slot, none_hash};
use crate::types::Event;

/// Build a first-pass memo from an elaborated module.
pub(crate) fn make_p1(f: &Project, source_hash: Hash, strict: bool, m: Module, deps: Vec<(Dep, Hash)>) -> P1 {
    let export_hashes: BTreeMap<Symbol, Hash> = m.exports.iter().map(|(k, v)| (k.clone(), value_hash(v))).collect();
    let exports_hash = h(&m.exports.keys().collect::<Vec<_>>());
    let mut kinds = BTreeMap::new();
    for v in m.exports.values() {
        if let Value::Func(func) = v
            && let helia_core::FuncRepr::Kind(spec) = &func.repr
        {
            kinds.entry(spec.name.clone()).or_insert_with(|| (spec.clone(), value_hash(&**spec)));
        }
    }
    let title = match m.meta.get("title") {
        Some(Value::Content(c)) => Some((**c).clone()),
        Some(Value::Str(s)) => Some(Content::text(&**s)),
        _ => None,
    };
    let mut labels = BTreeSet::new();
    let mut visibility = None;
    for fact in &m.facts {
        match fact.relation.as_str() {
            "label" => {
                if let Some(t) = fact.args.get(1)
                    && let Some(s) = t.as_text()
                {
                    labels.insert(Label::new(s));
                }
            }
            "visibility" => {
                if let Some(t) = fact.args.get(1) {
                    visibility = t.as_text().map(str::to_string);
                }
            }
            _ => {}
        }
    }
    let visibility = visibility.unwrap_or_else(|| f.config.project.default_visibility.clone());
    let info = EntryInfo {
        id: m.id.clone(),
        title: title.clone(),
        kind: m.kind.clone(),
        labels,
        visibility: Some(visibility.clone()),
    };
    let info_hash = h(&info);
    let title_inl =
        title.as_ref().map(|t| t.as_inlines().unwrap_or_else(|| vec![helia_core::Inline::text(t.plain_text())]));
    let byline = m.facts.iter().find(|f| f.relation.as_str() == "byline").and_then(|f| match f.args.get(1) {
        Some(Term::Content(c)) => {
            Some(c.as_inlines().unwrap_or_else(|| vec![helia_core::Inline::text(c.plain_text())]))
        }
        _ => None,
    });
    let title_hash = h(&(&title_inl, &byline));
    let facts = Arc::new(m.facts.clone());
    let facts_hash = h(&*facts);
    let diags = m.diagnostics.clone();
    P1 {
        source_hash,
        strict,
        module: Arc::new(m),
        deps,
        export_hashes,
        exports_hash,
        kinds,
        info,
        info_hash,
        title: title_inl,
        byline,
        title_hash,
        facts,
        facts_hash,
        visibility,
        diags,
    }
}

/// First-pass memo of a bibliography virtual entry.
/// Source hash of a bibliography virtual entry.
pub(crate) fn bib_source_hash(m: &Module) -> Hash {
    h(&(&m.facts, &m.body, &m.meta))
}

pub(crate) fn bib_p1(f: &Project, m: &Module) -> P1 {
    let source_hash = bib_source_hash(m);
    make_p1(f, source_hash, false, m.clone(), vec![])
}

/// Second-pass memo of a bibliography virtual entry.
pub(crate) fn bib_p2(m: &Module, p1: &P1) -> P2 {
    let page = Arc::new(m.page.clone().unwrap_or_else(|| m.body.clone()));
    let transcluded = Arc::new(m.transcluded.clone().unwrap_or_else(|| m.body.clone()));
    P2 {
        source_hash: p1.source_hash,
        strict: false,
        deps: vec![],
        page_hash: h(&*page),
        page,
        transcluded_hash: h(&*transcluded),
        transcluded,
        diags: vec![],
        uses_today: false,
    }
}

/// The facts of an entry's bibliography sidecar (`<id>.bib`, what a reference
/// cites; helia_external::refs::bibliography): for item n, its identity keys
/// `cites-key(entry, n, key)` (helia_core::works, joined with the `work-key`s of
/// references in base/rules.dl) and `bibliography-item(entry, n, doi, arxiv,
/// title, year)` for display ("" and 0 where unknown). An unreadable file, or
/// an item naming nothing that the aggregators (not the paper itself) listed, is
/// warned about (W-BIBLIOGRAPHY).
fn bibliography_facts(id: &EntryId, text: &str, m: &mut Module) {
    let e = Term::Entry(id.clone());
    let items = match helia_external::refs::bibliography::from_bib(text) {
        Ok(items) => items,
        Err(err) => {
            m.diagnostics.push(Diagnostic::warning(codes::W_BIBLIOGRAPHY, format!("{id}.bib: {err}")));
            return;
        }
    };
    let mut unnamed = Vec::new();
    for (n, it) in items.iter().enumerate() {
        let keys =
            helia_core::works::item_keys(None, it.doi.as_deref(), it.arxiv.as_deref(), it.title.as_deref(), it.year);
        // an item from the paper's own list is a real citation, only one that cannot be matched
        // ("Coq"); from an aggregator, the item is likely junk
        if keys.is_empty() && !it.sources.iter().any(|s| s == "paper") {
            unnamed.push((n + 1).to_string());
        }
        for k in keys {
            m.facts.push(Fact::new("cites-key", vec![e.clone(), Term::Int(n as i64), Term::str(k)]));
        }
        let s = |v: &Option<String>| Term::str(v.clone().unwrap_or_default());
        m.facts.push(Fact::new(
            "bibliography-item",
            vec![
                e.clone(),
                Term::Int(n as i64),
                s(&it.doi),
                s(&it.arxiv),
                s(&it.title),
                Term::Int(it.year.unwrap_or(0)),
            ],
        ));
    }
    if !unnamed.is_empty() {
        m.diagnostics.push(Diagnostic::warning(
            codes::W_BIBLIOGRAPHY,
            format!("{id}.bib: item(s) {} name no DOI, arXiv ID or title of three words or more", unnamed.join(", ")),
        ));
    }
    m.facts.sort();
    m.facts.dedup();
}

/// Verify or recompute an entry's first pass.
pub(crate) fn compute_p1(ctx: &Ctx, slot: &Slot) -> Arc<P1> {
    let f = ctx.f;
    if let Some(old) = slot.p1() {
        if slot.is_bib() {
            return old;
        }
        if old.source_hash == slot.source_hash && old.strict == f.strict && ctx.verify(&slot.id, false, &old.deps) {
            return old;
        }
    }
    f.log(Event::Elab1(slot.id.clone()));
    let host = ElabHost::new(ctx, slot.id.clone(), false);
    let opts = ElabOptions { strict: f.strict, ..Default::default() };
    let mut m = helia_elab::elaborate_with(&host, &slot.id, &slot.source, Pass::Facts, &opts);
    if let Some(bib) = &slot.bibliography {
        bibliography_facts(&slot.id, bib, &mut m);
    }
    let deps = host.rec.take();
    let mut p1 = make_p1(f, slot.source_hash, f.strict, m, deps);
    crate::crypt::adjust_p1(f, slot, &mut p1);
    Arc::new(p1)
}

/// Verify or recompute an entry's second pass (HTML target).
pub(crate) fn compute_p2(ctx: &Ctx, slot: &Slot) -> Arc<P2> {
    let f = ctx.f;
    if slot.is_bib() {
        return compute_bib_p2(ctx, slot);
    }
    if let Some(old) = slot.p2()
        && old.source_hash == slot.source_hash
        && old.strict == f.strict
        && ctx.verify(&slot.id, true, &old.deps)
    {
        return old;
    }
    f.log(Event::Elab2(slot.id.clone()));
    let host = ElabHost::new(ctx, slot.id.clone(), true);
    let opts = ElabOptions { strict: f.strict, check_types: false, ..Default::default() };
    let m = helia_elab::elaborate_with(&host, &slot.id, &slot.source, Pass::Render { target: Target::Html }, &opts);
    let deps = host.rec.take();
    let page = Arc::new(m.page.clone().unwrap_or_else(|| m.body.clone()));
    let transcluded = Arc::new(m.transcluded.clone().unwrap_or_else(|| m.body.clone()));
    Arc::new(P2 {
        source_hash: slot.source_hash,
        strict: f.strict,
        deps,
        page_hash: h(&*page),
        page,
        transcluded_hash: h(&*transcluded),
        transcluded,
        diags: m.diagnostics,
        uses_today: m.deps.uses_today,
    })
}

impl Project {
    /// Resolve an asset name against the asset roots, ingesting it into the
    /// store.
    pub(crate) fn resolve_asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        if name.is_empty() || name.split('/').any(|c| c == "..") {
            return Err(Diagnostic::error(codes::E_ASSET, format!("invalid asset name {name:?}")));
        }
        // `@base/NAME`: an asset shipped with the base library
        // (`base/assets/NAME`, overridable by `<root>/base/assets/NAME`).
        let candidates: Vec<camino::Utf8PathBuf> = match name.strip_prefix("@base/") {
            Some(rest) => self.base.file(&format!("assets/{rest}")).into_iter().collect(),
            None => self.config.asset_roots().into_iter().map(|r| r.join(name)).collect(),
        };
        for p in candidates {
            if p.is_file() {
                let bytes = std::fs::read(&p).map_err(|e| Diagnostic::error(codes::E_ASSET, format!("{p}: {e}")))?;
                let hash = self
                    .store
                    .put(&bytes)
                    .map_err(|e| Diagnostic::error(codes::E_ASSET, format!("storing asset {name}: {e}")))?;
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_else(|| "bin".into());
                let mime = helia_extern::runner::mime_for(&ext).to_string();
                let url = self.asset_url(&hash, &ext);
                return Ok(AssetRecord { name: name.to_string(), hash, mime, size: bytes.len() as u64, url });
            }
        }
        Err(Diagnostic::error(codes::E_ASSET, format!("no asset `{name}` under the asset roots")))
    }

    /// Output URL of an asset (root-relative for flat URLs, absolute for
    /// pretty URLs).
    pub(crate) fn asset_url(&self, hash: &Hash, ext: &str) -> String {
        format!("{}assets/{}.{}", self.site_prefix(), hash.to_hex(), ext)
    }

    /// Prefix of site-root URLs in pages: `""` for flat URLs (every page is
    /// at the root), `"/"` for pretty URLs.
    pub(crate) fn site_prefix(&self) -> &'static str {
        if self.config.build.pretty_urls { "/" } else { "" }
    }

    /// Run the first pass of every entry and bring the fact database up to
    /// date. Cheap when nothing changed.
    pub(crate) fn analyze(&mut self) {
        let today = Date::today();
        if today != self.today {
            self.today = today;
            self.revision += 1;
        }
        if self.analyzed == Some(self.revision) {
            return;
        }
        // Wrapped external pages become entries only after the first pass
        // (it tells which pages entries wrap); a changed set reruns it (the
        // entries whose links now point at wrapped pages are invalidated
        // through their `external` dependency hashes).
        for _ in 0..3 {
            {
                let ctx = Ctx::new(self, false, None);
                let mut order: Vec<&Slot> = self.slots.values().collect();
                order.sort_by_key(|s| (self.graph.level.get(&s.id).copied().unwrap_or(0), s.id.clone()));
                order.par_iter().for_each(|s| {
                    let _ = ctx.p1(&s.id);
                });
            }
            // `|` not `||`: both sets are brought up to date
            if !(self.sync_wrapped() | self.sync_tag_pages()) {
                break;
            }
        }
        self.apply_facts();
        self.caches.tocs.lock().clear();
        self.analyzed = Some(self.revision);
    }

    fn apply_facts(&mut self) {
        let mut touched = Vec::new();
        let ids: HashSet<EntryId> = self.slots.keys().cloned().collect();
        let removed: Vec<EntryId> = self.applied.keys().filter(|k| !ids.contains(*k)).cloned().collect();
        for id in removed {
            if let Some((_, old)) = self.applied.remove(&id) {
                self.diff_facts(&old, &[]);
                touched.push(id);
            }
        }
        // Task and clock relations derived from metadata (crate::tasks).
        let offset = self.time_config().default_offset();
        let updates: Vec<(EntryId, Hash, Arc<Vec<Fact>>)> = self
            .slots
            .values()
            .filter_map(|s| {
                s.p1().map(|p| match crate::tasks::derive_facts(&s.id, &p.module.meta, &p.facts, offset) {
                    Some(v) => {
                        let dbg = format!("{v:?}");
                        let h = Hash::of_parts([&p.facts_hash.as_bytes()[..], dbg.as_bytes()]);
                        (s.id.clone(), h, Arc::new(v))
                    }
                    None => (s.id.clone(), p.facts_hash, p.facts.clone()),
                })
            })
            .collect();
        for (id, hh, facts) in updates {
            match self.applied.get(&id) {
                Some((old_h, _)) if *old_h == hh => {}
                other => {
                    let old = other.map(|(_, f)| f.clone()).unwrap_or_default();
                    self.diff_facts(&old, &facts);
                    self.applied.insert(id.clone(), (hh, facts));
                    touched.push(id);
                }
            }
        }
        for id in touched {
            self.log(Event::Facts(id));
        }
    }

    /// Apply one entry's fact change with reference counts (two entries may
    /// emit the same fact).
    fn diff_facts(&mut self, old: &[Fact], new: &[Fact]) {
        let old_set: HashSet<&Fact> = old.iter().collect();
        let new_set: HashSet<&Fact> = new.iter().collect();
        for f in old_set.difference(&new_set) {
            if let Some(n) = self.fact_refs.get_mut(*f) {
                *n -= 1;
                if *n == 0 {
                    self.fact_refs.remove(*f);
                    self.facts.remove(f);
                }
            }
        }
        for f in new_set.difference(&old_set) {
            let n = self.fact_refs.entry((*f).clone()).or_insert(0);
            *n += 1;
            if *n == 1 {
                self.facts.insert((*f).clone());
            }
        }
    }

    /// The profile context for a build: the entries written under it.
    pub(crate) fn profile_ctx(&self, name: Option<&str>) -> ProfileCtx {
        let (name, profile) = self.config.profile(name);
        let allowed: HashSet<&str> = profile.visibilities.iter().map(String::as_str).collect();
        let visible = self
            .slots
            .values()
            .filter(|s| !s.is_base())
            .filter(|s| !self.crypt.is_locked_slot(s))
            .filter(|s| s.p1().is_some_and(|p| allowed.contains(p.visibility.as_str())))
            .map(|s| s.id.clone())
            .collect();
        ProfileCtx { view_key: name.clone(), name, profile, visible }
    }

    /// Second pass for `ids` (in parallel).
    pub(crate) fn run_pass2(&self, ids: &[EntryId], prof: &ProfileCtx) {
        self.run_pass2_with(ids, prof, false)
    }

    /// [`Project::run_pass2`]; with `warm`, the derived relations of the
    /// registered rule sets are evaluated first (see [`Project::warm_derived`]).
    pub(crate) fn run_pass2_with(&self, ids: &[EntryId], prof: &ProfileCtx, warm: bool) {
        let ctx = Ctx::new(self, true, Some(prof));
        if warm {
            self.warm_derived(ctx.store());
        }
        ids.par_iter().for_each(|id| {
            if let Some(slot) = self.slots.get(id) {
                let p = compute_p2(&ctx, slot);
                *slot.p2.lock() = Some(p);
            }
        });
    }

    /// Entries transcluded by `id`, transitively (from the facts).
    pub(crate) fn transclusion_closure(&self, id: &EntryId) -> Vec<EntryId> {
        let mut out = BTreeSet::new();
        let mut stack = vec![id.clone()];
        while let Some(e) = stack.pop() {
            let Some(p) = self.slots.get(&e).and_then(|s| s.p1()) else { continue };
            for f in p.facts.iter() {
                if f.relation.as_str() == "transclude"
                    && let Some(Term::Entry(c)) = f.args.get(1)
                    && out.insert(c.clone())
                {
                    stack.push(c.clone());
                }
            }
        }
        out.into_iter().collect()
    }
}

/// Hash of "nothing" (re-exported for sibling modules).
#[allow(dead_code)]
pub(crate) fn nothing() -> Hash {
    none_hash()
}

impl Project {
    /// Evaluate every derived relation of the registered rule sets once, so
    /// the engine's derived-relation cache is warm before the parallel
    /// second pass (otherwise every worker thread that misses the cache
    /// recomputes e.g. `related` at the same time). `store` is the fact
    /// view of the profile being built; relations are warmed in parallel.
    pub(crate) fn warm_derived(&self, store: &helia_datalog::FactStore) {
        let rels: Vec<Symbol> = self.engine.derived_relations().into_iter().collect();
        rels.par_iter().for_each(|rel| {
            let _ = self.engine.warm(store, std::iter::once(rel), self.today);
        });
    }
}

/// Second pass of a bibliography virtual entry: the `reference` kind's
/// layouts applied to the formatted reference (so the page has the base
/// furniture, including backlinks: "what cites this paper").
fn compute_bib_p2(ctx: &Ctx, slot: &Slot) -> Arc<P2> {
    let f = ctx.f;
    let Some(p1) = slot.p1() else {
        return Arc::new(bib_p2(&Module::default(), &make_p1(f, slot.source_hash, false, Module::default(), vec![])));
    };
    if let Some(old) = slot.p2()
        && old.source_hash == slot.source_hash
        && ctx.verify(&slot.id, true, &old.deps)
    {
        return old;
    }
    f.log(Event::Elab2(slot.id.clone()));
    let host = ElabHost::new(ctx, slot.id.clone(), true);
    let m = &p1.module;
    let body = Content::Block(m.body.clone().into_blocks());
    let spec = helia_core::Host::kind(&host, &Symbol::new("reference"));
    let toc = helia_core::Host::toc(&host, &slot.id);
    let meta: helia_core::Dict = m.meta.iter().map(|(k, v)| (Arc::from(k.as_str()), v.clone())).collect();
    let mut r = helia_core::Record::new();
    r.insert(Symbol::new("id"), Value::str(slot.id.as_str()));
    r.insert(Symbol::new("kind"), Value::str("reference"));
    r.insert(Symbol::new("title"), p1.info.title.clone().map(Value::content).unwrap_or(Value::None));
    r.insert(Symbol::new("meta"), Value::Dict(Arc::new(meta)));
    r.insert(Symbol::new("path"), Value::None);
    r.insert(Symbol::new("toc"), toc_value(&toc, &slot.id));
    let entry = Value::Record(Arc::new(r));
    let mut diags = Vec::new();
    let mut apply = |layout: &Value| -> Option<Content> {
        let args = helia_core::Args { pos: vec![entry.clone(), Value::content(body.clone())], ..Default::default() };
        match helia_elab::call_func(&host, layout, args, Pass::Render { target: Target::Html }) {
            Ok(Value::Content(c)) => Some((*c).clone()),
            Ok(Value::None) => Some(Content::empty()),
            Ok(other) => {
                diags.push(Diagnostic::error(codes::E_TYPE, format!("layout of kind `reference` returned {other:?}")));
                None
            }
            Err(d) => {
                diags.push(d);
                None
            }
        }
    };
    let fallback = bib_p2(m, &p1);
    let (page, transcluded) = match &spec {
        Some(k) if k.layouts.page != Value::None => {
            let page = apply(&k.layouts.page).unwrap_or_else(|| (*fallback.page).clone());
            let tr = match &k.layouts.transcluded {
                Some(t) => apply(t).unwrap_or_else(|| (*fallback.transcluded).clone()),
                None => body.clone(),
            };
            (page, tr)
        }
        _ => ((*fallback.page).clone(), (*fallback.transcluded).clone()),
    };
    let page = Arc::new(page);
    let transcluded = Arc::new(transcluded);
    Arc::new(P2 {
        source_hash: slot.source_hash,
        strict: false,
        deps: host.rec.take(),
        page_hash: h(&*page),
        page,
        transcluded_hash: h(&*transcluded),
        transcluded,
        diags,
        uses_today: false,
    })
}

fn toc_value(items: &[helia_core::TocItem], page: &EntryId) -> Value {
    Value::array(items.iter().map(|t| {
        Value::dict([
            (Arc::from("entry"), Value::str(t.entry.as_str())),
            (Arc::from("label"), t.label.as_ref().map(|l| Value::str(l.as_str())).unwrap_or(Value::None)),
            (Arc::from("level"), Value::Int(t.level as i64)),
            (Arc::from("title"), Value::content(t.title.clone())),
            (Arc::from("anchor"), Value::str(t.anchor(page))),
            (Arc::from("children"), toc_value(&t.children, page)),
        ])
    }))
}
