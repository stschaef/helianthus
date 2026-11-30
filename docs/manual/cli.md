# CLI and daemon API

## Commands

The commands mirror Forester's:

| Command | Does |
|---|---|
| `helia build [--profile NAME] [--watch] [--pdf] [--tangle]` | Build the project into the profile's output directory; `--watch` keeps rebuilding; `--pdf` also exports entries whose kind sets `pdf.export`; `--tangle` also runs `helia tangle` |
| `helia serve [--profile NAME] [--port N] [--no-server] [--print-json] [--allow-edit]` | Build, watch, and serve the output with live reload and the HTTP API; `--no-server` watches without serving; `--allow-edit` enables mutating API methods |
| `helia check [--strict] [--json]` | Report diagnostics without writing output (externs still run and are cached, so extern failures are reported); exits nonzero on errors, and with `--strict` on warnings |
| `helia new --kind KIND [--skeleton NAME] [--title T] [--field K=V]... [--print-path]` | Allocate the next ID, write the kind's skeleton with placeholders filled, optionally set fields |
| `helia query 'PROGRAM' [--json]` | Run a Datalog program against the project's facts |
| `helia set ID FIELD VALUE` | Rewrite one metadata field of an entry in place |
| `helia get ID [FIELD]` | Print an entry's metadata, or one field |
| `helia capture refresh [SOURCE]` | Fetch remote capture sources and re-resolve branches |
| `helia pdf ID [--out PATH] [--depth N] [--profile NAME]` | Export one entry as PDF ([PDF export](pdf.md)) |
| `helia gc` | Remove store objects no fact references |
| `helia tangle [--out DIR] [FILE...] [--line-directives\|--no-line-directives] [--dry-run] [--json]` | Write the files assembled from literate chunks (only changed files); see [Literate programming](literate.md) |
| `helia detangle FILE [--dry-run] [--json]` | Map edits of a tangled file (with line directives) back to the entries |
| `helia typst fetch [PACKAGE]` | Fetch typst packages into the package cache |
| `helia daemon [--socket PATH] [--profile NAME] [--no-watch]` | Run the daemon on a Unix socket (default `.helia/daemon.sock`; stop with SIGTERM or Ctrl-C) |
| `helia lsp` | Run the language server |
| `helia fmt [PATH...] [--check] [--stdin] [--lines A:B\|--range A:B] [--width N]` | Format `.hel` sources: `#helia.meta` one argument per line, overlong paragraphs refilled ([Formatting](fmt.md)) |
| `helia apply FILE.json [--force] [--dry-run] [--json]` | Apply widget edits downloaded from the edit outbox (`helia-edits.json`, or `-` for stdin): all-or-nothing, refusing edits whose field changed since the page was built unless `--force` ([Widgets](widgets.md#persistent-data)) |
| `helia calendar export [--profile NAME] [--query Q] [--include-done] [--out PATH]` | Print the `calendar.ics` feed of todos with due dates (and entries a query selects) |
| `helia search QUERY [--json] [--limit N] [--profile NAME]` | Full-text search of what a profile publishes, with the site search index and ranking ([Site search](rendering.md#site-search)): words (the last also as a prefix) and filters `tag:V`, `kind:V`, `author:V`; prints ID, title, kind, tags, link and snippet, or the hits as JSON |
| `helia build --fetch` | Build; if external pages had no snapshot, fetch them and build again (needs `[externs] allow-network = true`) ([External sources](external-sources.md)) |
| `helia external refresh [SOURCE] [PAGE] [--force] [--missing] [--json]` | Fetch the external pages builds asked for into the store (respecting each source's `refresh` policy unless `--force`) |
| `helia external status [--json]` | List the external pages builds asked for, with snapshot dates |
| `helia ref add INPUT... [--key K] [--no-pdf] [--force] [--json]` | Add `reference` entries from arXiv IDs, DOIs, DBLP keys or publisher URLs, fetching open-access PDFs ([Reference import](#reference-import)) |
| `helia ref import FILE.bib [--rename] [--force] [--json]` | Turn every item of a BibTeX file into a `reference` entry |
| `helia ref search QUERY [--limit N] [--source S]... [--json]` | Search arXiv, Crossref, OpenAlex, Semantic Scholar and DBLP; merged, ranked hits with the `helia ref add` input of each ([Reference search](external-sources.md#reference-search)) |
| `helia action list [--json]` | The actions declared in the project and the base library ([Actions](actions.md)) |
| `helia action run NAME [--param K=V]... [--dry-run] [--force] [--json]` | Evaluate an action to edits and apply them (or preview them) |
| `helia clock in ID [--at TIME]` / `helia clock out [--at TIME]` / `helia clock status` / `helia clock cancel` (all `--json`) | Clock in and out of entries; the running clock is `.helia/clock.json`, intervals are appended to the entry's `clock:` list ([Clocking](tasks.md#clocking)) |
| `helia clock report [--range R \| --from D --to D] [--by entry\|tag\|day] [--json]` | Clocked time per entry, tag or day (default: this week, by entry) |
| `helia encrypt ID... \| --marked` / `helia encrypt --stdin FILE` | Encrypt entries to `<id>.hel.age` (verified round trip, plaintext removed), or stdin into an encrypted file ([Encryption](storage.md#encryption)) |
| `helia decrypt ID\|FILE [--stdout]` | Print the plaintext, or turn the entry back into `<id>.hel` |
| `helia encryption status\|rekey\|check --staged\|keygen --out PATH` | Encrypted entries and warnings; re-encrypt to the current recipients; the pre-commit check; a new identity |
| `helia hook install pre-commit [--force]` | Install the git hook running `helia encryption check --staged` |
| `helia migrate-ext [--dry-run]` | Rename entries still named `<id>.fx` / `<id>.fx.age` (from before the rename to Helianthus) to `<id>.hel` / `<id>.hel.age` and a `forest.toml` to `helia.toml` (its `[forest]` table to `[project]`), with `git mv` for files git tracks, and move a `.fx/` state directory to `.helia/` ([Migrating from fx](migration.md#from-fx-before-the-rename-to-helianthus), [from the Forester vocabulary](migration.md#from-the-forester-vocabulary)) |

`helia build`, `check`, `new`, `query`, `search`, `set`, `get`, `pdf`, `gc`, `apply`, `capture
refresh`, `external refresh`, `ref add|import|search`, `action list|run` and `clock` connect to a running daemon (`helia daemon`, or `helia serve`, which also
listens on the socket) if there is one, and otherwise run the compiler
in-process; `--no-daemon` forces in-process.

## Daemon API

JSON-RPC 2.0, over a Unix socket (`helia daemon`) and over HTTP at `/api` while
serving (notifications as server-sent events at `/api/events`). The HTTP
API binds to loopback only, and mutating methods (`entry.create`,
`entry.set`, `edits.apply`, `capture.refresh`, `external.refresh`, `ref.add`, `ref.fetch_pdf`, `ref.import`, `gc`, `build.run`, `entry.source.set`) are
refused unless `helia serve --allow-edit` is given. Wire details (framing,
error codes, JSON schemas of every method, the Rust client) are in
`crates/helia-daemon/README.md`. The daemon offers every CLI operation,
plus:

| Method | Returns |
|---|---|
| `entries.list(filter?, sort?, fields?)` | IDs with title, kind, mtime, visibility, and the metadata `fields` asked for |
| `entry.get(id)` | source text and parsed metadata |
| `entry.facts(id)` | the facts the entry emits |
| `entry.backlinks(id)` | from the `backlink` relation |
| `entry.render(id, profile?)` | body HTML, for previews |
| `entry.pdf(id, depth?, profile?)` | path of the exported PDF in the store |
| `entry.create(kind, skeleton?, fields)` | allocates an ID, writes the skeleton, returns the path |
| `entry.set(id, field, value)` | rewrites the `helia.meta` call in place, preserving formatting |
| `meta.edit(text, field?, value? \| add_tag? \| remove_tag?)` | the byte-range edits that would make that change to the `helia.meta` call of a text (an editor's unsaved buffer); writes nothing |
| `config.get()` | the project's root, entry and asset directories, author and `[references]` settings |
| `entry.diagnostics(id?)` | current diagnostics |
| `link.resolve(text, from?)` | resolves a link target as the compiler would |
| `kinds.list()` | kinds with their fields and skeletons |
| `query.run(program, shape?)` | rows |
| `search.run(query, limit?, profile?)` | ranked hits `{id, title, kind, tags, date, url, href, score, heading, snippet, highlights}` from the profile's search index, with the site palette's ranking (`limit` defaults to 20) |
| `capture.refresh(source?)` | refreshes remote branches |
| `external.refresh(source?, page?, force?, missing?)` | fetches external-source pages into the store; rebuilds when a snapshot changed |
| `external.status()` | the external pages builds asked for, with snapshot dates |
| `ref.add(inputs, key?, no_pdf?, force?)` | reference import (as `helia ref add`) |
| `ref.fetch_pdf(id, force?, from?, email?)` | a reference entry's open-access PDF fetched later (or a local file taken), written to the PDF directory and named in its `pdf` field; `{status, pdf, path, source, notes, landing}` |
| `ref.import(file, rename?, force?)` | BibTeX import (as `helia ref import`; `file` is an absolute path) |
| `ref.search(query, limit?, sources?)` | `{query, hits, sources}`: the reference search aggregator (as `helia ref search`); read-only, allowed over HTTP |
| `action.list()` | the declared actions `{name, entry, description, permission, params}` |
| `action.run(name, params?, dry_run?, force?)` | evaluates and applies an action; writes need `--allow-edit` over HTTP, network actions `[actions] allow-network` ([Actions](actions.md)) |
| `watch.subscribe()` | a stream of `rebuilt`, `diagnostics` and `ready` events |
| `build.status()` | graph statistics and timing of the last build |
| `edits.apply(edits, force?, dry_run?)` | applies widget edits (what `helia apply` and, under `--allow-edit`, the widget runtime send); reports per-edit results and conflicts |

`entry.set` (and `helia set`; `edits.apply` and `helia apply` are batches of it and
`entry.create`) is the only operation that edits source, and it
edits by syntax tree, never by regular expression: only the target field
changes, comments and spacing are preserved. `meta.edit` is the same edit
for a text the daemon does not own (an editor's buffer with unsaved
changes): it answers with the edits and writes nothing.

Editor modes are thin clients of this API and never parse entry files
themselves. The Forester-org workflows map onto it: finding entries is
`entries.list`, capturing a new note is `entry.create`, an agenda is
`query.run` over the `todo` relation, and cycling a todo's status is
`entry.set`. The API is extended only through kinds: a new kind's fields and
skeletons appear in `kinds.list` and are usable by `entry.create` and
`entry.set` at once.

## Reference import

Fetches made for references (`ref add`, `ref.fetch_pdf`: every service asked,
every URL an answer or a landing page names, every redirect) never reach this
machine or the local network: names are resolved once and only public
addresses are connected to (loopback, link-local, RFC 1918, `fc00::/7`,
`100.64.0.0/10`, multicast, reserved, and their IPv4-mapped forms refused), no
proxy is used, an API answer or page is read at most 8 MiB in 20 s and a PDF
100 MiB in 120 s. Tests let a daemon reach their own mock server with
`HELIA_TEST_LOOPBACK_ALLOW=127.0.0.1:PORT` in its environment (loopback
addresses only; nothing else sets it).

`helia ref add INPUT...` resolves each input and writes an entry of the
`reference` kind (the project's own, when it declares one) as
`<first entries root>/<[references] dir>/<key>/<key>.hel` (default
`entries/references/`), named by a citation key:

| Input | Resolved through |
|---|---|
| `arXiv:2301.00001`, `2301.00001v2`, `math/0601001`, `https://arxiv.org/abs/..` or `/pdf/..` | the arXiv API (`export.arxiv.org/api/query`) |
| `doi:10.1145/3729281`, `10.1145/3729281`, `https://doi.org/..` | Crossref (`api.crossref.org/works/<doi>`), falling back to DOI content negotiation (`Accept: application/x-bibtex`) |
| a URL with a DOI in its path: `dl.acm.org/doi/..`, `link.springer.com/article/..`, ... | the DOI, then Crossref (the landing page is not fetched) |
| any other URL: `ieeexplore.ieee.org/document/..`, repositories, journal pages | the page's Highwire `citation_*` meta tags (`citation_title`, `citation_author`, `citation_date`, `citation_doi`, `citation_pdf_url`, ...) and its DOI (then Crossref) |
| `dblp:conf/popl/Key23` | DBLP's BibTeX record |

The entry carries `title`, `entry-type`, `author`, `year`, `month`,
`container`, `publisher`, `volume`, `pages`, `doi`, `url`, `eprint`,
`abstract` and the `bibtex` item (the source's, or generated), plus a
comment saying where it came from. Keys follow `[references] key-scheme`
(default `{author}{year}{firstword}`: `schaefer2025intrinsic`); a taken key
gets `a`, `b`, ... appended, and `--key K` with a taken `K` is
`E-ID-COLLISION`. An input whose DOI or arXiv ID is already in the project
is reported as existing (`--force` writes anyway).

**PDFs** are fetched only when openly available: always from arXiv; from a
landing page's `citation_pdf_url` when it answers with a PDF without
authentication (a login page means no PDF); from Unpaywall
(`api.unpaywall.org`) only when `[references] unpaywall-email` is set.
Nothing else: no cookies, no scraping, no access-control workarounds. A PDF
is written to `<first assets root>/<[references] pdf-dir>/<key>.pdf`
(default `assets/pdfs/`) and linked from the entry as
`pdf: helia.asset("pdfs/<key>.pdf")`. `--no-pdf` or `[references]
fetch-pdf = false` skip it. The open-access copies OpenAlex, Semantic Scholar
and pldb list are tried last, and kept only when the PDF's first two pages
carry the title (checked with `pdftotext`; without it they are skipped).

**Finishing the entry.** Each new reference (from `ref add` or `ref
import`) is also, as far as the sources allow ([configuration](configuration.md#references)):

- looked up in [pldb](https://pldb.kirancodes.me) (by DOI, dblp key or
  exact title): when found, its authors, venue, abstract and awards are
  preferred, `pldb` and `pdf-url` are written, and where it disagrees with
  the primary source (title, year, authors, venue) is reported;
- given a missing abstract (OpenAlex, then Semantic Scholar);
- linked to the project: each author to a person entry (by ORCID, name,
  `cite-as` or `aliases`; a new one from the person kind's skeleton when
  nothing matches), its venue to a venue entry (a new one when the short
  name is known);
- given its bibliography (`<key>.bib`, as `helia ref bibliography`).

The report is one line per input: the entry, how many authors were linked
and created (with the new IDs), the venue, where the abstract came from, the
PDF, the bibliography, whether pldb has it, and what is left to do by hand
(`--json` gives every field).

`helia ref import FILE.bib` (a Zotero or JabRef export, say) writes one entry
per item, named by the item's key; fields are read with hayagriva (as the
`[project] bibliography` loader does) and the verbatim item is kept in
`bibtex`. A key that is already an entry ID or bibliography key fails with
`E-ID-COLLISION` unless the item's DOI or arXiv ID shows it is the same
work (reported as existing) or `--rename` is given. Import makes no
network requests.

**Citation data.** Every reference page (hand-written, imported, or a
`[project] bibliography` item) has a "Cite" section: tabs for the BibTeX
item (the `bibtex` field re-keyed to the entry ID, else generated from the
fields with TeX specials escaped), the same item as hayagriva YAML (read by
typst's `#bibliography`, produced by hayagriva from that BibTeX) and the
`@key` / `\cite{key}` forms, with a copy button and download links. `helia
build` writes `<id>.bib` and `<id>.yml` next to the page. Without
JavaScript the section shows the BibTeX, the YAML collapsed and the links.
The `@base/library` widget's "BibTeX" button copies the same item.

`helia export --to bib` (or `--to hayagriva`) writes every reference of the
profile to `references.bib` (`references.yml`), sorted by key; `--query '?X
-: tag ?X "thesis"'` selects a subset (first column), `--out` and
`--stdout` choose the destination.

## Language server

`helia lsp` is a client of the daemon and ships with helia. It provides:

- diagnostics;
- go to definition for imports and links;
- hover with an entry's title and metadata;
- completion of entry IDs after `@` and inside `helia.link`,
  `helia.transclude`, `helia.cite` (references only) and imports, of labels
  after `@id:`, of kind fields and their values inside `helia.meta`, and of
  tags (those of the entries in the same directory, then the most used).
  Entries are matched against IDs and titles, by prefix, word prefixes
  (`binse` for `binary-search-tree`) and subsequence, and ranked with notes
  before references, people and the like, then the same directory, entries
  already linked and recent edits; the best fifty are sent, marked
  incomplete, so the editor asks again as the prefix grows. A router thread
  answers these from a snapshot of the project's entries while the server
  compiles, so completion does not wait on diagnostics; the snapshot is
  rebuilt when the editor is idle;
- document symbols from headings and labels;
- formatting and range formatting ([Formatting](fmt.md));
- code actions: create a missing entry from a dangling link; cycle an enum
  field (such as a todo's status);
- rename, which refuses: IDs are immutable.

An Emacs mode (`clients/emacs/`) builds on the typst mode and eglot, with
commands for new entries, finding, querying, setting status and previewing.
