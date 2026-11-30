//! Post-processing of typst SVG output for inline use in themed HTML.
//!
//! - The root `<svg>` gets `class="helia-math-svg"` (plus `helia-math-inline`,
//!   `helia-math-block` or `helia-typst-svg`), `width`/`height` in `em` relative
//!   to the 10pt render size, and for inline math a `vertical-align` style
//!   that puts the formula's baseline on the surrounding text baseline.
//! - Black fills and strokes (typst's default text colour) become
//!   `currentColor`, so the page's CSS `color` themes the formula.
//! - Every `id` is prefixed with a hash of the SVG content, so many SVGs can
//!   be inlined into one page without id collisions, deterministically.

use typst::layout::{Abs, Frame, FrameItem};

use crate::world::RENDER_FONT_SIZE_PT;

/// What an SVG was rendered from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SvgKind {
    MathInline,
    MathBlock,
    Fragment,
}

/// Distance from the top of `frame` to the baseline of its first line of
/// content, if one can be found.
pub fn find_baseline(frame: &Frame) -> Option<Abs> {
    fn walk(frame: &Frame, offset: Abs) -> Option<Abs> {
        for (pos, item) in frame.items() {
            match item {
                FrameItem::Group(g) => {
                    let y = offset + pos.y;
                    if g.frame.has_baseline() {
                        return Some(y + g.frame.baseline());
                    }
                    if let Some(b) = walk(&g.frame, y) {
                        return Some(b);
                    }
                }
                // Text items are positioned at their baseline.
                FrameItem::Text(_) => return Some(offset + pos.y),
                _ => {}
            }
        }
        None
    }
    if frame.has_baseline() { Some(frame.baseline()) } else { walk(frame, Abs::zero()) }
}

fn em(pt: f64) -> String {
    let v = pt / RENDER_FONT_SIZE_PT;
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

/// Rewrite typst's SVG output (see the module docs). `baseline_pt` is the
/// distance from the top to the baseline.
pub fn postprocess(raw: &str, width_pt: f64, height_pt: f64, baseline_pt: Option<f64>, kind: SvgKind) -> String {
    let prefix = format!("helia{}-", &blake3::hash(raw.as_bytes()).to_hex()[..8]);
    let mut s = prefix_ids(raw, &prefix);
    s = s
        .replace("fill=\"#000000\"", "fill=\"currentColor\"")
        .replace("stroke=\"#000000\"", "stroke=\"currentColor\"")
        .replace("fill:#000000", "fill:currentColor")
        .replace("stroke:#000000", "stroke:currentColor");

    // Rewrite the root element's attributes.
    let Some(start) = s.find("<svg") else { return s };
    let Some(end_rel) = s[start..].find('>') else { return s };
    let end = start + end_rel;
    let head = &s[start + 4..end];
    let self_closing = head.ends_with('/');
    let mut attrs: Vec<(String, String)> = parse_attrs(head.trim_end_matches('/'))
        .into_iter()
        .filter(|(k, _)| !matches!(k.as_str(), "width" | "height" | "class" | "style"))
        .collect();
    let class = match kind {
        SvgKind::MathInline => "helia-math-svg helia-math-inline",
        SvgKind::MathBlock => "helia-math-svg helia-math-block",
        SvgKind::Fragment => "helia-typst-svg",
    };
    attrs.insert(0, ("class".into(), class.into()));
    attrs.push(("width".into(), format!("{}em", em(width_pt))));
    attrs.push(("height".into(), format!("{}em", em(height_pt))));
    if let Some(b) = baseline_pt {
        let depth = height_pt - b;
        attrs.push(("style".into(), format!("vertical-align: -{}em", em(depth))));
    }
    attrs.push(("role".into(), "img".into()));
    let mut new_head = String::from("<svg");
    for (k, v) in attrs {
        new_head.push(' ');
        new_head.push_str(&k);
        new_head.push_str("=\"");
        new_head.push_str(&v);
        new_head.push('"');
    }
    if self_closing {
        new_head.push('/');
    }
    format!("{}{}{}", &s[..start], new_head, &s[end..])
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let q = after.chars().next().unwrap_or('"');
        if q != '"' && q != '\'' {
            break;
        }
        let Some(close) = after[1..].find(q) else { break };
        out.push((key, after[1..1 + close].to_string()));
        rest = after[close + 2..].trim_start();
    }
    out
}

/// Prefix every `id="X"` and every reference `#X` (in `href`, `xlink:href`
/// and `url(#X)`) with `prefix`.
pub fn prefix_ids(s: &str, prefix: &str) -> String {
    let mut out = s.to_string();
    for (pat, close) in [("id=\"", "\""), ("href=\"#", "\""), ("url(#", ")")] {
        let mut res = String::with_capacity(out.len() + 64);
        let mut rest = out.as_str();
        while let Some(i) = rest.find(pat) {
            // `id="` must be a whole attribute name (not `data-id="`...).
            let whole = pat != "id=\"" || rest[..i].ends_with(char::is_whitespace);
            res.push_str(&rest[..i + pat.len()]);
            rest = &rest[i + pat.len()..];
            if whole && rest.find(close).is_some() {
                res.push_str(prefix);
            }
        }
        res.push_str(rest);
        out = res;
    }
    out
}

/// Replace every `id="..."` value and `#ref` with a placeholder, for
/// snapshot tests.
pub fn strip_ids(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    loop {
        let next =
            ["id=\"", "href=\"#", "url(#"].iter().filter_map(|p| rest.find(p).map(|i| (i, *p))).min_by_key(|(i, _)| *i);
        let Some((i, pat)) = next else { break };
        let close = if pat == "url(#" { ')' } else { '"' };
        out.push_str(&rest[..i + pat.len()]);
        rest = &rest[i + pat.len()..];
        let j = rest.find(close).unwrap_or(rest.len());
        out.push('_');
        rest = &rest[j..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_root_and_colors() {
        let raw = r##"<svg class="typst-doc" viewBox="0 0 10 5" width="10pt" height="5pt" xmlns="http://www.w3.org/2000/svg"><defs><symbol id="g1"/></defs><g fill="#000000"><use xlink:href="#g1"/></g><path data-id="x" stroke="#000000" clip-path="url(#c1)"/></svg>"##;
        let out = postprocess(raw, 10.0, 5.0, Some(4.0), SvgKind::MathInline);
        assert!(out.starts_with("<svg class=\"helia-math-svg helia-math-inline\""), "{out}");
        assert!(out.contains("width=\"1em\""));
        assert!(out.contains("height=\"0.5em\""));
        assert!(out.contains("vertical-align: -0.1em"));
        assert!(out.contains("fill=\"currentColor\""));
        assert!(out.contains("stroke=\"currentColor\""));
        assert!(!out.contains("#000000"));
        let p = format!("helia{}-", &blake3::hash(raw.as_bytes()).to_hex()[..8]);
        assert!(out.contains(&format!("id=\"{p}g1\"")));
        assert!(out.contains(&format!("href=\"#{p}g1\"")));
        assert!(out.contains(&format!("url(#{p}c1)")));
        assert!(out.contains("data-id=\"x\""));
        let stripped = strip_ids(&out);
        assert!(stripped.contains("id=\"_\"") && stripped.contains("href=\"#_\"") && stripped.contains("url(#_)"));
    }
}
