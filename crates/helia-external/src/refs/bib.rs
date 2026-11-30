//! BibTeX: `helia ref import FILE.bib` (fields through hayagriva, as the
//! bibliography loader does; the verbatim item and raw fields through
//! biblatex), and BibTeX generation for imported records.

use biblatex::ChunksExt;

use super::RefRecord;

/// Every item of a BibTeX/BibLaTeX file, with its key.
pub fn parse_bib(text: &str) -> Result<Vec<(String, RefRecord)>, String> {
    let lib = hayagriva::io::from_biblatex_str(text)
        .map_err(|errs| errs.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>().join("; "))?;
    let raw = biblatex::Bibliography::parse(text).map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    for e in lib.iter() {
        let key = e.key().to_string();
        let b = raw.get(&key);
        let field = |k: &str| {
            b.and_then(|b| b.get(k))
                .map(|c| c.format_verbatim())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        };
        let authors: Vec<String> =
            e.authors().map(|a| a.iter().map(|p| p.given_first(false)).collect()).unwrap_or_default();
        let editors: Vec<String> =
            e.editors().map(|a| a.iter().map(|p| p.given_first(false)).collect()).unwrap_or_default();
        let date = e.date_any();
        let bt = b.map(|b| b.entry_type.to_string().to_ascii_lowercase()).unwrap_or_else(|| "misc".into());
        let entry_type = match bt.as_str() {
            "article" => "article",
            "book" | "mvbook" | "collection" | "proceedings" => "book",
            "inbook" | "incollection" | "bookinbook" | "suppbook" => "chapter",
            "inproceedings" | "conference" => "inproceedings",
            "phdthesis" | "mastersthesis" | "thesis" => "thesis",
            "techreport" | "report" => "report",
            "online" | "www" => "web",
            "software" => "software",
            _ => "misc",
        };
        let container = e
            .parents()
            .first()
            .and_then(|p| p.title())
            .map(|t| t.to_string())
            .or_else(|| field("journal"))
            .or_else(|| field("journaltitle"))
            .or_else(|| field("booktitle"));
        let eprint = field("eprint").filter(|_| {
            field("archiveprefix").or_else(|| field("eprinttype")).is_none_or(|t| t.eq_ignore_ascii_case("arxiv"))
        });
        out.push((
            key,
            RefRecord {
                entry_type: entry_type.into(),
                title: e.title().map(|t| t.to_string()).unwrap_or_default(),
                authors,
                editors,
                year: date.map(|d| d.year),
                month: date.and_then(|d| d.month).map(|m| m + 1),
                container,
                publisher: e.publisher().and_then(|p| p.name()).map(|n| n.to_string()).or_else(|| field("publisher")),
                volume: e.volume().map(|v| v.to_string()),
                number: field("number").or_else(|| field("issue")),
                pages: e.page_range().map(|p| p.to_string().replace('-', "--").replace("----", "--")),
                doi: e.doi().map(str::to_string),
                url: e.url_any().map(|u| u.value.to_string()),
                eprint,
                abstract_: field("abstract"),
                bibtex: b.map(|b| b.to_biblatex_string()),
                // which sources listed a cited work (bibliography files)
                extra: field("sources").map(|v| vec![("sources".to_string(), v)]).unwrap_or_default(),
                ..Default::default()
            },
        ));
    }
    Ok(out)
}

/// A BibTeX item for a record (used when the source gave none): the
/// generator reference pages and `helia export --to bib` use.
pub fn to_bibtex(key: &str, r: &RefRecord) -> String {
    let cf = helia_core::bibtex::CiteFields {
        entry_type: r.entry_type.clone(),
        title: r.title.clone(),
        author: r.authors.clone(),
        editor: r.editors.clone(),
        year: r.year,
        month: r.month.filter(|m| (1..=12).contains(m)),
        container: r.container.clone(),
        publisher: r.publisher.clone(),
        volume: r.volume.clone(),
        number: r.number.clone(),
        pages: r.pages.clone(),
        doi: r.doi.clone(),
        url: r.url.clone(),
        eprint: r.eprint.clone(),
        note: None,
    };
    let mut s = cf.to_bibtex(key);
    if r.eprint.is_some()
        && let Some((_, v)) = r.extra.iter().find(|(k, _)| k == "primaryclass")
        && s.ends_with("\n}")
    {
        s.truncate(s.len() - 2);
        s.push_str(&format!(",\n  primaryclass = {{{}}}\n}}", helia_core::bibtex::verbatim(v)));
    }
    s
}
