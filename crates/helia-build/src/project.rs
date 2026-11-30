//! The resident build state: inputs (sources, configuration, bibliography,
//! rules), per-entry memo slots, caches, the fact database and the event log.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use camino::{Utf8Path, Utf8PathBuf};
use helia_capture::Capturer;
use helia_core::{
    AssetRecord, CaptureRequest, Config, Content, Date, Diagnostic, EntryId, EntryInfo, ExternRequest, ExternResult,
    Fact, Hash, Inline, KindSpec, Module, Rows, Symbol, TocItem, codes,
};
use helia_datalog::{Engine, FactStore, Program};
use helia_extern::{Bibliography, ExternRunner, RunnerConfig};
use helia_highlight::Highlighter;
use helia_store::Store;
use helia_widgets::{WidgetBundle, WidgetBundler};
use parking_lot::{Mutex, RwLock};

use crate::deps::{Dep, RDep, h};
use crate::locate::BaseDirs;
use crate::prescan::{Prescan, prescan};
use crate::types::{EntryDiagnostic, Event, Timings};

/// Maximum number of undrained events kept (the oldest half is dropped).
const MAX_EVENTS: usize = 200_000;

/// Options for [`Project::open_with`].
#[derive(Clone, Debug, Default)]
pub struct ProjectOptions {
    /// Extra directories searched for extern commands (after the project's
    /// `bin/` and the base library's `bin/`, before `PATH`).
    pub extra_bin_dirs: Vec<Utf8PathBuf>,
    /// The esbuild binary for widget bundles (default: `$HELIA_ESBUILD`, then
    /// `PATH`).
    pub esbuild: Option<Utf8PathBuf>,
}

/// Where an entry's source comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A project entry file.
    Project { path: Utf8PathBuf, rel: String },
    /// A base library entry file.
    Base { path: Utf8PathBuf },
    /// A bibliography item (virtual entry).
    Bib,
    /// A wrapped external page (virtual entry, `crate::external`).
    Wrapped,
    /// A generated tag page (virtual entry, `crate::tagpages`).
    TagPage,
}

/// First-pass memo.
pub(crate) struct P1 {
    pub source_hash: Hash,
    pub strict: bool,
    pub module: Arc<Module>,
    pub deps: Vec<(Dep, Hash)>,
    pub export_hashes: BTreeMap<Symbol, Hash>,
    pub exports_hash: Hash,
    pub kinds: BTreeMap<Symbol, (Arc<KindSpec>, Hash)>,
    pub info: EntryInfo,
    pub info_hash: Hash,
    pub title: Option<Vec<Inline>>,
    /// The kind's byline (the `byline` fact); hashed with the title.
    pub byline: Option<Vec<Inline>>,
    pub title_hash: Hash,
    pub facts: Arc<Vec<Fact>>,
    pub facts_hash: Hash,
    pub visibility: String,
    pub diags: Vec<Diagnostic>,
}

/// Second-pass memo.
pub(crate) struct P2 {
    pub source_hash: Hash,
    pub strict: bool,
    pub deps: Vec<(Dep, Hash)>,
    pub page: Arc<Content>,
    pub page_hash: Hash,
    pub transcluded: Arc<Content>,
    pub transcluded_hash: Hash,
    pub diags: Vec<Diagnostic>,
    pub uses_today: bool,
}

/// Rendered page body (per profile).
pub(crate) struct Rendered {
    pub page_hash: Hash,
    pub deps: Vec<(RDep, Hash)>,
    pub body_html: Arc<str>,
    pub body_hash: Hash,
    pub widgets: BTreeSet<Symbol>,
    pub pending: Vec<Arc<ExternRequest>>,
    pub diags: Vec<Diagnostic>,
}

/// One entry: its input and its memos.
pub(crate) struct Slot {
    pub id: EntryId,
    pub origin: Origin,
    pub source: Arc<str>,
    /// Hash of the source and of its sidecar (below): what the entry was
    /// elaborated from.
    pub source_hash: Hash,
    /// The entry's bibliography sidecar, `<id>.bib` beside `<id>.hel` (what a
    /// reference cites; helia_external::refs::bibliography).
    pub bibliography: Option<Arc<str>>,
    pub prescan: Prescan,
    pub mtime: Option<u64>,
    pub p1: Mutex<Option<Arc<P1>>>,
    pub p2: Mutex<Option<Arc<P2>>>,
    pub render: Mutex<HashMap<String, Arc<Rendered>>>,
}

impl Slot {
    pub fn is_base(&self) -> bool {
        matches!(self.origin, Origin::Base { .. })
    }
    pub fn is_bib(&self) -> bool {
        matches!(self.origin, Origin::Bib)
    }
    pub fn rel_path(&self) -> Option<&str> {
        match &self.origin {
            Origin::Project { rel, .. } => Some(rel),
            _ => None,
        }
    }
    pub fn path(&self) -> Option<&Utf8Path> {
        match &self.origin {
            Origin::Project { path, .. } | Origin::Base { path } => Some(path),
            Origin::Bib | Origin::Wrapped | Origin::TagPage => None,
        }
    }
    pub fn p1(&self) -> Option<Arc<P1>> {
        self.p1.lock().clone()
    }
    pub fn p2(&self) -> Option<Arc<P2>> {
        self.p2.lock().clone()
    }
}

/// A source file known to the project.
#[derive(Clone, Debug)]
pub(crate) struct FileRec {
    pub id: EntryId,
    pub kind: FileKind,
    pub text: Arc<str>,
    pub hash: Hash,
    pub mtime: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum FileKind {
    Project,
    BaseShipped,
    BaseLocal,
}

/// Static edges from the prescan, for scheduling and cycle checks.
#[derive(Default)]
pub(crate) struct StaticGraph {
    /// Kind name -> declaring entry.
    pub kind_declarers: BTreeMap<Symbol, EntryId>,
    /// Strongly connected component of every entry on a cycle (entries not
    /// on any cycle are absent).
    pub scc: HashMap<EntryId, usize>,
    /// Adjacency (for cycle messages).
    pub edges: BTreeMap<EntryId, BTreeSet<EntryId>>,
    /// Topological level (dependencies first) for scheduling.
    pub level: HashMap<EntryId, usize>,
}

impl StaticGraph {
    /// Is the edge `from -> to` on a cycle of static edges?
    pub fn cyclic(&self, from: &EntryId, to: &EntryId) -> bool {
        from == to || matches!((self.scc.get(from), self.scc.get(to)), (Some(a), Some(b)) if a == b)
    }

    /// A readable cycle `from -> to -> ... -> from`.
    pub fn cycle_path(&self, from: &EntryId, to: &EntryId) -> String {
        let mut prev: HashMap<EntryId, EntryId> = HashMap::new();
        let mut queue = std::collections::VecDeque::from([to.clone()]);
        let mut seen = HashSet::from([to.clone()]);
        while let Some(n) = queue.pop_front() {
            if &n == from {
                break;
            }
            for m in self.edges.get(&n).into_iter().flatten() {
                if seen.insert(m.clone()) {
                    prev.insert(m.clone(), n.clone());
                    queue.push_back(m.clone());
                }
            }
        }
        let mut rev = vec![from.clone()];
        let mut cur = from.clone();
        while &cur != to {
            match prev.get(&cur) {
                Some(p) => {
                    rev.push(p.clone());
                    cur = p.clone();
                }
                None => break,
            }
        }
        rev.reverse();
        let mut chain = vec![from.to_string()];
        chain.extend(rev.iter().map(|e| e.to_string()));
        if from == to {
            chain.truncate(2);
        }
        chain.join(" -> ")
    }
}

/// The query memo, sharded by key so parallel inserts and lookups rarely
/// contend.
pub(crate) struct QueryMemos(Vec<RwLock<HashMap<Hash, QueryMemo>>>);

impl Default for QueryMemos {
    fn default() -> Self {
        QueryMemos((0..64).map(|_| RwLock::default()).collect())
    }
}

impl QueryMemos {
    pub fn shard(&self, key: &Hash) -> &RwLock<HashMap<Hash, QueryMemo>> {
        &self.0[key.as_bytes()[0] as usize % self.0.len()]
    }
    pub fn len(&self) -> usize {
        self.0.iter().map(|s| s.read().len()).sum()
    }
    pub fn clear(&self) {
        self.0.iter().for_each(|s| s.write().clear());
    }
    pub fn retain(&self, keep: impl Fn(&QueryMemo) -> bool) {
        self.0.iter().for_each(|s| s.write().retain(|_, m| keep(m)));
    }
}

/// A memoized query result with its hash, and the query generation of the
/// last build that used it (see [`Caches::query_gen`]).
pub(crate) struct QueryMemo {
    pub rows: Arc<Result<Rows, Diagnostic>>,
    pub hash: Hash,
    pub used: AtomicU64,
}
/// A parsed Datalog program (or its parse error).
pub(crate) type ParsedProgram = Result<Arc<Program>, Diagnostic>;
/// An extern result (or failure text) with its hash.
pub(crate) type ExternMemo = (Result<ExternResult, String>, Hash);
/// A table of contents with its hash.
pub(crate) type TocMemo = (Arc<Vec<TocItem>>, Hash);

/// Per-build caches with interior mutability (used by parallel phases).
#[derive(Default)]
pub(crate) struct Caches {
    pub assets: Mutex<HashMap<Arc<str>, Result<AssetRecord, Diagnostic>>>,
    pub captures: Mutex<HashMap<CaptureRequest, Hash>>,
    /// Read-mostly: parallel pass-2 workers look up memos under a shared
    /// lock and mark them used atomically.
    pub queries: QueryMemos,
    /// Bumped before pass 2; memos not used since are dropped after it.
    pub query_gen: AtomicU64,
    pub programs: RwLock<HashMap<Arc<str>, ParsedProgram>>,
    pub externs: Mutex<HashMap<Hash, ExternMemo>>,
    /// Keyed by (profile view key, entry): transclusions of entries a profile
    /// does not write are left out of its tables of contents.
    pub tocs: Mutex<HashMap<(String, EntryId), TocMemo>>,
    /// Contents of `[project] static` files by path, with their (size,
    /// mtime) when read.
    pub statics: Mutex<HashMap<Utf8PathBuf, StaticFile>>,
}

/// A static file's (size, mtime) when read, and its bytes.
pub type StaticFile = ((u64, u128), Arc<[u8]>);

/// Written files of one output directory.
#[derive(Default)]
pub(crate) struct OutputState {
    /// Relative path -> hash of the bytes last written (or found on disk).
    pub files: BTreeMap<String, Hash>,
    /// Whether the on-disk manifest has been loaded.
    pub loaded: bool,
    /// Document cache: id -> (key hash of body + head, document hash).
    pub docs: HashMap<EntryId, (Hash, Hash)>,
    /// Hash of the inputs of each global file (facts.json, graph.json, ...).
    pub globals: HashMap<String, Hash>,
    /// Widget-props sidecars of each page: (key of the body they were split
    /// from, relative paths).
    pub sidecars: HashMap<EntryId, (Hash, Vec<String>)>,
    /// Serialized facts of each relation in `facts.json` (the array
    /// elements, comma-separated), keyed by the relation's hash and the
    /// visible entries.
    pub fact_chunks: HashMap<Symbol, (Hash, Arc<[u8]>)>,
    /// Modification times of the directories holding `files`, taken when a
    /// build finished with every file in place. While they are unchanged no
    /// file was removed (removing one changes its directory's mtime), so
    /// the next build need not check each file.
    pub dir_stamps: Option<Vec<(Utf8PathBuf, std::time::SystemTime)>>,
    /// Per (output section, entry): the files it produced from which pass
    /// results (see [`crate::output::Writer::reuse`]).
    pub entry_outs: HashMap<(&'static str, EntryId), EntryOut>,
    /// (size, mtime in ns) of files whose hash in `files` was written or
    /// verified, persisted with the hashes to `hashes_path` so a new process
    /// trusts files still on disk unchanged instead of re-reading them.
    pub stamps: HashMap<String, (u64, u128)>,
    pub hashes_path: Option<Utf8PathBuf>,
    /// Latest persist request (background writes skip superseded ones).
    pub persist_gen: Arc<std::sync::atomic::AtomicU64>,
    pub persist_lock: Arc<Mutex<()>>,
}

/// The files one output section produced for an entry, and what from.
pub(crate) struct EntryOut {
    pub p1: Arc<P1>,
    pub p2: Option<Arc<P2>>,
    pub stamp: Hash,
    pub rels: Vec<String>,
}

/// The Helianthus compiler with its resident incremental graph.
///
/// See the crate documentation for the API overview. All methods are
/// synchronous; the daemon wraps a `Project` in a mutex.
pub struct Project {
    pub(crate) root: Utf8PathBuf,
    pub(crate) config: Config,
    pub(crate) config_hash: Hash,
    /// `[graph] neighborhood` of the config text (`crate::graph`).
    pub(crate) graph_neighborhood: Option<helia_core::Value>,
    pub(crate) config_diags: Vec<Diagnostic>,
    pub(crate) opts: ProjectOptions,
    pub(crate) base: BaseDirs,
    pub(crate) store: Store,
    pub(crate) runner: ExternRunner,
    pub(crate) capturer: Capturer,
    /// External sources (`@base/external`): snapshots, never the network.
    pub(crate) external: helia_external::Resolver,
    pub(crate) highlighter: Arc<Highlighter>,
    pub(crate) bundler: WidgetBundler,
    pub(crate) bundles: Mutex<HashMap<(Symbol, Hash), Result<WidgetBundle, Diagnostic>>>,
    pub(crate) bib: Option<Arc<Bibliography>>,
    pub(crate) bib_hash: Hash,
    pub(crate) bib_diags: Vec<Diagnostic>,
    pub(crate) bib_files: Vec<Utf8PathBuf>,
    /// Bibliography sidecars (`<id>.bib` beside project entries) by path,
    /// kept current from watch events; `None` until the entry directories
    /// are next listed (first build, rescans).
    pub(crate) bib_sidecars: Option<HashMap<Utf8PathBuf, Arc<str>>>,
    /// Virtual entries of the bibliography with their source hashes
    /// (formatted once per bibliography change).
    pub(crate) bib_modules: Arc<Vec<(Module, Hash)>>,
    /// Virtual entries of wrapped external pages: generated source and
    /// its hash (`crate::external::sync_wrapped`).
    pub(crate) wrapped: BTreeMap<EntryId, (Arc<str>, Hash)>,
    /// Generated tag pages: ID -> (source, hash) (`crate::tagpages`).
    pub(crate) tag_pages: BTreeMap<EntryId, (Arc<str>, Hash)>,
    pub(crate) engine: Engine,
    pub(crate) rules_hash: Option<Hash>,
    pub(crate) rules_diags: Vec<Diagnostic>,
    pub(crate) facts: FactStore,
    pub(crate) applied: HashMap<EntryId, (Hash, Arc<Vec<Fact>>)>,
    pub(crate) fact_refs: HashMap<Fact, u32>,
    /// Per-profile views of `facts` (see `views.rs`), by view key.
    pub(crate) views: Mutex<HashMap<String, crate::views::FactView>>,
    pub(crate) files: BTreeMap<Utf8PathBuf, FileRec>,
    pub(crate) slots: BTreeMap<EntryId, Slot>,
    pub(crate) scan_diags: Vec<EntryDiagnostic>,
    pub(crate) graph: StaticGraph,
    pub(crate) today: Date,
    pub(crate) strict: bool,
    pub(crate) caches: Caches,
    pub(crate) events: Mutex<Vec<Event>>,
    pub(crate) events_total: AtomicU64,
    pub(crate) outputs: HashMap<Utf8PathBuf, OutputState>,
    pub(crate) revision: u64,
    pub(crate) analyzed: Option<u64>,
    pub(crate) pass2_set: BTreeSet<EntryId>,
    pub(crate) last_timings: Option<Timings>,
    pub(crate) last_profile: Option<String>,
    pub(crate) capture_watch: Mutex<HashMap<CaptureRequest, Vec<Utf8PathBuf>>>,
    /// Site search state per profile (`search.rs`).
    pub(crate) search_state: Mutex<HashMap<String, crate::search::SearchState>>,
    /// Encryption at rest (`<id>.hel.age`; `crate::crypt`).
    pub(crate) crypt: crate::crypt::CryptState,
}

/// Error opening a project.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    #[error("{0}")]
    Config(Diagnostic),
    #[error("cannot open the store at {path}: {err}")]
    Store { path: Utf8PathBuf, err: std::io::Error },
}

/// Where the highlighter's memo persists between processes: the store's
/// uncommitted cache (the memo holds code of private entries too).
pub(crate) fn highlight_memo_path(store: &Store) -> Utf8PathBuf {
    store.cache_dir().join("highlight-memo.bin")
}

/// Identity of the running program (its executable's size and mtime), so a
/// persisted cache of its outputs is never read by a rebuilt binary.
pub(crate) fn program_fingerprint() -> &'static [u8] {
    static F: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let m = std::env::current_exe().and_then(std::fs::metadata);
        match m {
            Ok(m) => {
                let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                format!("{} {}", m.len(), t.map_or(0, |d| d.as_nanos())).into_bytes()
            }
            // Unknown: a fresh value, so nothing saved earlier is trusted.
            Err(_) => format!("pid {}", std::process::id()).into_bytes(),
        }
    })
}

fn mtime_of(p: &Utf8Path) -> Option<u64> {
    std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs())
}

impl Project {
    /// Open the project rooted at `root` (the directory with `helia.toml`)
    /// and scan its sources. Nothing is elaborated until a build, check or
    /// query asks for it.
    pub fn open(root: impl AsRef<Utf8Path>) -> Result<Project, OpenError> {
        Self::open_with(root, ProjectOptions::default())
    }

    /// [`Project::open`] with options.
    pub fn open_with(root: impl AsRef<Utf8Path>, opts: ProjectOptions) -> Result<Project, OpenError> {
        let root = root.as_ref();
        let root = if root.is_relative() {
            let cwd = std::env::current_dir().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or_default();
            crate::locate::normalize(&cwd.join(root))
        } else {
            root.to_owned()
        };
        // Carry a pre-rename `.fx/` state directory over to `.helia/`.
        helia_core::naming::state_dir(&root);
        let text = std::fs::read_to_string(helia_core::naming::config_path(&root)).unwrap_or_default();
        let config = Config::parse(&text, &root).map_err(OpenError::Config)?;
        let config_hash = Hash::of(text.as_bytes());
        let graph_neighborhood = crate::graph::neighborhood_setting(&text);
        let store_dir = config.store_dir();
        let store = Store::open(&store_dir).map_err(|err| OpenError::Store { path: store_dir.clone(), err })?;
        let base = BaseDirs::new(&config);
        let runner = make_runner(&config, &base, &opts, &store);
        let capturer = Capturer::new(store.clone(), root.clone(), config.captures.clone());
        let external = helia_external::Resolver::new(store.clone(), config.external.clone());
        let highlighter = Arc::new(Highlighter::new(&config.highlight.tree_sitter));
        highlighter.load(highlight_memo_path(&store).as_std_path(), program_fingerprint());
        let bundler = WidgetBundler::new(store.clone(), opts.esbuild.clone());
        let mut f = Project {
            root: root.clone(),
            config,
            config_hash,
            graph_neighborhood,
            config_diags: vec![],
            opts,
            base,
            store,
            runner,
            capturer,
            external,
            highlighter,
            bundler,
            bundles: Mutex::default(),
            bib: None,
            bib_hash: Hash::of(b""),
            bib_diags: vec![],
            bib_files: vec![],
            bib_sidecars: None,
            bib_modules: Arc::default(),
            wrapped: BTreeMap::new(),
            tag_pages: BTreeMap::new(),
            engine: Engine::new(),
            rules_hash: None,
            rules_diags: vec![],
            facts: FactStore::new(),
            applied: HashMap::new(),
            fact_refs: HashMap::new(),
            views: Mutex::default(),
            files: BTreeMap::new(),
            slots: BTreeMap::new(),
            scan_diags: vec![],
            graph: StaticGraph::default(),
            today: Date::today(),
            strict: false,
            caches: Caches::default(),
            events: Mutex::new(Vec::new()),
            events_total: AtomicU64::new(0),
            outputs: HashMap::new(),
            revision: 1,
            analyzed: None,
            pass2_set: BTreeSet::new(),
            last_timings: None,
            last_profile: None,
            capture_watch: Mutex::default(),
            search_state: Mutex::default(),
            crypt: crate::crypt::CryptState::new(&root),
        };
        f.load_rules();
        f.full_scan();
        f.load_bib();
        f.rebuild_slots();
        Ok(f)
    }

    /// The project root.
    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// The parsed configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The shipped base library directory in use.
    pub fn base_dir(&self) -> &Utf8Path {
        &self.base.shipped
    }

    /// The content store.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The extern runner (shared typst world, caches).
    pub fn runner(&self) -> &ExternRunner {
        &self.runner
    }

    pub(crate) fn log(&self, e: Event) {
        self.events_total.fetch_add(1, Ordering::Relaxed);
        let mut ev = self.events.lock();
        // Bounded for long-lived processes that never drain the log.
        if ev.len() >= MAX_EVENTS {
            ev.drain(..MAX_EVENTS / 2);
        }
        ev.push(e);
    }

    /// Drain the event log (derived computations executed since the last
    /// call). See [`Event`].
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *self.events.lock())
    }

    // ------------------------------------------------------------ scanning

    fn load_rules(&mut self) {
        self.rules_diags.clear();
        let mut engine = Engine::new();
        let mut rules_hash = None;
        if let Some(p) = self.base.file("rules.dl") {
            match std::fs::read_to_string(&p) {
                Ok(mut text) => {
                    // `[project] unlisted-tags` extend the `unlisted` relation.
                    for t in &self.config.project.unlisted_tags {
                        let lit = t.replace('\\', "\\\\").replace('"', "\\\"");
                        text.push_str(&format!("\nunlisted ?X <- tag ?X \"{lit}\"\n"));
                    }
                    let hash = Hash::of(text.as_bytes());
                    match engine.define_rules(hash, &text) {
                        Ok(()) => rules_hash = Some(hash),
                        Err(d) => self.rules_diags.push(d.with_note(format!("in {p}"))),
                    }
                }
                Err(e) => self.rules_diags.push(Diagnostic::error(codes::E_IO, format!("{p}: {e}"))),
            }
        }
        if rules_hash != self.rules_hash || self.rules_hash.is_none() {
            self.engine = engine;
            self.rules_hash = rules_hash;
            self.caches.queries.clear();
        }
    }

    fn load_bib(&mut self) {
        let paths: Vec<Utf8PathBuf> = self.config.project.bibliography.iter().map(|p| self.root.join(p)).collect();
        let mut parts: Vec<Vec<u8>> = vec![self.config.project.citation_style.as_bytes().to_vec()];
        for p in &paths {
            parts.push(p.as_str().as_bytes().to_vec());
            parts.push(std::fs::read(p).unwrap_or_default());
        }
        let hash = Hash::of_parts(parts.iter().map(Vec::as_slice));
        self.bib_files = paths.clone();
        if hash == self.bib_hash && (self.bib.is_some() || paths.is_empty()) {
            return;
        }
        self.bib_hash = hash;
        self.bib_diags.clear();
        self.bib_modules = Arc::default();
        if paths.is_empty() {
            self.bib = None;
            return;
        }
        match Bibliography::load(&paths) {
            Ok(b) => {
                let style = self.config.project.citation_style.clone();
                let mods = b.reference_modules(&style).into_iter().map(|m| {
                    let hh = crate::passes::bib_source_hash(&m);
                    (m, hh)
                });
                self.bib_modules = Arc::new(mods.collect());
                self.bib = Some(Arc::new(b));
            }
            Err(d) => {
                self.bib_diags = d;
                self.bib = None;
            }
        }
        self.revision += 1;
    }

    fn walk_helia(dir: &Utf8Path, out: &mut Vec<Utf8PathBuf>) {
        let Ok(rd) = dir.read_dir_utf8() else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by(|a, b| a.file_name().cmp(b.file_name()));
        for e in entries {
            let p = e.path();
            if e.file_name().starts_with('.') {
                continue;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => Self::walk_helia(p, out),
                Ok(_) if helia_core::naming::is_entry_path(p) || helia_crypt::is_encrypted_path(p) => {
                    out.push(p.to_owned())
                }
                _ => {}
            }
        }
    }

    /// Classify a path as an entry source: `(id, kind)`.
    pub(crate) fn classify_helia(&self, p: &Utf8Path) -> Option<(EntryId, FileKind)> {
        if helia_crypt::is_encrypted_path(p) {
            return self.classify_encrypted(p);
        }
        if !helia_core::naming::is_entry_path(p) {
            return None;
        }
        let stem = p.file_stem()?;
        let [shipped, local] = self.base.entry_dirs();
        if p.starts_with(&local) {
            return Some((EntryId::new(format!("@base/{stem}")), FileKind::BaseLocal));
        }
        if p.starts_with(&shipped) {
            return Some((EntryId::new(format!("@base/{stem}")), FileKind::BaseShipped));
        }
        for r in self.config.entry_roots() {
            if p.starts_with(&r) {
                return Some((EntryId::new(stem), FileKind::Project));
            }
        }
        None
    }

    pub(crate) fn read_file(&self, p: &Utf8Path) -> Option<FileRec> {
        if helia_crypt::is_encrypted_path(p) {
            return self.read_encrypted(p);
        }
        let (id, kind) = self.classify_helia(p)?;
        let text: Arc<str> = std::fs::read_to_string(p).ok()?.into();
        let hash = Hash::of(text.as_bytes());
        self.log(Event::Parse(id.clone()));
        Some(FileRec { id, kind, text, hash, mtime: mtime_of(p) })
    }

    /// Scan every entry root and base entry directory from scratch.
    fn full_scan(&mut self) {
        let mut paths = Vec::new();
        for r in self.config.entry_roots() {
            Self::walk_helia(&r, &mut paths);
        }
        for d in self.base.entry_dirs() {
            Self::walk_helia(&d, &mut paths);
        }
        use rayon::prelude::*;
        let recs: Vec<(Utf8PathBuf, FileRec)> =
            paths.par_iter().filter_map(|p| self.read_file(p).map(|r| (p.clone(), r))).collect();
        self.files = recs.into_iter().collect();
        self.bib_sidecars = None;
    }

    /// Recompute the id -> source mapping from the known files, the
    /// bibliography's virtual entries, duplicates and the static graph.
    /// Keeps memos of entries whose identity did not change.
    pub(crate) fn rebuild_slots(&mut self) {
        let mut chosen: BTreeMap<EntryId, (Utf8PathBuf, FileRec)> = BTreeMap::new();
        let mut diags = Vec::new();
        for (p, rec) in &self.files {
            match chosen.get(&rec.id) {
                None => {
                    chosen.insert(rec.id.clone(), (p.clone(), rec.clone()));
                }
                Some((q, prev)) => {
                    if rec.kind == FileKind::BaseLocal && prev.kind == FileKind::BaseShipped {
                        chosen.insert(rec.id.clone(), (p.clone(), rec.clone()));
                    } else if rec.kind == FileKind::Project {
                        let rel = p.strip_prefix(&self.root).unwrap_or(p).to_string();
                        let first = q.strip_prefix(&self.root).unwrap_or(q).to_string();
                        diags.push(EntryDiagnostic {
                            entry: Some(rec.id.clone()),
                            path: Some(rel.clone()),
                            diagnostic: Diagnostic::error(
                                codes::E_DUPLICATE_ID,
                                format!("duplicate entry ID `{}`: {rel} (ignored) and {first}", rec.id),
                            ),
                        });
                    }
                }
            }
        }
        // Bibliography sidecars (`<id>.bib`): found by listing the entry
        // directories (rather than trying to open one per entry) when not
        // already known.
        let bibs = self.bib_sidecars.get_or_insert_with(|| {
            let dirs: HashSet<&Utf8Path> =
                chosen.values().filter(|(_, r)| r.kind == FileKind::Project).filter_map(|(p, _)| p.parent()).collect();
            let mut bibs = HashMap::new();
            for d in dirs {
                for e in d.read_dir_utf8().into_iter().flatten().flatten() {
                    if e.path().extension() == Some("bib")
                        && let Ok(t) = std::fs::read_to_string(e.path())
                    {
                        bibs.insert(e.path().to_owned(), Arc::from(t));
                    }
                }
            }
            bibs
        });
        let mut old = std::mem::take(&mut self.slots);
        let mut slots = BTreeMap::new();
        for (id, (p, rec)) in chosen {
            // a project entry's bibliography sidecar, hashed with its source
            let bibliography: Option<Arc<str>> = match rec.kind {
                FileKind::Project => bibs.get(&p.with_extension("bib")).cloned(),
                _ => None,
            };
            // Unchanged source and sidecar: reuse the combined hash.
            let same = |s: &Slot| {
                Arc::ptr_eq(&s.source, &rec.text)
                    && match (&s.bibliography, &bibliography) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    }
            };
            let hash = match (&bibliography, old.get(&id).filter(|s| same(s))) {
                (Some(_), Some(s)) => s.source_hash,
                (Some(b), None) => h(&(rec.hash, &**b)),
                (None, _) => rec.hash,
            };
            let origin = match rec.kind {
                FileKind::Project => {
                    Origin::Project { rel: p.strip_prefix(&self.root).unwrap_or(&p).to_string(), path: p.clone() }
                }
                _ => Origin::Base { path: p.clone() },
            };
            let slot = match old.remove(&id) {
                Some(mut s) if s.origin == origin && s.source_hash == hash => {
                    s.mtime = rec.mtime;
                    s
                }
                Some(s) => Slot {
                    id: id.clone(),
                    origin,
                    prescan: prescan(&rec.text),
                    source: rec.text.clone(),
                    source_hash: hash,
                    bibliography: bibliography.clone(),
                    mtime: rec.mtime,
                    p1: Mutex::new(s.p1.into_inner()),
                    p2: Mutex::new(s.p2.into_inner()),
                    render: Mutex::new(s.render.into_inner()),
                },
                None => Slot {
                    id: id.clone(),
                    origin,
                    prescan: prescan(&rec.text),
                    source: rec.text.clone(),
                    source_hash: hash,
                    bibliography: bibliography.clone(),
                    mtime: rec.mtime,
                    p1: Mutex::new(None),
                    p2: Mutex::new(None),
                    render: Mutex::new(HashMap::new()),
                },
            };
            slots.insert(id, slot);
        }
        // Bibliography virtual entries.
        let bib_modules = self.bib_modules.clone();
        {
            for (m, hash) in bib_modules.iter() {
                let id = m.id.clone();
                if slots.contains_key(&id) {
                    diags.push(EntryDiagnostic {
                        entry: Some(id.clone()),
                        path: slots.get(&id).and_then(|s| s.rel_path().map(str::to_string)),
                        diagnostic: Diagnostic::error(
                            codes::E_ID_COLLISION,
                            format!("bibliography key `{id}` collides with an existing entry ID"),
                        ),
                    });
                    continue;
                }
                let prev = old.remove(&id);
                if let Some(s) = prev.as_ref()
                    && s.is_bib()
                    && s.source_hash == *hash
                {
                    slots.insert(id, prev.expect("checked"));
                    continue;
                }
                let (render, p2_prev) = prev.map(|s| (s.render.into_inner(), s.p2.into_inner())).unwrap_or_default();
                let p1 = crate::passes::bib_p1(self, m);
                slots.insert(
                    id.clone(),
                    Slot {
                        id,
                        origin: Origin::Bib,
                        source: Arc::from(""),
                        source_hash: p1.source_hash,
                        bibliography: None,
                        prescan: Prescan { shows_reference: true, ..Default::default() },
                        mtime: None,
                        p1: Mutex::new(Some(Arc::new(p1))),
                        p2: Mutex::new(p2_prev),
                        render: Mutex::new(render),
                    },
                );
            }
        }
        self.add_wrapped_slots(&mut slots, &mut old, &mut diags);
        self.add_tag_page_slots(&mut slots, &mut old);
        diags.extend(self.crypt_scan_diags(&slots));
        diags.extend(legacy_ext_diag(&slots));
        diags.extend(legacy_config_diag(&self.root));
        self.slots = slots;
        self.scan_diags = diags;
        self.rebuild_graph();
        self.revision += 1;
    }

    fn rebuild_graph(&mut self) {
        let mut g = StaticGraph::default();
        // Kind declarers: project entries before base entries, then by ID.
        let mut order: Vec<&Slot> = self.slots.values().collect();
        order.sort_by_key(|s| (s.is_base(), s.id.clone()));
        for s in &order {
            for (k, _) in &s.prescan.kinds {
                g.kind_declarers.entry(k.clone()).or_insert_with(|| s.id.clone());
            }
        }
        for s in self.slots.values() {
            let mut out = BTreeSet::new();
            for t in &s.prescan.imports {
                if self.slots.contains_key(t) {
                    out.insert(t.clone());
                }
            }
            for k in s.prescan.kind_refs() {
                if let Some(d) = g.kind_declarers.get(&k)
                    && d != &s.id
                {
                    out.insert(d.clone());
                }
            }
            g.edges.insert(s.id.clone(), out);
        }
        let (scc, level) = scc_and_levels(&g.edges);
        g.scc = scc;
        g.level = level;
        self.graph = g;
    }

    // ------------------------------------------------------------ changes

    /// Replace the in-memory source of an entry (e.g. an unsaved editor
    /// buffer). The file on disk is not touched. Returns `false` if the
    /// entry does not exist.
    pub fn set_source(&mut self, id: &EntryId, text: &str) -> bool {
        let Some(path) = self.slots.get(id).and_then(|s| s.path().map(Utf8Path::to_owned)) else { return false };
        let hash = crate::crypt::source_hash(&path, text);
        self.log(Event::Parse(id.clone()));
        if let Some(rec) = self.files.get_mut(&path) {
            if rec.hash == hash {
                return true;
            }
            rec.text = Arc::from(text);
            rec.hash = hash;
        }
        self.rebuild_slots();
        true
    }

    /// Tell the project that files changed on disk (created, modified or
    /// deleted). Paths may be absolute or relative to the project root.
    /// Returns `true` if anything the build depends on changed.
    pub fn apply_changes<P: AsRef<Utf8Path>>(&mut self, paths: &[P]) -> bool {
        let mut changed_sources = false;
        let mut changed = false;
        let mut rescan = false;
        for p in paths {
            let p = p.as_ref();
            let p = if p.is_relative() { self.root.join(p) } else { p.to_owned() };
            let p = crate::locate::normalize(&p);
            if p == self.root.join(helia_core::naming::CONFIG_FILE)
                || p == self.root.join(helia_core::naming::LEGACY_CONFIG_FILE)
            {
                match self.reload_config() {
                    ConfigChange::None => {}
                    ConfigChange::Minor => changed = true,
                    ConfigChange::Roots => {
                        rescan = true;
                        changed = true
                    }
                }
                continue;
            }
            if self.classify_helia(&p).is_some() {
                let new = if p.is_file() { self.read_file(&p) } else { None };
                match (self.files.get(&p), new) {
                    (Some(old), Some(new)) if old.hash == new.hash => {}
                    (_, Some(new)) => {
                        self.files.insert(p.clone(), new);
                        changed_sources = true;
                    }
                    (Some(_), None) => {
                        self.files.remove(&p);
                        changed_sources = true;
                    }
                    (None, None) => {}
                }
                continue;
            }
            if self.base.file("rules.dl").is_some_and(|r| r == p) || p.file_name() == Some("rules.dl") {
                let before = self.rules_hash;
                self.load_rules();
                if before != self.rules_hash {
                    changed = true;
                }
                continue;
            }
            // an entry's bibliography sidecar (`<id>.bib` beside `<id>.hel`):
            // re-read with the entry's source, whose hash covers it
            if p.extension() == Some("bib") && !self.bib_files.contains(&p) {
                if let Some(bibs) = &mut self.bib_sidecars {
                    match std::fs::read_to_string(&p) {
                        Ok(t) => bibs.insert(p.clone(), Arc::from(t)),
                        Err(_) => bibs.remove(&p),
                    };
                }
                if self.files.contains_key(&p.with_extension("hel")) {
                    changed_sources = true;
                    continue;
                }
            }
            if self.bib_files.contains(&p) {
                let before = self.bib_hash;
                self.load_bib();
                if before != self.bib_hash {
                    changed_sources = true;
                }
                continue;
            }
            let mut handled = false;
            for r in self.config.asset_roots() {
                if let Ok(rel) = p.strip_prefix(&r) {
                    self.caches.assets.lock().remove(rel.as_str());
                    handled = true;
                }
            }
            // Captured files. Capture sources are resolved through symlinks
            // (`/var` is `/private/var` on macOS) while `p` is as reported, so
            // compare resolved paths as well.
            let mut hit = Vec::new();
            let real = |q: &Utf8Path| q.canonicalize_utf8().ok();
            let p_real = real(&p);
            for (req, watch) in self.capture_watch.lock().iter() {
                if watch.iter().any(|w| crate::locate::normalize(w) == p || (p_real.is_some() && real(w) == p_real)) {
                    hit.push(req.clone());
                }
            }
            if !hit.is_empty() {
                let mut caps = self.caches.captures.lock();
                for r in hit {
                    caps.remove(&r);
                }
                handled = true;
            }
            // Theme and static files are read when writing; a change needs a
            // rebuild.
            let theme = self
                .config
                .theme
                .css
                .iter()
                .chain(&self.config.theme.js)
                .chain(&self.config.theme.head_js)
                .any(|c| self.root.join(c) == p)
                || self.config.static_roots().iter().any(|r| p.starts_with(r))
                || p.starts_with(self.base.shipped.join("theme"))
                || p.starts_with(self.base.local.join("theme"));
            // A directory of entries created, moved or deleted at once.
            let in_entry_root = self.config.entry_roots().iter().any(|r| p.starts_with(r))
                || self.base.entry_dirs().iter().any(|d| p.starts_with(d));
            let dir_event =
                in_entry_root && (p.is_dir() || (!p.exists() && self.files.keys().any(|f| f.starts_with(&p))));
            if dir_event {
                rescan = true;
            }
            if handled || theme || dir_event {
                changed = true;
            }
        }
        if rescan {
            self.full_scan();
            changed_sources = true;
        }
        if changed_sources {
            self.rebuild_slots();
        } else if changed {
            self.revision += 1;
        }
        changed || changed_sources
    }

    fn reload_config(&mut self) -> ConfigChange {
        let text = std::fs::read_to_string(helia_core::naming::config_path(&self.root)).unwrap_or_default();
        let hash = Hash::of(text.as_bytes());
        if hash == self.config_hash {
            return ConfigChange::None;
        }
        self.config_hash = hash;
        self.graph_neighborhood = crate::graph::neighborhood_setting(&text);
        let crypt_changed = self.crypt.reload(&self.root);
        let new = match Config::parse(&text, &self.root) {
            Ok(c) => {
                self.config_diags.clear();
                c
            }
            Err(d) => {
                self.config_diags = vec![d];
                return ConfigChange::Minor;
            }
        };
        let old = std::mem::replace(&mut self.config, new);
        let c = self.config.clone();
        let c = &c;
        if old.project.store != c.project.store
            && let Ok(s) = Store::open(c.store_dir())
        {
            self.store = s;
        }
        if old.externs != c.externs || old.project.store != c.project.store {
            self.runner = make_runner(c, &self.base, &self.opts, &self.store);
            self.caches.externs.lock().clear();
        }
        if old.external != c.external || old.project.store != c.project.store {
            self.external = helia_external::Resolver::new(self.store.clone(), c.external.clone());
        }
        if old.captures != c.captures || old.project.store != c.project.store {
            self.capturer = Capturer::new(self.store.clone(), self.root.clone(), c.captures.clone());
            self.caches.captures.lock().clear();
        }
        if old.highlight != c.highlight {
            self.highlighter = Arc::new(Highlighter::new(&c.highlight.tree_sitter));
            self.highlighter.load(highlight_memo_path(&self.store).as_std_path(), program_fingerprint());
        }
        if old.build.pretty_urls != c.build.pretty_urls || old.project.assets != c.project.assets {
            self.caches.assets.lock().clear();
        }
        if old.project.bibliography != c.project.bibliography || old.project.citation_style != c.project.citation_style
        {
            self.load_bib();
            self.rebuild_slots();
        }
        if old.project.entries != c.project.entries || old.project.base != c.project.base {
            self.base = BaseDirs::new(&self.config);
            self.load_rules();
            return ConfigChange::Roots;
        }
        if crypt_changed {
            return ConfigChange::Roots;
        }
        ConfigChange::Minor
    }

    /// Entries (project, base and bibliography) currently known.
    pub fn ids(&self) -> Vec<EntryId> {
        self.slots.keys().cloned().collect()
    }

    /// Source text of an entry (the in-memory version).
    pub fn source(&self, id: &EntryId) -> Option<Arc<str>> {
        self.slots.get(id).map(|s| s.source.clone())
    }

    /// Absolute path of an entry's source file.
    pub fn entry_file(&self, id: &EntryId) -> Option<Utf8PathBuf> {
        self.slots.get(id).and_then(|s| s.path().map(Utf8Path::to_owned))
    }

    /// Whether the entry is a project entry (not base, not bibliography).
    pub(crate) fn is_project_entry(&self, id: &EntryId) -> bool {
        self.slots.get(id).is_some_and(|s| matches!(s.origin, Origin::Project { .. }))
    }

    /// Paths the watcher should observe (besides the project root).
    pub fn watch_roots(&self) -> Vec<Utf8PathBuf> {
        let mut v = vec![self.root.clone()];
        if !self.base.shipped.starts_with(&self.root) {
            v.push(self.base.shipped.clone());
        }
        for paths in self.capture_watch.lock().values() {
            for p in paths {
                if !p.starts_with(&self.root) {
                    v.push(p.clone());
                }
            }
        }
        v.sort();
        v.dedup();
        v
    }

    /// Is `p` an output or store path (ignored by the watcher)?
    pub fn is_ignored_path(&self, p: &Utf8Path) -> bool {
        if p.starts_with(self.config.store_dir()) {
            return true;
        }
        if p.components().any(|c| {
            c.as_str() == ".git"
                || c.as_str() == ".jj"
                || c.as_str() == helia_core::naming::STATE_DIR
                || c.as_str() == helia_core::naming::LEGACY_STATE_DIR
        }) {
            return true;
        }
        // Temporary files of atomic writes (`helia_store::atomic_write`, used by
        // `set` and `new_entry`) and of editors (`.#lock`, `backup~`).
        if p.file_name().is_some_and(|n| n.starts_with(".tmp-") || n.starts_with(".#") || n.ends_with('~')) {
            return true;
        }
        let mut outs: Vec<Utf8PathBuf> = self.config.profiles.values().map(|p| self.root.join(&p.output)).collect();
        outs.push(self.root.join(helia_core::config::Profile::default().output));
        outs.iter().any(|o| p.starts_with(o))
    }
}

enum ConfigChange {
    None,
    Minor,
    Roots,
}

fn make_runner(config: &Config, base: &BaseDirs, opts: &ProjectOptions, store: &Store) -> ExternRunner {
    let mut rc = RunnerConfig::from_config(config, false);
    rc.bin_dirs = base.bin_dirs();
    rc.bin_dirs.extend(opts.extra_bin_dirs.iter().cloned());
    for v in [
        "HELIA_FAKE_TOOLS",
        "HELIA_LATEX",
        "HELIA_DVISVGM",
        "HELIA_KATEX",
        "HELIA_DOT",
        "HELIA_BASH",
        "HELIA_PYTHON",
        "HELIA_AGDA",
        "HELIA_ZIG",
        "ZIG_GLOBAL_CACHE_DIR",
        "XDG_CACHE_HOME",
    ] {
        rc.pass_env.push(v.to_string());
    }
    ExternRunner::new(store.clone(), rc)
}

/// Strongly connected components (only those of size > 1 or with a
/// self-loop are reported) and topological levels (dependencies first).
fn scc_and_levels(edges: &BTreeMap<EntryId, BTreeSet<EntryId>>) -> (HashMap<EntryId, usize>, HashMap<EntryId, usize>) {
    // Iterative Tarjan.
    let ids: Vec<&EntryId> = edges.keys().collect();
    let index_of: HashMap<&EntryId, usize> = ids.iter().enumerate().map(|(i, e)| (*e, i)).collect();
    let n = ids.len();
    let adj: Vec<Vec<usize>> =
        ids.iter().map(|e| edges[*e].iter().filter_map(|t| index_of.get(t).copied()).collect()).collect();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut comp = vec![usize::MAX; n];
    let mut next_index = 0;
    let mut ncomp = 0;
    for start in 0..n {
        if index[start] != usize::MAX {
            continue;
        }
        let mut call: Vec<(usize, usize)> = vec![(start, 0)];
        index[start] = next_index;
        low[start] = next_index;
        next_index += 1;
        stack.push(start);
        on_stack[start] = true;
        while let Some(&mut (v, ref mut i)) = call.last_mut() {
            if *i < adj[v].len() {
                let w = adj[v][*i];
                *i += 1;
                if index[w] == usize::MAX {
                    index[w] = next_index;
                    low[w] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    call.push((w, 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                call.pop();
                if let Some(&(u, _)) = call.last() {
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    loop {
                        let w = stack.pop().unwrap();
                        on_stack[w] = false;
                        comp[w] = ncomp;
                        if w == v {
                            break;
                        }
                    }
                    ncomp += 1;
                }
            }
        }
    }
    let mut size = vec![0usize; ncomp];
    for &c in &comp {
        size[c] += 1;
    }
    let mut scc = HashMap::new();
    for v in 0..n {
        if size[comp[v]] > 1 || adj[v].contains(&v) {
            scc.insert(ids[v].clone(), comp[v]);
        }
    }
    // Tarjan emits components in reverse topological order (dependencies
    // first when edges point at dependencies), so a component's level is
    // 1 + max level of the components it points to.
    let mut comp_level = vec![0usize; ncomp];
    let mut members: Vec<Vec<usize>> = vec![vec![]; ncomp];
    for v in 0..n {
        members[comp[v]].push(v);
    }
    for c in 0..ncomp {
        let mut l = 0;
        for &v in &members[c] {
            for &w in &adj[v] {
                if comp[w] != c {
                    l = l.max(comp_level[comp[w]] + 1);
                }
            }
        }
        comp_level[c] = l;
    }
    let level = (0..n).map(|v| (ids[v].clone(), comp_level[comp[v]])).collect();
    (scc, level)
}

/// Hash of "nothing".
pub(crate) fn none_hash() -> Hash {
    h(&Option::<()>::None)
}

/// One info diagnostic (`I-LEGACY-CONFIG`) when the project is configured by
/// the pre-rename `forest.toml` alone, suggesting the rename to `helia.toml`.
fn legacy_config_diag(root: &Utf8Path) -> Option<EntryDiagnostic> {
    if !helia_core::naming::uses_legacy_config(root) {
        return None;
    }
    let d = Diagnostic::info(
        codes::I_LEGACY_CONFIG,
        "this project is configured by `forest.toml`, the old name of `helia.toml`; rename it \
         (`helia migrate-ext` does, with `git mv` when it is tracked)",
    );
    Some(EntryDiagnostic { entry: None, path: Some(helia_core::naming::LEGACY_CONFIG_FILE.into()), diagnostic: d })
}

/// Code of the info diagnostic about entries still named `<id>.fx`.
pub const I_LEGACY_EXT: &str = "I-LEGACY-EXT";

/// One info diagnostic (not one per file) when project entries still use the
/// pre-rename `.fx` / `.fx.age` extension, suggesting `helia migrate-ext`.
fn legacy_ext_diag(slots: &BTreeMap<EntryId, Slot>) -> Option<EntryDiagnostic> {
    let legacy: Vec<&str> = slots
        .values()
        .filter_map(|s| s.rel_path())
        .filter(|r| helia_core::naming::is_legacy_entry_path(Utf8Path::new(r)))
        .collect();
    let first = legacy.first()?;
    let mut d = Diagnostic::warning(
        I_LEGACY_EXT,
        format!(
            "{} entr{} use the old `.fx` extension (e.g. {first}); run `helia migrate-ext` to rename them to `.hel`",
            legacy.len(),
            if legacy.len() == 1 { "y" } else { "ies" },
        ),
    );
    d.severity = helia_core::Severity::Info;
    Some(EntryDiagnostic { entry: None, path: None, diagnostic: d })
}
