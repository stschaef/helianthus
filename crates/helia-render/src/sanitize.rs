//! Allowlist sanitization of untrusted HTML and SVG (extern results and
//! `helia.html` elements).
//!
//! Both sanitizers are built on [`ammonia`], which parses with `html5ever`
//! and re-serializes only allowlisted elements and attributes. Guarantees:
//!
//! - `<script>`, `<style>`, `<foreignObject>`, `<iframe>`, animation elements
//!   and similar are removed *with their contents*;
//! - every `on*` event attribute and every `style` attribute is dropped;
//! - `javascript:` (and any non-`http`/`https`/`mailto`) URLs are dropped;
//! - in SVG, `href`/`xlink:href` must be a same-document fragment (`#id`),
//!   except `data:image/*` on `<image>`; presentation attributes containing
//!   `url(..)` must point at a fragment (`url(#id)`).

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::Builder;

use crate::escape::url_is_safe;

/// Tags removed together with their content by both sanitizers.
const CLEAN_CONTENT: &[&str] = &[
    "script",
    "style",
    "foreignObject",
    "foreignobject",
    "iframe",
    "object",
    "embed",
    "noscript",
    "template",
    "textarea",
    "title",
    "xmp",
    "noembed",
    "noframes",
    "plaintext",
    "animate",
    "animateMotion",
    "animateTransform",
    "set",
    "handler",
    "listener",
];

/// HTML tags allowed in sanitized HTML (ammonia's default set plus a few
/// structural elements).
pub(crate) const HTML_TAGS: &[&str] = &[
    "a",
    "abbr",
    "acronym",
    "area",
    "article",
    "aside",
    "b",
    "bdi",
    "bdo",
    "blockquote",
    "br",
    "caption",
    "center",
    "cite",
    "code",
    "col",
    "colgroup",
    "data",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "map",
    "mark",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "rp",
    "rt",
    "rtc",
    "ruby",
    "s",
    "samp",
    "section",
    "small",
    "span",
    "strike",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "th",
    "thead",
    "time",
    "tr",
    "tt",
    "u",
    "ul",
    "var",
    "wbr",
];

/// Phrasing (inline) tags among [`HTML_TAGS`].
pub(crate) const PHRASING_TAGS: &[&str] = &[
    "a", "abbr", "acronym", "b", "bdi", "bdo", "br", "cite", "code", "data", "del", "dfn", "em", "i", "img", "ins",
    "kbd", "mark", "q", "rp", "rt", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub", "sup", "time",
    "tt", "u", "var", "wbr",
];

/// Void elements (no closing tag).
pub(crate) const VOID_TAGS: &[&str] = &["area", "br", "col", "hr", "img", "wbr"];

/// Attributes allowed on every HTML tag.
pub(crate) const HTML_GENERIC_ATTRS: &[&str] = &["class", "id", "title", "lang", "dir", "role"];

/// Attributes allowed on specific HTML tags.
pub(crate) const HTML_TAG_ATTRS: &[(&str, &[&str])] = &[
    ("a", &["href", "hreflang"]),
    ("bdo", &["dir"]),
    ("blockquote", &["cite"]),
    ("col", &["align", "char", "charoff", "span"]),
    ("colgroup", &["align", "char", "charoff", "span"]),
    ("data", &["value"]),
    ("del", &["cite", "datetime"]),
    ("details", &["open"]),
    ("hr", &["align", "size", "width"]),
    ("img", &["align", "alt", "height", "src", "width"]),
    ("ins", &["cite", "datetime"]),
    ("ol", &["start", "type", "reversed"]),
    ("li", &["value"]),
    ("q", &["cite"]),
    ("table", &["align", "char", "charoff", "summary"]),
    ("tbody", &["align", "char", "charoff"]),
    ("td", &["align", "char", "charoff", "colspan", "headers", "rowspan"]),
    ("tfoot", &["align", "char", "charoff"]),
    ("th", &["align", "char", "charoff", "colspan", "headers", "rowspan", "scope"]),
    ("thead", &["align", "char", "charoff"]),
    ("time", &["datetime"]),
    ("tr", &["align", "char", "charoff"]),
];

/// Attribute name prefixes allowed on every HTML tag.
pub(crate) const HTML_ATTR_PREFIXES: &[&str] = &["data-", "aria-"];

const SVG_TAGS: &[&str] = &[
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "textPath",
    "desc",
    "metadata",
    "clipPath",
    "mask",
    "pattern",
    "marker",
    "linearGradient",
    "radialGradient",
    "stop",
    "filter",
    "feBlend",
    "feColorMatrix",
    "feComposite",
    "feFlood",
    "feGaussianBlur",
    "feMerge",
    "feMergeNode",
    "feOffset",
    "image",
    "switch",
    "view",
];

const SVG_ATTRS: &[&str] = &[
    "id",
    "class",
    "xmlns",
    "version",
    "viewBox",
    "preserveAspectRatio",
    "width",
    "height",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "fx",
    "fy",
    "d",
    "points",
    "pathLength",
    "transform",
    "fill",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "stroke",
    "stroke-width",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-opacity",
    "opacity",
    "color",
    "clip-path",
    "clipPathUnits",
    "mask",
    "maskUnits",
    "maskContentUnits",
    "marker-start",
    "marker-mid",
    "marker-end",
    "markerWidth",
    "markerHeight",
    "markerUnits",
    "refX",
    "refY",
    "orient",
    "patternUnits",
    "patternContentUnits",
    "patternTransform",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "offset",
    "stop-color",
    "stop-opacity",
    "filter",
    "filterUnits",
    "primitiveUnits",
    "in",
    "in2",
    "result",
    "stdDeviation",
    "dx",
    "dy",
    "mode",
    "operator",
    "k1",
    "k2",
    "k3",
    "k4",
    "values",
    "type",
    "flood-color",
    "flood-opacity",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "text-anchor",
    "dominant-baseline",
    "alignment-baseline",
    "baseline-shift",
    "letter-spacing",
    "word-spacing",
    "text-decoration",
    "textLength",
    "lengthAdjust",
    "startOffset",
    "rotate",
    "visibility",
    "display",
    "overflow",
    "vector-effect",
    "shape-rendering",
    "image-rendering",
    "role",
    "aria-label",
    "aria-hidden",
    "focusable",
    "href",
];

/// Remove `<?xml ..?>` prologs and `<!DOCTYPE ..>` declarations, which
/// ammonia would otherwise turn into text or comments.
fn strip_prolog(s: &str) -> Cow<'_, str> {
    let mut t = s.trim_start();
    let mut changed = false;
    loop {
        if (t.starts_with("<?") || t.starts_with("<!DOCTYPE") || t.starts_with("<!doctype"))
            && let Some(end) = t.find('>')
        {
            t = t[end + 1..].trim_start();
            changed = true;
            continue;
        }
        break;
    }
    if changed { Cow::Owned(t.to_string()) } else { Cow::Borrowed(s) }
}

fn value_has_external_url(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    let mut rest = lower.as_str();
    while let Some(i) = rest.find("url(") {
        let after = rest[i + 4..].trim_start().trim_start_matches(['"', '\'']);
        if !after.starts_with('#') {
            return true;
        }
        rest = &rest[i + 4..];
    }
    false
}

/// Sanitize untrusted HTML with an allowlist: common text-level and
/// structural tags, `class`/`id`/`title`/`lang`/`dir`/`role`, `data-*` and
/// `aria-*` attributes, and `http`/`https`/`mailto`/relative URLs. Scripts,
/// styles, event handlers and embedded SVG/MathML are removed.
pub fn sanitize_html(s: &str) -> String {
    let tag_attrs: HashMap<&str, HashSet<&str>> =
        HTML_TAG_ATTRS.iter().map(|(t, a)| (*t, a.iter().copied().collect())).collect();
    Builder::empty()
        .tags(HTML_TAGS.iter().copied().collect())
        .clean_content_tags(CLEAN_CONTENT.iter().copied().collect())
        .generic_attributes(HTML_GENERIC_ATTRS.iter().copied().collect())
        .generic_attribute_prefixes(HTML_ATTR_PREFIXES.iter().copied().collect())
        .tag_attributes(tag_attrs)
        .url_schemes(["http", "https", "mailto"].into_iter().collect())
        .link_rel(Some("noopener noreferrer"))
        .strip_comments(true)
        .attribute_filter(|_el, attr, value| {
            if attr.starts_with("on") || value_has_external_url(value) { None } else { Some(Cow::Borrowed(value)) }
        })
        .clean(s)
        .to_string()
}

/// Sanitize an untrusted SVG document or fragment: SVG shape, text,
/// gradient, clip, mask, marker and basic filter elements with presentation
/// attributes; no scripts, styles, `foreignObject`, animation, links out of
/// the document, or event handlers.
pub fn sanitize_svg(s: &str) -> String {
    let src = strip_prolog(s);
    Builder::empty()
        .tags(SVG_TAGS.iter().copied().collect())
        .clean_content_tags(CLEAN_CONTENT.iter().copied().collect())
        .generic_attributes(SVG_ATTRS.iter().copied().collect())
        .url_schemes(["data"].into_iter().collect())
        .link_rel(None)
        .strip_comments(true)
        .attribute_filter(|el, attr, value| {
            if attr.starts_with("on") || value_has_external_url(value) {
                return None;
            }
            if attr == "href" {
                let v = value.trim();
                let ok = v.starts_with('#') || (el == "image" && url_is_safe(v, true) && v.starts_with("data:"));
                return ok.then_some(Cow::Borrowed(value));
            }
            Some(Cow::Borrowed(value))
        })
        .clean(&src)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_basic() {
        let out = sanitize_html(r#"<p class="x" onclick="evil()">hi<script>alert(1)</script></p>"#);
        assert_eq!(out, r#"<p class="x">hi</p>"#);
    }

    #[test]
    fn svg_basic() {
        let out = sanitize_svg(
            r##"<?xml version="1.0"?><svg viewBox="0 0 10 10" onload="x()"><use xlink:href="#g1"/><use href="http://evil/x.svg#a"/><script>1</script><foreignObject><div>x</div></foreignObject></svg>"##,
        );
        assert!(out.starts_with("<svg"), "{out}");
        assert!(out.contains("viewBox"), "{out}");
        assert!(out.contains("#g1"), "{out}");
        assert!(!out.contains("evil"), "{out}");
        assert!(!out.contains("script"), "{out}");
        assert!(!out.contains("div"), "{out}");
    }
}
