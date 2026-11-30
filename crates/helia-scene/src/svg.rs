//! SVG frames of a scene, rendered at build time from the same timeline the
//! client plays: the static frame of the HTML page (so the page is complete
//! without JavaScript) and the PDF image.
//!
//! Coordinates: scene units, origin at the center, y up. Inside the SVG,
//! y points down, so a point `(x, y)` prints as `(x, -y)`. Every object is
//! a `<g>` with a matrix transform that translates to its position and
//! rotates/scales about its local bounding-box center.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::color::{self, Target};
use crate::expr::V;
use crate::math::{self, GlyphTable, Item, Layout, M};
use crate::model::{Kind, Obj, Scene, layout_key};
use crate::timeline::Frame;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// Number formatting for SVG output (3 decimals, no trailing zeros).
pub fn f(x: f64) -> String {
    if !x.is_finite() {
        return "0".into();
    }
    let v = (x * 1000.0).round() / 1000.0;
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

fn mat(m: &M) -> String {
    format!("matrix({} {} {} {} {} {})", f(m[0]), f(m[1]), f(m[2]), f(m[3]), f(m[4]), f(m[5]))
}

fn is_id(m: &M) -> bool {
    (m[0] - 1.0).abs() < 1e-9
        && m[1].abs() < 1e-9
        && m[2].abs() < 1e-9
        && (m[3] - 1.0).abs() < 1e-9
        && m[4].abs() < 1e-9
        && m[5].abs() < 1e-9
}

// ------------------------------------------------------------------ paths

/// A path segment in absolute coordinates.
#[derive(Clone, Debug)]
pub enum Seg {
    M(f64, f64),
    L(f64, f64),
    C(f64, f64, f64, f64, f64, f64),
    Q(f64, f64, f64, f64),
    Z,
}

/// Parse SVG path data (M L H V C S Q T A Z, absolute and relative; arcs
/// become lines to their end point).
pub fn parse_path(d: &str) -> Vec<Seg> {
    let mut toks: Vec<Result<char, f64>> = Vec::new();
    let b = d.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_alphabetic() && c != 'e' && c != 'E' {
            toks.push(Ok(c));
            i += 1;
        } else if c == '-' || c == '+' || c == '.' || c.is_ascii_digit() {
            let start = i;
            i += 1;
            let mut seen_dot = c == '.';
            let mut seen_e = false;
            while i < b.len() {
                let ch = b[i] as char;
                if ch.is_ascii_digit() {
                    i += 1;
                } else if ch == '.' && !seen_dot && !seen_e {
                    seen_dot = true;
                    i += 1;
                } else if (ch == 'e' || ch == 'E') && !seen_e {
                    seen_e = true;
                    i += 1;
                    if i < b.len() && (b[i] == b'-' || b[i] == b'+') {
                        i += 1;
                    }
                } else {
                    break;
                }
            }
            if let Ok(v) = d[start..i].parse::<f64>() {
                toks.push(Err(v));
            }
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    let (mut cx, mut cy, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0);
    let (mut lcx, mut lcy) = (0.0, 0.0); // last control point
    let mut cmd = 'M';
    let mut k = 0;
    let num = |k: &mut usize| -> Option<f64> {
        match toks.get(*k) {
            Some(Err(v)) => {
                *k += 1;
                Some(*v)
            }
            _ => None,
        }
    };
    while k < toks.len() {
        if let Ok(c) = toks[k] {
            cmd = c;
            k += 1;
            if c == 'Z' || c == 'z' {
                out.push(Seg::Z);
                cx = sx;
                cy = sy;
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        match cmd.to_ascii_uppercase() {
            'M' => {
                let (Some(x), Some(y)) = (num(&mut k), num(&mut k)) else { break };
                cx = ox + x;
                cy = oy + y;
                sx = cx;
                sy = cy;
                out.push(Seg::M(cx, cy));
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let (Some(x), Some(y)) = (num(&mut k), num(&mut k)) else { break };
                cx = ox + x;
                cy = oy + y;
                out.push(Seg::L(cx, cy));
            }
            'H' => {
                let Some(x) = num(&mut k) else { break };
                cx = if rel { cx + x } else { x };
                out.push(Seg::L(cx, cy));
            }
            'V' => {
                let Some(y) = num(&mut k) else { break };
                cy = if rel { cy + y } else { y };
                out.push(Seg::L(cx, cy));
            }
            'C' => {
                let v: Vec<f64> = (0..6).filter_map(|_| num(&mut k)).collect();
                if v.len() < 6 {
                    break;
                }
                let s = Seg::C(ox + v[0], oy + v[1], ox + v[2], oy + v[3], ox + v[4], oy + v[5]);
                lcx = ox + v[2];
                lcy = oy + v[3];
                cx = ox + v[4];
                cy = oy + v[5];
                out.push(s);
                continue;
            }
            'S' => {
                let v: Vec<f64> = (0..4).filter_map(|_| num(&mut k)).collect();
                if v.len() < 4 {
                    break;
                }
                let (c1x, c1y) = (2.0 * cx - lcx, 2.0 * cy - lcy);
                out.push(Seg::C(c1x, c1y, ox + v[0], oy + v[1], ox + v[2], oy + v[3]));
                lcx = ox + v[0];
                lcy = oy + v[1];
                cx = ox + v[2];
                cy = oy + v[3];
                continue;
            }
            'Q' => {
                let v: Vec<f64> = (0..4).filter_map(|_| num(&mut k)).collect();
                if v.len() < 4 {
                    break;
                }
                out.push(Seg::Q(ox + v[0], oy + v[1], ox + v[2], oy + v[3]));
                lcx = ox + v[0];
                lcy = oy + v[1];
                cx = ox + v[2];
                cy = oy + v[3];
                continue;
            }
            'T' => {
                let v: Vec<f64> = (0..2).filter_map(|_| num(&mut k)).collect();
                if v.len() < 2 {
                    break;
                }
                let (qx, qy) = (2.0 * cx - lcx, 2.0 * cy - lcy);
                out.push(Seg::Q(qx, qy, ox + v[0], oy + v[1]));
                lcx = qx;
                lcy = qy;
                cx = ox + v[0];
                cy = oy + v[1];
                continue;
            }
            'A' => {
                let v: Vec<f64> = (0..7).filter_map(|_| num(&mut k)).collect();
                if v.len() < 7 {
                    break;
                }
                cx = ox + v[5];
                cy = oy + v[6];
                out.push(Seg::L(cx, cy));
            }
            _ => {
                k += 1;
            }
        }
        lcx = cx;
        lcy = cy;
    }
    out
}

/// Bounding box `(x0, y0, x1, y1)` of path data (control points included).
pub fn path_bbox(d: &str) -> (f64, f64, f64, f64) {
    let mut b = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut add = |x: f64, y: f64| {
        b.0 = b.0.min(x);
        b.1 = b.1.min(y);
        b.2 = b.2.max(x);
        b.3 = b.3.max(y);
    };
    for s in parse_path(d) {
        match s {
            Seg::M(x, y) | Seg::L(x, y) => add(x, y),
            Seg::C(a, b2, c, d2, x, y) => {
                add(a, b2);
                add(c, d2);
                add(x, y)
            }
            Seg::Q(a, b2, x, y) => {
                add(a, b2);
                add(x, y)
            }
            Seg::Z => {}
        }
    }
    if b.0.is_finite() { b } else { (0.0, 0.0, 0.0, 0.0) }
}

/// Flatten path data into polylines (one per subpath) and whether each is closed.
pub fn flatten(d: &str) -> Vec<(Vec<(f64, f64)>, bool)> {
    let mut out: Vec<(Vec<(f64, f64)>, bool)> = Vec::new();
    let mut cur: Vec<(f64, f64)> = Vec::new();
    let mut last = (0.0, 0.0);
    for s in parse_path(d) {
        match s {
            Seg::M(x, y) => {
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), false));
                }
                cur.clear();
                cur.push((x, y));
                last = (x, y);
            }
            Seg::L(x, y) => {
                cur.push((x, y));
                last = (x, y);
            }
            Seg::C(a, b, c, d2, x, y) => {
                for i in 1..=12 {
                    let t = i as f64 / 12.0;
                    let u = 1.0 - t;
                    let px = u * u * u * last.0 + 3.0 * u * u * t * a + 3.0 * u * t * t * c + t * t * t * x;
                    let py = u * u * u * last.1 + 3.0 * u * u * t * b + 3.0 * u * t * t * d2 + t * t * t * y;
                    cur.push((px, py));
                }
                last = (x, y);
            }
            Seg::Q(a, b, x, y) => {
                for i in 1..=8 {
                    let t = i as f64 / 8.0;
                    let u = 1.0 - t;
                    cur.push((
                        u * u * last.0 + 2.0 * u * t * a + t * t * x,
                        u * u * last.1 + 2.0 * u * t * b + t * t * y,
                    ));
                }
                last = (x, y);
            }
            Seg::Z => {
                if cur.len() > 1 {
                    out.push((std::mem::take(&mut cur), true));
                }
                if let Some(p) = out.last().and_then(|o| o.0.first()) {
                    last = *p;
                }
            }
        }
    }
    if cur.len() > 1 {
        out.push((cur, false));
    }
    out
}

// ------------------------------------------------------------------ geometry

type BBox = (f64, f64, f64, f64);

fn union(a: BBox, b: BBox) -> BBox {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

const EMPTY: BBox = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);

fn pts_of(v: Option<&V>) -> Vec<(f64, f64)> {
    match v {
        Some(V::List(l)) => l
            .iter()
            .filter_map(|p| match p {
                V::List(xy) if xy.len() == 2 => Some((xy[0].num()?, xy[1].num()?)),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn pt_of(v: Option<&V>) -> (f64, f64) {
    match v {
        Some(V::List(xy)) if xy.len() == 2 => (xy[0].num().unwrap_or(0.0), xy[1].num().unwrap_or(0.0)),
        _ => (0.0, 0.0),
    }
}

/// The glyph layout of a text object in this frame, if rendered.
pub fn layout_of<'a>(objs: &[Obj], fr: &Frame, layouts: &'a BTreeMap<String, Layout>, o: usize) -> Option<&'a Layout> {
    let kind = objs[o].kind;
    if !kind.is_glyphs() {
        return None;
    }
    layouts.get(&layout_key(kind, fr.str(o, "src")))
}

/// Local bounding box of an object in its own coordinates (y up, before
/// its position/rotation/scale; point shapes use their absolute points).
pub fn local_bbox(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> BBox {
    let _ = glyphs;
    let obj = &objs[o];
    match obj.kind {
        Kind::Circle | Kind::Dot | Kind::Handle => {
            let r = fr.num(o, "r");
            (-r, -r, r, r)
        }
        Kind::Rect => {
            let (w, h) = (fr.num(o, "w"), fr.num(o, "h"));
            (-w / 2.0, -h / 2.0, w / 2.0, h / 2.0)
        }
        Kind::Line | Kind::Arrow => {
            let (a, b) = (pt_of(fr.get(o, "a")), pt_of(fr.get(o, "b")));
            let (c1, c2) = bend_controls(a, b, obj.extra.bend.unwrap_or(0.0));
            [a, b, c1, c2].iter().fold(EMPTY, |bb, p| union(bb, (p.0, p.1, p.0, p.1)))
        }
        Kind::Polygon => pts_of(fr.get(o, "pts")).iter().fold(EMPTY, |b, p| union(b, (p.0, p.1, p.0, p.1))),
        Kind::Plot => match fr.get(o, "segs") {
            Some(V::List(segs)) => {
                segs.iter().flat_map(|s| pts_of(Some(s))).fold(EMPTY, |b, p| union(b, (p.0, p.1, p.0, p.1)))
            }
            _ => EMPTY,
        },
        Kind::Path => {
            let (x0, y0, x1, y1) = path_bbox(obj.extra.d.as_deref().unwrap_or(""));
            (x0, y0, x1, y1)
        }
        Kind::Text | Kind::Tex | Kind::Glyphs => {
            let k = fr.num(o, "size") / 10.0;
            match layout_of(objs, fr, layouts, o) {
                Some(l) => (-l.w * k / 2.0, -l.h * k / 2.0, l.w * k / 2.0, l.h * k / 2.0),
                None => {
                    let n = fr.str(o, "src").chars().count() as f64;
                    let s = fr.num(o, "size");
                    (-n * s * 0.28, -s * 0.5, n * s * 0.28, s * 0.5)
                }
            }
        }
        Kind::Group => {
            let mut b = EMPTY;
            for &c in &obj.children {
                let cb = local_bbox(objs, fr, layouts, glyphs, c);
                if !cb.0.is_finite() {
                    continue;
                }
                let m = obj_matrix_yup(objs, fr, layouts, glyphs, c);
                for (px, py) in [(cb.0, cb.1), (cb.2, cb.1), (cb.0, cb.3), (cb.2, cb.3)] {
                    let (x, y) = math::apply(&m, px, py);
                    b = union(b, (x, y, x, y));
                }
            }
            b
        }
        Kind::Morph => EMPTY,
    }
}

/// Object transform in y-up coordinates: translate to (x, y), rotate and
/// scale about the local bbox center.
fn obj_matrix_yup(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> M {
    let (x, y, rot, s) = (fr.num(o, "x"), fr.num(o, "y"), fr.num(o, "rot"), fr.num(o, "scale"));
    let (cx, cy) = pivot(objs, fr, layouts, glyphs, o);
    let (sn, cs) = rot.to_radians().sin_cos();
    // T(x + c) R S T(-c)
    let a = cs * s;
    let b = sn * s;
    let c = -sn * s;
    let d = cs * s;
    let e = x + cx - (a * cx + c * cy);
    let f2 = y + cy - (b * cx + d * cy);
    [a, b, c, d, e, f2]
}

fn pivot(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> (f64, f64) {
    if fr.num(o, "rot") == 0.0 && fr.num(o, "scale") == 1.0 {
        return (0.0, 0.0);
    }
    match objs[o].kind {
        Kind::Circle | Kind::Dot | Kind::Rect | Kind::Text | Kind::Tex | Kind::Glyphs | Kind::Handle | Kind::Morph => {
            (0.0, 0.0)
        }
        _ => {
            let b = local_bbox(objs, fr, layouts, glyphs, o);
            if b.0.is_finite() { ((b.0 + b.2) / 2.0, (b.1 + b.3) / 2.0) } else { (0.0, 0.0) }
        }
    }
}

/// The y-up matrix converted to SVG space (y down): F * M * F with F = diag(1, -1).
fn to_svg(m: &M) -> M {
    [m[0], -m[1], -m[2], m[3], m[4], -m[5]]
}

/// Object matrix in SVG coordinates (relative to its parent).
pub fn obj_matrix(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> M {
    to_svg(&obj_matrix_yup(objs, fr, layouts, glyphs, o))
}

/// World matrix in SVG coordinates (all ancestors).
pub fn world_matrix(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> M {
    let mut m = obj_matrix(objs, fr, layouts, glyphs, o);
    let mut p = objs[o].parent;
    while let Some(i) = p {
        m = math::mul(&obj_matrix(objs, fr, layouts, glyphs, i), &m);
        p = objs[i].parent;
    }
    m
}

// ------------------------------------------------------------------ rendering

/// Options of a rendered frame.
#[derive(Clone, Debug)]
pub struct RenderOpts {
    pub target: Target,
    /// JSON embedded as `<metadata class="helia-scene-data">` (HTML).
    pub data: Option<String>,
    /// Prefix for glyph ids (unique per scene on a page).
    pub id_prefix: String,
    /// Label of the frame (`start`, `end`, `step-3`).
    pub frame_label: String,
}

struct Ctx<'a> {
    scene: &'a Scene,
    fr: &'a Frame,
    opts: &'a RenderOpts,
    used_glyphs: std::collections::BTreeSet<String>,
    out: String,
}

/// Render one frame to SVG.
pub fn render(scene: &Scene, fr: &Frame, opts: &RenderOpts) -> String {
    let mut cx = Ctx { scene, fr, opts, used_glyphs: Default::default(), out: String::new() };
    let mut top: Vec<usize> = (0..scene.objects.len()).filter(|&i| scene.objects[i].parent.is_none()).collect();
    sort_z(&mut top, fr);
    for o in top {
        if scene.objects[o].kind == Kind::Handle && opts.target == Target::Pdf {
            continue;
        }
        cx.obj(o, false);
    }
    let body = std::mem::take(&mut cx.out);
    let (w, h, u) = (scene.width, scene.height, scene.unit);
    // HTML: CSS pixels (the runtime scales to the container). PDF: points,
    // at most 460pt wide and 270pt high, so a frame fits an A4 text column
    // and a slide page under its title.
    let (sw, sh, su) = match opts.target {
        Target::Html => (w * u, h * u, ""),
        Target::Pdf => {
            let k = (460.0 / (w * u)).min(270.0 / (h * u)).min(1.0);
            (w * u * k, h * u * k, "pt")
        }
    };
    let mut s = String::new();
    let _ = write!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" class=\"helia-scene-svg\" viewBox=\"{} {} {} {}\" width=\"{}{su}\" height=\"{}{su}\" role=\"img\"",
        f(-w / 2.0),
        f(-h / 2.0),
        f(w),
        f(h),
        f(sw),
        f(sh)
    );
    if let Some(t) = &scene.title {
        let _ = write!(s, " aria-label=\"{}\"", esc(t));
    }
    let _ = write!(s, " data-frame=\"{}\">", esc(&opts.frame_label));
    if let Some(t) = &scene.title {
        let _ = write!(s, "<title>{}</title>", esc(t));
    }
    if let Some(d) = &opts.data {
        s.push_str("<metadata class=\"helia-scene-data\">");
        s.push_str(&esc_text(d));
        s.push_str("</metadata>");
    }
    if !cx.used_glyphs.is_empty() {
        s.push_str("<defs>");
        for g in &cx.used_glyphs {
            if let Some(d) = scene.glyphs.get(g) {
                let _ = write!(s, "<path id=\"{}g{g}\" d=\"{}\"/>", opts.id_prefix, esc(d));
            }
        }
        s.push_str("</defs>");
    }
    if let Some(bg) = &scene.background {
        let (a, st) = color::paint("fill", bg, opts.target);
        let _ = write!(
            s,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{a}{}/>",
            f(-w / 2.0),
            f(-h / 2.0),
            f(w),
            f(h),
            style(st)
        );
    }
    s.push_str("<g class=\"helia-scene-root\" stroke-linecap=\"round\" stroke-linejoin=\"round\">");
    s.push_str(&body);
    s.push_str("</g></svg>");
    s
}

fn esc_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn style(decls: Option<String>) -> String {
    match decls {
        Some(d) => format!(" style=\"{d}\""),
        None => String::new(),
    }
}

fn sort_z(v: &mut [usize], fr: &Frame) {
    v.sort_by(|&a, &b| {
        fr.num(a, "z").partial_cmp(&fr.num(b, "z")).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(&b))
    });
}

impl Ctx<'_> {
    fn paints(&self, o: usize, fill_k: f64, stroke_k: f64) -> String {
        let fr = self.fr;
        let t = self.opts.target;
        let mut attrs = String::new();
        let mut styles: Vec<String> = Vec::new();
        let (fa, fs) = color::paint("fill", fr.str(o, "fill"), t);
        attrs.push_str(&fa);
        styles.extend(fs);
        let (sa, ss) = color::paint("stroke", fr.str(o, "stroke"), t);
        attrs.push_str(&sa);
        styles.extend(ss);
        let fo = fr.num(o, "fo") * fill_k;
        if fo < 0.999 {
            let _ = write!(attrs, " fill-opacity=\"{}\"", f(fo.max(0.0)));
        }
        if stroke_k < 0.999 {
            let _ = write!(attrs, " stroke-opacity=\"{}\"", f(stroke_k.max(0.0)));
        }
        let _ = write!(attrs, " stroke-width=\"{}\"", f(fr.num(o, "sw")));
        if !styles.is_empty() {
            let _ = write!(attrs, " style=\"{}\"", styles.join(";"));
        }
        attrs
    }

    /// Stroke-draw attributes (`create`): returns (attrs, fill factor, stroke factor).
    fn draw_attrs(&self, o: usize) -> (String, f64, f64) {
        let d = self.fr.num(o, "draw").clamp(0.0, 1.0);
        let has_stroke = self.fr.str(o, "stroke") != "none";
        let dash = self.fr.num(o, "dash");
        if d >= 0.999 {
            if dash > 0.0 {
                return (format!(" stroke-dasharray=\"{} {}\"", f(dash), f(dash)), 1.0, 1.0);
            }
            return (String::new(), 1.0, 1.0);
        }
        let fill_k = if has_stroke { (d * 2.0 - 1.0).clamp(0.0, 1.0) } else { d };
        if !has_stroke || self.opts.target == Target::Pdf {
            return (String::new(), fill_k, d);
        }
        (format!(" pathLength=\"1\" stroke-dasharray=\"1 1\" stroke-dashoffset=\"{}\"", f(1.0 - d)), fill_k, 1.0)
    }

    fn obj(&mut self, o: usize, ignore_vis: bool) {
        let scene = self.scene;
        let fr = self.fr;
        let obj = &scene.objects[o];
        if !ignore_vis && fr.num(o, "vis") < 0.5 {
            return;
        }
        let m = obj_matrix(&scene.objects, fr, &scene.layouts, &scene.glyphs, o);
        let op = fr.num(o, "opacity");
        let _ = write!(self.out, "<g data-id=\"{}\"", esc(&obj.id));
        if !is_id(&m) {
            let _ = write!(self.out, " transform=\"{}\"", mat(&m));
        }
        if op < 0.999 {
            let _ = write!(self.out, " opacity=\"{}\"", f(op.max(0.0)));
        }
        self.out.push('>');
        let hl = fr.num(o, "hl");
        if hl > 0.001 {
            let b = local_bbox(&scene.objects, fr, &scene.layouts, &scene.glyphs, o);
            if b.0.is_finite() {
                let pad = 0.1;
                let (a, st) = color::paint("fill", fr.str(o, "hlc"), self.opts.target);
                let _ = write!(
                    self.out,
                    "<rect class=\"helia-scene-hl\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"0.08\"{a}{} fill-opacity=\"{}\"/>",
                    f(b.0 - pad),
                    f(-b.3 - pad),
                    f(b.2 - b.0 + 2.0 * pad),
                    f(b.3 - b.1 + 2.0 * pad),
                    style(st),
                    f(0.35 * hl)
                );
            }
        }
        match obj.kind {
            Kind::Group => {
                let mut kids = obj.children.clone();
                sort_z(&mut kids, fr);
                for c in kids {
                    self.obj(c, false);
                }
            }
            Kind::Text | Kind::Tex | Kind::Glyphs => self.glyphs(o),
            Kind::Morph => self.morph(o),
            _ => self.shape(o),
        }
        self.out.push_str("</g>");
    }

    fn shape(&mut self, o: usize) {
        let fr = self.fr;
        let obj = &self.scene.objects[o];
        let (da, fk, sk) = self.draw_attrs(o);
        let p = self.paints(o, fk, sk);
        match obj.kind {
            Kind::Circle | Kind::Dot => {
                let r = fr.num(o, "r");
                // A path, so `pathLength` works for the draw effect.
                let _ = write!(self.out, "<path d=\"{}\"{p}{da}/>", circle_d(r));
            }
            Kind::Handle => {
                let r = fr.num(o, "r");
                let (fa, fs) = color::paint("fill", fr.str(o, "fill"), self.opts.target);
                let _ = write!(
                    self.out,
                    "<circle class=\"helia-scene-handle\" r=\"{}\"{fa}{} fill-opacity=\"0.85\" stroke=\"white\" stroke-width=\"0.03\" data-param=\"{}\"/>",
                    f(r),
                    style(fs),
                    esc(obj.extra.param.as_deref().unwrap_or(""))
                );
            }
            Kind::Rect => {
                let (w, h, rx) = (fr.num(o, "w"), fr.num(o, "h"), fr.num(o, "rx"));
                let _ = write!(self.out, "<path d=\"{}\"{p}{da}/>", rect_d(w, h, rx));
            }
            Kind::Line => {
                let (a, b) = (pt_of(fr.get(o, "a")), pt_of(fr.get(o, "b")));
                let _ = write!(self.out, "<path d=\"M{} {}L{} {}\"{p}{da}/>", f(a.0), f(-a.1), f(b.0), f(-b.1));
            }
            Kind::Arrow => {
                let (a, b) = (pt_of(fr.get(o, "a")), pt_of(fr.get(o, "b")));
                let head = obj.extra.head.unwrap_or(0.18) * (fr.num(o, "sw") / 0.04).sqrt().clamp(0.6, 2.5);
                let (d, tip) = arrow_d(a, b, obj.extra.bend.unwrap_or(0.0), head);
                let _ = write!(self.out, "<path d=\"{d}\"{p}{da}/>");
                // The head is filled with the stroke color.
                let (fa, fs) = color::paint("fill", fr.str(o, "stroke"), self.opts.target);
                // The head appears as the shaft arrives: over the last fifth of the draw.
                let dr = fr.num(o, "draw");
                let op = if dr < 0.999 { ((dr - 0.8) / 0.2).clamp(0.0, 1.0) } else { 1.0 };
                let _ = write!(
                    self.out,
                    "<path d=\"{tip}\"{fa}{} stroke=\"none\"{}/>",
                    style(fs),
                    if op < 0.999 { format!(" fill-opacity=\"{}\"", f(op)) } else { String::new() }
                );
            }
            Kind::Polygon => {
                let pts = pts_of(fr.get(o, "pts"));
                let _ = write!(self.out, "<path d=\"{}\"{p}{da}/>", poly_d(&pts, true));
            }
            Kind::Plot => {
                let mut d = String::new();
                if let Some(V::List(segs)) = fr.get(o, "segs") {
                    for s in segs {
                        d.push_str(&poly_d(&pts_of(Some(s)), false));
                    }
                }
                let _ = write!(self.out, "<path d=\"{d}\"{p}{da}/>");
            }
            Kind::Path => {
                let d = obj.extra.d.as_deref().unwrap_or("");
                let _ = write!(self.out, "<path transform=\"scale(1 -1)\" d=\"{}\"{p}{da}/>", esc(d));
            }
            _ => {}
        }
    }

    fn glyphs(&mut self, o: usize) {
        let scene = self.scene;
        let fr = self.fr;
        let k = fr.num(o, "size") / 10.0;
        let (fa, fs) = color::paint("fill", fr.str(o, "fill"), self.opts.target);
        let draw = fr.num(o, "draw").clamp(0.0, 1.0);
        let fo = fr.num(o, "fo");
        match layout_of(&scene.objects, fr, &scene.layouts, o) {
            Some(l) => {
                let _ = write!(
                    self.out,
                    "<g transform=\"{}\"{fa}{}{}>",
                    mat(&[k, 0.0, 0.0, k, -l.w * k / 2.0, -l.h * k / 2.0]),
                    style(fs),
                    if fo < 0.999 { format!(" fill-opacity=\"{}\"", f(fo)) } else { String::new() }
                );
                let n = l.items.len().max(1) as f64;
                for (i, it) in l.items.iter().enumerate() {
                    // `write`: glyphs appear one after another.
                    let gk = if draw >= 0.999 { 1.0 } else { (draw * n - i as f64).clamp(0.0, 1.0) };
                    if gk <= 0.0 {
                        continue;
                    }
                    self.item(it, None, gk, o);
                }
                self.out.push_str("</g>");
            }
            None => {
                // Not pre-rendered (reactive text over a large domain).
                let s = fr.str(o, "src");
                let size = fr.num(o, "size");
                let _ = write!(
                    self.out,
                    "<text class=\"helia-scene-fallback\" text-anchor=\"middle\" dominant-baseline=\"central\" font-size=\"{}\"{fa}{}{}>{}</text>",
                    f(size),
                    style(fs),
                    if draw < 0.999 { format!(" opacity=\"{}\"", f(draw)) } else { String::new() },
                    esc(s)
                );
            }
        }
    }

    /// One layout item; `m` overrides its matrix (morphs), `op` its opacity.
    fn item(&mut self, it: &Item, m: Option<&M>, op: f64, o: usize) {
        let opa = if op < 0.999 { format!(" opacity=\"{}\"", f(op)) } else { String::new() };
        match it {
            Item::Glyph { g, m: im, color } => {
                self.used_glyphs.insert(g.clone());
                let mm = m.unwrap_or(im);
                let c = match color {
                    Some(c) => {
                        let (a, s) = color::paint("fill", c, self.opts.target);
                        format!("{a}{}", style(s))
                    }
                    None => String::new(),
                };
                let _ =
                    write!(self.out, "<use href=\"#{}g{g}\" transform=\"{}\"{c}{opa}/>", self.opts.id_prefix, mat(mm));
            }
            Item::Shape { d, m: im, fill, stroke, sw } => {
                let mm = m.unwrap_or(im);
                let paint = |p: &str, c: &Option<String>, this: &Self| -> String {
                    let c = match c.as_deref() {
                        None | Some("fg") => this.fr.str(o, "fill").to_string(),
                        Some(c) => c.to_string(),
                    };
                    let (a, s) = color::paint(p, &c, this.opts.target);
                    format!("{a}{}", style(s))
                };
                let fa = paint("fill", fill, self);
                let sa = match stroke {
                    Some(_) => paint("stroke", stroke, self),
                    None => " stroke=\"none\"".into(),
                };
                let _ = write!(
                    self.out,
                    "<path d=\"{}\" transform=\"{}\"{fa}{sa} stroke-width=\"{}\"{opa}/>",
                    esc(d),
                    mat(mm),
                    f(*sw)
                );
            }
        }
    }

    fn morph(&mut self, m: usize) {
        let scene = self.scene;
        let fr = self.fr;
        let Some((a, b, plan)) = &scene.objects[m].extra.morph else { return };
        let (a, b) = (*a, *b);
        let k = fr.num(m, "k").clamp(0.0, 1.0);
        let objs = &scene.objects;
        let la = layout_of(objs, fr, &scene.layouts, a);
        let lb = layout_of(objs, fr, &scene.layouts, b);
        if let (Some(la), Some(lb)) = (la, lb) {
            let plan = match plan {
                Some(p) => p.clone(),
                None => math::match_layouts(la, lb, &scene.glyphs),
            };
            let wa = glyph_world(objs, fr, &scene.layouts, &scene.glyphs, a, la);
            let wb = glyph_world(objs, fr, &scene.layouts, &scene.glyphs, b, lb);
            let fill = crate::timeline::lerp(&V::Str(fr.str(a, "fill").into()), &V::Str(fr.str(b, "fill").into()), k);
            let fill = match fill {
                V::Str(s) => s,
                _ => "fg".into(),
            };
            let (fa, fs) = color::paint("fill", &fill, self.opts.target);
            let _ = write!(self.out, "<g{fa}{}>", style(fs));
            for &(i, j) in &plan.pairs {
                let ma = math::mul(&wa, la.items[i].matrix());
                let mb = math::mul(&wb, lb.items[j].matrix());
                let mm: M = std::array::from_fn(|q| ma[q] + (mb[q] - ma[q]) * k);
                self.item(&la.items[i], Some(&mm), 1.0, a);
            }
            for &i in &plan.gone {
                let op = (1.0 - 2.0 * k).clamp(0.0, 1.0);
                if op > 0.0 {
                    let ma = math::mul(&wa, la.items[i].matrix());
                    self.item(&la.items[i], Some(&ma), op, a);
                }
            }
            for &j in &plan.new {
                let op = (2.0 * k - 1.0).clamp(0.0, 1.0);
                if op > 0.0 {
                    let mb = math::mul(&wb, lb.items[j].matrix());
                    self.item(&lb.items[j], Some(&mb), op, b);
                }
            }
            self.out.push_str("</g>");
            return;
        }
        let oa = outline(objs, fr, &scene.layouts, &scene.glyphs, a);
        let ob = outline(objs, fr, &scene.layouts, &scene.glyphs, b);
        if let (Some((pa, ca)), Some((pb, cb))) = (oa, ob) {
            let n = 96;
            let ra = resample(&pa, ca, n);
            let rb = align(&ra, &resample(&pb, cb, n), ca && cb);
            let pts: Vec<(f64, f64)> =
                ra.iter().zip(&rb).map(|(p, q)| (p.0 + (q.0 - p.0) * k, p.1 + (q.1 - p.1) * k)).collect();
            let closed = if k < 0.5 { ca } else { cb };
            let mut d = String::new();
            for (i, p) in pts.iter().enumerate() {
                let _ = write!(d, "{}{} {}", if i == 0 { "M" } else { "L" }, f(p.0), f(p.1));
            }
            if closed {
                d.push('Z');
            }
            let paint = |prop: &str, this: &Self| -> String {
                let (ca, cb) = (fr.str(a, prop), fr.str(b, prop));
                let (c, ka, kb) = match (ca, cb) {
                    ("none", "none") => ("none".to_string(), 0.0, 0.0),
                    ("none", c) => (c.to_string(), 0.0, 1.0),
                    (c, "none") => (c.to_string(), 1.0, 0.0),
                    (x, y) => match crate::timeline::lerp(&V::Str(x.into()), &V::Str(y.into()), k) {
                        V::Str(s) => (s, 1.0, 1.0),
                        _ => (y.to_string(), 1.0, 1.0),
                    },
                };
                let (at, st) = color::paint(prop, &c, this.opts.target);
                let op = ka + (kb - ka) * k;
                let base = if prop == "fill" { fr.num(a, "fo") + (fr.num(b, "fo") - fr.num(a, "fo")) * k } else { 1.0 };
                let opn = if prop == "fill" { "fill-opacity" } else { "stroke-opacity" };
                format!("{at}{} {opn}=\"{}\"", style(st), f(op * base))
            };
            let sw = fr.num(a, "sw") + (fr.num(b, "sw") - fr.num(a, "sw")) * k;
            let fp = paint("fill", self);
            let sp = paint("stroke", self);
            let _ = write!(self.out, "<path d=\"{d}\"{fp}{sp} stroke-width=\"{}\"/>", f(sw));
            return;
        }
        // Cross-fade.
        let saved = std::mem::take(&mut self.out);
        let wa = parent_world(objs, fr, &scene.layouts, &scene.glyphs, a);
        let wb = parent_world(objs, fr, &scene.layouts, &scene.glyphs, b);
        let _ = write!(self.out, "<g opacity=\"{}\" transform=\"{}\">", f(1.0 - k), mat(&wa));
        self.obj(a, true);
        let _ = write!(self.out, "</g><g opacity=\"{}\" transform=\"{}\">", f(k), mat(&wb));
        self.obj(b, true);
        self.out.push_str("</g>");
        let inner = std::mem::replace(&mut self.out, saved);
        self.out.push_str(&inner);
    }
}

fn parent_world(objs: &[Obj], fr: &Frame, layouts: &BTreeMap<String, Layout>, glyphs: &GlyphTable, o: usize) -> M {
    match objs[o].parent {
        Some(p) => world_matrix(objs, fr, layouts, glyphs, p),
        None => math::ID,
    }
}

/// World matrix of a glyph object's layout space (pt, y down).
fn glyph_world(
    objs: &[Obj],
    fr: &Frame,
    layouts: &BTreeMap<String, Layout>,
    glyphs: &GlyphTable,
    o: usize,
    l: &Layout,
) -> M {
    let k = fr.num(o, "size") / 10.0;
    math::mul(&world_matrix(objs, fr, layouts, glyphs, o), &[k, 0.0, 0.0, k, -l.w * k / 2.0, -l.h * k / 2.0])
}

/// Outline polyline of a shape in world SVG coordinates, and whether it is closed.
pub fn outline(
    objs: &[Obj],
    fr: &Frame,
    layouts: &BTreeMap<String, Layout>,
    glyphs: &GlyphTable,
    o: usize,
) -> Option<(Vec<(f64, f64)>, bool)> {
    let w = world_matrix(objs, fr, layouts, glyphs, o);
    let local: (Vec<(f64, f64)>, bool) = match objs[o].kind {
        Kind::Circle | Kind::Dot => {
            let r = fr.num(o, "r");
            (
                (0..64)
                    .map(|i| {
                        let t = -std::f64::consts::FRAC_PI_2 + std::f64::consts::TAU * i as f64 / 64.0;
                        (r * t.cos(), r * t.sin())
                    })
                    .collect(),
                true,
            )
        }
        Kind::Rect => {
            let (w2, h2) = (fr.num(o, "w") / 2.0, fr.num(o, "h") / 2.0);
            (vec![(-w2, -h2), (w2, -h2), (w2, h2), (-w2, h2)], true)
        }
        Kind::Line | Kind::Arrow => {
            let (a, b) = (pt_of(fr.get(o, "a")), pt_of(fr.get(o, "b")));
            (vec![(a.0, -a.1), (b.0, -b.1)], false)
        }
        Kind::Polygon => (pts_of(fr.get(o, "pts")).into_iter().map(|(x, y)| (x, -y)).collect(), true),
        Kind::Plot => match fr.get(o, "segs") {
            Some(V::List(s)) if !s.is_empty() => {
                (pts_of(Some(&s[0])).into_iter().map(|(x, y)| (x, -y)).collect(), false)
            }
            _ => return None,
        },
        Kind::Path => {
            let subs = flatten(objs[o].extra.d.as_deref().unwrap_or(""));
            let (p, c) = subs.into_iter().next()?;
            (p.into_iter().map(|(x, y)| (x, -y)).collect(), c)
        }
        _ => return None,
    };
    if local.0.len() < 2 {
        return None;
    }
    Some((local.0.into_iter().map(|(x, y)| math::apply(&w, x, y)).collect(), local.1))
}

/// Resample a polyline to `n` points evenly spaced by arc length.
pub fn resample(p: &[(f64, f64)], closed: bool, n: usize) -> Vec<(f64, f64)> {
    let mut pts = p.to_vec();
    if closed {
        pts.push(p[0]);
    }
    let mut cum = vec![0.0];
    for w in pts.windows(2) {
        let d = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
        cum.push(cum.last().expect("cum") + d);
    }
    let total = *cum.last().expect("cum");
    let mut out = Vec::with_capacity(n);
    let denom = if closed { n as f64 } else { (n - 1) as f64 };
    let mut j = 0;
    for i in 0..n {
        let s = total * i as f64 / denom;
        while j + 1 < cum.len() - 1 && cum[j + 1] < s {
            j += 1;
        }
        let seg = (cum[j + 1] - cum[j]).max(1e-12);
        let t = ((s - cum[j]) / seg).clamp(0.0, 1.0);
        out.push((pts[j].0 + (pts[j + 1].0 - pts[j].0) * t, pts[j].1 + (pts[j + 1].1 - pts[j].1) * t));
    }
    out
}

/// Rotate a closed target polyline so its start is nearest the source's start.
fn align(a: &[(f64, f64)], b: &[(f64, f64)], closed: bool) -> Vec<(f64, f64)> {
    if !closed || b.is_empty() {
        return b.to_vec();
    }
    let n = b.len();
    let mut best = (f64::INFINITY, 0);
    for s in 0..n {
        let mut d = 0.0;
        for i in (0..n).step_by(8) {
            let q = b[(i + s) % n];
            d += (a[i].0 - q.0).powi(2) + (a[i].1 - q.1).powi(2);
        }
        if d < best.0 {
            best = (d, s);
        }
    }
    (0..n).map(|i| b[(i + best.1) % n]).collect()
}

pub fn circle_d(r: f64) -> String {
    format!("M{} 0A{} {} 0 1 1 {} 0A{} {} 0 1 1 {} 0Z", f(r), f(r), f(r), f(-r), f(r), f(r), f(r))
}

pub fn rect_d(w: f64, h: f64, rx: f64) -> String {
    let (x0, y0) = (-w / 2.0, -h / 2.0);
    let rx = rx.min(w / 2.0).min(h / 2.0).max(0.0);
    if rx <= 0.0 {
        return format!("M{} {}H{}V{}H{}Z", f(x0), f(y0), f(x0 + w), f(y0 + h), f(x0));
    }
    format!(
        "M{} {}H{}A{r} {r} 0 0 1 {} {}V{}A{r} {r} 0 0 1 {} {}H{}A{r} {r} 0 0 1 {} {}V{}A{r} {r} 0 0 1 {} {}Z",
        f(x0 + rx),
        f(y0),
        f(x0 + w - rx),
        f(x0 + w),
        f(y0 + rx),
        f(y0 + h - rx),
        f(x0 + w - rx),
        f(y0 + h),
        f(x0 + rx),
        f(x0),
        f(y0 + h - rx),
        f(y0 + rx),
        f(x0 + rx),
        f(y0),
        r = f(rx)
    )
}

pub fn poly_d(pts: &[(f64, f64)], closed: bool) -> String {
    let mut d = String::new();
    for (i, p) in pts.iter().enumerate() {
        let _ = write!(d, "{}{} {}", if i == 0 { "M" } else { "L" }, f(p.0), f(-p.1));
    }
    if closed && !pts.is_empty() {
        d.push('Z');
    }
    d
}

/// Arrow shaft (shortened by the head) and head triangle, SVG coordinates.
/// The control points of an arrow's shaft: `bend` units off the chord, on
/// the left of the direction of travel (0: straight).
pub fn bend_controls(a: (f64, f64), b: (f64, f64), bend: f64) -> ((f64, f64), (f64, f64)) {
    if bend == 0.0 {
        return (a, b);
    }
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-9);
    let (nx, ny) = (-dy / len, dx / len);
    ((a.0 + nx * bend, a.1 + ny * bend), (b.0 + nx * bend, b.1 + ny * bend))
}

/// Shaft and tip of an arrow from `a` to `b`: a straight shaft, or a cubic
/// through the `bend` control points; the tip points along the end tangent.
pub fn arrow_d(a: (f64, f64), b: (f64, f64), bend: f64, head: f64) -> (String, String) {
    let (c1, c2) = bend_controls(a, b, bend);
    let tangent_from = if bend == 0.0 { a } else { c2 };
    let (dx, dy) = (b.0 - tangent_from.0, b.1 - tangent_from.1);
    let len = (dx * dx + dy * dy).sqrt().max(1e-9);
    let (ux, uy) = (dx / len, dy / len);
    let chord = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let h = head.min(chord * 0.6);
    let base = (b.0 - ux * h, b.1 - uy * h);
    let (px, py) = (-uy * h * 0.45, ux * h * 0.45);
    let end = (base.0 + ux * h * 0.2, base.1 + uy * h * 0.2);
    let shaft = if bend == 0.0 {
        format!("M{} {}L{} {}", f(a.0), f(-a.1), f(end.0), f(-end.1))
    } else {
        format!("M{} {}C{} {} {} {} {} {}", f(a.0), f(-a.1), f(c1.0), f(-c1.1), f(c2.0), f(-c2.1), f(end.0), f(-end.1))
    };
    let tip = format!(
        "M{} {}L{} {}L{} {}Z",
        f(b.0),
        f(-b.1),
        f(base.0 + px),
        f(-(base.1 + py)),
        f(base.0 - px),
        f(-(base.1 - py))
    );
    (shaft, tip)
}
