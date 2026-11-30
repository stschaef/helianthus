//! Runs the node tests of the client runtimes (base/assets/scene/tests)
//! against expectations computed here by the Rust side: attribute values
//! and SVG transforms at probe times, expression values, easing values and
//! glyph-matching plans, so the TypeScript and Rust implementations are
//! checked against each other. Also times a 500-object scene in Rust.
//!
//! Skips (with a message) when node or esbuild is unavailable.

use crate::common;

use std::collections::BTreeMap;
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use common::{TypstHost, compile, value, workspace};
use helia_core::Value;
use helia_scene::expr::{self, Env, Role, Ty, V};
use helia_scene::{Scene, math, svg, timeline};
use serde_json::{Value as J, json};

fn esbuild() -> Option<String> {
    if let Ok(p) = std::env::var("HELIA_ESBUILD") {
        return Some(p);
    }
    for p in ["/nix/store/ldijm12462ga182wqy1wrhm58jvhmapg-esbuild-0.27.2/bin/esbuild"] {
        if std::path::Path::new(p).exists() {
            return Some(p.into());
        }
    }
    Command::new("esbuild").arg("--version").output().ok().filter(|o| o.status.success()).map(|_| "esbuild".into())
}

fn node() -> Option<String> {
    Command::new("node").arg("--version").output().ok().filter(|o| o.status.success()).map(|_| "node".into())
}

fn mat(m: &math::M) -> Option<String> {
    let id = (m[0] - 1.0).abs() < 1e-9
        && m[1].abs() < 1e-9
        && m[2].abs() < 1e-9
        && (m[3] - 1.0).abs() < 1e-9
        && m[4].abs() < 1e-9
        && m[5].abs() < 1e-9;
    if id {
        None
    } else {
        Some(format!(
            "matrix({} {} {} {} {} {})",
            svg::f(m[0]),
            svg::f(m[1]),
            svg::f(m[2]),
            svg::f(m[3]),
            svg::f(m[4]),
            svg::f(m[5])
        ))
    }
}

/// Probes of a scene: every step end and a grid of times, optionally with
/// other input values.
fn probes(s: &Scene, params: Option<(&str, V)>) -> Vec<J> {
    let mut env = s.default_env();
    if let Some((k, v)) = &params {
        env.params.insert(k.to_string(), v.clone());
    }
    let r = timeline::resolve(s, &env).unwrap();
    let mut sels: Vec<(Option<usize>, f64)> = (0..s.steps.len()).map(|k| (Some(k), s.steps[k])).collect();
    let d = s.duration();
    for i in 0..=12 {
        sels.push((None, (d * i as f64 / 12.0 * 1000.0).round() / 1000.0));
    }
    let mut out = Vec::new();
    for (step, t) in sels {
        let f = match step {
            Some(k) => r.seek_step(k),
            None => r.seek(t, None),
        };
        let mut vals = serde_json::Map::new();
        let mut transforms = serde_json::Map::new();
        for (i, o) in s.objects.iter().enumerate() {
            let attrs: serde_json::Map<String, J> =
                f.vals[i].iter().filter(|(k, _)| k.as_str() != "segs").map(|(k, v)| (k.clone(), v.to_json())).collect();
            vals.insert(o.id.clone(), J::Object(attrs));
            if timeline::visible(s, &f, i) {
                let m = svg::obj_matrix(&s.objects, &f, &s.layouts, &s.glyphs, i);
                transforms.insert(o.id.clone(), mat(&m).map(J::from).unwrap_or(J::Null));
            }
        }
        let p = params.as_ref().map(|(k, v)| json!({ *k: v.to_json() }));
        out.push(json!({"step": step, "t": t, "params": p, "vals": vals, "transforms": transforms}));
    }
    out
}

fn scene_entry(name: &str, s: &Scene, extra: Option<(&str, V)>) -> J {
    let mut p = probes(s, None);
    if extra.is_some() {
        p.extend(probes(s, extra));
    }
    json!({"name": name, "data": helia_scene::to_json(s), "probes": p})
}

fn reactive() -> Scene {
    compile(
        "a: (scene-param: \"slider\", min: 1, max: 5, value: 2, step: 1, label: \"a\")",
        r#"
        (scene-anim: "create", target: (scene-obj: "circle", id: "c", r: p => p.a / 2, at: p => (p.a, 0), fill: "blue")),
        (scene-anim: "shift", target: "c", by: p => (0, p.a)),
        (scene-anim: "write", target: (scene-obj: "tex", id: "t", body: p => "a = " + str(p.a), at: (0, 1.5))),
        "#,
    )
}

fn sample() -> Scene {
    compile(
        "",
        r#"
        (scene-obj: "rect", id: "frame", w: 6, h: 3, radius: 0.2),
        (scene-obj: "group", id: "g", at: (-2, 0), children: (
          (scene-obj: "polygon", id: "tri", points: ((0, 0), (1, 0), (0, 1)), fill: "green"),
          (scene-obj: "line", id: "ln", from: (0, 0), to: (1, 1)),
        )),
        (scene-anim: "par", items: (
          (scene-anim: "rotate", target: "g", by: 90, duration: 1.2, ease: "in-out"),
          (scene-anim: "scale", target: "frame", by: 0.8, ease: "out-back"),
          (scene-anim: "color", target: "frame", stroke: "red", fill: "yellow"),
        )),
        (scene-anim: "stagger", lag: 0.3, items: (
          (scene-anim: "fade-in", target: (scene-obj: "tex", id: "e1", body: $a^2 + b^2$, at: (1.5, 0.5)), shift: (0, 0.5)),
          (scene-anim: "create", target: (scene-obj: "arrow", id: "ar", from: (-1, -1), to: (2, -1), stroke: "blue")),
        )),
        (scene-anim: "transform", target: "e1", to: (scene-obj: "tex", id: "e2", body: $b^2 + a^2$, at: (1.5, -0.5), size: 0.7)),
        (scene-anim: "transform", target: "tri", to: (scene-obj: "circle", id: "circ", r: 0.4, at: (2.5, 1), fill: "purple")),
        (scene-anim: "indicate", target: "e2"),
        (scene-anim: "highlight", target: "circ", color: "orange"),
        "#,
    )
}

fn handle() -> Scene {
    compile(
        "P: (scene-param: \"handle\", value: (1, 1), snap: 0.5, bounds: ((-2, -2), (2, 2)))",
        "(scene-obj: \"dot\", id: \"d\", at: p => p.P, r: 0.1), (scene-anim: \"indicate\", target: \"d\")",
    )
}

fn tree_scene() -> Scene {
    compile(
        "",
        r#"
        (scene-obj: "tree", id: "t", style: "rule", root: (scene-node: true, name: "c", rule: [App], label: $tack.r f med x : B$, children: (
          (scene-node: true, name: "f", rule: [Var], label: $tack.r f : A -> B$, children: ()),
          (scene-node: true, name: "x", rule: [Var], label: $tack.r x : A$, children: ()),
        ))),
        (scene-anim: "create", target: (scene-part: "node", of: "t", key: "f")),
        (scene-anim: "par", items: ((scene-anim: "create", target: (scene-part: "node", of: "t", key: "x")), (scene-anim: "highlight", target: (scene-part: "rule", of: "t", key: "c")))),
        (scene-anim: "shift", target: "t", by: (0, 0.5)),
        "#,
    )
}

/// 500 circles (a 25 × 20 grid) that move and recolor in a stagger, with a
/// reactive radius so input changes can be timed.
fn perf_scene() -> Scene {
    let r = value("p => p.k * 0.08");
    let mut items = Vec::new();
    let mut anims = Vec::new();
    for i in 0..500 {
        let (x, y) = ((i % 25) as f64 * 0.3 - 3.6, (i / 25) as f64 * 0.2 - 1.9);
        let id = format!("c{i}");
        let obj = Value::dict([
            (Arc::from("scene-obj"), Value::str("circle")),
            (Arc::from("id"), Value::str(&id)),
            (Arc::from("r"), r.clone()),
            (Arc::from("at"), Value::array([Value::Float(x), Value::Float(y)])),
            (Arc::from("fill"), Value::str("blue")),
        ]);
        items.push(obj);
        let mv = Value::dict([
            (Arc::from("scene-anim"), Value::str("move-to")),
            (Arc::from("target"), Value::str(&id)),
            (Arc::from("to"), Value::array([Value::Float(-x), Value::Float(-y)])),
            (Arc::from("duration"), Value::Float(1.5)),
        ]);
        let col = Value::dict([
            (Arc::from("scene-anim"), Value::str("color")),
            (Arc::from("target"), Value::str(&id)),
            (Arc::from("fill"), Value::str("red")),
            (Arc::from("duration"), Value::Float(1.5)),
        ]);
        anims.push(Value::dict([
            (Arc::from("scene-anim"), Value::str("par")),
            (Arc::from("items"), Value::array([mv, col])),
        ]));
    }
    items.push(Value::dict([
        (Arc::from("scene-anim"), Value::str("stagger")),
        (Arc::from("lag"), Value::Float(0.006)),
        (Arc::from("items"), Value::array(anims)),
    ]));
    let params = value("(k: (scene-param: \"slider\", min: 1, max: 2, value: 1, step: 1))");
    let spec = Value::dict([
        (Arc::from("scene"), Value::Int(1)),
        (Arc::from("width"), Value::Int(8)),
        (Arc::from("height"), Value::Int(5)),
        (Arc::from("params"), params),
        (Arc::from("items"), Value::array(items)),
    ]);
    helia_scene::compile(&spec, &TypstHost).unwrap()
}

fn expr_cases() -> Vec<J> {
    let params: BTreeMap<String, Ty> =
        [("a", Ty::Num), ("b", Ty::Num), ("s", Ty::Str), ("on", Ty::Bool), ("P", Ty::point())]
            .into_iter()
            .map(|(k, t)| (k.to_string(), t))
            .collect();
    let env_json = json!({"a": 3, "b": 0.5, "s": "xy", "on": true, "P": [1.5, -2]});
    let env = Env {
        params: env_json.as_object().unwrap().iter().map(|(k, v)| (k.clone(), V::from_json(v).unwrap())).collect(),
        vars: Default::default(),
    };
    let srcs = [
        "p => p.a * 2 + p.b",
        "p => str(p.a / 4)",
        "p => str(p.b * 3)",
        "p => str(0.1 + 0.2)",
        "p => calc.round(calc.sqrt(p.a), digits: 3)",
        "p => calc.round(-2.5)",
        "p => calc.round(2.5)",
        "p => calc.pow(p.a, p.b) + calc.exp(1) - calc.ln(p.a) + calc.log(100)",
        "p => calc.sin(p.a) * calc.cos(p.b) + calc.tan(0.3) + calc.atan2(p.b, p.a)",
        "p => (calc.min(p.a, p.b, -1), calc.max(p.a, 7), calc.clamp(p.a, 0, 1), calc.rem(7, 3))",
        "p => if p.on and p.a > 2 { p.s + \"!\" } else { \"no\" }",
        "p => (p.P.at(0), p.P.at(-1), p.P.len(), p.s.len())",
        "p => p.P * 2",
        "p => -p.P",
        "p => ((0, 0), p.P) + ((1, 1),)",
        "p => p.s < \"z\" and p.a != 3.5",
        "p => calc.floor(p.b) + calc.ceil(p.b) + calc.abs(-p.a) + int(p.a / 2)",
        "p => calc.norm(p.a, 4)",
        "p => p.a / (p.b - 0.5)",
        "p => p.P.at(7)",
    ];
    srcs.iter()
        .map(|src| {
            let (e, _) =
                expr::compile_closure(&value(src), &[Role::Params], &params).unwrap_or_else(|m| panic!("{src}: {m}"));
            match expr::eval(&e, &env) {
                Ok(v) => json!({"src": src, "e": e.to_json(), "params": env_json, "expect": v.to_json()}),
                Err(_) => json!({"src": src, "e": e.to_json(), "params": env_json, "error": true}),
            }
        })
        .collect()
}

fn matching_cases() -> Vec<J> {
    let pairs = [
        ("a^2 + b^2 = c^2", "c^2 = a^2 + b^2"),
        ("(a + b)^2 = c^2 + 4 dot 1/2 a b", "a^2 + b^2 = c^2"),
        ("x + y", "x - y"),
        ("sum_(i=1)^n i^2", "n^2 + sum_(i=1)^(n-1) i^2"),
    ];
    let mut table = math::GlyphTable::new();
    pairs
        .iter()
        .map(|(a, b)| {
            let la = math::parse_svg(&common::world().render_math(a, false).unwrap(), &mut table).unwrap();
            let lb = math::parse_svg(&common::world().render_math(b, false).unwrap(), &mut table).unwrap();
            let plan = math::match_layouts(&la, &lb, &table);
            json!({"a": la.to_json(), "b": lb.to_json(), "plan": plan.to_json()})
        })
        .collect()
}

fn easing_cases() -> Vec<J> {
    let mut v = Vec::new();
    for name in helia_scene::ease::NAMES {
        for i in 0..=10 {
            let t = i as f64 / 10.0;
            v.push(json!([name, t, helia_scene::ease::apply(name, t)]));
        }
    }
    v
}

#[test]
fn runtime_tests_under_node() {
    let (Some(esb), Some(node)) = (esbuild(), node()) else {
        eprintln!("skipping: node or esbuild not available");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    // `HELIA_SCENE_JS_DIR=path` keeps the bundles and `scenes.json` for rerunning
    // `node base/assets/scene/tests/runtime.test.mjs path` (or profiling it).
    let keep = std::env::var_os("HELIA_SCENE_JS_DIR").map(std::path::PathBuf::from);
    if let Some(k) = &keep {
        std::fs::create_dir_all(k).unwrap();
    }
    let dir = keep.as_deref().unwrap_or(tmp.path());
    let src = workspace().join("base/assets/scene");
    for (name, out) in [("scene.ts", "scene.mjs"), ("slides.ts", "slides.mjs")] {
        let o = Command::new(&esb)
            .args(["--bundle", "--format=esm", "--target=es2020", "--log-level=warning"])
            .arg(src.join(name).as_str())
            .arg(format!("--outfile={}", dir.join(out).display()))
            .output()
            .unwrap();
        assert!(o.status.success(), "esbuild {name}: {}", String::from_utf8_lossy(&o.stderr));
    }
    let t0 = Instant::now();
    let perf = perf_scene();
    let compile_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let data = json!({
        "scenes": [
            scene_entry("reactive", &reactive(), Some(("a", V::Num(4.0)))),
            scene_entry("sample", &sample(), None),
            scene_entry("handle", &handle(), Some(("P", V::List(vec![V::Num(-1.5), V::Num(2.0)])))),
            scene_entry("tree", &tree_scene(), None),
        ],
        "exprs": expr_cases(),
        "easing": easing_cases(),
        "matching": matching_cases(),
        "perf": {"data": helia_scene::to_json(&perf)},
    });
    std::fs::write(dir.join("scenes.json"), data.to_string()).unwrap();
    let out = Command::new(node).arg(src.join("tests/runtime.test.mjs").as_str()).arg(dir).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("{stdout}");
    eprintln!("{}", String::from_utf8_lossy(&out.stderr));
    println!("PERF rust compile of the 500-object scene: {compile_ms:.1} ms");
    assert!(out.status.success(), "node tests failed:\n{stdout}");
}

/// Seeking and rendering the 500-object scene in Rust (the build-time side).
#[test]
fn rust_seek_performance() {
    let s = perf_scene();
    assert_eq!(s.objects.len(), 500);
    let r = timeline::resolve(&s, &s.default_env()).unwrap();
    let n = 200;
    let t0 = Instant::now();
    for i in 0..n {
        let _ = r.seek(s.duration() * (i as f64 / n as f64), None);
    }
    let seek = t0.elapsed().as_secs_f64() * 1000.0 / n as f64;
    let opts = svg::RenderOpts {
        target: helia_scene::Target::Html,
        data: None,
        id_prefix: "p-".into(),
        frame_label: "t".into(),
    };
    let t0 = Instant::now();
    for i in 0..20 {
        let f = r.seek(s.duration() * (i as f64 / 20.0), None);
        let _ = svg::render(&s, &f, &opts);
    }
    let frame = t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
    println!("PERF rust objects=500 tracks={} seek={seek:.3}ms seek+svg={frame:.3}ms", s.tracks.len());
    // Generous bound for debug builds on slow machines.
    assert!(seek < 50.0, "{seek}");
}
