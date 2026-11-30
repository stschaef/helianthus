//! PDF export through `helia-pdf`, kept behind this small module so
//! API drift in `helia-pdf` stays local.

use std::collections::HashMap;
use std::sync::Arc;

use camino::Utf8PathBuf;
use helia_core::{Content, Diagnostic, EntryId, Hash, Inline, Pass, RenderCtx, Target, Value, codes};
use helia_elab::ElabOptions;

use crate::ctx::{Ctx, ElabHost, ProfileCtx};
use crate::output::Writer;
use crate::project::Project;
use crate::rctx::RCtx;

/// Result of [`Project::pdf`].
#[derive(Clone, Debug)]
pub struct PdfResult {
    /// The PDF in the store.
    pub path: Utf8PathBuf,
    pub hash: Hash,
    pub bytes: Vec<u8>,
    /// Served from the store without compiling.
    pub cached: bool,
    /// Printer fallbacks and typst warnings.
    pub diagnostics: Vec<Diagnostic>,
}

/// Render context for the PDF backend: children are elaborated for the PDF
/// target; everything else is delegated to the HTML render context.
struct PdfCtx<'a> {
    inner: RCtx<'a>,
    children: HashMap<EntryId, Arc<Content>>,
    base_url: Option<String>,
}

impl RenderCtx for PdfCtx<'_> {
    fn child(&self, id: &EntryId) -> Option<Arc<Content>> {
        self.children.get(id).cloned()
    }
    fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>> {
        self.inner.entry_title(id)
    }
    fn highlight(&self, lang: &str, text: &str) -> Arc<str> {
        self.inner.highlight(lang, text)
    }
    fn asset_url(&self, hash: &Hash) -> String {
        self.inner.asset_url(hash)
    }
    fn extern_result(&self, req: &helia_core::ExternRequest) -> Option<Result<helia_core::ExternResult, String>> {
        self.inner.extern_result(req)
    }
    fn entry_url(&self, id: &EntryId) -> Option<String> {
        let u = self.inner.entry_url(id)?;
        Some(match &self.base_url {
            Some(b) => format!("{}/{}", b.trim_end_matches('/'), u.trim_start_matches('/')),
            None => u,
        })
    }
    fn target(&self) -> Target {
        Target::Pdf
    }
    fn allow_html(&self) -> bool {
        self.inner.allow_html()
    }
}

impl Project {
    /// Export one entry (with its transclusions to `depth`) as a PDF,
    /// respecting the profile's visibility. The PDF is cached in the store
    /// (namespace `pdf`); `path` points into the store.
    pub fn pdf(
        &mut self,
        id: &EntryId,
        depth: Option<u32>,
        profile: Option<&str>,
    ) -> Result<PdfResult, Vec<Diagnostic>> {
        self.analyze();
        let mut prof = self.profile_ctx(profile);
        if !self.slots.contains_key(id) || self.slots.get(id).is_some_and(|s| s.is_base()) {
            return Err(vec![Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`"))]);
        }
        // The exported entry itself is always included.
        if prof.visible.insert(id.clone()) {
            prof.view_key = format!("{}\u{0}pdf", prof.name);
        }
        self.pdf_in(id, depth, &prof)
    }

    fn pdf_in(&self, id: &EntryId, depth: Option<u32>, prof: &ProfileCtx) -> Result<PdfResult, Vec<Diagnostic>> {
        let mut closure = self.transclusion_closure(id);
        closure.retain(|c| prof.is_visible(c));
        let mut all = closure.clone();
        all.push(id.clone());
        // HTML second pass for titles/URLs; PDF-target elaboration for content.
        self.run_pass2(&all, prof);
        let ctx = Ctx::new(self, true, Some(prof));
        let mut children = HashMap::new();
        let mut page = None;
        let mut kind_preamble = None;
        let mut diags = Vec::new();
        for e in &all {
            let Some(slot) = self.slots.get(e) else { continue };
            let (pg, tr) = if slot.is_bib() {
                match slot.p2() {
                    Some(p) => (p.page.clone(), p.transcluded.clone()),
                    None => continue,
                }
            } else {
                let host = ElabHost::new(&ctx, e.clone(), true);
                let opts = ElabOptions { check_types: false, ..Default::default() };
                let m = helia_elab::elaborate_with(&host, e, &slot.source, Pass::Render { target: Target::Pdf }, &opts);
                if e == id {
                    diags.extend(m.diagnostics.iter().filter(|d| d.is_error()).cloned());
                    kind_preamble = m.kind_spec.as_ref().and_then(|k| k.pdf.preamble.clone());
                }
                let body = m.body.clone();
                (Arc::new(m.page.unwrap_or_else(|| body.clone())), Arc::new(m.transcluded.unwrap_or(body)))
            };
            if e == id {
                page = Some(pg);
            } else {
                children.insert(e.clone(), tr);
            }
        }
        let Some(page) = page else { return Err(vec![Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`"))]) };
        let pctx = PdfCtx {
            inner: RCtx::new(self, prof, Target::Pdf),
            children,
            base_url: self.config.project.base_url.clone(),
        };
        let opts = helia_pdf::PdfOpts {
            max_depth: depth,
            preamble: self.project_pdf_preamble(),
            kind_preamble,
            base_url: self.config.project.base_url.clone(),
        };
        let world = self.runner.typst();
        match helia_pdf::export_pdf(world, &self.store, &page, id, &pctx, &opts) {
            Ok(out) => {
                diags.extend(out.diagnostics);
                if self.is_encrypted(id) {
                    let _ = self.store.quarantine_object(&out.store_hash);
                }
                Ok(PdfResult {
                    path: self.store.path_for(&out.store_hash),
                    hash: out.store_hash,
                    bytes: out.bytes,
                    cached: out.cached,
                    diagnostics: diags,
                })
            }
            Err(mut e) => {
                e.extend(diags);
                Err(e)
            }
        }
    }

    /// The project-level preamble: the `preamble` export of the entry named
    /// by `[pdf] preamble`.
    fn project_pdf_preamble(&self) -> Option<String> {
        let id = EntryId::new(self.config.pdf.preamble.as_deref()?);
        let p = self.slots.get(&id)?.p1()?;
        match p.module.exports.get("preamble")? {
            Value::Str(s) => Some(s.to_string()),
            Value::Content(c) => Some(c.plain_text()),
            _ => None,
        }
    }

    /// `helia build --pdf`: export entries whose kind sets `pdf.export`,
    /// writing `<id>.pdf` next to the HTML.
    pub(crate) fn export_pdfs(&self, w: &mut Writer, prof: &ProfileCtx) {
        let mut ids: Vec<&EntryId> = prof.visible.iter().collect();
        ids.sort();
        let mut files = Vec::new();
        for id in ids {
            let Some(p) = self.slots.get(id).and_then(|s| s.p1()) else { continue };
            if !p.module.kind_spec.as_ref().is_some_and(|k| k.pdf.export) {
                continue;
            }
            match self.pdf_in(id, None, prof) {
                Ok(r) => files.push((format!("{}.pdf", id.as_str().replace('/', "_")), Arc::from(r.bytes))),
                Err(ds) => {
                    for d in ds {
                        w.diags.push(crate::types::EntryDiagnostic {
                            entry: Some(id.clone()),
                            path: None,
                            diagnostic: d,
                        });
                    }
                }
            }
        }
        w.write_all(self, files);
    }
}
