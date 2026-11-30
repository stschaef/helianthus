# The base library

The base library is a small project shipped with `helia`. It holds the base
kinds, their layouts, the base externs and their helper scripts, the derived
Datalog relations, and the base theme. None of it is built into the compiler.
A project overrides any part by putting its own copy under `<project>/base/`
(or pointing `[project] base` in `helia.toml` somewhere else).

```
base/
  entries/     one entry per kind or extern; base/entries/<name>.hel has ID @base/<name>
  rules.dl     derived relations, loaded as a prelude by every query
  bin/         helper scripts the base externs run
  theme/       theme.css and runtime.js (helia-render); search.js, search.css (site search palette, crates/helia-search)
  widgets/     the widget runtime (helia-widgets)
  assets/      base assets, `helia.asset("@base/NAME")`: the library, agenda and counter widgets
```

## Using it

```typst
#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Kleene], date: "2026-09-24", tags: ("automata",))
```

Every base kind `K` is exported from `@base/K` under the name `K`. An entry
with no `#show: kind` has the kind `note`. `helia new --kind K [--skeleton S]`
writes one of the kind's skeletons.

## Kinds

Every kind extends `note` and inherits its fields. Field types use the
spelling of `helia.kind` (see [Kinds](../docs/manual/kinds.md)); `list of T` is written
`(type: "list", of: "T")`.

| Kind | Fields added | Relation | Layout |
|---|---|---|---|
| `note` | `title` content?, `author` list of string? (a single string is accepted), `contributors` list of string?, `date` date?, `tags` list of string?, `visibility` enum private/draft/public (default: `default-visibility` from helia.toml), `taxon` string? | none (core relations only) | page furniture (below); transcluded: body only |
| `definition`, `theorem`, `lemma`, `proposition`, `corollary`, `example`, `remark` | none | none | header reads "Theorem. Title"; transcluded: numbered `env` group |
| `proof` | `of` entry-ref? | none | "Proof of X" line, QED mark; transcluded: unnumbered `env` group |
| `todo` | `status` enum pending/in-progress/done/cancelled (default pending), `due` date?, `priority` enum low/medium/high? | `todo(entry, status, due)` | status line (mark, due, overdue flag, priority) |
| `daily` | `date` date (required) | `daily(entry, date)` | lists open todos due that day, other entries dated that day, previous/next daily |
| `journal` | `date` date (required) | `journal(entry, date)` | previous/next journal entry |
| `reference` | `entry-type` enum article/book/chapter/inproceedings/thesis/report/misc/web/software (default misc), `author` list of string? (overrides note's), `editor` list of string?, `year` number?, `month` number?, `container`, `publisher`, `volume`, `pages`, `doi`, `url`, `eprint`, `bibtex` strings?, `abstract` content?, `reading` enum to-read/reading/read?, `rating` number?, `notes` string?, `pdf` asset-ref? | `reference(entry, entry-type, year)`, `reference-pdf(entry, hash)` | bibliographic block; "Cite" section (`helia-cite-formats` widget: BibTeX / hayagriva YAML / `@key` tabs, copy, `<id>.bib` / `<id>.yml` downloads; no-JS fallback); backlinks list what cites it |
| `widget` | `widget` string, `source` asset-ref, `props` any? | none (`widget-source(widget, hash)` is emitted from the field pair) | widget name and the pages using it |
| `extern-preamble` | `language` string (default "latex") | none | lists the entries importing its `preamble` |
| `index` | `of-tag` string?, `of-kind` string?, `sort` enum date/id/title (default date), `mode` enum list/transclude (default list), `limit` number? | none | the selected entries, as links or collapsed transclusions |

Widget entries (docs/manual/widgets.md, "Persistent data"): `@base/library`
(`library(select:, title:)`, widget `base-library`), `@base/agenda`
(`agenda(select:, kind:, calendar:, title:)`, widget `base-agenda`) and
`@base/counter` (`counter(field:, label:, start:)`, widget `base-counter`);
`@base/widget` also exports `records(select, fields:)` and `bound(name,
select, ..)` for widgets bound to a query.
`@base/video` (`video(url, title:, start:)`, widget `base-video`) embeds a
YouTube (via youtube-nocookie.com) or Vimeo player; raw iframes are stripped
from notes, so embeds go through it.

`@base/query` (`query-list(program, title:, open:, expanded:, each:,
include-unlisted:)`) shows query rows as one collapsible block, transcluded
and expanded by default, re-sortable in the page (query order, newest,
oldest, title); unlisted entries are left out unless asked for.

A `?` marks an optional field. The `taxon` field (a free-form kind label)
replaces the kind label in headers: a remark with
`taxon: "notation"` reads "Notation. Title".

### Page furniture

`@base/note` exports the pieces every layout is built from, so a user kind
can reuse them:

- `page-layout(entry, body, extra: none, after: none)`: header (kind label, title, date,
  authors, tags, visibility), `extra`, the body, `after`, the reference list
  (omitted when `helia.references()` is `none`: nothing cited, or nothing the
  bibliography can format), the definitions the entry exports (from
  `entry.definitions`: name, kind, signature and typst-highlighted source),
  backlinks and related entries (all four are `collapsible` groups whose
  heading is the summary), then the identity rail (ID, kind, source
  path, table of contents; the theme places it in a side column). For
  `helia.target == "pdf"` it drops the
  rail, backlinks and related entries.
- `note-transcluded`, `env-transcluded`, `unnumbered-transcluded`: the
  transcluded variants.
- helpers: `kind-label`, `capitalize`, `fmt-date`, `fmt-authors`,
  `title-of`, `meta-line`, `entry-header`, `toc-list`, `toc-section`, `rail`,
  `references-section`, `definitions-section`, `backlinks-section`,
  `related-section`, `q`
  (Datalog string literal), and `pdf-preamble` (the base typst preamble for
  PDF export, a raw block).

```typst
#import "@base/note": page-layout
#let recipe-layout(entry, body) = page-layout(entry, body,
  extra: helia.group("servings", [Serves #entry.meta.servings.]))
```

Layouts build furniture with `helia.group(role, body, ..attrs)` (a
`Block::Group`) and `helia.span(role, body, ..attrs)` (an `Inline::Span`),
never with `helia.html`, which the `public` profile refuses. The HTML
backend prints a group as `<div class="helia-ROLE">` and attributes as `data-KEY="VALUE"`; the PDF backend prints
the body only. The roles `header`, `footer`, `article`, `nav`, `aside` and
`section` print as those elements. A span with a safe `href` and a `download`
file name prints as a download link, `<a href=.. download="NAME">` (the name's
last path component; @base/note's `pdf-download`). Roles used by the base layouts: `page`, `rail`, `identity`,
`toc`, `article`, `header`, `meta`, `body`, `references`, `definitions`,
`def`, `def-head`, `backlinks`, `related`, `footer`, `entry`, `env`, `proof-of`, `todo`,
`todo-status`, `due-today`, `dated-today`, `date-nav`, `bib`, `abstract`,
`bibtex`, `widget-info`, `importers`, `index`, `empty`; spans `taxon`,
`date`, `author`, `tags`, `tag`, `visibility`, `id`, `kind`, `path`,
`status`, `due`, `priority`, `qed`, `prev`, `next`, `bib-key`,
`widget-name`, `def-name`, `def-kind`, `def-signature`, `pdf`, `pdf-download`, `download`. A group with the
attribute `collapsible: "true"` prints as a disclosure (`<details>`), its
summary being the `summary` attribute or the group's leading heading; the
HTML backend also makes every heading and its body a collapsible section
(except inside `header` groups) and every code block collapsible.

**Numbered environments.** A transcluded theorem-like entry's body is one
`env` group with attributes `kind`, `label` ("Theorem") and `numbered`
("true", or "false" for proofs). Backends print the label, and the
transclusion number when the transclusion is numbered, before the title:
"Theorem 3.2. Kleene".

## Externs

| Entry | Function | Returns | Script | Tools |
|---|---|---|---|---|
| `@base/latex` | `latex(src:, preamble:)`, `tex(src)` | svg | `latex-to-svg` | `latex`, `dvisvgm` |
| `@base/katex` | `katex(src, display: false, macros: "")` | html (untrusted) | `katex-to-html` | `katex` (npm) |
| `@base/graphviz` | `graphviz(src:, engine:)`, `dot(src)` | svg | `graphviz-to-svg` | `dot` |
| `@base/shell` | `shell(script)` | text | `helia-shell` | `bash` |
| `@base/python` | `python(code)`, `python-json(code)` | text, json | `helia-python` | `python3` |
| `@base/agda-check` | `agda-check(code, include-path: "")` | text | `agda-check` | `agda` |
| `@base/typst` | `typst(body, imports: none, preamble: none)`, `typst-fragment(src:)` | svg (trusted, `currentColor`) | in-process typst | none (packages from `helia typst fetch`) |
| `@base/literate` | `chunk(body, name:, lang:, file:, order:, after:, run:, ..)` (literate chunks; docs/manual/literate.md), `tangled-files()`; extern `agda-literate(bundle:, flags:)` | text | `agda-literate` | `agda` (optional: without it, lexical highlighting) |
| `@base/runner` | `runner(..)`, `run-widget(r, program)`, runners `js`, `agda-js`, `c-wasm`; externs `agda-js`, `c-wasm` | asset | `agda-to-js`, `c-to-wasm` | `agda`, `zig` (build time only) |

Typst packages: an entry cannot `#import "@preview/..."` (E-UNSUPPORTED:
entries are evaluated without typst's layout engine). Use them in a `@base/typst`
island:

````typst
#import "@base/typst": typst
#typst(imports: ("@preview/fletcher:0.5.8": ("diagram", "edge")), ```
#diagram($A edge(->) & B$)
```)
````

`helia typst fetch` downloads every package
spec mentioned in the project (and its dependencies) into `<store>/typst-packages`;
with the network off a missing package is an immediate E-PACKAGE. See
`fixtures/typst-packages` for fletcher commutative diagrams and a cetz drawing.

Functions that take code accept a string, a raw block, or a capture record.
The host resolves commands on `PATH`, under the project's `bin/`, and under
the base library's `bin/`.

LaTeX: `latex-to-svg` needs `latex` and `dvisvgm` with the packages the
documents use. The repository flake provides them: `nix develop .#tex`
(texlive medium plus standalone, preview, tikz-cd, spath3, quiver,
mathpartir, stmaryrd, scalerel, txfonts), then `helia build`; or put
`$(nix build .#tex --print-out-paths --no-link)/bin` on `PATH`. Results are
cached in the project store, so later builds need no LaTeX.

Every script reads its input on stdin, writes the result on stdout, exits
nonzero with a message on stderr on failure, and exits 127 when its tool is
missing. Environment variables:

- `HELIA_FAKE_TOOLS=1`: run no external tool; print a deterministic result
  derived from the SHA-256 of the input. Inputs that the real tool would
  reject fail the same way (no `\begin{document}` for LaTeX, no
  `graph`/`digraph` for Graphviz, the text `FAKE-TYPE-ERROR` for Agda).
  `HELIA_FAKE_TOOLS` may instead be a comma-separated list of tools to fake
  (`latex`, `katex`, `graphviz`, `agda`, `python`, `shell`), so real tools
  run where installed and only the missing ones are faked, e.g.
  `HELIA_FAKE_TOOLS=katex,python`.
- `HELIA_LATEX`, `HELIA_DVISVGM`, `HELIA_KATEX`, `HELIA_DOT`, `HELIA_BASH`, `HELIA_PYTHON`,
  `HELIA_AGDA`: override the tool command.

The extern runner passes each of these to the scripts under both names,
`HELIA_X` and the pre-rename `FX_X`. The scripts that kept their names
(`latex-to-svg`, `katex-to-html`, `graphviz-to-svg`, `agda-check`,
`agda-literate`, `agda-to-js`, `c-to-wasm`) still read the `FX_X` names:
their bytes are part of the store key of every result they produced, so
leaving them unchanged keeps existing caches valid. Run by hand, set `FX_X`
(or both).

## External sources

| Entry | Exports |
|---|---|
| `@base/external` | `external-source(name:, url:, ..)` (returns `link`, `transclude`, `wrap`, `cite`, `title`, `fetch`), `external-site(name:, base-url:, format: "forester" \| "helia")` |
| `@base/nlab` | `nlab` |
| `@base/wikipedia` | `wikipedia`, `wikipedia-in(lang)` |

They call the in-process `external` extern (helia-external), which serves
snapshots from the store; `helia external refresh` fetches them. See
`docs/manual/external-sources.md`. Theme rules: `.helia-ext*` in `theme.css`.

## Derived relations

`rules.dl` defines `backlink(to, from)` (links and citations),
`ancestor(a, b)` (transitive transclusion), `related(a, b)` (shared tag or a
link either way, never reflexive), `orphan(id)` (nothing links to, cites or
transcludes it; base entries and references excluded),
`kind-ancestor(k, a)` / `is-kind(id, k)` (kind inheritance), and
`sort-date(id, key)` (the date, or 0 when undated, so `order by ?D desc`
lists newest first and undated entries last).

## Tests

`crates/helia-base-tests`:

```sh
cargo test -p helia-base-tests                         # parse, lints, fake-mode externs, typst evaluation
cargo test -p helia-base-tests --features datalog      # rules.dl and layout queries on helia-datalog
cargo test -p helia-base-tests --features real-tools   # externs against the real toolchain
```

The `integration` feature (elaborate and render every fixture in
`fixtures/base` and `fixtures/kinds`) is described in
`crates/helia-base-tests/tests/integration.rs`.
