//! Markdown and LaTeX export of helia entries (work queue item 11).
//!
//! Like `helia-pdf`, the printers take an entry's second-pass [`Content`]
//! (elaborated for the non-web target) and a [`RenderCtx`]; transclusions
//! are expanded with [`helia_core::expand::expand`] (to
//! [`ExportOpts::max_depth`], hidden children omitted by the context) and
//! footnotes collected with [`helia_core::expand::collect_footnotes`]. Every
//! `Block`/`Inline` variant has a mapping; see `README.md`.
//!
//! - [`print_markdown`]: CommonMark with GFM tables and footnotes, or the
//!   pandoc dialect ([`Flavor::Pandoc`]: definition lists, fenced divs,
//!   header attributes, `[@key]` citations). Math is kept as typst
//!   ([`MathMode::Typst`]) or translated to TeX for KaTeX/MathJax/pandoc
//!   ([`MathMode::Tex`]).
//! - [`print_latex`]: a standalone article or a fragment; amsthm
//!   environments for theorem-like kinds, booktabs tables, `\cite` with a
//!   generated `.bib` (natbib, biblatex or plain BibTeX).
//! - [`math`]: the typst-math to TeX translator.
//! - [`bib`]: BibTeX for cited keys (raw entries from the bibliography
//!   files, generated ones for hand-written reference entries).
//! - [`project`]: the glue with `helia-build` used by `helia export` and the
//!   daemon's `entry.export`: elaboration under a profile, output files,
//!   `--all`.
//!
//! Output is deterministic: equal inputs give byte-identical files.

pub mod bib;
mod common;
pub mod escape;
mod latex;
mod markdown;
pub mod math;
pub mod project;

use std::collections::{BTreeMap, BTreeSet};

use helia_core::{Content, Diagnostic, EntryId, Hash, RenderCtx};

pub use project::{ExportRequest, ExportResult, export, write_result};

/// Diagnostic codes of this crate (not in `helia_core::codes`).
pub mod codes {
    /// An element was printed in a degraded form (placeholder, text only).
    pub const W_EXPORT_FALLBACK: &str = "W-EXPORT-FALLBACK";
    /// A formula could not be translated to TeX; the typst source is kept.
    pub const W_EXPORT_MATH: &str = "W-EXPORT-MATH";
}

/// Output format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    #[serde(alias = "md")]
    Markdown,
    #[serde(alias = "tex")]
    Latex,
}

impl Format {
    pub fn parse(s: &str) -> Option<Format> {
        match s {
            "md" | "markdown" => Some(Format::Markdown),
            "latex" | "tex" => Some(Format::Latex),
            _ => None,
        }
    }
    /// File extension of the main output.
    pub fn ext(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Latex => "tex",
        }
    }
}

/// How Markdown carries math.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MathMode {
    /// typst math verbatim in `$..$` / `$$..$$`.
    #[default]
    Typst,
    /// Translated to TeX (KaTeX, MathJax, pandoc); untranslatable formulas
    /// stay typst in a code span with a warning.
    Tex,
}

/// Markdown dialect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Flavor {
    /// CommonMark + GFM (tables, footnotes, `$` math).
    #[default]
    Gfm,
    /// pandoc's Markdown (definition lists, fenced divs, attributes,
    /// citations).
    Pandoc,
}

/// How citations print in Markdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CiteStyle {
    /// `[@key]` (`[@key, p. 3]`), for pandoc's citeproc; the default with
    /// [`Flavor::Pandoc`].
    Pandoc,
    /// The formatted citation text (`[1, p. 3]`) and the entry's reference
    /// list; the default with [`Flavor::Gfm`].
    #[default]
    Text,
}

/// Code blocks in LaTeX.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CodeStyle {
    #[default]
    Verbatim,
    Listings,
    Minted,
}

/// Bibliography machinery in LaTeX.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BibStyle {
    /// `natbib` + `\bibliographystyle{plainnat}` + BibTeX.
    #[default]
    Natbib,
    /// `biblatex` + `\printbibliography` (biber).
    Biblatex,
    /// Plain BibTeX (`\bibliographystyle{plain}`).
    Bibtex,
}

/// Document metadata (front matter, `\title`/`\author`/`\date`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocMeta {
    pub title: Option<String>,
    pub authors: Vec<String>,
    pub date: Option<String>,
    pub tags: Vec<String>,
    pub kind: Option<String>,
}

/// Options shared by both printers.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportOpts {
    /// Transclusion depth (`Some(1)`: children, no grandchildren).
    pub max_depth: Option<u32>,
    /// Public base URL for links to entries outside the document.
    pub base_url: Option<String>,
    /// Markdown math.
    pub math: MathMode,
    pub flavor: Flavor,
    pub citations: CiteStyle,
    /// Markdown: YAML front matter (title, author, date, tags, id); the
    /// entry's header is then omitted from the body.
    pub front_matter: bool,
    /// LaTeX: body only, no preamble or `\begin{document}`.
    pub fragment: bool,
    pub code: CodeStyle,
    pub bib: BibStyle,
    /// Name of the generated bibliography file (without `.bib`).
    pub bib_name: String,
    /// LaTeX: document class (`article`).
    pub documentclass: String,
    /// LaTeX: user preamble (config `[export.latex] preamble`), inserted
    /// after the packages.
    pub preamble: Option<String>,
    /// Directory (relative to the output) for copied assets and extern
    /// outputs.
    pub asset_dir: String,
    /// Entries exported together (`--all`): links to them are relative
    /// (`ID.md`).
    pub set: Option<BTreeSet<EntryId>>,
    /// Added to every heading level (for pasting under a section).
    pub heading_shift: u8,
    pub meta: DocMeta,
}

impl Default for ExportOpts {
    fn default() -> Self {
        ExportOpts {
            max_depth: None,
            base_url: None,
            math: MathMode::Typst,
            flavor: Flavor::Gfm,
            citations: CiteStyle::Text,
            front_matter: true,
            fragment: false,
            code: CodeStyle::Verbatim,
            bib: BibStyle::Natbib,
            bib_name: "references".into(),
            documentclass: "article".into(),
            preamble: None,
            asset_dir: "assets".into(),
            set: None,
            heading_shift: 0,
            meta: DocMeta::default(),
        }
    }
}

/// Bytes of a store asset by hash.
pub type AssetBytesFn<'a> = dyn Fn(&Hash) -> Option<Vec<u8>> + 'a;
/// SVG bytes to PDF bytes.
pub type SvgToPdfFn<'a> = dyn Fn(&[u8]) -> Option<Vec<u8>> + 'a;

/// Services beyond the render context, all optional.
#[derive(Default, Clone, Copy)]
pub struct Env<'a> {
    /// Bytes of a store asset (images, PDFs) by hash.
    pub asset_bytes: Option<&'a AssetBytesFn<'a>>,
    /// Convert an SVG to PDF (LaTeX `\includegraphics` of SVG islands and
    /// images). Without it, SVGs use `\includesvg` (the `svg` package).
    pub svg_to_pdf: Option<&'a SvgToPdfFn<'a>>,
}

/// A printed document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Exported {
    pub text: String,
    /// Supporting files by path relative to the output (assets, extern
    /// outputs), deterministic order.
    pub files: BTreeMap<String, Vec<u8>>,
    /// Citation keys, in order of first citation.
    pub cited: Vec<EntryId>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Print an entry's page as Markdown.
pub fn print_markdown(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &ExportOpts, env: Env<'_>) -> Exported {
    markdown::print(page, id, ctx, opts, env)
}

/// Print an entry's page as LaTeX.
pub fn print_latex(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &ExportOpts, env: Env<'_>) -> Exported {
    latex::print(page, id, ctx, opts, env)
}

/// Print in the given format.
pub fn print(
    format: Format,
    page: &Content,
    id: &EntryId,
    ctx: &dyn RenderCtx,
    opts: &ExportOpts,
    env: Env<'_>,
) -> Exported {
    match format {
        Format::Markdown => print_markdown(page, id, ctx, opts, env),
        Format::Latex => print_latex(page, id, ctx, opts, env),
    }
}
