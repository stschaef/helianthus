//! Query parsing, ranking and snippets (README "Queries" and "Ranking";
//! `base/theme/search.js` implements the same rules).

use std::collections::HashMap;

use serde::Serialize;

use crate::index::{Index, W_BODY, W_HEADING, W_META, W_TITLE, shard_key};
use crate::text::{fold, stem, tokens, words};
use crate::{Doc, date_key};

/// A parsed query.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Query {
    /// Folded, unstemmed words (stop words and one-letter words removed).
    pub words: Vec<String>,
    /// Whether the last word is matched as a prefix too (the query does
    /// not end in whitespace and ends with a word).
    pub prefix: bool,
    /// `(field, folded value)`: `tag`, `kind`, `author`.
    pub filters: Vec<(String, String)>,
}

/// Parse a query: whitespace-separated chunks; `tag:V`, `kind:V`,
/// `author:V`, `source:V` (= `tag:V`) (field name case-insensitive) are filters, everything else is
/// tokenized into words.
pub fn parse_query(q: &str) -> Query {
    let mut out = Query::default();
    let mut last_is_word = false;
    for chunk in q.split_whitespace() {
        let lower = chunk.to_ascii_lowercase();
        let filter = ["tag:", "kind:", "author:", "source:"].iter().find(|p| lower.starts_with(**p));
        if let Some(p) = filter {
            // `source:NAME` is `tag:NAME` (wrapped external pages are tagged
            // with their source).
            let field = if *p == "source:" { "tag" } else { &p[..p.len() - 1] };
            let value = &chunk[p.len()..];
            if field == "author" {
                for w in words(value) {
                    out.filters.push((field.to_string(), w));
                }
            } else {
                let v = fold(value);
                let v = v.trim();
                if !v.is_empty() {
                    out.filters.push((field.to_string(), v.to_string()));
                }
            }
            last_is_word = false;
        } else {
            let ws = words(chunk);
            // A chunk ending in a non-word character ("foo." or "a-") ends the prefix.
            let ends_in_word = chunk.chars().last().is_some_and(|c| {
                let mut s = String::new();
                crate::text::fold_char(c, &mut s);
                s.chars().last().is_some_and(crate::text::is_word_char)
            });
            last_is_word = !ws.is_empty() && ends_in_word;
            out.words.extend(ws);
        }
    }
    out.prefix = last_is_word && !q.ends_with(char::is_whitespace);
    out
}

/// Score of one posting weight: title 100, heading 30, tags/authors/ID 20,
/// body `5 + min(count, 4)`; summed over the fields present.
pub fn field_score(w: u8) -> u32 {
    let mut s = 0;
    if w & W_TITLE != 0 {
        s += 100;
    }
    if w & W_HEADING != 0 {
        s += 30;
    }
    if w & W_META != 0 {
        s += 20;
    }
    let tf = u32::from(w & W_BODY);
    if tf > 0 {
        s += 5 + tf.min(4);
    }
    s
}

/// The heading of a hit (the first heading matching a query word).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HitHeading {
    pub text: String,
    pub anchor: Option<String>,
}

/// One search result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hit {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub tags: Vec<String>,
    pub date: Option<String>,
    pub url: String,
    /// `url` plus the fragment of the matching heading (its anchor, else a
    /// `#:~:text=` text fragment).
    pub href: String,
    pub score: u32,
    pub heading: Option<HitHeading>,
    pub snippet: String,
    /// Highlighted ranges of `snippet`, in characters.
    pub highlights: Vec<[usize; 2]>,
}

/// How many edits a query word tolerates (README "Ranking", fuzzy): none under
/// four characters, one from four, two from eight.
pub fn fuzz(w: &str) -> usize {
    match w.chars().count() {
        0..=3 => 0,
        4..=7 => 1,
        _ => 2,
    }
}

/// Optimal string alignment distance between `a` and `b` (insertions,
/// deletions, substitutions and swaps of adjacent characters), in
/// characters, or `None` when it exceeds `k`.
pub fn within(a: &str, b: &str, k: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > k {
        return None;
    }
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        let mut best = usize::MAX;
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[i - 1][j] + 1).min(d[i][j - 1] + 1).min(d[i - 1][j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[i - 2][j - 2] + 1);
            }
            d[i][j] = v;
            best = best.min(v);
        }
        if best > k {
            return None;
        }
    }
    (d[n][m] <= k).then_some(d[n][m])
}

/// Whether a folded token matches a query word (exactly, as the typed
/// prefix, or within the word's fuzz).
fn token_matches(tok: &str, q: &Query) -> bool {
    let st = stem(tok);
    let last = q.words.len().saturating_sub(1);
    q.words.iter().enumerate().any(|(i, w)| {
        let ex = stem(w);
        st == ex
            || (q.prefix && i == last && tok.starts_with(w.as_str()))
            || (fuzz(&ex) > 0 && within(&st, &ex, fuzz(&ex)).is_some())
    })
}

/// `encodeURIComponent`-like escaping for text fragments: ASCII
/// alphanumerics kept, everything else percent-encoded.
fn fragment_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A snippet of `body` around the first match, at most `max` characters
/// (plus ellipses), with highlighted ranges (character offsets).
pub fn snippet(body: &str, q: &Query, max: usize) -> (String, Vec<[usize; 2]>) {
    let (s, hl, _) = snippet_at(body, q, max);
    (s, hl)
}

/// [`snippet`], also giving the character offset in `body` where it starts.
pub fn snippet_at(body: &str, q: &Query, max: usize) -> (String, Vec<[usize; 2]>, usize) {
    let chars: Vec<(usize, char)> = body.char_indices().collect();
    let n = chars.len();
    let char_at = |byte: usize| chars.partition_point(|(b, _)| *b < byte);
    let toks: Vec<(usize, usize)> = tokens(body)
        .into_iter()
        .filter(|t| token_matches(&t.word, q))
        .map(|t| (char_at(t.start), char_at(t.end)))
        .collect();
    let mut start = 0usize;
    if let Some(&(first, _)) = toks.first() {
        start = first.saturating_sub(max / 3);
        if start > 0 {
            // Snap forward to a word start.
            if let Some(sp) = (start..first).find(|&i| chars[i].1 == ' ') {
                start = sp + 1;
            }
        }
    }
    let mut end = (start + max).min(n);
    if end < n
        && let Some(sp) = (start + 1..=end).rev().find(|&i| chars[i].1 == ' ')
        && toks.first().is_none_or(|&(_, e)| sp >= e)
    {
        end = sp;
    }
    let lead = if start > 0 { "…" } else { "" };
    let mut s = String::from(lead);
    s.extend(chars[start..end].iter().map(|(_, c)| c));
    if end < n {
        s.push('…');
    }
    let off = if start > 0 { 1 } else { 0 };
    let hl = toks
        .iter()
        .filter(|(a, b)| *a >= start && *b <= end)
        .map(|(a, b)| [a - start + off, b - start + off])
        .collect();
    (s, hl, start)
}

/// A snippet for text output: each [`crate::MATH_PLACEHOLDER`] becomes
/// `$source$` (from `srcs`, in order; a missing one stays the placeholder),
/// with the highlights moved along (README "Snippets").
pub fn expand_math(text: &str, hl: &[[usize; 2]], srcs: &[&str]) -> (String, Vec<[usize; 2]>) {
    let mut out = String::with_capacity(text.len());
    // new offset of each old character position (one past the end included)
    let mut at = Vec::with_capacity(text.chars().count() + 1);
    let mut n = 0usize;
    let mut k = 0usize;
    for c in text.chars() {
        at.push(n);
        match (c == crate::MATH_PLACEHOLDER).then(|| srcs.get(k)).flatten() {
            Some(src) => {
                k += 1;
                let e = format!("${src}$");
                n += e.chars().count();
                out.push_str(&e);
            }
            None => {
                k += usize::from(c == crate::MATH_PLACEHOLDER);
                n += 1;
                out.push(c);
            }
        }
    }
    at.push(n);
    let hl = hl.iter().map(|[a, b]| [at[*a], at[*b]]).collect();
    (out, hl)
}

impl Index {
    /// Search: documents matching every word (the last one also as a
    /// prefix) and every filter, best first. See README "Ranking".
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let q = parse_query(query);
        self.run(&q, limit).into_iter().map(|(n, score)| self.hit(n, score, &q)).collect()
    }

    /// Ranked `(doc number, score)` pairs.
    pub fn run(&self, q: &Query, limit: usize) -> Vec<(u32, u32)> {
        if q.words.is_empty() && q.filters.is_empty() {
            return vec![];
        }
        let mut acc: Option<HashMap<u32, u32>> = None;
        let last = q.words.len().saturating_sub(1);
        for (i, w) in q.words.iter().enumerate() {
            let exact = stem(w);
            let mut per: HashMap<u32, u32> = HashMap::new();
            let mut consider = |t: &str, list: &Vec<(u32, u8)>| {
                let bonus = if t == exact { 2 } else { 0 };
                for (d, wt) in list {
                    let s = field_score(*wt);
                    if s == 0 {
                        continue;
                    }
                    let e = per.entry(*d).or_default();
                    *e = (*e).max(s + bonus);
                }
            };
            if let Some(list) = self.postings.get(&exact) {
                consider(&exact, list);
            }
            if q.prefix && i == last {
                for (t, list) in self.postings.range(w.clone()..) {
                    if !t.starts_with(w.as_str()) {
                        break;
                    }
                    if t.contains(':') || *t == exact {
                        continue;
                    }
                    consider(t, list);
                }
            }
            // Fuzzy: word terms of the same shard within the word's fuzz, at
            // half their field score (so exact and prefix matches rank first).
            let k = fuzz(&exact);
            if k > 0 {
                let key = shard_key(&exact, self.prefix);
                let start: String = if self.prefix == 0 { String::new() } else { key.clone() };
                for (t, list) in self.postings.range(start.clone()..) {
                    if !t.starts_with(start.as_str()) {
                        break;
                    }
                    if t.contains(':')
                        || *t == exact
                        || shard_key(t, self.prefix) != key
                        || within(t, &exact, k).is_none()
                    {
                        continue;
                    }
                    for (d, wt) in list {
                        let s = field_score(*wt) / 2;
                        if s == 0 {
                            continue;
                        }
                        let e = per.entry(*d).or_default();
                        *e = (*e).max(s);
                    }
                }
            }
            acc = Some(match acc {
                None => per,
                Some(mut a) => {
                    a.retain(|d, s| match per.get(d) {
                        Some(x) => {
                            *s += x;
                            true
                        }
                        None => false,
                    });
                    a
                }
            });
        }
        for (field, v) in &q.filters {
            let pre = format!("{field}:{v}");
            let mut set: std::collections::HashSet<u32> = Default::default();
            for (t, list) in self.postings.range(pre.clone()..) {
                if !t.starts_with(pre.as_str()) {
                    break;
                }
                set.extend(list.iter().map(|(d, _)| *d));
            }
            acc = Some(match acc {
                None => set.into_iter().map(|d| (d, 0)).collect(),
                Some(mut a) => {
                    a.retain(|d, _| set.contains(d));
                    a
                }
            });
        }
        // Kind weights (`[search] kind-weights`), in percent.
        let mut v: Vec<(u32, u32)> = acc
            .unwrap_or_default()
            .into_iter()
            .map(|(d, s)| (d, s * self.options().weight(&self.docs[d as usize].kind) / 100))
            .collect();
        let date = |d: u32| date_key(self.docs[d as usize].date.as_deref());
        v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| date(b.0).cmp(&date(a.0))).then_with(|| a.0.cmp(&b.0)));
        v.truncate(limit);
        v
    }

    fn hit(&self, n: u32, score: u32, q: &Query) -> Hit {
        let d: &Doc = &self.docs[n as usize];
        let heading = d
            .headings
            .iter()
            .find(|h| !q.words.is_empty() && tokens(&h.text).iter().any(|t| token_matches(&t.word, q)))
            .map(|h| HitHeading { text: h.text.clone(), anchor: h.anchor.clone() });
        let href = match &heading {
            Some(HitHeading { anchor: Some(a), .. }) => format!("{}#{}", d.url, a),
            Some(HitHeading { text, anchor: None }) => format!("{}#:~:text={}", d.url, fragment_escape(text)),
            None => d.url.clone(),
        };
        let empty = Query::default();
        let (snippet, highlights, start) =
            snippet_at(&d.body, if q.words.is_empty() { &empty } else { q }, self.options().snippet);
        // Formulas print as `$source$`.
        let before = d.body.chars().take(start).filter(|&c| c == crate::MATH_PLACEHOLDER).count();
        let srcs: Vec<&str> = d.math.iter().skip(before).map(|f| f.src.as_str()).collect();
        let (snippet, highlights) = expand_math(&snippet, &highlights, &srcs);
        Hit {
            id: d.id.clone(),
            title: d.title.clone(),
            kind: d.kind.clone(),
            tags: d.tags.clone(),
            date: d.date.clone(),
            url: d.url.clone(),
            href,
            score,
            heading,
            snippet,
            highlights,
        }
    }
}
