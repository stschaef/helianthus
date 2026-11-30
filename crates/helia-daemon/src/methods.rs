//! Method implementations: parameter decoding and the calls into
//! [`helia_build::Project`].

use helia_build::{FieldValue, ListFilter, Project, SortKey};
use helia_core::{ColumnType, Diagnostic, EntryId, Shape, Symbol};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::protocol::*;
use crate::server::{CallCtx, Daemon, diag_json, group_diagnostics, lock};

/// Decoded parameters: by-name (an object) or by-position (an array,
/// mapped onto [`MethodSpec::params`]). `null`, `{}` and `""` count as
/// absent for optional scalar parameters (the Emacs client encodes `nil`
/// as `{}`).
pub(crate) struct Params {
    map: Map<String, Value>,
}

impl Params {
    pub fn new(spec: &MethodSpec, v: Value) -> Result<Params, RpcError> {
        let map = match v {
            Value::Null => Map::new(),
            Value::Object(m) => m,
            Value::Array(a) => {
                if a.len() > spec.params.len() {
                    return Err(RpcError::invalid_params(format!(
                        "`{}` takes at most {} positional parameters",
                        spec.name,
                        spec.params.len()
                    )));
                }
                spec.params.iter().map(|p| p.to_string()).zip(a).collect()
            }
            _ => return Err(RpcError::invalid_params("`params` must be an object or an array")),
        };
        Ok(Params { map })
    }

    pub fn object(&self) -> &Map<String, Value> {
        &self.map
    }

    fn raw(&self, k: &str) -> Option<&Value> {
        match self.map.get(k) {
            None | Some(Value::Null) => None,
            Some(Value::Object(o)) if o.is_empty() => None,
            Some(Value::String(s)) if s.is_empty() => None,
            Some(v) => Some(v),
        }
    }

    fn opt_str(&self, k: &str) -> Result<Option<String>, RpcError> {
        match self.raw(k) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(Value::Number(n)) => Ok(Some(n.to_string())),
            Some(Value::Bool(b)) => Ok(Some(b.to_string())),
            Some(_) => Err(RpcError::invalid_params(format!("`{k}` must be a string"))),
        }
    }

    fn str(&self, k: &str) -> Result<String, RpcError> {
        self.opt_str(k)?.ok_or_else(|| RpcError::invalid_params(format!("missing parameter `{k}`")))
    }

    /// A string parameter that may be empty (source text).
    fn text(&self, k: &str) -> Result<String, RpcError> {
        match self.map.get(k) {
            Some(Value::String(s)) => Ok(s.clone()),
            _ => Err(RpcError::invalid_params(format!("missing string parameter `{k}`"))),
        }
    }

    fn opt_bool(&self, k: &str) -> Result<bool, RpcError> {
        match self.raw(k) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(RpcError::invalid_params(format!("`{k}` must be a boolean"))),
        }
    }

    fn opt_u32(&self, k: &str) -> Result<Option<u32>, RpcError> {
        match self.raw(k) {
            None => Ok(None),
            Some(v) => v
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .map(Some)
                .ok_or_else(|| RpcError::invalid_params(format!("`{k}` must be a non-negative integer"))),
        }
    }

    fn id(&self) -> Result<EntryId, RpcError> {
        Ok(EntryId::new(&self.str("id")?))
    }
}

/// A compiler diagnostic as a JSON-RPC error (`HELIA_ERROR`).
pub(crate) fn helia_error(d: &Diagnostic, src: Option<&str>) -> RpcError {
    let item = json!({
        "code": d.code, "severity": d.severity, "message": d.message, "notes": d.notes,
        "range": d.span.as_ref().map(|s| [s.range.start, s.range.end]),
    });
    RpcError::new(codes::HELIA_ERROR, d.message.clone()).with_data(json!({
        "code": d.code,
        "diagnostics": [item],
        "rendered": d.render_human(src),
    }))
}

pub(crate) fn to_value<T: serde::Serialize>(v: &T) -> Result<Value, RpcError> {
    serde_json::to_value(v).map_err(|e| RpcError::new(codes::INTERNAL_ERROR, e.to_string()))
}

fn require_entry(f: &Project, id: &EntryId) -> Result<(), RpcError> {
    if f.source(id).is_none() && f.entry_file(id).is_none() && !f.ids().contains(id) {
        return Err(RpcError::not_found(id.as_str()));
    }
    Ok(())
}

fn items(v: Vec<Value>) -> Vec<DiagnosticItem> {
    v.into_iter().filter_map(|d| serde_json::from_value(d).ok()).collect()
}

fn parse_shape(v: &Value) -> Result<Shape, RpcError> {
    let ty = |s: &Value| -> Result<ColumnType, RpcError> {
        serde_json::from_value(s.clone()).map_err(|_| {
            RpcError::invalid_params(format!(
                "unknown column type {s} (expected entry-ref, string, number, date, content or any)"
            ))
        })
    };
    let cols = match v {
        Value::Object(m) => {
            m.iter().map(|(k, t)| Ok((Symbol::new(k), ty(t)?))).collect::<Result<Vec<_>, RpcError>>()?
        }
        Value::Array(a) => a
            .iter()
            .map(|pair| match pair.as_array().map(|p| p.as_slice()) {
                Some([Value::String(k), t]) => Ok((Symbol::new(k), ty(t)?)),
                _ => Err(RpcError::invalid_params("`shape` entries must be [column, type] pairs")),
            })
            .collect::<Result<Vec<_>, RpcError>>()?,
        _ => return Err(RpcError::invalid_params("`shape` must be an object {column: type}")),
    };
    Ok(Shape(cols))
}

fn fields_param(p: &Params) -> Result<Vec<(String, String)>, RpcError> {
    let scalar = |k: &str, v: &Value| -> Result<String, RpcError> {
        match v {
            Value::String(s) => Ok(s.clone()),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            Value::Array(a) => Ok(a
                .iter()
                .map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string()))
                .collect::<Vec<_>>()
                .join(", ")),
            _ => Err(RpcError::invalid_params(format!("field `{k}` must be a string"))),
        }
    };
    match p.raw("fields") {
        None => Ok(vec![]),
        Some(Value::Object(m)) => m.iter().map(|(k, v)| Ok((k.clone(), scalar(k, v)?))).collect(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|pair| match pair.as_array().map(|p| p.as_slice()) {
                Some([Value::String(k), v]) => Ok((k.clone(), scalar(k, v)?)),
                _ => Err(RpcError::invalid_params("`fields` entries must be [name, value] pairs")),
            })
            .collect(),
        Some(_) => Err(RpcError::invalid_params("`fields` must be an object {name: value}")),
    }
}

pub(crate) fn call(d: &Daemon, name: &str, p: &Params, ctx: &CallCtx) -> Result<Value, RpcError> {
    let sh = &d.shared;
    match name {
        "entries.list" => {
            let filter: ListFilter = match p.raw("filter") {
                None => ListFilter::default(),
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|e| RpcError::invalid_params(format!("bad `filter`: {e}")))?,
            };
            let sort: SortKey = match p.raw("sort") {
                None => SortKey::Id,
                Some(v) => serde_json::from_value(v.clone())
                    .map_err(|_| RpcError::invalid_params("`sort` must be one of id, title, date, mtime"))?,
            };
            let fields: Vec<String> = match p.raw("fields") {
                None => vec![],
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|f| f.as_str().map(str::to_string))
                    .collect::<Option<_>>()
                    .ok_or_else(|| RpcError::invalid_params("`fields` must be an array of field names"))?,
                Some(_) => return Err(RpcError::invalid_params("`fields` must be an array of field names")),
            };
            let list = lock(&sh.project).entries_list_with(&filter, sort, &fields);
            let out: Vec<EntryItem> = list
                .into_iter()
                .map(|e| EntryItem {
                    id: e.id.to_string(),
                    title: e.title,
                    kind: e.kind,
                    visibility: e.visibility,
                    path: e.path,
                    tags: e.tags,
                    date: e.date,
                    mtime: e.mtime,
                    fields: e.fields,
                })
                .collect();
            to_value(&out)
        }
        "meta.edit" => {
            let text = p.text("text")?;
            let field = p.opt_str("field")?.unwrap_or_else(|| "tags".into());
            let op = if let Some(t) = p.opt_str("add_tag")? {
                helia_build::edit::MetaOp::AddTag(t)
            } else if let Some(t) = p.opt_str("remove_tag")? {
                helia_build::edit::MetaOp::RemoveTag(t)
            } else if let Some(v) = p.raw("value") {
                let v = match v {
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                if p.opt_bool("expr")? {
                    helia_build::edit::MetaOp::Set(v)
                } else {
                    let id = p.opt_str("id")?.map(|s| EntryId::new(&s));
                    helia_build::edit::MetaOp::Set(lock(&sh.project).field_expr(id.as_ref(), &field, &v))
                }
            } else {
                helia_build::edit::MetaOp::Read
            };
            let r = helia_build::edit::meta_edit(&text, &field, &op).map_err(|e| helia_error(&e, Some(&text)))?;
            to_value(&r)
        }
        "config.get" => {
            let f = lock(&sh.project);
            let c = f.config();
            let paths = |v: Vec<camino::Utf8PathBuf>| v.into_iter().map(|p| p.to_string()).collect::<Vec<_>>();
            Ok(json!({
                "root": c.root.to_string(),
                "entries": paths(c.entry_roots()),
                "assets": paths(c.asset_roots()),
                "id_prefix": c.project.id_prefix,
                "author": c.project.author,
                "default_visibility": c.project.default_visibility,
                "unlisted_tags": c.project.unlisted_tags,
                "references": {
                    "dir": c.references.dir.to_string(),
                    "pdf_dir": c.references.pdf_dir.to_string(),
                    "unpaywall_email": c.references.unpaywall_email,
                },
            }))
        }
        "entry.get" => {
            let id = p.id()?;
            let mut f = lock(&sh.project);
            require_entry(&f, &id)?;
            let v = f.entry_get(&id).map_err(|e| helia_error(&e, None))?;
            let meta = v.get("meta").and_then(Value::as_object).cloned().unwrap_or_default();
            let out = EntryDetails {
                id: id.to_string(),
                kind: v["kind"].as_str().unwrap_or("note").to_string(),
                path: v["path"].as_str().map(str::to_string),
                visibility: v["visibility"].as_str().unwrap_or_default().to_string(),
                meta,
                source: v["source"].as_str().map(str::to_string),
                overlay: lock(&sh.overlays).contains(id.as_str()),
            };
            to_value(&out)
        }
        "entry.facts" => {
            let id = p.id()?;
            let mut f = lock(&sh.project);
            let facts = f.entry_facts(&id).ok_or_else(|| RpcError::not_found(id.as_str()))?;
            let out: Vec<FactItem> = facts
                .iter()
                .map(|fa| FactItem {
                    relation: fa.relation.to_string(),
                    args: fa.args.iter().map(|t| helia_build::term_json(Some(&f), t)).collect(),
                })
                .collect();
            to_value(&out)
        }
        "entry.backlinks" => {
            let id = p.id()?;
            let mut f = lock(&sh.project);
            require_entry(&f, &id)?;
            let v: Vec<String> = f.backlinks(&id).into_iter().map(|e| e.to_string()).collect();
            to_value(&v)
        }
        "entry.render" => {
            let id = p.id()?;
            let profile = p.opt_str("profile")?;
            let mut f = lock(&sh.project);
            require_entry(&f, &id)?;
            let html = f.render_entry(&id, profile.as_deref()).map_err(|e| helia_error(&e, None))?;
            to_value(&Rendered { html })
        }
        "entry.pdf" => {
            let id = p.id()?;
            let depth = p.opt_u32("depth")?;
            let profile = p.opt_str("profile")?;
            let mut f = lock(&sh.project);
            require_entry(&f, &id)?;
            match f.pdf(&id, depth, profile.as_deref()) {
                Ok(r) => {
                    let src = f.source(&id);
                    let diagnostics = r
                        .diagnostics
                        .iter()
                        .map(|dg| DiagnosticItem {
                            entry: Some(id.to_string()),
                            path: None,
                            code: dg.code.to_string(),
                            severity: serde_json::to_value(dg.severity)
                                .ok()
                                .and_then(|v| v.as_str().map(str::to_string))
                                .unwrap_or_default(),
                            message: dg.message.clone(),
                            notes: dg.notes.clone(),
                            range: dg.span.as_ref().map(|s| [s.range.start, s.range.end]),
                            line: None,
                            column: None,
                            end_line: None,
                            end_column: None,
                            rendered: dg.render_human(src.as_deref()),
                        })
                        .collect();
                    to_value(&PdfItem {
                        path: r.path.to_string(),
                        hash: r.hash.to_hex(),
                        size: r.bytes.len() as u64,
                        cached: r.cached,
                        diagnostics,
                    })
                }
                Err(ds) => {
                    let src = f.source(&id);
                    let first = ds.first().cloned().unwrap_or_else(|| Diagnostic::error("E-PDF", "PDF export failed"));
                    let mut e = helia_error(&first, src.as_deref());
                    let rendered: Vec<String> = ds.iter().map(|d| d.render_human(src.as_deref())).collect();
                    if let Some(data) = e.data.as_mut() {
                        data["rendered"] = json!(rendered.join("\n"));
                        data["diagnostics"] = ds
                            .iter()
                            .map(|d| json!({"code": d.code, "severity": d.severity, "message": d.message}))
                            .collect();
                    }
                    Err(e)
                }
            }
        }
        "entry.export" => entry_export(sh, p),
        "entry.create" => {
            let kind = p.str("kind")?;
            let skeleton = p.opt_str("skeleton")?;
            let mut fields = fields_param(p)?;
            let mut title = p.opt_str("title")?;
            if let Some(i) = fields.iter().position(|(k, _)| k == "title") {
                let (_, t) = fields.remove(i);
                if title.is_none() {
                    title = Some(t);
                }
            }
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let n = f
                    .new_entry(&kind, skeleton.as_deref(), &fields, title.as_deref())
                    .map_err(|e| helia_error(&e, None))?;
                let evs = d.rebuild_locked(&mut f, vec![n.path.clone()]);
                (Created { id: n.id.to_string(), path: n.path.to_string(), cursor: n.cursor }, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "entry.set" => {
            let id = p.id()?;
            let field = p.str("field")?;
            let value = p.text("value").or_else(|_| p.str("value"))?;
            let v = if p.opt_bool("expr")? { FieldValue::Expr(value) } else { FieldValue::Auto(value) };
            let (res, evs) = {
                let mut f = lock(&sh.project);
                require_entry(&f, &id)?;
                let before = f.entry_file(&id).and_then(|p| std::fs::read(p).ok());
                let path = f.set(&id, &field, v).map_err(|e| helia_error(&e, None))?;
                let changed = std::fs::read(&path).ok() != before;
                lock(&sh.overlays).remove(id.as_str());
                let evs = if changed { d.rebuild_locked(&mut f, vec![path.clone()]) } else { None };
                (SetResult { path: path.to_string(), changed }, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "edits.apply" => {
            let doc =
                p.map.get("edits").cloned().ok_or_else(|| RpcError::invalid_params("missing parameter `edits`"))?;
            let edits = helia_build::edits::parse_edits_document(&doc)
                .map_err(|e| RpcError::invalid_params(format!("`edits`: {}", e.message)))?;
            let opts = helia_build::ApplyOptions { force: p.opt_bool("force")?, dry_run: p.opt_bool("dry_run")? };
            let (report, evs) = {
                let mut f = lock(&sh.project);
                let report = f.apply_edits(&edits, opts);
                let paths: Vec<camino::Utf8PathBuf> = report.paths.iter().map(camino::Utf8PathBuf::from).collect();
                {
                    let mut ov = lock(&sh.overlays);
                    for r in &report.results {
                        if r.status == "applied"
                            && let Some(id) = &r.id
                        {
                            ov.remove(id.as_str());
                        }
                    }
                }
                let evs = if paths.is_empty() { None } else { d.rebuild_locked(&mut f, paths) };
                (report, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&report)
        }
        "entry.diagnostics" => {
            let id = p.opt_str("id")?.map(|s| EntryId::new(&s));
            let mut f = lock(&sh.project);
            if let Some(id) = &id {
                require_entry(&f, id)?;
            }
            let ds = f.diagnostics(id.as_ref());
            let v: Vec<Value> = ds.iter().map(|x| diag_json(&f, x)).collect();
            Ok(Value::Array(v))
        }
        "entry.source.set" | "entry.source.clear" => {
            let id = p.id()?;
            let set = name == "entry.source.set";
            let text = if set { Some(p.text("text")?) } else { None };
            let (res, notes) = {
                let mut f = lock(&sh.project);
                require_entry(&f, &id)?;
                let Some(path) = f.entry_file(&id) else {
                    return Err(RpcError::new(codes::HELIA_ERROR, format!("`{id}` has no source file")));
                };
                match &text {
                    Some(t) => {
                        f.set_source(&id, t);
                        lock(&sh.overlays).insert(id.to_string());
                    }
                    None => {
                        f.apply_changes(std::slice::from_ref(&path));
                        lock(&sh.overlays).remove(id.as_str());
                    }
                }
                let ds = f.diagnostics(Some(&id));
                let mut grouped = group_diagnostics(&f, &ds);
                let rel = path.strip_prefix(f.root()).map(|r| r.to_string()).unwrap_or_else(|_| path.to_string());
                grouped.entry(Some(id.to_string())).or_insert_with(|| (Some(rel), vec![]));
                let this = grouped.get(&Some(id.to_string())).map(|g| g.1.clone()).unwrap_or_default();
                grouped.retain(|k, _| k.as_deref() == Some(id.as_str()));
                let notes = d.diff_diagnostics(grouped, false);
                (SourceResult { id: id.to_string(), overlay: set, diagnostics: items(this) }, notes)
            };
            d.publish_notes(&[], notes);
            to_value(&res)
        }
        "link.resolve" => {
            let text = p.str("text")?;
            let from = p.opt_str("from")?.map(|s| EntryId::new(&s));
            let v = lock(&sh.project).link_resolve(&text, from.as_ref());
            let t: LinkTarget =
                serde_json::from_value(v).map_err(|e| RpcError::new(codes::INTERNAL_ERROR, e.to_string()))?;
            to_value(&t)
        }
        "kinds.list" => {
            let kinds = lock(&sh.project).kinds();
            let out: Vec<KindItem> = kinds
                .into_iter()
                .map(|k| KindItem {
                    name: k.name,
                    extends: k.extends,
                    defined_in: k.defined_in.map(|e| e.to_string()),
                    fields: k
                        .fields
                        .into_iter()
                        .map(|fi| FieldItem {
                            name: fi.name,
                            ty: fi.ty,
                            values: fi.values,
                            optional: fi.optional,
                            default: fi.default,
                        })
                        .collect(),
                    relations: k.relations.into_iter().map(|(name, columns)| RelationItem { name, columns }).collect(),
                    skeletons: k.skeletons,
                    pdf_export: k.pdf_export,
                })
                .collect();
            to_value(&out)
        }
        "query.run" => {
            let program = p.text("program")?;
            let shape = p.raw("shape").map(parse_shape).transpose()?;
            let mut profile = p.opt_str("profile")?;
            if ctx.http && profile.is_none() {
                // Over HTTP, queries see what the served profile publishes.
                profile = sh.opts.profile.clone().or_else(|| Some(lock(&sh.project).config().profile(None).0));
            }
            let format = p.opt_str("format")?;
            let mut f = lock(&sh.project);
            let rows = f
                .query_as(&program, shape.as_ref(), profile.as_deref())
                .map_err(|e| helia_error(&e, Some(&program)))?;
            match format.as_deref() {
                None | Some("json") => Ok(f.rows_json(&rows)),
                Some("text") => Ok(Value::String(helia_datalog::textfmt::format_rows(&rows))),
                Some(o) => Err(RpcError::invalid_params(format!("unknown format `{o}` (json or text)"))),
            }
        }
        "clock.in" | "clock.out" | "clock.status" | "clock.cancel" | "clock.report" => {
            crate::tasks::clock_method(d, sh, name, p)
        }
        "search.run" => {
            let query = p.text("query")?;
            let limit = p.opt_u32("limit")?.unwrap_or(20) as usize;
            let mut profile = p.opt_str("profile")?;
            if ctx.http && profile.is_none() {
                // Over HTTP, search what the served profile publishes.
                profile = sh.opts.profile.clone().or_else(|| Some(lock(&sh.project).config().profile(None).0));
            }
            let hits = lock(&sh.project).search(&query, limit, profile.as_deref());
            to_value(&hits)
        }
        "capture.refresh" => {
            let source = p.opt_str("source")?;
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let changes = f.capture_refresh(source.as_deref()).map_err(|e| helia_error(&e, None))?;
                let out: Vec<RefreshItem> = changes
                    .into_iter()
                    .map(|c| RefreshItem { source: c.source.0, branch: c.branch, old: c.old, new: c.new })
                    .collect();
                let evs = if out.is_empty() { None } else { d.rebuild_locked(&mut f, vec![]) };
                (out, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "external.refresh" => {
            let opts = helia_external::RefreshOpts {
                source: p.opt_str("source")?,
                page: p.opt_str("page")?,
                force: p.opt_bool("force")?,
                missing_only: p.opt_bool("missing")?,
            };
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let items = f.external_refresh(&opts).map_err(|e| helia_error(&e, None))?;
                let evs = if items.iter().any(|i| i.changed()) { d.rebuild_locked(&mut f, vec![]) } else { None };
                (items, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "external.status" => to_value(&lock(&sh.project).external_status()),
        "ref.add" => {
            let inputs: Vec<String> = match p.raw("inputs") {
                Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                Some(Value::String(s)) => vec![s.clone()],
                _ => return Err(RpcError::invalid_params("`inputs` must be an array of strings")),
            };
            let opts = helia_external::refs::AddOpts {
                key: p.opt_str("key")?,
                no_pdf: p.opt_bool("no_pdf")?,
                force: p.opt_bool("force")?,
                rename: false,
            };
            // The fetches run without the project's lock: other requests go on.
            // The lock is taken again to write, and the write checks again for
            // a reference another request added meanwhile.
            let (mut job, cfg) = {
                let mut f = lock(&sh.project);
                (f.ref_add_job(&inputs, &opts), f.config().clone())
            };
            job.fetch(&job.importer(&cfg));
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let out = f.ref_add_finish(job);
                let evs =
                    if out.iter().any(|a| a.status == "created") { d.rebuild_locked(&mut f, vec![]) } else { None };
                (out, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "ref.fetch_pdf" => {
            let id = p.id()?;
            let opts = helia_build::FetchPdfOpts {
                force: p.opt_bool("force")?,
                from: p.opt_str("from")?.map(camino::Utf8PathBuf::from),
                email: p.opt_str("email")?,
            };
            if opts.from.as_ref().is_some_and(|f| f.is_relative()) {
                return Err(RpcError::invalid_params("`from` must be an absolute path"));
            }
            // The fetch runs without the project's lock: other requests go on.
            let (mut job, cfg) = {
                let mut f = lock(&sh.project);
                require_entry(&f, &id)?;
                let job = f.ref_pdf_job(&id, &opts).map_err(|e| helia_error(&e, None))?;
                let cfg = job.config(f.config());
                (job, cfg)
            };
            job.fetch(&helia_external::refs::Importer::new(&cfg, Default::default()));
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let r = f.ref_pdf_finish(job).map_err(|e| helia_error(&e, None))?;
                let evs = if r.status == "fetched" {
                    let path = f.entry_file(&id).into_iter().collect();
                    lock(&sh.overlays).remove(id.as_str());
                    d.rebuild_locked(&mut f, path)
                } else {
                    None
                };
                (r, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "action.list" => to_value(&lock(&sh.project).actions()),
        "action.run" => {
            let name = p.str("name")?;
            let params = match p.map.get("params") {
                None | Some(Value::Null) => Map::new(),
                Some(Value::Object(o)) => o.clone(),
                Some(Value::Array(a)) if a.is_empty() => Map::new(),
                Some(_) => return Err(RpcError::invalid_params("`params` must be an object")),
            };
            let opts = helia_build::actions::RunOptions {
                dry_run: p.opt_bool("dry_run")?,
                force: p.opt_bool("force")?,
                endpoints: None,
            };
            let gate = helia_build::actions::Gate { allow_edit: ctx.allow_mutation, allow_network: true };
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let r = f.run_action(&name, &params, gate, &opts);
                let r = match r {
                    Err(helia_build::actions::Refused(m)) => return Err(RpcError::new(codes::FORBIDDEN, m)),
                    Ok(Err(d)) if d.code == helia_core::codes::E_RUNTIME => return Err(helia_error(&d, None)),
                    Ok(Err(d)) => {
                        return Err(RpcError::invalid_params(d.message.clone())
                            .with_data(json!({ "code": d.code, "notes": d.notes })));
                    }
                    Ok(Ok(r)) => r,
                };
                let paths: Vec<camino::Utf8PathBuf> = r.report.paths.iter().map(camino::Utf8PathBuf::from).collect();
                {
                    let mut ov = lock(&sh.overlays);
                    for x in &r.report.results {
                        if let Some(id) = x.id.as_ref().filter(|_| x.status == "applied") {
                            ov.remove(id.as_str());
                        }
                    }
                }
                let evs = if paths.is_empty() { None } else { d.rebuild_locked(&mut f, paths) };
                (r, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            Ok(helia_build::actions::action_report_json(&res))
        }
        "ref.search" => {
            let query = p.text("query")?;
            let limit = p.opt_u32("limit")?.unwrap_or(10) as usize;
            let sources: Option<Vec<String>> = match p.map.get("sources") {
                None | Some(Value::Null) => None,
                Some(Value::Array(a)) => {
                    let v: Vec<String> = a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
                    if let Some(bad) = v.iter().find(|s| !helia_external::search::SOURCES.contains(&s.as_str())) {
                        return Err(RpcError::invalid_params(format!(
                            "unknown source `{bad}` (sources: {})",
                            helia_external::search::SOURCES.join(", ")
                        )));
                    }
                    Some(v)
                }
                Some(_) => return Err(RpcError::invalid_params("`sources` must be an array of source names")),
            };
            // Do not hold the project lock during network requests.
            let ctxs = lock(&sh.project).ref_search_context();
            to_value(&ctxs.run(&query, limit, sources))
        }
        "ref.import" => {
            let file = p.str("file")?;
            let opts = helia_external::refs::AddOpts {
                rename: p.opt_bool("rename")?,
                force: p.opt_bool("force")?,
                ..Default::default()
            };
            let (res, evs) = {
                let mut f = lock(&sh.project);
                let out = f.ref_import(camino::Utf8Path::new(&file), &opts).map_err(|e| helia_error(&e, None))?;
                let evs =
                    if out.iter().any(|a| a.status == "created") { d.rebuild_locked(&mut f, vec![]) } else { None };
                (out, evs)
            };
            if let Some((e, n)) = evs {
                d.publish_notes(&e, n);
            }
            to_value(&res)
        }
        "watch.subscribe" => {
            let Some(conn) = &ctx.conn else {
                let msg = if ctx.http {
                    "over HTTP, subscribe with GET /api/events (server-sent events)"
                } else {
                    "this transport cannot receive notifications"
                };
                return Err(RpcError::new(codes::FORBIDDEN, msg));
            };
            d.add_conn(conn.clone());
            to_value(&Subscribed { subscribed: true, ready: d.is_ready() })
        }
        "watch.unsubscribe" => {
            if let Some(conn) = &ctx.conn {
                d.remove_conn(conn.conn_id());
            }
            to_value(&Subscribed { subscribed: false, ready: d.is_ready() })
        }
        "build.status" => {
            let st = lock(&sh.project).status();
            let mut v = to_value(&st)?;
            let stats = DaemonStats {
                version: env!("CARGO_PKG_VERSION").into(),
                pid: std::process::id(),
                socket: lock(&sh.socket).as_ref().map(|s| s.to_string()),
                profile: sh.opts.profile.clone(),
                watching: lock(&sh.watcher).is_some(),
                ready: d.is_ready(),
                uptime_ms: sh.started.elapsed().as_millis() as u64,
                requests: sh.requests.load(std::sync::atomic::Ordering::Relaxed),
                builds_watch: sh.builds_watch.load(std::sync::atomic::Ordering::Relaxed),
                builds_rpc: sh.builds_rpc.load(std::sync::atomic::Ordering::Relaxed),
                subscribers: d.subscriber_count(),
                overlays: lock(&sh.overlays).iter().cloned().collect(),
            };
            v["daemon"] = to_value(&stats)?;
            Ok(v)
        }
        "build.run" => {
            let profile = p.opt_str("profile")?.or_else(|| sh.opts.profile.clone());
            let pdf = p.opt_bool("pdf")?;
            let (item, evs) = {
                let mut f = lock(&sh.project);
                let opts = helia_build::BuildOptions { pdf, ..Default::default() };
                let r = f.build_with(profile.as_deref(), &opts);
                sh.builds_rpc.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let item = build_item(&f, &r);
                let evs = d.report_events_locked(&f, r, vec![]);
                (item, evs)
            };
            d.publish_notes(&evs.0, evs.1);
            to_value(&item)
        }
        "check.run" => {
            let strict = p.opt_bool("strict")?;
            let mut f = lock(&sh.project);
            let r = f.check(strict);
            let diagnostics = items(r.diagnostics.iter().map(|x| diag_json(&f, x)).collect());
            to_value(&CheckItem {
                entries: r.entries,
                errors: r.errors,
                warnings: r.warnings,
                failed: r.failed,
                diagnostics,
            })
        }
        "chunk.eval" => {
            let id = EntryId::new(&p.str("id")?);
            let anchor = p.opt_str("anchor")?;
            let line = match p.raw("line") {
                None | Some(Value::Null) => None,
                Some(v) => Some(
                    v.as_u64()
                        .filter(|n| *n >= 1)
                        .ok_or_else(|| RpcError::invalid_params("`line` must be a positive integer"))?
                        as u32,
                ),
            };
            let profile = p.opt_str("profile")?;
            let r = lock(&sh.project).chunk_eval(&id, anchor.as_deref(), line, profile.as_deref());
            to_value(&r)
        }
        "tangle.run" => {
            let out = p.opt_str("out")?.map(camino::Utf8PathBuf::from);
            let files: Vec<String> = match p.raw("files") {
                None => vec![],
                Some(Value::String(s)) => vec![s.clone()],
                Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
                Some(_) => return Err(RpcError::invalid_params("`files` must be an array of strings")),
            };
            let line_directives = match p.raw("line_directives") {
                None => None,
                Some(Value::Bool(b)) => Some(*b),
                Some(_) => return Err(RpcError::invalid_params("`line_directives` must be a boolean")),
            };
            let dry_run = p.opt_bool("dry_run")?;
            let mut f = lock(&sh.project);
            let r = f.tangle(&helia_build::TangleRequest { out, files, line_directives, dry_run });
            let mut v = to_value(&r)?;
            v["diagnostics"] = Value::Array(r.diagnostics.iter().map(|x| diag_json(&f, x)).collect());
            Ok(v)
        }
        "gc" => {
            let r = lock(&sh.project).gc().map_err(|e| helia_error(&e, None))?;
            to_value(&GcItem {
                kept: r.kept,
                removed: r.removed,
                removed_keys: r.removed_keys,
                freed_bytes: r.freed_bytes,
            })
        }
        "render.fragments" => {
            let req = crate::fragments::FragmentsRequest::from_params(p.object())?;
            if req.sync && !ctx.allow_mutation {
                return Err(RpcError::new(
                    codes::FORBIDDEN,
                    "`render.fragments` with `sync` sets an overlay and is refused over HTTP without `--allow-edit`",
                ));
            }
            if let Some(id) = &req.id
                && req.text.is_none()
                && req.edits.is_none()
            {
                require_entry(&lock(&sh.project), id)?;
            }
            let overlays = &sh.overlays;
            let sync = |f: &mut Project, id: &EntryId, text: &str| {
                f.set_source(id, text);
                lock(overlays).insert(id.to_string());
            };
            let notify: Option<crate::fragments::Notify> = ctx.conn.clone().map(|c| {
                Arc::new(move |m: &str, params: Value| c.send(&Notification { method: m.to_string(), params }))
                    as crate::fragments::Notify
            });
            sh.fragments.render_fragments(&sh.project, req, crate::fragments::Hooks { sync: Some(&sync), notify })
        }
        "render.math" => {
            let src = p.text("src")?;
            let block = p.opt_bool("block")?;
            let opts = crate::fragments::RenderOpts::from_params(p.object())?;
            let runner = sh.fragments.runner(&sh.project);
            Ok(sh.fragments.render_math(&runner, &src, block, &opts))
        }
        "render.close" => {
            let buffer = p.text("buffer")?;
            Ok(json!({ "closed": sh.fragments.close(&buffer) }))
        }
        n if crate::crypt::METHODS.contains(&n) => crate::crypt::call(d, n, p),
        n if helia_build::structure::METHODS.contains(&n) => crate::structure::call(d, n, p),
        other => Err(RpcError::new(codes::METHOD_NOT_FOUND, format!("unknown method `{other}`"))),
    }
}

fn build_item(f: &Project, r: &helia_build::BuildReport) -> BuildItem {
    let timings = serde_json::to_value(&r.timings).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    BuildItem {
        profile: r.profile.clone(),
        output: r.output.to_string(),
        entries: r.entries,
        pages: r.pages,
        written: r.written,
        unchanged: r.unchanged,
        removed: r.removed,
        externs_run: r.externs_run,
        rebuilt: r.rebuilt.iter().map(|e| e.to_string()).collect(),
        errors: r.errors,
        warnings: r.warnings,
        diagnostics: items(r.diagnostics.iter().map(|x| diag_json(f, x)).collect()),
        timings,
    }
}

/// `entry.export(id, format, opts?)`: Markdown or LaTeX of one entry
/// (crate `helia-export`). Nothing is written; the result carries the text,
/// the generated `.bib` and the names of the supporting files.
fn entry_export(sh: &crate::server::Shared, p: &Params) -> Result<Value, RpcError> {
    use helia_export::project::{ExportOverrides, parse_bib, parse_citations, parse_code, parse_flavor, parse_math};
    let id = p.id()?;
    let fmt = p.str("format")?;
    let format =
        helia_export::Format::parse(&fmt).ok_or_else(|| RpcError::invalid_params(format!("unknown format {fmt:?}")))?;
    let o = p.object().get("opts").and_then(Value::as_object).cloned().unwrap_or_default();
    let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
    let b = |k: &str| o.get(k).and_then(Value::as_bool);
    fn pick<T>(v: Option<String>, f: fn(&str) -> Option<T>, k: &str) -> Result<Option<T>, RpcError> {
        match v {
            None => Ok(None),
            Some(x) => f(&x).map(Some).ok_or_else(|| RpcError::invalid_params(format!("bad `{k}`: {x:?}"))),
        }
    }
    let overrides = ExportOverrides {
        max_depth: o.get("depth").and_then(Value::as_u64).map(|n| n as u32),
        math: pick(s("math"), parse_math, "math")?,
        flavor: pick(s("flavor"), parse_flavor, "flavor")?,
        citations: pick(s("citations"), parse_citations, "citations")?,
        front_matter: b("front_matter"),
        fragment: b("fragment"),
        code: pick(s("code"), parse_code, "code")?,
        bib: pick(s("bib"), parse_bib, "bib")?,
        heading_shift: o.get("shift_headings").and_then(Value::as_u64).map(|n| n.min(6) as u8),
    };
    let mut f = lock(&sh.project);
    require_entry(&f, &id)?;
    let req = helia_export::ExportRequest {
        ids: vec![id.clone()],
        format,
        profile: s("profile"),
        overrides,
        ..Default::default()
    };
    let r = match helia_export::export(&mut f, &req) {
        Ok(r) => r,
        Err(ds) => {
            let first = ds.first().cloned().unwrap_or_else(|| Diagnostic::error("E-EXPORT", "export failed"));
            return Err(helia_error(&first, f.source(&id).as_deref()));
        }
    };
    let src = f.source(&id);
    let diagnostics: Vec<Value> = r
        .diagnostics
        .iter()
        .map(|(e, d)| {
            json!({
                "entry": e.as_str(), "path": null, "code": d.code, "severity": d.severity,
                "message": d.message, "notes": d.notes, "rendered": d.render_human(src.as_deref()),
            })
        })
        .collect();
    let doc = r.docs.first();
    Ok(json!({
        "format": format.ext(),
        "path": doc.map(|d| d.path.clone()),
        "text": doc.map(|d| d.text.clone()).unwrap_or_default(),
        "files": r.files.keys().collect::<Vec<_>>(),
        "bib": r.bib.as_ref().map(|(_, t)| t.clone()),
        "diagnostics": diagnostics,
    }))
}
