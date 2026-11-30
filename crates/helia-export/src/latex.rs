//! The LaTeX printer: a standalone article or a fragment.

use std::collections::BTreeSet;

use helia_core::{
    AssetRecord, Block, Content, Diagnostic, EntryId, EnumItem, ExternRequest, ExternResult, ImageSrc, Inline,
    RenderCtx, TermItem, codes as core_codes,
};

use crate::common::{
    self, Doc, EnvInfo, Files, LabelTarget, LinkTarget, THEOREM_KINDS, attr, env_info, env_of_group, is_image,
    island_src, plain, resolve_link, sanitize_id, transcluded_env, warn, warn_math,
};
use crate::escape::{latex as esc, latex_url};
use crate::markdown::html_text;
use crate::math::{LATEX_OPTIONAL_PACKAGES, LATEX_PACKAGES, LATEX_PROVIDES, typst_to_tex, typst_to_tex_display};
use crate::{BibStyle, CodeStyle, Env, ExportOpts, Exported};

/// `\label` of an entry.
pub(crate) fn entry_label(id: &EntryId) -> String {
    sanitize_id(&format!("entry:{id}"))
}

/// `\label` of a label inside an entry.
pub(crate) fn label_name(id: &EntryId, label: &str) -> String {
    sanitize_id(&format!("{id}:{label}"))
}

fn label_of(id: &EntryId, label: Option<&str>) -> String {
    match label {
        Some(l) => label_name(id, l),
        None => entry_label(id),
    }
}

pub(crate) fn print(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &ExportOpts, env: Env<'_>) -> Exported {
    let doc = Doc::new(page, id, ctx, opts);
    let mut p = Tex {
        ctx,
        opts,
        doc: &doc,
        files: Files::new(&opts.asset_dir, env),
        diags: doc.diags.clone(),
        cited: vec![],
        scope: vec![id.clone()],
        envs: BTreeSet::new(),
        in_arg: 0,
        in_proof: 0,
        enum_depth: 0,
        uses_svg: false,
        bib_placed: false,
    };
    // The exported entry itself of a theorem-like kind is one environment.
    let root_env = doc
        .root_kind
        .as_deref()
        .filter(|k| THEOREM_KINDS.contains(k))
        .map(|k| env_info("", Some(k), k != "proof" && k != "remark" && k != "example"));
    let mut body = String::new();
    let mut env_open = false;
    for b in &doc.blocks {
        let furniture = matches!(b, Block::Group { role, .. } if matches!(role.as_str(), "header" | "references"));
        if let Some(e) = &root_env {
            if !furniture && !env_open {
                p.envs.insert(e.clone());
                body.push_str(&format!("\\begin{{{}}}\\label{{{}}}\n", e.name, entry_label(id)));
                env_open = true;
                if e.is_proof() {
                    p.in_proof += 1;
                }
            } else if furniture && env_open {
                close_env(&mut body, e);
                env_open = false;
                if e.is_proof() {
                    p.in_proof -= 1;
                }
            }
        }
        let s = p.block(b);
        if !s.trim().is_empty() {
            body.push_str(s.trim_end_matches('\n'));
            body.push_str("\n\n");
        }
    }
    if let Some(e) = &root_env
        && env_open
    {
        close_env(&mut body, e);
    }
    if !p.cited.is_empty() && !p.bib_placed && !opts.fragment {
        body.push_str(&p.bibliography());
        body.push_str("\n\n");
    }
    let body = body.trim_end().to_string();
    let text = if opts.fragment { p.fragment(&body) } else { p.standalone(&body) };
    Exported { text, files: p.files.map, cited: p.cited, diagnostics: p.diags }
}

fn close_env(body: &mut String, e: &EnvInfo) {
    while body.ends_with('\n') {
        body.pop();
    }
    body.push_str(&format!("\n\\end{{{}}}\n\n", e.name));
}

struct Tex<'a> {
    ctx: &'a dyn RenderCtx,
    opts: &'a ExportOpts,
    doc: &'a Doc,
    files: Files<'a>,
    diags: Vec<Diagnostic>,
    cited: Vec<EntryId>,
    scope: Vec<EntryId>,
    envs: BTreeSet<EnvInfo>,
    /// Inside a macro argument (footnote, table cell): no verbatim.
    in_arg: usize,
    in_proof: usize,
    enum_depth: usize,
    uses_svg: bool,
    bib_placed: bool,
}

impl<'a> Tex<'a> {
    fn scope(&self) -> &EntryId {
        self.scope.last().expect("scope")
    }

    // ------------------------------------------------------------ document

    fn packages(&self, body: &str) -> Vec<String> {
        let mut v = vec![
            "\\usepackage[T1]{fontenc}".to_string(),
            "\\usepackage[utf8]{inputenc}".into(),
            "\\usepackage{lmodern}".into(),
        ];
        v.push(format!("\\usepackage{{{},amsthm}}", LATEX_PACKAGES.join(",")));
        for (pkg, cmds) in LATEX_OPTIONAL_PACKAGES {
            if cmds.iter().any(|c| body.contains(c)) {
                v.push(format!("\\usepackage{{{pkg}}}"));
            }
        }
        v.push("\\usepackage{graphicx}".into());
        v.push("\\usepackage{booktabs}".into());
        match self.opts.code {
            CodeStyle::Verbatim => {}
            CodeStyle::Listings => v.push(
                "\\usepackage{listings}\n\\lstset{basicstyle=\\ttfamily\\small,breaklines=true,columns=fullflexible}"
                    .into(),
            ),
            CodeStyle::Minted => v.push("\\usepackage{minted}".into()),
        }
        if self.uses_svg {
            v.push("\\usepackage{svg}".into());
        }
        if !self.cited.is_empty() {
            match self.opts.bib {
                BibStyle::Natbib => v.push("\\usepackage[numbers]{natbib}".into()),
                BibStyle::Biblatex => v.push(format!(
                    "\\usepackage[backend=biber]{{biblatex}}\n\\addbibresource{{{}.bib}}",
                    self.opts.bib_name
                )),
                BibStyle::Bibtex => {}
            }
        }
        v.push("\\usepackage{hyperref}".into());
        v
    }

    fn theorem_defs(&self) -> String {
        let mut s = String::new();
        let mut style = "";
        let mut envs: Vec<&EnvInfo> = self.envs.iter().filter(|e| !e.is_proof()).collect();
        envs.sort_by_key(|e| (e.style(), e.name.clone()));
        let counter = envs.iter().find(|e| e.numbered).map(|e| e.name.clone());
        for e in envs {
            if e.style() != style {
                style = e.style();
                s.push_str(&format!("\\theoremstyle{{{style}}}\n"));
            }
            let def = match (&counter, e.numbered) {
                (_, false) => format!("\\newtheorem*{{{}}}{{{}}}", e.name, esc(&e.label)),
                (Some(c), true) if *c == e.name => format!("\\newtheorem{{{}}}{{{}}}[section]", e.name, esc(&e.label)),
                (Some(c), true) => format!("\\newtheorem{{{}}}[{c}]{{{}}}", e.name, esc(&e.label)),
                (None, true) => unreachable!(),
            };
            // A user preamble may define the environment already.
            s.push_str(&format!("\\makeatletter\\@ifundefined{{{}}}{{{def}}}{{}}\\makeatother\n", e.name));
        }
        s
    }

    fn standalone(&self, body: &str) -> String {
        let mut s = String::from("% Generated by helia-export. Do not edit.\n");
        s.push_str(&format!("\\documentclass[11pt]{{{}}}\n", self.opts.documentclass));
        for p in self.packages(body) {
            s.push_str(&p);
            s.push('\n');
        }
        s.push_str(LATEX_PROVIDES);
        if let Some(pre) = &self.opts.preamble {
            s.push_str("% user preamble\n");
            s.push_str(pre.trim_end());
            s.push('\n');
        }
        s.push_str(&self.theorem_defs());
        s.push('\n');
        let m = &self.opts.meta;
        let title = m.title.clone().map(|t| esc(&t)).or_else(|| {
            self.ctx.entry_title(&self.doc.root).map(|t| {
                let mut p = Tex { in_arg: 1, ..self.clone_light() };
                p.inlines(&t)
            })
        });
        s.push_str(&format!("\\title{{{}}}\n", title.unwrap_or_else(|| esc(self.doc.root.as_str()))));
        s.push_str(&format!("\\author{{{}}}\n", m.authors.iter().map(|a| esc(a)).collect::<Vec<_>>().join(" \\and ")));
        s.push_str(&format!("\\date{{{}}}\n", m.date.as_deref().map(esc).unwrap_or_default()));
        s.push_str("\n\\begin{document}\n\\maketitle\n\n");
        s.push_str(body);
        s.push_str("\n\n\\end{document}\n");
        s
    }

    fn fragment(&self, body: &str) -> String {
        let mut s = String::from("% Generated by helia-export (fragment). Do not edit.\n");
        let pk: Vec<String> = self
            .packages(body)
            .into_iter()
            .filter(|p| !p.contains("inputenc") && !p.contains("fontenc") && !p.contains("lmodern"))
            .collect();
        s.push_str("% Requires:\n");
        for p in pk {
            for l in p.lines() {
                s.push_str(&format!("%   {l}\n"));
            }
        }
        let defs = self.theorem_defs();
        if !defs.is_empty() {
            s.push_str("% Theorem environments:\n");
            for l in defs.lines() {
                s.push_str(&format!("%   {l}\n"));
            }
        }
        if !self.cited.is_empty() {
            s.push_str(&format!("% Citations: {}.bib\n", self.opts.bib_name));
        }
        s.push('\n');
        s.push_str(body);
        s.push('\n');
        s
    }

    /// A printer for a title outside the body (shares the read-only state).
    fn clone_light(&self) -> Tex<'a> {
        Tex {
            ctx: self.ctx,
            opts: self.opts,
            doc: self.doc,
            files: Files::new(&self.opts.asset_dir, self.files.env),
            diags: vec![],
            cited: vec![],
            scope: self.scope.clone(),
            envs: BTreeSet::new(),
            in_arg: 0,
            in_proof: 0,
            enum_depth: 0,
            uses_svg: false,
            bib_placed: true,
        }
    }

    fn bibliography(&mut self) -> String {
        self.bib_placed = true;
        match self.opts.bib {
            BibStyle::Natbib => format!("\\bibliographystyle{{plainnat}}\n\\bibliography{{{}}}", self.opts.bib_name),
            BibStyle::Bibtex => format!("\\bibliographystyle{{plain}}\n\\bibliography{{{}}}", self.opts.bib_name),
            BibStyle::Biblatex => "\\printbibliography".into(),
        }
    }

    // ------------------------------------------------------------ blocks

    fn blocks(&mut self, bs: &[Block]) -> String {
        let mut parts: Vec<String> = Vec::new();
        for b in bs {
            let s = self.block(b);
            if !s.trim().is_empty() {
                parts.push(s.trim_end_matches('\n').to_string());
            }
        }
        parts.join("\n\n")
    }

    fn content(&mut self, c: &Content) -> String {
        match c {
            Content::Inline(v) => self.inlines(v),
            Content::Block(b) => self.blocks(b),
        }
    }

    /// Content inside a macro argument: paragraphs separated by `\par`.
    fn arg_content(&mut self, c: &Content) -> String {
        self.in_arg += 1;
        let s = self.content(c);
        self.in_arg -= 1;
        s.split("\n\n").map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\\par ")
    }

    fn section(&mut self, level: u8, body: &[Inline], numbered: bool, label: Option<String>) -> String {
        let l = level.saturating_add(self.opts.heading_shift).max(1);
        let cmd = match l {
            1 => "section",
            2 => "subsection",
            3 => "subsubsection",
            4 => "paragraph",
            _ => "subparagraph",
        };
        self.in_arg += 1;
        let text = self.inlines(body);
        self.in_arg -= 1;
        let star = if numbered { "" } else { "*" };
        match label {
            Some(lb) => format!("\\{cmd}{star}{{{text}}}\\label{{{lb}}}"),
            None => format!("\\{cmd}{star}{{{text}}}"),
        }
    }

    fn block(&mut self, b: &Block) -> String {
        match b {
            Block::Paragraph(v) => self.inlines(v),
            Block::Heading { level, body, .. } => self.section(*level, body, true, None),
            Block::List { items, .. } => {
                let items: Vec<String> =
                    items.iter().map(|it| format!("  \\item {}", indent(&self.item(it), 4))).collect();
                if items.is_empty() {
                    return String::new();
                }
                format!("\\begin{{itemize}}\n{}\n\\end{{itemize}}", items.join("\n"))
            }
            Block::Enum { start, items, .. } => self.enumeration(*start, items),
            Block::Terms { items, .. } => self.terms(items),
            Block::Quote { attribution, body } => {
                let mut inner = self.content(body);
                if let Some(a) = attribution {
                    let a = self.inlines(a);
                    inner.push_str(&format!("\\par\\hfill--- {a}"));
                }
                format!("\\begin{{quote}}\n{inner}\n\\end{{quote}}")
            }
            Block::Raw { lang, text } => self.code_block(lang.as_deref(), text),
            Block::Math { src } => self.display_math(src, None),
            Block::Figure { body, caption, kind } => {
                self.figure(body, caption.as_deref(), kind.as_ref().map(|k| k.as_str()), None)
            }
            Block::Table { columns, header, rows } => {
                let t = self.tabular(*columns, header.as_deref(), rows);
                format!("\\begin{{center}}\n{t}\n\\end{{center}}")
            }
            Block::Transclude { id, .. } => format!("\\emph{{Transclusion of {}}}", esc(id.as_str())),
            Block::Transcluded { id, title, numbered, depth, body, .. } => {
                self.transcluded(id, title.as_deref(), *numbered, *depth, body)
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
            Block::Pdf { asset, page } => self.pdf(asset, *page),
            Block::Image { src, alt } => {
                let g = self.graphic(src, alt.as_deref(), "width=0.8\\linewidth,keepaspectratio");
                format!("\\begin{{center}}\n{g}\n\\end{{center}}")
            }
            Block::FootnoteDef { number, body } => {
                let b = self.content(body);
                format!("\\noindent\\textsuperscript{{{number}}} {b}")
            }
            Block::Group { role, attrs, body } => self.group(role.as_str(), attrs, body),
            Block::Labelled { label, body } => {
                let lb = label_name(self.scope(), label.as_str());
                match &**body {
                    Block::Heading { level, body, .. } => self.section(*level, body, true, Some(lb)),
                    Block::Math { src } => self.display_math(src, Some(lb)),
                    Block::Figure { body, caption, kind } => {
                        self.figure(body, caption.as_deref(), kind.as_ref().map(|k| k.as_str()), Some(lb))
                    }
                    other => {
                        let inner = self.block(other);
                        format!("\\phantomsection\\label{{{lb}}}%\n{inner}")
                    }
                }
            }
            Block::Rule => "\\par\\noindent\\rule{\\linewidth}{0.4pt}\\par".into(),
            Block::Error { code, message } => {
                format!("\\noindent\\fbox{{\\textbf{{{}}}: {}}}", esc(code), esc(message))
            }
        }
    }

    fn item(&mut self, c: &Content) -> String {
        match c {
            Content::Inline(v) => self.inlines(v),
            Content::Block(bs) => self.blocks(bs),
        }
    }

    fn enumeration(&mut self, start: u64, items: &[EnumItem]) -> String {
        if items.is_empty() {
            return String::new();
        }
        self.enum_depth += 1;
        let counter = ["enumi", "enumii", "enumiii", "enumiv"].get(self.enum_depth - 1).copied();
        let mut s = String::from("\\begin{enumerate}\n");
        if start != 1
            && let Some(c) = counter
        {
            s.push_str(&format!("  \\setcounter{{{c}}}{{{}}}\n", start.saturating_sub(1)));
        }
        let mut expected = start;
        for it in items {
            let body = self.item(&it.body);
            match it.number {
                Some(n) if n != expected => s.push_str(&format!("  \\item[{n}.] {}\n", indent(&body, 4))),
                _ => s.push_str(&format!("  \\item {}\n", indent(&body, 4))),
            }
            expected = it.number.unwrap_or(expected) + 1;
        }
        s.push_str("\\end{enumerate}");
        self.enum_depth -= 1;
        s
    }

    fn terms(&mut self, items: &[TermItem]) -> String {
        if items.is_empty() {
            return String::new();
        }
        let mut s = String::from("\\begin{description}\n");
        for it in items {
            self.in_arg += 1;
            let term = self.inlines(&it.term);
            self.in_arg -= 1;
            let d = self.item(&it.description);
            s.push_str(&format!("  \\item[{{{term}}}] {}\n", indent(&d, 4)));
        }
        s.push_str("\\end{description}");
        s
    }

    fn code_block(&mut self, lang: Option<&str>, text: &str) -> String {
        let text = text.trim_end_matches('\n');
        if self.in_arg > 0
            || text.contains("\\end{verbatim}")
            || text.contains("\\end{lstlisting}")
            || text.contains("\\end{minted}")
        {
            // Verbatim is not allowed in arguments: typewriter lines.
            let lines: Vec<String> = text
                .lines()
                .map(|l| {
                    let e = esc(l);
                    let lead = e.len() - e.trim_start().len();
                    format!("{}{}", "~".repeat(lead), e.trim_start())
                })
                .collect();
            return format!("{{\\ttfamily\\small {}}}", lines.join("\\newline "));
        }
        match self.opts.code {
            CodeStyle::Verbatim => format!("\\begin{{verbatim}}\n{text}\n\\end{{verbatim}}"),
            CodeStyle::Listings => match lang.and_then(listings_lang) {
                Some(l) => format!("\\begin{{lstlisting}}[language={l}]\n{text}\n\\end{{lstlisting}}"),
                None => format!("\\begin{{lstlisting}}\n{text}\n\\end{{lstlisting}}"),
            },
            CodeStyle::Minted => {
                let l = lang
                    .filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '+')))
                    .unwrap_or("text");
                format!("\\begin{{minted}}{{{}}}\n{text}\n\\end{{minted}}", l.to_ascii_lowercase())
            }
        }
    }

    fn display_math(&mut self, src: &str, label: Option<String>) -> String {
        let s = src.trim();
        if s.is_empty() {
            return String::new();
        }
        match typst_to_tex_display(s) {
            Ok(t) => {
                self.raw_chars(&t.raw_chars, s);
                match label {
                    Some(l) => format!("\\begin{{equation}}\\label{{{l}}}\n{}\n\\end{{equation}}", t.tex),
                    None => format!("\\[\n{}\n\\]", t.tex),
                }
            }
            Err(e) => {
                warn_math(&mut self.diags, s, &e.reason);
                let lb = label.map(|l| format!("\\phantomsection\\label{{{l}}}%\n")).unwrap_or_default();
                format!("{lb}\\begin{{center}}\\texttt{{{}}}\\end{{center}}", esc(s))
            }
        }
    }

    fn raw_chars(&mut self, chars: &[char], src: &str) {
        if !chars.is_empty() {
            let list: String = chars.iter().collect();
            warn_math(&mut self.diags, src, &format!("characters without a TeX command kept raw: {list}"));
        }
    }

    fn figure(
        &mut self,
        body: &Content,
        caption: Option<&[Inline]>,
        kind: Option<&str>,
        label: Option<String>,
    ) -> String {
        let blocks = body.clone().into_blocks();
        let is_table = kind == Some("table") || matches!(blocks.as_slice(), [Block::Table { .. }]);
        let inner = if let [Block::Table { columns, header, rows }] = blocks.as_slice() {
            self.tabular(*columns, header.as_deref(), rows)
        } else if let [Block::Image { src, alt }] = blocks.as_slice() {
            self.graphic(src, alt.as_deref(), "width=0.8\\linewidth,keepaspectratio")
        } else {
            self.blocks(&blocks)
        };
        let cap = caption.map(|c| {
            self.in_arg += 1;
            let s = self.inlines(c);
            self.in_arg -= 1;
            s
        });
        let mut capl = String::new();
        if let Some(c) = cap {
            capl.push_str(&format!("\\caption{{{c}}}"));
        }
        if let Some(l) = label {
            capl.push_str(&format!("\\label{{{l}}}"));
        }
        let env = if is_table { "table" } else { "figure" };
        if is_table {
            format!("\\begin{{{env}}}[htbp]\n\\centering\n{capl}\n{inner}\n\\end{{{env}}}")
        } else {
            format!("\\begin{{{env}}}[htbp]\n\\centering\n{inner}\n{capl}\n\\end{{{env}}}")
        }
    }

    fn tabular(&mut self, columns: usize, header: Option<&[Content]>, rows: &[Vec<Content>]) -> String {
        let ncol = columns.max(1).max(header.map_or(0, |h| h.len())).max(rows.iter().map(Vec::len).max().unwrap_or(0));
        let row = |p: &mut Self, cells: &[Content]| -> String {
            let mut v: Vec<String> = cells.iter().map(|c| p.arg_content(c)).collect();
            v.resize(ncol, String::new());
            format!("{} \\\\", v.join(" & "))
        };
        let mut s = format!("\\begin{{tabular}}{{{}}}\n\\toprule\n", "l".repeat(ncol));
        if let Some(h) = header {
            s.push_str(&row(self, h));
            s.push_str("\n\\midrule\n");
        }
        for r in rows {
            s.push_str(&row(self, r));
            s.push('\n');
        }
        s.push_str("\\bottomrule\n\\end{tabular}");
        s
    }

    fn transcluded(
        &mut self,
        id: &EntryId,
        title: Option<&[Inline]>,
        numbered: bool,
        depth: u8,
        body: &Content,
    ) -> String {
        self.scope.push(id.clone());
        let out = if let Some((env, inner)) = transcluded_env(body) {
            self.env_block(&env, title, Some(entry_label(id)), &inner)
        } else {
            let head = match title {
                Some(t) => self.section(depth, t, numbered, Some(entry_label(id))),
                None => format!("\\phantomsection\\label{{{}}}", entry_label(id)),
            };
            let b = self.content(body);
            if b.trim().is_empty() { head } else { format!("{head}\n\n{b}") }
        };
        self.scope.pop();
        out
    }

    fn env_block(&mut self, env: &EnvInfo, title: Option<&[Inline]>, label: Option<String>, body: &Content) -> String {
        self.envs.insert(env.clone());
        let opt = match title {
            Some(t) if plain(t).trim() != env.label && !plain(t).trim().is_empty() => {
                self.in_arg += 1;
                let s = self.inlines(t);
                self.in_arg -= 1;
                format!("[{{{s}}}]")
            }
            _ => String::new(),
        };
        if env.is_proof() {
            self.in_proof += 1;
        }
        let b = self.content(body);
        if env.is_proof() {
            self.in_proof -= 1;
        }
        let lb = label.map(|l| format!("\\label{{{l}}}")).unwrap_or_default();
        format!("\\begin{{{}}}{opt}{lb}\n{}\n\\end{{{}}}", env.name, b.trim_end(), env.name)
    }

    fn group(&mut self, role: &str, attrs: &helia_core::Attrs, body: &Content) -> String {
        match role {
            "header" if self.scope.len() == 1 => String::new(),
            "references" => {
                if self.opts.fragment || self.cited.is_empty() {
                    String::new()
                } else {
                    self.bibliography()
                }
            }
            "env" => {
                let env = env_of_group(attrs);
                self.env_block(&env, None, None, body)
            }
            "qed" if self.in_proof > 0 => String::new(),
            "capture" => {
                let mut cap = attr(attrs, "path").unwrap_or_else(|| "capture".into());
                if let Some(rev) = attr(attrs, "rev").or_else(|| attr(attrs, "commit")) {
                    cap.push_str(&format!(" @ {rev}"));
                }
                if let Some(l) = attr(attrs, "lines") {
                    cap.push_str(&format!(", lines {l}"));
                }
                let b = self.content(body);
                format!("\\noindent\\textit{{{}}}\n{b}", esc(&cap))
            }
            _ => self.content(body),
        }
    }

    fn widget_placeholder(&mut self, name: &str) -> String {
        warn(&mut self.diags, format!("widget {name:?} has no fallback slot; exported a placeholder"));
        let root = self.doc.root.clone();
        match common::abs_url(self.ctx, self.opts, &root) {
            Some(u) => format!(
                "\\emph{{Interactive widget ``{}'': see \\href{{{}}}{{the online version}}}}",
                esc(name),
                latex_url(&u)
            ),
            None => format!("\\emph{{Interactive widget ``{}'' (available in the online version)}}", esc(name)),
        }
    }

    /// `\includegraphics` of an image; SVGs are converted to PDF when the
    /// environment can, else `\includesvg`.
    fn graphic(&mut self, src: &ImageSrc, alt: Option<&str>, opts: &str) -> String {
        match src {
            ImageSrc::Asset(a) => {
                let Some(bytes) = self.files.env.asset_bytes.and_then(|f| f(&a.hash)) else {
                    warn(&mut self.diags, format!("asset {} is missing from the store", a.name));
                    return format!("\\fbox{{Missing image {}}}", esc(&a.name));
                };
                self.graphic_bytes(&a.name, bytes, opts)
            }
            ImageSrc::Url(u) => {
                warn(&mut self.diags, format!("remote image {u} is not embedded in LaTeX"));
                format!("\\href{{{}}}{{{}}}", latex_url(u), esc(alt.unwrap_or("image")))
            }
        }
    }

    fn graphic_bytes(&mut self, name: &str, bytes: Vec<u8>, opts: &str) -> String {
        let is_svg = name.to_ascii_lowercase().ends_with(".svg");
        if is_svg {
            if let Some(pdf) = self.files.env.svg_to_pdf.and_then(|f| f(&bytes)) {
                let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
                let p = self.files.add(&format!("{stem}.pdf"), pdf);
                return format!("\\includegraphics[{opts}]{{{p}}}");
            }
            let p = self.files.add(name, bytes);
            self.uses_svg = true;
            let stem = p.strip_suffix(".svg").unwrap_or(&p).to_string();
            warn(&mut self.diags, format!("SVG {name} needs the svg package (inkscape) under LaTeX"));
            return format!("\\includesvg[{opts}]{{{stem}}}");
        }
        let p = self.files.add(name, bytes);
        format!("\\includegraphics[{opts}]{{{p}}}")
    }

    fn pdf(&mut self, asset: &AssetRecord, page: Option<u32>) -> String {
        match self.files.asset(asset) {
            Some(p) => format!(
                "\\begin{{center}}\n\\includegraphics[page={},width=0.8\\linewidth,keepaspectratio]{{{p}}}\n\\end{{center}}",
                page.unwrap_or(1).max(1)
            ),
            None => {
                warn(&mut self.diags, format!("PDF asset {} is missing from the store", asset.name));
                format!("\\fbox{{PDF {}}}", esc(&asset.name))
            }
        }
    }

    fn island(&mut self, req: &ExternRequest, block: bool) -> String {
        let name = req.spec.name.to_string();
        let opts = if block { "width=0.8\\linewidth,keepaspectratio" } else { "height=1em" };
        if let Some((kind, src)) = island_src(req) {
            match kind.as_str() {
                "typst-math" => {
                    let display = block || req.arg("block").is_some_and(|v| v.is_true());
                    return if display { self.display_math(&src, None) } else { self.inline_math(&src) };
                }
                "typst" => {
                    if let Some(Ok(ExternResult::Svg(svg))) = self.ctx.extern_result(req) {
                        let g = self.graphic_bytes(
                            &format!("typst-{}.svg", &req.key.to_hex()[..12]),
                            svg.as_bytes().to_vec(),
                            opts,
                        );
                        return if block { format!("\\begin{{center}}\n{g}\n\\end{{center}}") } else { g };
                    }
                    warn(&mut self.diags, "typst fragment has no rendered result; exported its source".into());
                    return if block {
                        self.code_block(Some("typst"), &src)
                    } else {
                        format!("\\texttt{{{}}}", esc(src.trim()))
                    };
                }
                _ => {}
            }
        }
        let g = match self.ctx.extern_result(req) {
            None => {
                warn(&mut self.diags, format!("extern {name} has no result yet; exported a placeholder"));
                return format!("\\fbox{{{} pending}}", esc(&name));
            }
            Some(Err(msg)) => {
                return format!("\\fbox{{\\textbf{{{}}}: {}}}", core_codes::E_EXTERN, esc(&format!("{name}: {msg}")));
            }
            Some(Ok(res)) => match res {
                ExternResult::Svg(s) => {
                    self.graphic_bytes(&format!("{name}-{}.svg", &req.key.to_hex()[..12]), s.as_bytes().to_vec(), opts)
                }
                ExternResult::Png(b) => {
                    self.graphic_bytes(&format!("{name}-{}.png", &req.key.to_hex()[..12]), b.to_vec(), opts)
                }
                ExternResult::Html(h) => {
                    warn(&mut self.diags, format!("extern {name} returned HTML; exported its text"));
                    return esc(&html_text(&h));
                }
                ExternResult::Text(t) => {
                    return if block { self.code_block(None, &t) } else { format!("\\texttt{{{}}}", esc(&t)) };
                }
                ExternResult::Json(v) => {
                    let t = serde_json::to_string_pretty(&v.to_json()).unwrap_or_default();
                    return if block { self.code_block(Some("json"), &t) } else { format!("\\texttt{{{}}}", esc(&t)) };
                }
                ExternResult::Asset(a) => {
                    if is_image(&a.mime, a.ext()) {
                        self.graphic(&ImageSrc::Asset(a), None, opts)
                    } else if a.mime == "application/pdf" && block {
                        return self.pdf(&a, None);
                    } else {
                        return match self.files.asset(&a) {
                            Some(p) => format!("\\href{{{}}}{{{}}}", latex_url(&p), esc(&a.name)),
                            None => esc(&a.name),
                        };
                    }
                }
            },
        };
        if block { format!("\\begin{{center}}\n{g}\n\\end{{center}}") } else { g }
    }

    // ------------------------------------------------------------ inlines

    fn inlines(&mut self, v: &[Inline]) -> String {
        let mut out = String::new();
        for i in v {
            let s = self.inline(i);
            out.push_str(&s);
        }
        out
    }

    fn inline_math(&mut self, src: &str) -> String {
        let s = src.trim().replace('\n', " ");
        if s.is_empty() {
            return String::new();
        }
        match typst_to_tex(&s) {
            Ok(t) => {
                self.raw_chars(&t.raw_chars, &s);
                format!("${}$", t.tex)
            }
            Err(e) => {
                warn_math(&mut self.diags, &s, &e.reason);
                format!("\\texttt{{{}}}", esc(&s))
            }
        }
    }

    fn inline(&mut self, i: &Inline) -> String {
        match i {
            Inline::Text(t) => esc(t),
            Inline::Emph(v) => format!("\\emph{{{}}}", self.inlines(v)),
            Inline::Strong(v) => format!("\\textbf{{{}}}", self.inlines(v)),
            Inline::RawSpan { text, .. } => {
                let e = esc(&text.replace('\n', " "));
                // Keep runs of spaces.
                format!("\\texttt{{{}}}", e.replace("  ", " ~"))
            }
            Inline::Link { url, body } => {
                if body.is_empty() {
                    format!("\\url{{{}}}", latex_url(url))
                } else {
                    format!("\\href{{{}}}{{{}}}", latex_url(url), self.inlines(body))
                }
            }
            Inline::EntryLink { id, label, body } => {
                let body = body
                    .clone()
                    .or_else(|| self.ctx.entry_title(id))
                    .unwrap_or_else(|| vec![Inline::text(id.as_str())]);
                let b = self.inlines(&body);
                match resolve_link(
                    self.doc,
                    self.ctx,
                    self.opts,
                    "tex",
                    id,
                    label.as_ref().map(|l| l.as_str()),
                    label_of,
                ) {
                    LinkTarget::Internal(t, l) => format!("\\hyperref[{}]{{{b}}}", label_of(&t, l.as_deref())),
                    LinkTarget::Relative(p) => format!("\\href{{{}}}{{{b}}}", latex_url(&p)),
                    LinkTarget::Url(u) => format!("\\href{{{}}}{{{b}}}", latex_url(&u)),
                    LinkTarget::None => b,
                }
            }
            Inline::LabelRef { label, supplement } => {
                let scope = self.scope().clone();
                let lb = label_name(&scope, label.as_str());
                if let Some(s) = supplement {
                    let s = self.inlines(s);
                    return format!("\\hyperref[{lb}]{{{s}}}");
                }
                match self.doc.labels.get(&(scope, label.as_str().to_string())) {
                    Some(LabelTarget::Heading(_)) | Some(LabelTarget::Figure) | Some(LabelTarget::Table) => {
                        format!("\\autoref{{{lb}}}")
                    }
                    Some(LabelTarget::Equation) => format!("\\eqref{{{lb}}}"),
                    _ => format!("\\hyperref[{lb}]{{{}}}", esc(label.as_str())),
                }
            }
            Inline::Cite { key, supplement, .. } => {
                if !self.cited.contains(key) {
                    self.cited.push(key.clone());
                }
                match supplement {
                    Some(s) => format!("\\cite[{}]{{{}}}", esc(&plain(s)).replace(". ", ".~"), key),
                    None => format!("\\cite{{{key}}}"),
                }
            }
            Inline::Math { src } => self.inline_math(src),
            Inline::Island(req) => self.island(req, false),
            Inline::Widget { name, slot, .. } => match slot {
                Some(v) => self.inlines(v),
                None => self.widget_placeholder(name.as_str()),
            },
            Inline::Footnote(c) => format!("\\footnote{{{}}}", self.arg_content(c)),
            Inline::FootnoteRef(n) => match self.doc.footnotes.get(n).cloned() {
                Some(c) => format!("\\footnote{{{}}}", self.arg_content(&c)),
                None => format!("\\textsuperscript{{{n}}}"),
            },
            Inline::Image { src, alt } => self.graphic(src, alt.as_deref(), "height=1em"),
            Inline::Html { tag, body, .. } => {
                warn(&mut self.diags, format!("helia.html <{tag}> exported as its content"));
                self.inlines(body)
            }
            Inline::Span { role, body, .. } => {
                if role.as_str() == "qed" && self.in_proof > 0 {
                    String::new()
                } else {
                    self.inlines(body)
                }
            }
            Inline::Break => "\\newline\n".into(),
            Inline::Error { code, message } => format!("\\textbf{{[{}: {}]}}", esc(code), esc(message)),
        }
    }
}

fn indent(s: &str, n: usize) -> String {
    let pad = " ".repeat(n);
    let mut out = String::new();
    let mut in_verb = false;
    for (i, l) in s.lines().enumerate() {
        if i > 0 {
            out.push('\n');
            if !l.is_empty() && !in_verb {
                out.push_str(&pad);
            }
        }
        out.push_str(l);
        let t = l.trim_start();
        if t.starts_with("\\begin{verbatim}")
            || t.starts_with("\\begin{lstlisting}")
            || t.starts_with("\\begin{minted}")
        {
            in_verb = true;
        } else if t.starts_with("\\end{verbatim}")
            || t.starts_with("\\end{lstlisting}")
            || t.starts_with("\\end{minted}")
        {
            in_verb = false;
        }
    }
    out
}

/// A `listings` language name for a raw block's language tag.
fn listings_lang(l: &str) -> Option<&'static str> {
    Some(match l.to_ascii_lowercase().as_str() {
        "python" | "py" => "Python",
        "c" => "C",
        "cpp" | "c++" | "cxx" => "C++",
        "java" => "Java",
        "haskell" | "hs" => "Haskell",
        "ocaml" | "ml" => "ML",
        "bash" | "sh" | "shell" | "zsh" => "bash",
        "sql" => "SQL",
        "html" => "HTML",
        "xml" => "XML",
        "tex" | "latex" => "TeX",
        "ruby" | "rb" => "Ruby",
        "lisp" | "elisp" | "emacs-lisp" => "Lisp",
        "go" => "Go",
        "perl" => "Perl",
        "prolog" => "Prolog",
        "scala" => "Scala",
        "lua" => "Lua",
        _ => return None,
    })
}
