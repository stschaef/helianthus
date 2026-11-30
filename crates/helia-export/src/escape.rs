//! Escaping for Markdown, LaTeX, URLs and YAML.

use crate::Flavor;
use crate::math::char_tex;

/// Escape plain text for Markdown inline content. Newlines become spaces;
/// every ASCII punctuation character with a meaning in CommonMark, GFM or
/// pandoc is backslash-escaped (CommonMark allows escaping any ASCII
/// punctuation, so this is always safe). `line_start`: the text begins a
/// line, so list, heading and block markers are neutralized too.
pub fn markdown(s: &str, flavor: Flavor, line_start: bool) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut at_start = line_start;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let c = if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c };
        if at_start && c == ' ' {
            // Leading spaces could start an indented code block.
            i += 1;
            continue;
        }
        if at_start && c.is_ascii_digit() {
            // `1.` / `1)` at the start of a line is an ordered list item.
            let mut j = i;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            out.extend(&chars[i..j]);
            if j < chars.len() && matches!(chars[j], '.' | ')') {
                out.push('\\');
                out.push(chars[j]);
                j += 1;
            }
            i = j;
            at_start = false;
            continue;
        }
        let special = matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '!' | '|' | '~' | '$' | '&')
            || (at_start && matches!(c, '-' | '+' | '='))
            || (flavor == Flavor::Pandoc && matches!(c, '@' | '^' | '{' | '}' | '"' | '\''))
            || (flavor == Flavor::Pandoc && at_start && matches!(c, ':' | '%'));
        if special {
            out.push('\\');
        }
        out.push(c);
        at_start = false;
        i += 1;
    }
    out
}

/// Escape text for LaTeX (text mode). TeX specials become commands,
/// ligature-forming pairs are broken with `{}`, and Unicode symbols that
/// `pdflatex` cannot typeset in text (Greek, arrows, relations) become
/// `\ensuremath{..}`.
pub fn latex(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let mut prev: Option<char> = None;
    for c in s.chars() {
        let c = if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c };
        if let Some(p) = prev
            && p == c
            && matches!(c, '-' | '\'' | '`' | ',' | '!' | '?')
        {
            out.push_str("{}");
        }
        if matches!(prev, Some('!' | '?')) && c == '`' {
            out.push_str("{}");
        }
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '$' | '&' | '#' | '_' | '%' => {
                out.push('\\');
                out.push(c);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            '<' => out.push_str("\\textless{}"),
            '>' => out.push_str("\\textgreater{}"),
            '|' => out.push_str("\\textbar{}"),
            '"' => out.push_str("\\textquotedbl{}"),
            '\u{a0}' => out.push('~'),
            c if !c.is_ascii() && text_safe(c) => out.push(c),
            c if !c.is_ascii() => match char_tex(c) {
                Some(t) if !t.is_empty() && t.starts_with('\\') => {
                    out.push_str("\\ensuremath{");
                    out.push_str(t);
                    out.push('}');
                }
                _ => out.push(c),
            },
            c => out.push(c),
        }
        prev = Some(c);
    }
    out
}

/// Non-ASCII characters `pdflatex` typesets in text through `inputenc`
/// (Latin letters with diacritics, typographic punctuation).
fn text_safe(c: char) -> bool {
    matches!(c as u32, 0xA1..=0xFF if c != '×' && c != '÷' && c != '¬' && c != '±' && c != '·' && c != '°' && c != '§' && c != '¶')
        || matches!(c as u32, 0x100..=0x17F)
        || matches!(
            c,
            '–' | '—'
                | '‘'
                | '’'
                | '“'
                | '”'
                | '…'
                | '•'
                | '€'
                | '†'
                | '‡'
                | '‰'
                | '‹'
                | '›'
                | '„'
                | '‚'
        )
}

/// Inverse of [`latex`] for the forms it produces (used by tests and for
/// round-trip checks).
pub fn latex_unescape(s: &str) -> String {
    let named: &[(&str, char)] = &[
        ("\\textbackslash{}", '\\'),
        ("\\textasciicircum{}", '^'),
        ("\\textasciitilde{}", '~'),
        ("\\textless{}", '<'),
        ("\\textgreater{}", '>'),
        ("\\textbar{}", '|'),
        ("\\textquotedbl{}", '"'),
    ];
    let mut out = String::new();
    let mut rest = s;
    'outer: while !rest.is_empty() {
        for (k, c) in named {
            if let Some(r) = rest.strip_prefix(k) {
                out.push(*c);
                rest = r;
                continue 'outer;
            }
        }
        if let Some(r) = rest.strip_prefix("\\ensuremath{")
            && let Some(end) = r.find('}')
            && let Some(c) = reverse_char_tex(&r[..end])
        {
            out.push(c);
            rest = &r[end + 1..];
            continue;
        }
        if let Some(r) = rest.strip_prefix("{}") {
            rest = r;
            continue;
        }
        let mut it = rest.chars();
        let c = it.next().unwrap();
        if c == '\\'
            && let Some(n) = it.clone().next()
            && matches!(n, '{' | '}' | '$' | '&' | '#' | '_' | '%')
        {
            out.push(n);
            rest = &rest[2..];
            continue;
        }
        if c == '~' {
            out.push('\u{a0}');
        } else {
            out.push(c);
        }
        rest = it.as_str();
    }
    out
}

fn reverse_char_tex(cmd: &str) -> Option<char> {
    // Scan the BMP symbol ranges the table covers.
    let ranges = [(0x80u32, 0x3000u32), (0x1D400, 0x1D800)];
    for (a, b) in ranges {
        for u in a..b {
            if let Some(c) = char::from_u32(u)
                && char_tex(c) == Some(cmd)
                && !text_safe(c)
            {
                return Some(c);
            }
        }
    }
    None
}

/// A URL inside `\href{..}` / `\url{..}`.
pub fn latex_url(u: &str) -> String {
    let mut out = String::new();
    for c in u.chars() {
        match c {
            '%' | '#' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '\\' => out.push_str("%5C"),
            ' ' => out.push_str("%20"),
            c => out.push(c),
        }
    }
    out
}

/// A link destination in Markdown: `<..>` when it has spaces or
/// unbalanced parentheses.
pub fn markdown_url(u: &str) -> String {
    let balanced = {
        let mut d = 0i32;
        let mut ok = true;
        for c in u.chars() {
            match c {
                '(' => d += 1,
                ')' => {
                    d -= 1;
                    if d < 0 {
                        ok = false;
                    }
                }
                _ => {}
            }
        }
        ok && d == 0
    };
    if u.is_empty() || u.contains([' ', '<', '>']) || !balanced {
        format!("<{}>", u.replace('<', "%3C").replace('>', "%3E").replace(' ', "%20"))
    } else {
        u.to_string()
    }
}

/// A YAML double-quoted scalar.
pub fn yaml_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:02x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Code span content: backtick fence long enough, padded when needed.
pub fn code_span(text: &str) -> String {
    let t = text.replace(['\n', '\r'], " ");
    let n = crate::common::longest_run(&t, '`');
    let fence = "`".repeat(n + 1);
    let pad =
        t.starts_with('`') || t.ends_with('`') || (t.starts_with(' ') && t.ends_with(' ') && !t.trim().is_empty());
    if pad { format!("{fence} {t} {fence}") } else { format!("{fence}{t}{fence}") }
}
