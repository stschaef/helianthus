//! The source formatter of `.hel` files (`helia fmt`, LSP formatting, M-q).
//!
//! The formatter works on the lossless `typst-syntax` tree and produces
//! byte-range edits; everything it does not edit is kept byte for byte.
//!
//! - `#helia.meta(..)` is always laid out one named argument per line, two
//!   spaces in, with a trailing comma and `)` alone; other calls standing on
//!   their own line(s) get that layout only when a line exceeds the width.
//!   Argument values are kept verbatim, except an inline content value that
//!   spans lines or is too long for its line, whose markup is filled.
//! - A prose paragraph (a run of markup between paragraph breaks and
//!   barriers: headings, list items, raw blocks, display math, comments,
//!   statements, block-level calls) is refilled greedily when one of its
//!   lines exceeds the width, or when it meets the requested range. Inline
//!   math is one unbreakable unit; a formula too long for a line of its own
//!   is broken at its top-level spaces, before a relation or operator when
//!   one fits, continuation lines two spaces in, and the prose after it
//!   starts a new line. List items fill with a two-space hanging indent.
//! - A display-math line over the width is broken the same way.
//!
//! Strings, raw text, code, `#let`/`#import`/`#show`/`#set`, headings and
//! comments are never edited. Files with syntax errors are left alone. As a
//! last check the formatted text is parsed again and compared with the
//! original modulo whitespace and trailing commas; edits that would change
//! the parse are dropped.

use std::ops::Range;

use typst_syntax::{SyntaxKind as K, SyntaxNode};

/// The default line width.
pub const WIDTH: usize = 80;

#[derive(Clone, Debug)]
pub struct Options {
    pub width: usize,
    /// Only edit here (bytes): paragraphs meeting the range are refilled
    /// even when they fit, and nothing outside it is touched.
    pub range: Option<Range<usize>>,
}

impl Default for Options {
    fn default() -> Self {
        Options { width: WIDTH, range: None }
    }
}

/// Replace `range` of the source by `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Output {
    /// Sorted, disjoint edits.
    pub edits: Vec<Edit>,
    /// Edits dropped because the result would parse differently.
    pub rejected: usize,
    /// The source has syntax errors and was not formatted.
    pub skipped: bool,
}

/// The formatted text.
pub fn format(src: &str, opts: &Options) -> String {
    apply(src, &edits(src, opts).edits)
}

/// The edits formatting `src`.
pub fn edits(src: &str, opts: &Options) -> Output {
    let root = typst_syntax::parse(src);
    if root.diagnosis().errors {
        return Output { skipped: true, ..Default::default() };
    }
    let mut f = Fmt { src, width: opts.width, range: opts.range.clone(), edits: Vec::new(), moved: None };
    f.markup(&root, 0, None);
    let mut edits = f.edits;
    edits.retain(|e| src[e.range.clone()] != e.text);
    edits.sort_by_key(|e| e.range.start);
    let mut end = 0;
    edits.retain(|e| {
        let ok = e.range.start >= end;
        if ok {
            end = e.range.end;
        }
        ok
    });
    let want = fingerprint(&root);
    if same(&apply(src, &edits), &want) {
        return Output { edits, ..Default::default() };
    }
    let mut kept: Vec<Edit> = Vec::new();
    let mut rejected = 0;
    for e in edits {
        kept.push(e);
        if !same(&apply(src, &kept), &want) {
            kept.pop();
            rejected += 1;
        }
    }
    Output { edits: kept, rejected, skipped: false }
}

/// Apply sorted, disjoint edits.
pub fn apply(src: &str, edits: &[Edit]) -> String {
    let mut out = String::with_capacity(src.len() + 64);
    let mut at = 0;
    for e in edits {
        out.push_str(&src[at..e.range.start]);
        out.push_str(&e.text);
        at = e.range.end;
    }
    out.push_str(&src[at..]);
    out
}

/// The bytes of lines `first..=last` (1-based), without the final newline.
pub fn line_range(src: &str, first: usize, last: usize) -> Range<usize> {
    let mut starts = vec![0];
    starts.extend(src.match_indices('\n').map(|(i, _)| i + 1));
    let line = |n: usize| n.clamp(1, starts.len()) - 1;
    let a = starts[line(first)];
    let l = line(last.max(first));
    let b = starts.get(l + 1).map(|s| s - 1).unwrap_or(src.len());
    a..b.max(a)
}

fn same(text: &str, want: &str) -> bool {
    let root = typst_syntax::parse(text);
    !root.diagnosis().errors && fingerprint(&root) == want
}

/// The tree with whitespace collapsed: Space and Text spaces in markup and
/// math become one space, code whitespace and trailing argument commas
/// vanish.
fn fingerprint(root: &SyntaxNode) -> String {
    fn space(out: &mut String) {
        if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    fn go(n: &SyntaxNode, parent: K, out: &mut String) {
        if n.children().len() == 0 {
            match n.kind() {
                K::Space if is_code(parent) => {}
                K::Space => space(out),
                K::Text if parent != K::Raw => {
                    for c in n.leaf_text().chars() {
                        if c == ' ' { space(out) } else { out.push(c) }
                    }
                }
                k => {
                    out.push('\u{1}');
                    out.push_str(k.name());
                    out.push('\u{2}');
                    out.push_str(n.leaf_text());
                }
            }
            return;
        }
        out.push('\u{3}');
        out.push_str(n.kind().name());
        let kids: Vec<&SyntaxNode> = n.children().collect();
        for (i, c) in kids.iter().enumerate() {
            let trailing_comma = n.kind() == K::Args
                && c.kind() == K::Comma
                && kids[i + 1..].iter().all(|k| matches!(k.kind(), K::Space | K::RightParen));
            if !trailing_comma {
                go(c, n.kind(), out);
            }
        }
        out.push('\u{4}');
    }
    let mut out = String::new();
    go(root, K::Markup, &mut out);
    out
}

fn is_code(k: K) -> bool {
    matches!(
        k,
        K::Args
            | K::Array
            | K::Dict
            | K::Named
            | K::Keyed
            | K::Parenthesized
            | K::CodeBlock
            | K::Code
            | K::Params
            | K::Closure
            | K::LetBinding
            | K::SetRule
            | K::ShowRule
            | K::FuncCall
            | K::FieldAccess
            | K::Binary
            | K::Unary
            | K::Conditional
            | K::WhileLoop
            | K::ForLoop
            | K::ModuleImport
            | K::ImportItems
            | K::ModuleInclude
            | K::Destructuring
            | K::DestructAssignment
            | K::Spread
            | K::Contextual
            | K::FuncReturn
    )
}

fn kids(n: &SyntaxNode, off: usize) -> Vec<(&SyntaxNode, usize)> {
    let mut o = off;
    n.children()
        .map(|c| {
            let r = (c, o);
            o += c.len();
            r
        })
        .collect()
}

fn cols(s: &str) -> usize {
    s.chars().count()
}

fn spaces(n: usize) -> String {
    " ".repeat(n)
}

/// How good a break before a math token is: 2 before a relation, 1 before
/// another binary operator, 0 otherwise.
fn op_rank(t: &str) -> u8 {
    if t.is_empty() || t.contains('(') {
        return 0;
    }
    if t.chars().all(|c| "=<>-~:|+*/!".contains(c)) {
        return if t.chars().any(|c| "=<>~:|".contains(c)) { 2 } else { 1 };
    }
    let root = t.split('.').next().unwrap_or(t);
    let relation = matches!(
        root,
        "arrow"
            | "arrows"
            | "tack"
            | "harpoon"
            | "harpoons"
            | "iso"
            | "in"
            | "subset"
            | "supset"
            | "lt"
            | "gt"
            | "eq"
            | "approx"
            | "equiv"
            | "sim"
            | "prec"
            | "succ"
            | "mapsto"
            | "implies"
            | "iff"
    );
    let binary = matches!(root, "times" | "compose" | "plus" | "minus" | "and" | "or" | "union" | "sect")
        || (t.contains('.') && matches!(root, "star" | "circle" | "dot" | "ast"));
    if relation {
        2
    } else if binary {
        1
    } else {
        0
    }
}

/// A formula may be broken at a space unless an argument list follows.
fn breakable_before(t: &str) -> bool {
    !t.starts_with(['(', '[', '{'])
}

/// A word that must not begin a line: it would read as a list, enum or term
/// marker or a heading.
fn marker_like(w: &str) -> bool {
    matches!(w, "-" | "+" | "/")
        || (!w.is_empty() && w.chars().all(|c| c == '='))
        || (w.len() > 1 && w.ends_with('.') && w[..w.len() - 1].chars().all(|c| c.is_ascii_digit()))
}

#[derive(Clone, Debug)]
enum El {
    /// Unbreakable text; `breaks` are the byte offsets of the spaces a
    /// formula may be broken at, with the [`op_rank`] of what follows.
    Piece { start: usize, end: usize, text: String, breaks: Vec<(usize, u8)> },
    /// Breakable whitespace.
    Gap,
}

struct Word {
    start: usize,
    end: usize,
    text: String,
    breaks: Vec<(usize, u8)>,
}

fn words(els: &[El]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut open = false;
    for e in els {
        match e {
            El::Gap => open = false,
            El::Piece { start, end, text, breaks } => {
                if !open {
                    out.push(Word { start: *start, end: *end, text: String::new(), breaks: Vec::new() });
                    open = true;
                }
                let w = out.last_mut().unwrap();
                let base = w.text.len();
                w.breaks.extend(breaks.iter().map(|&(b, r)| (base + b, r)));
                w.text.push_str(text);
                w.end = *end;
            }
        }
    }
    out
}

/// Greedy line breaking of chunks separated by single spaces. `rel[i]`: the
/// [`op_rank`] of chunk `i`; a line breaks before the last relation that
/// fits, else the last operator, else as late as possible. Returns the
/// chunk indices that start a new line.
fn choose(w: &[usize], rel: &[u8], start: usize, cont: usize, width: usize) -> Vec<usize> {
    let mut breaks = Vec::new();
    let mut k = 0;
    let mut col = start + w[0];
    let mut i = 1;
    while i < w.len() {
        if col + 1 + w[i] <= width {
            col += 1 + w[i];
            i += 1;
            continue;
        }
        let last = |r: u8| (k + 1..=i).rev().find(|&j| rel[j] == r);
        let j = last(2).or_else(|| last(1)).unwrap_or(i);
        breaks.push(j);
        k = j;
        col = cont + w[j];
        i = j + 1;
    }
    breaks
}

/// A word broken at its formula spaces; the column after it.
fn break_word(word: &Word, col: usize, cont: usize, width: usize) -> (String, usize) {
    let mut chunks = Vec::new();
    let mut rel = vec![0];
    let mut at = 0;
    for &(b, r) in &word.breaks {
        chunks.push(&word.text[at..b]);
        rel.push(r);
        at = b + 1;
    }
    chunks.push(&word.text[at..]);
    let ws: Vec<usize> = chunks.iter().map(|c| cols(c)).collect();
    let brk = choose(&ws, &rel, col, cont, width);
    let mut out = String::new();
    let mut end = col;
    for (i, c) in chunks.iter().enumerate() {
        if i > 0 {
            if brk.contains(&i) {
                out.push('\n');
                out.push_str(&spaces(cont));
                end = cont;
            } else {
                out.push(' ');
                end += 1;
            }
        }
        out.push_str(c);
        end += ws[i];
    }
    (out, end)
}

/// Greedy fill of words; the first starts at column `start`, the others
/// wrap to `indent`; `tail` columns of unbreakable text follow the last.
fn fill(words: &[Word], start: usize, indent: usize, tail: usize, width: usize) -> String {
    let mut out = String::new();
    let mut col = start;
    let mut after_formula = false;
    for (i, w) in words.iter().enumerate() {
        let ww = cols(&w.text) + if i + 1 == words.len() { tail } else { 0 };
        if i > 0 {
            let may_break = !marker_like(&w.text);
            let fits = col + 1 + ww <= width;
            if may_break && (after_formula || (!fits && col > indent)) {
                out.push('\n');
                out.push_str(&spaces(indent));
                col = indent;
            } else {
                out.push(' ');
                col += 1;
            }
        }
        if col + ww > width && !w.breaks.is_empty() {
            let (text, end) = break_word(w, col, indent + 2, width);
            after_formula = text.contains('\n');
            out.push_str(&text);
            col = end;
        } else {
            out.push_str(&w.text);
            col += ww;
            after_formula = false;
        }
    }
    out
}

struct Fmt<'a> {
    src: &'a str,
    width: usize,
    range: Option<Range<usize>>,
    edits: Vec<Edit>,
    /// Text moved to the start of a new line by an earlier edit: its offset
    /// and new column.
    moved: Option<(usize, usize)>,
}

impl Fmt<'_> {
    fn text(&self, n: &SyntaxNode, off: usize) -> &str {
        &self.src[off..off + n.len()]
    }

    fn line_start(&self, pos: usize) -> usize {
        self.src[..pos].rfind('\n').map(|i| i + 1).unwrap_or(0)
    }

    fn line_end(&self, pos: usize) -> usize {
        self.src[pos..].find('\n').map(|i| pos + i).unwrap_or(self.src.len())
    }

    fn col(&self, pos: usize) -> usize {
        cols(&self.src[self.line_start(pos)..pos])
    }

    fn indent_of(&self, pos: usize) -> usize {
        let s = self.line_start(pos);
        self.src[s..].chars().take_while(|&c| c == ' ' || c == '\t').count()
    }

    /// Some line of `a..b` is wider than the width.
    fn overlong(&self, a: usize, b: usize) -> bool {
        let (a, b) = (self.line_start(a), self.line_end(b));
        self.src[a..b].split('\n').any(|l| cols(l) > self.width)
    }

    /// The lines of `a..b` meet the requested range.
    fn requested(&self, a: usize, b: usize) -> bool {
        self.range.as_ref().is_some_and(|r| r.start <= self.line_end(b) && self.line_start(a) <= r.end)
    }

    /// Edits to `a..b` are allowed.
    fn allowed(&self, a: usize, b: usize) -> bool {
        self.range.is_none() || self.requested(a, b)
    }

    /// Only whitespace before `a` and after `b` on their lines.
    fn alone(&self, a: usize, b: usize) -> bool {
        self.src[self.line_start(a)..a].trim().is_empty() && self.src[b..self.line_end(b)].trim().is_empty()
    }

    fn edit(&mut self, range: Range<usize>, text: String) {
        self.edits.push(Edit { range, text });
    }

    /// Format the children of a markup node. `hang`: the line start and
    /// continuation indent of a list item's first line.
    fn markup(&mut self, node: &SyntaxNode, off: usize, hang: Option<(usize, usize)>) {
        let ks = kids(node, off);
        let mut para: Vec<El> = Vec::new();
        let mut i = 0;
        while i < ks.len() {
            let (c, o) = ks[i];
            match c.kind() {
                K::Space => para.push(El::Gap),
                K::Parbreak => self.flush(&mut para, hang),
                K::Hash if i + 1 < ks.len() => {
                    let (e, eo) = ks[i + 1];
                    i += 1;
                    self.hash(o, e, eo, &mut para, hang);
                }
                K::Equation if is_block(c) => {
                    self.flush(&mut para, hang);
                    self.display_math(c, o);
                }
                K::ListItem | K::EnumItem | K::TermItem => {
                    self.flush(&mut para, hang);
                    self.list_item(c, o);
                }
                _ => {
                    let mut tmp = Vec::new();
                    if self.inline(c, o, &mut tmp) {
                        para.extend(tmp);
                    } else {
                        self.flush(&mut para, hang);
                    }
                }
            }
            i += 1;
        }
        self.flush(&mut para, hang);
    }

    /// `#` and the expression after it, in markup.
    fn hash(&mut self, h: usize, e: &SyntaxNode, eo: usize, para: &mut Vec<El>, hang: Option<(usize, usize)>) {
        let end = eo + e.len();
        if e.kind() == K::FuncCall {
            let callee = callee(e, eo, self.src);
            let args = e.children().last().filter(|a| a.kind() == K::Args);
            let trailing = args.is_some_and(|a| a.children().last().is_some_and(|l| l.kind() == K::ContentBlock));
            let block_content =
                args.is_some_and(|a| a.children().any(|c| c.kind() == K::ContentBlock && block_style(c)));
            if callee == "helia.meta" {
                self.flush(para, hang);
                self.call(h, e, eo, true);
                return;
            }
            if self.alone(h, end) && !trailing {
                self.flush(para, hang);
                if !self.call(h, e, eo, false) {
                    self.content_args(e, eo);
                }
                return;
            }
            if !block_content {
                let mut tmp = Vec::new();
                if self.inline_hash(h, e, eo, &mut tmp) {
                    para.extend(tmp);
                    return;
                }
            }
            self.flush(para, hang);
            self.content_args(e, eo);
            return;
        }
        let mut tmp = Vec::new();
        if !is_statement(e.kind()) && self.inline_hash(h, e, eo, &mut tmp) {
            para.extend(tmp);
        } else {
            self.flush(para, hang);
        }
    }

    /// Format the markup of a call's content arguments in place.
    fn content_args(&mut self, call: &SyntaxNode, off: usize) {
        for (c, o) in kids(call, off) {
            if c.kind() != K::Args {
                continue;
            }
            for (a, ao) in kids(c, o) {
                let block = match a.kind() {
                    K::ContentBlock => Some((a, ao)),
                    K::Named => kids(a, ao).into_iter().find(|(v, _)| v.kind() == K::ContentBlock),
                    _ => None,
                };
                if let Some((b, bo)) = block {
                    for (m, mo) in kids(b, bo) {
                        if m.kind() == K::Markup {
                            let hang = (!starts_on_new_line(b)).then(|| (self.line_start(mo), self.indent_of(bo) + 2));
                            self.markup(m, mo, hang);
                        }
                    }
                }
            }
        }
    }

    /// One argument per line, for `#helia.meta` always and for other calls
    /// standing on their own lines when a line is too wide. False when the
    /// call was left alone.
    fn call(&mut self, h: usize, e: &SyntaxNode, eo: usize, meta: bool) -> bool {
        let end = eo + e.len();
        if !self.allowed(h, end) {
            return false;
        }
        let Some((args, ao)) = kids(e, eo).into_iter().find(|(c, _)| c.kind() == K::Args) else { return false };
        let ak = kids(args, ao);
        if ak.first().map(|(c, _)| c.kind()) != Some(K::LeftParen)
            || ak.last().map(|(c, _)| c.kind()) != Some(K::RightParen)
        {
            return false;
        }
        let items: Vec<(&SyntaxNode, usize)> = ak
            .iter()
            .copied()
            .filter(|(c, _)| !matches!(c.kind(), K::LeftParen | K::RightParen | K::Comma | K::Space))
            .collect();
        if items.is_empty() || items.iter().any(|(c, _)| matches!(c.kind(), K::LineComment | K::BlockComment)) {
            return false;
        }
        if meta && items.iter().any(|(c, _)| c.kind() != K::Named) {
            return false;
        }
        if !meta {
            let whole = &self.src[h..end];
            let multi = whole.contains('\n');
            let wide = self.overlong(h, end);
            let multi_arg = items.iter().any(|(c, o)| self.text(c, *o).contains('\n'));
            if !wide || (multi && multi_arg) {
                return false;
            }
        }
        let base = self.indent_of(h);
        let ind = base + 2;
        let mut out = String::new();
        out.push_str(&self.src[h..ao]);
        out.push('(');
        for (c, o) in items {
            out.push('\n');
            out.push_str(&spaces(ind));
            out.push_str(&self.arg(c, o, ind));
            out.push(',');
        }
        out.push('\n');
        out.push_str(&spaces(base));
        out.push(')');
        self.edit(h..end, out);
        true
    }

    /// An argument on a line of its own at column `ind`: `name: value` with
    /// the value verbatim, or a too-wide content value filled.
    fn arg(&self, a: &SyntaxNode, ao: usize, ind: usize) -> String {
        let (prefix, value) = if a.kind() == K::Named {
            let ks = kids(a, ao);
            let name = self.text(ks[0].0, ks[0].1);
            match ks.iter().rev().find(|(c, _)| !matches!(c.kind(), K::Space | K::Colon)) {
                Some(&(v, vo)) if ks.len() > 1 => (format!("{name}: "), (v, vo)),
                _ => return self.text(a, ao).to_string(),
            }
        } else {
            (String::new(), (a, ao))
        };
        let (v, vo) = value;
        let vt = self.text(v, vo);
        let plain = format!("{prefix}{vt}");
        let fits = !vt.contains('\n') && ind + cols(&plain) < self.width;
        if v.kind() != K::ContentBlock || starts_on_new_line(v) || fits {
            return plain;
        }
        let vk = kids(v, vo);
        let Some(&(m, mo)) = vk.iter().find(|(c, _)| c.kind() == K::Markup) else { return plain };
        let mut els = Vec::new();
        if !self.inline_markup(m, mo, &mut els)
            || !matches!(els.first(), Some(El::Piece { .. }))
            || !matches!(els.last(), Some(El::Piece { .. }))
        {
            return plain;
        }
        let ws = words(&els);
        let start = ind + cols(&prefix) + 1;
        format!("{prefix}[{}]", fill(&ws, start, ind + 2, 2, self.width))
    }

    /// Refill a paragraph if it is too wide or requested.
    fn flush(&mut self, para: &mut Vec<El>, hang: Option<(usize, usize)>) {
        let els = std::mem::take(para);
        let ws = words(&els);
        let (Some(first), Some(last)) = (ws.first(), ws.last()) else { return };
        let (a, b) = (first.start, last.end);
        let want = if self.range.is_some() { self.requested(a, b) } else { self.overlong(a, b) };
        if !want {
            return;
        }
        let indent = match hang {
            Some((line, ind)) if self.line_start(a) == line => ind,
            _ => self.indent_of(a),
        };
        let tail = self.src[b..].chars().take_while(|c| !c.is_whitespace()).count();
        let start = match self.moved {
            Some((at, col)) if at == a => col,
            _ => self.col(a),
        };
        let text = fill(&ws, start, indent, tail, self.width);
        self.edit(a..b, text);
    }

    /// Put a display formula that shares a line with prose on its own line,
    /// when its paragraph is refilled, and break its too-wide lines at its
    /// top-level spaces.
    fn display_math(&mut self, eq: &SyntaxNode, off: usize) {
        let end = off + eq.len();
        if !self.allowed(off, end) {
            return;
        }
        let ind = self.indent_of(off);
        let want = self.overlong(off, end) || self.requested(off, end);
        let space = |c: char| c == ' ' || c == '\t';
        let p = off - self.src[..off].chars().rev().take_while(|&c| space(c)).count();
        let q = end + self.src[end..].chars().take_while(|&c| space(c)).count();
        let moved_here = self.moved.is_some_and(|(at, _)| at == off);
        let before =
            !moved_here && want && p > self.line_start(off) && !self.src[self.line_start(off)..p].trim().is_empty();
        let after = want && q > end && q < self.line_end(end);
        if before {
            self.edit(p..off, format!("\n{}", spaces(ind)));
        }
        if after {
            self.edit(end..q, format!("\n{}", spaces(ind)));
            self.moved = Some((q, ind));
        }
        let Some((math, mo)) = kids(eq, off).into_iter().find(|(c, _)| c.kind() == K::Math) else { return };
        let mk = kids(math, mo);
        let cands: Vec<(usize, usize, u8)> = mk
            .iter()
            .enumerate()
            .filter(|(_, (c, _))| c.kind() == K::Space && !c.leaf_text().contains('\n'))
            .filter_map(|(i, &(c, o))| {
                let next = mk.get(i + 1).map(|&(n, no)| self.text(n, no)).unwrap_or("");
                breakable_before(next).then(|| (o, o + c.len(), op_rank(next)))
            })
            .collect();
        let mut ls = self.line_start(off);
        while ls < end {
            let le = self.line_end(ls);
            let (a, b) = (ls.max(off), le.min(end));
            let col = if a == off && (before || moved_here) { ind } else { self.col(a) };
            let rest = if b == end && !after { cols(&self.src[end..le]) } else { 0 };
            if col + cols(&self.src[a..b]) + rest > self.width {
                let here: Vec<&(usize, usize, u8)> = cands.iter().filter(|(x, _, _)| *x >= a && *x < b).collect();
                if !here.is_empty() {
                    let mut ws = Vec::new();
                    let mut rel = vec![0];
                    let mut at = a;
                    for &&(x, y, r) in &here {
                        ws.push(cols(&self.src[at..x]));
                        rel.push(r);
                        at = y;
                    }
                    ws.push(cols(&self.src[at..b]) + rest);
                    let cont = ind + 2;
                    for j in choose(&ws, &rel, col, cont, self.width) {
                        let (x, y, _) = *here[j - 1];
                        self.edit(x..y, format!("\n{}", spaces(cont)));
                    }
                }
            }
            ls = le + 1;
        }
    }

    fn list_item(&mut self, item: &SyntaxNode, off: usize) {
        let hang = (self.line_start(off), self.col(off) + 2);
        let bodies: Vec<(&SyntaxNode, usize)> =
            kids(item, off).into_iter().filter(|(c, _)| c.kind() == K::Markup).collect();
        // A term item's first markup is the term; the description fills.
        if let Some(&(m, mo)) = bodies.last() {
            self.markup(m, mo, Some(hang));
        }
    }

    /// Flatten inline markup into pieces and gaps; false if it holds
    /// something that must keep its lines.
    fn inline(&self, n: &SyntaxNode, off: usize, out: &mut Vec<El>) -> bool {
        let text = self.text(n, off);
        match n.kind() {
            K::Space => out.push(El::Gap),
            K::Parbreak | K::ListItem | K::EnumItem | K::TermItem | K::Heading | K::LineComment | K::BlockComment => {
                return false;
            }
            K::Text => {
                let mut at = 0;
                for (i, part) in text.split(' ').enumerate() {
                    if i > 0 {
                        out.push(El::Gap);
                    }
                    if !part.is_empty() {
                        let s = off + at;
                        out.push(El::Piece {
                            start: s,
                            end: s + part.len(),
                            text: part.to_string(),
                            breaks: Vec::new(),
                        });
                    }
                    at += part.len() + 1;
                }
            }
            K::Strong | K::Emph => {
                for (c, o) in kids(n, off) {
                    let ok = if c.kind() == K::Markup { self.inline_markup(c, o, out) } else { self.inline(c, o, out) };
                    if !ok {
                        return false;
                    }
                }
            }
            K::Markup => return self.inline_markup(n, off, out),
            K::Equation => {
                if is_block(n) {
                    return false;
                }
                let (t, breaks) = math_text(n);
                if t.contains('\n') {
                    return false;
                }
                out.push(El::Piece { start: off, end: off + n.len(), text: t, breaks });
            }
            _ => {
                if text.contains('\n') {
                    return false;
                }
                out.push(piece(off, text));
            }
        }
        true
    }

    fn inline_markup(&self, n: &SyntaxNode, off: usize, out: &mut Vec<El>) -> bool {
        let ks = kids(n, off);
        let mut i = 0;
        while i < ks.len() {
            let (c, o) = ks[i];
            let ok = if c.kind() == K::Hash && i + 1 < ks.len() {
                i += 1;
                self.inline_hash(o, ks[i].0, ks[i].1, out)
            } else {
                self.inline(c, o, out)
            };
            if !ok {
                return false;
            }
            i += 1;
        }
        true
    }

    /// `#expr` inline: a call's content arguments fill like the prose
    /// around them; the rest of it is unbreakable.
    fn inline_hash(&self, h: usize, e: &SyntaxNode, eo: usize, out: &mut Vec<El>) -> bool {
        if is_statement(e.kind()) {
            return false;
        }
        if e.kind() != K::FuncCall {
            let t = &self.src[h..eo + e.len()];
            if t.contains('\n') {
                return false;
            }
            out.push(piece(h, t));
            return true;
        }
        if callee(e, eo, self.src) == "helia.meta" {
            return false;
        }
        let mut at = h;
        for (c, o) in kids(e, eo) {
            if c.kind() != K::Args {
                continue;
            }
            for (a, ao) in kids(c, o) {
                if a.kind() != K::ContentBlock {
                    continue;
                }
                let bk = kids(a, ao);
                let Some(&(m, mo)) = bk.iter().find(|(k, _)| k.kind() == K::Markup) else { continue };
                if !self.unbroken(at, mo, out) || !self.inline_markup(m, mo, out) {
                    return false;
                }
                at = mo + m.len();
            }
        }
        self.unbroken(at, eo + e.len(), out)
    }

    /// `a..b` as one piece, if it has no line break.
    fn unbroken(&self, a: usize, b: usize, out: &mut Vec<El>) -> bool {
        let t = &self.src[a..b];
        if t.contains('\n') {
            return false;
        }
        if !t.is_empty() {
            out.push(piece(a, t));
        }
        true
    }
}

fn piece(off: usize, t: &str) -> El {
    El::Piece { start: off, end: off + t.len(), text: t.to_string(), breaks: Vec::new() }
}

fn is_block(eq: &SyntaxNode) -> bool {
    let k: Vec<&SyntaxNode> = eq.children().collect();
    k.len() >= 3 && k[1].kind() == K::Space && k[k.len() - 2].kind() == K::Space
}

fn is_statement(k: K) -> bool {
    matches!(
        k,
        K::LetBinding
            | K::SetRule
            | K::ShowRule
            | K::ModuleImport
            | K::ModuleInclude
            | K::Conditional
            | K::WhileLoop
            | K::ForLoop
            | K::FuncReturn
            | K::LoopBreak
            | K::LoopContinue
            | K::CodeBlock
            | K::Contextual
    )
}

/// The callee of a call as written (`helia.meta`).
fn callee<'s>(call: &SyntaxNode, off: usize, src: &'s str) -> &'s str {
    call.children().next().map(|c| &src[off..off + c.len()]).unwrap_or("")
}

/// A content block laid out as a block: `[` ends its line or `]` starts one.
fn block_style(block: &SyntaxNode) -> bool {
    let m = block.children().find(|c| c.kind() == K::Markup);
    let nl = |s: Option<&SyntaxNode>| s.is_some_and(|s| s.kind() == K::Space && s.leaf_text().contains('\n'));
    m.is_some_and(|m| nl(m.children().next()) || nl(m.children().last()))
}

/// A content block whose markup starts with a line break: `[` ends its line.
fn starts_on_new_line(block: &SyntaxNode) -> bool {
    block
        .children()
        .find(|c| c.kind() == K::Markup)
        .and_then(|m| m.children().next())
        .is_some_and(|s| s.kind() == K::Space && s.leaf_text().contains('\n'))
}

/// An inline formula's text with every space one space, and the offsets of
/// its top-level spaces with whether an operator follows.
fn math_text(eq: &SyntaxNode) -> (String, Vec<(usize, u8)>) {
    fn leaves(n: &SyntaxNode, out: &mut String) {
        if n.children().len() == 0 {
            out.push_str(if n.kind() == K::Space { " " } else { n.leaf_text() });
        } else {
            for c in n.children() {
                leaves(c, out);
            }
        }
    }
    let mut out = String::new();
    let mut breaks = Vec::new();
    for c in eq.children() {
        if c.kind() != K::Math {
            leaves(c, &mut out);
            continue;
        }
        let mk: Vec<&SyntaxNode> = c.children().collect();
        for (i, m) in mk.iter().enumerate() {
            if m.kind() == K::Space {
                let mut next = String::new();
                if let Some(n) = mk.get(i + 1) {
                    leaves(n, &mut next);
                }
                if breakable_before(&next) {
                    breaks.push((out.len(), op_rank(&next)));
                }
            }
            leaves(m, &mut out);
        }
    }
    (out, breaks)
}

#[cfg(test)]
mod tests;
