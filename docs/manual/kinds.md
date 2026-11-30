# Kinds

A kind is a schema, a layout and a set of authoring skeletons, declared in an
ordinary entry with `helia.kind` and applied to an entry with `#show:`.
Kinds are how a project grows new sorts of content (a `recipe`, a `paper`, a
`bug`) without touching the compiler; the base kinds (`theorem`, `todo`,
`daily`, ...) are declared the same way in the base library.

## Declaring a kind

```typst
#import "@base/note": page-layout

#let todo-layout(entry, body) = page-layout(entry, body, extra: [...])

#let todo = helia.kind(
  name: "todo",
  extends: "note",
  fields: (
    status: (enum: ("pending", "in-progress", "done", "cancelled"), default: "pending"),
    due: (type: "date", optional: true),
    priority: (enum: ("low", "medium", "high"), optional: true),
  ),
  relations: (
    todo: ("status", "due"),          // emits todo(entry, status, due)
  ),
  layout: todo-layout,
  skeletons: (
    default: ```
      #import "@base/todo": todo
      #show: todo
      #helia.meta(title: [$TITLE], status: "pending")

      $CURSOR
      ```,
  ),
)
```

The entry exports `todo`; other entries import and apply it.

### `name` and `extends`

`name` is the kind's name as it appears in facts (`kind(entry, "todo")`) and
on the command line (`helia new --kind todo`). `extends` names the parent kind;
it defaults to `"note"`, the root. Inheritance is single *(mixins: not
supported)*. A kind inherits its parent's fields, relations, layouts,
skeletons and PDF preamble, each overridable:

- **fields and relations** are merged by name: the parent's come first, in
  order, except those the child redefines; then the child's own. Redefining a
  field replaces its type, optionality and default (for example to change a
  default, or to turn note's single `author` into a list for references).
- **layouts** (`layout`, `transcluded`, `pdf.layout`) and the **PDF
  preamble** are inherited when the child does not set them.
- **skeletons** are merged by name: the child's `default` replaces the
  parent's, other parent skeletons remain available.

Declaring a kind emits `kind-of(name, parent)`, which the derived relation
`is-kind` uses so that `is-kind ?X "todo"` also finds entries of kinds that
extend `todo`.

### `fields`

The schema of `helia.meta`. Each field maps to a record:

| Key | Meaning |
|---|---|
| `type` | `"string"`, `"content"`, `"date"`, `"datetime"`, `"number"`, `"boolean"`, `"entry-ref"`, `"asset-ref"`, `"any"`, or `"list"` with `of:` naming the element type |
| `enum` | instead of `type`: the allowed string values |
| `optional` | `true` if the field may be absent (default `false`) |
| `default` | the value used when absent (implies optional) |

```typst
fields: (
  label: (type: "string"),
  summary: (type: "content"),
  found: (type: "date"),
  weight: (type: "number", default: 0),
  verified: (type: "boolean", default: false),
  grade: (enum: ("a", "b", "c")),
  related-to: (type: "entry-ref", optional: true),
  picture: (type: "asset-ref", optional: true),
  aliases: (type: "list", of: "string", optional: true),
)
```

Dates are written as strings (`"2026-09-24"`, `"2026-09-24T10:30:00"`) and
validated; entry refs are IDs; asset refs are `helia.asset(..)` records. A
value that does not fit its field, a missing required field, or an enum value
outside the list is an error (`E-SCHEMA`).

Unknown fields are allowed: they are stored as facts
`meta(entry, key, value)`, so ad hoc metadata is never a schema fight. `helia check --strict`
reports each as a `W-UNKNOWN-FIELD` warning (and fails); builds and plain
`helia check` do not report them.

### `relations`

Which fields are projected into named Datalog relations:

```typst
relations: (
  todo: ("status", "due"),     // todo(entry, status, due)
  weighs: ("weight",),         // weighs(entry, weight)
),
```

The first column is always the entry; a missing optional value is the empty
string. `todo ?X "pending" ?Due` exists because the kind said so. Every
scalar field is also available as `meta(entry, key, value)`.

### `layout` and `transcluded`

`layout` is a function `(entry, body) => content` that turns the entry's body
into its page. `entry` is a record:

| Field | Value |
|---|---|
| `id` | the entry's ID (string) |
| `kind` | its kind's name |
| `title` | its title (content) or `none` |
| `meta` | a dictionary of all metadata, with defaults filled in |
| `toc` | the table of contents: an array of `(entry, label, level, title, anchor, children)`; `anchor` is the item's HTML id on this page |
| `path` | the source path relative to the project, or `none` |

`body` is block content. Layouts may use the whole language: query, branch on
`helia.target`, call externs. They build page furniture with
`helia.group(role, body, ..attrs)` and `helia.span(..)` rather than
`helia.html`, so they work under the public profile. See
[Rendering](rendering.md).

`transcluded` is the optional variant used when the entry appears inside
another entry. The backend prints the transclusion's title; the variant
decides what else to show. Without one, the body is inserted under its title
with no other furniture.

### `skeletons`

What `helia new --kind K [--skeleton NAME]` writes (`default` when no skeleton
is named). Skeletons are strings, usually raw blocks; align the closing
backticks with the content so the text is not indented. Placeholders:

| Placeholder | Replaced by |
|---|---|
| `$TITLE` | `--title`, or empty |
| `$DATE`, `$DATETIME` | the current date / date and time |
| `$AUTHOR` | `[project] author` from helia.toml |
| `$ID` | the allocated ID |
| `$CURSOR` | nothing; editors put the cursor here |

### `pdf`

An optional record `(preamble: string, layout: function, export: bool)`:

- `preamble`: raw typst prepended to the printed document (page size, fonts,
  `set` rules);
- `layout`: an alternative layout used only for PDF export (default: the
  kind's `layout`, which can also branch on `helia.target`);
- `export`: include entries of this kind in `helia build --pdf`.

The base kind `note` supplies a default preamble and `export: false`, so most
kinds never set this. See [PDF export](pdf.md).

## Applying a kind

```typst
#import "@base/todo": todo
#show: todo
#helia.meta(title: [Write the report], status: "in-progress", due: "2026-10-01")
```

`#show: todo` is the typst idiom for templates. An entry with no `show: kind`
has the kind `note`.

## The base kinds

Shipped as entries of the base library: `@base/K` exports the kind `K`. All
extend `note`. A `?` marks an optional field.

| Kind | Fields (in addition to note's) | Relation | Page |
|---|---|---|---|
| `note` | `title` content?, `author` string?, `date` date?, `tags` list of string?, `visibility` private/draft/public or a declared level (default: `default-visibility`), `taxon` string? | — | furniture below |
| `definition`, `theorem`, `lemma`, `proposition`, `corollary`, `example`, `remark` | — | — | header "Theorem. Title"; numbered when transcluded |
| `proof` | `of` entry-ref? | — | "Proof of X", QED mark; unnumbered when transcluded |
| `todo` | `status` pending/in-progress/done/cancelled (default pending), `due` date?, `priority` low/medium/high? | `todo(entry, status, due)` | status line with an overdue flag |
| `daily` | `date` date | `daily(entry, date)` | open todos due that day, entries dated that day, previous/next daily |
| `weekly` | `date` date | `weekly(entry, date)` | a reflection: the entries dated since the previous reflection (the first: seven days), previous/next reflection; with `[build] feed-digest` the feed's items |
| `journal` | `date` date | `journal(entry, date)` | previous/next journal entry |
| `reference` | `entry-type` (article, book, chapter, inproceedings, thesis, report, misc, web, software; default misc), `author` list of string?, `editor` list of string?, `year` number?, `container`, `publisher`, `volume`, `pages`, `doi`, `url`, `eprint`, `bibtex` strings?, `abstract` content? | `reference(entry, entry-type, year)` | bibliographic details; its backlinks are what cites it |
| `widget` | `widget` string, `source` asset-ref, `props` any? | — (emits `widget-source(widget, hash)`) | widget name and the pages that use it |
| `extern-preamble` | `language` string (default "latex") | — | the entries that import its `preamble` |
| `index` | `of-tag` string?, `of-kind` string?, `sort` date/id/title (default date), `mode` list/transclude (default list), `limit` number? | — | the selected entries as links or collapsed transclusions |

Skeletons: every base kind has `default`; `note` also has `tagged`, `todo`
has `with-due`, `proof` has `of`, `index` has `by-kind`.

### Page furniture

The base page layout (`page-layout` in `@base/note`) shows, on the web:

- a **header**: the kind label ("Theorem."), the title, and a metadata line
  with date, authors, tags and (unless public) visibility;
- the **body**;
- the entry's **reference list**, when it cites anything;
- **backlinks** (entries linking here) and **related** entries (sharing a tag, and not already linked either way);
- a folded **Contents** box above the body (in-page links to its headings
  and transclusions) when the entry has at least three of them (`toc:
  true`/`false` forces it on/off), and a quiet **identity line** with the ID,
  kind and source path after the article; `header: false` omits the header
  (a home page with its own introduction). In a window wide enough to
  leave room in the left margin, the Contents box docks there as a sidebar
  that stays in view (`base/theme/runtime.js`); otherwise there is no sidebar.

For PDF it keeps the header, body and references. Kinds add to this through
two slots: `extra` (after the header) and `after` (after the body):

```typst
#import "@base/note": page-layout
#let recipe-layout(entry, body) = page-layout(entry, body,
  extra: helia.group("servings", [Serves #entry.meta.servings.]))
```

The kind label is derived from the kind's name ("extern-preamble" becomes
"Extern preamble"), or from the entry's `taxon` field when set, so a kind
that only adds fields needs no layout of its own. Plain notes show no label.

### Numbered environments

Transcluded theorem-like entries are wrapped in an `env` group carrying the
label; the backend prints it with the transclusion's number before the
title, as in Forester: "Theorem 3.2. Kleene". Proofs are unnumbered and end
with ∎.

### Daily notes and todos

A daily's page lists the open todos whose `due` is its `date`, and every other
entry dated that day (a `date` with a time of day counts), so writing
`#helia.meta(date: "2026-09-24")` on a note is enough to make it show up
in that day's daily. Todos cycle through their `status` values in enum order
(`helia set ID status done`, or an editor's "cycle status" command).

### Index pages

```typst
#import "@base/index": index
#show: index
#helia.meta(title: [Automata], of-tag: "automata", sort: "date", mode: "transclude")
```

lists every entry tagged `automata` (never the index itself), newest first,
as collapsed transclusions. Unlisted entries (`[project] unlisted-tags`) are left out unless the
index sets `include-unlisted: true`. `of-kind: "todo"` selects entries whose kind is,
or extends, `todo`.
