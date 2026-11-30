//! Typed links (`link("doi:..")`, `@base/links`) in the editor: the
//! registered link types (the `link-type` facts of the entries listed in
//! `[links] types`), completion items and hover text.

use serde_json::Value;

use crate::backend::Backend;

/// One registered link type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkTypeRow {
    pub scheme: String,
    /// The declaring entry.
    pub entry: String,
    /// URL template (`{}` = target), empty when `url` is a function.
    pub url: String,
    pub badge: String,
    pub description: String,
}

fn col<'a>(r: &'a Value, name: &str) -> &'a Value {
    r.get(name).or_else(|| r.get(name.trim_start_matches('?'))).unwrap_or(&Value::Null)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) => m.get("id").and_then(Value::as_str).unwrap_or("").to_string(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The link types that apply project-wide, first declaration of a scheme in
/// `[links] types` order winning.
pub fn link_types(b: &mut dyn Backend) -> Vec<LinkTypeRow> {
    let order = helia_core::Config::load(b.root()).map(|c| c.links.types).unwrap_or_default();
    let Ok(Value::Array(rows)) = b.query_json("?E, ?S, ?U, ?B, ?D -: link-type ?E ?S ?U ?B ?D") else {
        return vec![];
    };
    let mut all: Vec<LinkTypeRow> = rows
        .iter()
        .map(|r| LinkTypeRow {
            entry: text(col(r, "?E")),
            scheme: text(col(r, "?S")),
            url: text(col(r, "?U")),
            badge: text(col(r, "?B")),
            description: text(col(r, "?D")),
        })
        .filter(|r| order.contains(&r.entry))
        .collect();
    all.sort_by_key(|r| (order.iter().position(|e| *e == r.entry), r.scheme.clone()));
    let mut out: Vec<LinkTypeRow> = Vec::new();
    for r in all {
        if !out.iter().any(|o| o.scheme == r.scheme) {
            out.push(r);
        }
    }
    out.sort_by(|a, b| a.scheme.cmp(&b.scheme));
    out
}

/// The link type of `target` (`scheme:rest`), if registered.
pub fn typed<'a>(types: &'a [LinkTypeRow], target: &str) -> Option<(&'a LinkTypeRow, String)> {
    let (scheme, rest) = target.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    types.iter().find(|t| t.scheme == scheme).map(|t| (t, rest.to_string()))
}

/// The URL the compiler resolved for `scheme:target` in entry `from` (from
/// the `link-ext` facts of the last build).
pub fn resolved(b: &mut dyn Backend, from: &str, scheme: &str, target: &str) -> Option<String> {
    let q = format!("?U -: link-ext \"{}\" \"{}\" \"{}\" ?U", esc(from), esc(scheme), esc(target));
    match b.query_json(&q) {
        Ok(Value::Array(rows)) => rows.first().map(|r| text(col(r, "?U"))),
        _ => None,
    }
}

/// Hover text for a typed link.
pub fn hover(t: &LinkTypeRow, target: &str, url: Option<&str>) -> String {
    let mut md = format!("**`{}:`** link type", t.scheme);
    if !t.badge.is_empty() {
        md.push_str(&format!(" ({})", t.badge));
    }
    md.push_str(&format!(", declared in `{}`", t.entry));
    if !t.description.is_empty() {
        md.push_str(&format!("\n\n{}", t.description));
    }
    let url = url.map(str::to_string).or_else(|| {
        (!t.url.is_empty())
            .then(|| if t.url.contains("{}") { t.url.replace("{}", target) } else { format!("{}{target}", t.url) })
    });
    if let Some(u) = url.filter(|u| !u.is_empty()) {
        md.push_str(&format!("\n\n→ <{u}>"));
    }
    md
}

/// Completion detail and documentation of a link type.
pub fn detail(t: &LinkTypeRow) -> (String, String) {
    let d =
        if t.badge.is_empty() { format!("link type ({})", t.entry) } else { format!("{} link ({})", t.badge, t.entry) };
    let doc = if t.url.is_empty() { t.description.clone() } else { format!("`{}`\n\n{}", t.url, t.description) };
    (d, doc.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(s: &str, url: &str) -> LinkTypeRow {
        LinkTypeRow {
            scheme: s.into(),
            entry: "@base/links".into(),
            url: url.into(),
            badge: "DOI".into(),
            description: "".into(),
        }
    }

    #[test]
    fn typed_and_hover() {
        let ts = vec![row("doi", "https://doi.org/{}")];
        let (t, rest) = typed(&ts, "DOI:10.1/x").unwrap();
        assert_eq!(rest, "10.1/x");
        assert!(typed(&ts, "min-0002:intro").is_none());
        let h = hover(t, "10.1/x", None);
        assert!(h.contains("https://doi.org/10.1/x") && h.contains("(DOI)") && h.contains("@base/links"), "{h}");
        assert!(hover(t, "x", Some("https://elsewhere")).contains("<https://elsewhere>"));
    }
}
