# Language

An entry is a typst file. It is parsed by typst's own parser and evaluated by
helia's evaluator, which implements typst's semantics for a subset of the
language and adds the `helia` namespace. This page says what is supported,
where helia deliberately differs from typst, and what helia adds.

## Syntax

The parser is typst's `typst-syntax` crate, unmodified, so every typst
construct parses and editor tooling for typst works on entries unchanged.
Constructs outside the supported subset are rejected at elaboration with an
`E-UNSUPPORTED` diagnostic that names the construct.

Supported syntax:

- markup mode; code mode with `#`; content blocks `[...]`; math `$...$`
- `#let`, `#if`, `#for`, `#while`, closures, `#import`, `#include`
- `#show` and `#set`, restricted (below)
- labels `<name>` and references `@name`
- raw blocks with language tags; headings; lists (`-`), enumerations (`+`,
  `1.`); term lists (`/ Term: description`); emphasis `_x_`; strong `*x*`;
  links; footnotes; line breaks `\`; escapes; comments

## Evaluation

Evaluation follows typst's semantics for:

- first-class functions and closures, recursion, spread arguments (`..args`),
  named arguments, destructuring;
- integers, floats, booleans, `none`, `auto`, strings with typst's string
  methods, arrays and dictionaries with typst's methods (including in-place
  methods such as `push` on a `let` binding);
- `type()`, `repr()`, `str()`, `int()`, `float()`, `range()`, the basics of
  the `calc` module and of `datetime`;
- decoding strings with `json()`, `yaml()` and `toml()`.

Evaluation is pure. The only effects are host calls (queries, externs,
captures, assets), and those are memoized.

### `set` and `show`

Supported `#set` rules:

| Rule | Effect |
|---|---|
| `set heading(numbering: ..)` | heading numbering pattern |
| `set enum(numbering: ..)` | enumeration numbering |
| `set list(marker: ..)` | list marker |
| `set raw(lang: .., block: ..)` | default raw language / block mode |
| `set text(lang: ..)` | document language |
| `set document(title: .., author: .., date: ..)` | an alias for `helia.meta(..)` |

Supported `#show` rules:

| Rule | Effect |
|---|---|
| `show: f` | apply `f` to the rest of the entry; this is how kinds are applied (`#show: theorem`) |
| `show heading: f`, `show raw: f`, `show link: f`, `show emph: f`, `show strong: f` | transform every element of that type |
| `show <label>: f` | transform the labelled element |

### Rejected

These typst features are rejected with `E-UNSUPPORTED`, because they depend on
page layout or on typst's own document model:

- page and layout functions (`page`, `place`, `layout`, `measure`, ...);
- `context`, `state`, `counter`, `locate`;
- typst's `query` (use [`helia.query`](facts-and-queries.md));
- typst's `bibliography` (use the project bibliography, below);
- `plugin`;
- `read` (use [captures](captures.md) and `helia.asset`).

### Deliberate differences from typst

| typst | helia | Why |
|---|---|---|
| Content is laid out on pages and has dimensions | Content is an HTML-oriented tree with no dimensions | helia renders to HTML first; PDF goes through a printer (see [PDF export](pdf.md)) |
| `show` rules run during layout | `show` rules run at render time on helia's element tree | there is no layout pass |
| Implicit layout state (counters, locations, `context`) | none | pages are rendered independently and incrementally |
| `#include "file.typ"` splices the file's content | `#include "id"` transcludes the entry `id` | an entry is a page, not a fragment |
| `@name` references a label or bibliography key | `@name` links to an entry, a label in this entry (`@label`), a label in another entry (`@id:label`), or cites a reference entry | projects link between documents |

Strings and content are distinct, as in typst: `"text"` is a string, `[text]`
is content. Each difference is covered by tests that compare helia's evaluator
with typst's on the pure-value subset.

## Values, content and types

Content is a typed tree. Its elements fall into categories:

- **Block:** paragraph, heading, list, enumeration, term list, blockquote,
  raw block, figure (with caption), table, transclusion, block island, block
  widget, html block, embedded PDF, image, footnote definition, and groups
  (page furniture built by layouts).
- **Inline:** text, emphasis, strong, raw span, link, entry link, label
  reference, citation, inline math, inline island, inline widget, footnote
  reference, image, html inline, line break, and spans.
- **Meta:** metadata records, facts, labels, kind and extern declarations.
  Zero-width in the output.

Types are inferred, never annotated; there is no type syntax. The checker
guarantees:

- inline content never lands in a block-only slot, and vice versa;
- function arity and argument types at every call site, including named and
  spread arguments;
- entry links resolve to existing IDs and label references to labels of the
  target entry; citations resolve to reference entries;
- metadata validates against the entry's kind;
- query results have the shape the query declares, so code consuming them is
  checked;
- extern arguments and results match the extern's declaration.

Where inference cannot type a construct (for example a dictionary key
computed at runtime), the value gets a dynamic type and nothing is reported;
a mismatch then surfaces as a runtime error with a source span. The
guarantee is "no false positives", not "no runtime errors".

## Modules

An entry is a module. Every top-level `let` is exported unless its name
starts with `_`.

```typst
#import "ex-0042": tikz, grammar-macros   // selected definitions
#import "ex-0042": *                      // everything exported
#include "ex-0043"                        // transclusion: helia.transclude("ex-0043")
```

Imported names are not exported (unlike typst, where a module's scope
includes its imports). To pass them on, `#export` imports and re-exports in
one step, like Forester's `\export`:

```typst
#export("grammar-macros")                  // every export of grammar-macros
#export("grammar-macros", "lto", "with")   // only these
```

The names are usable in the exporting entry too. `#export` goes at the top
level; its arguments are string literals. Dependencies stay at definition
granularity through a re-export.

Definitions are values, so a macro entry can export functions, kinds,
externs, rule sets and data (this replaces Forester's `\import`/`\export`).
Imports are dependencies at definition granularity: editing one macro in a
large macro entry invalidates only its users. Imported values are first-pass
values, never query results. Import cycles are errors (`E-IMPORT-CYCLE`).

The base library is importable under the reserved prefix `@base`
(`#import "@base/todo": todo`). A project can override any base entry with a
local copy (see [Configuration](configuration.md)).

## The `helia` namespace

Available in every entry without import. Host calls are memoized.
`forest.*` (the namespace's name before Helianthus dropped Forester's
vocabulary) is a deprecated alias: every `forest.X` is `helia.X`, silently,
except for one `W-DEPRECATED-FOREST` warning per entry under
`helia check --strict` ([Migrating](migration.md)).

| Function | Purpose |
|---|---|
| `helia.meta(..fields)` | Declare the entry's metadata; fields are validated against its kind. |
| `helia.link(target, body?)` | Link to an entry (`"id"`) or to a block (`<id:label>`). Plain `@id` also links. Without `body` the target's title is used. |
| `helia.transclude(id, expanded: true, numbered: true, title: auto, level: auto, section: false)` | Embed an entry's body. `expanded: false` renders collapsed with the title visible; `title: none` hides it; `level` fixes its heading level; `section: true` makes the title a heading of this page (a section of it, like `= Title` followed by the untitled body) rather than a nested entry. Cycles are errors. |
| `helia.query(program, shape?)` | Run Datalog; returns rows as an array of dictionaries keyed by variable name. |
| `helia.backlinks(id?)` | IDs of the entries linking to (or citing) `id`, default this entry. |
| `helia.entry(id)` | Another entry's record, `(id:, kind:, title:, meta:)`, like `helia.self`; `meta` holds its `meta` facts (absent fields are absent). `none` when there is no such entry. |
| `helia.references(style: auto)` | This entry's formatted reference list (block content); each item links to its reference page. |
| `helia.cite-data(entry)` or `helia.cite-data(id, fields)` | How to cite a reference entry: `(key:, bibtex:, hayagriva:, bib-file:, yml-file:)`, or `none`. BibTeX is the `bibtex` field re-keyed to the ID, else generated from the fields; hayagriva YAML is what typst's `#bibliography` reads. |
| `helia.cite(key, supplement: ..)` | A citation. Plain `@key` also cites when `key` is a reference. |
| `helia.extern(..)` | Declare a foreign renderer. See [Externs](externs.md). |
| `helia.capture(source, path, ..opts)` | Capture code. See [Captures](captures.md). |
| `helia.widget(name, props, body?)` | Mount a widget. See [Widgets](widgets.md). |
| `helia.asset(name)` | Resolve an asset to a record with `name`, `url`, `hash`, `mime`, `size`. |
| `helia.withheld(asset)` | Whether the profile being rendered withholds the asset (an asset record, or its hash) through `withhold-assets`. Always `false` in the first pass. |
| `helia.embed-pdf(asset, page: none)` | Embed a PDF asset as a block. |
| `helia.kind(..)` | Declare a kind. See [Kinds](kinds.md). |
| `helia.group(role, body, ..attrs)` | Page furniture: a block container with a semantic role, for layouts. HTML: `<div class="helia-ROLE" data-KEY="VALUE">`; PDF: the body only. |
| `helia.span(role, body, ..attrs)` | The inline counterpart of `helia.group`. |
| `helia.html(tag, attrs, body)` | A raw HTML element. The escape hatch: refused under a profile with `allow-html = false`, the default for a profile named `public` (`E-HTML-DISALLOWED`). |
| `helia.setting(key)` | A project setting, or `none`: `base-url`, `author`, `site-name`, `nav` (`[theme] nav` as `(entry: id)` or `(label:, url:)` items), `default-visibility`, `visibility-levels` (every level, built-in and declared), `profile`, … |
| `helia.self` | The current entry: `id`, `kind`, `meta`, `title`. |
| `helia.date.today()` | The build date. The only impure value: entries that use it are re-rendered when the date changes. |
| `helia.target` | `"html"` or `"pdf"`: the backend being rendered for. |

Typst math `$...$` is not a function call: it is syntax handled by the
built-in `typst-math` extern. Site pages get MathML (selectable, copyable,
read by screen readers, in the text colour of the theme), falling back to
SVG for formulas MathML cannot express; PDF export and previews use typst's
layout. See [Rendering](rendering.md#math) and `[math]` in
[Configuration](configuration.md#math).

Math can use the entry's own bindings, including imported ones, as
notation macros. Before the formula reaches the extern, helia expands every
call `name(..)` and bare `name` that resolves to a binding in scope (a user
function or value, never a builtin), along with embedded code `#expr` that
mentions one. It evaluates each and splices the result back in as math
source. The extern still receives one plain formula, cached by its expanded
text, so macros cost nothing at render time:

```typst
// defined here, or imported: #import "category-macros": *
#let cat(c) = $cal(#c)$
#let hom(c, x, y) = $cat(#c) (#x, #y)$
#let seq(f, g) = $#f ⋆ #g$

$ hom(C, seq(f, g), z) $               // cal(C) (f ⋆ g, z)
```

Arguments are math content (`#c` splices it), except that an argument
written as one embedded expression (`#12pt`, `#"text"`) keeps its value. A
macro's result must be math, text or a number. When a result is a script,
fraction or root operand, it is parenthesized unless it is a single atom,
and typst drops those parentheses. As in typst, a single letter is text, not
a name: write `#N` or a longer name such as `nat`. Anything that isn't
bound, such as `arrow.r`, `cal` or `#h(1em)`, is left for typst.

In the first pass, `helia.query` returns no rows, `helia.entry` `none`, and `helia.backlinks` an
empty array; see [stratification](facts-and-queries.md#stratification).

## Links, labels and transclusion

```typst
= Setup <setup>                        // a labelled heading
See @setup, @ex-0042, and @ex-0042:lemma.   // label here, entry, label there
#helia.link("ex-0042")[the lemma entry]
#helia.link(<ex-0042:lemma>)
#helia.transclude("ex-0043", expanded: false)
```

A link to a missing entry or label is an error (`E-DANGLING-LINK`,
`E-UNRESOLVED-LABEL`).

Private is infective: an entry may not link to, transclude, cite or import
an entry that some profile would leave out while publishing it (a public
entry linking to a private one is `E-VISIBILITY`). The check runs against
every profile in `helia.toml`, so a private build already reports what would
break the public one; fix it by publishing the target or unpublishing the
entry. Whatever a profile does write never names an entry it leaves out:
such a link (one made by a layout, say) renders as its text only, and the
entry's ID is left out of `data-entry`, the page's sidecar, `facts.json`,
`content.json`, the search index and the facts its queries see (metadata
naming the entry by a plain string included; tag values are exempt).

## Bibliography and citations

A project lists BibTeX or hayagriva YAML files under `[project] bibliography`.
Each bibliography item becomes a virtual entry of kind `reference` whose ID
is its citation key, rendered by hayagriva with the configured CSL style
(`citation-style`, overridable per entry). Virtual entries take part in
facts, links and backlinks like any other entry, so "what cites this paper"
is the paper's backlink list. You may also write a reference entry by hand
with the same fields. A citation key that collides with an entry ID is an
error (`E-ID-COLLISION`).

```typst
As shown by @knuth84, ...
As shown by #helia.cite("knuth84", supplement: [p. 3]), ...
```

Each citation produces an inline citation element and a `cites(entry, key)`
fact; unknown keys are `E-CITE`. The base layouts print the entry's reference
list with `helia.references()`.

## Syntax highlighting

Raw blocks with a language tag are highlighted at build time, in process:
syntect for the languages it knows, tree-sitter grammars for those the
configuration bundles (`[highlight] tree-sitter = ["agda"]`). The output is
class-based HTML themed by CSS, so light and dark themes need no rebuild.
Highlighting is memoized per block.
