//! Deterministic timeline evaluation: resolve reactive attributes against
//! input values, then compute every object's attributes at a time `t`.
//!
//! Semantics (shared with the client runtime):
//! - an object's attribute starts at its base value;
//! - the tracks of an attribute are ordered by start time (then program
//!   order); at time `t` the last track with `t0 <= t` decides the value:
//!   `lerp(from, to, ease((t - t0) / (t1 - t0)))`, or `to` once `t >= t1`
//!   (instant tracks, `t0 == t1`, jump to `to`);
//! - `seek_step(k)` shows the state at the end of step `k`: the time is the
//!   step's end and tracks of later steps are ignored even if they start at
//!   that same instant.

use std::collections::{BTreeMap, HashMap};

use crate::expr::{self, Env, V};
use crate::model::{Kind, Obj, Scene};
use crate::{color, ease};

/// A track with resolved endpoint values.
#[derive(Clone, Debug)]
pub struct RTrack {
    pub o: usize,
    pub a: String,
    pub t0: f64,
    pub t1: f64,
    pub from: V,
    pub to: V,
    pub ease: String,
    pub step: usize,
}

/// A scene with every reactive attribute evaluated for one set of inputs.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub base: Vec<BTreeMap<String, V>>,
    pub tracks: Vec<RTrack>,
    /// Track indices per (object, attribute), sorted by start time.
    pub index: HashMap<(usize, String), Vec<usize>>,
    pub steps: Vec<f64>,
}

/// Attribute values of every object at one instant.
#[derive(Clone, Debug)]
pub struct Frame {
    pub vals: Vec<BTreeMap<String, V>>,
}

impl Frame {
    pub fn num(&self, o: usize, k: &str) -> f64 {
        self.vals.get(o).and_then(|m| m.get(k)).and_then(V::num).unwrap_or_else(|| default_num(k))
    }
    pub fn str(&self, o: usize, k: &str) -> &str {
        match self.vals.get(o).and_then(|m| m.get(k)) {
            Some(V::Str(s)) => s,
            _ => "",
        }
    }
    pub fn get(&self, o: usize, k: &str) -> Option<&V> {
        self.vals.get(o).and_then(|m| m.get(k))
    }
    /// Base attributes of every object with the given inputs.
    pub fn base(objs: &[Obj], env: &Env) -> Frame {
        Frame {
            vals: objs
                .iter()
                .map(|o| o.attrs.iter().filter_map(|(k, v)| v.resolve(env).ok().map(|v| (k.clone(), v))).collect())
                .collect(),
        }
    }
}

fn default_num(k: &str) -> f64 {
    match k {
        "scale" | "opacity" | "draw" | "vis" | "fo" => 1.0,
        _ => 0.0,
    }
}

/// Evaluate all reactive attributes with the inputs in `env`.
pub fn resolve(scene: &Scene, env: &Env) -> Result<Resolved, String> {
    let mut base = Vec::with_capacity(scene.objects.len());
    for o in &scene.objects {
        let mut m = BTreeMap::new();
        for (k, v) in &o.attrs {
            let val = v.resolve(env).map_err(|e| format!("{} `{k}`: {e}", o.id))?;
            m.insert(k.clone(), val);
        }
        if let Some(p) = &o.extra.plot {
            m.insert("segs".into(), plot_segments(p, env));
        }
        base.push(m);
    }
    let mut tracks = Vec::with_capacity(scene.tracks.len());
    for t in &scene.tracks {
        let who = &scene.objects[t.o].id;
        tracks.push(RTrack {
            o: t.o,
            a: t.a.clone(),
            t0: t.t0,
            t1: t.t1,
            from: t.from.resolve(env).map_err(|e| format!("{who} `{}`: {e}", t.a))?,
            to: t.to.resolve(env).map_err(|e| format!("{who} `{}`: {e}", t.a))?,
            ease: t.ease.clone(),
            step: t.step,
        });
    }
    let mut index: HashMap<(usize, String), Vec<usize>> = HashMap::new();
    for (i, t) in tracks.iter().enumerate() {
        index.entry((t.o, t.a.clone())).or_default().push(i);
    }
    Ok(Resolved { base, tracks, index, steps: scene.steps.clone() })
}

/// Sample a plotted function into polyline segments in scene coordinates
/// (breaking at non-finite values and where the curve leaves the y range).
pub fn plot_segments(p: &crate::model::PlotSpec, env: &Env) -> V {
    let mut env = env.clone();
    let mut segs: Vec<V> = Vec::new();
    let mut cur: Vec<V> = Vec::new();
    let (y0, y1) = (p.map[2], p.map[3]);
    let span = (y1 - y0).abs();
    for i in 0..p.samples {
        let u = p.domain.0 + (p.domain.1 - p.domain.0) * i as f64 / (p.samples - 1) as f64;
        env.vars.insert("x".into(), V::Num(u));
        let v = expr::eval(&p.f, &env).ok().and_then(|v| v.num());
        match v {
            Some(v) if v.is_finite() && v >= y0 - span * 0.05 && v <= y1 + span * 0.05 => {
                let (x, y) = crate::model::plot_map(&p.map, u, v.clamp(y0 - span * 0.05, y1 + span * 0.05));
                cur.push(V::List(vec![V::Num(r4(x)), V::Num(r4(y))]));
            }
            _ => {
                if cur.len() > 1 {
                    segs.push(V::List(std::mem::take(&mut cur)));
                } else {
                    cur.clear();
                }
            }
        }
    }
    if cur.len() > 1 {
        segs.push(V::List(cur));
    }
    V::List(segs)
}

fn r4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

/// Interpolate an attribute value.
pub fn lerp(a: &V, b: &V, k: f64) -> V {
    if k <= 0.0 {
        return a.clone();
    }
    if k >= 1.0 && k.fract() == 0.0 {
        return b.clone();
    }
    match (a, b) {
        (V::Num(x), V::Num(y)) => V::Num(x + (y - x) * k),
        (V::List(x), V::List(y)) if x.len() == y.len() => {
            V::List(x.iter().zip(y).map(|(p, q)| lerp(p, q, k)).collect())
        }
        (V::Str(x), V::Str(y)) => match color::lerp(x, y, k) {
            Some(c) => V::Str(c),
            None => {
                if k >= 1.0 {
                    b.clone()
                } else {
                    a.clone()
                }
            }
        },
        _ => {
            if k >= 1.0 {
                b.clone()
            } else {
                a.clone()
            }
        }
    }
}

impl Resolved {
    /// Attributes of every object at time `t`, ignoring tracks of steps
    /// after `max_step`.
    pub fn seek(&self, t: f64, max_step: Option<usize>) -> Frame {
        let mut vals = self.base.clone();
        for ((o, a), idx) in &self.index {
            // Last track (by start time) with t0 <= t and an allowed step.
            let mut hi = idx.partition_point(|&i| self.tracks[i].t0 <= t);
            while hi > 0 {
                let tr = &self.tracks[idx[hi - 1]];
                if max_step.is_some_and(|m| tr.step > m) {
                    hi -= 1;
                    continue;
                }
                break;
            }
            if hi == 0 {
                continue;
            }
            let tr = &self.tracks[idx[hi - 1]];
            let v = if t >= tr.t1 {
                if ease::returns(&tr.ease) { tr.from.clone() } else { tr.to.clone() }
            } else {
                let k = ease::apply(&tr.ease, (t - tr.t0) / (tr.t1 - tr.t0));
                lerp(&tr.from, &tr.to, k)
            };
            vals[*o].insert(a.clone(), v);
        }
        Frame { vals }
    }

    /// State at the end of step `k` (0 = setup only).
    pub fn seek_step(&self, k: usize) -> Frame {
        let k = k.min(self.steps.len().saturating_sub(1));
        self.seek(self.steps.get(k).copied().unwrap_or(0.0), Some(k))
    }

    pub fn duration(&self) -> f64 {
        self.steps.last().copied().unwrap_or(0.0)
    }
}

/// Is object `o` visible (it and all its ancestors)?
pub fn visible(scene: &Scene, f: &Frame, o: usize) -> bool {
    let mut cur = Some(o);
    while let Some(i) = cur {
        if f.num(i, "vis") < 0.5 {
            return false;
        }
        cur = scene.objects[i].parent;
    }
    true
}

/// Kind check helper for renderers.
pub fn is_shape(k: Kind) -> bool {
    matches!(
        k,
        Kind::Circle | Kind::Rect | Kind::Line | Kind::Arrow | Kind::Polygon | Kind::Path | Kind::Dot | Kind::Plot
    )
}
