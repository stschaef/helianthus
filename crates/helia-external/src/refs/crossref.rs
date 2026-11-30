//! DOIs and Crossref (`api.crossref.org/works/<doi>`).

use serde_json::Value as J;

use super::RefRecord;

/// A DOI from `doi:10.x/y`, a bare `10.x/y`, or a `doi.org` URL.
pub fn parse_doi(s: &str) -> Option<String> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("doi:") {
        s[s.len() - r.len()..].trim()
    } else if let Some(i) = lower.find("doi.org/") {
        &s[i + "doi.org/".len()..]
    } else {
        s
    };
    let rest = percent_encoding::percent_decode_str(rest).decode_utf8_lossy().to_string();
    let rest = rest.trim();
    (rest.starts_with("10.") && rest.contains('/') && !rest.contains(char::is_whitespace)).then(|| rest.to_string())
}

/// A DOI embedded in a URL path (`dl.acm.org/doi/10.1145/..`,
/// `link.springer.com/article/10.1007/..`, ...).
pub fn doi_in_url(url: &str) -> Option<String> {
    let re = regex_lite::Regex::new(r"(10\.\d{4,9}/[^\s?#]+)").unwrap();
    let path = url.split(['?', '#']).next().unwrap_or("");
    let path = percent_encoding::percent_decode_str(path).decode_utf8_lossy().to_string();
    let m = re.captures(&path)?.get(1)?.as_str().to_string();
    let mut d = m.trim_end_matches('/').to_string();
    for suf in [".pdf", "/abstract", "/full", "/pdf", "/epdf", "/fulltext", "/meta"] {
        if let Some(x) = d.strip_suffix(suf) {
            d = x.to_string();
        }
    }
    Some(d)
}

fn s(j: &J) -> Option<String> {
    match j {
        J::String(x) => Some(x.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|x| !x.is_empty()),
        J::Array(a) => a.first().and_then(s),
        J::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Strip JATS/HTML tags from a Crossref abstract.
pub fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out.strip_prefix("Abstract ").map(str::to_string).unwrap_or(out)
}

/// Parse a Crossref `works` response.
pub fn parse_work(json: &str) -> Result<RefRecord, String> {
    let v: J = serde_json::from_str(json).map_err(|e| format!("Crossref: bad JSON: {e}"))?;
    let m = v.get("message").unwrap_or(&v);
    let title = m.get("title").and_then(s).ok_or("Crossref: the work has no title")?;
    let (authors, orcids): (Vec<String>, Vec<Option<String>>) = m
        .get("author")
        .and_then(J::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let given = p.get("given").and_then(s);
                    let family = p.get("family").and_then(s);
                    let name = match (given, family) {
                        (Some(g), Some(f)) => Some(format!("{g} {f}")),
                        (None, Some(f)) => Some(f),
                        _ => p.get("name").and_then(s),
                    }?;
                    Some((name, p.get("ORCID").and_then(s).and_then(|o| bare_orcid(&o))))
                })
                .unzip()
        })
        .unwrap_or_default();
    let orcids = if orcids.iter().any(Option::is_some) { orcids } else { vec![] };
    let event: Vec<String> = m
        .get("event")
        .map(|e| [e.get("acronym").and_then(s), e.get("name").and_then(s)].into_iter().flatten().collect())
        .unwrap_or_default();
    let editors: Vec<String> = m
        .get("editor")
        .and_then(J::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| match (p.get("given").and_then(s), p.get("family").and_then(s)) {
                    (Some(g), Some(f)) => Some(format!("{g} {f}")),
                    (None, Some(f)) => Some(f),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let date = ["published-print", "published-online", "issued", "published", "created"].iter().find_map(|k| {
        m.get(*k)
            .and_then(|d| d.get("date-parts"))
            .and_then(|p| p.get(0))
            .and_then(J::as_array)
            .filter(|a| !a.is_empty())
            .cloned()
    });
    let year = date.as_ref().and_then(|d| d.first()).and_then(J::as_i64).map(|y| y as i32);
    let month = date.as_ref().and_then(|d| d.get(1)).and_then(J::as_i64).map(|m| m as u8);
    let kind = m.get("type").and_then(s).unwrap_or_default();
    let entry_type = match kind.as_str() {
        "journal-article" => "article",
        "proceedings-article" => "inproceedings",
        "book-chapter" | "book-section" | "book-part" | "reference-entry" => "chapter",
        "book" | "monograph" | "edited-book" | "reference-book" => "book",
        "dissertation" => "thesis",
        "report" | "report-component" => "report",
        "posted-content" | "dataset" => "misc",
        _ => "misc",
    };
    let doi = m.get("DOI").and_then(s);
    Ok(RefRecord {
        entry_type: entry_type.into(),
        title,
        authors,
        orcids,
        editors,
        year,
        month,
        container: m.get("container-title").and_then(s),
        publisher: m.get("publisher").and_then(s),
        volume: m.get("volume").and_then(s),
        number: m.get("issue").and_then(s),
        event,
        pages: m.get("page").and_then(s).map(|p| p.replace('-', "--")),
        url: doi.as_ref().map(|d| format!("https://doi.org/{d}")).or_else(|| m.get("URL").and_then(s)),
        doi,
        abstract_: m.get("abstract").and_then(s).map(|a| strip_tags(&a)),
        ..Default::default()
    })
}

/// `0000-0002-1825-0097` from an ORCID iD in any form (`https://orcid.org/..`).
pub fn bare_orcid(s: &str) -> Option<String> {
    let re = regex_lite::Regex::new(r"(\d{4}-\d{4}-\d{4}-\d{3}[\dXx])").unwrap();
    re.captures(s).map(|c| c[1].to_ascii_uppercase())
}

/// `best_oa_location.url_for_pdf` of an Unpaywall response (any OA
/// location with a PDF URL as a fallback).
pub fn unpaywall_pdf(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<J>(json) else { return vec![] };
    let mut out = Vec::new();
    if let Some(u) = v.get("best_oa_location").and_then(|l| l.get("url_for_pdf")).and_then(J::as_str) {
        out.push(u.to_string());
    }
    if let Some(a) = v.get("oa_locations").and_then(J::as_array) {
        for l in a {
            if let Some(u) = l.get("url_for_pdf").and_then(J::as_str)
                && !out.iter().any(|x| x == u)
            {
                out.push(u.to_string());
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dois() {
        assert_eq!(parse_doi("doi:10.1145/3729281").as_deref(), Some("10.1145/3729281"));
        assert_eq!(
            parse_doi("https://doi.org/10.1007/978-3-030-99336-8_1").as_deref(),
            Some("10.1007/978-3-030-99336-8_1")
        );
        assert_eq!(parse_doi("10.1109/LICS.2019.8785708").as_deref(), Some("10.1109/LICS.2019.8785708"));
        assert_eq!(parse_doi("2301.00001"), None);
        assert_eq!(doi_in_url("https://dl.acm.org/doi/10.1145/3729281").as_deref(), Some("10.1145/3729281"));
        assert_eq!(doi_in_url("https://dl.acm.org/doi/pdf/10.1145/3729281?x=1").as_deref(), Some("10.1145/3729281"));
        assert_eq!(
            doi_in_url("https://link.springer.com/chapter/10.1007/978-3-030-99336-8_1").as_deref(),
            Some("10.1007/978-3-030-99336-8_1")
        );
        assert_eq!(doi_in_url("https://ieeexplore.ieee.org/document/8785708"), None);
    }
}
