//! From the scene value built by `@base/scene` to a compiled scene:
//! normalized objects, parameters, a flat timeline of tracks, and glyph
//! layouts for math, text and code.
//!
//! The helia side represents everything as dictionaries with a marker key:
//! objects `(scene-obj: "circle", ..)`, animations `(scene-anim: "create",
//! ..)`, inputs `(scene-param: "slider", ..)`, parts `(scene-part: "node",
//! of: obj, key: ..)`, tree nodes `(scene-node: true, ..)`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use helia_core::{Content, Inline, StableHash, Value};

use crate::expr::{self, Env, Expr, Role, Ty, V};
use crate::math::{self, GlyphTable, Layout};
use crate::{Host, SceneError, color, ease};

type R<T> = Result<T, SceneError>;

fn err<T>(m: impl Into<String>) -> R<T> {
    Err(SceneError(m.into()))
}

/// An attribute value: a constant or a reactive expression over inputs.
#[derive(Clone, Debug, PartialEq)]
pub enum Av {
    C(V),
    E(Expr),
}

impl Av {
    pub fn num(n: f64) -> Av {
        Av::C(V::Num(n))
    }
    pub fn str(s: &str) -> Av {
        Av::C(V::Str(s.to_string()))
    }
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Av::C(v) => v.to_json(),
            Av::E(e) => serde_json::json!({"e": e.to_json()}),
        }
    }
    pub fn resolve(&self, env: &Env) -> Result<V, String> {
        match self {
            Av::C(v) => Ok(v.clone()),
            Av::E(e) => expr::eval(e, env),
        }
    }
    fn expr(&self) -> Expr {
        match self {
            Av::C(v) => Expr::from_const(v),
            Av::E(e) => e.clone(),
        }
    }
    fn from_expr(e: Expr) -> Av {
        let e = expr::fold(e);
        match e.as_const() {
            Some(v) => Av::C(v),
            None => Av::E(e),
        }
    }
}

fn av_bin(op: expr::Op, a: &Av, b: &Av) -> Av {
    Av::from_expr(Expr::Bin(op, Box::new(a.expr()), Box::new(b.expr())))
}

fn av_at(a: &Av, i: usize) -> Av {
    Av::from_expr(Expr::At(Box::new(a.expr()), Box::new(Expr::Num(i as f64))))
}

/// Object kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Circle,
    Rect,
    Line,
    Arrow,
    Polygon,
    Path,
    Dot,
    /// Plain text (rendered by typst as upright text).
    Text,
    /// Typst math.
    Tex,
    /// A pre-split glyph run (code lines and tokens): `src` is a layout key.
    Glyphs,
    Group,
    Plot,
    Handle,
    Morph,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Circle => "circle",
            Kind::Rect => "rect",
            Kind::Line => "line",
            Kind::Arrow => "arrow",
            Kind::Polygon => "polygon",
            Kind::Path => "path",
            Kind::Dot => "dot",
            Kind::Text => "text",
            Kind::Tex => "tex",
            Kind::Glyphs => "glyphs",
            Kind::Group => "group",
            Kind::Plot => "plot",
            Kind::Handle => "handle",
            Kind::Morph => "morph",
        }
    }
    pub fn is_glyphs(self) -> bool {
        matches!(self, Kind::Text | Kind::Tex | Kind::Glyphs)
    }
}

/// Kind-specific static data.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Extra {
    /// `path`: SVG path data in scene units, y up.
    pub d: Option<String>,
    /// `plot`: the function (of `x`, maybe of inputs), domain, samples, and
    /// the data-to-scene mapping `[x0, x1, y0, y1, cx, cy, w, h]`.
    pub plot: Option<PlotSpec>,
    /// `handle`: the input it edits.
    pub param: Option<String>,
    /// `morph`: source and target objects, and a glyph plan when both are
    /// static glyph runs.
    pub morph: Option<(usize, usize, Option<math::Plan>)>,
    /// `arrow`: head size.
    pub head: Option<f64>,
    /// `arrow`: how far the control points sit off the chord (0: straight).
    pub bend: Option<f64>,
    /// A semantic role for the client (`tree-node`, `rule`, `edge`, ...).
    pub role: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlotSpec {
    pub f: Expr,
    pub domain: (f64, f64),
    pub samples: usize,
    pub map: [f64; 8],
}

#[derive(Clone, Debug)]
pub struct Obj {
    pub id: String,
    pub kind: Kind,
    pub attrs: BTreeMap<String, Av>,
    pub children: Vec<usize>,
    pub parent: Option<usize>,
    pub extra: Extra,
}

/// An input of the scene.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub kind: String,
    pub value: V,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
    pub options: Vec<V>,
    pub label: Option<String>,
    /// Handles: grid spacing and bounds `[x0, y0, x1, y1]`.
    pub snap: Option<f64>,
    pub bounds: Option<[f64; 4]>,
}

impl Param {
    pub fn ty(&self) -> Ty {
        match self.kind.as_str() {
            "toggle" => Ty::Bool,
            "text" => Ty::Str,
            "select" => self.value.ty(),
            "handle" => Ty::point(),
            _ => Ty::Num,
        }
    }
    /// The finite set of values this input can take, if small.
    pub fn domain(&self, cap: usize) -> Option<Vec<V>> {
        match self.kind.as_str() {
            "toggle" => Some(vec![V::Bool(false), V::Bool(true)]),
            "select" => Some(self.options.clone()),
            "slider" | "number" => {
                let (lo, hi, st) = (self.min?, self.max?, self.step?);
                if st <= 0.0 || hi < lo {
                    return None;
                }
                let n = ((hi - lo) / st + 1e-9).floor() as usize + 1;
                if n > cap {
                    return None;
                }
                Some((0..n).map(|i| V::Num(round_step(lo + st * i as f64, st))).collect())
            }
            "handle" => {
                let s = self.snap?;
                let b = self.bounds?;
                let nx = ((b[2] - b[0]) / s + 1e-9).floor() as usize + 1;
                let ny = ((b[3] - b[1]) / s + 1e-9).floor() as usize + 1;
                if nx * ny > cap {
                    return None;
                }
                let mut v = Vec::new();
                for i in 0..nx {
                    for j in 0..ny {
                        v.push(V::List(vec![
                            V::Num(round_step(b[0] + s * i as f64, s)),
                            V::Num(round_step(b[1] + s * j as f64, s)),
                        ]));
                    }
                }
                Some(v)
            }
            _ => None,
        }
    }
}

/// Round to the step's decimal precision so enumerated values print the
/// way the client computes them (`1 + 0.1 * 3` is `1.3`, not
/// `1.3000000000000003`).
pub fn round_step(x: f64, step: f64) -> f64 {
    let mut d = 0;
    let mut s = step;
    while (s - s.round()).abs() > 1e-9 && d < 10 {
        s *= 10.0;
        d += 1;
    }
    let m = 10f64.powi(d);
    (x * m).round() / m
}

/// One animated attribute change.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub o: usize,
    pub a: String,
    pub t0: f64,
    pub t1: f64,
    pub from: Av,
    pub to: Av,
    pub ease: String,
    pub step: usize,
}

/// A compiled scene.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    pub width: f64,
    pub height: f64,
    pub unit: f64,
    pub background: Option<String>,
    pub title: Option<String>,
    pub params: Vec<Param>,
    pub objects: Vec<Obj>,
    pub tracks: Vec<Track>,
    /// Step boundaries: `steps[0] = 0`, step `k` spans `steps[k-1]..steps[k]`.
    pub steps: Vec<f64>,
    pub layouts: BTreeMap<String, Layout>,
    pub glyphs: GlyphTable,
    /// Layout keys of reactive text that could not be pre-rendered.
    pub warnings: Vec<String>,
}

impl Scene {
    pub fn duration(&self) -> f64 {
        self.steps.last().copied().unwrap_or(0.0)
    }
    pub fn param_types(&self) -> BTreeMap<String, Ty> {
        self.params.iter().map(|p| (p.name.clone(), p.ty())).collect()
    }
    pub fn default_env(&self) -> Env {
        Env { params: self.params.iter().map(|p| (p.name.clone(), p.value.clone())).collect(), vars: HashMap::new() }
    }
}

/// Layout key of a glyph object's source.
pub fn layout_key(kind: Kind, src: &str) -> String {
    match kind {
        Kind::Tex => format!("${src}"),
        Kind::Text => format!("\"{src}"),
        _ => src.to_string(),
    }
}

// ------------------------------------------------------------------ builder

const INTRODUCING: &[&str] = &["add", "create", "fade-in", "write", "grow"];

struct Builder<'h> {
    host: &'h dyn Host,
    params: BTreeMap<String, Ty>,
    param_list: Vec<Param>,
    objs: Vec<Obj>,
    by_id: HashMap<String, usize>,
    /// Current (simulated) attribute values.
    cur: Vec<BTreeMap<String, Av>>,
    tracks: Vec<Track>,
    step: usize,
    layouts: BTreeMap<String, Layout>,
    glyphs: GlyphTable,
    failed_layouts: HashSet<String>,
    introduced: HashSet<usize>,
    morphs: usize,
    warnings: Vec<String>,
    /// Label size of tree and graph nodes being built.
    node_size: f64,
}

fn dict_get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    match v {
        Value::Dict(d) => d.get(k),
        _ => None,
    }
}

fn marker<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    dict_get(v, k).and_then(Value::as_str)
}

fn is_obj(v: &Value) -> bool {
    marker(v, "scene-obj").is_some()
}

fn num_of(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn point_of(v: &Value) -> Option<(f64, f64)> {
    match v {
        Value::Array(a) if a.len() == 2 => Some((num_of(&a[0])?, num_of(&a[1])?)),
        _ => None,
    }
}

/// The math source of content (`$a^2$`), or its plain text.
pub fn content_src(c: &Content) -> (bool, String) {
    let is = match c {
        Content::Inline(v) => v.as_slice(),
        Content::Block(b) => {
            if let [helia_core::Block::Math { src }] = b.as_slice() {
                return (true, src.to_string());
            }
            if let [helia_core::Block::Paragraph(v)] = b.as_slice() {
                v.as_slice()
            } else {
                return (false, c.plain_text());
            }
        }
    };
    match is {
        [Inline::Math { src }] => (true, src.to_string()),
        _ => match mixed_math_src(is) {
            Some(s) => (true, s),
            None => (false, c.plain_text()),
        },
    }
}

/// Text mixed with inline math (`[$->$I]`) as one typst math source, with
/// the text parts quoted (`-> "I"`). `None` unless there is some math and
/// everything else is plain text.
fn mixed_math_src(is: &[Inline]) -> Option<String> {
    let mut out = String::new();
    let mut any_math = false;
    for i in is {
        match i {
            Inline::Text(t) => {
                if !t.is_empty() {
                    out.push_str(&math::text_math_src(t));
                    out.push(' ');
                }
            }
            Inline::Math { src } => {
                any_math = true;
                out.push_str(src);
                out.push(' ');
            }
            _ => return None,
        }
    }
    if any_math { Some(out.trim_end().to_string()) } else { None }
}

/// Allowed keys per object kind (besides the common ones).
fn kind_keys(kind: &str) -> &'static [&'static str] {
    match kind {
        "circle" => &["r"],
        "rect" => &["w", "h", "radius"],
        "line" | "arrow" => &["from", "to", "head", "bend"],
        "polygon" => &["points"],
        "path" => &["d"],
        "dot" => &["r"],
        "text" | "tex" => &["body", "size"],
        "group" => &["children"],
        "code" => &["src", "lang", "size"],
        "axes" => &["x", "y", "width", "height", "ticks", "labels", "tip"],
        "plot" => &["f", "axes", "domain", "samples"],
        "tree" => &["root", "direction", "level-gap", "sibling-gap", "style", "node-size", "edge-stroke"],
        "graph" => &["nodes", "edges", "layout", "positions", "directed", "width", "height", "node-size"],
        _ => &[],
    }
}

const COMMON: &[&str] = &[
    "scene-obj",
    "id",
    "at",
    "rotate",
    "scale",
    "opacity",
    "fill",
    "stroke",
    "stroke-width",
    "fill-opacity",
    "dash",
    "z",
];

impl<'h> Builder<'h> {
    fn new(host: &'h dyn Host, params: Vec<Param>) -> Self {
        let pt = params.iter().map(|p| (p.name.clone(), p.ty())).collect();
        Builder {
            host,
            params: pt,
            param_list: params,
            objs: Vec::new(),
            by_id: HashMap::new(),
            cur: Vec::new(),
            tracks: Vec::new(),
            step: 0,
            layouts: BTreeMap::new(),
            glyphs: GlyphTable::new(),
            failed_layouts: HashSet::new(),
            introduced: HashSet::new(),
            morphs: 0,
            warnings: Vec::new(),
            node_size: 0.4,
        }
    }

    // -------------------------------------------------------------- values

    fn reactive(&self, v: &Value, roles: &[Role], want: &Ty, what: &str) -> R<Av> {
        let (e, t) = expr::compile_closure(v, roles, &self.params).map_err(|m| SceneError(format!("{what}: {m}")))?;
        if !t.compatible_with(want) {
            return err(format!("{what}: expected a {}, the expression gives a {}", want.name(), t.name()));
        }
        Ok(Av::from_expr(e))
    }

    fn num(&self, v: &Value, what: &str) -> R<Av> {
        if let Some(n) = num_of(v) {
            return Ok(Av::num(n));
        }
        if expr::is_closure(v) {
            return self.reactive(v, &[Role::Params], &Ty::Num, what);
        }
        err(format!("{what}: expected a number or a function `p => ...`, found {}", v.type_tag().name()))
    }

    fn point(&self, v: &Value, what: &str) -> R<(Av, Av)> {
        match v {
            Value::Array(a) if a.len() == 2 => Ok((self.num(&a[0], what)?, self.num(&a[1], what)?)),
            v if expr::is_closure(v) => {
                let p = self.reactive(v, &[Role::Params], &Ty::point(), what)?;
                Ok((av_at(&p, 0), av_at(&p, 1)))
            }
            _ => err(format!("{what}: expected a point `(x, y)` or a function `p => (x, y)`")),
        }
    }

    fn points(&self, v: &Value, what: &str) -> R<Av> {
        match v {
            Value::Array(a) => {
                let mut consts = Vec::new();
                let mut exprs = Vec::new();
                let mut all_const = true;
                for p in a.iter() {
                    let (x, y) = self.point(p, what)?;
                    match (&x, &y) {
                        (Av::C(cx), Av::C(cy)) => consts.push(V::List(vec![cx.clone(), cy.clone()])),
                        _ => all_const = false,
                    }
                    exprs.push(Expr::List(vec![x.expr(), y.expr()]));
                }
                Ok(if all_const { Av::C(V::List(consts)) } else { Av::from_expr(Expr::List(exprs)) })
            }
            v if expr::is_closure(v) => self.reactive(v, &[Role::Params], &Ty::List(Box::new(Ty::point())), what),
            _ => err(format!("{what}: expected an array of points")),
        }
    }

    fn color(&self, v: &Value, what: &str) -> R<Av> {
        match v {
            Value::None => Ok(Av::str("none")),
            Value::Str(s) => {
                if !color::valid(s) {
                    return err(format!(
                        "{what}: unknown color {s:?} (use #rrggbb or one of {})",
                        color::PALETTE.iter().map(|p| p.0).collect::<Vec<_>>().join(", ")
                    ));
                }
                Ok(Av::str(s))
            }
            v if expr::is_closure(v) => self.reactive(v, &[Role::Params], &Ty::Str, what),
            _ => err(format!("{what}: expected a color name, #rrggbb or none")),
        }
    }

    fn string(&self, v: &Value, what: &str) -> R<(Av, bool)> {
        match v {
            Value::Str(s) => Ok((Av::str(s), false)),
            Value::Content(c) => {
                let (math, s) = content_src(c);
                Ok((Av::str(&s), math))
            }
            Value::Int(_) | Value::Float(_) => Ok((Av::str(&expr::fmt_num(num_of(v).expect("number"))), false)),
            v if expr::is_closure(v) => Ok((self.reactive(v, &[Role::Params], &Ty::Str, what)?, false)),
            _ => err(format!("{what}: expected a string, content or a function `p => \"...\"`")),
        }
    }

    // -------------------------------------------------------------- layouts

    fn layout(&mut self, kind: Kind, src: &str) -> Option<Layout> {
        let key = layout_key(kind, src);
        if let Some(l) = self.layouts.get(&key) {
            return Some(l.clone());
        }
        if self.failed_layouts.contains(&key) {
            return None;
        }
        let svg = match kind {
            Kind::Tex => self.host.math(src, false),
            Kind::Text => self.host.math(&math::text_math_src(src), false),
            _ => return None,
        };
        match svg.and_then(|s| math::parse_svg(&s, &mut self.glyphs)) {
            Ok(l) => {
                self.layouts.insert(key, l.clone());
                Some(l)
            }
            Err(m) => {
                self.warnings.push(format!("{} {src:?}: {m}", kind.name()));
                self.failed_layouts.insert(key);
                None
            }
        }
    }

    /// Pre-render every value a reactive text source can take, when the
    /// inputs it reads have small finite domains.
    fn enumerate(&mut self, kind: Kind, e: &Expr) {
        let mut ps = Vec::new();
        e.params(&mut ps);
        let mut domains = Vec::new();
        let mut total = 1usize;
        for p in &ps {
            let Some(param) = self.param_list.iter().find(|x| &x.name == p) else { return };
            match param.domain(400) {
                Some(d) => {
                    total = total.saturating_mul(d.len());
                    domains.push((p.clone(), d));
                }
                None => {
                    self.warnings.push(format!(
                        "reactive {} depends on input `{p}`, which has no small finite domain; \
                         the client shows its source text (give sliders a `step`, handles a `snap` and `bounds`)",
                        kind.name()
                    ));
                    return;
                }
            }
        }
        if total > 600 {
            self.warnings.push(format!("reactive {}: {total} combinations of inputs; not pre-rendered", kind.name()));
            return;
        }
        let mut env = Env {
            params: self.param_list.iter().map(|p| (p.name.clone(), p.value.clone())).collect(),
            ..Default::default()
        };
        let mut idx = vec![0usize; domains.len()];
        loop {
            for (k, (name, d)) in domains.iter().enumerate() {
                env.params.insert(name.clone(), d[idx[k]].clone());
            }
            if let Ok(V::Str(s)) = expr::eval(e, &env) {
                self.layout(kind, &s);
            }
            // Next combination.
            let mut k = 0;
            loop {
                if k == idx.len() {
                    return;
                }
                idx[k] += 1;
                if idx[k] < domains[k].1.len() {
                    break;
                }
                idx[k] = 0;
                k += 1;
            }
            if domains.is_empty() {
                return;
            }
        }
    }

    // -------------------------------------------------------------- objects

    fn new_obj(&mut self, id: String, kind: Kind, parent: Option<usize>) -> R<usize> {
        if self.by_id.contains_key(&id) {
            return err(format!("two different objects have the id {id:?}"));
        }
        let i = self.objs.len();
        let mut attrs = BTreeMap::new();
        for (k, v) in
            [("x", 0.0), ("y", 0.0), ("rot", 0.0), ("scale", 1.0), ("opacity", 1.0), ("draw", 1.0), ("hl", 0.0)]
        {
            attrs.insert(k.to_string(), Av::num(v));
        }
        attrs.insert("vis".into(), Av::num(if parent.is_some() { 1.0 } else { 0.0 }));
        self.objs.push(Obj { id: id.clone(), kind, attrs, children: vec![], parent, extra: Extra::default() });
        self.by_id.insert(id, i);
        if let Some(p) = parent {
            self.objs[p].children.push(i);
        }
        Ok(i)
    }

    fn set(&mut self, i: usize, k: &str, v: Av) {
        self.objs[i].attrs.insert(k.to_string(), v);
    }

    fn auto_id(v: &Value, parent: Option<&str>, index: usize) -> String {
        match parent {
            Some(p) => format!("{p}/{index}"),
            None => format!("o{}", &v.stable_hash().to_hex()[..10]),
        }
    }

    /// Register an object value (and its children); returns its index.
    fn register(&mut self, v: &Value, parent: Option<usize>, index: usize) -> R<usize> {
        let explicit = match dict_get(v, "id") {
            Some(Value::Str(s)) => Some(s.to_string()),
            Some(Value::Int(i)) => Some(i.to_string()),
            _ => None,
        };
        let pid = parent.map(|p| self.objs[p].id.clone());
        let id = explicit.clone().unwrap_or_else(|| Self::auto_id(v, pid.as_deref(), index));
        if parent.is_none()
            && let Some(&i) = self.by_id.get(&id)
        {
            return Ok(i);
        }
        let Some(kind_s) = marker(v, "scene-obj") else {
            return err(format!("expected a scene object, found {}", short(v)));
        };
        let kind_s = kind_s.to_string();
        let Value::Dict(d) = v else { unreachable!() };
        let allowed = kind_keys(&kind_s);
        for k in d.keys() {
            if !COMMON.contains(&&**k) && !allowed.contains(&&**k) {
                return err(format!(
                    "{kind_s}: unknown attribute `{k}` (allowed: {})",
                    COMMON[1..].iter().chain(allowed.iter()).copied().collect::<Vec<_>>().join(", ")
                ));
            }
        }
        let what = |k: &str| format!("{kind_s} `{k}`");
        let kind = match kind_s.as_str() {
            "circle" => Kind::Circle,
            "rect" => Kind::Rect,
            "line" => Kind::Line,
            "arrow" => Kind::Arrow,
            "polygon" => Kind::Polygon,
            "path" => Kind::Path,
            "dot" => Kind::Dot,
            "text" => Kind::Text,
            "tex" => Kind::Tex,
            "group" | "code" | "axes" | "tree" | "graph" => Kind::Group,
            "plot" => Kind::Plot,
            other => return err(format!("unknown scene object `{other}`")),
        };
        let i = self.new_obj(id.clone(), kind, parent)?;
        // Defaults.
        let (fill, stroke) = match kind {
            Kind::Dot | Kind::Text | Kind::Tex => ("fg", "none"),
            _ => ("none", "fg"),
        };
        self.set(i, "fill", Av::str(fill));
        self.set(i, "stroke", Av::str(stroke));
        self.set(i, "sw", Av::num(0.04));
        self.set(i, "fo", Av::num(1.0));
        self.set(i, "z", Av::num(0.0));
        self.set(i, "hlc", Av::str("yellow"));
        // Common attributes.
        if let Some(at) = d.get("at") {
            let (x, y) = self.point(at, &what("at"))?;
            self.set(i, "x", x);
            self.set(i, "y", y);
        }
        for (key, attr) in [
            ("rotate", "rot"),
            ("scale", "scale"),
            ("opacity", "opacity"),
            ("stroke-width", "sw"),
            ("fill-opacity", "fo"),
            ("z", "z"),
        ] {
            if let Some(x) = d.get(key) {
                let a = self.num(x, &what(key))?;
                self.set(i, attr, a);
            }
        }
        for key in ["fill", "stroke"] {
            if let Some(x) = d.get(key) {
                let a = self.color(x, &what(key))?;
                self.set(i, key, a);
            }
        }
        if let Some(x) = d.get("dash") {
            let a = match x {
                Value::Bool(true) => Av::num(0.12),
                Value::Bool(false) | Value::None => Av::num(0.0),
                other => self.num(other, &what("dash"))?,
            };
            self.set(i, "dash", a);
        }
        // Kind attributes.
        match kind_s.as_str() {
            "circle" | "dot" => {
                let dflt = if kind == Kind::Dot { 0.08 } else { 1.0 };
                let r = match d.get("r") {
                    Some(x) => self.num(x, &what("r"))?,
                    None => Av::num(dflt),
                };
                self.set(i, "r", r);
            }
            "rect" => {
                for (k, a, dflt) in [("w", "w", 1.0), ("h", "h", 1.0), ("radius", "rx", 0.0)] {
                    let v = match d.get(k) {
                        Some(x) => self.num(x, &what(k))?,
                        None => Av::num(dflt),
                    };
                    self.set(i, a, v);
                }
            }
            "line" | "arrow" => {
                let (ax, ay) =
                    self.point(d.get("from").unwrap_or(&Value::array([Value::Int(0), Value::Int(0)])), &what("from"))?;
                let (bx, by) =
                    self.point(d.get("to").unwrap_or(&Value::array([Value::Int(1), Value::Int(0)])), &what("to"))?;
                self.set(i, "a", pair(ax, ay));
                self.set(i, "b", pair(bx, by));
                if kind == Kind::Arrow {
                    self.objs[i].extra.head = Some(d.get("head").and_then(num_of).unwrap_or(0.18));
                    let bend = d.get("bend").and_then(num_of).unwrap_or(0.0);
                    if bend != 0.0 {
                        self.objs[i].extra.bend = Some(bend);
                    }
                }
            }
            "polygon" => {
                let pts = self.points(d.get("points").unwrap_or(&Value::array([])), &what("points"))?;
                self.set(i, "pts", pts);
            }
            "path" => {
                let Some(Value::Str(s)) = d.get("d") else { return err("path: `d` must be a string of SVG path data") };
                self.objs[i].extra.d = Some(s.to_string());
            }
            "text" | "tex" => {
                let body = d.get("body").cloned().unwrap_or(Value::str(""));
                let (src, is_math) = self.string(&body, &what("body"))?;
                // Content that is math makes a `tex`, even from `text(..)`.
                let kind = if is_math || kind == Kind::Tex { Kind::Tex } else { Kind::Text };
                self.objs[i].kind = kind;
                match &src {
                    Av::C(V::Str(s)) => {
                        let s = s.clone();
                        self.layout(kind, &s);
                    }
                    Av::E(e) => {
                        let e = e.clone();
                        self.enumerate(kind, &e);
                    }
                    _ => {}
                }
                self.set(i, "src", src);
                let size = match d.get("size") {
                    Some(x) => self.num(x, &what("size"))?,
                    None => Av::num(0.5),
                };
                self.set(i, "size", size);
            }
            "group" => {
                if let Some(Value::Array(ch)) = d.get("children") {
                    for (k, c) in ch.iter().enumerate() {
                        self.register(c, Some(i), k)?;
                    }
                }
            }
            "code" => self.code(i, d)?,
            "axes" => self.axes(i, d)?,
            "plot" => self.plot(i, d)?,
            "tree" => self.tree(i, d)?,
            "graph" => self.graph(i, d)?,
            _ => {}
        }
        self.cur_sync(i);
        Ok(i)
    }

    fn cur_sync(&mut self, i: usize) {
        while self.cur.len() < self.objs.len() {
            let k = self.cur.len();
            self.cur.push(self.objs[k].attrs.clone());
        }
        self.cur[i] = self.objs[i].attrs.clone();
        for c in self.objs[i].children.clone() {
            self.cur_sync(c);
        }
    }

    // -------------------------------------------------------------- composite objects

    fn code(&mut self, i: usize, d: &helia_core::Dict) -> R<()> {
        let src = match d.get("src") {
            Some(Value::Str(s)) => s.to_string(),
            Some(Value::Content(c)) => c.plain_text(),
            _ => return err("code: `src` must be a string or a raw block"),
        };
        let lang = d.get("lang").and_then(Value::as_str).map(str::to_string);
        let size = d.get("size").and_then(num_of).unwrap_or(0.3);
        let tsrc = math::code_src(&src, lang.as_deref());
        let svg = self.host.fragment(&tsrc).map_err(|m| SceneError(format!("code: {m}")))?;
        let full = math::parse_svg(&svg, &mut self.glyphs).map_err(SceneError)?;
        let lines = math::split_code(&full);
        let k = size / 10.0;
        let id = self.objs[i].id.clone();
        let (fw, fh) = (full.w, full.h);
        for (li, toks) in lines.iter().enumerate() {
            let line = self.new_obj(format!("{id}/line/{}", li + 1), Kind::Group, Some(i))?;
            self.objs[line].extra.role = Some("code-line".into());
            for (ti, tok) in toks.iter().enumerate() {
                let (sub, x0, y0) = math::sub_layout(&full, tok, &self.glyphs, 10.0);
                let key = format!("#{id}/{}/{}", li + 1, ti + 1);
                let t = self.new_obj(format!("{id}/token/{}/{}", li + 1, ti + 1), Kind::Glyphs, Some(line))?;
                // Center of the token relative to the code block's center, y up.
                let cx = (x0 + sub.w / 2.0 - fw / 2.0) * k;
                let cy = -(y0 + sub.h / 2.0 - fh / 2.0) * k;
                self.set(t, "x", Av::num(r4(cx)));
                self.set(t, "y", Av::num(r4(cy)));
                self.set(t, "src", Av::str(&key));
                self.set(t, "size", Av::num(size));
                self.set(t, "fill", Av::str("fg"));
                self.set(t, "stroke", Av::str("none"));
                self.set(t, "sw", Av::num(0.0));
                self.set(t, "fo", Av::num(1.0));
                self.set(t, "hlc", Av::str("yellow"));
                self.set(t, "z", Av::num(0.0));
                self.layouts.insert(key, sub);
            }
            self.style_group(line);
        }
        self.objs[i].extra.role = Some("code".into());
        Ok(())
    }

    fn style_group(&mut self, g: usize) {
        for (k, v) in [("fill", "none"), ("stroke", "fg"), ("hlc", "yellow")] {
            self.set(g, k, Av::str(v));
        }
        for (k, v) in [("sw", 0.04), ("fo", 1.0), ("z", 0.0)] {
            self.set(g, k, Av::num(v));
        }
    }

    /// Child helper: a fully-defaulted child object.
    fn child(&mut self, parent: usize, name: &str, kind: Kind) -> R<usize> {
        let id = format!("{}/{name}", self.objs[parent].id);
        let c = self.new_obj(id, kind, Some(parent))?;
        let (fill, stroke) = match kind {
            Kind::Dot | Kind::Text | Kind::Tex => ("fg", "none"),
            _ => ("none", "fg"),
        };
        self.set(c, "fill", Av::str(fill));
        self.set(c, "stroke", Av::str(stroke));
        self.set(c, "sw", Av::num(0.03));
        self.set(c, "fo", Av::num(1.0));
        self.set(c, "z", Av::num(0.0));
        self.set(c, "hlc", Av::str("yellow"));
        Ok(c)
    }

    fn axes(&mut self, i: usize, d: &helia_core::Dict) -> R<()> {
        let xr = d.get("x").and_then(point_of).unwrap_or((-4.0, 4.0));
        let yr = d.get("y").and_then(point_of).unwrap_or((-3.0, 3.0));
        let w = d.get("width").and_then(num_of).unwrap_or(6.0);
        let h = d.get("height").and_then(num_of).unwrap_or(4.0);
        let ticks = match d.get("ticks") {
            Some(v) => point_of(v).or_else(|| num_of(v).map(|t| (t, t))).unwrap_or((1.0, 1.0)),
            None => (1.0, 1.0),
        };
        let labels = !matches!(d.get("labels"), Some(Value::Bool(false)));
        let map = axes_map(xr, yr, w, h);
        // Axis lines through the origin (clamped into range).
        let ox = 0f64.clamp(xr.0, xr.1);
        let oy = 0f64.clamp(yr.0, yr.1);
        let (x0, y0) = data_to_local(&map, xr.0, oy);
        let (x1, _) = data_to_local(&map, xr.1, oy);
        let xa = self.child(i, "x-axis", Kind::Arrow)?;
        self.set(xa, "a", pair(Av::num(x0), Av::num(y0)));
        self.set(xa, "b", pair(Av::num(x1 + 0.2), Av::num(y0)));
        self.objs[xa].extra.head = Some(0.14);
        let (ax0, ay0) = data_to_local(&map, ox, yr.0);
        let (_, ay1) = data_to_local(&map, ox, yr.1);
        let ya = self.child(i, "y-axis", Kind::Arrow)?;
        self.set(ya, "a", pair(Av::num(ax0), Av::num(ay0)));
        self.set(ya, "b", pair(Av::num(ax0), Av::num(ay1 + 0.2)));
        self.objs[ya].extra.head = Some(0.14);
        let tick = |b: &mut Self, axis: char, v: f64| -> R<()> {
            if v.abs() < 1e-9 {
                return Ok(());
            }
            let name = format!("tick-{axis}-{}", expr::fmt_num(round_step(v, 0.001)));
            let t = b.child(i, &name, Kind::Line)?;
            let (lx, ly) = if axis == 'x' { data_to_local(&map, v, oy) } else { data_to_local(&map, ox, v) };
            let (a, bb) =
                if axis == 'x' { ((lx, ly - 0.07), (lx, ly + 0.07)) } else { ((lx - 0.07, ly), (lx + 0.07, ly)) };
            b.set(t, "a", pair(Av::num(a.0), Av::num(a.1)));
            b.set(t, "b", pair(Av::num(bb.0), Av::num(bb.1)));
            if labels {
                let l = b.child(i, &format!("label-{axis}-{}", expr::fmt_num(round_step(v, 0.001))), Kind::Tex)?;
                let s = expr::fmt_num(round_step(v, 0.001));
                let src = if v < 0.0 { format!("-{}", &s[1..]) } else { s };
                b.layout(Kind::Tex, &src);
                b.set(l, "src", Av::str(&src));
                b.set(l, "size", Av::num(0.28));
                let (px, py) = if axis == 'x' { (lx, ly - 0.25) } else { (lx - 0.25, ly) };
                b.set(l, "x", Av::num(r4(px)));
                b.set(l, "y", Av::num(r4(py)));
                b.set(l, "fill", Av::str("muted"));
            }
            Ok(())
        };
        if ticks.0 > 0.0 {
            let mut v = (xr.0 / ticks.0).ceil() * ticks.0;
            while v <= xr.1 + 1e-9 {
                tick(self, 'x', v)?;
                v += ticks.0;
            }
        }
        if ticks.1 > 0.0 {
            let mut v = (yr.0 / ticks.1).ceil() * ticks.1;
            while v <= yr.1 + 1e-9 {
                tick(self, 'y', v)?;
                v += ticks.1;
            }
        }
        self.objs[i].extra.role = Some("axes".into());
        Ok(())
    }

    fn plot(&mut self, i: usize, d: &helia_core::Dict) -> R<()> {
        let f = d.get("f").ok_or_else(|| SceneError("plot: missing the function".into()))?;
        let ax = d.get("axes");
        let map = match ax {
            Some(a) if is_obj(a) => {
                let g = |k: &str| dict_get(a, k);
                let xr = g("x").and_then(point_of).unwrap_or((-4.0, 4.0));
                let yr = g("y").and_then(point_of).unwrap_or((-3.0, 3.0));
                let w = g("width").and_then(num_of).unwrap_or(6.0);
                let h = g("height").and_then(num_of).unwrap_or(4.0);
                let at = g("at").and_then(point_of).unwrap_or((0.0, 0.0));
                let m = axes_map(xr, yr, w, h);
                [m[0], m[1], m[2], m[3], at.0, at.1, m[6], m[7]]
            }
            _ => axes_map((-4.0, 4.0), (-3.0, 3.0), 8.0, 6.0),
        };
        let domain = d.get("domain").and_then(point_of).unwrap_or((map[0], map[1]));
        let samples = d.get("samples").and_then(num_of).unwrap_or(160.0).clamp(2.0, 2000.0) as usize;
        let Value::Func(func) = f else { return err("plot: the function must be a closure `x => ...`") };
        let nparams = match &func.repr {
            helia_core::FuncRepr::Closure(c) => {
                c.node.cast::<typst_syntax::ast::Closure>().map(|cl| cl.params().children().count()).unwrap_or(1)
            }
            _ => return err("plot: the function must be a closure `x => ...`"),
        };
        let roles = if nparams >= 2 { vec![Role::Var("x".into()), Role::Params] } else { vec![Role::Var("x".into())] };
        let (e, t) = expr::compile_closure(f, &roles, &self.params).map_err(|m| SceneError(format!("plot: {m}")))?;
        if !t.compatible_with(&Ty::Num) {
            return err(format!("plot: the function must return a number, not a {}", t.name()));
        }
        let spec = PlotSpec { f: e, domain, samples, map };
        // Plots are positioned by their axes: no own translation.
        self.objs[i].extra.plot = Some(spec);
        self.set(i, "sw", Av::num(0.05));
        if !d.contains_key("stroke") {
            self.set(i, "stroke", Av::str("blue"));
        }
        Ok(())
    }

    fn node_obj(&mut self, parent: usize, name: &str, label: &Value) -> R<usize> {
        let id = format!("{}/{name}", self.objs[parent].id);
        match label {
            v if is_obj(v) => {
                // Re-register under the parent with the structural id.
                let mut dd = match v {
                    Value::Dict(d) => (**d).clone(),
                    _ => unreachable!(),
                };
                if !dd.contains_key("id") {
                    dd.insert(Arc::from("id"), Value::str(&id));
                }
                self.register(&Value::Dict(Arc::new(dd)), Some(parent), 0)
            }
            Value::Content(c) => {
                let (m, s) = content_src(c);
                let k = if m { Kind::Tex } else { Kind::Text };
                let n = self.new_obj(id, k, Some(parent))?;
                self.defaults(n, k);
                self.layout(k, &s);
                self.set(n, "src", Av::str(&s));
                self.set(n, "size", Av::num(self.node_size));
                Ok(n)
            }
            other => {
                let s = match other {
                    Value::Str(s) => s.to_string(),
                    Value::Int(_) | Value::Float(_) => expr::fmt_num(num_of(other).unwrap_or(0.0)),
                    _ => {
                        return err(format!(
                            "a node label must be a string, content or object, found {}",
                            short(other)
                        ));
                    }
                };
                let n = self.new_obj(id, Kind::Text, Some(parent))?;
                self.defaults(n, Kind::Text);
                self.layout(Kind::Text, &s);
                self.set(n, "src", Av::str(&s));
                self.set(n, "size", Av::num(self.node_size));
                Ok(n)
            }
        }
    }

    fn defaults(&mut self, n: usize, kind: Kind) {
        let (fill, stroke) = match kind {
            Kind::Dot | Kind::Text | Kind::Tex | Kind::Glyphs => ("fg", "none"),
            _ => ("none", "fg"),
        };
        self.set(n, "fill", Av::str(fill));
        self.set(n, "stroke", Av::str(stroke));
        self.set(n, "sw", Av::num(0.03));
        self.set(n, "fo", Av::num(1.0));
        self.set(n, "z", Av::num(0.0));
        self.set(n, "hlc", Av::str("yellow"));
    }

    fn tree(&mut self, i: usize, d: &helia_core::Dict) -> R<()> {
        let root = d.get("root").ok_or_else(|| SceneError("tree: missing `root`".into()))?;
        let style = d.get("style").and_then(Value::as_str).unwrap_or("edges").to_string();
        let dir = d
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or(if style == "rule" { "up" } else { "down" })
            .to_string();
        let lg = d.get("level-gap").and_then(num_of).unwrap_or(if style == "rule" { 0.25 } else { 1.0 });
        let sg = d.get("sibling-gap").and_then(num_of).unwrap_or(if style == "rule" { 0.6 } else { 0.4 });
        self.node_size = d.get("node-size").and_then(num_of).unwrap_or(0.4);
        // Build the node objects first (they carry sizes).
        let mut nodes: Vec<crate::layout::TNode> = Vec::new();
        self.tree_nodes(i, root, "r".into(), None, &mut nodes)?;
        let sizes: Vec<(f64, f64)> = nodes.iter().map(|n| self.size_of(n.obj)).collect();
        let rule_sizes: Vec<Option<(f64, f64)>> = nodes.iter().map(|n| n.rule_obj.map(|o| self.size_of(o))).collect();
        let pos = if style == "rule" {
            crate::layout::proof_tree(&nodes, &sizes, &rule_sizes, lg, sg)
        } else {
            crate::layout::tidy_tree(&nodes, &sizes, lg, sg, dir == "up")
        };
        // Center the whole tree on the group's origin.
        let (mut x0, mut x1, mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        for (n, p) in nodes.iter().zip(&pos.nodes) {
            let (w, h) = self.size_of(n.obj);
            x0 = x0.min(p.0 - w / 2.0);
            x1 = x1.max(p.0 + w / 2.0);
            y0 = y0.min(p.1 - h / 2.0);
            y1 = y1.max(p.1 + h / 2.0);
        }
        for (_, a, b) in &pos.bars {
            x0 = x0.min(a.0);
            x1 = x1.max(b.0);
        }
        for (_, (x, _), w) in pos.rule_labels.iter().flatten() {
            x1 = x1.max(x + w / 2.0);
        }
        let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
        for (n, p) in nodes.iter().zip(&pos.nodes) {
            self.set(n.obj, "x", Av::num(r4(p.0 - cx)));
            self.set(n.obj, "y", Av::num(r4(p.1 - cy)));
        }
        if style == "rule" {
            for (k, a, b) in &pos.bars {
                let path = &nodes[*k].path;
                let bar = self.child(i, &format!("rule/{path}"), Kind::Line)?;
                self.set(bar, "a", pair(Av::num(r4(a.0 - cx)), Av::num(r4(a.1 - cy))));
                self.set(bar, "b", pair(Av::num(r4(b.0 - cx)), Av::num(r4(b.1 - cy))));
                self.set(bar, "sw", Av::num(0.03));
                self.objs[bar].extra.role = Some("rule".into());
                self.alias(bar, i, "rule", &nodes[*k]);
            }
            for (k, rl) in pos.rule_labels.iter().enumerate() {
                if let (Some(o), Some((_, (x, y), _))) = (nodes[k].rule_obj, rl) {
                    self.set(o, "x", Av::num(r4(x - cx)));
                    self.set(o, "y", Av::num(r4(y - cy)));
                }
            }
        } else {
            for (k, n) in nodes.iter().enumerate() {
                let Some(p) = n.parent else { continue };
                let (a, b) = (pos.nodes[p], pos.nodes[k]);
                let (sa, sb) = (sizes[p], sizes[k]);
                let (pa, pb) = crate::layout::trim_segment(a, b, sa, sb, 0.08);
                let e = self.child(i, &format!("edge/{}", n.path), Kind::Line)?;
                self.set(e, "a", pair(Av::num(r4(pa.0 - cx)), Av::num(r4(pa.1 - cy))));
                self.set(e, "b", pair(Av::num(r4(pb.0 - cx)), Av::num(r4(pb.1 - cy))));
                if let Some(s) = d.get("edge-stroke") {
                    let c = self.color(s, "tree `edge-stroke`")?;
                    self.set(e, "stroke", c);
                }
                self.objs[e].extra.role = Some("edge".into());
                self.alias(e, i, "edge", n);
            }
        }
        self.objs[i].extra.role = Some("tree".into());
        self.node_size = 0.4;
        Ok(())
    }

    /// Register a name alias `<tree>/<what>/<name>` for a node's part.
    fn alias(&mut self, obj: usize, tree: usize, what: &str, n: &crate::layout::TNode) {
        if let Some(name) = &n.name {
            let key = format!("{}/{what}/{name}", self.objs[tree].id);
            self.by_id.entry(key).or_insert(obj);
        }
    }

    fn tree_nodes(
        &mut self,
        tree: usize,
        v: &Value,
        path: String,
        parent: Option<usize>,
        out: &mut Vec<crate::layout::TNode>,
    ) -> R<()> {
        let (label, children, name, rule) = if dict_get(v, "scene-node").is_some() {
            (
                dict_get(v, "label").cloned().unwrap_or(Value::str("")),
                match dict_get(v, "children") {
                    Some(Value::Array(a)) => a.to_vec(),
                    _ => vec![],
                },
                dict_get(v, "name").and_then(|n| match n {
                    Value::Str(s) => Some(s.to_string()),
                    Value::Int(i) => Some(i.to_string()),
                    _ => None,
                }),
                dict_get(v, "rule").cloned().filter(|r| !matches!(r, Value::None)),
            )
        } else {
            (v.clone(), vec![], None, None)
        };
        let obj = self.node_obj(tree, &format!("node/{path}"), &label)?;
        self.objs[obj].extra.role = Some("tree-node".into());
        let rule_obj = match &rule {
            Some(r) => {
                let o = self.node_obj(tree, &format!("rulelabel/{path}"), r)?;
                self.set(o, "size", Av::num(self.node_size * 0.75));
                self.objs[o].extra.role = Some("rule-label".into());
                Some(o)
            }
            None => None,
        };
        let me = out.len();
        let node =
            crate::layout::TNode { obj, parent, children: vec![], path: path.clone(), name: name.clone(), rule_obj };
        out.push(node);
        if let Some(n) = &name {
            let tid = self.objs[tree].id.clone();
            self.by_id.entry(format!("{tid}/node/{n}")).or_insert(obj);
            if let Some(o) = rule_obj {
                self.by_id.entry(format!("{tid}/rulelabel/{n}")).or_insert(o);
            }
        }
        for (k, c) in children.iter().enumerate() {
            let ci = out.len();
            out[me].children.push(ci);
            self.tree_nodes(tree, c, format!("{path}.{k}"), Some(me), out)?;
        }
        Ok(())
    }

    fn graph(&mut self, i: usize, d: &helia_core::Dict) -> R<()> {
        self.node_size = d.get("node-size").and_then(num_of).unwrap_or(0.4);
        let mut names: Vec<String> = Vec::new();
        let mut objs: Vec<usize> = Vec::new();
        match d.get("nodes") {
            Some(Value::Dict(nd)) => {
                for (k, v) in nd.iter() {
                    names.push(k.to_string());
                    let o = self.node_obj(i, &format!("node/{k}"), v)?;
                    objs.push(o);
                }
            }
            Some(Value::Array(a)) => {
                for v in a.iter() {
                    let k = match v {
                        Value::Str(s) => s.to_string(),
                        other => return err(format!("graph: array nodes must be strings, found {}", short(other))),
                    };
                    names.push(k.clone());
                    let o = self.node_obj(i, &format!("node/{k}"), v)?;
                    objs.push(o);
                }
            }
            _ => return err("graph: `nodes` must be a dictionary of labels or an array of names"),
        }
        for &o in &objs {
            self.objs[o].extra.role = Some("graph-node".into());
        }
        let mut edges: Vec<(usize, usize, Option<Value>)> = Vec::new();
        if let Some(Value::Array(es)) = d.get("edges") {
            for e in es.iter() {
                let Value::Array(p) = e else {
                    return err("graph: an edge is `(\"a\", \"b\")` or `(\"a\", \"b\", label)`");
                };
                let find = |v: &Value| -> R<usize> {
                    let s = v.as_str().ok_or_else(|| SceneError("graph: edge endpoints are node names".into()))?;
                    names.iter().position(|n| n == s).ok_or_else(|| SceneError(format!("graph: no node named {s:?}")))
                };
                if p.len() < 2 {
                    return err("graph: an edge needs two endpoints");
                }
                edges.push((find(&p[0])?, find(&p[1])?, p.get(2).cloned()));
            }
        }
        let layout = d.get("layout").and_then(Value::as_str).unwrap_or("layered");
        let w = d.get("width").and_then(num_of).unwrap_or(6.0);
        let h = d.get("height").and_then(num_of).unwrap_or(4.0);
        let sizes: Vec<(f64, f64)> = objs.iter().map(|&o| self.size_of(o)).collect();
        let pairs: Vec<(usize, usize)> = edges.iter().map(|(a, b, _)| (*a, *b)).collect();
        let mut pos = match layout {
            "circle" => crate::layout::circle_layout(objs.len(), w, h),
            "grid" => crate::layout::grid_layout(objs.len(), w, h),
            "manual" => vec![(0.0, 0.0); objs.len()],
            _ => crate::layout::layered_layout(objs.len(), &pairs, w, h),
        };
        if let Some(Value::Dict(pd)) = d.get("positions") {
            for (k, v) in pd.iter() {
                if let (Some(ix), Some(p)) = (names.iter().position(|n| n == &**k), point_of(v)) {
                    pos[ix] = p;
                }
            }
        }
        for (k, &o) in objs.iter().enumerate() {
            self.set(o, "x", Av::num(r4(pos[k].0)));
            self.set(o, "y", Av::num(r4(pos[k].1)));
        }
        let directed = !matches!(d.get("directed"), Some(Value::Bool(false)));
        for (a, b, label) in edges {
            let (pa, pb) = crate::layout::trim_segment(pos[a], pos[b], sizes[a], sizes[b], 0.1);
            let e = self.child(
                i,
                &format!("edge/{}-{}", names[a], names[b]),
                if directed { Kind::Arrow } else { Kind::Line },
            )?;
            self.set(e, "a", pair(Av::num(r4(pa.0)), Av::num(r4(pa.1))));
            self.set(e, "b", pair(Av::num(r4(pb.0)), Av::num(r4(pb.1))));
            self.objs[e].extra.head = Some(0.15);
            self.objs[e].extra.role = Some("edge".into());
            if let Some(l) = label {
                let lo = self.node_obj(i, &format!("edgelabel/{}-{}", names[a], names[b]), &l)?;
                let (mx, my) = ((pa.0 + pb.0) / 2.0, (pa.1 + pb.1) / 2.0);
                let (dx, dy) = (pb.0 - pa.0, pb.1 - pa.1);
                let len = (dx * dx + dy * dy).sqrt().max(1e-9);
                self.set(lo, "x", Av::num(r4(mx - dy / len * 0.25)));
                self.set(lo, "y", Av::num(r4(my + dx / len * 0.25)));
                self.set(lo, "size", Av::num(0.3));
            }
        }
        self.objs[i].extra.role = Some("graph".into());
        self.node_size = 0.4;
        Ok(())
    }

    /// Local size (w, h) of an object with its default input values.
    fn size_of(&self, o: usize) -> (f64, f64) {
        let env = Env {
            params: self.param_list.iter().map(|p| (p.name.clone(), p.value.clone())).collect(),
            ..Default::default()
        };
        let fr = crate::timeline::Frame::base(&self.objs, &env);
        let b = crate::svg::local_bbox(&self.objs, &fr, &self.layouts, &self.glyphs, o);
        if !b.0.is_finite() {
            return (0.0, 0.0);
        }
        let s = fr.num(o, "scale");
        ((b.2 - b.0) * s, (b.3 - b.1) * s)
    }

    // -------------------------------------------------------------- targets and animations

    fn target(&mut self, v: &Value) -> R<usize> {
        if let Some(part) = marker(v, "scene-part") {
            let part = part.to_string();
            let of = dict_get(v, "of").ok_or_else(|| SceneError("part: missing `of`".into()))?.clone();
            let base = self.target(&of)?;
            let key = match dict_get(v, "key") {
                Some(Value::Str(s)) => s.to_string(),
                Some(Value::Int(i)) => i.to_string(),
                Some(Value::Array(a)) => a
                    .iter()
                    .map(|x| match x {
                        Value::Str(s) => s.to_string(),
                        other => num_of(other).map(expr::fmt_num).unwrap_or_default(),
                    })
                    .collect::<Vec<_>>()
                    .join(match part.as_str() {
                        "edge" => "-",
                        _ => "/",
                    }),
                _ => return err("part: `key` must be a string, number or array"),
            };
            let id = format!("{}/{part}/{key}", self.objs[base].id);
            // Tree nodes can also be addressed by path.
            let alt = format!("{}/{part}/r.{key}", self.objs[base].id);
            return self
                .by_id
                .get(&id)
                .or_else(|| self.by_id.get(&alt))
                .copied()
                .ok_or_else(|| SceneError(format!("no part {part} {key:?} in {}", self.objs[base].id)));
        }
        if let Value::Str(s) = v {
            return self.by_id.get(&**s).copied().ok_or_else(|| SceneError(format!("no object with id {s:?}")));
        }
        if is_obj(v) {
            return self.register(v, None, 0);
        }
        err(format!("expected a scene object or part, found {}", short(v)))
    }

    fn targets(&mut self, v: &Value) -> R<Vec<usize>> {
        match v {
            Value::Array(a) => a.iter().map(|x| self.target(x)).collect(),
            other => Ok(vec![self.target(other)?]),
        }
    }

    fn track(&mut self, o: usize, a: &str, t0: f64, t1: f64, to: Av, ease: &str) {
        let from = self.cur[o].get(a).cloned().unwrap_or(Av::num(0.0));
        self.tracks.push(Track {
            o,
            a: a.to_string(),
            t0,
            t1,
            from,
            to: to.clone(),
            ease: ease.to_string(),
            step: self.step,
        });
        if !ease::returns(ease) {
            self.cur[o].insert(a.to_string(), to);
        }
    }

    fn instant(&mut self, o: usize, a: &str, t: f64, to: Av) {
        self.track(o, a, t, t, to, "step");
    }

    fn cur_num(&self, o: usize, a: &str) -> Av {
        self.cur[o].get(a).cloned().unwrap_or(Av::num(0.0))
    }

    /// Process one item starting at `t`; returns its end time.
    fn item(&mut self, v: &Value, t: f64) -> R<f64> {
        if is_obj(v) {
            let o = self.target(v)?;
            self.introduced.insert(o);
            self.instant(o, "vis", t, Av::num(1.0));
            return Ok(t);
        }
        if let Value::Array(a) = v {
            let mut t = t;
            for x in a.iter() {
                t = self.item(x, t)?;
            }
            return Ok(t);
        }
        let Some(anim) = marker(v, "scene-anim") else {
            return err(format!("expected an object or an animation, found {}", short(v)));
        };
        let anim = anim.to_string();
        let g = |k: &str| dict_get(v, k);
        let dflt = match anim.as_str() {
            "fade-in" | "fade-out" => 0.6,
            "indicate" => 0.8,
            "highlight" => 0.4,
            "wait" => 1.0,
            _ => 1.0,
        };
        let dur = match g("duration") {
            Some(x) => num_of(x).ok_or_else(|| SceneError(format!("{anim}: `duration` must be a number")))?.max(0.0),
            None => dflt,
        };
        let ease_name = match g("ease") {
            Some(Value::Str(s)) => {
                if !ease::valid(s) {
                    return err(format!("{anim}: unknown easing {s:?} (one of {})", ease::NAMES.join(", ")));
                }
                s.to_string()
            }
            _ => match anim.as_str() {
                "write" => "linear".into(),
                _ => "smooth".into(),
            },
        };
        let t1 = t + dur;
        let e = ease_name.as_str();
        match anim.as_str() {
            "seq" => {
                let mut tt = t;
                if let Some(Value::Array(items)) = g("items") {
                    for x in items.iter() {
                        tt = self.item(x, tt)?;
                    }
                }
                Ok(tt)
            }
            "par" | "stagger" => {
                let lag = if anim == "stagger" { g("lag").and_then(num_of).unwrap_or(0.2) } else { 0.0 };
                let mut end = t;
                if let Some(Value::Array(items)) = g("items") {
                    for (k, x) in items.iter().enumerate() {
                        let e = self.item(x, t + lag * k as f64)?;
                        end = end.max(e);
                    }
                }
                Ok(end)
            }
            "wait" => Ok(t1),
            _ => {
                let tv = g("target").ok_or_else(|| SceneError(format!("{anim}: missing target")))?.clone();
                let objs = if anim == "transform" { vec![] } else { self.targets(&tv)? };
                for &o in &objs {
                    self.basic(&anim, v, o, t, t1, e)?;
                }
                if anim == "transform" {
                    let a = self.target(&tv)?;
                    let bv = g("to").ok_or_else(|| SceneError("transform: missing the target object".into()))?.clone();
                    let b = self.target(&bv)?;
                    self.transform(a, b, t, t1, e)?;
                }
                Ok(t1)
            }
        }
    }

    fn basic(&mut self, anim: &str, v: &Value, o: usize, t: f64, t1: f64, e: &str) -> R<()> {
        let g = |k: &str| dict_get(v, k);
        if INTRODUCING.contains(&anim) {
            self.introduced.insert(o);
        }
        match anim {
            "add" => self.instant(o, "vis", t, Av::num(1.0)),
            "remove" => self.instant(o, "vis", t, Av::num(0.0)),
            "create" | "write" | "grow" => {
                self.instant(o, "vis", t, Av::num(1.0));
                if anim == "grow" {
                    let s = self.cur_num(o, "scale");
                    self.instant(o, "scale", t, Av::num(0.0));
                    self.track(o, "scale", t, t1, s, e);
                } else {
                    self.instant(o, "draw", t, Av::num(0.0));
                    self.track(o, "draw", t, t1, Av::num(1.0), e);
                }
            }
            "uncreate" => {
                self.track(o, "draw", t, t1, Av::num(0.0), e);
                self.instant(o, "vis", t1, Av::num(0.0));
                self.instant(o, "draw", t1, Av::num(1.0));
            }
            "fade-in" => {
                let op = self.cur_num(o, "opacity");
                self.instant(o, "vis", t, Av::num(1.0));
                self.instant(o, "opacity", t, Av::num(0.0));
                self.track(o, "opacity", t, t1, op, e);
                if let Some(s) = g("shift").filter(|s| !matches!(s, Value::None)) {
                    let (dx, dy) = self.point(s, "fade-in `shift`")?;
                    let (x, y) = (self.cur_num(o, "x"), self.cur_num(o, "y"));
                    self.instant(o, "x", t, av_bin(expr::Op::Sub, &x, &dx));
                    self.instant(o, "y", t, av_bin(expr::Op::Sub, &y, &dy));
                    self.track(o, "x", t, t1, x, e);
                    self.track(o, "y", t, t1, y, e);
                }
            }
            "fade-out" => {
                let op = self.cur_num(o, "opacity");
                self.track(o, "opacity", t, t1, Av::num(0.0), e);
                if let Some(s) = g("shift").filter(|s| !matches!(s, Value::None)) {
                    let (dx, dy) = self.point(s, "fade-out `shift`")?;
                    let (x, y) = (self.cur_num(o, "x"), self.cur_num(o, "y"));
                    self.track(o, "x", t, t1, av_bin(expr::Op::Add, &x, &dx), e);
                    self.track(o, "y", t, t1, av_bin(expr::Op::Add, &y, &dy), e);
                    self.instant(o, "x", t1, x);
                    self.instant(o, "y", t1, y);
                }
                self.instant(o, "vis", t1, Av::num(0.0));
                self.instant(o, "opacity", t1, op);
            }
            "move-to" => {
                let (x, y) = self.point(g("to").unwrap_or(&Value::None), "move-to")?;
                self.track(o, "x", t, t1, x, e);
                self.track(o, "y", t, t1, y, e);
            }
            "shift" => {
                let (dx, dy) = self.point(g("by").unwrap_or(&Value::None), "shift")?;
                let (x, y) = (self.cur_num(o, "x"), self.cur_num(o, "y"));
                self.track(o, "x", t, t1, av_bin(expr::Op::Add, &x, &dx), e);
                self.track(o, "y", t, t1, av_bin(expr::Op::Add, &y, &dy), e);
            }
            "rotate" => {
                let by = self.num(g("by").unwrap_or(&Value::Int(90)), "rotate")?;
                let r = self.cur_num(o, "rot");
                self.track(o, "rot", t, t1, av_bin(expr::Op::Add, &r, &by), e);
            }
            "scale" => {
                let by = self.num(g("by").unwrap_or(&Value::Int(2)), "scale")?;
                let s = self.cur_num(o, "scale");
                self.track(o, "scale", t, t1, av_bin(expr::Op::Mul, &s, &by), e);
            }
            "color" => {
                for k in ["fill", "stroke"] {
                    if let Some(c) = g(k).filter(|c| !matches!(c, Value::Auto)) {
                        let c = self.color(c, &format!("color `{k}`"))?;
                        self.track(o, k, t, t1, c, e);
                    }
                }
            }
            "animate" | "set" => {
                let Some(Value::Dict(attrs)) = g("attrs") else { return err(format!("{anim}: no attributes given")) };
                let (t0, ease) = if anim == "set" { (t, "step") } else { (t, e) };
                let t1 = if anim == "set" { t } else { t1 };
                for (k, val) in attrs.iter() {
                    let k: &str = k;
                    let (attr, av) = match k {
                        "at" => {
                            let (x, y) = self.point(val, &format!("{anim} `at`"))?;
                            self.track(o, "x", t0, t1, x, ease);
                            self.track(o, "y", t0, t1, y, ease);
                            continue;
                        }
                        "fill" | "stroke" => (k.to_string(), self.color(val, &format!("{anim} `{k}`"))?),
                        "from" | "to" => {
                            let (x, y) = self.point(val, &format!("{anim} `{k}`"))?;
                            (if k == "from" { "a".into() } else { "b".into() }, pair(x, y))
                        }
                        "points" => ("pts".into(), self.points(val, &format!("{anim} `points`"))?),
                        "body" => {
                            let (s, _) = self.string(val, &format!("{anim} `body`"))?;
                            if let Av::C(V::Str(src)) = &s {
                                let kind = self.objs[o].kind;
                                self.layout(kind, src);
                            }
                            ("src".into(), s)
                        }
                        "rotate" => ("rot".into(), self.num(val, &format!("{anim} `rotate`"))?),
                        "stroke-width" => ("sw".into(), self.num(val, &format!("{anim} `stroke-width`"))?),
                        "fill-opacity" => ("fo".into(), self.num(val, &format!("{anim} `fill-opacity`"))?),
                        "radius" => ("rx".into(), self.num(val, &format!("{anim} `radius`"))?),
                        "r" | "w" | "h" | "scale" | "opacity" | "size" | "z" | "dash" => {
                            (k.to_string(), self.num(val, &format!("{anim} `{k}`"))?)
                        }
                        other => return err(format!("{anim}: cannot animate `{other}`")),
                    };
                    self.track(o, &attr, t0, t1, av, ease);
                }
            }
            "highlight" => {
                let on = !matches!(g("on"), Some(Value::Bool(false)));
                if let Some(c) = g("color").filter(|c| !matches!(c, Value::None | Value::Auto)) {
                    let c = self.color(c, "highlight `color`")?;
                    self.instant(o, "hlc", t, c);
                }
                self.track(o, "hl", t, t1, Av::num(if on { 1.0 } else { 0.0 }), e);
            }
            "indicate" => {
                let k = g("scale").and_then(num_of).unwrap_or(1.2);
                let s = self.cur_num(o, "scale");
                let ease = if e == "smooth" { "there-and-back" } else { e };
                self.track(o, "scale", t, t1, av_bin(expr::Op::Mul, &s, &Av::num(k)), ease);
                let c = match g("color").filter(|c| !matches!(c, Value::None | Value::Auto)) {
                    Some(c) => self.color(c, "indicate `color`")?,
                    None => Av::str("yellow"),
                };
                let kind = self.objs[o].kind;
                let prop = if kind.is_glyphs() || kind == Kind::Dot { "fill" } else { "stroke" };
                if matches!(kind, Kind::Group) {
                    self.track(o, "hl", t, t1, Av::num(1.0), ease);
                    self.instant(o, "hlc", t, c);
                } else {
                    self.track(o, prop, t, t1, c, ease);
                }
            }
            other => return err(format!("unknown animation `{other}`")),
        }
        Ok(())
    }

    fn transform(&mut self, a: usize, b: usize, t: f64, t1: f64, e: &str) -> R<()> {
        self.introduced.insert(b);
        let id = format!("morph-{}", self.morphs);
        self.morphs += 1;
        let m = self.new_obj(id, Kind::Morph, None)?;
        self.defaults(m, Kind::Morph);
        let plan = match (self.objs[a].kind.is_glyphs(), self.objs[b].kind.is_glyphs()) {
            (true, true) => {
                let la = self.static_layout(a);
                let lb = self.static_layout(b);
                match (la, lb) {
                    (Some(la), Some(lb)) => Some(math::match_layouts(&la, &lb, &self.glyphs)),
                    _ => None,
                }
            }
            _ => None,
        };
        self.objs[m].extra.morph = Some((a, b, plan));
        self.cur_sync(m);
        self.set(m, "k", Av::num(0.0));
        self.cur[m].insert("k".into(), Av::num(0.0));
        self.instant(a, "vis", t, Av::num(0.0));
        self.instant(m, "vis", t, Av::num(1.0));
        self.instant(m, "k", t, Av::num(0.0));
        self.track(m, "k", t, t1, Av::num(1.0), e);
        self.instant(m, "vis", t1, Av::num(0.0));
        self.instant(b, "vis", t1, Av::num(1.0));
        Ok(())
    }

    fn static_layout(&self, o: usize) -> Option<Layout> {
        let obj = &self.objs[o];
        match obj.attrs.get("src") {
            Some(Av::C(V::Str(s))) => self.layouts.get(&layout_key(obj.kind, s)).cloned(),
            _ => None,
        }
    }
}

fn pair(x: Av, y: Av) -> Av {
    match (&x, &y) {
        (Av::C(a), Av::C(b)) => Av::C(V::List(vec![a.clone(), b.clone()])),
        _ => Av::from_expr(Expr::List(vec![x.expr(), y.expr()])),
    }
}

fn r4(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

/// Axes mapping `[x0, x1, y0, y1, cx, cy, w, h]` (center at the origin).
fn axes_map(xr: (f64, f64), yr: (f64, f64), w: f64, h: f64) -> [f64; 8] {
    [xr.0, xr.1, yr.0, yr.1, 0.0, 0.0, w, h]
}

fn data_to_local(m: &[f64; 8], u: f64, v: f64) -> (f64, f64) {
    let x = (u - m[0]) / (m[1] - m[0]) * m[6] - m[6] / 2.0;
    let y = (v - m[2]) / (m[3] - m[2]) * m[7] - m[7] / 2.0;
    (r4(x), r4(y))
}

/// Map data coordinates through a plot mapping (includes the axes center).
pub fn plot_map(m: &[f64; 8], u: f64, v: f64) -> (f64, f64) {
    let (x, y) = data_to_local(m, u, v);
    (x + m[4], y + m[5])
}

fn short(v: &Value) -> String {
    let s = format!("{v:?}");
    if s.len() > 60 { format!("{}…", &s[..s.char_indices().nth(57).map(|(i, _)| i).unwrap_or(s.len())]) } else { s }
}

impl Ty {
    pub fn compatible_with(&self, want: &Ty) -> bool {
        match (self, want) {
            (Ty::Any, _) | (_, Ty::Any) => true,
            (Ty::List(a), Ty::List(b)) => a.compatible_with(b),
            (a, b) => a == b,
        }
    }
}

// ------------------------------------------------------------------ params

fn parse_param(name: &str, v: &Value) -> R<Param> {
    let Some(kind) = marker(v, "scene-param") else {
        return err(format!(
            "input `{name}`: expected slider(..), number(..), toggle(..), select(..), textbox(..) or handle(..)"
        ));
    };
    let g = |k: &str| dict_get(v, k);
    let n = |k: &str| g(k).and_then(num_of);
    let label = g("label").and_then(|l| match l {
        Value::Str(s) => Some(s.to_string()),
        Value::Content(c) => Some(c.plain_text()),
        _ => None,
    });
    let mut p = Param {
        name: name.to_string(),
        kind: kind.to_string(),
        value: V::Num(0.0),
        min: n("min"),
        max: n("max"),
        step: n("step"),
        options: vec![],
        label,
        snap: n("snap"),
        bounds: None,
    };
    let value = g("value").cloned().unwrap_or(Value::None);
    p.value = match kind {
        "slider" | "number" => {
            V::Num(num_of(&value).ok_or_else(|| SceneError(format!("input `{name}`: value must be a number")))?)
        }
        "toggle" => V::Bool(matches!(value, Value::Bool(true))),
        "text" => V::Str(value.as_str().unwrap_or("").to_string()),
        "select" => {
            let Some(Value::Array(opts)) = g("options") else {
                return err(format!("input `{name}`: select needs options"));
            };
            p.options = opts
                .iter()
                .map(|o| {
                    V::from_value(o)
                        .ok_or_else(|| SceneError(format!("input `{name}`: options must be strings or numbers")))
                })
                .collect::<R<Vec<_>>>()?;
            match V::from_value(&value) {
                Some(v) => v,
                None => p.options.first().cloned().unwrap_or(V::Str(String::new())),
            }
        }
        "handle" => {
            let (x, y) =
                point_of(&value).ok_or_else(|| SceneError(format!("input `{name}`: handle value must be (x, y)")))?;
            if let Some(Value::Array(b)) = g("bounds")
                && b.len() == 2
                && let (Some(a), Some(c)) = (point_of(&b[0]), point_of(&b[1]))
            {
                p.bounds = Some([a.0.min(c.0), a.1.min(c.1), a.0.max(c.0), a.1.max(c.1)]);
            }
            V::List(vec![V::Num(x), V::Num(y)])
        }
        other => return err(format!("input `{name}`: unknown input kind `{other}`")),
    };
    if kind == "slider" && (p.min.is_none() || p.max.is_none()) {
        return err(format!("input `{name}`: slider needs min and max"));
    }
    Ok(p)
}

// ------------------------------------------------------------------ entry point

/// Compile a scene value (from `@base/scene`'s `scene(..)`).
pub fn compile(spec: &Value, host: &dyn Host) -> R<Scene> {
    let g = |k: &str| dict_get(spec, k);
    if g("scene").is_none() {
        return err("not a scene value (build it with `scene(..)` from @base/scene)");
    }
    let width = g("width").and_then(num_of).unwrap_or(8.0);
    let height = g("height").and_then(num_of).unwrap_or(4.5);
    let unit = g("unit").and_then(num_of).unwrap_or(40.0);
    let mut params = Vec::new();
    if let Some(Value::Dict(ps)) = g("params") {
        for (k, v) in ps.iter() {
            params.push(parse_param(k, v)?);
        }
    }
    let mut b = Builder::new(host, params);
    // Handles are objects the viewer drags.
    for p in b.param_list.clone() {
        if p.kind == "handle" {
            let h = b.new_obj(format!("handle:{}", p.name), Kind::Handle, None)?;
            b.defaults(h, Kind::Handle);
            b.set(h, "x", Av::E(Expr::At(Box::new(Expr::Param(p.name.clone())), Box::new(Expr::Num(0.0)))));
            b.set(h, "y", Av::E(Expr::At(Box::new(Expr::Param(p.name.clone())), Box::new(Expr::Num(1.0)))));
            b.set(h, "vis", Av::num(1.0));
            b.set(h, "r", Av::num(0.12));
            b.set(h, "fill", Av::str("accent"));
            b.set(h, "z", Av::num(1000.0));
            b.objs[h].extra.param = Some(p.name.clone());
            b.cur_sync(h);
        }
    }
    let items: Vec<Value> = match g("items") {
        Some(Value::Array(a)) => a.to_vec(),
        Some(Value::None) | None => vec![],
        Some(other) => vec![other.clone()],
    };
    let mut t = 0.0;
    let mut steps = vec![0.0];
    // Leading bare objects are the setup (step 0); each animation item
    // starts a new step, taking any bare objects just before it along.
    let mut pending: Vec<&Value> = Vec::new();
    let mut started = false;
    for it in &items {
        if is_obj(it) {
            if started {
                pending.push(it);
            } else {
                b.step = 0;
                b.item(it, 0.0)?;
            }
            continue;
        }
        started = true;
        b.step += 1;
        for p in pending.drain(..) {
            b.item(p, t)?;
        }
        t = b.item(it, t)?;
        steps.push(t);
    }
    if !pending.is_empty() {
        b.step += 1;
        for p in pending.drain(..) {
            b.item(p, t)?;
        }
        steps.push(t);
    }
    // Children introduced by their own animations start hidden.
    for &o in &b.introduced {
        if b.objs[o].parent.is_some() {
            b.objs[o].attrs.insert("vis".into(), Av::num(0.0));
        }
    }
    // Stable order of tracks: by start time, then program order.
    let mut tracks = b.tracks;
    for (k, tr) in tracks.iter_mut().enumerate() {
        let _ = k;
        tr.t0 = r4(tr.t0);
        tr.t1 = r4(tr.t1);
    }
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order
        .sort_by(|&x, &y| tracks[x].t0.partial_cmp(&tracks[y].t0).unwrap_or(std::cmp::Ordering::Equal).then(x.cmp(&y)));
    let tracks: Vec<Track> = order.into_iter().map(|i| tracks[i].clone()).collect();
    let title = g("title").and_then(|t| match t {
        Value::Str(s) => Some(s.to_string()),
        Value::Content(c) => Some(c.plain_text()),
        _ => None,
    });
    let background = g("background").and_then(Value::as_str).map(str::to_string);
    Ok(Scene {
        width,
        height,
        unit,
        background,
        title,
        params: b.param_list,
        objects: b.objs,
        tracks,
        steps: steps.into_iter().map(r4).collect(),
        layouts: b.layouts,
        glyphs: b.glyphs,
        warnings: b.warnings,
    })
}
