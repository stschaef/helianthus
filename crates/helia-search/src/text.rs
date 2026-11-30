//! Folding, tokenization and stemming. `base/theme/search.js` implements
//! the same functions (`fold`, `tokens`, `words`, `stem`); both follow the
//! spec in `README.md` ("Text") and are tested against each other.

use unicode_normalization::char::{decompose_compatible, is_combining_mark};

/// Shortest indexed word, in characters.
pub const MIN_WORD: usize = 2;
/// Longest indexed word, in characters (longer runs are not indexed).
pub const MAX_WORD: usize = 40;

/// Words neither indexed nor searched (already folded).
pub const STOP_WORDS: &[&str] = &[
    "an", "and", "are", "as", "at", "be", "but", "by", "for", "from", "has", "have", "in", "is", "it", "its", "of",
    "on", "or", "that", "the", "this", "to", "was", "were", "will", "with",
];

/// Whether a folded word is a stop word.
pub fn is_stop_word(w: &str) -> bool {
    STOP_WORDS.binary_search(&w).is_ok()
}

/// Fold one character: lowercase, compatibility decomposition (NFKD),
/// combining marks removed, lowercase again. Appends to `out`.
///
/// JS: `c.toLowerCase().normalize("NFKD").replace(/\p{M}/gu, "").toLowerCase()`.
pub fn fold_char(c: char, out: &mut String) {
    if c.is_ascii() {
        out.push(c.to_ascii_lowercase());
        return;
    }
    for l in c.to_lowercase() {
        decompose_compatible(l, |d| {
            if !is_combining_mark(d) {
                out.extend(d.to_lowercase());
            }
        });
    }
}

/// Fold a whole string (character by character).
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        fold_char(c, &mut out);
    }
    out
}

/// Whether a folded character belongs to a word (Unicode `Alphabetic` or
/// `Numeric`; JS `/[\p{Alphabetic}\p{N}]/u`).
#[inline]
pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// A token of the original text: its folded form and its byte range in the
/// original string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub word: String,
    pub start: usize,
    pub end: usize,
}

/// Every maximal run of word characters (after folding) with its byte range
/// in `text`, of any length, stop words included.
pub fn tokens(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut start = 0usize;
    let mut end = 0usize;
    let mut buf = String::new();
    for (i, c) in text.char_indices() {
        if c.is_ascii() {
            if c.is_ascii_alphanumeric() {
                if cur.is_empty() {
                    start = i;
                }
                cur.push(c.to_ascii_lowercase());
                end = i + 1;
            } else if !cur.is_empty() {
                out.push(Token { word: std::mem::take(&mut cur), start, end });
            }
            continue;
        }
        buf.clear();
        fold_char(c, &mut buf);
        for f in buf.chars() {
            if is_word_char(f) {
                if cur.is_empty() {
                    start = i;
                }
                cur.push(f);
                end = i + c.len_utf8();
            } else if !cur.is_empty() {
                out.push(Token { word: std::mem::take(&mut cur), start, end });
            }
        }
    }
    if !cur.is_empty() {
        out.push(Token { word: cur, start, end });
    }
    out
}

/// Whether a folded token is indexed: `MIN_WORD..=MAX_WORD` characters and
/// not a stop word.
pub fn is_indexed(word: &str) -> bool {
    let n = word.chars().count();
    (MIN_WORD..=MAX_WORD).contains(&n) && !is_stop_word(word)
}

/// The indexed words of a text (folded, unstemmed), in order.
pub fn words(text: &str) -> Vec<String> {
    tokens(text).into_iter().map(|t| t.word).filter(|w| is_indexed(w)).collect()
}

/// Light plural stemming of a folded word: `-ies` → `-y` (more than four
/// characters), `-s` dropped (more than three characters, not after `s`,
/// `u` or `i`).
pub fn stem(w: &str) -> String {
    let n = w.chars().count();
    if n > 4 && w.ends_with("ies") {
        return format!("{}y", &w[..w.len() - 3]);
    }
    if n > 3 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        return w[..w.len() - 1].to_string();
    }
    w.to_string()
}

/// Stable file-name form of an ID or shard key: `[A-Za-z0-9_.-]` kept,
/// every other byte of the UTF-8 encoding as `~XX` (uppercase hex).
pub fn safe_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-' {
            out.push(b as char);
        } else {
            out.push_str(&format!("~{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_words_sorted() {
        let mut v = STOP_WORDS.to_vec();
        v.sort();
        assert_eq!(v, STOP_WORDS);
    }

    #[test]
    fn folding() {
        assert_eq!(fold("Café Ünïcödé"), "cafe unicode");
        assert_eq!(fold("ＡＢＣ"), "abc");
        assert_eq!(fold("ﬁne"), "fine");
        assert_eq!(fold("ℌilbert"), "hilbert");
        assert_eq!(fold("ΣΑΣ"), "σασ");
        assert_eq!(fold("Straße"), "straße");
        assert_eq!(fold("İstanbul"), "istanbul");
    }

    #[test]
    fn tokenizing() {
        let t = tokens("Hello, wörld! x^2 + alpha");
        let w: Vec<_> = t.iter().map(|t| t.word.as_str()).collect();
        assert_eq!(w, ["hello", "world", "x", "2", "alpha"]);
        assert_eq!(&"Hello, wörld! x^2 + alpha"[t[1].start..t[1].end], "wörld");
        assert_eq!(words("The theory of categories, a b cc"), ["theory", "categories", "cc"]);
        assert_eq!(words("½"), Vec::<String>::new());
        assert_eq!(words("arrow.r.long"), ["arrow", "long"]);
    }

    #[test]
    fn stemming() {
        assert_eq!(stem("categories"), "category");
        assert_eq!(stem("ties"), "tie");
        assert_eq!(stem("monads"), "monad");
        assert_eq!(stem("class"), "class");
        assert_eq!(stem("corpus"), "corpus");
        assert_eq!(stem("analysis"), "analysis");
        assert_eq!(stem("gas"), "gas");
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("syn-00A0"), "syn-00A0");
        assert_eq!(safe_name("a/b:c é"), "a~2Fb~3Ac~20~C3~A9");
    }
}
