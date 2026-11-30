//! Publishing side of helia-to-helia transclusion: `<id>.content.json`, the
//! entry's transcluded content with everything a remote project cannot
//! resolve made self-contained (extern islands replaced by their results,
//! assets by URLs). Written by helia-build next to every page.

use helia_core::{Block, Content, ExternRequest, ExternResult, ImageSrc, Inline, Symbol};

use crate::extract::{html_block, html_inline, text};
use crate::forester::ContentDoc;

/// Build the content document of one entry. `extern_result` looks up the
/// cached result of an island (never runs anything).
pub fn content_doc(
    id: &str,
    title: Option<Vec<Inline>>,
    kind: &str,
    taxon: Option<String>,
    url: &str,
    content: &Content,
    extern_result: &dyn Fn(&ExternRequest) -> Option<ExternResult>,
) -> Vec<u8> {
    let p = Publisher { extern_result };
    let title_text = title.as_ref().map(|t| Content::Inline(t.clone()).plain_text()).unwrap_or_default();
    let doc = ContentDoc {
        format: "helia-content".into(),
        version: 1,
        id: id.to_string(),
        title: title.map(|t| Content::Inline(p.inlines(t))),
        title_text,
        kind: kind.to_string(),
        taxon,
        url: url.to_string(),
        content: p.content(content.clone()),
    };
    let mut v = serde_json::to_vec(&doc).unwrap_or_default();
    v.push(b'\n');
    v
}

struct Publisher<'a> {
    extern_result: &'a dyn Fn(&ExternRequest) -> Option<ExternResult>,
}

impl Publisher<'_> {
    fn content(&self, c: Content) -> Content {
        match c {
            Content::Block(b) => Content::Block(b.into_iter().map(|x| self.block(x)).collect()),
            Content::Inline(i) => Content::Inline(self.inlines(i)),
        }
    }

    fn block(&self, b: Block) -> Block {
        match b {
            Block::Island(req) => match (self.extern_result)(&req) {
                Some(ExternResult::Svg(s)) => Block::Group {
                    role: Symbol::new("ext-svg"),
                    attrs: vec![(Symbol::new("svg"), helia_render::sanitize_svg(&s))],
                    body: Content::Block(vec![]),
                },
                Some(ExternResult::Html(h)) => html_block(h.to_string(), ""),
                Some(ExternResult::Text(t)) => Block::Raw { lang: None, text: t },
                Some(ExternResult::Json(v)) => {
                    Block::Raw { lang: Some("json".into()), text: v.to_json().to_string().into() }
                }
                Some(ExternResult::Asset(a)) => Block::Image { src: ImageSrc::Asset(a), alt: None },
                _ => Block::Paragraph(vec![text(format!("[{}]", req.spec.name))]),
            },
            Block::Paragraph(i) => Block::Paragraph(self.inlines(i)),
            Block::List { marker, tight, items } => {
                Block::List { marker, tight, items: items.into_iter().map(|c| self.content(c)).collect() }
            }
            Block::Enum { numbering, start, tight, items } => Block::Enum {
                numbering,
                start,
                tight,
                items: items
                    .into_iter()
                    .map(|i| helia_core::EnumItem { number: i.number, body: self.content(i.body) })
                    .collect(),
            },
            Block::Quote { attribution, body } => {
                Block::Quote { attribution: attribution.map(|a| self.inlines(a)), body: self.content(body) }
            }
            Block::Figure { body, caption, kind } => {
                Block::Figure { body: self.content(body), caption: caption.map(|c| self.inlines(c)), kind }
            }
            Block::Group { role, attrs, body } => Block::Group { role, attrs, body: self.content(body) },
            Block::Labelled { label, body } => Block::Labelled { label, body: Box::new(self.block(*body)) },
            Block::Html { body, .. } => {
                Block::Group { role: Symbol::new("html"), attrs: vec![], body: self.content(body) }
            }
            Block::Widget { slot, name, .. } => match slot {
                Some(s) => self.block(Block::Group { role: Symbol::new("widget-slot"), attrs: vec![], body: s }),
                None => Block::Paragraph(vec![text(format!("[widget: {name}]"))]),
            },
            Block::Heading { level, body, numbering, outlined } => {
                Block::Heading { level, body: self.inlines(body), numbering, outlined }
            }
            other => other,
        }
    }

    fn inlines(&self, is: Vec<Inline>) -> Vec<Inline> {
        is.into_iter()
            .map(|i| match i {
                Inline::Island(req) => match (self.extern_result)(&req) {
                    Some(ExternResult::Svg(s)) => Inline::Span {
                        role: Symbol::new("ext-svg"),
                        attrs: vec![(Symbol::new("svg"), helia_render::sanitize_svg(&s))],
                        body: vec![],
                    },
                    Some(ExternResult::Html(h)) => html_inline(h.to_string(), ""),
                    Some(ExternResult::Text(t)) => Inline::RawSpan { lang: None, text: t },
                    _ => text(format!("[{}]", req.spec.name)),
                },
                Inline::Emph(b) => Inline::Emph(self.inlines(b)),
                Inline::Strong(b) => Inline::Strong(self.inlines(b)),
                Inline::Link { url, body } => Inline::Link { url, body: self.inlines(body) },
                Inline::Span { role, attrs, body } => Inline::Span { role, attrs, body: self.inlines(body) },
                Inline::Html { body, .. } => {
                    Inline::Span { role: Symbol::new("html"), attrs: vec![], body: self.inlines(body) }
                }
                Inline::Widget { slot, name, .. } => match slot {
                    Some(s) => Inline::Span { role: Symbol::new("widget-slot"), attrs: vec![], body: self.inlines(s) },
                    None => text(format!("[widget: {name}]")),
                },
                Inline::Footnote(c) => Inline::Footnote(self.content(c)),
                other => other,
            })
            .collect()
    }
}
