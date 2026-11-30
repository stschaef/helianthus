//! Inputs for Markdown and LaTeX export (`helia-export`): the second-pass
//! content of entries elaborated for the non-web target (`helia.target ==
//! "pdf"`, as `pdf.rs` does) and a render context supplying transcluded
//! children, titles, URLs and extern results under a profile.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use camino::Utf8PathBuf;
use helia_core::{Content, Diagnostic, EntryId, Hash, Inline, Pass, RenderCtx, Target, codes};
use helia_elab::ElabOptions;

use crate::ctx::{Ctx, ElabHost};
use crate::project::Project;
use crate::rctx::RCtx;

/// Render context for export: children elaborated for the PDF target,
/// absolute entry URLs (with `[project] base-url`), everything else from the
/// HTML render context.
struct ExportCtx<'a> {
    inner: RCtx<'a>,
    children: HashMap<EntryId, Arc<Content>>,
    base_url: Option<String>,
}

/// Per exported root: its id, the callback's result and its elaboration errors.
pub type ExportPages<R> = Vec<(EntryId, R, Vec<Diagnostic>)>;

impl RenderCtx for ExportCtx<'_> {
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
    /// Project entries written under a profile (no base library entries, no
    /// bibliography items), sorted by ID.
    pub fn profile_entries(&mut self, profile: Option<&str>) -> Vec<EntryId> {
        self.analyze();
        let prof = self.profile_ctx(profile);
        let mut ids: Vec<EntryId> = prof
            .visible
            .iter()
            .filter(|id| self.slots.get(*id).is_some_and(|s| !s.is_base() && !s.is_bib()))
            .cloned()
            .collect();
        ids.sort();
        ids
    }

    /// The configured bibliography files (absolute paths).
    pub fn bibliography_files(&self) -> Vec<Utf8PathBuf> {
        self.config.project.bibliography.iter().map(|p| self.root.join(p)).collect()
    }

    /// Elaborate `ids` (and their visible transclusions) for export under
    /// `profile` and call `f` with each root's page and a render context.
    /// The exported entries are always included; hidden children are
    /// omitted by the context. Returns `f`'s results with each root's
    /// elaboration errors.
    pub fn with_export_pages<R>(
        &mut self,
        ids: &[EntryId],
        profile: Option<&str>,
        mut f: impl FnMut(&Project, &EntryId, &Content, &dyn RenderCtx) -> R,
    ) -> Result<ExportPages<R>, Vec<Diagnostic>> {
        self.analyze();
        let mut prof = self.profile_ctx(profile);
        for id in ids {
            if !self.slots.contains_key(id) || self.slots.get(id).is_some_and(|s| s.is_base()) {
                return Err(vec![Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`"))]);
            }
            if prof.visible.insert(id.clone()) {
                prof.view_key = format!("{}\u{0}export", prof.name);
            }
        }
        let mut all: BTreeSet<EntryId> = ids.iter().cloned().collect();
        for id in ids {
            all.extend(self.transclusion_closure(id).into_iter().filter(|c| prof.is_visible(c)));
        }
        let all: Vec<EntryId> = all.into_iter().collect();
        self.run_pass2(&all, &prof);
        let ctx = Ctx::new(self, true, Some(&prof));
        let roots: BTreeSet<&EntryId> = ids.iter().collect();
        let mut children = HashMap::new();
        let mut pages = HashMap::new();
        let mut diags: HashMap<EntryId, Vec<Diagnostic>> = HashMap::new();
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
                if roots.contains(e) {
                    diags.insert(e.clone(), m.diagnostics.iter().filter(|d| d.is_error()).cloned().collect());
                }
                let body = m.body.clone();
                (Arc::new(m.page.unwrap_or_else(|| body.clone())), Arc::new(m.transcluded.unwrap_or(body)))
            };
            if roots.contains(e) {
                pages.insert(e.clone(), pg);
            }
            children.insert(e.clone(), tr);
        }
        let ectx = ExportCtx {
            inner: RCtx::new(self, &prof, Target::Pdf),
            children,
            base_url: self.config.project.base_url.clone(),
        };
        let mut out = Vec::new();
        for id in ids {
            let Some(page) = pages.get(id) else {
                return Err(vec![Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`"))]);
            };
            let r = f(self, id, page, &ectx);
            out.push((id.clone(), r, diags.remove(id).unwrap_or_default()));
        }
        Ok(out)
    }
}
