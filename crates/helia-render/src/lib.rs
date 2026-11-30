//! Content tree to HTML for the Helianthus compiler.
//!
//! This crate never evaluates. It receives a page [`Content`] tree (layout
//! already applied by `helia-elab`, transclusions still nodes) and a
//! [`RenderCtx`] supplying children's trees, highlighting, asset and entry
//! URLs, and extern results, and prints HTML:
//!
//! - [`render_page`]: expand transclusions ([`helia_core::expand::expand`]),
//!   collect footnotes, print the body, report widgets, math and pending
//!   externs.
//! - [`render_body`] / [`render_fragment`]: print without expansion (previews).
//! - [`render_document`]: the `<!doctype html>` page shell.
//! - [`sanitize_html`] / [`sanitize_svg`]: allowlist sanitizers for untrusted
//!   extern output and `helia.html`.
//! - [`THEME_CSS`] / [`RUNTIME_JS`]: the base theme shipped in `base/theme/`.
//!
//! The printer is total over every [`helia_core::Block`] and
//! [`helia_core::Inline`] variant and deterministic: equal inputs give
//! byte-identical output. Class and element conventions are documented in
//! the crate README (`crates/helia-render/README.md`).

use std::collections::BTreeSet;

use helia_core::expand::{self, ExpandOpts};
use helia_core::{Content, Diagnostic, EntryId, ExternRequest, RenderCtx, Symbol};

mod document;
mod escape;
mod external;
mod numbering;
mod print;
mod sanitize;

pub use document::{DocHead, NavLink, render_document};
pub use escape::url_is_safe;
pub use external::sanitize_html_ext;
pub use sanitize::{sanitize_html, sanitize_svg};

/// The base theme stylesheet (`base/theme/theme.css`).
pub const THEME_CSS: &str = include_str!("../../../base/theme/theme.css");

/// The base theme runtime script (`base/theme/runtime.js`): collapsible
/// transclusions and the theme toggle.
pub const RUNTIME_JS: &str = include_str!("../../../base/theme/runtime.js");

/// Options for [`render_page`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderOpts {
    /// Maximum transclusion depth (`Some(1)`: children but no grandchildren;
    /// `None`: unlimited).
    pub max_depth: Option<u32>,
    /// Print section numbers for numbered transclusions and for headings
    /// that carry a numbering pattern.
    pub numbering: bool,
    /// Append collected footnotes as a `<section class="helia-footnotes">`.
    pub footnotes: bool,
    /// Print headings with their bodies as collapsible sections
    /// (`<section class="helia-heading-section"><details open>`) and raw blocks
    /// as collapsible code blocks (`<details class="helia-code" open>`).
    /// Groups with a `collapsible` attribute are collapsible either way.
    pub collapsible: bool,
}

impl Default for RenderOpts {
    fn default() -> Self {
        Self { max_depth: None, numbering: true, footnotes: true, collapsible: true }
    }
}

/// The result of printing a page body.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RenderedPage {
    /// Inner HTML of the page body (no `<html>`/`<body>`; see
    /// [`render_document`]).
    pub body_html: String,
    /// Diagnostics from expansion (`E-TRANSCLUDE-CYCLE`) and printing
    /// (`E-HTML-DISALLOWED`).
    pub diagnostics: Vec<Diagnostic>,
    /// Widgets mounted on the page (their bundles must be included).
    pub widgets: BTreeSet<Symbol>,
    /// Whether the page contains math (inline or display).
    pub has_math: bool,
    /// Extern requests (islands and math) whose results were still pending;
    /// each rendered as a placeholder. Deduplicated by key, in document order.
    pub pending: Vec<ExternRequest>,
}

/// Render an entry's page body: expand transclusions, collect footnotes and
/// print. `id` is the entry being rendered (for cycle detection).
pub fn render_page(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &RenderOpts) -> RenderedPage {
    let (mut expanded, mut diagnostics) = expand::expand(page, id, ctx, &ExpandOpts { max_depth: opts.max_depth });
    let defs = expand::collect_footnotes(&mut expanded);
    let mut p = print::Printer::new(ctx, opts.numbering, opts.collapsible);
    p.content_blocks(&expanded);
    if opts.footnotes && !defs.is_empty() {
        p.out.push_str("<section class=\"helia-footnotes\" aria-label=\"Footnotes\">\n");
        for d in &defs {
            p.block(d, None);
        }
        p.out.push_str("</section>\n");
    }
    p.resolve_refs();
    diagnostics.append(&mut p.diags);
    RenderedPage { body_html: p.out, diagnostics, widgets: p.widgets, has_math: p.has_math, pending: p.pending }
}

/// Print content as HTML without transclusion expansion or footnote
/// collection (previews, fragments, layout pieces). Diagnostics are dropped;
/// use [`render_fragment`] to keep them.
pub fn render_body(content: &Content, ctx: &dyn RenderCtx) -> String {
    render_fragment(content, ctx, &RenderOpts::default()).body_html
}

/// Like [`render_body`], returning diagnostics, widgets, math and pending
/// externs as well.
pub fn render_fragment(content: &Content, ctx: &dyn RenderCtx, opts: &RenderOpts) -> RenderedPage {
    let mut p = print::Printer::new(ctx, opts.numbering, opts.collapsible);
    p.content_blocks(content);
    p.resolve_refs();
    RenderedPage {
        body_html: p.out,
        diagnostics: p.diags,
        widgets: p.widgets,
        has_math: p.has_math,
        pending: p.pending,
    }
}
