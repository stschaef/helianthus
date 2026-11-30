//! Building content: markup pieces, paragraph grouping, list merging, joins,
//! and element field access.

use std::sync::Arc;

use helia_core::{Block, Content, Dict, Inline, Label, Value};

/// A piece of markup before paragraph grouping.
#[derive(Debug, Clone)]
pub enum Piece {
    Inline(Inline),
    /// Accumulated text (merged as it is pushed).
    Str(String),
    Space,
    Parbreak,
    Block(Block),
    Label(Label),
}

/// Accumulates pieces and assembles them into [`Content`].
#[derive(Default)]
pub struct Builder {
    pieces: Vec<Piece>,
    blocky: bool,
    /// Smart quotes opened in the current paragraph (typst's
    /// `SmartQuoter`), reset at paragraph breaks and blocks.
    quotes: Quoter,
}

/// A stack of opened quotes: bit `i` of `kinds` is 1 when the `i`-th open
/// quote is double.
#[derive(Default, Clone, Copy)]
struct Quoter {
    depth: u8,
    kinds: u32,
}

/// Last character of an inline element for smart-quote purposes.
fn inline_last_char(i: &Inline) -> Option<char> {
    match i {
        Inline::Text(t) => t.chars().last(),
        Inline::Emph(v) | Inline::Strong(v) => v.iter().rev().find_map(inline_last_char),
        Inline::Span { body, .. } | Inline::Html { body, .. } => body.iter().rev().find_map(inline_last_char),
        Inline::Link { url, body } if body.is_empty() => url.chars().last(),
        Inline::Link { body, .. } => body.iter().rev().find_map(inline_last_char),
        Inline::RawSpan { text, .. } => text.chars().last(),
        Inline::Break => Some('\n'),
        Inline::Math { .. } | Inline::Image { .. } | Inline::Island(_) | Inline::Widget { .. } => Some('\u{FFFC}'),
        _ => Some('x'),
    }
}

/// typst's smart quotes by language (`SmartQuotes::get`, without regions
/// and alternatives): (single open, single close, double open, double close).
pub(crate) fn quote_chars(lang: Option<&str>) -> (&'static str, &'static str, &'static str, &'static str) {
    const DEFAULT: (&str, &str, &str, &str) = ("\u{2018}", "\u{2019}", "\u{201c}", "\u{201d}");
    const LOW_HIGH: (&str, &str, &str, &str) = ("\u{201a}", "\u{2018}", "\u{201e}", "\u{201c}");
    match lang.unwrap_or("en") {
        "cs" | "de" | "et" | "is" | "lt" | "lv" | "sk" | "sl" => LOW_HIGH,
        "fr" => ("\u{201c}", "\u{201d}", "\u{ab}\u{202f}", "\u{202f}\u{bb}"),
        "gl" | "it" | "la" | "es" | "uk" => ("\u{201c}", "\u{201d}", "\u{ab}", "\u{bb}"),
        "bs" | "fi" | "sv" | "he" => ("\u{2019}", "\u{2019}", "\u{201d}", "\u{201d}"),
        "hu" | "pl" | "ro" => ("\u{2019}", "\u{2019}", "\u{201e}", "\u{201d}"),
        "no" | "nb" | "nn" => ("\u{2019}", "\u{2019}", "\u{ab}", "\u{bb}"),
        "ru" => ("\u{201e}", "\u{201c}", "\u{ab}", "\u{bb}"),
        "el" => ("\u{2018}", "\u{2019}", "\u{ab}", "\u{bb}"),
        "hr" => ("\u{2018}", "\u{2019}", "\u{201e}", "\u{201d}"),
        "bg" => ("\u{2019}", "\u{2019}", "\u{201e}", "\u{201c}"),
        "ar" => ("\u{2019}", "\u{2018}", "\u{ab}", "\u{bb}"),
        _ => DEFAULT,
    }
}

impl Builder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, p: Piece) {
        match p {
            Piece::Block(_) | Piece::Parbreak | Piece::Label(_) => {
                if !matches!(p, Piece::Label(_)) {
                    self.quotes = Quoter::default();
                }
                self.blocky = true;
                self.pieces.push(p);
            }
            Piece::Inline(Inline::Text(t)) => self.text(&t),
            Piece::Str(s) => self.text(&s),
            p => self.pieces.push(p),
        }
    }

    /// Append text, merging with preceding text.
    pub fn text(&mut self, t: &str) {
        if t.is_empty() {
            return;
        }
        if let Some(Piece::Str(s)) = self.pieces.last_mut() {
            s.push_str(t);
        } else {
            self.pieces.push(Piece::Str(t.to_string()));
        }
    }

    pub fn inline(&mut self, i: Inline) {
        self.push(Piece::Inline(i));
    }

    pub fn space(&mut self) {
        if !matches!(self.pieces.last(), Some(Piece::Space)) {
            self.pieces.push(Piece::Space);
        }
    }

    /// The last character emitted so far (for smart quotes). Inline elements
    /// contribute their last character (typst looks through `strong`,
    /// `emph`, links, ...); objects such as math or images count as U+FFFC,
    /// as in typst. Labels are zero-width.
    pub fn last_char(&self) -> Option<char> {
        for p in self.pieces.iter().rev() {
            match p {
                Piece::Label(_) => continue,
                Piece::Inline(i) => return Some(inline_last_char(i).unwrap_or(' ')),
                Piece::Str(t) => return t.chars().last(),
                Piece::Space | Piece::Parbreak | Piece::Block(_) => return Some(' '),
            }
        }
        None
    }

    /// Resolve a smart quote typst's way (`SmartQuoter::quote`): primes after
    /// digits, apostrophes after letters, otherwise open or close according
    /// to a per-paragraph stack of opened quotes. `lang` selects the quote
    /// characters (`set text(lang)`).
    pub fn smart_quote(&mut self, double: bool, lang: Option<&str>) -> &'static str {
        let before = self.last_char().unwrap_or(' ');
        let q = &mut self.quotes;
        let opened = q.depth.checked_sub(1).map(|i| (q.kinds >> i) & 1 == 1);
        let (so, sc, d_open, dc) = quote_chars(lang);
        if before.is_numeric() && opened != Some(double) {
            return if double { "\u{2033}" } else { "\u{2032}" };
        }
        if !double && opened != Some(false) && (before.is_alphabetic() || before == '\u{FFFC}') {
            return "\u{2019}";
        }
        if opened == Some(double) && !before.is_whitespace() && !matches!(before, '(' | '{' | '[') {
            q.depth -= 1;
            q.kinds &= (1 << q.depth) - 1;
            return if double { dc } else { sc };
        }
        if q.depth < 32 {
            q.kinds |= (double as u32) << q.depth;
            q.depth += 1;
        }
        if double { d_open } else { so }
    }

    /// Splice a content value.
    pub fn content(&mut self, c: Content) {
        match c {
            Content::Inline(v) => {
                for i in v {
                    self.push(Piece::Inline(i));
                }
            }
            Content::Block(bs) => {
                if bs.is_empty() {
                    // The empty block sequence is `parbreak()`.
                    self.push(Piece::Parbreak);
                }
                for b in bs {
                    self.push(Piece::Block(b));
                }
            }
        }
    }

    /// Assemble. Inline-only markup yields inline content (edge spaces kept,
    /// so that `[a] + [ b]` spaces correctly); anything with blocks,
    /// paragraph breaks or labels yields block content.
    pub fn finish(self) -> Content {
        if !self.blocky {
            let mut v = Vec::with_capacity(self.pieces.len());
            for p in self.pieces {
                match p {
                    Piece::Inline(i) => push_inline(&mut v, i),
                    Piece::Str(s) => push_inline(&mut v, Inline::Text(Arc::from(s))),
                    Piece::Space => push_inline(&mut v, Inline::text(" ")),
                    _ => {}
                }
            }
            return Content::Inline(v);
        }
        let mut blocks: Vec<Block> = Vec::new();
        let mut para: Vec<Inline> = Vec::new();
        let mut para_label: Option<Label> = None;
        let mut parbreak = false;
        for p in self.pieces {
            match p {
                Piece::Inline(i) => push_inline(&mut para, i),
                Piece::Str(s) => push_inline(&mut para, Inline::Text(Arc::from(s))),
                Piece::Space => {
                    if !para.is_empty() {
                        push_inline(&mut para, Inline::text(" "))
                    }
                }
                Piece::Parbreak => {
                    flush_para(&mut blocks, &mut para, &mut para_label, parbreak);
                    parbreak = true;
                }
                Piece::Block(b) => {
                    let had = flush_para(&mut blocks, &mut para, &mut para_label, parbreak);
                    if had {
                        parbreak = false;
                    }
                    push_block(&mut blocks, b, parbreak);
                    parbreak = false;
                }
                Piece::Label(l) => {
                    if para_has_content(&para) {
                        para_label = Some(l);
                    } else if let Some(last) = blocks.pop() {
                        blocks.push(label_block(last, l));
                    }
                }
            }
        }
        flush_para(&mut blocks, &mut para, &mut para_label, parbreak);
        Content::Block(blocks)
    }
}

fn para_has_content(p: &[Inline]) -> bool {
    p.iter().any(|i| !matches!(i, Inline::Text(t) if t.trim().is_empty()))
}

/// Wrap a block with a label (replacing an existing label).
pub fn label_block(b: Block, l: Label) -> Block {
    match b {
        Block::Labelled { body, .. } => Block::Labelled { label: l, body },
        b => Block::Labelled { label: l, body: Box::new(b) },
    }
}

/// Push an inline, merging adjacent text.
pub fn push_inline(v: &mut Vec<Inline>, i: Inline) {
    if let Inline::Text(t) = &i {
        if t.is_empty() {
            return;
        }
        if let Some(Inline::Text(prev)) = v.last_mut() {
            let mut s = String::with_capacity(prev.len() + t.len());
            s.push_str(prev);
            s.push_str(t);
            *prev = Arc::from(s);
            return;
        }
    }
    v.push(i);
}

/// Trim whitespace at the edges of an inline run.
pub fn trim_inlines(mut v: Vec<Inline>) -> Vec<Inline> {
    while let Some(Inline::Text(t)) = v.first() {
        let s = t.trim_start();
        if s.is_empty() {
            v.remove(0);
        } else {
            if s.len() != t.len() {
                v[0] = Inline::text(s);
            }
            break;
        }
    }
    while let Some(Inline::Text(t)) = v.last() {
        let s = t.trim_end();
        if s.is_empty() {
            v.pop();
        } else {
            if s.len() != t.len() {
                let n = v.len() - 1;
                v[n] = Inline::text(s);
            }
            break;
        }
    }
    v
}

fn flush_para(blocks: &mut Vec<Block>, para: &mut Vec<Inline>, label: &mut Option<Label>, parbreak: bool) -> bool {
    let inl = trim_inlines(std::mem::take(para));
    if inl.is_empty() {
        *label = None;
        return false;
    }
    let mut b = promote(inl);
    if let Some(l) = label.take() {
        b = label_block(b, l);
    }
    push_block(blocks, b, parbreak);
    true
}

/// A paragraph that consists of a single island, image or widget is that
/// element in block position.
pub fn promote(inl: Vec<Inline>) -> Block {
    if inl.len() == 1 {
        match &inl[0] {
            Inline::Island(_) | Inline::Image { .. } | Inline::Widget { .. } => {
                let Some(i) = inl.into_iter().next() else { return Block::Paragraph(vec![]) };
                return match i {
                    Inline::Island(r) => Block::Island(r),
                    Inline::Image { src, alt } => Block::Image { src, alt },
                    Inline::Widget { name, props, slot } => {
                        Block::Widget { name, props, slot: slot.map(Content::Inline) }
                    }
                    other => Block::Paragraph(vec![other]),
                };
            }
            _ => {}
        }
    }
    Block::Paragraph(inl)
}

/// Push a block, merging adjacent lists, enumerations and term lists.
pub fn push_block(blocks: &mut Vec<Block>, b: Block, parbreak: bool) {
    if let Some(last) = blocks.last_mut() {
        match (last, b) {
            (Block::List { marker: m1, tight: t1, items: i1 }, Block::List { marker: m2, tight: t2, items: i2 })
                if *m1 == m2 =>
            {
                *t1 = *t1 && t2 && !parbreak;
                i1.extend(i2);
            }
            (
                Block::Enum { numbering: n1, tight: t1, items: i1, .. },
                Block::Enum { numbering: n2, tight: t2, items: i2, .. },
            ) if *n1 == n2 => {
                *t1 = *t1 && t2 && !parbreak;
                i1.extend(i2);
            }
            (Block::Terms { tight: t1, items: i1 }, Block::Terms { tight: t2, items: i2 }) => {
                *t1 = *t1 && t2 && !parbreak;
                i1.extend(i2);
            }
            (_, b) => blocks.push(b),
        }
    } else {
        blocks.push(b);
    }
}

/// Join two content values (typst `a + b` / sequence).
pub fn join_content(a: Content, b: Content) -> Content {
    match (a, b) {
        (Content::Inline(mut x), Content::Inline(y)) => {
            x.reserve(y.len());
            for i in y {
                push_inline(&mut x, i);
            }
            Content::Inline(x)
        }
        (Content::Block(mut x), Content::Inline(y)) => {
            if y.is_empty() {
                return Content::Block(x);
            }
            // Inline content next to block content is its own paragraph (block
            // content values carry no trailing-parbreak information).
            let t = trim_inlines(y);
            if !t.is_empty() {
                push_block(&mut x, promote(t), false);
            }
            Content::Block(x)
        }
        (Content::Inline(x), Content::Block(y)) => {
            if x.is_empty() {
                return Content::Block(y);
            }
            let mut out = Vec::with_capacity(y.len() + 1);
            let t = trim_inlines(x);
            if !t.is_empty() {
                out.push(promote(t));
            }
            for b in y {
                push_block(&mut out, b, false);
            }
            Content::Block(out)
        }
        (Content::Block(mut x), Content::Block(y)) => {
            if y.is_empty() && !x.is_empty() {
                return Content::Block(x);
            }
            for b in y {
                push_block(&mut x, b, false);
            }
            Content::Block(x)
        }
    }
}

/// Top-level element count (for size guards).
pub fn width(c: &Content) -> usize {
    match c {
        Content::Block(b) => b.len(),
        Content::Inline(i) => i.len(),
    }
}

/// Approximate node count, used to charge the step budget when content is
/// deep-copied.
pub fn size(c: &Content) -> u64 {
    fn inl(v: &[Inline]) -> u64 {
        v.iter()
            .map(|i| {
                1 + match i {
                    Inline::Emph(v)
                    | Inline::Strong(v)
                    | Inline::Span { body: v, .. }
                    | Inline::Html { body: v, .. } => inl(v),
                    Inline::Link { body, .. } => inl(body),
                    Inline::EntryLink { body: Some(b), .. } => inl(b),
                    Inline::Footnote(c) => size(c),
                    Inline::Text(t) | Inline::RawSpan { text: t, .. } | Inline::Math { src: t } => t.len() as u64 / 16,
                    _ => 0,
                }
            })
            .sum()
    }
    fn blk(b: &Block) -> u64 {
        1 + match b {
            Block::Paragraph(v) | Block::Heading { body: v, .. } => inl(v),
            Block::List { items, .. } => items.iter().map(size).sum(),
            Block::Enum { items, .. } => items.iter().map(|i| size(&i.body)).sum(),
            Block::Terms { items, .. } => items.iter().map(|i| inl(&i.term) + size(&i.description)).sum(),
            Block::Quote { body, .. }
            | Block::Figure { body, .. }
            | Block::Html { body, .. }
            | Block::Group { body, .. }
            | Block::FootnoteDef { body, .. }
            | Block::Transcluded { body, .. } => size(body),
            Block::Table { header, rows, .. } => {
                header.iter().flatten().map(size).sum::<u64>() + rows.iter().flatten().map(size).sum::<u64>()
            }
            Block::Labelled { body, .. } => blk(body),
            Block::Raw { text, .. } | Block::Math { src: text } => text.len() as u64 / 16,
            _ => 0,
        }
    }
    match c {
        Content::Block(b) => b.iter().map(blk).sum(),
        Content::Inline(i) => inl(i),
    }
}

/// Convert content to inlines, if it has inline category (a single paragraph
/// counts as inline).
pub fn to_inlines(c: Content) -> Result<Vec<Inline>, Content> {
    match c {
        Content::Inline(v) => Ok(v),
        Content::Block(b) if b.is_empty() => Ok(vec![]),
        Content::Block(mut b) if b.len() == 1 && matches!(b[0], Block::Paragraph(_)) => match b.pop() {
            Some(Block::Paragraph(v)) => Ok(v),
            _ => Err(Content::Block(vec![])),
        },
        c => Err(c),
    }
}

/// Convert content to blocks (inline runs become a paragraph).
pub fn to_blocks(c: Content) -> Vec<Block> {
    match c {
        Content::Block(b) => b,
        Content::Inline(i) => {
            let t = trim_inlines(i);
            if t.is_empty() { vec![] } else { vec![promote(t)] }
        }
    }
}

// ------------------------------------------------------------------ fields

/// The single element of a content value, if it has exactly one.
pub enum Elem<'a> {
    Block(&'a Block),
    Inline(&'a Inline),
}

pub fn single(c: &Content) -> Option<Elem<'_>> {
    match c {
        Content::Block(b) if b.len() == 1 => Some(Elem::Block(&b[0])),
        Content::Inline(i) if i.len() == 1 => Some(Elem::Inline(&i[0])),
        _ => None,
    }
}

fn inl_val(v: &[Inline]) -> Value {
    Value::content(Content::Inline(v.to_vec()))
}

fn opt_str(s: &Option<String>) -> Value {
    s.as_ref().map(Value::str).unwrap_or(Value::None)
}

/// Element function name of a content value (typst's `.func()`).
pub fn elem_name(c: &Content) -> &'static str {
    match single(c) {
        Some(Elem::Block(b)) => block_name(b),
        Some(Elem::Inline(i)) => inline_name(i),
        None if c.is_empty() => "sequence",
        None => "sequence",
    }
}

pub fn block_name(b: &Block) -> &'static str {
    match b {
        Block::Paragraph(_) => "par",
        Block::Heading { .. } => "heading",
        Block::List { .. } => "list",
        Block::Enum { .. } => "enum",
        Block::Terms { .. } => "terms",
        Block::Quote { .. } => "quote",
        Block::Raw { .. } => "raw",
        Block::Math { .. } => "equation",
        Block::Figure { .. } => "figure",
        Block::Table { .. } => "table",
        Block::Transclude { .. } | Block::Transcluded { .. } => "transclude",
        Block::Island(_) => "island",
        Block::Widget { .. } => "widget",
        Block::Html { .. } => "html",
        Block::Pdf { .. } => "embed-pdf",
        Block::Image { .. } => "image",
        Block::FootnoteDef { .. } => "footnote",
        Block::Group { .. } => "group",
        Block::Labelled { body, .. } => block_name(body),
        Block::Rule => "rule",
        Block::Error { .. } => "error",
    }
}

pub fn inline_name(i: &Inline) -> &'static str {
    match i {
        Inline::Text(_) => "text",
        Inline::Emph(_) => "emph",
        Inline::Strong(_) => "strong",
        Inline::RawSpan { .. } => "raw",
        Inline::Link { .. } | Inline::EntryLink { .. } => "link",
        Inline::LabelRef { .. } => "ref",
        Inline::Cite { .. } => "cite",
        Inline::Math { .. } => "equation",
        Inline::Island(_) => "island",
        Inline::Widget { .. } => "widget",
        Inline::Footnote(_) | Inline::FootnoteRef(_) => "footnote",
        Inline::Image { .. } => "image",
        Inline::Html { .. } => "html",
        Inline::Span { .. } => "span",
        Inline::Break => "linebreak",
        Inline::Error { .. } => "error",
    }
}

/// Fields of a content value (typst's `.fields()`), for the single element.
pub fn fields(c: &Content) -> Dict {
    let mut d = Dict::new();
    let mut put = |k: &str, v: Value| {
        d.insert(Arc::from(k), v);
    };
    match single(c) {
        Some(Elem::Block(b)) => block_fields(b, &mut put),
        Some(Elem::Inline(i)) => match i {
            Inline::Text(t) => put("text", Value::Str(t.clone())),
            Inline::Emph(v) | Inline::Strong(v) => put("body", inl_val(v)),
            Inline::RawSpan { lang, text } => {
                put("text", Value::Str(text.clone()));
                put("lang", opt_str(lang));
                put("block", Value::Bool(false));
            }
            Inline::Link { url, body } => {
                put("dest", Value::str(url));
                put("body", if body.is_empty() { Value::content(Content::text(url)) } else { inl_val(body) });
            }
            Inline::EntryLink { id, label, body } => {
                put("dest", Value::str(id.as_str()));
                put("label", label.clone().map(Value::Label).unwrap_or(Value::None));
                put("body", body.as_ref().map(|b| inl_val(b)).unwrap_or(Value::None));
            }
            Inline::LabelRef { label, supplement } => {
                put("target", Value::Label(label.clone()));
                put("supplement", supplement.as_ref().map(|b| inl_val(b)).unwrap_or(Value::None));
            }
            Inline::Cite { key, supplement, .. } => {
                put("key", Value::str(key.as_str()));
                put("supplement", supplement.as_ref().map(|b| inl_val(b)).unwrap_or(Value::None));
            }
            Inline::Math { src } => {
                put("body", Value::Str(src.clone()));
                put("block", Value::Bool(false));
            }
            Inline::Footnote(c) => put("body", Value::content(c.clone())),
            Inline::Span { role, body, .. } => {
                put("role", Value::str(role.as_str()));
                put("body", inl_val(body));
            }
            Inline::Image { alt, .. } => put("alt", opt_str(alt)),
            _ => {}
        },
        None => {
            let children: Vec<Value> = match c {
                Content::Block(b) => b.iter().map(|b| Value::content(Content::Block(vec![b.clone()]))).collect(),
                Content::Inline(i) => i.iter().map(|i| Value::content(Content::Inline(vec![i.clone()]))).collect(),
            };
            put("children", Value::array(children));
        }
    }
    d
}

fn block_fields(b: &Block, put: &mut dyn FnMut(&str, Value)) {
    match b {
        Block::Paragraph(v) => put("body", inl_val(v)),
        Block::Heading { level, body, numbering, outlined } => {
            put("level", Value::Int(*level as i64));
            put("depth", Value::Int(*level as i64));
            put("body", inl_val(body));
            put("numbering", opt_str(numbering));
            put("outlined", Value::Bool(*outlined));
        }
        Block::Raw { lang, text } => {
            put("text", Value::Str(text.clone()));
            put("lang", opt_str(lang));
            put("block", Value::Bool(true));
        }
        Block::Math { src } => {
            put("body", Value::Str(src.clone()));
            put("block", Value::Bool(true));
        }
        Block::List { items, tight, .. } => {
            put("children", Value::array(items.iter().map(|c| Value::content(c.clone()))));
            put("tight", Value::Bool(*tight));
        }
        Block::Enum { items, tight, start, .. } => {
            put("children", Value::array(items.iter().map(|c| Value::content(c.body.clone()))));
            put("tight", Value::Bool(*tight));
            put("start", Value::Int(*start as i64));
        }
        Block::Terms { items, .. } => {
            put(
                "children",
                Value::array(items.iter().map(|t| {
                    Value::array([
                        Value::content(Content::Inline(t.term.clone())),
                        Value::content(t.description.clone()),
                    ])
                })),
            );
        }
        Block::Quote { attribution, body } => {
            put("body", Value::content(body.clone()));
            put("attribution", attribution.as_ref().map(|a| inl_val(a)).unwrap_or(Value::None));
            put("block", Value::Bool(true));
        }
        Block::Figure { body, caption, kind } => {
            put("body", Value::content(body.clone()));
            put("caption", caption.as_ref().map(|a| inl_val(a)).unwrap_or(Value::None));
            put("kind", kind.as_ref().map(|k| Value::str(k.as_str())).unwrap_or(Value::Auto));
        }
        Block::Group { role, body, .. } => {
            put("role", Value::str(role.as_str()));
            put("body", Value::content(body.clone()));
        }
        Block::Html { tag, body, .. } => {
            put("tag", Value::str(tag.as_str()));
            put("body", Value::content(body.clone()));
        }
        Block::Image { alt, .. } => put("alt", opt_str(alt)),
        Block::Transclude { id, .. } => put("id", Value::str(id.as_str())),
        Block::Labelled { label, body } => {
            block_fields(body, put);
            put("label", Value::Label(label.clone()));
        }
        Block::Widget { name, props, .. } => {
            put("name", Value::str(name.as_str()));
            put("props", props.clone());
        }
        _ => {}
    }
}

/// Field access on content (`it.body`).
pub fn field(c: &Content, name: &str) -> Option<Value> {
    fields(c).get(name).cloned()
}

/// Swap the marks of every quotation (`quote` span made by `#quote`) inside
/// `inl` between double and single, as typst alternates nested quotes.
pub(crate) fn toggle_nested_quotes(inl: &mut [Inline], lang: Option<&str>) {
    let (so, sc, d_open, dc) = quote_chars(lang);
    for i in inl.iter_mut() {
        match i {
            Inline::Span { role, body, .. } if role.as_str() == "quote" => {
                toggle_nested_quotes(body, lang);
                let n = body.len();
                if n >= 2
                    && let (Inline::Text(a), Inline::Text(b)) = (&body[0], &body[n - 1])
                {
                    let swapped = if (&**a, &**b) == (d_open, dc) {
                        Some((so, sc))
                    } else if (&**a, &**b) == (so, sc) {
                        Some((d_open, dc))
                    } else {
                        None
                    };
                    if let Some((o, c)) = swapped {
                        body[0] = Inline::text(o);
                        body[n - 1] = Inline::text(c);
                    }
                }
            }
            Inline::Emph(v) | Inline::Strong(v) => toggle_nested_quotes(v, lang),
            Inline::Span { body, .. } | Inline::Link { body, .. } => toggle_nested_quotes(body, lang),
            _ => {}
        }
    }
}
