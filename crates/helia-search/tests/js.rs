//! `base/theme/search.js` against the Rust implementation (via node):
//! text functions on the same inputs, the engine's ranked results on the
//! same index files, and the palette under the helia-widgets DOM shim.

use crate::common;

use std::process::Command;
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use common::*;
use helia_search::text::{fold, safe_name, stem, tokens, words};
use helia_search::{Index, IndexOptions, parse_query, query::field_score, query::snippet, shard_key};
use serde_json::{Value, json};

fn node_available() -> bool {
    Command::new("node").arg("--version").output().map(|o| o.status.success()).unwrap_or(false)
}

fn script() -> Utf8PathBuf {
    Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/search_test.mjs")
}

fn node(args: &[&str]) -> String {
    let out = Command::new("node").arg(script().as_str()).args(args).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "node failed\nstdout:\n{stdout}\nstderr:\n{stderr}");
    stdout
}

/// Write an index's files under `dir` (paths without the `search/` prefix).
pub fn write_index(i: &Index, dir: &Utf8Path) {
    for (rel, bytes, _) in i.files() {
        let p = dir.join(rel.strip_prefix("search/").unwrap());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, &bytes[..]).unwrap();
    }
}

const TEXTS: &[&str] = &[
    "Hello, wörld! x^2 + alpha",
    "Café Ünïcödé ﬁne ＡＢＣ ℌilbert",
    "The theory of categories, a b cc",
    "ΣΑΣ Straße İstanbul Ǆemal",
    "½ ¼ arrow.r.long $integral_0^1 f(x) dif x$",
    "東京 タワー 한국어 русский текст",
    "don't stop-words: the THIS with",
    "e\u{301}cole n\u{303}o",
    "x_1, x_2, …, x_n ∈ ℝ",
    "",
];

#[test]
fn text_functions_agree() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let st = |v: Vec<String>| json!(v);
    let queries = [
        "monad",
        "monad ",
        "Monad Laws",
        "tag:Category-Theory functor",
        "KIND:definition",
        "author:Jean-Yves Girard",
        "earl.",
        "foo tag:",
        "a b",
        "the",
        "  spaced   out  query",
        "Élan",
        "x^2",
    ];
    let snippet_cases: Vec<Value> = {
        let long = format!("{} needle in the haystack {}", "lorem ipsum ".repeat(40), "dolor sit amet ".repeat(40));
        let bodies = [
            ("Monads are monoids in the category of endofunctors. Monad laws.", "monad la", 40),
            (long.as_str(), "needle hay", 80),
            (long.as_str(), "absent", 50),
            ("Short café body", "cafe", 160),
            ("ab ab ab ab ab ab ab ab ab ab ab ab ab ab abc", "abc", 12),
        ];
        bodies
            .iter()
            .map(|(b, q, m)| {
                let (t, hl) = snippet(b, &parse_query(q), *m);
                json!([b, q, m, t, hl])
            })
            .collect()
    };
    let c_fold: Vec<Value> = TEXTS.iter().map(|t| json!([t, fold(t)])).collect::<Vec<_>>();
    let c_words: Vec<Value> = TEXTS.iter().map(|t| json!([t, st(words(t))])).collect::<Vec<_>>();
    let c_tokens: Vec<Value> =
        TEXTS.iter().map(|t| json!([t, st(tokens(t).into_iter().map(|t| t.word).collect())])).collect::<Vec<_>>();
    let c_stem: Vec<Value> =
        ["categories", "ties", "monads", "class", "corpus", "analysis", "gas", "series", "boxes", "ss", "1990s"]
            .iter()
            .map(|w| json!([w, stem(w)]))
            .collect::<Vec<_>>();
    let c_safe: Vec<Value> =
        ["syn-00A0", "a/b:c é", "@base/note", "東京"].iter().map(|w| json!([w, safe_name(w)])).collect::<Vec<_>>();
    let c_shard: Vec<Value> = [("monad", 2), ("tag:x", 2), ("éa", 2), ("monad", 0), ("東京タワー", 2)]
        .iter()
        .map(|(t, p)| json!([[t, p], shard_key(t, *p)]))
        .collect::<Vec<_>>();
    let c_score: Vec<Value> = (0..=255u32).map(|w| json!([w, field_score(w as u8)])).collect::<Vec<_>>();
    let c_parse: Vec<Value> = queries
        .iter()
        .map(|q| {
            let p = parse_query(q);
            json!([q, { "words": p.words, "prefix": p.prefix, "filters": p.filters }])
        })
        .collect::<Vec<_>>();
    let cases = json!({
        "fold": c_fold, "words": c_words, "tokens": c_tokens, "stem": c_stem, "safe": c_safe,
        "shard": c_shard, "score": c_score, "parse": c_parse, "snippet": snippet_cases,
    });
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("cases.json");
    std::fs::write(&f, serde_json::to_vec(&cases).unwrap()).unwrap();
    assert!(node(&["text", f.to_str().unwrap()]).contains("all ok"));
}

fn build(docs: Vec<helia_search::Doc>) -> Index {
    let mut i = Index::new(IndexOptions::default());
    i.update(IndexOptions::default(), docs.into_iter().map(Arc::new).collect());
    i
}

/// Run `queries` through both implementations and compare everything but
/// timing. Returns node's JSON.
pub fn compare(i: &Index, dir: &Utf8Path, queries: &[&str]) -> Vec<Value> {
    let qs: Vec<Value> = queries.iter().map(|q| json!({ "query": q, "limit": 20 })).collect();
    let qf = dir.join("../queries.json");
    std::fs::write(&qf, serde_json::to_vec(&qs).unwrap()).unwrap();
    let out: Vec<Value> = serde_json::from_str(&node(&["engine", dir.as_str(), qf.as_str()])).unwrap();
    for (q, js) in queries.iter().zip(&out) {
        let rust: Vec<Value> = i
            .search(q, 20)
            .into_iter()
            .map(|h| json!({ "id": h.id, "score": h.score, "href": h.href, "snippet": h.snippet, "highlights": h.highlights }))
            .collect();
        assert_eq!(&js["hits"], &json!(rust), "query {q:?}");
    }
    out
}

#[test]
fn engine_agrees_on_small_and_sharded_indexes() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(tmp.path()).unwrap();
    let queries = [
        "monad",
        "monad ",
        "monad la",
        "functors ",
        "tag:category-theory",
        "tag:cat monad",
        "kind:definition",
        "author:mac",
        "elan",
        "duree cafe",
        "alpha arrow",
        "mondas ",
        "functros",
        "endofuntcor ",
        "monda laws",
        "kleisli",
        "monadic",
        "nothing-here",
        "",
    ];
    let small = build(corpus());
    let d1 = root.join("small/search");
    write_index(&small, &d1);
    let out = compare(&small, &d1, &queries);
    let files = out[0]["files"].as_array().unwrap();
    assert_eq!(files[..2], [json!("index.js"), json!(format!("t/all.js?{}", shard_hash(&small, "all")))]);
    assert!(files[2..].iter().all(|f| f.as_str().unwrap().starts_with("d/")), "then only result documents");

    let big = build(big_corpus(700, "extra words"));
    assert_eq!(big.prefix(), 2);
    let d2 = root.join("big/search");
    write_index(&big, &d2);
    let big_queries = [
        "monad",
        "monad sheaf",
        "section topos",
        "cat",
        "ho",
        "w12",
        "tag:logic",
        "tag:lo proof",
        "extra words",
        "fibration adjoint limit ",
        "presheaves",
    ];
    let out = compare(&big, &d2, &big_queries);
    for r in &out {
        eprintln!(
            "{:>28}: {:>2} hits, {:>6} bytes in {} files, {:.1} ms",
            r["query"].as_str().unwrap(),
            r["hits"].as_array().unwrap().len(),
            r["bytes"],
            r["files"].as_array().unwrap().len(),
            r["ms"].as_f64().unwrap()
        );
        assert!(r["bytes"].as_u64().unwrap() < 200_000, "first search loads < 200 KB: {r}");
    }
}

fn shard_hash(i: &Index, key: &str) -> String {
    let m = i.files().into_iter().find(|(p, _, _)| p == "search/index.js").unwrap().1;
    let s = std::str::from_utf8(&m).unwrap();
    let v: Value = serde_json::from_str(&s[s.find(',').unwrap() + 1..s.len() - 3]).unwrap();
    v["shards"][key].as_str().unwrap().to_string()
}

#[test]
fn palette_under_the_dom_shim() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let dir = Utf8Path::from_path(tmp.path()).unwrap().join("search");
    write_index(&build(big_corpus(120, "")), &dir);
    assert!(node(&["ui", dir.as_str(), "monad", "logic"]).contains("all ok"));
}

/// Formulas: one placeholder each in the body, not indexed, their sources
/// (and MathML) in the doc file; both engines print a snippet's formulas as
/// `$source$` with the highlights moved along.
#[test]
fn engine_agrees_on_snippets_with_math() {
    if !node_available() {
        eprintln!("skipping: node not installed");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8Path::from_path(tmp.path()).unwrap();
    let mut docs = corpus();
    let ph = helia_search::MATH_PLACEHOLDER;
    let mut m = doc("m", "Yoneda", &[], None, &format!("The Yoneda lemma: {ph} for every functor {ph} and the end."));
    m.math = vec![
        helia_search::Formula {
            src: "integral_c F c".into(),
            block: true,
            html: Some("<math><mi>F</mi></math>".into()),
        },
        helia_search::Formula { src: "F : C -> Set".into(), block: false, html: None },
    ];
    docs.push(m);
    let i = build(docs);
    let dir = root.join("idx");
    write_index(&i, &dir);
    let out = compare(&i, &dir, &["yoneda", "functor", "integral", "end"]);
    let hit = &out[0]["hits"][0];
    assert_eq!(hit["snippet"], "The Yoneda lemma: $integral_c F c$ for every functor $F : C -> Set$ and the end.");
    // Formula sources are not words of the document.
    assert!(i.search("integral", 20).iter().all(|h| h.id != "m"));
    let docfile = std::fs::read_to_string(dir.join(format!("d/{}.js", helia_search::bucket("m")))).unwrap();
    assert!(
        docfile.contains(r#""math":[["<math><mi>F</mi></math>","integral_c F c"],[null,"F : C -> Set"]]"#),
        "{docfile}"
    );
}
