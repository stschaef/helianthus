//! `build` and `check`: phase orchestration, the effects stage, and
//! diagnostics collection.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Instant;

use camino::Utf8PathBuf;
use helia_core::{Diagnostic, EntryId, ExternRequest, RunSpec, Severity, Span, Symbol};
use parking_lot::Mutex;
use rayon::prelude::*;

use crate::ctx::ProfileCtx;
use crate::output::Writer;
use crate::project::{Project, Rendered};
use crate::rctx::compute_render;
use crate::types::{BuildReport, CheckReport, EntryDiagnostic, Event, Timings};

/// Options for [`Project::build_with`].
#[derive(Clone, Debug)]
pub struct BuildOptions {
    /// Run uncached command externs in the effects stage (default `true`).
    /// When `false`, pages with pending externs are written with
    /// placeholders.
    pub run_externs: bool,
    /// Also export PDFs of entries whose kind sets `pdf.export`.
    pub pdf: bool,
}

impl Default for BuildOptions {
    fn default() -> Self {
        BuildOptions { run_externs: true, pdf: false }
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

impl Project {
    /// Build the project under a profile (`None`: the default profile) into
    /// the profile's output directory. Incremental: only what changed since
    /// the last build (in this process) is recomputed and rewritten.
    pub fn build(&mut self, profile: Option<&str>) -> BuildReport {
        self.build_with(profile, &BuildOptions::default())
    }

    /// [`Project::build`] with options.
    pub fn build_with(&mut self, profile: Option<&str>, opts: &BuildOptions) -> BuildReport {
        let t0 = Instant::now();
        let mut tm = Timings::default();
        // An unknown profile name must not fall back to the built-in profile
        // (which writes private entries): report E-CONFIG, write nothing.
        if let Err(d) = self.config.check_profile(profile) {
            return BuildReport {
                profile: profile.unwrap_or_default().to_string(),
                errors: 1,
                diagnostics: vec![EntryDiagnostic { entry: None, path: Some("helia.toml".into()), diagnostic: d }],
                ..Default::default()
            };
        }
        if self.strict {
            self.strict = false;
            self.revision += 1;
        }
        let t = Instant::now();
        self.analyze();
        tm.pass1_ms = ms(t);
        let prof = self.profile_ctx(profile);
        let mut ids: Vec<EntryId> = prof.visible.iter().cloned().collect();
        ids.sort();

        let t = Instant::now();
        self.caches.query_gen.fetch_add(1, Ordering::Relaxed);
        self.run_pass2_with(&ids, &prof, true);
        self.pass2_set = ids.iter().cloned().collect();
        tm.pass2_ms = ms(t);

        let t = Instant::now();
        let rendered: Vec<(EntryId, Arc<Rendered>)> = ids
            .par_iter()
            .filter_map(|id| {
                let slot = self.slots.get(id)?;
                compute_render(self, &prof, slot).map(|r| (id.clone(), r))
            })
            .collect();
        tm.render_ms = ms(t);

        let t = Instant::now();
        let out_dir = self.root.join(&prof.profile.output);
        let state = self.outputs.remove(&out_dir).unwrap_or_default();
        // In the store's uncommitted cache (it names private entries' files).
        let hashes = self
            .store
            .cache_dir()
            .join(format!("output-hashes/{}.txt", &helia_core::Hash::of(out_dir.as_str().as_bytes()).to_hex()[..16]));
        let mut w = Writer::new(out_dir.clone(), state, Some(hashes));
        for pat in self.unmatched_publish_assets(&prof.profile) {
            w.diags.push(EntryDiagnostic {
                entry: None,
                path: Some("helia.toml".into()),
                diagnostic: helia_core::Diagnostic::warning(
                    helia_core::codes::W_PUBLISH_ASSET,
                    format!("`publish-assets` pattern `{pat}` of profile `{}` names no asset", prof.name),
                ),
            });
        }
        let used: BTreeSet<Symbol> = rendered.iter().flat_map(|(_, r)| r.widgets.iter().cloned()).collect();
        let site = self.site(&prof, &used, &mut w.diags);
        let (ready, waiting): (Vec<_>, Vec<_>) = rendered.into_iter().partition(|(_, r)| r.pending.is_empty());
        self.write_pages(&mut w, &ready, &site);
        tm.write_ms = ms(t);

        let t = Instant::now();
        let externs_run = self.effects(&mut w, &prof, &site, waiting, opts.run_externs);
        tm.effects_ms = ms(t);

        let t = Instant::now();
        self.write_globals(&mut w, &prof, &site);
        tm.search_ms = self.search_state.lock().get(&prof.name).map_or(0.0, |s| s.last_ms);
        if opts.pdf {
            self.export_pdfs(&mut w, &prof);
        }
        w.finish(self);
        tm.write_ms += ms(t);
        self.crypt_quarantine();
        self.highlighter.save(
            crate::project::highlight_memo_path(&self.store).as_std_path(),
            crate::project::program_fingerprint(),
        );

        // Keep the query memo bounded to what this build used.
        {
            let generation = self.caches.query_gen.load(Ordering::Relaxed);
            self.caches.queries.retain(|m| m.used.load(Ordering::Relaxed) == generation);
        }
        helia_extern::TypstWorld::evict(10);

        let mut diagnostics = self.collect_diags(Some(&prof), &self.pass2_set.clone());
        // Only what the profile publishes (and what published pages use)
        // counts; `check` reports everything.
        let relevant = self.published_closure(&prof);
        diagnostics.retain(|d| {
            d.entry.as_ref().is_none_or(|e| relevant.contains(e) || self.slots.get(e).is_some_and(|s| s.is_base()))
        });
        diagnostics.append(&mut w.diags);
        let errors = diagnostics.iter().filter(|d| d.is_error()).count();
        let warnings = diagnostics.iter().filter(|d| d.diagnostic.severity == Severity::Warning).count();
        tm.total_ms = ms(t0);
        let report = BuildReport {
            profile: prof.name.clone(),
            output: out_dir.clone(),
            entries: self.slots.values().filter(|s| self.is_project_entry(&s.id)).count(),
            pages: ids.len(),
            written: w.written,
            unchanged: w.unchanged,
            removed: w.removed,
            externs_run,
            rebuilt: w.rebuilt.iter().cloned().collect(),
            diagnostics,
            errors,
            warnings,
            timings: tm.clone(),
        };
        self.outputs.insert(out_dir, w.state);
        self.last_timings = Some(tm);
        self.last_profile = Some(prof.name.clone());
        report
    }

    /// The effects stage: run pending externs in parallel (bounded by
    /// `[externs] concurrency`), re-render and write each waiting page as
    /// soon as all its externs have finished. Returns the number of externs
    /// run.
    fn effects(
        &self,
        w: &mut Writer,
        prof: &ProfileCtx,
        site: &crate::output::Site,
        waiting: Vec<(EntryId, Arc<Rendered>)>,
        run: bool,
    ) -> usize {
        if waiting.is_empty() {
            return 0;
        }
        if !run {
            self.write_pages(w, &waiting, site);
            return 0;
        }
        let mut reqs: Vec<Arc<ExternRequest>> = Vec::new();
        let mut seen = HashSet::new();
        let mut by_key: HashMap<helia_core::Hash, Vec<EntryId>> = HashMap::new();
        let mut remaining: HashMap<EntryId, usize> = HashMap::new();
        for (id, r) in &waiting {
            remaining.insert(id.clone(), r.pending.len());
            for q in &r.pending {
                by_key.entry(q.key).or_default().push(id.clone());
                if seen.insert(q.key) {
                    reqs.push(q.clone());
                }
            }
        }
        let n = reqs.len();
        let concurrency = self.config.externs.concurrency.max(1).min(n.max(1));
        let queue = Mutex::new(reqs.into_iter().collect::<VecDeque<_>>());
        let (tx, rx) = mpsc::channel();
        std::thread::scope(|s| {
            for _ in 0..concurrency {
                let tx = tx.clone();
                let queue = &queue;
                s.spawn(move || {
                    loop {
                        let Some(r) = queue.lock().pop_front() else { break };
                        self.log(Event::ExternStart(r.key.to_hex()));
                        let res = self.runner.run(&r);
                        if tx.send((r, res)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            for (r, res) in rx {
                let res = res.map(|x| self.localize_asset_result(x)).map_err(|d| crate::rctx::failure_text(&d));
                let hh = crate::deps::h(&Some(&res));
                self.caches.externs.lock().insert(r.key, (res, hh));
                self.log(Event::ExternDone(r.key.to_hex()));
                let mut ready = Vec::new();
                for id in by_key.get(&r.key).into_iter().flatten() {
                    if let Some(c) = remaining.get_mut(id) {
                        *c = c.saturating_sub(1);
                        if *c == 0 {
                            ready.push(id.clone());
                        }
                    }
                }
                for id in ready {
                    let Some(slot) = self.slots.get(&id) else { continue };
                    if let Some(rr) = compute_render(self, prof, slot) {
                        // A re-render may discover further islands (rare):
                        // write with placeholders.
                        self.write_pages(w, &[(id.clone(), rr)], site);
                    }
                }
            }
        });
        n
    }

    /// Check every project entry (both passes and rendering, without running
    /// command externs or writing anything). With `strict`, unknown
    /// metadata fields are reported and warnings fail the check.
    pub fn check(&mut self, strict: bool) -> CheckReport {
        if self.strict != strict {
            self.strict = strict;
            self.revision += 1;
        }
        self.analyze();
        let base = self.profile_ctx(None);
        let visible: HashSet<EntryId> = self.slots.values().filter(|s| !s.is_base()).map(|s| s.id.clone()).collect();
        let name = format!("{}\u{0}check", base.name);
        let prof = ProfileCtx { view_key: name.clone(), name, profile: base.profile, visible };
        let mut ids: Vec<EntryId> = prof.visible.iter().cloned().collect();
        ids.sort();
        self.run_pass2(&ids, &prof);
        let rendered: Vec<Arc<Rendered>> =
            ids.par_iter().filter_map(|id| compute_render(self, &prof, self.slots.get(id)?)).collect();
        // An extern failure is fatal "under `helia check`", so render
        // externs still pending (svg/html/png/asset commands, not cached)
        // run too (their results are cached; no page is written), and the
        // pages that waited are rendered again to report the failures.
        let mut seen = HashSet::new();
        let pending: Vec<Arc<ExternRequest>> =
            rendered.iter().flat_map(|r| r.pending.iter()).filter(|q| seen.insert(q.key)).cloned().collect();
        if !pending.is_empty() {
            pending.par_iter().for_each(|r| {
                let res = self
                    .runner
                    .run(r)
                    .map(|x| self.localize_asset_result(x))
                    .map_err(|d| crate::rctx::failure_text(&d));
                let hh = crate::deps::h(&Some(&res));
                self.caches.externs.lock().insert(r.key, (res, hh));
            });
            let _: Vec<_> = ids.par_iter().filter_map(|id| compute_render(self, &prof, self.slots.get(id)?)).collect();
        }
        let set: BTreeSet<EntryId> = ids.iter().cloned().collect();
        let diagnostics = self.collect_diags(Some(&prof), &set);
        let errors = diagnostics.iter().filter(|d| d.is_error()).count();
        let warnings = diagnostics.iter().filter(|d| d.diagnostic.severity == Severity::Warning).count();
        CheckReport {
            entries: self.slots.values().filter(|s| self.is_project_entry(&s.id)).count(),
            failed: errors > 0 || (strict && warnings > 0),
            diagnostics,
            errors,
            warnings,
        }
    }

    /// Current diagnostics of the project or one entry, from the last build,
    /// check or analysis (runs the first pass if needed).
    pub fn diagnostics(&mut self, id: Option<&EntryId>) -> Vec<EntryDiagnostic> {
        self.analyze();
        let prof = self.last_profile.clone();
        let p = self.profile_ctx(prof.as_deref());
        let all = self.collect_diags(Some(&p), &self.pass2_set.clone());
        match id {
            None => all,
            Some(id) => all.into_iter().filter(|d| d.entry.as_ref() == Some(id)).collect(),
        }
    }

    /// Gather diagnostics: global ones first, then per entry in ID order
    /// (first pass, second pass when it ran, rendering under `prof`),
    /// deduplicated and sorted by position.
    pub(crate) fn collect_diags(&self, prof: Option<&ProfileCtx>, pass2: &BTreeSet<EntryId>) -> Vec<EntryDiagnostic> {
        let mut out = Vec::new();
        let global =
            |d: &Diagnostic| EntryDiagnostic { entry: None, path: Some("helia.toml".into()), diagnostic: d.clone() };
        out.extend(self.config_diags.iter().map(global));
        for d in &self.rules_diags {
            out.push(EntryDiagnostic { entry: None, path: None, diagnostic: d.clone() });
        }
        for d in &self.bib_diags {
            out.push(EntryDiagnostic { entry: None, path: None, diagnostic: d.clone() });
        }
        out.extend(self.scan_diags.iter().cloned());
        for slot in self.slots.values() {
            let mut ds: Vec<Diagnostic> = Vec::new();
            if let Some(p) = slot.p1() {
                ds.extend(p.diags.iter().cloned());
            }
            if pass2.contains(&slot.id)
                && let Some(p) = slot.p2()
            {
                ds.extend(p.diags.iter().cloned());
            }
            if let Some(prof) = prof
                && let Some(r) = slot.render.lock().get(&prof.name)
            {
                for d in &r.diags {
                    let mut d = d.clone();
                    if d.span.is_none() {
                        d.span = self.guess_span(slot, &d);
                    }
                    ds.push(d);
                }
            }
            if slot.is_base() {
                ds.retain(|d| d.is_error());
            }
            let mut seen = HashSet::new();
            ds.retain(|d| seen.insert((d.code.clone(), d.span.clone(), d.message.clone())));
            ds.sort_by(|a, b| {
                let ka = a.span.as_ref().map(|s| s.range.start).unwrap_or(usize::MAX);
                let kb = b.span.as_ref().map(|s| s.range.start).unwrap_or(usize::MAX);
                ka.cmp(&kb).then_with(|| a.code.cmp(&b.code)).then_with(|| a.message.cmp(&b.message))
            });
            let path = slot.rel_path().map(str::to_string).or_else(|| slot.path().map(|p| p.to_string()));
            for d in ds {
                out.push(EntryDiagnostic { entry: Some(slot.id.clone()), path: path.clone(), diagnostic: d });
            }
        }
        out
    }

    /// Best-effort span for a diagnostic reported without one (extern
    /// failures: the first call of the extern in the entry's source; `$..$`
    /// math: the island whose source the failure's note names).
    fn guess_span(&self, slot: &crate::project::Slot, d: &Diagnostic) -> Option<Span> {
        if d.code == helia_core::codes::E_TRANSCLUDE_CYCLE {
            return transclusion_span(slot, &d.message);
        }
        let name = d.message.strip_prefix("extern `")?.split('`').next()?;
        let src = &slot.source;
        if name == "typst-math" {
            let m = d.notes.iter().find_map(|n| n.strip_prefix(crate::rctx::MATH_NOTE))?.trim();
            if m.is_empty() {
                return None;
            }
            let pos = src.find(m)?;
            let a = src[..pos].rfind('$')?;
            let b = pos + m.len() + src[pos + m.len()..].find('$')? + 1;
            return Some(Span::new(slot.id.clone(), a..b));
        }
        let (pos, len) = match find_call(src, name) {
            Some(p) => (p, name.len()),
            None => {
                // Called through a binding: `#let b = helia.extern(name: "NAME", ..)`.
                let decl = src.match_indices(".extern(").map(|(i, _)| i).find(|&i| {
                    let rest = &src[i..];
                    let window = &rest[..rest.char_indices().nth(160).map_or(rest.len(), |(j, _)| j)];
                    window.contains(&format!("name: \"{name}\""))
                })?;
                let head = &src[..decl];
                let l = head.rfind("let ")? + 4;
                let b = head[l..].split('=').next()?.trim();
                (find_call(src, b)?, b.len())
            }
        };
        Some(Span::new(slot.id.clone(), pos..pos + len))
    }

    /// Output directory of a profile.
    pub fn output_dir(&self, profile: Option<&str>) -> Utf8PathBuf {
        let (_, p) = self.config.profile(profile);
        self.root.join(p.output)
    }

    /// Whether an extern request is computed in-process.
    #[allow(dead_code)]
    pub(crate) fn is_in_process(req: &ExternRequest) -> bool {
        matches!(req.spec.run, RunSpec::InProcess(_))
    }
}

impl Project {
    /// Entries whose diagnostics matter to a build of `prof`: the entries
    /// it publishes, plus (transitively) the entries they import
    /// definitions from, take kinds from, or read the source of.
    pub(crate) fn published_closure(&self, prof: &ProfileCtx) -> HashSet<EntryId> {
        let mut out: HashSet<EntryId> = prof.visible.clone();
        let mut stack: Vec<EntryId> = out.iter().cloned().collect();
        while let Some(id) = stack.pop() {
            let Some(slot) = self.slots.get(&id) else { continue };
            let mut next: Vec<EntryId> =
                self.graph.edges.get(&id).map(|e| e.iter().cloned().collect()).unwrap_or_default();
            let deps = [slot.p1().map(|p| p.deps.clone()), slot.p2().map(|p| p.deps.clone())];
            for (d, _) in deps.into_iter().flatten().flatten() {
                match d {
                    crate::deps::Dep::Export(e, _) | crate::deps::Dep::Exports(e) | crate::deps::Dep::ReadEntry(e) => {
                        next.push(e)
                    }
                    crate::deps::Dep::Kind(k) => next.extend(self.graph.kind_declarers.get(&k).cloned()),
                    _ => {}
                }
            }
            for n in next {
                if out.insert(n.clone()) {
                    stack.push(n);
                }
            }
        }
        out
    }
}

/// Position of the first call `name(` in `src` that is not the tail of a
/// longer identifier (`note(` is not a call of `e`).
/// Span of the transclusion by which the page entry `slot` enters a cycle
/// reported by `helia_core::expand` ("transclusion cycle: a -> b -> a"): its
/// `transclude("<next>"..)` call or `include "<next>"` (B-05).
fn transclusion_span(slot: &crate::project::Slot, message: &str) -> Option<Span> {
    let chain: Vec<&str> = message.strip_prefix("transclusion cycle: ")?.split(" -> ").collect();
    let at = chain.iter().position(|e| *e == slot.id.as_str())?;
    let next = chain.get(at + 1)?;
    let src = &slot.source;
    let quoted = format!("\"{next}\"");
    let inc = format!("include {quoted}");
    if let Some(i) = src.find(&inc) {
        return Some(Span::new(slot.id.clone(), i..i + inc.len()));
    }
    let start = src.match_indices("transclude(").map(|(i, _)| i).find(|&i| {
        src[i + "transclude(".len()..].trim_start().starts_with(&quoted)
            && !src[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_')
    })?;
    let from = ["helia.", "forest."].iter().find(|p| src[..start].ends_with(**p)).map_or(start, |p| start - p.len());
    // The matching close paren (strings are skipped).
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    for (j, c) in src[start..].char_indices() {
        match c {
            _ if in_str && esc => esc = false,
            '\\' if in_str => esc = true,
            '"' => in_str = !in_str,
            '(' if !in_str => depth += 1,
            ')' if !in_str => {
                depth -= 1;
                if depth == 0 {
                    return Some(Span::new(slot.id.clone(), from..start + j + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn find_call(src: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    src.match_indices(&format!("{name}(")).map(|(i, _)| i).find(|&i| {
        !src[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '.')
    })
}

impl Project {
    /// The profile's `publish-assets` globs that match no file under the
    /// asset roots (each would otherwise go unnoticed: a typo, or a renamed
    /// file now withheld).
    pub(crate) fn unmatched_publish_assets(&self, profile: &helia_core::config::Profile) -> Vec<String> {
        if profile.publish_assets.is_empty() {
            return vec![];
        }
        fn walk(root: &camino::Utf8Path, dir: &camino::Utf8Path, out: &mut Vec<String>) {
            let Ok(rd) = dir.read_dir_utf8() else { return };
            for e in rd.flatten() {
                let p = e.path();
                if e.file_name().starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    walk(root, p, out);
                } else if let Ok(rel) = p.strip_prefix(root) {
                    out.push(rel.as_str().to_string());
                }
            }
        }
        let mut names = Vec::new();
        for r in self.config.asset_roots() {
            walk(&r, &r, &mut names);
        }
        profile
            .publish_assets
            .iter()
            .filter(|p| !names.iter().any(|n| helia_core::glob_match(p.trim_start_matches('/'), n)))
            .cloned()
            .collect()
    }
}
