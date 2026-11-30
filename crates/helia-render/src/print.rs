//! The printer: a total function from content trees to HTML.

use std::collections::{BTreeMap, BTreeSet};

use helia_core::content::{Attrs, EnumItem, ImageSrc, TermItem};
use helia_core::{
    AssetRecord, Block, Content, Diagnostic, EntryId, ExternRequest, ExternResult, Hash, Inline, Label, RenderCtx,
    Symbol, codes,
};

use crate::escape::{self, class_token, data_attr_name, download_name, id_token, push_attr, url_is_safe};
use crate::numbering::{self, Counter};
use crate::sanitize::{
    HTML_ATTR_PREFIXES, HTML_GENERIC_ATTRS, HTML_TAG_ATTRS, HTML_TAGS, PHRASING_TAGS, VOID_TAGS, sanitize_html,
    sanitize_svg,
};

/// Group roles that map to an HTML element of the same name.
pub(crate) const GROUP_ELEMENTS: &[&str] = &["header", "nav", "aside", "footer", "section", "main", "article"];

/// Default numbering pattern of transclusions.
const SECTION_PATTERN: &str = "1.1";

pub(crate) struct Printer<'a> {
    ctx: &'a dyn RenderCtx,
    numbering: bool,
    /// Headings form collapsible sections; raw blocks are collapsible.
    collapsible: bool,
    /// Nesting depth of groups in which headings do not form sections
    /// (`header`, `nav`, or `sections: "false"`).
    no_sections: u32,
    pub out: String,
    pub diags: Vec<Diagnostic>,
    pub widgets: BTreeSet<Symbol>,
    pub has_math: bool,
    pub pending: Vec<ExternRequest>,
    pending_keys: BTreeSet<Hash>,
    counter: Counter,
    /// Depth of nested link contexts: links inside links render as spans.
    in_link: u32,
    /// Entry whose labels are in scope: `None` for the page's own entry
    /// (label ids unprefixed), `Some(child)` inside a transclusion.
    scope: Vec<Option<EntryId>>,
    /// External sources whose stylesheet was printed (`ext-style`).
    pub(crate) ext_styles: BTreeSet<String>,
    /// Figure counters by kind (`image`, `table`, `raw`, custom).
    fig_counts: BTreeMap<String, u32>,
    /// Numbered reference targets by printed id: (supplement, number), e.g.
    /// `("Section", "1.2")`, `("Figure", "3")`.
    targets: BTreeMap<String, (String, String)>,
    /// Label references printed as placeholders, resolved by
    /// [`Printer::resolve_refs`] once every target has been numbered (a
    /// reference may precede its target).
    refs: Vec<RefSlot>,
    /// Entries whose transclusion already carries the entry's anchor id
    /// ([`helia_core::toc_anchor`]): only the first transclusion of an entry does.
    anchors: BTreeSet<String>,
}

/// A label reference whose text depends on its target's number.
struct RefSlot {
    target: String,
    /// The explicit supplement, printed as HTML.
    supplement: Option<String>,
    /// Text when the target has no number: the supplement or the label.
    fallback: String,
}

/// Marker delimiting a reference placeholder in the output (private-use
/// characters; replaced before the HTML leaves the printer).
const REF_OPEN: char = '\u{F8F0}';
const REF_CLOSE: char = '\u{F8F1}';

impl<'a> Printer<'a> {
    pub fn new(ctx: &'a dyn RenderCtx, numbering: bool, collapsible: bool) -> Self {
        Self {
            ctx,
            numbering,
            collapsible,
            no_sections: 0,
            out: String::new(),
            diags: Vec::new(),
            widgets: BTreeSet::new(),
            has_math: false,
            pending: Vec::new(),
            pending_keys: BTreeSet::new(),
            counter: Counter::default(),
            in_link: 0,
            scope: vec![None],
            ext_styles: BTreeSet::new(),
            fig_counts: BTreeMap::new(),
            targets: BTreeMap::new(),
            refs: Vec::new(),
            anchors: BTreeSet::new(),
        }
    }

    /// Replace reference placeholders with their final text, as typst does:
    /// a numbered target prints `supplement number` ("Section 1.2",
    /// "Figure 3", or the explicit supplement followed by the number);
    /// anything else prints the explicit supplement or the label.
    pub fn resolve_refs(&mut self) {
        if self.refs.is_empty() {
            return;
        }
        let mut out = String::with_capacity(self.out.len());
        let mut rest = self.out.as_str();
        while let Some(i) = rest.find(REF_OPEN) {
            out.push_str(&rest[..i]);
            let after = &rest[i + REF_OPEN.len_utf8()..];
            let Some(j) = after.find(REF_CLOSE) else {
                out.push_str(&rest[i..]);
                rest = "";
                break;
            };
            let slot = after[..j].parse::<usize>().ok().and_then(|n| self.refs.get(n));
            if let Some(slot) = slot {
                match self.targets.get(&slot.target) {
                    Some((supp, num)) => {
                        match &slot.supplement {
                            Some(s) => out.push_str(s),
                            None => escape::text(&mut out, supp),
                        }
                        out.push('\u{a0}');
                        escape::text(&mut out, num);
                    }
                    None => out.push_str(&slot.fallback),
                }
            }
            rest = &after[j + REF_CLOSE.len_utf8()..];
        }
        out.push_str(rest);
        self.out = out;
    }

    /// Print `f`'s output into a separate string.
    fn capture(&mut self, f: impl FnOnce(&mut Self)) -> String {
        let saved = std::mem::take(&mut self.out);
        f(self);
        std::mem::replace(&mut self.out, saved)
    }

    // ------------------------------------------------------------ helpers

    fn push(&mut self, s: &str) {
        self.out.push_str(s);
    }

    fn text(&mut self, s: &str) {
        escape::text(&mut self.out, s);
    }

    fn attr(&mut self, name: &str, value: &str) {
        push_attr(&mut self.out, name, value);
    }

    fn id_attr(&mut self, id: &Option<String>) {
        if let Some(id) = id {
            self.attr("id", id);
        }
    }

    fn label_id(&self, l: &Label) -> String {
        match self.scope.last().cloned().flatten() {
            Some(e) => id_token(&format!("{e}:{l}")),
            None => id_token(l.as_str()),
        }
    }

    fn record_pending(&mut self, req: &ExternRequest) {
        if self.pending_keys.insert(req.key) {
            self.pending.push(req.clone());
        }
    }

    // ------------------------------------------------------------ content

    /// Content in block position; an inline run becomes a paragraph.
    pub fn content_blocks(&mut self, c: &Content) {
        match c {
            Content::Block(bs) => self.block_seq(bs),
            Content::Inline(is) if is.is_empty() => {}
            Content::Inline(is) => {
                self.push("<p>");
                self.inlines(is);
                self.push("</p>\n");
            }
        }
    }

    /// A sequence of blocks. With collapsible sections on, a heading and the
    /// blocks after it up to the next heading of the same or a higher level
    /// print as one collapsible section, nested by level.
    fn block_seq(&mut self, bs: &[Block]) {
        if !self.collapsible || self.no_sections > 0 {
            for b in bs {
                self.block(b, None);
            }
            return;
        }
        let mut i = 0;
        while i < bs.len() {
            i = self.section_at(bs, i);
        }
    }

    /// Print `bs[i]`; when it is a heading, also the blocks of its section,
    /// wrapped in `<section class="helia-heading-section">`. Returns the index
    /// of the first block not printed.
    fn section_at(&mut self, bs: &[Block], i: usize) -> usize {
        let Some(level) = heading_level(&bs[i]) else {
            self.block(&bs[i], None);
            return i + 1;
        };
        self.push("<section class=\"helia-heading-section\"");
        self.attr("data-level", &level.to_string());
        self.push(">\n<details open>\n<summary class=\"helia-heading-summary\">");
        self.block(&bs[i], None);
        self.push("</summary>\n<div class=\"helia-heading-body\">\n");
        let mut j = i + 1;
        while j < bs.len() {
            if heading_level(&bs[j]).is_some_and(|l| l <= level) {
                break;
            }
            j = self.section_at(bs, j);
        }
        self.push("</div>\n</details>\n</section>\n");
        j
    }

    /// Content in a container that accepts flow content directly (group,
    /// widget slot, footnote): inline runs are printed without a paragraph.
    fn content_flow(&mut self, c: &Content) {
        match c {
            Content::Inline(is) => self.inlines(is),
            Content::Block(_) => self.content_blocks(c),
        }
    }

    /// List items and table cells: tight single paragraphs are unwrapped.
    fn content_item(&mut self, c: &Content, tight: bool) {
        match c {
            Content::Inline(is) if tight => self.inlines(is),
            Content::Block(bs) if tight && bs.len() == 1 && matches!(bs[0], Block::Paragraph(_)) => {
                if let Block::Paragraph(is) = &bs[0] {
                    self.inlines(is)
                }
            }
            // `- item <label>`: the label keeps an anchor, the item stays tight.
            Content::Block(bs)
                if tight
                    && bs.len() == 1
                    && matches!(&bs[0], Block::Labelled { body, .. } if matches!(**body, Block::Paragraph(_))) =>
            {
                if let Block::Labelled { label, body } = &bs[0]
                    && let Block::Paragraph(is) = &**body
                {
                    let lid = self.label_id(label);
                    self.push("<span class=\"helia-anchor\"");
                    self.attr("id", &lid);
                    self.push(">");
                    self.inlines(is);
                    self.push("</span>");
                }
            }
            _ => self.content_blocks(c),
        }
    }

    /// Content in inline position: inline content or a single paragraph is
    /// printed as inlines, anything else as escaped plain text.
    fn content_inline(&mut self, c: &Content) {
        match c.as_inlines() {
            Some(is) => self.inlines(&is),
            None => {
                let t = c.plain_text();
                self.text(&t);
            }
        }
    }

    // ------------------------------------------------------------ blocks

    pub fn block(&mut self, b: &Block, id: Option<String>) {
        match b {
            Block::Paragraph(is) => {
                self.push("<p");
                self.id_attr(&id);
                self.push(">");
                self.inlines(is);
                self.push("</p>\n");
            }
            Block::Heading { level, body, numbering, .. } => self.heading(*level, body, numbering.as_deref(), id),
            Block::List { marker, tight, items } => {
                self.push("<ul");
                self.id_attr(&id);
                if let Some(m) = marker {
                    self.attr("data-marker", m);
                }
                self.push(">\n");
                for it in items {
                    self.push("<li>");
                    self.content_item(it, *tight);
                    self.push("</li>\n");
                }
                self.push("</ul>\n");
            }
            Block::Enum { numbering, start, tight, items } => {
                self.enumeration(numbering.as_deref(), *start, *tight, items, id)
            }
            Block::Terms { tight, items } => self.terms(*tight, items, id),
            Block::Quote { attribution, body } => match attribution {
                Some(a) => {
                    self.push("<figure class=\"helia-quote\"");
                    self.id_attr(&id);
                    self.push("><blockquote>\n");
                    self.content_item(body, true);
                    self.push("</blockquote><figcaption class=\"helia-attribution\">\u{2014} ");
                    self.inlines(a);
                    self.push("</figcaption></figure>\n");
                }
                None => {
                    self.push("<blockquote");
                    self.id_attr(&id);
                    self.push(">\n");
                    self.content_item(body, true);
                    self.push("</blockquote>\n");
                }
            },
            Block::Raw { lang, text } if self.collapsible => {
                let lang = lang.as_deref().filter(|l| !l.is_empty());
                let lines = text.trim_end_matches('\n').lines().count().max(1);
                self.push("<details class=\"helia-code\" open");
                self.id_attr(&id);
                self.push("><summary class=\"helia-code-summary\"><span class=\"helia-code-lang\">");
                self.text(lang.unwrap_or("text"));
                self.push("</span> \u{b7} <span class=\"helia-code-lines\">");
                self.push(&format!("{lines} line{}", if lines == 1 { "" } else { "s" }));
                self.push("</span></summary><pre class=\"helia-raw\">");
                self.code(lang, text, None);
                self.push("</pre></details>\n");
            }
            Block::Raw { lang, text } => {
                self.push("<pre class=\"helia-raw\"");
                self.id_attr(&id);
                self.push(">");
                self.code(lang.as_deref(), text, None);
                self.push("</pre>\n");
            }
            Block::Math { src } => self.math(src, true, id),
            Block::Figure { body, caption, kind } => {
                self.push("<figure class=\"helia-figure\"");
                self.id_attr(&id);
                if let Some(k) = kind {
                    self.attr("data-kind", k.as_str());
                }
                self.push(">\n");
                // Figures are numbered per kind, as in typst: the caption
                // reads "Figure 1: ..." and `@label` reads "Figure 1".
                let number = self.numbering.then(|| {
                    let k = figure_kind(kind.as_ref().map(|k| k.as_str()), body);
                    let n = self.fig_counts.entry(k.clone()).or_insert(0);
                    *n += 1;
                    (figure_supplement(&k), n.to_string())
                });
                if let (Some(id), Some(num)) = (&id, &number) {
                    self.targets.insert(id.clone(), num.clone());
                }
                self.content_blocks(body);
                if let Some(c) = caption {
                    self.push("<figcaption>");
                    if let Some((supp, n)) = &number {
                        self.push("<span class=\"helia-figure-number\">");
                        self.text(&format!("{supp}\u{a0}{n}"));
                        self.push("</span>: ");
                    }
                    self.inlines(c);
                    self.push("</figcaption>\n");
                }
                self.push("</figure>\n");
            }
            Block::Table { header, rows, .. } => self.table(header.as_deref(), rows, id),
            Block::Transclude { id: target, .. } => {
                self.push("<div class=\"helia-transclude helia-pending\"");
                self.attr("data-entry", target.as_str());
                self.id_attr(&id);
                self.push(">");
                self.entry_link(target, None, None);
                self.push("</div>\n");
            }
            Block::Transcluded { id: target, title, expanded, numbered, depth, body } => {
                self.transcluded(target, title.as_deref(), *expanded, *numbered, *depth, body, id)
            }
            Block::Island(req) => self.island(req, true, id),
            Block::Widget { name, props, slot } => {
                self.widgets.insert(name.clone());
                self.push("<div class=\"helia-widget\"");
                self.attr("data-widget", name.as_str());
                self.attr("data-props", &props.to_json().to_string());
                self.id_attr(&id);
                self.push(">");
                if let Some(s) = slot {
                    self.content_flow(s);
                }
                self.push("</div>\n");
            }
            Block::Html { tag, attrs, body } => self.html_element(tag, attrs, HtmlBody::Block(body), id),
            Block::Pdf { asset, page } => self.pdf(asset, *page, id),
            Block::Image { src, alt } => {
                self.push("<div class=\"helia-image\"");
                self.id_attr(&id);
                self.push(">");
                self.image(src, alt.as_deref(), None);
                self.push("</div>\n");
            }
            Block::FootnoteDef { number, body } => {
                self.push("<div class=\"helia-footnote\" role=\"doc-footnote\"");
                self.attr("id", &format!("fn-{number}"));
                self.push("><a class=\"helia-footnote-back\"");
                self.attr("href", &format!("#fnref-{number}"));
                self.attr("aria-label", &format!("Back to reference {number}"));
                self.push(&format!(">{number}</a> <div class=\"helia-footnote-body\">"));
                self.content_flow(body);
                self.push("</div></div>\n");
            }
            Block::Group { role, attrs, body } => self.group(role, attrs, GroupBody::Block(body), id),
            Block::Labelled { label, body } => {
                let lid = self.label_id(label);
                if id.is_some() {
                    self.push("<div class=\"helia-anchor\"");
                    self.id_attr(&id);
                    self.push(">\n");
                    self.block(body, Some(lid));
                    self.push("</div>\n");
                } else {
                    self.block(body, Some(lid));
                }
            }
            Block::Rule => {
                self.push("<hr");
                self.id_attr(&id);
                self.push(">\n");
            }
            Block::Error { code, message } => {
                self.push("<div class=\"helia-error\"");
                self.attr("data-code", code);
                self.id_attr(&id);
                self.push("><span class=\"helia-error-code\">");
                self.text(code);
                self.push("</span> ");
                self.text(message);
                self.push("</div>\n");
            }
        }
    }

    /// `level` is absolute (after transclusion shift); prints `h{level+1}`.
    fn heading_open(&mut self, level: u8, class: &str, id: &Option<String>) -> u32 {
        let n = u32::from(level.max(1)) + 1;
        let tag = n.min(6);
        self.push(&format!("<h{tag}"));
        self.attr("class", class);
        if n > 6 {
            self.attr("aria-level", &n.to_string());
        }
        self.id_attr(id);
        self.push(">");
        tag
    }

    fn heading(&mut self, level: u8, body: &[Inline], numbering: Option<&str>, id: Option<String>) {
        let tag = self.heading_open(level, "helia-heading", &id);
        if self.numbering
            && let Some(pat) = numbering
        {
            let counts = self.counter.step(usize::from(level.max(1)));
            let n = numbering::format(pat, &counts);
            if let Some(id) = &id {
                self.targets.insert(id.clone(), ("Section".into(), numbering::trimmed(&n)));
            }
            self.push("<span class=\"helia-number\">");
            self.text(&n);
            self.push("</span> ");
        }
        self.inlines(body);
        self.push(&format!("</h{tag}>\n"));
    }

    fn enumeration(
        &mut self,
        numbering: Option<&str>,
        start: u64,
        tight: bool,
        items: &[EnumItem],
        id: Option<String>,
    ) {
        self.push("<ol");
        self.id_attr(&id);
        if start != 1 {
            self.attr("start", &start.to_string());
        }
        let ty = numbering.and_then(|p| p.chars().find(|c| matches!(c, '1' | 'a' | 'A' | 'i' | 'I')));
        if let Some(t) = ty
            && t != '1'
        {
            self.attr("type", &t.to_string());
        }
        self.push(">\n");
        for it in items {
            self.push("<li");
            if let Some(n) = it.number {
                self.attr("value", &n.to_string());
            }
            self.push(">");
            self.content_item(&it.body, tight);
            self.push("</li>\n");
        }
        self.push("</ol>\n");
    }

    fn terms(&mut self, tight: bool, items: &[TermItem], id: Option<String>) {
        self.push("<dl class=\"helia-terms\"");
        self.id_attr(&id);
        self.push(">\n");
        for it in items {
            self.push("<dt>");
            self.inlines(&it.term);
            self.push("</dt><dd>");
            self.content_item(&it.description, tight);
            self.push("</dd>\n");
        }
        self.push("</dl>\n");
    }

    fn table(&mut self, header: Option<&[Content]>, rows: &[Vec<Content>], id: Option<String>) {
        self.push("<div class=\"helia-table\"");
        self.id_attr(&id);
        self.push("><table>\n");
        if let Some(h) = header {
            self.push("<thead><tr>");
            for c in h {
                self.table_cell("th", c);
            }
            self.push("</tr></thead>\n");
        }
        self.push("<tbody>\n");
        for r in rows {
            self.push("<tr>");
            for c in r {
                self.table_cell("td", c);
            }
            self.push("</tr>\n");
        }
        self.push("</tbody></table></div>\n");
    }

    /// One cell. A cell made by `table.cell(colspan:, rowspan:)` arrives as a
    /// `Group("table-cell")` carrying the spans as attributes.
    fn table_cell(&mut self, tag: &str, c: &Content) {
        let (attrs, body) = match c {
            Content::Block(bs) if bs.len() == 1 => match &bs[0] {
                Block::Group { role, attrs, body } if role.as_str() == "table-cell" => (Some(attrs), body),
                _ => (None, c),
            },
            _ => (None, c),
        };
        self.push("<");
        self.push(tag);
        if tag == "th" {
            self.attr("scope", "col");
        }
        for (k, v) in attrs.into_iter().flatten() {
            if matches!(k.as_str(), "colspan" | "rowspan") && v.parse::<u32>().is_ok_and(|n| n > 1) {
                self.attr(k.as_str(), v);
            }
        }
        self.push(">");
        self.content_item(body, true);
        self.push("</");
        self.push(tag);
        self.push(">");
    }

    /// Inner `<code>` of a raw block or span.
    fn code(&mut self, lang: Option<&str>, text: &str, extra: Option<&str>) {
        let lang = lang.filter(|l| !l.is_empty());
        let class = match (extra, lang) {
            (Some(e), Some(l)) => Some(format!("{e} language-{}", class_token(l))),
            (None, Some(l)) => Some(format!("language-{}", class_token(l))),
            (Some(e), None) => Some(e.to_string()),
            (None, None) => None,
        };
        self.push("<code");
        if let Some(c) = &class {
            self.attr("class", c);
        }
        self.push(">");
        let start = self.out.len();
        match lang {
            Some(l) => {
                let h = self.ctx.highlight(l, text);
                self.push(&h);
            }
            None => self.text(text),
        }
        // Inline raw keeps its line breaks, as typst does (`<br>` between
        // lines); highlighted HTML never has raw newlines inside tags.
        if extra.is_some() && text.contains('\n') {
            let inner = self.out.split_off(start);
            self.out.push_str(&inner.trim_end_matches('\n').replace('\n', "<br>"));
        }
        self.push("</code>");
    }

    #[allow(clippy::too_many_arguments)]
    fn transcluded(
        &mut self,
        target: &EntryId,
        title: Option<&[Inline]>,
        expanded: bool,
        numbered: bool,
        depth: u8,
        body: &Content,
        id: Option<String>,
    ) {
        let env = env_label(body);
        let env_numbered = env.as_ref().is_none_or(|(_, n)| *n);
        let number = (self.numbering && numbered && env_numbered && title.is_some())
            .then(|| numbering::format(SECTION_PATTERN, &self.counter.step(usize::from(depth.max(1)))));
        let url = self.ctx.entry_url(target);
        // The entry's in-page anchor (tables of contents link to it): on the
        // title, so a labelled transclusion keeps its label id on the section;
        // on the section when there is no title and no label.
        let anchor = helia_core::toc_anchor(target, target, None);
        let anchor = self.anchors.insert(anchor.clone()).then_some(anchor);
        let (section_id, title_id) = match (&id, title.is_some()) {
            (_, true) => (id, anchor),
            (None, false) => (anchor, None),
            (Some(_), false) => (id, None),
        };
        self.push("<section class=\"helia-transclusion\"");
        self.attr("data-entry", target.as_str());
        self.attr("data-depth", &depth.to_string());
        self.id_attr(&section_id);
        self.push(">\n");
        match title {
            Some(title) => {
                self.push(if expanded { "<details open>\n" } else { "<details>\n" });
                self.push("<summary class=\"helia-transclusion-summary\">");
                let tag = self.heading_open(depth, "helia-transclusion-title", &title_id);
                // Numbered environments (base README): a body that is one
                // `env` group prints its label, "Theorem 1.2.", first.
                if let Some((label, _)) = &env {
                    self.push("<span class=\"helia-env-label\">");
                    self.text(label);
                    if let Some(n) = &number {
                        self.push(" ");
                        self.text(n);
                    }
                    self.push(".</span> ");
                } else if let Some(n) = &number {
                    self.push("<span class=\"helia-number\">");
                    self.text(n);
                    self.push("</span> ");
                }
                // A trailing byline (the kind's, `helia_core::expand`) goes after
                // the slug: title, ID, then the byline under them.
                let (title, byline) = match title.split_last() {
                    Some((last @ Inline::Span { role, .. }, rest)) if role.as_str() == "byline" => {
                        (rest, Some(std::slice::from_ref(last)))
                    }
                    _ => (title, None),
                };
                self.push("<span class=\"helia-title\">");
                // The title sits next to the slug link; links inside it are
                // flattened to avoid nesting interactive content.
                self.in_link += 1;
                self.inlines(title);
                self.in_link -= 1;
                self.push("</span>");
                if let Some(u) = &url {
                    // A no-break space: the ID wraps with the title's last word,
                    // never starting a line on its own.
                    self.push("&nbsp;<a class=\"helia-slug\"");
                    self.attr("href", u);
                    self.push(">");
                    self.text(target.as_str());
                    self.push("</a>");
                }
                if let Some(b) = byline {
                    self.in_link += 1;
                    self.inlines(b);
                    self.in_link -= 1;
                }
                self.push(&format!("</h{tag}></summary>\n"));
                self.transcluded_body(target, body);
                self.push("</details>\n");
            }
            None => self.transcluded_body(target, body),
        }
        self.push("</section>\n");
    }

    fn transcluded_body(&mut self, target: &EntryId, body: &Content) {
        self.push("<div class=\"helia-transclusion-body\">\n");
        self.scope.push(Some(target.clone()));
        self.content_blocks(body);
        self.scope.pop();
        self.push("</div>\n");
    }

    fn pdf(&mut self, asset: &AssetRecord, page: Option<u32>, id: Option<String>) {
        let url = &asset.url;
        let data = match page {
            Some(p) => format!("{url}#page={p}"),
            None => url.clone(),
        };
        let name = if asset.name.is_empty() { "PDF document" } else { asset.name.as_str() };
        self.push("<div class=\"helia-pdf\"");
        self.id_attr(&id);
        self.push("><object type=\"application/pdf\"");
        self.attr("data", &data);
        self.attr("aria-label", name);
        self.push("><a");
        self.attr("href", url);
        self.push(">");
        self.text(name);
        self.push("</a></object></div>\n");
    }

    fn image(&mut self, src: &ImageSrc, alt: Option<&str>, class: Option<&str>) {
        let url = match src {
            ImageSrc::Asset(a) => a.url.as_str(),
            ImageSrc::Url(u) => u.as_str(),
        };
        if !url_is_safe(url, true) {
            self.push("<span class=\"helia-error\" data-code=\"E-ASSET\">");
            self.text(alt.unwrap_or("image with an unsafe URL"));
            self.push("</span>");
            return;
        }
        self.push("<img");
        if let Some(c) = class {
            self.attr("class", c);
        }
        self.attr("src", url);
        self.attr("alt", alt.unwrap_or(""));
        self.push(" loading=\"lazy\">");
    }

    // ------------------------------------------------------------ externs

    fn math(&mut self, src: &str, block: bool, id: Option<String>) {
        self.has_math = true;
        let req = if self.ctx.math_mathml() {
            ExternRequest::typst_math_mathml(src, block)
        } else {
            ExternRequest::typst_math(src, block)
        };
        let (tag, mode) = if block { ("div", "helia-math-display") } else { ("span", "helia-math-inline") };
        match self.ctx.extern_result(&req) {
            None => {
                self.record_pending(&req);
                self.push(&format!("<{tag} class=\"helia-math {mode} helia-pending\""));
                self.id_attr(&id);
                self.push("><code>");
                self.text(src);
                self.push(&format!("</code></{tag}>"));
            }
            Some(Err(msg)) => {
                self.push(&format!("<{tag} class=\"helia-math {mode} helia-error\" data-code=\"{}\"", codes::E_TYPST));
                self.attr("title", &msg);
                self.id_attr(&id);
                self.push("><code>");
                self.text(src);
                self.push(&format!("</code></{tag}>"));
            }
            // MathML is accessible itself; an SVG needs the source as label.
            Some(Ok(ExternResult::Html(s))) if req.spec.trusted && s.starts_with("<math") => {
                self.push(&format!("<{tag} class=\"helia-math {mode} helia-mathml\""));
                self.id_attr(&id);
                self.push(">");
                self.push(&s);
                self.push(&format!("</{tag}>"));
            }
            Some(Ok(r @ (ExternResult::Svg(_) | ExternResult::Html(_)))) => {
                self.push(&format!("<{tag} class=\"helia-math {mode}\" role=\"math\""));
                self.attr("aria-label", src);
                self.id_attr(&id);
                self.push(">");
                let body = match &r {
                    ExternResult::Svg(s) if req.spec.trusted => s.to_string(),
                    ExternResult::Svg(s) => sanitize_svg(s),
                    ExternResult::Html(s) if req.spec.trusted => s.to_string(),
                    ExternResult::Html(s) => sanitize_html(s),
                    _ => unreachable!(),
                };
                self.push(&body);
                self.push(&format!("</{tag}>"));
            }
            Some(Ok(other)) => self.island_result(&req, other, block, id),
        }
        if block {
            self.push("\n");
        }
    }

    fn island(&mut self, req: &ExternRequest, block: bool, id: Option<String>) {
        let tag = if block { "div" } else { "span" };
        match self.ctx.extern_result(req) {
            None => {
                self.record_pending(req);
                self.push(&format!("<{tag} class=\"helia-island helia-pending\""));
                self.attr("data-extern", req.spec.name.as_str());
                self.attr("data-key", &req.key.to_hex());
                self.id_attr(&id);
                self.push(&format!(">rendering {}\u{2026}</{tag}>", escape::text_string(req.spec.name.as_str())));
            }
            Some(Err(msg)) => {
                self.push(&format!("<{tag} class=\"helia-island helia-error\" data-code=\"{}\"", codes::E_EXTERN));
                self.attr("data-extern", req.spec.name.as_str());
                self.id_attr(&id);
                self.push("><span class=\"helia-error-code\">");
                self.text(req.spec.name.as_str());
                self.push("</span> ");
                self.text(&msg);
                self.push(&format!("</{tag}>"));
            }
            Some(Ok(r)) => self.island_result(req, r, block, id),
        }
        if block {
            self.push("\n");
        }
    }

    fn island_result(&mut self, req: &ExternRequest, r: ExternResult, block: bool, id: Option<String>) {
        let tag = if block { "div" } else { "span" };
        let name = req.spec.name.as_str();
        let open = |p: &mut Self, kind: &str, t: &str| {
            p.push(&format!("<{t} class=\"helia-island helia-{kind}\""));
            p.attr("data-extern", name);
            p.id_attr(&id);
            p.push(">");
        };
        match r {
            ExternResult::Svg(s) => {
                open(self, "svg", tag);
                let body = if req.spec.trusted { s.to_string() } else { sanitize_svg(&s) };
                self.push(&body);
                self.push(&format!("</{tag}>"));
            }
            ExternResult::Html(s) => {
                open(self, "html", tag);
                let body = if req.spec.trusted { s.to_string() } else { sanitize_html(&s) };
                self.push(&body);
                self.push(&format!("</{tag}>"));
            }
            ExternResult::Text(t) => {
                let t2 = if block { "pre" } else { "span" };
                open(self, "text", t2);
                self.text(&t);
                self.push(&format!("</{t2}>"));
            }
            ExternResult::Json(v) => {
                let json = serde_json::to_string_pretty(&v.to_json()).unwrap_or_default();
                let t2 = if block { "pre" } else { "span" };
                open(self, "json", t2);
                self.push("<code class=\"language-json\">");
                self.text(&json);
                self.push(&format!("</code></{t2}>"));
            }
            ExternResult::Png(bytes) => {
                open(self, "png", tag);
                self.push("<img");
                self.attr("src", &format!("data:image/png;base64,{}", escape::base64(&bytes)));
                self.attr("alt", name);
                self.push(&format!("></{tag}>"));
            }
            ExternResult::Asset(a) => {
                open(self, "asset", tag);
                if a.mime.starts_with("image/") {
                    self.push("<img");
                    self.attr("src", &a.url);
                    self.attr("alt", name);
                    self.push(" loading=\"lazy\">");
                } else {
                    self.push("<a");
                    self.attr("href", &a.url);
                    self.push(">");
                    self.text(if a.name.is_empty() { name } else { &a.name });
                    self.push("</a>");
                }
                self.push(&format!("</{tag}>"));
            }
        }
    }

    // ------------------------------------------------------------ html & groups

    fn html_element(&mut self, tag: &Symbol, attrs: &Attrs, body: HtmlBody<'_>, id: Option<String>) {
        let inline = matches!(body, HtmlBody::Inline(_));
        if !self.ctx.allow_html() {
            self.diags.push(Diagnostic::error(
                codes::E_HTML_DISALLOWED,
                format!("helia.html element <{tag}> is not allowed under this profile; rendering its body only"),
            ));
            self.html_body_only(body, id);
            return;
        }
        let t = tag.as_str().to_ascii_lowercase();
        let allowed = if inline { PHRASING_TAGS } else { HTML_TAGS };
        if !allowed.contains(&t.as_str()) || (t == "a" && self.in_link > 0) {
            self.diags.push(Diagnostic::warning(
                codes::E_HTML_DISALLOWED,
                format!("helia.html element <{tag}> is not in the allowlist; rendering its body only"),
            ));
            self.html_body_only(body, id);
            return;
        }
        self.push("<");
        self.push(&t);
        for (k, v) in attrs {
            let k = k.as_str().to_ascii_lowercase();
            if id.is_some() && k == "id" {
                continue;
            }
            if html_attr_allowed(&t, &k, v) {
                self.attr(&k, v);
            }
        }
        self.id_attr(&id);
        self.push(">");
        if VOID_TAGS.contains(&t.as_str()) {
            if !inline {
                self.push("\n");
            }
            return;
        }
        let is_a = t == "a";
        if is_a {
            self.in_link += 1;
        }
        match body {
            HtmlBody::Inline(is) => self.inlines(is),
            HtmlBody::Block(c) => match c.as_inlines() {
                Some(is) => self.inlines(&is),
                None => {
                    self.push("\n");
                    self.content_blocks(c)
                }
            },
        }
        if is_a {
            self.in_link -= 1;
        }
        self.push(&format!("</{t}>"));
        if !inline {
            self.push("\n");
        }
    }

    fn html_body_only(&mut self, body: HtmlBody<'_>, id: Option<String>) {
        match body {
            HtmlBody::Inline(is) => {
                if id.is_some() {
                    self.push("<span");
                    self.id_attr(&id);
                    self.push(">");
                    self.inlines(is);
                    self.push("</span>");
                } else {
                    self.inlines(is)
                }
            }
            HtmlBody::Block(c) => {
                if id.is_some() {
                    self.push("<div");
                    self.id_attr(&id);
                    self.push(">\n");
                    self.content_blocks(c);
                    self.push("</div>\n");
                } else {
                    self.content_blocks(c)
                }
            }
        }
    }

    fn group(&mut self, role: &Symbol, attrs: &Attrs, body: GroupBody<'_>, id: Option<String>) {
        let r = role.as_str();
        if r.starts_with("ext-")
            && crate::external::print_special(self, role, attrs, matches!(body, GroupBody::Inline(_)))
        {
            return;
        }
        let attr_val = |name: &str| attrs.iter().find(|(k, _)| k.as_str() == name).map(|(_, v)| v.as_str());
        // A span with a safe `href` and a `download` file name is a download
        // link: `<a href=.. download="name">` (not inside another link).
        let download = matches!(body, GroupBody::Inline(_))
            && self.in_link == 0
            && attr_val("href").is_some_and(|h| url_is_safe(h, false))
            && attr_val("download").is_some_and(|d| !d.trim().is_empty());
        let el = match body {
            GroupBody::Inline(_) if download => "a",
            GroupBody::Inline(_) => "span",
            GroupBody::Block(_) if GROUP_ELEMENTS.contains(&r) => r,
            // Slide decks use reveal.js markup: `.slides > section`, `aside.notes`.
            GroupBody::Block(_) if r == "slide" => "section",
            GroupBody::Block(_) if r == "notes" => "aside",
            GroupBody::Block(_) => "div",
        };
        let mut class = format!("helia-{}", class_token(r));
        for (k, v) in attrs {
            if k.as_str() == "class" && !v.trim().is_empty() {
                class.push(' ');
                class.push_str(v.trim());
            }
        }
        let collapsible = matches!(body, GroupBody::Block(_)) && attr_val("collapsible").is_some_and(attr_on);
        if collapsible {
            class.push_str(" helia-collapsible");
        }
        let no_sections = matches!(r, "header" | "nav") || attr_val("sections").is_some_and(|v| !attr_on(v));
        self.push("<");
        self.push(el);
        self.attr("class", &class);
        let mut seen_id = id.is_some();
        self.id_attr(&id);
        for (k, v) in attrs {
            match k.as_str() {
                "class" | "collapsible" | "open" | "summary" | "sections" => {}
                "id" => {
                    if !seen_id {
                        self.attr("id", &id_token(v));
                        seen_id = true;
                    }
                }
                "href" => {
                    if url_is_safe(v, false) {
                        self.attr("href", v)
                    }
                }
                "title" => self.attr("title", v),
                "download" if download => self.attr("download", &download_name(v)),
                other => {
                    if let Some(n) = data_attr_name(other) {
                        self.attr(&format!("data-{n}"), v);
                    }
                }
            }
        }
        self.push(">");
        if no_sections {
            self.no_sections += 1;
        }
        if download {
            self.in_link += 1;
        }
        match body {
            GroupBody::Inline(is) => self.inlines(is),
            GroupBody::Block(c) if collapsible => {
                let open = attr_val("open").is_none_or(attr_on);
                self.push(if open { "\n<details open>\n" } else { "\n<details>\n" });
                self.push("<summary class=\"helia-group-summary\">");
                // The summary: the `summary` attribute, else a leading
                // heading (moved into the summary), else `title`, else the
                // role name.
                let blocks: &[Block] = match c {
                    Content::Block(bs) => bs,
                    Content::Inline(_) => &[],
                };
                let lead_heading = blocks.first().is_some_and(|b| heading_level(b).is_some());
                let mut skip_lead = false;
                if let Some(s) = attr_val("summary").filter(|s| !s.trim().is_empty()) {
                    self.push("<span class=\"helia-group-title\">");
                    self.text(s);
                    self.push("</span>");
                } else if lead_heading {
                    self.block(&blocks[0], None);
                    skip_lead = true;
                } else {
                    let t =
                        attr_val("title").filter(|s| !s.trim().is_empty()).map(str::to_string).unwrap_or_else(|| {
                            let mut cs = r.chars();
                            cs.next()
                                .map(|f| f.to_uppercase().collect::<String>() + &cs.as_str().replace('-', " "))
                                .unwrap_or_default()
                        });
                    self.push("<span class=\"helia-group-title\">");
                    self.text(&t);
                    self.push("</span>");
                }
                self.push("</summary>\n<div class=\"helia-group-body\">\n");
                if skip_lead {
                    self.block_seq(&blocks[1..]);
                } else {
                    self.content_flow(c);
                }
                self.push("</div>\n</details>\n");
            }
            GroupBody::Block(c) => {
                if matches!(c, Content::Block(_)) {
                    self.push("\n");
                }
                self.content_flow(c)
            }
        }
        if download {
            self.in_link -= 1;
        }
        if no_sections {
            self.no_sections -= 1;
        }
        self.push(&format!("</{el}>"));
        if matches!(body, GroupBody::Block(_)) {
            self.push("\n");
        }
    }

    // ------------------------------------------------------------ inlines

    pub fn inlines(&mut self, is: &[Inline]) {
        for i in is {
            self.inline(i);
        }
    }

    fn inline(&mut self, i: &Inline) {
        match i {
            Inline::Text(t) => self.text(t),
            Inline::Emph(v) => {
                self.push("<em>");
                self.inlines(v);
                self.push("</em>");
            }
            Inline::Strong(v) => {
                self.push("<strong>");
                self.inlines(v);
                self.push("</strong>");
            }
            Inline::RawSpan { lang, text } => {
                self.code(lang.as_deref(), text, Some("helia-raw-inline"));
            }
            Inline::Link { url, body } => {
                // A link to this site itself stays within it (the local build too).
                let local = self.ctx.site_url(url);
                let url = local.as_ref().unwrap_or(url);
                let safe = url_is_safe(url, false);
                if self.in_link > 0 || !safe {
                    self.push(if safe {
                        "<span class=\"helia-link\">"
                    } else {
                        "<span class=\"helia-link helia-unsafe\">"
                    });
                } else {
                    let external = local.is_none() && (url.starts_with("http://") || url.starts_with("https://"));
                    self.push("<a");
                    self.attr("class", if external { "helia-link helia-external" } else { "helia-link" });
                    self.attr("href", url);
                    self.push(">");
                }
                self.in_link += 1;
                if body.is_empty() {
                    self.text(url);
                } else {
                    self.inlines(body);
                }
                self.in_link -= 1;
                self.push(if self.in_link > 0 || !safe { "</span>" } else { "</a>" });
            }
            Inline::EntryLink { id, label, body } => self.entry_link(id, label.as_ref(), body.as_deref()),
            Inline::LabelRef { label, supplement } => {
                let linked = self.in_link == 0;
                if linked {
                    self.push("<a class=\"helia-label-ref\"");
                    self.attr("href", &format!("#{}", self.label_id(label)));
                    self.push(">");
                } else {
                    self.push("<span class=\"helia-label-ref\">");
                }
                self.in_link += 1;
                let supplement = match supplement {
                    Some(s) if !s.is_empty() => Some(self.capture(|p| p.inlines(s))),
                    _ => None,
                };
                self.in_link -= 1;
                let fallback = supplement.clone().unwrap_or_else(|| {
                    let mut s = String::new();
                    escape::text(&mut s, label.as_str());
                    s
                });
                let n = self.refs.len();
                self.refs.push(RefSlot { target: self.label_id(label), supplement, fallback });
                self.push(&format!("{REF_OPEN}{n}{REF_CLOSE}"));
                self.push(if linked { "</a>" } else { "</span>" });
            }
            Inline::Cite { key, supplement, rendered } => {
                self.push("<cite class=\"helia-cite\"");
                self.attr("data-entry", key.as_str());
                self.push(">");
                let url = if self.in_link == 0 { self.ctx.entry_url(key) } else { None };
                if let Some(u) = &url {
                    self.push("<a");
                    self.attr("href", u);
                    self.push(">");
                }
                self.in_link += 1;
                match (rendered, supplement) {
                    // B-01: keep the supplement inside the rendered label's
                    // brackets ("[1]" -> "[1, p. 3]", "(Knuth 1984)" ->
                    // "(Knuth 1984, p. 3)"), else after it.
                    (Some(r), Some(s)) if !s.is_empty() => {
                        let (head, close) = match r.chars().last() {
                            Some(c @ (']' | ')')) => (&r[..r.len() - 1], Some(c)),
                            _ => (&r[..], None),
                        };
                        self.text(head);
                        self.push(", ");
                        self.inlines(s);
                        if let Some(c) = close {
                            self.text(&c.to_string());
                        }
                    }
                    (Some(r), _) => self.text(r),
                    (None, Some(s)) if !s.is_empty() => {
                        self.push("[");
                        self.text(key.as_str());
                        self.push(", ");
                        self.inlines(s);
                        self.push("]");
                    }
                    _ => {
                        self.push("[");
                        self.text(key.as_str());
                        self.push("]");
                    }
                }
                self.in_link -= 1;
                if url.is_some() {
                    self.push("</a>");
                }
                self.push("</cite>");
            }
            Inline::Math { src } => self.math(src, false, None),
            Inline::Island(req) => self.island(req, false, None),
            Inline::Widget { name, props, slot } => {
                self.widgets.insert(name.clone());
                self.push("<span class=\"helia-widget\"");
                self.attr("data-widget", name.as_str());
                self.attr("data-props", &props.to_json().to_string());
                self.push(">");
                if let Some(s) = slot {
                    self.inlines(s);
                }
                self.push("</span>");
            }
            Inline::Footnote(c) => {
                self.push("<span class=\"helia-footnote-inline\">");
                self.content_inline(c);
                self.push("</span>");
            }
            Inline::FootnoteRef(n) => {
                if self.in_link > 0 {
                    self.push(&format!("<sup class=\"helia-footnote-ref\">{n}</sup>"));
                } else {
                    self.push(&format!(
                        "<sup class=\"helia-footnote-ref\" id=\"fnref-{n}\"><a href=\"#fn-{n}\" role=\"doc-noteref\">{n}</a></sup>"
                    ));
                }
            }
            Inline::Image { src, alt } => self.image(src, alt.as_deref(), Some("helia-image")),
            Inline::Html { tag, attrs, body } => self.html_element(tag, attrs, HtmlBody::Inline(body), None),
            Inline::Span { role, attrs, body } => self.group(role, attrs, GroupBody::Inline(body), None),
            Inline::Break => self.push("<br>"),
            Inline::Error { code, message } => {
                self.push("<span class=\"helia-error\"");
                self.attr("data-code", code);
                self.push("><span class=\"helia-error-code\">");
                self.text(code);
                self.push("</span> ");
                self.text(message);
                self.push("</span>");
            }
        }
    }

    fn entry_link(&mut self, id: &EntryId, label: Option<&Label>, body: Option<&[Inline]>) {
        let target = self.ctx.entry_url(id);
        // An entry this output does not include: its body only, never its ID
        // (no `data-entry`, no ID as the fallback text).
        if target.is_none() {
            self.push("<span class=\"helia-entry-link helia-unavailable\">");
            self.in_link += 1;
            if let Some(b) = body {
                self.inlines(b);
            }
            self.in_link -= 1;
            self.push("</span>");
            return;
        }
        let url = if self.in_link == 0 { target } else { None };
        match &url {
            Some(u) => {
                let href = match label {
                    Some(l) => format!("{u}#{}", id_token(l.as_str())),
                    None => u.clone(),
                };
                self.push("<a class=\"helia-entry-link\"");
                self.attr("href", &href);
                self.attr("data-entry", id.as_str());
                self.push(">");
            }
            None => {
                let class = if self.in_link > 0 { "helia-entry-link" } else { "helia-entry-link helia-unavailable" };
                self.push("<span");
                self.attr("class", class);
                self.attr("data-entry", id.as_str());
                self.push(">");
            }
        }
        self.in_link += 1;
        match body {
            Some(b) if !b.is_empty() => self.inlines(b),
            _ => match self.ctx.entry_title(id) {
                Some(t) if !t.is_empty() => self.inlines(&t),
                _ => self.text(id.as_str()),
            },
        }
        self.in_link -= 1;
        self.push(if url.is_some() { "</a>" } else { "</span>" });
    }
}

/// The kind of a figure, as typst infers it: explicit `kind`, else `table`,
/// `raw` or `image` from the body.
fn figure_kind(kind: Option<&str>, body: &Content) -> String {
    if let Some(k) = kind.filter(|k| !k.is_empty()) {
        return k.to_string();
    }
    let first = match body {
        Content::Block(bs) => bs.iter().find(|b| !matches!(b, Block::Paragraph(is) if is.is_empty())),
        Content::Inline(_) => None,
    };
    match first.map(|b| match b {
        Block::Labelled { body, .. } => &**body,
        b => b,
    }) {
        Some(Block::Table { .. }) => "table".into(),
        Some(Block::Raw { .. }) => "raw".into(),
        _ => "image".into(),
    }
}

/// The reference supplement of a figure kind (typst's English defaults; a
/// custom kind is capitalized).
fn figure_supplement(kind: &str) -> String {
    match kind {
        "image" => "Figure".into(),
        "table" => "Table".into(),
        "raw" => "Listing".into(),
        "equation" | "math.equation" => "Equation".into(),
        k => {
            let mut c = k.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

/// The level of a (possibly labelled) heading block.
fn heading_level(b: &Block) -> Option<u8> {
    match b {
        Block::Heading { level, .. } => Some((*level).max(1)),
        Block::Labelled { body, .. } => heading_level(body),
        _ => None,
    }
}

/// Whether a group attribute value turns a boolean option on (`"false"`,
/// `"no"`, `"0"` and the empty string are off).
fn attr_on(v: &str) -> bool {
    !matches!(v.trim(), "" | "false" | "no" | "0" | "none")
}

#[derive(Clone, Copy)]
enum HtmlBody<'c> {
    Block(&'c Content),
    Inline(&'c [Inline]),
}

#[derive(Clone, Copy)]
enum GroupBody<'c> {
    Block(&'c Content),
    Inline(&'c [Inline]),
}

fn html_attr_allowed(tag: &str, attr: &str, value: &str) -> bool {
    if attr.starts_with("on") || attr == "style" {
        return false;
    }
    let listed = HTML_GENERIC_ATTRS.contains(&attr)
        || HTML_ATTR_PREFIXES.iter().any(|p| attr.starts_with(p) && attr.len() > p.len())
        || HTML_TAG_ATTRS.iter().any(|(t, a)| *t == tag && a.contains(&attr));
    if !listed || !attr.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return false;
    }
    match attr {
        "href" | "cite" => url_is_safe(value, false),
        "src" => url_is_safe(value, true),
        _ => true,
    }
}

/// The `(label, numbered)` of a transcluded body that is a single `env`
/// group (base theorem-like kinds).
fn env_label(body: &Content) -> Option<(String, bool)> {
    let Content::Block(bs) = body else { return None };
    let [Block::Group { role, attrs, .. }] = bs.as_slice() else { return None };
    if role.as_str() != "env" {
        return None;
    }
    let get = |k: &str| attrs.iter().find(|(n, _)| n.as_str() == k).map(|(_, v)| v.as_str());
    let label = get("label").filter(|l| !l.trim().is_empty())?;
    Some((label.to_string(), get("numbered").is_none_or(attr_on)))
}
