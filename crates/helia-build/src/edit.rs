//! Source edits: `set` rewrites one field of the `helia.meta` call by
//! syntax tree (only the changed node is reprinted; comments and spacing
//! elsewhere are preserved), and `new_entry` allocates an ID and writes a
//! kind's skeleton.

use std::ops::Range;

use camino::Utf8PathBuf;
use helia_core::{DateTime, Diagnostic, EntryId, FieldType, codes};
use typst_syntax::ast;
use typst_syntax::{SyntaxKind, SyntaxNode};

use crate::project::Project;
use crate::types::{FieldValue, NewEntry};

/// A located `helia.meta(..)` (or `set document(..)`) argument list.
struct MetaCall {
    /// Byte range of the `Args` node, parentheses included.
    args: Range<usize>,
    /// Named arguments: name, range of the whole `name: expr`, range of the
    /// expression.
    named: Vec<(String, Range<usize>, Range<usize>)>,
    /// End offsets of every argument (named or positional), in order.
    item_ends: Vec<usize>,
}

fn find_meta(node: &SyntaxNode, offset: usize) -> Option<MetaCall> {
    match node.kind() {
        SyntaxKind::FuncCall => {
            if let Some(call) = node.cast::<ast::FuncCall>()
                && let ast::Expr::FieldAccess(fa) = call.callee()
                && let ast::Expr::Ident(t) = fa.target()
                && helia_core::naming::is_namespace(t.get())
                && fa.field().get() == "meta"
            {
                return args_of(node, offset);
            }
        }
        SyntaxKind::SetRule => {
            if let Some(rule) = node.cast::<ast::SetRule>()
                && let ast::Expr::Ident(t) = rule.target()
                && t.get() == "document"
            {
                return args_of(node, offset);
            }
        }
        _ => {}
    }
    let mut off = offset;
    for c in node.children() {
        if let Some(m) = find_meta(c, off) {
            return Some(m);
        }
        off += c.len();
    }
    None
}

fn args_of(call: &SyntaxNode, offset: usize) -> Option<MetaCall> {
    let mut off = offset;
    for c in call.children() {
        if c.kind() == SyntaxKind::Args {
            let mut named = Vec::new();
            let mut item_ends = Vec::new();
            let mut o = off;
            for a in c.children() {
                let r = o..o + a.len();
                match a.kind() {
                    SyntaxKind::Named => {
                        let mut name = String::new();
                        let mut expr = None;
                        let mut oo = o;
                        for (i, part) in a.children().enumerate() {
                            if i == 0 && part.kind() == SyntaxKind::Ident {
                                name = part.leaf_text().to_string();
                            } else if part.cast::<ast::Expr>().is_some() {
                                expr = Some(oo..oo + part.len());
                            }
                            oo += part.len();
                        }
                        if let Some(e) = expr {
                            named.push((name, r.clone(), e));
                        }
                        item_ends.push(r.end);
                    }
                    SyntaxKind::LeftParen | SyntaxKind::RightParen | SyntaxKind::Comma | SyntaxKind::Space => {}
                    SyntaxKind::LineComment | SyntaxKind::BlockComment => {}
                    SyntaxKind::ContentBlock => {}
                    _ => {
                        if a.cast::<ast::Expr>().is_some() || a.kind() == SyntaxKind::Spread {
                            item_ends.push(r.end);
                        }
                    }
                }
                o += a.len();
            }
            return Some(MetaCall { args: off..off + c.len(), named, item_ends });
        }
        off += c.len();
    }
    None
}

/// The byte range of the expression of `field` in the entry's `helia.meta`
/// call (used by crate::tasks for list appends).
pub(crate) fn meta_field_range(src: &str, field: &str) -> Option<Range<usize>> {
    let root = typst_syntax::parse(src);
    find_meta(&root, 0)?.named.into_iter().find(|(n, _, _)| n == field).map(|(_, _, e)| e)
}

/// Set (or insert) `field: expr` in the entry's `helia.meta` call. Only the
/// field's expression is replaced; when the field is absent it is appended
/// after the last argument, following the call's layout (one argument per
/// line, or inline). Without a `helia.meta` call one is inserted after the
/// leading `#import`/`#show` lines.
pub fn set_meta_field(src: &str, field: &str, expr: &str) -> Result<String, Diagnostic> {
    let root = typst_syntax::parse(src);
    let Some(m) = find_meta(&root, 0) else {
        // Insert a new call after the leading import/show/set lines.
        let mut pos = 0;
        for line in src.split_inclusive('\n') {
            let t = line.trim_start();
            if t.starts_with("#import") || t.starts_with("#show") || t.starts_with("//") {
                pos += line.len();
            } else {
                break;
            }
        }
        let mut out = String::with_capacity(src.len() + 32);
        out.push_str(&src[..pos]);
        if pos > 0 && !src[..pos].ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("#helia.meta({field}: {expr})\n"));
        out.push_str(&src[pos..]);
        return Ok(out);
    };
    if let Some((_, _, e)) = m.named.iter().find(|(n, _, _)| n == field) {
        let mut out = String::with_capacity(src.len() + expr.len());
        out.push_str(&src[..e.start]);
        out.push_str(expr);
        out.push_str(&src[e.end..]);
        return Ok(out);
    }
    let args_text = &src[m.args.clone()];
    let close = m.args.end - 1; // the `)`
    let Some(&last_end) = m.item_ends.last() else {
        // `helia.meta()`: insert right after `(`.
        let mut out = String::from(&src[..m.args.start + 1]);
        out.push_str(&format!("{field}: {expr}"));
        out.push_str(&src[m.args.start + 1..]);
        return Ok(out);
    };
    let between = &src[last_end..close];
    let trailing_comma = between.trim_start().starts_with(',');
    if args_text.contains('\n') {
        // Indentation of the line holding the last argument.
        let line_start = src[..last_end].rfind('\n').map(|i| i + 1).unwrap_or(0);
        let indent: String = src[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        let mut out = String::with_capacity(src.len() + 64);
        if trailing_comma {
            let comma = last_end + between.find(',').unwrap_or(0) + 1;
            out.push_str(&src[..comma]);
            out.push_str(&format!("\n{indent}{field}: {expr},"));
            out.push_str(&src[comma..]);
        } else {
            out.push_str(&src[..last_end]);
            out.push_str(&format!(",\n{indent}{field}: {expr}"));
            out.push_str(&src[last_end..]);
        }
        Ok(out)
    } else {
        let mut out = String::with_capacity(src.len() + 64);
        if trailing_comma {
            let comma = last_end + between.find(',').unwrap_or(0) + 1;
            out.push_str(&src[..comma]);
            out.push_str(&format!(" {field}: {expr},"));
            out.push_str(&src[comma..]);
        } else {
            out.push_str(&src[..last_end]);
            out.push_str(&format!(", {field}: {expr}"));
            out.push_str(&src[last_end..]);
        }
        Ok(out)
    }
}

/// What [`meta_edit`] does to the `helia.meta` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MetaOp {
    /// Nothing: report the field's value and the tags.
    Read,
    /// Set the field to this Typst expression (see [`set_meta_field`]).
    Set(String),
    /// Add this tag to `tags` (a `tags` field is added when there is none).
    AddTag(String),
    /// Remove this tag from `tags`.
    RemoveTag(String),
}

/// One change of a text: replace bytes `start..end` with `text`.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The answer of [`meta_edit`]: the edits that make the change (none when
/// nothing changes), and the header as it was.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MetaEdit {
    pub edits: Vec<TextEdit>,
    /// The text has a `helia.meta(..)` (or `set document(..)`) call.
    pub meta: bool,
    /// The field's expression as written, before the change.
    pub value: Option<String>,
    /// The tags (`tags: ("a", "b")`) before the change.
    pub tags: Vec<String>,
}

/// The string items of the array expression at `range` of `root`, with the
/// byte range of each item; `None` when that expression is no array.
fn array_items(root: &SyntaxNode, range: &Range<usize>) -> Option<Vec<(Option<String>, Range<usize>)>> {
    fn find(node: &SyntaxNode, offset: usize, range: &Range<usize>) -> Option<(SyntaxNode, usize)> {
        if offset == range.start && node.len() == range.len() && node.kind() == SyntaxKind::Array {
            return Some((node.clone(), offset));
        }
        let mut off = offset;
        for c in node.children() {
            if off <= range.start && range.end <= off + c.len() {
                return find(c, off, range);
            }
            off += c.len();
        }
        None
    }
    let (array, start) = find(root, 0, range)?;
    let mut out = Vec::new();
    let mut off = start;
    for c in array.children() {
        if let Some(e) = c.cast::<ast::Expr>() {
            let text = match e {
                ast::Expr::Str(s) => Some(s.get().to_string()),
                _ => None,
            };
            out.push((text, off..off + c.len()));
        }
        off += c.len();
    }
    Some(out)
}

/// The one edit that turns `old` into `new`: what lies between their common
/// prefix and suffix (on character boundaries). `None` when they are equal.
pub fn diff_edit(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let mut prefix = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let max = old.len().min(new.len()) - prefix;
    let mut suffix = old.bytes().rev().zip(new.bytes().rev()).take(max).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    Some(TextEdit { start: prefix, end: old.len() - suffix, text: new[prefix..new.len() - suffix].to_string() })
}

/// Edit (or read) one field of the `helia.meta` call of `src`, without
/// writing anything: the answer is the byte-range edits that make the
/// change, for an editor to apply to its buffer as one undoable step (the
/// daemon's `meta.edit`). `field` is the field [`MetaOp::Read`] and
/// [`MetaOp::Set`] act on; the tag operations act on `tags`. Adding a tag
/// already there, or removing one that is not, changes nothing.
pub fn meta_edit(src: &str, field: &str, op: &MetaOp) -> Result<MetaEdit, Diagnostic> {
    let field = match op {
        MetaOp::AddTag(_) | MetaOp::RemoveTag(_) => "tags",
        _ => field,
    };
    if field.is_empty() || !field.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return Err(Diagnostic::error(codes::E_SCHEMA, format!("invalid field name {field:?}")));
    }
    let root = typst_syntax::parse(src);
    let meta = find_meta(&root, 0);
    let named =
        |name: &str| meta.as_ref().and_then(|m| m.named.iter().find(|(n, _, _)| n == name).map(|x| x.2.clone()));
    let value = named(field).map(|r| src[r].to_string());
    let tags_range = named("tags");
    let items = tags_range.as_ref().and_then(|r| array_items(&root, r));
    let tags: Vec<String> = match (&items, &tags_range) {
        (Some(items), _) => items.iter().filter_map(|(t, _)| t.clone()).collect(),
        (None, Some(r)) => typst_syntax::parse_code(&src[r.clone()])
            .cast::<ast::Code>()
            .and_then(|c| c.exprs().next())
            .and_then(|e| if let ast::Expr::Str(s) = e { Some(vec![s.get().to_string()]) } else { None })
            .unwrap_or_default(),
        (None, None) => vec![],
    };
    let mut out = MetaEdit { edits: vec![], meta: meta.is_some(), value, tags: tags.clone() };
    let new = match op {
        MetaOp::Read => return Ok(out),
        MetaOp::Set(expr) => set_meta_field(src, field, expr)?,
        MetaOp::AddTag(tag) => {
            if tags.iter().any(|t| t == tag) {
                return Ok(out);
            }
            match (&tags_range, &items) {
                (None, _) => set_meta_field(src, "tags", &format!("({},)", str_lit(tag)))?,
                (Some(r), Some(items)) => match items.last() {
                    None => format!("{}({},){}", &src[..r.start], str_lit(tag), &src[r.end..]),
                    Some((_, last)) if src[r.clone()].contains('\n') => {
                        let line_start = src[..last.start].rfind('\n').map(|i| i + 1).unwrap_or(0);
                        let indent: String =
                            src[line_start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
                        format!("{},\n{indent}{}{}", &src[..last.end], str_lit(tag), &src[last.end..])
                    }
                    Some((_, last)) => format!("{}, {}{}", &src[..last.end], str_lit(tag), &src[last.end..]),
                },
                // `tags: "a"`: a tuple of both.
                (Some(r), None) if tags.len() == 1 => {
                    format!("{}({}, {}){}", &src[..r.start], str_lit(&tags[0]), str_lit(tag), &src[r.end..])
                }
                (Some(_), None) => {
                    return Err(Diagnostic::error(codes::E_SCHEMA, "`tags` is not a list of strings"));
                }
            }
        }
        MetaOp::RemoveTag(tag) => {
            let (Some(r), Some(items)) = (&tags_range, &items) else {
                if tags.iter().any(|t| t == tag) {
                    // `tags: "a"`: no tags left.
                    let r = tags_range.clone().expect("a tag was read");
                    let new = format!("{}(){}", &src[..r.start], &src[r.end..]);
                    out.edits.extend(diff_edit(src, &new));
                }
                return Ok(out);
            };
            let Some(i) = items.iter().position(|(t, _)| t.as_deref() == Some(tag.as_str())) else {
                return Ok(out);
            };
            if items.len() == 2 {
                // One left: still a tuple, so its comma stays.
                let rest = &src[items[1 - i].1.clone()];
                let new = format!("{}({rest},){}", &src[..r.start], &src[r.end..]);
                out.edits.extend(diff_edit(src, &new));
                return Ok(out);
            }
            let cut = if items.len() == 1 {
                r.start..r.end
            } else if let Some((_, next)) = items.get(i + 1) {
                items[i].1.start..next.start
            } else {
                items[i - 1].1.end..items[i].1.end
            };
            if items.len() == 1 {
                format!("{}(){}", &src[..cut.start], &src[cut.end..])
            } else {
                format!("{}{}", &src[..cut.start], &src[cut.end..])
            }
        }
    };
    out.edits.extend(diff_edit(src, &new));
    Ok(out)
}

/// A typst string literal.
pub fn str_lit(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\t' => o.push_str("\\t"),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Escape text for typst markup (inside `[..]`).
pub fn markup_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        match c {
            '\\' | '#' | '[' | ']' | '*' | '_' | '`' | '$' | '<' | '>' | '@' | '~' => {
                o.push('\\');
                o.push(c);
            }
            '=' | '-' | '+' | '/' if i == 0 => {
                o.push('\\');
                o.push(c);
            }
            '\n' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

fn looks_like_expr(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    if matches!(t, "true" | "false" | "none" | "auto") || t.parse::<f64>().is_ok() {
        return true;
    }
    let first = t.chars().next().unwrap();
    if matches!(first, '"' | '(' | '[' | '#') || t.starts_with("helia.") || t.starts_with("forest.") {
        let src = format!("#{{{t}}}");
        let root = typst_syntax::parse(&src);
        return root.errors_and_warnings().0.is_empty();
    }
    false
}

/// Print a value for a field of the given type (see [`FieldValue::Auto`]).
pub fn format_field_value(s: &str, ty: Option<&FieldType>) -> String {
    match ty {
        Some(FieldType::String | FieldType::Enum(_) | FieldType::Date | FieldType::Datetime | FieldType::EntryRef) => {
            str_lit(s)
        }
        Some(FieldType::AssetRef) => format!("helia.asset({})", str_lit(s)),
        Some(FieldType::Content) => format!("[{}]", markup_escape(s)),
        Some(FieldType::Number) if s.trim().parse::<f64>().is_ok() => s.trim().to_string(),
        Some(FieldType::Boolean) if matches!(s.trim(), "true" | "false") => s.trim().to_string(),
        Some(FieldType::List(inner)) => {
            let t = s.trim();
            if t.starts_with('(') && looks_like_expr(t) {
                return t.to_string();
            }
            let items: Vec<String> = t
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(|x| format_field_value(x, Some(inner)))
                .collect();
            match items.len() {
                0 => "()".into(),
                1 => format!("({},)", items[0]),
                _ => format!("({})", items.join(", ")),
            }
        }
        _ => {
            if looks_like_expr(s) {
                s.trim().to_string()
            } else {
                str_lit(s)
            }
        }
    }
}

/// Remove the common leading indentation of the non-blank lines.
fn dedent(s: &str) -> String {
    let min = s
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.chars().take_while(|c| *c == ' ' || *c == '\t').count())
        .min()
        .unwrap_or(0);
    let mut out: Vec<&str> = s.lines().map(|l| if l.len() >= min { &l[min..] } else { l.trim_start() }).collect();
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut r = out.join("\n");
    r.push('\n');
    r
}

/// Parse `<prefix>-<base36>` IDs and return the next one.
pub fn next_id<'a>(prefix: &str, existing: impl IntoIterator<Item = &'a str>) -> String {
    let pre = format!("{prefix}-");
    let mut max: u64 = 0;
    for id in existing {
        if let Some(rest) = id.strip_prefix(&pre)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
            && let Ok(n) = u64::from_str_radix(rest, 36)
        {
            max = max.max(n);
        }
    }
    let mut n = max + 1;
    let mut digits = Vec::new();
    while n > 0 {
        let d = (n % 36) as u32;
        digits.push(std::char::from_digit(d, 36).unwrap().to_ascii_uppercase());
        n /= 36;
    }
    while digits.len() < 4 {
        digits.push('0');
    }
    digits.reverse();
    format!("{pre}{}", digits.into_iter().collect::<String>())
}

impl Project {
    /// `value` printed as a Typst expression for `field`, typed by the kind of
    /// entry `id` when the project has it (see [`FieldValue::Auto`]).
    pub fn field_expr(&mut self, id: Option<&EntryId>, field: &str, value: &str) -> String {
        self.analyze();
        let types = id.map(|id| self.entry_kind_fields(id)).unwrap_or_default();
        format_field_value(value, types.get(field))
    }

    /// Rewrite one metadata field of an entry in place (by syntax tree;
    /// see [`set_meta_field`]). The file on disk is edited and the project
    /// updated. Returns the file path.
    pub fn set(&mut self, id: &EntryId, field: &str, value: FieldValue) -> Result<Utf8PathBuf, Diagnostic> {
        self.analyze();
        if !self.is_project_entry(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no project entry `{id}`")));
        }
        if field.is_empty() || !field.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
            return Err(Diagnostic::error(codes::E_SCHEMA, format!("invalid field name {field:?}")));
        }
        let path = self.entry_file(id).expect("project entries have files");
        let src = self.read_entry_text(&path)?;
        let expr = match value {
            FieldValue::Expr(e) => e,
            FieldValue::Auto(s) => {
                let types = self.entry_kind_fields(id);
                format_field_value(&s, types.get(field))
            }
        };
        // Completing a repeating todo advances it instead (crate::tasks).
        let new = match self.complete_repeating(id, field, &expr, &src) {
            Some(r) => r?,
            None => set_meta_field(&src, field, &expr)?,
        };
        if new != src {
            self.write_entry_text(&path, &new)?;
        }
        self.apply_changes(std::slice::from_ref(&path));
        Ok(path)
    }

    /// Create an entry of `kind` from one of its skeletons (default
    /// `default`), allocating the next `<id-prefix>-XXXX` ID, filling
    /// `$TITLE`, `$DATE`, `$DATETIME`, `$AUTHOR`, `$ID` and removing
    /// `$CURSOR` (its offset is returned), then setting `fields`.
    pub fn new_entry(
        &mut self,
        kind: &str,
        skeleton: Option<&str>,
        fields: &[(String, String)],
        title: Option<&str>,
    ) -> Result<NewEntry, Diagnostic> {
        self.new_entry_with(kind, skeleton, fields, title, &[])
    }

    /// [`Project::new_entry`], also filling user placeholders: `vars` maps
    /// `NAME` to text that replaces `$NAME` in the skeleton (markup-escaped,
    /// like `$TITLE`; longer names first). Used by action `create` edits.
    pub fn new_entry_with(
        &mut self,
        kind: &str,
        skeleton: Option<&str>,
        fields: &[(String, String)],
        title: Option<&str>,
        vars: &[(String, String)],
    ) -> Result<NewEntry, Diagnostic> {
        self.new_entry_at(kind, skeleton, fields, title, vars, None, None)
    }

    /// [`Project::new_entry_with`] with a chosen `id` (instead of the next
    /// `<id-prefix>-XXXX`) and directory (instead of the first entries
    /// root).
    #[allow(clippy::too_many_arguments)]
    pub fn new_entry_at(
        &mut self,
        kind: &str,
        skeleton: Option<&str>,
        fields: &[(String, String)],
        title: Option<&str>,
        vars: &[(String, String)],
        id: Option<&str>,
        dir: Option<&camino::Utf8Path>,
    ) -> Result<NewEntry, Diagnostic> {
        let kinds = self.kinds();
        let Some(k) = kinds.iter().find(|k| k.name == kind) else {
            let names: Vec<&str> = kinds.iter().map(|k| k.name.as_str()).collect();
            return Err(Diagnostic::error(codes::E_UNKNOWN_KIND, format!("unknown kind `{kind}`"))
                .with_note(format!("known kinds: {}", names.join(", "))));
        };
        let skel = match skeleton {
            Some(s) => k.skeletons.get(s).cloned().ok_or_else(|| {
                Diagnostic::error(codes::E_SCHEMA, format!("kind `{kind}` has no skeleton `{s}`"))
                    .with_note(format!("skeletons: {}", k.skeletons.keys().cloned().collect::<Vec<_>>().join(", ")))
            })?,
            None => match k.skeletons.get("default") {
                Some(s) => s.clone(),
                None if kind == "note" => "#helia.meta(title: [$TITLE])\n\n$CURSOR\n".to_string(),
                None => {
                    let decl = k.defined_in.as_ref().map(|d| d.to_string()).unwrap_or_default();
                    format!("#import \"{decl}\": {kind}\n#show: {kind}\n#helia.meta(title: [$TITLE])\n\n$CURSOR\n")
                }
            },
        };
        let id = match id {
            Some(i) => {
                if self.slots.contains_key(&EntryId::new(i)) {
                    return Err(Diagnostic::error(codes::E_ID_COLLISION, format!("an entry `{i}` exists")));
                }
                i.to_string()
            }
            None => next_id(&self.config.project.id_prefix, self.slots.keys().map(|k| k.as_str())),
        };
        let now = DateTime::now();
        let mut skel = dedent(&skel);
        let mut vars: Vec<&(String, String)> = vars.iter().collect();
        vars.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
        for (k, v) in vars {
            skel = skel.replace(&format!("${k}"), &markup_escape(v));
        }
        let text = skel
            .replace("$TITLE", &markup_escape(title.unwrap_or("")))
            .replace("$DATETIME", &now.to_string())
            .replace("$DATE", &self.today.to_string())
            .replace("$AUTHOR", self.config.project.author.as_deref().unwrap_or(""))
            .replace("$ID", &id);
        let cursor = text.find("$CURSOR");
        let text = text.replacen("$CURSOR", "", 1).replace("$CURSOR", "");
        let dir = match dir {
            Some(d) => d.to_owned(),
            None => self
                .config
                .entry_roots()
                .into_iter()
                .next()
                .ok_or_else(|| Diagnostic::error(codes::E_CONFIG, "no entry roots configured"))?,
        };
        std::fs::create_dir_all(&dir).map_err(|e| Diagnostic::error(codes::E_IO, format!("{dir}: {e}")))?;
        let path = dir.join(format!("{id}.hel"));
        if path.exists() {
            return Err(Diagnostic::error(codes::E_IO, format!("{path} already exists")));
        }
        helia_store::atomic_write(&path, text.as_bytes())
            .map_err(|e| Diagnostic::error(codes::E_IO, format!("{path}: {e}")))?;
        let eid = EntryId::new(&id);
        self.apply_changes(std::slice::from_ref(&path));
        for (f, v) in fields {
            self.set(&eid, f, FieldValue::Auto(v.clone()))?;
        }
        // Setting fields may move the cursor; recompute from the file.
        let cursor = if fields.is_empty() {
            cursor
        } else {
            cursor.map(|c| {
                let now = std::fs::read_to_string(&path).unwrap_or_default();
                c + now.len().saturating_sub(text.len())
            })
        };
        Ok(NewEntry { id: eid, path, cursor })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_value() {
        let src = "#helia.meta(\n  title: [A],   // the title\n  status:   \"pending\" , /* keep */\n)\nBody\n";
        let out = set_meta_field(src, "status", "\"done\"").unwrap();
        assert_eq!(out, src.replace("\"pending\"", "\"done\""));
    }

    #[test]
    fn inserts_multiline_and_inline() {
        let src = "#helia.meta(\n    title: [A],\n    tags: (\"x\",),\n)\n";
        let out = set_meta_field(src, "status", "\"done\"").unwrap();
        assert_eq!(out, "#helia.meta(\n    title: [A],\n    tags: (\"x\",),\n    status: \"done\",\n)\n");
        let src = "#helia.meta(title: [A])\n";
        assert_eq!(
            set_meta_field(src, "due", "\"2026-01-01\"").unwrap(),
            "#helia.meta(title: [A], due: \"2026-01-01\")\n"
        );
        let src = "#import \"x\": y\n#show: y\nBody\n";
        assert_eq!(
            set_meta_field(src, "status", "\"a\"").unwrap(),
            "#import \"x\": y\n#show: y\n#helia.meta(status: \"a\")\nBody\n"
        );
    }

    fn apply(src: &str, e: &MetaEdit) -> String {
        let mut out = src.to_string();
        for x in e.edits.iter().rev() {
            out.replace_range(x.start..x.end, &x.text);
        }
        out
    }

    #[test]
    fn meta_edit_reads_the_field_and_the_tags() {
        let src = "#helia.meta(title: [A], visibility: \"public\", tags: (\"x\", \"y\"))\n";
        let e = meta_edit(src, "visibility", &MetaOp::Read).unwrap();
        assert!(e.meta && e.edits.is_empty());
        assert_eq!(e.value.as_deref(), Some("\"public\""));
        assert_eq!(e.tags, ["x", "y"]);
        let e = meta_edit("Body\n", "visibility", &MetaOp::Read).unwrap();
        assert!(!e.meta && e.value.is_none() && e.tags.is_empty());
    }

    #[test]
    fn meta_edit_sets_a_field_with_one_small_edit() {
        let src = "#helia.meta(\n  title: [A], // keep\n  visibility: \"private\",\n)\nBody é\n";
        let e = meta_edit(src, "visibility", &MetaOp::Set("\"public\"".into())).unwrap();
        assert_eq!(e.edits.len(), 1);
        assert_eq!(e.value.as_deref(), Some("\"private\""));
        assert_eq!(apply(src, &e), src.replace("private", "public"));
        // A new field follows the call's layout.
        let e = meta_edit(src, "due", &MetaOp::Set("\"2026-12-01\"".into())).unwrap();
        assert_eq!(apply(src, &e), src.replace("\"private\",", "\"private\",\n  due: \"2026-12-01\","));
        // The same value again: no edit.
        let e = meta_edit(src, "visibility", &MetaOp::Set("\"private\"".into())).unwrap();
        assert!(e.edits.is_empty());
        assert!(meta_edit(src, "a b", &MetaOp::Read).is_err());
    }

    #[test]
    fn meta_edit_adds_tags_in_the_layout_and_keeps_the_rest() {
        let add = |src: &str, tag: &str| apply(src, &meta_edit(src, "", &MetaOp::AddTag(tag.into())).unwrap());
        assert_eq!(
            add("#helia.meta(title: [A], tags: (\"x\",))\n", "y"),
            "#helia.meta(title: [A], tags: (\"x\", \"y\",))\n"
        );
        assert_eq!(add("#helia.meta(tags: (\"x\", \"y\"))", "z"), "#helia.meta(tags: (\"x\", \"y\", \"z\"))");
        assert_eq!(add("#helia.meta(tags: ())", "z"), "#helia.meta(tags: (\"z\",))");
        assert_eq!(add("#helia.meta(tags: \"x\")", "z"), "#helia.meta(tags: (\"x\", \"z\"))");
        assert_eq!(
            add("#helia.meta(\n  tags: (\n    \"x\",\n  ),\n)\n", "a\"b"),
            "#helia.meta(\n  tags: (\n    \"x\",\n    \"a\\\"b\",\n  ),\n)\n"
        );
        // No tags field: one is added; a content block with a comma or a paren stays.
        assert_eq!(add("#helia.meta(title: [A, (b)])\n", "z"), "#helia.meta(title: [A, (b)], tags: (\"z\",))\n");
        // Already there: nothing to do.
        let src = "#helia.meta(tags: (\"x\",))";
        let e = meta_edit(src, "", &MetaOp::AddTag("x".into())).unwrap();
        assert!(e.edits.is_empty());
        // Not a list of strings: refused, nothing changed.
        assert!(meta_edit("#helia.meta(tags: f())", "", &MetaOp::AddTag("x".into())).is_err());
    }

    #[test]
    fn meta_edit_removes_tags() {
        let rm = |src: &str, tag: &str| apply(src, &meta_edit(src, "", &MetaOp::RemoveTag(tag.into())).unwrap());
        assert_eq!(rm("#helia.meta(tags: (\"x\", \"y\", \"z\"))", "y"), "#helia.meta(tags: (\"x\", \"z\"))");
        assert_eq!(rm("#helia.meta(tags: (\"x\", \"y\", \"z\"))", "z"), "#helia.meta(tags: (\"x\", \"y\"))");
        assert_eq!(rm("#helia.meta(tags: (\"x\", \"y\"))", "x"), "#helia.meta(tags: (\"y\",))");
        assert_eq!(rm("#helia.meta(tags: (\"x\",))", "x"), "#helia.meta(tags: ())");
        assert_eq!(rm("#helia.meta(tags: \"x\")", "x"), "#helia.meta(tags: ())");
        assert_eq!(rm("#helia.meta(tags: (\"x\",))", "q"), "#helia.meta(tags: (\"x\",))");
    }

    #[test]
    fn diff_edits_keep_character_boundaries() {
        assert_eq!(diff_edit("aé", "aè"), Some(TextEdit { start: 1, end: 3, text: "è".into() }));
        assert_eq!(diff_edit("abc", "abc"), None);
        assert_eq!(diff_edit("aa", "aaa"), Some(TextEdit { start: 2, end: 2, text: "a".into() }));
    }

    #[test]
    fn ids_and_values() {
        assert_eq!(next_id("sss", ["sss-0009", "sss-000Z", "other-ZZZZ"]), "sss-0010");
        assert_eq!(next_id("helia", []), "helia-0001");
        assert_eq!(format_field_value("done", Some(&FieldType::Enum(vec![]))), "\"done\"");
        assert_eq!(format_field_value("a, b", Some(&FieldType::List(Box::new(FieldType::String)))), "(\"a\", \"b\")");
        assert_eq!(format_field_value("4", None), "4");
        assert_eq!(format_field_value("hello world", None), "\"hello world\"");
        assert_eq!(format_field_value("A *b*", Some(&FieldType::Content)), "[A \\*b\\*]");
    }
}
