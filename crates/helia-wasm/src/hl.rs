//! Code highlighting without syntect or tree-sitter (which need C): typst
//! (and helia) through `typst-syntax`, sharing `helia-highlight`'s implementation
//! file so the classes are identical; every other language is escaped, as
//! `helia-highlight` does for languages it does not know.

#[path = "../../helia-highlight/src/typst.rs"]
mod typst;

const CLASS_PREFIX: &str = "hl-";

/// Class-based inner HTML of `<code>` (same contract as
/// `helia_highlight::Highlighter::highlight`).
pub fn highlight(lang: &str, text: &str) -> String {
    match lang.trim().to_ascii_lowercase().as_str() {
        "typ" | "typst" | "hel" | "helia" | "fx" => typst::highlight(text, false),
        "typc" => typst::highlight(text, true),
        _ => escape(text),
    }
}

/// Highlight a whole helia entry (markup mode), for the playground editor.
pub fn highlight_entry(text: &str) -> String {
    typst::highlight(text, false)
}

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

/// `"constant.numeric.agda"` becomes `"hl-constant hl-numeric hl-agda"`.
pub(crate) fn scope_classes(scope: &str) -> String {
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
