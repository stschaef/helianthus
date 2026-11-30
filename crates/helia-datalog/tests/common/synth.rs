//! Deterministic synthetic fact set of a ~700-entry project, shaped like a
//! converted Forester forest (kinds, tags, todos, dates, links, transclusions).

use std::sync::Arc;

use helia_core::{Content, Date, EntryId, Fact, Term};

/// Tiny deterministic PRNG (SplitMix64).
pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const TAGS: &[&str] = &[
    "topic-a",
    "series-x",
    "project-a",
    "project-c",
    "hobby",
    "project-b",
    "sketches",
    "paper",
    "topic-h",
    "feature",
    "topic-b",
    "private",
    "topic-e",
    "topic-i",
    "topic-j",
    "topic-g",
    "topic-f",
    "project-d",
    "topic-c",
    "topic-d",
    "bibliography",
    "subtopic",
    "flagged",
    "idea",
    "conference",
];
const KINDS: &[(&str, u64)] = &[
    ("person", 230),
    ("reference", 130),
    ("definition", 45),
    ("todo", 60),
    ("sketch", 20),
    ("daily", 16),
    ("talk", 3),
    ("conference-talk", 2),
    ("recipe", 2),
    ("note", 192),
];
const STATUS: &[&str] = &["pending", "in-progress", "done", "cancelled"];

fn e(id: &str) -> Term {
    Term::Entry(EntryId::new(id))
}

/// Facts of `n` synthetic entries (the bench uses 700).
pub fn project(n: usize) -> Vec<Fact> {
    let mut rng = Rng::new(0x5EED_F0E5);
    let mut facts = Vec::new();
    for (k, p) in [
        ("todo", "note"),
        ("reference", "note"),
        ("definition", "note"),
        ("daily", "journal"),
        ("journal", "note"),
        ("talk", "note"),
        ("conference-talk", "talk"),
        ("sketch", "note"),
        ("recipe", "note"),
        ("person", "note"),
    ] {
        facts.push(Fact::new("kind-of", [Term::str(k), Term::str(p)]));
    }
    let total: u64 = KINDS.iter().map(|(_, w)| w).sum();
    let ids: Vec<String> = (0..n).map(|i| format!("ex-{i:04X}")).collect();
    for (i, id) in ids.iter().enumerate() {
        let mut r = rng.below(total);
        let kind = KINDS
            .iter()
            .find(|(_, w)| {
                if r < *w {
                    true
                } else {
                    r -= w;
                    false
                }
            })
            .map(|(k, _)| *k)
            .unwrap_or("note");
        facts.push(Fact::new("entry", [e(id)]));
        facts.push(Fact::new("kind", [e(id), Term::str(kind)]));
        facts.push(Fact::new("title", [e(id), Term::Content(Arc::new(Content::text(format!("Entry number {i}"))))]));
        facts.push(Fact::new("author", [e(id), Term::str("author-a")]));
        if kind != "person" && rng.below(10) < 8 {
            let d = Date::new(2024, 1, 1).unwrap().add_days(rng.below(1000) as i64);
            facts.push(Fact::new("date", [e(id), Term::Date(d)]));
        }
        let ntags = if kind == "person" { rng.below(2) } else { rng.below(4) };
        for _ in 0..ntags {
            let t = TAGS[rng.below(TAGS.len() as u64) as usize];
            facts.push(Fact::new("tag", [e(id), Term::str(t)]));
        }
        if kind == "todo" {
            let st = STATUS[rng.below(STATUS.len() as u64) as usize];
            let due = if rng.below(2) == 0 {
                Term::Date(Date::new(2026, 9, 1).unwrap().add_days(rng.below(60) as i64))
            } else {
                Term::str("")
            };
            facts.push(Fact::new("todo", [e(id), Term::str(st), due]));
        }
        for _ in 0..rng.below(4) {
            let to = &ids[rng.below(n as u64) as usize];
            facts.push(Fact::new("link", [e(id), e(to)]));
        }
        if i > 0 && rng.below(4) == 0 {
            // Transclusion forms a project: parents have smaller indices.
            let parent = &ids[rng.below(i as u64) as usize];
            facts.push(Fact::new("transclude", [e(parent), e(id)]));
        }
    }
    facts
}
