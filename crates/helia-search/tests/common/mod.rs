//! Test corpora shared by the helia-search tests.

use helia_search::{Doc, Heading};

pub fn doc(id: &str, title: &str, tags: &[&str], date: Option<&str>, body: &str) -> Doc {
    Doc {
        id: id.into(),
        title: title.into(),
        kind: "note".into(),
        tags: tags.iter().map(|s| s.to_string()).collect(),
        authors: vec![],
        venue: vec![],
        date: date.map(str::to_string),
        url: format!("{id}.html"),
        headings: vec![],
        body: body.into(),
        math: vec![],
    }
}

pub fn corpus() -> Vec<Doc> {
    let mut a = doc("a", "Monads in practice", &["category-theory"], Some("2026-01-01"), "A body about functors.");
    a.headings = vec![Heading { text: "Kleisli triples".into(), anchor: Some("kleisli".into()), level: 1 }];
    let mut b = doc(
        "b",
        "Functors",
        &["category-theory"],
        Some("2026-03-01"),
        "Monads are monoids in the category of endofunctors. Monad laws.",
    );
    b.kind = "definition".into();
    b.authors = vec!["Saunders Mac Lane".into()];
    let mut c = doc(
        "c",
        "Parsing",
        &["grammars"],
        Some("2025-05-05"),
        "Earley parsing with $alpha arrow.r beta$ items; monad transformers.",
    );
    c.headings = vec![Heading { text: "Monadic parsers".into(), anchor: None, level: 1 }];
    let d = doc("d", "Élan vital", &["philosophy"], None, "Bergson on durée and the café.");
    let e = doc("e", "Monad tutorial", &["tutorial"], Some("2026-06-01"), "");
    vec![a, b, c, d, e]
}

pub const VOCAB: [&str; 20] = [
    "category",
    "functor",
    "monad",
    "sheaf",
    "topos",
    "grammar",
    "parser",
    "lemma",
    "proof",
    "type",
    "homotopy",
    "fibration",
    "adjoint",
    "limit",
    "colimit",
    "presheaf",
    "syntax",
    "semantic",
    "model",
    "logic",
];

pub fn big_corpus(n: usize, salt: &str) -> Vec<Doc> {
    let vocab = VOCAB;
    (0..n)
        .map(|i| {
            let body: Vec<&str> = (0..60).map(|k| vocab[(i * 7 + k * 13 + k * k) % vocab.len()]).collect();
            let mut d = doc(
                &format!("e{i:04}"),
                &format!("{} {}", vocab[i % vocab.len()], vocab[(i / 3) % vocab.len()]),
                &[vocab[(i / 5) % vocab.len()]],
                Some(&format!("2026-{:02}-{:02}", 1 + i % 12, 1 + i % 28)),
                &format!("{} w{i} {salt}", body.join(" ")),
            );
            d.headings =
                vec![Heading { text: format!("Section {}", vocab[(i / 2) % vocab.len()]), anchor: None, level: 1 }];
            d
        })
        .collect()
}
