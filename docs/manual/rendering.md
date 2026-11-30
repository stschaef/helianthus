# Rendering and themes

Layouts return content, never HTML strings. In the second elaboration pass
the evaluator applies the entry's kind layout and produces a page tree in
which transclusions are still nodes. A backend then expands transclusions
with the children's trees, shifts headings, collects footnotes, and prints
HTML (this page) or typst for PDF ([PDF export](pdf.md)). Printing content
as HTML is defined once for every element and can be overridden per element
type with `show` rules in layouts.

## Page assembly

The kind's layout decides what a page contains and in what order: header,
metadata, table of contents, body, transclusions, reference list, backlinks,
related entries, query tables. The compiler supplies the pieces as values
(the `entry` record, `helia.backlinks`, `helia.references`,
`helia.query`); none of them appears unless a layout asks for it. See
[Kinds](kinds.md#page-furniture) for the base layout and how to reuse it.

A layout can branch on `helia.target` (`"html"` or `"pdf"`) to omit or
replace web-only pieces; the base layout drops its table of contents, backlinks and
related entries in PDF.

### Groups and spans

Layouts build furniture with two functions that produce semantic containers:

```typst
helia.group("backlinks", {
  [== Backlinks]
  list(..project.backlinks().map(id => helia.link(id)))
})
helia.span("tag", [automata], tag: "automata")
```

| | HTML | PDF |
|---|---|---|
| `helia.group(role, body, ..attrs)` | `<div class="helia-ROLE">`; the roles `header`, `nav`, `aside`, `footer`, `section`, `main`, `article` print as those elements | the body |
| `helia.span(role, body, ..attrs)` | `<span class="helia-ROLE">` | the body |
| attributes | `id`, `title`, `href` (safe URLs) pass through; `class` adds classes; any other `key` becomes `data-key` | ignored |

Unlike `helia.html`, groups and spans are allowed under every profile.

## Transclusion

`helia.transclude(id)` (or `#include "id"`) inserts the child's content with
its heading levels shifted by the parent's depth, numbered as configured. The
child's own page layout is not applied; its kind's `transcluded` variant is,
when it has one. The backend prints the child's title as a collapsible
heading (`<details>`/`<summary>`) followed by its body; `expanded: false`
renders it collapsed, `title: none` omits the title, `level:` fixes its
heading level, and `numbered: false` omits its number. Transclusion depth is
unlimited; a cycle is an error (`E-TRANSCLUDE-CYCLE`) rendered as an error
block. Children not written under the current profile are omitted.

Theorem-like base kinds make transclusions read like a paper: the number and
the kind label precede the title ("Theorem 3.2. Kleene").

## Table of contents

The host derives each entry's table of contents from the `heading` and
`transclude` relations, recursively (a transcluded entry contributes its title
and its own headings), and hands it to the layout as `entry.toc`. It needs no
rendering, which is what lets the layout run before the backend.

Each item carries an `anchor`: the HTML id the backend prints for it on this
entry's page — the label for the page's own labelled headings,
`entry:label` for a labelled heading inside a transcluded entry, and the
entry ID for a transclusion (printed on the title of that entry's first
transclusion on the page). A contents list links to `#anchor`, so following
it stays on the page; `base/theme/runtime.js` unfolds the collapsed sections
around the target. The base layout shows the contents as a folded
"Contents" box above the body, only when the entry has at least three items
(`toc: true` in `#helia.meta` forces it, `toc: false` hides it). Where the
window leaves room in the left margin beside the article, the base runtime
docks the box there instead, open, as a sidebar that stays in view while the
page scrolls (class `helia-toc-docked`). It is sized to the margin: the
margin's width less a 3rem gap to the article and 1rem to the window's
edge, at most 16rem; under 10rem it does not dock and is the folded box
again.

## Backlinks and related entries

Backlinks come from the derived `backlink` relation (links and citations):
`helia.backlinks(id)` returns the IDs, sorted. Related entries come from
`related` (shared tag or a link either way). Showing either on a page is the
layout's choice, not the compiler's. Because `backlink` is keyed by target,
adding a link from A to B re-renders B's page and nothing else.

## Theme

The base library ships one CSS file (`base/theme/theme.css`) using custom
properties for every color, with light values by default, dark values under
`prefers-color-scheme: dark` (there is no toggle: the site follows the
system setting), and a `data-theme="light"`/`"dark"` override on `<html>` for
layouts that want to pin one. Math and highlighted code are class-based,
so the theme applies to them and switching themes needs no rebuild.

A project restyles by overriding tokens in its own CSS file, listed in
configuration after the base theme; it never rebuilds the compiler:

```toml
[theme]
css = ["theme/overrides.css"]
```

```css
:root { --helia-accent: #7a3e9d; }
```

Class names for layouts' groups are `helia-<role>`; transclusions are
`helia-transclusion`; math `helia-math` (plus `helia-mathml` when it holds a
`<math>` element); pending and failed externs `helia-pending`
and `helia-error`; widget mounts carry `data-widget` and `data-props`.

## Math

`$...$` math is compiled by the embedded typst. On site pages each formula
becomes MathML by default (`[math] html = "mathml"`): typst's HTML export
writes a `<math>` element, which the page shows as text in the browser's
math layout. It is selectable and copyable, screen readers read it, it
scales with the page font and it takes the theme's text colour (light and
dark), and it is much smaller than SVG. The theme ships typst's equation
CSS and New Computer Modern Math, typst's math font, as
`helia/NewCMMath-Regular.otf` (GUST Font License), so formulas look like the
PDF; the browser downloads the font only for pages with math.

A formula is written as typst's SVG instead (the same themable SVG as with
`html = "svg"`) when MathML cannot express it:

- typst's HTML export warns about it (it drops `cancel`, `overline`,
  `underline`, skewed fractions and layout elements such as `place`,
  `rotate`, `rect` or `line`), fails on it, or produces HTML other than
  MathML inside the formula (`box`, `link`, `underline`, `highlight`,
  images and other embedded content);
- the formula names styling that the HTML export drops without a warning:
  `text`, `fill`, `stroke`, `highlight` or a colour (`rgb`, `luma`, `cmyk`,
  `oklab`, `oklch`, `color`). Only the formula's own source is checked, so a
  macro defined elsewhere that colours its output loses the colour; use
  `[math] html = "svg"` for such a project.

Errors are reported from the SVG compilation, exactly as with `html =
"svg"`. PDF export, the editor preview and scenes always use typst's layout.
Browsers lay out MathML themselves, so spacing can differ slightly from
typst's (tall stretchy delimiters in particular are set a little wider).

## Client-side script

Limited to what widgets and the theme request. No framework is required.
The base theme's script (`base/theme/runtime.js`) handles collapsible
transclusions and copy buttons only; widget bundles are included only on
pages that use them.

## Output

`helia build` writes, into the profile's output directory:

- one HTML file per entry, at `/<id>.html` (or `/<id>/` with
  `[build] pretty-urls = true`);
- a JSON sidecar per entry with its facts;
- a global `graph.json` and `facts.json`;
- assets, copied to `assets/<hash>.<ext>`;
- the files of the `[project] static` directories, verbatim, at their
  relative paths;
- widget bundles;
- optionally a feed (`[build] feed = true`): the 50 newest dated entries the
  profile writes (unlisted ones left out), each with its rendered body (math
  as MathML) and absolute links, as an [Atom](https://www.rfc-editor.org/rfc/rfc4287)
  feed (`feed.xml`) and the same entries as a [JSON Feed](https://jsonfeed.org/version/1.1)
  (`feed.json`); pages link both with `<link rel="alternate">`, Atom first. With
  `[build] feed-digest = true` an item is a weekly reflection
  (`helia new --kind weekly`) followed by the entries it covers;
- the site search index under `search/`, with `helia/search.js` and
  `helia/search.css` ([Site search](#site-search)).

## Site search

Every page carries a search palette (header button, `/` or Ctrl/Cmd-K;
arrow keys move, Enter opens, Esc closes). It needs no server: the index is
a set of static scripts under `search/` that the palette loads on first use,
so it works offline and over `file://`.

- **What is indexed**: one document per page the profile publishes (a
  public index never contains a private entry): title, headings, tags,
  kind, authors, date, ID, and the body text before the kind's layout (no
  backlinks or rail; transcluded children are their own documents).
  `[search] exclude-kinds` and `exclude-tags` leave entries out
  ([Configuration](configuration.md#search)).
- **Queries**: all words must match; the last word also matches as a
  prefix while typing. `tag:V`, `kind:V` and `author:V` filter (prefix
  match). Title matches outrank headings, then tags/authors/ID, then body;
  ties go to the newer entry.
- **Results** show the title, kind and tag chips, and a snippet with the
  matches highlighted; they link to the first matching heading.
- **Size**: small projects get a single term shard; larger ones (over 6000
  postings) are split by the first two letters of each term, and a query
  loads only the manifest, the shards of its words and the document
  bundles holding displayed results (on the 700-entry synthetic project, a
  first search loads 30 to 62 KB of its 960 KB index). Documents are packed
  into at most 512 bundles by a hash of their ID, so the number of files
  does not grow with the number of entries.
- **Incremental**: the build keeps the index per profile; a prose edit
  re-extracts one document and rewrites only the shards of changed terms,
  that document's bundle and the manifest.

`helia search` and the daemon method `search.run` use the same index and
ranking ([CLI](cli.md)). The format and ranking are specified in
`crates/helia-search/README.md`.

## Visibility

`visibility` is a field of the base kind: `"private"`, `"draft"`,
`"public"` or a level the project declares
([`[visibilities.NAME]`](configuration.md#visibilitiesname)), defaulting to
`[project] default-visibility`. Build profiles
select which visibilities are written; links to entries a profile does not
write render as plain text, and transclusions of them are omitted:

```toml
[profiles.public]
visibilities = ["public"]
output = "output/public"
allow-html = false
```

## Diagnostics

Every diagnostic carries the entry ID, a source span, a severity and a stable
code. They are printed in a human format, as JSON for editors
(`helia check --json`), and streamed by the daemon. `helia check` exits nonzero on
errors and, with `--strict`, on warnings.

| Severity | Examples |
|---|---|
| error | dangling link (`E-DANGLING-LINK`), unresolved label (`E-UNRESOLVED-LABEL`), unknown kind (`E-UNKNOWN-KIND`), schema violation (`E-SCHEMA`), transclusion cycle (`E-TRANSCLUDE-CYCLE`), unsupported construct (`E-UNSUPPORTED`), raw HTML under a profile that refuses it (`E-HTML-DISALLOWED`) |
| warning | unknown metadata field (`W-UNKNOWN-FIELD`), unused import (`W-UNUSED-IMPORT`), empty query result in a layout that expects rows (`W-EMPTY-QUERY`), stale capture (`W-STALE-CAPTURE`), dated entries waiting for a weekly reflection under `[build] feed-digest` (`W-FEED-REFLECTION`) |

A failed extern is a diagnostic on the calling entry; the page still renders,
with an error placeholder, except under `helia check`.
