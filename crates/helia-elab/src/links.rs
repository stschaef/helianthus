//! Custom link types (`helia.link-type`, `@base/links`).
//!
//! A link type is a record made by `helia.link-type(name:, url:, ..)` in
//! some entry. The entries listed in `[links] types` of `helia.toml`
//! (default `["@base/links"]`, read through `Host::setting("link-types")`)
//! contribute every link type they export, project-wide: `link("doi:10.1/x")`
//! and `helia.link("doi:10.1/x")` resolve through them, as does the
//! record's own `link` method (`doi.link("10.1/x")`), which works for any
//! link type in scope, registered or not.
//!
//! Resolution of `scheme:target`:
//! - `url`: a string template (`{}` is replaced by the target) or a function
//!   of the target returning a URL string, a dictionary `(url:, entry:,
//!   body:)`, or content (used as the link; its first URL is recorded).
//! - `resolve`: a metadata field (`"doi"`, `"eprint"`, `"isbn"`): when an
//!   entry has that field equal to the target (case-insensitively), the link
//!   goes to that entry (`link` fact, `cites` when it is a reference).
//!   Answered by the host through `setting("entry-by:FIELD:VALUE")`.
//! - `title`: the default link text (template or function); default: the
//!   target (none for links to entries, which show the entry's title).
//! - `badge`, `style: (accent:, class:)`: rendering.
//!
//! Output: `Inline::Span { role: "link-ext", attrs: scheme, badge, class,
//! title }` around an `Inline::Link` or `Inline::EntryLink`, plus the fact
//! `link-ext(entry, scheme, target, url)`. An accent colour adds a scoped
//! `ext-style` span (printed once per page by the HTML backend).

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_core::{Args, Content, EntryId, Fact, Func, Inline, Pass, Record, Symbol, Term, Value, codes};
use typst_syntax::Span as TSpan;

use crate::builtins::to_inline;
use crate::eval::{ArgList, R, Vm};
use crate::ops;

/// Unknown URI scheme in `link(..)` / `helia.link(..)`.
pub const W_LINK_SCHEME: &str = "W-LINK-SCHEME";
/// Relation of an external (typed) link.
pub const REL_LINK_EXT: &str = "link-ext";
/// Marker field of link-type records.
const MARK: &str = "link-type";

/// Schemes that are plain URLs and never looked up.
pub const WEB_SCHEMES: &[&str] = &[
    "http", "https", "ftp", "ftps", "data", "tel", "sms", "irc", "ircs", "news", "urn", "git", "ssh", "sftp", "magnet",
    "xmpp", "geo", "webcal", "about", "blob",
];

fn sym(s: &str) -> Symbol {
    Symbol::new(s)
}

/// `scheme:rest` when `s` starts with a URI scheme (letter, then letters,
/// digits, `+`, `-`, `.`), else `None`.
pub fn split_scheme(s: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = s.split_once(':')?;
    let mut cs = scheme.chars();
    let first = cs.next()?;
    if !first.is_ascii_alphabetic() || !cs.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    Some((scheme, rest))
}

/// `helia.link-type(name:, url:, badge:, title:, style:, resolve:)`.
pub fn declare(vm: &mut Vm, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let name = match al.named("name").or_else(|| al.eat()) {
        Some(Value::Str(s)) => s,
        _ => return Err(vm.error(codes::E_TYPE, span, "helia.link-type needs `name:` (the scheme, a string)")),
    };
    if split_scheme(&format!("{name}:")).is_none() || name.contains(':') {
        return Err(vm.error(codes::E_TYPE, span, format!("invalid link scheme {name:?}")));
    }
    if WEB_SCHEMES.contains(&&*name) {
        return Err(vm.error(codes::E_TYPE, span, format!("`{name}:` links are plain URLs and cannot be redefined")));
    }
    let url = al.named("url").unwrap_or(Value::None);
    if !matches!(url, Value::Str(_) | Value::Func(_)) {
        return Err(vm.error(codes::E_TYPE, span, "`url:` must be a string template or a function"));
    }
    let mut r = Record::new();
    for k in ["badge", "title", "style", "resolve", "description"] {
        r.insert(sym(k), al.named(k).unwrap_or(Value::None));
    }
    if !matches!(r.get("style"), Some(Value::Dict(_) | Value::None) | None) {
        return Err(vm.error(codes::E_TYPE, span, "`style:` must be a dictionary `(accent:, class:)`"));
    }
    al.finish(vm)?;
    // Fact: link-type(entry, scheme, url-template ("" for functions), badge,
    // description), for editors (completion, hover) and queries.
    if matches!(vm.pass, Pass::Facts) {
        let text = |v: Option<&Value>| v.and_then(|v| if matches!(v, Value::None) { None } else { ops::to_str(v) });
        let f = Fact::new(
            "link-type",
            [
                Term::Entry(vm.st.id.clone()),
                Term::str(&*name),
                Term::str(url.as_str().unwrap_or("")),
                Term::str(text(r.get("badge")).unwrap_or_default()),
                Term::str(text(r.get("description")).unwrap_or_default()),
            ],
        );
        vm.st.facts.push(f);
    }
    r.insert(sym(MARK), Value::Str(name.clone()));
    r.insert(sym("name"), Value::Str(name));
    r.insert(sym("url"), url);
    let rec = Value::Record(Arc::new(r.clone()));
    r.insert(sym("link"), Value::func(Func::bound("link-type.link", rec)));
    Ok(Value::Record(Arc::new(r)))
}

/// `t.link(target, body?)`.
pub fn method_link(vm: &mut Vm, receiver: Value, mut al: ArgList) -> R<Value> {
    let span = al.span;
    let target = al.expect(vm, "target")?;
    let body = al.eat().or_else(|| al.named("body"));
    al.finish(vm)?;
    let target = match target {
        Value::Str(s) => s,
        other => return Err(vm.ty(span, format!("expected string, found {}", ops::long_name(&other)))),
    };
    let body = match body {
        None | Some(Value::None) => None,
        Some(b) => Some(to_inline(vm, b, span, "link body")?),
    };
    let Value::Record(r) = receiver else { return Err(vm.ty(span, "not a link type")) };
    let c = apply(vm, &r, &target, body, span)?;
    Ok(Value::content(Content::Inline(vec![c])))
}

/// The registered link types (scheme → record), or `None` when the host
/// does not support link types (no `link-types` setting).
fn registry(vm: &mut Vm, span: TSpan) -> Option<Arc<BTreeMap<String, Arc<Record>>>> {
    if let Some(r) = &vm.st.link_types {
        return Some(r.clone());
    }
    let Some(Value::Array(ids)) = vm.host.setting("link-types") else { return None };
    let mut map = BTreeMap::new();
    for id in ids.iter() {
        let Some(id) = id.as_str() else { continue };
        let id = EntryId::new(id);
        // An entry listed in `[links] types` never sees its own types
        // through `link(..)` (that would need its own exports).
        if id == vm.st.id {
            continue;
        }
        let names = match vm.host.exports(&id) {
            Ok(n) => n,
            Err(d) => {
                vm.warn(W_LINK_SCHEME, span, format!("link types of `{id}` unavailable: {}", d.message));
                continue;
            }
        };
        for n in names {
            match vm.host.resolve_import(&id, &n) {
                Ok(Value::Record(r)) if r.contains_key(MARK) => {
                    vm.st.deps.imports.insert((id.clone(), n.clone()));
                    let scheme = r.get(MARK).and_then(Value::as_str).unwrap_or("").to_string();
                    map.entry(scheme).or_insert(r);
                }
                _ => {}
            }
        }
    }
    let map = Arc::new(map);
    vm.st.link_types = Some(map.clone());
    Some(map)
}

/// `link("scheme:..")`: `Some(inline)` when the scheme is a registered link
/// type; warns about unknown schemes (and returns `None`: a plain link).
pub fn builtin_link(vm: &mut Vm, url: &str, body: Option<Vec<Inline>>, span: TSpan) -> R<Option<Inline>> {
    let Some((scheme, target)) = split_scheme(url) else { return Ok(None) };
    let scheme_l = scheme.to_ascii_lowercase();
    if WEB_SCHEMES.contains(&scheme_l.as_str()) {
        return Ok(None);
    }
    let Some(reg) = registry(vm, span) else { return Ok(None) };
    match reg.get(&scheme_l) {
        Some(t) => {
            let t = t.clone();
            Ok(Some(apply(vm, &t, target, body, span)?))
        }
        None => {
            if scheme_l != "mailto" || !reg.is_empty() {
                let mut d = helia_core::Diagnostic::warning(W_LINK_SCHEME, format!("unknown link scheme `{scheme}:`"))
                    .with_span(vm.span(span));
                let known: Vec<&str> = reg.keys().map(String::as_str).collect();
                d.notes.push(if known.is_empty() {
                    "no link types are registered (`[links] types` in helia.toml)".into()
                } else {
                    format!("registered link types: {}", known.join(", "))
                });
                d.notes.push(
                    "declare one with `helia.link-type(name: \"..\", url: ..)` in an entry listed in `[links] types`"
                        .into(),
                );
                vm.diags.push(d);
            }
            Ok(None)
        }
    }
}

/// `helia.link("scheme:..")`: a registered link type, unless an entry has
/// that ID (bibliography keys may contain `:`).
pub fn helia_link(vm: &mut Vm, target: &str, body: Option<Vec<Inline>>, span: TSpan) -> R<Option<Inline>> {
    let Some((scheme, rest)) = split_scheme(target) else { return Ok(None) };
    let scheme_l = scheme.to_ascii_lowercase();
    if WEB_SCHEMES.contains(&scheme_l.as_str()) {
        return Ok(Some(Inline::Link { url: target.to_string(), body: body.unwrap_or_default() }));
    }
    let Some(reg) = registry(vm, span) else { return Ok(None) };
    let Some(t) = reg.get(&scheme_l).cloned() else { return Ok(None) };
    let id = EntryId::new(target);
    vm.st.deps.entry_infos.insert(id.clone());
    if vm.host.entry_info(&id).is_some() {
        return Ok(None);
    }
    Ok(Some(apply(vm, &t, rest, body, span)?))
}

fn template(t: &str, target: &str) -> String {
    if t.contains("{}") { t.replace("{}", target) } else { format!("{t}{target}") }
}

fn first_url(c: &[Inline]) -> Option<String> {
    for i in c {
        match i {
            Inline::Link { url, .. } => return Some(url.clone()),
            Inline::Span { body, .. } | Inline::Emph(body) | Inline::Strong(body) => {
                if let Some(u) = first_url(body) {
                    return Some(u);
                }
            }
            _ => {}
        }
    }
    None
}

fn call1(vm: &mut Vm, f: &Value, target: &str, span: TSpan) -> R<Value> {
    let args = Args { pos: vec![Value::str(target)], named: Default::default() };
    vm.call_value(f.clone(), args, span)
}

/// Apply link type `t` to `target`.
pub fn apply(vm: &mut Vm, t: &Record, target: &str, body: Option<Vec<Inline>>, span: TSpan) -> R<Inline> {
    let scheme = t.get("name").and_then(Value::as_str).unwrap_or("").to_string();
    let target = target.trim();
    let mut url = String::new();
    let mut entry: Option<EntryId> = None;
    let mut given: Option<Vec<Inline>> = None;
    match t.get("url") {
        Some(Value::Str(s)) => url = template(s, target),
        Some(f @ Value::Func(_)) => match call1(vm, f, target, span)? {
            Value::Str(s) => url = s.to_string(),
            v @ (Value::Dict(_) | Value::Record(_)) => {
                if let Some(u) = v.field("url").and_then(|u| u.as_str().map(str::to_string)) {
                    url = u;
                }
                if let Some(e) = v.field("entry").and_then(|u| u.as_str().map(EntryId::new)) {
                    entry = Some(e);
                }
                match v.field("body") {
                    None | Some(Value::None) => {}
                    Some(b) => given = Some(to_inline(vm, b, span, "link body")?),
                }
            }
            Value::Content(c) => {
                let inl = to_inline(vm, Value::Content(c), span, "link")?;
                url = first_url(&inl).unwrap_or_default();
                given = Some(inl);
            }
            Value::None => {}
            other => {
                return Err(vm.ty(
                    span,
                    format!("link type `{scheme}`: `url` returned {}, expected a string", ops::long_name(&other)),
                ));
            }
        },
        _ => {}
    }
    // Resolution to an entry by a metadata field (doi → reference entry).
    if entry.is_none()
        && let Some(field) = t.get("resolve").and_then(Value::as_str)
    {
        let key = format!("entry-by:{field}:{}", target.to_lowercase());
        if let Some(Value::Str(id)) = vm.host.setting(&key) {
            entry = Some(EntryId::new(&*id));
        }
    }
    let title_text = |vm: &mut Vm| -> R<Option<Vec<Inline>>> {
        match t.get("title") {
            None | Some(Value::None) | Some(Value::Auto) => Ok(None),
            Some(Value::Str(s)) => Ok(Some(vec![Inline::Text(template(s, target).into())])),
            Some(f @ Value::Func(_)) => {
                let v = call1(vm, f, target, span)?;
                Ok(Some(to_inline(vm, v, span, "link title")?))
            }
            Some(other) => Ok(Some(to_inline(vm, other.clone(), span, "link title")?)),
        }
    };
    // Fact: link-ext(entry, scheme, target, url) (first pass only).
    if matches!(vm.pass, Pass::Facts) {
        let f = Fact::new(
            REL_LINK_EXT,
            [Term::Entry(vm.st.id.clone()), Term::str(&scheme), Term::str(target), Term::str(&url)],
        );
        vm.st.facts.push(f);
    }
    let inner = match entry {
        Some(id) => {
            let s = vm.span(span);
            if id != vm.st.id {
                vm.st.checks.push(crate::state::Check::Link { id: id.clone(), label: None, span: s });
                // A typed link to a reference is also a citation fact (the
                // reference's page lists it; no citation label is printed).
                if matches!(vm.pass, Pass::Facts) {
                    vm.st.deps.entry_infos.insert(id.clone());
                    if vm
                        .host
                        .entry_info(&id)
                        .is_some_and(|i| i.kind.as_ref().is_some_and(|k| k.as_str() == "reference"))
                    {
                        vm.st.facts.push(Fact::new("cites", [Term::Entry(vm.st.id.clone()), Term::Entry(id.clone())]));
                    }
                }
            }
            let body = match body {
                Some(b) => Some(b),
                None => match t.get("title") {
                    // An explicit title wins; otherwise the entry's title.
                    Some(Value::None) | None => None,
                    _ => title_text(vm)?,
                },
            };
            Inline::EntryLink { id, label: None, body }
        }
        None => match (body, given) {
            (Some(b), _) if url.is_empty() => Inline::Span { role: sym("link-ext-body"), attrs: vec![], body: b },
            (Some(b), _) => Inline::Link { url: url.clone(), body: b },
            (None, Some(g)) => Inline::Span { role: sym("link-ext-body"), attrs: vec![], body: g },
            (None, None) => {
                let b = title_text(vm)?.unwrap_or_else(|| vec![Inline::Text(target.into())]);
                if url.is_empty() {
                    Inline::Span { role: sym("link-ext-body"), attrs: vec![], body: b }
                } else {
                    Inline::Link { url: url.clone(), body: b }
                }
            }
        },
    };
    let mut attrs = vec![(sym("scheme"), scheme.clone())];
    if let Some(b) = t.get("badge").and_then(|b| ops::to_str(b).filter(|_| !matches!(b, Value::None))) {
        attrs.push((sym("badge"), b));
    }
    let mut out = Vec::new();
    if let Some(Value::Dict(st)) = t.get("style") {
        if let Some(c) = st.get("class").and_then(Value::as_str) {
            attrs.push((
                sym("class"),
                c.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ')).collect(),
            ));
        }
        if let Some(a) = st.get("accent").and_then(Value::as_str).filter(|a| safe_color(a)) {
            let css = format!(".helia-link-ext[data-scheme=\"{scheme}\"]{{--helia-link-accent:{a}}}");
            out.push(Inline::Span {
                role: sym("ext-style"),
                attrs: vec![(sym("source"), format!("link-{scheme}")), (sym("css"), css)],
                body: vec![],
            });
        }
    }
    attrs.push((sym("title"), format!("{scheme}:{target}")));
    out.push(inner);
    Ok(Inline::Span { role: sym("link-ext"), attrs, body: out })
}

/// A colour value safe to print in CSS: `#hex`, a name, or `rgb(..)`/`hsl(..)`
/// with numbers.
pub fn safe_color(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.to_ascii_lowercase().contains("url(")
        && !s.to_ascii_lowercase().contains("expression(")
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '#' | '(' | ')' | ',' | '.' | '%' | ' ' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schemes() {
        assert_eq!(split_scheme("doi:10.1/x"), Some(("doi", "10.1/x")));
        assert_eq!(split_scheme("a+b.c-d:x"), Some(("a+b.c-d", "x")));
        assert_eq!(split_scheme("1a:x"), None);
        assert_eq!(split_scheme("no scheme"), None);
        assert_eq!(split_scheme("Section 2: x"), None);
        assert_eq!(template("https://doi.org/{}", "10.1/x"), "https://doi.org/10.1/x");
        assert_eq!(template("mailto:", "a@b"), "mailto:a@b");
        assert!(safe_color("#226622") && safe_color("rgb(1, 2, 3)"));
        assert!(!safe_color("red;}body{x") && !safe_color("url(x)"));
        assert!(!safe_color("a;b") && !safe_color("a{b") && !safe_color("a<b"));
    }
}
