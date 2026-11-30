//! Typst-rendered math and text as glyph layouts, and glyph matching for
//! `transform` between two equations (manim's TransformMatchingTex).
//!
//! A typst SVG (from the in-process `typst-math` / `typst` renderers) is
//! parsed into a [`Layout`]: a list of glyph placements (a glyph is keyed by
//! a hash of its outline, so the same glyph in two equations has the same
//! key no matter how the SVGs prefixed their ids) and other shapes
//! (fraction bars, radical signs), each with an affine matrix in pt, y down.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Value as J, json};

/// An affine matrix `[a, b, c, d, e, f]` (SVG `matrix(a b c d e f)`).
pub type M = [f64; 6];

pub const ID: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

pub fn mul(p: &M, q: &M) -> M {
    [
        p[0] * q[0] + p[2] * q[1],
        p[1] * q[0] + p[3] * q[1],
        p[0] * q[2] + p[2] * q[3],
        p[1] * q[2] + p[3] * q[3],
        p[0] * q[4] + p[2] * q[5] + p[4],
        p[1] * q[4] + p[3] * q[5] + p[5],
    ]
}

pub fn apply(m: &M, x: f64, y: f64) -> (f64, f64) {
    (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
}

/// One item of a layout.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    /// A glyph from the glyph table.
    Glyph { g: String, m: M, color: Option<String> },
    /// A path (fraction bar, radical, ...).
    Shape { d: String, m: M, fill: Option<String>, stroke: Option<String>, sw: f64 },
}

impl Item {
    pub fn matrix(&self) -> &M {
        match self {
            Item::Glyph { m, .. } | Item::Shape { m, .. } => m,
        }
    }
    /// Identity used for matching: the glyph key, or the shape's path.
    pub fn key(&self) -> String {
        match self {
            Item::Glyph { g, .. } => g.clone(),
            Item::Shape { d, .. } => format!("shape:{d}"),
        }
    }
}

/// A rendered formula or text run, in pt with y down, origin top left.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Layout {
    pub w: f64,
    pub h: f64,
    /// Distance from the top to the baseline.
    pub base: f64,
    pub items: Vec<Item>,
}

fn r3(x: f64) -> J {
    crate::expr::num_json((x * 1000.0).round() / 1000.0)
}

impl Layout {
    pub fn to_json(&self) -> J {
        let items: Vec<J> = self
            .items
            .iter()
            .map(|it| match it {
                Item::Glyph { g, m, color } => {
                    let mut v = vec![J::from("g"), J::from(g.as_str())];
                    v.extend(m.iter().map(|x| r3(*x)));
                    if let Some(c) = color {
                        v.push(J::from(c.as_str()));
                    }
                    J::Array(v)
                }
                Item::Shape { d, m, fill, stroke, sw } => {
                    let mut v = vec![J::from("p"), J::from(d.as_str())];
                    v.extend(m.iter().map(|x| r3(*x)));
                    v.push(fill.as_deref().map(J::from).unwrap_or(J::Null));
                    v.push(stroke.as_deref().map(J::from).unwrap_or(J::Null));
                    v.push(r3(*sw));
                    J::Array(v)
                }
            })
            .collect();
        json!({"w": r3(self.w), "h": r3(self.h), "b": r3(self.base), "i": items})
    }

    /// Bounding box of the items (in layout coordinates), falling back to
    /// the frame.
    pub fn frame(&self) -> (f64, f64) {
        (self.w, self.h)
    }
}

/// Glyph outlines shared by every layout of a scene: key -> path data.
pub type GlyphTable = BTreeMap<String, String>;

fn glyph_key(d: &str) -> String {
    blake3::hash(d.as_bytes()).to_hex()[..10].to_string()
}

fn parse_len(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches("pt").trim_end_matches("px");
    s.parse().ok()
}

fn parse_transform(s: &str) -> M {
    let mut m = ID;
    let mut rest = s.trim();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().trim_start_matches(',').trim();
        let Some(close) = rest[open..].find(')') else { break };
        let args: Vec<f64> = rest[open + 1..open + close]
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse().ok())
            .collect();
        let t = match (name, args.as_slice()) {
            ("matrix", [a, b, c, d, e, f]) => [*a, *b, *c, *d, *e, *f],
            ("translate", [x]) => [1.0, 0.0, 0.0, 1.0, *x, 0.0],
            ("translate", [x, y]) => [1.0, 0.0, 0.0, 1.0, *x, *y],
            ("scale", [k]) => [*k, 0.0, 0.0, *k, 0.0, 0.0],
            ("scale", [x, y]) => [*x, 0.0, 0.0, *y, 0.0, 0.0],
            ("rotate", [a]) => {
                let (s, c) = a.to_radians().sin_cos();
                [c, s, -s, c, 0.0, 0.0]
            }
            _ => ID,
        };
        m = mul(&m, &t);
        rest = &rest[open + close + 1..];
    }
    m
}

fn color_attr(n: &roxmltree::Node, name: &str) -> Option<String> {
    let v = n.attribute(name)?;
    match v {
        "none" => Some("none".into()),
        "currentColor" | "#000000" | "#000" | "black" => None,
        other => Some(other.to_string()),
    }
}

/// Parse a typst SVG into a layout, adding glyph outlines to `table`.
pub fn parse_svg(svg: &str, table: &mut GlyphTable) -> Result<Layout, String> {
    let doc = roxmltree::Document::parse(svg).map_err(|e| format!("typst SVG: {e}"))?;
    let root = doc.root_element();
    // Frame size from the viewBox (pt).
    let (w, h) = match root.attribute("viewBox") {
        Some(vb) => {
            let v: Vec<f64> =
                vb.split(|c: char| c == ',' || c.is_whitespace()).filter_map(|t| t.parse().ok()).collect();
            if v.len() == 4 { (v[2], v[3]) } else { (0.0, 0.0) }
        }
        None => (
            root.attribute("width").and_then(parse_len).unwrap_or(0.0),
            root.attribute("height").and_then(parse_len).unwrap_or(0.0),
        ),
    };
    // Inline math carries `vertical-align: -<depth>em` (10pt em).
    let mut base = h;
    if let Some(style) = root.attribute("style")
        && let Some(i) = style.find("vertical-align:")
    {
        let v = style[i + 15..].trim();
        let num: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-').collect();
        if let Ok(em) = num.parse::<f64>() {
            base = h + em * 10.0;
        }
    }
    // Symbols: id -> key.
    let mut symbols: HashMap<String, String> = HashMap::new();
    for n in doc.descendants().filter(|n| n.has_tag_name("symbol")) {
        let Some(id) = n.attribute("id") else { continue };
        let d: String = n
            .descendants()
            .filter(|c| c.has_tag_name("path"))
            .filter_map(|c| c.attribute("d"))
            .collect::<Vec<_>>()
            .join(" ");
        let key = glyph_key(&d);
        table.entry(key.clone()).or_insert(d);
        symbols.insert(id.to_string(), key);
    }
    let mut items = Vec::new();
    walk(root, ID, &symbols, &mut items);
    Ok(Layout { w, h, base, items })
}

fn walk(n: roxmltree::Node, m: M, symbols: &HashMap<String, String>, out: &mut Vec<Item>) {
    for c in n.children().filter(|c| c.is_element()) {
        let tag = c.tag_name().name();
        if matches!(
            tag,
            "defs" | "symbol" | "metadata" | "style" | "clipPath" | "mask" | "linearGradient" | "radialGradient"
        ) {
            continue;
        }
        let local = c.attribute("transform").map(parse_transform).unwrap_or(ID);
        let cm = mul(&m, &local);
        match tag {
            "g" | "svg" | "a" => walk(c, cm, symbols, out),
            "use" => {
                let href = c
                    .attribute("href")
                    .or_else(|| c.attribute(("http://www.w3.org/1999/xlink", "href")))
                    .unwrap_or("")
                    .trim_start_matches('#');
                if let Some(key) = symbols.get(href) {
                    let x = c.attribute("x").and_then(parse_len).unwrap_or(0.0);
                    let y = c.attribute("y").and_then(parse_len).unwrap_or(0.0);
                    let um = mul(&cm, &[1.0, 0.0, 0.0, 1.0, x, y]);
                    let color = color_attr(&c, "fill").or_else(|| inherited_fill(c));
                    out.push(Item::Glyph { g: key.clone(), m: um, color });
                }
            }
            "path" => {
                if let Some(d) = c.attribute("d") {
                    let fill = c.attribute("fill").map(|_| color_attr(&c, "fill")).unwrap_or(Some("fg".into()));
                    let stroke = c.attribute("stroke").and_then(|_| color_attr(&c, "stroke").or(Some("fg".into())));
                    let fill = match fill {
                        None => Some("fg".into()),
                        Some(f) => Some(f),
                    };
                    let sw = c.attribute("stroke-width").and_then(parse_len).unwrap_or(1.0);
                    out.push(Item::Shape { d: d.to_string(), m: cm, fill, stroke, sw });
                }
            }
            _ => {}
        }
    }
}

fn inherited_fill(n: roxmltree::Node) -> Option<String> {
    let mut p = n.parent();
    while let Some(x) = p {
        if x.is_element() && x.attribute("fill").is_some() {
            return color_attr(&x, "fill");
        }
        p = x.parent();
    }
    None
}

// ------------------------------------------------------------------ matching

/// A glyph-matching plan between two layouts: matched pairs `(i, j)`
/// (item `i` of the source moves to item `j` of the target), and the
/// unmatched items of each side (faded out / in).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Plan {
    pub pairs: Vec<(usize, usize)>,
    pub gone: Vec<usize>,
    pub new: Vec<usize>,
}

impl Plan {
    pub fn to_json(&self) -> J {
        json!({
            "pairs": self.pairs.iter().map(|(a, b)| json!([a, b])).collect::<Vec<_>>(),
            "gone": self.gone,
            "new": self.new,
        })
    }
}

/// Item centers in layout-normalized coordinates (x / width), used to
/// order candidates.
fn centers(l: &Layout, table: &GlyphTable) -> Vec<(f64, f64)> {
    let _ = table;
    l.items
        .iter()
        .map(|it| {
            let m = it.matrix();
            let w = if l.w > 0.0 { l.w } else { 1.0 };
            let h = if l.h > 0.0 { l.h } else { 1.0 };
            (m[4] / w, m[5] / h)
        })
        .collect()
}

/// Match glyphs of `a` to glyphs of `b` by identity: for each glyph key,
/// the occurrences on both sides are paired in reading order (left to
/// right, then top to bottom), which is what TransformMatchingTex does for
/// repeated symbols. Extra occurrences fade. Deterministic.
pub fn match_layouts(a: &Layout, b: &Layout, table: &GlyphTable) -> Plan {
    let ca = centers(a, table);
    let cb = centers(b, table);
    let mut by_key_a: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut by_key_b: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, it) in a.items.iter().enumerate() {
        by_key_a.entry(it.key()).or_default().push(i);
    }
    for (j, it) in b.items.iter().enumerate() {
        by_key_b.entry(it.key()).or_default().push(j);
    }
    let order = |v: &mut Vec<usize>, c: &[(f64, f64)]| {
        v.sort_by(|&x, &y| {
            c[x].0
                .partial_cmp(&c[y].0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(c[x].1.partial_cmp(&c[y].1).unwrap_or(std::cmp::Ordering::Equal).then(x.cmp(&y)))
        })
    };
    let mut plan = Plan::default();
    let mut matched_a = vec![false; a.items.len()];
    let mut matched_b = vec![false; b.items.len()];
    for (k, va) in by_key_a.iter_mut() {
        let Some(vb) = by_key_b.get_mut(k) else { continue };
        order(va, &ca);
        order(vb, &cb);
        for (&i, &j) in va.iter().zip(vb.iter()) {
            plan.pairs.push((i, j));
            matched_a[i] = true;
            matched_b[j] = true;
        }
    }
    plan.pairs.sort();
    plan.gone = (0..a.items.len()).filter(|&i| !matched_a[i]).collect();
    plan.new = (0..b.items.len()).filter(|&j| !matched_b[j]).collect();
    plan
}

/// Typst math source for a plain text run (rendered upright, as text).
pub fn text_math_src(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Typst source for a highlighted code block.
pub fn code_src(code: &str, lang: Option<&str>) -> String {
    let mut s = String::from("#set text(font: \"DejaVu Sans Mono\", size: 10pt)\n#raw(block: true, ");
    if let Some(l) = lang {
        s.push_str(&format!("lang: {}, ", typst_str(l)));
    }
    s.push_str(&typst_str(code));
    s.push(')');
    s
}

pub fn typst_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("    "),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Split a code layout into lines (by baseline) and tokens (by horizontal
/// gaps wider than a space). Returns, per line, the token item-index lists.
pub fn split_code(l: &Layout) -> Vec<Vec<Vec<usize>>> {
    let mut lines: Vec<(f64, Vec<usize>)> = Vec::new();
    for (i, it) in l.items.iter().enumerate() {
        if !matches!(it, Item::Glyph { .. }) {
            continue;
        }
        let y = it.matrix()[5];
        match lines.iter_mut().find(|(ly, _)| (ly - y).abs() < 2.0) {
            Some((_, v)) => v.push(i),
            None => lines.push((y, vec![i])),
        }
    }
    lines.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    // Monospace advance: the smallest positive x gap between neighbours.
    let mut out = Vec::new();
    for (_, mut idx) in lines {
        idx.sort_by(|&a, &b| {
            l.items[a].matrix()[4].partial_cmp(&l.items[b].matrix()[4]).unwrap_or(std::cmp::Ordering::Equal)
        });
        let xs: Vec<f64> = idx.iter().map(|&i| l.items[i].matrix()[4]).collect();
        let mut adv = f64::INFINITY;
        for w in xs.windows(2) {
            let d = w[1] - w[0];
            if d > 0.5 && d < adv {
                adv = d;
            }
        }
        if !adv.is_finite() {
            adv = 6.0;
        }
        let mut tokens: Vec<Vec<usize>> = Vec::new();
        let mut last_x = f64::NEG_INFINITY;
        for (&i, &x) in idx.iter().zip(&xs) {
            if x - last_x > adv * 1.5 || tokens.is_empty() {
                tokens.push(vec![i]);
            } else {
                tokens.last_mut().expect("token").push(i);
            }
            last_x = x;
        }
        out.push(tokens);
    }
    out
}

/// A sub-layout of the given items, re-framed to their bounding box.
/// Returns the layout and the offset (pt) of its frame in the parent.
pub fn sub_layout(l: &Layout, idx: &[usize], table: &GlyphTable, line_h: f64) -> (Layout, f64, f64) {
    let mut x0 = f64::INFINITY;
    let mut x1 = f64::NEG_INFINITY;
    let mut y0 = f64::INFINITY;
    let mut y1 = f64::NEG_INFINITY;
    for &i in idx {
        let it = &l.items[i];
        let m = it.matrix();
        let (bx0, by0, bx1, by1) = match it {
            Item::Glyph { g, .. } => crate::svg::path_bbox(table.get(g).map(String::as_str).unwrap_or("")),
            Item::Shape { d, .. } => crate::svg::path_bbox(d),
        };
        for (px, py) in [(bx0, by0), (bx1, by0), (bx0, by1), (bx1, by1)] {
            let (x, y) = apply(m, px, py);
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
    }
    if !x0.is_finite() {
        return (Layout::default(), 0.0, 0.0);
    }
    // Use the line's baseline band for the vertical frame so lines align.
    let base_y = idx.first().map(|&i| l.items[i].matrix()[5]).unwrap_or(0.0);
    let top = base_y - line_h * 0.8;
    let bottom = base_y + line_h * 0.25;
    let (y0, y1) = (top.min(y0), bottom.max(y1));
    let shift = [1.0, 0.0, 0.0, 1.0, -x0, -y0];
    let items = idx
        .iter()
        .map(|&i| match &l.items[i] {
            Item::Glyph { g, m, color } => Item::Glyph { g: g.clone(), m: mul(&shift, m), color: color.clone() },
            Item::Shape { d, m, fill, stroke, sw } => {
                Item::Shape { d: d.clone(), m: mul(&shift, m), fill: fill.clone(), stroke: stroke.clone(), sw: *sw }
            }
        })
        .collect();
    (Layout { w: x1 - x0, h: y1 - y0, base: base_y - y0, items }, x0, y0)
}
