//! Citation keys: `{author}{year}{firstword}` by default, collision-safe.

use std::collections::BTreeSet;

use super::RefRecord;

const STOP: &[&str] = &[
    "a", "an", "the", "on", "of", "in", "for", "and", "to", "with", "toward", "towards", "via", "from", "at", "by",
    "is", "are", "as", "into", "about", "some", "its", "their", "how", "what", "why", "when", "do", "does", "we",
    "our", "this", "that", "be", "or", "not", "using", "new",
];

/// Fold common Latin letters with diacritics to ASCII; drop other
/// non-alphanumerics; lowercase.
pub fn ascii_fold(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let f: &str = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' => {
                "a"
            }
            'æ' | 'Æ' => "ae",
            'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => "c",
            'ď' | 'đ' | 'Ď' | 'Đ' | 'ð' => "d",
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' | 'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ě' => "e",
            'ğ' | 'Ğ' => "g",
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'Ī' | 'İ' => "i",
            'ł' | 'ľ' | 'Ł' | 'Ľ' => "l",
            'ñ' | 'ń' | 'ň' | 'Ñ' | 'Ń' | 'Ň' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ő' => {
                "o"
            }
            'œ' | 'Œ' => "oe",
            'ř' | 'Ř' => "r",
            'ś' | 'š' | 'ş' | 'Ś' | 'Š' | 'Ş' => "s",
            'ß' => "ss",
            'ť' | 'ţ' | 'Ť' | 'Ţ' => "t",
            'þ' | 'Þ' => "th",
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ū' | 'Ů' | 'Ű' => "u",
            'ý' | 'ÿ' | 'Ý' | 'Ÿ' => "y",
            'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => "z",
            c if c.is_ascii_alphanumeric() => {
                out.push(c.to_ascii_lowercase());
                continue;
            }
            _ => continue,
        };
        out.push_str(f);
    }
    out
}

/// Family name of an author written "Given Family" or "Family, Given".
pub fn family(name: &str) -> String {
    let n = name.trim();
    if let Some((fam, _)) = n.split_once(',') {
        return fam.trim().to_string();
    }
    // Keep particles with the family name ("van der Berg" -> "Berg"; keys
    // conventionally use the last word).
    n.split_whitespace().last().unwrap_or("").to_string()
}

fn title_words(title: &str) -> Vec<String> {
    title
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
        .map(ascii_fold)
        .filter(|w| !w.is_empty() && !STOP.contains(&w.as_str()))
        .collect()
}

/// Expand a key scheme for a record.
pub fn expand(scheme: &str, r: &RefRecord) -> String {
    let author =
        r.authors.first().map(|a| ascii_fold(&family(a))).filter(|a| !a.is_empty()).unwrap_or_else(|| "anon".into());
    let year = r.year.map(|y| y.to_string()).unwrap_or_default();
    let words = title_words(&r.title);
    let first = words.first().cloned().unwrap_or_default();
    let title3: String = words.iter().take(3).cloned().collect();
    let k = scheme
        .replace("{author}", &author)
        .replace("{year}", &year)
        .replace("{firstword}", &first)
        .replace("{title}", &title3);
    let k: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    if k.is_empty() { "ref".into() } else { k }
}

/// A key not in `taken`: the scheme's key, else with `a`, `b`, ... `z`,
/// then `-2`, `-3`, ... appended.
pub fn unique(base: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(base) {
        return base.to_string();
    }
    for c in 'a'..='z' {
        let k = format!("{base}{c}");
        if !taken.contains(&k) {
            return k;
        }
    }
    let mut n = 2;
    loop {
        let k = format!("{base}-{n}");
        if !taken.contains(&k) {
            return k;
        }
        n += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let r = RefRecord {
            title: "The Art of Computer Programming".into(),
            authors: vec!["Donald E. Knuth".into()],
            year: Some(1968),
            ..Default::default()
        };
        assert_eq!(expand("{author}{year}{firstword}", &r), "knuth1968art");
        assert_eq!(expand("{author}-{title}", &r), "knuth-artcomputerprogramming");
        let r2 = RefRecord {
            authors: vec!["Gödel, Kurt".into()],
            year: Some(1931),
            title: "Über formal unentscheidbare Sätze".into(),
            ..Default::default()
        };
        assert_eq!(expand("{author}{year}{firstword}", &r2), "godel1931uber");
        let taken: BTreeSet<String> = ["knuth1968art".to_string(), "knuth1968arta".to_string()].into();
        assert_eq!(unique("knuth1968art", &taken), "knuth1968artb");
    }
}
