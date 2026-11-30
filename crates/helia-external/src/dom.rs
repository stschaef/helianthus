//! HTML parsing (html5ever) and a CSS selector subset over the DOM.
//!
//! Supported selectors: type (`div`), universal (`*`), `#id`, `.class`,
//! attribute (`[attr]`, `[attr=v]`, `[attr~=v]`, `[attr^=v]`, `[attr$=v]`,
//! `[attr*=v]`), compounds of these (`div.toc#x[role=note]`), the
//! descendant (space) and child (`>`) combinators, and comma-separated
//! lists. Pseudo-classes are rejected with an error naming them.

use std::rc::Rc;

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom, SerializableHandle};

/// Parse an HTML document.
pub fn parse(html: &str) -> RcDom {
    parse_document(RcDom::default(), ParseOpts::default())
        .from_utf8()
        .read_from(&mut html.as_bytes())
        .unwrap_or_default()
}

/// Local (lowercase) tag name of an element.
pub fn tag(n: &Handle) -> Option<&str> {
    match &n.data {
        NodeData::Element { name, .. } => Some(&name.local),
        _ => None,
    }
}

/// Namespace URL of an element.
pub fn ns(n: &Handle) -> Option<String> {
    match &n.data {
        NodeData::Element { name, .. } => Some(name.ns.to_string()),
        _ => None,
    }
}

pub fn attr(n: &Handle, name: &str) -> Option<String> {
    match &n.data {
        NodeData::Element { attrs, .. } => {
            attrs.borrow().iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string())
        }
        _ => None,
    }
}

pub fn classes(n: &Handle) -> Vec<String> {
    attr(n, "class").map(|c| c.split_whitespace().map(str::to_string).collect()).unwrap_or_default()
}

pub fn has_class(n: &Handle, c: &str) -> bool {
    classes(n).iter().any(|x| x == c)
}

pub fn children(n: &Handle) -> Vec<Handle> {
    n.children.borrow().clone()
}

pub fn parent(n: &Handle) -> Option<Handle> {
    let p = n.parent.take();
    let r = p.as_ref().and_then(|w| w.upgrade());
    n.parent.set(p);
    r
}

/// Concatenated text of a subtree.
pub fn text(n: &Handle) -> String {
    let mut s = String::new();
    text_into(n, &mut s);
    s
}

fn text_into(n: &Handle, out: &mut String) {
    match &n.data {
        NodeData::Text { contents } => out.push_str(&contents.borrow()),
        NodeData::Element { name, .. } if matches!(&*name.local, "script" | "style") => {}
        _ => {
            for c in n.children.borrow().iter() {
                text_into(c, out);
            }
        }
    }
}

/// Collapse whitespace runs to single spaces and trim.
pub fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Serialize an element (outer HTML).
pub fn outer_html(n: &Handle) -> String {
    let mut out = Vec::new();
    let h: SerializableHandle = n.clone().into();
    let _ = html5ever::serialize(
        &mut out,
        &h,
        html5ever::serialize::SerializeOpts {
            traversal_scope: html5ever::serialize::TraversalScope::IncludeNode,
            ..Default::default()
        },
    );
    String::from_utf8_lossy(&out).into_owned()
}

/// Detach a node from its parent.
pub fn detach(n: &Handle) {
    if let Some(p) = parent(n) {
        p.children.borrow_mut().retain(|c| !Rc::ptr_eq(c, n));
    }
    n.parent.set(None);
}

/// Every element of a subtree in document order (including `root`).
pub fn descendants(root: &Handle) -> Vec<Handle> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(n) = stack.pop() {
        if matches!(n.data, NodeData::Element { .. }) {
            out.push(n.clone());
        }
        let cs = n.children.borrow();
        for c in cs.iter().rev() {
            stack.push(c.clone());
        }
    }
    out
}

/// The first element with a given tag.
pub fn find_tag(root: &Handle, t: &str) -> Option<Handle> {
    descendants(root).into_iter().find(|n| tag(n) == Some(t))
}

// ------------------------------------------------------------------ selectors

#[derive(Clone, Debug, PartialEq)]
enum AttrOp {
    Exists,
    Eq(String),
    Word(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Compound {
    tag: Option<String>,
    id: Option<String>,
    classes: Vec<String>,
    attrs: Vec<(String, AttrOp)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Comb {
    Descendant,
    Child,
}

/// A parsed selector list.
#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// Each alternative: compounds left to right with the combinator
    /// *before* each (the first one's is ignored).
    alts: Vec<Vec<(Comb, Compound)>>,
}

impl Selector {
    pub fn parse(s: &str) -> Result<Selector, String> {
        let mut alts = Vec::new();
        for alt in split_top(s, ',') {
            let alt = alt.trim();
            if alt.is_empty() {
                return Err(format!("empty selector in `{s}`"));
            }
            alts.push(parse_complex(alt)?);
        }
        if alts.is_empty() {
            return Err("empty selector".into());
        }
        Ok(Selector { alts })
    }

    pub fn matches(&self, n: &Handle) -> bool {
        self.alts.iter().any(|a| match_complex(a, n))
    }

    /// Matching elements under `root` (inclusive), document order.
    pub fn select(&self, root: &Handle) -> Vec<Handle> {
        descendants(root).into_iter().filter(|n| self.matches(n)).collect()
    }

    pub fn first(&self, root: &Handle) -> Option<Handle> {
        descendants(root).into_iter().find(|n| self.matches(n))
    }
}

fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[' | '(') => depth += 1,
            (None, ']' | ')') => depth -= 1,
            (None, c) if c == sep && depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        out.last_mut().unwrap().push(c);
    }
    out
}

fn parse_complex(s: &str) -> Result<Vec<(Comb, Compound)>, String> {
    let mut out = Vec::new();
    let mut comb = Comb::Descendant;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '>' {
            comb = Comb::Child;
            i += 1;
            continue;
        }
        if c == '+' || c == '~' {
            return Err(format!("sibling combinator `{c}` is not supported in `{s}`"));
        }
        // A compound runs until whitespace or '>' outside brackets.
        let start = i;
        let mut depth = 0;
        while i < chars.len() {
            let d = chars[i];
            if d == '[' {
                depth += 1;
            } else if d == ']' {
                depth -= 1;
            } else if depth == 0 && (d.is_whitespace() || d == '>') {
                break;
            }
            i += 1;
        }
        let text: String = chars[start..i].iter().collect();
        out.push((comb, parse_compound(&text)?));
        comb = Comb::Descendant;
    }
    if out.is_empty() {
        return Err(format!("empty selector `{s}`"));
    }
    Ok(out)
}

fn ident_end(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && (chars[i].is_alphanumeric() || matches!(chars[i], '-' | '_' | '\\')) {
        i += 1;
    }
    i
}

fn parse_compound(s: &str) -> Result<Compound, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut c = Compound::default();
    let mut i = 0;
    if i < chars.len() && chars[i] == '*' {
        i += 1;
    } else if i < chars.len() && (chars[i].is_alphabetic()) {
        let e = ident_end(&chars, i);
        c.tag = Some(chars[i..e].iter().collect::<String>().to_ascii_lowercase());
        i = e;
    }
    while i < chars.len() {
        match chars[i] {
            '#' => {
                let e = ident_end(&chars, i + 1);
                c.id = Some(chars[i + 1..e].iter().collect());
                i = e;
            }
            '.' => {
                let e = ident_end(&chars, i + 1);
                c.classes.push(chars[i + 1..e].iter().collect());
                i = e;
            }
            '[' => {
                let close = chars[i..].iter().position(|&x| x == ']').map(|p| p + i).ok_or("unclosed `[`")?;
                let inner: String = chars[i + 1..close].iter().collect();
                let (name, op) = parse_attr(&inner)?;
                c.attrs.push((name, op));
                i = close + 1;
            }
            ':' => {
                let rest: String = chars[i..].iter().collect();
                return Err(format!("pseudo-class `{rest}` is not supported"));
            }
            other => return Err(format!("unexpected `{other}` in selector `{s}`")),
        }
    }
    Ok(c)
}

fn parse_attr(s: &str) -> Result<(String, AttrOp), String> {
    let unq = |v: &str| v.trim().trim_matches(['"', '\'']).to_string();
    for (op, mk) in [
        ("~=", AttrOp::Word as fn(String) -> AttrOp),
        ("^=", AttrOp::Prefix),
        ("$=", AttrOp::Suffix),
        ("*=", AttrOp::Contains),
        ("=", AttrOp::Eq),
    ] {
        if let Some((n, v)) = s.split_once(op) {
            return Ok((n.trim().to_ascii_lowercase(), mk(unq(v))));
        }
    }
    if s.trim().is_empty() {
        return Err("empty attribute selector".into());
    }
    Ok((s.trim().to_ascii_lowercase(), AttrOp::Exists))
}

fn match_compound(c: &Compound, n: &Handle) -> bool {
    let Some(t) = tag(n) else { return false };
    if let Some(ct) = &c.tag
        && ct != t
    {
        return false;
    }
    if let Some(id) = &c.id
        && attr(n, "id").as_deref() != Some(id.as_str())
    {
        return false;
    }
    if !c.classes.is_empty() {
        let cl = classes(n);
        if !c.classes.iter().all(|x| cl.contains(x)) {
            return false;
        }
    }
    for (name, op) in &c.attrs {
        let Some(v) = attr(n, name) else { return false };
        let ok = match op {
            AttrOp::Exists => true,
            AttrOp::Eq(x) => &v == x,
            AttrOp::Word(x) => v.split_whitespace().any(|w| w == x),
            AttrOp::Prefix(x) => v.starts_with(x.as_str()),
            AttrOp::Suffix(x) => v.ends_with(x.as_str()),
            AttrOp::Contains(x) => v.contains(x.as_str()),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn match_complex(parts: &[(Comb, Compound)], n: &Handle) -> bool {
    let Some(((comb, last), rest)) = parts.split_last() else { return false };
    if !match_compound(last, n) {
        return false;
    }
    if rest.is_empty() {
        return true;
    }
    let _ = comb;
    // The combinator between rest.last() and `last` is `last`'s.
    match parts.last().unwrap().0 {
        Comb::Child => parent(n).is_some_and(|p| match_complex(rest, &p)),
        Comb::Descendant => {
            let mut cur = parent(n);
            while let Some(p) = cur {
                if match_complex(rest, &p) {
                    return true;
                }
                cur = parent(&p);
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selectors() {
        let dom = parse(
            r#"<html><body><div id="a" class="x y"><p class="note">one</p><ul><li><p>two</p></li></ul></div><p data-k="v w">three</p></body></html>"#,
        );
        let root = dom.document.clone();
        let t = |s: &str| Selector::parse(s).unwrap().select(&root).iter().map(text).collect::<Vec<_>>();
        assert_eq!(t("#a > p"), vec!["one"]);
        assert_eq!(t("#a p"), vec!["one", "two"]);
        assert_eq!(t("div.x.y p.note"), vec!["one"]);
        assert_eq!(t("[data-k~=w]"), vec!["three"]);
        assert_eq!(t("li > p, [data-k^=v]"), vec!["two", "three"]);
        assert!(Selector::parse("a:hover").is_err());
        assert!(Selector::parse("a + b").is_err());
    }
}
