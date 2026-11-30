//! Identity keys of scholarly works, for matching a paper's bibliography
//! against the references in a project.
//!
//! A work is known by any of: its DOI, its arXiv identifier, or its title
//! (with or without its year). Each is reduced to a *key* string that is the
//! same however the identifier was written, so matching is an equality join
//! in Datalog (`base/rules.dl`):
//!
//! - `doi:<doi>`: lower case, without a `https://doi.org/`, `dx.doi.org/` or
//!   `doi:` prefix; arXiv's own DOIs (`10.48550/arXiv.<id>`) are the arXiv key;
//! - `arxiv:<id>`: lower case, without an `arXiv:` or `arxiv.org/abs/`
//!   prefix and without its version (`v2`);
//! - `title:<words>` and `title:<words>|<year>`: the title folded to
//!   lower-case ASCII words (accents dropped, punctuation and markup
//!   ignored). Titles of fewer than three words give no key: too many
//!   different works share them ("Introduction").
//!
//! A reference gets every key it has ([`work_keys`]); a bibliography item the
//! keys it names ([`item_keys`]): its DOI and arXiv keys, and its title key
//! with the year when it gives one (else without), so an item with a year only
//! matches a reference of that year.

use unicode_normalization::UnicodeNormalization;

/// The DOI key of `s` (a DOI, a `doi:` string or a DOI URL), or `None` when
/// `s` is not a DOI. An arXiv DOI gives the arXiv key.
pub fn doi_key(s: &str) -> Option<String> {
    let t = s.trim();
    let lower = t.to_lowercase();
    let mut rest = lower.as_str();
    for p in ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "http://dx.doi.org/", "doi.org/", "doi:"] {
        if let Some(r) = rest.strip_prefix(p) {
            rest = r.trim();
            break;
        }
    }
    let rest = rest.trim_end_matches(['.', ',', ';']);
    let (prefix, suffix) = rest.split_once('/')?;
    let registrant = prefix.strip_prefix("10.")?;
    if registrant.is_empty() || !registrant.chars().all(|c| c.is_ascii_digit() || c == '.') || suffix.is_empty() {
        return None;
    }
    if rest.chars().any(char::is_whitespace) {
        return None;
    }
    if prefix == "10.48550" {
        return suffix.strip_prefix("arxiv.").and_then(arxiv_key);
    }
    Some(format!("doi:{rest}"))
}

/// The arXiv key of `s` (`2301.00001`, `2301.00001v2`, `arXiv:…`,
/// `math/0601001`, an `arxiv.org/abs|pdf/` URL), or `None`.
pub fn arxiv_key(s: &str) -> Option<String> {
    let lower = s.trim().to_lowercase();
    let mut rest = lower.as_str();
    if let Some(r) = rest.strip_prefix("arxiv:") {
        rest = r.trim();
    } else if let Some(i) = rest.find("arxiv.org/") {
        let after = &rest[i + "arxiv.org/".len()..];
        rest = after.strip_prefix("abs/").or_else(|| after.strip_prefix("pdf/")).unwrap_or(after);
        rest = rest.trim_end_matches('/').trim_end_matches(".pdf");
    }
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    // the version, if any
    let id = match rest.rfind('v') {
        Some(i) if i > 0 && !rest[i + 1..].is_empty() && rest[i + 1..].chars().all(|c| c.is_ascii_digit()) => {
            &rest[..i]
        }
        _ => rest,
    };
    let new_style = || {
        let (a, b) = id.split_once('.')?;
        (a.len() == 4
            && a.chars().all(|c| c.is_ascii_digit())
            && (4..=5).contains(&b.len())
            && b.chars().all(|c| c.is_ascii_digit()))
        .then_some(())
    };
    let old_style = || {
        let (a, b) = id.split_once('/')?;
        (!a.is_empty()
            && a.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && a.chars().all(|c| c.is_ascii_lowercase() || c == '.' || c == '-')
            && b.len() == 7
            && b.chars().all(|c| c.is_ascii_digit()))
        .then_some(())
    };
    (new_style().is_some() || old_style().is_some()).then(|| format!("arxiv:{id}"))
}

/// A title as lower-case ASCII words: markup (`{..}`, `\cmd`, `$..$` signs,
/// `#..(..)[..]` calls keep their text), accents and punctuation dropped.
/// `None` when fewer than three words remain.
pub fn title_words(title: &str) -> Option<String> {
    let folded: String = title.nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).collect();
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut chars = folded.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            // a TeX control word is not a word of the title
            while chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
                chars.next();
            }
            continue;
        }
        let c = match c {
            'ß' => {
                cur.push_str("ss");
                continue;
            }
            'æ' | 'Æ' => {
                cur.push_str("ae");
                continue;
            }
            'ø' | 'Ø' => 'o',
            'ł' | 'Ł' => 'l',
            c => c,
        };
        if c.is_alphanumeric() {
            cur.extend(c.to_lowercase());
        } else if !cur.is_empty() && !matches!(c, '\'' | '’') {
            words.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    (words.len() >= 3).then(|| words.join(" "))
}

/// Every key of a work with these identifiers (a reference in the project).
pub fn work_keys(doi: Option<&str>, arxiv: Option<&str>, title: Option<&str>, year: Option<i64>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(k) = doi.and_then(doi_key) {
        out.push(k);
    }
    if let Some(k) = arxiv.and_then(arxiv_key) {
        out.push(k);
    }
    if let Some(t) = title.and_then(title_words) {
        out.push(format!("title:{t}"));
        if let Some(y) = year {
            out.push(format!("title:{t}|{y}"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The keys a bibliography item names: a bare identifier (a DOI or an arXiv
/// ID, recognised by its shape), or the parts of a record. The title key
/// carries the year when the item gives one.
pub fn item_keys(
    bare: Option<&str>,
    doi: Option<&str>,
    arxiv: Option<&str>,
    title: Option<&str>,
    year: Option<i64>,
) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(k) = bare.and_then(|b| doi_key(b).or_else(|| arxiv_key(b))) {
        out.push(k);
    }
    if let Some(k) = doi.and_then(doi_key) {
        out.push(k);
    }
    if let Some(k) = arxiv.and_then(arxiv_key) {
        out.push(k);
    }
    if let Some(t) = title.and_then(title_words) {
        out.push(match year {
            Some(y) => format!("title:{t}|{y}"),
            None => format!("title:{t}"),
        });
    }
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dois() {
        for s in [
            "10.1145/3729281",
            "https://doi.org/10.1145/3729281",
            "DOI:10.1145/3729281",
            "http://dx.doi.org/10.1145/3729281.",
        ] {
            assert_eq!(doi_key(s).as_deref(), Some("doi:10.1145/3729281"), "{s}");
        }
        assert_eq!(doi_key("10.1016/S0019-9958(65)90426-2").as_deref(), Some("doi:10.1016/s0019-9958(65)90426-2"));
        assert_eq!(doi_key("10.48550/arXiv.2504.03995").as_deref(), Some("arxiv:2504.03995"));
        for s in ["", "10./x", "10.1145", "11.1145/x", "not a doi", "10.1145/a b"] {
            assert_eq!(doi_key(s), None, "{s}");
        }
    }

    #[test]
    fn arxiv_ids() {
        for s in [
            "2504.03995",
            "2504.03995v3",
            "arXiv:2504.03995",
            "https://arxiv.org/abs/2504.03995v2",
            "https://arxiv.org/pdf/2504.03995.pdf",
        ] {
            assert_eq!(arxiv_key(s).as_deref(), Some("arxiv:2504.03995"), "{s}");
        }
        assert_eq!(arxiv_key("math/0601001v1").as_deref(), Some("arxiv:math/0601001"));
        assert_eq!(arxiv_key("1234.5").as_deref(), None);
        assert_eq!(arxiv_key("10.1145/3729281"), None);
    }

    #[test]
    fn titles() {
        assert_eq!(
            title_words("Towards {Kleene} {Algebra} with Recursion").as_deref(),
            Some("towards kleene algebra with recursion")
        );
        assert_eq!(title_words("Leiß: Über Kleene-Algebren").as_deref(), Some("leiss uber kleene algebren"));
        assert_eq!(title_words(r"The \emph{Lambek} Calculus"), Some("the lambek calculus".into()));
        assert_eq!(title_words("Introduction"), None);
        assert_eq!(title_words("Gradual typing"), None);
    }

    #[test]
    fn items_match_works() {
        let work = work_keys(
            Some("10.1145/3729281"),
            Some("2504.03995"),
            Some("Intrinsic Verification of Parsers"),
            Some(2025),
        );
        let by_doi = item_keys(Some("https://doi.org/10.1145/3729281"), None, None, None, None);
        let by_arxiv = item_keys(Some("10.48550/arXiv.2504.03995"), None, None, None, None);
        let by_title = item_keys(None, None, None, Some("intrinsic verification of parsers"), Some(2025));
        let wrong_year = item_keys(None, None, None, Some("Intrinsic Verification of Parsers"), Some(2019));
        let no_year = item_keys(None, None, None, Some("Intrinsic Verification of Parsers."), None);
        for (item, hit) in [(by_doi, true), (by_arxiv, true), (by_title, true), (wrong_year, false), (no_year, true)] {
            assert_eq!(item.iter().any(|k| work.contains(k)), hit, "{item:?}");
        }
    }
}
