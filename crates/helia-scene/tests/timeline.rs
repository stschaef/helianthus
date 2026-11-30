//! Timeline evaluation: determinism, step semantics, reactive attributes,
//! composition (seq/par/stagger), and the introduced-children rule.

use crate::common;

use common::{TypstHost, anim, circle, compile, compile_err, spec};
use helia_scene::expr::V;
use helia_scene::timeline::{self, Frame};
use helia_scene::{FrameSel, Scene};

fn num(f: &Frame, s: &Scene, id: &str, a: &str) -> f64 {
    let o = s.objects.iter().position(|o| o.id == id).unwrap_or_else(|| panic!("no object {id}"));
    f.num(o, a)
}

fn at(s: &Scene, t: f64) -> Frame {
    timeline::resolve(s, &s.default_env()).unwrap().seek(t, None)
}

const C: &str = "(scene-obj: \"circle\", id: \"c\", r: 1)";
const D: &str = "(scene-obj: \"circle\", id: \"d\", r: 0.5, at: (-2, 0))";

#[test]
fn seq_par_stagger_and_steps() {
    let s = compile(
        "",
        &format!(
            "{C}, {}, (scene-anim: \"par\", items: ({}, {})), (scene-anim: \"stagger\", lag: 0.5, items: ({}, {}))",
            anim("move-to", C, "to: (2, 0), duration: 2"),
            anim("scale", C, "by: 2, duration: 1"),
            anim("create", D, "duration: 1"),
            anim("fade-out", C, "duration: 1"),
            anim("fade-out", D, "duration: 1"),
        ),
    );
    // Setup + three steps: move (2s), par (1s), stagger (0.5 + 1).
    assert_eq!(s.steps, vec![0.0, 2.0, 3.0, 4.5]);
    let f = at(&s, 1.0);
    let x = num(&f, &s, "c", "x");
    assert!(x > 0.9 && x < 1.1, "halfway with smooth easing: {x}");
    assert_eq!(num(&f, &s, "d", "vis"), 0.0);
    let f = at(&s, 2.5);
    assert!((num(&f, &s, "c", "scale") - 1.5).abs() < 1e-9 || num(&f, &s, "c", "scale") > 1.0);
    assert_eq!(num(&f, &s, "d", "vis"), 1.0);
    let end = at(&s, 4.5);
    assert_eq!(num(&end, &s, "c", "vis"), 0.0);
    assert_eq!(num(&end, &s, "d", "vis"), 0.0);
    assert_eq!(num(&end, &s, "c", "x"), 2.0);
    assert_eq!(num(&end, &s, "c", "scale"), 2.0);
}

#[test]
fn deterministic_and_order_independent() {
    let items = format!(
        "{C}, {}, {}, {}",
        anim("move-to", C, "to: (1, 1)"),
        anim("rotate", C, "by: 45, ease: \"out-back\""),
        anim("indicate", C, ""),
    );
    let a = compile("", &items);
    let b = compile("", &items);
    // Byte-identical compiled JSON and frames.
    assert_eq!(helia_scene::to_json(&a).to_string(), helia_scene::to_json(&b).to_string());
    let r = timeline::resolve(&a, &a.default_env()).unwrap();
    let ts: Vec<f64> = (0..=60).map(|i| i as f64 * 0.05).collect();
    let direct: Vec<_> = ts.iter().map(|&t| format!("{:?}", r.seek(t, None).vals)).collect();
    // Seeking in any order gives the same states (no hidden state).
    let mut rev = ts.clone();
    rev.reverse();
    for (i, &t) in rev.iter().enumerate() {
        assert_eq!(format!("{:?}", r.seek(t, None).vals), direct[ts.len() - 1 - i]);
    }
    // SVG frames are deterministic too.
    let svg1 = helia_scene::render_request(&spec("", &items), None, None, true, &TypstHost).unwrap();
    let svg2 = helia_scene::render_request(&spec("", &items), None, None, true, &TypstHost).unwrap();
    assert_eq!(svg1, svg2);
}

#[test]
fn step_boundaries_ignore_later_instants() {
    // Step 2 starts with an instant `add` at exactly the end of step 1.
    let s = compile("", &format!("{C}, {}, {D}, {}", anim("move-to", C, "to: (1, 0)"), anim("shift", D, "by: (0, 1)")));
    assert_eq!(s.steps.len(), 3);
    let r = timeline::resolve(&s, &s.default_env()).unwrap();
    let f1 = r.seek_step(1);
    assert_eq!(num(&f1, &s, "d", "vis"), 0.0, "d belongs to step 2");
    let f2 = r.seek_step(2);
    assert_eq!(num(&f2, &s, "d", "vis"), 1.0);
    assert_eq!(num(&f2, &s, "d", "y"), 1.0);
    // Continuous seeking at the same instant includes it.
    assert_eq!(num(&r.seek(s.steps[1], None), &s, "d", "vis"), 1.0);
}

#[test]
fn setup_objects_and_trailing_objects() {
    let s = compile("", &format!("{C}, {}, {D}", anim("create", C, "")));
    assert_eq!(s.steps.len(), 3, "setup, create, trailing object step");
    let f0 = helia_scene::frame(&s, FrameSel::Start).unwrap();
    assert_eq!(num(&f0, &s, "c", "vis"), 1.0);
    assert_eq!(num(&f0, &s, "d", "vis"), 0.0);
}

#[test]
fn reactive_attributes_follow_inputs() {
    let s = compile(
        "a: (scene-param: \"slider\", min: 1, max: 5, value: 2, step: 1)",
        &format!(
            "{}, {}",
            circle("id: \"c\", r: p => p.a / 2, at: p => (p.a, 0)"),
            anim("shift", "\"c\"", "by: p => (0, p.a)")
        ),
    );
    let mut env = s.default_env();
    let r = timeline::resolve(&s, &env).unwrap();
    let end = r.seek_step(1);
    assert_eq!(num(&end, &s, "c", "r"), 1.0);
    assert_eq!(num(&end, &s, "c", "x"), 2.0);
    assert_eq!(num(&end, &s, "c", "y"), 2.0);
    env.params.insert("a".into(), V::Num(4.0));
    let r = timeline::resolve(&s, &env).unwrap();
    let end = r.seek_step(1);
    assert_eq!(num(&end, &s, "c", "r"), 2.0);
    assert_eq!(num(&end, &s, "c", "x"), 4.0);
    assert_eq!(num(&end, &s, "c", "y"), 4.0, "shift's target is reactive too");
    // The compiled JSON carries the expressions for the client.
    let j = helia_scene::to_json(&s).to_string();
    assert!(j.contains("{\"e\":[\"/\",[\"p\",\"a\"],2]}"), "{j}");
}

#[test]
fn reactive_math_is_prerendered_for_finite_domains() {
    let s = compile(
        "a: (scene-param: \"slider\", min: 1, max: 3, value: 1, step: 1), on: (scene-param: \"toggle\", value: false)",
        "(scene-obj: \"tex\", body: p => str(p.a) + if p.on { \"^2\" } else { \"\" })",
    );
    let keys: Vec<&String> = s.layouts.keys().collect();
    assert_eq!(keys.len(), 6, "{keys:?}");
    assert!(s.layouts.contains_key("$3^2"));
    // A continuous slider cannot be enumerated: warning, client falls back.
    let s = compile(
        "x: (scene-param: \"slider\", min: 0, max: 1, value: 0.5)",
        "(scene-obj: \"tex\", body: p => str(p.x))",
    );
    assert!(s.layouts.is_empty());
    assert!(s.warnings.iter().any(|w| w.contains("no small finite domain")), "{:?}", s.warnings);
}

#[test]
fn children_introduced_later_start_hidden() {
    let t = "(scene-obj: \"tree\", id: \"t\", root: (scene-node: true, label: \"a\", children: ((scene-node: true, label: \"b\", children: (), name: \"b\", rule: none),), name: none, rule: none))";
    let s = compile("", &format!("{t}, {}", anim("create", "(scene-part: \"node\", of: \"t\", key: \"b\")", "")));
    let f0 = helia_scene::frame(&s, FrameSel::Start).unwrap();
    let r = timeline::resolve(&s, &s.default_env()).unwrap();
    let vis = |f: &Frame, id: &str| timeline::visible(&s, f, s.objects.iter().position(|o| o.id == id).unwrap());
    assert!(vis(&f0, "t/node/r"), "the root shows with the tree");
    assert!(!vis(&f0, "t/node/r.0"), "b waits for its create");
    assert!(vis(&r.seek_step(1), "t/node/r.0"));
    assert!(vis(&f0, "t/edge/r.0"), "edges not animated show with the tree");
}

#[test]
fn identity_by_value_and_explicit_ids() {
    // The same value twice is one object.
    let s = compile("", &format!("{}, {}", circle("r: 1"), anim("move-to", &circle("r: 1"), "to: (1, 0)")));
    assert_eq!(s.objects.len(), 1);
    // Two different objects may not share an id.
    let e = compile_err(
        "",
        &format!(
            "{}, {}",
            circle("id: \"x\", r: 1"),
            "(scene-obj: \"group\", children: ((scene-obj: \"rect\", id: \"x\"),))"
        ),
    );
    assert!(e.contains("two different objects have the id"), "{e}");
}

#[test]
fn diagnostics_name_the_problem() {
    for (items, needle) in [
        ("(scene-obj: \"circle\", radius: 1)", "unknown attribute `radius`"),
        ("(scene-obj: \"circle\", fill: \"chartreuse\")", "unknown color"),
        ("(scene-obj: \"blob\")", "unknown scene object"),
        ("(scene-anim: \"wiggle\", target: (scene-obj: \"circle\"))", "unknown animation"),
        ("(scene-anim: \"create\", target: (scene-obj: \"circle\"), ease: \"bouncy\")", "unknown easing"),
        ("(scene-obj: \"circle\", r: p => p.nope)", "no input named `nope`"),
        ("(scene-anim: \"move-to\", target: \"ghost\", to: (0, 0))", "no object with id"),
    ] {
        let e = compile_err("", items);
        assert!(e.contains(needle), "{items}: {e}");
    }
}

#[test]
fn transforms_hide_source_and_reveal_target() {
    let a = "(scene-obj: \"tex\", id: \"a\", body: $a + b$)";
    let b = "(scene-obj: \"tex\", id: \"b\", body: $b + a$)";
    let s = compile("", &format!("{a}, (scene-anim: \"transform\", target: {a}, to: {b}, duration: 1)"));
    let r = timeline::resolve(&s, &s.default_env()).unwrap();
    let mid = r.seek(0.5, None);
    assert_eq!(num(&mid, &s, "a", "vis"), 0.0);
    assert_eq!(num(&mid, &s, "b", "vis"), 0.0);
    assert_eq!(num(&mid, &s, "morph-0", "vis"), 1.0);
    let end = r.seek_step(1);
    assert_eq!(num(&end, &s, "b", "vis"), 1.0);
    assert_eq!(num(&end, &s, "morph-0", "vis"), 0.0);
    // Static sources get a glyph plan at build time.
    let m = s.objects.iter().find(|o| o.id == "morph-0").unwrap();
    let plan = m.extra.morph.as_ref().unwrap().2.as_ref().expect("plan");
    assert_eq!(plan.gone.len() + plan.pairs.len(), s.layouts["$a + b"].items.len());
}
