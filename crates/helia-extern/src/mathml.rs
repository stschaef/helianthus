//! Extraction of the `<math>` element from typst's HTML output (MathML math
//! for site pages, see [`crate::TypstWorld::render_math_html`]).

use std::borrow::Cow;

/// File name of [`math_font`] next to the theme stylesheet (`theme.css`
/// refers to it).
pub const MATH_FONT_FILE: &str = "NewCMMath-Regular.otf";

/// New Computer Modern Math (regular), the math font typst uses, from the
/// embedded typst fonts: site pages with MathML use it as a web font so
/// formulas look like the SVG and PDF output. GUST Font License (see
/// `third-party/typst-assets-NOTICE.txt`); shipped unmodified.
pub fn math_font() -> &'static [u8] {
    static FONT: std::sync::OnceLock<&'static [u8]> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        typst_assets::fonts()
            .find(|data| {
                typst::text::Font::new(typst::foundations::Bytes::new(*data), 0).is_some_and(|f| {
                    let info = f.info();
                    info.family == "New Computer Modern Math" && info.variant.weight.to_number() == 400
                })
            })
            .unwrap_or_default()
    })
}

/// MathML Core elements (plus `semantics`/`annotation`) accepted in
/// extracted math. Anything else (HTML such as `span`, `img` or an embedded
/// `svg` frame) makes [`extract`] give up so the caller falls back to SVG.
const MATHML_TAGS: &[&str] = &[
    "math",
    "annotation",
    "annotation-xml",
    "maction",
    "merror",
    "mfrac",
    "mi",
    "mmultiscripts",
    "mn",
    "mo",
    "mover",
    "mpadded",
    "mphantom",
    "mprescripts",
    "mroot",
    "mrow",
    "ms",
    "mspace",
    "msqrt",
    "mstyle",
    "msub",
    "msubsup",
    "msup",
    "mtable",
    "mtd",
    "mtext",
    "mtr",
    "munder",
    "munderover",
    "none",
    "semantics",
];

/// Styling that typst's HTML export drops without a warning (text colour,
/// size and font, colour values); a formula that names one of these is
/// rendered as SVG. Only the formula's own source is checked: a macro
/// imported from elsewhere that colours its output is not detected.
const DROPPED_STYLE: &[&str] =
    &["text", "fill", "stroke", "highlight", "rgb", "luma", "cmyk", "oklab", "oklch", "color"];

/// The first style name in `src` (as an identifier outside string
/// literals) that MathML output would silently lose, if any.
pub fn dropped_style(src: &str) -> Option<&'static str> {
    // Blank out string literals (`"text in math"`).
    let mut code = String::with_capacity(src.len());
    let (mut in_str, mut prev) = (false, '\0');
    for c in src.chars() {
        if c == '"' && prev != '\\' {
            in_str = !in_str;
            code.push(' ');
        } else {
            code.push(if in_str { ' ' } else { c });
        }
        prev = if prev == '\\' && c == '\\' { '\0' } else { c };
    }
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '-';
    let mut words = code.split(|c: char| !ident(c));
    words.find_map(|w| DROPPED_STYLE.iter().copied().find(|t| *t == w))
}

/// The single `<math>` element of a typst HTML document compiled from one
/// equation, or `None` when the body holds anything else or the math
/// contains non-MathML elements.
pub fn extract(html: &str) -> Option<String> {
    let body_start = html.find("<body>")? + "<body>".len();
    let body_end = html.rfind("</body>")?;
    let mut body = html.get(body_start..body_end)?.trim();
    // Inline equations are wrapped in a paragraph.
    if let Some(inner) = body.strip_prefix("<p>").and_then(|b| b.strip_suffix("</p>")) {
        body = inner.trim();
    }
    if !body.starts_with("<math") || !body.ends_with("</math>") || body.matches("<math").count() != 1 {
        return None;
    }
    all_tags_mathml(body).then(|| body.to_string())
}

/// Adjust typst's MathML for how browsers lay it out (MathML Core in
/// Chromium, Firefox and Safari), so it looks like typst's own layout:
///
/// - Paired delimiters around short content do not stretch. Typst emits a
///   matched pair such as `(x)` as `<mrow><mo>(</mo>..<mo>)</mo></mrow>`
///   and leaves sizing to the browser, and MathML Core gives a stretchy
///   operator the inline size of its widest size variant (the stretch size
///   is unknown when the line is laid out), so with TeX-style math fonts
///   `(x)` renders as `( x )`. Typst keeps delimiters at their natural size
///   unless the content is taller, so pairs whose content has nothing taller
///   than a line (fractions, tables, radicals, limits, large operators with
///   scripts) get `stretchy="false"`; the others keep stretching.
/// - A row of text and one operator (`"Nat" -> "Bool"`) would be an
///   "embellished operator" (MathML Core counts `mtext` as space-like), so
///   the operator's spacing lands outside the row. Such text becomes `mi`
///   (`mathvariant="normal"` for a single character, which `mi` would
///   italicize).
/// - Accents use spacing marks (`ˆ`, U+02C6) instead of the combining
///   marks typst writes (U+0302), which browsers misplace.
/// - Primes (`t'`, a superscript `′` in typst's MathML) sit on the base
///   line: the prime glyph is already drawn high, and browsers would raise
///   it again.
/// - `space` (`<mi> </mi>`, trimmed to nothing by browsers) becomes a
///   no-break space of the same width.
///
/// Input that does not parse is returned unchanged.
pub fn polish(math: &str) -> String {
    let Some(mut nodes) = parse(math) else { return math.to_string() };
    for n in &mut nodes {
        n.polish();
    }
    let mut out = String::with_capacity(math.len() + 64);
    for n in &nodes {
        n.write(&mut out);
    }
    out
}

/// A parsed MathML node (typst's encoder output: every element closed or
/// self-closing, text escaped).
enum Node<'a> {
    Text(Cow<'a, str>),
    Element { open: Cow<'a, str>, name: Cow<'a, str>, children: Vec<Node<'a>>, close: bool },
}

/// The spacing form of a combining accent.
fn spacing_accent(mark: &str) -> Option<&'static str> {
    Some(match mark {
        "\u{300}" => "\u{60}",
        "\u{301}" => "\u{b4}",
        "\u{302}" => "\u{2c6}",
        "\u{303}" => "\u{2dc}",
        "\u{304}" => "\u{af}",
        "\u{306}" => "\u{2d8}",
        "\u{307}" => "\u{2d9}",
        "\u{308}" => "\u{a8}",
        "\u{30a}" => "\u{2da}",
        "\u{30c}" => "\u{2c7}",
        _ => return None,
    })
}

fn parse(s: &str) -> Option<Vec<Node<'_>>> {
    fn elements<'a>(s: &'a str, pos: &mut usize, parent: Option<&str>) -> Option<Vec<Node<'a>>> {
        let mut out = Vec::new();
        while *pos < s.len() {
            let rest = &s[*pos..];
            if let Some(after) = rest.strip_prefix("</") {
                let end = after.find('>')?;
                if Some(&after[..end]) != parent {
                    return None;
                }
                *pos += 2 + end + 1;
                return Some(out);
            }
            if rest.starts_with('<') {
                let end = rest.find('>')?;
                let open = &rest[..=end];
                let inner = &rest[1..end];
                let name_end = inner.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inner.len());
                let name = &inner[..name_end];
                *pos += end + 1;
                let (children, close) =
                    if inner.ends_with('/') { (vec![], false) } else { (elements(s, pos, Some(name))?, true) };
                out.push(Node::Element { open: open.into(), name: name.into(), children, close });
            } else {
                let end = rest.find('<').unwrap_or(rest.len());
                out.push(Node::Text(rest[..end].into()));
                *pos += end;
            }
        }
        parent.is_none().then_some(out)
    }
    elements(s, &mut 0, None)
}

impl Node<'_> {
    fn name(&self) -> &str {
        match self {
            Node::Element { name, .. } => name,
            Node::Text(_) => "",
        }
    }

    fn has_attr(&self, attr: &str) -> bool {
        matches!(self, Node::Element { open, .. } if open.contains(&format!(" {attr}=")))
    }

    fn children(&self) -> &[Node<'_>] {
        match self {
            Node::Element { children, .. } => children,
            Node::Text(_) => &[],
        }
    }

    fn text(&self) -> String {
        match self {
            Node::Text(t) => t.to_string(),
            Node::Element { children, .. } => children.iter().map(Node::text).collect(),
        }
    }

    /// Whether this node is taller than a line of math.
    fn is_tall(&self) -> bool {
        let tall = match self.name() {
            "mfrac" | "mtable" | "msqrt" | "mroot" | "munderover" => true,
            "mover" => !self.has_attr("accent"),
            "munder" => !self.has_attr("accentunder"),
            // Large operators with scripts (`sum_i`, `integral_0^1`).
            "msub" | "msup" | "msubsup" | "mmultiscripts" => self.children().first().is_some_and(|c| c.name() == "mo"),
            _ => false,
        };
        tall || self.children().iter().any(Node::is_tall)
    }

    /// MathML Core "space-like" elements.
    fn is_space_like(&self) -> bool {
        match self {
            Node::Text(t) => t.trim().is_empty(),
            Node::Element { name, children, .. } => match &**name {
                "mtext" | "mspace" => true,
                "mrow" | "mstyle" | "mphantom" | "mpadded" => children.iter().all(Node::is_space_like),
                _ => false,
            },
        }
    }

    fn set_attr(&mut self, attr: &str) {
        if let Node::Element { open, .. } = self {
            let at = open.len() - if open.ends_with("/>") { 2 } else { 1 };
            let mut o = open.to_string();
            o.insert_str(at, &format!(" {attr}"));
            *open = o.into();
        }
    }

    fn polish(&mut self) {
        // Children first: a space turned into text counts as space-like.
        if let Node::Element { children, .. } = self {
            for c in children.iter_mut() {
                c.polish();
            }
        }
        if self.name() == "mi" && self.children().len() == 1 && self.text() == " " {
            *self = Node::Element {
                open: "<mtext>".into(),
                name: "mtext".into(),
                children: vec![Node::Text("\u{a0}".into())],
                close: true,
            };
            return;
        }
        // `t'`: typst writes `<msup><mi>t</mi><mo>′</mo></msup>`; browsers
        // raise the prime glyph (already drawn high) a second time.
        if self.name() == "msup"
            && let [_, p] = self.children()
            && p.name() == "mo"
            && !p.text().is_empty()
            && p.text().chars().all(|c| matches!(c, '′' | '″' | '‴' | '⁗'))
            && let Node::Element { open, name, children, .. } = self
        {
            *open = "<mrow>".into();
            *name = "mrow".into();
            children[1].set_attr("lspace=\"0em\" rspace=\"0em\"");
            return;
        }
        // Accents: typst writes combining marks (U+0302); browsers place the
        // spacing forms (U+02C6) over the base correctly.
        if self.name() == "mover"
            && self.has_attr("accent")
            && let Node::Element { children, .. } = self
            && let [_, Node::Element { name, children: mark, .. }] = &mut children[..]
            && *name == "mo"
            && let [Node::Text(t)] = &mut mark[..]
            && let Some(spacing) = spacing_accent(t)
        {
            *t = spacing.into();
            return;
        }
        let Node::Element { name, children, .. } = self else { return };
        if *name != "mrow" {
            return;
        }
        // A row of text and exactly one operator.
        let solid: Vec<usize> = (0..children.len()).filter(|&i| !children[i].is_space_like()).collect();
        if solid.len() == 1 && children[solid[0]].name() == "mo" {
            for c in children.iter_mut() {
                if let Node::Element { open, name, children: text, .. } = c
                    && *name == "mtext"
                    && *open == "<mtext>"
                {
                    let t: String = text.iter().map(Node::text).collect();
                    *open = if t.chars().count() == 1 { "<mi mathvariant=\"normal\">" } else { "<mi>" }.into();
                    *name = "mi".into();
                }
            }
        }
        // Paired delimiters around short content.
        let n = children.len();
        let fenced = n >= 3
            && children[0].name() == "mo"
            && children[n - 1].name() == "mo"
            && !children[0].has_attr("stretchy")
            && !children[n - 1].has_attr("stretchy")
            && !children[1..n - 1].iter().any(Node::is_tall);
        if fenced {
            children[0].set_attr("stretchy=\"false\"");
            children[n - 1].set_attr("stretchy=\"false\"");
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            Node::Text(t) => out.push_str(t),
            Node::Element { open, name, children, close } => {
                out.push_str(open);
                for c in children {
                    c.write(out);
                }
                if *close {
                    out.push_str("</");
                    out.push_str(name);
                    out.push('>');
                }
            }
        }
    }
}

/// The `<style>` typst puts in the head of documents with math (its
/// equation CSS), if any.
pub fn extract_style(html: &str) -> Option<&str> {
    let head_end = html.find("</head>")?;
    let head = &html[..head_end];
    let start = head.find("<style>")? + "<style>".len();
    let end = head[start..].find("</style>")? + start;
    Some(head[start..end].trim())
}

fn all_tags_mathml(s: &str) -> bool {
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let name_part = rest.strip_prefix('/').unwrap_or(rest);
        let end = name_part.find(|c: char| c.is_whitespace() || c == '>' || c == '/').unwrap_or(name_part.len());
        let name = &name_part[..end];
        if !MATHML_TAGS.contains(&name) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(body: &str) -> String {
        format!("<!DOCTYPE html><html><head><style>mfrac {{ x: y }}</style></head><body>{body}</body></html>")
    }

    #[test]
    fn dropped_style_matches_identifiers_only() {
        assert_eq!(dropped_style("#text(fill: red)[x] + y"), Some("text"));
        assert_eq!(dropped_style("x + #box(stroke: 1pt)[y]"), Some("stroke"));
        assert_eq!(dropped_style("x \"text in math, fill\" y"), None);
        assert_eq!(dropped_style("#text(\"a\\\"\", fill: red)"), Some("text"));
        assert_eq!(dropped_style("context(x) + textbf(y) + x_\"fill-in\""), None);
        assert_eq!(dropped_style("sum_(i=0)^n i"), None);
    }

    #[test]
    fn short_fences_do_not_stretch() {
        let m = "<math><mi>f</mi><mrow><mo>(</mo><mi>x</mi><mo>)</mo></mrow><mspace width=\"1em\"/></math>";
        assert_eq!(
            polish(m),
            "<math><mi>f</mi><mrow><mo stretchy=\"false\">(</mo><mi>x</mi><mo stretchy=\"false\">)</mo></mrow><mspace width=\"1em\"/></math>"
        );
        // Tall content keeps stretchy delimiters; an accent is not tall.
        let t = "<math><mrow><mo>(</mo><mfrac><mi>a</mi><mi>b</mi></mfrac><mo>)</mo></mrow></math>";
        assert_eq!(polish(t), t);
        let a = "<math><mrow><mo>[</mo><mover accent=\"true\"><mi>x</mi><mo>^</mo></mover><mo>]</mo></mrow></math>";
        assert!(polish(a).matches("stretchy=\"false\"").count() == 2);
        let s = "<math><mrow><mo>(</mo><msub><mo>∑</mo><mi>i</mi></msub><mo>)</mo></mrow></math>";
        assert_eq!(polish(s), s);
        // Unparseable input is returned unchanged.
        assert_eq!(polish("<math><mi>x</mo></math>"), "<math><mi>x</mo></math>");
    }

    #[test]
    fn text_and_one_operator_is_not_an_embellished_operator() {
        let m =
            "<math><mrow><mo>(</mo><mrow><mtext>Nat</mtext><mo>→</mo><mtext>B</mtext></mrow><mo>)</mo></mrow></math>";
        assert_eq!(
            polish(m),
            "<math><mrow><mo stretchy=\"false\">(</mo><mrow><mi>Nat</mi><mo>→</mo><mi mathvariant=\"normal\">B</mi></mrow><mo stretchy=\"false\">)</mo></mrow></math>"
        );
        // Two operators: left alone.
        let t = "<math><mrow><mtext>a</mtext><mo>+</mo><mtext>b</mtext><mo>+</mo></mrow></math>";
        assert_eq!(polish(t), t);
        assert_eq!(
            polish("<math><msup><mi>t</mi><mo>′</mo></msup></math>"),
            "<math><mrow><mi>t</mi><mo lspace=\"0em\" rspace=\"0em\">′</mo></mrow></math>"
        );
        assert_eq!(
            polish("<math><mover accent=\"true\"><mi>x</mi><mo>\u{302}</mo></mover></math>"),
            "<math><mover accent=\"true\"><mi>x</mi><mo>\u{2c6}</mo></mover></math>"
        );
        assert_eq!(
            polish("<math><mi>t</mi><mi> </mi><mi>t</mi></math>"),
            "<math><mi>t</mi><mtext>\u{a0}</mtext><mi>t</mi></math>"
        );
    }

    #[test]
    fn math_font_is_found() {
        let f = math_font();
        assert!(f.len() > 100_000 && f.starts_with(b"OTTO"), "{}", f.len());
    }

    #[test]
    fn extracts_inline_and_block() {
        let m = "<math><mi>x</mi><mo>+</mo><mn>1</mn></math>";
        assert_eq!(extract(&doc(&format!("<p>{m}</p>"))).as_deref(), Some(m));
        let b = "<math display=\"block\"><mfrac><mn>1</mn><mn>2</mn></mfrac></math>";
        assert_eq!(extract(&doc(b)).as_deref(), Some(b));
        assert_eq!(extract_style(&doc(b)), Some("mfrac { x: y }"));
    }

    #[test]
    fn rejects_html_inside_math_and_extra_content() {
        assert!(extract(&doc("<math><mrow><span>x</span></mrow></math>")).is_none());
        assert!(extract(&doc("<math><mtext><svg></svg></mtext></math>")).is_none());
        assert!(extract(&doc("<p>a</p><math><mi>x</mi></math>")).is_none());
        assert!(extract(&doc("<math><mi>x</mi></math><math><mi>y</mi></math>")).is_none());
    }
}
