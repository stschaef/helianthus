//! A paper's bibliography: every work it cites (`helia ref bibliography`),
//! merged from several independent sources: the publisher's list deposited
//! with Crossref, OpenAlex, Semantic Scholar and OpenCitations. Items naming
//! the same work (any shared identity key) are one item, which records the
//! sources that listed it. Each item keeps
//! what identifies the cited work (DOI, arXiv ID, title, year), so it can be
//! matched to references added to the project later (`helia_core::works`).
//! It is stored beside the reference as BibTeX (`refs/<id>/<id>.bib`, one
//! item per cited work, in order), which the build reads.

use serde_json::Value as J;

/// A fetched bibliography: the merged items, each source's count, and the
/// number of references the publisher reports (Crossref), when it does.
#[derive(Clone, Debug, Default)]
pub struct Fetched {
    pub items: Vec<BibItem>,
    pub counts: Vec<(String, usize)>,
    pub expected: Option<usize>,
    /// Sources that could not be read, with why: the merge is then partial.
    pub failed: Vec<(String, String)>,
}

/// One cited work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BibItem {
    pub doi: Option<String>,
    pub arxiv: Option<String>,
    pub title: Option<String>,
    pub year: Option<i64>,
    /// The sources that list it ("crossref", "openalex", "semanticscholar",
    /// "opencitations").
    pub sources: Vec<String>,
}

impl BibItem {
    fn keys(&self) -> Vec<String> {
        helia_core::works::item_keys(None, self.doi.as_deref(), self.arxiv.as_deref(), self.title.as_deref(), self.year)
    }

    /// The keys for recognising one work across sources: its identity keys, and
    /// its title without the year (sources disagree on years, or give none).
    fn merge_keys(&self) -> Vec<String> {
        let mut k = self.keys();
        if let Some(t) = self.title.as_deref().and_then(helia_core::works::title_words) {
            // and without articles ("implementing a modal …" / "implementing modal …")
            let bare: Vec<&str> = t.split(' ').filter(|w| !matches!(*w, "a" | "an" | "the")).collect();
            k.push(format!("title-bare:{}", bare.join(" ")));
            // and without word breaks ("feed-forward" / "feedforward")
            k.push(format!("title-flat:{}", bare.concat()));
            k.push(format!("title:{t}"));
        } else if let (Some(t), Some(y)) = (self.title.as_deref(), self.year) {
            // a short title ("Linear Logic", "LL(*)") merges only with the same year
            let w: String = t.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect();
            k.push(format!("title-short:{}|{y}", w.split_whitespace().collect::<Vec<_>>().join(" ")));
        }
        k.sort();
        k.dedup();
        k
    }

    /// Whether the item names the work at all (a DOI, an arXiv ID, or a title
    /// long enough to be matched).
    pub fn names_something(&self) -> bool {
        !helia_core::works::item_keys(
            None,
            self.doi.as_deref(),
            self.arxiv.as_deref(),
            self.title.as_deref(),
            self.year,
        )
        .is_empty()
    }
}

fn clean(s: Option<&str>) -> Option<String> {
    let s = s?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then_some(s)
}

/// A cited work's title as the sources give it, without what is not the title:
/// a leading `2023b.` (a citation label), a trailing ` In <venue> …` or
/// `. <venue> …`, and a trailing page range (`111–122`). `None` when what is
/// left looks like a venue rather than a work (`ACM Symposium on Principles of
/// Programming Languages (POPL). ACM Press`).
pub fn clean_title(t: &str) -> Option<String> {
    let mut t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    // "2023b. Title" / "2019. Title"
    if let Some((head, rest)) = t.split_once(". ")
        && head.len() <= 5
        && head.chars().take(4).all(|c| c.is_ascii_digit())
    {
        t = rest.to_string();
    }
    // "Title. In ACM Symposium …" / "Title In Usenix Security Symposium. 1465–1482"
    for sep in [". In ", " In "] {
        if let Some(i) = t.find(sep) {
            let venue = &t[i + sep.len()..];
            if looks_like_venue(venue) || venue.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                t.truncate(i);
            }
        }
    }
    // "Title. CoRR, abs/…" / "Title. Journal of …" / "Title. ESOP’90": the
    // rest of a reference string after the title
    if let Some(i) = t.find(". ").filter(|i| *i >= 12) {
        let tail = &t[i + 2..];
        let first = tail.split_whitespace().next().unwrap_or("");
        let acronym = first.chars().filter(|c| c.is_alphabetic()).count() >= 2
            && first.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
        let lead = [
            "CoRR",
            "arXiv",
            "ArXiv",
            "In ",
            "Journal",
            "J. ",
            "Annals",
            "Logical Methods",
            "Information and",
            "Master",
            "PhD",
            "Ph.D",
            "Technical report",
            "Tech. rep",
            "Research report",
            "http",
            "Proc",
            "(",
            "Dritter",
            "Naval",
            "Theoretical Computer",
            "Mathematical Structures",
        ];
        if looks_like_venue(tail)
            || lead.iter().any(|p| tail.starts_with(p))
            || tail.chars().next().is_some_and(|c| c.is_ascii_digit())
            || acronym
        {
            t.truncate(i);
        }
    }
    // a trailing page range or "pp. 12–34"
    let trimmed = t.trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '–' | '-' | ' ' | '.'));
    if trimmed.len() + 3 < t.len() && trimmed.len() > 10 {
        t = trimmed.to_string();
    }
    let t = t.trim().trim_end_matches(['.', ',']).to_string();
    (!t.is_empty() && !looks_like_venue(&t)).then_some(t)
}

/// Whether a string names a venue or a publisher rather than a work.
pub fn looks_like_venue(s: &str) -> bool {
    let l = s.to_lowercase();
    let starts = [
        "acm ",
        "ieee ",
        "usenix ",
        "proceedings",
        "conference record",
        "annual acm",
        "principles of programming",
        "programming language design",
        "security and privacy",
        "theoretic security",
        "international conference",
        "symposium on",
        "workshop on",
        "journal of",
        "lecture notes",
        "springer",
        "acm press",
        "elsevier",
    ];
    // never a work's title: a proceedings volume, a journal's draft header
    if ["advances in neural information processing", "under consideration for publication"]
        .iter()
        .any(|p| l.starts_with(p))
    {
        return true;
    }
    let words = l.split_whitespace().count();
    let venue_word =
        ["symposium", "conference", "workshop", "proceedings", "journal", "press"].iter().any(|w| l.contains(w));
    starts.iter().any(|p| l.starts_with(p)) && (venue_word || words <= 6)
}

/// Semantic Scholar's `/paper/{id}/references?fields=title,year,externalIds`.
pub fn parse_s2(json: &str) -> Result<Vec<BibItem>, String> {
    let v: J = serde_json::from_str(json).map_err(|e| format!("Semantic Scholar: {e}"))?;
    let data = v.get("data").and_then(J::as_array).ok_or("Semantic Scholar: no reference list")?;
    let mut out = Vec::new();
    for x in data {
        let Some(p) = x.get("citedPaper") else { continue };
        let ids = p.get("externalIds");
        let id = |k: &str| clean(ids.and_then(|i| i.get(k)).and_then(J::as_str));
        let item = BibItem {
            doi: id("DOI").map(|d| d.to_lowercase()),
            arxiv: id("ArXiv"),
            title: p.get("title").and_then(J::as_str).and_then(clean_title),
            year: p.get("year").and_then(J::as_i64),
            sources: vec!["semanticscholar".into()],
        };
        if item.names_something() {
            out.push(item);
        }
    }
    Ok(out)
}

/// Crossref's `works/{doi}` `reference` list (publishers deposit it for some
/// works, often with a DOI, sometimes only an unstructured citation), and the
/// number of references the publisher reports (`references-count`).
pub fn parse_crossref(json: &str) -> (Vec<BibItem>, Option<usize>) {
    let Ok(v) = serde_json::from_str::<J>(json) else { return (vec![], None) };
    let expected = v.pointer("/message/references-count").and_then(J::as_u64).map(|n| n as usize);
    let refs = v.pointer("/message/reference").and_then(J::as_array).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for r in &refs {
        let s = |k: &str| clean(r.get(k).and_then(J::as_str));
        let item = BibItem {
            doi: s("DOI").map(|d| d.to_lowercase()),
            arxiv: None,
            title: s("article-title").or_else(|| s("volume-title")).as_deref().and_then(clean_title),
            year: s("year").and_then(|y| y.get(..4).and_then(|y| y.parse().ok())),
            sources: vec!["crossref".into()],
        };
        if item.names_something() {
            out.push(item);
        }
    }
    (out, expected)
}

/// OpenAlex: the `referenced_works` of `works/doi:{doi}` (OpenAlex IDs).
pub fn parse_openalex_refs(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<J>(json) else { return vec![] };
    v.get("referenced_works")
        .and_then(J::as_array)
        .map(|a| a.iter().filter_map(J::as_str).map(|s| s.rsplit('/').next().unwrap_or(s).to_string()).collect())
        .unwrap_or_default()
}

/// OpenAlex works (`works?filter=openalex:W1|W2..`) as items.
pub fn parse_openalex_works(json: &str) -> Vec<BibItem> {
    let Ok(v) = serde_json::from_str::<J>(json) else { return vec![] };
    let mut out = Vec::new();
    for w in v.get("results").and_then(J::as_array).into_iter().flatten() {
        let doi = w.get("doi").and_then(J::as_str).and_then(helia_core::works::doi_key);
        let item = BibItem {
            arxiv: doi.as_deref().and_then(|k| k.strip_prefix("arxiv:")).map(str::to_string),
            doi: doi.as_deref().and_then(|k| k.strip_prefix("doi:")).map(str::to_string),
            title: w.get("title").and_then(J::as_str).and_then(clean_title),
            year: w.get("publication_year").and_then(J::as_i64),
            sources: vec!["openalex".into()],
        };
        if item.names_something() {
            out.push(item);
        }
    }
    out
}

/// OpenCitations (`index/v2/references/doi:{doi}`): the cited works' DOIs.
pub fn parse_opencitations(json: &str) -> Vec<BibItem> {
    let Ok(v) = serde_json::from_str::<J>(json) else { return vec![] };
    let mut out = Vec::new();
    for c in v.as_array().into_iter().flatten() {
        let cited = c.get("cited").and_then(J::as_str).unwrap_or("");
        if let Some(d) = cited.split_whitespace().find_map(|t| t.strip_prefix("doi:")) {
            out.push(BibItem {
                doi: Some(d.to_lowercase()),
                sources: vec!["opencitations".into()],
                ..Default::default()
            });
        }
    }
    out
}

/// The items of every source as one list: items sharing an identity key (DOI,
/// arXiv ID, or title and year) are one work, whose fields are the first
/// source's that has them and whose `sources` are all of those listing it.
/// Order: the first source's order, then each further source's new works.
pub fn merge(lists: Vec<Vec<BibItem>>) -> Vec<BibItem> {
    merge_except(lists, &[])
}

/// `merge`, leaving out the works with any of `own` keys (the citing paper
/// itself: sources sometimes list a paper, or its artifact, in its own list).
pub fn merge_except(lists: Vec<Vec<BibItem>>, own: &[String]) -> Vec<BibItem> {
    let mut out: Vec<BibItem> = Vec::new();
    let mut by_key: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for list in lists {
        for item in list {
            let keys = item.merge_keys();
            if keys.iter().any(|k| own.contains(k)) {
                continue;
            }
            // every existing work this item shares a key with (two, when it bridges them)
            let mut hits: Vec<usize> = keys.iter().filter_map(|k| by_key.get(k).copied()).collect();
            hits.sort();
            hits.dedup();
            let i = match hits.first() {
                None => {
                    out.push(BibItem { sources: vec![], ..Default::default() });
                    out.len() - 1
                }
                Some(&i) => i,
            };
            for &j in hits.iter().skip(1) {
                let other = std::mem::take(&mut out[j]);
                absorb(&mut out[i], other);
            }
            absorb(&mut out[i], item);
            for k in out[i].merge_keys() {
                by_key.insert(k, i);
            }
            for &j in hits.iter().skip(1) {
                for (_, v) in by_key.iter_mut().filter(|(_, v)| **v == j) {
                    *v = i;
                }
            }
        }
    }
    out.retain(|it| !it.sources.is_empty());
    merge_prefixes(out)
}

/// One work cited twice, once with its title cut short or run on ("… Text
/// Processing Language" / "… Text Processing Language (Extended Abstract)"):
/// items of the same year where one title's first five or more words are
/// the whole of the other's merge, into the first.
fn merge_prefixes(mut items: Vec<BibItem>) -> Vec<BibItem> {
    let words = |it: &BibItem| -> Vec<String> {
        it.title
            .as_deref()
            .and_then(helia_core::works::title_words)
            .map(|t| t.split(' ').filter(|w| !matches!(*w, "a" | "an" | "the")).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let mut i = 0;
    while i < items.len() {
        let mut j = i + 1;
        while j < items.len() {
            let (a, b) = (words(&items[i]), words(&items[j]));
            let (short, long) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
            let same_year = items[i].year.is_some() && items[i].year == items[j].year;
            let clash = |x: &Option<String>, y: &Option<String>| x.is_some() && y.is_some() && x != y;
            if same_year
                && short.len() >= 5
                && long.starts_with(short)
                && !clash(&items[i].doi, &items[j].doi)
                && !clash(&items[i].arxiv, &items[j].arxiv)
            {
                let other = items.remove(j);
                // the shorter title is the title; the rest was the reference string's
                if words(&other).len() < words(&items[i]).len() {
                    items[i].title = other.title.clone();
                }
                absorb(&mut items[i], other);
            } else {
                j += 1;
            }
        }
        i += 1;
    }
    items
}

/// Leave out what the paper cannot have cited, the aggregators' known errors:
/// a work dated more than a year after the paper (`year`), and, when more
/// than one source was read (`sources_read`), any work neither an
/// [`AUTHORITATIVE`] source lists nor two sources agree on. An aggregator alone misreads
/// reference strings: it matches them to a later version of the cited paper,
/// to a work with a similar title, or to a work citing the paper instead.
/// Sources a single listing from is enough: the publisher's list, and the paper's own reference list
/// (`paper`, from a validation against the paper).
pub const AUTHORITATIVE: [&str; 2] = ["crossref", "paper"];

/// Whether a bibliography file was validated against the paper's own reference list (its header
/// says so): fetching or tidying again would undo the corrections.
pub fn validated(text: &str) -> bool {
    text.lines().take_while(|l| l.starts_with('%') || l.trim().is_empty()).any(|l| l.starts_with("% validated"))
}

pub fn vet(items: Vec<BibItem>, year: Option<i64>, sources_read: usize) -> Vec<BibItem> {
    items
        .into_iter()
        .filter(|it| !matches!((year, it.year), (Some(y), Some(c)) if c > y + 1))
        .filter(|it| {
            sources_read < 2 || it.sources.iter().any(|s| AUTHORITATIVE.contains(&s.as_str())) || it.sources.len() >= 2
        })
        .collect()
}

/// A bibliography written earlier, brought up to the current rules without
/// fetching again: titles cleaned again, items merged again (their sources
/// joined), the paper itself and works dated after it left out.
pub fn tidy(items: Vec<BibItem>, own: &[String], year: Option<i64>) -> Vec<BibItem> {
    let items: Vec<BibItem> = items
        .into_iter()
        .map(|mut it| {
            it.title = it.title.as_deref().and_then(clean_title);
            it
        })
        .filter(BibItem::names_something)
        .collect();
    // the sources read are those that listed something
    let mut read: Vec<&String> = items.iter().flat_map(|it| &it.sources).collect();
    read.sort();
    read.dedup();
    let read = read.len();
    vet(merge_except(vec![items], own), year, read)
}

fn absorb(into: &mut BibItem, from: BibItem) {
    if into.doi.is_none() {
        into.doi = from.doi;
    }
    if into.arxiv.is_none() {
        into.arxiv = from.arxiv;
    }
    if into.title.is_none() {
        into.title = from.title;
    }
    if into.year.is_none() {
        into.year = from.year;
    }
    for s in from.sources {
        if !into.sources.contains(&s) {
            into.sources.push(s);
        }
    }
}

fn bib_value(s: &str) -> String {
    // braces keep BibTeX from re-casing; unbalanced ones would end the value
    let mut depth = 0i32;
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '{' => {
                depth += 1;
                out.push(c)
            }
            '}' if depth > 0 => {
                depth -= 1;
                out.push(c)
            }
            '}' => {}
            '\n' | '\r' | '\t' => out.push(' '),
            // `$` opens math and `%` a comment: literal here ("$32 million …")
            '$' | '%' if !out.ends_with('\\') => {
                out.push('\\');
                out.push(c)
            }
            c => out.push(c),
        }
    }
    for _ in 0..depth {
        out.push('}');
    }
    out
}

/// The items as a BibTeX file: `@misc{c1, ..}`, `@misc{c2, ..}`, .. in order.
pub fn to_bib(items: &[BibItem]) -> String {
    let mut o = String::from("% What the paper cites, one item per work in order (helia ref bibliography).\n");
    for (n, it) in items.iter().enumerate() {
        o.push_str(&format!("\n@misc{{c{},\n", n + 1));
        if let Some(t) = &it.title {
            o.push_str(&format!("  title = {{{}}},\n", bib_value(t)));
        }
        if let Some(y) = it.year {
            o.push_str(&format!("  year = {{{y}}},\n"));
        }
        if let Some(d) = &it.doi {
            o.push_str(&format!("  doi = {{{}}},\n", bib_value(d)));
        }
        if let Some(a) = &it.arxiv {
            o.push_str(&format!("  eprint = {{{}}},\n  archiveprefix = {{arXiv}},\n", bib_value(a)));
        }
        if !it.sources.is_empty() {
            o.push_str(&format!("  sources = {{{}}},\n", it.sources.join(", ")));
        }
        o.push_str("}\n");
    }
    o
}

/// The items of a bibliography file (as `to_bib` writes it, or any BibTeX:
/// `doi`, `eprint`, `title`, `year`), in order.
pub fn from_bib(text: &str) -> Result<Vec<BibItem>, String> {
    let items = super::bib::parse_bib(text)?;
    Ok(items
        .into_iter()
        .map(|(_, r)| BibItem {
            doi: r.doi.map(|d| d.to_lowercase()),
            arxiv: r.eprint,
            title: clean(Some(r.title.as_str())),
            year: r.year.map(i64::from),
            sources: r
                .extra
                .iter()
                .find(|(k, _)| k == "sources")
                .map(|(_, v)| v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
                .unwrap_or_default(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(doi: Option<&str>, title: Option<&str>, year: Option<i64>, src: &str) -> BibItem {
        BibItem {
            doi: doi.map(str::to_string),
            title: title.map(str::to_string),
            year,
            sources: vec![src.into()],
            ..Default::default()
        }
    }

    #[test]
    fn titles_cleaned() {
        assert_eq!(
            clean_title("2023b. Reproduction Package for the Paper").as_deref(),
            Some("Reproduction Package for the Paper")
        );
        assert_eq!(
            clean_title("Parsing Expression Grammars: A Recognition-based Syntactic Foundation. In ACM Symposium on Principles of Programming Languages (POPL). 111–122").as_deref(),
            Some("Parsing Expression Grammars: A Recognition-based Syntactic Foundation")
        );
        assert_eq!(clean_title("ACM Symposium on Principles of Programming Languages (POPL). ACM Press"), None);
        assert_eq!(
            clean_title("USENIX Symposium on Operating Systems Design and Implementation (OSDI). 615–628"),
            None
        );
        assert_eq!(clean_title("Z3: An Efficient SMT Solver").as_deref(), Some("Z3: An Efficient SMT Solver"));
        assert_eq!(clean_title("Journal of Functional Programming").map(|_| ()), None);
        for (raw, want) in [
            (
                "Generalized convolution and efficient language recognition. CoRR, abs/2011.01234",
                "Generalized convolution and efficient language recognition",
            ),
            (
                "On the expressive power of programming languages. ESOP’90",
                "On the expressive power of programming languages",
            ),
            (
                "Sage: Hybrid Checking for Flexible Specifications. In Scheme and Functional Programming Workshop",
                "Sage: Hybrid Checking for Flexible Specifications",
            ),
            (
                "Modular verification of distributed systems with Grove. Master's thesis",
                "Modular verification of distributed systems with Grove",
            ),
            ("Types, Abstraction and Parametric Polymorphism", "Types, Abstraction and Parametric Polymorphism"),
            ("Dr. Strangelove. A film", "Dr. Strangelove. A film"),
        ] {
            assert_eq!(clean_title(raw).as_deref(), Some(want), "{raw}");
        }
        assert_eq!(
            clean_title(
                "Advances in Neural Information Processing Systems 31: Annual Conference on Neural Information Processing Systems 2018"
            ),
            None
        );
        assert_eq!(
            clean_title("Under Consideration for Publication in J. Functional Programming Ott: Effective tool support"),
            None
        );
    }

    #[test]
    fn merging_by_title_across_years_and_leaving_out_the_paper() {
        let a = vec![
            it(None, Some("Monadic parsing in Haskell"), Some(1998), "openalex"),
            it(Some("10.1/self"), None, None, "crossref"),
        ];
        let b = vec![it(None, Some("Monadic Parsing in Haskell."), None, "semanticscholar")];
        let own = vec!["doi:10.1/self".to_string()];
        let m = merge_except(vec![a, b], &own);
        assert_eq!(m.len(), 1, "{m:?}");
        assert_eq!(m[0].sources, vec!["openalex", "semanticscholar"]);
    }

    #[test]
    fn merging_cut_and_run_on_titles() {
        let a = it(
            None,
            Some("Regular Expression Types for Strings in a Text Processing Language"),
            Some(2003),
            "crossref",
        );
        let b = it(
            Some("10.1/r"),
            Some("Regular Expression Types for Strings in a Text Processing Language (Extended Abstract)"),
            Some(2003),
            "openalex",
        );
        let c = it(
            None,
            Some("Formal verification of piece-wise linear feed-forward neural networks"),
            Some(2017),
            "crossref",
        );
        let d = it(
            None,
            Some("Formal Verification of Piecewise Linear Feedforward Neural Networks"),
            Some(2017),
            "openalex",
        );
        let other_year = it(
            None,
            Some("Regular Expression Types for Strings in a Text Processing Language, revised"),
            Some(2009),
            "crossref",
        );
        let m = merge_except(vec![vec![a, c], vec![b, d, other_year]], &[]);
        assert_eq!(m.len(), 3, "{m:?}");
        assert_eq!(m[0].title.as_deref(), Some("Regular Expression Types for Strings in a Text Processing Language"));
        assert_eq!(m[0].doi.as_deref(), Some("10.1/r"));
        assert_eq!(m[1].sources, vec!["crossref".to_string(), "openalex".to_string()]);
    }

    #[test]
    fn dollar_and_percent_round_trip() {
        let items = vec![it(Some("10.1/d"), Some("$32 million stolen, 5% recovered"), Some(2016), "paper")];
        let back = from_bib(&to_bib(&items)).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].doi.as_deref(), Some("10.1/d"));
        assert!(
            back[0].title.as_deref().is_some_and(|t| t.contains("32 million") && t.contains("recovered")),
            "{:?}",
            back[0].title
        );
    }

    #[test]
    fn validated_files() {
        assert!(validated(
            "% What the paper cites.\n% validated against the paper's own reference list (PDF), 2026-09-29.\n\n@misc{c1,\n}\n"
        ));
        assert!(!validated("% What the paper cites.\n\n@misc{c1,\n  title = {% validated}\n}\n"));
        let paper = it(None, Some("Only the paper itself lists this"), Some(2005), "paper");
        assert_eq!(vet(vec![paper.clone()], Some(2010), 3), vec![paper], "the paper's own list is enough");
    }

    #[test]
    fn vetting() {
        let late = it(Some("10.1/late"), Some("A result from long after"), Some(2023), "openalex");
        let lone = it(Some("10.1/lone"), Some("Only one aggregator lists this"), Some(2005), "semanticscholar");
        let publ = it(Some("10.1/p"), Some("The publisher lists this one"), Some(2005), "crossref");
        let v = vet(vec![late.clone(), lone.clone(), publ.clone()], Some(2010), 3);
        assert_eq!(v, vec![publ.clone()], "several sources: the uncorroborated and the late go");
        let v = vet(vec![late, lone.clone(), publ.clone()], Some(2010), 1);
        assert_eq!(v, vec![lone, publ], "one source: only the anachronism goes");
    }

    #[test]
    fn merging() {
        let a = vec![
            it(Some("10.1/A"), Some("Linear logic and its uses"), Some(1987), "crossref"),
            it(None, Some("A paper with no doi here"), Some(2001), "crossref"),
        ];
        let b = vec![
            it(Some("10.1/a"), None, None, "opencitations"),
            it(Some("10.1/b"), Some("A paper with no doi here"), Some(2001), "openalex"),
            it(Some("10.1/c"), None, None, "opencitations"),
        ];
        let m = merge(vec![a, b]);
        assert_eq!(m.len(), 3, "{m:?}");
        assert_eq!(m[0].sources, vec!["crossref", "opencitations"], "same DOI, any case");
        assert_eq!(m[1].doi.as_deref(), Some("10.1/b"), "the title match gains the DOI");
        assert_eq!(m[1].sources, vec!["crossref", "openalex"]);
    }

    #[test]
    fn s2_items() {
        let j = r#"{"data":[
          {"citedPaper":{"title":"Parsing  with derivatives","year":2011,"externalIds":{"DOI":"10.1145/2034773.2034801"}}},
          {"citedPaper":{"title":"A proof","year":2020,"externalIds":{"ArXiv":"2001.00001"}}},
          {"citedPaper":{"title":"Untitled","year":null,"externalIds":{}}}
        ]}"#;
        let items = parse_s2(j).unwrap();
        assert_eq!(items.len(), 2, "the third names nothing");
        assert_eq!(items[0].title.as_deref(), Some("Parsing with derivatives"));
        assert_eq!(items[1].arxiv.as_deref(), Some("2001.00001"));
        let b = to_bib(&items);
        assert!(
            b.contains(
                "@misc{c1,\n  title = {Parsing with derivatives},\n  year = {2011},\n  doi = {10.1145/2034773.2034801},"
            ),
            "{b}"
        );
        let back = from_bib(&b).unwrap();
        assert_eq!(back, items, "a written file reads back the same");
    }

    #[test]
    fn crossref_items() {
        let j = r#"{"message":{"reference":[{"DOI":"10.1016/0304-3975(87)90045-4","article-title":"Linear logic","year":"1987"},
          {"unstructured":"Some thesis"}]}}"#;
        let (items, _) = parse_crossref(j);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].year, Some(1987));
    }
}
