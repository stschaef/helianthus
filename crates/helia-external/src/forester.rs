//! Remote projects: Forester's published XML (Forester 4 `<base>/<id>.xml`,
//! Forester 5 `<base>/<id>/index.xml`) and helia's published content JSON
//! (`<id>.content.json`) to helia content.

use std::sync::Arc;

use helia_core::{Block, Content, EnumItem, ImageSrc, Inline, Symbol};
use roxmltree::{Node, NodeType};

use crate::extract::{self, Ctx, Extracted, Images, merge_text, tex_span, text, trim_inlines};

const FR: &str = "http://www.forester-notes.org";
const HTML: &str = "http://www.w3.org/1999/xhtml";

/// The page URL of a remote tree.
pub fn tree_url(template: Option<&str>, id: &str) -> Option<String> {
    let t = template?;
    Some(if t.contains("{id}") { t.replace("{id}", id) } else { format!("{}/{id}/", t.trim_end_matches('/')) })
}

/// Extract a Forester XML tree.
pub fn forester(ctx: &Ctx, raw: &str) -> Result<Extracted, String> {
    let doc = roxmltree::Document::parse_with_options(
        raw,
        roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() },
    )
    .map_err(|e| format!("not Forester XML: {e}"))?;
    let root = doc.root_element();
    if !is(&root, FR, "tree") {
        return Err(format!("not a Forester tree (root element `{}`)", root.tag_name().name()));
    }
    let fm = child(&root, FR, "frontmatter");
    let mut meta = Vec::new();
    let mut title = None;
    let mut title_text = String::new();
    if let Some(fm) = fm {
        if let Some(t) = child(&fm, FR, "title") {
            let c = Conv { ctx };
            let is = trim_inlines(c.inlines(&t));
            title_text = t.attribute("text").map(str::to_string).unwrap_or_else(|| plain(&is));
            title = Some(is);
        }
        if let Some(t) = child(&fm, FR, "taxon") {
            meta.push(("taxon".into(), squash(&all_text(&t))));
        }
        if let Some(d) = child(&fm, FR, "date") {
            let part = |n: &str| child(&d, FR, n).map(|x| all_text(&x).trim().to_string());
            let mut s = part("year").unwrap_or_default();
            for p in ["month", "day"] {
                if let Some(v) = part(p) {
                    s.push_str(&format!("-{:0>2}", v));
                }
            }
            if !s.is_empty() {
                meta.push(("date".into(), s));
            }
        }
        if let Some(a) = child(&fm, FR, "authors") {
            let names: Vec<String> = a
                .children()
                .filter(|n| is(n, FR, "author"))
                .map(|n| squash(&all_text(&n)))
                .filter(|s| !s.is_empty())
                .collect();
            if !names.is_empty() {
                meta.push(("authors".into(), names.join(", ")));
            }
        }
        if let Some(u) = child(&fm, FR, "uri") {
            meta.push(("uri".into(), all_text(&u).trim().to_string()));
        }
    }
    let blocks = match child(&root, FR, "mainmatter") {
        Some(m) => Conv { ctx }.blocks(&m),
        None => vec![],
    };
    let sections = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Group { role, attrs, .. } if role.as_str() == "ext-tree" => {
                let id = attrs.iter().find(|(k, _)| k.as_str() == "entry").map(|(_, v)| v.clone())?;
                let t = attrs.iter().find(|(k, _)| k.as_str() == "summary").map(|(_, v)| v.clone()).unwrap_or_default();
                Some((id, t))
            }
            _ => None,
        })
        .collect();
    Ok(Extracted { title, title_text, blocks, sections, meta })
}

fn is(n: &Node, ns: &str, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace().is_none_or(|x| x == ns)
}

fn child<'a, 'i>(n: &Node<'a, 'i>, ns: &str, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, ns, name))
}

fn all_text(n: &Node) -> String {
    n.descendants().filter(|d| d.node_type() == NodeType::Text).map(|d| d.text().unwrap_or("")).collect()
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn plain(is: &[Inline]) -> String {
    Content::Inline(is.to_vec()).plain_text()
}

struct Conv<'a> {
    ctx: &'a Ctx<'a>,
}

impl Conv<'_> {
    fn name<'n>(&self, n: &'n Node) -> &'n str {
        n.tag_name().name()
    }

    fn is_block(&self, n: &Node) -> bool {
        if !n.is_element() {
            return false;
        }
        let ns = n.tag_name().namespace().unwrap_or(FR);
        let name = self.name(n);
        match (ns, name) {
            (FR, "tex") => n.attribute("display") == Some("block"),
            (FR, "tree" | "transclude" | "p" | "ul" | "ol" | "li" | "pre" | "blockquote" | "figure" | "resource") => {
                true
            }
            (HTML, t) => matches!(
                t,
                "p" | "ul"
                    | "ol"
                    | "li"
                    | "pre"
                    | "blockquote"
                    | "figure"
                    | "table"
                    | "div"
                    | "section"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "hr"
                    | "dl"
                    | "figcaption"
            ),
            _ => false,
        }
    }

    fn blocks(&self, parent: &Node) -> Vec<Block> {
        let mut out = Vec::new();
        let mut run: Vec<Node> = Vec::new();
        for c in parent.children() {
            if self.is_block(&c) {
                self.flush(&mut run, &mut out);
                out.extend(self.block(&c));
            } else if c.is_element() || c.is_text() {
                run.push(c);
            }
        }
        self.flush(&mut run, &mut out);
        out
    }

    fn flush(&self, run: &mut Vec<Node>, out: &mut Vec<Block>) {
        if run.is_empty() {
            return;
        }
        let mut is = Vec::new();
        for n in run.drain(..) {
            self.inline(&n, &mut is);
        }
        let is = trim_inlines(merge_text(is));
        if !is.is_empty() {
            out.push(Block::Paragraph(is));
        }
    }

    fn block(&self, n: &Node) -> Vec<Block> {
        let ns = n.tag_name().namespace().unwrap_or(FR);
        match (ns, self.name(n)) {
            (FR, "tex") => {
                let tex = all_text(n);
                vec![
                    self.tex(&tex, true)
                        .map(|s| Block::Math { src: Arc::from(s.as_str()) })
                        .unwrap_or_else(|| Block::Paragraph(vec![tex_span(tex.trim(), true)])),
                ]
            }
            (FR, "tree") => vec![self.subtree(n)],
            (FR, "transclude") => {
                let id = all_text(n).trim().to_string();
                vec![Block::Paragraph(vec![self.tree_link(&id, vec![text(&id)])])]
            }
            (FR, "resource") => match n.children().find(|c| is(c, FR, "resource-content")) {
                Some(rc) => self.blocks(&rc),
                None => vec![],
            },
            (_, "p" | "div" | "section" | "li" | "figcaption") => self.blocks(n),
            (_, "ul") => vec![Block::List { marker: None, tight: true, items: self.items(n) }],
            (_, "ol") => vec![Block::Enum {
                numbering: None,
                start: 1,
                tight: true,
                items: self.items(n).into_iter().map(|b| EnumItem { number: None, body: b }).collect(),
            }],
            (_, "pre") => vec![Block::Raw { lang: None, text: Arc::from(all_text(n).trim_end_matches('\n')) }],
            (_, "blockquote") => vec![Block::Quote { attribution: None, body: Content::Block(self.blocks(n)) }],
            (_, "figure") => vec![Block::Figure { body: Content::Block(self.blocks(n)), caption: None, kind: None }],
            (_, "hr") => vec![Block::Rule],
            (_, h @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6")) => {
                let l: u8 = h[1..].parse().unwrap_or(1);
                let level = (l as i16 - self.ctx.shift.0 as i16 + self.ctx.shift.1 as i16).clamp(1, 6) as u8;
                let mut is = Vec::new();
                for c in n.children() {
                    self.inline(&c, &mut is);
                }
                vec![Block::Heading { level, body: trim_inlines(merge_text(is)), numbering: None, outlined: false }]
            }
            (_, "table" | "dl") => {
                let html = serialize_html(n);
                vec![extract::html_block(html, &squash(&all_text(n)))]
            }
            _ => self.blocks(n),
        }
    }

    fn items(&self, n: &Node) -> Vec<Content> {
        n.children()
            .filter(|c| c.is_element() && self.name(c) == "li")
            .map(|li| Content::Block(self.blocks(&li)))
            .collect()
    }

    /// A transcluded subtree, inlined by Forester: a collapsible group.
    fn subtree(&self, n: &Node) -> Block {
        let fm = child(n, FR, "frontmatter");
        let title = fm
            .and_then(|f| child(&f, FR, "title"))
            .map(|t| t.attribute("text").map(str::to_string).unwrap_or_else(|| squash(&all_text(&t))));
        let taxon = fm.and_then(|f| child(&f, FR, "taxon")).map(|t| squash(&all_text(&t)));
        let addr = fm
            .and_then(|f| child(&f, FR, "display-uri").or_else(|| child(&f, FR, "addr")))
            .map(|a| all_text(&a).trim().to_string());
        let summary = match (&taxon, &title) {
            (Some(tx), Some(t)) => format!("{}. {t}", capitalize(tx)),
            (None, Some(t)) => t.clone(),
            (Some(tx), None) => capitalize(tx),
            (None, None) => addr.clone().unwrap_or_default(),
        };
        let body = child(n, FR, "mainmatter").map(|m| self.blocks(&m)).unwrap_or_default();
        let mut attrs = vec![(Symbol::new("collapsible"), "true".to_string()), (Symbol::new("summary"), summary)];
        if n.attribute("expanded") == Some("false") {
            attrs.push((Symbol::new("open"), "false".into()));
        }
        if let Some(a) = addr {
            attrs.push((Symbol::new("entry"), a));
        }
        if let Some(t) = taxon {
            attrs.push((Symbol::new("taxon"), t));
        }
        Block::Group { role: Symbol::new("ext-tree"), attrs, body: Content::Block(body) }
    }

    fn tex(&self, tex: &str, display: bool) -> Option<String> {
        if self.ctx.src.math == "keep" {
            return None;
        }
        helia_texmath::tex_to_typst_mode(tex.trim(), &helia_texmath::MacroTable::new(), display).ok()
    }

    fn tree_link(&self, id: &str, body: Vec<Inline>) -> Inline {
        match tree_url(self.ctx.src.tree_url.as_deref(), id) {
            Some(url) => Inline::Span {
                role: Symbol::new("ext-link"),
                attrs: vec![
                    (Symbol::new("class"), format!("helia-ext-{}", extract::class_token(&self.ctx.src.name))),
                    (Symbol::new("source"), self.ctx.src.name.clone()),
                    (Symbol::new("page"), id.to_string()),
                ],
                body: vec![Inline::Link { url, body }],
            },
            None => Inline::Span { role: Symbol::new("ext-link"), attrs: vec![], body },
        }
    }

    fn url(&self, href: &str) -> Option<String> {
        let h = href.trim();
        if h.starts_with('/') && !h.starts_with("//") {
            return self.ctx.resolve_url(h.trim_start_matches('/'));
        }
        self.ctx.resolve_url(h)
    }

    fn inlines(&self, n: &Node) -> Vec<Inline> {
        let mut out = Vec::new();
        for c in n.children() {
            self.inline(&c, &mut out);
        }
        merge_text(out)
    }

    fn inline(&self, n: &Node, out: &mut Vec<Inline>) {
        if n.is_text() {
            let t = n.text().unwrap_or("");
            let mut s = String::new();
            let mut ws = false;
            for c in t.chars() {
                if c.is_whitespace() {
                    if !ws {
                        s.push(' ');
                    }
                    ws = true;
                } else {
                    s.push(c);
                    ws = false;
                }
            }
            if !s.is_empty() {
                out.push(text(s));
            }
            return;
        }
        if !n.is_element() {
            return;
        }
        let ns = n.tag_name().namespace().unwrap_or(FR);
        match (ns, self.name(n)) {
            (FR, "tex") => {
                let tex = all_text(n);
                let display = n.attribute("display") == Some("block");
                out.push(match self.tex(&tex, display) {
                    Some(s) => Inline::Math { src: Arc::from(s.as_str()) },
                    None => tex_span(tex.trim(), display),
                });
            }
            (FR, "link") => {
                let body = self.inlines(n);
                let href = n.attribute("href").unwrap_or("");
                let local = n.attribute("type") == Some("local") || n.attribute("addr").is_some();
                if local {
                    let id = n
                        .attribute("addr")
                        .map(str::to_string)
                        .or_else(|| n.attribute("display-uri").map(str::to_string))
                        .unwrap_or_else(|| {
                            href.trim_matches('/').trim_end_matches(".xml").trim_end_matches("/index").to_string()
                        });
                    out.push(self.tree_link(&id, body));
                } else if let Some(u) = self.url(href) {
                    out.push(Inline::Link { url: u, body });
                } else {
                    out.extend(body);
                }
            }
            (FR, "ref") => {
                let id = n.attribute("addr").unwrap_or("").to_string();
                let label = n.attribute("taxon").map(|t| format!("{} {id}", capitalize(t))).unwrap_or(id.clone());
                out.push(self.tree_link(&id, vec![text(label)]));
            }
            (FR, "meta" | "info" | "contextual-number" | "frontmatter" | "backmatter" | "resource-source") => {}
            (_, "em" | "i") => out.push(Inline::Emph(self.inlines(n))),
            (_, "strong" | "b") => out.push(Inline::Strong(self.inlines(n))),
            (_, "code" | "tt" | "kbd") => {
                out.push(Inline::RawSpan { lang: None, text: Arc::from(all_text(n).as_str()) })
            }
            (_, "br") => out.push(Inline::Break),
            (_, "sub") => out.push(Inline::Span { role: Symbol::new("sub"), attrs: vec![], body: self.inlines(n) }),
            (_, "sup") => out.push(Inline::Span { role: Symbol::new("super"), attrs: vec![], body: self.inlines(n) }),
            (HTML, "a") => {
                let body = self.inlines(n);
                match n.attribute("href").and_then(|h| self.url(h)) {
                    Some(u) => out.push(Inline::Link { url: u, body }),
                    None => out.extend(body),
                }
            }
            (HTML, "img") => {
                if let Some(u) = n.attribute("src").and_then(|s| self.url(s)) {
                    let alt = n.attribute("alt").map(str::to_string);
                    match self.ctx.images {
                        Images::Drop => {}
                        Images::Hotlink => out.push(Inline::Image { src: ImageSrc::Url(u), alt }),
                        Images::Link => out.push(Inline::Link {
                            url: u,
                            body: vec![text(format!("[image{}]", alt.map(|a| format!(": {a}")).unwrap_or_default()))],
                        }),
                    }
                }
            }
            (HTML, "iframe" | "script" | "style") => {}
            _ => out.extend(self.inlines(n)),
        }
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// Serialize an XML subtree as HTML (namespace prefixes dropped).
fn serialize_html(n: &Node) -> String {
    let mut s = String::new();
    fn go(n: &Node, s: &mut String) {
        if n.is_text() {
            s.push_str(&html_escape(n.text().unwrap_or("")));
            return;
        }
        if !n.is_element() {
            return;
        }
        let name = n.tag_name().name();
        s.push('<');
        s.push_str(name);
        for a in n.attributes() {
            s.push_str(&format!(" {}=\"{}\"", a.name(), html_escape(a.value())));
        }
        s.push('>');
        for c in n.children() {
            go(&c, s);
        }
        s.push_str(&format!("</{name}>"));
    }
    go(n, &mut s);
    s
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

// ------------------------------------------------------------------ helia JSON

/// The published per-entry content document of a Helianthus project
/// (`<id>.content.json`).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ContentDoc {
    pub format: String,
    pub version: u32,
    pub id: String,
    pub title: Option<Content>,
    pub title_text: String,
    pub kind: String,
    #[serde(default)]
    pub taxon: Option<String>,
    /// Page URL relative to the site root.
    pub url: String,
    pub content: Content,
}

/// Extract a helia content document.
pub fn helia_json(ctx: &Ctx, raw: &str) -> Result<Extracted, String> {
    let doc: ContentDoc = serde_json::from_str(raw).map_err(|e| format!("not a helia content document: {e}"))?;
    if doc.format != "helia-content" {
        return Err(format!("unexpected format `{}` (expected helia-content)", doc.format));
    }
    let title = doc.title.as_ref().map(|t| {
        let c = t.clone();
        rewrite_inlines(ctx, c.as_inlines().unwrap_or_default())
    });
    let blocks = rewrite_blocks(ctx, doc.content.into_blocks());
    let mut meta = vec![("kind".to_string(), doc.kind.clone())];
    if let Some(t) = doc.taxon {
        meta.push(("taxon".into(), t));
    }
    Ok(Extracted { title, title_text: doc.title_text, blocks, sections: vec![], meta })
}

fn rewrite_blocks(ctx: &Ctx, bs: Vec<Block>) -> Vec<Block> {
    bs.into_iter().filter_map(|b| rewrite_block(ctx, b)).collect()
}

fn rewrite_content(ctx: &Ctx, c: Content) -> Content {
    match c {
        Content::Block(b) => Content::Block(rewrite_blocks(ctx, b)),
        Content::Inline(i) => Content::Inline(rewrite_inlines(ctx, i)),
    }
}

fn shift_level(ctx: &Ctx, l: u8) -> u8 {
    (l as i16 - 1 + ctx.shift.1 as i16).clamp(1, 6) as u8
}

fn rewrite_block(ctx: &Ctx, b: Block) -> Option<Block> {
    let conv = Conv { ctx };
    Some(match b {
        Block::Paragraph(i) => Block::Paragraph(rewrite_inlines(ctx, i)),
        Block::Heading { level, body, numbering, .. } => Block::Heading {
            level: shift_level(ctx, level),
            body: rewrite_inlines(ctx, body),
            numbering,
            outlined: false,
        },
        Block::List { marker, tight, items } => {
            Block::List { marker, tight, items: items.into_iter().map(|c| rewrite_content(ctx, c)).collect() }
        }
        Block::Enum { numbering, start, tight, items } => Block::Enum {
            numbering,
            start,
            tight,
            items: items
                .into_iter()
                .map(|i| EnumItem { number: i.number, body: rewrite_content(ctx, i.body) })
                .collect(),
        },
        Block::Terms { tight, items } => Block::Terms {
            tight,
            items: items
                .into_iter()
                .map(|i| helia_core::TermItem {
                    term: rewrite_inlines(ctx, i.term),
                    description: rewrite_content(ctx, i.description),
                })
                .collect(),
        },
        Block::Quote { attribution, body } => {
            Block::Quote { attribution: attribution.map(|a| rewrite_inlines(ctx, a)), body: rewrite_content(ctx, body) }
        }
        Block::Figure { body, caption, kind } => {
            Block::Figure { body: rewrite_content(ctx, body), caption: caption.map(|c| rewrite_inlines(ctx, c)), kind }
        }
        Block::Table { columns, header, rows } => Block::Table {
            columns,
            header: header.map(|h| h.into_iter().map(|c| rewrite_content(ctx, c)).collect()),
            rows: rows.into_iter().map(|r| r.into_iter().map(|c| rewrite_content(ctx, c)).collect()).collect(),
        },
        Block::Transclude { id, .. } | Block::Transcluded { id, .. } => {
            // Remote transclusions are not expanded (one fetch per page):
            // a link to the remote tree.
            Block::Paragraph(vec![text("\u{21b3} "), conv.tree_link(id.as_str(), vec![text(id.as_str())])])
        }
        Block::Island(_) | Block::Widget { .. } => return None,
        Block::Html { body, .. } => {
            return Some(Block::Group {
                role: Symbol::new("ext-remote"),
                attrs: vec![],
                body: rewrite_content(ctx, body),
            });
        }
        Block::Image { src, alt } => Block::Image { src: rewrite_src(ctx, src), alt },
        Block::Pdf { asset, .. } => Block::Paragraph(vec![Inline::Link {
            url: ctx.resolve_url(asset.url.trim_start_matches('/')).unwrap_or_default(),
            body: vec![text(&asset.name)],
        }]),
        Block::Group { role, attrs, body } => Block::Group { role, attrs, body: rewrite_content(ctx, body) },
        Block::Labelled { body, .. } => return rewrite_block(ctx, *body),
        Block::FootnoteDef { number, body } => Block::FootnoteDef { number, body: rewrite_content(ctx, body) },
        other @ (Block::Raw { .. } | Block::Math { .. } | Block::Rule | Block::Error { .. }) => other,
    })
}

fn rewrite_src(ctx: &Ctx, src: ImageSrc) -> ImageSrc {
    match src {
        ImageSrc::Asset(a) => ImageSrc::Url(ctx.resolve_url(a.url.trim_start_matches('/')).unwrap_or(a.url)),
        u => u,
    }
}

fn rewrite_inlines(ctx: &Ctx, is: Vec<Inline>) -> Vec<Inline> {
    let conv = Conv { ctx };
    is.into_iter()
        .filter_map(|i| {
            Some(match i {
                Inline::Emph(b) => Inline::Emph(rewrite_inlines(ctx, b)),
                Inline::Strong(b) => Inline::Strong(rewrite_inlines(ctx, b)),
                Inline::Link { url, body } => {
                    Inline::Link { url: ctx.resolve_url(&url).unwrap_or(url), body: rewrite_inlines(ctx, body) }
                }
                Inline::EntryLink { id, label, body } => {
                    let body = body.map(|b| rewrite_inlines(ctx, b)).unwrap_or_else(|| vec![text(id.as_str())]);
                    let mut l = conv.tree_link(id.as_str(), body);
                    if let (Some(label), Inline::Span { body, .. }) = (label, &mut l)
                        && let Some(Inline::Link { url, .. }) = body.first_mut()
                    {
                        url.push('#');
                        url.push_str(label.as_str());
                    }
                    l
                }
                Inline::LabelRef { label, supplement } => Inline::Span {
                    role: Symbol::new("ext-ref"),
                    attrs: vec![],
                    body: supplement.unwrap_or_else(|| vec![text(label.as_str())]),
                },
                Inline::Cite { key, rendered, .. } => text(rendered.unwrap_or_else(|| format!("[{key}]"))),
                Inline::Island(_) | Inline::Widget { .. } => return None,
                Inline::Footnote(c) => Inline::Footnote(rewrite_content(ctx, c)),
                Inline::Image { src, alt } => Inline::Image { src: rewrite_src(ctx, src), alt },
                Inline::Html { body, .. } => {
                    Inline::Span { role: Symbol::new("ext-remote"), attrs: vec![], body: rewrite_inlines(ctx, body) }
                }
                Inline::Span { role, attrs, body } => Inline::Span { role, attrs, body: rewrite_inlines(ctx, body) },
                other => other,
            })
        })
        .collect()
}
