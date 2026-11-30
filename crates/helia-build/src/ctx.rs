//! The per-build context: the first-pass scheduler, the functions that
//! compute the current value (and hash) of every dependency key, and the
//! [`Host`] implementation handed to the elaborator.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::ThreadId;

use helia_core::config::Profile;
use helia_core::{
    AssetRecord, Block, CaptureRecord, CaptureRequest, Content, Date, Diagnostic, EntryId, EntryInfo, ExternRequest,
    ExternResult, FormattedCitations, Hash, Host, KindSpec, Rows, Shape, Symbol, TocItem, Value, codes,
};
use parking_lot::{Condvar, Mutex};

use crate::deps::{Dep, Recorder, ReqKey, h};
use crate::project::{P1, Project, QueryMemo, none_hash};

/// The profile a phase renders for.
pub(crate) struct ProfileCtx {
    pub name: String,
    pub profile: Profile,
    /// Entries written under this profile.
    pub visible: HashSet<EntryId>,
    /// Key of the fact view queries use (see `views.rs`); normally `name`.
    pub view_key: String,
}

impl ProfileCtx {
    pub fn is_visible(&self, id: &EntryId) -> bool {
        self.visible.contains(id)
    }
}

/// A dynamic dependency cycle was found while waiting for an entry.
#[derive(Debug)]
pub(crate) struct CycleErr;

enum St {
    InProgress(ThreadId),
    Done,
}

#[derive(Default)]
struct Table {
    st: HashMap<EntryId, St>,
    waiting: HashMap<ThreadId, EntryId>,
}

/// Demand-driven, parallel first-pass scheduler: each entry's first pass is
/// verified or recomputed exactly once per build; a thread needing an entry
/// another thread is computing waits for it, unless waiting would close a
/// cycle (reported as [`CycleErr`]).
#[derive(Default)]
pub(crate) struct P1Sched {
    table: Mutex<Table>,
    cv: Condvar,
}

impl P1Sched {
    fn ensure(&self, id: &EntryId, compute: impl FnOnce()) -> Result<(), CycleErr> {
        let me = std::thread::current().id();
        let mut t = self.table.lock();
        loop {
            match t.st.get(id) {
                Some(St::Done) => return Ok(()),
                Some(St::InProgress(o)) if *o == me => return Err(CycleErr),
                Some(St::InProgress(o)) => {
                    // Would waiting close a cycle of waits?
                    let mut owner = *o;
                    let mut guard = 0;
                    while let Some(e) = t.waiting.get(&owner) {
                        match t.st.get(e) {
                            Some(St::InProgress(o2)) => {
                                if *o2 == me {
                                    return Err(CycleErr);
                                }
                                owner = *o2;
                            }
                            _ => break,
                        }
                        guard += 1;
                        if guard > 100_000 {
                            break;
                        }
                    }
                    t.waiting.insert(me, id.clone());
                    self.cv.wait(&mut t);
                    t.waiting.remove(&me);
                }
                None => {
                    t.st.insert(id.clone(), St::InProgress(me));
                    break;
                }
            }
        }
        drop(t);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(compute));
        let mut t = self.table.lock();
        t.st.insert(id.clone(), St::Done);
        drop(t);
        self.cv.notify_all();
        if let Err(p) = r {
            std::panic::resume_unwind(p);
        }
        Ok(())
    }
}

/// Everything a build phase needs, shared by the worker threads.
pub(crate) struct Ctx<'a> {
    pub f: &'a Project,
    pub sched: P1Sched,
    /// All first passes are done (second-pass and render phases).
    pub two: bool,
    pub prof: Option<&'a ProfileCtx>,
    /// The profile's fact view (`None`: the global store).
    pub view: Option<Arc<helia_datalog::FactStore>>,
}

pub(crate) fn err_hash(d: &Diagnostic) -> Hash {
    h(&("err", &d.code, &d.message))
}

fn ok_hash(key: &Hash) -> Hash {
    h(&("ok", key))
}

impl<'a> Ctx<'a> {
    pub fn new(f: &'a Project, two: bool, prof: Option<&'a ProfileCtx>) -> Self {
        let view = prof.and_then(|p| f.fact_view(p));
        Ctx { f, sched: P1Sched::default(), two, prof, view }
    }

    /// The facts queries see: the profile's view, or every fact.
    pub fn store(&self) -> &helia_datalog::FactStore {
        self.view.as_deref().unwrap_or(&self.f.facts)
    }

    /// The (verified or recomputed) first pass of an entry. `Ok(None)` if
    /// the entry does not exist; `Err` on a dynamic cycle.
    pub fn p1(&self, id: &EntryId) -> Result<Option<Arc<P1>>, CycleErr> {
        let Some(slot) = self.f.slots.get(id) else { return Ok(None) };
        if self.two {
            return Ok(slot.p1());
        }
        self.sched.ensure(id, || {
            let p = crate::passes::compute_p1(self, slot);
            *slot.p1.lock() = Some(p);
        })?;
        Ok(slot.p1())
    }

    // ------------------------------------------------------------ values

    pub fn export(&self, me: &EntryId, target: &EntryId, name: &Symbol) -> (Result<Value, Diagnostic>, Hash) {
        if let Some(d) = self.f.crypt_import_block(me, target) {
            let hh = err_hash(&d);
            return (Err(d), hh);
        }
        if self.f.slots.contains_key(target) && self.f.graph.cyclic(me, target) {
            let d = Diagnostic::error(
                codes::E_IMPORT_CYCLE,
                format!("import cycle: {}", self.f.graph.cycle_path(me, target)),
            );
            let hh = err_hash(&d);
            return (Err(d), hh);
        }
        let r = match self.p1(target) {
            Err(CycleErr) => Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through `{target}`"))),
            Ok(None) => Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{target}` to import from"))),
            Ok(Some(p)) => match (p.module.exports.get(name), p.export_hashes.get(name)) {
                (Some(v), Some(hh)) => return (Ok(v.clone()), *hh),
                _ => Err(Diagnostic::error(codes::E_IMPORT, format!("entry `{target}` does not export `{name}`"))),
            },
        };
        let hh = r.as_ref().err().map(err_hash).unwrap_or_else(none_hash);
        (r, hh)
    }

    pub fn exports(&self, me: &EntryId, target: &EntryId) -> (Result<Vec<Symbol>, Diagnostic>, Hash) {
        if let Some(d) = self.f.crypt_import_block(me, target) {
            let hh = err_hash(&d);
            return (Err(d), hh);
        }
        if self.f.slots.contains_key(target) && self.f.graph.cyclic(me, target) {
            let d = Diagnostic::error(
                codes::E_IMPORT_CYCLE,
                format!("import cycle: {}", self.f.graph.cycle_path(me, target)),
            );
            let hh = err_hash(&d);
            return (Err(d), hh);
        }
        let r = match self.p1(target) {
            Err(CycleErr) => Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through `{target}`"))),
            Ok(None) => Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{target}` to import from"))),
            Ok(Some(p)) => return (Ok(p.module.exports.keys().cloned().collect()), p.exports_hash),
        };
        let hh = r.as_ref().err().map(err_hash).unwrap_or_else(none_hash);
        (r, hh)
    }

    pub fn kind(&self, me: &EntryId, name: &Symbol) -> (Option<Arc<KindSpec>>, Hash) {
        let Some(decl) = self.f.graph.kind_declarers.get(name) else { return (None, none_hash()) };
        if decl == me || self.f.graph.cyclic(me, decl) {
            return (None, h(&("kind-self", name)));
        }
        match self.p1(decl) {
            Ok(Some(p)) => match p.kinds.get(name) {
                Some((spec, hh)) => (Some(spec.clone()), *hh),
                None => (None, none_hash()),
            },
            Err(CycleErr) => (None, h(&("kind-cycle", name))),
            Ok(None) => (None, none_hash()),
        }
    }

    /// First-pass view of another entry: existence and whether it is a
    /// reference (from the prescan), never its elaboration.
    pub fn info1(&self, target: &EntryId) -> (Option<EntryInfo>, Hash) {
        match self.f.slots.get(target) {
            None => (None, none_hash()),
            Some(s) => {
                let is_ref = s.prescan.shows_reference || s.is_bib();
                let info = EntryInfo {
                    id: target.clone(),
                    kind: is_ref.then(|| Symbol::new("reference")),
                    ..Default::default()
                };
                (Some(info), h(&("info1", is_ref)))
            }
        }
    }

    pub fn info(&self, target: &EntryId) -> (Option<EntryInfo>, Hash) {
        match self.f.slots.get(target).and_then(|s| s.p1()) {
            None => (None, none_hash()),
            Some(p) => (Some(p.info.clone()), p.info_hash),
        }
    }

    pub fn toc(&self, id: &EntryId) -> (Arc<Vec<TocItem>>, Hash) {
        let key = (self.prof.map(|p| p.view_key.clone()).unwrap_or_default(), id.clone());
        if let Some(t) = self.f.caches.tocs.lock().get(&key) {
            return t.clone();
        }
        let mut visited = BTreeSet::new();
        let items = Arc::new(self.toc_items(id, 0, &mut visited));
        let hh = h(&*items);
        self.f.caches.tocs.lock().insert(key, (items.clone(), hh));
        (items, hh)
    }

    /// Labelled headings and transcluded entries of `id`, in document
    /// order, nested by level.
    fn toc_items(&self, id: &EntryId, base: u8, visited: &mut BTreeSet<EntryId>) -> Vec<TocItem> {
        let Some(p) = self.f.slots.get(id).and_then(|s| s.p1()) else { return vec![] };
        if !visited.insert(id.clone()) {
            return vec![];
        }
        let mut flat = Vec::new();
        if let Content::Block(blocks) = &p.module.body {
            self.collect_toc(id, blocks, base, visited, &mut flat);
        }
        visited.remove(id);
        let mut out = Vec::new();
        for it in flat {
            insert_toc(&mut out, it);
        }
        out
    }

    fn collect_toc(
        &self,
        id: &EntryId,
        blocks: &[Block],
        base: u8,
        visited: &mut BTreeSet<EntryId>,
        out: &mut Vec<TocItem>,
    ) {
        for b in blocks {
            match b {
                Block::Labelled { label, body } => {
                    if let Block::Heading { level, body: title, .. } = &**body {
                        out.push(TocItem {
                            entry: id.clone(),
                            label: Some(label.clone()),
                            level: base.saturating_add(*level),
                            title: Content::Inline(title.clone()),
                            children: vec![],
                        });
                    } else {
                        self.collect_toc(id, std::slice::from_ref(&**body), base, visited, out);
                    }
                }
                Block::Transclude { id: child, opts } => {
                    if !self.prof.is_none_or(|p| p.is_visible(child)) {
                        continue;
                    }
                    let level = opts.level.unwrap_or(base.saturating_add(1)).max(1);
                    let title = match &opts.title {
                        helia_core::TitleOpt::Custom(t) => Content::Inline(t.clone()),
                        _ => self
                            .f
                            .slots
                            .get(child)
                            .and_then(|s| s.p1())
                            .and_then(|p| p.info.title.clone())
                            .unwrap_or_else(|| Content::text(child.as_str())),
                    };
                    let children = self.toc_items(child, level, visited);
                    out.push(TocItem { entry: child.clone(), label: None, level, title, children });
                }
                Block::Group { body: Content::Block(inner), .. } => self.collect_toc(id, inner, base, visited, out),
                _ => {}
            }
        }
    }

    pub fn query(&self, program: &str, shape: Option<&Shape>) -> (Result<Rows, Diagnostic>, Hash) {
        let (r, hh) = self.query_shared(program, shape);
        ((*r).clone(), hh)
    }

    /// [`Ctx::query`] without copying the memoized rows (dependency checks
    /// only need the hash).
    pub fn query_shared(&self, program: &str, shape: Option<&Shape>) -> (Arc<Result<Rows, Diagnostic>>, Hash) {
        let f = self.f;
        let cached = f.caches.programs.read().get(program).cloned();
        let prog = match cached {
            Some(p) => p,
            None => {
                let p = helia_datalog::parse(program).map(Arc::new);
                f.caches.programs.write().insert(Arc::from(program), p.clone());
                p
            }
        };
        let prog = match prog {
            Ok(p) => p,
            Err(d) => {
                let hh = err_hash(&d);
                return (Arc::new(Err(d)), hh);
            }
        };
        let key0 = f.engine.memo_key_parsed(self.store(), &prog, f.today);
        let key = Hash::of_parts([key0.as_bytes().as_slice(), h(&shape).as_bytes().as_slice()]);
        let generation = f.caches.query_gen.load(Ordering::Relaxed);
        let hit = f.caches.queries.shard(&key).read().get(&key).map(|m| {
            m.used.store(generation, Ordering::Relaxed);
            (m.rows.clone(), m.hash)
        });
        if let Some(hit) = hit {
            return hit;
        }
        f.log(crate::types::Event::Query(program.to_string()));
        let r = f.engine.run_parsed(self.store(), &prog, shape, f.today);
        let hh = match &r {
            // Only compared with hashes of this process's results.
            Ok(rows) => helia_core::hash::hash_in_memory(rows),
            Err(d) => err_hash(d),
        };
        let r = Arc::new(r);
        let memo = QueryMemo { rows: r.clone(), hash: hh, used: AtomicU64::new(generation) };
        f.caches.queries.shard(&key).write().insert(key, memo);
        (r, hh)
    }

    pub fn data_extern(&self, req: &ExternRequest) -> (Result<ExternResult, Diagnostic>, Hash) {
        if helia_external::is_external(req) {
            // External sources: snapshots from the store (never the network);
            // the hash follows the snapshot, so a refresh invalidates readers.
            return self.f.external.resolve_hashed(req);
        }
        if let Some((Ok(r), _)) = self.f.caches.externs.lock().get(&req.key) {
            return (Ok(r.clone()), ok_hash(&req.key));
        }
        match self.f.runner.run(req) {
            Ok(r) => {
                let hh = h(&Some(Ok::<_, String>(r.clone())));
                self.f.caches.externs.lock().insert(req.key, (Ok(r.clone()), hh));
                (Ok(r), ok_hash(&req.key))
            }
            Err(d) => {
                let hh = h(&("fail", &req.key, &d.message));
                (Err(d), hh)
            }
        }
    }

    fn data_extern_current(&self, req: &ExternRequest) -> Hash {
        if helia_external::is_external(req) {
            return self.f.external.current_hash(req);
        }
        if matches!(self.f.caches.externs.lock().get(&req.key), Some((Ok(_), _))) || self.f.runner.cached(req).is_some()
        {
            ok_hash(&req.key)
        } else {
            h(&("retry", &req.key))
        }
    }

    pub fn capture_fp(&self, req: &CaptureRequest) -> Hash {
        if let Some(hh) = self.f.caches.captures.lock().get(req) {
            return *hh;
        }
        let hh = match self.f.capturer.fingerprint(req) {
            // B-19: the record's `url` comes from `[captures] forge-url`, so an
            // edit to that section changes the fingerprint (resident projects).
            Ok(x) => h(&(x, &self.f.config.captures)),
            Err(d) => err_hash(&d),
        };
        self.f.caches.captures.lock().insert(req.clone(), hh);
        hh
    }

    pub fn capture(&self, req: &CaptureRequest) -> (Result<CaptureRecord, Diagnostic>, Hash) {
        let r = self.f.capturer.resolve(req);
        let watch = self.f.capturer.watch_paths(req);
        self.f.capture_watch.lock().insert(req.clone(), watch);
        (r, self.capture_fp(req))
    }

    pub fn asset(&self, name: &str) -> (Result<AssetRecord, Diagnostic>, Hash) {
        let key: Arc<str> = Arc::from(name.trim_start_matches('/'));
        let cached = self.f.caches.assets.lock().get(&key).cloned();
        let r = match cached {
            Some(r) => r,
            None => {
                let r = self.f.resolve_asset(&key);
                self.f.caches.assets.lock().insert(key, r.clone());
                r
            }
        };
        let hh = match &r {
            Ok(rec) => h(rec),
            Err(d) => err_hash(d),
        };
        (r, hh)
    }

    pub fn setting(&self, key: &str, pass2: bool) -> (Option<Value>, Hash) {
        let c = &self.f.config;
        let v = match key {
            "default-visibility" => Some(Value::str(&c.project.default_visibility)),
            // every level an entry may declare: the built-in ones and `[visibilities]`
            "visibility-levels" => Some(Value::array(c.visibility_levels().iter().map(Value::str))),
            "allow-html" if pass2 => self.prof.map(|p| Value::Bool(p.profile.allow_html)),
            "base-url" => c.project.base_url.as_deref().map(Value::str),
            "citation-style" => Some(Value::str(&c.project.citation_style)),
            "id-prefix" => Some(Value::str(&c.project.id_prefix)),
            "author" => c.project.author.as_deref().map(Value::str),
            // `[theme] site-name` and `nav`, for layouts that draw their own
            // masthead: nav items as `(entry: id)` or `(label:, url:)`.
            "site-name" => c.theme.site_name.as_deref().map(Value::str),
            "nav" => Some(Value::array(c.theme.nav.iter().map(|item| match item {
                helia_core::config::NavItem::Entry(id) => Value::dict([(Arc::from("entry"), Value::str(id))]),
                helia_core::config::NavItem::Link { label, url } => {
                    Value::dict([(Arc::from("label"), Value::str(label)), (Arc::from("url"), Value::str(url))])
                }
            }))),
            "pretty-urls" => Some(Value::Bool(c.build.pretty_urls)),
            "profile" if pass2 => self.prof.map(|p| Value::str(&p.name)),
            "withhold-assets" if pass2 => {
                self.prof.map(|p| Value::array(p.profile.withhold_assets.iter().map(Value::str)))
            }
            "publish-assets" if pass2 => {
                self.prof.map(|p| Value::array(p.profile.publish_assets.iter().map(Value::str)))
            }
            "withheld-assets" if pass2 => self.prof.map(|p| {
                // A hash is withheld when no name it is published under is.
                let cache = self.f.caches.assets.lock();
                let published: std::collections::HashSet<String> = cache
                    .iter()
                    .filter_map(|(n, r)| r.as_ref().ok().filter(|_| !p.profile.withholds(n)).map(|a| a.hash.to_hex()))
                    .collect();
                let mut hs: Vec<String> = cache
                    .iter()
                    .filter_map(|(n, r)| r.as_ref().ok().filter(|_| p.profile.withholds(n)).map(|a| a.hash.to_hex()))
                    .filter(|h| !published.contains(h))
                    .collect();
                hs.sort();
                hs.dedup();
                Value::array(hs.into_iter().map(Value::str))
            }),
            "contact-email" => self.f.actions_config().contact_email.map(|e| Value::str(&e)),
            "graph-neighborhood" => self.f.graph_setting(),
            _ => self.f.link_setting(key),
        };
        let hh = h(&v);
        (v, hh)
    }

    pub fn entry_path(&self, id: &EntryId) -> (Option<String>, Hash) {
        let p = self.f.slots.get(id).and_then(|s| s.rel_path().map(str::to_string));
        let hh = h(&p);
        (p, hh)
    }

    pub fn today(&self) -> (Date, Hash) {
        (self.f.today, h(&self.f.today))
    }

    fn citations_hash(&self, keys: &[EntryId], style: Option<&str>) -> Hash {
        let s = style.unwrap_or(&self.f.config.project.citation_style);
        let titles: Vec<Hash> = keys
            .iter()
            .map(|k| self.f.slots.get(k).and_then(|s| s.p1()).map(|p| p.title_hash).unwrap_or_else(none_hash))
            .collect();
        h(&("cite", &self.f.bib_hash, keys, s, titles))
    }

    pub fn citations(&self, keys: &[EntryId], style: Option<&str>) -> (Result<FormattedCitations, Diagnostic>, Hash) {
        let hh = self.citations_hash(keys, style);
        let s = style.unwrap_or(&self.f.config.project.citation_style);
        let r = match &self.f.bib {
            Some(b) if keys.iter().all(|k| b.contains(k.as_str())) => b.format(keys, s),
            _ => Ok(FormattedCitations {
                labels: keys.iter().enumerate().map(|(i, k)| (k.clone(), format!("[{}]", i + 1))).collect(),
                references: keys
                    .iter()
                    .map(|k| {
                        let t = self
                            .f
                            .slots
                            .get(k)
                            .and_then(|s| s.p1())
                            .and_then(|p| p.info.title.clone())
                            .unwrap_or_else(|| Content::text(k.as_str()));
                        (k.clone(), t)
                    })
                    .collect(),
            }),
        };
        (r, hh)
    }

    pub fn read_entry(&self, id: &EntryId) -> (Option<Arc<str>>, Hash) {
        match self.f.slots.get(id) {
            Some(s) => (Some(s.source.clone()), s.source_hash),
            None => (None, none_hash()),
        }
    }

    /// The current hash of a dependency key (for verification).
    pub fn dep_current(&self, me: &EntryId, pass2: bool, dep: &Dep) -> Hash {
        match dep {
            Dep::Export(t, n) => self.export(me, t, n).1,
            Dep::Exports(t) => self.exports(me, t).1,
            Dep::Kind(n) => self.kind(me, n).1,
            Dep::Info1(t) => self.info1(t).1,
            Dep::Info(t) => self.info(t).1,
            Dep::Toc(t) => self.toc(t).1,
            Dep::Query(p, s) => self.query_shared(p, s.as_ref()).1,
            Dep::DataExtern(r) => self.data_extern_current(&r.0),
            Dep::Capture(req) => self.capture_fp(req),
            Dep::Asset(n) => self.asset(n).1,
            Dep::Setting(k) => self.setting(k, pass2).1,
            Dep::EntryPath(t) => self.entry_path(t).1,
            Dep::Today => self.today().1,
            Dep::Citations(k, s) => self.citations_hash(k, s.as_deref()),
            Dep::ReadEntry(t) => self.read_entry(t).1,
        }
    }

    /// Are all recorded dependencies unchanged?
    pub fn verify(&self, me: &EntryId, pass2: bool, deps: &[(Dep, Hash)]) -> bool {
        deps.iter().all(|(d, hh)| self.dep_current(me, pass2, d) == *hh)
    }
}

fn insert_toc(list: &mut Vec<TocItem>, it: TocItem) {
    if let Some(last) = list.last_mut()
        && last.label.is_some()
        && last.entry == it.entry
        && last.level < it.level
    {
        insert_toc(&mut last.children, it);
        return;
    }
    list.push(it);
}

/// The [`Host`] the elaborator sees: every call is answered from the build
/// state and recorded as a dependency.
pub(crate) struct ElabHost<'c, 'a> {
    pub ctx: &'c Ctx<'a>,
    pub me: EntryId,
    pub pass2: bool,
    pub rec: Recorder<Dep>,
}

impl<'c, 'a> ElabHost<'c, 'a> {
    pub fn new(ctx: &'c Ctx<'a>, me: EntryId, pass2: bool) -> Self {
        ElabHost { ctx, me, pass2, rec: Recorder::new() }
    }
}

impl Host for ElabHost<'_, '_> {
    fn visibility_conflict(&self, from: &str, to: &EntryId) -> Option<(String, String)> {
        let slot = self.ctx.f.slots.get(to)?;
        if slot.is_base() || slot.is_bib() {
            return None;
        }
        let info = self.entry_info(to)?;
        let theirs = info.visibility?;
        let writes = |p: &helia_core::config::Profile, v: &str| p.visibilities.iter().any(|x| x == v);
        self.ctx
            .f
            .config
            .profiles
            .iter()
            .find(|(_, p)| writes(p, from) && !writes(p, &theirs))
            .map(|(name, _)| (name.clone(), theirs.clone()))
    }

    fn read_entry(&self, id: &EntryId) -> Option<Arc<str>> {
        let (v, hh) = self.ctx.read_entry(id);
        self.rec.record(Dep::ReadEntry(id.clone()), hh);
        if self.ctx.f.crypt_import_block(&self.me, id).is_some() {
            return None;
        }
        v
    }

    fn resolve_import(&self, id: &EntryId, name: &Symbol) -> Result<Value, Diagnostic> {
        let (v, hh) = self.ctx.export(&self.me, id, name);
        self.rec.record(Dep::Export(id.clone(), name.clone()), hh);
        v
    }

    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic> {
        let (v, hh) = self.ctx.exports(&self.me, id);
        self.rec.record(Dep::Exports(id.clone()), hh);
        v
    }

    fn query(&self, program: &str, shape: Option<&Shape>) -> Result<Rows, Diagnostic> {
        if !self.pass2 {
            return Ok(Rows::default());
        }
        let (v, hh) = self.ctx.query(program, shape);
        self.rec.record(Dep::Query(Arc::from(program), shape.cloned()), hh);
        v
    }

    fn call_extern(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        let (v, hh) = self.ctx.data_extern(req);
        self.rec.record(Dep::DataExtern(ReqKey(Arc::new(req.clone()))), hh);
        v
    }

    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        let (v, hh) = self.ctx.capture(req);
        self.rec.record(Dep::Capture(req.clone()), hh);
        v
    }

    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        let (v, hh) = self.ctx.asset(name);
        self.rec.record(Dep::Asset(Arc::from(name.trim_start_matches('/'))), hh);
        v
    }

    fn kind(&self, name: &Symbol) -> Option<Arc<KindSpec>> {
        let (v, hh) = self.ctx.kind(&self.me, name);
        self.rec.record(Dep::Kind(name.clone()), hh);
        v
    }

    fn entry_info(&self, id: &EntryId) -> Option<EntryInfo> {
        if self.pass2 {
            let (v, hh) = self.ctx.info(id);
            self.rec.record(Dep::Info(id.clone()), hh);
            v
        } else {
            let (v, hh) = self.ctx.info1(id);
            self.rec.record(Dep::Info1(id.clone()), hh);
            v
        }
    }

    fn toc(&self, id: &EntryId) -> Vec<TocItem> {
        if !self.pass2 {
            return vec![];
        }
        let (v, hh) = self.ctx.toc(id);
        self.rec.record(Dep::Toc(id.clone()), hh);
        (*v).clone()
    }

    fn today(&self) -> Date {
        let (v, hh) = self.ctx.today();
        self.rec.record(Dep::Today, hh);
        v
    }

    fn entry_path(&self, id: &EntryId) -> Option<String> {
        let (v, hh) = self.ctx.entry_path(id);
        self.rec.record(Dep::EntryPath(id.clone()), hh);
        v
    }

    fn setting(&self, key: &str) -> Option<Value> {
        let (v, hh) = self.ctx.setting(key, self.pass2);
        self.rec.record(Dep::Setting(Arc::from(key)), hh);
        v
    }

    fn format_citations(&self, keys: &[EntryId], style: Option<&str>) -> Result<FormattedCitations, Diagnostic> {
        let (v, hh) = self.ctx.citations(keys, style);
        self.rec.record(Dep::Citations(keys.to_vec(), style.map(str::to_string)), hh);
        v
    }

    fn cite_data(&self, key: &str, get: &dyn Fn(&str) -> Option<Value>) -> Option<helia_core::CiteData> {
        // A pure function of the arguments: nothing to record.
        Some(helia_extern::cite::cite_data(key, get))
    }
}
