//! Agda: a hand-written lexer, optionally under tree-sitter-agda's queries.

use std::cell::RefCell;
use std::sync::OnceLock;

use tree_sitter_highlight::{HighlightConfiguration, HighlightEvent, Highlighter as TsHighlighter};

use crate::{escape_into, push_span};

const KEYWORDS: &[&str] = &[
    "abstract",
    "coinductive",
    "constructor",
    "data",
    "do",
    "eta-equality",
    "field",
    "forall",
    "hiding",
    "import",
    "in",
    "inductive",
    "infix",
    "infixl",
    "infixr",
    "instance",
    "interleaved",
    "let",
    "macro",
    "module",
    "mutual",
    "no-eta-equality",
    "opaque",
    "open",
    "overlap",
    "pattern",
    "postulate",
    "primitive",
    "private",
    "public",
    "quote",
    "quoteTerm",
    "record",
    "renaming",
    "rewrite",
    "syntax",
    "tactic",
    "to",
    "unfolding",
    "unquote",
    "unquoteDecl",
    "unquoteDef",
    "using",
    "variable",
    "where",
    "with",
];

const SYMBOLS: &[&str] = &["=", "|", "->", "→", ":", "\\", "λ", "∀", "...", "…", "<-", "←", ".", "@"];

const SORTS: &[&str] = &["SSet", "Set", "Prop", "Type", "Setω", "Propω", "SSetω"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Space,
    LineComment,
    BlockComment,
    Pragma,
    Str,
    Char,
    Number,
    Hole,
    Keyword,
    Symbol,
    Punct,
    Sort,
    Name,
    /// A name in a type signature (`f g : A` at the start of a line).
    Defined,
    /// A name introduced by `data` / `record`.
    TypeName,
    /// A module name after `module` / `open` / `import`.
    Module,
    /// A bound variable (from tree-sitter captures).
    Binder,
}

impl Kind {
    fn scope(self) -> Option<&'static str> {
        Some(match self {
            Kind::Space | Kind::Name => return None,
            Kind::LineComment => "comment.line.agda",
            Kind::BlockComment => "comment.block.agda",
            Kind::Pragma => "meta.preprocessor.agda",
            Kind::Str => "string.quoted.double.agda",
            Kind::Char => "constant.character.agda",
            Kind::Number => "constant.numeric.agda",
            Kind::Hole => "markup.hole.agda",
            Kind::Keyword => "keyword.other.agda",
            Kind::Symbol => "keyword.operator.agda",
            Kind::Punct => "punctuation.agda",
            Kind::Sort => "storage.type.agda",
            Kind::Defined => "entity.name.function.agda",
            Kind::TypeName => "entity.name.type.agda",
            Kind::Module => "entity.name.namespace.agda",
            Kind::Binder => "variable.parameter.agda",
        })
    }
    fn significant(self) -> bool {
        !matches!(self, Kind::Space | Kind::LineComment | Kind::BlockComment)
    }
}

struct Tok<'a> {
    kind: Kind,
    text: &'a str,
}

fn is_delim(c: char) -> bool {
    c.is_whitespace() || matches!(c, '(' | ')' | '{' | '}' | ';' | '"' | '⦃' | '⦄' | '⦇' | '⦈')
}

/// Length of a nested `{open ... close}` region at the start of `s`.
fn nested(s: &str, open: &str, close: &str) -> usize {
    let mut depth = 0usize;
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        if rest.starts_with(open) {
            depth += 1;
            i += open.len();
        } else if rest.starts_with(close) {
            depth -= 1;
            i += close.len();
            if depth == 0 {
                return i;
            }
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    s.len()
}

fn lex(s: &str) -> Vec<Tok<'_>> {
    let mut toks = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let c = rest.chars().next().unwrap_or(' ');
        let (kind, len) = if c.is_whitespace() {
            (Kind::Space, rest.find(|c: char| !c.is_whitespace()).unwrap_or(rest.len()))
        } else if rest.starts_with("{-#") {
            (Kind::Pragma, rest.find("#-}").map_or(rest.len(), |e| e + 3))
        } else if rest.starts_with("{-") {
            (Kind::BlockComment, nested(rest, "{-", "-}"))
        } else if rest.starts_with("{!") {
            (Kind::Hole, nested(rest, "{!", "!}"))
        } else if rest.starts_with("--") {
            (Kind::LineComment, rest.find('\n').unwrap_or(rest.len()))
        } else if c == '"' {
            let mut end = rest.len();
            let mut esc = false;
            for (j, ch) in rest.char_indices().skip(1) {
                if ch == '\n' {
                    end = j;
                    break;
                }
                if esc {
                    esc = false;
                } else if ch == '\\' {
                    esc = true;
                } else if ch == '"' {
                    end = j + 1;
                    break;
                }
            }
            (Kind::Str, end)
        } else if is_delim(c) {
            (Kind::Punct, c.len_utf8())
        } else {
            let len = rest.find(is_delim).unwrap_or(rest.len());
            (classify(&rest[..len]), len)
        };
        toks.push(Tok { kind, text: &rest[..len] });
        i += len;
    }
    toks
}

fn classify(t: &str) -> Kind {
    if t == "?" {
        return Kind::Hole;
    }
    if t.len() >= 3 && t.starts_with('\'') && t.ends_with('\'') && t.chars().count() <= 8 {
        return Kind::Char;
    }
    if t.starts_with(|c: char| c.is_ascii_digit())
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    {
        return Kind::Number;
    }
    if KEYWORDS.contains(&t) {
        return Kind::Keyword;
    }
    if SYMBOLS.contains(&t) {
        return Kind::Symbol;
    }
    for sort in SORTS {
        if let Some(level) = t.strip_prefix(sort)
            && level.chars().all(|c| c.is_ascii_digit() || ('₀'..='₉').contains(&c) || c == 'ω')
        {
            return Kind::Sort;
        }
    }
    Kind::Name
}

/// Contextual pass: signature names, data/record names, module names.
fn contextualize(toks: &mut [Tok<'_>], mut at_line_start: bool) {
    let sig: Vec<usize> = (0..toks.len()).filter(|&i| toks[i].kind.significant()).collect();
    // Which significant tokens start a line.
    let mut line_start = vec![false; toks.len()];
    for (i, t) in toks.iter().enumerate() {
        if t.kind.significant() {
            line_start[i] = at_line_start;
            at_line_start = false;
        } else if t.text.contains('\n') {
            at_line_start = true;
        }
    }
    for (n, &i) in sig.iter().enumerate() {
        if toks[i].kind != Kind::Name {
            continue;
        }
        let prev = n.checked_sub(1).map(|p| toks[sig[p]].text);
        match prev {
            Some("data" | "record") => {
                toks[i].kind = Kind::TypeName;
                continue;
            }
            Some("module" | "import") => {
                toks[i].kind = Kind::Module;
                continue;
            }
            Some("open") if toks[i].text != "import" => {
                toks[i].kind = Kind::Module;
                continue;
            }
            _ => {}
        }
        if line_start[i] {
            // `f g h : A` at the start of a line.
            let mut m = n;
            while m < sig.len() && toks[sig[m]].kind == Kind::Name {
                m += 1;
            }
            if m < sig.len() && toks[sig[m]].text == ":" {
                for &j in &sig[n..m] {
                    toks[j].kind = Kind::Defined;
                }
            }
        }
    }
}

/// Semantic annotations for name tokens, from tree-sitter captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sem {
    None,
    Binder,
    TypeName,
    Module,
}

/// Highlight Agda source.
///
/// The lexer decides every token's class. With tree-sitter enabled, names
/// the lexer leaves plain are refined by the grammar's highlight captures
/// (binders become `variable.parameter`, data/record names
/// `entity.name.type`, module names `entity.name.namespace`). Coarse
/// captures (`@function` on every identifier, `@type` on whole binder types)
/// and lexical captures (comments, keywords: the lexer handles nesting and
/// the full keyword list) are ignored, so output is consistent with and
/// without tree-sitter, and parse errors only lose refinements.
pub(crate) fn highlight(text: &str, use_tree_sitter: bool) -> String {
    let sem = if use_tree_sitter { tree_sitter_annotations(text) } else { None };
    let mut toks = lex(text);
    contextualize(&mut toks, true);
    let mut out = String::from("<span class=\"hl-source hl-agda\">");
    let mut pos = 0;
    for t in &toks {
        let mut kind = t.kind;
        if kind == Kind::Name
            && let Some(sem) = &sem
        {
            let range = &sem[pos..pos + t.text.len()];
            if range.iter().all(|s| *s == range[0]) {
                kind = match range[0] {
                    Sem::None => Kind::Name,
                    Sem::Binder => Kind::Binder,
                    Sem::TypeName => Kind::TypeName,
                    Sem::Module => Kind::Module,
                };
            }
        }
        match kind.scope() {
            Some(scope) => push_span(&mut out, scope, t.text),
            None => escape_into(&mut out, t.text),
        }
        pos += t.text.len();
    }
    out.push_str("</span>");
    out
}

/// tree-sitter capture names we configure, and what they mean for names.
const CAPTURES: &[(&str, Sem)] = &[
    ("variable", Sem::Binder),
    ("constructor", Sem::TypeName),
    ("namespace", Sem::Module),
    // Configured so that their extents shadow outer captures correctly.
    ("function", Sem::None),
    ("type", Sem::None),
];

fn ts_config() -> Option<&'static HighlightConfiguration> {
    static CONFIG: OnceLock<Option<HighlightConfiguration>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut cfg = HighlightConfiguration::new(
                tree_sitter_agda::LANGUAGE.into(),
                "agda",
                tree_sitter_agda::HIGHLIGHTS_QUERY,
                "",
                "",
            )
            .ok()?;
            let names: Vec<&str> = CAPTURES.iter().map(|(n, _)| *n).collect();
            cfg.configure(&names);
            Some(cfg)
        })
        .as_ref()
}

thread_local! {
    static TS: RefCell<TsHighlighter> = RefCell::new(TsHighlighter::new());
}

/// Per-byte semantic annotation from the innermost meaningful capture, or
/// `None` if tree-sitter is unavailable or fails.
fn tree_sitter_annotations(text: &str) -> Option<Vec<Sem>> {
    let cfg = ts_config()?;
    TS.with(|ts| {
        let mut ts = ts.borrow_mut();
        let events = ts.highlight(cfg, text.as_bytes(), None, |_| None).ok()?;
        let mut ann = vec![Sem::None; text.len()];
        let mut stack: Vec<Sem> = Vec::new();
        for ev in events {
            match ev.ok()? {
                HighlightEvent::Source { start, end } => {
                    let top = stack.iter().rev().copied().find(|s| *s != Sem::None).unwrap_or(Sem::None);
                    // A `@function`/`@type` capture inside a binder is still the binder.
                    let innermost = stack.last().copied().unwrap_or(Sem::None);
                    let s = if innermost == Sem::None && top != Sem::Binder { Sem::None } else { top };
                    ann.get_mut(start..end)?.fill(s);
                }
                HighlightEvent::HighlightStart(h) => stack.push(CAPTURES.get(h.0)?.1),
                HighlightEvent::HighlightEnd => {
                    stack.pop();
                }
            }
        }
        Some(ann)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexer_is_lossless() {
        let src = "module M where\n{-# OPTIONS --cubical #-}\nf : ∀ {ℓ} → Set ℓ\nf = {! x !} -- c\n";
        let toks = lex(src);
        assert_eq!(toks.iter().map(|t| t.text).collect::<String>(), src);
    }

    #[test]
    fn classifies() {
        assert_eq!(classify("Set₁"), Kind::Sort);
        assert_eq!(classify("Setω"), Kind::Sort);
        assert_eq!(classify("Settle"), Kind::Name);
        assert_eq!(classify("42"), Kind::Number);
        assert_eq!(classify("x→y"), Kind::Name);
        assert_eq!(classify("→"), Kind::Symbol);
        assert_eq!(classify("'a'"), Kind::Char);
        assert_eq!(classify("where"), Kind::Keyword);
    }

    #[test]
    fn tree_sitter_grammar_loads() {
        assert!(ts_config().is_some());
    }
}
