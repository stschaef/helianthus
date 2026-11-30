//! T4 memo keys: after inserting into relation R only queries reading R
//! (directly or through rules) change key; `today` only affects queries
//! that use it.

use crate::common;

use common::*;
use helia_core::{Date, EntryId, Fact, Hash, Term};
use helia_datalog::FactStore;

const QUERIES: &[(&str, &str)] = &[
    ("tags", r#"?X -: tag ?X "x""#),
    ("titles", r#"?X, ?T -: title ?X ?T"#),
    ("backlinks", r#"?F -: backlink "a" ?F"#),
    ("orphans", r#"?X -: orphan ?X"#),
    ("due", r#"?X -: todo ?X "pending" ?D, ?D <= date-add today 7"#),
    ("overdue-rule", "overdue ?X <- todo ?X \"pending\" ?D, ?D < today\n?X -: overdue ?X"),
    ("todo-plain", r#"?X -: todo ?X "pending" _"#),
];

fn base() -> FactStore {
    store(
        r#"
entry @a
entry @b
tag @a "x"
title @a [A]
link @a @b
todo @a "pending" 2026-09-25
"#,
    )
}

fn keys(e: &helia_datalog::Engine, s: &FactStore, today: Date) -> Vec<(String, Hash)> {
    QUERIES.iter().map(|(n, q)| (n.to_string(), e.memo_key(s, q, today).unwrap())).collect()
}

fn changed(before: &[(String, Hash)], after: &[(String, Hash)]) -> Vec<String> {
    before.iter().zip(after).filter(|(a, b)| a.1 != b.1).map(|(a, _)| a.0.clone()).collect()
}

fn e(id: &str) -> Term {
    Term::Entry(EntryId::new(id))
}

#[test]
fn inserting_into_a_relation_changes_only_its_readers() {
    let engine = engine();
    let cases: &[(Fact, &[&str])] = &[
        (Fact::new("tag", [e("b"), Term::str("y")]), &["tags"]),
        (Fact::new("title", [e("b"), Term::str("B")]), &["titles"]),
        // link feeds backlink, and orphan through has-backlink.
        (Fact::new("link", [e("b"), e("a")]), &["backlinks", "orphans"]),
        (Fact::new("entry", [e("c")]), &["orphans"]),
        (Fact::new("transclude", [e("a"), e("b")]), &["orphans"]),
        (Fact::new("todo", [e("b"), Term::str("pending"), Term::str("")]), &["due", "overdue-rule", "todo-plain"]),
        (Fact::new("unrelated", [e("b")]), &[]),
    ];
    for (fact, expect) in cases {
        let mut s = base();
        let before = keys(&engine, &s, today());
        assert!(s.insert(fact.clone()));
        let after = keys(&engine, &s, today());
        assert_eq!(changed(&before, &after), *expect, "after inserting {fact}");
        // Removing restores the old keys exactly.
        s.remove(fact);
        assert_eq!(keys(&engine, &s, today()), before);
    }
}

#[test]
fn today_only_affects_queries_that_use_it() {
    let engine = engine();
    let s = base();
    let before = keys(&engine, &s, today());
    let after = keys(&engine, &s, today().add_days(1));
    assert_eq!(changed(&before, &after), ["due", "overdue-rule"]);
    assert!(engine.uses_today(QUERIES[5].1).unwrap());
    assert!(!engine.uses_today(QUERIES[6].1).unwrap());
}

#[test]
fn today_through_a_rule_set_counts() {
    let mut engine = engine();
    engine.define_rules(Hash::of(b"soon"), "soon ?X <- todo ?X _ ?D, ?D <= date-add today 3").unwrap();
    let s = base();
    let q = "?X -: soon ?X";
    assert_ne!(engine.memo_key(&s, q, today()).unwrap(), engine.memo_key(&s, q, today().add_days(1)).unwrap());
    assert!(!helia_datalog::parse(q).unwrap().uses_today());
}

#[test]
fn rule_sets_affect_only_queries_reading_their_relations() {
    let mut engine = engine();
    let s = base();
    let before = keys(&engine, &s, today());
    // A rule set for a relation nobody reads changes no key.
    engine.define_rules(Hash::of(b"x"), "fresh ?X <- tag ?X _").unwrap();
    assert_eq!(keys(&engine, &s, today()), before);
    // Extending `backlink` changes the keys of backlink readers only.
    engine.define_rules(Hash::of(b"y"), "backlink ?T ?F <- transclude ?F ?T").unwrap();
    let after = keys(&engine, &s, today());
    assert_eq!(changed(&before, &after), ["backlinks"]);
}

#[test]
fn key_is_insertion_order_independent_and_matches_results() {
    let engine = engine();
    let a = base();
    let facts: Vec<Fact> = a.relations().flat_map(|r| a.facts(r).collect::<Vec<_>>()).collect();
    let b: FactStore = facts.into_iter().rev().collect();
    for (_, q) in QUERIES {
        assert_eq!(engine.memo_key(&a, q, today()).unwrap(), engine.memo_key(&b, q, today()).unwrap());
        assert_eq!(engine.run(&a, q, None, today()).unwrap(), engine.run(&b, q, None, today()).unwrap());
    }
    // Program text is part of the key.
    assert_ne!(
        engine.memo_key(&a, r#"?X -: tag ?X "x""#, today()).unwrap(),
        engine.memo_key(&a, r#"?Y -: tag ?Y "x""#, today()).unwrap()
    );
}

#[test]
fn replace_entry_facts_keeps_unchanged_relation_keys() {
    let engine = engine();
    let mut s = base();
    let before = keys(&engine, &s, today());
    let old = vec![Fact::new("tag", [e("a"), Term::str("x")]), Fact::new("title", [e("a"), Term::str("A")])];
    s.insert(old[1].clone());
    let before2 = keys(&engine, &s, today());
    let _ = before;
    // Editing prose that changes no tag leaves tag queries cached.
    let new = vec![Fact::new("tag", [e("a"), Term::str("x")]), Fact::new("title", [e("a"), Term::str("A2")])];
    s.replace_entry_facts(&old, &new);
    let after = keys(&engine, &s, today());
    assert_eq!(changed(&before2, &after), ["titles"]);
}

#[test]
fn warm_caches_derived_relations_once() {
    use helia_core::Symbol;
    let engine = engine();
    let s = base();
    let rels: Vec<Symbol> = engine.derived_relations().into_iter().collect();
    assert!(rels.iter().any(|r| r.as_str() == "backlink"));
    let n = engine.warm(&s, &rels, today()).unwrap();
    assert!(n >= 1, "cold cache: something was evaluated");
    assert_eq!(engine.warm(&s, &rels, today()).unwrap(), 0, "warm cache: nothing re-evaluated");
    // Unknown and stored relations are ignored.
    assert_eq!(engine.warm(&s, &[Symbol::new("tag"), Symbol::new("nope")], today()).unwrap(), 0);
    // Queries see the same rows as with a cold engine.
    let cold = common::engine();
    for (_, q) in QUERIES {
        assert_eq!(engine.run(&s, q, None, today()).unwrap(), cold.run(&s, q, None, today()).unwrap(), "{q}");
    }
    // A change to an input relation invalidates the cached relations.
    let mut s2 = base();
    s2.insert(Fact::new("link", [e("b"), e("a")]));
    assert!(engine.warm(&s2, &rels, today()).unwrap() >= 1);
    assert_eq!(flat(&engine.run(&s2, r#"?F -: backlink "a" ?F"#, None, today()).unwrap()), ["@b"]);
}
