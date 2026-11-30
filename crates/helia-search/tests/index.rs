//! Index contents, ranking cases, incremental updates, determinism and
//! shard layout of `helia-search` (no build needed).

use std::sync::Arc;

use crate::common;

use common::*;
use helia_search::{BUCKETS, Doc, Index, IndexOptions, bucket, parse_query, shard_key};

fn index(docs: Vec<Doc>) -> Index {
    let mut i = Index::new(IndexOptions::default());
    i.update(IndexOptions::default(), docs.into_iter().map(Arc::new).collect());
    i
}

fn ids(i: &Index, q: &str) -> Vec<String> {
    i.search(q, 50).into_iter().map(|h| h.id).collect()
}

#[test]
fn title_beats_heading_beats_tag_beats_body() {
    let i = index(corpus());
    // "monad": title in a and e (e newer), heading "Monadic" in c (prefix match), body in b.
    assert_eq!(ids(&i, "monad"), ["e", "a", "c", "b"]);
    // Exact word only (trailing space ends the prefix): c's "monadic" heading no longer matches,
    // but c's body has "monad".
    assert_eq!(ids(&i, "monad "), ["e", "a", "b", "c"]);
    let hits = i.search("monad", 10);
    assert!(hits[0].score > hits[2].score);
    // Tags rank above body mentions.
    let mut x = corpus();
    x.push(doc("f", "Other", &["functors"], None, ""));
    let i = index(x);
    assert_eq!(ids(&i, "functors "), ["b", "f", "a"]);
}

#[test]
fn typos_match_fuzzily_below_exact_matches() {
    let i = index(vec![
        doc("sheaf", "Sheaves on a site", &[], None, ""),
        doc("cohom", "Cohomology", &[], None, ""),
        doc("both", "Sheavse", &[], None, "sheaves in the body"),
    ]);
    // One edit (a swap) finds the title; the exact title outranks the misspelt one.
    assert_eq!(ids(&i, "shaeves "), ["sheaf", "both"]);
    assert_eq!(ids(&i, "sheaves "), ["sheaf", "both"]);
    let hits = i.search("sheaves ", 10);
    assert!(hits[0].score > hits[1].score, "exact title first");
    // Eight or more characters tolerate two edits; short words none.
    assert_eq!(ids(&i, "cohomolgy "), ["cohom"]);
    assert_eq!(ids(&i, "chmology "), ["cohom"]);
    assert!(ids(&i, "coh ").is_empty());
    // Not across shards' first letters (a typo in the first two characters is not found in a sharded index;
    // in this one-shard index it is).
    assert_eq!(ids(&i, "ocohomology "), ["cohom"]);
}

#[test]
fn recency_breaks_ties() {
    let i = index(vec![
        doc("old", "Sheaves", &[], Some("2020-01-01"), ""),
        doc("new", "Sheaves", &[], Some("2024-01-01"), ""),
        doc("undated", "Sheaves", &[], None, ""),
        doc("aaa", "Sheaves", &[], Some("2024-01-01"), ""),
    ]);
    assert_eq!(ids(&i, "sheaves"), ["aaa", "new", "old", "undated"]);
}

#[test]
fn all_words_must_match_and_prefix_applies_to_the_last() {
    let i = index(corpus());
    assert_eq!(ids(&i, "monad laws"), ["b"]);
    assert_eq!(ids(&i, "monad la"), ["b"]);
    assert!(ids(&i, "la monad").is_empty(), "only the last word is a prefix");
    assert_eq!(ids(&i, "earl"), ["c"]);
    assert!(ids(&i, "earl.").is_empty());
}

#[test]
fn folding_stemming_and_math_tokens() {
    let i = index(corpus());
    assert_eq!(ids(&i, "elan"), ["d"]);
    assert_eq!(ids(&i, "ÉLAN"), ["d"]);
    assert_eq!(ids(&i, "duree cafe"), ["d"]);
    assert_eq!(ids(&i, "monoid"), ["b"]);
    assert_eq!(ids(&i, "endofunctor "), ["b"]);
    assert_eq!(ids(&i, "alpha arrow"), ["c"]);
}

#[test]
fn filters() {
    let i = index(corpus());
    assert_eq!(ids(&i, "tag:category-theory"), ["b", "a"]);
    assert_eq!(ids(&i, "tag:category"), ["b", "a"]);
    assert_eq!(ids(&i, "monad tag:category-theory"), ["a", "b"]);
    assert_eq!(ids(&i, "kind:definition"), ["b"]);
    assert_eq!(ids(&i, "KIND:Definition monad"), ["b"]);
    assert_eq!(ids(&i, "author:mac"), ["b"]);
    assert_eq!(ids(&i, "author:lane monads"), ["b"]);
    assert!(ids(&i, "author:nobody").is_empty());
    assert!(ids(&i, "tag:").is_empty());
    let q = parse_query("tag:A kind:b author:Jean-Yves xy");
    assert_eq!(q.filters.len(), 4);
    assert_eq!(q.words, ["xy"]);
    assert!(q.prefix);
}

#[test]
fn headings_deep_link_and_snippets_highlight() {
    let i = index(corpus());
    let h = &i.search("kleisli", 5)[0];
    assert_eq!(h.id, "a");
    assert_eq!(h.href, "a.html#kleisli");
    let h = &i.search("monadic", 5)[0];
    assert_eq!(h.href, "c.html#:~:text=Monadic%20parsers");
    let h = i.search("endofunctors", 5).remove(0);
    let hl: Vec<String> = h.highlights.iter().map(|[a, b]| h.snippet.chars().skip(*a).take(b - a).collect()).collect();
    assert_eq!(hl, ["endofunctors"]);
    // Long bodies are cut around the match.
    let long = format!("{} needle {}", "lorem ipsum ".repeat(100), "dolor sit ".repeat(100));
    let i = index(vec![doc("x", "X", &[], None, &long)]);
    let h = i.search("needle", 1).remove(0);
    assert!(h.snippet.starts_with('…') && h.snippet.ends_with('…'), "{}", h.snippet);
    assert!(h.snippet.chars().count() <= 162);
    let [a, b] = h.highlights[0];
    assert_eq!(h.snippet.chars().skip(a).take(b - a).collect::<String>(), "needle");
}

#[test]
fn incremental_update_equals_rebuild_and_touches_few_shards() {
    let docs = big_corpus(700, "");
    let mut inc = index(docs.clone());
    assert_eq!(inc.prefix(), 2);
    let before: std::collections::BTreeMap<String, helia_core::Hash> =
        inc.files().into_iter().map(|(p, _, h)| (p, h)).collect();
    let mut docs2: Vec<Arc<Doc>> = inc.docs().to_vec();
    let mut edited = (*docs2[160]).clone();
    edited.body.push_str(" zebra quagga");
    docs2[160] = Arc::new(edited.clone());
    let log = inc.update(IndexOptions::default(), docs2.clone());
    assert!(!log.full);
    assert_eq!(log.docs, [edited.id.clone()]);
    assert_eq!(log.bundles, [bucket(&edited.id)]);
    assert_eq!(log.shards, ["qu", "ze"], "{log:?}");
    let after: std::collections::BTreeMap<String, helia_core::Hash> =
        inc.files().into_iter().map(|(p, _, h)| (p, h)).collect();
    let changed: Vec<&String> = after.iter().filter(|(p, h)| before.get(*p) != Some(h)).map(|(p, _)| p).collect();
    let bundle = format!("search/d/{}.js", bucket(&edited.id));
    assert_eq!(changed, [&bundle, "search/index.js", "search/t/qu.js", "search/t/ze.js"]);
    // Same bytes as a clean index of the same documents.
    let clean = index(docs2.iter().map(|d| (**d).clone()).collect());
    let a: Vec<_> = inc.files().into_iter().map(|(p, b, _)| (p, b)).collect();
    let b: Vec<_> = clean.files().into_iter().map(|(p, b, _)| (p, b)).collect();
    assert_eq!(a, b);
    // Removing a word from a document drops it from its shard.
    let log = inc.update(IndexOptions::default(), docs.iter().cloned().map(Arc::new).collect());
    assert_eq!(log.shards, ["qu", "ze"]);
    assert!(!inc.files().iter().any(|(p, _, _)| p == "search/t/ze.js"));
    // Nothing changed: nothing to do.
    let log = inc.update(IndexOptions::default(), inc.docs().to_vec());
    assert!(log.is_empty());
}

#[test]
fn deterministic_bytes_regardless_of_input_order() {
    let docs = big_corpus(300, "x");
    let a = index(docs.clone());
    let mut rev = docs;
    rev.reverse();
    let b = index(rev);
    let fa: Vec<_> = a.files().into_iter().map(|(p, b, _)| (p, b)).collect();
    let fb: Vec<_> = b.files().into_iter().map(|(p, b, _)| (p, b)).collect();
    assert_eq!(fa, fb);
}

#[test]
fn shard_layout_and_first_query_size() {
    let small = index(corpus());
    assert_eq!(small.prefix(), 0);
    let names: Vec<String> =
        small.files().into_iter().map(|(p, _, _)| p).filter(|p| p.starts_with("search/t/")).collect();
    assert_eq!(names, ["search/t/all.js"]);
    assert_eq!(shard_key("monad", 2), "mo");
    assert_eq!(shard_key("tag:x", 2), "tag");
    assert_eq!(shard_key("éa", 2), "éa");
    let big = index(big_corpus(700, ""));
    let files = big.files();
    let size = |p: &str| files.iter().find(|(q, _, _)| q == p).map(|(_, b, _)| b.len()).unwrap_or(0);
    // A two-word query loads the manifest and two word shards.
    let first = size("search/index.js") + size("search/t/mo.js") + size("search/t/fu.js");
    let total: usize = files.iter().filter(|(p, _, _)| p.starts_with("search/t/")).map(|(_, b, _)| b.len()).sum();
    eprintln!("manifest+2 shards: {first} bytes; all shards: {total} bytes");
    assert!(first < 100_000, "{first}");
    // Every file is a heliaSearchData call with JSON.
    for (p, b, _) in &files {
        let s = std::str::from_utf8(b).unwrap();
        assert!(s.starts_with("heliaSearchData(\"") && s.ends_with(");\n"), "{p}");
        let json = &s[s.find(',').unwrap() + 1..s.len() - 3];
        serde_json::from_str::<serde_json::Value>(json).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
}

#[test]
fn kind_weights_list_notes_before_references() {
    let mut r = doc("r", "Day convolution", &[], Some("2026-01-01"), "");
    r.kind = "reference".into();
    let docs = vec![r, doc("n", "Convolution of presheaves", &[], Some("2020-01-01"), "day")];
    // Unweighted: the reference matches "day" in its title, the note only in its body.
    assert_eq!(ids(&index(docs.clone()), "day convolution"), ["r", "n"]);
    let opts = IndexOptions { kind_weights: [("reference".to_string(), 10)].into(), ..IndexOptions::default() };
    let mut i = Index::new(opts.clone());
    i.update(opts, docs.into_iter().map(Arc::new).collect());
    assert_eq!(ids(&i, "day convolution"), ["n", "r"]);
}

#[test]
fn document_bundles_bounded_and_stable() {
    let docs = big_corpus(3000, "");
    let i = index(docs.clone());
    let bundles = |i: &Index| -> std::collections::BTreeMap<String, helia_core::Hash> {
        i.files().into_iter().filter(|(p, _, _)| p.starts_with("search/d/")).map(|(p, _, h)| (p, h)).collect()
    };
    let before = bundles(&i);
    assert!(before.len() <= BUCKETS as usize && before.len() > BUCKETS as usize / 2, "{}", before.len());
    // A bundle holds exactly the documents of its bucket, by ID.
    let b = bucket("e0042");
    let f = i.files().into_iter().find(|(p, _, _)| *p == format!("search/d/{b}.js")).unwrap().1;
    let s = std::str::from_utf8(&f).unwrap();
    assert!(s.starts_with(&format!("heliaSearchData(\"d/{b}\",")));
    let v: serde_json::Value = serde_json::from_str(&s[s.find(',').unwrap() + 1..s.len() - 3]).unwrap();
    let want: Vec<&str> = docs.iter().map(|d| d.id.as_str()).filter(|id| bucket(id) == b).collect();
    assert_eq!(v.as_object().unwrap().keys().map(|k| k.as_str()).collect::<Vec<_>>(), want);
    assert_eq!(v["e0042"]["title"], docs[42].title.as_str());
    // Adding a document changes only its own bundle.
    let mut more = docs.clone();
    more.push(doc("new-entry", "New", &[], None, "fresh text"));
    let after = bundles(&index(more));
    let changed: Vec<&String> = after.iter().filter(|(p, h)| before.get(*p) != Some(h)).map(|(p, _)| p).collect();
    assert_eq!(changed, [&format!("search/d/{}.js", bucket("new-entry"))]);
    assert!(before.keys().all(|p| after.contains_key(p)));
}
