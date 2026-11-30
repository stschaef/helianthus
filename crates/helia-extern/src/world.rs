//! The persistent in-process typst world.
//!
//! Fonts (the embedded `typst-assets` set plus configured font directories)
//! and the standard library are loaded once per [`TypstWorld`]; package files
//! are read once and cached. Each compilation borrows the shared state
//! through a short-lived `Job` that owns only the main source, so a single
//! world serves many threads concurrently. Typst's own `comemo` memoization
//! is process-wide, which is what makes a warm world fast.
//!
//! The world has no real project root: `read`, `image` and friends see only
//! files registered with [`TypstWorld::add_file`] (and package files), so
//! typst sources cannot reach the filesystem.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{DateTime, Diagnostic, codes};
use typst::diag::{FileError, FileResult, PackageError, Severity as TSeverity, SourceDiagnostic};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::package::PackageSpec;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook};
use typst::utils::LazyHash;
use typst::{Library, LibraryExt, World, WorldExt};
use typst_layout::PagedDocument;

use crate::mathml;
use crate::packages;
use crate::svg::{self, SvgKind};

/// Options for [`TypstWorld::new`].
#[derive(Clone, Debug, Default)]
pub struct TypstOpts {
    /// Where downloaded packages are stored (`<cache>/<namespace>/<name>/<version>`).
    pub package_cache: Option<Utf8PathBuf>,
    /// Additional read-only package roots searched before the cache (same
    /// layout), e.g. typst's local package directory.
    pub package_dirs: Vec<Utf8PathBuf>,
    /// Allow downloading missing `@preview` packages on first use.
    pub allow_network: bool,
    /// Extra directories scanned recursively for
    /// `.ttf`/`.otf`/`.ttc`/`.otc` fonts, added after the embedded fonts.
    pub font_dirs: Vec<Utf8PathBuf>,
}

impl TypstOpts {
    /// Add typst's conventional package directories
    /// (`$XDG_DATA_HOME/typst/packages`, `$XDG_CACHE_HOME/typst/packages`) if
    /// they exist. Not done by default so builds do not depend on the
    /// machine.
    pub fn with_system_package_dirs(mut self) -> Self {
        let home = std::env::var("HOME").ok().map(Utf8PathBuf::from);
        let data = std::env::var("XDG_DATA_HOME")
            .ok()
            .map(Utf8PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".local/share")));
        let cache = std::env::var("XDG_CACHE_HOME")
            .ok()
            .map(Utf8PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".cache")));
        for d in [data, cache].into_iter().flatten() {
            let p = d.join("typst/packages");
            if p.is_dir() {
                self.package_dirs.push(p);
            }
        }
        self
    }
}

/// Font size used for math and fragment rendering; SVG dimensions are
/// reported in `em` relative to it.
pub const RENDER_FONT_SIZE_PT: f64 = 10.0;

const MATH_PRELUDE: &str = "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
#set text(size: 10pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n";

/// Fragments use glyph bounds as text edges too: with the default
/// cap-height/baseline edges, tall inline content (a fraction in `$dv(f, x)$`)
/// overflows the auto-sized page and is clipped by the SVG viewBox.
const FRAGMENT_PRELUDE: &str = "#set page(width: auto, height: auto, margin: 0pt, fill: none)\n\
#set text(size: 10pt, top-edge: \"bounds\", bottom-edge: \"bounds\")\n";

/// A handle to the shared world. Cheap to clone; `Send + Sync`.
#[derive(Clone)]
pub struct TypstWorld {
    inner: Arc<Inner>,
}

struct Inner {
    library: LazyHash<Library>,
    book: LazyHash<FontBook>,
    fonts: Vec<Font>,
    opts: TypstOpts,
    /// Package files, by id.
    package_files: RwLock<HashMap<FileId, FileResult<Bytes>>>,
    /// Package sources, by id.
    package_sources: RwLock<HashMap<FileId, FileResult<Source>>>,
    /// Virtual project files (`add_file`), by normalized path with slash.
    virtual_files: RwLock<HashMap<String, Bytes>>,
    /// Serializes package downloads.
    fetch_lock: Mutex<()>,
    /// Rendered SVGs by (kind, source): successful renders only.
    memo: Mutex<HashMap<(u8, String), String>>,
}

/// Maximum number of memoized renders kept in memory.
const MEMO_CAP: usize = 50_000;

impl std::fmt::Debug for TypstWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TypstWorld").field("fonts", &self.inner.fonts.len()).field("opts", &self.inner.opts).finish()
    }
}

/// Math markup for an HTML page (see [`TypstWorld::render_math_html`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathMarkup {
    /// A `<math>` element.
    MathMl(String),
    /// A themable SVG (the fallback).
    Svg(String),
}

/// Output of a successful document compilation.
pub struct Compiled {
    pub document: PagedDocument,
    /// Typst warnings (mapped to `E-TYPST` warnings).
    pub warnings: Vec<Diagnostic>,
}

impl TypstWorld {
    /// Load fonts and the standard library. This is the expensive step; keep
    /// the world for the process lifetime.
    pub fn new(opts: TypstOpts) -> Self {
        let mut fonts: Vec<Font> = Vec::new();
        for data in typst_assets::fonts() {
            fonts.extend(Font::iter(Bytes::new(data)));
        }
        let mut extra = Vec::new();
        for d in &opts.font_dirs {
            collect_font_files(d.as_std_path(), &mut extra);
        }
        extra.sort();
        for p in extra {
            if let Ok(data) = std::fs::read(&p) {
                fonts.extend(Font::iter(Bytes::new(data)));
            }
        }
        let book = FontBook::from_fonts(&fonts);
        TypstWorld {
            inner: Arc::new(Inner {
                // The HTML feature enables typst's HTML target, used for
                // MathML math (`render_math_html`); paged output is unaffected.
                library: LazyHash::new(
                    Library::builder().with_features([typst::Feature::Html].into_iter().collect()).build(),
                ),
                book: LazyHash::new(book),
                fonts,
                opts,
                package_files: RwLock::new(HashMap::new()),
                package_sources: RwLock::new(HashMap::new()),
                virtual_files: RwLock::new(HashMap::new()),
                fetch_lock: Mutex::new(()),
                memo: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The options this world was created with.
    pub fn opts(&self) -> &TypstOpts {
        &self.inner.opts
    }

    /// Number of loaded font faces.
    pub fn font_count(&self) -> usize {
        self.inner.fonts.len()
    }

    /// Font family names known to the world (lowercase), sorted.
    pub fn font_families(&self) -> Vec<String> {
        self.inner.book.families().map(|(f, _)| f.to_lowercase()).collect()
    }

    /// Register a virtual project file (e.g. an image for PDF export),
    /// reachable from typst as `path` (relative paths resolve from `/`).
    pub fn add_file(&self, path: &str, bytes: Vec<u8>) {
        let key = normalize_vpath(path);
        self.inner.virtual_files.write().unwrap().insert(key, Bytes::new(bytes));
    }

    /// Whether a virtual file is registered.
    pub fn has_file(&self, path: &str) -> bool {
        self.inner.virtual_files.read().unwrap().contains_key(&normalize_vpath(path))
    }

    /// Drop memoized typst results not used in the last `max_age`
    /// compilations' worth of evictions (see `comemo::evict`). Long-running
    /// daemons should call this periodically.
    pub fn evict(max_age: usize) {
        typst::comemo::evict(max_age);
    }

    /// Compile a complete typst document.
    pub fn compile(&self, source: &str, now: Option<DateTime>) -> Result<Compiled, Vec<Diagnostic>> {
        self.compile_inner(source.to_string(), 0, now)
    }

    fn compile_inner(&self, text: String, prelude: usize, now: Option<DateTime>) -> Result<Compiled, Vec<Diagnostic>> {
        let job = Job::new(&self.inner, text, prelude, now);
        let warned = typst::compile::<PagedDocument>(&job);
        let warnings = warned.warnings.iter().map(|d| job.convert(d)).collect();
        match warned.output {
            Ok(document) => Ok(Compiled { document, warnings }),
            Err(errors) => {
                let mut out: Vec<Diagnostic> = errors.iter().map(|d| job.convert(d)).collect();
                out.extend(warnings);
                Err(out)
            }
        }
    }

    /// Render typst math (`$src$` inline, `$ src $` block) to a themable SVG
    /// (see [`crate::svg`]). Successful renders are memoized in the world.
    pub fn render_math(&self, src: &str, block: bool) -> Result<String, Diagnostic> {
        self.memoized(u8::from(block), src, || self.render_math_uncached(src, block))
    }

    /// Render typst math without consulting the world's render memo.
    pub fn render_math_uncached(&self, src: &str, block: bool) -> Result<String, Diagnostic> {
        if src.contains('$') && !balanced_dollars(src) {
            return Err(Diagnostic::error(codes::E_TYPST, "math source contains an unescaped `$`"));
        }
        let text = if block { format!("{MATH_PRELUDE}$ {src} $") } else { format!("{MATH_PRELUDE}${src}$") };
        let doc = self
            .compile_inner(text, MATH_PRELUDE.len() + if block { 2 } else { 1 }, None)
            .map_err(first_error)?
            .document;
        let page = doc.pages().first().ok_or_else(|| Diagnostic::error(codes::E_TYPST, "math produced no page"))?;
        let raw = typst_svg::svg(page, &typst_svg::SvgOptions::default());
        let baseline = if block { None } else { svg::find_baseline(&page.frame) };
        Ok(svg::postprocess(
            &raw,
            page.frame.width().to_pt(),
            page.frame.height().to_pt(),
            baseline.map(|b| b.to_pt()),
            if block { SvgKind::MathBlock } else { SvgKind::MathInline },
        ))
    }

    /// Render typst math for an HTML page: MathML when `mathml` is set and
    /// typst's HTML target can express the formula, else the themable SVG
    /// of [`TypstWorld::render_math`]. Memoized.
    ///
    /// Fallback rule: the MathML attempt is discarded (and the SVG path
    /// used, whose errors are the ones reported) when the formula names
    /// styling typst's HTML export drops silently (`text`, `fill`, `stroke`,
    /// colours: [`mathml::dropped_style`]), when the HTML compilation
    /// fails, emits any warning (typst warns when it drops content such as
    /// `cancel`, `overline` or skewed fractions), or produces anything but
    /// a single `<math>` element made of MathML elements (a `box`, `place`,
    /// image or embedded frame in the formula becomes HTML or SVG inside the
    /// math, which browsers do not lay out as math).
    pub fn render_math_html(&self, src: &str, block: bool, mathml: bool) -> Result<MathMarkup, Diagnostic> {
        if mathml && let Some(m) = self.memo_get(3 + u8::from(block), src) {
            return Ok(MathMarkup::MathMl(m));
        }
        if mathml && let Ok(m) = self.render_mathml_uncached(src, block) {
            self.memo_put(3 + u8::from(block), src, m.clone());
            return Ok(MathMarkup::MathMl(m));
        }
        self.render_math(src, block).map(MathMarkup::Svg)
    }

    /// Try to render math to a `<math>` element. `Err` carries the reason
    /// the formula needs the SVG fallback (see
    /// [`TypstWorld::render_math_html`]).
    pub fn render_mathml_uncached(&self, src: &str, block: bool) -> Result<String, String> {
        if src.contains('$') && !balanced_dollars(src) {
            return Err("unescaped `$`".into());
        }
        if let Some(style) = mathml::dropped_style(src) {
            return Err(format!("uses `{style}`, which MathML output would drop"));
        }
        let text = if block { format!("$ {src} $") } else { format!("${src}$") };
        let job = Job::new(&self.inner, text, if block { 2 } else { 1 }, None);
        let warned = typst::compile::<typst_html::HtmlDocument>(&job);
        // Typst always warns that HTML export is experimental; anything else
        // means content was dropped or degraded.
        if let Some(w) =
            warned.warnings.iter().find(|w| !w.message.starts_with("html export is under active development"))
        {
            return Err(format!("warning: {}", w.message));
        }
        let doc =
            warned.output.map_err(|e| format!("error: {}", e.first().map(|d| d.message.as_str()).unwrap_or("")))?;
        let html = typst_html::html(&doc, &typst_html::HtmlOptions::default())
            .map_err(|e| format!("html: {}", e.first().map(|d| d.message.as_str()).unwrap_or("")))?;
        let math = mathml::extract(&html).ok_or_else(|| "output is not plain MathML".to_string())?;
        Ok(mathml::polish(&math))
    }

    /// Typst's equation CSS (the `<style>` its HTML export adds to documents
    /// with math), as produced by this typst version.
    pub fn mathml_css(&self) -> Option<String> {
        let job = Job::new(&self.inner, "$x$".into(), 0, None);
        let doc = typst::compile::<typst_html::HtmlDocument>(&job).output.ok()?;
        let html = typst_html::html(&doc, &typst_html::HtmlOptions::default()).ok()?;
        mathml::extract_style(&html).map(str::to_string)
    }

    /// Render a typst document fragment (markup, may import packages) to a
    /// themable SVG. Multiple pages are stacked. Memoized like math.
    pub fn render_fragment(&self, src: &str) -> Result<String, Diagnostic> {
        self.memoized(2, src, || self.render_fragment_uncached(src))
    }

    fn memoized(
        &self,
        kind: u8,
        src: &str,
        f: impl FnOnce() -> Result<String, Diagnostic>,
    ) -> Result<String, Diagnostic> {
        if let Some(s) = self.memo_get(kind, src) {
            return Ok(s);
        }
        let out = f()?;
        self.memo_put(kind, src, out.clone());
        Ok(out)
    }

    fn memo_get(&self, kind: u8, src: &str) -> Option<String> {
        self.inner.memo.lock().unwrap().get(&(kind, src.to_string())).cloned()
    }

    fn memo_put(&self, kind: u8, src: &str, out: String) {
        let mut memo = self.inner.memo.lock().unwrap();
        if memo.len() >= MEMO_CAP {
            memo.clear();
        }
        memo.insert((kind, src.to_string()), out);
    }

    /// Render a fragment without consulting the world's render memo.
    pub fn render_fragment_uncached(&self, src: &str) -> Result<String, Diagnostic> {
        let text = format!("{FRAGMENT_PRELUDE}{src}");
        let doc = self.compile_inner(text, FRAGMENT_PRELUDE.len(), None).map_err(first_error)?.document;
        let pages = doc.pages();
        if pages.is_empty() {
            return Err(Diagnostic::error(codes::E_TYPST, "fragment produced no page"));
        }
        let opts = typst_svg::SvgOptions::default();
        let (raw, w, h) = if pages.len() == 1 {
            (typst_svg::svg(&pages[0], &opts), pages[0].frame.width().to_pt(), pages[0].frame.height().to_pt())
        } else {
            let w = pages.iter().map(|p| p.frame.width().to_pt()).fold(0.0, f64::max);
            let h = pages.iter().map(|p| p.frame.height().to_pt()).sum();
            (typst_svg::svg_merged(&doc, &opts, typst::layout::Abs::zero()), w, h)
        };
        Ok(svg::postprocess(&raw, w, h, None, SvgKind::Fragment))
    }

    /// Compile a full document to PDF with the creation date pinned to
    /// `now` (callers pass `DateTime::now()`, which honours `HELIA_NOW`).
    /// Warnings are dropped; use [`TypstWorld::compile_pdf_with_warnings`]
    /// to keep them.
    pub fn compile_pdf(&self, source: &str, now: DateTime) -> Result<Vec<u8>, Vec<Diagnostic>> {
        self.compile_pdf_with_warnings(source, now).map(|(b, _)| b)
    }

    /// Like [`TypstWorld::compile_pdf`], also returning typst warnings.
    pub fn compile_pdf_with_warnings(
        &self,
        source: &str,
        now: DateTime,
    ) -> Result<(Vec<u8>, Vec<Diagnostic>), Vec<Diagnostic>> {
        let compiled = self.compile(source, Some(now))?;
        let dt = to_typst_datetime(now);
        let opts = typst_pdf::PdfOptions {
            ident: typst::foundations::Smart::Custom(blake3::hash(source.as_bytes()).to_hex()[..16].to_string()),
            creator: typst::foundations::Smart::Custom(Some("helia".into())),
            timestamp: dt.map(typst_pdf::Timestamp::new_utc),
            ..Default::default()
        };
        let bytes = typst_pdf::pdf(&compiled.document, &opts).map_err(|errs| {
            errs.iter()
                .map(|d| Diagnostic::error(codes::E_TYPST, format!("pdf export: {}", d.message)))
                .collect::<Vec<_>>()
        })?;
        Ok((bytes, compiled.warnings))
    }
}

fn first_error(mut v: Vec<Diagnostic>) -> Diagnostic {
    let i = v.iter().position(|d| d.is_error()).unwrap_or(0);
    if v.is_empty() {
        return Diagnostic::error(codes::E_TYPST, "typst compilation failed");
    }
    let mut d = v.swap_remove(i);
    for other in v.iter().filter(|o| o.is_error()) {
        d.notes.push(other.message.clone());
    }
    d
}

fn balanced_dollars(src: &str) -> bool {
    // A `$` is fine when escaped (`\$`) or inside a string literal.
    let mut in_str = false;
    let mut prev = '\0';
    for c in src.chars() {
        match c {
            '"' if prev != '\\' => in_str = !in_str,
            '$' if prev != '\\' && !in_str => return false,
            _ => {}
        }
        prev = if prev == '\\' && c == '\\' { '\0' } else { c };
    }
    true
}

fn normalize_vpath(path: &str) -> String {
    let p = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    VirtualPath::new(&p).map(|v| v.get_with_slash().to_string()).unwrap_or(p)
}

fn collect_font_files(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_font_files(&p, out);
        } else if let Some(ext) = p.extension().and_then(|e| e.to_str())
            && matches!(ext.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc" | "otc")
        {
            out.push(p);
        }
    }
}

pub(crate) fn to_typst_datetime(now: DateTime) -> Option<Datetime> {
    Datetime::from_ymd_hms(now.date.year, now.date.month, now.date.day, now.hour, now.minute, now.second)
}

fn main_id() -> FileId {
    static ID: std::sync::OnceLock<FileId> = std::sync::OnceLock::new();
    *ID.get_or_init(|| RootedPath::new(VirtualRoot::Project, VirtualPath::new("/main.typ").unwrap()).intern())
}

/// One compilation: the shared state plus the main source.
struct Job<'a> {
    inner: &'a Inner,
    main: Source,
    /// Bytes of generated prelude before the user source.
    prelude: usize,
    now: Option<DateTime>,
    /// Packages that could not be resolved during this job.
    missing: Mutex<Vec<String>>,
}

impl<'a> Job<'a> {
    fn new(inner: &'a Inner, text: String, prelude: usize, now: Option<DateTime>) -> Self {
        Job { inner, main: Source::new(main_id(), text), prelude, now, missing: Mutex::new(Vec::new()) }
    }

    fn convert(&self, d: &SourceDiagnostic) -> Diagnostic {
        let missing = self.missing.lock().unwrap();
        let is_pkg = !missing.is_empty() && (d.message.contains("package") || d.message.contains('@'));
        let code = if is_pkg { codes::E_PACKAGE } else { codes::E_TYPST };
        let mut msg = d.message.to_string();
        if let Some(range) = self.range(d.span)
            && d.span.id() == Some(main_id())
        {
            let full = self.main.text();
            let base = if range.start >= self.prelude { self.prelude } else { 0 };
            let text = &full[base..];
            let range = range.start - base..range.end.saturating_sub(base).max(range.start - base);
            let upto = &text[..range.start.min(text.len())];
            let line = upto.matches('\n').count() + 1;
            let col = upto.rfind('\n').map(|i| upto.len() - i).unwrap_or(upto.len() + 1);
            let snippet: String = text[range.clone()].chars().take(60).collect();
            msg = format!("{msg} (at {line}:{col}: `{snippet}`)");
        }
        let mut out = match d.severity {
            TSeverity::Error => Diagnostic::error(code, msg),
            TSeverity::Warning => Diagnostic::warning(code, msg),
        };
        for h in &d.hints {
            out.notes.push(format!("hint: {}", h.v));
        }
        if is_pkg {
            out.notes.push(format!(
                "missing package(s): {}; run `helia typst fetch` or allow network access",
                missing.join(", ")
            ));
        }
        out
    }

    fn package_root(&self, spec: &PackageSpec) -> Result<PathBuf, PackageError> {
        let opts = &self.inner.opts;
        let rel = format!("{}/{}/{}", spec.namespace, spec.name, spec.version);
        for d in opts.package_dirs.iter().chain(opts.package_cache.iter()) {
            let p = d.join(&rel);
            if p.is_dir() {
                return Ok(p.into_std_path_buf());
            }
        }
        if opts.allow_network
            && let Some(cache) = &opts.package_cache
        {
            let _g = self.inner.fetch_lock.lock().unwrap();
            let p = cache.join(&rel);
            if p.is_dir() {
                return Ok(p.into_std_path_buf());
            }
            let spec_s = spec.to_string();
            return match packages::fetch_package(&spec_s, cache) {
                Ok(p) => Ok(p.into_std_path_buf()),
                Err(d) => {
                    self.missing.lock().unwrap().push(spec_s);
                    Err(PackageError::NetworkFailed(Some(d.message.into())))
                }
            };
        }
        self.missing.lock().unwrap().push(spec.to_string());
        Err(PackageError::NotFound(spec.clone()))
    }

    fn read_package_file(&self, id: FileId, spec: &PackageSpec) -> FileResult<Bytes> {
        if let Some(r) = self.inner.package_files.read().unwrap().get(&id) {
            return r.clone();
        }
        let root = self.package_root(spec).map_err(FileError::Package)?;
        let path = id.get().vpath().realize(&root).map_err(FileError::Realize)?;
        let r = std::fs::read(&path).map(Bytes::new).map_err(|e| FileError::from_io(e, &path));
        self.inner.package_files.write().unwrap().insert(id, r.clone());
        r
    }
}

impl World for Job<'_> {
    fn library(&self) -> &LazyHash<Library> {
        &self.inner.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        &self.inner.book
    }

    fn main(&self) -> FileId {
        main_id()
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        if id == main_id() {
            return Ok(self.main.clone());
        }
        match id.get().root() {
            VirtualRoot::Project => {
                let key = id.get().vpath().get_with_slash().to_string();
                let bytes = self.inner.virtual_files.read().unwrap().get(&key).cloned();
                match bytes {
                    Some(b) => {
                        let text = std::str::from_utf8(&b).map_err(|_| FileError::InvalidUtf8)?;
                        Ok(Source::new(id, text.to_string()))
                    }
                    None => Err(FileError::NotFound(PathBuf::from(key))),
                }
            }
            VirtualRoot::Package(spec) => {
                if let Some(r) = self.inner.package_sources.read().unwrap().get(&id) {
                    return r.clone();
                }
                let r = self.read_package_file(id, spec).and_then(|b| {
                    let text = std::str::from_utf8(&b).map_err(|_| FileError::InvalidUtf8)?;
                    Ok(Source::new(id, text.to_string()))
                });
                // Do not cache failures caused by a missing package: a later
                // `helia typst fetch` should take effect without a restart.
                if !matches!(r, Err(FileError::Package(_))) {
                    self.inner.package_sources.write().unwrap().insert(id, r.clone());
                } else {
                    self.inner.package_files.write().unwrap().remove(&id);
                }
                r
            }
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        if id == main_id() {
            return Ok(Bytes::from_string(self.main.text().to_string()));
        }
        match id.get().root() {
            VirtualRoot::Project => {
                let key = id.get().vpath().get_with_slash().to_string();
                self.inner
                    .virtual_files
                    .read()
                    .unwrap()
                    .get(&key)
                    .cloned()
                    .ok_or(FileError::NotFound(PathBuf::from(key)))
            }
            VirtualRoot::Package(spec) => {
                let r = self.read_package_file(id, spec);
                if matches!(r, Err(FileError::Package(_))) {
                    self.inner.package_files.write().unwrap().remove(&id);
                }
                r
            }
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.inner.fonts.get(index).cloned()
    }

    fn today(&self, offset: Option<Duration>) -> Option<Datetime> {
        let now = self.now.unwrap_or_else(DateTime::now);
        let secs = now.to_unix() + offset.map(|o| (o.hours() * 3600.0) as i64).unwrap_or(0);
        let d = DateTime::from_unix(secs).date;
        Datetime::from_ymd(d.year, d.month, d.day)
    }
}

/// Look up where a package would live in `cache` (whether or not present).
pub fn package_path(cache: &Utf8Path, spec: &PackageSpec) -> Utf8PathBuf {
    cache.join(spec.namespace.as_str()).join(spec.name.as_str()).join(spec.version.to_string())
}
