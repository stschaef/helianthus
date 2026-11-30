# helia-daemon

The resident helia compiler behind a JSON-RPC 2.0 API (see
[CLI and daemon API](../../docs/manual/cli.md#daemon-api)). One `helia_build::Project` lives behind a mutex; a file watcher rebuilds it
on change; requests arrive over a Unix socket (`helia daemon`, `helia serve`) or
HTTP (`helia serve`, at `/api`); subscribers receive `ready` / `rebuilt` /
`diagnostics` notifications.

```sh
helia daemon [--socket PATH] [--profile P] [--no-watch] [--no-build] [--print-json]
helia serve [--profile P] [--port N] [--allow-edit] [--print-json]   # HTTP /api + /api/events, and the socket
```

`helia build`, `check`, `new`, `query`, `set`, `get`, `pdf`, `gc` and `capture
refresh` use the daemon when its socket accepts connections (same output
and exit codes as in-process); `--no-daemon` / `HELIA_NO_DAEMON=1` forces
in-process, `HELIA_VERBOSE=1` logs the choice, `HELIA_DAEMON_SOCKET` overrides the
socket path.

## Transport

- **Socket**: `<project-root>/.helia/daemon.sock` by default, created with mode
  0600 (the socket is trusted: every method is allowed). On start a live
  socket is an error ("a daemon is already running"), a stale one (nobody
  listening) is replaced. SIGTERM, SIGINT and SIGHUP stop the daemon and
  remove the socket. Unix socket paths are limited to ~107 bytes; use
  `--socket` for projects at very deep paths.
- **Framing**, detected per message: a message starting with `{` or `[` is
  one line of JSON (newline-delimited, the default; what the Emacs client
  sends); anything else is read as `Content-Length: N\r\n\r\n` + N bytes (as
  LSP). Responses and notifications use the framing of the last request on
  the connection. Content-Length bodies are pure ASCII (non-ASCII characters
  escaped as `\uXXXX`), so clients that count characters stay in sync.
- **HTTP** (`helia serve`, bound to 127.0.0.1): `POST /api` with
  `Content-Type: application/json` (a JSON-RPC request or batch; 200, or
  204 for notifications only); `GET /api/events` is a server-sent-event
  stream (`event: <method>`, `data: <params>`; first event `subscribed`).
  Requests whose `Host` is not loopback (DNS rebinding) or whose `Origin`
  is not a loopback origin get 403; other content types get 415; mutating
  methods get error `-32001` unless `helia serve --allow-edit`. Over HTTP,
  `query.run` defaults to the served profile's fact view.
- JSON-RPC 2.0 throughout: named (object) or positional (array, in the
  order of the table below) params, notifications (no `id`, no answer),
  batches. For optional scalar params, `null`, `{}` and `""` mean absent
  (the Emacs client encodes `nil` as `{}`).

## Methods

Every method has a schema file `schema/<method>.json` (`params`, `result`,
`mutating`); shared shapes are in `schema/defs.json`, notifications in
`schema/notifications.json`. `helia_daemon::schema` embeds them with a small
validator; the contract tests validate real responses against them.

| Method | Params | Result | Mutating |
|---|---|---|---|
| `entries.list` | `filter?` `{kind, tag, visibility, text, include_base}`, `sort?` `id`\|`title`\|`date`\|`mtime`, `fields?` (field names) | `[{id, title, kind, visibility, path, tags, date, mtime, fields?}]` (`fields`: the ones asked for that the entry has; a todo's `status` and `due` from its `todo` fact) | |
| `entry.get` | `id` | `{id, kind, path, visibility, meta, source, overlay}` | |
| `entry.facts` | `id` | `[{relation, args}]` (entry refs as `{id, title}`) | |
| `entry.backlinks` | `id` | `["id", ...]` | |
| `entry.render` | `id`, `profile?` | `{html}` (body HTML) | |
| `entry.pdf` | `id`, `depth?`, `profile?` | `{path, hash, size, cached, diagnostics}` (path in the store) | |
| `entry.create` | `kind`, `skeleton?`, `fields?` (`{name: value}` or `[[name, value]]`), `title?` (or `fields.title`) | `{id, path, cursor}` (absolute path; `cursor`: byte offset of `$CURSOR`) | yes |
| `entry.set` | `id`, `field`, `value`, `expr?` | `{path, changed}` | yes |
| `entry.diagnostics` | `id?` | `[DiagnosticItem]` | |
| `edits.apply` *(ext.)* | `edits` (array, `{edits: [..]}` document, or one edit), `force?`, `dry_run?` | `{ok, dry_run, force, applied, unchanged, conflicts, errors, results: [{index, op, status, id?, field?, path?, message?, expected?, actual?}], paths}`; all-or-nothing, conflicts are results (not errors) | yes |
| `action.list` *(ext.)* | | `[{name, entry, description, permission, params: [{name, type, optional, default, description?}]}]` (docs/manual/actions.md) | |
| `action.run` *(ext.)* | `name`, `params?`, `dry_run?`, `force?` | `{action, entry, permission, edits, ok, dry_run, force, applied, unchanged, conflicts, errors, results, paths}`; over HTTP a writing run needs `--allow-edit` and a network action `[actions] allow-network` (else `-32001`); unknown action / bad params `-32602` | dynamic |
| `ref.search` *(ext.)* | `query`, `limit?` (10), `sources?` | `{query, hits: [{title, authors, venue, year, abstract, doi, arxiv, url, pdf, citations, sources, input, score}], sources: [{name, status, count, error?, ms}]}` (helia-external `search`) | |
| `entry.source.set` *(ext.)* | `id`, `text` | `{id, overlay, diagnostics}` | yes |
| `entry.source.clear` *(ext.)* | `id` | `{id, overlay, diagnostics}` | yes |
| `meta.edit` *(ext.)* | `text`, `field?` (`tags`), one of `value` (with `expr?`, `id?` for the field's type) \| `add_tag` \| `remove_tag`, or none to read | `{edits: [{start, end, text}], meta, value, tags}`: byte ranges of `text` that make the change, for an editor's unsaved buffer; nothing written | |
| `config.get` *(ext.)* | | `{root, entries, assets, id_prefix, author, default_visibility, unlisted_tags, references: {dir, pdf_dir, unpaywall_email}}` (directories absolute) | |
| `ref.fetch_pdf` *(ext.)* | `id`, `force?`, `from?` (absolute path of a local PDF), `email?` (Unpaywall) | `{status (fetched\|exists\|none), pdf, path, source, notes, landing}`; the fetch runs without holding the project | yes |
| `link.resolve` | `text`, `from?` | `{id, label, exists, label_exists, title, kind, path, href}` | |
| `kinds.list` | | `[{name, extends, defined_in, fields: [{name, type, values, optional, default}], relations: [{name, columns}], skeletons: {name: text}, pdf_export}]` | |
| `query.run` | `program`, `shape?` (`{column: type}`), `profile?`, `format?` `json`\|`text` | rows `[{column: term}]` (entry refs as `{id, title}`), or the CLI table (text) | |
| `search.run` | `query`, `limit?` (20), `profile?` | hits `[{id, title, kind, tags, date, url, href, score, heading, snippet, highlights}]`, best first (ranking of `crates/helia-search/README.md`, same as the site palette) | |
| `clock.in` *(ext.)* | `id`, `at?` (`HH:MM` or `YYYY-MM-DDTHH:MM[±HH:MM]`) | `{id, start, already, closed?}` (`closed`: the interval of a clock that was running elsewhere) | yes |
| `clock.out` *(ext.)* | `at?` | `{id, start, end, minutes, path}`; appends to the entry's `clock:` list, rebuilds | yes |
| `clock.status` *(ext.)* | | `{running, stale, id?, title?, start?, minutes?, reason?, today_minutes?}` | |
| `clock.cancel` *(ext.)* | | `{cancelled: {id, start} \| null}` | yes |
| `clock.report` *(ext.)* | `range?`, `from?`, `to?`, `by?` (`entry`\|`tag`\|`day`) | `{from, to, by, rows: [{key, title?, minutes}], total}` | |
| `capture.refresh` | `source?` | `[{source, branch, old, new}]` | yes |
| `watch.subscribe` | | `{subscribed, ready}` (socket only) | |
| `watch.unsubscribe` *(ext.)* | | `{subscribed, ready}` | |
| `build.status` | | graph statistics, `last_build` timings, `daemon: {version, pid, socket, profile, watching, ready, uptime_ms, requests, builds_watch, builds_rpc, subscribers, overlays}` | |
| `build.run` *(ext.)* | `profile?`, `pdf?` | build report (what `helia build` prints) | yes |
| `check.run` *(ext.)* | `strict?` | `{entries, errors, warnings, failed, diagnostics}` | |
| `gc` *(ext.)* | | `{kept, removed, removed_keys, freed_bytes}` | yes |
| `tangle.run` *(ext.)* | `out?`, `files?`, `line_directives?`, `dry_run?` | `{out, files: [{path, lang, lines, status, pieces}], written, unchanged, errors, diagnostics}` (what `helia tangle` does; docs/manual/literate.md) | yes |
| `chunk.eval` *(ext.)* | `id`, `anchor?`, `line?`, `profile?` | `{id, anchor, name, found, evaluated, status, results, text, end_line}`: the result of an evaluated chunk (`chunk(eval: true)`; docs/manual/literate.md) | |
| `render.fragments` *(ext.)* | `id` (or `{text}`), `kinds?`, `text?`, `color?`, `scale?`, `run?`, `buffer?`, `edits?`, `base?`, `version?`, `list?`, `size?`, `background?`, `have?`, `range?`, `priority?`, `stream?`, `sync?` | `{buffer, version, total, length, fragments: [FragmentItem], splice?, resync?, stats}` | |
| `render.math` *(ext.)* | `src`, `block?`, `color?`, `scale?`, `size?`, `background?` | `{kind, hash, svg, width, height, baseline?, error?}` | |
| `render.close` *(ext.)* | `buffer` | `{closed}` | |
| `entry.extract` *(ext.)* | `id`, `heading` (label, line, `byte:N`, `title:..` or `{label|line|offset|title}`), `kind?`, `new_id?`, `inherit_tags?`, `rewrite_external?`, `dry_run?` | `StructureReport`: `{op, dry_run, applied, new_id, deleted, files: [{path, id, action, to, before, after, diff}], diff, rewritten, broken, warnings, todos, paths}` (helia-build README, "Structure edits"); atomic | yes |
| `entry.inline` *(ext.)* | `id`, `transclusion` (line, `byte:N`, child ID or `{line|offset|child}`), `delete_child?`, `dry_run?` | `StructureReport` | yes |
| `entry.refile` *(ext.)* | `id`, `heading`, `to`, `after?`, `rewrite_external?`, `dry_run?` | `StructureReport` | yes |
| `todos.archive` *(ext.)* | `older_than?` (days or `30d`/`2w`/`3m`/`1y`), `mode?` (`move`|`tag`|`both`), `dir?`, `dry_run?` | `StructureReport` (`todos`: `[{id, title, status, date, from, to, tagged}]`) | yes |
| `encryption.status` *(ext.)* | — | `{recipients, identity, identity_ok, identity_error, passphrase, entries: [{id, path, decryptable, title, error}], marked_plaintext, warnings}` | no |
| `encryption.encrypt` *(ext.)* | `ids?`, `marked?` | `[{id, from, to}]` (plaintext removed after a verified round trip) | yes |
| `encryption.decrypt` *(ext.)* | `id`, `write?` | `{id, text}` (or `{id, path}` with `write`: back to plaintext `.hel`) | yes |
| `encryption.save` *(ext.)* | `path` (`*.hel.age`), `text` | `{path, id}` (editor saves; encrypted, verified, rebuilt) | yes |
| `encryption.rekey` *(ext.)* | — | `[{id, from, to}]` | yes |

`DiagnosticItem`: `{entry, path, code, severity, message, notes, range?,
line?, column?, end_line?, end_column?, rendered}`; lines and columns are
1-based, columns count UTF-8 bytes, `range` is the byte range, `rendered`
the human text (`error[E-..]: ..` with location).

**Builds.** The daemon builds its profile at start (`ready`), after every
change on disk (watcher, `rebuilt` with `cause: "watch"`), and after each
mutating request that changed something (`rebuilt` with `cause:
"request"`, published before the response is written). `entry.set` and
`entry.create` edit by syntax tree (`helia_build::edit`), preserving all other
formatting.

**Overlays** (`entry.source.set`, for the LSP's `didChange`): the entry's
in-memory source is replaced and re-elaborated; nothing is written. The
result carries the entry's diagnostics (and a `diagnostics` notification is
published when they changed). An overlay lasts until `entry.source.clear`,
`entry.set` on the entry, or a change of the file on disk; builds meanwhile
use it.


## Fragment previews (`render.fragments`)

Editor previews of math and islands, the helia counterpart of org-mode's
`org-latex-preview` (used by `clients/emacs/helia-preview.el`; `helia
render-fragments FILE --json` does the same in-process).

`FragmentItem`: `{start, end, kind, hash, name?, svg?, width?, height?,
baseline?, error?, pending?, cached?, deferred?}`. `start`/`end` are UTF-8
byte offsets into the text: an equation's range includes its `$`
delimiters; an island's range is its call expression from the `#`.
`kind` is `math` (`$x$`), `display` (`$ x $`), `typst` (an in-process
typst island) or `extern` (a command extern island, e.g. LaTeX/TikZ;
`name` is the extern). `svg` has `width`/`height` in pixels (`size`
pixels per em, default 16, times `scale`), `currentColor` replaced by
`color` (`#rgb`, `#rrggbb` or a name; anything else is `-32602`, since it is
written into the SVG), and an optional `background` rectangle.
`baseline` (inline math) is the distance in pixels from the image bottom up
to the text baseline, so an editor's ascent is `(height - baseline) /
height`. A typst error is an item with `error` (not an RPC error); a
command extern with no cached result is `pending` unless `run: true`
(slow externs are never run otherwise). `kinds` filters (`math`,
`display`, `typst`, `extern`, `equations`, `islands`, `all`).

How it stays cheap per keystroke:

- **Sessions.** Each `buffer` (default: `id`) keeps a
  `typst_syntax::Source`. `text` replaces it through `Source::replace`,
  `edits: [{start, end, text}]` (byte ranges, applied in order to the text
  at version `base`) through `Source::edit`; both reparse only the changed
  subtree. Equations come from the syntax tree alone. Without `text` or
  `edits` the entry's current source (file or overlay) is used. A wrong
  `base`, an unknown buffer or an edit that splits a character answers
  `{resync: true}`: send the full text. `render.close` drops a session (at
  most 64 are kept).
- **Islands** come from the entry's second-pass content
  (`helia_build::Project::entry_islands`, memoized by the build graph), are
  recomputed on full requests and reused across `edits`, and are located
  at the smallest markup-level call containing one of their string
  arguments. `sync: true` first makes the session text the entry's overlay
  (as `entry.source.set`; refused over HTTP without `--allow-edit`) so
  islands reflect an unsaved buffer.
- **Fragment cache.** Every fragment's `hash` is `blake3(kind, source or
  extern key, color, background, scale, size)`; an LRU of 8192 rendered
  fragments answers repeats (undo, other buffers) without typst. Misses
  are typeset in parallel (rayon) through the extern runner, whose store
  keeps typst results across daemon restarts and is shared with builds.
  `have: [hash]` lists what the client already holds: those items carry
  `cached: true` and no SVG.
- **Splices.** After `edits`, when `list` is the version of the list the
  client shows, the answer is `splice: [index, delete_count]` plus only the
  new fragments: the old list is mapped through the edits and the common
  prefix and suffix are left out, so an edit inside one formula returns one
  fragment and an edit in prose returns none. Otherwise the full list is
  sent. `range: [start, end]` returns only fragments intersecting it (and
  leaves the session's list alone).
- **Streaming.** With `stream: true` (socket only) only fragments in
  `priority: [start, end]` (the visible window) are typeset before
  answering; the others are `deferred` and arrive as
  `render.fragments.progress` notifications `{buffer, version, items:
  [{hash, svg, width, height, baseline?, error?}], done}` on the same
  connection (no `watch.subscribe` needed), in batches of 24; a newer
  full request for the buffer (which re-lists and re-defers what is still
  missing) stops them.

Measured on a 500-formula buffer (release build, 12 threads, a machine
shared with other builds; `cargo test --release -p helia-daemon --test
fragments_perf -- --nocapture`, round trips over the socket):

| | |
|---|---|
| cold, synchronous, all 500 new formulas | 250–700 ms (0.5–1.4 ms per fragment; typst in parallel) |
| cold, stream mode: first answer (40-line window typeset) | 40–90 ms; all streamed by 0.55–0.85 s |
| warm full list with SVGs (fragment cache hits) | 30–90 ms (mostly moving ~2 MB of SVG; server 5 ms) |
| warm full list, client holds every hash (`have`) | 3–6 ms (server 1.5 ms) |
| edit inside one formula (splice of 1, typeset 1) | mean 2–5 ms (server ~2 ms) |
| edit in prose (empty splice) | mean 1–4.7 ms (server ~1 ms) |
| `render.math` cache hit | 0.1–0.2 ms |

End to end in Emacs (`HELIA_PREVIEW_BENCH=1`, see `clients/emacs/README.md`)
the same file previews in 0.07–0.5 s to the first images and 0.25–1.3 s
for all 500 cold, 20–35 ms warm (client cache), and an edit inside one
formula shows its new image after 3–9 ms on average (target: < 50 ms).

## Notifications

After `watch.subscribe` a socket connection receives JSON-RPC notifications
(`{"jsonrpc":"2.0","method":..,"params":..}`):

| Method | Params |
|---|---|
| `ready` | `{profile, ids, changed, pages, written, errors, warnings, ms, cause}` (initial build) |
| `rebuilt` | same; `ids`: entries whose pages were rewritten; `changed`: paths relative to the root |
| `diagnostics` | `{id, path, items}`: the complete current diagnostics of one entry (`id: null`: configuration, rules, bibliography); empty `items` clears |
| `error` | `{message}` (the watcher failed) |
| `render.fragments.progress` | `{buffer, version, items, done}`: SVGs of deferred fragments (sent to the requesting connection of a `render.fragments` with `stream: true`; see above) |

`diagnostics` notifications carry the diagnostics of the daemon's builds,
which count only entries its profile publishes (and what those use);
`entry.diagnostics` and `entry.source.set` report any entry. They report changes relative to what was last
published; after subscribing, call `entry.diagnostics()` for the current
state.

## Errors

| Code | Meaning | `data` |
|---|---|---|
| -32700 | parse error | |
| -32600 | invalid request (not 2.0, empty batch, bad `id`) | |
| -32601 | unknown method | |
| -32602 | invalid params | |
| -32603 | internal error (a bug) | `{message}` |
| -32000 | the compiler reported an error (unknown kind, bad query, I/O, ...) | `{code: "E-...", diagnostics, rendered}` |
| -32001 | refused: mutating method over HTTP without `--allow-edit`, or not available on this transport | |
| -32002 | no entry with that ID | `{id}` |

## Rust client (for `helia-lsp` and the CLI)

```rust
use helia_daemon::{Client, protocol::*};
let mut c = Client::connect_root(root)?;           // or Client::connect(socket)
let entries: Vec<EntryItem> = c.entries_list(None, None)?;
let e: EntryDetails = c.entry_get("abc-0001")?;
let d: SourceResult = c.source_set("abc-0001", &buffer_text)?;   // didChange
c.source_clear("abc-0001")?;                                       // didClose
let t: LinkTarget = c.link_resolve("abc-0001:intro", Some("abc-0002"))?;
let kinds: Vec<KindItem> = c.kinds_list()?;
let rows = c.query_run("?X -: tag ?X \"math\"")?;
let diags: Vec<DiagnosticItem> = c.entry_diagnostics(Some("abc-0001"))?;
c.subscribe()?;                                    // then:
let n: Option<Notification> = c.next_notification(Some(timeout))?;
let rx = c.take_notifications();                   // or read them on another thread
let raw = c.call("any.method", serde_json::json!({ .. }))?;   // untyped
```

Also `entry_facts`, `entry_backlinks`, `entry_render`, `entry_pdf`,
`entry_create`, `entry_set`, `entry_set_expr`, `capture_refresh`,
`build_status`, `daemon_stats`, `build_run`, `check_run`, `gc`,
`render_fragments`, `render_math`, `batch`,
`notify`, `with_framing(Framing::ContentLength)`, `set_timeout`. Errors are
`ClientError::{Io, Rpc(RpcError), Timeout, Protocol}`;
`RpcError::rendered()` gives the human text. `Notification::build_event()`
and `diagnostics_event()` decode params. A background thread reads the
socket, so one connection can carry requests and notifications.

In-process embedding: `Daemon::new(project, DaemonOptions { profile, watch,
build, debounce })`, register `on_event` hooks / `subscribe` sinks, then
`begin()`; `listen(path)` for a socket, `http_api` / `http_events` for HTTP,
`call(method, params)` to dispatch directly. `signals::{block_termination_signals,
wait_termination_signal}` implement the graceful shutdown of `helia daemon`.

## Tests

```sh
export CARGO_TARGET_DIR=target/track-l
cargo test -p helia-daemon                                      # contract, golden, editing, emacs, perf (reported)
cargo test --release -p helia-daemon --test it perf:: -- --nocapture # entries.list < 5 ms asserted
HELIA_BLESS=1 cargo test -p helia-daemon --test it golden::            # regenerate the transcript
cargo test -p helia-cli --test e2e daemon::                     # helia daemon, CLI routing, HTTP /api + SSE
```

| File | Covers |
|---|---|
| `tests/contract.rs` | every method's params and result against its schema; notifications; error codes, batches, positional params, both framings; socket permissions, live/stale sockets, removal |
| `tests/golden.rs` | editor session transcript (create, set, query, get, subscribe, edit on disk, `rebuilt`) vs `tests/golden/editor-session.jsonl` |
| `tests/editing.rs` | `entry.set` formatting round-trip on `fixtures/build/set`; overlays never touch the disk |
| `tests/emacs.rs` | `emacs --batch` drives `clients/emacs/helia.el` against a real daemon (skipped without emacs) |
| `tests/perf.rs` | `entries.list` on `fixtures/synthetic-700` |
| `tests/fragments.rs` | `render.*`: ranges on the `$` delimiters (and after non-ASCII text), well-formed SVGs with the color substituted, px sizes and baselines, typst and extern islands at their calls (cached, pending, `run`), splices after edits, `have`, `range`, resync, stream-mode notifications |
| `tests/fragments_perf.rs` | 500-formula buffer: cold/warm/incremental latencies (printed; asserted in release) |

## Notes for the Emacs client (`clients/emacs`)

The client works against this daemon with its default newline framing
(tested). Known client-side issues:

- `content-length` framing cannot work: the process's `utf-8` coding system
  converts the `\r\n\r\n` header terminator to `\n\n` (use `utf-8-unix` or
  `binary`), and the decoder compares the byte count with a character
  count (the daemon now sends ASCII-only bodies in this framing, so fixing
  the coding system suffices).
- `entry.create`'s `cursor` is a byte offset; `helia--goto-cursor` treats it as
  a character offset (`(goto-char (1+ cursor))`), which is off when the
  text before `$CURSOR` has non-ASCII characters (use `byte-to-position`).
