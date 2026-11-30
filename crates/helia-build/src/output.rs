//! Writing the output directory: pages, sidecars, `graph.json`,
//! `facts.json`, assets, theme files, widget bundles, RSS, and the manifest
//! used to remove files that are no longer produced. Every write is skipped
//! when the bytes are unchanged.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, EntryId, Hash, Symbol, Term, codes};
use helia_render::DocHead;
use helia_widgets::WidgetBundle;
use rayon::prelude::*;
use serde_json::json;

use crate::ctx::ProfileCtx;
use crate::deps::{Dep, h};
use crate::project::{EntryOut, OutputState, P1, P2, Project, Rendered};
use crate::types::Event;

/// The generated file that sets `window.heliaThemeVersion` (with `[theme] js`).
pub(crate) const THEME_VERSION_FILE: &str = "helia/theme-version.js";

/// File name of the output manifest.
pub const MANIFEST: &str = ".helia-manifest";
/// The manifest name before the rename to Helianthus (read once, then removed).
pub const LEGACY_MANIFEST: &str = ".fx-manifest";

/// Page-independent parts of every document head.
pub(crate) struct Site {
    pub css: Vec<String>,
    pub scripts: Vec<String>,
    /// `[theme] head-js`, run in `<head>` before the page is drawn.
    pub head_scripts: Vec<String>,
    pub hash: Hash,
    /// Widget bundles by name.
    pub bundles: BTreeMap<Symbol, WidgetBundle>,
    pub prefix: &'static str,
    /// Widget props longer than this go to `widgets/data/` sidecars.
    pub props_limit: usize,
    /// `[project] home`, when this profile writes it: (entry, page URL).
    pub home: Option<(EntryId, String)>,
    /// `[theme] nav`: (entry, if the link is to one; label; URL), without
    /// entries this profile does not write.
    pub nav: Vec<(Option<EntryId>, String, String)>,
    /// Pages open with the top bar (`topbar` of the profile, else of `[theme]`).
    pub topbar: bool,
    /// `[build] feed`: the feed's (title, URL) for page heads.
    pub feed: Option<(String, String)>,
}

/// Accumulates what one build wrote.
pub(crate) struct Writer {
    pub dir: Utf8PathBuf,
    pub state: OutputState,
    /// Every file produced by this build (written or unchanged).
    pub produced: BTreeSet<String>,
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub rebuilt: BTreeSet<EntryId>,
    pub diags: Vec<crate::types::EntryDiagnostic>,
    /// Files of `state.files` found on disk, checked in parallel on the
    /// first [`Writer::keep`] of the build.
    present: Option<Option<std::collections::HashSet<String>>>,
    /// The state was loaded from disk by this writer (first build of the
    /// process for this output directory).
    cold: bool,
    /// `state.stamps` changed since the hashes file was written.
    stamps_dirty: bool,
}

/// (size, mtime in ns) of a file.
fn file_stamp(p: &Utf8Path) -> Option<(u64, u128)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()))
}

impl Writer {
    /// `hashes`: where the file hashes of this output directory persist
    /// between processes (see [`OutputState::stamps`]).
    pub fn new(dir: Utf8PathBuf, mut state: OutputState, hashes: Option<Utf8PathBuf>) -> Self {
        let cold = !state.loaded;
        if !state.loaded {
            state.loaded = true;
            let text = std::fs::read_to_string(dir.join(MANIFEST)).ok().or_else(|| {
                // An output directory written before the rename: adopt its
                // manifest (and remove it as stale on this build).
                let t = std::fs::read_to_string(dir.join(LEGACY_MANIFEST)).ok()?;
                Some(format!("{t}\n{LEGACY_MANIFEST}\n"))
            });
            for line in text.iter().flat_map(|t| t.lines()).filter(|l| !l.is_empty()) {
                state.files.entry(line.to_string()).or_insert(Hash::of(b"<unknown>"));
            }
            // Hashes of files still on disk as they were written.
            if let Some(text) = hashes.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
                let recs: Vec<(&str, Hash, (u64, u128))> = text
                    .lines()
                    .filter_map(|l| {
                        let mut it = l.splitn(4, ' ');
                        let hash = Hash::from_hex(it.next()?)?;
                        let size = it.next()?.parse().ok()?;
                        let mtime = it.next()?.parse().ok()?;
                        Some((it.next()?, hash, (size, mtime)))
                    })
                    .filter(|(rel, _, _)| state.files.contains_key(*rel))
                    .collect();
                let valid: Vec<_> =
                    recs.into_par_iter().filter(|(rel, _, st)| file_stamp(&dir.join(rel)) == Some(*st)).collect();
                for (rel, hash, st) in valid {
                    state.files.insert(rel.to_string(), hash);
                    state.stamps.insert(rel.to_string(), st);
                }
            }
        }
        state.hashes_path = hashes;
        Writer {
            dir,
            state,
            produced: BTreeSet::new(),
            written: 0,
            unchanged: 0,
            removed: 0,
            rebuilt: BTreeSet::new(),
            diags: vec![],
            present: None,
            cold,
            stamps_dirty: false,
        }
    }

    /// Write several files (in parallel), skipping unchanged ones.
    pub fn write_all(&mut self, f: &Project, files: Vec<(String, Arc<[u8]>)>) {
        let dir = &self.dir;
        let state = &self.state;
        let unknown = Hash::of(b"<unknown>");
        // (rel, hash, written?, stamp of a file just written or verified)
        type Written = (String, Hash, Result<bool, String>, Option<(u64, u128)>);
        let results: Vec<Written> = files
            .par_iter()
            .map(|(rel, bytes)| {
                let hh = Hash::of(bytes);
                let path = dir.join(rel);
                if state.files.get(rel) == Some(&hh) && path.is_file() {
                    return (rel.clone(), hh, Ok(false), None);
                }
                // Compare with the file on disk only when its hash is not
                // known (a known, different hash means it must be written).
                if state.files.get(rel).is_none_or(|k| *k == unknown)
                    && let Ok(existing) = std::fs::read(&path)
                    && Hash::of(&existing) == hh
                {
                    return (rel.clone(), hh, Ok(false), file_stamp(&path));
                }
                let r = helia_store::atomic_write(&path, bytes).map(|_| true).map_err(|e| format!("{path}: {e}"));
                let st = if r.is_ok() { file_stamp(&path) } else { None };
                (rel.clone(), hh, r, st)
            })
            .collect();
        for (rel, hh, r, st) in results {
            if let Some(st) = st {
                self.state.stamps.insert(rel.clone(), st);
                self.stamps_dirty = true;
            }
            self.produced.insert(rel.clone());
            match r {
                Ok(true) => {
                    f.log(Event::Write(rel.clone()));
                    self.written += 1;
                    self.state.files.insert(rel, hh);
                }
                Ok(false) => {
                    self.unchanged += 1;
                    self.state.files.insert(rel, hh);
                }
                Err(e) => self.diags.push(crate::types::EntryDiagnostic {
                    entry: None,
                    path: None,
                    diagnostic: Diagnostic::error(codes::E_IO, e),
                }),
            }
        }
    }

    /// Keep the files `section` produced for `id` when they came from the
    /// same pass results (pointer-equal) and `stamp` (config, date) and are
    /// all on disk. Returns `false` when the section must produce them anew.
    pub fn reuse(
        &mut self,
        section: &'static str,
        id: &EntryId,
        p1: &Arc<P1>,
        p2: Option<&Arc<P2>>,
        stamp: Hash,
    ) -> bool {
        let Some(m) = self.state.entry_outs.get(&(section, id.clone())) else { return false };
        let same_p2 = match (&m.p2, p2) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !(Arc::ptr_eq(&m.p1, p1) && same_p2 && m.stamp == stamp) {
            return false;
        }
        let rels = m.rels.clone();
        if !rels.iter().all(|r| self.present(r)) {
            return false;
        }
        for r in rels {
            self.produced.insert(r);
            self.unchanged += 1;
        }
        true
    }

    /// Record what `section` produced for `id` (for [`Writer::reuse`]).
    pub fn remember(
        &mut self,
        section: &'static str,
        id: &EntryId,
        p1: Arc<P1>,
        p2: Option<Arc<P2>>,
        stamp: Hash,
        rels: Vec<String>,
    ) {
        self.state.entry_outs.insert((section, id.clone()), EntryOut { p1, p2, stamp, rels });
    }

    /// Is `rel` a file of the manifest that is on disk?
    fn present(&mut self, rel: &str) -> bool {
        let dir = &self.dir;
        let files = &self.state.files;
        let stamps = &self.state.dir_stamps;
        // `None`: every file of the manifest is known to be present.
        let present = self.present.get_or_insert_with(|| {
            let unchanged = stamps.as_ref().is_some_and(|ds| {
                ds.par_iter().all(|(d, t)| std::fs::metadata(d).and_then(|m| m.modified()).is_ok_and(|m| m == *t))
            });
            (!unchanged)
                .then(|| files.par_iter().filter(|(r, _)| dir.join(r).is_file()).map(|(r, _)| r.clone()).collect())
        });
        files.contains_key(rel) && present.as_ref().is_none_or(|p| p.contains(rel))
    }

    /// Mark a file as produced without rewriting it (its inputs did not
    /// change since it was last written). Returns `false` (and marks
    /// nothing) when the file is missing on disk, so the caller rewrites it.
    pub fn keep(&mut self, rel: &str) -> bool {
        if self.present(rel) {
            self.produced.insert(rel.to_string());
            self.unchanged += 1;
            true
        } else {
            false
        }
    }

    /// Remove files produced by an earlier build but not by this one, and
    /// write the manifest.
    pub fn finish(&mut self, f: &Project) {
        let stale: Vec<String> = self
            .state
            .files
            .keys()
            .filter(|k| !self.produced.contains(*k) && k.as_str() != MANIFEST)
            .cloned()
            .collect();
        for rel in stale {
            let p = self.dir.join(&rel);
            if std::fs::remove_file(&p).is_ok() {
                f.log(Event::Remove(rel.clone()));
                self.removed += 1;
                remove_empty_parents(&self.dir, &p);
            }
            self.state.files.remove(&rel);
            self.state.stamps.remove(&rel);
            self.stamps_dirty = true;
            let id = rel.trim_end_matches(".html").trim_end_matches("/index.html");
            self.state.docs.remove(&EntryId::new(id));
        }
        let mut text = String::new();
        for rel in &self.produced {
            text.push_str(rel);
            text.push('\n');
        }
        self.write_all(f, vec![(MANIFEST.to_string(), Arc::from(text.into_bytes()))]);
        self.produced.remove(MANIFEST);
        self.persist_hashes();
        // Every file is in place unless a write failed.
        self.state.dir_stamps = (!self.diags.iter().any(|d| d.diagnostic.code == codes::E_IO)).then(|| {
            let dirs: BTreeSet<&Utf8Path> = self.state.files.keys().filter_map(|r| Utf8Path::new(r).parent()).collect();
            let dirs: Vec<Utf8PathBuf> = dirs.into_iter().map(|d| self.dir.join(d)).collect();
            dirs.into_par_iter()
                .filter_map(|d| {
                    let t = std::fs::metadata(&d).and_then(|m| m.modified()).ok()?;
                    Some((d, t))
                })
                .collect()
        });
    }
}

impl Writer {
    /// Write the known file hashes with their stamps (see
    /// [`OutputState::stamps`]): synchronously on a cold build (a one-shot
    /// `helia build` exits right after), else in the background, skipping a
    /// write superseded by a later build's. A stale or lost file is safe:
    /// entries whose stamp no longer matches the disk are simply re-read.
    fn persist_hashes(&mut self) {
        use std::sync::atomic::Ordering;
        let Some(path) = self.state.hashes_path.clone() else { return };
        if !self.stamps_dirty {
            return;
        }
        self.stamps_dirty = false;
        let recs: Vec<(String, Hash, (u64, u128))> = self
            .state
            .stamps
            .iter()
            .filter_map(|(rel, st)| Some((rel.clone(), *self.state.files.get(rel)?, *st)))
            .collect();
        let write = move || {
            let mut text = String::with_capacity(recs.len() * 120);
            for (rel, hash, (size, mtime)) in &recs {
                text.push_str(&format!("{} {size} {mtime} {rel}\n", hash.to_hex()));
            }
            let _ = helia_store::atomic_write(&path, text.as_bytes());
        };
        if self.cold {
            write();
            return;
        }
        let generation = self.state.persist_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = self.state.persist_gen.clone();
        let lock = self.state.persist_lock.clone();
        std::thread::spawn(move || {
            let _l = lock.lock();
            if latest.load(Ordering::SeqCst) == generation {
                write();
            }
        });
    }
}

/// An RFC 3339 timestamp (as JSON Feed requires), in UTC.
/// An Atom 1.0 feed (RFC 4287) of a JSON Feed's items (as `json_feed` writes them): the same
/// entries, with their HTML as escaped `content type="html"`, tags as categories, and the feed's
/// `updated` the newest entry's date.
fn atom_feed(feed: &serde_json::Value, base: &str) -> Vec<u8> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let items = feed.get("items").and_then(|i| i.as_array()).cloned().unwrap_or_default();
    let updated = items.iter().map(|i| s(i, "date_published")).max().unwrap_or_else(|| "1970-01-01T00:00:00Z".into());
    let mut out =
        String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<feed xmlns=\"http://www.w3.org/2005/Atom\">\n");
    out += &format!("  <title>{}</title>\n", esc(&s(feed, "title")));
    out += &format!("  <id>{}/</id>\n", esc(base));
    out += &format!("  <link rel=\"alternate\" type=\"text/html\" href=\"{}/\"/>\n", esc(base));
    out += &format!("  <link rel=\"self\" type=\"application/atom+xml\" href=\"{}/feed.xml\"/>\n", esc(base));
    out += &format!("  <updated>{updated}</updated>\n");
    for a in feed.get("authors").and_then(|a| a.as_array()).into_iter().flatten() {
        out += &format!("  <author><name>{}</name></author>\n", esc(&s(a, "name")));
    }
    if feed.get("authors").is_none() {
        // Atom asks every entry for an author; the feed's title stands in
        out += &format!("  <author><name>{}</name></author>\n", esc(&s(feed, "title")));
    }
    out += "  <generator uri=\"https://github.com/stschaef/helianthus\">helianthus</generator>\n";
    for i in &items {
        let date = s(i, "date_published");
        out += "  <entry>\n";
        out += &format!("    <title>{}</title>\n", esc(&s(i, "title")));
        out += &format!("    <id>{}</id>\n", esc(&s(i, "id")));
        out += &format!("    <link rel=\"alternate\" type=\"text/html\" href=\"{}\"/>\n", esc(&s(i, "url")));
        out += &format!("    <published>{date}</published>\n    <updated>{date}</updated>\n");
        for t in i.get("tags").and_then(|t| t.as_array()).into_iter().flatten() {
            if let Some(t) = t.as_str() {
                out += &format!("    <category term=\"{}\"/>\n", esc(t));
            }
        }
        out += &format!("    <content type=\"html\">{}</content>\n", esc(&s(i, "content_html")));
        out += "  </entry>\n";
    }
    out += "</feed>\n";
    out.into_bytes()
}

fn rfc3339(t: helia_core::DateTime) -> String {
    let d = t.date;
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", d.year, d.month, d.day, t.hour, t.minute, t.second)
}

/// The contents of a page body's `<div class="helia-body">` (the entry's
/// own text, without the layout's header and footer).
fn body_div(html: &str) -> Option<&str> {
    const OPEN: &str = "<div class=\"helia-body\">";
    let start = html.find(OPEN)? + OPEN.len();
    let mut depth = 1usize;
    let mut i = start;
    while let Some(k) = html[i..].find("<div").into_iter().chain(html[i..].find("</div>")).min() {
        let at = i + k;
        if html[at..].starts_with("</div>") {
            depth -= 1;
            if depth == 0 {
                return Some(html[start..at].trim());
            }
            i = at + 6;
        } else {
            depth += 1;
            i = at + 4;
        }
    }
    None
}

/// `html` with relative `href` and `src` URLs (and in-page `#anchors`)
/// resolved against `page` (an absolute URL), for use outside the site.
fn absolutize(html: &str, page: &str) -> String {
    let dir = &page[..page.rfind('/').map_or(page.len(), |i| i + 1)];
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(k) = [" href=\"", " src=\""].iter().filter_map(|a| rest.find(a).map(|i| (i, a.len()))).min() {
        let (i, n) = k;
        out.push_str(&rest[..i + n]);
        rest = &rest[i + n..];
        let end = rest.find('"').unwrap_or(rest.len());
        let v = &rest[..end];
        if let Some(anchor) = v.strip_prefix('#') {
            out.push_str(&format!("{page}#{anchor}"));
            rest = &rest[end..];
            continue;
        }
        if v.starts_with('/') && !v.starts_with("//") {
            // Root-relative: against the page's origin.
            let scheme_end = page.find("://").map_or(0, |i| i + 3);
            let origin = &page[..page[scheme_end..].find('/').map_or(page.len(), |i| scheme_end + i)];
            out.push_str(origin);
            out.push_str(v);
            rest = &rest[end..];
            continue;
        }
        let external = v.is_empty()
            || v.starts_with("//")
            || v.contains("://")
            || v.starts_with("mailto:")
            || v.starts_with("data:");
        if external {
            out.push_str(v);
        } else {
            out.push_str(&resolve(dir, v));
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `rel` resolved against the directory URL `dir` (ending in `/`).
fn resolve(dir: &str, rel: &str) -> String {
    let scheme_end = dir.find("://").map_or(0, |i| i + 3);
    let root_end = dir[scheme_end..].find('/').map_or(dir.len(), |i| scheme_end + i);
    let mut segs: Vec<&str> = dir[root_end..].split('/').filter(|s| !s.is_empty()).collect();
    let mut tail = Vec::new();
    for p in rel.split('/') {
        match p {
            ".." => {
                segs.pop();
            }
            "." => {}
            _ => tail.push(p),
        }
    }
    segs.extend(tail);
    format!("{}/{}", &dir[..root_end], segs.join("/"))
}

fn remove_empty_parents(root: &Utf8Path, p: &Utf8Path) {
    let mut cur = p.parent();
    while let Some(d) = cur {
        if d == root || !d.starts_with(root) {
            break;
        }
        if std::fs::remove_dir(d).is_err() {
            break;
        }
        cur = d.parent();
    }
}

impl Project {
    /// Relative output path of an entry's page.
    pub(crate) fn page_rel(&self, id: &EntryId) -> String {
        let safe = id.as_str().replace('/', "_");
        if self.config.build.pretty_urls { format!("{safe}/index.html") } else { format!("{safe}.html") }
    }

    fn sidecar_rel(&self, id: &EntryId) -> String {
        let safe = id.as_str().replace('/', "_");
        if self.config.build.pretty_urls { format!("{safe}/facts.json") } else { format!("{safe}.json") }
    }

    /// Theme files: `(output path, bytes)`.
    pub(crate) fn theme_files(&self) -> Vec<(String, Arc<[u8]>)> {
        let read = |rel: &str, fallback: &str| -> Arc<[u8]> {
            match self.base.file(rel).and_then(|p| std::fs::read(p).ok()) {
                Some(b) => Arc::from(b),
                None => Arc::from(fallback.as_bytes()),
            }
        };
        let mut v = vec![
            ("helia/theme.css".to_string(), read("theme/theme.css", helia_render::THEME_CSS)),
            ("helia/runtime.js".to_string(), read("theme/runtime.js", helia_render::RUNTIME_JS)),
        ];
        let hl = match self.base.file("theme/highlight.css").and_then(|p| std::fs::read(p).ok()) {
            Some(b) => Arc::from(b),
            None => Arc::from(helia_highlight::theme_css("GitHub", "OneHalfDark").into_bytes()),
        };
        v.push(("helia/highlight.css".to_string(), hl));
        if self.config.math.html == helia_core::config::MathHtml::Mathml {
            static FONT: std::sync::OnceLock<Arc<[u8]>> = std::sync::OnceLock::new();
            let font = FONT.get_or_init(|| Arc::from(helia_extern::mathml::math_font()));
            v.push((format!("helia/{}", helia_extern::mathml::MATH_FONT_FILE), font.clone()));
        }
        let mut theme = blake3::Hasher::new();
        for f in self.config.theme.css.iter().chain(&self.config.theme.js).chain(&self.config.theme.head_js) {
            if let Ok(b) = std::fs::read(self.root.join(f)) {
                theme.update(f.as_str().as_bytes());
                theme.update(&(b.len() as u64).to_le_bytes());
                theme.update(&b);
                v.push((f.as_str().trim_start_matches('/').to_string(), Arc::from(b)));
            }
        }
        // `window.heliaThemeVersion`: a hash of the theme's own files, so theme scripts can tell
        // what they stored (e.g. in localStorage) under an earlier version of themselves. Page
        // documents only reference the file, so editing the theme rewrites just this.
        if !self.config.theme.js.is_empty() {
            let hex = theme.finalize().to_hex();
            let js = format!("window.heliaThemeVersion = \"{}\";\n", &hex[..16]);
            v.push((THEME_VERSION_FILE.to_string(), Arc::from(js.into_bytes())));
        }
        v
    }

    pub(crate) fn site(
        &self,
        prof: &ProfileCtx,
        used_widgets: &BTreeSet<Symbol>,
        diags: &mut Vec<crate::types::EntryDiagnostic>,
    ) -> Site {
        let prefix = self.site_prefix();
        let mut css = vec![format!("{prefix}helia/theme.css"), format!("{prefix}helia/highlight.css")];
        if self.config.search.enabled {
            css.push(format!("{prefix}helia/search.css"));
        }
        for c in &self.config.theme.css {
            css.push(format!("{prefix}{}", c.as_str().trim_start_matches('/')));
        }
        let mut scripts = vec![format!("{prefix}helia/runtime.js")];
        if self.config.search.enabled {
            scripts.push(format!("{prefix}helia/search.js"));
        }
        for j in &self.config.theme.js {
            scripts.push(format!("{prefix}{}", j.as_str().trim_start_matches('/')));
        }
        let mut head_scripts: Vec<String> = self
            .config
            .theme
            .head_js
            .iter()
            .map(|j| format!("{prefix}{}", j.as_str().trim_start_matches('/')))
            .collect();
        if !self.config.theme.js.is_empty() {
            // first, so every theme script can read the version (theme_files)
            head_scripts.insert(0, format!("{prefix}{THEME_VERSION_FILE}"));
        }
        let bundles = self.widget_bundles(used_widgets, diags);
        let props_limit = self.data_config().inline_props_limit;
        let home = self.config.project.home.as_deref().map(EntryId::new).filter(|id| prof.is_visible(id)).map(|id| {
            let url = format!("{prefix}{}", self.page_rel(&id));
            (id, url)
        });
        let nav: Vec<(Option<EntryId>, String, String)> = self
            .config
            .theme
            .nav
            .iter()
            .filter_map(|item| match item {
                helia_core::config::NavItem::Entry(id) => {
                    let id = EntryId::new(id);
                    if !prof.is_visible(&id) {
                        return None;
                    }
                    let p1 = self.slots.get(&id).and_then(|s| s.p1())?;
                    let label = p1
                        .info
                        .title
                        .as_ref()
                        .map(|t| t.plain_text())
                        .filter(|t| !t.trim().is_empty())
                        .unwrap_or_else(|| id.to_string());
                    let url = format!("{prefix}{}", self.page_rel(&id));
                    Some((Some(id), label, url))
                }
                helia_core::config::NavItem::Link { label, url } => {
                    helia_render::url_is_safe(url, false).then(|| (None, label.clone(), url.clone()))
                }
            })
            .collect();
        let topbar = prof.profile.topbar.or(self.config.theme.topbar).unwrap_or(true);
        let hash = h(&(
            topbar,
            &css,
            &scripts,
            &head_scripts,
            bundles.iter().map(|(k, b)| (k, &b.file)).collect::<Vec<_>>(),
            props_limit as u64,
            home.as_ref().map(|(_, u)| u),
            &self.config.theme.site_name,
            nav.iter().map(|(_, l, u)| (l, u)).collect::<Vec<_>>(),
            self.config.build.feed,
        ));
        let feed = self.config.build.feed.then(|| (self.feed_title(), format!("{prefix}feed.xml")));
        Site { css, scripts, head_scripts, hash, bundles, prefix, props_limit, home, nav, topbar, feed }
    }

    /// Bundle the widgets used on written pages (cached by source hash).
    fn widget_bundles(
        &self,
        used: &BTreeSet<Symbol>,
        diags: &mut Vec<crate::types::EntryDiagnostic>,
    ) -> BTreeMap<Symbol, WidgetBundle> {
        let mut out = BTreeMap::new();
        if used.is_empty() {
            return out;
        }
        // widget-source(name, hash) facts, with the declaring entry.
        let mut sources: BTreeMap<Symbol, (Hash, EntryId)> = BTreeMap::new();
        for s in self.slots.values() {
            let Some(p) = s.p1() else { continue };
            for fact in p.facts.iter() {
                if fact.relation.as_str() == "widget-source"
                    && let (Some(n), Some(hx)) =
                        (fact.args.first().and_then(Term::as_text), fact.args.get(1).and_then(Term::as_text))
                    && let Some(hash) = Hash::from_hex(hx)
                {
                    // A project's own declaration wins over the base library's.
                    let e = sources.entry(Symbol::new(n)).or_insert((hash, s.id.clone()));
                    if self.slots.get(&e.1).is_some_and(|d| d.is_base()) && !s.is_base() {
                        *e = (hash, s.id.clone());
                    }
                }
            }
        }
        for name in used {
            let Some((hash, decl)) = sources.get(name) else {
                // Built-in widgets (base/widgets, prebuilt) when no entry declares one.
                if let Some(Ok(b)) = helia_widgets::builtin_bundle(&self.store, name.as_str()) {
                    out.insert(name.clone(), b);
                }
                continue;
            };
            let key = (name.clone(), *hash);
            let cached = self.bundles.lock().get(&key).cloned();
            let r = match cached {
                Some(r) => r,
                None => {
                    let src_name = self
                        .caches
                        .assets
                        .lock()
                        .values()
                        .find_map(|r| r.as_ref().ok().filter(|a| a.hash == *hash).map(|a| a.name.clone()))
                        .unwrap_or_else(|| format!("{name}.js"));
                    let r = match self.store.get(hash) {
                        Some(bytes) => self.bundler.bundle(name.as_str(), &src_name, &bytes),
                        None => Err(Diagnostic::error(
                            codes::E_WIDGET,
                            format!("widget `{name}`: source object {hash} missing from the store"),
                        )),
                    };
                    self.bundles.lock().insert(key, r.clone());
                    r
                }
            };
            match r {
                Ok(b) => {
                    out.insert(name.clone(), b);
                }
                Err(d) => diags.push(crate::types::EntryDiagnostic {
                    entry: Some(decl.clone()),
                    path: self.slots.get(decl).and_then(|s| s.rel_path().map(str::to_string)),
                    diagnostic: d,
                }),
            }
        }
        out
    }

    /// The full HTML document of a page.
    pub(crate) fn page_document(&self, id: &EntryId, r: &Rendered, site: &Site) -> String {
        let title = self
            .slots
            .get(id)
            .and_then(|s| s.p1())
            .and_then(|p| p.info.title.as_ref().map(|t| t.plain_text()))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| id.to_string());
        // `#set text(lang: ..)` is recorded as the `lang` meta field (B-06).
        let lang = self.slots.get(id).and_then(|s| s.p1()).and_then(|p| {
            p.facts.iter().find_map(|f| {
                (f.relation.as_str() == "meta" && f.args.get(1).and_then(helia_core::Term::as_text) == Some("lang"))
                    .then(|| f.args.get(2).and_then(helia_core::Term::as_text).map(str::to_string))
                    .flatten()
            })
        });
        let head = DocHead {
            title,
            lang,
            css: site.css.clone(),
            scripts: site.scripts.clone(),
            head_scripts: site.head_scripts.clone(),
            search: self.config.search.enabled,
            base_url: None,
            meta: vec![("generator".into(), "helia".into())],
            no_topbar: !site.topbar,
            home: site.home.as_ref().map(|(_, url)| url.clone()),
            home_current: site.home.as_ref().is_some_and(|(h, _)| h == id),
            site_name: self.config.theme.site_name.clone(),
            feed: site.feed.clone(),
            nav: site
                .nav
                .iter()
                .map(|(e, label, url)| helia_render::NavLink {
                    label: label.clone(),
                    url: url.clone(),
                    current: e.as_ref() == Some(id),
                })
                .collect(),
        };
        let (body, _) = crate::data::split_large_props(&r.body_html, site.prefix, site.props_limit);
        let mut doc = helia_render::render_document(&head, &body);
        let tags = helia_widgets::page_scripts(&r.widgets, &site.bundles, site.prefix);
        if !tags.is_empty()
            && let Some(pos) = doc.find("</head>")
        {
            let mut ins = String::new();
            for t in tags {
                ins.push_str(&t);
                ins.push('\n');
            }
            doc.insert_str(pos, &ins);
        }
        doc
    }

    /// Cache key of a page document.
    pub(crate) fn doc_key(&self, id: &EntryId, r: &Rendered, site: &Site) -> Hash {
        let th = self.slots.get(id).and_then(|s| s.p1()).map(|p| p.title_hash);
        h(&(r.body_hash, site.hash, th, &r.widgets))
    }

    /// Write the documents of the given pages.
    pub(crate) fn write_pages(&self, w: &mut Writer, pages: &[(EntryId, Arc<Rendered>)], site: &Site) {
        let mut files = Vec::new();
        let mut rels = Vec::new();
        for (id, r) in pages {
            // Large widget props live in sidecar files (always listed, so
            // a kept page keeps its sidecars). The body is only re-split when
            // it changed or a sidecar is missing.
            let skey = h(&(r.body_hash, site.prefix, site.props_limit));
            let kept = match w.state.sidecars.get(id) {
                Some((k, rels)) if *k == skey => {
                    let rels = rels.clone();
                    rels.iter().all(|rel| w.keep(rel))
                }
                _ => false,
            };
            if !kept {
                let split = crate::data::split_large_props(&r.body_html, site.prefix, site.props_limit).1;
                w.state.sidecars.insert(id.clone(), (skey, split.iter().map(|(rel, _)| rel.clone()).collect()));
                for (rel, bytes) in split {
                    files.push((rel, Arc::from(bytes)));
                }
            }
            let rel = self.page_rel(id);
            let key = self.doc_key(id, r, site);
            if let Some((k, dh)) = w.state.docs.get(id)
                && *k == key
                && w.state.files.get(&rel) == Some(dh)
                && w.keep(&rel)
            {
                continue;
            }
            rels.push((id.clone(), rel.clone(), key));
            files.push((rel, Arc::from(self.page_document(id, r, site).into_bytes())));
        }
        let before = w.written;
        let hashes: HashMap<String, Hash> = files.iter().map(|(r, b)| (r.clone(), Hash::of(b))).collect();
        w.write_all(self, files);
        let _ = before;
        for (id, rel, key) in rels {
            if let Some(hh) = hashes.get(&rel) {
                if w.state.files.get(&rel) == Some(hh) {
                    w.state.docs.insert(id.clone(), (key, *hh));
                }
                w.rebuilt.insert(id);
            }
        }
    }

    /// Sidecars, `facts.json`, `graph.json`, assets, theme, widgets, RSS.
    pub(crate) fn write_globals(&self, w: &mut Writer, prof: &ProfileCtx, site: &Site) {
        let mut ids: Vec<&EntryId> = prof.visible.iter().collect();
        ids.sort();
        let mut files: Vec<(String, Arc<[u8]>)> = Vec::new();

        // Per-entry sections reuse their files while the entry's pass
        // results, the config and the date are unchanged.
        let stamp = h(&(self.config_hash, self.today));
        // Facts naming an entry this profile does not write are left out of
        // every published fact file (sidecars, facts.json): a public `a`'s
        // `link(a, b)` to a private `b` would publish `b`'s ID.
        // Metadata naming an entry by a plain string (`phd-advisor:
        // "someone"`, an `entry-ref` field) counts as naming it.
        let unwritten =
            |e: &EntryId| !prof.is_visible(e) && self.slots.get(e).is_some_and(|s| !s.is_base() && !s.is_bib());
        let published = |f: &helia_core::Fact| crate::views::names_only(f, &|e| !unwritten(e));
        // Content arguments (bylines, titles) keep only the text of links to
        // unwritten entries.
        let scrub = |f: &helia_core::Fact| -> helia_core::Fact {
            if !f.args.iter().any(|t| matches!(t, Term::Content(_))) {
                return f.clone();
            }
            let keep = |e: &EntryId| !unwritten(e);
            let args = f
                .args
                .iter()
                .map(|t| match t {
                    Term::Content(c) => Term::Content(Arc::new(crate::external::scrub_unwritten(c, &keep))),
                    t => t.clone(),
                })
                .collect();
            helia_core::Fact { relation: f.relation.clone(), args }
        };
        let vis_key = h(&ids);

        // Sidecars (fact files: none when the profile leaves them out).
        let mut sidecars = Vec::new();
        let sidecar_ids: &[&EntryId] = if prof.profile.fact_files { &ids } else { &[] };
        for id in sidecar_ids {
            let Some(slot) = self.slots.get(*id) else { continue };
            let Some(p1) = slot.p1() else { continue };
            let p2 = slot.p2();
            if w.reuse("sidecar", id, &p1, p2.as_ref(), h(&(stamp, vis_key))) {
                continue;
            }
            let uses_today = p2.as_ref().is_some_and(|p| p.uses_today);
            let rel = self.sidecar_rel(id);
            w.remember("sidecar", id, p1.clone(), p2.clone(), h(&(stamp, vis_key)), vec![rel.clone()]);
            let key = h(&("sidecar", p1.facts_hash, vis_key, uses_today.then_some(self.today)));
            if w.state.globals.get(&rel) == Some(&key) && w.keep(&rel) {
                continue;
            }
            w.state.globals.insert(rel.clone(), key);
            sidecars.push((rel, (*id).clone(), p1, uses_today));
        }
        // Serialized in parallel, directly (the same bytes as a `json!` value
        // with keys in this order).
        #[derive(serde::Serialize)]
        struct Sidecar<'a> {
            id: &'a str,
            facts: &'a [helia_core::Fact],
            #[serde(skip_serializing_if = "Option::is_none")]
            today: Option<String>,
        }
        let today = self.today.to_string();
        files.par_extend(sidecars.into_par_iter().map(|(rel, id, p1, uses_today)| {
            let facts: Vec<helia_core::Fact> = p1.facts.iter().filter(|f| published(f)).map(scrub).collect();
            let v = Sidecar { id: id.as_str(), facts: &facts, today: uses_today.then(|| today.clone()) };
            let mut bytes = serde_json::to_vec(&v).unwrap_or_default();
            bytes.push(b'\n');
            (rel, Arc::from(bytes))
        }));

        // Citation files of reference entries, next to their pages (the
        // reference layout links them): `<id>.bib` and `<id>.yml`.
        let mut cites = Vec::new();
        for id in &ids {
            let Some(p1) = self.slots.get(*id).and_then(|s| s.p1()) else { continue };
            if w.reuse("cite", id, &p1, None, stamp) {
                continue;
            }
            if !self.is_reference(id) {
                w.remember("cite", id, p1, None, stamp, vec![]);
                continue;
            }
            let (bib, yml) = self.cite_file_rels(id);
            let key = h(&("cite", &p1.module.meta, &p1.info.title));
            if w.state.globals.get(&bib) == Some(&key) && w.keep(&bib) && w.keep(&yml) {
                w.remember("cite", id, p1, None, stamp, vec![bib, yml]);
                continue;
            }
            cites.push(((*id).clone(), p1, bib, yml, key));
        }
        // Formatted in parallel.
        let formatted: Vec<_> = cites
            .into_par_iter()
            .map(|c| {
                let d = self.entry_cite_data(&c.0);
                (c, d)
            })
            .collect();
        for ((id, p1, bib, yml, key), c) in formatted {
            let mut rels = vec![];
            if let Some(c) = c {
                files.push((bib.clone(), Arc::from(format!("{}\n", c.bibtex.trim()).into_bytes())));
                rels.push(bib.clone());
                if !c.hayagriva.is_empty() {
                    files.push((yml.clone(), Arc::from(c.hayagriva.into_bytes())));
                    rels.push(yml);
                }
                w.state.globals.insert(bib, key);
            }
            w.remember("cite", &id, p1, None, stamp, rels);
        }

        // Content documents for other Helianthus projects (helia-external).
        self.content_docs(w, &ids, &mut files);

        // facts.json and graph.json. The facts are the profile's view (what its queries see): only
        // facts stated by entries it writes (plus the base library and the bibliography), so a
        // private entry's facts never appear even when their first argument is not an entry
        // (`kind-of("its-kind", ..)`, `widget-source("its-widget", ..)`).
        let vis_hash = h(&ids);
        let view = self.fact_view(prof);
        let store: &helia_datalog::FactStore = view.as_deref().unwrap_or(&self.facts);
        let mut rels: Vec<&Symbol> = store.relations().collect();
        rels.sort();
        let rel_hashes: Vec<(&Symbol, Hash)> = rels.iter().map(|r| (*r, store.relation_hash(r).0)).collect();
        let fkey = h(&("facts", &vis_hash, &rel_hashes));
        if prof.profile.fact_files && !(w.state.globals.get("facts.json") == Some(&fkey) && w.keep("facts.json")) {
            let visible = |t: Option<&Term>| match t {
                Some(Term::Entry(e)) => prof.is_visible(e),
                _ => true,
            };
            let visible = |f: &helia_core::Fact| visible(f.args.first()) && published(f);
            // `{"facts":[..]}` assembled from per-relation chunks: a change
            // re-serializes only the relations whose facts changed.
            let mut bytes = b"{\"facts\":[".to_vec();
            let mut chunks = HashMap::new();
            let old = &w.state.fact_chunks;
            let fresh: Vec<(&Symbol, Hash, Arc<[u8]>)> = rel_hashes
                .par_iter()
                .map(|(r, rh)| {
                    let key = h(&(&vis_hash, rh));
                    let chunk = match old.get(*r) {
                        Some((k, c)) if *k == key => c.clone(),
                        _ => {
                            let mut fs: Vec<_> = store.facts(r).filter(|f| visible(f)).map(|f| scrub(&f)).collect();
                            fs.sort();
                            let array = serde_json::to_vec(&fs).unwrap_or_else(|_| b"[]".to_vec());
                            Arc::from(&array[1..array.len() - 1])
                        }
                    };
                    (*r, key, chunk)
                })
                .collect();
            bytes.reserve(fresh.iter().map(|(_, _, c)| c.len() + 1).sum::<usize>() + 3);
            for (r, key, chunk) in fresh {
                if !chunk.is_empty() {
                    if bytes.len() > 10 {
                        bytes.push(b',');
                    }
                    bytes.extend_from_slice(&chunk);
                }
                chunks.insert((*r).clone(), (key, chunk));
            }
            bytes.extend_from_slice(b"]}\n");
            w.state.fact_chunks = chunks;
            files.push(("facts.json".into(), Arc::from(bytes)));
            w.state.globals.insert("facts.json".into(), fkey);
        }
        let gkey = h(&(
            "graph",
            &vis_hash,
            rel_hashes
                .iter()
                .filter(|(r, _)| matches!(r.as_str(), "link" | "transclude" | "cites" | "title" | "tag" | "kind"))
                .collect::<Vec<_>>(),
            self.config.build.pretty_urls,
        ));
        if !(w.state.globals.get("graph.json") == Some(&gkey) && w.keep("graph.json")) {
            files.push(("graph.json".into(), Arc::from(self.graph_json(prof, &ids))));
            w.state.globals.insert("graph.json".into(), gkey);
        }

        // Assets referenced by written entries.
        let mut assets: BTreeMap<String, Hash> = BTreeMap::new();
        {
            let cache = self.caches.assets.lock();
            for id in &ids {
                let Some(slot) = self.slots.get(*id) else { continue };
                let (p1, p2) = (slot.p1(), slot.p2());
                let deps = p1.iter().flat_map(|p| &p.deps).chain(p2.iter().flat_map(|p| &p.deps));
                for n in deps.filter_map(|(d, _)| if let Dep::Asset(n) = d { Some(n) } else { None }) {
                    if prof.profile.withholds(n) {
                        continue;
                    }
                    if let Some(Ok(rec)) = cache.get(&**n) {
                        assets.insert(format!("assets/{}.{}", rec.hash.to_hex(), rec.ext()), rec.hash);
                    }
                }
            }
        }
        // Artifacts of `asset` externs (e.g. runner builds) used by written pages.
        assets.extend(self.extern_asset_files(&ids));
        for (rel, hash) in assets {
            if w.state.files.get(&rel) == Some(&hash) && w.keep(&rel) {
                continue;
            }
            if let Some(bytes) = self.store.get(&hash) {
                files.push((rel, Arc::from(bytes)));
            }
        }

        // Tangled files of literate chunks (`tangle/`).
        files.extend(self.literate_output(prof));

        // Theme, runtime, widgets.
        for (rel, bytes) in self.theme_files() {
            files.push((rel, bytes));
        }
        if !site.bundles.is_empty() {
            files.push((helia_widgets::RUNTIME_FILE.to_string(), Arc::from(helia_widgets::RUNTIME_JS.as_bytes())));
            for b in site.bundles.values() {
                if let Some(bytes) = self.bundler.bundle_bytes(b) {
                    files.push((b.file.clone(), Arc::from(bytes)));
                }
            }
        }

        // `/` opens the home page, unless an entry's page is already there.
        if let Some((home, _)) = &site.home
            && !ids.iter().any(|id| self.page_rel(id) == "index.html")
        {
            let target = self.page_rel(home).replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;");
            let html = format!(
                "<!DOCTYPE html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={target}\">\n<link rel=\"canonical\" href=\"{target}\">\n"
            );
            files.push(("index.html".into(), Arc::from(html.into_bytes())));
        }

        if self.config.build.feed {
            // Atom (`feed.xml`) is the feed pages advertise first: every reader takes it. Both
            // are made from the same items, so they never disagree.
            let json = self.json_feed(prof, &ids, &mut w.diags);
            let base = self.config.project.base_url.clone().unwrap_or_default();
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&json) {
                files.push(("feed.xml".into(), Arc::from(atom_feed(&v, base.trim_end_matches('/')))));
            }
            files.push(("feed.json".into(), Arc::from(json)));
        }

        // calendar.ics ([calendar] in helia.toml).
        match self.calendar_file(prof) {
            Some(Ok(file)) => files.push(file),
            Some(Err(d)) => w.diags.push(crate::types::EntryDiagnostic { entry: None, path: None, diagnostic: d }),
            None => {}
        }

        // Site search (`search/`, `helia/search.*`).
        self.search_files(w, prof, &mut files);

        // `[project] static`: copied verbatim; a generated file of the same
        // name wins.
        self.static_files(w, &mut files);

        // Content-addressed files keep their hash as the "written" hash.
        w.write_all(self, files);
    }

    /// The files of the `[project] static` directories, at their relative
    /// paths (dotfiles and dot-directories skipped). A path that the build
    /// also generates is reported (`E-CONFIG`) and left to the build.
    fn static_files(&self, w: &mut Writer, files: &mut Vec<(String, Arc<[u8]>)>) {
        let roots = self.config.static_roots();
        if roots.is_empty() {
            return;
        }
        let generated: std::collections::HashSet<&str> = files.iter().map(|(r, _)| r.as_str()).collect();
        let mut statics = Vec::new();
        let mut cache = self.caches.statics.lock();
        let mut seen = BTreeSet::new();
        for root in roots {
            let mut stack = vec![root.clone()];
            let mut found = Vec::new();
            while let Some(dir) = stack.pop() {
                let Ok(rd) = dir.read_dir_utf8() else { continue };
                for e in rd.flatten() {
                    if e.file_name().starts_with('.') {
                        continue;
                    }
                    let p = e.path().to_owned();
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.is_file() {
                        found.push(p);
                    }
                }
            }
            found.sort();
            for p in found {
                let Ok(rel) = p.strip_prefix(&root) else { continue };
                let rel = rel.as_str().replace('\\', "/");
                if rel == MANIFEST || !seen.insert(rel.clone()) {
                    continue;
                }
                if generated.contains(rel.as_str()) || w.produced.contains(&rel) {
                    w.diags.push(crate::types::EntryDiagnostic {
                        entry: None,
                        path: Some(p.strip_prefix(&self.root).map(|r| r.to_string()).unwrap_or_else(|_| p.to_string())),
                        diagnostic: Diagnostic::error(
                            codes::E_CONFIG,
                            format!("static file `{rel}` has the path of a generated file; the generated file is kept"),
                        ),
                    });
                    continue;
                }
                // Re-read only when the file's size or mtime changed.
                let stamp = file_stamp(&p);
                if let Some((st, b)) = cache.get(&p)
                    && stamp == Some(*st)
                {
                    statics.push((rel, b.clone()));
                    continue;
                }
                match std::fs::read(&p) {
                    Ok(b) => {
                        let b: Arc<[u8]> = Arc::from(b);
                        if let Some(st) = stamp {
                            cache.insert(p.clone(), (st, b.clone()));
                        }
                        statics.push((rel, b))
                    }
                    Err(e) => w.diags.push(crate::types::EntryDiagnostic {
                        entry: None,
                        path: Some(p.strip_prefix(&self.root).map(|r| r.to_string()).unwrap_or_else(|_| p.to_string())),
                        diagnostic: Diagnostic::error(codes::E_IO, format!("{p}: {e}")),
                    }),
                }
            }
        }
        drop(generated);
        files.extend(statics);
    }

    fn graph_json(&self, prof: &ProfileCtx, ids: &[&EntryId]) -> Vec<u8> {
        let mut nodes = Vec::new();
        for id in ids {
            let Some(p) = self.slots.get(*id).and_then(|s| s.p1()) else { continue };
            let tags: Vec<String> = p
                .facts
                .iter()
                .filter(|f| f.relation.as_str() == "tag")
                .filter_map(|f| f.args.get(1).and_then(Term::as_text).map(str::to_string))
                .collect();
            nodes.push(json!({
                "id": id.as_str(),
                "title": p.info.title.as_ref().map(|t| t.plain_text()).unwrap_or_default(),
                "kind": p.info.kind.as_ref().map(|k| k.as_str()).unwrap_or("note"),
                "url": self.url_of(prof, id, false),
                "tags": tags,
            }));
        }
        let mut edges = Vec::new();
        for rel in ["link", "transclude", "cites"] {
            let mut fs: Vec<_> = self.facts.facts(&Symbol::new(rel)).collect();
            fs.sort();
            for f in fs {
                if let (Some(Term::Entry(a)), Some(Term::Entry(b))) = (f.args.first(), f.args.get(1))
                    && prof.is_visible(a)
                    && prof.is_visible(b)
                {
                    edges.push(json!({ "from": a.as_str(), "to": b.as_str(), "kind": rel }));
                }
            }
        }
        let mut bytes = serde_json::to_vec(&json!({ "nodes": nodes, "edges": edges })).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }

    /// The feed's title: `[theme] site-name`, else the base URL.
    fn feed_title(&self) -> String {
        self.config
            .theme
            .site_name
            .clone()
            .or_else(|| self.config.project.base_url.clone())
            .unwrap_or_else(|| "Notes".into())
    }

    /// `feed.json` (JSON Feed 1.1, <https://jsonfeed.org/version/1.1>) of the
    /// dated entries the profile writes (unlisted ones left out), 50 items at
    /// most, newest first. Each item carries rendered bodies (math as
    /// MathML) with links made absolute, so it reads in a feed reader.
    ///
    /// By default an item is an entry. With `[build] feed-digest` an item is
    /// a weekly reflection (kind `weekly`): its body, then the entries it
    /// covers (dated after the previous reflection, up to its own date; the
    /// first covers seven days). Entries after the newest reflection wait,
    /// with a `W-FEED-REFLECTION` warning once that reflection is a week old.
    fn json_feed(
        &self,
        prof: &ProfileCtx,
        ids: &[&EntryId],
        diags: &mut Vec<crate::types::EntryDiagnostic>,
    ) -> Vec<u8> {
        let base = self.config.project.base_url.clone().unwrap_or_default();
        let base = base.trim_end_matches('/');
        let unlisted: std::collections::HashSet<String> = self
            .engine
            .run(&self.facts, "?X -: unlisted ?X", None, self.today)
            .map(|r| {
                r.rows
                    .into_iter()
                    .filter_map(|row| row.first().map(|t| t.as_text().unwrap_or("").to_string()))
                    .collect()
            })
            .unwrap_or_default();
        // Entries of `[build] feed-exclude-kinds` (or of kinds extending them) are left out.
        let excluded: std::collections::HashSet<String> = if self.config.build.feed_exclude_kinds.is_empty() {
            Default::default()
        } else {
            let kinds = self.config.build.feed_exclude_kinds.iter().map(|k| format!("is-kind ?X {k:?}"));
            kinds
                .filter_map(|q| self.engine.run(&self.facts, &format!("?X -: {q}"), None, self.today).ok())
                .flat_map(|r| r.rows.into_iter())
                .filter_map(|row| row.first().map(|t| t.as_text().unwrap_or("").to_string()))
                .collect()
        };
        // (when, id, first pass, is a weekly reflection), oldest first.
        let mut dated: Vec<(helia_core::DateTime, EntryId, Arc<P1>, bool)> = Vec::new();
        for id in ids {
            if unlisted.contains(id.as_str()) || excluded.contains(id.as_str()) {
                continue;
            }
            let Some(p) = self.slots.get(*id).and_then(|s| s.p1()) else { continue };
            let when = p.facts.iter().find(|f| f.relation.as_str() == "date").and_then(|f| match f.args.get(1) {
                Some(Term::Date(d)) => helia_core::DateTime::new(*d, 0, 0, 0),
                Some(Term::DateTime(d)) => Some(*d),
                _ => None,
            });
            if let Some(when) = when {
                let weekly = p.info.kind.as_ref().is_some_and(|k| k.as_str() == "weekly");
                dated.push((when, (*id).clone(), p, weekly));
            }
        }
        dated.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let url_of = |id: &EntryId| {
            let u = self.url_of(prof, id, false).unwrap_or_default();
            format!("{base}/{}", u.trim_start_matches('/'))
        };
        let title_of =
            |id: &EntryId, p: &P1| p.info.title.as_ref().map(|t| t.plain_text()).unwrap_or_else(|| id.to_string());
        let body_of = |id: &EntryId, url: &str| {
            self.slots
                .get(id)
                .and_then(|slot| slot.render.lock().get(&prof.name).cloned())
                .and_then(|r| body_div(&r.body_html).map(|b| absolutize(b, url)))
                .unwrap_or_default()
        };
        let tags_of = |p: &P1| -> Vec<String> {
            p.facts
                .iter()
                .filter(|f| f.relation.as_str() == "tag")
                .filter_map(|f| f.args.get(1).and_then(Term::as_text).map(str::to_string))
                .collect()
        };
        let item = |when: helia_core::DateTime, url: &str, title: String, html: String, tags: Vec<String>| {
            let mut item = json!({
                "id": url,
                "url": url,
                "title": title,
                "content_html": html,
                "date_published": rfc3339(when),
            });
            if !tags.is_empty() {
                item["tags"] = json!(tags);
            }
            item
        };
        let mut items: Vec<serde_json::Value> = Vec::new();
        if self.config.build.feed_digest {
            let esc =
                |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
            let reflections: Vec<&(helia_core::DateTime, EntryId, Arc<P1>, bool)> =
                dated.iter().filter(|d| d.3).collect();
            let mut prev_day: Option<helia_core::Date> = None;
            for (when, id, p, _) in &reflections {
                let day = when.date;
                let from = prev_day.unwrap_or(day.add_days(-7));
                prev_day = Some(day);
                let url = url_of(id);
                let mut html = body_of(id, &url);
                let covered: Vec<_> = dated.iter().filter(|d| !d.3 && d.0.date > from && d.0.date <= day).collect();
                if !covered.is_empty() {
                    html.push_str("\n<h2>Notes this week</h2>\n");
                    for (_, nid, np, _) in &covered {
                        let nurl = url_of(nid);
                        html.push_str(&format!(
                            "<h3><a href=\"{}\">{}</a></h3>\n{}\n",
                            esc(&nurl),
                            esc(&title_of(nid, np)),
                            body_of(nid, &nurl)
                        ));
                    }
                }
                let mut tags: Vec<String> = covered.iter().flat_map(|d| tags_of(&d.2)).collect();
                tags.sort();
                tags.dedup();
                items.push(item(*when, &url, title_of(id, p), html, tags));
            }
            // Entries waiting for a reflection.
            let newest = reflections.last().map(|r| r.0.date);
            let waiting = dated.iter().filter(|d| !d.3 && newest.is_none_or(|n| d.0.date > n)).count();
            let overdue = newest.is_none_or(|n| n.days_until(self.today) >= 7);
            if waiting > 0 && overdue {
                let since = newest.map_or_else(|| "yet".to_string(), |n| format!("since {n}"));
                diags.push(crate::types::EntryDiagnostic {
                    entry: None,
                    path: None,
                    diagnostic: Diagnostic::warning(
                        codes::W_FEED_REFLECTION,
                        format!(
                            "{waiting} dated entr{} not in the feed: no weekly reflection {since} \
                             (write one with `helia new --kind weekly`)",
                            if waiting == 1 { "y is" } else { "ies are" }
                        ),
                    ),
                });
            }
        } else {
            for (when, id, p, _) in &dated {
                let url = url_of(id);
                let html = body_of(id, &url);
                items.push(item(*when, &url, title_of(id, p), html, tags_of(p)));
            }
        }
        items.reverse();
        items.truncate(50);
        let mut feed = json!({
            "version": "https://jsonfeed.org/version/1.1",
            "title": self.feed_title(),
            "home_page_url": format!("{base}/"),
            "feed_url": format!("{base}/feed.json"),
        });
        if let Some(a) = &self.config.project.author {
            feed["authors"] = json!([{ "name": a }]);
        }
        feed["items"] = json!(items);
        let mut bytes = serde_json::to_vec(&feed).unwrap_or_default();
        bytes.push(b'\n');
        bytes
    }
}
