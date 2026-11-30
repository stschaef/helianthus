//! Escaping text for typst markup and strings.

/// Escape `s` for typst markup.
///
/// Always escaped: `\ # $ * _ ` < > @ [ ] ~ /` (the slash so `//`, `/*` and
/// term lists never start). `-` is escaped when it would form a shorthand
/// (`--`, `-?`) or start a list item. At the start of a line (`line_start`)
/// `=`, `+`, `-` and an enumeration number (`12.`) are escaped. After a code
/// expression (`after_code`), a leading `.`, `(` or `[` is escaped so it does
/// not continue the expression. Newlines become spaces (a blank line would
/// end the paragraph); other control characters are dropped.
pub fn markup(s: &str, line_start: bool, after_code: bool) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    let chars: Vec<char> = s.chars().collect();
    let mut at_start = line_start;
    for (i, &c) in chars.iter().enumerate() {
        let next = chars.get(i + 1).copied();
        if i == 0 && after_code && matches!(c, '.' | '(' | '[') {
            out.push('\\');
            out.push(c);
            at_start = false;
            continue;
        }
        match c {
            '\n' | '\r' | '\t' => {
                out.push(' ');
                continue;
            }
            c if c.is_control() => continue,
            '\\' | '#' | '$' | '*' | '_' | '`' | '<' | '>' | '@' | '[' | ']' | '~' | '/' => {
                out.push('\\');
                out.push(c);
            }
            '-' if at_start || matches!(next, Some('-' | '?')) => {
                out.push('\\');
                out.push(c);
            }
            '=' | '+' if at_start => {
                out.push('\\');
                out.push(c);
            }
            '0'..='9' if at_start => {
                // `12. item` would start an enumeration.
                let digits: String = chars[i..].iter().take_while(|c| c.is_ascii_digit()).collect();
                let after = chars.get(i + digits.chars().count()).copied();
                out.push_str(&digits);
                if after == Some('.') {
                    out.push('\\');
                }
                // Push the remaining digits by skipping them in the loop.
                let rest: String = chars[i + digits.chars().count()..].iter().collect();
                out.push_str(&markup_tail(&rest));
                return out;
            }
            ' ' if at_start => {
                out.push(c);
                continue;
            }
            c => out.push(c),
        }
        at_start = false;
    }
    out
}

fn markup_tail(s: &str) -> String {
    markup(s, false, false)
}

/// A typst string literal (with quotes).
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `name` can be written with typst's `<name>` label syntax.
pub fn label_safe(name: &str) -> bool {
    !name.is_empty()
        && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        && !name.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.')
}

/// Attach a label to the preceding element: `<name>` or `#label("name")`.
pub fn label_attach(name: &str) -> String {
    if label_safe(name) { format!("<{name}>") } else { format!("#label({})", string(name)) }
}

/// A label value expression: `<name>` or `label("name")`.
pub fn label_value(name: &str) -> String {
    if label_safe(name) { format!("<{name}>") } else { format!("label({})", string(name)) }
}

/// Plain text of an HTML fragment: tags removed, common entities decoded,
/// whitespace collapsed.
pub fn html_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut skip_until: Option<&str> = None;
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    let bytes = html.as_bytes();
    while i < bytes.len() {
        if let Some(end) = skip_until {
            if lower[i..].starts_with(end) {
                i += end.len();
                skip_until = None;
            } else {
                i += 1;
            }
            continue;
        }
        let c = html[i..].chars().next().unwrap();
        if !in_tag && c == '<' {
            if lower[i..].starts_with("<script") {
                skip_until = Some("</script>");
                continue;
            }
            if lower[i..].starts_with("<style") {
                skip_until = Some("</style>");
                continue;
            }
            in_tag = true;
            out.push(' ');
        } else if in_tag && c == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(c);
        }
        i += c.len_utf8();
    }
    let decoded = out
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", "\u{a0}")
        .replace("&amp;", "&");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_specials() {
        assert_eq!(
            markup("a*b_c #x $y$ `z` <l> @r [x] ~ // /* \\", false, false),
            "a\\*b\\_c \\#x \\$y\\$ \\`z\\` \\<l\\> \\@r \\[x\\] \\~ \\/\\/ \\/\\* \\\\"
        );
        assert_eq!(markup("well-known -- fine -?", false, false), "well-known \\-- fine \\-?");
        assert_eq!(markup("- item", true, false), "\\- item");
        assert_eq!(markup("= h", true, false), "\\= h");
        assert_eq!(markup("+ x", true, false), "\\+ x");
        assert_eq!(markup("12. x", true, false), "12\\. x");
        assert_eq!(markup("12 x = y + z", true, false), "12 x = y + z");
        assert_eq!(markup("a\nb\n\nc", false, false), "a b  c");
        assert_eq!(markup(".x", false, true), "\\.x");
        assert_eq!(markup("(x)", false, true), "\\(x)");
        assert_eq!(markup("(x)", false, false), "(x)");
    }

    #[test]
    fn strings_and_labels() {
        assert_eq!(string("a\"b\\c\nd"), "\"a\\\"b\\\\c\\nd\"");
        assert!(label_safe("entry-sss-00DM"));
        assert!(label_safe("min-0001:intro"));
        assert!(!label_safe("entry-@base/todo"));
        assert_eq!(label_attach("entry-@base/x"), "#label(\"entry-@base/x\")");
        assert_eq!(label_value("x"), "<x>");
    }

    #[test]
    fn html_to_text() {
        assert_eq!(
            html_text("<div class=\"a\">Hi <b>there</b> &amp; <script>x()</script>you&lt;3</div>"),
            "Hi there & you<3"
        );
    }
}
