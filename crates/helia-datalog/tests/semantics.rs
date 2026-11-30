//! T4: table-driven semantics tests (aggregates, negation, ordering, limits,
//! date arithmetic, regex, prefix/contains, unification) and one test per
//! diagnostic code.

use crate::common;

use common::*;
use helia_core::{ColumnType, Hash, Shape, Symbol, Term, codes};
use helia_datalog::{Engine, parse};

const FACTS: &str = r#"
entry @a
entry @b
entry @c
entry @d
kind @a "todo"
kind @b "todo"
kind @c "note"
kind @d "reference"
title @a [Alpha task]
title @b [Beta task]
title @c [Gamma note]
title @d [Delta paper]
tag @a "x"
tag @a "y"
tag @b "x"
tag @c "y"
tag @c "icebox"
tag @d "z"
todo @a "pending" 2026-09-28
todo @b "pending" 2026-10-15
todo @c "done" ""
date @a 2026-09-01
date @b 2026-08-15
date @c 2026-09-20T10:30:00
date @d 2025-01-01
meta @a "hours" 3
meta @b "hours" 5
meta @c "hours" 2.5
meta @d "hours" 3
meta @a "due" "2026-09-25"
link @a @b
link @b @c
link @c @a
link @a @d
link-label @a @b <sec-intro>
label @b <sec-intro>
path @a "notes/a.hel"
path @b "notes/b.hel"
path @c "drafts/c.helia"
"#;

fn check(cases: &[(&str, &[&str])]) {
    let e = engine();
    let s = store(FACTS);
    for (q, expected) in cases {
        let rows = run(&e, &s, q).unwrap_or_else(|err| panic!("query failed: {q}\n{err}"));
        assert_eq!(flat(&rows), *expected, "query: {q}");
    }
}

#[test]
fn basic_joins_and_unification() {
    check(&[
        (r#"?X -: tag ?X "x""#, &["@a", "@b"]),
        (r#"?X -: tag ?X "x", tag ?X "y""#, &["@a"]),
        (r#"?X, ?T -: tag ?X ?T, kind ?X "todo""#, &["@a \"x\"", "@a \"y\"", "@b \"x\""]),
        // A string literal matches entry ids and labels by text.
        (r#"?Y -: link "a" ?Y"#, &["@b", "@d"]),
        (r#"?F -: link-label ?F ?T "sec-intro""#, &["@a"]),
        // Variables unify across Entry/Label/Str by text too.
        (r#"?X -: link-label ?X ?T ?L, label ?T ?L"#, &["@a"]),
        // Repeated variable in one atom.
        (r#"?X -: link ?X ?X"#, &[]),
        // Wildcards.
        (r#"?X -: todo ?X _ _"#, &["@a", "@b", "@c"]),
        (r#"?X -: todo ?X ?_ ?_"#, &["@a", "@b", "@c"]),
        // Boolean query: one empty row when satisfied, none otherwise.
        (r#"-: tag "a" "x""#, &[""]),
        (r#"-: tag "a" "nope""#, &[]),
        // Unknown relation is empty.
        (r#"?X -: no-such-relation ?X"#, &[]),
        // Arity mismatch simply does not match.
        (r#"?X -: tag ?X"#, &[]),
    ]);
}

#[test]
fn negation() {
    check(&[
        (r#"?X -: entry ?X, not tag ?X "icebox""#, &["@a", "@b", "@d"]),
        (r#"?X -: entry ?X, not todo ?X _ _"#, &["@d"]),
        (r#"?X -: entry ?X, not link _ ?X"#, &[]),
        (r#"?X -: entry ?X, not link ?X _"#, &["@d"]),
        // Negated derived relation (stratified).
        (
            r#"linked ?X <- link ?X _
               ?X -: entry ?X, not linked ?X"#,
            &["@d"],
        ),
        // Negated comparison and string predicate.
        (r#"?X -: path ?X ?P, not prefix ?P "notes/""#, &["@c"]),
        (r#"?X -: meta ?X "hours" ?H, not ?H > 2.9"#, &["@c"]),
    ]);
}

#[test]
fn comparisons() {
    check(&[
        // Numbers: ints and floats mix.
        (r#"?X -: meta ?X "hours" ?H, ?H >= 3"#, &["@a", "@b", "@d"]),
        (r#"?X -: meta ?X "hours" ?H, ?H < 3"#, &["@c"]),
        (r#"?X -: meta ?X "hours" ?H, ?H = 3"#, &["@a", "@d"]),
        (r#"?X -: meta ?X "hours" ?H, ?H != 3"#, &["@b", "@c"]),
        // Dates, datetimes (a date is midnight), and date literals.
        (r#"?X -: date ?X ?D, ?D >= 2026-09-01"#, &["@a", "@c"]),
        (r#"?X -: date ?X ?D, ?D > 2026-09-20"#, &["@c"]),
        (r#"?X -: date ?X ?D, ?D < 2026-09-20T12:00"#, &["@a", "@b", "@c", "@d"]),
        // A string that parses as a date compares as a date.
        (r#"?X -: meta ?X "due" ?D, ?D < 2026-09-26"#, &["@a"]),
        // Strings and entry ids compare as text; content by plain text.
        (r#"?X -: entry ?X, ?X > "b""#, &["@c", "@d"]),
        (r#"?X -: title ?X ?T, ?T < "C""#, &["@a", "@b"]),
        (r#"?X -: title ?X ?T, ?T = "Gamma note""#, &["@c"]),
        // Incomparable values: only != holds.
        (r#"?X -: meta ?X "hours" ?H, ?H = "3""#, &[]),
        (r#"?X -: meta ?X "hours" ?H, ?H != "3""#, &["@a", "@b", "@c", "@d"]),
        // Variable-variable comparison.
        (r#"?A, ?B -: link ?A ?B, ?A > ?B"#, &["@c @a"]),
        // Assignment binds a fresh variable.
        (r#"?X, ?Y -: meta ?X "hours" ?H, ?Y = ?H * 2, ?Y > 7"#, &["@b 10"]),
        (r#"?X, ?N -: meta ?X "hours" ?H, ?N = ?H + 1 - 2, ?X = "a""#, &["@a 2"]),
    ]);
}

#[test]
fn string_predicates() {
    check(&[
        (r#"?X -: path ?X ?P, prefix ?P "notes/""#, &["@a", "@b"]),
        (r#"?X -: path ?X ?P, contains ?P "c.""#, &["@c"]),
        (r#"?X -: title ?X ?T, contains ?T "task""#, &["@a", "@b"]),
        (r#"?X -: title ?X ?T, regex ?T "^(Alpha|Delta)""#, &["@a", "@d"]),
        (r#"?X -: entry ?X, regex ?X "^[a-b]$""#, &["@a", "@b"]),
        // Dates are matched by their ISO text.
        (r#"?X -: date ?X ?D, prefix ?D "2026-09""#, &["@a", "@c"]),
        // Dynamic pattern.
        (r#"?X -: tag ?X ?T, ?P = "^ic", regex ?T ?P"#, &["@c"]),
    ]);
}

#[test]
fn date_arithmetic() {
    // today = 2026-09-24
    check(&[
        (r#"?X, ?Due -: todo ?X "pending" ?Due, ?Due <= date-add today 7"#, &["@a 2026-09-28"]),
        (r#"?X -: todo ?X "pending" ?Due, ?Due < today"#, &[]),
        (r#"?D -: ?D = date-add today -24"#, &["2026-08-31"]),
        (r#"?D -: ?D = date-add 2026-02-28 1"#, &["2026-03-01"]),
        (r#"?D -: ?D = date-add 2026-09-20T10:30:00 2"#, &["2026-09-22T10:30:00"]),
        (r#"?N -: ?N = days-between 2026-09-01 today"#, &["23"]),
        (r#"?X, ?N -: todo ?X "pending" ?Due, ?N = days-between today ?Due"#, &["@a 4", "@b 21"]),
        (r#"?N -: ?N = today - 2026-01-01"#, &["266"]),
        (r#"?D -: ?D = today + 8"#, &["2026-10-02"]),
        // date-add on a date-valued string.
        (r#"?D -: meta "a" "due" ?S, ?D = date-add ?S 1"#, &["2026-09-26"]),
        // Undefined arithmetic fails the literal instead of erroring.
        (r#"?D -: meta "a" "due" ?S, ?D = date-add "not a date" 1"#, &[]),
        // Datetimes compare with dates.
        (r#"?X -: date ?X ?D, days-between ?D today < 5"#, &["@c"]),
    ]);
}

#[test]
fn aggregates() {
    check(&[
        (r#"?T, ?N = count ?X -: tag ?X ?T"#, &["\"icebox\" 1", "\"x\" 2", "\"y\" 2", "\"z\" 1"]),
        (r#"?N = count ?X -: entry ?X"#, &["4"]),
        // Counting over an empty body gives 0 without group variables.
        (r#"?N = count ?X -: tag ?X "none""#, &["0"]),
        (r#"?S = sum ?H -: meta _ "hours" ?H"#, &["10.5"]),
        // sum ranges over distinct values: 3 counts once.
        (r#"?S = sum ?H -: meta ?X "hours" ?H, kind ?X "todo""#, &["8"]),
        (r#"?M = min ?D -: date _ ?D"#, &["2025-01-01"]),
        (r#"?M = max ?D -: date _ ?D"#, &["2026-09-20T10:30:00"]),
        (
            r#"?K, ?M = max ?D -: kind ?X ?K, date ?X ?D"#,
            &["\"note\" 2026-09-20T10:30:00", "\"reference\" 2025-01-01", "\"todo\" 2026-09-01"],
        ),
        (r#"?F = first ?X by ?D -: date ?X ?D"#, &["@d"]),
        (r#"?L = last ?X by ?D -: date ?X ?D"#, &["@c"]),
        (
            r#"?K, ?L = last ?T by ?D -: kind ?X ?K, date ?X ?D, title ?X ?T"#,
            &["\"note\" [Gamma note]", "\"reference\" [Delta paper]", "\"todo\" [Alpha task]"],
        ),
        (
            r#"?T, ?Xs = collect ?X -: tag ?X ?T"#,
            &["\"icebox\" \"c\"", "\"x\" \"a, b\"", "\"y\" \"a, c\"", "\"z\" \"d\""],
        ),
        // min over an empty body has no row.
        (r#"?M = min ?D -: date "nope" ?D"#, &[]),
        // Several aggregates at once, ordered by an aggregate.
        (
            r#"?T, ?N = count ?X, ?F = first ?X by ?X -: tag ?X ?T order by ?N desc, ?T"#,
            &["\"x\" 2 @a", "\"y\" 2 @a", "\"icebox\" 1 @c", "\"z\" 1 @d"],
        ),
        // Aggregates in rules.
        (
            r#"tag-count ?T (count ?X) <- tag ?X ?T
               ?T -: tag-count ?T ?N, ?N > 1"#,
            &["\"x\"", "\"y\""],
        ),
        (
            r#"n-entries (count ?X) <- entry ?X
               popular ?T <- tag-count ?T ?N, n-entries ?M, ?N * 2 >= ?M
               tag-count ?T (count ?X) <- tag ?X ?T
               ?T -: popular ?T"#,
            &["\"x\"", "\"y\""],
        ),
    ]);
}

#[test]
fn ordering_and_limits() {
    check(&[
        // Default order: ascending rows.
        (r#"?X, ?D -: date ?X ?D"#, &["@a 2026-09-01", "@b 2026-08-15", "@c 2026-09-20T10:30:00", "@d 2025-01-01"]),
        (
            r#"?X, ?D -: date ?X ?D order by ?D"#,
            &["@d 2025-01-01", "@b 2026-08-15", "@a 2026-09-01", "@c 2026-09-20T10:30:00"],
        ),
        (r#"?X -: date ?X ?D order by ?D desc"#, &["@c", "@a", "@b", "@d"]),
        (r#"?X -: date ?X ?D order by ?D desc limit 2"#, &["@c", "@a"]),
        (r#"?X -: entry ?X limit 0"#, &[]),
        (r#"?X -: entry ?X limit 3"#, &["@a", "@b", "@c"]),
        (r#"?X -: entry ?X limit 30"#, &["@a", "@b", "@c", "@d"]),
        // Multiple keys, mixed directions.
        (r#"?X, ?H -: meta ?X "hours" ?H order by ?H desc, ?X desc"#, &["@b 5", "@d 3", "@a 3", "@c 2.5"]),
        (r#"?X, ?H -: meta ?X "hours" ?H order by ?H asc, ?X"#, &["@c 2.5", "@a 3", "@d 3", "@b 5"]),
        // Ordering by a variable that is not a result column; duplicates
        // are removed keeping the first (best-ranked) occurrence.
        (r#"?T -: tag ?X ?T, date ?X ?D order by ?D desc"#, &["\"icebox\"", "\"y\"", "\"x\"", "\"z\""]),
        (r#"?T -: tag ?X ?T, date ?X ?D order by ?D desc limit 2"#, &["\"icebox\"", "\"y\""]),
        // Content sorts by plain text.
        (r#"?T -: title _ ?T order by ?T desc"#, &["[Gamma note]", "[Delta paper]", "[Beta task]", "[Alpha task]"]),
    ]);
}

#[test]
fn recursion_and_prelude() {
    check(&[
        (
            r#"?A, ?B -: reach ?A ?B, ?A = "d"
            reach ?A ?B <- link ?A ?B
            reach ?A ?C <- reach ?A ?B, link ?B ?C"#,
            &[],
        ),
        (
            r#"reach ?A ?B <- link ?A ?B
            reach ?A ?C <- reach ?A ?B, link ?B ?C
            ?B -: reach "b" ?B"#,
            &["@a", "@b", "@c", "@d"],
        ),
        (r#"?X -: backlink "a" ?X"#, &["@c"]),
        (r#"?X -: related "d" ?X"#, &["@a"]),
    ]);
}

#[test]
fn whitespace_comments_and_forester_quotes() {
    check(&[
        (
            "\n\n      ?X -:\n        tag ?X \"x\",   // trailing comment\n        % Forester-style comment\n        tag ?X \"y\"\n    ",
            &["@a"],
        ),
        ("?X -: tag ?X '{x}, tag ?X '{y}.", &["@a"]),
        ("?X -: tag ?X \"x\",\n  tag ?X \"y\",\n", &["@a"]),
        ("rule-a ?X <- tag ?X \"x\".\n?X -: rule-a ?X.", &["@a", "@b"]),
        ("active ?X -: todo ?X \"pending\" _\n?X -: active ?X", &["@a", "@b"]),
    ]);
}

#[test]
fn facts_in_programs() {
    check(&[(
        "color \"a\" \"red\"\ncolor \"b\" \"blue\".\n?X, ?C -: entry ?X, color ?X ?C",
        &["@a \"red\"", "@b \"blue\""],
    )]);
}

#[test]
fn shape_checks_and_coerces() {
    let e = Engine::new();
    let s = store(FACTS);
    let shape = Shape(vec![(Symbol::new("X"), ColumnType::EntryRef), (Symbol::new("N"), ColumnType::Number)]);
    let rows = e.run(&s, r#"?X, ?N -: meta ?X "hours" ?N"#, Some(&shape), today()).unwrap();
    assert_eq!(rows.len(), 4);
    // A string column declared as entry-ref is coerced.
    let shape = Shape(vec![(Symbol::new("P"), ColumnType::EntryRef)]);
    let rows = e.run(&s, r#"?P -: meta "a" "due" ?P"#, Some(&shape), today()).unwrap();
    assert!(matches!(rows.rows[0][0], Term::Entry(_)));
    let bad = Shape(vec![(Symbol::new("N"), ColumnType::Date)]);
    let err = e.run(&s, r#"?X, ?N -: meta ?X "hours" ?N"#, Some(&bad), today()).unwrap_err();
    assert_eq!(err.code, codes::E_QUERY_SHAPE);
    let missing = Shape(vec![(Symbol::new("Q"), ColumnType::Any)]);
    let err = e.run(&s, r#"?X -: entry ?X"#, Some(&missing), today()).unwrap_err();
    assert_eq!(err.code, codes::E_QUERY_SHAPE);
}

#[test]
fn program_introspection() {
    let p = parse(
        r#"overdue ?X ?Due <- todo ?X "pending" ?Due, ?Due < today
           ?X -: overdue ?X _, not tag ?X "icebox""#,
    )
    .unwrap();
    let reads: Vec<String> = p.reads().iter().map(|s| s.to_string()).collect();
    assert_eq!(reads, ["overdue", "tag", "todo"]);
    assert_eq!(p.rules_defined().iter().map(|s| s.to_string()).collect::<Vec<_>>(), ["overdue"]);
    assert!(p.uses_today());
    assert!(p.has_query());
    assert_eq!(p.columns(), vec![Symbol::new("X")]);
    assert!(!parse(r#"?X -: tag ?X "a""#).unwrap().uses_today());
    let e = engine();
    let reads = e.reads(r#"?X -: orphan ?X"#).unwrap();
    let reads: Vec<&str> = reads.iter().map(|s| s.as_str()).collect();
    assert_eq!(reads, ["entry", "has-backlink", "has-parent", "link", "orphan", "transclude"]);
}

// ---- diagnostics: every E-DATALOG-* code, with spans ----

fn err_of(src: &str) -> helia_core::Diagnostic {
    let e = engine();
    let s = store(FACTS);
    e.run(&s, src, None, today()).expect_err(src)
}

#[test]
fn parse_errors_have_byte_ranges() {
    let cases: &[(&str, std::ops::Range<usize>)] = &[
        ("?X -: tag ?X \"x\" ?", 17..18),
        ("?X -: tag ?X \"unterminated", 13..26),
        ("?X -: ", 6..6),
        ("?X -: tag ?X \"a\" order ?X", 23..25),
        ("?X -: tag ?X \"a\" limit -1", 23..24),
        ("?X -: tag ?X 2026-13-01", 13..23),
        ("?X -: tag ?X # ", 13..14),
        ("?X -: ?X ~ 3", 9..10),
        ("?X -: ?X < ", 11..11),
        ("tag ?X", 0..6),
        ("?X, ?X -: tag ?X _", 4..6),
        ("?N = count ?X -: tag ?X ?N", 0..2),
        ("?X -: regex ?X \"(\"", 6..18),
        ("?X -: tag ?X \"a\" order by ?Nope", 26..31),
        ("?N = count ?X -: tag ?X ?T order by ?T", 36..38),
        ("?X -: tag ?X _\n?Y -: tag ?Y _", 15..29),
        ("tag \"a\" \"b\"", 11..11),
        ("f ?X <- tag ?X _, _ = 1", 18..19),
        ("f _ <- tag ?X _", 2..3),
    ];
    for (src, range) in cases {
        let d = err_of(src);
        assert_eq!(d.code, codes::E_DATALOG_PARSE, "{src}: {d}");
        let span = d.span.clone().unwrap_or_else(|| panic!("{src}: no span"));
        if *range != (0..0) {
            assert_eq!(span.range, *range, "{src}: {d}");
        }
        assert!(d.message.contains("at bytes"), "{src}: {}", d.message);
    }
}

#[test]
fn unsafe_programs_rejected() {
    let cases: &[(&str, &str)] = &[
        ("?X -: not tag ?X \"a\"", "?X"),
        ("?X, ?Y -: tag ?X _", "?Y"),
        ("?X -: tag ?X _, ?Y > 3", "?Y"),
        ("?X -: tag ?X _, prefix ?Y \"a\"", "?Y"),
        ("?X -: tag ?X _, not link ?X ?Z", "?Z"),
        ("?X -: ?X = ?Y", "?X"),
        ("f ?X ?Y <- tag ?X _\n?X -: f ?X _", "?Y"),
        ("?N = count ?Z -: tag ?X _", "?Z"),
    ];
    for (src, var) in cases {
        let d = err_of(src);
        assert_eq!(d.code, codes::E_DATALOG_UNSAFE, "{src}: {d}");
        assert!(d.message.contains(var), "{src}: {}", d.message);
        let span = d.span.unwrap();
        assert!(span.range.end <= src.len() && span.range.start < span.range.end, "{src}: {span:?}");
    }
}

#[test]
fn unstratifiable_programs_rejected() {
    let cases: &[&str] = &[
        // Negation through recursion.
        "win ?X <- move ?X ?Y, not win ?Y\n?X -: win ?X",
        // Mutual recursion through negation.
        "p ?X <- entry ?X, not q ?X\nq ?X <- entry ?X, not p ?X\n?X -: p ?X",
        // Aggregation through recursion.
        "c ?X (count ?Y) <- link ?X ?Y, c ?Y _\n?X -: c ?X _",
    ];
    for src in cases {
        let d = err_of(src);
        assert_eq!(d.code, codes::E_DATALOG_UNSTRATIFIABLE, "{src}: {d}");
        assert!(d.message.contains("cycle"), "{}", d.message);
        assert!(d.span.is_some());
    }
    // Stratified negation over a recursive relation is fine.
    let ok = "reach ?A ?B <- link ?A ?B\nreach ?A ?C <- reach ?A ?B, link ?B ?C\n?X -: entry ?X, not reach ?X ?X";
    assert_eq!(flat(&run(&engine(), &store(FACTS), ok).unwrap()), ["@d"]);
}

#[test]
fn define_rules_errors() {
    let mut e = Engine::new();
    let d = e.define_rules(Hash::of(b"q"), "?X -: tag ?X _").unwrap_err();
    assert_eq!(d.code, codes::E_DATALOG_PARSE);
    let d = e.define_rules(Hash::of(b"u"), "f ?X <- not g ?X").unwrap_err();
    assert_eq!(d.code, codes::E_DATALOG_UNSAFE);
    e.define_rules(Hash::of(b"a"), "p ?X <- entry ?X, not q ?X").unwrap();
    // Together with the first set, this closes a negative cycle.
    let d = e.define_rules(Hash::of(b"b"), "q ?X <- p ?X").unwrap_err();
    assert_eq!(d.code, codes::E_DATALOG_UNSTRATIFIABLE);
    assert_eq!(e.rule_sets().count(), 1);
    assert!(e.remove_rules(&Hash::of(b"a")));
    e.define_rules(Hash::of(b"b"), "q ?X <- p ?X").unwrap();
    // A program without a query cannot be run.
    let d = e.run(&store(FACTS), "q ?X <- entry ?X", None, today()).unwrap_err();
    assert_eq!(d.code, codes::E_DATALOG_PARSE);
}

#[test]
fn exact_spans_for_unsafe_and_unstratifiable() {
    let d = err_of("?X -: tag ?X _, ?Y > 3");
    assert_eq!(d.code, codes::E_DATALOG_UNSAFE);
    assert_eq!(d.span.unwrap().range, 16..22);
    let d = err_of("win ?X <- move ?X ?Y, not win ?Y\n?X -: win ?X");
    assert_eq!(d.code, codes::E_DATALOG_UNSTRATIFIABLE);
    assert_eq!(d.span.unwrap().range, 22..32);
}
