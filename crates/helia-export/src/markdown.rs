//! The Markdown printer (CommonMark + GFM, or pandoc's dialect).

use helia_core::{
    AssetRecord, Block, Content, Diagnostic, EntryId, EnumItem, ExternRequest, ExternResult, ImageSrc, Inline,
    RenderCtx, TermItem, codes as core_codes,
};

use crate::common::{
    self, Doc, EnvInfo, Files, LabelTarget, LinkTarget, attr, env_of_group, is_image, island_src, plain, resolve_link,
    sanitize_id, transcluded_env, warn, warn_math,
};
use crate::escape::{self, code_span, markdown_url, yaml_str};
use crate::math::{typst_to_tex, typst_to_tex_display};
use crate::{CiteStyle, Env, ExportOpts, Exported, Flavor, MathMode};

/// Anchor of an entry inside a document.
pub(crate) fn entry_anchor(id: &EntryId) -> String {
    sanitize_id(&format!("entry-{id}"))
}

/// Anchor of a label of an entry.
pub(crate) fn label_anchor(id: &EntryId, label: &str) -> String {
    sanitize_id(&format!("{id}-{label}"))
}

fn anchor_of(id: &EntryId, label: Option<&str>) -> String {
    match label {
        Some(l) => label_anchor(id, l),
        None => entry_anchor(id),
    }
}

pub(crate) fn print(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &ExportOpts, env: Env<'_>) -> Exported {
    let doc = Doc::new(page, id, ctx, opts);
    let mut p = Md {
        ctx,
        opts,
        doc: &doc,
        files: Files::new(&opts.asset_dir, env),
        diags: doc.diags.clone(),
        cited: vec![],
        scope: vec![id.clone()],
        footnotes_used: vec![],
    };
    let body = p.blocks(&doc.blocks);
    let mut out = String::new();
    if opts.front_matter {
        out.push_str(&p.front_matter());
    }
    out.push_str(body.trim_end());
    out.push('\n');
    // Footnote definitions, in order of first reference (nested ones are
    // collected while printing the outer definitions).
    let mut i = 0;
    let mut defs = String::new();
    while i < p.footnotes_used.len() {
        let n = p.footnotes_used[i];
        i += 1;
        let Some(body) = doc.footnotes.get(&n).cloned() else { continue };
        let text = p.content(&body);
        defs.push_str(&format!("[^{n}]: {}\n", indent_rest(text.trim(), 4)));
    }
    if !defs.is_empty() {
        out.push('\n');
        out.push_str(&defs);
    }
    Exported { text: out, files: p.files.map, cited: p.cited, diagnostics: p.diags }
}

/// Indent every line but the first by `n` spaces (blank lines stay blank).
fn indent_rest(s: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    let mut out = String::new();
    for (i, l) in s.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            if !l.is_empty() {
                out.push_str(&pad);
            }
        }
        out.push_str(l);
    }
    out
}

/// Prefix the first line with `marker` and indent the rest to its width.
fn list_item(marker: &str, body: &str) -> String {
    let body = body.trim_matches('\n');
    if body.is_empty() {
        return marker.trim_end().to_string();
    }
    format!("{marker}{}", indent_rest(body, marker.chars().count()))
}

struct Md<'a> {
    ctx: &'a dyn RenderCtx,
    opts: &'a ExportOpts,
    doc: &'a Doc,
    files: Files<'a>,
    diags: Vec<Diagnostic>,
    cited: Vec<EntryId>,
    scope: Vec<EntryId>,
    footnotes_used: Vec<u32>,
}

/// Context of an inline run.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    /// Paragraph text: line breaks are hard breaks.
    Para,
    /// A heading or link text: one line.
    Single,
    /// A table cell: `<br>` for breaks, `|` escaped everywhere.
    Cell,
}

impl<'a> Md<'a> {
    fn pandoc(&self) -> bool {
        self.opts.flavor == Flavor::Pandoc
    }

    fn scope(&self) -> &EntryId {
        self.scope.last().expect("scope")
    }

    fn front_matter(&self) -> String {
        let m = &self.opts.meta;
        let mut s = String::from("---\n");
        let title = m.title.clone().or_else(|| self.ctx.entry_title(&self.doc.root).map(|t| plain(&t)));
        if let Some(t) = title {
            s.push_str(&format!("title: {}\n", yaml_str(&t)));
        }
        if !m.authors.is_empty() {
            s.push_str("author:\n");
            for a in &m.authors {
                s.push_str(&format!("  - {}\n", yaml_str(a)));
            }
        }
        if let Some(d) = &m.date {
            s.push_str(&format!("date: {}\n", yaml_str(d)));
        }
        if !m.tags.is_empty() {
            s.push_str("tags:\n");
            for t in &m.tags {
                s.push_str(&format!("  - {}\n", yaml_str(t)));
            }
        }
        s.push_str(&format!("id: {}\n", yaml_str(self.doc.root.as_str())));
        if let Some(k) = m.kind.as_ref().or(self.doc.root_kind.as_ref()) {
            s.push_str(&format!("kind: {}\n", yaml_str(k)));
        }
        if !self.cited.is_empty() && self.opts.citations == CiteStyle::Pandoc {
            s.push_str(&format!("bibliography: {}\n", yaml_str(&format!("{}.bib", self.opts.bib_name))));
            s.push_str("link-citations: true\n");
        }
        s.push_str("---\n\n");
        s
    }

    // ------------------------------------------------------------ blocks

    fn blocks(&mut self, bs: &[Block]) -> String {
        let mut parts: Vec<String> = Vec::new();
        let mut prev_list: Option<u8> = None;
        for b in bs {
            let s = self.block(b);
            if !s.trim().is_empty() {
                // Adjacent lists of the same type would merge into one.
                let kind = match b {
                    Block::List { .. } => Some(0),
                    Block::Enum { .. } => Some(1),
                    Block::Terms { .. } if !self.pandoc() => Some(0),
                    _ => None,
                };
                if kind.is_some() && kind == prev_list {
                    parts.push("<!-- -->".into());
                }
                prev_list = kind;
                parts.push(s.trim_end_matches('\n').to_string());
            }
        }
        parts.join("\n\n")
    }

    fn content(&mut self, c: &Content) -> String {
        match c {
            Content::Inline(v) => self.inlines(v, Line::Para),
            Content::Block(b) => self.blocks(b),
        }
    }

    fn heading_text(&self, level: u8) -> String {
        "#".repeat((level.saturating_add(self.opts.heading_shift)).clamp(1, 6) as usize)
    }

    fn heading(&mut self, level: u8, body: &[Inline], anchor: Option<String>) -> String {
        let hashes = self.heading_text(level);
        let text = self.inlines(body, Line::Single);
        match anchor {
            Some(a) if self.pandoc() => format!("{hashes} {text} {{#{a}}}"),
            Some(a) => format!("{hashes} <a id=\"{a}\"></a>{text}"),
            None => format!("{hashes} {text}"),
        }
    }

    fn anchor_line(&self, a: &str) -> String {
        if self.pandoc() { format!("[]{{#{a}}}") } else { format!("<a id=\"{a}\"></a>") }
    }

    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Paragraph(v) => self.inlines(v, Line::Para),
            Block::Heading { level, body, .. } => self.heading(*level, body, None),
            Block::List { items, tight, .. } => {
                let parts: Vec<String> = items
                    .iter()
                    .map(|it| {
                        let body = self.item(it);
                        list_item("- ", &body)
                    })
                    .collect();
                parts.join(if *tight { "\n" } else { "\n\n" })
            }
            Block::Enum { start, tight, items, .. } => self.enumeration(*start, *tight, items),
            Block::Terms { tight, items } => self.terms(*tight, items),
            Block::Quote { attribution, body } => {
                let mut inner = self.content(body);
                if let Some(a) = attribution {
                    let a = self.inlines(a, Line::Single);
                    inner.push_str(&format!("\n\n— {a}"));
                }
                inner
                    .lines()
                    .map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            Block::Raw { lang, text } => fence(lang.as_deref(), text),
            Block::Math { src } => self.display_math(src),
            Block::Figure { body, caption, kind } => {
                self.figure(body, caption.as_deref(), kind.as_ref().map(|k| k.as_str()))
            }
            Block::Table { columns, header, rows } => self.table(*columns, header.as_deref(), rows),
            Block::Transclude { id, .. } => {
                format!("*Transclusion of {}*", escape::markdown(id.as_str(), self.opts.flavor, false))
            }
            Block::Transcluded { id, title, numbered: _, depth, body, .. } => {
                self.transcluded(id, title.as_deref(), *depth, body)
            }
            Block::Island(req) => self.island(req, true),
            Block::Widget { name, slot, .. } => match slot {
                Some(c) => self.content(c),
                None => self.widget_placeholder(name.as_str()),
            },
            Block::Html { tag, body, .. } => {
                warn(&mut self.diags, format!("helia.html <{tag}> exported as its content"));
                self.content(body)
            }
            Block::Pdf { asset, page } => self.pdf_link(asset, *page),
            Block::Image { src, alt } => self.image(src, alt.as_deref()),
            Block::FootnoteDef { number, body } => {
                let b = self.content(body);
                format!("<sup>{number}</sup> {b}")
            }
            Block::Group { role, attrs, body } => self.group(role.as_str(), attrs, body),
            Block::Labelled { label, body } => {
                let a = label_anchor(self.scope(), label.as_str());
                match &**body {
                    Block::Heading { level, body, .. } => self.heading(*level, body, Some(a)),
                    Block::Paragraph(v) if !self.pandoc() => {
                        let t = self.inlines(v, Line::Para);
                        format!("{}{t}", self.anchor_line(&a))
                    }
                    other if self.pandoc() => {
                        let inner = self.block(other);
                        format!("::: {{#{a}}}\n{inner}\n:::")
                    }
                    other => {
                        let inner = self.block(other);
                        format!("{}\n\n{inner}", self.anchor_line(&a))
                    }
                }
            }
            Block::Rule => "* * *".into(),
            Block::Error { code, message } => {
                format!(
                    "> **Error {}:** {}",
                    escape::markdown(code, self.opts.flavor, false),
                    escape::markdown(message, self.opts.flavor, false)
                )
            }
        }
    }

    fn item(&mut self, c: &Content) -> String {
        match c {
            Content::Inline(v) => self.inlines(v, Line::Para),
            Content::Block(bs) => {
                // A nested list right after the item's text keeps the item tight.
                let mut out = String::new();
                for (i, b) in bs.iter().enumerate() {
                    let s = self.block(b);
                    if s.trim().is_empty() {
                        continue;
                    }
                    if i > 0 && !out.is_empty() {
                        let nested = matches!(b, Block::List { .. } | Block::Enum { .. } | Block::Terms { .. })
                            && matches!(bs[i - 1], Block::Paragraph(_));
                        out.push_str(if nested { "\n" } else { "\n\n" });
                    }
                    out.push_str(s.trim_end_matches('\n'));
                }
                out
            }
        }
    }

    fn enumeration(&mut self, start: u64, tight: bool, items: &[EnumItem]) -> String {
        let mut expected = start;
        let mut parts = Vec::new();
        for it in items {
            let n = it.number.unwrap_or(expected);
            expected = n + 1;
            let body = self.item(&it.body);
            parts.push(list_item(&format!("{n}. "), &body));
        }
        parts.join(if tight { "\n" } else { "\n\n" })
    }

    fn terms(&mut self, tight: bool, items: &[TermItem]) -> String {
        let mut parts = Vec::new();
        for it in items {
            let term = self.inlines(&it.term, Line::Single);
            let desc = self.item(&it.description);
            if self.pandoc() {
                parts.push(format!("{term}\n{}", list_item(":   ", &desc)));
            } else if it.description.as_inlines().is_some() {
                parts.push(list_item("- ", &format!("**{term}**: {desc}")));
            } else {
                parts.push(list_item("- ", &format!("**{term}**\n\n{desc}")));
            }
        }
        let sep = if self.pandoc() || !tight { "\n\n" } else { "\n" };
        parts.join(sep)
    }

    fn display_math(&mut self, src: &str) -> String {
        let s = src.trim();
        if s.is_empty() {
            return String::new();
        }
        match self.opts.math {
            MathMode::Typst => format!("$$\n{}\n$$", collapse_blank_lines(s)),
            MathMode::Tex => match typst_to_tex_display(s) {
                Ok(t) => {
                    self.raw_chars(&t.raw_chars, s);
                    format!("$$\n{}\n$$", collapse_blank_lines(&t.tex))
                }
                Err(e) => {
                    warn_math(&mut self.diags, s, &e.reason);
                    fence(Some("typst"), s)
                }
            },
        }
    }

    fn raw_chars(&mut self, chars: &[char], src: &str) {
        if !chars.is_empty() {
            let list: String = chars.iter().collect();
            warn_math(&mut self.diags, src, &format!("characters without a TeX command kept raw: {list}"));
        }
    }

    fn figure(&mut self, body: &Content, caption: Option<&[Inline]>, kind: Option<&str>) -> String {
        let cap = caption.map(|c| self.inlines(c, Line::Single));
        let blocks = body.clone().into_blocks();
        if self.pandoc()
            && let Some(cap) = &cap
        {
            // A lone image with a caption is a pandoc figure.
            if let [Block::Image { src, alt: _ }] = blocks.as_slice()
                && let Some(path) = self.image_path(src)
            {
                return format!("![{cap}]({})", markdown_url(&path));
            }
            if let [Block::Table { .. }] = blocks.as_slice() {
                let t = self.blocks(&blocks);
                return format!("{t}\n\nTable: {cap}");
            }
        }
        let _ = kind;
        let b = self.blocks(&blocks);
        match cap {
            Some(c) if !c.is_empty() => format!("{b}\n\n*{c}*"),
            _ => b,
        }
    }

    fn table(&mut self, columns: usize, header: Option<&[Content]>, rows: &[Vec<Content>]) -> String {
        let ncol = columns.max(1).max(header.map_or(0, |h| h.len())).max(rows.iter().map(Vec::len).max().unwrap_or(0));
        let render_row = |p: &mut Self, cells: &[Content]| -> String {
            let mut v: Vec<String> = cells.iter().map(|c| p.cell(c)).collect();
            v.resize(ncol, String::new());
            format!(
                "| {} |",
                v.iter()
                    .map(|c| if c.is_empty() { " ".to_string() } else { c.clone() })
                    .collect::<Vec<_>>()
                    .join(" | ")
            )
        };
        let head = match header {
            Some(h) => render_row(self, h),
            None => format!("|{}", " |".repeat(ncol).replace(" |", "   |")),
        };
        let mut lines = vec![head, format!("|{}", " --- |".repeat(ncol))];
        for r in rows {
            lines.push(render_row(self, r));
        }
        lines.join("\n")
    }

    fn cell(&mut self, c: &Content) -> String {
        match c.as_inlines() {
            Some(v) => self.inlines(&v, Line::Cell),
            None => {
                let s = self.content(c);
                let sep = if self.pandoc() { " " } else { "<br>" };
                s.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join(sep).replace('|', "\\|")
            }
        }
    }

    fn transcluded(&mut self, id: &EntryId, title: Option<&[Inline]>, depth: u8, body: &Content) -> String {
        let anchor = entry_anchor(id);
        self.scope.push(id.clone());
        let out = if let Some((env, inner)) = transcluded_env(body) {
            self.env_block(&env, title, depth, Some(anchor), &inner)
        } else {
            let head = match title {
                Some(t) => self.heading(depth, t, Some(anchor)),
                None => self.anchor_line(&anchor),
            };
            let b = self.content(body);
            if b.trim().is_empty() { head } else { format!("{head}\n\n{b}") }
        };
        self.scope.pop();
        out
    }

    /// A theorem-like environment: a heading "Label. Title" (GFM), inside a
    /// fenced div with the environment's class (pandoc).
    fn env_block(
        &mut self,
        env: &EnvInfo,
        title: Option<&[Inline]>,
        depth: u8,
        anchor: Option<String>,
        body: &Content,
    ) -> String {
        let mut head_inl = vec![Inline::text(format!("{}.", env.label))];
        if let Some(t) = title
            && plain(t).trim() != env.label
        {
            head_inl.push(Inline::text(" "));
            head_inl.extend(t.iter().cloned());
        }
        let b = self.content(body);
        if self.pandoc() {
            let class = env.name.trim_end_matches('*');
            let id = anchor.map(|a| format!("#{a} ")).unwrap_or_default();
            let head = self.heading(depth.max(1), &head_inl, None);
            format!("::: {{{id}.{class}}}\n{head}\n\n{b}\n:::")
        } else if depth > 0 {
            let head = self.heading(depth, &head_inl, anchor);
            format!("{head}\n\n{b}")
        } else {
            let label = self.inlines(&head_inl, Line::Single);
            let a = anchor.map(|a| self.anchor_line(&a)).unwrap_or_default();
            format!("{a}**{label}** {b}")
        }
    }

    fn group(&mut self, role: &str, attrs: &helia_core::Attrs, body: &Content) -> String {
        match role {
            "header" if self.scope.len() == 1 && self.opts.front_matter => String::new(),
            "references" if self.opts.citations == CiteStyle::Pandoc => {
                let heading = body.clone().into_blocks().into_iter().find_map(|b| match b {
                    Block::Heading { level, body, .. } => Some((level, body)),
                    _ => None,
                });
                let mut out = match heading {
                    Some((l, b)) => self.heading(l, &b, None),
                    None => String::new(),
                };
                if self.pandoc() {
                    out.push_str("\n\n::: {#refs}\n:::");
                }
                out
            }
            "env" => {
                let env = env_of_group(attrs);
                self.env_block(&env, None, 0, None, body)
            }
            "capture" => {
                let mut cap = attr(attrs, "path").unwrap_or_else(|| "capture".into());
                if let Some(rev) = attr(attrs, "rev").or_else(|| attr(attrs, "commit")) {
                    cap.push_str(&format!(" @ {rev}"));
                }
                if let Some(l) = attr(attrs, "lines") {
                    cap.push_str(&format!(", lines {l}"));
                }
                let b = self.content(body);
                format!("*{}*\n\n{b}", escape::markdown(&cap, self.opts.flavor, false))
            }
            _ => self.content(body),
        }
    }

    fn widget_placeholder(&mut self, name: &str) -> String {
        warn(&mut self.diags, format!("widget {name:?} has no fallback slot; exported a placeholder"));
        let root = self.doc.root.clone();
        let n = escape::markdown(name, self.opts.flavor, false);
        match common::abs_url(self.ctx, self.opts, &root) {
            Some(u) => format!("*Interactive widget “{n}”: see [the online version]({})*", markdown_url(&u)),
            None => format!("*Interactive widget “{n}” (available in the online version)*"),
        }
    }

    fn image_path(&mut self, src: &ImageSrc) -> Option<String> {
        match src {
            ImageSrc::Asset(a) => self.files.asset(a),
            ImageSrc::Url(u) => Some(u.clone()),
        }
    }

    fn image(&mut self, src: &ImageSrc, alt: Option<&str>) -> String {
        let alt_s = escape::markdown(alt.unwrap_or(""), self.opts.flavor, false);
        match self.image_path(src) {
            Some(p) => format!("![{alt_s}]({})", markdown_url(&p)),
            None => {
                let ImageSrc::Asset(a) = src else { unreachable!() };
                warn(&mut self.diags, format!("asset {} is missing from the store", a.name));
                format!("*Missing image {}*", escape::markdown(&a.name, self.opts.flavor, false))
            }
        }
    }

    fn pdf_link(&mut self, asset: &AssetRecord, page: Option<u32>) -> String {
        let name = escape::markdown(&asset.name, self.opts.flavor, false);
        let page_s = page.map(|p| format!(", page {p}")).unwrap_or_default();
        match self.files.asset(asset) {
            Some(p) => format!("[PDF: {name}{page_s}]({})", markdown_url(&p)),
            None => {
                warn(&mut self.diags, format!("PDF asset {} is missing from the store", asset.name));
                format!("*PDF {name}{page_s}*")
            }
        }
    }

    fn island(&mut self, req: &ExternRequest, block: bool) -> String {
        let name = req.spec.name.to_string();
        if let Some((kind, src)) = island_src(req) {
            match kind.as_str() {
                "typst-math" => {
                    let display = block || req.arg("block").is_some_and(|v| v.is_true());
                    return if display { self.display_math(&src) } else { self.inline_math(&src) };
                }
                "typst" => {
                    if let Some(Ok(ExternResult::Svg(svg))) = self.ctx.extern_result(req) {
                        let p =
                            self.files.add(&format!("typst-{}.svg", &req.key.to_hex()[..12]), svg.as_bytes().to_vec());
                        return format!("![]({})", markdown_url(&p));
                    }
                    warn(&mut self.diags, "typst fragment has no rendered result; exported its source".into());
                    return if block { fence(Some("typst"), src.trim()) } else { code_span(src.trim()) };
                }
                _ => {}
            }
        }
        match self.ctx.extern_result(req) {
            None => {
                warn(&mut self.diags, format!("extern {name} has no result yet; exported a placeholder"));
                format!("*[{} pending]*", escape::markdown(&name, self.opts.flavor, false))
            }
            Some(Err(msg)) => format!(
                "**[{}: {}]**",
                core_codes::E_EXTERN,
                escape::markdown(&format!("{name}: {msg}"), self.opts.flavor, false)
            ),
            Some(Ok(res)) => match res {
                ExternResult::Svg(s) => {
                    let p = self.files.add(&format!("{name}-{}.svg", &req.key.to_hex()[..12]), s.as_bytes().to_vec());
                    format!("![{}]({})", escape::markdown(&name, self.opts.flavor, false), markdown_url(&p))
                }
                ExternResult::Png(b) => {
                    let p = self.files.add(&format!("{name}-{}.png", &req.key.to_hex()[..12]), b.to_vec());
                    format!("![{}]({})", escape::markdown(&name, self.opts.flavor, false), markdown_url(&p))
                }
                ExternResult::Html(h) => {
                    if self.ctx.allow_html() {
                        if block { h.trim().to_string() } else { h.replace('\n', " ") }
                    } else {
                        warn(&mut self.diags, format!("extern {name} returned HTML; exported its text"));
                        escape::markdown(&html_text(&h), self.opts.flavor, false)
                    }
                }
                ExternResult::Text(t) => {
                    if block {
                        fence(None, &t)
                    } else {
                        code_span(&t)
                    }
                }
                ExternResult::Json(v) => {
                    let t = serde_json::to_string_pretty(&v.to_json()).unwrap_or_default();
                    if block { fence(Some("json"), &t) } else { code_span(&t) }
                }
                ExternResult::Asset(a) => {
                    if is_image(&a.mime, a.ext()) {
                        self.image(&ImageSrc::Asset(a), None)
                    } else if a.mime == "application/pdf" {
                        self.pdf_link(&a, None)
                    } else {
                        match self.files.asset(&a) {
                            Some(p) => format!(
                                "[{}]({})",
                                escape::markdown(&a.name, self.opts.flavor, false),
                                markdown_url(&p)
                            ),
                            None => escape::markdown(&a.name, self.opts.flavor, false),
                        }
                    }
                }
            },
        }
    }

    // ------------------------------------------------------------ inlines

    fn inlines(&mut self, v: &[Inline], line: Line) -> String {
        self.inlines_from(v, line, true)
    }

    fn inlines_from(&mut self, v: &[Inline], line: Line, start: bool) -> String {
        let mut out = String::new();
        let mut at_start = start;
        for i in v {
            let s = self.inline(i, line, at_start);
            if s.is_empty() {
                continue;
            }
            at_start = s.ends_with('\n');
            out.push_str(&s);
        }
        out
    }

    fn inline_math(&mut self, src: &str) -> String {
        let s = src.trim().replace('\n', " ");
        if s.is_empty() {
            return String::new();
        }
        match self.opts.math {
            MathMode::Typst => format!("${s}$"),
            MathMode::Tex => match typst_to_tex(&s) {
                Ok(t) => {
                    self.raw_chars(&t.raw_chars, &s);
                    format!("${}$", t.tex)
                }
                Err(e) => {
                    warn_math(&mut self.diags, &s, &e.reason);
                    code_span(&s)
                }
            },
        }
    }

    fn wrap(&mut self, v: &[Inline], line: Line, md: &str, html: &str) -> String {
        let inner = self.inlines_from(v, line, false);
        let lead = inner.len() - inner.trim_start().len();
        let trail = inner.len() - inner.trim_end().len();
        let core = inner.trim();
        if core.is_empty() {
            return inner;
        }
        let edge_punct = |c: Option<char>| c.is_some_and(|c| c.is_ascii_punctuation());
        let body = if edge_punct(core.chars().next()) || edge_punct(core.chars().last()) {
            format!("<{html}>{core}</{html}>")
        } else {
            format!("{md}{core}{md}")
        };
        format!("{}{body}{}", &inner[..lead], &inner[inner.len() - trail..])
    }

    fn inline(&mut self, i: &Inline, line: Line, at_start: bool) -> String {
        let fl = self.opts.flavor;
        match i {
            Inline::Text(t) => escape::markdown(t, fl, at_start && line != Line::Cell),
            Inline::Emph(v) => self.wrap(v, line, "*", "em"),
            Inline::Strong(v) => self.wrap(v, line, "**", "strong"),
            Inline::RawSpan { text, .. } => {
                let s = code_span(text);
                if line == Line::Cell { s.replace('|', "\\|") } else { s }
            }
            Inline::Link { url, body } => {
                if body.is_empty() {
                    if url.contains("://") && !url.contains([' ', '<', '>']) {
                        format!("<{url}>")
                    } else {
                        format!("[{}]({})", escape::markdown(url, fl, false), markdown_url(url))
                    }
                } else {
                    let b = self.inlines(body, Line::Single);
                    format!("[{b}]({})", markdown_url(url))
                }
            }
            Inline::EntryLink { id, label, body } => {
                let body = body
                    .clone()
                    .or_else(|| self.ctx.entry_title(id))
                    .unwrap_or_else(|| vec![Inline::text(id.as_str())]);
                let b = self.inlines(&body, Line::Single);
                match resolve_link(
                    self.doc,
                    self.ctx,
                    self.opts,
                    "md",
                    id,
                    label.as_ref().map(|l| l.as_str()),
                    anchor_of,
                ) {
                    LinkTarget::Internal(t, l) => format!("[{b}](#{})", anchor_of(&t, l.as_deref())),
                    LinkTarget::Relative(p) => format!("[{b}]({})", markdown_url(&p)),
                    LinkTarget::Url(u) => format!("[{b}]({})", markdown_url(&u)),
                    LinkTarget::None => b,
                }
            }
            Inline::LabelRef { label, supplement } => {
                let scope = self.scope().clone();
                let a = label_anchor(&scope, label.as_str());
                let text = match supplement {
                    Some(s) => self.inlines(s, Line::Single),
                    None => match self.doc.labels.get(&(scope, label.as_str().to_string())) {
                        Some(LabelTarget::Heading(h)) => {
                            let h = h.clone();
                            self.inlines(&h, Line::Single)
                        }
                        _ => escape::markdown(label.as_str(), fl, false),
                    },
                };
                format!("[{text}](#{a})")
            }
            Inline::Cite { key, supplement, rendered } => {
                if !self.cited.contains(key) {
                    self.cited.push(key.clone());
                }
                match self.opts.citations {
                    CiteStyle::Pandoc => {
                        let loc = supplement
                            .as_ref()
                            .map(|s| format!(", {}", escape::markdown(&plain(s), Flavor::Pandoc, false)))
                            .unwrap_or_default();
                        format!("[@{key}{loc}]")
                    }
                    CiteStyle::Text => {
                        let text = rendered.clone().unwrap_or_else(|| format!("[{key}]"));
                        escape::markdown(&text, fl, at_start)
                    }
                }
            }
            Inline::Math { src } => self.inline_math(src),
            Inline::Island(req) => self.island(req, false),
            Inline::Widget { name, slot, .. } => match slot {
                Some(v) => self.inlines(v, line),
                None => self.widget_placeholder(name.as_str()),
            },
            Inline::Footnote(c) => {
                // Uncollected (should not happen after collection): inline.
                let t = self.content(c);
                format!(" ({})", t.replace('\n', " "))
            }
            Inline::FootnoteRef(n) => {
                if !self.footnotes_used.contains(n) {
                    self.footnotes_used.push(*n);
                }
                format!("[^{n}]")
            }
            Inline::Image { src, alt } => self.image(src, alt.as_deref()),
            Inline::Html { tag, body, .. } => {
                warn(&mut self.diags, format!("helia.html <{tag}> exported as its content"));
                self.inlines(body, line)
            }
            Inline::Span { body, .. } => self.inlines(body, line),
            Inline::Break => match line {
                Line::Para => "\\\n".into(),
                Line::Single => " ".into(),
                Line::Cell => "<br>".into(),
            },
            Inline::Error { code, message } => {
                format!("**\\[{}: {}\\]**", escape::markdown(code, fl, false), escape::markdown(message, fl, false))
            }
        }
    }
}

/// A fenced code block with a fence longer than any backtick run inside.
fn fence(lang: Option<&str>, text: &str) -> String {
    let n = common::longest_run(text, '`').max(2) + 1;
    let f = "`".repeat(n);
    let lang =
        lang.filter(|l| l.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '+' | '.'))).unwrap_or("");
    format!("{f}{lang}\n{}\n{f}", text.trim_end_matches('\n'))
}

fn collapse_blank_lines(s: &str) -> String {
    s.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n")
}

/// Text content of an HTML fragment (tags dropped, common entities decoded).
pub(crate) fn html_text(h: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in h.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}
