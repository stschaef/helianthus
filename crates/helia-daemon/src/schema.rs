//! The JSON schemas of the protocol (`crates/helia-daemon/schema/*.json`,
//! embedded) and a small validator for the subset of JSON Schema they use.
//!
//! Each method file has the shape `{"title": <method>, "params": <schema>,
//! "result": <schema>}`; `notifications.json` maps each notification to
//! the schema of its params; `defs.json` holds shared definitions,
//! referenced as `defs.json#/$defs/<Name>`.
//!
//! Supported keywords: `type` (a name or an array of names), `properties`,
//! `required`, `additionalProperties` (boolean or schema), `items`,
//! `enum`, `const`, `anyOf`, `oneOf`, `minimum`, `minItems`, `maxItems`,
//! `$ref` (`#/$defs/..` in the same file, or `defs.json#/$defs/..`).

use serde_json::Value;

macro_rules! schemas {
    ($($name:literal),* $(,)?) => {
        /// `(file name, contents)` of every schema file.
        pub const FILES: &[(&str, &str)] = &[
            $(($name, include_str!(concat!("../schema/", $name)))),*
        ];
    };
}

schemas!(
    "defs.json",
    "notifications.json",
    "entries.list.json",
    "entry.get.json",
    "entry.facts.json",
    "entry.backlinks.json",
    "entry.render.json",
    "entry.pdf.json",
    "entry.export.json",
    "entry.create.json",
    "entry.set.json",
    "entry.diagnostics.json",
    "edits.apply.json",
    "action.list.json",
    "action.run.json",
    "ref.search.json",
    "entry.source.set.json",
    "entry.source.clear.json",
    "link.resolve.json",
    "meta.edit.json",
    "config.get.json",
    "ref.fetch_pdf.json",
    "kinds.list.json",
    "query.run.json",
    "search.run.json",
    "clock.in.json",
    "clock.out.json",
    "clock.status.json",
    "clock.cancel.json",
    "clock.report.json",
    "capture.refresh.json",
    "external.refresh.json",
    "external.status.json",
    "ref.add.json",
    "ref.import.json",
    "watch.subscribe.json",
    "watch.unsubscribe.json",
    "build.status.json",
    "build.run.json",
    "check.run.json",
    "gc.json",
    "tangle.run.json",
    "chunk.eval.json",
    "render.fragments.json",
    "render.math.json",
    "render.close.json",
    "entry.extract.json",
    "entry.inline.json",
    "entry.refile.json",
    "todos.archive.json",
    "encryption.status.json",
    "encryption.encrypt.json",
    "encryption.decrypt.json",
    "encryption.save.json",
    "encryption.rekey.json",
);

fn file(name: &str) -> Option<Value> {
    FILES.iter().find(|(n, _)| *n == name).and_then(|(_, s)| serde_json::from_str(s).ok())
}

/// The schema file of a method (`{"title", "params", "result"}`).
pub fn method_schema(method: &str) -> Option<Value> {
    file(&format!("{method}.json"))
}

/// The params schema of a notification.
pub fn notification_schema(method: &str) -> Option<Value> {
    file("notifications.json")?.get("notifications")?.get(method).cloned()
}

/// Validate `v` against `schema` (from `file_name`, for local refs).
/// Returns every violation as `path: message`.
pub fn validate(schema: &Value, v: &Value, file_name: &str) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    let doc = file(file_name).unwrap_or(Value::Null);
    let defs = file("defs.json").unwrap_or(Value::Null);
    let cx = Cx { doc: &doc, defs: &defs };
    cx.check(schema, v, "$", &mut errs);
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

/// Validate a method's result.
pub fn validate_result(method: &str, v: &Value) -> Result<(), Vec<String>> {
    let s = method_schema(method).ok_or_else(|| vec![format!("no schema for {method}")])?;
    validate(&s["result"], v, &format!("{method}.json"))
}

/// Validate a method's params.
pub fn validate_params(method: &str, v: &Value) -> Result<(), Vec<String>> {
    let s = method_schema(method).ok_or_else(|| vec![format!("no schema for {method}")])?;
    validate(&s["params"], v, &format!("{method}.json"))
}

/// Validate a notification's params.
pub fn validate_notification(method: &str, params: &Value) -> Result<(), Vec<String>> {
    let s = notification_schema(method).ok_or_else(|| vec![format!("no schema for notification {method}")])?;
    validate(&s, params, "notifications.json")
}

struct Cx<'a> {
    /// The document local `#/..` refs resolve in.
    doc: &'a Value,
    defs: &'a Value,
}

fn type_ok(t: &str, v: &Value) -> bool {
    match t {
        "null" => v.is_null(),
        "boolean" => v.is_boolean(),
        "object" => v.is_object(),
        "array" => v.is_array(),
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64() || v.as_f64().is_some_and(|f| f.fract() == 0.0),
        _ => false,
    }
}

impl Cx<'_> {
    /// The target of a ref and the document it lives in.
    fn resolve(&self, r: &str) -> Option<(&Value, &Value)> {
        let (doc, ptr) = match r.split_once('#') {
            Some(("", p)) => (self.doc, p),
            Some(("defs.json", p)) => (self.defs, p),
            _ => return None,
        };
        doc.pointer(ptr).map(|t| (doc, t))
    }

    fn check(&self, s: &Value, v: &Value, path: &str, errs: &mut Vec<String>) {
        let Some(s) = s.as_object() else {
            if s == &Value::Bool(false) {
                errs.push(format!("{path}: no value allowed"));
            }
            return;
        };
        if let Some(r) = s.get("$ref").and_then(Value::as_str) {
            match self.resolve(r) {
                Some((doc, t)) => Cx { doc, defs: self.defs }.check(t, v, path, errs),
                None => errs.push(format!("{path}: unresolved $ref {r}")),
            }
        }
        if let Some(t) = s.get("type") {
            let ok = match t {
                Value::String(t) => type_ok(t, v),
                Value::Array(ts) => ts.iter().filter_map(Value::as_str).any(|t| type_ok(t, v)),
                _ => true,
            };
            if !ok {
                errs.push(format!("{path}: expected type {t}, got {}", short(v)));
                return;
            }
        }
        if let Some(e) = s.get("enum").and_then(Value::as_array)
            && !e.contains(v)
        {
            errs.push(format!("{path}: {} is not one of {}", short(v), Value::Array(e.clone())));
        }
        if let Some(c) = s.get("const")
            && c != v
        {
            errs.push(format!("{path}: expected {c}, got {}", short(v)));
        }
        if let Some(m) = s.get("minimum").and_then(Value::as_f64)
            && v.as_f64().is_some_and(|x| x < m)
        {
            errs.push(format!("{path}: {v} is below the minimum {m}"));
        }
        for (kw, exactly_one) in [("anyOf", false), ("oneOf", true)] {
            if let Some(alts) = s.get(kw).and_then(Value::as_array) {
                let n = alts
                    .iter()
                    .filter(|a| {
                        let mut e = Vec::new();
                        self.check(a, v, path, &mut e);
                        e.is_empty()
                    })
                    .count();
                if n == 0 || (exactly_one && n > 1) {
                    errs.push(format!("{path}: {} matches {n} alternatives of {kw}", short(v)));
                }
            }
        }
        if let Value::Object(o) = v {
            let props = s.get("properties").and_then(Value::as_object);
            if let Some(req) = s.get("required").and_then(Value::as_array) {
                for k in req.iter().filter_map(Value::as_str) {
                    if !o.contains_key(k) {
                        errs.push(format!("{path}: missing required property `{k}`"));
                    }
                }
            }
            for (k, x) in o {
                let p = format!("{path}.{k}");
                match props.and_then(|p| p.get(k)) {
                    Some(ps) => self.check(ps, x, &p, errs),
                    None => match s.get("additionalProperties") {
                        Some(Value::Bool(false)) => errs.push(format!("{path}: unexpected property `{k}`")),
                        Some(ap @ Value::Object(_)) => self.check(ap, x, &p, errs),
                        _ => {}
                    },
                }
            }
        }
        if let Value::Array(a) = v {
            if let Some(n) = s.get("minItems").and_then(Value::as_u64)
                && (a.len() as u64) < n
            {
                errs.push(format!("{path}: fewer than {n} items"));
            }
            if let Some(n) = s.get("maxItems").and_then(Value::as_u64)
                && (a.len() as u64) > n
            {
                errs.push(format!("{path}: more than {n} items"));
            }
            if let Some(is) = s.get("items") {
                for (i, x) in a.iter().enumerate() {
                    self.check(is, x, &format!("{path}[{i}]"), errs);
                }
            }
        }
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 80 { format!("{}…", s.chars().take(80).collect::<String>()) } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_schema_file_parses_and_every_method_has_one() {
        for (name, text) in FILES {
            let v: Value = serde_json::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            if !matches!(*name, "defs.json" | "notifications.json") {
                assert_eq!(v["title"].as_str().map(|t| format!("{t}.json")).as_deref(), Some(*name));
                assert!(v.get("params").is_some() && v.get("result").is_some(), "{name}");
            }
        }
        for m in crate::protocol::METHODS {
            assert!(method_schema(m.name).is_some(), "no schema for {}", m.name);
            assert_eq!(method_schema(m.name).unwrap()["mutating"], json!(m.mutating), "{}", m.name);
        }
    }

    #[test]
    fn validator_basics() {
        let s = json!({"type": "object", "required": ["a"], "additionalProperties": false,
                        "properties": {"a": {"type": ["string", "null"]}, "b": {"type": "array", "items": {"type": "integer"}}}});
        assert!(validate(&s, &json!({"a": null, "b": [1, 2]}), "x").is_ok());
        assert!(validate(&s, &json!({"b": [1]}), "x").is_err());
        assert!(validate(&s, &json!({"a": "x", "c": 1}), "x").is_err());
        assert!(validate(&s, &json!({"a": "x", "b": [1.5]}), "x").is_err());
        let r = json!({"$ref": "defs.json#/$defs/DiagnosticItem"});
        assert!(validate(&r, &json!({"code": "E-X"}), "x").is_err());
    }
}
