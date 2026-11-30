//! Detangling: map edits of a tangled file back to the chunk pieces it came
//! from. Requires the file to have been tangled with markers (line
//! directives): every piece is delimited by `helia:begin ENTRY ANCHOR LINE` and
//! `helia:end ENTRY ANCHOR` comments.
//!
//! Each region's lines (with the indentation of its begin marker removed)
//! become the piece's new text; a run of nested regions stands for the
//! `<<ref>>` line of the original piece at that position. A piece whose text
//! changed is rewritten in its entry's source: the lines of its raw block are
//! replaced, keeping the block's indentation.

use std::collections::BTreeMap;

use helia_core::codes;

use crate::{Comment, Index, LitDiag, ref_line};

/// Rewritten source of one entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntryEdit {
    pub entry: String,
    pub source: String,
    /// Anchors of the pieces that changed.
    pub pieces: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detangled {
    pub edits: Vec<EntryEdit>,
    pub diagnostics: Vec<LitDiag>,
    /// Number of regions found in the file.
    pub regions: usize,
}

enum Item {
    Line(String),
    Child(String, String),
}

struct Region {
    entry: String,
    anchor: String,
    indent: usize,
    items: Vec<Item>,
}

fn diag(entry: &str, anchor: &str, line: u32, msg: String) -> LitDiag {
    LitDiag { entry: entry.into(), line, code: codes::E_DETANGLE, error: true, message: msg, anchor: anchor.into() }
}

/// Parse a tangled file into `(entry, anchor) -> new piece text`.
fn regions(text: &str, comment: &Comment, diags: &mut Vec<LitDiag>) -> (Vec<Region>, usize) {
    let mut stack: Vec<Region> = Vec::new();
    let mut done: Vec<Region> = Vec::new();
    let mut count = 0;
    // A leading `#!` line is hoisted above the markers by the tangler: it
    // belongs to the innermost region open at the first content line.
    let mut shebang: Option<String> = None;
    for (no, line) in text.lines().enumerate() {
        let body = comment.unwrap(line);
        if no == 0 && line.starts_with("#!") {
            shebang = Some(line.to_string());
            continue;
        }
        let is_begin = body.and_then(|b| marker(b, "begin")).is_some();
        if !is_begin && let (Some(s), Some(top)) = (shebang.as_ref(), stack.last_mut()) {
            top.items.push(Item::Line(s.clone()));
            shebang = None;
        }
        if let Some(b) = body.and_then(|b| marker(b, "begin")) {
            let mut w = b.split_whitespace();
            let (Some(e), Some(a)) = (w.next(), w.next()) else {
                diags.push(diag("", "", 0, format!("line {}: malformed helia:begin marker", no + 1)));
                continue;
            };
            if let Some(top) = stack.last_mut() {
                top.items.push(Item::Child(e.into(), a.into()));
            }
            let indent = line.len() - line.trim_start().len();
            stack.push(Region { entry: e.into(), anchor: a.into(), indent, items: vec![] });
            count += 1;
        } else if let Some(b) = body.and_then(|b| marker(b, "end")) {
            let mut w = b.split_whitespace();
            let (e, a) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
            match stack.pop() {
                Some(r) if r.entry == e && r.anchor == a => done.push(r),
                Some(r) => {
                    diags.push(diag(
                        &r.entry,
                        &r.anchor,
                        0,
                        format!(
                            "line {}: helia:end {e} {a} does not match helia:begin {} {}",
                            no + 1,
                            r.entry,
                            r.anchor
                        ),
                    ));
                    return (done, count);
                }
                None => diags.push(diag(e, a, 0, format!("line {}: helia:end without helia:begin", no + 1))),
            }
        } else if let Some(top) = stack.last_mut() {
            let cut = top.indent.min(line.len() - line.trim_start().len());
            top.items.push(Item::Line(line[cut..].to_string()));
        } else if !line.trim().is_empty() {
            diags.push(diag("", "", 0, format!("line {}: text outside any chunk is not detangled", no + 1)));
        }
    }
    for r in stack {
        diags.push(diag(&r.entry, &r.anchor, 0, format!("helia:begin {} {} is never closed", r.entry, r.anchor)));
    }
    (done, count)
}

/// Rebuild a piece's text from a region: literal lines, and one original
/// `<<ref>>` line per run of nested regions of the same chunk.
fn rebuild(ix: &Index, orig: &str, r: &Region) -> Result<String, String> {
    let orig_refs: Vec<&str> =
        orig.lines().filter(|l| ref_line(l).is_some_and(|(_, n)| !ix.chunk(n).is_empty())).collect();
    let mut refs = orig_refs.iter();
    let mut out: Vec<String> = Vec::new();
    let mut last_child: Option<String> = None;
    for it in &r.items {
        match it {
            Item::Line(l) => {
                last_child = None;
                out.push(l.clone());
            }
            Item::Child(e, a) => {
                let name = ix.find(e, a).map(|i| ix.pieces[i].name.clone()).unwrap_or_default();
                if last_child.as_deref() == Some(name.as_str()) {
                    continue;
                }
                last_child = Some(name.clone());
                match refs.next() {
                    Some(l) if ref_line(l).map(|(_, n)| n) == Some(name.as_str()) => out.push((*l).to_string()),
                    Some(l) => return Err(format!("expected the expansion of `{}` here, found <<{name}>>", l.trim())),
                    None => return Err("more expanded references than the chunk has <<refs>>".into()),
                }
            }
        }
    }
    if refs.next().is_some() {
        return Err("an expanded <<reference>> was deleted; remove it in the entry instead".into());
    }
    let mut s = out.join("\n");
    if orig.ends_with('\n') {
        s.push('\n');
    }
    Ok(s)
}

fn common_indent(lines: &[&str]) -> usize {
    lines.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0)
}

/// Replace a piece's lines in an entry source. `line` is the 1-based first
/// code line, `old` the piece's current text.
pub fn replace_piece(source: &str, line: u32, old: &str, new: &str) -> Result<String, String> {
    if line == 0 {
        return Err("the piece has no source position".into());
    }
    let src_lines: Vec<&str> = source.split('\n').collect();
    let old_lines: Vec<&str> = old.lines().collect();
    let start = line as usize - 1;
    let end = start + old_lines.len();
    if end > src_lines.len() {
        return Err("the entry source is shorter than the piece".into());
    }
    let block = &src_lines[start..end];
    let ci = common_indent(block);
    let dedented: Vec<&str> = block.iter().map(|l| if l.len() >= ci { &l[ci..] } else { l.trim_start() }).collect();
    let norm = |v: &[&str]| v.iter().map(|l| l.trim_end().to_string()).collect::<Vec<_>>();
    if norm(&dedented) != norm(&old_lines) {
        return Err(format!(
            "the entry source at line {line} does not hold the chunk's code (was the entry edited since the last build, or is the code not a raw block?)"
        ));
    }
    let prefix: String = block.iter().find(|l| !l.trim().is_empty()).map(|l| l[..ci].to_string()).unwrap_or_default();
    let mut out: Vec<String> = src_lines[..start].iter().map(|s| s.to_string()).collect();
    for l in new.lines() {
        out.push(if l.is_empty() { String::new() } else { format!("{prefix}{l}") });
    }
    out.extend(src_lines[end..].iter().map(|s| s.to_string()));
    Ok(out.join("\n"))
}

/// Detangle `text` (a tangled file with markers in `comment` syntax).
/// `source(entry)` gives an entry's current source.
pub fn detangle(ix: &Index, text: &str, comment: &Comment, source: &dyn Fn(&str) -> Option<String>) -> Detangled {
    let mut d = Detangled::default();
    let (regs, count) = regions(text, comment, &mut d.diagnostics);
    d.regions = count;
    // First occurrence of every piece wins; later occurrences must agree.
    let mut new_text: BTreeMap<(String, String), String> = BTreeMap::new();
    for r in &regs {
        let Some(i) = ix.find(&r.entry, &r.anchor) else {
            d.diagnostics.push(diag(&r.entry, &r.anchor, 0, format!("no chunk {} in entry `{}`", r.anchor, r.entry)));
            continue;
        };
        let p = &ix.pieces[i];
        match rebuild(ix, &p.text, r) {
            Ok(t) => {
                let key = (r.entry.clone(), r.anchor.clone());
                match new_text.get(&key) {
                    Some(prev) if *prev != t => d.diagnostics.push(diag(
                        &p.entry,
                        &p.anchor,
                        p.line,
                        format!("chunk {} appears several times with different edits", p.anchor),
                    )),
                    Some(_) => {}
                    None => {
                        new_text.insert(key, t);
                    }
                }
            }
            Err(e) => d.diagnostics.push(diag(&p.entry, &p.anchor, p.line, format!("chunk {}: {e}", p.anchor))),
        }
    }
    // Group changed pieces by entry and rewrite bottom-up.
    let mut by_entry: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for ((e, a), t) in new_text {
        let Some(i) = ix.find(&e, &a) else { continue };
        let old = &ix.pieces[i].text;
        if old.trim_end() != t.trim_end() {
            by_entry.entry(e).or_default().push((i, t));
        }
    }
    for (entry, mut changes) in by_entry {
        let Some(mut src) = source(&entry) else {
            d.diagnostics.push(diag(&entry, "", 0, format!("cannot read the source of entry `{entry}`")));
            continue;
        };
        changes.sort_by_key(|(i, _)| std::cmp::Reverse(ix.pieces[*i].line));
        let mut anchors = Vec::new();
        let mut ok = true;
        for (i, t) in &changes {
            let p = &ix.pieces[*i];
            match replace_piece(&src, p.line, &p.text, t) {
                Ok(s) => {
                    src = s;
                    anchors.push(p.anchor.clone());
                }
                Err(e) => {
                    d.diagnostics.push(diag(&p.entry, &p.anchor, p.line, format!("chunk {}: {e}", p.anchor)));
                    ok = false;
                }
            }
        }
        if ok && !anchors.is_empty() {
            anchors.sort();
            d.edits.push(EntryEdit { entry, source: src, pieces: anchors });
        }
    }
    d.diagnostics.sort();
    d
}

/// The rest of a `helia:<kind> ` marker comment, also accepting the
/// `fx:<kind> ` markers of files tangled before the rename to Helianthus.
fn marker<'a>(body: &'a str, kind: &str) -> Option<&'a str> {
    body.strip_prefix("helia:")
        .or_else(|| body.strip_prefix("fx:"))
        .and_then(|r| r.strip_prefix(kind))
        .and_then(|r| r.strip_prefix(' '))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_markers_are_accepted() {
        assert_eq!(marker("helia:begin e a 3", "begin"), Some("e a 3"));
        assert_eq!(marker("fx:begin e a 3", "begin"), Some("e a 3"));
        assert_eq!(marker("fx:end e a", "end"), Some("e a"));
        assert_eq!(marker("helia:beginning", "begin"), None);
    }

    #[test]
    fn replace_keeps_indentation() {
        let src = "#chunk(name: \"a\")[\n  ```js\n  let x = 1\n    y()\n  ```\n]\n";
        let out = replace_piece(src, 3, "let x = 1\n  y()\n", "let x = 2\n  y()\nz()\n").unwrap();
        assert_eq!(out, "#chunk(name: \"a\")[\n  ```js\n  let x = 2\n    y()\n  z()\n  ```\n]\n");
        assert!(replace_piece(src, 3, "something else\n", "x").is_err());
    }
}
