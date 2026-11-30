//! The reactive expression compiler: closures → expressions (parse, type
//! check, evaluate) and rejection of everything outside the safe subset.

use crate::common;

use std::collections::BTreeMap;

use common::value;
use helia_scene::expr::{self, Env, Expr, Role, Ty, V};

fn params() -> BTreeMap<String, Ty> {
    [
        ("a".to_string(), Ty::Num),
        ("b".to_string(), Ty::Num),
        ("on".to_string(), Ty::Bool),
        ("name".to_string(), Ty::Str),
        ("P".to_string(), Ty::point()),
    ]
    .into_iter()
    .collect()
}

fn env() -> Env {
    Env {
        params: [
            ("a".to_string(), V::Num(3.0)),
            ("b".to_string(), V::Num(4.0)),
            ("on".to_string(), V::Bool(true)),
            ("name".to_string(), V::Str("x".into())),
            ("P".to_string(), V::List(vec![V::Num(1.0), V::Num(-2.0)])),
        ]
        .into_iter()
        .collect(),
        vars: Default::default(),
    }
}

/// Compile `src` (helia code evaluating to a closure) with role `p`.
fn compile(src: &str) -> Result<(Expr, Ty), String> {
    expr::compile_closure(&value(src), &[Role::Params], &params())
}

fn eval(src: &str) -> V {
    let (e, _) = compile(src).unwrap_or_else(|m| panic!("{src}: {m}"));
    // The JSON form round-trips.
    let back = Expr::from_json(&e.to_json()).unwrap();
    assert_eq!(back, e, "json roundtrip of {src}");
    expr::eval(&e, &env()).unwrap_or_else(|m| panic!("{src}: {m}"))
}

#[test]
fn arithmetic_and_calc() {
    assert_eq!(eval("p => p.a * 2"), V::Num(6.0));
    assert_eq!(eval("p => calc.sqrt(p.a * p.a + p.b * p.b)"), V::Num(5.0));
    assert_eq!(eval("p => -p.a + 1 / 2"), V::Num(-2.5));
    assert_eq!(eval("p => calc.max(p.a, p.b, 10)"), V::Num(10.0));
    assert_eq!(eval("p => calc.round(calc.e, digits: 2)"), V::Num(2.72));
    assert_eq!(eval("p => calc.atan2(1, 1) * 4"), V::Num(std::f64::consts::PI));
    assert_eq!(eval("p => calc.clamp(p.a, 0, 2)"), V::Num(2.0));
    assert_eq!(eval("p => calc.norm(p.a, p.b)"), V::Num(5.0));
}

#[test]
fn strings_booleans_conditionals() {
    assert_eq!(eval("p => str(p.a) + \"^2\""), V::Str("3^2".into()));
    assert_eq!(eval("p => str(p.a / 2)"), V::Str("1.5".into()));
    assert_eq!(eval("p => if p.on { \"yes\" } else { \"no\" }"), V::Str("yes".into()));
    assert_eq!(eval("p => p.a < p.b and not (p.a == 4)"), V::Bool(true));
    assert_eq!(eval("p => p.name + \"!\""), V::Str("x!".into()));
    assert_eq!(eval("p => p.name.len()"), V::Num(1.0));
}

#[test]
fn points_lists_and_indexing() {
    assert_eq!(eval("p => p.P.at(0)"), V::Num(1.0));
    assert_eq!(eval("p => p.P.last()"), V::Num(-2.0));
    assert_eq!(eval("p => (p.P.at(0) + 1, p.P.at(1) * 2)"), V::List(vec![V::Num(2.0), V::Num(-4.0)]));
    assert_eq!(eval("p => p.P * 2"), V::List(vec![V::Num(2.0), V::Num(-4.0)]));
    assert_eq!(
        eval("p => ((0, 0), p.P)"),
        V::List(vec![V::List(vec![V::Num(0.0), V::Num(0.0)]), V::List(vec![V::Num(1.0), V::Num(-2.0)])])
    );
    assert_eq!(eval("p => p.at(\"a\")"), V::Num(3.0));
}

#[test]
fn captured_values_lets_and_inlined_closures() {
    // Captured constants fold; helper closures are inlined.
    assert_eq!(eval("{ let k = 10; p => p.a * k }"), V::Num(30.0));
    assert_eq!(eval("{ let hyp(p) = calc.sqrt(p.a * p.a + p.b * p.b); p => hyp(p) * 2 }"), V::Num(10.0));
    assert_eq!(eval("{ let sq(x) = x * x; p => sq(p.a) + sq(p.b) }"), V::Num(25.0));
    assert_eq!(eval("{ let o = (x: 1, y: 2); p => o.x + p.a }"), V::Num(4.0));
    assert_eq!(eval("p => { let s = p.a + p.b; s * s }"), V::Num(49.0));
    assert_eq!(eval("{ let add(x, y) = x + y; let inc = add.with(1); p => inc(p.a) }"), V::Num(4.0));
    // Constant subtrees are folded at build time.
    let (e, _) = compile("{ let k = 3; p => p.a + k * k }").unwrap();
    assert_eq!(e, Expr::Bin(expr::Op::Add, Box::new(Expr::Param("a".into())), Box::new(Expr::Num(9.0))));
}

#[test]
fn variables_for_plots() {
    let f = value("(x, p) => p.a * x * x");
    let (e, t) = expr::compile_closure(&f, &[Role::Var("x".into()), Role::Params], &params()).unwrap();
    assert_eq!(t, Ty::Num);
    let mut env = env();
    env.vars.insert("x".into(), V::Num(2.0));
    assert_eq!(expr::eval(&e, &env).unwrap(), V::Num(12.0));
}

#[test]
fn type_errors() {
    for (src, needle) in [
        ("p => p.a + \"x\"", "cannot apply `+`"),
        ("p => p.name * 2", "cannot apply `*`"),
        ("p => not p.a", "needs a boolean"),
        ("p => if p.a { 1 } else { 2 }", "needs a boolean"),
        ("p => if p.on { 1 } else { \"x\" }", "different types"),
        ("p => calc.sqrt(p.name)", "`sqrt` needs a number"),
        ("p => p.zzz", "no input named `zzz`"),
        ("p => str((1, 2))", "`str` of an array"),
    ] {
        let err = compile(src).expect_err(src);
        assert!(err.contains(needle), "{src}: {err}");
    }
}

#[test]
fn rejects_unsafe_constructs() {
    for (src, needle) in [
        ("p => { let s = 0; for i in range(3) { s += i }; s }", "not supported"),
        ("p => { let x = 1; x = 2; x }", "not supported"),
        ("p => [content]", "content"),
        ("p => (a: 1)", "dictionary"),
        ("p => q => 1", "nested closure"),
        ("p => upper(p.name)", "function call"),
        ("p => p.name.split(\"x\")", "method `.split`"),
        ("p => p", "whole input record"),
        ("p => if p.on { 1 }", "needs an `else`"),
        ("p => calc.gcd(4, 6)", "`calc.gcd`"),
        ("p => none", "`none`"),
        ("p => unknown-thing", "unknown name"),
        ("{ let f(n) = if n <= 0 { 0 } else { f(n - 1) }; p => f(p.a) }", "recursion"),
        ("(x, y) => x", "parameter"),
        ("p => (..p.P)", "spreading"),
    ] {
        let err = compile(src).expect_err(src);
        assert!(err.contains(needle), "{src}: expected {needle:?} in {err:?}");
    }
    // Not a closure at all.
    let err = expr::compile_closure(&value("calc.sqrt"), &[Role::Params], &params()).unwrap_err();
    assert!(err.contains("not a closure"), "{err}");
}

#[test]
fn evaluation_never_panics_on_bad_input() {
    // Runtime errors the checker cannot see are reported, not panics.
    let (e, _) = compile("p => p.a / (p.b - 4)").unwrap();
    assert!(expr::eval(&e, &env()).unwrap_err().contains("division by zero"));
    let (e, _) = compile("p => p.P.at(5)").unwrap();
    assert!(expr::eval(&e, &env()).unwrap_err().contains("out of bounds"));
    // Malformed JSON expressions are rejected.
    assert!(Expr::from_json(&serde_json::json!(["call", "eval", 1])).is_err());
    assert!(Expr::from_json(&serde_json::json!(["%", 1, 2])).is_err());
    assert!(Expr::from_json(&serde_json::json!({"x": 1})).is_err());
}

#[test]
fn number_formatting_matches_the_client() {
    assert_eq!(expr::fmt_num(3.0), "3");
    assert_eq!(expr::fmt_num(-0.5), "-0.5");
    assert_eq!(expr::fmt_num(0.1 + 0.2), "0.30000000000000004");
    assert_eq!(expr::fmt_num(1e20), "100000000000000000000");
}
