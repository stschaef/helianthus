//! T4 property test: the semi-naive, indexed evaluator returns the same rows
//! (or the same error code) as the naive reference evaluator on random small
//! programs and databases.

use crate::common;

use helia_core::{EntryId, Fact, Term};
use helia_datalog::{Engine, FactStore, naive};
use proptest::prelude::*;

fn term(i: u8) -> Term {
    match i % 7 {
        0..=2 => Term::Int((i % 3) as i64),
        3 | 4 => Term::Entry(EntryId::new(["a", "b"][(i % 2) as usize])),
        _ => Term::str(["a", "b"][(i % 2) as usize]),
    }
}

fn arb_store() -> impl Strategy<Value = FactStore> {
    (prop::collection::vec((0u8..14, 0u8..14), 0..14), prop::collection::vec(0u8..14, 0..6)).prop_map(|(es, fs)| {
        let mut s = FactStore::new();
        for (x, y) in es {
            s.insert(Fact::new("e", [term(x), term(y)]));
        }
        for x in fs {
            s.insert(Fact::new("f", [term(x)]));
        }
        s
    })
}

/// Argument choice: 0..=5 variables (biased), 6 constant 0, 7 "a", 8 wildcard.
fn arg_text(c: u8) -> &'static str {
    match c {
        0 | 3 => "?X",
        1 | 4 => "?Y",
        2 | 5 => "?Z",
        6 => "0",
        7 => "\"a\"",
        _ => "_",
    }
}

/// Raw material of a rule, turned into a safe rule by construction: head
/// variables and the variables of extra literals are taken from those bound
/// by the positive atoms.
fn arb_rule(binary: bool) -> impl Strategy<Value = String> {
    (prop::collection::vec((0u8..4, 0u8..9, 0u8..9), 1..4), 0u8..3, 0u8..3, 0u8..9, 0u8..3, 0u8..3).prop_map(
        move |(atoms, h1, h2, extra, x1, x2)| {
            let mut body = Vec::new();
            let mut bound: Vec<&str> = Vec::new();
            for (rel, a, b) in atoms {
                let (a, b) = (arg_text(a), arg_text(b));
                let atom = match rel {
                    0 => format!("e {a} {b}"),
                    1 => format!("f {a}"),
                    2 => format!("p {a} {b}"),
                    _ => format!("q {a}"),
                };
                let used: Vec<&str> = if rel % 2 == 0 { vec![a, b] } else { vec![a] };
                for v in used {
                    if v.starts_with('?') && !bound.contains(&v) {
                        bound.push(v);
                    }
                }
                body.push(atom);
            }
            if bound.is_empty() {
                body.push("e ?X ?Y".to_string());
                bound = vec!["?X", "?Y"];
            }
            let pick = |i: u8| bound[i as usize % bound.len()];
            match extra {
                0 => body.push(format!("{} != {}", pick(x1), pick(x2))),
                1 => body.push(format!("{} < {}", pick(x1), pick(x2))),
                2 => body.push(format!("not f {}", pick(x1))),
                3 => body.push(format!("not q {}", pick(x1))),
                4 => body.push(format!("{} = 1", pick(x1))),
                5 => body.push(format!("?W = {}, e ?W _", pick(x1))),
                _ => {}
            }
            let head = if binary { format!("p {} {}", pick(h1), pick(h2)) } else { format!("q {}", pick(h1)) };
            format!("{head} <- {}", body.join(", "))
        },
    )
}

fn arb_rules() -> impl Strategy<Value = Vec<String>> {
    (arb_rule(true), arb_rule(false), prop::collection::vec((prop::bool::ANY, 0u8..1), 0..3))
        .prop_flat_map(|(p, q, more)| {
            let extra: Vec<_> = more.into_iter().map(|(b, _)| arb_rule(b)).collect();
            (Just(p), Just(q), extra)
        })
        .prop_map(|(p, q, extra)| {
            let mut v = vec![p, q];
            v.extend(extra);
            v
        })
}
fn arb_query() -> impl Strategy<Value = String> {
    prop::sample::select(vec![
        "?A, ?B -: p ?A ?B",
        "?A -: q ?A",
        "?A, ?N = count ?B -: p ?A ?B",
        "?A, ?B -: p ?A ?B, not q ?A",
        "?A, ?B -: p ?A ?B order by ?B desc limit 3",
        "?A -: e ?A _, not p ?A ?A",
    ])
    .prop_map(str::to_string)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn semi_naive_equals_naive(store in arb_store(), rules in arb_rules(), query in arb_query()) {
        let program = format!("{}\n{}", rules.join("\n"), query);
        let engine = Engine::new();
        let today = common::today();
        let fast = engine.run(&store, &program, None, today);
        let slow = naive::run(&engine, &store, &program, today);
        match (fast, slow) {
            (Ok(a), Ok(b)) => prop_assert_eq!(a, b, "program:\n{}", program),
            (Err(a), Err(b)) => prop_assert_eq!(a.code, b.code),
            (a, b) => prop_assert!(false, "divergence on\n{}\nfast: {:?}\nslow: {:?}", program, a, b),
        }
    }
}

#[test]
fn naive_agrees_on_prelude_queries() {
    let engine = common::engine();
    let store: FactStore = common::synth::project(120).into_iter().collect();
    for q in [
        "?X -: orphan ?X",
        "?A, ?B -: ancestor ?A ?B",
        "?X, ?N = count ?Y -: related ?X ?Y",
        "?X -: is-kind ?X \"talk\"",
    ] {
        let fast = engine.run(&store, q, None, common::today()).unwrap();
        let slow = naive::run(&engine, &store, q, common::today()).unwrap();
        assert_eq!(fast, slow, "{q}");
    }
}

#[test]
fn generator_mostly_produces_valid_programs() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let strat = (arb_store(), arb_rules(), arb_query());
    let (mut ok, mut nonempty) = (0, 0);
    for _ in 0..400 {
        let (store, rules, query) = strat.new_tree(&mut runner).unwrap().current();
        let program = format!("{}\n{}", rules.join("\n"), query);
        if let Ok(rows) = Engine::new().run(&store, &program, None, common::today()) {
            ok += 1;
            if !rows.is_empty() {
                nonempty += 1;
            }
        }
    }
    // Keep the property test meaningful: many programs are valid and many
    // have answers.
    assert!(ok >= 250 && nonempty >= 70, "ok={ok} nonempty={nonempty}");
}
