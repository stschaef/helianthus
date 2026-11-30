//! The [`RenderCtx`] implementation and page rendering with recorded
//! dependencies.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

use helia_core::{
    Content, Diagnostic, EntryId, ExternRequest, ExternResult, Hash, Inline, RenderCtx, RunSpec, Target, codes,
};

use crate::ctx::ProfileCtx;
use crate::deps::{RDep, Recorder, ReqKey, h};
use crate::project::{Project, Rendered, Slot, none_hash};
use crate::types::Event;

impl Project {
    /// Current result of an extern for rendering: memory cache, then the
    /// store; in-process externs (typst math, typst fragments) are computed
    /// synchronously when `run_in_process`. `None` while pending.
    pub(crate) fn extern_now(
        &self,
        req: &ExternRequest,
        run_in_process: bool,
    ) -> (Option<Result<ExternResult, String>>, Hash) {
        if let Some((r, hh)) = self.caches.externs.lock().get(&req.key) {
            return (Some(r.clone()), *hh);
        }
        let r = match &req.spec.run {
            RunSpec::InProcess(_) if run_in_process => Some(self.runner.run(req).map_err(|d| failure_text(&d))),
            RunSpec::InProcess(_) => self.runner.cached(req).map(Ok),
            RunSpec::Command { .. } => self.runner.cached(req).map(Ok),
        };
        match r {
            Some(r) => {
                let r = r.map(|x| self.localize_asset_result(x));
                let hh = h(&Some(&r));
                self.caches.externs.lock().insert(req.key, (r.clone(), hh));
                (Some(r), hh)
            }
            None => (None, none_hash()),
        }
    }

    pub(crate) fn url_of(&self, prof: &ProfileCtx, id: &EntryId, from_pretty_page: bool) -> Option<String> {
        if !prof.is_visible(id) {
            return None;
        }
        let _ = from_pretty_page;
        Some(if self.config.build.pretty_urls { format!("/{id}/") } else { format!("{id}.html") })
    }

    /// Render dependency of code in `lang`: whether tree-sitter highlights it.
    pub(crate) fn highlight_hash(&self, lang: &str) -> Hash {
        h(&self.config.highlight.tree_sitter.iter().any(|l| l.eq_ignore_ascii_case(lang)))
    }

    fn title_hash_of(&self, prof: &ProfileCtx, id: &EntryId) -> Hash {
        let vis = prof.is_visible(id);
        let th = self.slots.get(id).and_then(|s| s.p1()).map(|p| p.title_hash).unwrap_or_else(none_hash);
        h(&(vis, th))
    }

    fn rdep_current(&self, prof: &ProfileCtx, dep: &RDep) -> Hash {
        match dep {
            RDep::Child(c) => match self.slots.get(c).filter(|_| prof.is_visible(c)).and_then(|s| s.p2()) {
                Some(p) => p.transcluded_hash,
                None => none_hash(),
            },
            RDep::Title(c) => self.title_hash_of(prof, c),
            RDep::Url(c) => h(&self.url_of(prof, c, false)),
            RDep::Extern(r) => self.extern_now(&r.0, true).1,
            RDep::AllowHtml => h(&prof.profile.allow_html),
            RDep::MathHtml => h(&self.config.math.html),
            RDep::Highlight(lang) => self.highlight_hash(lang),
        }
    }
}

/// Records what a page's rendering looked at.
pub(crate) struct RCtx<'a> {
    pub f: &'a Project,
    pub prof: &'a ProfileCtx,
    pub rec: Recorder<RDep>,
    pub pending: RefCell<Vec<Arc<ExternRequest>>>,
    pub diags: RefCell<Vec<Diagnostic>>,
    pub target: Target,
    /// Run in-process externs (math) synchronously.
    pub run_in_process: bool,
}

impl<'a> RCtx<'a> {
    pub fn new(f: &'a Project, prof: &'a ProfileCtx, target: Target) -> Self {
        RCtx {
            f,
            prof,
            rec: Recorder::new(),
            pending: RefCell::new(vec![]),
            diags: RefCell::new(vec![]),
            target,
            run_in_process: true,
        }
    }
}

impl RenderCtx for RCtx<'_> {
    fn child(&self, id: &EntryId) -> Option<Arc<Content>> {
        let p2 = self.f.slots.get(id).filter(|_| self.prof.is_visible(id)).and_then(|s| s.p2());
        match p2 {
            Some(p) => {
                self.rec.record(RDep::Child(id.clone()), p.transcluded_hash);
                Some(p.transcluded.clone())
            }
            None => {
                self.rec.record(RDep::Child(id.clone()), none_hash());
                None
            }
        }
    }

    fn entry_title(&self, id: &EntryId) -> Option<Vec<Inline>> {
        self.rec.record(RDep::Title(id.clone()), self.f.title_hash_of(self.prof, id));
        if !self.prof.is_visible(id) {
            return None;
        }
        self.f.slots.get(id).and_then(|s| s.p1()).and_then(|p| p.title.clone())
    }

    fn entry_byline(&self, id: &EntryId) -> Option<Vec<Inline>> {
        // Hashed with the title, so the title dependency covers it.
        self.rec.record(RDep::Title(id.clone()), self.f.title_hash_of(self.prof, id));
        if !self.prof.is_visible(id) {
            return None;
        }
        self.f.slots.get(id).and_then(|s| s.p1()).and_then(|p| p.byline.clone())
    }

    fn highlight(&self, lang: &str, text: &str) -> Arc<str> {
        self.rec.record(RDep::Highlight(Arc::from(lang)), self.f.highlight_hash(lang));
        self.f.highlighter.highlight(lang, text)
    }

    fn asset_url(&self, hash: &Hash) -> String {
        let ext = self
            .f
            .caches
            .assets
            .lock()
            .values()
            .find_map(|r| r.as_ref().ok().filter(|a| a.hash == *hash).map(|a| a.ext().to_string()))
            .unwrap_or_else(|| "bin".into());
        self.f.asset_url(hash, &ext)
    }

    fn extern_result(&self, req: &ExternRequest) -> Option<Result<ExternResult, String>> {
        let (r, hh) = self.f.extern_now(req, self.run_in_process);
        self.rec.record(RDep::Extern(ReqKey(Arc::new(req.clone()))), hh);
        match r {
            None => {
                self.pending.borrow_mut().push(Arc::new(req.clone()));
                None
            }
            Some(Err(text)) => {
                // The runner's code travels in the failure text (B-12:
                // E-EXTERN-TIMEOUT, E-EXTERN-OUTPUT, E-PACKAGE, ...).
                let (code, msg) = split_failure(&text);
                let fallback = if msg.contains("missing package(s):") {
                    codes::E_PACKAGE
                } else if matches!(req.spec.run, RunSpec::InProcess(_)) {
                    codes::E_TYPST
                } else {
                    codes::E_EXTERN
                };
                let mut d = Diagnostic::error(fallback, format!("extern `{}` failed: {msg}", req.spec.name));
                if let Some(c) = code.filter(|c| c.starts_with("E-")) {
                    d.code = std::borrow::Cow::Owned(c.to_string());
                }
                if req.spec.name.as_str() == "typst-math"
                    && let Some(helia_core::Value::Str(s)) =
                        req.args.iter().find(|(k, _)| k.as_str() == "src").map(|(_, v)| v)
                {
                    d.notes.push(format!("{MATH_NOTE}{s}"));
                }
                self.diags.borrow_mut().push(d);
                Some(Err(msg.to_string()))
            }
            Some(Ok(x)) => Some(Ok(x)),
        }
    }

    fn site_url(&self, url: &str) -> Option<String> {
        // scheme and a leading `www.` do not matter; the rest is the path
        let bare = |u: &str| -> Option<String> {
            let rest = u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))?;
            Some(rest.strip_prefix("www.").unwrap_or(rest).to_string())
        };
        let base = bare(self.f.config.project.base_url.as_deref()?)?;
        let base = base.trim_end_matches('/');
        let path = bare(url)?.strip_prefix(base)?.to_string();
        if !(path.is_empty() || path.starts_with('/') || path.starts_with('?') || path.starts_with('#')) {
            return None; // another host that merely starts the same way
        }
        let path = path.trim_start_matches('/');
        if path.is_empty() || path == "index.html" {
            let home = EntryId::new(self.f.config.project.home.as_deref()?);
            return self.entry_url(&home);
        }
        Some(path.to_string())
    }

    fn entry_url(&self, id: &EntryId) -> Option<String> {
        let u = self.f.url_of(self.prof, id, false);
        self.rec.record(RDep::Url(id.clone()), h(&u));
        u
    }

    fn target(&self) -> Target {
        self.target
    }

    fn allow_html(&self) -> bool {
        self.rec.record(RDep::AllowHtml, h(&self.prof.profile.allow_html));
        self.prof.profile.allow_html
    }

    fn math_mathml(&self) -> bool {
        self.rec.record(RDep::MathHtml, h(&self.f.config.math.html));
        self.target == Target::Html && self.f.config.math.html == helia_core::config::MathHtml::Mathml
    }
}

/// Verify or recompute the rendered body of a page under a profile.
pub(crate) fn compute_render(f: &Project, prof: &ProfileCtx, slot: &Slot) -> Option<Arc<Rendered>> {
    let p2 = slot.p2()?;
    if let Some(old) = slot.render.lock().get(&prof.name).cloned()
        && old.page_hash == p2.page_hash
        && old.deps.iter().all(|(d, hh)| f.rdep_current(prof, d) == *hh)
    {
        return Some(old);
    }
    f.log(Event::Render(slot.id.clone()));
    let rctx = RCtx::new(f, prof, Target::Html);
    let out = helia_render::render_page(&p2.page, &slot.id, &rctx, &helia_render::RenderOpts::default());
    let mut seen = HashSet::new();
    let pending: Vec<Arc<ExternRequest>> =
        rctx.pending.borrow().iter().filter(|r| seen.insert(r.key)).cloned().collect();
    let mut diags = out.diagnostics;
    diags.extend(rctx.diags.borrow().iter().cloned());
    let body_hash = h(&out.body_html);
    let r = Arc::new(Rendered {
        page_hash: p2.page_hash,
        deps: rctx.rec.take(),
        body_html: Arc::from(out.body_html),
        body_hash,
        widgets: out.widgets,
        pending,
        diags,
    });
    slot.render.lock().insert(prof.name.clone(), r.clone());
    Some(r)
}

/// An extern failure as text: the message and its notes (stderr), prefixed
/// with the runner's diagnostic code and [`CODE_SEP`] (see [`split_failure`]).
pub(crate) fn failure_text(d: &Diagnostic) -> String {
    let mut s = format!("{}{CODE_SEP}{}", d.code, d.message);
    for n in &d.notes {
        s.push_str("; ");
        s.push_str(n.trim());
    }
    s
}

/// Separates the diagnostic code from the message in [`failure_text`].
const CODE_SEP: char = '\u{1f}';

/// Split a [`failure_text`] into the runner's code (if recorded) and the
/// message shown to the reader.
pub(crate) fn split_failure(s: &str) -> (Option<&str>, &str) {
    match s.split_once(CODE_SEP) {
        Some((c, m)) => (Some(c), m),
        None => (None, s),
    }
}

/// Prefix of the note naming the source of a failing `$..$` island (used to
/// locate the diagnostic, see `Project::guess_span`).
pub(crate) const MATH_NOTE: &str = "in math: ";
