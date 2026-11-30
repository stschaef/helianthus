//! Actions: named, typed callbacks declared in entries (`helia.action`),
//! evaluated where they run (the CLI, the daemon, `helia apply`) to concrete
//! project edits, previewed (dry run) and applied through the edit machinery
//! of [`crate::edits`]. See docs/manual/actions.md.
//!
//! Edit ops (a closed set; `run` returns one edit, a list, nested lists or
//! `none`):
//!
//! | op | fields | permission |
//! |---|---|---|
//! | `set` | `id`, `field`, `value`, `expected?` | edit |
//! | `create` | `kind`, `title?`, `fields?`, `skeleton?`, `vars?`, `body?`, `bind?` | create |
//! | `append` | `id`, `text` | edit |
//! | `ref.add` | `id` (arXiv ID, DOI, URL), `key?`, `no_pdf?`, `bind?` | network |
//! | `seq` | `edits` | (its edits') |
//! | `action` | `name`, `params?` (another action) | (its edits') |
//!
//! `id: "$name"` refers to the entry created (or found, for `ref.add`) by
//! an earlier edit with `bind: "name"`. Permissions are ordered create <
//! edit < network: an action may only produce edits its declared
//! permission covers.
//!
//! Batches are validated first, all-or-nothing (errors, conflicts); then
//! executed in order. A failure during execution (a network error in
//! `ref.add`) stops the batch; earlier edits stay applied and the report
//! says so.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use camino::Utf8PathBuf;
use helia_core::{Args, Date, Diagnostic, EntryId, Pass, Record, Target, Value as HeliaValue, codes};
use helia_external::refs::{AddOpts, Endpoints, Importer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::ctx::{Ctx, ElabHost};
use crate::edits::{ApplyOptions, ApplyReport, EditResult, json_to_expr, report_json};
use crate::project::Project;
use crate::types::FieldValue;

/// `[actions]` and `[references] contact-email` of `helia.toml` (read
/// directly: helia-core's `Config` ignores unknown keys).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ActionsConfig {
    /// `[actions] allow-network`: actions may run network ops (`ref.add`).
    pub allow_network: bool,
    /// `[references] contact-email`: sent to the OpenAlex and Crossref
    /// polite pools by the paper search, only when set.
    pub contact_email: Option<String>,
}

impl ActionsConfig {
    pub fn parse(text: &str) -> ActionsConfig {
        let mut c = ActionsConfig::default();
        let Ok(t) = text.parse::<toml::Table>() else { return c };
        if let Some(a) = t.get("actions").and_then(|v| v.as_table()) {
            c.allow_network = a.get("allow-network").and_then(|v| v.as_bool()).unwrap_or(false);
        }
        if let Some(r) = t.get("references").and_then(|v| v.as_table()) {
            c.contact_email = r
                .get("contact-email")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
        }
        c
    }
}

/// One declared parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ParamInfo {
    pub name: String,
    /// `string`, `int`, `number`, `bool`, `date`, `list`, `entry`.
    #[serde(rename = "type")]
    pub ty: String,
    pub optional: bool,
    pub default: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A discovered action (`action.list`, `helia action list`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionInfo {
    pub name: String,
    /// The entry declaring it.
    pub entry: String,
    pub description: Option<String>,
    /// `create`, `edit` or `network`.
    pub permission: String,
    pub params: Vec<ParamInfo>,
}

/// What the caller may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate {
    /// Write to the project (edit and create permissions).
    pub allow_edit: bool,
    /// Run network ops (`ref.add`); also needs `[actions] allow-network`.
    pub allow_network: bool,
}

impl Gate {
    /// Everything the project's configuration allows (CLI, local socket).
    pub fn local(f: &Project) -> Gate {
        Gate { allow_edit: true, allow_network: f.actions_config().allow_network }
    }
}

/// Options of [`Project::run_action`] / [`Project::apply_extended`].
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    pub dry_run: bool,
    pub force: bool,
    /// Endpoints for `ref.add` (tests: a mock server); default: the real
    /// services (overridable with `HELIA_ARXIV_API` etc.).
    pub endpoints: Option<Endpoints>,
}

/// A refusal of the gate (the daemon maps it to `-32001`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused(pub String);

/// The result of running an action.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionReport {
    pub action: String,
    pub entry: String,
    pub permission: String,
    /// The concrete edits the action produced (with `$name` references).
    pub edits: Vec<Value>,
    #[serde(flatten)]
    pub report: ApplyReport,
}

impl ActionReport {
    pub fn render(&self) -> String {
        let mut s = String::new();
        for (i, e) in self.edits.iter().enumerate() {
            s.push_str(&format!("{:>3}. {}\n", i + 1, describe(e)));
        }
        s.push_str(&self.report.render());
        s
    }
}

/// A one-line description of an edit.
pub fn describe(e: &Value) -> String {
    let g = |k: &str| e.get(k).map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()));
    let op = g("op").unwrap_or_default();
    let tail = |k: &str| g(k).map(|a| format!(" bind ${a}")).unwrap_or_default();
    match op.as_str() {
        "set" => format!(
            "set {} {} = {}",
            g("id").unwrap_or_default(),
            g("field").unwrap_or_default(),
            e.get("value").cloned().unwrap_or(Value::Null)
        ),
        "create" => format!(
            "create {}{}{}",
            g("kind").unwrap_or_default(),
            g("title").map(|t| format!(" {t:?}")).unwrap_or_default(),
            tail("bind")
        ),
        "append" => {
            let t = g("text").unwrap_or_default();
            let short: String = t.chars().take(60).collect();
            format!(
                "append to {}: {:?}{}",
                g("id").unwrap_or_default(),
                short,
                if t.chars().count() > 60 { "…" } else { "" }
            )
        }
        "ref.add" => format!("ref.add {}{}", g("id").unwrap_or_default(), tail("bind")),
        "action" => {
            format!("action {} {}", g("name").unwrap_or_default(), e.get("params").cloned().unwrap_or(json!({})))
        }
        _ => e.to_string(),
    }
}

const RANKS: &[&str] = &["create", "edit", "network"];

fn rank(p: &str) -> usize {
    RANKS.iter().position(|x| *x == p).unwrap_or(1)
}

/// The permission an op needs.
pub fn op_permission(op: &str) -> &'static str {
    match op {
        "create" => "create",
        "ref.add" => "network",
        _ => "edit",
    }
}

/// Ops [`Project::apply_edits`] cannot handle itself.
pub fn is_extended(e: &Value) -> bool {
    matches!(e.get("op").and_then(Value::as_str), Some("append" | "ref.add" | "seq" | "action"))
        || e.get("bind").is_some()
        || e.get("as").is_some()
        || e.get("vars").is_some()
        || e.get("body").is_some()
        || e.get("id").and_then(Value::as_str).is_some_and(|i| i.starts_with('$'))
}

fn record_str(r: &Record, k: &str) -> Option<String> {
    match r.get(k) {
        Some(HeliaValue::Str(x)) => Some(x.to_string()),
        _ => None,
    }
}

fn info_of(entry: &EntryId, r: &Record) -> ActionInfo {
    let mut params = Vec::new();
    if let Some(HeliaValue::Dict(d)) = r.get("params") {
        for (k, v) in d.iter() {
            let HeliaValue::Dict(spec) = v else { continue };
            let get = |x: &str| spec.get(x).cloned().unwrap_or(HeliaValue::None);
            params.push(ParamInfo {
                name: k.to_string(),
                ty: get("type").as_str().unwrap_or("string").to_string(),
                optional: get("optional").is_true(),
                default: get("default").to_json(),
                description: get("description").as_str().map(str::to_string),
            });
        }
    }
    ActionInfo {
        name: record_str(r, "name").unwrap_or_default(),
        entry: entry.to_string(),
        description: record_str(r, "description"),
        permission: record_str(r, "permission").unwrap_or_else(|| "edit".into()),
        params,
    }
}

/// Coerce a JSON parameter value to the declared type (strings from the
/// command line are parsed).
fn coerce(f: &Project, p: &ParamInfo, v: &Value) -> Result<HeliaValue, String> {
    let str_of = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    };
    match p.ty.as_str() {
        "string" => str_of(v).map(|s| HeliaValue::str(&s)).ok_or_else(|| "expected a string".into()),
        "entry" => {
            let id = str_of(v).ok_or("expected an entry ID")?;
            if !f.slots.contains_key(&EntryId::new(&id)) {
                return Err(format!("no entry `{id}`"));
            }
            Ok(HeliaValue::str(&id))
        }
        "int" => match v {
            Value::Number(n) if n.as_i64().is_some() => Ok(HeliaValue::Int(n.as_i64().unwrap())),
            Value::String(s) => {
                s.trim().parse::<i64>().map(HeliaValue::Int).map_err(|_| format!("{s:?} is not an integer"))
            }
            _ => Err("expected an integer".into()),
        },
        "number" => match v {
            Value::Number(n) => {
                Ok(n.as_i64().map(HeliaValue::Int).unwrap_or_else(|| HeliaValue::Float(n.as_f64().unwrap_or(0.0))))
            }
            Value::String(s) => {
                let t = s.trim();
                t.parse::<i64>()
                    .map(HeliaValue::Int)
                    .or_else(|_| t.parse::<f64>().map(HeliaValue::Float))
                    .map_err(|_| format!("{s:?} is not a number"))
            }
            _ => Err("expected a number".into()),
        },
        "bool" => match v {
            Value::Bool(b) => Ok(HeliaValue::Bool(*b)),
            Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "y" | "1" | "t" => Ok(HeliaValue::Bool(true)),
                "false" | "no" | "n" | "0" | "nil" => Ok(HeliaValue::Bool(false)),
                _ => Err(format!("{s:?} is not true or false")),
            },
            _ => Err("expected true or false".into()),
        },
        "date" => {
            let t = str_of(v).ok_or("expected a date YYYY-MM-DD")?;
            t.trim().parse::<Date>().map(HeliaValue::Date).map_err(|_| format!("{t:?} is not a date (YYYY-MM-DD)"))
        }
        "list" => {
            let items: Vec<Value> = match v {
                Value::Array(a) => a.clone(),
                Value::String(s) => {
                    s.split(',').map(str::trim).filter(|x| !x.is_empty()).map(|x| Value::String(x.into())).collect()
                }
                other => vec![other.clone()],
            };
            Ok(HeliaValue::array(items.iter().map(HeliaValue::from_json)))
        }
        other => Err(format!("unknown parameter type {other:?}")),
    }
}

/// Flatten an action's result into edit objects.
fn flatten(v: &Value, out: &mut Vec<Value>) -> Result<(), String> {
    match v {
        Value::Null => Ok(()),
        Value::Array(a) => a.iter().try_for_each(|x| flatten(x, out)),
        Value::Object(o) => match o.get("op").and_then(Value::as_str) {
            Some("seq") => flatten(o.get("edits").unwrap_or(&Value::Null), out),
            Some("set" | "create" | "append" | "ref.add" | "action") => {
                // Drop `none` fields (`key: p.key` with no key).
                let mut e = o.clone();
                e.retain(|_, v| !v.is_null());
                // `as` (a typst keyword; JSON only) is an alias of `bind`.
                if let Some(v) = e.remove("as") {
                    e.entry("bind").or_insert(v);
                }
                if let Some(Value::Object(fields)) = o.get("fields") {
                    let mut f = fields.clone();
                    f.retain(|_, v| !v.is_null());
                    e.insert("fields".into(), Value::Object(f));
                }
                // `set` keeps an explicit `value: none` (clearing a field).
                if o.get("op").and_then(Value::as_str) == Some("set") && o.contains_key("value") {
                    e.insert("value".into(), o["value"].clone());
                }
                out.push(Value::Object(e));
                Ok(())
            }
            Some(op) => Err(format!("unknown edit op {op:?} (set, create, append, ref.add, seq, action)")),
            None => Err(format!("an edit needs `op`: {v}")),
        },
        other => Err(format!("an action must return edits (dictionaries with `op`), not {other}")),
    }
}

/// Validation state of one concrete edit.
struct Item {
    edit: Value,
    /// The action it came from (for messages and permission checks).
    from: Option<(String, String)>,
}

impl Project {
    /// `[actions]` / `[references] contact-email` of `helia.toml`.
    pub fn actions_config(&self) -> ActionsConfig {
        ActionsConfig::parse(&std::fs::read_to_string(helia_core::naming::config_path(&self.root)).unwrap_or_default())
    }

    /// Every action declared in the project or the base library (facts
    /// `action(entry, name)`), by name; a project action shadows a base
    /// action of the same name.
    pub fn actions(&mut self) -> Vec<ActionInfo> {
        self.action_records().into_iter().map(|(e, r)| info_of(&e, &r)).collect()
    }

    fn action_records(&mut self) -> Vec<(EntryId, Arc<Record>)> {
        self.analyze();
        let rows = match self.query("?E, ?N -: action ?E ?N") {
            Ok(r) => r,
            Err(_) => return vec![],
        };
        let mut found: Vec<(bool, EntryId, Arc<Record>)> = Vec::new();
        for row in &rows.rows {
            let (Some(e), Some(n)) = (row.first().and_then(|t| t.as_text()), row.get(1).and_then(|t| t.as_text()))
            else {
                continue;
            };
            let id = EntryId::new(e);
            let Some(slot) = self.slots.get(&id) else { continue };
            let Some(p1) = slot.p1() else { continue };
            for v in p1.module.exports.values() {
                if let HeliaValue::Record(r) = v
                    && record_str(r, helia_elab::actions::MARK).as_deref() == Some(n)
                {
                    found.push((slot.is_base(), id.clone(), r.clone()));
                    break;
                }
            }
        }
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for (_, id, r) in found {
            if seen.insert(record_str(&r, "name").unwrap_or_default()) {
                out.push((id, r));
            }
        }
        out.sort_by_key(|(_, r)| record_str(r, "name"));
        out
    }

    /// Look up an action by name.
    pub fn action_info(&mut self, name: &str) -> Option<ActionInfo> {
        self.actions().into_iter().find(|a| a.name == name)
    }

    /// Evaluate an action with parameters to its concrete edits (nested
    /// `action` edits expanded). Errors: unknown action, bad parameters, an
    /// evaluation error, a malformed result.
    pub fn eval_action(
        &mut self,
        name: &str,
        params: &Map<String, Value>,
    ) -> Result<(ActionInfo, Vec<Value>), Diagnostic> {
        self.eval_action_depth(name, params, 0)
    }

    fn eval_action_depth(
        &mut self,
        name: &str,
        params: &Map<String, Value>,
        depth: usize,
    ) -> Result<(ActionInfo, Vec<Value>), Diagnostic> {
        if depth > 8 {
            return Err(Diagnostic::error(codes::E_RUNTIME, format!("action `{name}`: actions nested too deeply")));
        }
        let recs = self.action_records();
        let Some((entry, rec)) = recs.iter().find(|(_, r)| record_str(r, "name").as_deref() == Some(name)).cloned()
        else {
            let names: Vec<String> = recs.iter().filter_map(|(_, r)| record_str(r, "name")).collect();
            return Err(Diagnostic::error(codes::E_UNKNOWN_NAME, format!("unknown action `{name}`"))
                .with_note(format!("actions: {}", if names.is_empty() { "(none)".into() } else { names.join(", ") })));
        };
        let info = info_of(&entry, &rec);
        let bad = |m: String| Diagnostic::error(codes::E_TYPE, format!("action `{name}`: {m}"));
        for k in params.keys() {
            if !info.params.iter().any(|p| &p.name == k) {
                let names: Vec<&str> = info.params.iter().map(|p| p.name.as_str()).collect();
                return Err(bad(format!("unknown parameter `{k}` (parameters: {})", names.join(", "))));
            }
        }
        let mut dict: Vec<(Arc<str>, HeliaValue)> = Vec::new();
        for p in &info.params {
            let v = match params.get(&p.name).filter(|v| !v.is_null()) {
                Some(v) => coerce(self, p, v).map_err(|m| bad(format!("parameter `{}`: {m}", p.name)))?,
                None if !p.default.is_null() => {
                    coerce(self, p, &p.default).map_err(|m| bad(format!("default of `{}`: {m}", p.name)))?
                }
                None if p.optional => HeliaValue::None,
                None => return Err(bad(format!("missing parameter `{}` ({})", p.name, p.ty))),
            };
            dict.push((Arc::from(p.name.as_str()), v));
        }
        let run = rec.get("run").cloned().unwrap_or(HeliaValue::None);
        let result = {
            let ctx = Ctx::new(self, true, None);
            let host = ElabHost::new(&ctx, entry.clone(), true);
            let args = Args { pos: vec![HeliaValue::dict(dict)], named: Default::default() };
            helia_elab::call_func(&host, &run, args, Pass::Render { target: Target::Html })
        }
        .map_err(|d| {
            let msg = format!("action `{name}` failed: {}", d.message);
            Diagnostic { message: msg, span: None, ..d }
        })?;
        let mut raw = Vec::new();
        flatten(&result.to_json(), &mut raw).map_err(bad)?;
        let mut out = Vec::new();
        for e in raw {
            if e.get("op").and_then(Value::as_str) == Some("action") {
                let sub = e.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let sp = e.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                let (sinfo, sub_edits) = self.eval_action_depth(&sub, &sp, depth + 1)?;
                if rank(&sinfo.permission) > rank(&info.permission) {
                    return Err(bad(format!(
                        "calls action `{sub}` (permission {}) but declares permission {}",
                        sinfo.permission, info.permission
                    )));
                }
                out.extend(sub_edits);
            } else {
                out.push(e);
            }
        }
        Ok((info, out))
    }

    /// Evaluate and apply (or preview) an action. `Err(Refused)` when the
    /// gate forbids it; evaluation errors are `Ok` reports with `ok: false`
    /// only when they concern edits; unknown actions and bad parameters
    /// are `Err` diagnostics in the inner result.
    pub fn run_action(
        &mut self,
        name: &str,
        params: &Map<String, Value>,
        gate: Gate,
        opts: &RunOptions,
    ) -> Result<Result<ActionReport, Diagnostic>, Refused> {
        let info = match self.action_info(name) {
            Some(i) => i,
            None => {
                return Ok(Err(self
                    .eval_action(name, params)
                    .err()
                    .unwrap_or_else(|| Diagnostic::error(codes::E_UNKNOWN_NAME, format!("unknown action `{name}`")))));
            }
        };
        check_gate(&info.permission, gate, self.actions_config().allow_network, opts.dry_run, name)?;
        let (info, edits) = match self.eval_action(name, params) {
            Ok(x) => x,
            Err(d) => return Ok(Err(d)),
        };
        let items: Vec<Item> = edits
            .iter()
            .map(|e| Item { edit: e.clone(), from: Some((info.name.clone(), info.permission.clone())) })
            .collect();
        let report = self.execute(items, gate, opts)?;
        Ok(Ok(ActionReport { action: info.name, entry: info.entry, permission: info.permission, edits, report }))
    }

    /// [`Project::apply_edits`] for batches with extended ops (`append`,
    /// `ref.add`, `seq`, `action` invocations from the outbox, `$name`
    /// references, templated `create`). Actions are evaluated now, against
    /// the current project.
    pub fn apply_extended(&mut self, edits: &[Value], opts: ApplyOptions) -> ApplyReport {
        let gate = Gate::local(self);
        let ro = RunOptions { dry_run: opts.dry_run, force: opts.force, endpoints: None };
        self.apply_extended_with(edits, gate, &ro).unwrap_or_else(|Refused(m)| refused_report(&m, opts))
    }

    /// [`Project::apply_extended`] with an explicit gate and options.
    pub fn apply_extended_with(
        &mut self,
        edits: &[Value],
        gate: Gate,
        opts: &RunOptions,
    ) -> Result<ApplyReport, Refused> {
        let mut items = Vec::new();
        let mut early: Vec<EditResult> = Vec::new();
        for raw in edits {
            let mut flat = Vec::new();
            if let Err(m) = flatten(raw, &mut flat) {
                early.push(err_result(items.len() + early.len(), raw, m));
                continue;
            }
            for e in flat {
                if e.get("op").and_then(Value::as_str) == Some("action") {
                    let name = e.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                    let params = e.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
                    if let Some(info) = self.action_info(&name) {
                        check_gate(&info.permission, gate, self.actions_config().allow_network, opts.dry_run, &name)?;
                    }
                    match self.eval_action(&name, &params) {
                        Ok((info, sub)) => {
                            for x in sub {
                                items.push(Item { edit: x, from: Some((info.name.clone(), info.permission.clone())) });
                            }
                        }
                        Err(d) => early.push(err_result(items.len() + early.len(), &e, d.message.clone())),
                    }
                } else {
                    items.push(Item { edit: e, from: None });
                }
            }
        }
        if !early.is_empty() {
            let n = early.len();
            let mut r = ApplyReport {
                ok: false,
                dry_run: opts.dry_run,
                force: opts.force,
                applied: 0,
                unchanged: 0,
                conflicts: 0,
                errors: n,
                results: early,
                paths: vec![],
            };
            for (i, it) in items.iter().enumerate() {
                r.results.push(EditResult { index: n + i, ..base_result(&it.edit, "ok") });
            }
            return Ok(r);
        }
        self.execute(items, gate, opts)
    }

    /// Validate every item (all-or-nothing), then execute in order.
    fn execute(&mut self, items: Vec<Item>, gate: Gate, opts: &RunOptions) -> Result<ApplyReport, Refused> {
        let allow_net_cfg = self.actions_config().allow_network;
        // Gate on the concrete ops too (edits files from the outbox).
        if !opts.dry_run {
            for it in &items {
                let op = it.edit.get("op").and_then(Value::as_str).unwrap_or("");
                check_gate(op_permission(op), gate, allow_net_cfg, false, &describe(&it.edit))?;
            }
        }
        let mut results: Vec<EditResult> = Vec::new();
        let mut names: BTreeMap<String, usize> = BTreeMap::new();
        let mut plain: Vec<(usize, Value)> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let e = &it.edit;
            let op = e.get("op").and_then(Value::as_str).unwrap_or("?");
            let mut r = EditResult { index: i, ..base_result(e, "ok") };
            let fail = |r: &mut EditResult, m: String| {
                r.status = "error".into();
                r.message = Some(match &it.from {
                    Some((a, _)) => format!("action `{a}`: {m}"),
                    None => m,
                });
            };
            if let Some((a, perm)) = &it.from
                && rank(op_permission(op)) > rank(perm)
            {
                fail(
                    &mut r,
                    format!("a `{op}` edit needs permission {}, but `{a}` declares {perm}", op_permission(op)),
                );
                results.push(r);
                continue;
            }
            // `$name` references must be defined earlier.
            let id = e.get("id").and_then(Value::as_str).unwrap_or("");
            let is_ref = op != "ref.add" && id.starts_with('$');
            if is_ref && !names.contains_key(&id[1..]) {
                fail(&mut r, format!("`{id}` does not name an earlier edit (`bind: \"{}\"`)", &id[1..]));
                results.push(r);
                continue;
            }
            match op {
                "set" | "create" => {
                    if is_ref {
                        let field = e.get("field").and_then(Value::as_str).unwrap_or("");
                        if field.is_empty() || !field.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
                            fail(&mut r, format!("invalid field name {field:?}"));
                        } else if e.get("value").is_none() {
                            fail(&mut r, "`set` needs a `value`".into());
                        }
                    } else {
                        let mut p = e.clone();
                        if let Some(o) = p.as_object_mut() {
                            for k in ["bind", "vars", "body"] {
                                o.remove(k);
                            }
                        }
                        plain.push((i, p));
                    }
                    if op == "create" {
                        if let Some(v) = e.get("vars")
                            && !v.as_object().is_some_and(|o| o.values().all(|x| x.is_string() || x.is_number()))
                        {
                            fail(&mut r, "`vars` must map names to text".into());
                        }
                        if e.get("body").is_some_and(|b| !b.is_string()) {
                            fail(&mut r, "`body` must be a string".into());
                        }
                    }
                }
                "append" => match e.get("text").and_then(Value::as_str) {
                    None => fail(&mut r, "`append` needs a string `text`".into()),
                    Some(_) if id.is_empty() => fail(&mut r, "`append` needs an `id`".into()),
                    Some(_) if !is_ref && !self.is_project_entry(&EntryId::new(id)) => {
                        fail(&mut r, format!("no project entry `{id}`"))
                    }
                    Some(_) => {}
                },
                "ref.add" => {
                    if id.trim().is_empty() {
                        fail(&mut r, "`ref.add` needs an `id` (an arXiv ID, DOI or URL)".into());
                    }
                }
                other => fail(&mut r, format!("unknown edit op {other:?}")),
            }
            if let Some(a) = e.get("bind") {
                match a.as_str() {
                    Some(n) if !n.is_empty() && !n.starts_with('$') => {
                        names.insert(n.to_string(), i);
                    }
                    _ => fail(&mut r, "`bind` must be a name".into()),
                }
            }
            results.push(r);
        }
        // Plain set/create edits: the edit machinery's own validation and
        // conflict checks.
        if !plain.is_empty() {
            let batch: Vec<Value> = plain.iter().map(|(_, e)| e.clone()).collect();
            let dry = self.apply_edits(&batch, ApplyOptions { force: opts.force, dry_run: true });
            for (k, (i, _)) in plain.iter().enumerate() {
                let d = &dry.results[k];
                let r = &mut results[*i];
                if r.status == "ok" {
                    r.status = d.status.clone();
                    r.message = d.message.clone().or(r.message.take());
                    r.expected = d.expected.clone();
                    r.actual = d.actual.clone();
                    if d.id.is_some() && r.id.is_none() {
                        r.id = d.id.clone();
                    }
                    if let (Some((a, _)), Some(m)) = (&items[*i].from, &r.message)
                        && matches!(r.status.as_str(), "error" | "conflict")
                    {
                        r.message = Some(format!("action `{a}`: {m}"));
                    }
                }
            }
        }
        let errors = results.iter().filter(|r| r.status == "error").count();
        let conflicts = results.iter().filter(|r| r.status == "conflict").count();
        let unchanged = results.iter().filter(|r| r.status == "unchanged").count();
        let mut report = ApplyReport {
            ok: errors == 0 && conflicts == 0,
            dry_run: opts.dry_run,
            force: opts.force,
            applied: 0,
            unchanged,
            conflicts,
            errors,
            results,
            paths: vec![],
        };
        if !report.ok {
            return Ok(report);
        }
        if opts.dry_run {
            report.applied = report.results.iter().filter(|r| r.status == "ok").count();
            return Ok(report);
        }
        // Execute.
        let mut created: BTreeMap<String, String> = BTreeMap::new();
        for (i, it) in items.iter().enumerate() {
            if report.results[i].status == "unchanged" {
                if let Some(n) = it.edit.get("bind").and_then(Value::as_str)
                    && let Some(id) = &report.results[i].id
                {
                    created.insert(n.to_string(), id.clone());
                }
                continue;
            }
            let mut e = it.edit.clone();
            if let Some(id) = e.get("id").and_then(Value::as_str).filter(|x| x.starts_with('$'))
                && e.get("op").and_then(Value::as_str) != Some("ref.add")
            {
                let real = created.get(&id[1..]).cloned().unwrap_or_default();
                e["id"] = Value::String(real);
            }
            // `$name` in appended text: the entry created under that name.
            if e.get("op").and_then(Value::as_str) == Some("append")
                && let Some(t) = e.get("text").and_then(Value::as_str)
            {
                let mut t = t.to_string();
                let mut ns: Vec<(&String, &String)> = created.iter().collect();
                ns.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
                for (k, v) in ns {
                    t = t.replace(&format!("${k}"), v);
                }
                e["text"] = Value::String(t);
            }
            let outcome = self.execute_one(&e, opts);
            let r = &mut report.results[i];
            match outcome {
                Ok((status, id, path)) => {
                    r.status = status.clone();
                    if id.is_some() {
                        r.id = id.clone();
                    }
                    if let Some(p) = path {
                        r.path = Some(p.to_string());
                        if !report.paths.contains(&p.to_string()) {
                            report.paths.push(p.to_string());
                        }
                    }
                    if status == "applied" {
                        report.applied += 1;
                    } else if status == "unchanged" {
                        report.unchanged += 1;
                    }
                    if let (Some(n), Some(id)) = (it.edit.get("bind").and_then(Value::as_str), id) {
                        created.insert(n.to_string(), id);
                    }
                }
                Err(m) => {
                    r.status = "error".into();
                    let earlier = report.applied;
                    r.message = Some(if earlier > 0 {
                        format!(
                            "{m} ({earlier} earlier edit{} applied; later edits skipped)",
                            if earlier == 1 { " was" } else { "s were" }
                        )
                    } else {
                        format!("{m} (later edits skipped)")
                    });
                    report.errors += 1;
                    report.ok = false;
                    break;
                }
            }
        }
        Ok(report)
    }

    /// Execute one validated edit: `(status, id, path)`.
    fn execute_one(
        &mut self,
        e: &Value,
        opts: &RunOptions,
    ) -> Result<(String, Option<String>, Option<Utf8PathBuf>), String> {
        let op = e.get("op").and_then(Value::as_str).unwrap_or("");
        let str_of = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
        match op {
            "set" => {
                let id = EntryId::new(str_of("id").unwrap_or_default());
                let field = str_of("field").unwrap_or_default();
                let types = self.entry_kind_fields(&id);
                let value = e.get("value").cloned().unwrap_or(Value::Null);
                let current = self.get(&id, Some(&field)).unwrap_or(Value::Null);
                if crate::edits::same_value(&current, &value) {
                    return Ok(("unchanged".into(), Some(id.to_string()), None));
                }
                let expr =
                    json_to_expr(&value, types.get(field.as_str())).map_err(|m| format!("field `{field}`: {m}"))?;
                let p = self.set(&id, &field, FieldValue::Expr(expr)).map_err(|d| d.message)?;
                Ok(("applied".into(), Some(id.to_string()), Some(p)))
            }
            "create" => {
                let kind = str_of("kind").unwrap_or_default();
                let mut title = str_of("title");
                let mut fields: Vec<(String, Value)> = Vec::new();
                if let Some(Value::Object(m)) = e.get("fields") {
                    for (k, v) in m {
                        if k == "title" {
                            if title.is_none() {
                                title = v.as_str().map(str::to_string);
                            }
                        } else {
                            fields.push((k.clone(), v.clone()));
                        }
                    }
                }
                let vars: Vec<(String, String)> = e
                    .get("vars")
                    .and_then(Value::as_object)
                    .map(|o| {
                        o.iter()
                            .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
                            .collect()
                    })
                    .unwrap_or_default();
                let n = self
                    .new_entry_with(&kind, str_of("skeleton").as_deref(), &[], title.as_deref(), &vars)
                    .map_err(|d| d.message)?;
                let types = self.entry_kind_fields(&n.id);
                for (k, v) in &fields {
                    let expr = json_to_expr(v, types.get(k.as_str())).map_err(|m| format!("field `{k}`: {m}"))?;
                    self.set(&n.id, k, FieldValue::Expr(expr)).map_err(|d| d.message)?;
                }
                if let Some(body) = str_of("body") {
                    self.append_to_entry(&n.id, &body)?;
                }
                Ok(("applied".into(), Some(n.id.to_string()), Some(n.path)))
            }
            "append" => {
                let id = EntryId::new(str_of("id").unwrap_or_default());
                let p = self.append_to_entry(&id, &str_of("text").unwrap_or_default())?;
                Ok(("applied".into(), Some(id.to_string()), Some(p)))
            }
            "ref.add" => {
                let input = str_of("id").unwrap_or_default();
                let add = AddOpts {
                    key: str_of("key"),
                    no_pdf: e.get("no_pdf").and_then(Value::as_bool).unwrap_or(false),
                    force: false,
                    rename: false,
                };
                let out = match &opts.endpoints {
                    None => self.ref_add(std::slice::from_ref(&input), &add),
                    Some(ep) => {
                        let existing = self.ref_existing();
                        let cfg = self.config().clone();
                        let http = helia_external::HttpOpts {
                            respect_robots: false,
                            ..helia_external::HttpOpts::from_config(&cfg.external)
                        };
                        let mut imp = Importer::with(&cfg, helia_external::HttpClient::new(http), ep.clone(), existing);
                        self.ref_add_with(&mut imp, std::slice::from_ref(&input), &add)
                    }
                };
                let a = out.into_iter().next().ok_or("ref.add returned nothing")?;
                match a.status.as_str() {
                    "created" => Ok(("applied".into(), a.id, a.path.map(Utf8PathBuf::from))),
                    "exists" => Ok(("unchanged".into(), a.id, None)),
                    _ => Err(format!("ref.add {input}: {}", a.message.unwrap_or_else(|| "failed".into()))),
                }
            }
            other => Err(format!("unknown edit op {other:?}")),
        }
    }

    /// Append markup to the end of an entry's file.
    fn append_to_entry(&mut self, id: &EntryId, text: &str) -> Result<Utf8PathBuf, String> {
        if !self.is_project_entry(id) {
            return Err(format!("no project entry `{id}`"));
        }
        let path = self.entry_file(id).ok_or_else(|| format!("no file for `{id}`"))?;
        let mut src = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        if !src.is_empty() && !src.ends_with('\n') {
            src.push('\n');
        }
        if !src.is_empty() && !src.ends_with("\n\n") {
            src.push('\n');
        }
        src.push_str(text.trim_end_matches('\n'));
        src.push('\n');
        helia_store::atomic_write(&path, src.as_bytes()).map_err(|e| format!("{path}: {e}"))?;
        self.apply_changes(std::slice::from_ref(&path));
        Ok(path)
    }
}

/// What a reference search needs from the project (taken under a lock,
/// run without it): HTTP options, the contact email, the current year.
#[derive(Clone, Debug)]
pub struct RefSearch {
    pub http: helia_external::HttpOpts,
    pub contact: Option<String>,
    pub year: i32,
    /// Endpoints (tests: a mock server); default: the real APIs.
    pub endpoints: Option<helia_external::search::SearchEndpoints>,
}

impl RefSearch {
    /// Search (`limit` per source and of the merged list, 1..=50).
    pub fn run(&self, query: &str, limit: usize, sources: Option<Vec<String>>) -> helia_external::search::SearchResult {
        use helia_external::search::{SearchOpts, search};
        let client = helia_external::HttpClient::new(self.http.clone());
        let mut o = SearchOpts {
            limit: limit.clamp(1, 50),
            year: self.year,
            contact: self.contact.clone(),
            ..SearchOpts::default()
        };
        if let Some(s) = sources {
            o.sources = s;
        }
        if let Some(e) = &self.endpoints {
            o.endpoints = e.clone();
        }
        search(&client, query, &o)
    }
}

impl Project {
    /// The context of `helia ref search` / daemon `ref.search`, with
    /// `[references] contact-email` as the polite-pool `mailto` when set.
    pub fn ref_search_context(&self) -> RefSearch {
        let cfg = self.config();
        RefSearch {
            http: helia_external::HttpOpts {
                respect_robots: false,
                ..helia_external::HttpOpts::from_config(&cfg.external)
            },
            contact: self.actions_config().contact_email,
            year: self.today.year,
            endpoints: None,
        }
    }
}

fn base_result(e: &Value, status: &str) -> EditResult {
    let str_of = |k: &str| e.get(k).and_then(Value::as_str).map(str::to_string);
    EditResult {
        index: 0,
        op: str_of("op").unwrap_or_else(|| "?".into()),
        status: status.into(),
        id: str_of("id"),
        field: str_of("field"),
        path: None,
        message: None,
        expected: None,
        actual: None,
    }
}

fn err_result(index: usize, e: &Value, m: String) -> EditResult {
    EditResult { index, message: Some(m), ..base_result(e, "error") }
}

fn refused_report(m: &str, opts: ApplyOptions) -> ApplyReport {
    ApplyReport {
        ok: false,
        dry_run: opts.dry_run,
        force: opts.force,
        applied: 0,
        unchanged: 0,
        conflicts: 0,
        errors: 1,
        results: vec![EditResult {
            index: 0,
            op: "action".into(),
            status: "error".into(),
            id: None,
            field: None,
            path: None,
            message: Some(m.to_string()),
            expected: None,
            actual: None,
        }],
        paths: vec![],
    }
}

/// May an action (or op) with `permission` run under `gate`?
fn check_gate(permission: &str, gate: Gate, allow_network_cfg: bool, dry_run: bool, what: &str) -> Result<(), Refused> {
    if dry_run {
        return Ok(());
    }
    if !gate.allow_edit {
        return Err(Refused(format!(
            "`{what}` changes the project (permission {permission}); refused without `helia serve --allow-edit`"
        )));
    }
    if permission == "network" && !(gate.allow_network && allow_network_cfg) {
        return Err(Refused(format!(
            "`{what}` uses the network (permission network); set `[actions] allow-network = true` in helia.toml"
        )));
    }
    Ok(())
}

/// The report as JSON (the `action.run` result).
pub fn action_report_json(r: &ActionReport) -> Value {
    serde_json::to_value(r).unwrap_or_else(|_| report_json(&r.report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config() {
        let c = ActionsConfig::parse("[actions]\nallow-network = true\n[references]\ncontact-email = \" me@x.org \"\n");
        assert!(c.allow_network);
        assert_eq!(c.contact_email.as_deref(), Some("me@x.org"));
        assert_eq!(ActionsConfig::parse(""), ActionsConfig::default());
        assert_eq!(ActionsConfig::parse("[references]\ncontact-email = \"\"").contact_email, None);
    }

    #[test]
    fn flattening() {
        let mut out = Vec::new();
        flatten(
            &json!([null, {"op": "seq", "edits": [{"op": "set", "id": "a", "field": "f", "value": null}, [{"op": "append", "id": "a", "text": "x", "key": null}]]}]),
            &mut out,
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0]["value"], Value::Null);
        assert!(out[0].as_object().unwrap().contains_key("value"));
        assert!(!out[1].as_object().unwrap().contains_key("key"));
        assert!(flatten(&json!({"op": "delete"}), &mut out).unwrap_err().contains("unknown edit op"));
        assert!(flatten(&json!(3), &mut out).is_err());
        assert!(flatten(&json!({"id": "x"}), &mut out).is_err());
    }

    #[test]
    fn permissions() {
        let g = Gate { allow_edit: true, allow_network: true };
        assert!(check_gate("edit", g, false, false, "x").is_ok());
        assert!(check_gate("network", g, false, false, "x").is_err());
        assert!(check_gate("network", g, true, false, "x").is_ok());
        assert!(check_gate("network", g, false, true, "x").is_ok(), "dry runs are always allowed");
        let ro = Gate { allow_edit: false, allow_network: true };
        assert!(check_gate("create", ro, true, false, "x").is_err());
        assert_eq!(op_permission("ref.add"), "network");
        assert!(rank("create") < rank("edit") && rank("edit") < rank("network"));
        assert!(is_extended(&json!({"op": "action"})));
        assert!(is_extended(&json!({"op": "set", "id": "$p"})));
        assert!(!is_extended(&json!({"op": "set", "id": "p"})));
    }

    #[test]
    fn descriptions() {
        assert_eq!(describe(&json!({"op": "set", "id": "a", "field": "f", "value": 1})), "set a f = 1");
        assert_eq!(describe(&json!({"op": "ref.add", "id": "doi:1", "bind": "p"})), "ref.add doi:1 bind $p");
        assert_eq!(describe(&json!({"op": "create", "kind": "todo", "title": "T"})), "create todo \"T\"");
    }
}
