//! `base/rules.dl` and the query programs built by base layouts, checked with
//! helia-datalog (`cargo test -p helia-base-tests --features datalog`).
#![cfg(feature = "datalog")]

use helia_base_tests::repo_root;
use helia_core::{Content, Date, EntryId, Fact, Hash, Term};
use helia_datalog::{Engine, FactStore};

fn e(id: &str) -> Term {
    Term::Entry(EntryId::new(id))
}
fn s(x: &str) -> Term {
    Term::str(x)
}
fn d(y: i32, m: u32, day: u32) -> Term {
    Term::Date(Date::new(y, m as _, day as _).unwrap())
}

fn today() -> Date {
    Date::new(2026, 9, 24).unwrap()
}

/// A small project:
/// - `a` links `b`, cites `r`, transcludes `d`; `c` transcludes `a`;
/// - `a` and `b` share the tag `t`; `c` has tag `u`;
/// - `r` is a reference; `@base/note` is a base entry;
/// - `t1` (pending, due 2026-09-24), `t2` (done, due 2026-09-24) are todos;
/// - `day` is a daily dated 2026-09-24, `j1`/`j2` journals dated 09-20/09-23.
fn store() -> FactStore {
    let mut st = FactStore::new();
    let entries = ["a", "b", "c", "d", "r", "@base/note", "t1", "t2", "day", "j1", "j2"];
    for id in entries {
        st.insert(Fact::new("entry", [e(id)]));
        let kind = match id {
            "r" => "reference",
            "t1" | "t2" => "todo",
            "day" => "daily",
            "j1" | "j2" => "journal",
            _ => "note",
        };
        st.insert(Fact::new("kind", [e(id), s(kind)]));
        st.insert(Fact::new(
            "title",
            [e(id), Term::Content(std::sync::Arc::new(Content::text(format!("Title {id}"))))],
        ));
    }
    st.insert(Fact::new("link", [e("a"), e("b")]));
    st.insert(Fact::new("cites", [e("a"), e("r")]));
    st.insert(Fact::new("transclude", [e("a"), e("d")]));
    st.insert(Fact::new("transclude", [e("c"), e("a")]));
    st.insert(Fact::new("tag", [e("a"), s("t")]));
    st.insert(Fact::new("tag", [e("b"), s("t")]));
    st.insert(Fact::new("tag", [e("c"), s("u")]));
    st.insert(Fact::new("todo", [e("t1"), s("pending"), d(2026, 9, 24)]));
    st.insert(Fact::new("todo", [e("t2"), s("done"), d(2026, 9, 24)]));
    st.insert(Fact::new("date", [e("t1"), d(2026, 9, 1)]));
    st.insert(Fact::new("date", [e("day"), d(2026, 9, 24)]));
    st.insert(Fact::new("date", [e("b"), d(2026, 9, 24)]));
    st.insert(Fact::new("date", [e("j1"), d(2026, 9, 20)]));
    st.insert(Fact::new("date", [e("j2"), d(2026, 9, 23)]));
    st.insert(Fact::new("uses-widget", [e("b"), s("counter")]));
    st.insert(Fact::new("import", [e("a"), e("c"), s("preamble")]));
    st.insert(Fact::new("kind-of", [s("todo"), s("note")]));
    st.insert(Fact::new("kind-of", [s("bug"), s("todo")]));
    st.insert(Fact::new("entry", [e("bug1")]));
    st.insert(Fact::new("kind", [e("bug1"), s("bug")]));
    st.insert(Fact::new("transclude", [e("t1"), e("bug1")]));
    st
}

fn engine() -> Engine {
    let rules = std::fs::read_to_string(repo_root().join("base/rules.dl")).unwrap();
    let mut eng = Engine::new();
    eng.define_rules(Hash::of(rules.as_bytes()), &rules).unwrap_or_else(|d| panic!("base/rules.dl: {d:?}"));
    eng
}

/// Rows as strings, e.g. `["b a"]`.
fn rows(program: &str) -> Vec<String> {
    let r = engine().run(&store(), program, None, today()).unwrap_or_else(|d| panic!("{program}\n{d:?}"));
    let mut out: Vec<String> = r
        .rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|t| match t {
                    Term::Entry(x) => x.to_string(),
                    Term::Str(x) => x.to_string(),
                    Term::Date(x) => x.to_string(),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect();
    out.sort();
    out
}

#[test]
fn rules_parse_and_stratify() {
    let eng = engine();
    let derived = eng.derived_relations();
    for rel in ["backlink", "ancestor", "related", "orphan", "kind-ancestor", "is-kind"] {
        assert!(derived.iter().any(|r| r.as_str() == rel), "{rel} not derived: {derived:?}");
    }
}

#[test]
fn backlink_from_links_and_citations() {
    assert_eq!(rows("?To, ?From -: backlink ?To ?From"), ["b a", "r a"]);
}

#[test]
fn ancestor_is_transitive_transclusion() {
    assert_eq!(rows("?A, ?B -: ancestor ?A ?B"), ["a d", "c a", "c d", "t1 bug1"]);
}

#[test]
fn related_by_tag_or_link_excluding_self() {
    assert_eq!(rows("?A, ?B -: related ?A ?B"), ["a b", "b a"]);
}

#[test]
fn is_kind_follows_kind_inheritance() {
    assert_eq!(rows("?K, ?A -: kind-ancestor ?K ?A"), ["bug note", "bug todo", "todo note"]);
    assert_eq!(rows("?X -: is-kind ?X \"todo\""), ["bug1", "t1", "t2"]);
}

#[test]
fn orphans_exclude_base_entries_and_references() {
    // c: nothing links to or transcludes it. The todos, daily and journals
    // are orphans too in this toy project; r and @base/note are excluded.
    assert_eq!(rows("?X -: orphan ?X"), ["c", "day", "j1", "j2", "t1", "t2"]);
}

/// The programs the base layouts build, instantiated for concrete entries.
#[test]
fn layout_queries_run() {
    let q = |x: &str| format!("\"{x}\"");
    // @base/note
    assert_eq!(rows(&format!("?K -: cites {} ?K", q("a"))), ["r"]);
    assert_eq!(rows(&format!("?B -: related {} ?B\norder by ?B\nlimit 12", q("a"))), ["b"]);
    // @base/daily: date-nav, due-today, dated-today
    let me = q("j2");
    assert_eq!(
        rows(&format!(
            "?X, ?D -: date {me} ?E, kind ?X {}, date ?X ?D, ?D < ?E\norder by ?D desc\nlimit 1",
            q("journal")
        )),
        ["j1 2026-09-20"]
    );
    assert!(
        rows(&format!("?X, ?D -: date {me} ?E, kind ?X {}, date ?X ?D, ?D > ?E\norder by ?D\nlimit 1", q("journal")))
            .is_empty()
    );
    let due = format!(
        "closed ?X <- todo ?X \"done\" ?Any\nclosed ?X <- todo ?X \"cancelled\" ?Any\n?X, ?S -: date {} ?D, todo ?X ?S ?Due, days-between ?D ?Due = 0, not closed ?X\norder by ?X",
        q("day")
    );
    assert_eq!(rows(&due), ["t1 pending"]);
    let me = q("day");
    assert_eq!(
        rows(&format!("?X -: date {me} ?D, date ?X ?E, days-between ?D ?E = 0, ?X != {me}\norder by ?X")),
        ["b"]
    );
    // @base/index
    let sel = format!("entry ?X, ?X != {}, tag ?X {}", q("idx"), q("t"));
    assert_eq!(rows(&format!("?X, ?D -: {sel}, date ?X ?D\norder by ?D desc, ?X")), ["b 2026-09-24"]);
    assert_eq!(rows(&format!("dated ?X <- date ?X ?D\n?X -: {sel}, not dated ?X\norder by ?X")), ["a"]);
    assert_eq!(rows(&format!("?X, ?T -: {sel}, title ?X ?T\norder by ?T, ?X")).len(), 2);
    assert_eq!(
        rows(&format!("?X -: entry ?X, ?X != {}, is-kind ?X {}\norder by ?X", q("idx"), q("todo"))),
        ["bug1", "t1", "t2"]
    );
    // @base/widget, @base/extern-preamble
    assert_eq!(rows(&format!("?X -: uses-widget ?X {}\norder by ?X", q("counter"))), ["b"]);
    assert_eq!(rows(&format!("?X -: import ?X {} \"preamble\"\norder by ?X", q("c"))), ["a"]);
    // @base/todo doc comment
    assert_eq!(rows("?X, ?Due -: todo ?X \"pending\" ?Due, ?Due <= date-add today 7"), ["t1 2026-09-24"]);
}
