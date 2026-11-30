//! Read-mostly API used by the CLI, the daemon and the LSP: queries, entry
//! facts and metadata, previews, listings, kinds, status, gc, capture
//! refresh, link resolution.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use helia_capture::RefreshChange;
use helia_core::{CaptureSource, Diagnostic, EntryId, Fact, FieldType, Hash, Rows, Shape, Symbol, Term, Value, codes};
use serde_json::json;

use crate::ctx::ProfileCtx;
use crate::deps::{Dep, RDep};
use crate::project::Project;
use crate::rctx::compute_render;
use crate::types::{EntrySummary, FieldInfo, GcReport, GraphStatus, KindInfo, ListFilter, SortKey};

/// JSON form of a result term: entry references are objects `{"id", "title"}`
/// (see `clients/emacs/README.md`), dates are ISO strings, content is its
/// plain text.
pub fn term_json(f: Option<&Project>, t: &Term) -> serde_json::Value {
    match t {
        Term::Entry(e) => {
            let title = f
                .and_then(|f| f.slots.get(e))
                .and_then(|s| s.p1())
                .and_then(|p| p.info.title.as_ref().map(|t| t.plain_text()));
            match title {
                Some(t) => json!({ "id": e.as_str(), "title": t }),
                None => json!({ "id": e.as_str() }),
            }
        }
        Term::Str(s) => json!(&**s),
        Term::Int(i) => json!(i),
        Term::Float(x) => json!(x.0),
        Term::Bool(b) => json!(b),
        Term::Date(d) => json!(d.to_string()),
        Term::DateTime(d) => json!(d.to_string()),
        Term::Content(c) => json!(c.plain_text()),
        Term::Label(l) => json!(l.as_str()),
    }
}

impl Project {
    /// Run a Datalog program (with the `base/rules.dl` prelude) against the
    /// current facts.
    pub fn query(&mut self, program: &str) -> Result<Rows, Diagnostic> {
        self.query_shape(program, None)
    }

    /// [`Project::query`] with a declared result shape.
    pub fn query_shape(&mut self, program: &str, shape: Option<&Shape>) -> Result<Rows, Diagnostic> {
        self.analyze();
        self.engine.run(&self.facts, program, shape, self.today)
    }

    /// [`Project::query_shape`] seeing only what `profile` would publish:
    /// the facts of entries visible under the profile, the base library
    /// and the bibliography (the same view pages built under the profile
    /// query). `None` queries every fact, like [`Project::query`].
    pub fn query_as(
        &mut self,
        program: &str,
        shape: Option<&Shape>,
        profile: Option<&str>,
    ) -> Result<Rows, Diagnostic> {
        let Some(name) = profile else { return self.query_shape(program, shape) };
        self.analyze();
        let prof = self.profile_ctx(Some(name));
        match self.fact_view(&prof) {
            Some(view) => self.engine.run(&view, program, shape, self.today),
            None => self.engine.run(&self.facts, program, shape, self.today),
        }
    }

    /// Rows as JSON: an array of objects keyed by column name.
    pub fn rows_json(&self, rows: &Rows) -> serde_json::Value {
        let v: Vec<serde_json::Value> = rows
            .rows
            .iter()
            .map(|r| {
                let m: serde_json::Map<String, serde_json::Value> =
                    rows.columns.iter().zip(r).map(|(c, t)| (c.to_string(), term_json(Some(self), t))).collect();
                serde_json::Value::Object(m)
            })
            .collect();
        serde_json::Value::Array(v)
    }

    /// Facts emitted by an entry (first pass).
    pub fn entry_facts(&mut self, id: &EntryId) -> Option<Vec<Fact>> {
        self.analyze();
        self.slots.get(id).and_then(|s| s.p1()).map(|p| (*p.facts).clone())
    }

    /// Entries that link to (or cite) `id`, from the `backlink` relation.
    pub fn backlinks(&mut self, id: &EntryId) -> Vec<EntryId> {
        let q = format!(
            "?from -: backlink \"{}\" ?from\norder by ?from",
            id.as_str().replace('\\', "\\\\").replace('"', "\\\"")
        );
        match self.query(&q) {
            Ok(rows) => rows
                .rows
                .into_iter()
                .filter_map(|r| r.into_iter().next())
                .filter_map(|t| t.as_text().map(EntryId::new))
                .collect(),
            Err(_) => vec![],
        }
    }

    /// Body HTML of one entry for previews (transclusions expanded, pending
    /// externs as placeholders). The entry is rendered even if the profile
    /// would not write it.
    pub fn render_entry(&mut self, id: &EntryId, profile: Option<&str>) -> Result<String, Diagnostic> {
        self.analyze();
        if !self.slots.contains_key(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`")));
        }
        let base = self.profile_ctx(profile);
        let mut visible = base.visible.clone();
        let name = format!("{}\u{0}preview", base.name);
        // The previewed entry is always included (queries see it through a
        // separate fact view when the profile would not write it).
        let view_key = if visible.insert(id.clone()) { name.clone() } else { base.name.clone() };
        let prof = ProfileCtx { name, view_key, profile: base.profile, visible };
        let mut ids = self.transclusion_closure(id);
        ids.retain(|c| prof.is_visible(c));
        ids.push(id.clone());
        self.run_pass2(&ids, &prof);
        let slot = self.slots.get(id).expect("checked");
        let r = compute_render(self, &prof, slot).ok_or_else(|| Diagnostic::error(codes::E_RUNTIME, "no page"))?;
        Ok(r.body_html.to_string())
    }

    /// An entry's metadata: all fields as a JSON object (with `id`, `kind`,
    /// `path`), or one field's value (`null` when absent).
    pub fn get(&mut self, id: &EntryId, field: Option<&str>) -> Result<serde_json::Value, Diagnostic> {
        self.analyze();
        let slot = self.slots.get(id).ok_or_else(|| Diagnostic::error(codes::E_IMPORT, format!("no entry `{id}`")))?;
        let p = slot.p1().ok_or_else(|| Diagnostic::error(codes::E_RUNTIME, "entry not elaborated"))?;
        match field {
            Some(f) => Ok(p.module.meta.get(f).map(Value::to_json).unwrap_or(serde_json::Value::Null)),
            None => {
                let meta: serde_json::Map<String, serde_json::Value> =
                    p.module.meta.iter().map(|(k, v)| (k.to_string(), v.to_json())).collect();
                Ok(json!({
                    "id": id.as_str(),
                    "kind": p.info.kind.as_ref().map(|k| k.as_str()).unwrap_or("note"),
                    "path": slot.rel_path(),
                    "visibility": p.visibility,
                    "meta": meta,
                }))
            }
        }
    }

    /// Source text and parsed metadata (`entry.get`).
    pub fn entry_get(&mut self, id: &EntryId) -> Result<serde_json::Value, Diagnostic> {
        let mut v = self.get(id, None)?;
        v["source"] = json!(self.source(id).map(|s| s.to_string()));
        Ok(v)
    }

    /// Kinds declared anywhere (project and base), by name.
    pub fn kinds(&mut self) -> Vec<KindInfo> {
        self.analyze();
        let mut out = Vec::new();
        for (name, decl) in &self.graph.kind_declarers {
            let Some(p) = self.slots.get(decl).and_then(|s| s.p1()) else { continue };
            let Some((spec, _)) = p.kinds.get(name) else { continue };
            out.push(KindInfo {
                name: spec.name.to_string(),
                extends: spec.extends.as_ref().map(|s| s.to_string()),
                defined_in: Some(decl.clone()),
                fields: spec
                    .fields
                    .iter()
                    .map(|f| {
                        let (ty, values) = field_type_name(&f.ty);
                        FieldInfo {
                            name: f.name.to_string(),
                            ty,
                            values,
                            optional: f.optional,
                            default: f.default.as_ref().map(Value::to_json),
                        }
                    })
                    .collect(),
                relations: spec
                    .relations
                    .iter()
                    .map(|r| (r.name.to_string(), r.fields.iter().map(|s| s.to_string()).collect()))
                    .collect(),
                skeletons: spec.skeletons.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
                pdf_export: spec.pdf.export,
            });
        }
        out
    }

    /// Entries with title, kind, visibility, path, tags, date and mtime.
    pub fn entries_list(&mut self, filter: &ListFilter, sort: SortKey) -> Vec<EntrySummary> {
        self.entries_list_with(filter, sort, &[])
    }

    /// [`Self::entries_list`], each entry with the metadata `fields` asked
    /// for: a field's value as `entry.get` gives it, except a todo's `status`
    /// and `due`, which are its `todo` fact's (the kind's default status
    /// applied; no due date is `""`).
    pub fn entries_list_with(&mut self, filter: &ListFilter, sort: SortKey, fields: &[String]) -> Vec<EntrySummary> {
        self.analyze();
        let text = filter.text.as_ref().map(|t| t.to_lowercase());
        let mut out = Vec::new();
        for s in self.slots.values() {
            if s.is_base() && !filter.include_base {
                continue;
            }
            let Some(p) = s.p1() else { continue };
            let kind = p.info.kind.as_ref().map(|k| k.to_string()).unwrap_or_else(|| "note".into());
            let title = p.info.title.as_ref().map(|t| t.plain_text()).unwrap_or_default();
            let tags: Vec<String> = p
                .facts
                .iter()
                .filter(|f| f.relation.as_str() == "tag")
                .filter_map(|f| f.args.get(1).and_then(Term::as_text).map(str::to_string))
                .collect();
            let date = p
                .facts
                .iter()
                .find(|f| f.relation.as_str() == "date")
                .and_then(|f| f.args.get(1))
                .map(|t| t.to_string());
            if filter.kind.as_ref().is_some_and(|k| *k != kind) {
                continue;
            }
            if filter.tag.as_ref().is_some_and(|t| !tags.contains(t)) {
                continue;
            }
            if filter.visibility.as_ref().is_some_and(|v| *v != p.visibility) {
                continue;
            }
            if let Some(t) = &text
                && !s.id.as_str().to_lowercase().contains(t)
                && !title.to_lowercase().contains(t)
            {
                continue;
            }
            out.push(EntrySummary {
                id: s.id.clone(),
                title,
                kind,
                visibility: p.visibility.clone(),
                path: s.rel_path().map(str::to_string),
                tags,
                date,
                mtime: s.mtime,
                fields: fields
                    .iter()
                    .filter_map(|name| {
                        let todo = p.facts.iter().find(|f| f.relation.as_str() == "todo");
                        let fact = match (name.as_str(), todo) {
                            ("status", Some(t)) => t.args.get(1),
                            ("due", Some(t)) => t.args.get(2),
                            _ => None,
                        };
                        let v = match fact {
                            Some(t) => serde_json::Value::String(
                                t.as_text().map(str::to_string).unwrap_or_else(|| t.to_string()),
                            ),
                            None => p.module.meta.get(name.as_str())?.to_json(),
                        };
                        Some((name.clone(), v))
                    })
                    .collect(),
            });
        }
        match sort {
            SortKey::Id => {}
            SortKey::Title => out.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.id.cmp(&b.id))),
            SortKey::Date => out.sort_by(|a, b| b.date.cmp(&a.date).then_with(|| a.id.cmp(&b.id))),
            SortKey::Mtime => out.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| a.id.cmp(&b.id))),
        }
        out
    }

    /// Graph statistics and the timing of the last build.
    pub fn status(&self) -> GraphStatus {
        GraphStatus {
            root: self.root.clone(),
            revision: self.revision,
            entries: self.slots.values().filter(|s| self.is_project_entry(&s.id)).count(),
            base_entries: self.slots.values().filter(|s| s.is_base()).count(),
            bibliography_entries: self.slots.values().filter(|s| s.is_bib()).count(),
            facts: self.facts.len(),
            relations: self.facts.relations().count(),
            cached_queries: self.caches.queries.len(),
            events_total: self.events_total.load(std::sync::atomic::Ordering::Relaxed),
            last_build: self.last_timings.clone(),
            last_profile: self.last_profile.clone(),
        }
    }

    /// Remove store objects that nothing references: assets and captures
    /// used by entries, extern results used by pages, widget bundles, PDF
    /// exports, and the capture bookkeeping namespaces are kept.
    pub fn gc(&mut self) -> Result<GcReport, Diagnostic> {
        self.analyze();
        // Render everything once (no externs run) to learn which extern
        // results pages use.
        let base = self.profile_ctx(None);
        let visible: HashSet<EntryId> = self.slots.values().filter(|s| !s.is_base()).map(|s| s.id.clone()).collect();
        let name = format!("{}\u{0}gc", base.name);
        let prof = ProfileCtx { view_key: name.clone(), name, profile: base.profile, visible };
        let mut ids: Vec<EntryId> = prof.visible.iter().cloned().collect();
        ids.sort();
        self.run_pass2(&ids, &prof);
        let mut referenced: BTreeSet<Hash> = BTreeSet::new();
        let mut extern_reqs = Vec::new();
        for id in &ids {
            let Some(slot) = self.slots.get(id) else { continue };
            if let Some(r) = compute_render(self, &prof, slot) {
                for (d, _) in &r.deps {
                    if let RDep::Extern(q) = d {
                        extern_reqs.push(q.0.clone());
                    }
                }
            }
        }
        for slot in self.slots.values() {
            for deps in [slot.p1().map(|p| p.deps.clone()), slot.p2().map(|p| p.deps.clone())].into_iter().flatten() {
                for (d, _) in deps {
                    match d {
                        Dep::DataExtern(q) => extern_reqs.push(q.0.clone()),
                        Dep::Asset(n) => {
                            if let Some(Ok(rec)) = self.caches.assets.lock().get(&n) {
                                referenced.insert(rec.hash);
                            }
                        }
                        _ => {}
                    }
                }
            }
            if let Some(p) = slot.p1() {
                for f in p.facts.iter() {
                    let hex = match f.relation.as_str() {
                        "asset-ref" => f.args.get(1),
                        "capture" => f.args.get(4),
                        "widget-source" => f.args.get(1),
                        _ => None,
                    };
                    if let Some(h) = hex.and_then(Term::as_text).and_then(Hash::from_hex) {
                        referenced.insert(h);
                    }
                }
            }
        }
        for q in extern_reqs {
            let key = self.runner.store_key(&q);
            if let Some(h) = self.store.lookup_keyed(helia_extern::runner::STORE_NS, &key) {
                referenced.insert(h);
            }
        }
        for ns in ["capture", "capture-branch", "capture-remote", helia_widgets::STORE_NS, "pdf"] {
            referenced.extend(self.store.keyed_objects(ns));
        }
        // External-source snapshots (records, raw bytes, seen requests).
        referenced.extend(helia_external::gc_roots(&self.store));
        let st = self.store.gc(&referenced).map_err(|e| Diagnostic::error(codes::E_IO, format!("gc: {e}")))?;
        Ok(GcReport { kept: st.kept, removed: st.removed, removed_keys: st.removed_keys, freed_bytes: st.freed_bytes })
    }

    /// `helia capture refresh [SOURCE]`: fetch remote sources and re-resolve
    /// branches, then invalidate capture fingerprints.
    pub fn capture_refresh(&mut self, source: Option<&str>) -> Result<Vec<RefreshChange>, Diagnostic> {
        let src = source.map(|s| CaptureSource(s.to_string()));
        let r = self.capturer.refresh(src.as_ref())?;
        self.caches.captures.lock().clear();
        self.revision += 1;
        Ok(r)
    }

    /// Resolve a link target as the compiler would: `id` or `id:label`.
    pub fn link_resolve(&mut self, text: &str, from: Option<&EntryId>) -> serde_json::Value {
        self.analyze();
        let t = text.trim().trim_start_matches('@').trim_start_matches('<').trim_end_matches('>');
        let (id, label) = match t.split_once(':') {
            Some((i, l)) if !i.is_empty() => (i.to_string(), Some(l.to_string())),
            Some((_, l)) => (from.map(|f| f.to_string()).unwrap_or_default(), Some(l.to_string())),
            None => (t.to_string(), None),
        };
        let id = EntryId::new(&id);
        let p = self.slots.get(&id).and_then(|s| s.p1());
        let exists = p.is_some();
        let label_ok = match (&label, &p) {
            (Some(l), Some(p)) => p.info.labels.contains(l.as_str()),
            (None, _) => true,
            _ => false,
        };
        json!({
            "id": id.as_str(),
            "label": label,
            "exists": exists,
            "label_exists": label_ok,
            "title": p.as_ref().and_then(|p| p.info.title.as_ref().map(|t| t.plain_text())),
            "kind": p.as_ref().map(|p| p.info.kind.as_ref().map(|k| k.to_string()).unwrap_or_else(|| "note".into())),
            "path": self.slots.get(&id).and_then(|s| s.rel_path().map(str::to_string)),
            "href": exists.then(|| self.config.entry_href(id.as_str())),
        })
    }

    /// Kind spec of an entry (for field types), if any.
    pub(crate) fn entry_kind_fields(&self, id: &EntryId) -> BTreeMap<Symbol, FieldType> {
        let mut m = BTreeMap::new();
        if let Some(p) = self.slots.get(id).and_then(|s| s.p1()) {
            let spec = p.module.kind_spec.clone().or_else(|| {
                let decl = self.graph.kind_declarers.get("note")?;
                self.slots.get(decl)?.p1()?.kinds.get("note").map(|(s, _)| s.clone())
            });
            if let Some(spec) = spec {
                for f in &spec.fields {
                    m.insert(f.name.clone(), f.ty.clone());
                }
            }
        }
        m
    }
}

/// `(type name, enum values)` of a field type.
pub(crate) fn field_type_name(t: &FieldType) -> (String, Vec<String>) {
    match t {
        FieldType::String => ("string".into(), vec![]),
        FieldType::Content => ("content".into(), vec![]),
        FieldType::Date => ("date".into(), vec![]),
        FieldType::Datetime => ("datetime".into(), vec![]),
        FieldType::Number => ("number".into(), vec![]),
        FieldType::Boolean => ("boolean".into(), vec![]),
        FieldType::Enum(v) => ("enum".into(), v.clone()),
        FieldType::EntryRef => ("entry-ref".into(), vec![]),
        FieldType::AssetRef => ("asset-ref".into(), vec![]),
        FieldType::List(inner) => (format!("list of {}", field_type_name(inner).0), vec![]),
        FieldType::Any => ("any".into(), vec![]),
    }
}

#[allow(dead_code)]
fn _arc(_: Arc<()>) {}

impl Project {
    /// Line/column (1-based, columns in UTF-8 bytes) of a byte offset in an
    /// entry's source.
    pub fn line_col(&self, id: &EntryId, offset: usize) -> Option<(usize, usize)> {
        let src = self.source(id)?;
        let sp = helia_core::Span::new(id.clone(), offset..offset);
        let (l, c) = sp.line_col(&src);
        Some((l + 1, c + 1))
    }

    /// Editor-friendly JSON of a diagnostic: `entry`, `path`, `code`,
    /// `severity`, `message`, `notes`, and `line`/`column`/`end_line`/
    /// `end_column` (1-based) plus the byte `range` when it has a span.
    pub fn diagnostic_json(&self, d: &crate::types::EntryDiagnostic) -> serde_json::Value {
        let dg = &d.diagnostic;
        let mut v = json!({
            "entry": d.entry.as_ref().map(|e| e.as_str()),
            "path": d.path,
            "code": dg.code,
            "severity": dg.severity,
            "message": dg.message,
            "notes": dg.notes,
        });
        if let Some(sp) = &dg.span {
            v["range"] = json!([sp.range.start, sp.range.end]);
            if let (Some(a), Some(b)) =
                (self.line_col(&sp.entry, sp.range.start), self.line_col(&sp.entry, sp.range.end))
            {
                v["line"] = json!(a.0);
                v["column"] = json!(a.1);
                v["end_line"] = json!(b.0);
                v["end_column"] = json!(b.1);
            }
        }
        v
    }

    /// Human rendering: `error[E-CODE]: message` then `  --> path:line:col`
    /// (the entry's source path, or its ID), then notes.
    pub fn render_diagnostic(&self, d: &crate::types::EntryDiagnostic) -> String {
        let dg = &d.diagnostic;
        let sev = match dg.severity {
            helia_core::Severity::Error => "error",
            helia_core::Severity::Warning => "warning",
            helia_core::Severity::Info => "info",
        };
        let mut s = format!("{sev}[{}]: {}", dg.code, dg.message);
        let loc = d.path.clone().or_else(|| d.entry.as_ref().map(|e| e.to_string()));
        match (&dg.span, loc) {
            (Some(sp), loc) => {
                let where_ = loc.unwrap_or_else(|| sp.entry.to_string());
                match self.line_col(&sp.entry, sp.range.start) {
                    Some((l, c)) => s.push_str(&format!("\n  --> {where_}:{l}:{c}")),
                    None => s.push_str(&format!("\n  --> {where_}@{}", sp.range.start)),
                }
                if let Some(e) = &d.entry
                    && d.path.is_some()
                {
                    s.push_str(&format!(" ({e})"));
                }
            }
            (None, Some(loc)) => s.push_str(&format!("\n  --> {loc}")),
            (None, None) => {}
        }
        for n in &dg.notes {
            s.push_str(&format!("\n  = note: {n}"));
        }
        s
    }
}
