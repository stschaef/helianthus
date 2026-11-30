//! Printing evaluated trees ([`Doc`]) as typst-subset `.hel` source.

use std::collections::HashSet;

use crate::ir::{C, Doc, DxArg, DxAtom, DxQuery, DxRule, Flags, Prim, plain_text, tex_string};
use crate::math::{self, MacroTable};

/// Base kinds shipped in `@base/<kind>` (docs/internals.md).
pub const BASE_KINDS: &[&str] = &[
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "proof",
    "example",
    "remark",
    "reference",
    "daily",
    "journal",
    "todo",
];

/// The document class Forester puts before a `\tex` preamble.
const FORESTER_DOCUMENTCLASS: &str = "\\documentclass[crop,dvisvgm]{standalone}";

/// Fields of `helia.meta` the converter sets itself; Forester `\meta` keys
/// with these names are renamed to `forester-<key>`.
const RESERVED_META: &[&str] = &[
    "title",
    "author",
    "date",
    "tags",
    "taxon",
    "visibility",
    "status",
    "due",
    "priority",
    "contributors",
    "kind",
    "year",
    "month",
    "entry-type",
    "forester-date",
    "subtree-of",
];

/// Names of the typst standard library a glob import of a converted macro
/// entry must not shadow; macros with these names get a `_` suffix.
const TYPST_STD: &[&str] = &[
    "table",
    "grid",
    "text",
    "box",
    "block",
    "image",
    "heading",
    "par",
    "terms",
    "footnote",
    "smallcaps",
    "strike",
    "sub",
    "super",
    "highlight",
    "lorem",
    "numbering",
    "repr",
    "type",
    "str",
    "int",
    "float",
    "range",
    "calc",
    "datetime",
    "json",
    "yaml",
    "toml",
    "place",
    "align",
    "pad",
    "stack",
    "columns",
    "h",
    "v",
    "line",
    "rect",
    "circle",
    "path",
    "polygon",
    "ellipse",
    "square",
    "rotate",
    "scale",
    "move",
    "hide",
    "page",
    "document",
    "outline",
    "bibliography",
    "cite",
    "ref",
    "label",
    "metadata",
    "state",
    "counter",
    "query",
    "locate",
    "measure",
    "layout",
    "plugin",
    "read",
    "eval",
    "panic",
    "assert",
    "sym",
    "emoji",
    "math",
    "color",
    "rgb",
    "luma",
    "gradient",
    "stroke",
    "html",
    "selector",
    "array",
    "dictionary",
    "content",
    "bytes",
    "version",
    "duration",
    "regex",
    "arguments",
    "function",
    "module",
    "symbol",
    "parbreak",
    "linebreak",
    "pagebreak",
    "colbreak",
    "upper",
    "lower",
    "underline",
    "overline",
];

const TYPST_KEYWORDS: &[&str] = &[
    "none", "auto", "true", "false", "not", "and", "or", "let", "set", "show", "context", "if", "else", "for", "in",
    "while", "break", "continue", "return", "import", "include", "as",
];

/// A math site the converter could not translate (it becomes a `katex` call).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FlaggedSite {
    /// The Forester tree the site comes from.
    pub tree: String,
    /// The entry the site ended up in (differs from `tree` for split subtrees).
    pub entry: String,
    /// 1-based line in the `.tree` source.
    pub line: u32,
    /// The TeX after macro expansion.
    pub tex: String,
    pub reason: String,
    pub display: bool,
    /// Byte range of the fallback call in the emitted entry.
    pub range: Option<(usize, usize)>,
    /// The emitted fallback call.
    pub call: String,
}

/// Options for printing.
pub struct EmitOpts<'a> {
    pub macros: &'a MacroTable,
    /// IDs known to exist (used to allocate subtree IDs without collisions).
    pub known_ids: &'a HashSet<String>,
    /// The tree lives under a directory Forester publishes (e.g. `public/`).
    pub public: bool,
    /// Header comment naming the source file.
    pub source_path: Option<String>,
}

/// Counters and findings of one tree's emission.
#[derive(Default, Debug)]
pub struct EmitStats {
    pub math_translated: usize,
    pub flagged: Vec<FlaggedSite>,
    pub warnings: Vec<String>,
    pub subtrees_split: usize,
    pub macros_exported: usize,
    pub macros_skipped: Vec<String>,
}

/// A macro to export as a typst function from a macro entry.
pub struct MacroDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<C>,
}

/// Typst identifier for a Forester name.
pub fn typst_ident(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            out.push(c);
        } else if c == '/' || c == '.' {
            out.push('-');
        } else {
            out.push('_');
        }
    }
    if out.is_empty() || out.starts_with(|c: char| c.is_ascii_digit() || c == '-') {
        out.insert(0, 'm');
    }
    if TYPST_KEYWORDS.contains(&out.as_str()) {
        out.push('_');
    }
    out
}

/// Escape a string as a typst string literal (with quotes).
pub fn str_lit(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A raw block with the given language (none if empty).
pub fn raw_block(lang: &str, text: &str) -> String {
    let fence = "`".repeat(longest_backtick_run(text).max(2) + 1);
    format!("{fence}{lang}\n{text}\n{fence}")
}

/// An inline raw span.
pub fn raw_inline(text: &str) -> String {
    if text.is_empty() {
        return String::new();
    }
    if !text.contains('`') && !text.contains('\n') {
        return format!("`{text}`");
    }
    let fence = "`".repeat(longest_backtick_run(text).max(2) + 1);
    format!("{fence} {text} {fence}")
}

fn longest_backtick_run(s: &str) -> usize {
    let mut best = 0;
    let mut cur = 0;
    for c in s.chars() {
        if c == '`' {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}

/// Escape text for typst markup. Whitespace runs collapse to one space, or
/// to one newline when they contain a line break. Line starts that typst
/// would read as markup (`- `, `= `, `1.`) are escaped.
pub fn escape_markup(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            let mut nl = false;
            while i < chars.len() && chars[i].is_whitespace() {
                nl |= chars[i] == '\n';
                i += 1;
            }
            out.push(if nl { '\n' } else { ' ' });
            continue;
        }
        let next = chars.get(i + 1).copied();
        match c {
            '\\' | '#' | '$' | '*' | '_' | '@' | '<' | '[' | ']' | '`' | '~' => {
                out.push('\\');
                out.push(c);
            }
            '/' if matches!(next, Some('/') | Some('*')) => out.push_str("\\/"),
            '-' if matches!(next, Some('-') | Some('?')) => out.push_str("\\-"),
            '.' if next == Some('.') && chars.get(i + 2) == Some(&'.') => {
                out.push_str("\\...");
                i += 3;
                continue;
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// Escape markup-significant line starts in already-escaped markup.
fn escape_line_starts(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (k, line) in s.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
        }
        out.push_str(&escape_line_start(line));
    }
    out
}

fn escape_line_start(line: &str) -> String {
    let t = line;
    if t.starts_with(['=', '-', '+', '/']) {
        return format!("\\{t}");
    }
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && t[digits.len()..].starts_with('.') {
        return format!("{digits}\\{}", &t[digits.len()..]);
    }
    t.to_string()
}

#[derive(Clone, Debug)]
enum Piece {
    /// Escaped markup text.
    Text(String),
    /// An embedded code expression (`#...`); the next character must not
    /// continue it.
    Code(String),
    /// Self-delimited markup (math, raw).
    Markup(String),
    Emph(String),
    Strong(String),
    /// `@id`, degraded to `#helia.link("id")` when the next character would
    /// continue the label.
    RefAt(String),
}

fn is_label_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.')
}

fn join_pieces(pieces: Vec<Piece>) -> String {
    // Merge adjacent text.
    let mut merged: Vec<Piece> = Vec::new();
    for p in pieces {
        match (merged.last_mut(), p) {
            (Some(Piece::Text(a)), Piece::Text(b)) => a.push_str(&b),
            (_, p) => merged.push(p),
        }
    }
    // The first two characters a piece renders to (approximately).
    let prefix = |p: &Piece| -> String {
        match p {
            Piece::Text(t) | Piece::Code(t) | Piece::Markup(t) => t.chars().take(2).collect(),
            Piece::Emph(_) | Piece::Strong(_) => "#".into(),
            Piece::RefAt(_) => "@".into(),
        }
    };
    let mut out = String::new();
    // Whether the previous piece ended with an embedded code expression.
    let mut after_code = false;
    for (k, p) in merged.iter().enumerate() {
        let next = merged.get(k + 1).map(prefix).unwrap_or_default();
        let next_char = next.chars().next();
        let prev = out.chars().last();
        let mut code = false;
        match p {
            Piece::Text(t) => {
                if after_code && t.starts_with(['.', '(', '[']) {
                    out.push('\\');
                }
                out.push_str(t);
            }
            Piece::Code(c) => {
                out.push_str(c);
                code = true;
            }
            Piece::Markup(m) => out.push_str(m),
            Piece::RefAt(id) => {
                // typst excludes a trailing `.`/`:` from a reference label.
                let mut nc = next.chars();
                let continues = match (nc.next(), nc.next()) {
                    (Some(c), _) if c.is_alphanumeric() || c == '_' || c == '-' => true,
                    (Some('.' | ':'), Some(d)) => d.is_alphanumeric() || d == '_',
                    _ => false,
                };
                if continues || !id.chars().all(is_label_char) || id.ends_with(['.', ':']) || id.is_empty() {
                    out.push_str(&format!("#helia.link({})", str_lit(id)));
                    code = true;
                } else {
                    out.push('@');
                    out.push_str(id);
                }
            }
            Piece::Emph(inner) | Piece::Strong(inner) => {
                let (delim, func) = if matches!(p, Piece::Emph(_)) { ('_', "emph") } else { ('*', "strong") };
                let prev_ok = prev.is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c));
                let next_ok = next_char.is_none_or(|c| c.is_whitespace() || ".,;:!?)]}\"'".contains(c));
                let inner_ok = !inner.is_empty()
                    && !inner.starts_with(char::is_whitespace)
                    && !inner.ends_with(char::is_whitespace)
                    && !inner.contains('\n')
                    && !inner.ends_with('\\');
                if prev_ok && next_ok && inner_ok {
                    out.push(delim);
                    out.push_str(inner);
                    out.push(delim);
                } else {
                    out.push_str(&format!("#{func}[{inner}]"));
                    code = true;
                }
            }
        }
        after_code = code;
    }
    out
}

/// Is this link destination a Forester tree address (as opposed to a URL)?
pub fn is_local_dest(dest: &str) -> bool {
    let has_scheme = dest.find(':').is_some_and(|i| {
        let s = &dest[..i];
        !s.is_empty()
            && s.starts_with(|c: char| c.is_ascii_alphabetic())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    });
    !has_scheme
        && !dest.contains(['/', crate::ir::ASSET_MARK, crate::ir::PARAM_MARK])
        && !dest.starts_with('#')
        && !dest.is_empty()
}

fn asset_name(path: &str) -> String {
    let p = path.trim().trim_start_matches("./");
    p.strip_prefix("assets/").unwrap_or(p).to_string()
}

const BLOCK_HTML: &[&str] = &[
    "div",
    "table",
    "tr",
    "td",
    "th",
    "thead",
    "tbody",
    "hr",
    "iframe",
    "section",
    "ul",
    "ol",
    "li",
    "p",
    "figure",
    "blockquote",
    "pre",
    "details",
    "summary",
    "video",
    "audio",
    "block",
    "row",
    "br",
];

/// The printer for one root tree and the subtrees split out of it.
pub struct Emitter<'a> {
    opts: &'a EmitOpts<'a>,
    root: String,
    counter: usize,
    allocated: HashSet<String>,
    /// Rules executed in the root tree (`\execute`), prepended to queries.
    rules: Vec<DxRule>,
    pub stats: EmitStats,
    /// Output entries in order: the root first.
    pub entries: Vec<(String, String)>,
    // Per-entry state.
    uses_katex: bool,
    uses_latex: bool,
    /// `tex` from `@base/latex` (tikz-cd math).
    uses_tex: bool,
    /// A macro parameter ended up inside raw LaTeX (cannot be a typst function).
    param_in_raw: bool,
    tree: String,
    parent_info: Option<Doc>,
    split_from: Option<(String, bool)>,
}

impl<'a> Emitter<'a> {
    pub fn new(opts: &'a EmitOpts<'a>, root: &str) -> Self {
        Emitter {
            opts,
            root: root.to_string(),
            counter: 0,
            allocated: HashSet::new(),
            rules: Vec::new(),
            stats: EmitStats::default(),
            entries: Vec::new(),
            uses_katex: false,
            uses_latex: false,
            uses_tex: false,
            param_in_raw: false,
            tree: root.to_string(),
            parent_info: None,
            split_from: None,
        }
    }

    /// Print the root doc (and its subtrees) with exported macro functions.
    pub fn emit_root(&mut self, doc: &Doc, macros: &[MacroDef]) {
        self.rules = doc.rules.clone();
        self.parent_info = Some(Doc {
            id: doc.id.clone(),
            authors: doc.authors.clone(),
            date: doc.date.clone(),
            tags: doc.tags.iter().filter(|t| *t == "private" || *t == "draft").cloned().collect(),
            ..Doc::default()
        });
        let id = doc.id.clone().unwrap_or_else(|| self.root.clone());
        self.emit_doc(&id, doc, None, macros);
        // Root first.
        if let Some(pos) = self.entries.iter().position(|(i, _)| *i == id) {
            let e = self.entries.remove(pos);
            self.entries.insert(0, e);
        }
    }

    fn alloc_id(&mut self) -> String {
        loop {
            self.counter += 1;
            let id = format!("{}-{}", self.root, self.counter);
            if !self.opts.known_ids.contains(&id) && !self.allocated.contains(&id) {
                self.allocated.insert(id.clone());
                return id;
            }
        }
    }

    fn emit_doc(&mut self, id: &str, doc: &Doc, parent: Option<&Doc>, macros: &[MacroDef]) {
        let split = self.split_from.take();
        let saved = (self.uses_katex, self.uses_latex, std::mem::replace(&mut self.tree, id.to_string()));
        self.uses_katex = false;
        self.uses_latex = false;
        let saved_tex = std::mem::replace(&mut self.uses_tex, false);
        // Reserve the slot so a parent precedes its split subtrees.
        let slot = self.entries.len();
        self.entries.push((id.to_string(), String::new()));

        let mut lets = Vec::new();
        for m in macros {
            if let Some(l) = self.macro_let(m) {
                lets.push(l);
                self.stats.macros_exported += 1;
            }
        }
        let body = self.blocks(&doc.body);
        let anonymous_of = split.as_ref().filter(|(_, anon)| *anon).map(|(p, _)| p.clone());
        let meta = self.meta(doc, parent, anonymous_of.as_deref());

        let mut out = String::new();
        if let Some(p) = &self.opts.source_path
            && parent.is_none()
        {
            out.push_str(&format!("// Converted from Forester: {p}\n"));
        } else if let Some((p, anonymous)) = &split {
            let a = if *anonymous { "an anonymous" } else { "a" };
            out.push_str(&format!("// Split from {a} \\subtree of {p}.\n"));
        }
        let kind = self.kind_of(doc);
        if let Some(k) = &kind {
            out.push_str(&format!("#import \"@base/{k}\": {k}\n"));
        }
        if self.uses_katex {
            out.push_str("#import \"@base/katex\": katex\n");
        }
        match (self.uses_latex, self.uses_tex) {
            (true, true) => out.push_str("#import \"@base/latex\": latex, tex\n"),
            (true, false) => out.push_str("#import \"@base/latex\": latex\n"),
            (false, true) => out.push_str("#import \"@base/latex\": tex\n"),
            (false, false) => {}
        }
        let mut seen = HashSet::new();
        for (imp, public) in &doc.imports {
            if seen.insert(imp.clone()) {
                if *public {
                    out.push_str(&format!("#import {}: * // \\export in Forester\n", str_lit(imp)));
                } else {
                    out.push_str(&format!("#import {}: *\n", str_lit(imp)));
                }
            }
        }
        if let Some(k) = &kind {
            out.push_str(&format!("#show: {k}\n"));
        }
        out.push_str(&meta);
        out.push('\n');
        if !lets.is_empty() {
            out.push('\n');
            out.push_str(&lets.join("\n"));
            out.push('\n');
        }
        if !body.is_empty() {
            out.push('\n');
            out.push_str(&body.join("\n\n"));
            out.push('\n');
        }
        // Locate the fallback calls of this entry for diagnostics.
        let mut claimed: Vec<usize> = Vec::new();
        for f in self.stats.flagged.iter_mut().filter(|f| f.entry == id && f.range.is_none()) {
            let mut from = 0;
            while let Some(k) = out[from..].find(&f.call) {
                let at = from + k;
                if !claimed.contains(&at) {
                    claimed.push(at);
                    f.range = Some((at, at + f.call.len()));
                    break;
                }
                from = at + 1;
            }
        }
        self.entries[slot].1 = out;
        self.uses_tex = saved_tex;
        (self.uses_katex, self.uses_latex, self.tree) = saved;
    }

    fn kind_of(&self, doc: &Doc) -> Option<String> {
        let taxon = doc.taxon.as_deref().map(str::to_lowercase);
        if let Some(t) = &taxon
            && BASE_KINDS.contains(&t.as_str())
        {
            return Some(t.clone());
        }
        if taxon.is_none() && status_of(doc).is_some() {
            return Some("todo".into());
        }
        None
    }

    /// `anonymous_of`: the tree an anonymous `\subtree` was split from; the
    /// entry records it as `subtree-of` (Forester queries never return such
    /// subtrees, and converted `is-node`/`is-article` queries exclude them).
    fn meta(&mut self, doc: &Doc, parent: Option<&Doc>, anonymous_of: Option<&str>) -> String {
        let mut fields: Vec<(String, String)> = Vec::new();
        if let Some(t) = &doc.title
            && !t.is_empty()
        {
            let t = self.inline(t);
            fields.push(("title".into(), format!("[{}]", t.replace('\n', " "))));
        }
        let authors = if doc.authors.is_empty() {
            parent.map(|p| p.authors.clone()).unwrap_or_default()
        } else {
            doc.authors.clone()
        };
        match authors.len() {
            0 => {}
            1 if self.kind_of(doc).as_deref() != Some("reference") => {
                fields.push(("author".into(), str_lit(&authors[0])))
            }
            _ => fields.push(("author".into(), array(&authors))),
        }
        if !doc.contributors.is_empty() {
            fields.push(("contributors".into(), array(&doc.contributors)));
        }
        let is_reference = self.kind_of(doc).as_deref() == Some("reference");
        let date = doc.date.clone().or_else(|| parent.and_then(|p| p.date.clone()));
        if let Some(d) = date {
            let d = d.trim().to_string();
            match partial_date(&d) {
                // A full date (or datetime) stays a date.
                None => {
                    fields.push(("date".into(), str_lit(&d)));
                    if is_reference && let Some(y) = d.get(..4).filter(|y| y.bytes().all(|b| b.is_ascii_digit())) {
                        fields.push(("year".into(), y.trim_start_matches('0').to_string()));
                    }
                }
                // "1984" / "2023-06": references have `year` and `month`
                // fields; other kinds keep the text under `forester-date`.
                Some((y, m)) if is_reference => {
                    fields.push(("year".into(), y.to_string()));
                    if let Some(m) = m {
                        fields.push(("month".into(), m.to_string()));
                    }
                }
                Some(_) => {
                    self.stats.warnings.push(format!("{}: partial date `{d}` kept as `forester-date`", self.tree));
                    fields.push(("forester-date".into(), str_lit(&d)));
                }
            }
        }
        if is_reference && let Some(t) = bibtex_entry_type(doc) {
            fields.push(("entry-type".into(), str_lit(t)));
        }
        let mut tags: Vec<String> = Vec::new();
        for t in &doc.tags {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
        if (self.uses_katex || self.uses_tex) && !tags.iter().any(|t| t == "migrate-math") {
            tags.push("migrate-math".into());
        }
        if !tags.is_empty() {
            fields.push(("tags".into(), array(&tags)));
        }
        let visibility = visibility_of(doc).or_else(|| parent.and_then(visibility_of)).or(if self.opts.public {
            Some("public")
        } else {
            None
        });
        if let Some(v) = visibility {
            fields.push(("visibility".into(), str_lit(v)));
        }
        if let Some(p) = anonymous_of {
            fields.push(("subtree-of".into(), str_lit(p)));
        }
        let kind = self.kind_of(doc);
        if let Some(t) = &doc.taxon
            && kind.as_deref() != Some(t.to_lowercase().as_str())
        {
            fields.push(("taxon".into(), str_lit(t)));
        }
        if let Some(s) = status_of(doc) {
            fields.push(("status".into(), str_lit(s)));
        }
        for (k, v) in &doc.metas {
            let key = k.trim();
            match key {
                "status" => continue,
                "due" if kind.as_deref() == Some("todo") => {
                    fields.push(("due".into(), str_lit(plain_text(v).trim())));
                    continue;
                }
                "priority" if kind.as_deref() == Some("todo") => {
                    let p = plain_text(v).trim().to_lowercase();
                    let p = match p.as_str() {
                        "low" | "medium" | "high" => p,
                        "med" | "normal" => "medium".into(),
                        "urgent" | "critical" => "high".into(),
                        _ => {
                            fields.push(("forester-priority".into(), str_lit(&p)));
                            continue;
                        }
                    };
                    fields.push(("priority".into(), str_lit(&p)));
                    continue;
                }
                // `\meta{author}{false}` hides the author line in Forester's
                // theme; `@base/note` reads `show-author: false`.
                "author" if plain_text(v).trim() == "false" => {
                    fields.push(("show-author".into(), "false".into()));
                    continue;
                }
                // The reference kind calls a reference's web address `url`.
                "external"
                    if is_reference
                        && !v.is_empty()
                        && v.iter().all(|c| matches!(c, C::Text(_)))
                        && !doc.metas.iter().any(|(k, _)| k.trim() == "url") =>
                {
                    fields.push(("url".into(), str_lit(plain_text(v).trim())));
                    continue;
                }
                _ => {}
            }
            let mut name = typst_ident(key);
            if name != key {
                self.stats.warnings.push(format!("{}: meta key `{key}` renamed to `{name}`", self.tree));
            }
            if RESERVED_META.contains(&name.as_str()) {
                name = format!("forester-{name}");
            }
            let value = self.meta_value(v);
            fields.push((name, value));
        }
        let one_line: Vec<String> = fields.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        let joined = one_line.join(", ");
        if joined.len() + 15 <= 100 && !joined.contains('\n') {
            format!("#helia.meta({joined})")
        } else {
            let mut s = String::from("#helia.meta(\n");
            for f in one_line {
                s.push_str("  ");
                s.push_str(&f);
                s.push_str(",\n");
            }
            s.push(')');
            s
        }
    }

    fn meta_value(&mut self, v: &[C]) -> String {
        match v {
            [] => "\"\"".into(),
            [C::RouteAsset(p)] => format!("helia.asset({})", str_lit(&asset_name(p))),
            [C::Verbatim(t)] => str_lit(t),
            _ if v.iter().all(|c| matches!(c, C::Text(_))) => {
                let t = plain_text(v);
                let t = t.trim();
                match t {
                    "true" | "false" => t.to_string(),
                    _ => str_lit(t),
                }
            }
            _ => format!("[{}]", self.inline(v).replace('\n', " ")),
        }
    }

    fn macro_let(&mut self, m: &MacroDef) -> Option<String> {
        let mut name = typst_ident(&m.name);
        if math::EMITTED_NAMES.contains(&name.as_str()) || TYPST_STD.contains(&name.as_str()) {
            name.push('_');
        }
        let params: Vec<String> = m.params.iter().map(|p| typst_ident(p)).collect();
        let head = if params.is_empty() { name.clone() } else { format!("{name}({})", params.join(", ")) };
        let saved = (self.uses_katex, self.stats.flagged.len(), self.stats.subtrees_split, self.stats.math_translated);
        let saved_tex = self.uses_tex;
        let saved_latex = self.uses_latex;
        let has_block = m.body.iter().any(is_block);
        let body = match m.body.as_slice() {
            [] => Some("[]".to_string()),
            [C::Verbatim(t)] if t.contains('\n') => Some(raw_block("latex", t)),
            [C::Verbatim(t)] => Some(format!("raw({})", str_lit(t))),
            _ if m.body.iter().any(|c| matches!(c, C::Subtree { .. } | C::Query { .. })) => None,
            _ if has_block => {
                let b = self.blocks(&m.body);
                Some(format!("[\n{}\n]", indent(&b.join("\n\n"), 2)))
            }
            _ => Some(format!("[{}]", self.inline(&m.body))),
        };
        let failed = self.stats.flagged.len() > saved.1 || self.stats.subtrees_split > saved.2 || self.param_in_raw;
        self.param_in_raw = false;
        // Macro bodies do not count as math sites of the forest.
        self.stats.flagged.truncate(saved.1);
        self.stats.math_translated = saved.3;
        self.uses_katex = saved.0;
        self.uses_tex = saved_tex;
        if failed {
            // The macro becomes a comment: its `latex` calls are not emitted.
            self.uses_latex = saved_latex;
        }
        match body {
            Some(b) if !failed => Some(format!("#let {head} = {b}")),
            _ => {
                self.stats.macros_skipped.push(format!("{}: \\{}", self.tree, m.name));
                Some(format!(
                    "// \\{} (not converted: its body uses LaTeX outside the typst subset or creates subtrees)",
                    m.name
                ))
            }
        }
    }

    // ------------------------------------------------------------- blocks

    fn blocks(&mut self, cs: &[C]) -> Vec<String> {
        let mut out = Vec::new();
        let mut buf: Vec<C> = Vec::new();
        for c in cs {
            if let C::Text(t) = c
                && (t.contains("\n\n") || t.contains("\n\r\n"))
            {
                let parts: Vec<&str> = t.split("\n\n").collect();
                for (k, part) in parts.iter().enumerate() {
                    if k > 0 {
                        self.flush(&mut buf, &mut out);
                    }
                    if !part.is_empty() {
                        buf.push(C::Text(part.to_string()));
                    }
                }
                continue;
            }
            if is_block(c) {
                self.flush(&mut buf, &mut out);
                self.block(c, &mut out);
            } else {
                buf.push(c.clone());
            }
        }
        self.flush(&mut buf, &mut out);
        out
    }

    fn flush(&mut self, buf: &mut Vec<C>, out: &mut Vec<String>) {
        if buf.iter().all(|c| matches!(c, C::Text(t) if t.trim().is_empty())) {
            buf.clear();
            return;
        }
        let cs = crate::eval::trim_ws(std::mem::take(buf));
        let s = self.inline(&cs);
        let s = s.trim();
        if !s.is_empty() {
            out.push(escape_line_starts(s));
        }
    }

    fn block(&mut self, c: &C, out: &mut Vec<String>) {
        match c {
            C::Prim(Prim::P, b) => {
                let bs = self.blocks(b);
                out.extend(bs);
            }
            C::Prim(p @ (Prim::Ul | Prim::Ol), b) => {
                let marker = if *p == Prim::Ul { "- " } else { "+ " };
                let mut items = Vec::new();
                let mut stray = Vec::new();
                for x in b {
                    match x {
                        C::Prim(Prim::Li, li) => {
                            if !stray.is_empty() {
                                items.push(self.blocks(&std::mem::take(&mut stray)));
                            }
                            items.push(self.blocks(li));
                        }
                        C::Text(t) if t.trim().is_empty() => {}
                        x => stray.push(x.clone()),
                    }
                }
                if !stray.is_empty() {
                    items.push(self.blocks(&stray));
                }
                let mut lines = Vec::new();
                for item in items {
                    lines.push(list_item(marker, &item));
                }
                if !lines.is_empty() {
                    out.push(lines.join("\n"));
                }
            }
            C::Prim(Prim::Li, b) => {
                let bs = self.blocks(b);
                out.push(list_item("- ", &bs));
            }
            C::Prim(Prim::Blockquote, b) => {
                let bs = self.blocks(b);
                out.push(format!("#quote(block: true)[\n{}\n]", indent(&bs.join("\n\n"), 2)));
            }
            C::Prim(Prim::Pre, b) => out.push(raw_block("", &plain_text(b))),
            C::Prim(Prim::Figure, b) => {
                let (caps, body): (Vec<C>, Vec<C>) =
                    b.iter().cloned().partition(|x| matches!(x, C::Prim(Prim::Figcaption, _)));
                let bs = self.blocks(&body);
                let mut s = format!("#figure(\n  [\n{}\n  ]", indent(&bs.join("\n\n"), 4));
                if let Some(C::Prim(_, cap)) = caps.first() {
                    s.push_str(&format!(",\n  caption: [{}]", self.inline(cap).replace('\n', " ")));
                }
                s.push_str(",\n)");
                out.push(s);
            }
            C::Prim(Prim::Figcaption, b) => {
                let s = self.inline(b);
                out.push(escape_line_starts(s.trim()));
            }
            C::Verbatim(v) => out.push(raw_block("", v)),
            C::Transclude { id, flags } => {
                let target = match id.strip_prefix(crate::ir::PARAM_MARK) {
                    Some(p) => typst_ident(p),
                    None => str_lit(id),
                };
                out.push(format!("#helia.transclude({target}{})", flag_args(flags)))
            }
            C::Subtree { doc, flags } => {
                let id = doc.id.clone().unwrap_or_else(|| self.alloc_id());
                self.stats.subtrees_split += 1;
                let parent_doc = self.current_parent_stub();
                self.split_from = Some((self.tree.clone(), doc.id.is_none()));
                self.emit_doc(&id, doc, Some(&parent_doc), &[]);
                out.push(format!("#helia.transclude({}{})", str_lit(&id), flag_args(flags)));
            }
            C::Query { query, flags, limit } => {
                let program = datalog_program(query, &self.rules, limit.as_deref());
                let mut args = String::from("r.");
                args.push_str(&typst_ident(&query.var));
                let expanded = flags.expanded.unwrap_or(false);
                out.push(format!(
                    "#for r in helia.query({}) {{\n  helia.transclude({args}, expanded: {expanded})\n}}",
                    raw_block("", &program)
                ));
            }
            C::Tex { preamble, body } => {
                self.uses_latex = true;
                if body.contains("\\fxparam{") || preamble.contains("\\fxparam{") {
                    self.param_in_raw = true;
                }
                // Forester wraps `\tex` in `\documentclass[crop,dvisvgm]{standalone}`
                // + preamble; `@base/latex` expects the whole preamble.
                let preamble = if preamble.contains("\\documentclass") {
                    preamble.trim_matches('\n').to_string()
                } else {
                    format!("{FORESTER_DOCUMENTCLASS}\n{}", preamble.trim_matches('\n'))
                };
                out.push(format!(
                    "#latex(\n  src: {}.text,\n  preamble: {}.text,\n)",
                    indent_tail(&raw_block("latex", body.trim_matches('\n')), 2),
                    indent_tail(&raw_block("latex", &preamble), 2)
                ));
            }
            C::Xml { prefix, name, attrs, body } => {
                let tag = xml_tag(prefix.as_deref(), name);
                let attrs = self.xml_attrs(attrs);
                let bs = self.blocks(body);
                if bs.is_empty() {
                    out.push(format!("#helia.html({}, {attrs}, [])", str_lit(&tag)));
                } else {
                    out.push(format!("#helia.html({}, {attrs}, [\n{}\n])", str_lit(&tag), indent(&bs.join("\n\n"), 2)));
                }
            }
            other => {
                let s = self.inline(std::slice::from_ref(other));
                if !s.trim().is_empty() {
                    out.push(s);
                }
            }
        }
    }

    fn current_parent_stub(&self) -> Doc {
        // Subtrees inherit author, date and visibility from the root entry.
        self.parent_info.clone().unwrap_or_default()
    }

    fn xml_attrs(&mut self, attrs: &[(String, Vec<C>)]) -> String {
        if attrs.is_empty() {
            return "(:)".into();
        }
        let parts: Vec<String> = attrs
            .iter()
            .map(|(k, v)| {
                let val = match v.as_slice() {
                    [C::RouteAsset(p)] => format!("helia.asset({}).url", str_lit(&asset_name(p))),
                    _ if v.iter().all(|c| matches!(c, C::Text(_) | C::Verbatim(_))) => str_lit(plain_text(v).trim()),
                    _ => format!("[{}]", self.inline(v).replace('\n', " ")),
                };
                format!("{}: {val}", str_lit(k))
            })
            .collect();
        format!("({})", parts.join(", "))
    }

    // ------------------------------------------------------------- inline

    /// Print inline content as markup.
    pub fn inline(&mut self, cs: &[C]) -> String {
        let mut pieces = Vec::new();
        for c in cs {
            self.piece(c, &mut pieces);
        }
        join_pieces(pieces)
    }

    fn math(&mut self, display: bool, body: &[C], line: u32) -> Piece {
        let tex = tex_string(body);
        match math::tex_to_typst_mode(&tex, self.opts.macros, display) {
            Ok(s) => {
                self.stats.math_translated += 1;
                if s.trim().is_empty() {
                    return Piece::Text(String::new());
                }
                if display { Piece::Markup(format!("$ {s} $")) } else { Piece::Markup(format!("${s}$")) }
            }
            Err(e) => {
                let tex_trim = tex.trim().to_string();
                let tikzcd = tex_trim.contains("{tikzcd}");
                let call = if tikzcd {
                    // KaTeX cannot draw tikz-cd; use the LaTeX extern.
                    self.uses_tex = true;
                    format!("#tex({})", str_lit(&tex_trim))
                } else if display {
                    self.uses_katex = true;
                    format!("#katex({}, display: true)", str_lit(&tex_trim))
                } else {
                    self.uses_katex = true;
                    format!("#katex({})", str_lit(&tex_trim))
                };
                self.stats.flagged.push(FlaggedSite {
                    tree: self.root.clone(),
                    entry: self.tree.clone(),
                    line,
                    tex: tex_trim.clone(),
                    reason: e.reason,
                    display,
                    range: None,
                    call: call.clone(),
                });
                Piece::Code(call)
            }
        }
    }

    fn piece(&mut self, c: &C, out: &mut Vec<Piece>) {
        match c {
            C::Text(t) => out.push(Piece::Text(escape_markup(t))),
            C::TexCs(t) => out.push(Piece::Text(escape_markup(t))),
            C::Unresolved(n) => out.push(Piece::Text(escape_markup(&format!("\\{n}")))),
            C::Param(p) => out.push(Piece::Code(format!("#{}", typst_ident(p)))),
            C::Math { display, body, line } => {
                let p = self.math(*display, body, *line);
                out.push(p);
            }
            C::Verbatim(v) => {
                let r = raw_inline(v);
                if !r.is_empty() {
                    out.push(Piece::Markup(r));
                }
            }
            C::Prim(Prim::Em, b) => {
                let inner = self.inline(&crate::eval::trim_ws(b.clone()));
                out.push(Piece::Emph(inner));
            }
            C::Prim(Prim::Strong, b) => {
                let inner = self.inline(&crate::eval::trim_ws(b.clone()));
                out.push(Piece::Strong(inner));
            }
            C::Prim(Prim::Code, b) => {
                // HTML collapses whitespace in code spans; a newline could end a list item.
                let r = raw_inline(&crate::eval::normalize_ws(&plain_text(b)));
                if !r.is_empty() {
                    out.push(Piece::Markup(r));
                }
            }
            C::Link { dest, title } => {
                let local = is_local_dest(dest);
                let head = if let Some(a) = dest.strip_prefix(crate::ir::ASSET_MARK) {
                    format!("#link(helia.asset({}).url)", str_lit(&asset_name(a)))
                } else if let Some(p) = dest.strip_prefix(crate::ir::PARAM_MARK) {
                    format!("#helia.link({})", typst_ident(p))
                } else if local {
                    format!("#helia.link({})", str_lit(dest))
                } else {
                    format!("#link({})", str_lit(dest))
                };
                match title {
                    Some(t) if !t.is_empty() => {
                        let inner = self.inline(t);
                        out.push(Piece::Code(format!("{head}[{inner}]")));
                    }
                    _ => out.push(Piece::Code(head)),
                }
            }
            C::Ref(id) | C::Cite(id) => out.push(Piece::RefAt(id.clone())),
            C::RouteAsset(p) => out.push(Piece::Code(format!("#helia.asset({}).url", str_lit(&asset_name(p))))),
            C::Xml { prefix, name, attrs, body } => {
                let tag = xml_tag(prefix.as_deref(), name);
                let attrs = self.xml_attrs(attrs);
                let inner = self.inline(body);
                out.push(Piece::Code(format!("#helia.html({}, {attrs}, [{inner}])", str_lit(&tag))));
            }
            // Block-level content inside an inline context: print as blocks
            // inside a content block.
            other => {
                let mut bs = Vec::new();
                self.block(other, &mut bs);
                if !bs.is_empty() {
                    out.push(Piece::Code(format!("#[\n{}\n]", bs.join("\n\n"))));
                }
            }
        }
    }
}

fn xml_tag(prefix: Option<&str>, name: &str) -> String {
    match prefix {
        None | Some("html") => name.to_string(),
        Some(p) => format!("{p}:{name}"),
    }
}

fn is_block(c: &C) -> bool {
    match c {
        C::Prim(p, _) => !matches!(p, Prim::Em | Prim::Strong | Prim::Code),
        C::Verbatim(v) => v.contains('\n'),
        C::Transclude { .. } | C::Subtree { .. } | C::Query { .. } | C::Tex { .. } => true,
        C::Xml { prefix, name, .. } => {
            matches!(prefix.as_deref(), None | Some("html") | Some("jms-indent")) && BLOCK_HTML.contains(&name.as_str())
        }
        _ => false,
    }
}

fn flag_args(f: &Flags) -> String {
    let mut s = String::new();
    if let Some(e) = f.expanded {
        s.push_str(&format!(", expanded: {e}"));
    }
    if let Some(n) = f.numbered {
        s.push_str(&format!(", numbered: {n}"));
    }
    if f.heading == Some(false) {
        s.push_str(", title: none");
    }
    s
}

fn array(xs: &[String]) -> String {
    if xs.len() == 1 {
        format!("({},)", str_lit(&xs[0]))
    } else {
        format!("({})", xs.iter().map(|x| str_lit(x)).collect::<Vec<_>>().join(", "))
    }
}

fn indent(s: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    s.split('\n').map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") }).collect::<Vec<_>>().join("\n")
}

/// Indent every line but the first.
fn indent_tail(s: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    let mut out = String::new();
    for (k, l) in s.split('\n').enumerate() {
        if k > 0 {
            out.push('\n');
            if !l.is_empty() {
                out.push_str(&pad);
            }
        }
        out.push_str(l);
    }
    out
}

fn list_item(marker: &str, blocks: &[String]) -> String {
    if blocks.is_empty() {
        return marker.trim_end().to_string();
    }
    let mut s = String::from(marker);
    for (k, b) in blocks.iter().enumerate() {
        if k == 0 {
            s.push_str(&indent_tail(b, marker.len()));
        } else {
            let sep = if b.starts_with("- ") || b.starts_with("+ ") { "\n" } else { "\n\n" };
            s.push_str(sep);
            s.push_str(&indent(b, marker.len()));
        }
    }
    s
}

/// Visibility from Forester's access tags.
fn visibility_of(doc: &Doc) -> Option<&'static str> {
    if doc.tags.iter().any(|t| t == "private") {
        Some("private")
    } else if doc.tags.iter().any(|t| t == "draft") {
        Some("draft")
    } else {
        None
    }
}

/// Map a Forester status value to the todo kind's enum.
pub fn map_status(s: &str) -> Option<&'static str> {
    Some(match s.trim().to_lowercase().replace(['_', ' '], "-").as_str() {
        "pending" | "todo" | "open" | "not-started" | "backlog" => "pending",
        "in-progress" | "inprogress" | "doing" | "active" | "started" | "wip" => "in-progress",
        "done" | "complete" | "completed" | "finished" | "closed" => "done",
        "cancelled" | "canceled" | "icebox" | "wontfix" | "dropped" | "abandoned" => "cancelled",
        _ => return None,
    })
}

/// The todo status of a doc: `\meta{status}{..}` first, then `status-*` tags.
pub fn status_of(doc: &Doc) -> Option<&'static str> {
    for (k, v) in &doc.metas {
        if k.trim() == "status"
            && let Some(s) = map_status(&plain_text(v))
        {
            return Some(s);
        }
    }
    doc.tags.iter().find_map(|t| t.strip_prefix("status-").and_then(map_status))
}

// ------------------------------------------------------------------ datalog

/// Map a Forester relation name to the helia dialect (SPEC 5.1/5.2).
fn map_atom(a: &DxAtom) -> String {
    let rel = a.rel.strip_prefix("org.forester.rel.").map(|s| s.to_string());
    let args: Vec<String> = a.args.iter().map(dx_arg).collect();
    let arg = |k: usize| args.get(k).cloned().unwrap_or_else(|| "?_".into());
    match rel.as_deref() {
        Some("has-tag") => format!("tag {} {}", arg(0), arg(1)),
        Some("has-taxon") => match a.args.get(1) {
            Some(DxArg::Const(t)) if BASE_KINDS.contains(&t.to_lowercase().as_str()) => {
                format!("kind {} {}", arg(0), dx_str(&t.to_lowercase()))
            }
            _ => format!("meta {} \"taxon\" {}", arg(0), arg(1)),
        },
        Some("authored-by") => format!("author {} {}", arg(0), arg(1)),
        Some("links-to") => format!("link {} {}", arg(0), arg(1)),
        Some("transcludes") => format!("transclude {} {}", arg(0), arg(1)),
        Some("transcludes.transitive-closure") | Some("transcludes.reflexive-transitive-closure") => {
            format!("ancestor {} {}", arg(0), arg(1))
        }
        Some("is-reference") => format!("kind {} \"reference\"", arg(0)),
        Some("is-person") => format!("meta {} \"taxon\" \"person\"", arg(0)),
        Some("is-node") | Some("is-article") => format!("entry {}", arg(0)),
        Some(other) => format!("{} {}", other, args.join(" ")),
        None => {
            // A user relation such as `stevenschaefer.query.active`.
            let name = a.rel.rsplit('.').next().unwrap_or(&a.rel);
            let name = typst_ident(name);
            if args.is_empty() { name } else { format!("{name} {}", args.join(" ")) }
        }
    }
}

fn dx_arg(a: &DxArg) -> String {
    match a {
        DxArg::Var(v) => format!("?{v}"),
        DxArg::Const(c) => dx_str(c),
    }
}

fn dx_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A Forester query as a program in the helia Datalog dialect.
pub fn datalog_program(q: &DxQuery, rules: &[DxRule], limit: Option<&str>) -> String {
    let mut s = String::new();
    let mentioned = |r: &DxRule| q.pos.iter().chain(&q.neg).any(|a| a.rel == r.head.rel);
    for r in rules.iter().filter(|r| mentioned(r)) {
        let body: Vec<String> = r.body.iter().map(map_atom).collect();
        s.push_str(&format!("{} <- {}\n", map_atom(&r.head), body.join(", ")));
    }
    let mut lits: Vec<String> = q.pos.iter().map(map_atom).collect();
    lits.extend(q.neg.iter().map(|a| format!("not {}", map_atom(a))));
    if lits.is_empty() {
        lits.push(format!("entry ?{}", q.var));
    }
    // `is-node` / `is-article` range over Forester's trees: not the base
    // library's entries, and not entries split from anonymous subtrees.
    let entry_lit = format!("entry ?{}", q.var);
    if lits.contains(&entry_lit) {
        s.push_str("anonymous-subtree ?X <- meta ?X \"subtree-of\" ?P\n");
        lits.push(format!("not prefix ?{} \"@base/\"", q.var));
        lits.push(format!("not anonymous-subtree ?{}", q.var));
    }
    // Forester lists query results newest first, undated trees last
    // (`sort-date` from base/rules.dl).
    let key = if q.var == "D" { "?SortDate" } else { "?D" };
    lits.push(format!("sort-date ?{} {key}", q.var));
    s.push_str(&format!("?{} -:\n", q.var));
    s.push_str(&lits.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join(",\n"));
    s.push_str(&format!("\norder by {key} desc"));
    if let Some(l) = limit
        && l.chars().all(|c| c.is_ascii_digit())
        && !l.is_empty()
    {
        s.push_str(&format!("\nlimit {l}"));
    }
    s
}

/// `"1984"` → `(1984, None)`, `"2023-06"` → `(2023, Some(6))`; `None` for
/// anything else (a full date, a datetime, free text).
fn partial_date(d: &str) -> Option<(u32, Option<u32>)> {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let (y, m) = match d.split_once('-') {
        None => (d, None),
        Some((y, m)) => (y, Some(m)),
    };
    if !digits(y, 4) {
        return None;
    }
    let year = y.parse().ok()?;
    match m {
        None => Some((year, None)),
        Some(m) if digits(m, 2) || digits(m, 1) => {
            let month: u32 = m.parse().ok()?;
            (1..=12).contains(&month).then_some((year, Some(month)))
        }
        Some(_) => None,
    }
}

/// The `reference` kind's `entry-type` from a `\meta{bibtex}` item's type
/// (`@inproceedings{..`), when it maps to one of the kind's values.
fn bibtex_entry_type(doc: &Doc) -> Option<&'static str> {
    let (_, v) = doc.metas.iter().find(|(k, _)| k.trim() == "bibtex")?;
    let text = plain_text(v);
    let t = text.trim_start().strip_prefix('@')?;
    let ty: String = t.chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_lowercase();
    Some(match ty.as_str() {
        "article" => "article",
        "book" | "booklet" => "book",
        "inbook" | "incollection" => "chapter",
        "inproceedings" | "conference" => "inproceedings",
        "phdthesis" | "mastersthesis" | "thesis" => "thesis",
        "techreport" | "report" => "report",
        "online" | "electronic" | "www" => "web",
        "software" => "software",
        "misc" | "unpublished" | "manual" => "misc",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping() {
        assert_eq!(
            escape_markup("a*b_c #d $e @f <g> [h] `i` ~j"),
            "a\\*b\\_c \\#d \\$e \\@f \\<g> \\[h\\] \\`i\\` \\~j"
        );
        assert_eq!(escape_markup("http://x // y"), "http:\\//x \\// y");
        assert_eq!(escape_line_starts("- a\n1. b\n= c"), "\\- a\n1\\. b\n\\= c");
    }

    #[test]
    fn idents() {
        assert_eq!(typst_ident("latex-preamble/diagrams"), "latex-preamble-diagrams");
        assert_eq!(typst_ident("true"), "true_");
        assert_eq!(typst_ident("2x"), "m2x");
    }

    #[test]
    fn local_dest() {
        assert!(is_local_dest("sss-0001"));
        assert!(!is_local_dest("https://x.org"));
        assert!(!is_local_dest("mailto:a@b"));
    }

    #[test]
    fn partial_dates() {
        assert_eq!(partial_date("1984"), Some((1984, None)));
        assert_eq!(partial_date("2023-06"), Some((2023, Some(6))));
        assert_eq!(partial_date("2023-13"), None);
        assert_eq!(partial_date("2023-06-01"), None);
        assert_eq!(partial_date("2023-06-01T10:00:00"), None);
        assert_eq!(partial_date("spring"), None);
    }

    #[test]
    fn statuses() {
        assert_eq!(map_status("In Progress"), Some("in-progress"));
        assert_eq!(map_status("canceled"), Some("cancelled"));
    }
}
