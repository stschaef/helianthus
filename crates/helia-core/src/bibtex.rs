//! Citation data of `reference` entries: the fields a BibTeX item is made
//! of ([`CiteFields`]), read from an entry's metadata, and the one BibTeX
//! generator every consumer shares (reference pages, `helia export --to
//! bib`, `helia ref add`, the `@base/library` widget, LaTeX export). The
//! hayagriva YAML form is derived from this BibTeX by `helia-extern`.

use crate::value::Value;

/// The bibliographic fields of a reference, as plain strings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CiteFields {
    /// The `reference` kind's `entry-type` (`article`, `book`, `chapter`,
    /// `inproceedings`, `thesis`, `report`, `misc`, `web`, `software`).
    pub entry_type: String,
    pub title: String,
    pub author: Vec<String>,
    pub editor: Vec<String>,
    pub year: Option<i32>,
    /// 1-12.
    pub month: Option<u8>,
    /// Journal, proceedings, book of a chapter; school of a thesis;
    /// institution of a report.
    pub container: Option<String>,
    pub publisher: Option<String>,
    pub volume: Option<String>,
    pub number: Option<String>,
    pub pages: Option<String>,
    pub doi: Option<String>,
    pub url: Option<String>,
    /// arXiv identifier.
    pub eprint: Option<String>,
    pub note: Option<String>,
}

/// Normalize an entry type (kind enum values plus BibTeX spellings).
pub fn normalize_entry_type(t: &str) -> &'static str {
    match t.trim().to_ascii_lowercase().as_str() {
        "article" => "article",
        "book" => "book",
        "chapter" | "incollection" | "inbook" => "chapter",
        "inproceedings" | "conference" => "inproceedings",
        "thesis" | "phdthesis" | "mastersthesis" => "thesis",
        "report" | "techreport" => "report",
        "web" | "online" | "www" => "web",
        "software" => "software",
        _ => "misc",
    }
}

/// The BibTeX entry type for a (normalized) kind entry type.
pub fn bibtex_type(entry_type: &str) -> &'static str {
    match normalize_entry_type(entry_type) {
        "article" => "article",
        "book" => "book",
        "chapter" => "incollection",
        "inproceedings" => "inproceedings",
        "thesis" => "phdthesis",
        "report" => "techreport",
        "web" => "online",
        _ => "misc",
    }
}

/// Plain text of a metadata value (strings, numbers, content).
pub fn value_text(v: &Value) -> Option<String> {
    let s = match v {
        Value::Str(s) => s.to_string(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => f.to_string(),
        Value::Content(c) => c.plain_text(),
        Value::Label(l) => l.to_string(),
        _ => return None,
    };
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn names(v: Option<Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a.iter().filter_map(value_text).collect(),
        Some(v) => value_text(&v).into_iter().collect(),
        None => vec![],
    }
}

fn int(v: Option<Value>) -> Option<i64> {
    match v? {
        Value::Int(i) => Some(i),
        Value::Float(f) => Some(f as i64),
        Value::Str(s) => s.trim().parse().ok(),
        _ => None,
    }
}

impl CiteFields {
    /// Read the fields of a `reference` entry from its metadata (`get`
    /// looks up a field by name; `title` is looked up as `title`).
    pub fn from_meta(get: &dyn Fn(&str) -> Option<Value>) -> Self {
        let text = |k: &str| get(k).as_ref().and_then(value_text);
        // (year, month) of a `date`.
        let date: Option<(i32, Option<u8>)> = match get("date") {
            Some(Value::Date(d)) => Some((d.year, Some(d.month))),
            Some(Value::DateTime(d)) => Some((d.date.year, Some(d.date.month))),
            // `YYYY`, `YYYY-MM` or `YYYY-MM-DD` (JSON metadata).
            Some(Value::Str(s)) => {
                let mut it = s.trim().split('-');
                let y = it.next().and_then(|y| y.parse().ok());
                let m = it.next().and_then(|m| m.parse().ok()).filter(|m| (1..=12).contains(m));
                y.map(|y| (y, m))
            }
            _ => None,
        };
        let year = int(get("year")).map(|y| y as i32);
        let month = int(get("month")).filter(|m| (1..=12).contains(m)).map(|m| m as u8);
        let (year, month) = match (year, date) {
            (Some(y), _) => (Some(y), month),
            (None, Some((y, m))) => (Some(y), month.or(m)),
            (None, None) => (None, month),
        };
        CiteFields {
            entry_type: normalize_entry_type(&text("entry-type").unwrap_or_default()).to_string(),
            title: text("title").unwrap_or_default(),
            author: names(get("author")),
            editor: names(get("editor")),
            year,
            month,
            container: text("container").or_else(|| text("container-title")),
            publisher: text("publisher"),
            volume: text("volume"),
            number: text("number").or_else(|| text("issue")),
            pages: text("pages"),
            doi: text("doi"),
            url: text("url"),
            eprint: text("eprint"),
            note: text("note"),
        }
    }

    /// The BibTeX item with citation key `key`.
    pub fn to_bibtex(&self, key: &str) -> String {
        let ty = bibtex_type(&self.entry_type);
        let mut f: Vec<(&str, String)> = Vec::new();
        if !self.author.is_empty() {
            f.push(("author", self.author.iter().map(|a| escape(a)).collect::<Vec<_>>().join(" and ")));
        }
        if !self.title.is_empty() {
            f.push(("title", escape(&self.title)));
        }
        if !self.editor.is_empty() {
            f.push(("editor", self.editor.iter().map(|a| escape(a)).collect::<Vec<_>>().join(" and ")));
        }
        if let Some(c) = &self.container {
            let k = match ty {
                "article" => "journal",
                "inproceedings" | "incollection" => "booktitle",
                "phdthesis" => "school",
                "techreport" => "institution",
                "book" => "series",
                _ => "howpublished",
            };
            f.push((k, escape(c)));
        }
        if let Some(p) = &self.publisher {
            match ty {
                "phdthesis" if self.container.is_none() => f.push(("school", escape(p))),
                "techreport" if self.container.is_none() => f.push(("institution", escape(p))),
                "phdthesis" | "techreport" => {}
                _ => f.push(("publisher", escape(p))),
            }
        }
        if let Some(y) = self.year {
            f.push(("year", y.to_string()));
        }
        if let Some(m) = self.month {
            f.push(("month", m.to_string()));
        }
        for (k, v) in [("volume", &self.volume), ("number", &self.number)] {
            if let Some(v) = v {
                f.push((k, escape(v)));
            }
        }
        if let Some(p) = &self.pages {
            f.push(("pages", escape(&normalize_pages(p))));
        }
        if let Some(d) = &self.doi {
            f.push(("doi", verbatim(d)));
        }
        if let Some(u) = &self.url {
            f.push(("url", verbatim(u)));
        }
        // A preprint only when there is no published version: a DOI names
        // the version of record, so its item cites that one alone.
        if let Some(e) = self.eprint.as_ref().filter(|_| self.doi.is_none()) {
            f.push(("eprint", verbatim(e)));
            f.push(("archiveprefix", "arXiv".into()));
        }
        if let Some(n) = &self.note {
            f.push(("note", escape(n)));
        }
        let body = f.iter().map(|(k, v)| format!("  {k} = {{{v}}}")).collect::<Vec<_>>().join(",\n");
        if body.is_empty() { format!("@{ty}{{{key}\n}}") } else { format!("@{ty}{{{key},\n{body}\n}}") }
    }
}

/// The BibTeX of a reference entry: its `bibtex` field re-keyed to `key`
/// when set, else generated from its fields.
pub fn bibtex_of(key: &str, get: &dyn Fn(&str) -> Option<Value>) -> String {
    match get("bibtex").as_ref().and_then(value_text) {
        Some(b) if b.contains('@') => rekey(&b, key),
        _ => CiteFields::from_meta(get).to_bibtex(key),
    }
}

/// `1-10`, `1 – 10` → `1--10`.
fn normalize_pages(p: &str) -> String {
    let parts: Vec<&str> = p.split(['-', '\u{2013}', '\u{2014}']).map(str::trim).filter(|s| !s.is_empty()).collect();
    if parts.len() == 2 { format!("{}--{}", parts[0], parts[1]) } else { p.trim().to_string() }
}

/// Escape text for a braced BibTeX field value: the TeX specials become
/// commands (`&` → `\&`, `{` → `\{`, `\` → `\textbackslash{}`, ...), so the
/// value is balanced and prints the characters literally. Non-ASCII text is
/// kept as UTF-8 (biber and modern BibTeX read it).
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '&' | '%' | '$' | '#' | '_' | '{' | '}' => {
                out.push('\\');
                out.push(c);
            }
            '~' => out.push_str("\\textasciitilde{}"),
            '^' => out.push_str("\\textasciicircum{}"),
            '\n' | '\r' | '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// A verbatim field (URL, DOI, eprint): kept as is, except that braces and
/// whitespace, which would unbalance or break the value, are
/// percent-encoded.
pub fn verbatim(s: &str) -> String {
    s.trim().replace('{', "%7B").replace('}', "%7D").replace(' ', "%20").replace(['\n', '\r'], "")
}

/// Replace the citation key of the first item of a BibTeX text by `key`
/// (so a verbatim `bibtex` field cites as its entry ID).
pub fn rekey(bibtex: &str, key: &str) -> String {
    let t = bibtex.trim();
    let Some(at) = t.find('@') else { return t.to_string() };
    let Some(open) = t[at..].find(['{', '(']).map(|i| at + i) else { return t.to_string() };
    let rest = &t[open + 1..];
    let end = rest.find([',', '\n', '}', ')']).unwrap_or(rest.len());
    if !rest[end..].starts_with(',') {
        return t.to_string();
    }
    format!("{}{}{}", &t[..open + 1], key, &rest[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rekey_first_item() {
        assert_eq!(rekey("@article{Old_2020,\n title={x}}", "new"), "@article{new,\n title={x}}");
        assert_eq!(rekey("  @Book{ k , title={x}}", "n"), "@Book{n, title={x}}");
        assert_eq!(rekey("no item", "n"), "no item");
    }

    #[test]
    fn escapes_specials() {
        assert_eq!(
            escape(r"a & b 100% $x_1$ #1 {c} ~^\"),
            r"a \& b 100\% \$x\_1\$ \#1 \{c\} \textasciitilde{}\textasciicircum{}\textbackslash{}"
        );
        assert_eq!(verbatim("https://x.org/a b{c}"), "https://x.org/a%20b%7Bc%7D");
    }
}
