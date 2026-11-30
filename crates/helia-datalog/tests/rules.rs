//! The draft `base/rules.dl` prelude (tests/data/rules.dl): derived
//! relations `backlink`, `ancestor`, `related`, `orphan`, `is-kind`.

use crate::common;

use common::*;

const FACTS: &str = r#"
entry @root
entry @a
entry @b
entry @c
entry @lonely
entry @linked-only
kind @root "index"
kind @a "note"
kind @b "theorem"
kind @c "conference-talk"
kind @lonely "note"
kind @linked-only "note"
kind-of "theorem" "note"
kind-of "talk" "note"
kind-of "conference-talk" "talk"
transclude @root @a
transclude @a @b
transclude @b @c
link @a @linked-only
link @b @a
link @c @c
tag @a "cats"
tag @b "cats"
tag @c "dogs"
tag @lonely "dogs"
tag @lonely "cats"
"#;

fn q(src: &str) -> Vec<String> {
    flat(&run(&engine(), &store(FACTS), src).unwrap_or_else(|e| panic!("{src}: {e}")))
}

#[test]
fn backlink_is_reversed_link() {
    assert_eq!(q("?F -: backlink \"a\" ?F"), ["@b"]);
    assert_eq!(q("?T, ?F -: backlink ?T ?F"), ["@a @b", "@c @c", "@linked-only @a"]);
}

#[test]
fn ancestor_is_transitive_transclusion() {
    assert_eq!(q("?X -: ancestor \"root\" ?X"), ["@a", "@b", "@c"]);
    assert_eq!(q("?X -: ancestor ?X \"c\""), ["@a", "@b", "@root"]);
    assert_eq!(q("?X -: ancestor \"c\" ?X"), Vec::<String>::new());
}

#[test]
fn related_shares_tag_or_link_excluding_self() {
    assert_eq!(q("?X -: related \"a\" ?X"), ["@b", "@linked-only", "@lonely"]);
    assert_eq!(q("?X -: related \"c\" ?X"), ["@lonely"]);
    // Symmetric.
    assert_eq!(q("?A, ?B -: related ?A ?B, not related ?B ?A"), Vec::<String>::new());
    assert_eq!(q("?X -: related ?X ?X"), Vec::<String>::new());
}

#[test]
fn orphan_has_no_backlink_and_no_parent() {
    assert_eq!(q("?X -: orphan ?X"), ["@lonely", "@root"]);
}

#[test]
fn is_kind_follows_kind_of() {
    assert_eq!(q("?X -: is-kind ?X \"note\""), ["@a", "@b", "@c", "@linked-only", "@lonely"]);
    assert_eq!(q("?X -: is-kind ?X \"talk\""), ["@c"]);
    assert_eq!(q("?K -: kind-ancestor \"conference-talk\" ?K"), ["\"note\"", "\"talk\""]);
}

#[test]
fn rule_sets_union_and_override_by_extension() {
    // An entry-exported rule set adds rules to a prelude relation.
    let mut e = engine();
    e.define_rules(helia_core::Hash::of(b"extra"), "related ?A ?B <- transclude ?A ?B").unwrap();
    let rows = e.run(&store(FACTS), "?X -: related \"b\" ?X", None, today()).unwrap();
    // @c comes only from the added rule.
    assert_eq!(flat(&rows), ["@a", "@c", "@lonely"]);
    assert!(e.derived_relations().contains("related"));
}

#[test]
fn derived_cache_is_invalidated_by_input_changes() {
    let e = engine();
    let mut s = store(FACTS);
    let q = "?X -: related \"c\" ?X";
    assert_eq!(flat(&e.run(&s, q, None, today()).unwrap()), ["@lonely"]);
    // Served from the cache the second time; same answer.
    assert_eq!(flat(&e.run(&s, q, None, today()).unwrap()), ["@lonely"]);
    // Changing an input relation (tag) invalidates the cached `related`.
    s.insert(helia_core::Fact::new("tag", [helia_core::Term::Entry("a".into()), helia_core::Term::str("dogs")]));
    assert_eq!(flat(&e.run(&s, q, None, today()).unwrap()), ["@a", "@lonely"]);
    // A program's own rules for a prelude relation bypass the cache.
    let local = "related ?A ?B <- transclude ?B ?A\n?X -: related \"c\" ?X";
    assert_eq!(flat(&e.run(&s, local, None, today()).unwrap()), ["@a", "@b", "@lonely"]);
    assert_eq!(flat(&e.run(&s, q, None, today()).unwrap()), ["@a", "@lonely"]);
    // A cached relation depending on today is keyed on it.
    let mut e2 = engine();
    e2.define_rules(helia_core::Hash::of(b"recent"), "recent ?X <- date ?X ?D, ?D >= date-add today -1").unwrap();
    let s2 = store("date @a 2026-09-23\ndate @b 2026-09-20");
    assert_eq!(flat(&e2.run(&s2, "?X -: recent ?X", None, today()).unwrap()), ["@a"]);
    let later = today().add_days(10);
    assert!(e2.run(&s2, "?X -: recent ?X", None, later).unwrap().is_empty());
    let earlier = today().add_days(-3);
    assert_eq!(flat(&e2.run(&s2, "?X -: recent ?X", None, earlier).unwrap()), ["@a", "@b"]);
}
