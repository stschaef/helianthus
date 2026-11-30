# Configuration

One file, `helia.toml`, at the project root. Every section and key has a
default, so an empty file is valid. Configuration is an input to the build
graph: changing a key invalidates what depends on it, not everything.

A project with only a `forest.toml` (the file's name before the rename; its
first table was `[forest]`) is still read, with one `I-LEGACY-CONFIG` info
diagnostic; `helia migrate-ext` renames it.

```toml
[project]
entries = ["entries"]           # roots scanned for .hel files
assets = ["assets"]
store = ".store"                # content-addressed store; committed
base-url = "https://example.net"
id-prefix = "sss"
default-visibility = "private"
bibliography = ["refs/references.bib"]
citation-style = "ieee"

[profiles.public]
visibilities = ["public"]
output = "output/public"
allow-html = false

[profiles.private]
visibilities = ["public", "draft", "private"]
output = "output/private"
allow-html = true

[build]
pretty-urls = false

[pdf]
preamble = "pdf-preamble"       # entry whose exported `preamble` is prepended to every export

[theme]
css = ["theme/overrides.css"]

[externs]
allow-network = false
concurrency = 4

[captures]
forge-url = { "~/my-agda-project" = "https://github.com/user/repo/blob/{commit}/{path}#L{start}-L{end}" }

[highlight]
tree-sitter = ["agda"]

[serve]
port = 1313
edit-command = "emacsclient -n +{line} {path}"
```

## `[project]`

| Key | Default | Meaning |
|---|---|---|
| `entries` | `["entries"]` | directories scanned (recursively) for `.hel` files; subdirectories do not affect IDs |
| `assets` | `["assets"]` | asset roots for `helia.asset(name)` |
| `static` | `[]` | directories whose files are copied verbatim into every profile's output at the same relative path (dotfiles skipped), for prebuilt pages that must keep their own links, scripts and stylesheets (an old slide deck, say). Trusted like `[theme] css`: nothing is sanitized. A path the build generates itself wins (`E-CONFIG`) |
| `store` | `".store"` | the content-addressed store (see [Storage](storage.md)) |
| `base-url` | none | public URL of the site; used for PDF links and feeds |
| `id-prefix` | `"helia"` | prefix of IDs allocated by `helia new` (`sss` gives `sss-0001`, ...) |
| `default-visibility` | `"private"` | visibility of entries that do not set one |
| `bibliography` | `[]` | BibTeX or hayagriva YAML files; each item becomes a `reference` entry |
| `citation-style` | `"ieee"` | CSL style for citations and reference lists (overridable per entry) |
| `author` | none | fills `$AUTHOR` in skeletons |
| `unlisted-tags` | `[]` | entries with any of these tags (or the tag `unlisted`) are *unlisted*: built and reachable by link, but left out of listings — query blocks (`@base/query`), related, backlinks, index and daily pages — unless the listing sets `include-unlisted: true` |
| `home` | none | ID of the home entry: `index.html` redirects to it and every page opens with a top bar linking to it (only in profiles that write it) |
| `base` | the shipped base library | another base library directory; a project-local `base/` takes precedence |

## `[profiles.NAME]`

A profile selects what a build writes and where.

| Key | Default | Meaning |
|---|---|---|
| `visibility` | none | the level the profile is built for: it writes the entries of that level and of every level below it (see [`[visibilities.NAME]`](#visibilitiesname)) |
| `visibilities` | every level | an exact list of the visibilities written, added to what `visibility` selects. A written list is exact: no level is added to it, so `["public", "draft", "private"]` leaves out the levels the project declares (write `visibility = "private"`, or neither key, for everything) |
| `output` | `"output"` | output directory |
| `allow-html` | `true`; `false` for a profile named `public` | whether `helia.html` is allowed (`false`: `E-HTML-DISALLOWED`) |
| `unlink-hidden` | `true` | render links to entries this profile does not write as plain text |
| `topbar` | `[theme] topbar` | whether this profile's pages open with the top bar |
| `withhold-assets` | `[]` | globs over asset names (`pdfs/**`) this profile never publishes: not copied to its output, and `helia.withheld(asset)` is true for them so layouts drop their links (`@base/note` drops a withheld `pdf`, `@base/library` its PDF column). For files kept locally that are not yours to redistribute. |
| `publish-assets` | `[]` | exceptions to `withhold-assets`: assets matching one of these globs are published even when a withhold glob matches them. With `withhold-assets = ["**/*.pdf"]` it is an allowlist of the PDFs you may publish (your own papers and talks), so a PDF saved anywhere else is never published by accident. A pattern naming no asset is `W-PUBLISH-ASSET`. |
| `fact-files` | `true` | write the fact files, `<id>.json` beside each page and `facts.json`: the build's facts, for tools. No page loads them, so a site built for readers can set `fact-files = false` and be about a third fewer files (Cloudflare Pages takes at most 20,000 per site). |

`--profile NAME` selects one; the default is `[build] default-profile`, else
`private` if defined, else a built-in profile (named `default`) writing everything to
`output/`. A name that matches no `[profiles.NAME]` (from `--profile` or
`default-profile`) is an `E-CONFIG` error listing the defined profiles; it
never falls back to the built-in profile, which would publish private
entries. When no profiles are defined at all, the only valid name is
`default`.

## `[visibilities.NAME]`

Visibility levels of the project's own, beside the built-in `public`,
`draft` and `private`. The levels form a partial order: a level is above the
levels its `above` names (and whatever those are above); `draft` is above
`public`, and `private` is above every level. A profile with
`visibility = "NAME"` writes the entries of that level and of every level
below it.

```toml
[visibilities.shared]           # a wider circle
above = ["public"]
[visibilities.collab]           # close collaborators
above = ["shared"]

[profiles.shared]
visibility = "shared"           # public + shared
output = "output/shared"
[profiles.collab]
visibility = "collab"           # public + shared + collab
output = "output/collab"
```

| Key | Default | Meaning |
|---|---|---|
| `above` | `[]` | the levels directly below this one. With none, the level is related only to `private` |

An entry takes a level with `helia.meta(visibility: "collab")`. Two levels
neither of which is above the other (two collaborations, each above
`public`) are separate: a profile built for one writes nothing of the other.
A level's name is lowercase letters, digits and `-`. An unknown level
anywhere (`above`, a profile, `default-visibility`), a cycle, or `above` on
a built-in level is `E-CONFIG`; an entry of an undeclared level is
`E-VISIBILITY` and no profile writes it.

What holds between `public` and `private` holds between any two levels: a
profile's pages, queries, backlinks, search index, feeds, `facts.json` and
generated tag pages name only entries it writes, and an entry may not link
to, transclude, cite or import an entry that some profile writing it leaves
out (`E-VISIBILITY`): a `shared` entry may name a `public` one, not a
`collab` one.

## `[build]`

| Key | Default | Meaning |
|---|---|---|
| `pretty-urls` | `false` | `/<id>/` instead of `/<id>.html` |
| `feed` | `false` | write the 50 newest dated entries as an Atom feed (`feed.xml`, which pages advertise first) and as a JSON Feed (`feed.json`); `rss` is an older name |
| `feed-exclude-kinds` | `[]` | kinds left out of the feeds, with the kinds extending them (`["reference", "person", "venue"]` keeps a reference manager's catalogue out) |
| `feed-digest` | `false` | one feed item per weekly reflection (`@base/weekly`): the reflection, then the entries dated since the previous one; later entries wait for the next reflection (`W-FEED-REFLECTION` once the newest is a week old) |
| `default-profile` | see above | profile used when none is given |

## `[pdf]`

| Key | Meaning |
|---|---|
| `preamble` | ID of an entry whose exported `preamble` (typst source) is printed before every export, ahead of the kind's own preamble |

## `[theme]`

| Key | Meaning |
|---|---|
| `css` | stylesheets included after the base theme, typically overriding its color tokens |
| `site-name` | text of the top bar's home link (default `⌂ Home`), e.g. the site's or author's name |
| `nav` | top bar links after the home link: entry IDs (shown by title; skipped where the profile does not write the entry) or `{ label = "..", url = ".." }` |
| `topbar` | whether pages open with the top bar (home link, `nav`, search button); default `true`. A profile's `topbar` overrides it: `topbar = false` here and `topbar = true` under `[profiles.public]` keeps the bar on the published site and off a personal build. Without the bar the search button moves to the page header, and search still opens with `/` or `Ctrl+K`. |

## `[externs]`

| Key | Default | Meaning |
|---|---|---|
| `allow-network` | `false` | let externs that declare `network: true` use it under the `public` profile |
| `concurrency` | `4` | default per-extern concurrency limit |

## `[captures]`

| Key | Meaning |
|---|---|
| `forge-url` | capture source (as written) → URL template with `{commit}`, `{path}`, `{start}`, `{end}` |

## `[highlight]`

| Key | Meaning |
|---|---|
| `tree-sitter` | languages highlighted with bundled tree-sitter grammars, in addition to syntect's |

## `[math]`

How `$...$` math is written into site pages ([Rendering](rendering.md#math)).
PDF export and the editor preview always use typst's own layout.

| Key | Default | Meaning |
|---|---|---|
| `html` | `"mathml"` | `"mathml"`: typst's MathML, with a per-formula fallback to SVG for what MathML cannot express; `"svg"`: every formula as typst's SVG |

```toml
[math]
html = "svg"
```

## `[serve]`

| Key | Default | Meaning |
|---|---|---|
| `port` | `1313` | port of `helia serve` |
| `edit-command` | none | command the served site runs to open an entry in your editor; `{path}` and `{line}` are substituted |

## `[widgets]`

| Key | Default | Meaning |
|---|---|---|
| `inline-props-limit` | `8192` | widget props whose JSON is longer (in bytes) are written to `widgets/data/<hash>.json` and referenced by the mount element (`data-props-src`) instead of being inlined in the page |

## `[search]`

Site search ([Rendering](rendering.md#site-search)).

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` | write `search/` and put the search palette on every page; `false` also removes an earlier build's index |
| `exclude-kinds` | `[]` | kinds left out of the index (e.g. `["daily"]`) |
| `exclude-tags` | `[]` | entries with any of these tags are left out (e.g. `["noindex"]`) |
| `max-snippet-length` | `160` | snippet length in characters (at least 20) |
| `kind-weights` | `{}` | ranking weight per kind, in percent (others 100), e.g. `{ reference = 50 }` lists notes before references that match as well |

## `[tags]`

| Key | Default | Meaning |
|---|---|---|
| `pages` | `false` | give every tag a page: for each tag some entry carries, with no entry `<prefix><tag>`, a generated entry of that ID |
| `kind-module` | `"tag-kind"` | the entry exporting the tag kind the generated pages apply |
| `kind` | `"tag"` | that kind's name |
| `prefix` | `"tag-"` | the page ID of tag `t` is `<prefix><t>` (`@base/note` links header tags and Related's shared tags to `tag-<t>` when it exists) |

A generated page's source is the kind applied to `title` and `name` (the
tag), so the kind decides what it lists. A hand-written entry of that ID
always replaces it. It is `public` when a public entry carries the tag, else
`private`, so a tag only private entries carry never reaches a public build,
not even its name. Pages follow edits in watch mode: a new tag gets its page,
a tag nothing carries any more loses it.

## `[calendar]`

A `[calendar]` table makes `helia build` write `calendar.ics` (RFC 5545), a
read-only feed any calendar application can subscribe to at
`<base-url>/calendar.ics` ([Widgets](widgets.md#persistent-data)).

| Key | Default | Meaning |
|---|---|---|
| `enabled` | `true` when the table exists | write `calendar.ics` |
| `query` | none | Datalog program whose first column selects entries exported as all-day events on their `date` (e.g. `?X -: kind ?X "daily"`) |
| `include-done` | `false` | also export done and cancelled todos |
| `name` | the base URL | the calendar's display name |

Todos with a `scheduled` or deadline (`due`) date become `VTODO`s: `DTSTART`
and `DUE`, `RRULE` for repeaters and habits ([Tasks](tasks.md#agendas)), `STATUS` from `status`
(`NEEDS-ACTION`, `IN-PROCESS`, `COMPLETED`, `CANCELLED`), `PRIORITY` from
`priority` (1, 5, 9), `CATEGORIES` from tags, `URL` of the entry page
(needs `[project] base-url`), and a stable `UID` from the entry ID. Only
entries the profile publishes are exported. `DTSTAMP` is the build date
(`HELIA_NOW`, else midnight of `HELIA_TODAY` or today), so the file only changes
when its content or the date does.

## `[time]`

Clock timestamps and completion logs ([Tasks](tasks.md#time-zones)).

| Key | Default | Meaning |
|---|---|---|
| `zone` | `"local"` | offset of new timestamps: `"local"` (the system zone, DST-aware), `"UTC"`, or a fixed `"+02:00"`; stored timestamps without an offset are read in it |
| `clock-stale-hours` | `12` | a running clock older than this is stale (`helia clock status`) |

## `[external]`

External sources ([External sources](external-sources.md)). Builds never
use the network; these keys govern `helia external refresh` and `helia build
--fetch`.

| Key | Default | Meaning |
|---|---|---|
| `user-agent` | `helia/<version> (..)` | `User-Agent` of every request; put a contact address here |
| `rate-limit-ms` | `1000` | minimum delay between two requests to the same host |
| `timeout-secs` | `30` | per-request timeout |
| `refresh-days` | `30` | refresh policy of sources that declare none |
| `respect-robots` | `true` | honour `robots.txt` `Disallow` rules for our user agent |
| `allow-hotlink-images` | `false` | keep images of fetched pages as remote `<img>`s; otherwise they become links |
| `publish-content` | `true` | write `<id>.content.json` next to every page, so other Helianthus projects can transclude entries |
| `max-bytes` | `20971520` | largest document fetched |

`HELIA_HTTP_REWRITE="https://ncatlab.org=http://127.0.0.1:8080;..."` sends
requests for a URL prefix elsewhere (a mirror, or a test server) without
changing the URLs snapshots are keyed by and pages link to.

## `[references]`

`helia ref add` / `helia ref import` ([CLI](cli.md#reference-import)).

| Key | Default | Meaning |
|---|---|---|
| `dir` | `"references"` | directory under the first entries root for new entries |
| `key-scheme` | `"{author}{year}{firstword}"` | citation keys: `{author}` (first author's family name, ASCII lowercase), `{year}`, `{firstword}` (first title word that is not a stop word), `{title}` (first three) |
| `pdf-dir` | `"pdfs"` | directory under the first assets root for fetched PDFs |
| `fetch-pdf` | `true` | fetch open-access PDFs |
| `unpaywall-email` | none | when set, ask Unpaywall for open-access PDFs of DOIs (its terms require an email) |
| `contact-email` | none | when set, sent as `mailto` to the Crossref and OpenAlex "polite pools" by the reference search (`helia ref search`, `@base/paper-search`); nothing is sent otherwise |
| `link-people` | `true` | write authors as the IDs of entries of `person-kind`: the same ORCID, else the same name (title, `cite-as` or `aliases`, diacritics and case ignored), else the only person with the same first and last name |
| `create-people` | `true` | an author nothing matches gets a new entry from the person kind's default skeleton (ID: the name's ASCII letters, `maxsnew`; in the directory most people live in; empty placeholder fields dropped) |
| `person-kind` | `"person"` | the kind of person entries (linking is off when the project has no such kind) |
| `person-aliases` | none | a JSON object mapping names sources write to the names the project uses (`{"Matt Might": "Matthew Might"}`), relative to the project root |
| `link-venues` | `true` | set `venue` to an entry of `venue-kind`: a PACMPL paper's conference (its issue), else the conference (Crossref's event) or the container against each venue's title, `name` and `aliases`; an arXiv preprint is at `arxiv` |
| `create-venues` | `true` | a venue nothing matches gets a new entry from the venue kind's skeleton when its short name is known (a conference acronym, a PACMPL issue, pldb's venue, a journal's name) |
| `venue-kind` | `"venue"` | the kind of venue entries |
| `fetch-abstract` | `true` | a missing abstract from OpenAlex, then Semantic Scholar (only when their title agrees) |
| `fetch-bibliography` | `true` | fetch each new reference's bibliography (as `helia ref bibliography`) |
| `pldb-lookup` | `true` | look the work up in [pldb](https://pldb.kirancodes.me) (by DOI, dblp key or exact title); when found, its authors (dblp's names), venue, abstract and awards are preferred, `pldb` (its page) and `pdf-url` (its open-access copy, linked) are written, and where it disagrees with the primary source is reported |

Endpoints can be overridden with `HELIA_ARXIV_API`, `HELIA_ARXIV_PDF`,
`HELIA_CROSSREF_API`, `HELIA_DOI_RESOLVER`, `HELIA_UNPAYWALL_API`, `HELIA_DBLP`,
`HELIA_OPENALEX_API`, `HELIA_S2_API`, `HELIA_OPENCITATIONS_API` and `HELIA_PLDB_API`.

## `[actions]`

| Key | Default | Meaning |
|---|---|---|
| `allow-network` | `false` | actions may run network ops (`ref.add`, e.g. the base `add-paper` action); without it they are refused, dry runs excepted ([Actions](actions.md)) |

## `[links]`

```toml
[links]
types = ["@base/links"]   # entries whose exported link types apply project-wide, first wins
```

See [Link types](links.md).

## `[encryption]`

```toml
[encryption]
recipients = ["age1..."]            # age X25519 public keys that can read encrypted entries
identity = "~/.config/helia/age.key"   # your secret key file (never commit it); $HELIA_AGE_IDENTITY wins
```

See [Encryption](storage.md#encryption).

## Overriding the base library

The base library (kinds, layouts, externs, `rules.dl`, theme) is resolved
from the copy shipped with helia, unless the project has its own `base/`
directory or `[project] base` points elsewhere. To change a base kind
without replacing the library, declare your own kind that `extends` it (see
[Kinds](kinds.md)); to change a base extern, copy its entry into your project
under a new ID.
