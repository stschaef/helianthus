//! An in-memory mini project: the user's entries plus the embedded base
//! library, elaborated in two passes (facts, then render) with queries on
//! `helia-datalog`, and printed to HTML by `helia-render`. It mirrors what
//! `helia-build` does for one build under the default profile, without a store,
//! externs, captures or bibliography.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use helia_core::{
    AssetRecord, Block, CaptureRecord, CaptureRequest, Content, Date, Diagnostic, EntryId, EntryInfo, ExternRequest,
    ExternResult, Fact, FormattedCitations, Hash, Host, Inline, KindSpec, Label, Module, Pass, RenderCtx, Rows,
    RunSpec, Severity, Shape, Symbol, Target, Term, TocItem, Value, codes,
};
use helia_elab::ElabOptions;
use serde::{Deserialize, Serialize};

// ------------------------------------------------------------------ input

/// What to compile. Every field is optional.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Input {
    /// User entries: ID to source.
    pub entries: BTreeMap<String, String>,
    /// Source paths of user entries (for `path` facts and `entry.path`);
    /// default `entries/<id>.hel`.
    pub paths: BTreeMap<String, String>,
    /// Build date (`YYYY-MM-DD`); default 1970-01-01 (wasm has no clock).
    pub today: Option<String>,
    /// Entries to render (default: every user entry).
    pub render: Option<Vec<String>>,
    /// Extra or overriding base library entries (`@base/NAME` to source).
    pub base: BTreeMap<String, String>,
    /// Assets the playground knows about: name to URL.
    pub assets: BTreeMap<String, String>,
    pub config: Config,
    /// Include every user fact in the output (default true).
    pub facts: Option<bool>,
}

/// The subset of `helia.toml` that affects elaboration and rendering.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub default_visibility: String,
    pub citation_style: String,
    pub id_prefix: String,
    pub base_url: Option<String>,
    pub author: Option<String>,
    /// Profile name (`setting("profile")`).
    pub profile: String,
    /// Visibilities written under the profile.
    pub visibilities: Vec<String>,
    pub allow_html: bool,
}

impl Default for Config {
    fn default() -> Self {
        // helia-core's `Config` defaults: the built-in `default` profile.
        Config {
            default_visibility: "private".into(),
            citation_style: "ieee".into(),
            id_prefix: "helia".into(),
            base_url: None,
            author: None,
            profile: "default".into(),
            visibilities: vec!["public".into(), "draft".into(), "private".into()],
            allow_html: true,
        }
    }
}

// ----------------------------------------------------------------- output

#[derive(Clone, Debug, Default, Serialize)]
pub struct Output {
    /// Rendered page bodies (the inner HTML of `<body>` that `helia build`
    /// writes), by entry ID.
    pub pages: BTreeMap<String, String>,
    /// Plain-text titles of user entries.
    pub titles: BTreeMap<String, String>,
    /// Applied kind of every user entry.
    pub kinds: BTreeMap<String, String>,
    /// Widgets mounted on each rendered page.
    pub widgets: BTreeMap<String, Vec<String>>,
    pub diagnostics: Vec<DiagOut>,
    /// Facts of the user entries.
    pub facts: Vec<FactOut>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DiagOut {
    pub entry: Option<String>,
    pub code: String,
    pub severity: &'static str,
    pub message: String,
    pub notes: Vec<String>,
    /// Byte range in the entry's source.
    pub start: Option<usize>,
    pub end: Option<usize>,
    /// 1-based line, 0-based column in UTF-16 code units (JavaScript string
    /// indices), of the start and end.
    pub line: Option<usize>,
    pub col: Option<usize>,
    pub end_line: Option<usize>,
    pub end_col: Option<usize>,
    /// UTF-16 offsets of the range in the source.
    pub from: Option<usize>,
    pub to: Option<usize>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FactOut {
    pub relation: String,
    /// Arguments as plain text (entry IDs, strings, numbers, dates, the plain
    /// text of content).
    pub args: Vec<String>,
    /// The fact in Datalog-like syntax: `tag "a" "b"`.
    pub text: String,
}

// ---------------------------------------------------------------- prescan

/// Kinds declared with a literal name, and whether `#show: reference`
/// appears (as `helia-build`'s prescan).
fn prescan(src: &str) -> (Vec<Symbol>, bool) {
    use typst_syntax::{SyntaxKind, SyntaxNode, ast};
    fn lit(e: ast::Expr) -> Option<String> {
        match e {
            ast::Expr::Str(s) => Some(s.get().to_string()),
            _ => None,
        }
    }
    fn walk(n: &SyntaxNode, kinds: &mut Vec<Symbol>, reference: &mut bool) {
        match n.kind() {
            SyntaxKind::FuncCall => {
                if let Some(call) = n.cast::<ast::FuncCall>()
                    && let ast::Expr::FieldAccess(fa) = call.callee()
                    && let ast::Expr::Ident(t) = fa.target()
                    && helia_core::naming::is_namespace(t.get())
                    && fa.field().get() == "kind"
                {
                    let mut name = None;
                    let mut first = None;
                    for arg in call.args().items() {
                        match arg {
                            ast::Arg::Named(a) if a.name().get() == "name" => name = lit(a.expr()),
                            ast::Arg::Pos(e) if first.is_none() => first = lit(e),
                            _ => {}
                        }
                    }
                    if let Some(k) = name.or(first) {
                        kinds.push(Symbol::new(&k));
                    }
                }
            }
            SyntaxKind::ShowRule => {
                if let Some(rule) = n.cast::<ast::ShowRule>()
                    && rule.selector().is_none()
                    && let ast::Expr::Ident(id) = rule.transform()
                    && id.get() == "reference"
                {
                    *reference = true;
                }
            }
            _ => {}
        }
        for c in n.children() {
            walk(c, kinds, reference);
        }
    }
    let root = typst_syntax::parse(src);
    let mut kinds = vec![];
    let mut reference = false;
    walk(&root, &mut kinds, &mut reference);
    (kinds, reference)
}

// ----------------------------------------------------------------- project

struct P1 {
    module: Arc<Module>,
    info: EntryInfo,
    title: Option<Vec<Inline>>,
}

pub struct Project {
    sources: BTreeMap<EntryId, Arc<str>>,
    paths: BTreeMap<EntryId, String>,
    user: BTreeSet<EntryId>,
    visible: BTreeSet<EntryId>,
    shows_reference: BTreeSet<EntryId>,
    kind_declarers: BTreeMap<Symbol, EntryId>,
    assets: BTreeMap<String, String>,
    cfg: Config,
    today: Date,
    p1: Mutex<HashMap<EntryId, Arc<P1>>>,
    in_progress: Mutex<Vec<EntryId>>,
    p2: Mutex<HashMap<EntryId, Arc<Module>>>,
    facts: helia_datalog::FactStore,
    engine: helia_datalog::Engine,
    rules_diags: Vec<Diagnostic>,
    tocs: Mutex<HashMap<EntryId, Vec<TocItem>>>,
}

impl Project {
    pub fn new(input: &Input) -> Self {
        let mut sources: BTreeMap<EntryId, Arc<str>> = BTreeMap::new();
        for (id, src) in crate::base::BASE_ENTRIES {
            sources.insert(EntryId::new(*id), Arc::from(*src));
        }
        for (id, src) in &input.base {
            sources.insert(EntryId::new(id), Arc::from(src.as_str()));
        }
        let mut user = BTreeSet::new();
        for (id, src) in &input.entries {
            let id = EntryId::new(id);
            sources.insert(id.clone(), Arc::from(src.as_str()));
            user.insert(id);
        }
        let paths = user
            .iter()
            .map(|id| {
                (id.clone(), input.paths.get(id.as_str()).cloned().unwrap_or_else(|| format!("entries/{id}.hel")))
            })
            .collect();
        // Kind declarers: project entries before base entries, then by ID.
        let mut order: Vec<&EntryId> = sources.keys().collect();
        order.sort_by_key(|id| (id.is_base(), (*id).clone()));
        let mut kind_declarers = BTreeMap::new();
        let mut shows_reference = BTreeSet::new();
        for id in order {
            let (kinds, reference) = prescan(&sources[id]);
            for k in kinds {
                kind_declarers.entry(k).or_insert_with(|| id.clone());
            }
            if reference {
                shows_reference.insert(id.clone());
            }
        }
        let mut engine = helia_datalog::Engine::new();
        let mut rules_diags = vec![];
        if let Err(d) = engine.define_rules(Hash::of(crate::base::BASE_RULES.as_bytes()), crate::base::BASE_RULES) {
            rules_diags.push(d.with_note("in base/rules.dl"));
        }
        let today = input.today.as_deref().and_then(|s| s.parse().ok()).unwrap_or_else(|| Date::from_days(0));
        Project {
            sources,
            paths,
            user,
            visible: BTreeSet::new(),
            shows_reference,
            kind_declarers,
            assets: input.assets.clone(),
            cfg: input.config.clone(),
            today,
            p1: Mutex::new(HashMap::new()),
            in_progress: Mutex::new(vec![]),
            p2: Mutex::new(HashMap::new()),
            facts: helia_datalog::FactStore::new(),
            engine,
            rules_diags,
            tocs: Mutex::new(HashMap::new()),
        }
    }

    /// First pass of an entry (memoized). `None`: no such entry, or a cycle.
    fn pass1(&self, id: &EntryId) -> Result<Option<Arc<P1>>, Diagnostic> {
        if let Some(p) = self.p1.lock().unwrap().get(id) {
            return Ok(Some(p.clone()));
        }
        let Some(src) = self.sources.get(id).cloned() else { return Ok(None) };
        if self.in_progress.lock().unwrap().contains(id) {
            return Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through `{id}`")));
        }
        self.in_progress.lock().unwrap().push(id.clone());
        let host = ElabHost { f: self, me: id.clone(), pass2: false };
        let m = helia_elab::elaborate_with(&host, id, &src, Pass::Facts, &ElabOptions::default());
        self.in_progress.lock().unwrap().retain(|x| x != id);
        let p = Arc::new(self.make_p1(m));
        self.p1.lock().unwrap().insert(id.clone(), p.clone());
        Ok(Some(p))
    }

    fn make_p1(&self, m: Module) -> P1 {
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
                    if let Some(s) = fact.args.get(1).and_then(Term::as_text) {
                        labels.insert(Label::new(s));
                    }
                }
                "visibility" => visibility = fact.args.get(1).and_then(Term::as_text).map(str::to_string),
                _ => {}
            }
        }
        let visibility = visibility.unwrap_or_else(|| self.cfg.default_visibility.clone());
        let info = EntryInfo {
            id: m.id.clone(),
            title: title.clone(),
            kind: m.kind.clone(),
            labels,
            visibility: Some(visibility),
        };
        let title_inl = title.as_ref().map(|t| t.as_inlines().unwrap_or_else(|| vec![Inline::text(t.plain_text())]));
        P1 { module: Arc::new(m), info, title: title_inl }
    }

    fn p1_done(&self, id: &EntryId) -> Option<Arc<P1>> {
        self.p1.lock().unwrap().get(id).cloned()
    }

    fn is_visible(&self, id: &EntryId) -> bool {
        self.visible.contains(id)
    }

    /// Second pass of an entry (memoized).
    fn pass2(&self, id: &EntryId) -> Option<Arc<Module>> {
        if let Some(m) = self.p2.lock().unwrap().get(id) {
            return Some(m.clone());
        }
        let src = self.sources.get(id)?.clone();
        let host = ElabHost { f: self, me: id.clone(), pass2: true };
        let opts = ElabOptions { check_types: false, ..Default::default() };
        let m = Arc::new(helia_elab::elaborate_with(&host, id, &src, Pass::Render { target: Target::Html }, &opts));
        self.p2.lock().unwrap().insert(id.clone(), m.clone());
        Some(m)
    }

    // ------------------------------------------------------------- toc

    fn toc(&self, id: &EntryId) -> Vec<TocItem> {
        if let Some(t) = self.tocs.lock().unwrap().get(id) {
            return t.clone();
        }
        let mut visited = BTreeSet::new();
        let items = self.toc_items(id, 0, &mut visited);
        self.tocs.lock().unwrap().insert(id.clone(), items.clone());
        items
    }

    fn toc_items(&self, id: &EntryId, base: u8, visited: &mut BTreeSet<EntryId>) -> Vec<TocItem> {
        let Some(p) = self.p1_done(id) else { return vec![] };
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
                    if !self.is_visible(child) {
                        continue;
                    }
                    let level = opts.level.unwrap_or(base.saturating_add(1)).max(1);
                    let title = match &opts.title {
                        helia_core::TitleOpt::Custom(t) => Content::Inline(t.clone()),
                        _ => self
                            .p1_done(child)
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

    fn url_of(&self, id: &EntryId) -> Option<String> {
        self.is_visible(id).then(|| format!("{id}.html"))
    }

    fn setting(&self, key: &str, pass2: bool) -> Option<Value> {
        let c = &self.cfg;
        match key {
            "default-visibility" => Some(Value::str(&c.default_visibility)),
            "allow-html" if pass2 => Some(Value::Bool(c.allow_html)),
            "base-url" => c.base_url.as_deref().map(Value::str),
            "citation-style" => Some(Value::str(&c.citation_style)),
            "id-prefix" => Some(Value::str(&c.id_prefix)),
            "author" => c.author.as_deref().map(Value::str),
            "pretty-urls" => Some(Value::Bool(false)),
            "profile" if pass2 => Some(Value::str(&c.profile)),
            _ => None,
        }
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

// ------------------------------------------------------------------- host

struct ElabHost<'a> {
    f: &'a Project,
    me: EntryId,
    pass2: bool,
}

const NO_EXTERNS: &str = "externs do not run in the browser playground";

impl Host for ElabHost<'_> {
    fn read_entry(&self, id: &EntryId) -> Option<Arc<str>> {
        self.f.sources.get(id).cloned()
    }

    fn resolve_import(&self, id: &EntryId, name: &Symbol) -> Result<Value, Diagnostic> {
        match self.f.pass1(id)? {
            None => Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}` to import from"))),
            Some(p) => p
                .module
                .exports
                .get(name)
                .cloned()
                .ok_or_else(|| Diagnostic::error(codes::E_IMPORT, format!("entry `{id}` does not export `{name}`"))),
        }
    }

    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic> {
        match self.f.pass1(id)? {
            None => Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}` to import from"))),
            Some(p) => Ok(p.module.exports.keys().cloned().collect()),
        }
    }

    fn query(&self, program: &str, shape: Option<&Shape>) -> Result<Rows, Diagnostic> {
        if !self.pass2 {
            return Ok(Rows::default());
        }
        self.f.engine.run(&self.f.facts, program, shape, self.f.today)
    }

    fn call_extern(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        Err(Diagnostic::error(codes::E_EXTERN, format!("extern `{}`: {NO_EXTERNS}", req.spec.name)))
    }

    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        Err(Diagnostic::error(
            codes::E_CAPTURE,
            format!("capture of `{}`: captures are not available in the browser playground", req.path),
        ))
    }

    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        let name = name.trim_start_matches('/');
        match self.f.assets.get(name) {
            Some(url) => {
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_else(|| "bin".into());
                Ok(AssetRecord {
                    name: name.to_string(),
                    hash: Hash::of(name.as_bytes()),
                    mime: mime_for(&ext).into(),
                    size: 0,
                    url: url.clone(),
                })
            }
            None => Err(Diagnostic::error(codes::E_ASSET, format!("no asset `{name}` in the playground"))),
        }
    }

    fn kind(&self, name: &Symbol) -> Option<Arc<KindSpec>> {
        let decl = self.f.kind_declarers.get(name)?;
        if *decl == self.me || self.f.in_progress.lock().unwrap().contains(decl) {
            return None;
        }
        let p = self.f.pass1(decl).ok().flatten()?;
        p.module.exports.values().find_map(|v| match v {
            Value::Func(func) => match &func.repr {
                helia_core::FuncRepr::Kind(k) if k.name == *name => Some(k.clone()),
                _ => None,
            },
            _ => None,
        })
    }

    fn entry_info(&self, id: &EntryId) -> Option<EntryInfo> {
        if !self.f.sources.contains_key(id) {
            return None;
        }
        if self.pass2 {
            self.f.p1_done(id).map(|p| p.info.clone())
        } else {
            // First pass: existence and whether it is a reference, from the
            // prescan (never an elaboration, so no cycles).
            let is_ref = self.f.shows_reference.contains(id);
            Some(EntryInfo { id: id.clone(), kind: is_ref.then(|| Symbol::new("reference")), ..Default::default() })
        }
    }

    fn toc(&self, id: &EntryId) -> Vec<TocItem> {
        if !self.pass2 {
            return vec![];
        }
        self.f.toc(id)
    }

    fn today(&self) -> Date {
        self.f.today
    }

    fn entry_path(&self, id: &EntryId) -> Option<String> {
        self.f.paths.get(id).cloned()
    }

    fn setting(&self, key: &str) -> Option<Value> {
        self.f.setting(key, self.pass2)
    }

    fn format_citations(&self, keys: &[EntryId], _style: Option<&str>) -> Result<FormattedCitations, Diagnostic> {
        Ok(FormattedCitations {
            labels: keys.iter().enumerate().map(|(i, k)| (k.clone(), format!("[{}]", i + 1))).collect(),
            references: keys
                .iter()
                .map(|k| {
                    let t = self
                        .f
                        .p1_done(k)
                        .and_then(|p| p.info.title.clone())
                        .unwrap_or_else(|| Content::text(k.as_str()));
                    (k.clone(), t)
                })
                .collect(),
        })
    }
}

fn mime_for(ext: &str) -> &'static str {
    match ext {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "js" | "mjs" => "text/javascript",
        "ts" | "tsx" | "jsx" => "text/plain",
        "wasm" => "application/wasm",
        "json" => "application/json",
        "css" => "text/css",
        _ => "application/octet-stream",
    }
}

// ------------------------------------------------------------- rendering

struct RCtx<'a> {
    f: &'a Project,
    diags: RefCell<Vec<Diagnostic>>,
}

impl RenderCtx for RCtx<'_> {
    fn child(&self, id: &EntryId) -> Option<Arc<Content>> {
        if !self.f.is_visible(id) {
            return None;
        }
        let m = self.f.pass2(id)?;
        Some(Arc::new(m.transcluded.clone().unwrap_or_else(|| m.body.clone())))
    }

    fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>> {
        if !self.f.is_visible(id) {
            return None;
        }
        self.f.p1_done(id).and_then(|p| p.title.clone())
    }

    fn highlight(&self, lang: &str, text: &str) -> Arc<str> {
        Arc::from(crate::hl::highlight(lang, text))
    }

    fn asset_url(&self, hash: &Hash) -> String {
        for (name, url) in &self.f.assets {
            if Hash::of(name.as_bytes()) == *hash {
                return url.clone();
            }
        }
        format!("assets/{}.bin", hash.to_hex())
    }

    fn extern_result(&self, req: &ExternRequest) -> Option<Result<ExternResult, String>> {
        match &req.spec.run {
            // Typst math and fragments: left pending; the playground renders
            // the source client-side (see README).
            RunSpec::InProcess(_) => None,
            RunSpec::Command { .. } => {
                self.diags
                    .borrow_mut()
                    .push(Diagnostic::warning(codes::E_EXTERN, format!("extern `{}`: {NO_EXTERNS}", req.spec.name)));
                Some(Err(NO_EXTERNS.into()))
            }
        }
    }

    fn entry_url(&self, id: &EntryId) -> Option<String> {
        self.f.url_of(id)
    }

    fn target(&self) -> Target {
        Target::Html
    }

    fn allow_html(&self) -> bool {
        self.f.cfg.allow_html
    }
}

// ---------------------------------------------------------------- driver

/// Base first passes keyed by the hash they are valid for.
type BaseCache = Option<(Hash, HashMap<EntryId, Arc<P1>>)>;

thread_local! {
    /// First passes of the base library from the previous compile, with the
    /// key they are valid for.
    static BASE_CACHE: RefCell<BaseCache> = const { RefCell::new(None) };
}

impl Project {
    /// What base first passes depend on: base sources, settings, today, and
    /// which entry declares each kind.
    fn base_key(&self) -> Hash {
        let mut parts: Vec<String> = vec![];
        for (id, src) in &self.sources {
            if id.is_base() {
                parts.push(format!("{id}\u{0}{src}"));
            }
        }
        for (k, d) in &self.kind_declarers {
            parts.push(format!("kind\u{0}{k}\u{0}{d}"));
        }
        parts.push(format!("{:?}|{}", self.cfg, self.today));
        let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_bytes()).collect();
        Hash::of_parts(refs)
    }
}

/// Compile a mini project: pass 1 for every entry, the fact database, pass 2
/// and HTML for the requested user entries.
pub fn compile(input: &Input) -> Output {
    let mut f = Project::new(input);
    let mut diags: Vec<(EntryId, Diagnostic)> = vec![];

    // Pass 1, every entry (base entries too: their facts are queryable).
    // Base entries only depend on each other, the settings and the kind
    // declarers, so their first passes are reused between compiles.
    let key = f.base_key();
    BASE_CACHE.with(|c| {
        if let Some((k, cached)) = &*c.borrow()
            && *k == key
        {
            f.p1.lock().unwrap().extend(cached.iter().map(|(id, p)| (id.clone(), p.clone())));
        }
    });
    let ids: Vec<EntryId> = f.sources.keys().cloned().collect();
    for id in &ids {
        let _ = f.pass1(id);
    }
    BASE_CACHE.with(|c| {
        let base: HashMap<EntryId, Arc<P1>> =
            f.p1.lock().unwrap().iter().filter(|(id, _)| id.is_base()).map(|(id, p)| (id.clone(), p.clone())).collect();
        *c.borrow_mut() = Some((key, base));
    });
    let p1s: Vec<(EntryId, Arc<P1>)> = ids.iter().filter_map(|id| f.p1_done(id).map(|p| (id.clone(), p))).collect();
    let allowed: BTreeSet<&str> = f.cfg.visibilities.iter().map(String::as_str).collect();
    let visible: BTreeSet<EntryId> = p1s
        .iter()
        .filter(|(id, p)| f.user.contains(id) && allowed.contains(p.info.visibility.as_deref().unwrap_or("")))
        .map(|(id, _)| id.clone())
        .collect();
    // The profile's fact view: visible entries plus the base library.
    let mut store = helia_datalog::FactStore::new();
    for (id, p) in &p1s {
        if id.is_base() || visible.contains(id) {
            for fact in &p.module.facts {
                store.insert(fact.clone());
            }
        }
    }
    f.facts = store;
    f.visible = visible;
    for d in &f.rules_diags {
        diags.push((EntryId::new("@base/rules"), d.clone()));
    }

    let mut out = Output::default();
    for id in &f.user {
        if let Some(p) = f.p1_done(id) {
            for d in &p.module.diagnostics {
                diags.push((id.clone(), d.clone()));
            }
            out.titles.insert(id.to_string(), p.info.title.as_ref().map(|t| t.plain_text()).unwrap_or_default());
            out.kinds
                .insert(id.to_string(), p.module.kind.as_ref().map(|k| k.to_string()).unwrap_or_else(|| "note".into()));
            if input.facts.unwrap_or(true) {
                for fact in &p.module.facts {
                    out.facts.push(fact_out(fact));
                }
            }
        }
    }

    // Pass 2 and HTML.
    let render: Vec<EntryId> = match &input.render {
        Some(r) => r.iter().map(EntryId::new).filter(|id| f.user.contains(id)).collect(),
        None => f.user.iter().cloned().collect(),
    };
    for id in &render {
        let Some(m) = f.pass2(id) else { continue };
        for d in &m.diagnostics {
            diags.push((id.clone(), d.clone()));
        }
        let page = m.page.clone().unwrap_or_else(|| m.body.clone());
        let rctx = RCtx { f: &f, diags: RefCell::new(vec![]) };
        let r = helia_render::render_page(&page, id, &rctx, &helia_render::RenderOpts::default());
        for d in r.diagnostics.into_iter().chain(rctx.diags.into_inner()) {
            diags.push((id.clone(), d));
        }
        out.widgets.insert(id.to_string(), r.widgets.iter().map(|w| w.to_string()).collect());
        out.pages.insert(id.to_string(), r.body_html);
    }

    // Deduplicate (both passes report elaboration errors) and locate.
    let mut seen = BTreeSet::new();
    for (owner, d) in diags {
        let key = (
            d.code.to_string(),
            d.span.as_ref().map(|s| (s.entry.to_string(), s.range.start, s.range.end)),
            d.message.clone(),
        );
        if !seen.insert(key) {
            continue;
        }
        out.diagnostics.push(diag_out(&f, &owner, d));
    }
    out
}

fn diag_out(f: &Project, owner: &EntryId, d: Diagnostic) -> DiagOut {
    let entry = d.span.as_ref().map(|s| s.entry.clone()).unwrap_or_else(|| owner.clone());
    let mut o = DiagOut {
        entry: Some(entry.to_string()),
        code: d.code.to_string(),
        severity: match d.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        },
        message: d.message,
        notes: d.notes,
        start: None,
        end: None,
        line: None,
        col: None,
        end_line: None,
        end_col: None,
        from: None,
        to: None,
    };
    if let (Some(span), Some(src)) = (&d.span, f.sources.get(&entry)) {
        let (s, e) = (span.range.start.min(src.len()), span.range.end.min(src.len()));
        o.start = Some(s);
        o.end = Some(e);
        let (l1, c1, u1) = locate(src, s);
        let (l2, c2, u2) = locate(src, e);
        o.line = Some(l1);
        o.col = Some(c1);
        o.end_line = Some(l2);
        o.end_col = Some(c2);
        o.from = Some(u1);
        o.to = Some(u2);
    }
    o
}

/// Line (1-based), UTF-16 column and UTF-16 offset of a byte offset.
fn locate(src: &str, byte: usize) -> (usize, usize, usize) {
    let mut line = 1;
    let mut col = 0;
    let mut off = 0;
    for (i, ch) in src.char_indices() {
        if i >= byte {
            break;
        }
        let w = ch.len_utf16();
        off += w;
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += w;
        }
    }
    (line, col, off)
}

fn term_text(t: &Term) -> String {
    match t {
        Term::Entry(e) => e.to_string(),
        Term::Str(s) => s.to_string(),
        Term::Int(i) => i.to_string(),
        Term::Float(x) => x.to_string(),
        Term::Bool(b) => b.to_string(),
        Term::Date(d) => d.to_string(),
        Term::DateTime(d) => d.to_string(),
        Term::Content(c) => c.plain_text(),
        Term::Label(l) => l.to_string(),
    }
}

fn term_syntax(t: &Term) -> String {
    match t {
        Term::Str(_) | Term::Entry(_) => format!("{:?}", term_text(t)),
        Term::Content(c) => format!("[{}]", c.plain_text()),
        Term::Label(l) => format!("<{l}>"),
        _ => term_text(t),
    }
}

pub fn fact_out(f: &Fact) -> FactOut {
    let mut text = f.relation.to_string();
    for a in &f.args {
        text.push(' ');
        text.push_str(&term_syntax(a));
    }
    FactOut { relation: f.relation.to_string(), args: f.args.iter().map(term_text).collect(), text }
}
