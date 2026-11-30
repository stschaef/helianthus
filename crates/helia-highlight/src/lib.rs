//! Build-time, class-based syntax highlighting for helia.
//!
//! [`Highlighter::highlight`] turns the text of a raw block into the inner
//! HTML of its `<code>` element. The output uses only `class` attributes (no
//! inline styles), so the colours come from CSS and light and dark themes need
//! no rebuild; [`theme_css`] generates that CSS from syntect themes.
//!
//! Every engine emits the same class vocabulary: a TextMate scope such as
//! `constant.numeric.rust` becomes `class="hl-constant hl-numeric hl-rust"`
//! (syntect's `ClassStyle::SpacedPrefixed { prefix: "hl-" }`), so one
//! stylesheet themes all languages.
//!
//! Engines, in order of precedence:
//!
//! 1. **Agda** (`agda`, `lagda`): a hand-written lexer (keywords, comments,
//!    pragmas, strings, characters, numbers, holes, symbols, `Set`-like
//!    sorts, names in type signatures). When `agda` is listed in
//!    `[highlight] tree-sitter`, the `tree-sitter-agda` grammar's highlight
//!    queries are applied first and the lexer fills the text they leave
//!    unhighlighted (the grammar's queries do not cover strings, holes, or
//!    several keywords, and it degrades gracefully on parse errors).
//! 2. **typst** (`typ`, `typst`, `helia`; `typc` for code mode) via
//!    `typst_syntax::highlight`.
//! 3. **syntect** with the default syntaxes plus bat's extra syntaxes (via
//!    `two-face`: TypeScript, TOML, Nix, ...), pure-Rust regex engine.
//! 4. Anything else: HTML-escaped plain text. The caller keeps the
//!    `class="language-x"` attribute on `<code>`.
//!
//! Results are memoized per `(lang, text)` BLAKE3 hash.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock, RwLock};

use helia_core::Hash;
use syntect::html::{ClassStyle, ClassedHTMLGenerator};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

mod agda;
mod css;
mod typst;

pub use css::{DEFAULT_DARK_THEME, DEFAULT_LIGHT_THEME, theme_css};

/// The class prefix used by every engine.
pub const CLASS_PREFIX: &str = "hl-";

const CLASS_STYLE: ClassStyle = ClassStyle::SpacedPrefixed { prefix: CLASS_PREFIX };

/// Maximum number of memoized results before the memo is cleared.
const MEMO_CAPACITY: usize = 16 * 1024;

/// The syntect syntax set (default syntaxes plus bat's extras), loaded once.
fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// Which engine handles a (normalized) language tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Engine {
    Agda,
    TypstMarkup,
    TypstCode,
    Syntect,
    Plain,
}

/// A thread-safe, memoizing syntax highlighter.
///
/// Construct one per build from the `[highlight] tree-sitter` configuration
/// and share it (it is `Send + Sync`); syntax definitions are loaded lazily
/// and once per process.
pub struct Highlighter {
    tree_sitter: BTreeSet<String>,
    memo: RwLock<HashMap<Hash, Arc<str>>>,
    /// New entries since the memo was last loaded or saved.
    dirty: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for Highlighter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Highlighter").field("tree_sitter", &self.tree_sitter).finish_non_exhaustive()
    }
}

impl Default for Highlighter {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl Highlighter {
    /// A highlighter using tree-sitter for the listed languages (currently
    /// `agda` is the only bundled grammar; other names are ignored).
    pub fn new(tree_sitter_langs: &[String]) -> Self {
        Highlighter {
            tree_sitter: tree_sitter_langs.iter().map(|l| normalize(l)).collect(),
            memo: RwLock::new(HashMap::new()),
            dirty: Default::default(),
        }
    }

    /// Identity of a saved memo: the caller's `program` fingerprint (which
    /// must change whenever the highlighting code may have) and the
    /// tree-sitter languages.
    fn memo_identity(&self, program: &[u8]) -> Hash {
        let langs: Vec<&str> = self.tree_sitter.iter().map(String::as_str).collect();
        Hash::of_parts([b"helia-highlight-memo-v1".as_slice(), program, langs.join(",").as_bytes()])
    }

    /// Add the entries of a memo saved by [`Highlighter::save`] with the same
    /// `program` fingerprint (anything else in the file is ignored).
    pub fn load(&self, path: &std::path::Path, program: &[u8]) {
        let Ok(bytes) = std::fs::read(path) else { return };
        let id = self.memo_identity(program);
        let Some(mut rest) = bytes.strip_prefix(id.as_bytes().as_slice()) else { return };
        let mut memo = self.memo.write().unwrap_or_else(|e| e.into_inner());
        while rest.len() >= 36 && memo.len() < MEMO_CAPACITY {
            let (key, tail) = rest.split_at(32);
            let n = u32::from_le_bytes(tail[..4].try_into().expect("4 bytes")) as usize;
            let Some(html) = tail.get(4..4 + n).and_then(|b| std::str::from_utf8(b).ok()) else { break };
            let key = Hash(blake3::Hash::from_bytes(key.try_into().expect("32 bytes")));
            memo.insert(key, Arc::from(html));
            rest = &tail[4 + n..];
        }
    }

    /// Save the memo for [`Highlighter::load`] in a later process, when it
    /// has entries not yet saved.
    pub fn save(&self, path: &std::path::Path, program: &[u8]) {
        use std::sync::atomic::Ordering;
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return;
        }
        let memo = self.memo.read().unwrap_or_else(|e| e.into_inner());
        let mut out = self.memo_identity(program).as_bytes().to_vec();
        for (k, html) in memo.iter() {
            out.extend_from_slice(k.as_bytes());
            out.extend_from_slice(&(html.len() as u32).to_le_bytes());
            out.extend_from_slice(html.as_bytes());
        }
        drop(memo);
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&tmp, &out).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }

    /// Class-based inner HTML of `<code>` for `text` in language `lang`.
    ///
    /// Deterministic; memoized by `blake3(lang, text)`, so equal inputs
    /// return the same `Arc`.
    pub fn highlight(&self, lang: &str, text: &str) -> Arc<str> {
        let key = Hash::of_parts([lang.as_bytes(), text.as_bytes()]);
        if let Some(hit) = self.memo.read().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return hit.clone();
        }
        let html: Arc<str> = Arc::from(self.highlight_uncached(lang, text));
        let mut memo = self.memo.write().unwrap_or_else(|e| e.into_inner());
        if memo.len() >= MEMO_CAPACITY {
            memo.clear();
        }
        self.dirty.store(true, std::sync::atomic::Ordering::SeqCst);
        memo.entry(key).or_insert(html).clone()
    }

    /// Whether `lang` gets real highlighting (not just escaping).
    pub fn supports(&self, lang: &str) -> bool {
        engine_for(&normalize(lang)).0 != Engine::Plain
    }

    fn highlight_uncached(&self, lang: &str, text: &str) -> String {
        let lang = normalize(lang);
        match engine_for(&lang) {
            (Engine::Agda, _) => agda::highlight(text, self.tree_sitter.contains("agda")),
            (Engine::TypstMarkup, _) => typst::highlight(text, false),
            (Engine::TypstCode, _) => typst::highlight(text, true),
            (Engine::Syntect, Some(syntax)) => highlight_syntect(syntax, text),
            _ => escape(text),
        }
    }
}

fn normalize(lang: &str) -> String {
    lang.trim().to_ascii_lowercase()
}

/// Language aliases syntect does not resolve on its own.
fn alias(lang: &str) -> &str {
    match lang {
        "shell" | "zsh" | "console" => "bash",
        "hs" => "haskell",
        "py" | "python3" => "python",
        "rs" => "rust",
        "js" | "javascript" | "mjs" | "cjs" => "js",
        "ts" | "typescript" => "ts",
        "tsx" => "tsx",
        "jsx" => "js",
        "yml" => "yaml",
        "md" => "markdown",
        "tex" | "latex" => "tex",
        "c++" => "cpp",
        other => other,
    }
}

fn engine_for(lang: &str) -> (Engine, Option<&'static SyntaxReference>) {
    match lang {
        "agda" | "lagda" => return (Engine::Agda, None),
        "typ" | "typst" | "hel" | "helia" | "fx" => return (Engine::TypstMarkup, None),
        "typc" => return (Engine::TypstCode, None),
        "" | "text" | "txt" | "plain" | "plaintext" => return (Engine::Plain, None),
        _ => {}
    }
    let set = syntaxes();
    let tok = alias(lang);
    let found = set
        .find_syntax_by_extension(tok)
        .or_else(|| set.find_syntax_by_token(tok))
        .or_else(|| set.syntaxes().iter().find(|s| s.name.eq_ignore_ascii_case(lang)));
    match found {
        Some(s) if s.name != "Plain Text" => (Engine::Syntect, Some(s)),
        _ => (Engine::Plain, None),
    }
}

fn highlight_syntect(syntax: &SyntaxReference, text: &str) -> String {
    let mut generator = ClassedHTMLGenerator::new_with_class_style(syntax, syntaxes(), CLASS_STYLE);
    for line in LinesWithEndings::from(text) {
        if generator.parse_html_for_line_which_includes_newline(line).is_err() {
            return escape(text);
        }
    }
    generator.finalize()
}

/// HTML-escape text for element content.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    escape_into(&mut out, text);
    out
}

pub(crate) fn escape_into(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
}

/// The `hl-` class list for a TextMate-style dotted scope:
/// `"constant.numeric.agda"` becomes `"hl-constant hl-numeric hl-agda"`.
pub fn scope_classes(scope: &str) -> String {
    let mut out = String::new();
    for (i, atom) in scope.split('.').filter(|a| !a.is_empty()).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(CLASS_PREFIX);
        out.push_str(atom);
    }
    out
}

/// Append `text` wrapped in a span for `scope` (escaped).
pub(crate) fn push_span(out: &mut String, scope: &str, text: &str) {
    out.push_str("<span class=\"");
    out.push_str(&scope_classes(scope));
    out.push_str("\">");
    escape_into(out, text);
    out.push_str("</span>");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighter_is_send_sync() {
        fn assert<T: Send + Sync>() {}
        assert::<Highlighter>();
    }

    #[test]
    fn scope_classes_split() {
        assert_eq!(scope_classes("constant.numeric.agda"), "hl-constant hl-numeric hl-agda");
    }

    #[test]
    fn aliases_resolve() {
        let h = Highlighter::default();
        for l in [
            "rust",
            "rs",
            "Python",
            "hs",
            "haskell",
            "ts",
            "typescript",
            "bash",
            "sh",
            "json",
            "toml",
            "agda",
            "typst",
            "helia",
            "nix",
            "yaml",
            "c",
            "latex",
            "c++",
            "java",
            "go",
            "ocaml",
            "markdown",
            "html",
            "css",
            "sql",
            "make",
            "dockerfile",
            "tsx",
            "js",
            "jsx",
            "zsh",
        ] {
            assert!(h.supports(l), "{l}");
        }
        assert!(!h.supports("no-such-language"));
        assert!(!h.supports(""));
    }
}
