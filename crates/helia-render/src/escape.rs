//! HTML escaping and small string helpers.

/// Escape text content (`&`, `<`, `>`).
pub fn text(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

/// Escape a double-quoted attribute value (`&`, `<`, `>`, `"`, `'`).
pub fn attr(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
}

/// Escaped text as a new string.
pub fn text_string(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    text(&mut o, s);
    o
}

/// Push ` name="value"` with the value escaped.
pub fn push_attr(out: &mut String, name: &str, value: &str) {
    out.push(' ');
    out.push_str(name);
    out.push_str("=\"");
    attr(out, value);
    out.push('"');
}

/// A class-name-safe token: ASCII alphanumerics, `-` and `_` kept, anything
/// else becomes `-`.
pub fn class_token(s: &str) -> String {
    let t: String =
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    if t.is_empty() { "x".into() } else { t }
}

/// An attribute-name-safe token for `data-*` (lowercase ASCII alphanumerics,
/// `-`, `_`, `.`); `None` if nothing usable remains.
pub fn data_attr_name(s: &str) -> Option<String> {
    let t: String = s
        .chars()
        .filter_map(|c| match c {
            'A'..='Z' => Some(c.to_ascii_lowercase()),
            'a'..='z' | '0'..='9' | '-' | '_' | '.' => Some(c),
            _ => None,
        })
        .collect();
    (!t.is_empty()).then_some(t)
}

/// An HTML id: whitespace replaced by `-`.
pub fn id_token(s: &str) -> String {
    s.chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect()
}

/// A `download` attribute's file name: the last path component, without
/// control characters (the browser sanitizes it further).
pub fn download_name(s: &str) -> String {
    let base = s.rsplit(['/', '\\']).next().unwrap_or(s);
    base.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_string()
}

/// Whether a URL is safe to emit in `href`/`src`: relative, fragment, or an
/// allowed scheme (`http`, `https`, `mailto`). With `data_image`, also
/// `data:image/{png,jpeg,gif,webp}`.
pub fn url_is_safe(url: &str, data_image: bool) -> bool {
    let u: String = url.trim().chars().filter(|c| !c.is_ascii_control() && !c.is_whitespace()).collect();
    let lower = u.to_ascii_lowercase();
    // A scheme is `[a-z][a-z0-9+.-]*:` before any `/`, `?` or `#`.
    let scheme_end = lower.find(':');
    let first_sep = lower.find(['/', '?', '#']);
    let has_scheme = match (scheme_end, first_sep) {
        (Some(c), Some(s)) => c < s,
        (Some(_), None) => true,
        _ => false,
    };
    if !has_scheme {
        return true;
    }
    let scheme = &lower[..scheme_end.unwrap()];
    match scheme {
        "http" | "https" | "mailto" => true,
        "data" if data_image => ["data:image/png", "data:image/jpeg", "data:image/gif", "data:image/webp"]
            .iter()
            .any(|p| lower.starts_with(p)),
        _ => false,
    }
}

/// Standard base64 (with padding).
pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert!(url_is_safe("/a/b.html#x", false));
        assert!(url_is_safe("#frag", false));
        assert!(url_is_safe("https://x.org", false));
        assert!(!url_is_safe("a:b/c", false));
        assert!(url_is_safe("./a:b", false));
        assert!(!url_is_safe("javascript:alert(1)", false));
        assert!(!url_is_safe(" JaVa\tScRipt:alert(1)", false));
        assert!(!url_is_safe("data:text/html,<script>", true));
        assert!(url_is_safe("data:image/png;base64,AAAA", true));
        assert!(!url_is_safe("data:image/png;base64,AAAA", false));
    }

    #[test]
    fn b64() {
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"abc"), "YWJj");
    }
}
