//! Extraction: a fetched document to helia [`Content`].
//!
//! HTML pages: drop regions (whole document), take the title, select the
//! content region, optionally one section, absolutize links, and convert
//! element by element where the mapping is clean (paragraphs, headings
//! (shifted), lists, quotes, code, emphasis, links, images, simple tables,
//! term lists, figures). Everything else (MathML under `math: "mathml"`,
//! irregular tables) becomes an `ext-html` group: sanitized HTML for the
//! HTML backend and a text fallback body for PDF.

use std::sync::Arc;

use helia_core::{Block, Content, EnumItem, Inline, Symbol, TermItem};
use markup5ever_rcdom::{Handle, NodeData};

use crate::dom::{self, Selector};
use crate::request::SourceConfig;

/// The result of extracting one document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extracted {
    pub title: Option<Vec<Inline>>,
    pub title_text: String,
    pub blocks: Vec<Block>,
    /// `(id, title)` of the headings of the content region.
    pub sections: Vec<(String, String)>,
    /// Extra fields (remote projects: `taxon`, `date`, `authors`, `kind`).
    pub meta: Vec<(String, String)>,
}

/// How images of a page are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Images {
    Hotlink,
    Link,
    Drop,
}

impl Images {
    pub fn resolve(src: &SourceConfig, allow_hotlink: bool) -> Images {
        match src.images.as_deref() {
            Some("drop") => Images::Drop,
            Some("link") => Images::Link,
            Some("hotlink") if allow_hotlink => Images::Hotlink,
            Some(_) => Images::Link,
            None if allow_hotlink => Images::Hotlink,
            None => Images::Link,
        }
    }
}

/// Everything conversion needs besides the DOM.
pub struct Ctx<'a> {
    pub src: &'a SourceConfig,
    /// Base for relative URLs (the document's `<base href>` or its URL).
    pub base: Option<url::Url>,
    /// The human-readable page URL (fragment-only links point here).
    pub page_url: String,
    pub images: Images,
    /// `(from, to)` heading level shift: remote level `n` becomes
    /// `n - from + to`.
    pub shift: (u8, u8),
}

impl Ctx<'_> {
    pub fn resolve_url(&self, href: &str) -> Option<String> {
        let href = href.trim();
        if href.is_empty() {
            return None;
        }
        if let Some(frag) = href.strip_prefix('#') {
            let base = self.page_url.split('#').next().unwrap_or("");
            return Some(format!("{base}#{frag}"));
        }
        let u = match &self.base {
            Some(b) => b.join(href).ok()?,
            None => url::Url::parse(href).ok()?,
        };
        matches!(u.scheme(), "http" | "https" | "mailto").then(|| u.to_string())
    }

    /// If `url` is a page of this source, its page name.
    pub fn source_page(&self, url: &str) -> Option<String> {
        let prefix = self.src.page_prefix.as_deref().filter(|p| !p.is_empty())?;
        let rest = url.strip_prefix(prefix)?;
        let rest = rest.split(['#', '?']).next().unwrap_or("");
        if rest.is_empty() {
            return None;
        }
        let dec = percent_encoding::percent_decode_str(rest).decode_utf8_lossy().to_string();
        Some(dec.replace(['+', '_'], " "))
    }

    /// A link, styled as a source link when it points into the source.
    pub fn link(&self, url: String, body: Vec<Inline>) -> Inline {
        let body = if body.is_empty() { vec![Inline::Text(Arc::from(url.as_str()))] } else { body };
        match self.source_page(&url) {
            Some(page) => Inline::Span {
                role: Symbol::new("ext-link"),
                attrs: vec![
                    (Symbol::new("class"), format!("helia-ext-{}", class_token(&self.src.name))),
                    (Symbol::new("source"), self.src.name.clone()),
                    (Symbol::new("page"), page),
                ],
                body: vec![Inline::Link { url, body }],
            },
            None => Inline::Link { url, body },
        }
    }
}

/// `[A-Za-z0-9_-]` only.
pub fn class_token(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect()
}

pub fn text(s: impl AsRef<str>) -> Inline {
    Inline::Text(Arc::from(s.as_ref()))
}

/// An `ext-html` group (block).
pub fn html_block(html: String, fallback: &str) -> Block {
    let body = if fallback.trim().is_empty() { vec![] } else { vec![Block::Paragraph(vec![text(fallback.trim())])] };
    Block::Group {
        role: Symbol::new("ext-html"),
        attrs: vec![(Symbol::new("html"), helia_render_sanitize(&html))],
        body: Content::Block(body),
    }
}

/// An `ext-html` span (inline).
pub fn html_inline(html: String, fallback: &str) -> Inline {
    Inline::Span {
        role: Symbol::new("ext-html"),
        attrs: vec![(Symbol::new("html"), helia_render_sanitize(&html))],
        body: if fallback.is_empty() { vec![] } else { vec![text(fallback)] },
    }
}

/// Sanitize at extraction time too (the renderer sanitizes again), so a
/// snapshot's values are inert wherever they end up.
fn helia_render_sanitize(html: &str) -> String {
    crate::sanitize::sanitize_ext(html)
}

// ------------------------------------------------------------------ HTML

/// Extract an HTML document.
pub fn html(
    src: &SourceConfig,
    doc_url: &str,
    page_url: &str,
    raw: &str,
    images: Images,
    section: Option<&str>,
) -> Result<Extracted, String> {
    let dom = dom::parse(raw);
    let root = dom.document.clone();
    // <base href>.
    let mut base = url::Url::parse(doc_url).ok();
    if let Some(b) = dom::find_tag(&root, "base").and_then(|b| dom::attr(&b, "href")) {
        let joined = match &base {
            Some(u) => u.join(&b).ok(),
            None => url::Url::parse(&b).ok(),
        };
        if joined.is_some() {
            base = joined;
        }
    }
    // Always-dropped elements, then the source's drop list (whole document).
    for n in dom::descendants(&root) {
        if matches!(
            dom::tag(&n),
            Some(
                "script"
                    | "style"
                    | "noscript"
                    | "template"
                    | "iframe"
                    | "object"
                    | "embed"
                    | "form"
                    | "input"
                    | "button"
                    | "select"
                    | "textarea"
                    | "link"
                    | "meta"
            )
        ) {
            dom::detach(&n);
        }
    }
    for d in &src.drop {
        let sel = Selector::parse(d).map_err(|e| format!("drop `{d}`: {e}"))?;
        for n in sel.select(&root) {
            dom::detach(&n);
        }
    }
    // Title.
    let title_text = match &src.title {
        Some(t) => {
            let sel = Selector::parse(t).map_err(|e| format!("title `{t}`: {e}"))?;
            sel.first(&root).map(|n| dom::squash(&dom::text(&n))).unwrap_or_default()
        }
        None => dom::find_tag(&root, "title").map(|n| dom::squash(&dom::text(&n))).unwrap_or_default(),
    };
    // Region.
    let region: Vec<Handle> = match &src.select {
        Some(s) => {
            let sel = Selector::parse(s).map_err(|e| format!("select `{s}`: {e}"))?;
            let r = sel.select(&root);
            // Outermost matches only.
            let mut out: Vec<Handle> = Vec::new();
            for n in r {
                if !out.iter().any(|o| is_ancestor(o, &n)) {
                    out.push(n);
                }
            }
            if out.is_empty() {
                return Err(format!("select `{s}` matched nothing"));
            }
            out
        }
        None => vec![dom::find_tag(&root, "body").unwrap_or(root.clone())],
    };
    // Absolutize URLs in the region.
    let ctx0 = Ctx { src, base: base.clone(), page_url: page_url.to_string(), images, shift: (1, 1) };
    for r in &region {
        absolutize(&ctx0, r);
    }
    // Sections.
    let mut sections = Vec::new();
    let mut min_level = 6u8;
    for r in &region {
        for n in dom::descendants(r) {
            if let Some(l) = heading_level(&n) {
                min_level = min_level.min(l);
                let t = dom::squash(&dom::text(&n));
                let id = heading_id(&n).unwrap_or_else(|| slug(&t));
                sections.push((id, t));
            }
        }
    }
    // One section.
    let nodes: Vec<Handle> = match section {
        None => region.iter().flat_map(dom::children).collect(),
        Some(sec) => {
            let (h, level) = region
                .iter()
                .flat_map(dom::descendants)
                .find_map(|n| {
                    let l = heading_level(&n)?;
                    let t = dom::squash(&dom::text(&n));
                    let id = heading_id(&n).unwrap_or_default();
                    (id == sec || slug(&t) == slug(sec) || t.eq_ignore_ascii_case(sec)).then_some((n, l))
                })
                .ok_or_else(|| format!("no section `{sec}` on the page"))?;
            min_level = level;
            let parent = dom::parent(&h);
            match parent {
                Some(p)
                    if dom::tag(&p) == Some("section")
                        && dom::children(&p)
                            .iter()
                            .find(|c| dom::tag(c).is_some())
                            .is_some_and(|c| std::rc::Rc::ptr_eq(c, &h)) =>
                {
                    dom::children(&p)
                }
                Some(p) => {
                    let sibs = dom::children(&p);
                    let start = sibs.iter().position(|c| std::rc::Rc::ptr_eq(c, &h)).unwrap_or(0);
                    let mut out = vec![h.clone()];
                    for c in &sibs[start + 1..] {
                        if heading_level(c).is_some_and(|l| l <= level) {
                            break;
                        }
                        out.push(c.clone());
                    }
                    out
                }
                None => vec![h],
            }
        }
    };
    let ctx = Ctx { shift: (min_level, src.heading_level.clamp(1, 6)), ..ctx0 };
    let blocks = Conv { ctx: &ctx }.blocks(&nodes);
    let title = (!title_text.is_empty()).then(|| vec![text(&title_text)]);
    Ok(Extracted { title, title_text, blocks, sections, meta: vec![] })
}

fn is_ancestor(a: &Handle, n: &Handle) -> bool {
    let mut cur = dom::parent(n);
    while let Some(p) = cur {
        if std::rc::Rc::ptr_eq(&p, a) {
            return true;
        }
        cur = dom::parent(&p);
    }
    false
}

fn absolutize(ctx: &Ctx, root: &Handle) {
    for n in dom::descendants(root) {
        if let NodeData::Element { attrs, .. } = &n.data {
            for a in attrs.borrow_mut().iter_mut() {
                if matches!(&*a.name.local, "href" | "src") {
                    match ctx.resolve_url(&a.value) {
                        Some(u) => a.value = u.into(),
                        None => a.value = "".into(),
                    }
                }
            }
        }
    }
}

pub fn heading_level(n: &Handle) -> Option<u8> {
    match dom::tag(n)? {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn heading_id(n: &Handle) -> Option<String> {
    dom::attr(n, "id").or_else(|| dom::descendants(n).iter().skip(1).find_map(|c| dom::attr(c, "id")))
}

/// Lowercase, spaces to `-`, alphanumerics and `-_` only.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.trim().chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if (c.is_whitespace() || c == '-' || c == '_') && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

const BLOCK_TAGS: &[&str] = &[
    "p",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "ul",
    "ol",
    "dl",
    "blockquote",
    "pre",
    "hr",
    "table",
    "figure",
    "div",
    "section",
    "article",
    "main",
    "header",
    "footer",
    "aside",
    "nav",
    "center",
    "details",
    "summary",
    "address",
    "fieldset",
    "li",
    "dd",
    "dt",
    "tbody",
    "thead",
    "tr",
    "hgroup",
    "body",
    "html",
    "figcaption",
];

struct Conv<'a> {
    ctx: &'a Ctx<'a>,
}

impl Conv<'_> {
    fn is_block(&self, n: &Handle) -> bool {
        match dom::tag(n) {
            Some("math") => {
                dom::attr(n, "display").as_deref() == Some("block")
                    || dom::attr(n, "mode").as_deref() == Some("display")
            }
            Some("img") => false,
            Some(t) => BLOCK_TAGS.contains(&t),
            None => false,
        }
    }

    /// Children in block context: inline runs become paragraphs.
    fn blocks(&self, nodes: &[Handle]) -> Vec<Block> {
        let mut out = Vec::new();
        let mut run: Vec<Handle> = Vec::new();
        for n in nodes {
            match &n.data {
                NodeData::Element { .. } if self.is_block(n) || self.block_display_span(n) => {
                    self.flush(&mut run, &mut out);
                    out.extend(self.block(n));
                }
                NodeData::Element { .. } | NodeData::Text { .. } => run.push(n.clone()),
                _ => {}
            }
        }
        self.flush(&mut run, &mut out);
        out
    }

    /// A `<span>` (or similar) wrapping only display math, as Wikipedia does.
    fn block_display_span(&self, n: &Handle) -> bool {
        if !matches!(dom::tag(n), Some("span" | "dd")) {
            return false;
        }
        let els: Vec<Handle> = dom::descendants(n).into_iter().filter(|d| dom::tag(d) == Some("math")).collect();
        els.len() == 1 && self.is_block(&els[0]) && dom::squash(&dom::text(n)) == dom::squash(&dom::text(&els[0]))
    }

    fn flush(&self, run: &mut Vec<Handle>, out: &mut Vec<Block>) {
        if run.is_empty() {
            return;
        }
        let is = trim_inlines(self.inlines(run));
        run.clear();
        if !is.is_empty() {
            out.push(Block::Paragraph(is));
        }
    }

    fn block(&self, n: &Handle) -> Vec<Block> {
        let t = dom::tag(n).unwrap_or("");
        let cs = dom::children(n);
        match t {
            "div" | "section" | "article" | "aside" if !keep_classes(n).is_empty() => {
                let body = self.blocks(&cs);
                if body.is_empty() {
                    return vec![];
                }
                vec![Block::Group {
                    role: Symbol::new("ext-div"),
                    attrs: vec![(Symbol::new("class"), keep_classes(n))],
                    body: Content::Block(body),
                }]
            }
            "p" | "div" | "section" | "article" | "main" | "header" | "footer" | "aside" | "nav" | "center"
            | "details" | "address" | "fieldset" | "hgroup" | "body" | "html" | "li" | "dd" | "dt" | "summary"
            | "tbody" | "thead" | "tr" | "figcaption" => self.blocks(&cs),
            "span" => self.blocks(&cs),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let l = heading_level(n).unwrap_or(1);
                let level = (l as i16 - self.ctx.shift.0 as i16 + self.ctx.shift.1 as i16).clamp(1, 6) as u8;
                let body = trim_inlines(self.inlines(&cs));
                if body.is_empty() {
                    return vec![];
                }
                vec![Block::Heading { level, body, numbering: None, outlined: false }]
            }
            "ul" | "ol" => {
                let items: Vec<Vec<Block>> =
                    cs.iter().filter(|c| dom::tag(c) == Some("li")).map(|li| self.blocks(&dom::children(li))).collect();
                if items.is_empty() {
                    return vec![];
                }
                let tight = items.iter().all(|b| b.len() <= 1 && matches!(b.first(), None | Some(Block::Paragraph(_))));
                if t == "ul" {
                    vec![Block::List { marker: None, tight, items: items.into_iter().map(Content::Block).collect() }]
                } else {
                    let start = dom::attr(n, "start").and_then(|s| s.parse().ok()).unwrap_or(1);
                    vec![Block::Enum {
                        numbering: None,
                        start,
                        tight,
                        items: items.into_iter().map(|b| EnumItem { number: None, body: Content::Block(b) }).collect(),
                    }]
                }
            }
            "dl" => {
                let mut items: Vec<TermItem> = Vec::new();
                for c in &cs {
                    match dom::tag(c) {
                        Some("dt") => items.push(TermItem {
                            term: trim_inlines(self.inlines(&dom::children(c))),
                            description: Content::Block(vec![]),
                        }),
                        Some("dd") => {
                            let b = self.blocks(&dom::children(c));
                            match items.last_mut() {
                                Some(TermItem { description: Content::Block(d), .. }) => d.extend(b),
                                _ => items.push(TermItem { term: vec![], description: Content::Block(b) }),
                            }
                        }
                        _ => {}
                    }
                }
                if items.iter().all(|i| i.term.is_empty()) {
                    // Wikipedia uses bare <dl><dd> for indentation.
                    return items
                        .into_iter()
                        .flat_map(|i| match i.description {
                            Content::Block(b) => b,
                            Content::Inline(x) => vec![Block::Paragraph(x)],
                        })
                        .collect();
                }
                vec![Block::Terms { tight: false, items }]
            }
            "blockquote" => vec![Block::Quote { attribution: None, body: Content::Block(self.blocks(&cs)) }],
            "pre" => {
                let lang = std::iter::once(n.clone())
                    .chain(dom::descendants(n).into_iter().filter(|c| dom::tag(c) == Some("code")))
                    .flat_map(|c| dom::classes(&c))
                    .find_map(|c| c.strip_prefix("language-").or_else(|| c.strip_prefix("lang-")).map(str::to_string));
                let text = dom::text(n);
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                vec![Block::Raw { lang, text: Arc::from(text) }]
            }
            "hr" => vec![Block::Rule],
            "figure" => {
                let cap = cs.iter().find(|c| dom::tag(c) == Some("figcaption"));
                let body: Vec<Handle> = cs.iter().filter(|c| dom::tag(c) != Some("figcaption")).cloned().collect();
                let body = self.blocks(&body);
                let caption = cap.map(|c| trim_inlines(self.inlines(&dom::children(c)))).filter(|c| !c.is_empty());
                if body.is_empty() && caption.is_none() {
                    return vec![];
                }
                vec![Block::Figure { body: Content::Block(body), caption, kind: None }]
            }
            "table" => self.table(n),
            "math" => vec![self.math_block(n)],
            _ => self.blocks(&cs),
        }
    }

    fn table(&self, n: &Handle) -> Vec<Block> {
        // Rows in document order (thead/tbody/tfoot or direct).
        let rows: Vec<Handle> = dom::descendants(n)
            .into_iter()
            .filter(|r| dom::tag(r) == Some("tr"))
            .filter(|r| {
                // Rows of nested tables belong to those.
                let mut cur = dom::parent(r);
                while let Some(p) = cur {
                    if dom::tag(&p) == Some("table") {
                        return std::rc::Rc::ptr_eq(&p, n);
                    }
                    cur = dom::parent(&p);
                }
                false
            })
            .collect();
        let cells = |r: &Handle| -> Vec<Handle> {
            dom::children(r).into_iter().filter(|c| matches!(dom::tag(c), Some("td" | "th"))).collect()
        };
        let regular = !rows.is_empty()
            && rows.iter().all(|r| {
                cells(r).iter().all(|c| {
                    dom::attr(c, "colspan").is_none_or(|v| v.trim() == "1")
                        && dom::attr(c, "rowspan").is_none_or(|v| v.trim() == "1")
                        && !dom::descendants(c).iter().skip(1).any(|d| dom::tag(d) == Some("table"))
                })
            })
            && {
                let w = cells(&rows[0]).len();
                w > 0 && rows.iter().all(|r| cells(r).len() == w)
            };
        if !regular {
            let fallback = dom::squash(&dom::text(n));
            return vec![html_block(dom::outer_html(n), &fallback)];
        }
        let columns = cells(&rows[0]).len();
        let conv = |r: &Handle| -> Vec<Content> {
            cells(r)
                .iter()
                .map(|c| {
                    let b = self.blocks(&dom::children(c));
                    match b.as_slice() {
                        [Block::Paragraph(i)] => Content::Inline(i.clone()),
                        _ => Content::Block(b),
                    }
                })
                .collect()
        };
        let header_row = cells(&rows[0]).iter().all(|c| dom::tag(c) == Some("th"));
        let (header, body) = if header_row { (Some(conv(&rows[0])), &rows[1..]) } else { (None, &rows[..]) };
        vec![Block::Table { columns, header, rows: body.iter().map(conv).collect() }]
    }

    fn inlines(&self, nodes: &[Handle]) -> Vec<Inline> {
        let mut out = Vec::new();
        for n in nodes {
            self.inline(n, &mut out);
        }
        merge_text(out)
    }

    fn inline(&self, n: &Handle, out: &mut Vec<Inline>) {
        match &n.data {
            NodeData::Text { contents } => {
                let s = contents.borrow();
                let mut t = String::with_capacity(s.len());
                let mut ws = false;
                for c in s.chars() {
                    if c.is_whitespace() {
                        if !ws {
                            t.push(' ');
                        }
                        ws = true;
                    } else {
                        t.push(c);
                        ws = false;
                    }
                }
                if !t.is_empty() {
                    out.push(text(t));
                }
            }
            NodeData::Element { .. } => {
                let t = dom::tag(n).unwrap_or("");
                let cs = dom::children(n);
                match t {
                    "em" | "i" | "cite" | "var" | "dfn" => out.push(Inline::Emph(self.inlines(&cs))),
                    "strong" | "b" => out.push(Inline::Strong(self.inlines(&cs))),
                    "code" | "tt" | "kbd" | "samp" => {
                        out.push(Inline::RawSpan { lang: None, text: Arc::from(dom::text(n).as_str()) })
                    }
                    "br" => out.push(Inline::Break),
                    "a" => {
                        let body = self.inlines(&cs);
                        match dom::attr(n, "href").filter(|h| !h.is_empty()) {
                            Some(url) => out.push(self.ctx.link(url, body)),
                            None => out.extend(body),
                        }
                    }
                    "img" => self.image(n, out),
                    "sub" => out.push(span("sub", self.inlines(&cs))),
                    "sup" => out.push(span("super", self.inlines(&cs))),
                    "s" | "del" | "strike" => out.push(span("strike", self.inlines(&cs))),
                    "u" | "ins" => out.push(span("underline", self.inlines(&cs))),
                    "q" => {
                        out.push(text("\u{201c}"));
                        out.extend(self.inlines(&cs));
                        out.push(text("\u{201d}"));
                    }
                    "math" => out.push(self.math_inline(n)),
                    "svg" | "video" | "audio" | "canvas" | "picture" | "source" | "title" | "head" => {}
                    "span" if !keep_classes(n).is_empty() => {
                        let body = self.inlines(&cs);
                        if !body.is_empty() {
                            out.push(Inline::Span {
                                role: Symbol::new("ext-span"),
                                attrs: vec![(Symbol::new("class"), keep_classes(n))],
                                body,
                            });
                        }
                    }
                    _ => out.extend(self.inlines(&cs)),
                }
            }
            _ => {}
        }
    }

    fn image(&self, n: &Handle, out: &mut Vec<Inline>) {
        let Some(src) = dom::attr(n, "src").filter(|s| !s.is_empty()) else { return };
        let alt = dom::attr(n, "alt").filter(|a| !a.trim().is_empty());
        match self.ctx.images {
            Images::Drop => {}
            Images::Hotlink => out.push(Inline::Image { src: helia_core::ImageSrc::Url(src), alt }),
            Images::Link => {
                let label = format!("[image{}]", alt.as_deref().map(|a| format!(": {a}")).unwrap_or_default());
                out.push(Inline::Link { url: src, body: vec![text(label)] })
            }
        }
    }

    fn tex_of(&self, n: &Handle) -> Option<String> {
        dom::descendants(n)
            .into_iter()
            .find(|a| {
                dom::tag(a) == Some("annotation") && dom::attr(a, "encoding").as_deref() == Some("application/x-tex")
            })
            .map(|a| dom::text(&a))
            .or_else(|| dom::attr(n, "alttext"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn math_inline(&self, n: &Handle) -> Inline {
        let tex = self.tex_of(n);
        match (self.ctx.src.math.as_str(), &tex) {
            ("tex", Some(t)) => match helia_texmath::tex_to_typst_mode(t, &helia_texmath::MacroTable::new(), false) {
                Ok(src) => Inline::Math { src: Arc::from(src.as_str()) },
                Err(_) => tex_span(t, false),
            },
            ("keep", Some(t)) => tex_span(t, false),
            _ => {
                let fallback = tex.clone().unwrap_or_else(|| dom::squash(&dom::text(n)));
                html_inline(dom::outer_html(n), &fallback)
            }
        }
    }

    fn math_block(&self, n: &Handle) -> Block {
        let math = if dom::tag(n) == Some("math") {
            n.clone()
        } else {
            dom::descendants(n).into_iter().find(|d| dom::tag(d) == Some("math")).unwrap_or(n.clone())
        };
        let tex = self.tex_of(&math);
        match (self.ctx.src.math.as_str(), &tex) {
            ("tex", Some(t)) => match helia_texmath::tex_to_typst_mode(t, &helia_texmath::MacroTable::new(), true) {
                Ok(src) => Block::Math { src: Arc::from(src.as_str()) },
                Err(_) => Block::Paragraph(vec![tex_span(t, true)]),
            },
            ("keep", Some(t)) => Block::Paragraph(vec![tex_span(t, true)]),
            _ => {
                let fallback = tex.clone().unwrap_or_else(|| dom::squash(&dom::text(&math)));
                let mut b = html_block(dom::outer_html(&math), &fallback);
                if let Block::Group { attrs, .. } = &mut b {
                    attrs.push((Symbol::new("display"), "block".into()));
                }
                b
            }
        }
    }
}

fn span(role: &str, body: Vec<Inline>) -> Inline {
    Inline::Span { role: Symbol::new(role), attrs: vec![], body }
}

/// TeX kept verbatim for a client-side renderer (KaTeX style).
pub fn tex_span(tex: &str, display: bool) -> Inline {
    Inline::Span {
        role: Symbol::new("ext-tex"),
        attrs: vec![(Symbol::new("display"), if display { "block" } else { "inline" }.into())],
        body: vec![text(if display { format!("\\[{tex}\\]") } else { format!("\\({tex}\\)") })],
    }
}

/// Merge adjacent text runs.
pub fn merge_text(v: Vec<Inline>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(v.len());
    for i in v {
        match (out.last_mut(), i) {
            (Some(Inline::Text(a)), Inline::Text(b)) => {
                let mut s = a.to_string();
                if s.ends_with(' ') && b.starts_with(' ') {
                    s.push_str(&b[1..]);
                } else {
                    s.push_str(&b);
                }
                *a = Arc::from(s.as_str());
            }
            (_, i) => out.push(i),
        }
    }
    out
}

/// Trim whitespace at the edges of an inline run.
pub fn trim_inlines(mut v: Vec<Inline>) -> Vec<Inline> {
    while let Some(Inline::Text(t)) = v.first() {
        let s = t.trim_start();
        if s.is_empty() {
            v.remove(0);
        } else {
            let s = Arc::from(s);
            v[0] = Inline::Text(s);
            break;
        }
    }
    while let Some(Inline::Text(t)) = v.last() {
        let s = t.trim_end();
        if s.is_empty() {
            v.pop();
        } else {
            let s = Arc::from(s);
            let n = v.len() - 1;
            v[n] = Inline::Text(s);
            break;
        }
    }
    while matches!(v.last(), Some(Inline::Break)) {
        v.pop();
    }
    v
}

/// The first `n` paragraphs of a block list (descending into groups).
pub fn excerpt(blocks: &[Block], n: usize) -> Vec<Block> {
    let mut out = Vec::new();
    fn go(bs: &[Block], n: usize, out: &mut Vec<Block>) {
        for b in bs {
            if out.len() >= n {
                return;
            }
            match b {
                Block::Paragraph(i) if !i.is_empty() => out.push(b.clone()),
                Block::Group { body: Content::Block(inner), role, .. } if role.as_str() != "ext-html" => {
                    go(inner, n, out)
                }
                _ => {}
            }
        }
    }
    go(blocks, n.max(1), &mut out);
    out
}

/// The source's class names on an element, as class tokens (so a source's
/// scoped CSS can style them), without MediaWiki/MathJax bookkeeping.
fn keep_classes(n: &Handle) -> String {
    dom::classes(n)
        .into_iter()
        .map(|c| class_token(&c))
        .filter(|c| {
            !c.is_empty()
                && !c.starts_with("helia-")
                && !c.starts_with("mw-")
                && !c.starts_with("MJX")
                && !c.starts_with("mwe-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}
