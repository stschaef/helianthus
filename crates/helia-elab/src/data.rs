//! JSON, YAML and TOML decoding of strings (and encoding).

use std::sync::Arc;

use helia_core::{Date, DateTime, Dict, Value};

/// Decode `text` in format `fmt` (`json`, `yaml`, `toml`).
pub fn decode(fmt: &str, text: &str) -> Result<Value, String> {
    match fmt {
        "json" => {
            serde_json::from_str::<serde_json::Value>(text).map(|j| Value::from_json(&j)).map_err(|e| e.to_string())
        }
        "yaml" => {
            let y = serde_yaml::from_str::<serde_yaml::Value>(text).map_err(|e| e.to_string())?;
            from_yaml(&y, 0)
        }
        "toml" => {
            let t: toml::Table = text.parse().map_err(|e: toml::de::Error| e.to_string())?;
            // The typed table is key-sorted; recover document order from spans.
            let de = toml::de::DeTable::parse(text).ok();
            let de_val = de.map(|d| toml::de::DeValue::Table(d.into_inner()));
            Ok(from_toml(&toml::Value::Table(t), de_val.as_ref(), 0))
        }
        other => Err(format!("unknown format {other}")),
    }
}

fn from_yaml(y: &serde_yaml::Value, depth: usize) -> Result<Value, String> {
    use serde_yaml::Value as Y;
    if depth > 256 {
        return Err("nesting is too deep".into());
    }
    Ok(match y {
        Y::Null => Value::None,
        Y::Bool(b) => Value::Bool(*b),
        Y::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Y::String(s) => Value::str(s),
        Y::Sequence(s) => {
            let mut v = Vec::with_capacity(s.len());
            for x in s {
                v.push(from_yaml(x, depth + 1)?);
            }
            Value::Array(v.into())
        }
        Y::Mapping(m) => {
            let mut d = Dict::new();
            for (k, v) in m {
                let key: Arc<str> = match k {
                    Y::String(s) => Arc::from(s.as_str()),
                    Y::Number(n) => Arc::from(n.to_string().as_str()),
                    Y::Bool(b) => Arc::from(b.to_string().as_str()),
                    Y::Sequence(_) => return Err("invalid type: sequence, expected a string".into()),
                    Y::Mapping(_) => return Err("invalid type: map, expected a string".into()),
                    _ => return Err("invalid type: expected a string key".into()),
                };
                d.insert(key, from_yaml(v, depth + 1)?);
            }
            Value::Dict(Arc::new(d))
        }
        Y::Tagged(t) => from_yaml(&t.value, depth + 1)?,
    })
}

fn from_toml(t: &toml::Value, de: Option<&toml::de::DeValue>, depth: usize) -> Value {
    use toml::de::DeValue;
    if depth > 256 {
        return Value::None;
    }
    match t {
        toml::Value::String(s) => Value::str(s),
        toml::Value::Integer(i) => Value::Int(*i),
        toml::Value::Float(f) => Value::Float(*f),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(dt) => toml_datetime(&dt.to_string()),
        toml::Value::Array(a) => {
            let des: Vec<Option<&DeValue>> = match de {
                Some(DeValue::Array(da)) => da.iter().map(|x| Some(x.get_ref())).collect(),
                _ => vec![],
            };
            Value::array(a.iter().enumerate().map(|(i, x)| from_toml(x, des.get(i).copied().flatten(), depth + 1)))
        }
        toml::Value::Table(tbl) => {
            let mut keys: Vec<(usize, &str, Option<&DeValue>)> = match de {
                Some(DeValue::Table(dt)) => {
                    dt.iter().map(|(k, v)| (k.span().start, k.get_ref().as_ref(), Some(v.get_ref()))).collect()
                }
                _ => vec![],
            };
            keys.sort_by_key(|k| k.0);
            let mut d = Dict::new();
            for (_, k, dv) in &keys {
                if let Some(v) = tbl.get(*k) {
                    d.insert(Arc::from(*k), from_toml(v, *dv, depth + 1));
                }
            }
            for (k, v) in tbl {
                if !d.contains_key(k.as_str()) {
                    d.insert(Arc::from(k.as_str()), from_toml(v, None, depth + 1));
                }
            }
            Value::Dict(Arc::new(d))
        }
    }
}

fn toml_datetime(s: &str) -> Value {
    let Ok(dt) = s.parse::<toml::value::Datetime>() else { return Value::str(s) };
    let date = dt.date.and_then(|d| Date::new(d.year as i32, d.month, d.day));
    match (date, dt.time) {
        (Some(d), Some(t)) => DateTime::new(d, t.hour, t.minute, t.second.unwrap_or(0))
            .map(Value::DateTime)
            .unwrap_or_else(|| Value::str(s)),
        (Some(d), None) => Value::Date(d),
        _ => Value::str(s),
    }
}

/// Encode a value as `fmt`.
pub fn encode(fmt: &str, v: &Value, pretty: bool) -> Result<String, String> {
    if !crate::value::is_jsonable(v) {
        return Err(format!("cannot encode functions as {fmt}"));
    }
    let j = v.to_json();
    match fmt {
        "json" => {
            if pretty { serde_json::to_string_pretty(&j) } else { serde_json::to_string(&j) }.map_err(|e| e.to_string())
        }
        "yaml" => serde_yaml::to_string(&j).map_err(|e| e.to_string()),
        "toml" => {
            let t: toml::Value = serde_json::from_value(j).map_err(|e| e.to_string())?;
            if pretty { toml::to_string_pretty(&t) } else { toml::to_string(&t) }.map_err(|e| e.to_string())
        }
        other => Err(format!("unknown format {other}")),
    }
}
