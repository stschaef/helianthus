//! T2. Differential testing against typst.
//!
//! Every program in `tests/differential/corpus.txt` is evaluated by our
//! evaluator (`helia_elab::eval_repr`) and by the real typst 0.15 evaluator in a
//! scratch world; the `repr()` outputs must agree. When both sides error, the
//! outcome counts as equal (messages are not compared).
//!
//! Corpus format: one program per line. Blank lines and lines starting with
//! `#` are ignored. A line `OURS ||| TYPST` evaluates `OURS` with our
//! evaluator and `TYPST` with typst (for inputs that must be spelled
//! differently on each side, e.g. `json("...")` vs `json(bytes("..."))`).
//!
//! Intentional differences live in `tests/differential/allowed-diffs.toml` as
//! `[[diff]] program = "<corpus line>", reason = "..."`. The test fails if an
//! allowed diff no longer differs, or if the program is not in the corpus.
//!
//! Debugging: `HELIA_DIFF_DUMP=1` prints every program with both results.
//! `HELIA_DIFF_PROGS='prog1;;prog2'` with the `adhoc` test (ignored by default)
//! prints both results for ad-hoc programs:
//! `HELIA_DIFF_PROGS='1/3' cargo test -p helia-elab --test differential adhoc -- --ignored --nocapture`.

#[path = "differential/typst_oracle.rs"]
mod typst_oracle;

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};

use proptest::prelude::*;
use typst_oracle::{ScratchWorld, typst_repr};

const CORPUS: &str = include_str!("differential/corpus.txt");
const ALLOWED: &str = include_str!("differential/allowed-diffs.toml");

type Outcome = Result<String, String>;

fn ours(src: &str) -> Outcome {
    match catch_unwind(AssertUnwindSafe(|| helia_elab::eval_repr(src))) {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(d)) => Err(format!("{}: {}", d.code, d.message)),
        Err(_) => Err("PANIC in our evaluator".into()),
    }
}

fn theirs(world: &ScratchWorld, src: &str) -> Outcome {
    match catch_unwind(AssertUnwindSafe(|| typst_repr(world, src))) {
        Ok(r) => r,
        Err(_) => Err("PANIC in typst".into()),
    }
}

fn agree(a: &Outcome, b: &Outcome) -> bool {
    match (a, b) {
        (Ok(x), Ok(y)) => x == y,
        (Err(_), Err(_)) => true,
        _ => false,
    }
}

fn show(o: &Outcome) -> String {
    match o {
        Ok(s) => s.clone(),
        Err(e) => format!("ERROR({e})"),
    }
}

/// Run `f` on a thread with a large stack (deep recursion in both evaluators).
fn big_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap_or_else(|e| std::panic::resume_unwind(e))
}

struct Case {
    line: String,
    ours_src: String,
    typst_src: String,
}

fn corpus() -> Vec<Case> {
    CORPUS
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|l| {
            let (o, t) = match l.split_once(" ||| ") {
                Some((o, t)) => (o.trim().to_string(), t.trim().to_string()),
                None => (l.trim().to_string(), l.trim().to_string()),
            };
            Case { line: l.trim().to_string(), ours_src: o, typst_src: t }
        })
        .collect()
}

#[derive(serde::Deserialize)]
struct AllowedFile {
    #[serde(default)]
    diff: Vec<AllowedDiff>,
}

#[derive(serde::Deserialize)]
struct AllowedDiff {
    program: String,
    reason: String,
}

fn allowed() -> BTreeMap<String, String> {
    let f: AllowedFile = toml::from_str(ALLOWED).expect("allowed-diffs.toml parses");
    let mut m = BTreeMap::new();
    for d in f.diff {
        assert!(!d.reason.trim().is_empty(), "allowed diff without a reason: {}", d.program);
        assert!(m.insert(d.program.clone(), d.reason).is_none(), "duplicate allowed diff: {}", d.program);
    }
    m
}

#[test]
fn corpus_matches_typst() {
    big_stack(|| {
        let world = ScratchWorld::new();
        let allowed = allowed();
        let cases = corpus();
        let dump = std::env::var("HELIA_DIFF_DUMP").is_ok();
        let mut seen = std::collections::BTreeSet::new();
        let mut mismatches = Vec::new();
        let mut stale = Vec::new();
        let mut duplicates = Vec::new();
        for c in &cases {
            if !seen.insert(c.line.clone()) {
                duplicates.push(c.line.clone());
            }
            let a = ours(&c.ours_src);
            let b = theirs(&world, &c.typst_src);
            let ok = agree(&a, &b);
            if dump {
                eprintln!(
                    "{} {}\n    typst: {}\n    ours:  {}",
                    if ok { "  " } else { "!!" },
                    c.line,
                    show(&b),
                    show(&a)
                );
            }
            match (ok, allowed.contains_key(&c.line)) {
                (false, false) => mismatches.push((c.line.clone(), show(&b), show(&a))),
                (true, true) => stale.push(c.line.clone()),
                _ => {}
            }
        }
        let missing: Vec<_> = allowed.keys().filter(|p| !seen.contains(*p)).cloned().collect();

        let mut report = String::new();
        if !mismatches.is_empty() {
            report += &format!("{} mismatch(es) against typst (of {} programs):\n", mismatches.len(), cases.len());
            for (p, t, o) in &mismatches {
                report += &format!("  program: {p}\n    typst:   {t}\n    ours:    {o}\n");
            }
        }
        if !stale.is_empty() {
            report += "allowed diffs that no longer differ (remove them from allowed-diffs.toml):\n";
            for p in &stale {
                report += &format!("  {p}\n");
            }
        }
        if !missing.is_empty() {
            report += "allowed diffs whose program is not in the corpus:\n";
            for p in &missing {
                report += &format!("  {p}\n");
            }
        }
        if !duplicates.is_empty() {
            report += "duplicate corpus lines:\n";
            for p in &duplicates {
                report += &format!("  {p}\n");
            }
        }
        assert!(report.is_empty(), "\n{report}");
    });
}

#[test]
#[ignore]
fn adhoc() {
    let progs = std::env::var("HELIA_DIFF_PROGS").unwrap_or_default();
    big_stack(move || {
        let world = ScratchWorld::new();
        for p in progs.split(";;").filter(|p| !p.trim().is_empty()) {
            let (o, t) = p.split_once(" ||| ").unwrap_or((p, p));
            println!("{p}\n    typst: {}\n    ours:  {}", show(&theirs(&world, t)), show(&ours(o)));
        }
    });
}

// ---------------------------------------------------------------------------
// Property-based generation.
//
// A typed grammar of the pure subset: one generator per result type (int,
// number, string, bool, array, dictionary), built bottom-up by depth so that
// most generated programs are well-typed and evaluate successfully. Floats
// come from literals with short exact decimal expansions and from arithmetic
// on them; typst and we both print floats via the shortest round-trip form.
// Programs that do error (division by zero, out-of-bounds, overflow) are fine:
// "both error" counts as agreement.

type S = BoxedStrategy<String>;

#[derive(Clone)]
struct G {
    int: S,
    num: S,
    str: S,
    bool: S,
    arr: S,
    dict: S,
}

impl G {
    fn any(&self) -> S {
        prop_oneof![
            self.int.clone(),
            self.num.clone(),
            self.str.clone(),
            self.bool.clone(),
            self.arr.clone(),
            self.dict.clone(),
            Just("none".to_string()),
        ]
        .boxed()
    }
}

fn sel(xs: &[&'static str]) -> S {
    prop::sample::select(xs.to_vec()).prop_map(str::to_string).boxed()
}

fn leaves() -> G {
    let int = (-20i64..20).prop_map(|n| if n < 0 { format!("({n})") } else { n.to_string() }).boxed();
    let num = prop_oneof![
        int.clone(),
        sel(&["0.5", "1.25", "2.0", "(-0.75)", "3.5", "0.0", "10.0", "0.1", "1e3", "2.5e-3"]),
    ]
    .boxed();
    let str =
        sel(&[r#""""#, r#""a""#, r#""ab""#, r#""b a""#, r#""abc""#, r#""aXa""#, r#""é""#, r#""a,b,,c""#, r#"" x ""#]);
    let bool = sel(&["true", "false"]);
    let arr = sel(&["()", "(1, 2, 3)", "(\"a\", \"b\")", "(3, 1, 2, 1)", "(1.5, 2)"]);
    let dict = sel(&["(:)", "(a: 1)", "(a: 1, b: \"x\")", "(\"d e\": (1,), c: none)"]);
    G { int, num, str, bool, arr, dict }
}

fn grow(g: &G) -> G {
    let G { int, num, str, bool, arr, dict } = g.clone();
    let any = g.any();
    let small = (0i64..4).prop_map(|n| n.to_string()).boxed();
    let int_arr = prop_oneof![
        small.clone().prop_map(|n| format!("range({n})")),
        (int.clone(), int.clone()).prop_map(|(a, b)| format!("({a}, {b})")),
        (int.clone(), int.clone(), small.clone()).prop_map(|(a, b, s)| format!("range({a}, {b}, step: {s} + 1)")),
    ]
    .boxed();

    let int2 = prop_oneof![
        int.clone(),
        (int.clone(), sel(&["+", "-", "*"]), int.clone()).prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        (
            sel(&["calc.quo", "calc.rem", "calc.rem-euclid", "calc.div-euclid", "calc.max", "calc.min", "calc.gcd"]),
            int.clone(),
            int.clone()
        )
            .prop_map(|(f, a, b)| format!("{f}({a}, {b})")),
        int.clone().prop_map(|a| format!("calc.abs({a})")),
        str.clone().prop_map(|s| format!("{s}.len()")),
        arr.clone().prop_map(|a| format!("{a}.len()")),
        dict.clone().prop_map(|d| format!("{d}.len()")),
        num.clone().prop_map(|x| format!("int({x})")),
        num.clone().prop_map(|x| format!("calc.round({x})")),
        num.clone().prop_map(|x| format!("calc.floor({x})")),
        int_arr.clone().prop_map(|a| format!("{a}.sum(default: 0)")),
        (int_arr.clone(), int.clone()).prop_map(|(a, n)| format!("{a}.fold({n}, (acc, x) => acc - x)")),
        (bool.clone(), int.clone(), int.clone()).prop_map(|(c, a, b)| format!("if {c} {{ {a} }} else {{ {b} }}")),
        (int.clone(), int.clone()).prop_map(|(a, b)| format!("{{ let x = {a}; x * {b} - x }}")),
        (str.clone(), str.clone()).prop_map(|(s, t)| format!("{s}.position({t})")),
    ]
    .boxed();

    let num2 = prop_oneof![
        num.clone(),
        int2.clone(),
        (num.clone(), sel(&["+", "-", "*", "/"]), num.clone()).prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        num.clone().prop_map(|x| format!("calc.sqrt(calc.abs({x}))")),
        (num.clone(), small.clone()).prop_map(|(x, n)| format!("calc.round({x}, digits: {n})")),
        (num.clone(), small.clone()).prop_map(|(x, n)| format!("calc.pow({x}, {n})")),
        num.clone().prop_map(|x| format!("float({x})")),
        num.clone().prop_map(|x| format!("calc.fract({x})")),
        num.clone().prop_map(|x| format!("calc.trunc({x})")),
        (num.clone(), num.clone(), num.clone())
            .prop_map(|(x, a, b)| format!("calc.clamp({x}, {a}, {a} + calc.abs({b}))")),
        (num.clone(), num.clone()).prop_map(|(a, b)| format!("calc.max({a}, {b})")),
    ]
    .boxed();

    let str2 = prop_oneof![
        str.clone(),
        (str.clone(), str.clone()).prop_map(|(a, b)| format!("({a} + {b})")),
        (str.clone(), small.clone()).prop_map(|(a, n)| format!("({a} * {n})")),
        num2.clone().prop_map(|x| format!("str({x})")),
        any.clone().prop_map(|x| format!("repr({x})")),
        any.clone().prop_map(|x| format!("str(type({x}))")),
        str.clone().prop_map(|s| format!("{s}.rev()")),
        str.clone().prop_map(|s| format!("{s}.trim()")),
        str.clone().prop_map(|s| format!("upper({s})")),
        (str.clone(), str.clone(), str.clone()).prop_map(|(s, a, b)| format!("{s}.replace({a}, {b})")),
        (str.clone(), str.clone()).prop_map(|(s, sep)| format!("{s}.split({sep}).join(\"|\")")),
        (str.clone(), int.clone()).prop_map(|(s, i)| format!("{s}.at({i}, default: \"?\")")),
        (str.clone(), small.clone()).prop_map(|(s, i)| format!("{s}.slice(calc.min({i}, {s}.len()))")),
        (arr.clone(), str.clone()).prop_map(|(a, sep)| format!("{a}.map(str).join({sep}, last: \"&\")")),
        (int.clone(), small.clone()).prop_map(|(n, b)| format!("str(calc.abs({n}), base: {b} + 2)")),
        (bool.clone(), str.clone(), str.clone()).prop_map(|(c, a, b)| format!("if {c} {{ {a} }} else {{ {b} }}")),
        (str.clone(), str.clone()).prop_map(|(a, b)| format!("{{ {a}; {b} }}")),
    ]
    .boxed();

    let bool2 = prop_oneof![
        bool.clone(),
        (num.clone(), sel(&["<", "<=", ">", ">=", "==", "!="]), num.clone())
            .prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        (str.clone(), sel(&["<", ">=", "==", "!="]), str.clone()).prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        (any.clone(), sel(&["==", "!="]), any.clone()).prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        (bool.clone(), sel(&["and", "or"]), bool.clone()).prop_map(|(a, o, b)| format!("({a} {o} {b})")),
        bool.clone().prop_map(|a| format!("(not {a})")),
        (any.clone(), arr.clone()).prop_map(|(x, a)| format!("({x} in {a})")),
        (str.clone(), dict.clone()).prop_map(|(k, d)| format!("({k} in {d})")),
        (str.clone(), str.clone()).prop_map(|(a, b)| format!("{a}.contains({b})")),
        (str.clone(), str.clone()).prop_map(|(a, b)| format!("{a}.starts-with({b})")),
        int.clone().prop_map(|a| format!("calc.even({a})")),
        (int_arr.clone(), int.clone()).prop_map(|(a, n)| format!("{a}.any(x => x > {n})")),
        (int_arr.clone(), int.clone()).prop_map(|(a, n)| format!("{a}.all(x => x != {n})")),
    ]
    .boxed();

    let arr2 = prop_oneof![
        arr.clone(),
        int_arr.clone(),
        prop::collection::vec(any.clone(), 1..5).prop_map(|v| format!("({},)", v.join(", "))),
        (arr.clone(), arr.clone()).prop_map(|(a, b)| format!("({a} + {b})")),
        (arr.clone(), small.clone()).prop_map(|(a, n)| format!("({a} * {n})")),
        (arr.clone(), arr.clone()).prop_map(|(a, b)| format!("(..{a}, ..{b})")),
        arr.clone().prop_map(|a| format!("{a}.rev()")),
        arr.clone().prop_map(|a| format!("{a}.dedup()")),
        arr.clone().prop_map(|a| format!("{a}.flatten()")),
        arr.clone().prop_map(|a| format!("{a}.enumerate(start: 1)")),
        (arr.clone(), arr.clone()).prop_map(|(a, b)| format!("{a}.zip({b})")),
        (arr.clone(), any.clone()).prop_map(|(a, x)| format!("{a}.intersperse({x})")),
        (arr.clone(), small.clone()).prop_map(|(a, n)| format!("{a}.chunks({n} + 1)")),
        (arr.clone(), small.clone()).prop_map(|(a, n)| format!("{a}.windows({n} + 1)")),
        (arr.clone(), small.clone()).prop_map(|(a, n)| format!("{a}.slice(calc.min({n}, {a}.len()))")),
        int_arr.clone().prop_map(|a| format!("{a}.sorted()")),
        int_arr.clone().prop_map(|a| format!("{a}.sorted(key: x => -x)")),
        (int_arr.clone(), int.clone()).prop_map(|(a, n)| format!("{a}.map(x => x * {n})")),
        (int_arr.clone(), int.clone()).prop_map(|(a, n)| format!("{a}.filter(x => x < {n})")),
        (arr.clone(), any.clone()).prop_map(|(a, x)| format!("{{ let a = {a}; a.push({x}); a }}")),
        arr.clone().prop_map(|a| format!("{{ let a = {a}; if a.len() > 0 {{ a.remove(0) }}; a }}")),
        (arr.clone(), any.clone()).prop_map(|(a, x)| format!("{a}.split({x})")),
        str.clone().prop_map(|s| format!("{s}.clusters()")),
        (str.clone(), str.clone()).prop_map(|(s, sep)| format!("{s}.split({sep})")),
        dict.clone().prop_map(|d| format!("{d}.keys()")),
        dict.clone().prop_map(|d| format!("{d}.values()")),
        dict.clone().prop_map(|d| format!("{d}.pairs()")),
        (arr.clone(), arr.clone()).prop_map(|(a, b)| format!("for x in {a} {{ ((x,),) }} + {b}")),
    ]
    .boxed();

    let key = sel(&["a", "b", "c", "\"d e\"", "\"1\""]);
    let skey = sel(&["\"a\"", "\"b\"", "\"z\"", "\"d e\""]);
    let dict2 = prop_oneof![
        dict.clone(),
        prop::collection::vec((key.clone(), any.clone()), 1..4).prop_map(|v| {
            let mut seen = std::collections::BTreeSet::new();
            let items: Vec<_> = v
                .into_iter()
                .filter(|(k, _)| seen.insert(k.trim_matches('"').to_string()))
                .map(|(k, e)| format!("{k}: {e}"))
                .collect();
            format!("({})", items.join(", "))
        }),
        (dict.clone(), dict.clone()).prop_map(|(a, b)| format!("({a} + {b})")),
        (dict.clone(), dict.clone()).prop_map(|(a, b)| format!("(..{a}, ..{b})")),
        (dict.clone(), skey.clone(), any.clone())
            .prop_map(|(d, k, x)| format!("{{ let d = {d}; d.insert({k}, {x}); d }}")),
        (dict.clone(), skey.clone()).prop_map(|(d, k)| format!("{{ let d = {d}; d.remove({k}, default: none); d }}")),
        (dict.clone(), skey.clone(), any.clone())
            .prop_map(|(d, k, x)| format!("{{ let d = {d}; (d.at({k}, default: {x}), d) }}.last()")),
        dict.clone().prop_map(|d| format!("{d}.pairs().to-dict()")),
        int_arr.clone().prop_map(|a| format!("{a}.map(x => (str(x), x)).to-dict()")),
        (dict.clone()).prop_map(|d| format!("{{ let (..rest) = {d}; rest }}")),
    ]
    .boxed();

    G { int: int2, num: num2, str: str2, bool: bool2, arr: arr2, dict: dict2 }
}

fn program() -> S {
    let g0 = leaves();
    let g1 = grow(&g0);
    let g2 = grow(&g1);
    prop_oneof![g1.any(), g2.any(), grow(&g2).any()].boxed()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn generated_programs_match_typst(src in program()) {
        let s = src.clone();
        let (a, b) = big_stack(move || {
            let world = ScratchWorld::new();
            (ours(&s), theirs(&world, &s))
        });
        if std::env::var("HELIA_DIFF_DUMP").is_ok() {
            eprintln!("{src}\n    typst: {}\n    ours:  {}", show(&b), show(&a));
        }
        // T2 covers pure values; content results (e.g. `upper(none)`) are out of scope.
        prop_assume!(!is_content_repr(&b));
        prop_assert!(agree(&a, &b), "program: {}\n    typst: {}\n    ours:  {}", src, show(&b), show(&a));
    }
}

/// Exploration aid: generate `HELIA_DIFF_EXPLORE` programs (default 5000) from
/// the grammar and print every mismatch, without shrinking or stopping.
/// `HELIA_DIFF_SKIP="a,,b"` skips programs containing any of the substrings.
/// `cargo test -p helia-elab --test differential explore -- --ignored --nocapture`
#[test]
#[ignore]
fn explore() {
    use proptest::strategy::ValueTree;
    use proptest::test_runner::TestRunner;
    let n: usize = std::env::var("HELIA_DIFF_EXPLORE").ok().and_then(|s| s.parse().ok()).unwrap_or(5000);
    big_stack(move || {
        let world = ScratchWorld::new();
        let strategy = program();
        let mut runner = TestRunner::default();
        let mut bad = 0;
        let skip: Vec<String> = std::env::var("HELIA_DIFF_SKIP")
            .unwrap_or_default()
            .split(",,")
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        for _ in 0..n {
            let src = strategy.new_tree(&mut runner).unwrap().current();
            if skip.iter().any(|s| src.contains(s.as_str())) {
                continue;
            }
            let (a, b) = (ours(&src), theirs(&world, &src));
            if !agree(&a, &b) {
                bad += 1;
                println!("program: {src}\n    typst: {}\n    ours:  {}", show(&b), show(&a));
            }
        }
        println!("{bad} mismatches in {n} programs");
    });
}

/// Whether a typst repr denotes content (outside the pure-value subset).
fn is_content_repr(o: &Outcome) -> bool {
    matches!(o, Ok(s) if s.starts_with('[') || s.starts_with("styled(") || s.starts_with("sequence(") || s.starts_with("text("))
}
