//! Scene colors: theme-token names (themable in HTML, fixed in PDF) and hex.
//!
//! In HTML a named color prints as `style="fill:var(--helia-scene-NAME, HEX)"`
//! so the page theme (and dark mode) restyles it; `fg` is `currentColor`.
//! PDF output uses the hex fallbacks (typst's SVG renderer has no CSS
//! variables).

/// Named colors: (name, CSS variable, light-theme fallback).
pub const PALETTE: &[(&str, &str, &str)] = &[
    ("fg", "", "#1a1a1a"),
    ("bg", "--helia-bg", "#ffffff"),
    ("accent", "--helia-accent", "#1f5f8b"),
    ("muted", "--helia-muted", "#5c5c5c"),
    ("faint", "--helia-faint", "#8a8a8a"),
    ("red", "--helia-scene-red", "#d1453b"),
    ("orange", "--helia-scene-orange", "#e07b24"),
    ("yellow", "--helia-scene-yellow", "#e0b320"),
    ("green", "--helia-scene-green", "#3a9a4b"),
    ("teal", "--helia-scene-teal", "#1f9a8f"),
    ("blue", "--helia-scene-blue", "#2f6fdb"),
    ("purple", "--helia-scene-purple", "#8150c7"),
    ("pink", "--helia-scene-pink", "#d2508f"),
    ("gray", "--helia-scene-gray", "#8a8a8a"),
    ("white", "", "#ffffff"),
    ("black", "", "#000000"),
];

/// Is `s` a valid color (`none`, a palette name, `#rgb`, `#rrggbb`)?
pub fn valid(s: &str) -> bool {
    s == "none" || PALETTE.iter().any(|(n, _, _)| *n == s) || parse_hex(s).is_some()
}

pub fn parse_hex(s: &str) -> Option<[f64; 3]> {
    let h = s.strip_prefix('#')?;
    let digits: Vec<u32> = h.chars().map(|c| c.to_digit(16)).collect::<Option<_>>()?;
    let (r, g, b) = match digits.len() {
        3 => (digits[0] * 17, digits[1] * 17, digits[2] * 17),
        6 => (digits[0] * 16 + digits[1], digits[2] * 16 + digits[3], digits[4] * 16 + digits[5]),
        _ => return None,
    };
    Some([r as f64, g as f64, b as f64])
}

/// RGB of a color (named colors use their light fallback).
pub fn rgb(s: &str) -> Option<[f64; 3]> {
    match PALETTE.iter().find(|(n, _, _)| *n == s) {
        Some((_, _, hex)) => parse_hex(hex),
        None => parse_hex(s),
    }
}

pub fn hex(c: [f64; 3]) -> String {
    let b = |x: f64| x.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", b(c[0]), b(c[1]), b(c[2]))
}

/// Interpolate two colors; `none` never interpolates (switches at the end).
pub fn lerp(a: &str, b: &str, k: f64) -> Option<String> {
    let (x, y) = (rgb(a)?, rgb(b)?);
    Some(hex([x[0] + (y[0] - x[0]) * k, x[1] + (y[1] - x[1]) * k, x[2] + (y[2] - x[2]) * k]))
}

/// Output target of an SVG frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Html,
    Pdf,
}

/// An SVG paint attribute (` fill="..."` plus, for themed HTML colors, a
/// style declaration). Returns (attribute text, style declaration).
pub fn paint(prop: &str, c: &str, target: Target) -> (String, Option<String>) {
    if c == "none" {
        return (format!(" {prop}=\"none\""), None);
    }
    if c == "fg" {
        return (format!(" {prop}=\"currentColor\""), None);
    }
    match PALETTE.iter().find(|(n, _, _)| *n == c) {
        Some((_, var, hex)) if !var.is_empty() && target == Target::Html => {
            (format!(" {prop}=\"{hex}\""), Some(format!("{prop}:var({var},{hex})")))
        }
        Some((_, _, hex)) => (format!(" {prop}=\"{hex}\""), None),
        None => (format!(" {prop}=\"{}\"", crate::svg::esc(c)), None),
    }
}
