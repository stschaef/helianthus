# Widgets

A widget is an interactive web element declared in an entry and mounted
inline. Widgets are as general as the web: React, vanilla JavaScript, or
anything else that bundles.

## Declaring

A widget entry has the base kind `widget`, whose fields name the widget and
its source asset, and usually exports a function that mounts it:

```typst
// entry: widgets/tetris
#import "@base/widget": widget
#show: widget
#helia.meta(title: [Tetris], widget: "tetris", source: helia.asset("tetris.tsx"))
#let tetris(size: 10) = helia.widget("tetris", (size: size))
```

The pair of fields emits the fact `widget-source("tetris", <asset hash>)`.
The file is `entries/widgets/tetris.hel`, but entry IDs are file stems, so
its ID (and import path) is `tetris`.

## Mounting

```typst
#import "tetris": tetris
#tetris(size: 12)

#helia.widget("counter", (start: 3), [Fallback text for PDF and no-JS readers.])
```

`helia.widget(name, props, body?)` emits a mount element
`<div data-widget="tetris" data-props="{&quot;size&quot;:12}">` with the props
as JSON and, if a body is given, the body rendered as a slot child. It also
records `uses-widget(entry, name)`.

## The contract

A widget's source default-exports

```js
export default function mount(element, props, slot, api) { ... }
```

The widget runtime finds the mount elements on a page and calls `mount` with
the element, the parsed props, the slot content, if any, and the widget API
for persistent data (below). Widgets written for three arguments keep
working.

## Bundling

The host bundles each widget's source once per source hash, with `esbuild`
run as an extern in v1 (a native bundler may replace it later), and includes
the bundle only on pages whose `uses-widget` facts need it.

## PDF

Widgets render their slot content in PDF, or a placeholder naming the widget
and linking to the entry's URL.

## Talking to the daemon

Widgets served by `helia serve` can call the daemon API at `/api` (see
[CLI and daemon API](cli.md)); this is how live query views work. Widgets on
a statically built site cannot reach the daemon.

## Persistent data

A statically built site has no server, so a widget cannot simply "save".
helia's answer: **the project is the database, and git is the sync.** Data a
widget shows comes from the project at build time; data a widget produces
either stays on the device or goes back into the project's source files as
ordinary edits, which you commit like any other change. There are three
tiers.

### 1. Build-time data (reading)

Props are computed when the page is built, so a widget can show anything a
query can find:

```typst
#helia.widget("library", (rows: helia.query("?X, ?Y -: reference ?X \"article\" ?Y")))
```

`@base/widget` has two helpers for widgets bound to a query.
`records(select, fields: auto)` takes the body of a Datalog query binding
`?X` and returns one dictionary per entry, with `id`, `kind`, `title`,
`tags`, `author` and the entry's scalar metadata fields (all of them, or
the ones named in `fields`). `bound(name, select, fields: auto, ..props)`
mounts widget `name` with `rows: records(..)` and the other props:

```typst
#import "@base/widget": bound
#bound("reading-list", "kind ?X \"reference\", tag ?X \"logic\"", fields: ("year", "reading"))
```

Large props are not inlined into the page: when a mount element's props
are longer than `[widgets] inline-props-limit` (8 KiB by default),
`helia build` writes them to `widgets/data/<hash>.json` and the element
carries `data-props-src` instead of `data-props`; the runtime fetches the
file before calling `mount`. Sidecar names are content hashes, so pages
with the same data share one file.

Build-time data is as fresh as the last build. Under `helia serve` every
change rebuilds and reloads the page.

### 2. Device-local state

`api.local` is a small asynchronous key-value store, namespaced by site,
entry (the page), widget and instance (the mount element's `id`, e.g. from
a label), backed by IndexedDB, falling back to `localStorage`, then to
memory:

```js
export default async function mount(el, props, slot, api) {
  let n = await api.local.get("count", 0);
  // ... on click:
  await api.local.set("count", ++n);
}
```

`get(key, default)`, `set(key, value)` (any JSON value; `undefined`
deletes), `delete(key)` and `keys()` all return promises. `api.shared` is
the same store namespaced by site and widget only, shared by every page.
`await api.storage` names the backend in use. Use it for UI state (sort
order, open panels), drafts and per-device counters.

Device-local means exactly that: another browser, another device, or a
cleared site storage starts from nothing. **A global counter (say, page
views summed over visitors) is impossible without a server**, and helia does
not pretend otherwise. The `@base/counter` demo counts per device and can
*commit* its value to the project through tier 3; the next build starts from
the committed value.

### 3. Writing back: the edit outbox

`api.propose(edit)` asks for a change to the project. An edit is either

```js
{ op: "set", id: "abc-0012", field: "status", value: "done", expected: "pending" }
{ op: "create", kind: "todo", title: "Buy milk", fields: { due: "2026-10-01" } }
```

(the shapes of the daemon's `entry.set` and `entry.create`). `expected` is
the value the page was built with; include it, so an edit made on a stale
page cannot silently overwrite a newer change.

- When the page is served by `helia serve --allow-edit` (the server injects
  `<meta name="helia-api" content="edit">`; `api.canEdit` is then true), the
  runtime POSTs the edit to the same-origin `/api` as a JSON-RPC
  `edits.apply` call. The promise resolves to `{status: "applied"}` or
  `{status: "rejected", error}`, and the rebuild that follows reloads the
  page.
- Otherwise, on a static site, the edit is appended to a persistent
  **outbox** (IndexedDB, per site) and the promise resolves to `{status:
  "queued", pending}`. A second `set` of the same field replaces the
  pending one (keeping the first `expected`); setting a field back to its
  built value drops it. A small floating "N pending edits" panel lists the
  outbox and offers to **copy it as `helia` commands**, **download
  `helia-edits.json`**, or **clear** it (or discard single edits).

Apply a downloaded file to the project with

```sh
helia apply ~/Downloads/helia-edits.json            # or: --dry-run, --force, --json
```

or `M-x helia-apply-edits` in Emacs (`clients/emacs/helia-edits.el`). `helia apply`
validates every edit (known entry and kind, field names, values against the
kind's field types and enums) and applies them through the same
syntax-tree edit as `helia set` and `helia new`, so formatting and comments are
preserved. It is all-or-nothing: an invalid edit, or a **conflict**, and
nothing is written. A conflict is a `set` whose `expected` value no longer
matches the project (the field changed since the page was built), or a
`create` whose kind already has an entry with that title (the file was
probably applied before); `--force` applies over conflicts. Then review
the diff and commit: git is the history and the sync.

The outbox file format:

```json
{ "helia-edits": 1, "site": "https://example.net/",
  "edits": [ { "op": "set", "id": "abc-0012", "field": "status", "value": "done",
               "expected": "pending", "page": "abc-0003", "widget": "base-agenda" } ] }
```

(`page` and `widget` record where the edit came from and are ignored by
`helia apply`, which also accepts a bare array of edits.)

### Actions from widgets

`api.action(name, params, {dryRun})` runs an [action](actions.md): under
`helia serve --allow-edit` the runtime POSTs `action.run` and resolves
`{status: "applied", result}` (or `"preview"` for a dry run, `"rejected"`
with an error); on a static site it queues the invocation `{op: "action",
name, params}` in the outbox (`{status: "queued", pending}`), and `helia
apply` evaluates the action later, against the project as it is then.
`api.served` is true on any page served by `helia serve` (the server adds
`<meta name="helia-api" content="read">`, or `content="edit"` with
`--allow-edit`), and `api.call(method, params)` then calls a daemon method
at `/api` (read-only ones such as `ref.search` work without
`--allow-edit`); on a static site it rejects.

### Calendar feed

With a `[calendar]` table in `helia.toml`, `helia build` also writes
`calendar.ics`: todos with a `due` date as `VTODO`s (status, priority,
tags, a link to the entry page, a stable `UID`), plus the entries a
configurable query selects as all-day events on their `date`
([Configuration](configuration.md)). Any calendar application can
subscribe to the published URL. The feed is read-only: to change a todo,
use the agenda widget (whose moves go through the outbox) or edit the
entry. `helia calendar export` prints the same file.

### Showcase widgets

The base library ships three widgets built on these tiers; each is a
widget entry, so importing it is all it takes:

- `@base/library`: `#library(select: .., title: ..)`, a Zotero-like view
  of reference entries: a sortable, filterable table (authors, year,
  container, tags), reading status (`reading: "to-read" | "reading" |
  "read"`), `rating`, quick `notes`, the reference's `pdf` asset (via the
  `reference-pdf` relation), "Cite"
  (copies `@key`) and "BibTeX". Status, rating, tags and notes edits are
  proposed through the outbox; sort and filter state is device-local.
- `@base/agenda`: `#agenda(select: .., calendar: .., view: ..)`, views
  Today, This week, Overdue, Blocked and Habits (a consistency graph per
  habit) plus a board with pending, in-progress and done columns, sorted
  by date with overdue cards marked; moving a card (buttons or drag and
  drop) proposes a `status` change (completing a repeating todo advances
  it when applied), "New todo" proposes a `create`, and the calendar feed
  is linked when it exists ([Tasks](tasks.md#agendas)).
- `@base/counter`: `#counter()`, the per-device counter that commits to
  the entry's `count` field.
- `@base/paper-search`: `#paper-search()`, the reference search aggregator
  ([External sources](external-sources.md#reference-search)); "Add" runs
  the `add-paper` action.

### What needs a server

Without one, helia cannot: aggregate anything across visitors or devices (no
global counters, votes or comments); make an edit visible to other readers
before someone applies it and rebuilds; apply edits automatically (a person
runs `helia apply` and commits); keep device-local data when the browser's
site storage is cleared; or accept calendar changes made in a calendar
application (the feed is read-only). Under `helia serve --allow-edit` on your
own machine, edits are applied immediately, but the server is loopback-only
by design.

## Graph view

`@base/graph` draws the project as an interactive force-directed graph:

```typst
#import "@base/graph": graph
#graph()                                              // every entry
#graph(select: "tag ?X \"logic\"", edges: ("link", "cites"), height: 600, title: "Logic")
```

Nodes are the entries the Datalog body `select` binds to `?X` (default:
every non-base entry), with their title, kind and tags; edges are the
`graph-edge(from, to, type)` facts among them (base/rules.dl: `link`,
`transclude`, `cites`). The data
is computed at build time and passed as props, so the view works on a
static site; on a large project the props go to a sidecar file
(`[widgets] inline-props-limit`). `props.src: "graph.json"` instead loads
the build's `graph.json` at view time.

The widget (base/assets/graph.js, no dependencies) lays the graph out with
its own simulation: many-body repulsion through a Barnes–Hut quadtree,
springs on edges, weak gravity, alpha cooling, deterministic for a given
`seed`. One tick on 700 nodes takes about 1 ms under node, so the
animation holds 60 fps; the layout is pre-settled for up to 60 ms before
the first frame. It draws on a canvas: drag the background to pan, the
wheel or the +/−/Fit buttons (keys `+`, `-`, `0`) to zoom, drag a node to
move it, hover to highlight its neighbours, click to open the entry
(`api.href`). Kind and tag chips filter the nodes (a tag selection keeps
nodes having any selected tag), edge chips toggle edge types, and the
search box focuses an entry (re-enabling its filters if they hid it).
Filters are device-local state (`api.local`). Colours come from the theme
tokens `--helia-graph-<token>` (`note`, `definition`, `theorem` for lemmas,
propositions and corollaries too, `proof`, `reference`, `todo`, `daily`,
`other`, and `edge`, `edge-hi`, `label`, `halo`), with light
and dark defaults. The canvas has a text alternative, and "List of
entries" below it lists the visible entries as links: the accessible
fallback. Without JavaScript the slot shows a plain list.

**Neighbourhood panel.** `@base/note`'s page layout can show an entry's
1–2 hop neighbourhood as a small graph (at most 60 nodes, the entry
centred) after the body. It is off by default; turn it on per entry with
`graph: true` in `helia.meta`, or in `helia.toml`:

```toml
[graph]
neighborhood = true                       # every page
# neighborhood = ["reference", "theorem"] # pages of these kinds
```

`graph: false` opts an entry out. Layouts read the setting as
`helia.setting("graph-neighborhood")`.
