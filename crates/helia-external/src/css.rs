//! Per-source theme CSS, scoped under `.helia-ext-<name>`.
//!
//! The source's `theme` becomes custom properties on the scope class
//! (`--helia-ext-accent`, `--helia-ext-badge`), which the base theme's
//! `.helia-ext*` rules use; its `css` is rewritten so every selector is
//! prefixed with the scope (`&` or `:scope` stand for the scope element
//! itself). `@media`/`@supports` blocks are scoped recursively; other
//! at-rules (`@import`, `@font-face`, `@keyframes`, ...) are dropped, so a
//! source's CSS can never style the rest of the site or load anything.

use crate::extract::class_token;
use crate::request::Theme;

/// The stylesheet for one source.
pub fn source_css(name: &str, theme: &Theme) -> String {
    let scope = format!(".helia-ext-{}", class_token(name));
    let mut props = Vec::new();
    if let Some(a) = theme.accent.as_deref().filter(|a| color_ok(a)) {
        props.push(format!("--helia-ext-accent: {a};"));
    }
    if let Some(b) = theme.badge.as_deref().filter(|b| !b.trim().is_empty()) {
        props.push(format!("--helia-ext-badge: \"{}\";", css_string(b)));
    }
    let mut out = String::new();
    if !props.is_empty() {
        out.push_str(&format!("{scope} {{ {} }}\n", props.join(" ")));
    }
    if let Some(css) = theme.css.as_deref().filter(|c| !c.trim().is_empty()) {
        out.push_str(&scope_css(&scope, css));
    }
    // `<` can only end a <style> element; it is never needed in CSS here.
    out.replace('<', "\\3c ")
}

/// Colors: hex, `rgb()`/`hsl()`/`oklch()` style functions, or a name.
fn color_ok(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty() && s.len() < 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || " #(),.%/-".contains(c))
}

fn css_string(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            '"' => "\\\"".to_string(),
            '\\' => "\\\\".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Prefix every rule of `css` with `scope`.
pub fn scope_css(scope: &str, css: &str) -> String {
    let css = strip_comments(css);
    let mut out = String::new();
    scope_rules(scope, &css, &mut out);
    out
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => {
                rest = "";
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Split at the matching close brace of the block starting after `{`.
fn block_end(s: &str) -> Option<usize> {
    let mut depth = 1;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '{') => depth += 1,
            (None, '}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn scope_rules(scope: &str, mut css: &str, out: &mut String) {
    loop {
        css = css.trim_start();
        if css.is_empty() {
            return;
        }
        let Some(open) = css.find(['{', ';']) else { return };
        if css.as_bytes()[open] == b';' {
            // A bare statement (`@import ..;`, `@charset`): dropped.
            css = &css[open + 1..];
            continue;
        }
        let prelude = css[..open].trim();
        let rest = &css[open + 1..];
        let Some(end) = block_end(rest) else { return };
        let body = &rest[..end];
        css = &rest[end + 1..];
        if let Some(at) = prelude.strip_prefix('@') {
            let kw = at.split_whitespace().next().unwrap_or("");
            if matches!(kw, "media" | "supports" | "container" | "layer") {
                out.push_str(prelude);
                out.push_str(" {\n");
                scope_rules(scope, body, out);
                out.push_str("}\n");
            }
            continue;
        }
        if body.contains('{') {
            // Nested rules are not supported; skip the rule.
            continue;
        }
        let sels: Vec<String> = prelude
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                if s == "&" || s == ":scope" {
                    scope.to_string()
                } else if let Some(r) = s.strip_prefix('&').or_else(|| s.strip_prefix(":scope")) {
                    format!("{scope}{r}")
                } else {
                    format!("{scope} {s}")
                }
            })
            .collect();
        if sels.is_empty() {
            continue;
        }
        let decls = body.trim().replace("url(", "none-url(");
        out.push_str(&format!("{} {{ {} }}\n", sels.join(", "), decls));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoping() {
        let s = scope_css(
            ".helia-ext-n",
            "/* c */ h2, .x > p { color: red }\n& { margin: 0 }\n@media (max-width: 10px) { a { b: c } }\n@import url(evil.css);\n@font-face { src: url(x) }\n:scope.y { z: 1 }",
        );
        assert_eq!(
            s,
            ".helia-ext-n h2, .helia-ext-n .x > p { color: red }\n.helia-ext-n { margin: 0 }\n@media (max-width: 10px) {\n.helia-ext-n a { b: c }\n}\n.helia-ext-n.y { z: 1 }\n"
        );
    }

    #[test]
    fn theme_props() {
        let t =
            Theme { accent: Some("#2d5a8c".into()), badge: Some("n\"Lab".into()), css: Some("p{x:y}</style>".into()) };
        let s = source_css("nlab", &t);
        assert!(
            s.starts_with(".helia-ext-nlab { --helia-ext-accent: #2d5a8c; --helia-ext-badge: \"n\\\"Lab\"; }"),
            "{s}"
        );
        assert!(!s.contains('<'), "{s}");
        let bad = Theme { accent: Some("red; } body { x: y".into()), ..Default::default() };
        assert!(!source_css("n", &bad).contains("body"));
    }
}
