//! The content tree: HTML-oriented, typed by category.
//!
//! Layouts and the evaluator build this tree; backends (`helia-render` for HTML,
//! `helia-pdf` for typst) print it. There are no dimensions and no layout state.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::ids::{EntryId, Label, Symbol};
use crate::spec::{AssetRecord, ExternRequest};
use crate::value::Value;

/// Block or inline, the category index of the content type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Category {
    Block,
    Inline,
}

/// A content value: a sequence of blocks, or a sequence of inlines.
///
/// Concatenating inline content with block content wraps the inline run in a
/// paragraph (see [`Content::concat`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Content {
    Block(Vec<Block>),
    Inline(Vec<Inline>),
}

impl Default for Content {
    fn default() -> Self {
        Content::Inline(Vec::new())
    }
}

/// Attributes on a group/span: ordered key/value pairs.
pub type Attrs = Vec<(Symbol, String)>;

/// Block-level elements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Block {
    Paragraph(Vec<Inline>),
    /// `= Heading`. `level` is 1-based and relative to the entry; backends add
    /// the transclusion depth.
    Heading {
        level: u8,
        body: Vec<Inline>,
        numbering: Option<String>,
        outlined: bool,
    },
    /// `- item`. Each item is block content.
    List {
        marker: Option<String>,
        tight: bool,
        items: Vec<Content>,
    },
    /// `+ item` or `1. item`.
    Enum {
        numbering: Option<String>,
        start: u64,
        tight: bool,
        items: Vec<EnumItem>,
    },
    /// `/ Term: description`.
    Terms {
        tight: bool,
        items: Vec<TermItem>,
    },
    /// `#quote(block: true)[..]`.
    Quote {
        attribution: Option<Vec<Inline>>,
        body: Content,
    },
    /// A raw block with an optional language tag. Highlighting is applied by
    /// the backend through `RenderCtx::highlight`.
    Raw {
        lang: Option<String>,
        text: Arc<str>,
    },
    /// Display math `$ ... $` (typst math source, verbatim).
    Math {
        src: Arc<str>,
    },
    /// `#figure(body, caption: ..)`.
    Figure {
        body: Content,
        caption: Option<Vec<Inline>>,
        kind: Option<Symbol>,
    },
    /// `#table(columns: n, ..cells)`; header row is optional.
    Table {
        columns: usize,
        header: Option<Vec<Content>>,
        rows: Vec<Vec<Content>>,
    },
    /// A transclusion node, expanded by the backend (see `expand`).
    Transclude {
        id: EntryId,
        opts: TranscludeOpts,
    },
    /// A transclusion after expansion: the child's content under its title.
    /// Produced only by `expand::expand`.
    Transcluded {
        id: EntryId,
        title: Option<Vec<Inline>>,
        expanded: bool,
        numbered: bool,
        /// Heading shift applied to the body (1 for a direct child).
        depth: u8,
        body: Content,
    },
    /// An extern call in block position.
    Island(ExternRequest),
    /// A widget mount point with JSON-able props and optional slot content.
    Widget {
        name: Symbol,
        props: Value,
        slot: Option<Content>,
    },
    /// Raw HTML element from `helia.html`. Sanitized unless allowed.
    Html {
        tag: Symbol,
        attrs: Attrs,
        body: Content,
    },
    /// `helia.embed-pdf`.
    Pdf {
        asset: AssetRecord,
        page: Option<u32>,
    },
    /// A block image.
    Image {
        src: ImageSrc,
        alt: Option<String>,
    },
    /// A numbered footnote definition. Produced by footnote collection.
    FootnoteDef {
        number: u32,
        body: Content,
    },
    /// A semantic container used by layouts for page furniture (header,
    /// metadata block, backlinks, rail). HTML: `<div class="helia-{role}">`
    /// (or `<section>`/`<nav>`/`<header>`/`<aside>`/`<footer>` when the role is
    /// exactly that word). PDF: the body only.
    Group {
        role: Symbol,
        attrs: Attrs,
        body: Content,
    },
    /// A block carrying a typst label `<name>`.
    Labelled {
        label: Label,
        body: Box<Block>,
    },
    /// A horizontal rule / thematic break.
    Rule,
    /// An error placeholder (runtime error, failed extern, missing child).
    Error {
        code: String,
        message: String,
    },
}

/// One item of an enumeration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnumItem {
    pub number: Option<u64>,
    pub body: Content,
}

/// One item of a term list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TermItem {
    pub term: Vec<Inline>,
    pub description: Content,
}

/// Where an image comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ImageSrc {
    Asset(AssetRecord),
    Url(String),
}

/// Options of `helia.transclude`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TranscludeOpts {
    pub expanded: bool,
    pub numbered: bool,
    pub title: TitleOpt,
    /// Explicit heading level of the transcluded title; `None` is `auto`.
    pub level: Option<u8>,
    /// `section: true`: the title becomes a heading of the including page
    /// (a section of it, not a nested entry), followed by the untitled body.
    #[serde(default)]
    pub section: bool,
}

impl Default for TranscludeOpts {
    fn default() -> Self {
        Self { expanded: true, numbered: true, title: TitleOpt::Auto, level: None, section: false }
    }
}

/// `title: auto | none | [custom]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum TitleOpt {
    #[default]
    Auto,
    None,
    Custom(Vec<Inline>),
}

/// Inline elements.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Inline {
    Text(Arc<str>),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    RawSpan {
        lang: Option<String>,
        text: Arc<str>,
    },
    /// External link.
    Link {
        url: String,
        body: Vec<Inline>,
    },
    /// Link to an entry, or to `<id:label>`. `body: None` means "use the
    /// target's title" (resolved by the backend through `RenderCtx`).
    EntryLink {
        id: EntryId,
        label: Option<Label>,
        body: Option<Vec<Inline>>,
    },
    /// `@name` where `name` is a label in the same entry.
    LabelRef {
        label: Label,
        supplement: Option<Vec<Inline>>,
    },
    /// `@key` or `helia.cite` where `key` is a reference entry.
    /// `rendered` is the formatted citation (e.g. `[1, p. 3]`) filled in by
    /// the elaborator in the second pass via `Host::format_citations`.
    Cite {
        key: EntryId,
        supplement: Option<Vec<Inline>>,
        rendered: Option<String>,
    },
    /// Inline math `$x$` (typst math source, verbatim).
    Math {
        src: Arc<str>,
    },
    /// An extern call in inline position.
    Island(ExternRequest),
    Widget {
        name: Symbol,
        props: Value,
        slot: Option<Vec<Inline>>,
    },
    /// `#footnote[..]`. Backends number and collect these.
    Footnote(Content),
    /// Reference to a collected footnote. Produced by footnote collection.
    FootnoteRef(u32),
    Image {
        src: ImageSrc,
        alt: Option<String>,
    },
    Html {
        tag: Symbol,
        attrs: Attrs,
        body: Vec<Inline>,
    },
    /// Inline counterpart of [`Block::Group`]: `<span class="helia-{role}">`.
    Span {
        role: Symbol,
        attrs: Attrs,
        body: Vec<Inline>,
    },
    /// Forced line break `\`.
    Break,
    Error {
        code: String,
        message: String,
    },
}

impl Content {
    pub fn empty() -> Self {
        Content::default()
    }
    pub fn text(s: impl AsRef<str>) -> Self {
        Content::Inline(vec![Inline::Text(Arc::from(s.as_ref()))])
    }
    pub fn blocks(b: Vec<Block>) -> Self {
        Content::Block(b)
    }
    pub fn inlines(i: Vec<Inline>) -> Self {
        Content::Inline(i)
    }

    pub fn category(&self) -> Category {
        match self {
            Content::Block(_) => Category::Block,
            Content::Inline(_) => Category::Inline,
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Content::Block(b) => b.is_empty(),
            Content::Inline(i) => i.is_empty(),
        }
    }

    /// View as blocks, wrapping an inline run in a paragraph.
    pub fn into_blocks(self) -> Vec<Block> {
        match self {
            Content::Block(b) => b,
            Content::Inline(i) if i.is_empty() => vec![],
            Content::Inline(i) => vec![Block::Paragraph(i)],
        }
    }

    /// View as inlines if this is inline content, or a single paragraph.
    pub fn as_inlines(&self) -> Option<Vec<Inline>> {
        match self {
            Content::Inline(i) => Some(i.clone()),
            Content::Block(b) if b.len() == 1 => match &b[0] {
                Block::Paragraph(i) => Some(i.clone()),
                _ => None,
            },
            Content::Block(b) if b.is_empty() => Some(vec![]),
            _ => None,
        }
    }

    /// Sequence two content values (typst `a + b` on content).
    pub fn concat(self, other: Content) -> Content {
        match (self, other) {
            (Content::Inline(mut a), Content::Inline(b)) => {
                a.extend(b);
                Content::Inline(a)
            }
            (a, b) if a.is_empty() => b,
            (a, b) if b.is_empty() => a,
            (a, b) => {
                let mut v = a.into_blocks();
                v.extend(b.into_blocks());
                Content::Block(v)
            }
        }
    }

    /// Plain text rendering (for titles in JSON, sorting, search, `repr`).
    pub fn plain_text(&self) -> String {
        let mut s = String::new();
        match self {
            Content::Block(b) => {
                for (i, blk) in b.iter().enumerate() {
                    if i > 0 {
                        s.push_str("\n\n");
                    }
                    blk.write_text(&mut s);
                }
            }
            Content::Inline(i) => inlines_text(i, &mut s),
        }
        s
    }
}

/// Plain text of an inline sequence.
pub fn inlines_text(v: &[Inline], s: &mut String) {
    for i in v {
        i.write_text(s);
    }
}

impl Block {
    pub fn write_text(&self, s: &mut String) {
        match self {
            Block::Paragraph(i) | Block::Heading { body: i, .. } => inlines_text(i, s),
            Block::List { items, .. } => {
                for it in items {
                    s.push_str(&it.plain_text());
                    s.push('\n');
                }
            }
            Block::Enum { items, .. } => {
                for it in items {
                    s.push_str(&it.body.plain_text());
                    s.push('\n');
                }
            }
            Block::Terms { items, .. } => {
                for it in items {
                    inlines_text(&it.term, s);
                    s.push_str(": ");
                    s.push_str(&it.description.plain_text());
                    s.push('\n');
                }
            }
            Block::Quote { body, .. }
            | Block::Figure { body, .. }
            | Block::Html { body, .. }
            | Block::FootnoteDef { body, .. }
            | Block::Group { body, .. }
            | Block::Transcluded { body, .. } => s.push_str(&body.plain_text()),
            Block::Raw { text, .. } | Block::Math { src: text } => s.push_str(text),
            Block::Table { header, rows, .. } => {
                for row in header.iter().chain(rows.iter()) {
                    let cells: Vec<_> = row.iter().map(|c| c.plain_text()).collect();
                    s.push_str(&cells.join("\t"));
                    s.push('\n');
                }
            }
            Block::Widget { slot: Some(c), .. } => s.push_str(&c.plain_text()),
            Block::Labelled { body, .. } => body.write_text(s),
            Block::Image { alt: Some(a), .. } => s.push_str(a),
            _ => {}
        }
    }
}

impl Inline {
    pub fn text(s: impl AsRef<str>) -> Self {
        Inline::Text(Arc::from(s.as_ref()))
    }

    pub fn write_text(&self, s: &mut String) {
        match self {
            Inline::Text(t) => s.push_str(t),
            Inline::Emph(v) | Inline::Strong(v) | Inline::Span { body: v, .. } | Inline::Html { body: v, .. } => {
                inlines_text(v, s)
            }
            Inline::Link { body, url } => {
                if body.is_empty() {
                    s.push_str(url)
                } else {
                    inlines_text(body, s)
                }
            }
            Inline::EntryLink { id, body, .. } => match body {
                Some(b) => inlines_text(b, s),
                None => s.push_str(id.as_str()),
            },
            Inline::RawSpan { text, .. } | Inline::Math { src: text } => s.push_str(text),
            Inline::LabelRef { label, .. } => s.push_str(label.as_str()),
            Inline::Cite { key, .. } => {
                s.push('[');
                s.push_str(key.as_str());
                s.push(']');
            }
            Inline::Widget { slot: Some(v), .. } => inlines_text(v, s),
            Inline::Image { alt: Some(a), .. } => s.push_str(a),
            Inline::Break => s.push('\n'),
            _ => {}
        }
    }
}

/// Visit every block and inline in a content tree, mutably, depth first
/// (children before the node itself is *not* guaranteed; the callback sees
/// the node, then its children are walked).
pub trait Walk {
    fn walk_blocks(&mut self, f: &mut dyn FnMut(&mut Block));
    fn walk_inlines(&mut self, f: &mut dyn FnMut(&mut Inline));
}

impl Walk for Content {
    fn walk_blocks(&mut self, f: &mut dyn FnMut(&mut Block)) {
        if let Content::Block(bs) = self {
            for b in bs {
                walk_block(b, f);
            }
        } else if let Content::Inline(is) = self {
            for i in is {
                walk_inline_blocks(i, f);
            }
        }
    }
    fn walk_inlines(&mut self, f: &mut dyn FnMut(&mut Inline)) {
        match self {
            Content::Block(bs) => {
                for b in bs {
                    block_inlines(b, f);
                }
            }
            Content::Inline(is) => {
                for i in is {
                    walk_inline(i, f);
                }
            }
        }
    }
}

fn walk_block(b: &mut Block, f: &mut dyn FnMut(&mut Block)) {
    f(b);
    for c in block_children(b) {
        c.walk_blocks(f);
    }
    if let Block::Labelled { body, .. } = b {
        walk_block(body, f);
    }
    for_each_inline_list(b, &mut |v| {
        for i in v {
            walk_inline_blocks(i, f)
        }
    });
}

fn walk_inline_blocks(i: &mut Inline, f: &mut dyn FnMut(&mut Block)) {
    match i {
        Inline::Footnote(c) => c.walk_blocks(f),
        Inline::Emph(v) | Inline::Strong(v) | Inline::Span { body: v, .. } | Inline::Html { body: v, .. } => {
            for x in v {
                walk_inline_blocks(x, f)
            }
        }
        _ => {}
    }
}

fn block_inlines(b: &mut Block, f: &mut dyn FnMut(&mut Inline)) {
    for_each_inline_list(b, &mut |v| {
        for i in v {
            walk_inline(i, f)
        }
    });
    for c in block_children(b) {
        c.walk_inlines(f);
    }
    if let Block::Labelled { body, .. } = b {
        block_inlines(body, f);
    }
}

fn walk_inline(i: &mut Inline, f: &mut dyn FnMut(&mut Inline)) {
    f(i);
    match i {
        Inline::Emph(v)
        | Inline::Strong(v)
        | Inline::Span { body: v, .. }
        | Inline::Html { body: v, .. }
        | Inline::Link { body: v, .. } => {
            for x in v {
                walk_inline(x, f)
            }
        }
        Inline::EntryLink { body: Some(v), .. }
        | Inline::LabelRef { supplement: Some(v), .. }
        | Inline::Cite { supplement: Some(v), .. }
        | Inline::Widget { slot: Some(v), .. } => {
            for x in v {
                walk_inline(x, f)
            }
        }
        Inline::Footnote(c) => c.walk_inlines(f),
        _ => {}
    }
}

/// Mutable references to the direct content children of a block.
pub fn block_children(b: &mut Block) -> Vec<&mut Content> {
    match b {
        Block::List { items, .. } => items.iter_mut().collect(),
        Block::Enum { items, .. } => items.iter_mut().map(|i| &mut i.body).collect(),
        Block::Terms { items, .. } => items.iter_mut().map(|i| &mut i.description).collect(),
        Block::Quote { body, .. }
        | Block::Figure { body, .. }
        | Block::Html { body, .. }
        | Block::FootnoteDef { body, .. }
        | Block::Group { body, .. }
        | Block::Transcluded { body, .. } => vec![body],
        Block::Widget { slot: Some(c), .. } => vec![c],
        Block::Table { header, rows, .. } => header.iter_mut().flatten().chain(rows.iter_mut().flatten()).collect(),
        _ => vec![],
    }
}

fn for_each_inline_list(b: &mut Block, f: &mut dyn FnMut(&mut Vec<Inline>)) {
    match b {
        Block::Paragraph(v) | Block::Heading { body: v, .. } => f(v),
        Block::Terms { items, .. } => items.iter_mut().for_each(|i| f(&mut i.term)),
        Block::Quote { attribution: Some(v), .. } | Block::Figure { caption: Some(v), .. } => f(v),
        Block::Transcluded { title: Some(v), .. } => f(v),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concat_wraps() {
        let a = Content::text("hi");
        let b = Content::Block(vec![Block::Rule]);
        let c = a.concat(b);
        assert_eq!(c, Content::Block(vec![Block::Paragraph(vec![Inline::text("hi")]), Block::Rule]));
    }

    #[test]
    fn walk_finds_nested_links() {
        let mut c = Content::Block(vec![Block::List {
            marker: None,
            tight: true,
            items: vec![Content::Inline(vec![Inline::Emph(vec![Inline::EntryLink {
                id: "a".into(),
                label: None,
                body: None,
            }])])],
        }]);
        let mut n = 0;
        c.walk_inlines(&mut |i| {
            if matches!(i, Inline::EntryLink { .. }) {
                n += 1
            }
        });
        assert_eq!(n, 1);
    }
}
