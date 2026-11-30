//! arXiv: identifiers, the Atom API (`export.arxiv.org/api/query`).

use super::RefRecord;

const ATOM: &str = "http://www.w3.org/2005/Atom";
const ARXIV: &str = "http://arxiv.org/schemas/atom";

/// An arXiv identifier from `arXiv:ID`, a bare new-style ID
/// (`2301.00001`, `2301.00001v2`), an old-style ID (`math/0601001`), or an
/// `arxiv.org/abs|pdf` URL.
pub fn parse_id(s: &str) -> Option<String> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("arxiv:") {
        &s[s.len() - r.len()..]
    } else if let Some(i) = lower.find("arxiv.org/") {
        let after = &s[i + "arxiv.org/".len()..];
        let after = after
            .strip_prefix("abs/")
            .or_else(|| after.strip_prefix("pdf/"))
            .or_else(|| after.strip_prefix("html/"))?;
        after.trim_end_matches('/').trim_end_matches(".pdf")
    } else {
        s
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("").trim();
    is_id(rest).then(|| rest.to_string())
}

fn is_id(s: &str) -> bool {
    let new = regex_lite::Regex::new(r"^\d{4}\.\d{4,5}(v\d+)?$").unwrap();
    let old = regex_lite::Regex::new(r"^[a-z][a-z.-]*/\d{7}(v\d+)?$").unwrap();
    new.is_match(s) || old.is_match(s)
}

/// The ID without its version suffix.
pub fn unversioned(id: &str) -> &str {
    match id.rfind('v') {
        Some(i) if i > 0 && id[i + 1..].chars().all(|c| c.is_ascii_digit()) && !id[i + 1..].is_empty() => &id[..i],
        _ => id,
    }
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse an Atom response of `query?id_list=ID`.
pub fn parse_atom(xml: &str, id: &str) -> Result<RefRecord, String> {
    let doc = roxmltree::Document::parse(xml).map_err(|e| format!("arXiv API: bad XML: {e}"))?;
    let entry = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name((ATOM, "entry")))
        .ok_or_else(|| format!("arXiv has no record for `{id}`"))?;
    let text = |name: &str| entry.children().find(|n| n.has_tag_name((ATOM, name))).and_then(|n| n.text()).map(squash);
    let arx = |name: &str| entry.children().find(|n| n.has_tag_name((ARXIV, name))).and_then(|n| n.text()).map(squash);
    let title = text("title")
        .filter(|t| !t.is_empty() && t != "Error")
        .ok_or_else(|| format!("arXiv has no record for `{id}`"))?;
    // The API reports unknown IDs as an entry titled "Error".
    let entry_id = text("id").unwrap_or_default();
    if entry_id.contains("api/errors") {
        return Err(format!("arXiv: {}", text("summary").unwrap_or_else(|| "error".into())));
    }
    let authors: Vec<String> = entry
        .children()
        .filter(|n| n.has_tag_name((ATOM, "author")))
        .filter_map(|a| a.children().find(|n| n.has_tag_name((ATOM, "name"))).and_then(|n| n.text()).map(squash))
        .collect();
    let published = text("published").unwrap_or_default();
    let year = published.get(0..4).and_then(|y| y.parse().ok());
    let month = published.get(5..7).and_then(|m| m.parse().ok());
    let doi = arx("doi");
    let journal = arx("journal_ref");
    let versioned = entry_id.rsplit('/').next().unwrap_or(id).to_string();
    let eprint = unversioned(if parse_id(&entry_id).is_some() { &versioned } else { id }).to_string();
    let pdf = entry
        .children()
        .find(|n| n.has_tag_name((ATOM, "link")) && n.attribute("title") == Some("pdf"))
        .and_then(|n| n.attribute("href"))
        .map(str::to_string);
    let primary = entry
        .children()
        .find(|n| n.has_tag_name((ARXIV, "primary_category")))
        .and_then(|n| n.attribute("term"))
        .map(str::to_string);
    Ok(RefRecord {
        entry_type: if journal.is_some() || doi.is_some() { "article".into() } else { "misc".into() },
        title,
        authors,
        year,
        month,
        container: journal,
        doi,
        url: Some(format!("https://arxiv.org/abs/{eprint}")),
        eprint: Some(eprint),
        abstract_: text("summary"),
        pdf_candidates: pdf.into_iter().collect(),
        extra: primary.map(|p| vec![("primaryclass".to_string(), p)]).unwrap_or_default(),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(parse_id("arXiv:2301.00001").as_deref(), Some("2301.00001"));
        assert_eq!(parse_id("2301.00001v3").as_deref(), Some("2301.00001v3"));
        assert_eq!(parse_id("https://arxiv.org/abs/2301.00001v2").as_deref(), Some("2301.00001v2"));
        assert_eq!(parse_id("https://arxiv.org/pdf/2301.00001.pdf").as_deref(), Some("2301.00001"));
        assert_eq!(parse_id("arxiv:math/0601001").as_deref(), Some("math/0601001"));
        assert_eq!(parse_id("10.1145/1234"), None);
        assert_eq!(unversioned("2301.00001v3"), "2301.00001");
    }
}
