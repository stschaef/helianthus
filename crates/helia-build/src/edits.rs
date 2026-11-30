//! Applying widget edits (`helia apply FILE.json`, daemon `edits.apply`).
//!
//! Widgets on a static site cannot write to the project; they propose edits
//! (`api.propose`), which queue in the browser's edit outbox and are
//! downloaded as `helia-edits.json`. This module validates such a file and
//! applies it through the syntax-tree-preserving [`Project::set`] and
//! [`Project::new_entry`]. An edit is one of
//!
//! ```json
//! {"op": "set", "id": "abc-0012", "field": "status", "value": "done", "expected": "pending"}
//! {"op": "create", "kind": "todo", "title": "Buy milk", "fields": {"due": "2026-10-01"}}
//! ```
//!
//! `expected` (optional) is the value the page was built with: when the
//! field has changed in the project since, the edit is a *conflict*. The
//! batch is all-or-nothing: any invalid edit, or any conflict without
//! `force`, and nothing is written. A `create` whose kind already has an
//! entry with the same title is a conflict too (so applying a file twice
//! does not duplicate entries). Extra keys (`page`, `widget`, ...) are
//! ignored.

use std::collections::BTreeMap;

use helia_core::{Date, DateTime, Diagnostic, EntryId, FieldType, Symbol, codes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::edit::{markup_escape, str_lit};
use crate::project::Project;
use crate::types::FieldValue;

/// Options for [`Project::apply_edits`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ApplyOptions {
    /// Apply edits whose `expected` value no longer matches (and creates
    /// whose title already exists).
    pub force: bool,
    /// Validate and check for conflicts, write nothing.
    pub dry_run: bool,
}

/// The outcome of one edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EditResult {
    /// Position in the batch (0-based).
    pub index: usize,
    /// `set` or `create` (or what the edit said).
    pub op: String,
    /// `applied`, `unchanged` (the field already has the value), `ok`
    /// (valid; dry run or not applied because another edit failed),
    /// `conflict`, or `error`.
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// File written (absolute).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// For conflicts: the value the page was built with, and the value in
    /// the project now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual: Option<Value>,
}

/// The outcome of a batch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApplyReport {
    /// Every edit was applied (or unchanged); false when nothing was
    /// written because of errors or conflicts.
    pub ok: bool,
    pub dry_run: bool,
    pub force: bool,
    pub applied: usize,
    pub unchanged: usize,
    pub conflicts: usize,
    pub errors: usize,
    pub results: Vec<EditResult>,
    /// Files written, in order (absolute paths).
    pub paths: Vec<String>,
}

impl ApplyReport {
    /// A human summary, one line per problem plus a total.
    pub fn render(&self) -> String {
        let mut s = String::new();
        for r in &self.results {
            let what = match (&r.id, &r.field) {
                (Some(i), Some(f)) => format!("{} {i} {f}", r.op),
                (Some(i), None) => format!("{} {i}", r.op),
                _ => r.op.clone(),
            };
            match r.status.as_str() {
                "applied" | "unchanged" | "ok" => {
                    s.push_str(&format!("edit {}: {} ({})\n", r.index + 1, what, r.status));
                }
                _ => s.push_str(&format!(
                    "edit {}: {}: {}: {}\n",
                    r.index + 1,
                    r.status,
                    what,
                    r.message.as_deref().unwrap_or("")
                )),
            }
        }
        let verb = if self.dry_run { "would apply" } else { "applied" };
        s.push_str(&format!(
            "{verb} {} edit{}, {} unchanged, {} conflict{}, {} error{}{}",
            self.applied,
            if self.applied == 1 { "" } else { "s" },
            self.unchanged,
            self.conflicts,
            if self.conflicts == 1 { "" } else { "s" },
            self.errors,
            if self.errors == 1 { "" } else { "s" },
            if !self.ok && !self.dry_run { " (nothing written)" } else { "" }
        ));
        if self.conflicts > 0 && !self.force {
            s.push_str("; use --force to apply over conflicts");
        }
        s
    }
}

/// The edits of an `helia-edits.json` document: `{"edits": [..]}` (as the
/// outbox downloads it), a bare array, or a single edit object.
pub fn parse_edits_document(v: &Value) -> Result<Vec<Value>, Diagnostic> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::Object(o) if o.contains_key("edits") => match &o["edits"] {
            Value::Array(a) => Ok(a.clone()),
            _ => Err(Diagnostic::error(codes::E_SCHEMA, "`edits` must be an array")),
        },
        Value::Object(o) if o.contains_key("op") => Ok(vec![v.clone()]),
        _ => Err(Diagnostic::error(codes::E_SCHEMA, "expected an array of edits or an object with an `edits` array")),
    }
}

enum Parsed {
    Set { id: EntryId, field: String, value: Value, expected: Option<Value> },
    Create { kind: String, title: Option<String>, fields: Vec<(String, Value)>, skeleton: Option<String> },
}

fn valid_field(f: &str) -> bool {
    !f.is_empty() && f.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

fn parse_edit(v: &Value) -> Result<Parsed, String> {
    let o = v.as_object().ok_or("an edit must be an object")?;
    let s = |k: &str| o.get(k).and_then(Value::as_str);
    match s("op") {
        Some("set") => {
            let id = s("id").filter(|x| !x.is_empty()).ok_or("`set` needs a string `id`")?;
            let field = s("field").ok_or("`set` needs a string `field`")?;
            if !valid_field(field) {
                return Err(format!("invalid field name {field:?}"));
            }
            let value = o.get("value").ok_or("`set` needs a `value`")?.clone();
            if value.is_object() {
                return Err("`value` must be a string, number, boolean, array or null".into());
            }
            Ok(Parsed::Set { id: EntryId::new(id), field: field.into(), value, expected: o.get("expected").cloned() })
        }
        Some("create") => {
            let kind = s("kind").filter(|x| !x.is_empty()).ok_or("`create` needs a string `kind`")?;
            let mut fields = Vec::new();
            match o.get("fields") {
                None | Some(Value::Null) => {}
                Some(Value::Object(m)) => {
                    for (k, v) in m {
                        if !valid_field(k) {
                            return Err(format!("invalid field name {k:?}"));
                        }
                        if v.is_object() {
                            return Err(format!("field `{k}`: value must not be an object"));
                        }
                        fields.push((k.clone(), v.clone()));
                    }
                }
                Some(_) => return Err("`fields` must be an object".into()),
            }
            let mut title = match o.get("title") {
                None | Some(Value::Null) => None,
                Some(Value::String(t)) => Some(t.clone()),
                Some(_) => return Err("`title` must be a string".into()),
            };
            if let Some(i) = fields.iter().position(|(k, _)| k == "title") {
                let (_, t) = fields.remove(i);
                if title.is_none() {
                    title = t.as_str().map(str::to_string);
                }
            }
            Ok(Parsed::Create { kind: kind.into(), title, fields, skeleton: s("skeleton").map(str::to_string) })
        }
        Some(other) => Err(format!("unknown op {other:?} (expected \"set\" or \"create\")")),
        None => Err("missing `op` (\"set\" or \"create\")".into()),
    }
}

/// A typst expression for a JSON value, checked against the field's type.
pub fn json_to_expr(v: &Value, ty: Option<&FieldType>) -> Result<String, String> {
    if v.is_null() {
        return Ok("none".into());
    }
    let scalar = |v: &Value| -> Option<String> {
        match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    };
    match ty {
        Some(FieldType::Enum(vals)) => {
            let s = v.as_str().ok_or_else(|| format!("expected one of {}", vals.join(", ")))?;
            if !vals.is_empty() && !vals.iter().any(|x| x == s) {
                return Err(format!("{s:?} is not one of {}", vals.join(", ")));
            }
            Ok(str_lit(s))
        }
        Some(FieldType::Date) => {
            let s = v.as_str().ok_or("expected a date string YYYY-MM-DD")?;
            s.parse::<Date>().map_err(|_| format!("{s:?} is not a date (YYYY-MM-DD)"))?;
            Ok(str_lit(s))
        }
        Some(FieldType::Datetime) => {
            let s = v.as_str().ok_or("expected a date-time string")?;
            if s.parse::<DateTime>().is_err() && s.parse::<Date>().is_err() {
                return Err(format!("{s:?} is not a date-time (YYYY-MM-DDTHH:MM:SS)"));
            }
            Ok(str_lit(s))
        }
        Some(FieldType::String | FieldType::EntryRef) => {
            scalar(v).map(|s| str_lit(&s)).ok_or_else(|| "expected a string".to_string())
        }
        Some(FieldType::Content) => {
            scalar(v).map(|s| format!("[{}]", markup_escape(&s))).ok_or_else(|| "expected text".to_string())
        }
        Some(FieldType::Number) => match v {
            Value::Number(n) => Ok(n.to_string()),
            Value::String(s) if s.trim().parse::<f64>().is_ok() => Ok(s.trim().to_string()),
            _ => Err("expected a number".into()),
        },
        Some(FieldType::Boolean) => match v {
            Value::Bool(b) => Ok(b.to_string()),
            Value::String(s) if s == "true" || s == "false" => Ok(s.clone()),
            _ => Err("expected true or false".into()),
        },
        Some(FieldType::AssetRef) => {
            let s = v.as_str().ok_or("expected an asset name")?;
            Ok(format!("helia.asset({})", str_lit(s)))
        }
        Some(FieldType::List(inner)) => {
            let items: Vec<Value> = match v {
                Value::Array(a) => a.clone(),
                Value::String(s) => {
                    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect()
                }
                other => vec![other.clone()],
            };
            let parts = items.iter().map(|x| json_to_expr(x, Some(inner))).collect::<Result<Vec<_>, _>>()?;
            Ok(tuple(&parts))
        }
        Some(FieldType::Any) | None => match v {
            Value::String(s) => Ok(str_lit(s)),
            Value::Number(n) => Ok(n.to_string()),
            Value::Bool(b) => Ok(b.to_string()),
            Value::Array(a) => {
                let parts = a.iter().map(|x| json_to_expr(x, None)).collect::<Result<Vec<_>, _>>()?;
                Ok(tuple(&parts))
            }
            _ => Err("unsupported value".into()),
        },
    }
}

fn tuple(parts: &[String]) -> String {
    match parts.len() {
        0 => "()".into(),
        1 => format!("({},)", parts[0]),
        _ => format!("({})", parts.join(", ")),
    }
}

/// Values compared as the page saw them: numbers numerically, `null` and
/// a missing field alike, one-element lists equal to their element.
pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Number(x), Value::String(s)) | (Value::String(s), Value::Number(x)) => {
            s.trim().parse::<f64>().ok() == x.as_f64()
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_value(p, q)),
        (Value::Array(x), other) | (other, Value::Array(x)) if x.len() == 1 && !other.is_null() => {
            same_value(&x[0], other)
        }
        _ => a == b,
    }
}

impl Project {
    fn kind_field_types(&self, kind: &str) -> Option<BTreeMap<Symbol, FieldType>> {
        let decl = self.graph.kind_declarers.get(kind)?;
        let (spec, _) = self.slots.get(decl)?.p1()?.kinds.get(kind)?.clone();
        Some(spec.fields.iter().map(|f| (f.name.clone(), f.ty.clone())).collect())
    }

    /// Project entries of `kind` titled `title` (plain text).
    fn entries_titled(&self, kind: &str, title: &str) -> Vec<EntryId> {
        let want = title.trim();
        let mut v: Vec<EntryId> = self
            .slots
            .values()
            .filter(|s| !s.is_base() && !s.is_bib())
            .filter_map(|s| {
                let p = s.p1()?;
                let k = p.info.kind.as_ref().map(|k| k.as_str()).unwrap_or("note");
                let t = p.info.title.as_ref()?.plain_text();
                (k == kind && t.trim() == want).then(|| s.id.clone())
            })
            .collect();
        v.sort();
        v
    }

    /// Validate and apply a batch of edits (see the module docs). Never
    /// panics on bad input: every problem is a result with status `error`.
    pub fn apply_edits(&mut self, edits: &[Value], opts: ApplyOptions) -> ApplyReport {
        if edits.iter().any(crate::actions::is_extended) {
            return self.apply_extended(edits, opts);
        }
        self.analyze();
        let mut results: Vec<EditResult> = Vec::new();
        // (index, what to do): `Set(id, field, expr)` or `Create(..)`.
        enum Plan {
            Set(EntryId, String, String),
            Create(String, Option<String>, Vec<(String, String)>, Option<String>),
            Nothing,
        }
        let mut plans: Vec<Plan> = Vec::new();
        for (index, raw) in edits.iter().enumerate() {
            let op = raw.get("op").and_then(Value::as_str).unwrap_or("?").to_string();
            let mut r = EditResult {
                index,
                op,
                status: "ok".into(),
                id: None,
                field: None,
                path: None,
                message: None,
                expected: None,
                actual: None,
            };
            let plan = match parse_edit(raw) {
                Err(m) => {
                    r.status = "error".into();
                    r.message = Some(m);
                    Plan::Nothing
                }
                Ok(Parsed::Set { id, field, value, expected }) => {
                    r.id = Some(id.to_string());
                    r.field = Some(field.clone());
                    if !self.is_project_entry(&id) {
                        r.status = "error".into();
                        r.message = Some(match self.slots.get(&id) {
                            Some(s) if s.is_bib() => format!("`{id}` comes from a bibliography file; edit that file"),
                            Some(s) if s.is_base() => format!("`{id}` is a base library entry"),
                            _ => format!("no project entry `{id}`"),
                        });
                        Plan::Nothing
                    } else {
                        let types = self.entry_kind_fields(&id);
                        match json_to_expr(&value, types.get(field.as_str())) {
                            Err(m) => {
                                r.status = "error".into();
                                r.message = Some(format!("field `{field}`: {m}"));
                                Plan::Nothing
                            }
                            Ok(expr) => {
                                let current = self.get(&id, Some(&field)).unwrap_or(Value::Null);
                                if let Some(exp) = expected.as_ref().filter(|e| !same_value(e, &current)) {
                                    r.expected = Some(exp.clone());
                                    r.actual = Some(current.clone());
                                    if opts.force {
                                        r.message = Some(format!(
                                            "forced: `{field}` was {current} (the page was built with {exp})"
                                        ));
                                        Plan::Set(id, field, expr)
                                    } else {
                                        r.status = "conflict".into();
                                        r.message = Some(format!(
                                            "`{field}` changed since the page was built: it is {current} in the project, the page had {exp}"
                                        ));
                                        Plan::Nothing
                                    }
                                } else if same_value(&current, &value) {
                                    r.status = "unchanged".into();
                                    Plan::Nothing
                                } else {
                                    Plan::Set(id, field, expr)
                                }
                            }
                        }
                    }
                }
                Ok(Parsed::Create { kind, title, fields, skeleton }) => match self.kind_field_types(&kind) {
                    None => {
                        r.status = "error".into();
                        let mut names: Vec<String> = self.graph.kind_declarers.keys().map(|k| k.to_string()).collect();
                        names.sort();
                        r.message = Some(format!("unknown kind `{kind}` (known kinds: {})", names.join(", ")));
                        Plan::Nothing
                    }
                    Some(types) => {
                        let mut exprs = Vec::new();
                        let mut err = None;
                        for (k, v) in &fields {
                            match json_to_expr(v, types.get(k.as_str())) {
                                Ok(e) => exprs.push((k.clone(), e)),
                                Err(m) => {
                                    err = Some(format!("field `{k}`: {m}"));
                                    break;
                                }
                            }
                        }
                        if let Some(m) = err {
                            r.status = "error".into();
                            r.message = Some(m);
                            Plan::Nothing
                        } else {
                            let dups = title.as_deref().map(|t| self.entries_titled(&kind, t)).unwrap_or_default();
                            if !dups.is_empty() && !opts.force {
                                r.status = "conflict".into();
                                r.id = Some(dups[0].to_string());
                                r.message = Some(format!(
                                    "a `{kind}` titled {:?} already exists ({}); was this file applied before?",
                                    title.as_deref().unwrap_or(""),
                                    dups.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
                                ));
                                Plan::Nothing
                            } else {
                                Plan::Create(kind, title, exprs, skeleton)
                            }
                        }
                    }
                },
            };
            results.push(r);
            plans.push(plan);
        }

        let errors = results.iter().filter(|r| r.status == "error").count();
        let conflicts = results.iter().filter(|r| r.status == "conflict").count();
        let unchanged = results.iter().filter(|r| r.status == "unchanged").count();
        let blocked = errors > 0 || conflicts > 0;
        let mut report = ApplyReport {
            ok: !blocked,
            dry_run: opts.dry_run,
            force: opts.force,
            applied: 0,
            unchanged,
            conflicts,
            errors,
            results,
            paths: vec![],
        };
        if blocked || opts.dry_run {
            if opts.dry_run {
                report.applied = plans.iter().filter(|p| !matches!(p, Plan::Nothing)).count();
            }
            return report;
        }
        for (i, plan) in plans.into_iter().enumerate() {
            let r = &mut report.results[i];
            let outcome: Result<(Option<String>, camino::Utf8PathBuf), Diagnostic> = match plan {
                Plan::Nothing => continue,
                Plan::Set(id, field, expr) => self.set(&id, &field, FieldValue::Expr(expr)).map(|p| (None, p)),
                Plan::Create(kind, title, exprs, skeleton) => {
                    match self.new_entry(&kind, skeleton.as_deref(), &[], title.as_deref()) {
                        Err(d) => Err(d),
                        Ok(n) => {
                            let mut res = Ok((Some(n.id.to_string()), n.path.clone()));
                            for (k, e) in exprs {
                                if let Err(d) = self.set(&n.id, &k, FieldValue::Expr(e)) {
                                    res = Err(d);
                                    break;
                                }
                            }
                            res
                        }
                    }
                }
            };
            match outcome {
                Ok((created, path)) => {
                    r.status = "applied".into();
                    if created.is_some() {
                        r.id = created;
                    }
                    r.path = Some(path.to_string());
                    if !report.paths.contains(&path.to_string()) {
                        report.paths.push(path.to_string());
                    }
                    report.applied += 1;
                }
                Err(d) => {
                    r.status = "error".into();
                    r.message = Some(d.message.clone());
                    report.errors += 1;
                    report.ok = false;
                }
            }
        }
        report
    }

    /// [`Project::apply_edits`] on an `helia-edits.json` document.
    pub fn apply_edits_json(&mut self, doc: &Value, opts: ApplyOptions) -> Result<ApplyReport, Diagnostic> {
        let edits = parse_edits_document(doc)?;
        Ok(self.apply_edits(&edits, opts))
    }
}

/// The report as JSON (the `edits.apply` result).
pub fn report_json(r: &ApplyReport) -> Value {
    serde_json::to_value(r).unwrap_or_else(|_| json!({ "ok": false }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exprs_follow_field_types() {
        let e = |v: Value, t: Option<FieldType>| json_to_expr(&v, t.as_ref());
        let status = FieldType::Enum(vec!["pending".into(), "done".into()]);
        assert_eq!(e(json!("done"), Some(status.clone())).unwrap(), "\"done\"");
        assert!(e(json!("later"), Some(status)).unwrap_err().contains("not one of"));
        assert_eq!(e(json!(4), Some(FieldType::Number)).unwrap(), "4");
        assert!(e(json!("four"), Some(FieldType::Number)).is_err());
        assert_eq!(e(json!("2026-10-01"), Some(FieldType::Date)).unwrap(), "\"2026-10-01\"");
        assert!(e(json!("tomorrow"), Some(FieldType::Date)).is_err());
        assert_eq!(e(json!("A *b*"), Some(FieldType::Content)).unwrap(), "[A \\*b\\*]");
        let tags = FieldType::List(Box::new(FieldType::String));
        assert_eq!(e(json!(["a", "b c"]), Some(tags.clone())).unwrap(), "(\"a\", \"b c\")");
        assert_eq!(e(json!(["a"]), Some(tags.clone())).unwrap(), "(\"a\",)");
        assert_eq!(e(json!([]), Some(tags.clone())).unwrap(), "()");
        assert_eq!(e(json!("x, y"), Some(tags)).unwrap(), "(\"x\", \"y\")");
        assert_eq!(e(json!(null), Some(FieldType::String)).unwrap(), "none");
        assert_eq!(e(json!(true), None).unwrap(), "true");
        assert_eq!(e(json!("say \"hi\""), None).unwrap(), "\"say \\\"hi\\\"\"");
    }

    #[test]
    fn values_compare_as_seen_by_pages() {
        assert!(same_value(&json!(1956), &json!(1956.0)));
        assert!(same_value(&json!(["helia"]), &json!("helia")));
        assert!(!same_value(&json!("pending"), &json!("done")));
        assert!(same_value(&json!(null), &json!(null)));
        assert!(!same_value(&json!(null), &json!("x")));
    }

    #[test]
    fn documents() {
        assert_eq!(parse_edits_document(&json!({"helia-edits": 1, "edits": [{"op": "set"}]})).unwrap().len(), 1);
        assert_eq!(parse_edits_document(&json!([{}, {}])).unwrap().len(), 2);
        assert_eq!(parse_edits_document(&json!({"op": "create", "kind": "todo"})).unwrap().len(), 1);
        assert!(parse_edits_document(&json!("x")).is_err());
        assert!(parse_edit(&json!({"op": "delete"})).is_err());
        assert!(parse_edit(&json!({"op": "set", "id": "a", "field": "b c", "value": 1})).is_err());
        assert!(parse_edit(&json!({"op": "set", "id": "a", "field": "b", "value": {"x": 1}})).is_err());
    }
}
