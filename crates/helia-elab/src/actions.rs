//! Actions (`helia.action`) and `helia.setting`.
//!
//! An action is a named, typed callback declared in an entry and exported
//! like any definition:
//!
//! ```typst
//! #let add-todo = helia.action(
//!   name: "add-todo",
//!   params: (title: "string", due: (type: "date", optional: true)),
//!   permission: "create",
//!   run: p => (op: "create", kind: "todo", title: p.title, fields: (due: p.due)),
//! )
//! ```
//!
//! The value is a record with the marker field `action` (the name), `name`,
//! `description`, `permission`, `params` (a dictionary of normalized
//! parameter specs `(type:, optional:, default:)`) and `run` (the closure).
//! Declaring one emits the fact `action(entry, name)`. The closure is
//! evaluated where the action runs (helia-build `actions`), never at build time.

use std::sync::Arc;

use helia_core::{Term, Value, codes};

use crate::eval::{ArgList, R, Vm};

/// Marker field of action records.
pub const MARK: &str = "action";
/// Relation `action(entry, name)`.
pub const REL_ACTION: &str = "action";
/// Parameter types.
pub const PARAM_TYPES: &[&str] = &["string", "int", "number", "bool", "date", "list", "entry"];
/// Permissions, weakest first.
pub const PERMISSIONS: &[&str] = &["create", "edit", "network"];

/// Settings `helia.setting` may read.
pub const READABLE_SETTINGS: &[&str] = &[
    "contact-email",
    "base-url",
    "id-prefix",
    "author",
    "citation-style",
    "default-visibility",
    "visibility-levels",
    "graph-neighborhood",
    "site-name",
    "nav",
];

fn s(v: &str) -> Value {
    Value::str(v)
}

/// `helia.action(name:, params:, permission:, description:, run:)`.
pub fn declare(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let name = match al.named("name").or_else(|| al.eat()) {
        Some(Value::Str(n)) if valid_name(&n) => n,
        Some(Value::Str(n)) => {
            return Err(vm.error(
                codes::E_TYPE,
                span,
                format!("invalid action name {n:?} (letters, digits, `-`, `_`, `.`)"),
            ));
        }
        _ => return Err(vm.error(codes::E_TYPE, span, "helia.action needs `name:` (a string)")),
    };
    let run = match al.named("run") {
        Some(f @ Value::Func(_)) => f,
        _ => return Err(vm.error(codes::E_TYPE, span, "helia.action needs `run:` (a function of the parameters)")),
    };
    let permission = match al.named("permission") {
        None | Some(Value::None) | Some(Value::Auto) => "edit".to_string(),
        Some(Value::Str(p)) if PERMISSIONS.contains(&&*p) => p.to_string(),
        Some(other) => {
            return Err(vm.error(
                codes::E_TYPE,
                span,
                format!("`permission:` must be \"create\", \"edit\" or \"network\", found {other:?}"),
            ));
        }
    };
    let description = match al.named("description") {
        None | Some(Value::None) => Value::None,
        Some(Value::Str(d)) => Value::Str(d),
        Some(Value::Content(c)) => s(&c.plain_text()),
        Some(_) => return Err(vm.error(codes::E_TYPE, span, "`description:` must be a string")),
    };
    let params = match al.named("params") {
        None | Some(Value::None) => Value::dict([]),
        Some(Value::Dict(d)) => {
            let mut out = Vec::new();
            for (k, v) in d.iter() {
                match normalize_param(v) {
                    Ok(spec) => out.push((k.clone(), spec)),
                    Err(m) => return Err(vm.error(codes::E_TYPE, span, format!("action parameter `{k}`: {m}"))),
                }
            }
            Value::dict(out)
        }
        Some(_) => return Err(vm.error(codes::E_TYPE, span, "`params:` must be a dictionary of parameter types")),
    };
    al.finish(vm)?;
    let e = vm.st.entry_term();
    vm.st.fact(REL_ACTION, [e, Term::str(&*name)]);
    let mut r = helia_core::Record::new();
    r.insert(helia_core::Symbol::new(MARK), Value::Str(name.clone()));
    r.insert(helia_core::Symbol::new("name"), Value::Str(name));
    r.insert(helia_core::Symbol::new("description"), description);
    r.insert(helia_core::Symbol::new("permission"), s(&permission));
    r.insert(helia_core::Symbol::new("params"), params);
    r.insert(helia_core::Symbol::new("run"), run);
    Ok(Value::Record(Arc::new(r)))
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// `"string"` or `(type: "string", optional: true, default: .., description: ..)`
/// → `(type:, optional:, default:, description:)`.
fn normalize_param(v: &Value) -> Result<Value, String> {
    let (ty, optional, default, description) = match v {
        Value::Str(t) => (t.to_string(), false, Value::None, Value::None),
        Value::Dict(d) => {
            let ty = match d.get("type") {
                None => "string".to_string(),
                Some(Value::Str(t)) => t.to_string(),
                Some(_) => return Err("`type` must be a string".into()),
            };
            let default = d.get("default").cloned().unwrap_or(Value::None);
            let optional = match d.get("optional") {
                None => !matches!(default, Value::None),
                Some(Value::Bool(b)) => *b,
                Some(_) => return Err("`optional` must be a boolean".into()),
            };
            let description = match d.get("description") {
                None | Some(Value::None) => Value::None,
                Some(Value::Str(x)) => Value::Str(x.clone()),
                Some(Value::Content(c)) => s(&c.plain_text()),
                Some(_) => return Err("`description` must be a string".into()),
            };
            (ty, optional, default, description)
        }
        _ => return Err("expected a type name or a dictionary (type:, optional:, default:)".into()),
    };
    if !PARAM_TYPES.contains(&ty.as_str()) {
        return Err(format!("unknown type {ty:?} (expected one of {})", PARAM_TYPES.join(", ")));
    }
    Ok(Value::dict([
        (Arc::from("type"), s(&ty)),
        (Arc::from("optional"), Value::Bool(optional)),
        (Arc::from("default"), default),
        (Arc::from("description"), description),
    ]))
}

/// Is `v` an action record?
pub fn is_action(v: &Value) -> bool {
    matches!(v, Value::Record(r) if matches!(r.get(MARK), Some(Value::Str(_))))
}

/// `helia.setting(key)`: a project setting (`[references] contact-email`,
/// `base-url`, ...), or `none`.
pub fn setting(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let key = al.expect(vm, "key")?;
    al.finish(vm)?;
    let Value::Str(key) = key else { return Err(vm.error(codes::E_TYPE, span, "helia.setting needs a string key")) };
    if !READABLE_SETTINGS.contains(&&*key) {
        return Err(vm.error(
            codes::E_TYPE,
            span,
            format!("unknown setting {key:?} (readable: {})", READABLE_SETTINGS.join(", ")),
        ));
    }
    Ok(vm.host.setting(&key).unwrap_or(Value::None))
}
