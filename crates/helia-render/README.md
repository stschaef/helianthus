# helia-render

Content tree to HTML for the Helianthus compiler (see
[Rendering](../../docs/manual/rendering.md)).
This crate never evaluates. It takes a page `Content` tree (the layout has
already been applied by `helia-elab`, and transclusions are still nodes) plus a
`RenderCtx`, and prints HTML. It also owns the base theme in `base/theme/`
(`theme.css`, `runtime.js`).

## API

```rust
pub struct RenderOpts { pub max_depth: Option<u32>, pub numbering: bool, pub footnotes: bool, pub collapsible: bool } // Default: None, true, true, true
pub struct RenderedPage {
    pub body_html: String,
    pub diagnostics: Vec<Diagnostic>,     // E-TRANSCLUDE-CYCLE, E-HTML-DISALLOWED
    pub widgets: BTreeSet<Symbol>,        // widgets mounted on the page
    pub has_math: bool,
    pub pending: Vec<ExternRequest>,      // islands + math still pending (dedup by key, document order)
}
pub fn render_page(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &RenderOpts) -> RenderedPage;
pub fn render_body(content: &Content, ctx: &dyn RenderCtx) -> String;          // no expansion, no footnote collection
pub fn render_fragment(content: &Content, ctx: &dyn RenderCtx, opts: &RenderOpts) -> RenderedPage; // same, with metadata
pub struct DocHead { pub title, pub lang, pub css, pub scripts, pub base_url, pub meta }
pub fn render_document(head: &DocHead, body_html: &str) -> String;             // <!DOCTYPE html> shell
pub fn sanitize_html(s: &str) -> String;
pub fn sanitize_svg(s: &str) -> String;
pub fn url_is_safe(url: &str, data_image: bool) -> bool;
pub const THEME_CSS: &str;     // include_str!("base/theme/theme.css")
pub const RUNTIME_JS: &str;    // include_str!("base/theme/runtime.js")
pub const THEME_INIT_JS: &str; // inlined in <head> by render_document
```

`render_page` = `helia_core::expand::expand` (transclusions, heading shift,
cycles) + `helia_core::expand::collect_footnotes` + print + footnote section.
Output is deterministic: equal input gives byte-identical HTML.

`render_document` emits, in order: `<meta charset>`, viewport,
`color-scheme`, `<title>`, `<base>`, `meta` pairs (`og:*` names use
`property=`), stylesheets, the inline theme-init script (applies the stored
theme before first paint), then scripts (`defer`; URLs ending in `.mjs` load
as `type="module"`). `lang` defaults to `en`.

## HTML conventions

All attribute values and text are escaped. Classes are the styling contract
with `base/theme/theme.css`; layouts can rely on everything below.

### Headings

The page title belongs to the layout and is `<h1>`. An entry heading of
(absolute, post-shift) level *n* prints as `<h{n+1} class="helia-heading">`.
Beyond `h6` it stays `<h6>` with `aria-level="{n+1}"`. With
`RenderOpts::numbering` and a heading `numbering` pattern (typst style:
`1.1`, `1.a`, `I.`, `(i)`), the number comes first:
`<span class="helia-number">1.2</span> `. Headings and numbered transclusions
share one hierarchical counter keyed by absolute level.

### Collapsible sections and code blocks

With `RenderOpts::collapsible` (the default), a heading and the blocks after
it, up to the next heading of the same or a higher level, print as one
collapsible section, nested by level (transclusions stay inside the section
they appear in):

```html
<section class="helia-heading-section" data-level="1">
  <details open>
    <summary class="helia-heading-summary"><h2 class="helia-heading" id="intro">…</h2></summary>
    <div class="helia-heading-body">…</div>
  </details>
</section>
```

The heading element (with its id and number) stays inside the summary, as
in transclusion titles. Headings do not form sections inside groups with
role `header` or `nav`, or with the attribute `sections: "false"` (so a
page title in the layout's header stays a plain heading).

Raw blocks print as collapsible code blocks, open by default, with a
summary naming the language and the line count:

```html
<details class="helia-code" open [id]>
  <summary class="helia-code-summary"><span class="helia-code-lang">python</span> · <span class="helia-code-lines">2 lines</span></summary>
  <pre class="helia-raw"><code class="language-python">…</code></pre>
</details>
```

With `collapsible: false` both print as before (plain headings, bare `<pre>`).

### Labels and ids

`Block::Labelled { label, body }` puts `id` on the body's outer element.
Inside a transclusion of entry `X`, ids and label references are scoped:
`id="X:label"`, `href="#X:label"`. On the page's own entry they are bare
(`id="label"`). Entry links with a label point at `url#label` on the target's
own page. Whitespace in ids becomes `-`. A label on an already-labelled
block wraps it in `<div class="helia-anchor" id=..>`.

### Transclusions

```html
<section class="helia-transclusion" data-entry="ID" data-depth="1">
  <details open>                                   <!-- no `open` when expanded: false -->
    <summary class="helia-transclusion-summary">
      <h2 class="helia-transclusion-title">           <!-- h{depth+1}, aria-level past h6 -->
        <span class="helia-number">1.2</span>         <!-- when numbering && numbered -->
        <span class="helia-title">Title</span>        <!-- links inside are flattened to spans -->
        <a class="helia-slug" href="/ID.html">ID</a>  <!-- omitted when entry_url is None -->
      </h2>
    </summary>
    <div class="helia-transclusion-body">…</div>
  </details>
</section>
```

When the transcluded body is a single `env` group (base theorem-like kinds),
its `label` attribute and the number (unless the group has
`numbered: "false"`, in which case no number is consumed) come first:
`<span class="helia-env-label">Theorem 1.2.</span> <span class="helia-title">…`.

With `title: none` the `<details>`/`<summary>` are omitted and the body is
printed directly inside the section (and no number is consumed). Cycles are
reported by `helia_core::expand` and printed as a block error. An unexpanded
`Block::Transclude` (in `render_body`) prints
`<div class="helia-transclude helia-pending" data-entry="ID">` with an entry link.

### Blocks

| Element | HTML |
|---|---|
| Paragraph | `<p>` |
| List | `<ul>` (`data-marker` when a custom marker is set), `<li>`; tight single-paragraph items are unwrapped (a labelled one as `<span class="helia-anchor" id>`) |
| Enum | `<ol start type>`, `<li value>` for explicit numbers |
| Terms | `<dl class="helia-terms"><dt>…</dt><dd>…</dd></dl>` |
| Quote | `<blockquote>` (a single-paragraph body is printed without `<p>`, as typst does); with attribution `<figure class="helia-quote"><blockquote>…</blockquote><figcaption class="helia-attribution">— …</figcaption></figure>` |
| Raw | `<pre class="helia-raw"><code class="language-X">` + `ctx.highlight(lang, text)` (helia-highlight emits `<span class="hl-…">`); no lang: escaped text in `<code>`; wrapped in `<details class="helia-code">` (see above) |
| Math (display) | `<div class="helia-math helia-math-display" role="math" aria-label="src">` + SVG |
| Figure | `<figure class="helia-figure" data-kind>` … `<figcaption>`; with `RenderOpts::numbering`, figures are counted per kind (explicit `kind`, else `table`/`raw`/`image` from the body) and the caption starts `<span class="helia-figure-number">Figure 1</span>: ` (`Table`, `Listing`, or the capitalized custom kind) |
| Table | `<div class="helia-table"><table><thead><tr><th scope="col">…<tbody>…`; a cell that is a `Group("table-cell")` prints its `colspan`/`rowspan` attributes on the `<td>`/`<th>` |
| Island | see below |
| Widget | `<div class="helia-widget" data-widget="NAME" data-props="JSON">slot</div>` |
| Html | the element itself, filtered (see Sanitization) |
| Pdf | `<div class="helia-pdf"><object type="application/pdf" data="URL#page=N" aria-label><a href>name</a></object></div>` |
| Image | `<div class="helia-image"><img src alt loading="lazy"></div>` (`alt=""` only when none was given) |
| FootnoteDef | `<div class="helia-footnote" id="fn-N" role="doc-footnote"><a class="helia-footnote-back" href="#fnref-N">N</a> <div class="helia-footnote-body">…</div></div>` |
| Group | see below |
| Rule | `<hr>` |
| Error | `<div class="helia-error" data-code="E-…"><span class="helia-error-code">E-…</span> message</div>` |

`render_page` appends collected footnotes as
`<section class="helia-footnotes" aria-label="Footnotes">…</section>`.

### Inlines

| Element | HTML |
|---|---|
| Emph / Strong | `<em>` / `<strong>` |
| RawSpan | `<code class="helia-raw-inline language-X">` (highlighted when a lang is set); newlines become `<br>` |
| Link | `<a class="helia-link helia-external" href>` (`helia-external` for http(s)); unsafe URL: `<span class="helia-link helia-unsafe">`; empty body shows the URL |
| EntryLink | `<a class="helia-entry-link" href="URL[#label]" data-entry="ID">`; body `None` → `ctx.entry_title(id)` → the id; `entry_url` `None` → `<span class="helia-entry-link helia-unavailable" data-entry>` |
| LabelRef | `<a class="helia-label-ref" href="#label">`: for a numbered heading or figure, typst's text (supplement, no-break space, number: "Section 1.2", "Figure 3", or the explicit supplement followed by the number); otherwise the supplement or the label text. Resolved after the whole page is printed, so a reference may precede its target |
| Cite | `<cite class="helia-cite" data-entry="KEY"><a href>rendered</a></cite>`; fallback text `[KEY]` / `[KEY, supplement]` |
| Math | `<span class="helia-math helia-math-inline" role="math" aria-label="src">` + SVG |
| Island | inline variant of the block form (`<span>`) |
| Widget | `<span class="helia-widget" data-widget data-props>` |
| Footnote (uncollected) | `<span class="helia-footnote-inline">` |
| FootnoteRef | `<sup class="helia-footnote-ref" id="fnref-N"><a href="#fn-N" role="doc-noteref">N</a></sup>` |
| Image | `<img class="helia-image" src alt loading="lazy">` |
| Span | `<span class="helia-ROLE">` (attrs as for groups) |
| Break | `<br>` |
| Error | `<span class="helia-error" data-code>` |

Links never nest: inside any link (and inside transclusion titles) nested
links, entry links, citations, label refs and footnote refs print as spans.

### Groups (page furniture for layouts)

`Block::Group { role, attrs, body }`:

- role `header`, `nav`, `aside`, `footer`, `section`, `main`, `article` →
  that element; any other role → `<div>`. `Inline::Span` → `<span>`.
- class is `helia-{role}` (non `[A-Za-z0-9_-]` characters become `-`), plus
  the `class` attribute's value if given.
- `id`, `title`, `href` (only safe URLs) pass through; every other attribute
  becomes `data-{name}` (name lowercased, restricted to `[a-z0-9._-]`).
- inline body content is printed directly (no `<p>`); block content as blocks.
- `collapsible` (any value but `false`/`no`/`0`/empty) on a group with block
  content prints it as a disclosure:
  `<div class="helia-ROLE helia-collapsible"><details open><summary class="helia-group-summary">…</summary><div class="helia-group-body">…</div></details></div>`.
  The summary is the `summary` attribute (as `<span class="helia-group-title">`),
  else the body's leading heading (moved into the summary), else the
  `title` attribute, else the role name capitalized. `open: "false"` starts it
  closed. `collapsible`, `open`, `summary` and `sections` are not printed as
  `data-` attributes.

Roles the theme styles for layouts: `helia-page` (the centered text column), `helia-main`,
`helia-rail` (legacy aside, stacked after the article), `helia-identity`, `helia-header`, `helia-site`, `helia-taxon`,
`helia-meta` (children `li` or `.helia-meta-item` are dot-separated), `helia-tags`,
`helia-tag`, `helia-slug`, `helia-id`, `helia-doi`, `helia-orcid`, `helia-nav`, `helia-toc`,
`helia-backlinks`, `helia-related`, `helia-references`, `helia-definitions` (with `helia-def`, `helia-def-head`,
`helia-def-name`, `helia-def-kind`, `helia-def-signature`), `helia-context`, `helia-footer`,
`helia-section`. `helia-toc` is a compact folded "Contents" box whose links are
in-page `#anchor`s. A transclusion's title carries `id="ENTRY"` (the first
transclusion of that entry on the page; on the `<section>` when untitled),
the anchor tables of contents link to. The document shell's top bar is
`nav.helia-topbar` > `a.helia-home` (text `[theme] site-name`, else "⌂ Home")
and `ul.helia-nav-links` (`[theme] nav`), current page marked `aria-current`.
`h2` headings inside `helia-toc`/`helia-backlinks`/`helia-related`/
`helia-references`/`helia-rail` are styled as small section titles.

### Math and islands

Math builds `ExternRequest::typst_math_mathml(src, block)` when
`ctx.math_mathml()` (helia-build: HTML target and `[math] html = "mathml"`,
the default), else `ExternRequest::typst_math(src, block)`, and asks
`ctx.extern_result`:

- MathML result (trusted HTML starting with `<math`) → `<span|div
  class="helia-math helia-math-inline|helia-math-display helia-mathml">`
  around the `<math>` element (no `role`/`aria-label`: MathML is accessible
  itself).
- SVG/HTML result → inlined with `role="math"` and the source as
  `aria-label` (the typst-math spec is `trusted`; untrusted specs are
  sanitized). Black `fill`/`stroke` follow `currentColor`.
- pending → `<span|div class="helia-math helia-math-inline|helia-math-display helia-pending"><code>src</code>` and the request is added to `pending`.
- error → `… helia-error" data-code="E-TYPST" title="message"><code>src</code>`.

Islands (`Block::Island` / `Inline::Island`), wrapper `<div>` (block) or
`<span>` (inline) with `class="helia-island helia-KIND" data-extern="NAME"`:

| Result | KIND | Body |
|---|---|---|
| Svg | `helia-svg` | SVG, sanitized unless `spec.trusted` |
| Html | `helia-html` | HTML, sanitized unless `spec.trusted` |
| Text | `helia-text` | escaped text (block form is `<pre>`) |
| Json | `helia-json` | pretty JSON in `<code class="language-json">` (block form is `<pre>`) |
| Png | `helia-png` | `<img src="data:image/png;base64,…" alt="NAME">` |
| Asset | `helia-asset` | `<img>` for `image/*`, else `<a href>name</a>` |
| pending | `helia-pending` | `rendering NAME…`, plus `data-key="HEX"`; recorded in `pending` |
| error | `helia-error` | `data-code="E-EXTERN"`, extern name and message |

In dark mode the theme inverts SVG/PNG islands (typical black-on-white
diagrams); add class `helia-no-invert` to opt out. Typst islands
(`svg.helia-typst-svg`, from `@base/typst`) are never inverted: their black is
`currentColor`, so they follow the theme directly.

### Widgets

`<div|span class="helia-widget" data-widget="NAME" data-props="JSON">` with
the slot rendered inside. `data-props` is `Value::to_json()`, escaped as a
normal attribute. Names are collected in `RenderedPage::widgets`.

### Syntax highlighting

`helia-highlight` output is inserted verbatim inside `<code>`. The theme styles
syntect-style scope-atom classes with prefix `hl-`: `hl-comment`,
`hl-keyword`, `hl-storage`, `hl-string`, `hl-char`, `hl-escape`,
`hl-constant`, `hl-numeric`/`hl-number`, `hl-function`, `hl-type`,
`hl-class`, `hl-struct`, `hl-enum`, `hl-interface`, `hl-trait`,
`hl-variable`, `hl-parameter`, `hl-operator`, `hl-punctuation`, `hl-tag`,
`hl-attribute-name`/`hl-attribute`, `hl-support`, `hl-module`,
`hl-namespace`, `hl-constructor`, `hl-postulate`, `hl-primitive`,
`hl-invalid`, and `hl-markup` with `hl-heading`/`hl-bold`/`hl-italic`/
`hl-inserted`/`hl-deleted`. Colors are tokens `--hl-*`.

## Sanitization

- `sanitize_html` (ammonia): an allowlist of text-level and structural tags
  (no forms, media, iframes, SVG or MathML), attributes `class`, `id`,
  `title`, `lang`, `dir`, `role`, `data-*`, `aria-*` plus per-tag ones
  (`href`, `src`, `alt`, `colspan`, …); URL schemes `http`, `https`,
  `mailto` and relative; no `style`, no `on*`, no `url(..)` values; links get
  `rel="noopener noreferrer"`. `<script>`, `<style>`, `<iframe>`,
  `<template>`, `<noscript>`, … are dropped with their content.
- `sanitize_svg` (ammonia with an SVG allowlist): shapes, text, gradients,
  clip paths, masks, markers, basic filters, `<use>`, `<image>`; presentation
  attributes only; `href`/`xlink:href` must be `#fragment` (plus
  `data:image/{png,jpeg,gif,webp}` on `<image>`); `url(..)` values must be
  `url(#…)`; `<script>`, `<style>`, `<foreignObject>`, animation elements
  (`animate`, `set`, …) are dropped with their content; `<?xml?>`/doctype
  prologs are stripped.
- `helia.html` elements (`Block::Html`, `Inline::Html`): when
  `ctx.allow_html()` is false, only the body is printed and an
  `E-HTML-DISALLOWED` error is reported. Otherwise the tag must be in the
  HTML allowlist (phrasing tags only in inline position); unknown tags print
  their body with an `E-HTML-DISALLOWED` warning. Attributes are filtered by
  the same allowlist and URL check. The body is printed by the renderer, so
  it is escaped like any other content.

## Theme

`base/theme/theme.css`: tokens `--helia-*` (colors, fonts, measure, radius) and
`--hl-*` (highlighting) on `:root`; dark values under
`@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) }`
and `:root[data-theme="dark"]`. A project overrides tokens in its own
stylesheet listed after the base one.

`base/theme/runtime.js` (no framework; there is no theme toggle, the colour
scheme follows `prefers-color-scheme`): opens collapsed transclusions, sections and groups containing the URL
fragment target; Alt-click on a transclusion, section, group or code summary
opens/closes it with all nested ones of the same sort.
Collapsing itself is native `<details>` and works without JavaScript.

`base/theme/search.js` and `search.css` (site search, `crates/helia-search`;
helia-build adds them to every page's `DocHead` unless `[search] enabled =
false`): a `button.helia-search-button` (reused if the layout has one, else
inserted in `.helia-header`, else floating), `/` and
Ctrl/Cmd-K open an accessible palette (`.helia-search-backdrop` >
`.helia-search-dialog[role=dialog][aria-modal]` with `.helia-search-input`
(combobox), `.helia-search-results` (listbox of `.helia-search-result` options,
`.helia-active` on the selected one), chips `.helia-search-chip`/`.helia-search-kind`/
`.helia-search-tag`, `.helia-search-section`, `.helia-search-snippet` with
`mark.helia-search-mark`). All colors are `--helia-*` tokens.

## Running alone

```sh
export CARGO_TARGET_DIR=target/track-c
cargo test -p helia-render                  # snapshots in tests/snapshots/
cargo clippy -p helia-render --all-targets -- -D warnings
cargo doc -p helia-render --no-deps
INSTA_UPDATE=always cargo test -p helia-render   # accept snapshot changes (review the diff!)
```

Tests: `tests/elements.rs` (one snapshot of every element, totality over all
`Block`/`Inline` variants, determinism, theme coverage of emitted classes),
`tests/transclusion.rs` (depth, heading shift, numbering, collapsed, titles,
max depth, cycles, hidden children, label scoping), `tests/sanitize.rs`
(hostile HTML/SVG corpus, trusted pass-through), `tests/validity.rs`
(html5ever parse with exact errors over full documents, accessibility smoke:
hierarchical headings, `alt` on images, text on links, `lang`),
`tests/numbering_refs.rs` (figure numbers, references to numbered targets,
table spans, tight labelled items). End-to-end parity with typst's HTML
export lives in `helia-elab/tests/markup_parity.rs`.

## External content (helia-external)

`src/external.rs` prints three group/span roles specially: `ext-html`
(attribute `html`, printed through `sanitize_html_ext`, the HTML
allowlist plus MathML presentation markup, inside `.helia-ext-html`; the body
is the text fallback other backends print), `ext-svg` (attribute `svg`,
through `sanitize_svg`) and `ext-style` (attributes `source`, `css`: a
`<style data-helia-ext=SOURCE>` printed once per page). Everything else a
source produces is ordinary content (`ext`, `ext-link`, `ext-wrap`, ...
groups with `helia-ext-*` classes, styled by `theme.css`).
