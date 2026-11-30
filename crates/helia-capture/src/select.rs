//! Selectors (`lines`, `between`) and language inference.

use helia_core::{Diagnostic, Selector};

use crate::err;

/// Apply a selector to `text`. Returns the selected text and the 1-based
/// line number (within `text`) of its first line.
///
/// - Empty selector: the whole text, unchanged, starting at line 1.
/// - `lines: (a, b)`: lines `a..=b` (1-based, inclusive), joined with `\n`
///   and without a trailing newline. `1 <= a <= b <= line count` is required.
/// - `between: (re1, re2)`: the lines strictly between the first line
///   matching `re1` and the next line (after it) matching `re2`. The marker
///   lines are excluded. The result may be empty.
/// - `symbol`: not supported yet (v2).
///
/// Giving both `lines` and `between` is an error: compose them through the
/// record's `code()` method instead (select once in `helia.capture`, then
/// again in `code(..)`, whose line numbers are relative to the record text).
pub fn select(text: &str, sel: &Selector) -> Result<(String, u32), Diagnostic> {
    if let Some(sym) = &sel.symbol {
        return Err(err(format!("symbol selectors are v2 (not yet supported): symbol `{sym}`"))
            .with_note("use `lines: (a, b)` or `between: (regex, regex)` instead"));
    }
    match (&sel.lines, &sel.between) {
        (None, None) => Ok((text.to_string(), 1)),
        (Some(_), Some(_)) => Err(err("a capture selector may use only one of `lines` and `between`")
            .with_note("apply the second selector with `.code(..)`")),
        (Some((a, b)), None) => select_lines(text, *a, *b),
        (None, Some((r1, r2))) => select_between(text, r1, r2),
    }
}

fn select_lines(text: &str, a: u32, b: u32) -> Result<(String, u32), Diagnostic> {
    let lines: Vec<&str> = text.lines().collect();
    let n = lines.len() as u32;
    if a == 0 || b < a || b > n {
        return Err(err(format!(
            "line range ({a}, {b}) is out of bounds: the text has {n} line{} (lines are 1-based and inclusive)",
            if n == 1 { "" } else { "s" }
        )));
    }
    Ok((lines[(a - 1) as usize..b as usize].join("\n"), a))
}

fn select_between(text: &str, r1: &str, r2: &str) -> Result<(String, u32), Diagnostic> {
    let re1 = regex_lite::Regex::new(r1).map_err(|e| err(format!("invalid `between` regex `{r1}`: {e}")))?;
    let re2 = regex_lite::Regex::new(r2).map_err(|e| err(format!("invalid `between` regex `{r2}`: {e}")))?;
    let lines: Vec<&str> = text.lines().collect();
    let Some(i) = lines.iter().position(|l| re1.is_match(l)) else {
        return Err(err(format!("`between` start marker `{r1}` matches no line")));
    };
    let Some(j) = lines[i + 1..].iter().position(|l| re2.is_match(l)).map(|k| k + i + 1) else {
        return Err(err(format!("`between` end marker `{r2}` matches no line after line {}", i + 1)));
    };
    Ok((lines[i + 1..j].join("\n"), (i + 2) as u32))
}

/// Infer a highlighting language name from a file path's extension.
/// Returns `None` for unknown extensions.
pub fn infer_lang(path: &str) -> Option<String> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let ext = file.rsplit_once('.')?.1.to_ascii_lowercase();
    let lang = match ext.as_str() {
        "agda" => "agda",
        "py" | "pyi" => "python",
        "rs" => "rust",
        "hs" | "lhs" => "haskell",
        "ml" | "mli" => "ocaml",
        "ts" => "typescript",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "jsx",
        "sh" | "bash" => "bash",
        "zsh" => "zsh",
        "typ" | "hel" | "helia" | "fx" => "typst",
        "tex" | "sty" | "cls" => "latex",
        "bib" => "bibtex",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "java" => "java",
        "kt" => "kotlin",
        "go" => "go",
        "lean" => "lean",
        "v" => "coq",
        "idr" => "idris",
        "el" => "elisp",
        "lisp" | "cl" => "lisp",
        "scm" | "ss" => "scheme",
        "rkt" => "racket",
        "clj" => "clojure",
        "nix" => "nix",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "sql" => "sql",
        "rb" => "ruby",
        "lua" => "lua",
        "swift" => "swift",
        "scala" => "scala",
        "erl" => "erlang",
        "ex" | "exs" => "elixir",
        "sml" => "sml",
        "dl" => "datalog",
        "tree" => "forester",
        _ => return None,
    };
    Some(lang.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "a\nb\nc\nd\ne\n";

    fn lines(a: u32, b: u32) -> Selector {
        Selector { lines: Some((a, b)), ..Default::default() }
    }

    #[test]
    fn empty_selector_is_identity() {
        assert_eq!(select(T, &Selector::default()).unwrap(), (T.to_string(), 1));
    }

    #[test]
    fn line_ranges() {
        assert_eq!(select(T, &lines(2, 4)).unwrap(), ("b\nc\nd".into(), 2));
        assert_eq!(select(T, &lines(5, 5)).unwrap(), ("e".into(), 5));
        assert_eq!(select("x\r\ny\r\n", &lines(2, 2)).unwrap(), ("y".into(), 2));
        for (a, b) in [(0, 1), (3, 2), (1, 6)] {
            let e = select(T, &lines(a, b)).unwrap_err();
            assert_eq!(e.code, helia_core::codes::E_CAPTURE);
            assert!(e.span.is_none());
        }
    }

    #[test]
    fn between_markers() {
        let t = "x\n-- BEGIN\none\ntwo\n-- END\n-- BEGIN\nz\n-- END\n";
        let s = Selector { between: Some(("BEGIN".into(), "END".into())), ..Default::default() };
        assert_eq!(select(t, &s).unwrap(), ("one\ntwo".into(), 3));
        let adj = Selector { between: Some(("^x$".into(), "BEGIN".into())), ..Default::default() };
        assert_eq!(select(t, &adj).unwrap(), (String::new(), 2));
        for (a, b) in [("NOPE", "END"), ("z", "NOPE"), ("(", "END")] {
            let s = Selector { between: Some((a.into(), b.into())), ..Default::default() };
            assert_eq!(select(t, &s).unwrap_err().code, helia_core::codes::E_CAPTURE);
        }
    }

    #[test]
    fn symbol_and_combined_are_errors() {
        let s = Selector { symbol: Some("f".into()), ..Default::default() };
        let e = select(T, &s).unwrap_err();
        assert!(e.message.contains("v2"), "{}", e.message);
        let s = Selector { lines: Some((1, 2)), between: Some(("a".into(), "c".into())), symbol: None };
        assert_eq!(select(T, &s).unwrap_err().code, helia_core::codes::E_CAPTURE);
    }

    #[test]
    fn langs() {
        assert_eq!(infer_lang("src/Parser.agda").as_deref(), Some("agda"));
        assert_eq!(infer_lang("a.PY").as_deref(), Some("python"));
        assert_eq!(infer_lang("x/y.rs").as_deref(), Some("rust"));
        assert_eq!(infer_lang("doc.typ").as_deref(), Some("typst"));
        assert_eq!(infer_lang("Makefile"), None);
        assert_eq!(infer_lang("a.weird"), None);
        assert_eq!(infer_lang(".hidden/dir/README"), None);
    }
}
