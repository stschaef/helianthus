//! Programmatic animation scenes for helia (a manim in the project).
//!
//! `@base/scene` (helia code) builds a *scene value*: objects, inputs and a
//! list of steps of animations, with reactive attributes written as helia
//! closures. This crate compiles that value at build time:
//!
//! - [`expr`]: closures → a tiny safe expression language the client
//!   evaluates on every input change;
//! - [`model`]: objects, parameters, glyph layouts (typst math rendered
//!   in-process), tree/graph layouts, and a flat timeline of tracks;
//! - [`timeline`]: deterministic seeking;
//! - [`svg`]: SVG frames (the static HTML frame and the PDF image);
//! - [`math`]: typst SVG → glyph layouts, glyph matching for morphs.
//!
//! The in-process extern `helia-scene` (dispatched by `helia-extern`) calls
//! [`render_request`], which returns one SVG: the requested frame, plus
//! (for HTML) the compiled scene as JSON in `<metadata class="helia-scene-data">`
//! for the client runtime `base/scene/scene.ts`.

pub mod color;
pub mod ease;
pub mod expr;
pub mod layout;
pub mod math;
pub mod model;
pub mod svg;
pub mod timeline;

use helia_core::{StableHash, Value};
use serde_json::{Value as J, json};

pub use color::Target;
pub use model::{Scene, compile};

/// Version of the compiled JSON format (checked by the client).
pub const FORMAT: u32 = 1;

/// A compile error, reported on the calling entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneError(pub String);

impl std::fmt::Display for SceneError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Typst rendering, provided by the build (the persistent typst world).
pub trait Host {
    /// Typst math `src` as SVG (as `$src$`, or `$ src $` when `block`).
    fn math(&self, src: &str, block: bool) -> Result<String, String>;
    /// A typst document fragment as SVG.
    fn fragment(&self, src: &str) -> Result<String, String>;
}

/// Which frame to render.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FrameSel {
    /// The setup (end of step 0).
    Start,
    /// The end of the last step.
    End,
    /// The end of step `k`.
    Step(usize),
    /// An arbitrary time (seconds).
    Time(f64),
}

impl FrameSel {
    pub fn parse(v: Option<&Value>) -> FrameSel {
        match v {
            Some(Value::Str(s)) if &**s == "start" => FrameSel::Start,
            Some(Value::Int(i)) => FrameSel::Step((*i).max(0) as usize),
            Some(Value::Float(t)) => FrameSel::Time(*t),
            _ => FrameSel::End,
        }
    }
    fn label(self) -> String {
        match self {
            FrameSel::Start => "start".into(),
            FrameSel::End => "end".into(),
            FrameSel::Step(k) => format!("step-{k}"),
            FrameSel::Time(t) => format!("t-{t}"),
        }
    }
}

/// The frame at `sel` with the default input values.
pub fn frame(scene: &Scene, sel: FrameSel) -> Result<timeline::Frame, SceneError> {
    let r = timeline::resolve(scene, &scene.default_env()).map_err(SceneError)?;
    Ok(match sel {
        FrameSel::Start => r.seek_step(0),
        FrameSel::End => r.seek_step(scene.steps.len().saturating_sub(1)),
        FrameSel::Step(k) => r.seek_step(k),
        FrameSel::Time(t) => r.seek(t, None),
    })
}

/// The compiled scene as JSON for the client runtime.
pub fn to_json(scene: &Scene) -> J {
    let params: Vec<J> = scene
        .params
        .iter()
        .map(|p| {
            let mut o = json!({"name": p.name, "kind": p.kind, "value": p.value.to_json()});
            let m = o.as_object_mut().expect("object");
            if let Some(v) = p.min {
                m.insert("min".into(), expr::num_json(v));
            }
            if let Some(v) = p.max {
                m.insert("max".into(), expr::num_json(v));
            }
            if let Some(v) = p.step {
                m.insert("step".into(), expr::num_json(v));
            }
            if !p.options.is_empty() {
                m.insert("options".into(), J::Array(p.options.iter().map(expr::V::to_json).collect()));
            }
            if let Some(l) = &p.label {
                m.insert("label".into(), J::from(l.as_str()));
            }
            if let Some(s) = p.snap {
                m.insert("snap".into(), expr::num_json(s));
            }
            if let Some(b) = p.bounds {
                m.insert("bounds".into(), J::Array(b.iter().map(|x| expr::num_json(*x)).collect()));
            }
            o
        })
        .collect();
    let objects: Vec<J> = scene
        .objects
        .iter()
        .map(|o| {
            let attrs: serde_json::Map<String, J> = o.attrs.iter().map(|(k, v)| (k.clone(), v.to_json())).collect();
            let mut j = json!({"id": o.id, "k": o.kind.name(), "a": attrs});
            let m = j.as_object_mut().expect("object");
            if let Some(p) = o.parent {
                m.insert("p".into(), J::from(p));
            }
            if !o.children.is_empty() {
                m.insert("c".into(), J::from(o.children.clone()));
            }
            let e = &o.extra;
            if let Some(d) = &e.d {
                m.insert("d".into(), J::from(d.as_str()));
            }
            if let Some(p) = &e.plot {
                m.insert(
                    "plot".into(),
                    json!({"f": p.f.to_json(), "domain": [p.domain.0, p.domain.1], "samples": p.samples, "map": p.map.to_vec()}),
                );
            }
            if let Some(p) = &e.param {
                m.insert("param".into(), J::from(p.as_str()));
            }
            if let Some((a, b, plan)) = &e.morph {
                m.insert("morph".into(), json!({"a": a, "b": b, "plan": plan.as_ref().map(math::Plan::to_json)}));
            }
            if let Some(h) = e.head {
                m.insert("head".into(), expr::num_json(h));
            }
            if let Some(b) = e.bend {
                m.insert("bend".into(), expr::num_json(b));
            }
            if let Some(r) = &e.role {
                m.insert("role".into(), J::from(r.as_str()));
            }
            j
        })
        .collect();
    let tracks: Vec<J> = scene
        .tracks
        .iter()
        .map(|t| json!([t.o, t.a, t.t0, t.t1, t.from.to_json(), t.to.to_json(), t.ease, t.step]))
        .collect();
    json!({
        "v": FORMAT,
        "w": scene.width,
        "h": scene.height,
        "unit": scene.unit,
        "bg": scene.background,
        "title": scene.title,
        "params": params,
        "objects": objects,
        "tracks": tracks,
        "steps": scene.steps,
        "layouts": scene.layouts.iter().map(|(k, l)| (k.clone(), l.to_json())).collect::<serde_json::Map<_, _>>(),
        "glyphs": scene.glyphs,
    })
}

/// Id prefix for a scene's SVG glyph definitions.
pub fn id_prefix(spec: &Value) -> String {
    format!("fxs{}-", &spec.stable_hash().to_hex()[..8])
}

/// Compile and render: the `helia-scene` in-process extern.
///
/// Arguments: `spec` (the scene value), `frame` (`"start"`, `"end"`, a step
/// number, or a time as a float), `target` (`"html"` or `"pdf"`), `data`
/// (embed the compiled JSON for the client).
pub fn render_request(
    spec: &Value,
    frame_sel: Option<&Value>,
    target: Option<&Value>,
    data: bool,
    host: &dyn Host,
) -> Result<String, SceneError> {
    let scene = compile(spec, host)?;
    let sel = FrameSel::parse(frame_sel);
    let target = match target.and_then(Value::as_str) {
        Some("pdf") => Target::Pdf,
        _ => Target::Html,
    };
    let fr = frame(&scene, sel)?;
    let data = if data && target == Target::Html {
        let mut j = to_json(&scene);
        if !scene.warnings.is_empty() {
            j.as_object_mut().expect("object").insert("warnings".into(), J::from(scene.warnings.clone()));
        }
        Some(j.to_string())
    } else {
        None
    };
    let opts = svg::RenderOpts { target, data, id_prefix: id_prefix(spec), frame_label: sel.label() };
    Ok(svg::render(&scene, &fr, &opts))
}
