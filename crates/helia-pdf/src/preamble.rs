//! Typst source fragments placed before every printed document.

/// Helper definitions every printed document relies on. Always emitted,
/// independent of the (replaceable) styling preamble.
///
/// - `helia-link(target, url, body)`: an internal link when `target` exists in
///   the document, else an external link to `url` (or plain `body`).
/// - `helia-ref(target, supplement)`: a reference to a label: `ref` for numbered
///   headings/figures, else a link titled by the heading body or supplement.
/// - `helia-placeholder(body)`: a framed note (widgets, missing assets).
/// - `helia-error(code, message)`: an error placeholder.
pub const SUPPORT: &str = r#"#let helia-link(target, url, body) = context {
  if query(target).len() > 0 { link(target, body) } else if url != none { link(url, body) } else { body }
}
#let helia-ref(target, supplement) = context {
  let found = query(target)
  if found.len() == 0 {
    if supplement != none { supplement } else { str(target) }
  } else if supplement != none {
    link(target, supplement)
  } else {
    let el = found.first()
    if el.func() in (heading, figure) and el.at("numbering", default: none) != none { ref(target) }
    else if el.func() == heading { link(target, el.body) }
    else { link(target, str(target)) }
  }
}
#let helia-placeholder(body) = block(width: 100%, inset: 8pt, radius: 3pt, stroke: 0.5pt + luma(160), fill: luma(245), text(size: 0.9em, body))
#let helia-error(code, message) = box(inset: (x: 3pt, y: 1pt), radius: 2pt, stroke: 0.5pt + red, text(fill: red, size: 0.9em)[#code: #message])
"#;

/// Styling used when neither a project nor a kind preamble is configured:
/// A4 pages, the fonts embedded in the typst world (Libertinus Serif, New
/// Computer Modern Math, DejaVu Sans Mono), justified paragraphs.
pub const BASE: &str = r##"#set page(paper: "a4", margin: (x: 2.2cm, y: 2.4cm), numbering: "1")
#set text(font: ("Libertinus Serif", "New Computer Modern"), size: 11pt, lang: "en")
#set par(justify: true)
#show math.equation: set text(font: "New Computer Modern Math")
#show raw: set text(font: "DejaVu Sans Mono", size: 0.85em)
#show raw.where(block: true): block.with(width: 100%, inset: 6pt, radius: 2pt, fill: luma(246))
#show heading: set block(above: 1.4em, below: 0.8em)
#show link: set text(fill: rgb("#1a4f8b"))
#show quote.where(block: true): set block(inset: (left: 1em), stroke: (left: 1pt + luma(180)))
"##;
