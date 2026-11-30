//! BibTeX for the cited keys of an export.
//!
//! Keys that come from the project's bibliography files keep their source
//! entry verbatim (with the `@string` macros those files define).
//! Hand-written `reference` entries use their `bibtex` field when present,
//! else an entry generated from their metadata (`entry-type`, `title`,
//! `author`, `editor`, `year`/`date`, `container`/`container-title`,
//! `publisher`, `volume`, `pages`, `doi`, `url`, `eprint`).

use std::collections::BTreeMap;

use helia_core::EntryId;
use serde_json::Value as J;

/// The entries of BibTeX source text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BibSource {
    /// Raw entry text by citation key.
    pub entries: BTreeMap<String, String>,
    /// `@string{..}` definitions, in order.
    pub strings: Vec<String>,
}

/// Split BibTeX text into entries (brace/parenthesis matching; `@comment`
/// dropped, `@preamble` ignored).
pub fn parse_bibtex(text: &str) -> BibSource {
    let mut out = BibSource::default();
    let b = text.as_bytes();
    let mut i = 0;
    while let Some(at) = text[i..].find('@').map(|p| p + i) {
        let mut j = at + 1;
        while j < b.len() && (b[j] as char).is_ascii_alphanumeric() {
            j += 1;
        }
        let ty = text[at + 1..j].to_ascii_lowercase();
        let mut k = j;
        while k < b.len() && (b[k] as char).is_whitespace() {
            k += 1;
        }
        if k >= b.len() || !matches!(b[k], b'{' | b'(') {
            i = j.max(at + 1);
            continue;
        }
        let (open, close) = if b[k] == b'{' { (b'{', b'}') } else { (b'(', b')') };
        let mut depth = 0i32;
        let mut end = None;
        let mut q = k;
        while q < b.len() {
            if b[q] == open {
                depth += 1;
            } else if b[q] == close {
                depth -= 1;
                if depth == 0 {
                    end = Some(q);
                    break;
                }
            } else if open == b'(' && b[q] == b'{' {
                // Braces inside a parenthesized entry still nest.
                let mut d = 1;
                q += 1;
                while q < b.len() && d > 0 {
                    match b[q] {
                        b'{' => d += 1,
                        b'}' => d -= 1,
                        _ => {}
                    }
                    q += 1;
                }
                continue;
            }
            q += 1;
        }
        let Some(end) = end else { break };
        let raw = text[at..=end].to_string();
        match ty.as_str() {
            "comment" | "preamble" => {}
            "string" => out.strings.push(raw),
            _ => {
                let inner = &text[k + 1..end];
                let key = inner.split(',').next().unwrap_or("").trim().to_string();
                if !key.is_empty() {
                    out.entries.entry(key).or_insert(raw);
                }
            }
        }
        i = end + 1;
    }
    out
}

fn str_field(meta: &serde_json::Map<String, J>, k: &str) -> Option<String> {
    match meta.get(k)? {
        J::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A BibTeX entry for `key` from an entry's metadata (the `meta` object of
/// `Project::get`).
pub fn entry_from_meta(key: &str, meta: &serde_json::Map<String, J>) -> String {
    if let Some(raw) = str_field(meta, "bibtex")
        && let Some(e) = parse_bibtex(&raw).entries.into_values().next()
    {
        return rekey(&e, key);
    }
    // The generator shared with reference pages and `helia export --to bib`.
    let get = |k: &str| meta.get(k).map(helia_core::Value::from_json);
    helia_core::bibtex::CiteFields::from_meta(&get).to_bibtex(key)
}

/// Replace the citation key of a raw entry.
fn rekey(raw: &str, key: &str) -> String {
    let Some(open) = raw.find(['{', '(']) else { return raw.to_string() };
    let Some(comma) = raw[open..].find(',').map(|c| c + open) else { return raw.to_string() };
    format!("{}{key}{}", &raw[..=open], &raw[comma..])
}

/// The `.bib` text for `keys` (sorted by key, deterministic): raw entries
/// from `sources` first, else `meta(key)`, else a stub `@misc`.
pub fn build(
    keys: &[EntryId],
    sources: &[BibSource],
    mut meta: impl FnMut(&EntryId) -> Option<serde_json::Map<String, J>>,
) -> String {
    let mut keys: Vec<&EntryId> = keys.iter().collect();
    keys.sort();
    keys.dedup();
    let mut strings: Vec<&str> = Vec::new();
    let mut entries = Vec::new();
    for k in keys {
        if let Some(raw) = sources.iter().find_map(|s| s.entries.get(k.as_str())) {
            for s in sources {
                for st in &s.strings {
                    if !strings.contains(&st.as_str()) {
                        strings.push(st);
                    }
                }
            }
            entries.push(raw.clone());
        } else if let Some(m) = meta(k) {
            entries.push(entry_from_meta(k.as_str(), &m));
        } else {
            entries.push(format!("@misc{{{k},\n  note = {{Reference {k}}}\n}}"));
        }
    }
    let mut out = String::from("% Generated by helia-export.\n");
    for s in strings {
        out.push_str(s);
        out.push_str("\n\n");
    }
    for e in entries {
        out.push_str(e.trim());
        out.push_str("\n\n");
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}
