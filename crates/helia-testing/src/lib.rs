//! Test support for every helia crate.
//!
//! - [`StubHost`]: a programmable [`Host`] with call counters (spies).
//! - [`StubRenderCtx`]: a programmable [`RenderCtx`].
//! - [`fixture_dir`] / [`load_fixture`]: locate and read `fixtures/<name>`.
//! - [`assert_snapshot!`] re-export and [`normalize_html`] for stable
//!   snapshots.
//! - [`fake_extern_path`]: the deterministic `fake-extern` binary.
//! - [`scripts_dir`]: shell scripts creating temporary git/jj repositories.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::codes;
use helia_core::*;

pub use insta;
pub use insta::{assert_debug_snapshot, assert_json_snapshot, assert_snapshot};

/// Pin the build date and "now" for deterministic tests. Call at the top of
/// any test that renders dates. Idempotent.
pub fn pin_time() {
    // SAFETY: tests call this before spawning threads that read the env; the
    // values are constant so concurrent calls write identical data.
    unsafe {
        std::env::set_var("HELIA_TODAY", "2026-09-24");
        std::env::set_var("HELIA_NOW", "2026-09-24T12:00:00");
    }
}

/// The pinned test date, 2026-09-24.
pub fn test_today() -> Date {
    Date::new(2026, 9, 24).unwrap()
}

/// Per-method call counters of a [`StubHost`].
#[derive(Default, Debug)]
pub struct Calls {
    pub read_entry: AtomicUsize,
    pub resolve_import: AtomicUsize,
    pub query: AtomicUsize,
    pub call_extern: AtomicUsize,
    pub capture: AtomicUsize,
    pub asset: AtomicUsize,
    pub kind: AtomicUsize,
    pub entry_info: AtomicUsize,
}

impl Calls {
    pub fn get(c: &AtomicUsize) -> usize {
        c.load(Ordering::SeqCst)
    }
}

type ExternFn = dyn Fn(&ExternRequest) -> Result<ExternResult, Diagnostic> + Send + Sync;
type QueryFn = dyn Fn(&str) -> Result<Rows, Diagnostic> + Send + Sync;

/// A programmable host. Every map is public; fill what the test needs.
///
/// Unknown entries/imports/assets produce the diagnostic the real host would
/// (`E-IMPORT`, `E-ASSET`, ...). Externs are answered by `extern_fn` if set,
/// else by `externs[key]`, else by an echo: `Text(stdin or args-json)` for
/// data externs, `Svg("<svg data-fake=..>")` otherwise.
#[derive(Default)]
pub struct StubHost {
    pub sources: BTreeMap<EntryId, Arc<str>>,
    /// `(entry, name) -> value` for `resolve_import`.
    pub imports: BTreeMap<(EntryId, Symbol), Value>,
    /// Entries in an import cycle (resolve_import returns E-IMPORT-CYCLE).
    pub cyclic: Vec<EntryId>,
    pub query_results: BTreeMap<String, Rows>,
    pub query_fn: Option<Box<QueryFn>>,
    pub externs: BTreeMap<Hash, ExternResult>,
    pub extern_fn: Option<Box<ExternFn>>,
    pub captures: Vec<(CaptureRequest, CaptureRecord)>,
    pub assets: BTreeMap<String, AssetRecord>,
    pub kinds: BTreeMap<Symbol, Arc<KindSpec>>,
    pub infos: BTreeMap<EntryId, EntryInfo>,
    pub tocs: BTreeMap<EntryId, Vec<TocItem>>,
    pub settings: BTreeMap<String, Value>,
    pub today: Option<Date>,
    pub calls: Calls,
    /// Log of every query program run, in order.
    pub query_log: Mutex<Vec<String>>,
}

impl StubHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register an entry: source text plus a minimal `EntryInfo`.
    pub fn with_entry(mut self, id: &str, src: &str) -> Self {
        let id = EntryId::new(id);
        self.sources.insert(id.clone(), Arc::from(src));
        self.infos.entry(id.clone()).or_insert(EntryInfo { id, ..Default::default() });
        self
    }

    /// Register an entry that exists (for link checks) with a title.
    pub fn with_info(mut self, id: &str, title: &str) -> Self {
        let id = EntryId::new(id);
        self.infos.insert(id.clone(), EntryInfo { id, title: Some(Content::text(title)), ..Default::default() });
        self
    }

    pub fn with_import(mut self, id: &str, name: &str, v: Value) -> Self {
        self.imports.insert((EntryId::new(id), Symbol::new(name)), v);
        self.infos.entry(EntryId::new(id)).or_insert(EntryInfo { id: EntryId::new(id), ..Default::default() });
        self
    }

    pub fn with_query(mut self, program: &str, rows: Rows) -> Self {
        self.query_results.insert(program.trim().to_string(), rows);
        self
    }

    pub fn with_asset(mut self, name: &str, bytes: &[u8], mime: &str) -> Self {
        let hash = Hash::of(bytes);
        let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("bin");
        self.assets.insert(
            name.to_string(),
            AssetRecord {
                name: name.into(),
                hash,
                mime: mime.into(),
                size: bytes.len() as u64,
                url: format!("/assets/{}.{ext}", hash.to_hex()),
            },
        );
        self
    }

    pub fn with_kind(mut self, k: KindSpec) -> Self {
        self.kinds.insert(k.name.clone(), Arc::new(k));
        self
    }
}

impl Host for StubHost {
    fn read_entry(&self, id: &EntryId) -> Option<Arc<str>> {
        self.calls.read_entry.fetch_add(1, Ordering::SeqCst);
        self.sources.get(id).cloned()
    }

    fn resolve_import(&self, id: &EntryId, name: &Symbol) -> Result<Value, Diagnostic> {
        self.calls.resolve_import.fetch_add(1, Ordering::SeqCst);
        if self.cyclic.contains(id) {
            return Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through {id}")));
        }
        self.imports.get(&(id.clone(), name.clone())).cloned().ok_or_else(|| {
            if self.infos.contains_key(id) || self.imports.keys().any(|(e, _)| e == id) {
                Diagnostic::error(codes::E_IMPORT, format!("entry {id} does not export {name}"))
            } else {
                Diagnostic::error(codes::E_IMPORT, format!("no entry {id}"))
            }
        })
    }

    fn exports(&self, id: &EntryId) -> Result<Vec<Symbol>, Diagnostic> {
        if self.cyclic.contains(id) {
            return Err(Diagnostic::error(codes::E_IMPORT_CYCLE, format!("import cycle through {id}")));
        }
        let v: Vec<_> = self.imports.keys().filter(|(e, _)| e == id).map(|(_, n)| n.clone()).collect();
        if v.is_empty() && !self.infos.contains_key(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no entry {id}")));
        }
        Ok(v)
    }

    fn query(&self, program: &str, _shape: Option<&Shape>) -> Result<Rows, Diagnostic> {
        self.calls.query.fetch_add(1, Ordering::SeqCst);
        self.query_log.lock().unwrap().push(program.to_string());
        if let Some(f) = &self.query_fn {
            return f(program);
        }
        Ok(self.query_results.get(program.trim()).cloned().unwrap_or_default())
    }

    fn call_extern(&self, req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
        self.calls.call_extern.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = &self.extern_fn {
            return f(req);
        }
        if let Some(r) = self.externs.get(&req.key) {
            return Ok(r.clone());
        }
        let payload = req.stdin.as_deref().map(str::to_string).unwrap_or_else(|| {
            let obj: serde_json::Map<_, _> = req.args.iter().map(|(k, v)| (k.to_string(), v.to_json())).collect();
            serde_json::Value::Object(obj).to_string()
        });
        Ok(match req.spec.returns {
            ReturnType::Json => ExternResult::Json(
                serde_json::from_str(&payload).map(|j| Value::from_json(&j)).unwrap_or(Value::str(&payload)),
            ),
            ReturnType::Text => ExternResult::Text(payload.into()),
            _ => ExternResult::Svg(
                format!("<svg xmlns=\"http://www.w3.org/2000/svg\" data-fake=\"{}\"></svg>", &req.key.to_hex()[..16])
                    .into(),
            ),
        })
    }

    fn capture(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        self.calls.capture.fetch_add(1, Ordering::SeqCst);
        self.captures
            .iter()
            .find(|(r, _)| r.source == req.source && r.path == req.path && r.rev == req.rev)
            .map(|(_, rec)| rec.clone())
            .ok_or_else(|| Diagnostic::error(codes::E_CAPTURE, format!("no capture {}:{}", req.source.0, req.path)))
    }

    fn asset(&self, name: &str) -> Result<AssetRecord, Diagnostic> {
        self.calls.asset.fetch_add(1, Ordering::SeqCst);
        self.assets.get(name).cloned().ok_or_else(|| Diagnostic::error(codes::E_ASSET, format!("no asset {name:?}")))
    }

    fn kind(&self, name: &Symbol) -> Option<Arc<KindSpec>> {
        self.calls.kind.fetch_add(1, Ordering::SeqCst);
        self.kinds.get(name).cloned()
    }

    fn entry_info(&self, id: &EntryId) -> Option<EntryInfo> {
        self.calls.entry_info.fetch_add(1, Ordering::SeqCst);
        self.infos.get(id).cloned()
    }

    fn toc(&self, id: &EntryId) -> Vec<TocItem> {
        self.tocs.get(id).cloned().unwrap_or_default()
    }

    fn today(&self) -> Date {
        self.today.unwrap_or_else(test_today)
    }

    fn setting(&self, key: &str) -> Option<Value> {
        self.settings.get(key).cloned()
    }
}

/// A programmable render context.
///
/// Highlighting wraps text in `<span class="hl">` (escaped); asset URLs are
/// `/assets/<hex>`; entry URLs are `/<id>.html` unless the entry is in
/// `hidden`; extern results come from `externs` (missing = pending).
pub struct StubRenderCtx {
    pub children: BTreeMap<EntryId, Arc<Content>>,
    pub titles: BTreeMap<EntryId, Vec<Inline>>,
    pub externs: BTreeMap<Hash, Result<ExternResult, String>>,
    pub hidden: Vec<EntryId>,
    pub target: Target,
    pub allow_html: bool,
}

impl Default for StubRenderCtx {
    fn default() -> Self {
        Self {
            children: BTreeMap::new(),
            titles: BTreeMap::new(),
            externs: BTreeMap::new(),
            hidden: vec![],
            target: Target::Html,
            allow_html: true,
        }
    }
}

impl StubRenderCtx {
    pub fn new(target: Target) -> Self {
        Self { target, ..Default::default() }
    }
    pub fn with_child(mut self, id: &str, title: &str, c: Content) -> Self {
        self.children.insert(EntryId::new(id), Arc::new(c));
        self.titles.insert(EntryId::new(id), vec![Inline::text(title)]);
        self
    }
    pub fn with_title(mut self, id: &str, title: &str) -> Self {
        self.titles.insert(EntryId::new(id), vec![Inline::text(title)]);
        self
    }
    pub fn with_extern(mut self, req: &ExternRequest, r: Result<ExternResult, String>) -> Self {
        self.externs.insert(req.key, r);
        self
    }
}

/// Minimal HTML escaping used by the stub highlighter.
pub fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

impl RenderCtx for StubRenderCtx {
    fn child(&self, id: &EntryId) -> Option<Arc<Content>> {
        if self.hidden.contains(id) {
            return None;
        }
        self.children.get(id).cloned()
    }
    fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>> {
        self.titles.get(id).cloned()
    }
    fn highlight(&self, lang: &str, text: &str) -> Arc<str> {
        format!("<span class=\"hl hl-{lang}\">{}</span>", escape_html(text)).into()
    }
    fn asset_url(&self, hash: &Hash) -> String {
        format!("/assets/{}", hash.to_hex())
    }
    fn extern_result(&self, req: &ExternRequest) -> Option<Result<ExternResult, String>> {
        self.externs.get(&req.key).cloned()
    }
    fn entry_url(&self, id: &EntryId) -> Option<String> {
        (!self.hidden.contains(id)).then(|| format!("/{id}.html"))
    }
    fn target(&self) -> Target {
        self.target
    }
    fn allow_html(&self) -> bool {
        self.allow_html
    }
}

// ---------------------------------------------------------------- fixtures

/// Workspace root (the directory containing `fixtures/`).
pub fn workspace_root() -> Utf8PathBuf {
    let here = Utf8Path::new(env!("CARGO_MANIFEST_DIR"));
    here.parent().and_then(|p| p.parent()).expect("crates/helia-testing lives two levels down").to_owned()
}

/// `fixtures/<name>`.
pub fn fixture_dir(name: &str) -> Utf8PathBuf {
    workspace_root().join("fixtures").join(name)
}

/// The base library directory.
pub fn base_dir() -> Utf8PathBuf {
    workspace_root().join("base")
}

/// All `.hel` files under `fixtures/<name>` (recursively), as
/// `(id, relative path, source)`, sorted by id.
pub fn load_fixture(name: &str) -> Vec<(EntryId, Utf8PathBuf, String)> {
    let root = fixture_dir(name);
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn walk(root: &Utf8Path, dir: &Utf8Path, out: &mut Vec<(EntryId, Utf8PathBuf, String)>) {
    let Ok(rd) = dir.read_dir_utf8() else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(root, p, out);
        } else if p.extension() == Some("hel") {
            let id = EntryId::new(p.file_stem().unwrap());
            let src = std::fs::read_to_string(p).unwrap();
            out.push((id, p.strip_prefix(root).unwrap().to_owned(), src));
        }
    }
}

/// A [`StubHost`] preloaded with every entry of a fixture project.
pub fn stub_host_for(name: &str) -> StubHost {
    let mut h = StubHost::new();
    for (id, _, src) in load_fixture(name) {
        h = h.with_entry(id.as_str(), &src);
    }
    h
}

/// Copy a fixture project into a fresh temp dir (for tests that write).
pub fn temp_fixture(name: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dst = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    copy_dir(&fixture_dir(name), &dst);
    (tmp, dst)
}

pub fn copy_dir(src: &Utf8Path, dst: &Utf8Path) {
    std::fs::create_dir_all(dst).unwrap();
    for e in src.read_dir_utf8().unwrap().flatten() {
        let to = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(e.path(), &to);
        } else {
            std::fs::copy(e.path(), &to).unwrap();
        }
    }
}

// ---------------------------------------------------------------- snapshots

/// Normalize HTML for snapshots: sort attributes within each start tag and
/// collapse runs of whitespace between tags. A string-level normalizer, good
/// enough for our own printer's output.
pub fn normalize_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        rest = &rest[lt..];
        let Some(gt) = find_tag_end(rest) else { break };
        let tag = &rest[..=gt];
        out.push_str(&normalize_tag(tag));
        rest = &rest[gt + 1..];
    }
    out.push_str(rest);
    let mut s = String::new();
    let mut prev_ws = false;
    for ch in out.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                s.push(if ch == '\n' { '\n' } else { ' ' });
            }
            prev_ws = true;
        } else {
            s.push(ch);
            prev_ws = false;
        }
    }
    s.trim().to_string()
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut q: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (q, c) {
            (None, '"' | '\'') => q = Some(c),
            (Some(x), c) if c == x => q = None,
            (None, '>') => return Some(i),
            _ => {}
        }
    }
    None
}

fn normalize_tag(tag: &str) -> String {
    if tag.starts_with("</") || tag.starts_with("<!") {
        return tag.to_string();
    }
    let inner = tag.trim_start_matches('<').trim_end_matches('>');
    let self_close = inner.ends_with('/');
    let inner = inner.trim_end_matches('/').trim();
    let (name, attrs) = inner.split_once(char::is_whitespace).unwrap_or((inner, ""));
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut q: Option<char> = None;
    for c in attrs.chars() {
        match (q, c) {
            (None, '"' | '\'') => {
                q = Some(c);
                cur.push(c)
            }
            (Some(x), c) if c == x => {
                q = None;
                cur.push(c)
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur))
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts.sort();
    let mut s = format!("<{name}");
    for p in parts {
        s.push(' ');
        s.push_str(&p);
    }
    if self_close {
        s.push_str(" /");
    }
    s.push('>');
    s
}

// ---------------------------------------------------------------- tools

/// Path of the `fake-extern` binary built from this crate. Tests in other
/// crates must list `helia-testing` as a dev-dependency; the binary is built on
/// demand with `cargo build -p helia-testing --bin fake-extern` if missing.
pub fn fake_extern_path() -> Utf8PathBuf {
    let target =
        std::env::var("CARGO_TARGET_DIR").map(Utf8PathBuf::from).unwrap_or_else(|_| workspace_root().join("target"));
    let target = if target.is_relative() { workspace_root().join(target) } else { target };
    let p = target.join("debug").join("fake-extern");
    if !p.exists() {
        let status = std::process::Command::new(env!("CARGO"))
            .args(["build", "-q", "-p", "helia-testing", "--bin", "fake-extern"])
            .current_dir(workspace_root())
            .status()
            .expect("cargo build fake-extern");
        assert!(status.success(), "building fake-extern failed");
    }
    p
}

/// Directory of helper scripts (`make-git-repo.sh`, `make-jj-repo.sh`).
pub fn scripts_dir() -> Utf8PathBuf {
    Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts")
}

/// Run a helper script with args, returning stdout (trimmed). Panics on
/// failure.
pub fn run_script(name: &str, args: &[&str]) -> String {
    let out = std::process::Command::new("bash").arg(scripts_dir().join(name)).args(args).output().expect("run script");
    assert!(out.status.success(), "{name} failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_sorts_attrs() {
        assert_eq!(normalize_html("<a  href=\"x\" class='y'>t</a>"), "<a class='y' href=\"x\">t</a>");
    }

    #[test]
    fn stub_extern_echo_and_spy() {
        let h = StubHost::new();
        let req = ExternRequest::typst_math("x^2", false);
        let r = h.call_extern(&req).unwrap();
        assert!(matches!(r, ExternResult::Svg(_)));
        assert_eq!(Calls::get(&h.calls.call_extern), 1);
    }
}
