//! Literate programming for helia.
//!
//! A *chunk piece* is one code block declared with `helia.chunk(..)` in an
//! entry. Pieces with the same name form a *chunk*; a chunk with a `file`
//! is a *root* and is written to that file by `helia tangle`. A line of a
//! chunk body that is exactly `<<name>>` (surrounding whitespace allowed) is
//! a noweb reference: it is replaced by the expansion of chunk `name`, every
//! non-empty line prefixed with the reference's indentation.
//!
//! This crate is pure: it turns chunk facts into an [`Index`], expands and
//! tangles, reports diagnostics with stable codes, maps tangled lines back to
//! pieces (for line directives, detangling, and mapping checker errors), and
//! parses Agda's HTML highlighting and error output ([`agda`]). helia-elab
//! (the `helia.chunk` builtins), helia-build (`Project::tangle`) and helia-cli use
//! it; none of them re-implement expansion.
//!
//! # Ordering
//!
//! The pieces of one chunk are concatenated in the order of the key
//! `(order, entry, seq)`: the explicit `order:` argument (an integer, default
//! 0), then the entry ID (IDs are allocated by a counter, so this is creation
//! order), then source order within the entry. A piece with `after: "ID"` is
//! instead placed directly after the last piece of the same chunk that comes
//! from entry `ID` (or that was itself placed after `ID`); when `ID` has no
//! piece of the chunk the piece keeps its default position and a
//! `W-TANGLE-AFTER` warning is reported.

use std::collections::{BTreeMap, BTreeSet};

use helia_core::{Fact, Hash, Rows, Term, codes};
use serde::Serialize;

pub mod agda;
pub mod config;
pub mod detangle;

pub use config::LiterateConfig;

/// Relation names of the chunk facts.
pub const REL_CHUNK: &str = "chunk";
pub const REL_CHUNK_BODY: &str = "chunk-body";
pub const REL_CHUNK_REF: &str = "chunk-ref";

/// The Datalog program returning every piece (one row per piece). Columns:
/// `E N L F O H A Ln Af T`.
pub const PIECES_QUERY: &str =
    "?E, ?N, ?L, ?F, ?O, ?H, ?A, ?Ln, ?Af, ?T -: chunk ?E ?N ?L ?F ?O ?H, chunk-body ?E ?H ?A ?Ln ?Af ?T";

/// One code block declared with `helia.chunk`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Piece {
    /// Entry that declares the piece.
    pub entry: String,
    /// Chunk name (`""` for an anonymous piece, which is never tangled).
    pub name: String,
    /// Language (`""` when unknown).
    pub lang: String,
    /// Output file of the chunk (`""` when the piece does not name one).
    pub file: String,
    /// Explicit `order:` (default 0).
    pub order: i64,
    /// Source position of the piece among the entry's chunks (1-based).
    pub seq: u32,
    /// Identity hash (hex).
    pub hash: String,
    /// HTML id of the rendered piece (unique in the project).
    pub anchor: String,
    /// 1-based line of the first code line in the entry source (0 unknown).
    pub line: u32,
    /// Entry ID given as `after:` (`""` when none).
    pub after: String,
    /// The code.
    pub text: String,
}

impl Piece {
    /// The facts a piece contributes (emitted by `helia.chunk`).
    pub fn facts(&self) -> Vec<Fact> {
        let e = Term::Entry(helia_core::EntryId::new(&self.entry));
        let mut v = vec![
            Fact::new(
                REL_CHUNK,
                [
                    e.clone(),
                    Term::str(&self.name),
                    Term::str(&self.lang),
                    Term::str(&self.file),
                    Term::str(order_key(self.order, self.seq)),
                    Term::str(&self.hash),
                ],
            ),
            Fact::new(
                REL_CHUNK_BODY,
                [
                    e.clone(),
                    Term::str(&self.hash),
                    Term::str(&self.anchor),
                    Term::Int(self.line as i64),
                    Term::str(&self.after),
                    Term::str(&self.text),
                ],
            ),
        ];
        for r in refs(&self.text) {
            v.push(Fact::new(REL_CHUNK_REF, [e.clone(), Term::str(&self.name), Term::str(r.name)]));
        }
        v
    }

    /// Identity hash of a piece: entry, sequence number, name and text.
    pub fn compute_hash(entry: &str, seq: u32, name: &str, text: &str) -> String {
        let seq = seq.to_string();
        Hash::of_parts([entry.as_bytes(), b"\0", seq.as_bytes(), b"\0", name.as_bytes(), b"\0", text.as_bytes()])
            .to_hex()[..16]
            .to_string()
    }

    fn sort_key(&self) -> (i64, &str, u32) {
        (self.order, self.entry.as_str(), self.seq)
    }
}

/// HTML id of a piece: `chunk-<entry>-<name>[-k]` (`chunk-<entry>-<seq>`
/// for anonymous pieces), where `k` counts earlier pieces of the same name
/// in the entry.
pub fn anchor_for(entry: &str, name: &str, seq: u32, same_name_before: u32) -> String {
    let e = slug(entry);
    if name.is_empty() {
        return format!("chunk-{e}-{seq}");
    }
    let n = slug(name);
    if same_name_before == 0 { format!("chunk-{e}-{n}") } else { format!("chunk-{e}-{n}-{}", same_name_before + 1) }
}

/// Lowercase, `[a-z0-9_-]` only, runs of anything else become `-`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in s.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.extend(c.to_lowercase());
            dash = false;
        } else if !dash && !out.is_empty() {
            out.push('-');
            dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() { "x".into() } else { out }
}

/// Sortable string encoding of `(order, seq)`.
pub fn order_key(order: i64, seq: u32) -> String {
    let biased = (order as i128 - i64::MIN as i128) as u128;
    format!("{biased:020}.{seq:06}")
}

/// Inverse of [`order_key`]; `(0, 0)` on malformed input.
pub fn parse_order_key(s: &str) -> (i64, u32) {
    let (a, b) = s.split_once('.').unwrap_or((s, "0"));
    let order = a.parse::<u128>().map(|v| (v as i128 + i64::MIN as i128) as i64).unwrap_or(0);
    (order, b.parse().unwrap_or(0))
}

/// Guess a language from a file name.
pub fn lang_from_file(file: &str) -> Option<&'static str> {
    let name = file.rsplit('/').next().unwrap_or(file);
    let ext = name.rsplit_once('.').map(|(_, e)| e)?;
    Some(match ext.to_ascii_lowercase().as_str() {
        "agda" => "agda",
        "hs" => "haskell",
        "rs" => "rust",
        "js" | "mjs" | "cjs" => "js",
        "ts" => "ts",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" => "cpp",
        "py" => "python",
        "sh" | "bash" => "sh",
        "lua" => "lua",
        "ml" => "ocaml",
        "go" => "go",
        "zig" => "zig",
        "java" => "java",
        "typ" => "typst",
        "hel" | "helia" | "fx" => "typst",
        "nix" => "nix",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "html" => "html",
        "css" => "css",
        "scm" | "ss" => "scheme",
        "lisp" | "el" => "lisp",
        "tex" => "latex",
        _ => return None,
    })
}

// ------------------------------------------------------------------ refs

/// A noweb reference inside a piece.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ref<'a> {
    /// 0-based line within the piece text.
    pub line: usize,
    /// Leading whitespace of the reference line.
    pub indent: &'a str,
    pub name: &'a str,
}

/// If `line` is a noweb reference line (`<<name>>` alone, whitespace
/// allowed), its indentation and name.
pub fn ref_line(line: &str) -> Option<(&str, &str)> {
    let trimmed_end = line.trim_end();
    let indent_len = trimmed_end.len() - trimmed_end.trim_start().len();
    let (indent, rest) = trimmed_end.split_at(indent_len);
    let name = rest.strip_prefix("<<")?.strip_suffix(">>")?;
    let name = name.trim();
    if name.is_empty() || name.contains("<<") || name.contains(">>") || name.contains('\n') {
        return None;
    }
    Some((indent, name))
}

/// Every noweb reference in a text, in order.
pub fn refs(text: &str) -> Vec<Ref<'_>> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| ref_line(l).map(|(indent, name)| Ref { line: i, indent, name }))
        .collect()
}

// ------------------------------------------------------------------ facts

/// Collect pieces from chunk facts (in any order).
pub fn pieces_from_facts<'a>(facts: impl IntoIterator<Item = &'a Fact>) -> Vec<Piece> {
    let mut heads: BTreeMap<(String, String), [String; 4]> = BTreeMap::new();
    let mut bodies: BTreeMap<(String, String), (String, u32, String, String)> = BTreeMap::new();
    for f in facts {
        let t = |i: usize| f.args.get(i).and_then(Term::as_text).unwrap_or("").to_string();
        match f.relation.as_str() {
            REL_CHUNK if f.args.len() == 6 => {
                heads.insert((t(0), t(5)), [t(1), t(2), t(3), t(4)]);
            }
            REL_CHUNK_BODY if f.args.len() == 6 => {
                let line = match f.args.get(3) {
                    Some(Term::Int(n)) => (*n).max(0) as u32,
                    _ => 0,
                };
                bodies.insert((t(0), t(1)), (t(2), line, t(4), t(5)));
            }
            _ => {}
        }
    }
    join(heads, bodies)
}

/// Collect pieces from the rows of [`PIECES_QUERY`].
pub fn pieces_from_rows(rows: &Rows) -> Vec<Piece> {
    let col = |n: &str| rows.columns.iter().position(|c| c.as_str() == n);
    let idx: Vec<Option<usize>> = ["E", "N", "L", "F", "O", "H", "A", "Ln", "Af", "T"].iter().map(|c| col(c)).collect();
    let mut heads = BTreeMap::new();
    let mut bodies = BTreeMap::new();
    for r in &rows.rows {
        let t = |i: usize| idx[i].and_then(|j| r.get(j)).and_then(Term::as_text).unwrap_or("").to_string();
        let line = match idx[7].and_then(|j| r.get(j)) {
            Some(Term::Int(n)) => (*n).max(0) as u32,
            _ => 0,
        };
        heads.insert((t(0), t(5)), [t(1), t(2), t(3), t(4)]);
        bodies.insert((t(0), t(5)), (t(6), line, t(8), t(9)));
    }
    join(heads, bodies)
}

type Heads = BTreeMap<(String, String), [String; 4]>;
type Bodies = BTreeMap<(String, String), (String, u32, String, String)>;

fn join(heads: Heads, mut bodies: Bodies) -> Vec<Piece> {
    let mut out = Vec::new();
    for ((entry, hash), [name, lang, file, okey]) in heads {
        let Some((anchor, line, after, text)) = bodies.remove(&(entry.clone(), hash.clone())) else { continue };
        let (order, seq) = parse_order_key(&okey);
        out.push(Piece { entry, name, lang, file, order, seq, hash, anchor, line, after, text });
    }
    out
}

// ------------------------------------------------------------------ diagnostics

/// A literate diagnostic, located at a piece (and a line of the entry).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct LitDiag {
    pub entry: String,
    /// 1-based line in the entry source (0 when unknown).
    pub line: u32,
    pub code: &'static str,
    pub error: bool,
    pub message: String,
    /// Anchor of the piece the diagnostic is about.
    pub anchor: String,
}

impl LitDiag {
    /// As a helia diagnostic (without span; see [`LitDiag::span_in`]).
    pub fn to_diagnostic(&self) -> helia_core::Diagnostic {
        if self.error {
            helia_core::Diagnostic::error(self.code, self.message.clone())
        } else {
            helia_core::Diagnostic::warning(self.code, self.message.clone())
        }
    }

    /// The byte range of the diagnostic's line in the entry source.
    pub fn span_in(&self, source: &str) -> Option<std::ops::Range<usize>> {
        line_range(source, self.line)
    }
}

/// Byte range of a 1-based line (without its newline).
pub fn line_range(source: &str, line: u32) -> Option<std::ops::Range<usize>> {
    if line == 0 {
        return None;
    }
    let mut start = 0usize;
    for (i, l) in source.split_inclusive('\n').enumerate() {
        if i + 1 == line as usize {
            let body = l.trim_end_matches('\n').trim_end_matches('\r');
            return Some(start..start + body.len());
        }
        start += l.len();
    }
    None
}

// ------------------------------------------------------------------ index

/// Where a tangled line comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Origin {
    /// Line `line` (0-based) of piece `piece`, prefixed by `indent` bytes of
    /// indentation from the enclosing references.
    Piece { piece: usize, line: usize, indent: usize },
    /// A line directive / sentinel comment emitted by the tangler.
    Marker,
}

/// An expansion or tangled file: the text and the origin of every line.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Expansion {
    pub text: String,
    pub lines: Vec<Origin>,
    /// Pieces that contributed, in first-appearance order.
    pub pieces: Vec<usize>,
}

/// Comment syntax for line directives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub start: String,
    pub end: String,
}

impl Comment {
    pub fn line(start: &str) -> Self {
        Comment { start: start.into(), end: String::new() }
    }
    fn wrap(&self, body: &str) -> String {
        format!("{}{}{}", self.start, body, self.end)
    }
    /// The body of `line` if it is a comment of this syntax (after its
    /// indentation), else `None`.
    pub fn unwrap<'a>(&self, line: &'a str) -> Option<&'a str> {
        let t = line.trim_start().trim_end();
        let t = t.strip_prefix(self.start.trim_end()).map(str::trim_start)?;
        if self.end.is_empty() { Some(t) } else { t.strip_suffix(self.end.trim_start()).map(str::trim_end) }
    }
}

/// Default comment syntax for a language (`None` when unknown).
pub fn default_comment(lang: &str) -> Option<Comment> {
    let l = lang.to_ascii_lowercase();
    let line = |s: &str| Some(Comment::line(s));
    let block = |a: &str, b: &str| Some(Comment { start: a.into(), end: b.into() });
    match l.as_str() {
        "agda" | "haskell" | "hs" | "lua" | "sql" | "elm" | "idris" | "lean" | "purescript" => line("-- "),
        "rust" | "rs" | "js" | "javascript" | "ts" | "typescript" | "c" | "cpp" | "c++" | "java" | "go" | "swift"
        | "kotlin" | "scala" | "zig" | "dart" | "typst" | "typ" | "hel" | "helia" | "fx" | "jsx" | "tsx" => line("// "),
        "python" | "py" | "sh" | "bash" | "zsh" | "shell" | "ruby" | "rb" | "perl" | "r" | "toml" | "yaml" | "yml"
        | "nix" | "make" | "makefile" | "julia" | "fish" | "dockerfile" | "awk" => line("# "),
        "lisp" | "scheme" | "racket" | "clojure" | "elisp" | "emacs-lisp" => line(";; "),
        "tex" | "latex" | "erlang" | "prolog" | "matlab" => line("% "),
        "ocaml" | "ml" | "sml" | "coq" | "fsharp" => block("(* ", " *)"),
        "html" | "xml" | "markdown" | "md" | "svg" => block("<!-- ", " -->"),
        "css" => block("/* ", " */"),
        _ => None,
    }
}

/// Options for [`Index::tangle`].
#[derive(Clone, Debug, Default)]
pub struct TangleOptions {
    /// Emit `helia:begin` / `helia:end` sentinel comments around every piece
    /// (line directives mapping back to entry and line; required by
    /// detangling).
    pub markers: Option<Comment>,
}

/// A root chunk and the file it is written to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileRoot {
    pub file: String,
    pub chunk: String,
    pub lang: String,
}

/// All pieces of a project (or of a profile's view of it), indexed.
#[derive(Clone, Debug, Default)]
pub struct Index {
    pub pieces: Vec<Piece>,
    /// Chunk name -> piece indices in tangling order.
    chunks: BTreeMap<String, Vec<usize>>,
    /// Output file -> root.
    files: BTreeMap<String, FileRoot>,
    /// Chunk name -> pieces (indices) whose body references it.
    used_in: BTreeMap<String, Vec<usize>>,
    diags: Vec<LitDiag>,
}

impl Index {
    pub fn new(mut pieces: Vec<Piece>) -> Index {
        pieces.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        let mut ix = Index { pieces, ..Default::default() };
        ix.order_chunks();
        ix.resolve_files();
        ix.check_refs();
        ix.diags.sort();
        ix.diags.dedup();
        ix
    }

    /// Build from facts.
    pub fn from_facts<'a>(facts: impl IntoIterator<Item = &'a Fact>) -> Index {
        Index::new(pieces_from_facts(facts))
    }

    fn order_chunks(&mut self) {
        let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, p) in self.pieces.iter().enumerate() {
            if !p.name.is_empty() {
                by_name.entry(p.name.clone()).or_default().push(i);
            }
        }
        for (name, idxs) in by_name {
            let (after, mut list): (Vec<usize>, Vec<usize>) =
                idxs.into_iter().partition(|&i| !self.pieces[i].after.is_empty());
            // What each placed piece is "attached to" (its entry, or its after-target).
            let mut attached: Vec<String> = list.iter().map(|&i| self.pieces[i].entry.clone()).collect();
            for i in after {
                let target = self.pieces[i].after.clone();
                match attached.iter().rposition(|a| *a == target) {
                    Some(pos) => {
                        list.insert(pos + 1, i);
                        attached.insert(pos + 1, target);
                    }
                    None => {
                        let p = &self.pieces[i];
                        self.diags.push(LitDiag {
                            entry: p.entry.clone(),
                            line: if p.line > 1 { p.line - 1 } else { p.line },
                            code: codes::W_TANGLE_AFTER,
                            error: false,
                            message: format!(
                                "`after: \"{target}\"`: entry `{target}` has no piece of chunk <<{name}>>; using the default order"
                            ),
                            anchor: p.anchor.clone(),
                        });
                        let key = p.sort_key();
                        let pos = list.iter().position(|&j| self.pieces[j].sort_key() > key).unwrap_or(list.len());
                        list.insert(pos, i);
                        attached.insert(pos, p.entry.clone());
                    }
                }
            }
            self.chunks.insert(name, list);
        }
    }

    fn header_line(&self, i: usize) -> u32 {
        // The line of the call is just above the first code line.
        let l = self.pieces[i].line;
        if l > 1 { l - 1 } else { l }
    }

    fn resolve_files(&mut self) {
        let mut diags = Vec::new();
        // Chunks in the order of their first piece, so the earliest claim on a file wins.
        let mut order: Vec<(&String, &Vec<usize>)> = self.chunks.iter().collect();
        order.sort_by_key(|(_, idxs)| idxs.iter().copied().min().unwrap_or(usize::MAX));
        for (name, idxs) in order {
            let mut file: Option<(usize, &str)> = None;
            let mut lang: Option<(usize, &str)> = None;
            for &i in idxs {
                let p = &self.pieces[i];
                if !p.file.is_empty() {
                    match file {
                        None => file = Some((i, &p.file)),
                        Some((j, f)) if f != p.file => diags.push(LitDiag {
                            entry: p.entry.clone(),
                            line: self.header_line(i),
                            code: codes::E_TANGLE_FILE,
                            error: true,
                            message: format!(
                                "chunk <<{name}>> is written to `{f}` (by `{}`), this piece says `{}`",
                                self.pieces[j].entry, p.file
                            ),
                            anchor: p.anchor.clone(),
                        }),
                        _ => {}
                    }
                }
                if !p.lang.is_empty() {
                    match lang {
                        None => lang = Some((i, &p.lang)),
                        Some((j, l)) if !same_lang(l, &p.lang) => diags.push(LitDiag {
                            entry: p.entry.clone(),
                            line: self.header_line(i),
                            code: codes::E_TANGLE_LANG,
                            error: true,
                            message: format!(
                                "chunk <<{name}>> is `{l}` (in `{}`), this piece is `{}`",
                                self.pieces[j].entry, p.lang
                            ),
                            anchor: p.anchor.clone(),
                        }),
                        _ => {}
                    }
                }
            }
            if let Some((i, f)) = file {
                let lang = lang.map(|(_, l)| l.to_string()).or_else(|| lang_from_file(f).map(str::to_string));
                match self.files.get(f) {
                    Some(other) => {
                        let p = &self.pieces[i];
                        diags.push(LitDiag {
                            entry: p.entry.clone(),
                            line: self.header_line(i),
                            code: codes::E_TANGLE_FILE,
                            error: true,
                            message: format!(
                                "file `{f}` is already the output of chunk <<{}>>; <<{name}>> cannot also write it",
                                other.chunk
                            ),
                            anchor: p.anchor.clone(),
                        });
                    }
                    None => {
                        if !valid_rel_path(f) {
                            let p = &self.pieces[i];
                            diags.push(LitDiag {
                                entry: p.entry.clone(),
                                line: self.header_line(i),
                                code: codes::E_TANGLE_PATH,
                                error: true,
                                message: format!("`file: \"{f}\"` must be a relative path without `..` components"),
                                anchor: p.anchor.clone(),
                            });
                            continue;
                        }
                        self.files.insert(
                            f.to_string(),
                            FileRoot { file: f.to_string(), chunk: name.clone(), lang: lang.unwrap_or_default() },
                        );
                    }
                }
            }
        }
        self.diags.extend(diags);
    }

    fn check_refs(&mut self) {
        let mut diags = Vec::new();
        // Undefined references, and the used-in map.
        for (i, p) in self.pieces.iter().enumerate() {
            for r in refs(&p.text) {
                self.used_in.entry(r.name.to_string()).or_default().push(i);
                if !self.chunks.contains_key(r.name) {
                    diags.push(LitDiag {
                        entry: p.entry.clone(),
                        line: if p.line > 0 { p.line + r.line as u32 } else { 0 },
                        code: codes::E_TANGLE_UNDEFINED,
                        error: true,
                        message: format!("undefined chunk <<{}>>", r.name),
                        anchor: p.anchor.clone(),
                    });
                }
            }
        }
        // Cycles: DFS over chunk names; a back edge is reported at every
        // reference line that closes it.
        let mut state: BTreeMap<&str, u8> = BTreeMap::new(); // 1 = on stack, 2 = done
        let names: Vec<&str> = self.chunks.keys().map(String::as_str).collect();
        for n in names {
            self.dfs(n, &mut state, &mut Vec::new(), &mut diags);
        }
        self.diags.extend(diags);
    }

    fn dfs<'s>(
        &'s self,
        n: &'s str,
        state: &mut BTreeMap<&'s str, u8>,
        stack: &mut Vec<&'s str>,
        diags: &mut Vec<LitDiag>,
    ) {
        match state.get(n) {
            Some(2) => return,
            Some(1) => return,
            _ => {}
        }
        state.insert(n, 1);
        stack.push(n);
        for &i in self.chunks.get(n).map(Vec::as_slice).unwrap_or(&[]) {
            let p = &self.pieces[i];
            for r in refs(&p.text) {
                if !self.chunks.contains_key(r.name) {
                    continue;
                }
                if state.get(r.name) == Some(&1) {
                    let pos = stack.iter().position(|s| *s == r.name).unwrap_or(0);
                    let mut cyc: Vec<&str> = stack[pos..].to_vec();
                    cyc.push(r.name);
                    diags.push(LitDiag {
                        entry: p.entry.clone(),
                        line: if p.line > 0 { p.line + r.line as u32 } else { 0 },
                        code: codes::E_TANGLE_CYCLE,
                        error: true,
                        message: format!(
                            "chunk reference cycle: {}",
                            cyc.iter().map(|c| format!("<<{c}>>")).collect::<Vec<_>>().join(" -> ")
                        ),
                        anchor: p.anchor.clone(),
                    });
                } else {
                    self.dfs(r.name, state, stack, diags);
                }
            }
        }
        stack.pop();
        state.insert(n, 2);
    }

    // -------------------------------------------------------------- queries

    /// Every diagnostic (sorted by entry and line).
    pub fn diagnostics(&self) -> &[LitDiag] {
        &self.diags
    }

    /// Diagnostics about one piece.
    pub fn diagnostics_for<'a>(&'a self, entry: &'a str, anchor: &'a str) -> impl Iterator<Item = &'a LitDiag> + 'a {
        self.diags.iter().filter(move |d| d.entry == entry && d.anchor == anchor)
    }

    /// Output files, sorted by path.
    pub fn files(&self) -> impl Iterator<Item = &FileRoot> {
        self.files.values()
    }

    pub fn file(&self, path: &str) -> Option<&FileRoot> {
        self.files.get(path)
    }

    /// Chunk names, sorted.
    pub fn chunk_names(&self) -> impl Iterator<Item = &str> {
        self.chunks.keys().map(String::as_str)
    }

    /// Pieces of a chunk in tangling order.
    pub fn chunk(&self, name: &str) -> &[usize] {
        self.chunks.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Pieces whose bodies reference `name`, in index order.
    pub fn used_in(&self, name: &str) -> &[usize] {
        self.used_in.get(name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Find a piece by entry and anchor.
    pub fn find(&self, entry: &str, anchor: &str) -> Option<usize> {
        self.pieces.iter().position(|p| p.entry == entry && p.anchor == anchor)
    }

    /// Find a piece by entry and hash.
    pub fn find_hash(&self, entry: &str, hash: &str) -> Option<usize> {
        self.pieces.iter().position(|p| p.entry == entry && p.hash == hash)
    }

    /// Files whose tangled output contains piece `i` (directly or through
    /// references), sorted.
    pub fn files_of(&self, i: usize) -> Vec<String> {
        let name = &self.pieces[i].name;
        if name.is_empty() {
            return vec![];
        }
        // Chunks that (transitively) use `name`.
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![name.clone()];
        while let Some(n) = todo.pop() {
            if !seen.insert(n.clone()) {
                continue;
            }
            for &j in self.used_in(&n) {
                let pn = &self.pieces[j].name;
                if !pn.is_empty() {
                    todo.push(pn.clone());
                }
            }
        }
        self.files.values().filter(|r| seen.contains(&r.chunk)).map(|r| r.file.clone()).collect()
    }

    /// The expansion of chunk `name` (all its pieces).
    pub fn expand_chunk(&self, name: &str, opts: &TangleOptions) -> Expansion {
        let mut ex = Expansion::default();
        let mut stack = vec![name.to_string()];
        self.expand_into(name, "", opts, &mut stack, &mut ex);
        ex
    }

    /// The expansion of one piece (its references expanded).
    pub fn expand_piece(&self, i: usize, opts: &TangleOptions) -> Expansion {
        let mut ex = Expansion::default();
        let mut stack = vec![self.pieces[i].name.clone()];
        self.piece_into(i, "", opts, &mut stack, &mut ex);
        ex
    }

    /// The tangled contents of a file.
    pub fn tangle(&self, file: &str, opts: &TangleOptions) -> Option<Expansion> {
        let root = self.files.get(file)?;
        let mut ex = self.expand_chunk(&root.chunk, opts);
        if opts.markers.is_some() {
            hoist_shebang(&mut ex);
        }
        Some(ex)
    }

    fn expand_into(&self, name: &str, indent: &str, opts: &TangleOptions, stack: &mut Vec<String>, ex: &mut Expansion) {
        for &i in self.chunk(name) {
            self.piece_into(i, indent, opts, stack, ex);
        }
    }

    fn piece_into(&self, i: usize, indent: &str, opts: &TangleOptions, stack: &mut Vec<String>, ex: &mut Expansion) {
        let p = &self.pieces[i];
        if !ex.pieces.contains(&i) {
            ex.pieces.push(i);
        }
        let push = |ex: &mut Expansion, line: &str, origin: Origin| {
            if line.is_empty() {
                ex.text.push('\n');
            } else {
                ex.text.push_str(indent);
                ex.text.push_str(line);
                ex.text.push('\n');
            }
            ex.lines.push(origin);
        };
        if let Some(c) = &opts.markers {
            push(ex, &c.wrap(&format!("helia:begin {} {} {}", p.entry, p.anchor, p.line)), Origin::Marker);
        }
        for (k, line) in p.text.lines().enumerate() {
            match ref_line(line) {
                Some((ind, name)) if self.chunks.contains_key(name) && !stack.iter().any(|s| s == name) => {
                    stack.push(name.to_string());
                    let inner = format!("{indent}{ind}");
                    self.expand_into(name, &inner, opts, stack, ex);
                    stack.pop();
                }
                _ => push(ex, line, Origin::Piece { piece: i, line: k, indent: indent.len() }),
            }
        }
        if let Some(c) = &opts.markers {
            push(ex, &c.wrap(&format!("helia:end {} {}", p.entry, p.anchor)), Origin::Marker);
        }
    }

    /// Map a 1-based line of an expansion back to `(piece, 0-based line)`.
    pub fn origin(&self, ex: &Expansion, line: usize) -> Option<(usize, usize)> {
        match ex.lines.get(line.checked_sub(1)?)? {
            Origin::Piece { piece, line, .. } => Some((*piece, *line)),
            Origin::Marker => None,
        }
    }

    /// The Agda module name of a tangled `.agda` file.
    pub fn agda_module(&self, file: &str) -> Option<String> {
        let ex = self.tangle(file, &TangleOptions::default())?;
        agda::module_name(&ex.text)
    }

    /// The bundle handed to the Agda helper: `file`'s module plus every
    /// tangled Agda module it imports, transitively. Format: a line
    /// `@@fx-main <Module>`, then for each module `@@fx-file <Module>`
    /// followed by its text.
    pub fn agda_bundle(&self, file: &str) -> Option<String> {
        let mut modules: BTreeMap<String, String> = BTreeMap::new(); // module -> text
        for r in self.files.values() {
            if (r.lang == "agda" || r.file.ends_with(".agda"))
                && let Some(ex) = self.tangle(&r.file, &TangleOptions::default())
                && let Some(m) = agda::module_name(&ex.text)
            {
                modules.insert(m, ex.text);
            }
        }
        let main_text = self.tangle(file, &TangleOptions::default())?.text;
        let main = agda::module_name(&main_text).unwrap_or_else(|| "Main".into());
        let mut include: BTreeSet<String> = BTreeSet::new();
        let mut todo = vec![main.clone()];
        while let Some(m) = todo.pop() {
            if !include.insert(m.clone()) {
                continue;
            }
            if let Some(t) = modules.get(&m) {
                for i in agda::imports(t) {
                    if modules.contains_key(&i) {
                        todo.push(i);
                    }
                }
            }
        }
        let mut out = format!("@@fx-main {main}\n");
        for m in &include {
            let text = if *m == main { &main_text } else { &modules[m] };
            out.push_str(&format!("@@fx-file {m}\n"));
            out.push_str(text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
        }
        Some(out)
    }

    /// Tangled file of each Agda module in the project.
    pub fn agda_modules(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for r in self.files.values() {
            if (r.lang == "agda" || r.file.ends_with(".agda"))
                && let Some(ex) = self.tangle(&r.file, &TangleOptions::default())
                && let Some(m) = agda::module_name(&ex.text)
            {
                out.insert(m, r.file.clone());
            }
        }
        out
    }
}

/// A `#!` line must stay the first line of a file: move it above the
/// markers that precede it.
fn hoist_shebang(ex: &mut Expansion) {
    let Some(k) = ex.lines.iter().position(|o| !matches!(o, Origin::Marker)) else { return };
    let mut lines: Vec<String> = ex.text.split_inclusive('\n').map(str::to_string).collect();
    if k == 0 || k >= lines.len() || !lines[k].starts_with("#!") {
        return;
    }
    let l = lines.remove(k);
    lines.insert(0, l);
    let o = ex.lines.remove(k);
    ex.lines.insert(0, o);
    ex.text = lines.concat();
}

fn same_lang(a: &str, b: &str) -> bool {
    fn norm(s: &str) -> String {
        match s.to_ascii_lowercase().as_str() {
            "javascript" | "mjs" => "js".into(),
            "typescript" => "ts".into(),
            "py" => "python".into(),
            "hs" => "haskell".into(),
            "rs" => "rust".into(),
            "bash" | "shell" => "sh".into(),
            "typ" => "typst".into(),
            o => o.into(),
        }
    }
    norm(a) == norm(b)
}

/// Whether `f` is a relative path with no `..`, empty, or absolute parts.
pub fn valid_rel_path(f: &str) -> bool {
    !f.is_empty()
        && !f.starts_with('/')
        && !f.starts_with('~')
        && !f.contains('\\')
        && !f.contains(':')
        && f.split('/').all(|c| !c.is_empty() && c != ".." && c != ".")
}

// ------------------------------------------------------------------ writing

/// Result of writing one tangled file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WrittenFile {
    pub path: String,
    pub lang: String,
    pub lines: usize,
    /// `written`, `unchanged`, or `dry-run`.
    pub status: &'static str,
    /// `(entry, anchor)` of every contributing piece.
    pub pieces: Vec<(String, String)>,
}

/// Write `text` to `path` unless it already has exactly that content.
/// Returns whether the file was written.
pub fn write_if_changed(path: &camino::Utf8Path, text: &str) -> std::io::Result<bool> {
    if let Ok(old) = std::fs::read(path)
        && old == text.as_bytes()
    {
        return Ok(false);
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_file_name(format!(".tmp-{}-{}", path.file_name().unwrap_or("tangle"), std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_key_roundtrip_and_sorts() {
        for (o, s) in [(0, 1), (-5, 3), (7, 0), (i64::MIN, 2), (i64::MAX, 9)] {
            assert_eq!(parse_order_key(&order_key(o, s)), (o, s));
        }
        assert!(order_key(-1, 99) < order_key(0, 1));
        assert!(order_key(0, 2) < order_key(0, 10));
    }

    #[test]
    fn ref_lines() {
        assert_eq!(ref_line("  <<foo bar>>  "), Some(("  ", "foo bar")));
        assert_eq!(ref_line("x <<foo>>"), None);
        assert_eq!(ref_line("<<>>"), None);
        assert_eq!(ref_line("a << b >> c"), None);
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Hello World.agda"), "hello-world-agda");
        assert_eq!(slug("--"), "x");
    }
}
