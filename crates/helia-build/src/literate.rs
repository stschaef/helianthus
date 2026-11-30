//! Literate programming in the build: `Project::tangle` (`helia tangle`,
//! `tangle.run`, `helia build --tangle`), `Project::detangle`, and the
//! `tangle/` directory of the site (the tangled files of the entries a
//! profile publishes, plus an index page). Expansion itself is
//! `helia_literate`; the chunk facts come from `helia.chunk` (helia-elab).

use std::collections::BTreeSet;
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, EntryId, ExternResult, Fact, Hash, Span, Symbol, codes};
use helia_literate::{Index, LiterateConfig, TangleOptions, WrittenFile};
use serde::Serialize;

use crate::ctx::ProfileCtx;
use crate::deps::RDep;
use crate::project::Project;
use crate::types::EntryDiagnostic;

/// What to tangle.
#[derive(Clone, Debug, Default)]
pub struct TangleRequest {
    /// Output directory (default: `[literate] out`, else `<root>/tangle`).
    pub out: Option<Utf8PathBuf>,
    /// Only these files (tangled paths); all when empty.
    pub files: Vec<String>,
    /// Force line directives on or off (default: `[literate] line-directives`).
    pub line_directives: Option<bool>,
    /// Compute and report, write nothing.
    pub dry_run: bool,
}

/// Result of [`Project::tangle`].
#[derive(Clone, Debug, Serialize)]
pub struct TangleReport {
    pub out: Utf8PathBuf,
    pub files: Vec<WrittenFile>,
    pub written: usize,
    pub unchanged: usize,
    pub diagnostics: Vec<EntryDiagnostic>,
    pub errors: usize,
}

/// Result of [`Project::detangle`].
#[derive(Clone, Debug, Serialize)]
pub struct DetangleReport {
    pub file: Utf8PathBuf,
    /// Entries whose source was (or, with `dry_run`, would be) rewritten.
    pub entries: Vec<DetangledEntry>,
    pub regions: usize,
    pub diagnostics: Vec<EntryDiagnostic>,
    pub errors: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct DetangledEntry {
    pub entry: EntryId,
    pub path: Option<String>,
    pub chunks: Vec<String>,
}

const CHUNK_RELS: [&str; 2] = [helia_literate::REL_CHUNK, helia_literate::REL_CHUNK_BODY];

impl Project {
    /// Chunk facts of the entries `keep` accepts.
    fn chunk_facts(&self, keep: &dyn Fn(&EntryId) -> bool) -> Vec<Fact> {
        let mut v = Vec::new();
        for r in CHUNK_RELS {
            let sym = Symbol::new(r);
            v.extend(self.facts.facts(&sym).filter(|f| match f.args.first() {
                Some(helia_core::Term::Entry(e)) => keep(e),
                _ => false,
            }));
        }
        v
    }

    /// The literate index of every entry (runs the first pass as needed).
    pub fn literate_index(&mut self) -> Index {
        self.analyze();
        Index::from_facts(self.chunk_facts(&|_| true).iter())
    }

    fn literate_config(&self) -> (LiterateConfig, Option<Diagnostic>) {
        match LiterateConfig::load(&self.config.root) {
            Ok(c) => (c, None),
            Err(e) => (LiterateConfig::default(), Some(Diagnostic::error(codes::E_CONFIG, e))),
        }
    }

    fn lit_diag(&self, d: &helia_literate::LitDiag) -> EntryDiagnostic {
        let id = EntryId::new(&d.entry);
        let slot = self.slots.get(&id);
        let mut diag = d.to_diagnostic();
        if let Some(range) = slot.and_then(|s| d.span_in(&s.source)) {
            diag = diag.with_span(Span::new(id.clone(), range));
        }
        EntryDiagnostic {
            entry: (!d.entry.is_empty()).then_some(id),
            path: slot.and_then(|s| s.rel_path().map(str::to_string)),
            diagnostic: diag,
        }
    }

    /// Tangle the project's chunks into files.
    pub fn tangle(&mut self, req: &TangleRequest) -> TangleReport {
        let ix = self.literate_index();
        let (cfg, cfg_err) = self.literate_config();
        let out = match &req.out {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => self.config.root.join(p),
            None => cfg.out_dir(&self.config.root),
        };
        let mut diagnostics: Vec<EntryDiagnostic> = ix.diagnostics().iter().map(|d| self.lit_diag(d)).collect();
        if let Some(d) = cfg_err {
            diagnostics.push(EntryDiagnostic { entry: None, path: Some("helia.toml".into()), diagnostic: d });
        }
        let known: BTreeSet<&str> = ix.files().map(|r| r.file.as_str()).collect();
        for f in &req.files {
            if !known.contains(f.as_str()) {
                diagnostics.push(EntryDiagnostic {
                    entry: None,
                    path: None,
                    diagnostic: Diagnostic::error(codes::E_TANGLE_FILE, format!("no chunk is tangled to `{f}`")),
                });
            }
        }
        let mut files = Vec::new();
        let (mut written, mut unchanged) = (0, 0);
        for root in ix.files() {
            if !req.files.is_empty() && !req.files.contains(&root.file) {
                continue;
            }
            let opts = TangleOptions { markers: cfg.markers(&root.lang, req.line_directives) };
            let Some(ex) = ix.tangle(&root.file, &opts) else { continue };
            let pieces = ex.pieces.iter().map(|&i| (ix.pieces[i].entry.clone(), ix.pieces[i].anchor.clone())).collect();
            let status = if req.dry_run {
                "dry-run"
            } else {
                match helia_literate::write_if_changed(&out.join(&root.file), &ex.text) {
                    Ok(true) => {
                        written += 1;
                        "written"
                    }
                    Ok(false) => {
                        unchanged += 1;
                        "unchanged"
                    }
                    Err(e) => {
                        diagnostics.push(EntryDiagnostic {
                            entry: None,
                            path: Some(root.file.clone()),
                            diagnostic: Diagnostic::error(codes::E_IO, format!("{}: {e}", out.join(&root.file))),
                        });
                        "error"
                    }
                }
            };
            files.push(WrittenFile {
                path: root.file.clone(),
                lang: root.lang.clone(),
                lines: ex.lines.len(),
                status,
                pieces,
            });
        }
        let errors = diagnostics.iter().filter(|d| d.diagnostic.severity == helia_core::Severity::Error).count();
        TangleReport { out, files, written, unchanged, diagnostics, errors }
    }

    /// Map edits of a tangled file (tangled with line directives) back to
    /// the chunk sources, rewriting the entries.
    pub fn detangle(&mut self, file: &Utf8Path, dry_run: bool) -> DetangleReport {
        let ix = self.literate_index();
        let (cfg, _) = self.literate_config();
        let mut report =
            DetangleReport { file: file.to_path_buf(), entries: vec![], regions: 0, diagnostics: vec![], errors: 0 };
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) => {
                report.diagnostics.push(EntryDiagnostic {
                    entry: None,
                    path: Some(file.to_string()),
                    diagnostic: Diagnostic::error(codes::E_IO, format!("{file}: {e}")),
                });
                report.errors = 1;
                return report;
            }
        };
        // The file's language: from the tangled path it corresponds to.
        let out = cfg.out_dir(&self.config.root);
        let abs = if file.is_absolute() { file.to_path_buf() } else { self.config.root.join(file) };
        let rel = abs.strip_prefix(&out).ok().map(|p| p.as_str().to_string());
        let lang = rel
            .as_deref()
            .and_then(|r| ix.file(r).map(|f| f.lang.clone()))
            .or_else(|| helia_literate::lang_from_file(file.as_str()).map(str::to_string))
            .unwrap_or_default();
        let Some(comment) = cfg.comment(&lang) else {
            report.diagnostics.push(EntryDiagnostic {
                entry: None,
                path: Some(file.to_string()),
                diagnostic: Diagnostic::error(
                    codes::E_DETANGLE,
                    format!("no comment syntax known for `{lang}`; set [literate] comment.{lang}"),
                ),
            });
            report.errors = 1;
            return report;
        };
        let source = |e: &str| self.slots.get(&EntryId::new(e)).map(|s| s.source.to_string());
        let d = helia_literate::detangle::detangle(&ix, &text, &comment, &source);
        report.regions = d.regions;
        if d.regions == 0 {
            report.diagnostics.push(EntryDiagnostic {
                entry: None,
                path: Some(file.to_string()),
                diagnostic: Diagnostic::error(
                    codes::E_DETANGLE,
                    "no helia:begin/helia:end markers: tangle with line directives (`helia tangle --line-directives`) to detangle",
                ),
            });
        }
        report.diagnostics.extend(d.diagnostics.iter().map(|x| self.lit_diag(x)));
        let mut changed_paths = Vec::new();
        for e in d.edits {
            let id = EntryId::new(&e.entry);
            let (path, rel) = match self.slots.get(&id) {
                Some(s) => (s.path().map(Utf8Path::to_path_buf), s.rel_path().map(str::to_string)),
                None => (None, None),
            };
            let Some(path) = path.filter(|_| rel.is_some()) else {
                report.diagnostics.push(EntryDiagnostic {
                    entry: Some(id.clone()),
                    path: None,
                    diagnostic: Diagnostic::error(
                        codes::E_DETANGLE,
                        format!("entry `{id}` is not a project source file"),
                    ),
                });
                continue;
            };
            if !dry_run {
                if let Err(err) = helia_literate::write_if_changed(&path, &e.source) {
                    report.diagnostics.push(EntryDiagnostic {
                        entry: Some(id.clone()),
                        path: rel.clone(),
                        diagnostic: Diagnostic::error(codes::E_IO, format!("{path}: {err}")),
                    });
                    continue;
                }
                changed_paths.push(path);
            }
            report.entries.push(DetangledEntry { entry: id, path: rel, chunks: e.pieces });
        }
        if !changed_paths.is_empty() {
            self.apply_changes(&changed_paths);
        }
        report.errors =
            report.diagnostics.iter().filter(|d| d.diagnostic.severity == helia_core::Severity::Error).count();
        report
    }

    /// `tangle/<file>` for every tangled file of the entries `prof`
    /// publishes, and `tangle/index.html` listing them.
    pub(crate) fn literate_output(&self, prof: &ProfileCtx) -> Vec<(String, Arc<[u8]>)> {
        let facts = self.chunk_facts(&|e| prof.is_visible(e));
        if facts.is_empty() {
            return vec![];
        }
        let ix = Index::from_facts(facts.iter());
        let (cfg, _) = self.literate_config();
        let mut out: Vec<(String, Arc<[u8]>)> = Vec::new();
        let prefix = self.site_prefix();
        let up = if self.config.build.pretty_urls { "" } else { "../" };
        let page = |id: &str| {
            if self.config.build.pretty_urls { format!("{prefix}{id}/") } else { format!("{up}{id}.html") }
        };
        let mut items = String::new();
        for root in ix.files() {
            let opts = TangleOptions { markers: cfg.markers(&root.lang, None) };
            let Some(ex) = ix.tangle(&root.file, &opts) else { continue };
            out.push((format!("tangle/{}", root.file), Arc::from(ex.text.as_bytes())));
            let mut chunks = String::new();
            for &i in &ex.pieces {
                let p = &ix.pieces[i];
                let label = if p.name.is_empty() { p.anchor.clone() } else { format!("⟨{}⟩", p.name) };
                chunks.push_str(&format!(
                    "<li><a href=\"{}#{}\">{}</a> <span class=\"helia-tangle-entry\">{}</span></li>",
                    esc(&page(&p.entry)),
                    esc(&p.anchor),
                    esc(&label),
                    esc(&p.entry)
                ));
            }
            items.push_str(&format!(
                "<li class=\"helia-tangle-file\"><a href=\"{}\" download><code>{}</code></a> <span class=\"helia-tangle-meta\">{} · {} lines</span><ul>{}</ul></li>\n",
                esc(&root.file),
                esc(&root.file),
                esc(if root.lang.is_empty() { "text" } else { &root.lang }),
                ex.lines.len(),
                chunks
            ));
        }
        let body = format!(
            "<main class=\"helia-main\"><article class=\"helia-article\"><header class=\"helia-header\"><h1>Tangled files</h1></header>\
             <p>Files assembled from the project's literate chunks (<code>helia tangle</code>). Each links to the chunks it is made of.</p>\
             <ul class=\"helia-tangle-files\">\n{items}</ul></article></main>"
        );
        let css = {
            let mut v = vec![format!("{up}helia/theme.css"), format!("{up}helia/highlight.css")];
            if self.config.build.pretty_urls {
                v = vec![format!("{prefix}helia/theme.css"), format!("{prefix}helia/highlight.css")];
            }
            v
        };
        let head = helia_render::DocHead {
            title: "Tangled files".into(),
            lang: None,
            css,
            scripts: vec![],
            head_scripts: vec![],
            search: false,
            base_url: None,
            meta: vec![("generator".into(), "helia".into())],
            ..Default::default()
        };
        let doc = helia_render::render_document(&head, &body);
        out.push(("tangle/index.html".into(), Arc::from(doc.into_bytes())));
        out
    }

    /// Store objects of `asset` extern results used by the given pages, as
    /// `assets/<hash>.<ext>` output files.
    pub(crate) fn extern_asset_files(&self, ids: &[&EntryId]) -> Vec<(String, Hash)> {
        let mut out = BTreeSet::new();
        let externs = self.caches.externs.lock();
        for id in ids {
            let Some(slot) = self.slots.get(*id) else { continue };
            for r in slot.render.lock().values() {
                for (d, _) in &r.deps {
                    if let RDep::Extern(k) = d
                        && let Some((Ok(ExternResult::Asset(a)), _)) = externs.get(&k.0.key)
                    {
                        out.insert((format!("assets/{}.{}", a.hash.to_hex(), a.ext()), a.hash));
                    }
                }
            }
        }
        out.into_iter().collect()
    }

    /// An `asset` extern result as the pages see it: its URL made relative
    /// to the output like other assets (`assets/<hash>.<ext>`).
    pub(crate) fn localize_asset_result(&self, r: ExternResult) -> ExternResult {
        match r {
            ExternResult::Asset(mut a) => {
                let ext = a.ext().to_string();
                a.url = self.asset_url(&a.hash, &ext);
                ExternResult::Asset(a)
            }
            other => other,
        }
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
