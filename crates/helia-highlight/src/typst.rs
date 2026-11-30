//! typst (and helia, which is typst-flavored) via `typst_syntax::highlight`.

use typst_syntax::{LinkedNode, parse, parse_code};
use typst_syntax::{Tag, highlight as tag_of};

use crate::{escape_into, scope_classes};

/// Highlight typst markup (or code mode when `code`), as `hl-` classes
/// derived from each tag's TextMate scope.
pub(crate) fn highlight(text: &str, code: bool) -> String {
    let root = if code { parse_code(text) } else { parse(text) };
    let mut out = String::from("<span class=\"hl-source hl-typst\">");
    walk(&mut out, &LinkedNode::new(&root));
    out.push_str("</span>");
    out
}

fn walk(out: &mut String, node: &LinkedNode) {
    let tag = tag_of(node).filter(|t| *t != Tag::Error);
    if let Some(tag) = tag {
        out.push_str("<span class=\"");
        out.push_str(&scope_classes(tag.tm_scope()));
        out.push_str("\">");
    }
    let leaf = node.leaf_text();
    if !leaf.is_empty() {
        escape_into(out, leaf);
    } else {
        for child in node.children() {
            walk(out, &child);
        }
    }
    if tag.is_some() {
        out.push_str("</span>");
    }
}
