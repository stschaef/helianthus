//! Syntactic analysis of an open entry with `typst-syntax`: what is under
//! the cursor, completion contexts (tolerant of half-typed code), document
//! symbols, top-level definitions, imports and labels.

use std::ops::Range;

use typst_syntax::{LinkedNode, Side, SyntaxKind, SyntaxNode};

pub fn parse(text: &str) -> SyntaxNode {
    typst_syntax::parse(text)
}

/// How an entry is referred to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    /// `@id`, `@id:label` (or a local `@label`).
    At,
    /// `helia.link("id")`.
    Link,
    /// `helia.transclude("id")`.
    Transclude,
    /// `helia.backlinks("id")`.
    Backlinks,
    /// `helia.entry("id")`.
    Entry,
    /// `helia.cite("key")`.
    Cite,
    /// `#import "id": ..`.
    Import,
    /// `#include "id"`.
    Include,
    /// `link("url")` (a URL, possibly a typed link `scheme:target`).
    Url,
}

/// Something under the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    /// A reference to an entry. `target` is the text as written, without
    /// `@` or quotes; `range` is its byte range.
    Entry { target: String, range: Range<usize>, via: Via },
    /// A label definition `<name>` (`range` excludes the brackets).
    LabelDef { name: String, range: Range<usize> },
    /// A named argument of `helia.meta(..)`; `value` is the argument
    /// value's source text and range.
    MetaField { field: String, name_range: Range<usize>, value: Option<(String, Range<usize>)>, on_value: bool },
    /// An identifier.
    Ident { name: String, range: Range<usize> },
}

fn entry_func(callee: &str) -> Option<Via> {
    match helia_core::naming::namespace_member(callee) {
        Some("link") => Some(Via::Link),
        Some("transclude") => Some(Via::Transclude),
        Some("backlinks") => Some(Via::Backlinks),
        Some("entry") => Some(Via::Entry),
        Some("cite") => Some(Via::Cite),
        None if callee == "link" => Some(Via::Url),
        None if callee == "export" => Some(Via::Import),
        _ => None,
    }
}

fn text_of(n: &LinkedNode) -> String {
    n.get().full_text().to_string()
}

/// Is `args` the argument list of `helia.meta(..)` or `set document(..)`?
fn is_meta_args(args: &LinkedNode) -> bool {
    if args.kind() != SyntaxKind::Args {
        return false;
    }
    let Some(p) = args.parent() else { return false };
    match p.kind() {
        SyntaxKind::FuncCall => {
            p.children().next().is_some_and(|c| helia_core::naming::is_namespace_call(&text_of(&c), "meta"))
        }
        SyntaxKind::SetRule => p
            .children()
            .find(|c| !c.kind().is_trivia() && c.kind() != SyntaxKind::Set)
            .is_some_and(|c| text_of(&c) == "document"),
        _ => false,
    }
}

/// The value node of a `Named` argument.
fn named_value<'a>(named: &LinkedNode<'a>) -> Option<LinkedNode<'a>> {
    named.children().skip_while(|c| c.kind() != SyntaxKind::Colon).skip(1).find(|c| !c.kind().is_trivia())
}

fn named_name<'a>(named: &LinkedNode<'a>) -> Option<LinkedNode<'a>> {
    named.children().next().filter(|c| c.kind() == SyntaxKind::Ident)
}

/// Contents of a string literal token (quotes stripped, simple escapes).
pub fn str_contents(tok: &str) -> String {
    let s = tok.strip_prefix('"').unwrap_or(tok);
    let s = s.strip_suffix('"').unwrap_or(s);
    s.replace("\\\"", "\"").replace("\\\\", "\\")
}

enum StrCtx {
    Entry(Via),
    MetaValue { field: String, name_range: Range<usize> },
}

fn string_context(s: &LinkedNode) -> Option<StrCtx> {
    let parent = s.parent()?;
    match parent.kind() {
        SyntaxKind::ModuleImport => Some(StrCtx::Entry(Via::Import)),
        SyntaxKind::ModuleInclude => Some(StrCtx::Entry(Via::Include)),
        SyntaxKind::Args => {
            let call = parent.parent()?;
            if call.kind() != SyntaxKind::FuncCall {
                return None;
            }
            let via = entry_func(&text_of(&call.children().next()?))?;
            // Only the first positional argument names an entry.
            let first = parent
                .children()
                .find(|c| !c.kind().is_trivia() && !matches!(c.kind(), SyntaxKind::LeftParen | SyntaxKind::Error))?;
            (first.offset() == s.offset()).then_some(StrCtx::Entry(via))
        }
        SyntaxKind::Named => {
            let args = parent.parent()?;
            if !is_meta_args(args) {
                return None;
            }
            let name = named_name(parent)?;
            Some(StrCtx::MetaValue { field: text_of(&name), name_range: name.range() })
        }
        // An item of a list-valued field: `tags: ("a", "b")`, or a lone
        // item before its comma, `tags: ("a"`.
        SyntaxKind::Array | SyntaxKind::Parenthesized => {
            let named = parent.parent().filter(|n| n.kind() == SyntaxKind::Named)?;
            if !is_meta_args(named.parent()?) {
                return None;
            }
            let name = named_name(named)?;
            Some(StrCtx::MetaValue { field: text_of(&name), name_range: name.range() })
        }
        _ => None,
    }
}

/// The string items of the list-valued field `field` of this entry's
/// `helia.meta(..)` (its tags, say), as written.
pub fn meta_list_values(root: &SyntaxNode, field: &str) -> Vec<String> {
    fn walk(n: &LinkedNode, field: &str, out: &mut Vec<String>) {
        for c in n.children() {
            if c.kind() == SyntaxKind::Named
                && c.parent().is_some_and(is_meta_args)
                && named_name(&c).is_some_and(|i| text_of(&i) == field)
            {
                if let Some(v) = named_value(&c).filter(|v| v.kind() == SyntaxKind::Array) {
                    out.extend(
                        v.children().filter(|s| s.kind() == SyntaxKind::Str).map(|s| str_contents(&text_of(&s))),
                    );
                }
            } else {
                walk(&c, field, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&LinkedNode::new(root), field, &mut out);
    out
}

fn classify(leaf: &LinkedNode) -> Option<Hit> {
    let r = leaf.range();
    match leaf.kind() {
        SyntaxKind::RefMarker => {
            let t = text_of(leaf);
            return Some(Hit::Entry { target: t[1..].to_string(), range: r.start + 1..r.end, via: Via::At });
        }
        SyntaxKind::Label => {
            let t = text_of(leaf);
            let name = t.trim_start_matches('<').trim_end_matches('>').to_string();
            return Some(Hit::LabelDef { name, range: r.start + 1..r.end.saturating_sub(1).max(r.start + 1) });
        }
        SyntaxKind::Str => match string_context(leaf) {
            Some(StrCtx::Entry(via)) => {
                let t = text_of(leaf);
                let inner = r.start + 1..if t.len() >= 2 && t.ends_with('"') { r.end - 1 } else { r.end };
                return Some(Hit::Entry { target: str_contents(&t), range: inner, via });
            }
            Some(StrCtx::MetaValue { field, name_range }) => {
                return Some(Hit::MetaField { field, name_range, value: Some((text_of(leaf), r)), on_value: true });
            }
            None => {}
        },
        _ => {}
    }
    // Anywhere inside a named argument of helia.meta.
    let mut node = leaf.clone();
    while let Some(p) = node.parent().cloned() {
        if p.kind() == SyntaxKind::Named && p.parent().is_some_and(is_meta_args) {
            let name = named_name(&p)?;
            let value = named_value(&p).map(|v| (text_of(&v), v.range()));
            let on_value = leaf.offset() >= name.range().end;
            return Some(Hit::MetaField { field: text_of(&name), name_range: name.range(), value, on_value });
        }
        if matches!(p.kind(), SyntaxKind::Markup | SyntaxKind::Code | SyntaxKind::ContentBlock) {
            break;
        }
        node = p;
    }
    if leaf.kind() == SyntaxKind::Ident {
        return Some(Hit::Ident { name: text_of(leaf), range: r });
    }
    None
}

/// What is under the cursor at byte `offset`.
pub fn hit_at(root: &SyntaxNode, offset: usize) -> Option<Hit> {
    let ln = LinkedNode::new(root);
    for side in [Side::After, Side::Before] {
        if let Some(leaf) = ln.leaf_at(offset, side)
            && let Some(h) = classify(&leaf)
        {
            return Some(h);
        }
    }
    None
}

/// A completion context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CCtx {
    /// After `@`: replace `start..offset` with an ID (or `id:label`).
    Ref { prefix: String, start: usize },
    /// Inside the string argument of an entry function or import; `range`
    /// is the string's contents.
    EntryStr { via: Via, prefix: String, range: Range<usize> },
    /// A field name position of `helia.meta(..)`: replace `start..offset`.
    MetaName { prefix: String, start: usize, present: Vec<String> },
    /// A field value position; `quoted` when `range` is inside quotes.
    MetaValue { field: String, range: Range<usize>, quoted: bool },
}

fn is_ref_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/')
}

fn in_literal(leaf: &LinkedNode) -> bool {
    let mut n = Some(leaf.clone());
    while let Some(x) = n {
        if matches!(
            x.kind(),
            SyntaxKind::Raw
                | SyntaxKind::RawDelim
                | SyntaxKind::RawLang
                | SyntaxKind::RawTrimmed
                | SyntaxKind::LineComment
                | SyntaxKind::BlockComment
                | SyntaxKind::Str
                | SyntaxKind::Link
        ) {
            return true;
        }
        n = x.parent().cloned();
    }
    false
}

fn unescaped_quotes(s: &str) -> usize {
    let b = s.as_bytes();
    (0..b.len()).filter(|&i| b[i] == b'"' && (i == 0 || b[i - 1] != b'\\')).count()
}

/// The completion context at byte `offset` of `text` (`root` is its parse).
pub fn completion_ctx(text: &str, root: &SyntaxNode, offset: usize) -> Option<CCtx> {
    let lb = crate::text::line_before(text, offset);
    let in_str = unescaped_quotes(lb) % 2 == 1;
    let ln = LinkedNode::new(root);
    if !in_str {
        let tail: String = {
            let mut v: Vec<char> = lb.chars().rev().take_while(|&c| is_ref_char(c)).collect();
            v.reverse();
            v.into_iter().collect()
        };
        let at = lb.len() - tail.len();
        if lb[..at].ends_with('@') && lb[..at - 1].chars().last().is_none_or(|c| !c.is_alphanumeric() && c != '_') {
            let literal = ln.leaf_at(offset, Side::Before).is_some_and(|l| in_literal(&l));
            if !literal {
                return Some(CCtx::Ref { prefix: tail.clone(), start: offset - tail.len() });
            }
        }
        return meta_name_ctx(text, &ln, offset);
    }
    // Inside a string: use the parse when the string is closed on this
    // line, otherwise re-parse with the string closed at the cursor.
    let q = offset - (lb.len() - lb.rfind('"').expect("odd count") - 1);
    let orig = ln.leaf_at(offset, Side::Before).filter(|l| {
        l.kind() == SyntaxKind::Str
            && l.offset() + 1 == q
            && !text[l.range()].contains('\n')
            && text[l.range()].ends_with('"')
    });
    let (ctx, end) = match orig {
        Some(l) => (string_context(&l), l.range().end - 1),
        None => {
            // Close the string (and, failing that, the call) at the cursor.
            let ctx = ["\"", "\")"].iter().find_map(|close| {
                let patched = format!("{}{close}{}", &text[..offset], &text[offset..]);
                let proot = parse(&patched);
                let pln = LinkedNode::new(&proot);
                let l =
                    pln.leaf_at(offset, Side::Before).filter(|l| l.kind() == SyntaxKind::Str && l.offset() + 1 == q)?;
                string_context(&l)
            });
            (ctx, offset)
        }
    };
    let prefix = text[q..offset].to_string();
    match ctx? {
        StrCtx::Entry(via) => Some(CCtx::EntryStr { via, prefix, range: q..end }),
        StrCtx::MetaValue { field, .. } => Some(CCtx::MetaValue { field, range: q..end, quoted: true }),
    }
}

fn meta_name_ctx(text: &str, ln: &LinkedNode, offset: usize) -> Option<CCtx> {
    let leaf = ln.leaf_at(offset, Side::Before)?;
    let mut child = leaf.clone();
    let args = loop {
        let p = child.parent()?.clone();
        if is_meta_args(&p) {
            break p;
        }
        if matches!(p.kind(), SyntaxKind::Markup | SyntaxKind::ContentBlock | SyntaxKind::Code) {
            return None;
        }
        child = p;
    };
    let present: Vec<String> = args
        .children()
        .filter(|c| c.kind() == SyntaxKind::Named)
        .filter_map(|n| named_name(&n).map(|i| text_of(&i)))
        .collect();
    match child.kind() {
        SyntaxKind::Named => {
            let name = named_name(&child)?;
            if offset <= name.range().end {
                return Some(CCtx::MetaName {
                    prefix: text[name.offset()..offset].to_string(),
                    start: name.offset(),
                    present,
                });
            }
            let v = named_value(&child);
            if v.as_ref().is_none_or(|v| v.kind().is_error() || offset <= v.offset()) {
                return Some(CCtx::MetaValue { field: text_of(&name), range: offset..offset, quoted: false });
            }
            // Between the items of a list value: `tags: ("a", |)`.
            if let Some(v) = v
                && matches!(v.kind(), SyntaxKind::Array | SyntaxKind::Parenthesized)
                && v.offset() < offset
                && offset < v.range().end
            {
                return Some(CCtx::MetaValue { field: text_of(&name), range: offset..offset, quoted: false });
            }
            None
        }
        SyntaxKind::Ident => {
            Some(CCtx::MetaName { prefix: text[child.offset()..offset].to_string(), start: child.offset(), present })
        }
        SyntaxKind::LeftParen | SyntaxKind::Comma => {
            Some(CCtx::MetaName { prefix: String::new(), start: offset, present })
        }
        k if k.is_trivia() => {
            // `field: |`: the parser ends the `Named` at the colon.
            if let Some(prev) = child.prev_sibling()
                && prev.kind() == SyntaxKind::Named
                && named_value(&prev).is_none_or(|v| v.kind().is_error())
                && let Some(name) = named_name(&prev)
            {
                return Some(CCtx::MetaValue { field: text_of(&name), range: offset..offset, quoted: false });
            }
            Some(CCtx::MetaName { prefix: String::new(), start: offset, present })
        }
        _ => None,
    }
}

/// A literal reference to an entry that the compiler checks when it
/// evaluates the entry body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRef {
    pub target: String,
    pub via: Via,
    /// The span the compiler reports: the `@ref`, the call, the `#include`.
    pub range: Range<usize>,
}

/// Literal entry references evaluated with the body: `@ref`s in markup,
/// `helia.link`/`helia.transclude` calls with a string first argument,
/// and `#include "id"`. Function bodies, conditionals, loops and rules are
/// skipped (they may never run), so every reported reference is one the
/// compiler checks too.
pub fn link_refs(root: &SyntaxNode) -> Vec<LinkRef> {
    fn walk(n: &LinkedNode, out: &mut Vec<LinkRef>) {
        for c in n.children() {
            match c.kind() {
                SyntaxKind::LetBinding
                | SyntaxKind::Closure
                | SyntaxKind::Conditional
                | SyntaxKind::ForLoop
                | SyntaxKind::WhileLoop
                | SyntaxKind::ShowRule
                | SyntaxKind::SetRule
                | SyntaxKind::Raw
                | SyntaxKind::Equation
                | SyntaxKind::ModuleImport => {}
                SyntaxKind::Ref => {
                    if let Some(m) = c.children().find(|m| m.kind() == SyntaxKind::RefMarker) {
                        out.push(LinkRef { target: text_of(&m)[1..].to_string(), via: Via::At, range: c.range() });
                    }
                    walk(&c, out);
                }
                SyntaxKind::ModuleInclude => {
                    if let Some(s) = c.children().find(|s| s.kind() == SyntaxKind::Str) {
                        out.push(LinkRef { target: str_contents(&text_of(&s)), via: Via::Include, range: c.range() });
                    }
                }
                SyntaxKind::FuncCall => {
                    let via = c.children().next().and_then(|f| entry_func(&text_of(&f)));
                    if let Some(via @ (Via::Link | Via::Transclude)) = via
                        && let Some(args) = c.children().find(|a| a.kind() == SyntaxKind::Args)
                        && let Some(first) = args.children().find(|a| {
                            !a.kind().is_trivia() && !matches!(a.kind(), SyntaxKind::LeftParen | SyntaxKind::Error)
                        })
                        && first.kind() == SyntaxKind::Str
                    {
                        out.push(LinkRef { target: str_contents(&text_of(&first)), via, range: c.range() });
                    }
                    walk(&c, out);
                }
                _ => walk(&c, out),
            }
        }
    }
    let mut out = Vec::new();
    walk(&LinkedNode::new(root), &mut out);
    out
}

/// A top-level `let` definition.
#[derive(Clone, Debug)]
pub struct LetDef {
    pub name: String,
    /// Range of the defined identifier.
    pub range: Range<usize>,
    /// Range of the whole binding.
    pub full: Range<usize>,
    /// `name(params)` for functions, `name` otherwise.
    pub signature: String,
    /// Text of the `///` comments right above.
    pub doc: Option<String>,
    pub is_func: bool,
}

/// The top-level `let` bindings of an entry, in source order.
pub fn top_lets(root: &SyntaxNode) -> Vec<LetDef> {
    let ln = LinkedNode::new(root);
    let kids: Vec<LinkedNode> = ln.children().collect();
    let mut out = Vec::new();
    for (i, k) in kids.iter().enumerate() {
        if k.kind() != SyntaxKind::LetBinding {
            continue;
        }
        let start = if i > 0 && kids[i - 1].kind() == SyntaxKind::Hash { i - 1 } else { i };
        let doc = doc_above(&kids, start);
        let Some(pat) = k.children().find(|c| !c.kind().is_trivia() && c.kind() != SyntaxKind::Let) else { continue };
        match pat.kind() {
            SyntaxKind::Closure => {
                let Some(name) = pat.children().find(|c| c.kind() == SyntaxKind::Ident) else { continue };
                let params =
                    pat.children().find(|c| c.kind() == SyntaxKind::Params).map(|p| text_of(&p)).unwrap_or_default();
                out.push(LetDef {
                    name: text_of(&name),
                    range: name.range(),
                    full: k.range(),
                    signature: format!("{}{}", text_of(&name), params),
                    doc,
                    is_func: true,
                });
            }
            SyntaxKind::Ident => out.push(LetDef {
                name: text_of(&pat),
                range: pat.range(),
                full: k.range(),
                signature: text_of(&pat),
                doc,
                is_func: false,
            }),
            _ => {
                let mut idents = Vec::new();
                collect_kind(&pat, SyntaxKind::Ident, &mut idents);
                for id in idents {
                    out.push(LetDef {
                        name: text_of(&id),
                        range: id.range(),
                        full: k.range(),
                        signature: text_of(&id),
                        doc: doc.clone(),
                        is_func: false,
                    });
                }
            }
        }
    }
    out
}

fn doc_above(kids: &[LinkedNode], mut i: usize) -> Option<String> {
    let mut lines = Vec::new();
    while i >= 2 {
        let sp = &kids[i - 1];
        let c = &kids[i - 2];
        if sp.kind() != SyntaxKind::Space
            || text_of(sp).matches('\n').count() > 1
            || c.kind() != SyntaxKind::LineComment
        {
            break;
        }
        let t = text_of(c);
        let Some(body) = t.strip_prefix("///") else { break };
        lines.push(body.strip_prefix(' ').unwrap_or(body).to_string());
        i -= 2;
    }
    lines.reverse();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn collect_kind<'a>(n: &LinkedNode<'a>, kind: SyntaxKind, out: &mut Vec<LinkedNode<'a>>) {
    if n.kind() == kind {
        out.push(n.clone());
    }
    for c in n.children() {
        collect_kind(&c, kind, out);
    }
}

/// Labels defined in the markup of an entry: `(name, range of the name)`.
pub fn labels(root: &SyntaxNode) -> Vec<(String, Range<usize>)> {
    let mut out = Vec::new();
    markup_labels(&LinkedNode::new(root), &mut out);
    out
}

fn markup_labels(n: &LinkedNode, out: &mut Vec<(String, Range<usize>)>) {
    for c in n.children() {
        match c.kind() {
            SyntaxKind::Label => {
                if let Some(Hit::LabelDef { name, range }) = classify(&c) {
                    out.push((name, range));
                }
            }
            SyntaxKind::Markup
            | SyntaxKind::Heading
            | SyntaxKind::ListItem
            | SyntaxKind::EnumItem
            | SyntaxKind::TermItem
            | SyntaxKind::Strong
            | SyntaxKind::Emph => markup_labels(&c, out),
            _ => {}
        }
    }
}

/// An `#import` of an entry.
#[derive(Clone, Debug)]
pub struct Import {
    pub target: String,
    /// `(local name, exported name, range of the local name)`.
    pub items: Vec<(String, String, Range<usize>)>,
    pub star: bool,
    /// `#export("id", ..)`: its names are also exported.
    pub export: bool,
}

/// `#export("id", "a", ..)` calls: the entry, and each name with the range of
/// its string (`star` when no names are given).
fn export_calls(root: &SyntaxNode, out: &mut Vec<Import>) {
    let mut calls = Vec::new();
    collect_kind(&LinkedNode::new(root), SyntaxKind::FuncCall, &mut calls);
    for c in calls {
        if c.children().next().map(|f| text_of(&f)).as_deref() != Some("export") {
            continue;
        }
        let Some(args) = c.children().find(|a| a.kind() == SyntaxKind::Args) else { continue };
        let mut strs = args.children().filter(|a| a.kind() == SyntaxKind::Str);
        let Some(first) = strs.next() else { continue };
        let items: Vec<_> = strs
            .map(|s| {
                let n = str_contents(&text_of(&s));
                (n.clone(), n, s.range())
            })
            .collect();
        out.push(Import { target: str_contents(&text_of(&first)), star: items.is_empty(), items, export: true });
    }
}

pub fn imports(root: &SyntaxNode) -> Vec<Import> {
    let mut nodes = Vec::new();
    collect_kind(&LinkedNode::new(root), SyntaxKind::ModuleImport, &mut nodes);
    let mut out = Vec::new();
    for m in nodes {
        let Some(s) = m.children().find(|c| c.kind() == SyntaxKind::Str) else { continue };
        let mut imp = Import { target: str_contents(&text_of(&s)), items: vec![], star: false, export: false };
        for c in m.children() {
            match c.kind() {
                SyntaxKind::Star => imp.star = true,
                SyntaxKind::ImportItems => {
                    for it in c.children() {
                        match it.kind() {
                            SyntaxKind::ImportItemPath => {
                                if let Some(id) = it.children().rfind(|x| x.kind() == SyntaxKind::Ident) {
                                    imp.items.push((text_of(&id), text_of(&id), id.range()));
                                }
                            }
                            SyntaxKind::RenamedImportItem => {
                                let orig = it
                                    .children()
                                    .find(|x| x.kind() == SyntaxKind::ImportItemPath)
                                    .and_then(|p| p.children().rfind(|x| x.kind() == SyntaxKind::Ident));
                                let new = it.children().rfind(|x| x.kind() == SyntaxKind::Ident);
                                if let (Some(o), Some(n)) = (orig, new) {
                                    imp.items.push((text_of(&n), text_of(&o), n.range()));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        out.push(imp);
    }
    export_calls(root, &mut out);
    out
}

/// Names applied with `#show: name` at the top level.
pub fn shown_names(root: &SyntaxNode) -> Vec<String> {
    LinkedNode::new(root)
        .children()
        .filter(|c| c.kind() == SyntaxKind::ShowRule)
        .filter_map(|s| {
            let kids: Vec<_> = s.children().filter(|c| !c.kind().is_trivia()).collect();
            // `show` `:` expr (no selector)
            (kids.len() == 3 && kids[1].kind() == SyntaxKind::Colon && kids[2].kind() == SyntaxKind::Ident)
                .then(|| text_of(&kids[2]))
        })
        .collect()
}

/// A document symbol.
#[derive(Clone, Debug)]
pub struct Sym {
    pub name: String,
    pub kind: SymKind,
    pub range: Range<usize>,
    pub selection: Range<usize>,
    pub children: Vec<Sym>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymKind {
    Heading(usize),
    Label,
    Function,
    Variable,
}

/// Headings nested by level, with labels and top-level definitions under
/// the heading whose section contains them.
pub fn symbols(root: &SyntaxNode) -> Vec<Sym> {
    let len = root.len();
    let mut items: Vec<Sym> = Vec::new();
    for h in LinkedNode::new(root).children().filter(|c| c.kind() == SyntaxKind::Heading) {
        let level =
            h.children().find(|c| c.kind() == SyntaxKind::HeadingMarker).map(|m| text_of(&m).len()).unwrap_or(1);
        let body = h.children().find(|c| c.kind() == SyntaxKind::Markup);
        let name = body.as_ref().map(|b| text_of(b).trim().to_string()).unwrap_or_default();
        let sel = body.map(|b| b.range()).unwrap_or(h.range());
        items.push(Sym { name, kind: SymKind::Heading(level), range: h.range(), selection: sel, children: vec![] });
    }
    for (name, r) in labels(root) {
        items.push(Sym { name, kind: SymKind::Label, range: r.start - 1..r.end + 1, selection: r, children: vec![] });
    }
    for d in top_lets(root) {
        let kind = if d.is_func { SymKind::Function } else { SymKind::Variable };
        items.push(Sym { name: d.name, kind, range: d.full, selection: d.range, children: vec![] });
    }
    items.sort_by_key(|s| (s.range.start, !matches!(s.kind, SymKind::Heading(_))));

    fn close(stack: &mut Vec<(usize, Sym)>, out: &mut Vec<Sym>, end: usize) {
        let (_, mut s) = stack.pop().expect("non-empty");
        s.range.end = s.range.end.max(end);
        match stack.last_mut() {
            Some((_, p)) => p.children.push(s),
            None => out.push(s),
        }
    }
    let mut out = Vec::new();
    let mut stack: Vec<(usize, Sym)> = Vec::new();
    for s in items {
        match s.kind {
            SymKind::Heading(level) => {
                while stack.last().is_some_and(|(l, _)| *l >= level) {
                    close(&mut stack, &mut out, s.range.start);
                }
                stack.push((level, s));
            }
            _ => match stack.last_mut() {
                Some((_, p)) => p.children.push(s),
                None => out.push(s),
            },
        }
    }
    while !stack.is_empty() {
        close(&mut stack, &mut out, len);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(src: &str) -> Option<CCtx> {
        let off = src.find('|').unwrap();
        let text = src.replacen('|', "", 1);
        completion_ctx(&text, &parse(&text), off)
    }

    #[test]
    fn completion_contexts() {
        assert_eq!(ctx("See @|"), Some(CCtx::Ref { prefix: "".into(), start: 5 }));
        assert_eq!(ctx("See @min-0|"), Some(CCtx::Ref { prefix: "min-0".into(), start: 5 }));
        assert_eq!(ctx("mail a@b|"), None);
        assert_eq!(ctx("```\n@|\n```"), None);
        assert!(
            matches!(ctx("#helia.link(\"mi|"), Some(CCtx::EntryStr { via: Via::Link, ref prefix, .. }) if prefix == "mi")
        );
        assert!(matches!(
            ctx("#helia.transclude(\"mi|n\")\nmore"),
            Some(CCtx::EntryStr { via: Via::Transclude, ref prefix, ref range }) if prefix == "mi" && *range == (19..22)
        ));
        assert!(matches!(ctx("#import \"|\": x"), Some(CCtx::EntryStr { via: Via::Import, .. })));
        assert!(matches!(ctx("#include \"m|"), Some(CCtx::EntryStr { via: Via::Include, .. })));
        assert!(ctx("#helia.link(\"a\", \"|\")").is_none());
        assert!(matches!(
            ctx("#helia.meta(title: [x], sta|)"),
            Some(CCtx::MetaName { ref prefix, ref present, .. }) if prefix == "sta" && present == &["title"]
        ));
        assert!(
            matches!(ctx("#helia.meta(title: [x], |)"), Some(CCtx::MetaName { ref prefix, .. }) if prefix.is_empty())
        );
        assert!(matches!(ctx("#helia.meta(\n  |\n)"), Some(CCtx::MetaName { .. })));
        assert!(matches!(
            ctx("#helia.meta(status: \"pe|\")"),
            Some(CCtx::MetaValue { ref field, quoted: true, .. }) if field == "status"
        ));
        assert!(matches!(
            ctx("#helia.meta(status: \"pe|\n= Heading"),
            Some(CCtx::MetaValue { ref field, quoted: true, .. }) if field == "status"
        ));
        assert!(matches!(ctx("#helia.meta(status: |)"), Some(CCtx::MetaValue { quoted: false, .. })));
        // Items of a list-valued field, quoted or not, closed or half-typed.
        assert!(matches!(
            ctx("#helia.meta(tags: (\"a\", \"pa|\"))"),
            Some(CCtx::MetaValue { ref field, quoted: true, .. }) if field == "tags"
        ));
        assert!(matches!(
            ctx("#helia.meta(\n  tags: (\"pa|\n  date: \"2026\",\n)\n\nBody"),
            Some(CCtx::MetaValue { ref field, quoted: true, .. }) if field == "tags"
        ));
        assert!(matches!(
            ctx("#helia.meta(tags: (\"a\", |))"),
            Some(CCtx::MetaValue { ref field, quoted: false, .. }) if field == "tags"
        ));
        assert!(matches!(
            ctx("#helia.meta(tags: (|))"),
            Some(CCtx::MetaValue { ref field, quoted: false, .. }) if field == "tags"
        ));
        assert_eq!(meta_list_values(&parse("#helia.meta(title: [x], tags: (\"a\", \"b-c\"))"), "tags"), ["a", "b-c"]);
        // `forest.*`, the deprecated alias, gives the same contexts.
        assert!(
            matches!(ctx("#forest.link(\"mi|"), Some(CCtx::EntryStr { via: Via::Link, ref prefix, .. }) if prefix == "mi")
        );
        assert!(matches!(ctx("#forest.meta(title: [x], |)"), Some(CCtx::MetaName { .. })));
        assert_eq!(ctx("#foo(sta|)"), None);
    }

    #[test]
    fn hits() {
        let t = "#import \"min-0003\": greet\n#helia.meta(status: \"done\")\nSee @min-0002:intro <lab> #greet(1)";
        let r = parse(t);
        let h = hit_at(&r, t.find("0003").unwrap()).unwrap();
        assert!(matches!(h, Hit::Entry { ref target, via: Via::Import, .. } if target == "min-0003"));
        let h = hit_at(&r, t.find("intro").unwrap()).unwrap();
        assert!(matches!(h, Hit::Entry { ref target, via: Via::At, .. } if target == "min-0002:intro"));
        let h = hit_at(&r, t.find("done").unwrap()).unwrap();
        assert!(matches!(h, Hit::MetaField { ref field, on_value: true, .. } if field == "status"));
        let h = hit_at(&r, t.find("status").unwrap()).unwrap();
        assert!(matches!(h, Hit::MetaField { on_value: false, .. }));
        let h = hit_at(&r, t.find("lab").unwrap()).unwrap();
        assert!(matches!(h, Hit::LabelDef { ref name, .. } if name == "lab"));
        let h = hit_at(&r, t.rfind("greet").unwrap() + 1).unwrap();
        assert!(matches!(h, Hit::Ident { ref name, .. } if name == "greet"));
    }

    #[test]
    fn structure() {
        let t = "#import \"a\": x, y as z\n#show: todo\n/// Greets.\n/// Twice.\n#let greet(name) = [Hi]\n= One <one>\n#let v = 1\n== Two\n= Three\n";
        let r = parse(t);
        let lets = top_lets(&r);
        assert_eq!(lets[0].signature, "greet(name)");
        assert_eq!(lets[0].doc.as_deref(), Some("Greets.\nTwice."));
        assert!(!lets[1].is_func);
        let imps = imports(&r);
        assert_eq!(imps[0].target, "a");
        assert_eq!(
            imps[0].items.iter().map(|i| (i.0.as_str(), i.1.as_str())).collect::<Vec<_>>(),
            [("x", "x"), ("z", "y")]
        );
        assert_eq!(shown_names(&r), ["todo"]);
        let syms = symbols(&r);
        let names: Vec<&str> = syms.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["greet", "One", "Three"]);
        let one: Vec<&str> = syms[1].children.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(one, ["one", "v", "Two"]);
    }
}
