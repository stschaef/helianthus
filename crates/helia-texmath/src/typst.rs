//! Helpers for printing typst source: string literals, markup text and raw
//! blocks.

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

/// Text with TeX in it, as sources give abstracts, as typst markup:
/// paragraphs (blank-line separated) kept, `$..$` math translated
/// (`crate::tex_to_typst`; kept as escaped text when it cannot be), TeX
/// quotes (``` ``a'' ```, `` `a' ``) and dashes (`--`, `---`) made typographic, `\$` a dollar sign, the
/// rest escaped.
pub fn tex_text_to_markup(s: &str) -> String {
    let paragraphs: Vec<String> = s
        .replace("\r\n", "\n")
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let mut out = String::new();
            let mut rest = p;
            while let Some(open) = unescaped_dollar(rest) {
                let after = &rest[open + 1..];
                let Some(close) = unescaped_dollar(after).filter(|c| *c > 0) else { break };
                out.push_str(&escape_markup(&tex_quotes(&rest[..open])));
                let tex = &after[..close];
                match crate::tex_to_typst(tex, &crate::MacroTable::new()) {
                    Ok(m) => {
                        out.push('$');
                        out.push_str(m.trim());
                        out.push('$');
                    }
                    Err(_) => out.push_str(&escape_markup(&format!("${tex}$"))),
                }
                rest = &after[close + 1..];
            }
            out.push_str(&escape_markup(&tex_quotes(rest)));
            out.split_whitespace().collect::<Vec<_>>().join(" ")
        })
        .collect();
    paragraphs.join("\n\n")
}

fn unescaped_dollar(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    (0..b.len()).find(|&i| b[i] == b'$' && (i == 0 || b[i - 1] != b'\\'))
}

fn tex_quotes(s: &str) -> String {
    let s = s.replace("\\$", "$").replace("``", "\u{201c}").replace("''", "\u{201d}");
    // TeX dashes: --- an em dash, -- an en dash
    let s = s.replace("---", "\u{2014}").replace("--", "\u{2013}");
    // `a' is a single quotation; a lone ` is left alone
    let mut out = String::with_capacity(s.len());
    let mut open = false;
    for c in s.chars() {
        match c {
            '`' => {
                open = true;
                out.push('\u{2018}');
            }
            '\'' if open => {
                open = false;
                out.push('\u{2019}');
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tex_text() {
        assert_eq!(
            tex_text_to_markup("We define $\\lambda_\\delta$, ``separate'' and `framed'.\n\nIt costs \\$5 *now*."),
            "We define $lambda_delta$, \u{201c}separate\u{201d} and \u{2018}framed\u{2019}.\n\nIt costs \\$5 \\*now\\*."
        );
        assert_eq!(tex_text_to_markup("pages 1--2 --- or not"), "pages 1\u{2013}2 \u{2014} or not");
        assert_eq!(tex_text_to_markup("a $\\unknowncommand{x}$ b"), "a \\$\\\\unknowncommand{x}\\$ b");
    }

    #[test]
    fn escaping() {
        assert_eq!(
            escape_markup("a*b_c #d $e @f <g> [h] `i` ~j"),
            "a\\*b\\_c \\#d \\$e \\@f \\<g> \\[h\\] \\`i\\` \\~j"
        );
        assert_eq!(escape_markup("http://x // y"), "http:\\//x \\// y");
        assert_eq!(escape_markup("a  b\n\n c"), "a b\nc");
    }

    #[test]
    fn literals_and_raw() {
        assert_eq!(str_lit("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
        assert_eq!(raw_block("py", "x = 1"), "```py\nx = 1\n```");
        assert_eq!(raw_block("", "a ``` b"), "````\na ``` b\n````");
        assert_eq!(raw_inline("x"), "`x`");
        assert_eq!(raw_inline("a`b"), "``` a`b ```");
    }
}
