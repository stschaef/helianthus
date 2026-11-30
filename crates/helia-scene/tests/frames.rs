//! SVG frames at the start and the end (snapshots), PDF vs HTML output,
//! and glyph matching of typst math for `transform`.

use crate::common;

use common::{TypstHost, spec};
use helia_core::Value;
use helia_scene::math;

const ITEMS: &str = r#"
  (scene-obj: "rect", id: "frame", w: 6, h: 3, radius: 0.2, stroke: "muted"),
  (scene-anim: "create", target: (scene-obj: "circle", id: "c", r: 0.8, at: (-2, 0), fill: "blue", fill-opacity: 0.3), duration: 1),
  (scene-anim: "par", items: (
    (scene-anim: "move-to", target: "c", to: (2, 0), duration: 1.5),
    (scene-anim: "write", target: (scene-obj: "tex", id: "e", body: $x^2$, at: (0, 1), size: 0.6)),
  )),
  (scene-anim: "highlight", target: "e", color: "yellow"),
  (scene-anim: "fade-in", target: (scene-obj: "arrow", id: "a", from: (-2, -1), to: (2, -1), stroke: "red")),
"#;

fn frame(sel: &str, target: &str) -> String {
    let sel = Value::str(sel);
    helia_scene::render_request(&spec("", ITEMS), Some(&sel), Some(&Value::str(target)), false, &TypstHost).unwrap()
}

#[test]
fn frame_at_start() {
    insta::assert_snapshot!("frame_start_html", frame("start", "html"));
}

#[test]
fn frame_at_end() {
    insta::assert_snapshot!("frame_end_html", frame("end", "html"));
}

#[test]
fn pdf_frames_use_plain_colors_and_points() {
    let pdf = frame("end", "pdf");
    insta::assert_snapshot!("frame_end_pdf", pdf);
    assert!(!pdf.contains("var(--"), "no CSS variables for typst's SVG renderer");
    assert!(!pdf.contains("<metadata"), "no client data in PDF");
    assert!(pdf.contains("width=\"320pt\""));
    let html = frame("end", "html");
    assert!(html.contains("style=\"fill:var(--helia-scene-blue,#2f6fdb)\""), "themable colors in HTML");
    assert!(html.contains("fill=\"currentColor\""), "fg follows the text color");
}

#[test]
fn html_frames_embed_the_compiled_scene() {
    let svg = helia_scene::render_request(&spec("", ITEMS), None, None, true, &TypstHost).unwrap();
    let open = "<metadata class=\"helia-scene-data\">";
    let start = svg.find(open).unwrap() + open.len();
    let end = svg.find("</metadata>").unwrap();
    let json = svg[start..end].replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    let j: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(j["v"], 1);
    assert_eq!(j["steps"].as_array().unwrap().len(), 5);
    assert!(j["layouts"]["$x^2"]["i"].as_array().unwrap().len() >= 2);
    // Glyph ids are prefixed per scene so pages can hold many scenes.
    assert!(svg.contains("href=\"#fxs"));
}

#[test]
fn every_step_frame_renders() {
    for k in 0..5 {
        let sel = Value::Int(k);
        let svg = helia_scene::render_request(&spec("", ITEMS), Some(&sel), None, false, &TypstHost).unwrap();
        assert!(svg.contains(&format!("data-frame=\"step-{k}\"")));
    }
    // A time in the middle of the move shows the circle between its ends.
    let t = Value::Float(1.4);
    let svg = helia_scene::render_request(&spec("", ITEMS), Some(&t), None, false, &TypstHost).unwrap();
    let i = svg.find("data-id=\"c\" transform=\"matrix(1 0 0 1 ").unwrap() + 36;
    let x: f64 = svg[i..].split(' ').next().unwrap().parse().unwrap();
    assert!(x > -2.0 && x < 2.0, "{x}");
}

// ------------------------------------------------------------------ glyph matching

fn layout(src: &str, table: &mut math::GlyphTable) -> math::Layout {
    let svg = common::world().render_math(src, false).unwrap();
    math::parse_svg(&svg, table).unwrap()
}

#[test]
fn matching_reordered_equation_matches_every_glyph() {
    let mut t = math::GlyphTable::new();
    let a = layout("a^2 + b^2 = c^2", &mut t);
    let b = layout("c^2 = a^2 + b^2", &mut t);
    assert_eq!(a.items.len(), 8, "a 2 + b 2 = c 2");
    let plan = math::match_layouts(&a, &b, &t);
    assert_eq!(plan.pairs.len(), 8);
    assert!(plan.gone.is_empty() && plan.new.is_empty());
    // `a` moves to the `a` in the target: same glyph key.
    for (i, j) in &plan.pairs {
        assert_eq!(a.items[*i].key(), b.items[*j].key());
    }
    // Repeated glyphs (the three 2s) pair in reading order: the first 2
    // (a's exponent) goes to the first 2 of the target (c's exponent).
    let twos_a: Vec<usize> = (0..a.items.len()).filter(|&i| a.items[i].key() == a.items[1].key()).collect();
    assert_eq!(twos_a.len(), 3);
    let first = plan.pairs.iter().find(|(i, _)| *i == twos_a[0]).unwrap().1;
    let mut twos_b: Vec<usize> = (0..b.items.len()).filter(|&j| b.items[j].key() == a.items[1].key()).collect();
    twos_b.sort_by(|x, y| b.items[*x].matrix()[4].partial_cmp(&b.items[*y].matrix()[4]).unwrap());
    assert_eq!(first, twos_b[0]);
}

#[test]
fn matching_with_new_and_removed_glyphs() {
    let mut t = math::GlyphTable::new();
    let a = layout("(a + b)^2 = c^2 + 4 dot 1/2 a b", &mut t);
    let b = layout("a^2 + b^2 = c^2", &mut t);
    let plan = math::match_layouts(&a, &b, &t);
    // Everything in the target exists in the source except nothing: all of
    // a, b, 2, +, =, c are shared; the fraction bar, 4, parens go away.
    assert!(plan.new.is_empty(), "{plan:?}");
    assert!(!plan.gone.is_empty());
    assert_eq!(plan.pairs.len(), b.items.len());
    // A fraction bar is a shape item and only matches shapes.
    let shapes = a.items.iter().filter(|i| matches!(i, math::Item::Shape { .. })).count();
    assert!(shapes >= 1);
    let x = layout("x + y", &mut t);
    let y = layout("x - y", &mut t);
    let p = math::match_layouts(&x, &y, &t);
    assert_eq!(p.pairs.len(), 2);
    assert_eq!(p.gone.len(), 1);
    assert_eq!(p.new.len(), 1);
}

#[test]
fn matching_is_deterministic_and_prefix_independent() {
    // Two renders of the same formula (different id prefixes in the SVG)
    // give identical keys: identity is the outline, not the SVG id.
    let mut t = math::GlyphTable::new();
    let a = layout("sum_(i=1)^n i", &mut t);
    let b = layout("sum_(i=1)^n i", &mut t);
    assert_eq!(a, b);
    let p1 = math::match_layouts(&a, &b, &t);
    let p2 = math::match_layouts(&a, &b, &t);
    assert_eq!(p1, p2);
    assert_eq!(p1.pairs.len(), a.items.len());
    assert!(p1.pairs.iter().all(|(i, j)| i == j));
}
