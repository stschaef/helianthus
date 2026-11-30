//! Value helpers local to the evaluator.
//!
//! `helia_core::Value` has no variant for typst's `arguments` type; an argument
//! sink (`..args`) is represented as a [`Value::Record`] with the marker key
//! `$args` and fields `pos` (array) and `named` (dictionary). Spreading such
//! a record spreads both parts.

use std::sync::Arc;

use helia_core::{AssetRecord, Dict, Hash, Record, Symbol, TypeTag, Value};

const ARGS_MARK: &str = "$args";

/// Build an `arguments` value.
pub fn make_args(pos: Vec<Value>, named: Dict) -> Value {
    let mut r = Record::new();
    r.insert(Symbol::new(ARGS_MARK), Value::Bool(true));
    r.insert(Symbol::new("pos"), Value::Array(pos.into()));
    r.insert(Symbol::new("named"), Value::Dict(Arc::new(named)));
    Value::Record(Arc::new(r))
}

/// Whether a value is an `arguments` value.
pub fn is_args(v: &Value) -> bool {
    matches!(v, Value::Record(r) if r.contains_key(ARGS_MARK))
}

/// The positional and named parts of an `arguments` value.
pub fn args_parts(v: &Value) -> Option<(Arc<[Value]>, Arc<Dict>)> {
    let Value::Record(r) = v else { return None };
    if !r.contains_key(ARGS_MARK) {
        return None;
    }
    let pos = match r.get("pos") {
        Some(Value::Array(a)) => a.clone(),
        _ => Arc::from(Vec::new()),
    };
    let named = match r.get("named") {
        Some(Value::Dict(d)) => d.clone(),
        _ => Arc::new(Dict::new()),
    };
    Some((pos, named))
}

/// Printed name of a type value.
pub fn type_display_name(t: TypeTag) -> &'static str {
    t.name()
}

/// Build the asset record value (`name`, `url`, `hash`, `mime`, `size`).
pub fn asset_value(a: &AssetRecord) -> Value {
    Value::record([
        (Symbol::new("name"), Value::str(&a.name)),
        (Symbol::new("url"), Value::str(&a.url)),
        (Symbol::new("hash"), Value::str(a.hash.to_hex())),
        (Symbol::new("mime"), Value::str(&a.mime)),
        (Symbol::new("size"), Value::Int(a.size as i64)),
    ])
}

/// Recover an [`AssetRecord`] from an asset record value.
pub fn asset_from_value(v: &Value) -> Option<AssetRecord> {
    let Value::Record(r) = v else { return None };
    let hash = Hash::from_hex(r.get("hash")?.as_str()?)?;
    Some(AssetRecord {
        name: r.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        hash,
        mime: r.get("mime").and_then(Value::as_str).unwrap_or("application/octet-stream").to_string(),
        size: match r.get("size") {
            Some(Value::Int(i)) => (*i).max(0) as u64,
            _ => 0,
        },
        url: r.get("url").and_then(Value::as_str).unwrap_or("").to_string(),
    })
}

/// Whether a value is a capture record.
pub fn is_capture(v: &Value) -> bool {
    matches!(v, Value::Record(r) if r.contains_key("path") && r.contains_key("source") && r.contains_key("hash"))
}

/// Whether a value is an asset record.
pub fn is_asset(v: &Value) -> bool {
    matches!(v, Value::Record(r) if r.contains_key("url") && r.contains_key("hash") && r.contains_key("mime"))
}

/// Whether a value can be represented as JSON faithfully (no functions).
pub fn is_jsonable(v: &Value) -> bool {
    match v {
        Value::Func(_) | Value::Module(_) => false,
        Value::Array(a) => a.iter().all(is_jsonable),
        Value::Dict(d) => d.values().all(is_jsonable),
        Value::Record(r) => r.values().all(is_jsonable),
        _ => true,
    }
}

/// typst's long type name (`str(int)` is `"integer"`).
pub fn type_long_name(t: TypeTag) -> &'static str {
    match t {
        TypeTag::Int => "integer",
        TypeTag::Str => "string",
        TypeTag::Bool => "boolean",
        TypeTag::Record => "dictionary",
        TypeTag::Date => "datetime",
        t => t.name(),
    }
}

/// The placeholder `helia.asset(name)` returns for a missing asset (the
/// E-ASSET diagnostic has been reported): an asset-shaped record with an
/// empty `url` and `hash`, and `missing: true`.
pub fn missing_asset_value(name: &str) -> Value {
    Value::record([
        (Symbol::new("name"), Value::str(name)),
        (Symbol::new("url"), Value::str("")),
        (Symbol::new("hash"), Value::str("")),
        (Symbol::new("mime"), Value::str("application/octet-stream")),
        (Symbol::new("size"), Value::Int(0)),
        (Symbol::new("missing"), Value::Bool(true)),
    ])
}

/// Whether a value is the placeholder of a missing asset.
pub fn is_missing_asset(v: &Value) -> bool {
    matches!(v, Value::Record(r) if matches!(r.get("missing"), Some(Value::Bool(true))))
}
