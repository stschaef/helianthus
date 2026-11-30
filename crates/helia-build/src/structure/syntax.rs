//! Syntax-tree queries and rewrites for structure edits. Everything here is
//! a pure function of source text: headings and their sections, labels,
//! references, imports, transclusion calls, heading shifts and reference
//! rewrites. Offsets are UTF-8 byte offsets; rewrites splice only the
//! nodes they change, so comments and spacing elsewhere are kept.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use typst_syntax::ast::{self, AstNode};
use typst_syntax::{LinkedNode, SyntaxKind};

/// A heading node.
#[derive(Clone, Debug)]
pub struct Heading {
    /// Byte range of the heading node (`== Title <lbl>`).
    pub node: Range<usize>,
    /// Start of the heading's line.
    pub line_start: usize,
    /// Just after the newline ending the heading's line (or EOF).
    pub line_end: usize,
    /// Whether the line ended with a newline.
    pub has_newline: bool,
    pub level: usize,
    pub marker: Range<usize>,
    /// Title markup (heading body without the trailing label, comments and
    /// spaces).
    pub title: Range<usize>,
    pub label: Option<String>,
    /// Directly in the root markup (a section boundary).
    pub top: bool,
}

/// A top-level heading with its section.
#[derive(Clone, Debug)]
pub struct Section {
    pub heading: Heading,
    /// From the heading's line start up to the next heading of the same or
    /// a higher level (or EOF).
    pub range: Range<usize>,
    /// End of the section's last non-blank line (the trailing blank lines
    /// stay where they are).
    pub body_end: usize,
}

fn line_start(src: &str, off: usize) -> usize {
    src[..off].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

/// End of the line containing `off`: `(just past the newline, had newline)`.
fn line_end(src: &str, off: usize) -> (usize, bool) {
    match src[off..].find('\n') {
        Some(i) => (off + i + 1, true),
        None => (src.len(), false),
    }
}

fn walk<'a>(n: &LinkedNode<'a>, f: &mut dyn FnMut(&LinkedNode<'a>) -> bool) {
    if !f(n) {
        return;
    }
    for c in n.children() {
        walk(&c, f);
    }
}

fn heading_of(src: &str, n: &LinkedNode, top: bool) -> Heading {
    let node = n.range();
    let mut marker = node.start..node.start;
    let mut title = node.end..node.end;
    let mut label = None;
    for c in n.children() {
        match c.kind() {
            SyntaxKind::HeadingMarker => marker = c.range(),
            SyntaxKind::Markup => {
                let kids: Vec<LinkedNode> = c.children().collect();
                let first = kids.iter().position(|k| !matches!(k.kind(), SyntaxKind::Space));
                let last = kids.iter().rposition(|k| {
                    !matches!(
                        k.kind(),
                        SyntaxKind::Space | SyntaxKind::Label | SyntaxKind::LineComment | SyntaxKind::BlockComment
                    )
                });
                if let (Some(a), Some(b)) = (first, last)
                    && a <= b
                {
                    title = kids[a].offset()..kids[b].range().end;
                } else {
                    title = c.offset()..c.offset();
                }
                for k in &kids {
                    if k.kind() == SyntaxKind::Label {
                        label = Some(label_name(k.get().leaf_text()));
                    }
                }
            }
            _ => {}
        }
    }
    if label.is_none()
        && let Some(sib) = n.next_sibling()
        && sib.kind() == SyntaxKind::Label
        && !src[node.end..sib.offset()].contains('\n')
    {
        label = Some(label_name(sib.get().leaf_text()));
    }
    let ls = line_start(src, node.start);
    let (le, nl) = line_end(src, node.end.min(src.len()).max(node.start));
    let level = src[marker.clone()].chars().filter(|c| *c == '=').count().max(1);
    Heading { node, line_start: ls, line_end: le, has_newline: nl, level, marker, title, label, top }
}

fn label_name(t: &str) -> String {
    t.trim_start_matches('<').trim_end_matches('>').to_string()
}

/// Every heading of the source (top-level ones and those nested in content
/// blocks), in order.
pub fn headings(src: &str) -> Vec<Heading> {
    let root = typst_syntax::parse(src);
    let ln = LinkedNode::new(&root);
    let mut out = Vec::new();
    walk(&ln, &mut |n| {
        if n.kind() == SyntaxKind::Heading {
            let top = n.parent().is_some_and(|p| p.parent().is_none());
            out.push(heading_of(src, n, top));
        }
        true
    });
    out
}

/// The sections of the top-level headings, in order.
pub fn sections(src: &str) -> Vec<Section> {
    let hs: Vec<Heading> = headings(src).into_iter().filter(|h| h.top).collect();
    let mut out = Vec::new();
    for (i, h) in hs.iter().enumerate() {
        let end = hs[i + 1..].iter().find(|n| n.level <= h.level).map(|n| n.line_start).unwrap_or(src.len());
        let text = &src[h.line_start..end];
        let body_end = match text.char_indices().rev().find(|(_, c)| !c.is_whitespace()) {
            Some((k, _)) => {
                let k = h.line_start + k;
                line_end(src, k).0.min(end)
            }
            None => h.line_end.min(end),
        };
        out.push(Section { heading: h.clone(), range: h.line_start..end, body_end: body_end.max(h.line_end.min(end)) });
    }
    out
}

/// The level a transclusion takes without `level:`: helia renders it one
/// below the enclosing transclusion depth (`helia_core::expand`), which is 1
/// in the entry's own markup, whatever headings precede it.
pub const NATURAL_LEVEL: usize = 1;

/// Label definitions `<name>` (name, range of the node).
pub fn labels(src: &str) -> Vec<(String, Range<usize>)> {
    let root = typst_syntax::parse(src);
    let mut out = Vec::new();
    walk(&LinkedNode::new(&root), &mut |n| {
        if n.kind() == SyntaxKind::Label {
            out.push((label_name(n.get().leaf_text()), n.range()));
        }
        true
    });
    out
}

/// A reference target: `@target` or a string literal naming an entry in
/// `helia.link(..)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefSite {
    pub target: String,
    /// Range of the target text (after `@`, or inside the quotes).
    pub range: Range<usize>,
    /// A `helia.link("..")` string (only simple strings without escapes).
    pub is_str: bool,
}

fn callee_text(call: &LinkedNode) -> Option<String> {
    let c = call.get().cast::<ast::FuncCall>()?;
    Some(c.callee().to_untyped().full_text().to_string())
}

/// References `@target` and `helia.link("target")` strings.
pub fn refs(src: &str) -> Vec<RefSite> {
    let root = typst_syntax::parse(src);
    let mut out = Vec::new();
    walk(&LinkedNode::new(&root), &mut |n| {
        match n.kind() {
            SyntaxKind::RefMarker => {
                let r = n.range();
                out.push(RefSite {
                    target: n.get().leaf_text()[1..].to_string(),
                    range: r.start + 1..r.end,
                    is_str: false,
                });
            }
            SyntaxKind::Str => {
                let t = n.get().leaf_text();
                if let Some(args) = n.parent()
                    && args.kind() == SyntaxKind::Args
                    && let Some(call) = args.parent()
                    && callee_text(call).is_some_and(|t| helia_core::naming::is_namespace_call(&t, "link"))
                    && t.len() >= 2
                    && !t.contains('\\')
                {
                    let r = n.range();
                    out.push(RefSite {
                        target: t[1..t.len() - 1].to_string(),
                        range: r.start + 1..r.end - 1,
                        is_str: true,
                    });
                }
            }
            _ => {}
        }
        true
    });
    out
}

/// Apply non-overlapping replacements.
pub fn splice(src: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(src.len());
    let mut pos = 0;
    for (r, t) in edits {
        if r.start < pos {
            continue;
        }
        out.push_str(&src[pos..r.start]);
        out.push_str(&t);
        pos = r.end;
    }
    out.push_str(&src[pos..]);
    out
}

/// Rewrite reference targets: `f(target)` returns the new target. Returns
/// the text and the `(old, new, byte offset)` of each change.
pub fn rewrite_refs(src: &str, mut f: impl FnMut(&str) -> Option<String>) -> (String, Vec<(String, String, usize)>) {
    let mut edits = Vec::new();
    let mut log = Vec::new();
    for r in refs(src) {
        if let Some(new) = f(&r.target)
            && new != r.target
        {
            log.push((r.target.clone(), new.clone(), r.range.start));
            edits.push((r.range, new));
        }
    }
    (splice(src, edits), log)
}

/// Shift every heading by `delta` levels (clamped to 1..=6... no upper
/// clamp: typst has none). Only the markers are rewritten.
pub fn shift_headings(src: &str, delta: i64) -> String {
    if delta == 0 {
        return src.to_string();
    }
    let edits = headings(src)
        .into_iter()
        .map(|h| {
            let n = (h.level as i64 + delta).max(1) as usize;
            (h.marker, "=".repeat(n))
        })
        .collect();
    splice(src, edits)
}

/// One `#import` line.
#[derive(Clone, Debug)]
pub struct Import {
    /// The whole line (start of line to just past its newline).
    pub line: Range<usize>,
    /// Source text of the module expression (`"min-0003"`).
    pub source: String,
    /// `(item text, bound name)`; empty for a glob or a bare import.
    pub items: Vec<(String, String)>,
    pub glob: bool,
    /// Name bound by a bare import (`#import "x" as y`).
    pub bare: Option<String>,
    /// Range of the items list (to append items to).
    pub items_range: Option<Range<usize>>,
    /// An `#export("id", ..)` line: binds like an import, but is never copied
    /// or appended to (text moved elsewhere gets a plain `#import`).
    pub export: bool,
}

/// Top-level `#import` (and `#export`) lines, in order.
pub fn imports(src: &str) -> Vec<Import> {
    let root = typst_syntax::parse(src);
    let ln = LinkedNode::new(&root);
    let mut out = Vec::new();
    for c in ln.children() {
        if let Some((id, names)) = c.get().cast::<ast::FuncCall>().and_then(helia_elab::export_call) {
            let start = line_start(src, c.offset());
            let (end, _) = line_end(src, c.range().end);
            out.push(Import {
                line: start..end,
                source: format!("{id:?}"),
                glob: names.is_empty(),
                items: names.into_iter().map(|n| (n.clone(), n)).collect(),
                bare: None,
                items_range: None,
                export: true,
            });
            continue;
        }
        if c.kind() != SyntaxKind::ModuleImport {
            continue;
        }
        let Some(imp) = c.get().cast::<ast::ModuleImport>() else { continue };
        let source = imp.source().to_untyped().full_text().to_string();
        let mut items = Vec::new();
        let mut glob = false;
        let mut items_range = None;
        match imp.imports() {
            Some(ast::Imports::Wildcard) => glob = true,
            Some(ast::Imports::Items(list)) => {
                for it in list.iter() {
                    let text = match it {
                        ast::ImportItem::Simple(p) => p.to_untyped().full_text().to_string(),
                        ast::ImportItem::Renamed(r) => r.to_untyped().full_text().to_string(),
                    };
                    items.push((text, it.bound_name().get().to_string()));
                }
                for k in c.children() {
                    if k.kind() == SyntaxKind::ImportItems {
                        items_range = Some(k.range());
                    }
                }
            }
            None => {}
        }
        let bare = if items.is_empty() && !glob {
            imp.new_name().map(|n| n.get().to_string()).or_else(|| imp.bare_name().ok().map(|s| s.to_string()))
        } else {
            imp.new_name().map(|n| n.get().to_string())
        };
        let start = line_start(src, c.offset());
        let (end, _) = line_end(src, c.range().end);
        out.push(Import { line: start..end, source, items, glob, bare, items_range, export: false });
    }
    out
}

/// Identifiers used in the text (code and math identifiers).
pub fn used_idents(src: &str) -> BTreeSet<String> {
    let root = typst_syntax::parse(src);
    let mut out = BTreeSet::new();
    walk(&LinkedNode::new(&root), &mut |n| {
        if matches!(n.kind(), SyntaxKind::Ident | SyntaxKind::MathIdent) {
            out.insert(n.get().leaf_text().to_string());
        }
        true
    });
    out
}

/// Names bound by top-level `#let` in `src`, with their byte range.
pub fn top_lets(src: &str) -> Vec<(String, Range<usize>)> {
    let root = typst_syntax::parse(src);
    let mut out = Vec::new();
    for c in LinkedNode::new(&root).children() {
        if let Some(l) = c.get().cast::<ast::LetBinding>() {
            for b in l.kind().bindings() {
                out.push((b.get().to_string(), c.range()));
            }
        }
    }
    out
}

/// The import lines `moved` needs from `src`'s imports: `(source, items)`
/// (items empty for a line copied verbatim), keeping only used names.
pub fn needed_imports(src: &str, moved: &str) -> Vec<NeededImport> {
    let used = used_idents(moved);
    let mut out = Vec::new();
    for imp in imports(src) {
        if imp.glob {
            out.push(NeededImport {
                source: imp.source.clone(),
                items: vec![],
                glob: true,
                verbatim: Some(if imp.export {
                    format!("#import {}: *", imp.source)
                } else {
                    src[imp.line.clone()].to_string()
                }),
            });
            continue;
        }
        let items: Vec<(String, String)> = imp.items.iter().filter(|(_, b)| used.contains(b)).cloned().collect();
        if !items.is_empty() {
            out.push(NeededImport { source: imp.source.clone(), items, glob: false, verbatim: None });
        }
        if imp.items.is_empty()
            && let Some(b) = &imp.bare
            && used.contains(b)
        {
            out.push(NeededImport {
                source: imp.source,
                items: vec![],
                glob: false,
                verbatim: Some(src[imp.line.clone()].to_string()),
            });
        }
    }
    out
}

/// An import the moved text needs.
#[derive(Clone, Debug)]
pub struct NeededImport {
    pub source: String,
    /// `(item text, bound name)`.
    pub items: Vec<(String, String)>,
    pub glob: bool,
    /// A line to copy as is (globs and bare imports).
    pub verbatim: Option<String>,
}

impl NeededImport {
    pub fn line(&self) -> String {
        match &self.verbatim {
            Some(v) => {
                let mut v = v.trim_end_matches(['\n', '\r']).to_string();
                v.push('\n');
                v
            }
            None => {
                let items: Vec<&str> = self.items.iter().map(|(t, _)| t.as_str()).collect();
                format!("#import {}: {}\n", self.source, items.join(", "))
            }
        }
    }
}

/// Merge `needed` imports into `dst`: names `dst` already binds are
/// skipped, items from a module `dst` already imports are appended to that
/// line's list, and the other lines are inserted after `dst`'s last
/// import (or at the top). Returns the new text and the names added.
pub fn merge_imports(dst: &str, needed: &[NeededImport]) -> (String, Vec<String>) {
    let have = imports(dst);
    let mut bound: BTreeSet<String> = BTreeSet::new();
    for i in &have {
        for (_, b) in &i.items {
            bound.insert(b.clone());
        }
        if let Some(b) = &i.bare {
            bound.insert(b.clone());
        }
    }
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut new_lines = String::new();
    let mut added = Vec::new();
    let mut appended: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for n in needed {
        if n.glob {
            if !have.iter().any(|h| h.glob && h.source == n.source) {
                new_lines.push_str(&n.line());
                added.push(format!("{}: *", n.source));
            }
            continue;
        }
        if n.verbatim.is_some() {
            if n.items.is_empty() && !have.iter().any(|h| h.source == n.source && h.items.is_empty() && !h.glob) {
                new_lines.push_str(&n.line());
                added.push(n.source.clone());
            }
            continue;
        }
        let missing: Vec<&(String, String)> = n
            .items
            .iter()
            .filter(|(_, b)| !bound.contains(b) && !have.iter().any(|h| h.glob && h.source == n.source))
            .collect();
        if missing.is_empty() {
            continue;
        }
        for (_, b) in &missing {
            bound.insert(b.clone());
            added.push(b.clone());
        }
        if let Some((idx, _)) = have.iter().enumerate().find(|(_, h)| h.source == n.source && h.items_range.is_some()) {
            appended.entry(idx).or_default().extend(missing.iter().map(|(t, _)| t.clone()));
        } else {
            let items: Vec<&str> = missing.iter().map(|(t, _)| t.as_str()).collect();
            new_lines.push_str(&format!("#import {}: {}\n", n.source, items.join(", ")));
        }
    }
    for (idx, items) in appended {
        let r = have[idx].items_range.clone().unwrap();
        let list = &dst[r.clone()];
        let trimmed = list.trim_end();
        let end = r.start + trimmed.len();
        let sep = if trimmed.ends_with(',') { " " } else { ", " };
        edits.push((end..end, format!("{sep}{}", items.join(", "))));
    }
    if !new_lines.is_empty() {
        let at = have.last().map(|h| h.line.end).unwrap_or(0);
        let mut ins = String::new();
        if at > 0 && !dst[..at].ends_with('\n') {
            ins.push('\n');
        }
        ins.push_str(&new_lines);
        edits.push((at..at, ins));
    }
    (splice(dst, edits), added)
}

/// A `#helia.transclude(..)` call.
#[derive(Clone, Debug)]
pub struct Transclusion {
    /// The child ID (string literal argument).
    pub id: String,
    /// Range of the call from the `#`.
    pub call: Range<usize>,
    /// The line holding the call.
    pub line_start: usize,
    pub line_end: usize,
    pub has_newline: bool,
    /// Text between the call and the end of its line (` <lbl>  // c`).
    pub rest: Range<usize>,
    /// The label after the call.
    pub label: Option<String>,
    /// An explicit `level:` literal.
    pub level: Option<usize>,
    /// Named arguments other than `level`.
    pub other_args: Vec<String>,
    /// Alone on its line in the root markup (inlinable).
    pub standalone: bool,
}

/// Every `helia.transclude("id", ..)` call with a literal ID.
pub fn transclusions(src: &str) -> Vec<Transclusion> {
    let root = typst_syntax::parse(src);
    let mut out = Vec::new();
    walk(&LinkedNode::new(&root), &mut |n| {
        if n.kind() != SyntaxKind::FuncCall
            || !callee_text(n).is_some_and(|t| helia_core::naming::is_namespace_call(&t, "transclude"))
        {
            return true;
        }
        let Some(call) = n.get().cast::<ast::FuncCall>() else { return true };
        let mut id = None;
        let mut level = None;
        let mut other_args = Vec::new();
        for a in call.args().items() {
            match a {
                ast::Arg::Pos(ast::Expr::Str(s)) if id.is_none() => id = Some(s.get().to_string()),
                ast::Arg::Named(nm) if nm.name().get() == "level" => {
                    if let ast::Expr::Int(i) = nm.expr() {
                        level = Some(i.get().max(1) as usize);
                    } else {
                        other_args.push("level".into());
                    }
                }
                ast::Arg::Named(nm) => other_args.push(nm.name().get().to_string()),
                _ => {}
            }
        }
        let Some(id) = id else { return false };
        // The `#` precedes the call in the parent markup.
        let mut start = n.offset();
        if let Some(p) = n.prev_sibling_kind()
            && p == SyntaxKind::Hash
        {
            start -= 1;
        } else if start > 0 && &src[start - 1..start] == "#" {
            start -= 1;
        }
        let end = n.range().end;
        let ls = line_start(src, start);
        let (le, nl) = line_end(src, end);
        let rest_end = if nl { le - 1 } else { le };
        let rest = &src[end..rest_end];
        let root_level = n.parent().is_some_and(|p| p.kind() == SyntaxKind::Markup && p.parent().is_none());
        let rest_root = typst_syntax::parse(rest);
        let mut label = None;
        let mut rest_ok = true;
        for c in rest_root.children() {
            match c.kind() {
                SyntaxKind::Space | SyntaxKind::LineComment | SyntaxKind::BlockComment => {}
                SyntaxKind::Label if label.is_none() => label = Some(label_name(c.leaf_text())),
                _ => rest_ok = false,
            }
        }
        let standalone = root_level && src[ls..start].trim().is_empty() && rest_ok;
        out.push(Transclusion {
            id,
            call: start..end,
            line_start: ls,
            line_end: le,
            has_newline: nl,
            rest: end..rest_end,
            label,
            level,
            other_args,
            standalone,
        });
        false
    });
    out
}

/// Split an entry into header (imports, show rules, the `helia.meta`
/// call and one blank line after it) and body. Returns the body start.
pub fn body_start(src: &str) -> usize {
    let root = typst_syntax::parse(src);
    let ln = LinkedNode::new(&root);
    let mut meta_end = None;
    for c in ln.children() {
        if c.kind() == SyntaxKind::FuncCall
            && callee_text(&c).is_some_and(|t| helia_core::naming::is_namespace_call(&t, "meta"))
        {
            meta_end = Some(c.range().end);
            break;
        }
        if c.kind() == SyntaxKind::Heading {
            break;
        }
    }
    let pos = match meta_end {
        Some(e) => line_end(src, e).0,
        None => {
            let mut pos = 0;
            for line in src.split_inclusive('\n') {
                let t = line.trim_start();
                if t.starts_with("#import") || t.starts_with("#show") {
                    pos += line.len();
                } else {
                    break;
                }
            }
            pos
        }
    };
    if src[pos..].starts_with('\n') {
        pos + 1
    } else if src[pos..].starts_with("\r\n") {
        pos + 2
    } else {
        pos
    }
}

/// The source text of a `helia.meta` field's expression.
pub fn meta_field(src: &str, field: &str) -> Option<String> {
    crate::edit::meta_field_range(src, field).map(|r| src[r].to_string())
}

/// Title markup from a `title:` expression: the inside of `[..]`, or an
/// escaped string literal.
pub fn title_markup(expr: &str) -> Option<String> {
    let t = expr.trim();
    if t.starts_with('[') && t.ends_with(']') {
        return Some(t[1..t.len() - 1].trim().to_string());
    }
    if t.starts_with('"') {
        let root = typst_syntax::parse_code(t);
        let s = root.children().find_map(|c| c.cast::<ast::Str>().map(|s| s.get().to_string()))?;
        return Some(crate::edit::markup_escape(&s));
    }
    None
}

/// 1-based line of a byte offset.
pub fn line_of(src: &str, off: usize) -> usize {
    src[..off.min(src.len())].matches('\n').count() + 1
}

/// Byte offset of the start of a 1-based line.
pub fn offset_of_line(src: &str, line: usize) -> Option<usize> {
    if line == 0 {
        return None;
    }
    if line == 1 {
        return Some(0);
    }
    src.match_indices('\n').nth(line - 2).map(|(i, _)| i + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_and_sections() {
        let src = "#helia.meta(title: [T])\n\n= A <a>\ntext @b\n\n== B <b>   // c\nmore\n\n\n= C\nend";
        let s = sections(src);
        assert_eq!(s.len(), 3);
        assert_eq!(&src[s[0].heading.title.clone()], "A");
        assert_eq!(s[0].heading.label.as_deref(), Some("a"));
        assert_eq!(&src[s[1].heading.title.clone()], "B");
        assert_eq!(s[1].heading.level, 2);
        assert_eq!(&src[s[1].range.clone()], "== B <b>   // c\nmore\n\n\n");
        assert_eq!(&src[s[1].range.start..s[1].body_end], "== B <b>   // c\nmore\n");
        assert_eq!(&src[s[0].range.clone()], "= A <a>\ntext @b\n\n== B <b>   // c\nmore\n\n\n");
        assert_eq!(&src[s[2].range.clone()], "= C\nend");
        assert_eq!(s[2].body_end, src.len());
        let r = refs(src);
        assert_eq!(r[0].target, "b");
        assert_eq!(shift_headings("= A\n== B\n#quote[=== C]\n", 1), "== A\n=== B\n#quote[==== C]\n");
        assert_eq!(shift_headings("== A\n=== B\n", -1), "= A\n== B\n");
    }

    #[test]
    fn imports_and_merge() {
        let src = "#import \"m\": a, b as c\n#import \"n\": *\n#helia.meta(title: [T])\n";
        let im = imports(src);
        assert_eq!(im.len(), 2);
        assert_eq!(im[0].items, vec![("a".into(), "a".into()), ("b as c".into(), "c".into())]);
        let need = needed_imports(src, "#c(1) and #a but not b");
        assert_eq!(need.len(), 2);
        assert_eq!(need[0].line(), "#import \"m\": a, b as c\n");
        let need = needed_imports(src, "#c(1)");
        assert_eq!(need[0].line(), "#import \"m\": b as c\n");
        let dst = "#import \"m\": a\n#helia.meta(title: [D])\n";
        let (out, added) = merge_imports(dst, &needed_imports(src, "#a #c"));
        assert_eq!(out, "#import \"m\": a, b as c\n#import \"n\": *\n#helia.meta(title: [D])\n");
        assert_eq!(added, vec!["c".to_string(), "\"n\": *".to_string()]);
        let (out, _) = merge_imports("#helia.meta(title: [D])\n", &needed_imports(src, "#a"));
        assert!(out.starts_with("#import \"m\": a\n#import \"n\": *\n#helia.meta"));
    }

    #[test]
    fn exports_bind_like_imports() {
        let src = "#export(\"m\", \"a\", \"b\")\n#export(\"n\")\n#helia.meta(title: [T])\n";
        let im = imports(src);
        assert_eq!(im.len(), 2);
        assert!(im[0].export && im[1].export && im[1].glob);
        // Moved text gets plain imports, never a copy of the `#export`.
        let need = needed_imports(src, "#a");
        assert_eq!(need[0].line(), "#import \"m\": a\n");
        assert_eq!(need[1].line(), "#import \"n\": *\n");
        // Names a destination binds through `#export` are not imported again,
        // and nothing is appended to an `#export` line.
        let dst = "#export(\"m\", \"a\")\n#helia.meta(title: [D])\n";
        let (out, added) = merge_imports(dst, &needed_imports("#import \"m\": a, b\n", "#a #b"));
        assert_eq!(out, "#export(\"m\", \"a\")\n#import \"m\": b\n#helia.meta(title: [D])\n");
        assert_eq!(added, vec!["b".to_string()]);
    }

    #[test]
    fn transclusion_calls() {
        let src = "= A\n\n#helia.transclude(\"x-1\", level: 3) <lbl>  // c\n#box[#helia.transclude(\"y\")]\n";
        let t = transclusions(src);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].id, "x-1");
        assert_eq!(t[0].level, Some(3));
        assert_eq!(t[0].label.as_deref(), Some("lbl"));
        assert!(t[0].standalone);
        assert_eq!(&src[t[0].call.clone()], "#helia.transclude(\"x-1\", level: 3)");
        assert_eq!(&src[t[0].rest.clone()], " <lbl>  // c");
        assert!(!t[1].standalone);
    }

    #[test]
    fn body_and_title() {
        let src = "#import \"m\": a\n#helia.meta(\n  title: [Hi *there*],\n)\n\nBody\n";
        assert_eq!(&src[body_start(src)..], "Body\n");
        assert_eq!(title_markup(&meta_field(src, "title").unwrap()).unwrap(), "Hi *there*");
        assert_eq!(title_markup("\"a*b\"").unwrap(), "a\\*b");
        assert_eq!(offset_of_line("a\nb\nc", 3), Some(4));
        assert_eq!(line_of("a\nb\nc", 4), 3);
    }
}
