//! Publisher landing pages: Highwire Press `citation_*` meta tags (used by
//! ACM, IEEE, Springer, most journals and repositories), Dublin Core, and
//! the DOI embedded in page metadata.

use super::RefRecord;
use crate::dom;

/// What a landing page says about the work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Landing {
    pub doi: Option<String>,
    pub record: Option<RefRecord>,
    pub pdf_url: Option<String>,
}

/// Parse a landing page. `page_url` resolves relative `citation_pdf_url`s.
pub fn parse(html: &str, page_url: &str) -> Landing {
    let d = dom::parse(html);
    let mut metas: Vec<(String, String)> = Vec::new();
    for n in dom::descendants(&d.document) {
        if dom::tag(&n) != Some("meta") {
            continue;
        }
        let name = dom::attr(&n, "name").or_else(|| dom::attr(&n, "property")).unwrap_or_default().to_ascii_lowercase();
        if let Some(c) = dom::attr(&n, "content") {
            let c = c.split_whitespace().collect::<Vec<_>>().join(" ");
            if !c.is_empty() {
                metas.push((name, c));
            }
        }
    }
    let get = |k: &str| metas.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let all = |k: &str| metas.iter().filter(|(n, _)| n == k).map(|(_, v)| v.clone()).collect::<Vec<_>>();
    let doi = get("citation_doi")
        .or_else(|| get("dc.identifier").filter(|x| x.contains("10.")))
        .or_else(|| get("prism.doi"))
        .and_then(|x| super::crossref::parse_doi(&x))
        .or_else(|| {
            // IEEE Xplore: `xplGlobal.document.metadata = {"doi":"10.1109/..", ..}`.
            let re = regex_lite::Regex::new(r#""doi"\s*:\s*"(10\.[^"\s]+)""#).unwrap();
            re.captures(html).and_then(|c| c.get(1)).map(|m| m.as_str().to_string())
        });
    let pdf_url =
        get("citation_pdf_url").and_then(|u| url::Url::parse(page_url).ok()?.join(&u).ok()).map(|u| u.to_string());
    let record = get("citation_title").map(|title| {
        let mut authors = all("citation_author");
        if authors.is_empty() {
            authors = all("dc.creator");
        }
        // "Family, Given" -> "Given Family".
        let authors = authors
            .into_iter()
            .map(|a| match a.split_once(',') {
                Some((f, g)) if !g.trim().is_empty() => format!("{} {}", g.trim(), f.trim()),
                _ => a,
            })
            .collect();
        let date = get("citation_publication_date")
            .or_else(|| get("citation_date"))
            .or_else(|| get("citation_online_date"))
            .or_else(|| get("citation_cover_date"))
            .or_else(|| get("dc.date"))
            .unwrap_or_default();
        let nums: Vec<i64> = date.split(|c: char| !c.is_ascii_digit()).filter_map(|x| x.parse().ok()).collect();
        let year = nums.iter().find(|n| **n > 999).map(|y| *y as i32);
        let month = if nums.first().is_some_and(|n| *n > 999) {
            nums.get(1).map(|m| *m as u8).filter(|m| (1..=12).contains(m))
        } else {
            None
        };
        let conf = get("citation_conference_title");
        let journal = get("citation_journal_title");
        let pages = match (get("citation_firstpage"), get("citation_lastpage")) {
            (Some(a), Some(b)) => Some(format!("{a}--{b}")),
            (Some(a), None) => Some(a),
            _ => None,
        };
        RefRecord {
            entry_type: if conf.is_some() {
                "inproceedings"
            } else if journal.is_some() {
                "article"
            } else if get("citation_dissertation_institution").is_some() {
                "thesis"
            } else if get("citation_technical_report_institution").is_some() {
                "report"
            } else {
                "misc"
            }
            .into(),
            title,
            authors,
            year,
            month,
            container: conf.or(journal).or_else(|| get("citation_inbook_title")),
            publisher: get("citation_publisher").or_else(|| get("dc.publisher")),
            volume: get("citation_volume"),
            pages,
            doi: doi.clone(),
            url: Some(page_url.to_string()),
            eprint: get("citation_arxiv_id"),
            abstract_: get("citation_abstract").or_else(|| get("dc.description")).or_else(|| get("description")),
            ..Default::default()
        }
    });
    Landing { doi, record, pdf_url }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highwire() {
        let html = r#"<html><head>
<meta name="citation_title" content="A Paper">
<meta name="citation_author" content="Doe, Jane"><meta name="citation_author" content="John Roe">
<meta name="citation_publication_date" content="2021/06/15">
<meta name="citation_conference_title" content="POPL">
<meta name="citation_firstpage" content="1"><meta name="citation_lastpage" content="30">
<meta name="citation_doi" content="10.1145/1234.5678">
<meta name="citation_pdf_url" content="/pdf/1234.pdf">
</head><body></body></html>"#;
        let l = parse(html, "https://pub.example/article/1");
        assert_eq!(l.doi.as_deref(), Some("10.1145/1234.5678"));
        assert_eq!(l.pdf_url.as_deref(), Some("https://pub.example/pdf/1234.pdf"));
        let r = l.record.unwrap();
        assert_eq!(r.authors, vec!["Jane Doe", "John Roe"]);
        assert_eq!((r.year, r.month), (Some(2021), Some(6)));
        assert_eq!(r.entry_type, "inproceedings");
        assert_eq!(r.pages.as_deref(), Some("1--30"));
    }
}
