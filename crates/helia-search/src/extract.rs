//! Plain text of an entry's body for the index: the body (first-pass
//! content, before the kind's layout adds furniture such as backlinks,
//! related entries or definitions), with headings split out as separate
//! fields carrying their anchors.

use helia_core::{Block, Content, Inline};

use crate::{Heading, MATH_PLACEHOLDER};

/// Body text (whitespace collapsed to single spaces) and headings, in
/// document order. Each formula is one [`MATH_PLACEHOLDER`] in `body`;
/// `math` holds their sources (and whether display math), in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BodyText {
    pub body: String,
    pub headings: Vec<Heading>,
    pub math: Vec<(String, bool)>,
}

/// HTML id of a label on the entry's own page (as helia-render prints it:
/// whitespace becomes `-`).
pub fn anchor_of(label: &str) -> String {
    label.chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect()
}

/// Extract the searchable text of a content tree. Transclusions are left
/// out (the child is its own document), as are widget props, islands,
/// images without alt text, and URLs of links that have a body.
pub fn extract(content: &Content) -> BodyText {
    let mut x = Extractor { raw: String::new(), headings: vec![], math: vec![] };
    x.content(content);
    let mut body = String::with_capacity(x.raw.len());
    for w in x.raw.split_whitespace() {
        if !body.is_empty() {
            body.push(' ');
        }
        body.push_str(w);
    }
    BodyText { body, headings: x.headings, math: x.math }
}

struct Extractor {
    raw: String,
    headings: Vec<Heading>,
    math: Vec<(String, bool)>,
}

impl Extractor {
    fn content(&mut self, c: &Content) {
        match c {
            Content::Block(bs) => {
                for b in bs {
                    self.block(b, None);
                }
            }
            Content::Inline(is) => {
                self.inlines(is);
                self.raw.push('\n');
            }
        }
    }

    fn block(&mut self, b: &Block, label: Option<&str>) {
        match b {
            Block::Heading { level, body, .. } => {
                let mut t = String::new();
                inline_text(body, &mut t);
                let text = t.split_whitespace().collect::<Vec<_>>().join(" ");
                if !text.is_empty() {
                    self.headings.push(Heading { text, anchor: label.map(anchor_of), level: *level });
                }
            }
            Block::Labelled { label, body } => self.block(body, Some(label.as_str())),
            Block::Paragraph(is) => {
                self.inlines(is);
                self.raw.push('\n');
            }
            Block::List { items, .. } => {
                for it in items {
                    self.content(it);
                }
            }
            Block::Enum { items, .. } => {
                for it in items {
                    self.content(&it.body);
                }
            }
            Block::Terms { items, .. } => {
                for it in items {
                    self.inlines(&it.term);
                    self.raw.push_str(": ");
                    self.content(&it.description);
                }
            }
            Block::Quote { attribution, body } => {
                self.content(body);
                if let Some(a) = attribution {
                    self.inlines(a);
                    self.raw.push('\n');
                }
            }
            Block::Figure { body, caption, .. } => {
                self.content(body);
                if let Some(c) = caption {
                    self.inlines(c);
                    self.raw.push('\n');
                }
            }
            Block::Table { header, rows, .. } => {
                for row in header.iter().chain(rows.iter()) {
                    for cell in row {
                        self.content(cell);
                    }
                }
            }
            Block::Raw { text, .. } => {
                self.raw.push_str(text);
                self.raw.push('\n');
            }
            Block::Math { src } => {
                self.raw.push(MATH_PLACEHOLDER);
                self.raw.push('\n');
                self.math.push((src.to_string(), true));
            }
            Block::Html { body, .. } | Block::FootnoteDef { body, .. } | Block::Group { body, .. } => {
                self.content(body)
            }
            Block::Widget { slot: Some(c), .. } => self.content(c),
            Block::Image { alt: Some(a), .. } => {
                self.raw.push_str(a);
                self.raw.push('\n');
            }
            Block::Transclude { .. }
            | Block::Transcluded { .. }
            | Block::Island(_)
            | Block::Widget { slot: None, .. }
            | Block::Pdf { .. }
            | Block::Image { alt: None, .. }
            | Block::Rule
            | Block::Error { .. } => {}
        }
    }

    fn inlines(&mut self, is: &[Inline]) {
        let mut footnotes = Vec::new();
        inline_text_with(is, &mut self.raw, &mut footnotes, Some(&mut self.math));
        for f in footnotes {
            self.raw.push('\n');
            self.content(&f);
        }
    }
}

/// Plain text of inlines (footnotes left out).
pub fn inline_text(is: &[Inline], out: &mut String) {
    let mut ignore = Vec::new();
    inline_text_with(is, out, &mut ignore, None);
}

/// With `math`, each formula is a [`MATH_PLACEHOLDER`] and its source goes to
/// `math`; without, the source stays in the text (headings).
fn inline_text_with(
    is: &[Inline],
    out: &mut String,
    footnotes: &mut Vec<Content>,
    mut math: Option<&mut Vec<(String, bool)>>,
) {
    for i in is {
        match i {
            Inline::Text(t) => out.push_str(t),
            Inline::Emph(v) | Inline::Strong(v) | Inline::Span { body: v, .. } | Inline::Html { body: v, .. } => {
                inline_text_with(v, out, footnotes, math.as_deref_mut())
            }
            Inline::Link { body, url } => {
                if body.is_empty() {
                    out.push_str(url)
                } else {
                    inline_text_with(body, out, footnotes, math.as_deref_mut())
                }
            }
            Inline::EntryLink { body: Some(b), .. } => inline_text_with(b, out, footnotes, math.as_deref_mut()),
            // `@id` (no body): the target's ID, so snippets keep the reference
            // ("See helia-0001." rather than "See ."); titles would go stale here.
            Inline::EntryLink { id, label, body: None } => {
                out.push_str(id.as_str());
                if let Some(l) = label {
                    out.push(':');
                    out.push_str(l.as_str());
                }
            }
            // No spaces around it: the placeholder already separates words.
            Inline::Math { src } if math.is_some() => {
                out.push(MATH_PLACEHOLDER);
                if let Some(m) = math.as_deref_mut() {
                    m.push((src.to_string(), false));
                }
            }
            Inline::RawSpan { text, .. } | Inline::Math { src: text } => {
                out.push(' ');
                out.push_str(text);
                out.push(' ');
            }
            Inline::LabelRef { supplement: Some(s), .. } => inline_text_with(s, out, footnotes, math.as_deref_mut()),
            Inline::Cite { rendered: Some(r), .. } => out.push_str(r),
            Inline::Widget { slot: Some(v), .. } => inline_text_with(v, out, footnotes, math.as_deref_mut()),
            Inline::Image { alt: Some(a), .. } => out.push_str(a),
            Inline::Footnote(c) => footnotes.push(c.clone()),
            Inline::Break => out.push('\n'),
            _ => {}
        }
    }
}

#[cfg(test)]
mod entry_link_tests {
    use helia_core::{EntryId, Inline};

    /// `@id` references (no body) keep their text in snippets.
    #[test]
    fn bodiless_entry_link_is_its_id() {
        let is = vec![
            Inline::Text("See ".into()),
            Inline::EntryLink { id: EntryId::new("t-0002"), label: None, body: None },
            Inline::Text(". Stripe pattern.".into()),
        ];
        let mut s = String::new();
        super::inline_text(&is, &mut s);
        assert_eq!(s, "See t-0002. Stripe pattern.");
    }
}

#[cfg(test)]
mod math_tests {
    use helia_core::{Block, Content, Inline};

    /// Each formula is one placeholder in the body, its source in `math`
    /// (display math marked); a heading keeps its formula's source.
    #[test]
    fn formulas_are_placeholders_with_their_sources() {
        let c = Content::Block(vec![
            Block::Heading {
                level: 1,
                body: vec![Inline::Math { src: "x^2".into() }],
                numbering: None,
                outlined: true,
            },
            Block::Paragraph(vec![
                Inline::Text("Take ".into()),
                Inline::Math { src: "f : A -> B".into() },
                Inline::Text(". Then".into()),
            ]),
            Block::Math { src: "integral_c F c".into() },
        ]);
        let t = super::extract(&c);
        assert_eq!(t.body, "Take \u{FFFC}. Then \u{FFFC}");
        assert_eq!(t.math, vec![("f : A -> B".to_string(), false), ("integral_c F c".to_string(), true)]);
        assert_eq!(t.headings[0].text, "x^2");
    }
}
