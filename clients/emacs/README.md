# helia.el — Emacs client for the Helianthus compiler

A thin Emacs client for `helia` (see the [manual](../../docs/manual/index.md)). It does not
parse `.hel` entries itself: every operation that needs to understand project
structure is a JSON-RPC call to a running `helia daemon` (see [CLI and daemon API](../../docs/manual/cli.md)),
falling back to the `helia` CLI when no daemon is reachable.

Files:

- `helia-preview.el` — inline fragment previews (math, islands) via
  `render.fragments`; see "Fragment previews" below.
- `helia-crypt.el` — transparent editing of encrypted entries (`<id>.hel.age`):
  visiting decrypts through the daemon (`encryption.decrypt`) or `helia decrypt
  --stdout FILE`, saving re-encrypts (`encryption.save` or `helia encrypt --stdin
  FILE`), like `epa-file`; auto-save and backups are off in those buffers;
  `helia-find` lists encrypted entries. Required by `helia.el`; `helia-crypt-disable`
  turns it off. Tests: `test/helia-crypt-test.el` (fake `helia`).
- `helia-daemon.el` — a minimal JSON-RPC 2.0 client (synchronous, plus
  `helia-daemon-request-async` and `helia-daemon-notification-functions`) over a Unix
  domain socket. No dependency on `helia.el`; reusable on its own.
- `helia-xref.el` — go to definition (`helia-goto-definition`, an xref backend
  for `helia-mode`); required by `helia.el`.
- `helia.el` — `helia-mode`, root discovery, the daemon/CLI dispatch, and the
  interactive commands.
- `test/helia-test.el` — ERT tests, including a fake in-process daemon.

## Installation

```elisp
(use-package helia
  :load-path "/path/to/foruster/clients/emacs"
  :mode ("\\.hel\\'" . helia-mode)
  :custom
  (helia-executable "helia")               ; must be on `exec-path' or set an absolute path
  (helia-daemon-socket ".helia/daemon.sock") ; relative to the project root; or an absolute
                                        ; path, or a function of (root) -> path
  (helia-daemon-framing 'newline)        ; or 'content-length
  :bind (:map helia-mode-map
              ("C-c C-n" . helia-new)
              ("C-c C-f" . helia-find)
              ("C-c C-q" . helia-query)
              ("C-c C-s" . helia-set-status)
              ("C-c C-p" . helia-preview)
              ("C-c C-l" . helia-insert-link)
              ("C-c C-b" . helia-backlinks)
              ("C-c C-t" . helia-todos)))
```

(Those key bindings are already the `helia-mode-map` defaults; the `:bind`
block above is only there to show them. `helia-mode` is registered in
`auto-mode-alist` for `.hel` files as soon as the package loads.)

For manual installation without `use-package`:

```elisp
(add-to-list 'load-path "/path/to/foruster/clients/emacs")
(require 'helia)
```

### eglot and completion

`helia-complete.el` (loaded by `helia.el`) starts eglot with `helia lsp`
(`helia-executable`) in every `helia-mode` buffer, for diagnostics,
completion, hover and the rest of the server's features (see
[Language server](../../docs/manual/cli.md#language-server)). Its entry goes
first in `eglot-server-programs`, so a typst server registered for
`typst-ts-mode` does not claim helia buffers.

Completion pops up as you type `@`, `helia.link("`, `helia.cite("`,
`#import "`, a field of `helia.meta(..)` or a tag. The server matches and
ranks (`binse` finds `binary-search-tree`; notes in the same directory,
entries already linked and recent edits first) and sends the best fifty, so
`helia-complete-mode` keeps its order: eglot's completion category uses
eglot's pass-through style in helia buffers whatever
`completion-category-overrides` says elsewhere (orderless would drop
`subcl`), and company, when installed, runs with no idle delay
(`helia-complete-idle-delay`). Dictionary completion is off in helia
buffers. `helia-complete-eglot` and `helia-complete-company` turn the two
halves off.

## `helia-mode`

`helia-mode` is derived from `typst-ts-mode` when available, else `typst-mode`
when available, else `prog-mode`, chosen with `fboundp`/`require nil t` at
load (or byte-compile) time — so install and byte-compile this package
*after* whichever typst mode you use, if you use one. On top of the parent
mode it adds font-lock for `#helia.*` calls, `=` headings, `$...$` math, and
raw blocks (the `prog-mode` fallback path only; the typst modes already
handle these natively).

### Filling (`helia-fill.el`)

`M-q` formats through `helia fmt` ([Formatting](../../docs/manual/fmt.md)):
the paragraph at point, or the lines of the active region, are refilled with
inline math kept whole, and with point in a `#helia.meta(...)` the call is laid
out one argument per line. `M-x helia-fmt-buffer` formats the buffer; set
`helia-fmt-on-save` to do so before every save. `fill-column` is
`helia-fmt-width` (80).

`auto-fill-mode` is on by default (remove `auto-fill-mode` from
`helia-mode-hook` to turn it off). It agrees with the formatter: lines break
only in top-level markup, content blocks (`[...]`) and comments, never inside
math (an inline `$...$` that does not fit moves to the next line whole), a
string, a raw span or block, or a call's arguments such as
`#helia.meta(...)`, and never before a word that would start a list item or
heading. When `helia fmt` is unavailable (an older `helia`), `M-q` falls back
to Emacs' filling under the same rules, and does nothing with point in code.
Headings, fences and lone closing brackets separate paragraphs, and `#` lines
and list items start one, so filling the prose under a `#helia.meta(...)`
block does not pull the block in.

This replaces typst-ts-mode 0.12.2's auto-fill function, which only wraps
inside list items: it binds its fill prefix with `when-let*`, so it gives up
wherever there is no prefix. The markup/code decision comes from a small
scanner over typst's modes, not from the tree-sitter parse, because auto-fill
runs while the construct at point is half typed, and the grammar parses that
as an `ERROR` node. Tests: `test/helia-fill-test.el` (the tree-sitter cases
are skipped without typst-ts-mode and its grammar).

### Folding (`helia-bullets.el`)

`helia-bullets-mode` (on by default in `helia-mode`) shows heading markers as
bullets and turns on `outline-minor-mode`, with Org-style cycling: `TAB` on a
heading line cycles that section (folded, children, everything), `S-TAB`
cycles the whole buffer. Transclusion lines fold as leaf headings
(`helia-bullets-fold-transclusions`). Under Evil the same keys are bound in
normal and motion state, where `TAB` is otherwise `evil-jump-forward` (which
it still is off a heading line); `za`/`zc`/`zo`/`zm`/`zr` work through
`outline-minor-mode` too. Folds are display-only and not saved.

On a heading line, `M-<left>`/`M-<right>` promote/demote that heading one
level (`helia-bullets-promote`, `helia-bullets-demote`) and
`M-S-<left>`/`M-S-<right>` move its whole section, sub-headings included
(`helia-bullets-promote-subtree`, `helia-bullets-demote-subtree`). Off a
heading the keys keep their usual bindings.

## Commands

| Command | Does |
|---|---|
| `helia-new` | Prompts for a kind (completing over `kinds.list` when a daemon is up, else free text), a skeleton, and a title; creates the entry via `entry.create` (or `helia new --print-path`); visits the file and moves point to the reported cursor position, or the literal `$CURSOR` marker, or the end of the buffer. |
| `helia-find` | `completing-read` over `entries.list`, showing `"title — id [kind]"`; visits the entry. |
| `helia-query` | Runs a Datalog program (the active region, or a scratch buffer you edit and submit with `C-c C-c`) via `query.run`; shows the rows in a `tabulated-list` buffer; `RET` on a row visits the entry-ref column, if any. |
| `helia-set-status` | Cycles the current entry's (or a chosen entry's) `status` field through `helia-status-cycle` (`pending` → `in-progress` → `done` by default) via `entry.set`. |
| `helia-preview` | Renders `entry.render`'s HTML with `shr` in a buffer; without a daemon, opens the `helia serve` URL in a browser instead. |
| `helia-insert-link` | `completing-read` over entries, inserts `@id` at point. |
| `helia-backlinks` | Lists `entry.backlinks` for the current (or chosen) entry in a rows buffer (as for `helia-query`: `RET` previews the row's entry, `C-RET` visits it). |
| `helia-todos` | Runs a `todo`/`pending`, order-by-`due` query and shows the rows. |
| `helia-goto-definition` (evil `gd`; `M-.` works too) | Jumps from `@id` / `@id:label` / `@label`, the string of `#import "id"`, `helia.link("..")` or `helia.transclude("..")` to that entry (at `<label>`), and from a name bound by `#let` (here, or imported by name, `as` or `*`, transitively) to its `#let`. `helia-xref.el` is an xref backend for `helia-mode`; under eglot, `helia lsp`'s definitions come first and this backend answers when they find nothing. |

In the preview (`helia-view-mode`), `gd` (evil) or `M-.` opens the source: of
the entry link at point, of the item at point in the folded Definitions footer
(at its `#let`; `RET` there does the same), else of the page.

## Browsing previews (`helia-view.el`)

`helia-preview` (daemon reachable) shows the rendered entry in a
`helia-view-mode` buffer where everything is followable: `RET` on an entry
link opens that entry in the same buffer; on an author, tag, status, kind or
date it lists the matching entries (a page too); on the source path it visits
the file; other links go to `browse-url`. `C-RET` (or `e`) opens the source of
the entry at point, else of the page. `TAB`/`S-TAB` move between targets,
`l`/`r` (evil: `C-o`, `H`/`L`) go back and forward, `b` lists backlinks, `o`
opens the page in a browser, `g` (evil: `gr`) re-renders.

## Note-taking workflow (`helia-notes.el`)

Commands for daily use, working from any buffer (outside a project they use
`helia-notes-default-root`), all through the daemon API:

| Command | What it does |
|---|---|
| `helia-notes-find` | Pick an entry (title, ID, kind and tags all match; recently visited first) and visit it; input matching nothing creates an entry with that title (kind prompted). |
| `helia-notes-new` | Create an entry (title, kind) and visit it. |
| `helia-notes-insert` | Insert `@id` or `#helia.transclude("id")` for a picked entry. |
| `helia-notes-append` | Visit a picked entry at its end, on a fresh paragraph. |
| `helia-notes-daily` | Today's `daily` entry, created when missing. |
| `helia-notes-todo-here` | Create a pending todo and transclude it at point. |
| `helia-notes-capture` | Todo, note, definition, the daily, or a reference (`helia ref add`). |
| `helia-notes-add-tag`, `-set-due`, `-set-priority`, `-cycle-status` | Edit the current entry's (or list row's) metadata with `entry.set`. |
| `helia-notes-agenda`, `helia-notes-query-*` | Open todos by due date; todos grouped by tag; pending; in progress; all todos; definitions; by tag; by kind. |
| `helia-notes-toggle-unlisted` | Show or hide entries tagged with `helia-notes-unlisted-tags` (default `agent-authored`, `unlisted`) in pickers and lists. |
| `helia-notes-sync` | Run the project's `sync.sh`. |
| `helia-notes-serve-start`/`-stop`/`-restart`/`-status`, `helia-notes-build` | A `helia serve` process, a one-off build. |

In the list buffers (`helia-notes-list-mode`) `RET` follows the cell at point,
as in a preview: on a tag (Group), status, kind, priority or due date it lists
the entries sharing it, elsewhere it opens the row's preview. `C-RET` visits
the source, `o` in another window, `p` previews in a side window, `t` cycles
the status, `g` refreshes; under evil also
`gr`, `gt` (group by tag), `gu` (unlisted), `ft`/`fs` (narrow by tag/status),
`s` (sort by the column at point), `q`.

`helia-root` finds the nearest ancestor directory containing `helia.toml` (or a
legacy `forest.toml`),
exactly like `helia` itself resolves the project root.


## Fragment previews (`helia-preview.el`)

Inline previews of typst math, typst islands and (cached) extern islands
such as LaTeX/TikZ, in the spirit of `org-latex-preview`: each fragment is
covered by an overlay whose `display` is an SVG image rendered by the
daemon (`render.fragments`, see `crates/helia-daemon/README.md`), with the
source text in `help-echo`. `helia-preview.el` is autoloaded from `helia.el`.

| Key | Command | Does |
|---|---|---|
| `C-c C-x C-l` | `helia-preview-dwim` | Region active: preview it. On a preview: remove it. Otherwise preview the fragment at point, or the whole buffer when nothing is previewed yet. `C-u`: remove all previews; `C-u C-u`: preview the buffer. |
| `C-c C-x C-b` | `helia-preview-buffer` | Preview every fragment (visible window first, the rest streamed in). |
| | `helia-preview-region` | Preview the fragments in the region. |
| | `helia-preview-fragment-at-point` | Preview the fragment at point. |
| `C-c C-x C-c` | `helia-preview-clear` | Remove previews (region, or all). |
| `C-c C-x C-a` | `helia-preview-auto-mode` | Minor mode: keep previews current while editing and re-render (with islands) on save. |

Editing inside a previewed fragment removes its preview (modification
hooks), as in org. Failed fragments get the `helia-preview-error` face with
the typst message in `help-echo`; extern islands without a cached result
get `helia-preview-pending` (build the project once, or set
`helia-preview-run-externs`). Byte offsets from the daemon are mapped with
`byte-to-position`, so non-ASCII text is handled; unsaved buffers are sent
as text.

Customization (`M-x customize-group RET helia-preview`):

- `helia-preview-scale` (1.0) — size relative to the default font (the
  daemon sizes SVGs in pixels from the font's pixel size times this).
- `helia-preview-foreground` (`auto`: the default face's foreground) and
  `helia-preview-background` (nil: transparent; `auto`: the default face's
  background; or a color) — substituted server side, since librsvg does
  not see the buffer's colors (`currentColor`).
- `helia-preview-kinds` — any of `"math"`, `"display"`, `"typst"`, `"extern"`.
- `helia-preview-idle-delay` (0.2 s) — debounce of `helia-preview-auto-mode`.
- `helia-preview-cache-size` (4000) — rendered fragments kept in memory.
- `helia-preview-cache-directory` (nil; `project`: `.helia/preview-cache/`, or a
  directory) — persist rendered fragments across Emacs sessions.
- `helia-preview-have-limit` (4000) — cached hashes announced per request.
- `helia-preview-run-externs` (nil) — run uncached command externs (slow).

Performance design: requests are asynchronous (`helia-daemon-request-async`;
responses and `render.fragments.progress` notifications are handled in the
process filter), so Emacs never waits for typst. The daemon keeps a
per-buffer typst syntax tree and reparses incrementally; in
`helia-preview-auto-mode` Emacs records each change as a UTF-8 byte-range edit
(before/after-change hooks) and sends only the edits after
`helia-preview-idle-delay`, and the daemon answers with a splice of the
fragment list, so an edit inside one formula re-renders one formula and an
edit in prose re-renders nothing. Overlays move with the text; an overlay
whose range and hash are unchanged is kept, and one whose hash changed only
swaps its image. A fragment re-rendered while point is inside it shows its
image once point leaves. SVGs are cached by content hash (the images too),
so undo/redo, clearing and re-previewing, or reopening files cost no
typesetting, and the hashes held are sent as `have` so the daemon skips
their SVGs. Responses for an older buffer version are not applied (their
SVGs are still cached). Measured on a 500-formula file against a release
daemon: first images after 0.07–0.5 s and all 500 after 0.25–1.3 s cold
(depending on machine load), 20–35 ms warm (client cache), and 3–9 ms on
average from an edit inside one formula to its new image (2–4 ms for an
edit in prose).

Compared with `org-latex-preview`: org shells out to LaTeX and dvipng/
dvisvgm per fragment, writes image files, and runs synchronously; helia
typesets in-process in the daemon's persistent typst world (fonts loaded
once, results memoized and shared with builds), transfers SVGs directly,
and updates incrementally while typing. Org's `C-c C-x C-l` toggles at
point/section and `C-u` clears — `helia-preview-dwim` follows that; org's
`org-format-latex-options` `:scale`, `:foreground`, `:background` map to
`helia-preview-scale`, `helia-preview-foreground`, `helia-preview-background`.

Without a daemon, whole-buffer and region previews run `helia
render-fragments FILE --json --stdin` asynchronously (the buffer text on
stdin); auto mode then re-renders on save only.

## Actions (`helia-actions.el`)

Actions declared in entries with `helia.action(...)` run through the daemon
(`action.list`, `action.run`); `helia-actions.el` is autoloaded from `helia.el`.

- `helia-run-action` — `completing-read` over the actions (annotated with
  permission and description), then prompts for each parameter in order
  (type and default in the prompt; empty optional params are omitted; `bool`
  asks y/n, `list` splits on commas, `int`/`number` are converted). Shows the
  dry run's concrete edits and per-edit status in `*helia action*`, asks
  "Apply these edits?", then applies and reports applied/created IDs/errors.
  `C-u`: apply without the preview. Permission (-32001, e.g. network actions
  without `[actions] allow-network`) and bad-parameter (-32602) errors are
  reported as `user-error`s.
- `helia-action-list` — lists every action with its entry, permission and params.

Tests: `emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-actions-test.el -f ert-run-tests-batch-and-exit`.

## Clocking (`helia-clock.el`)

org-clock style time tracking (docs/manual/tasks.md, "Clocking"); load with
`(require 'helia-clock)`.

- `helia-clock-in` — start the clock on the current buffer's entry (or a chosen
  one); a clock running on another entry is closed first. `C-u`: ask for the
  start time.
- `helia-clock-out` — stop it; the interval is appended to the entry's `clock:`
  list and a visiting, unmodified buffer is reverted. `C-u`: ask for the end
  time (for a clock left running).
- `helia-clock-cancel`, `helia-clock-status`, `helia-clock-report` (range and
  grouping; `*helia clock report*`).
- `helia-clock-mode-line-mode` — global minor mode (turned on by
  `helia-clock-in`) showing `[helia: Title 0:25]` in the mode line, counting
  locally every `helia-clock-update-interval` seconds and re-reading the state
  every `helia-clock-refresh-interval`; a stale clock shows `stale!` in the
  `helia-clock-stale` face; `mouse-1` clocks out.

Calls go to the daemon's `clock.*` methods, else `helia clock ... --json`; the
running clock is the project's `.helia/clock.json`, shared with the CLI.
Cycling a repeating todo to `done` with `helia-set-status` advances its dates
and logs the completion (the daemon does it in `entry.set`).

Tests: `emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-clock-test.el -f ert-run-tests-batch-and-exit`
(fake daemon with clock state; also run by `cargo test -p helia-daemon --test tasks`).

## Structure edits (`helia-structure.el`)

Syntax-tree based restructuring through the daemon (`entry.extract`,
`entry.inline`, `entry.refile`, `todos.archive`) or, without one, the
`helia extract|inline|refile|archive --json` commands. Each command saves the
buffer (asking first), shows the dry-run diff and report in `*helia
structure*` (`diff-mode`), asks before applying (`helia-structure-confirm`),
applies atomically, and reverts visited buffers it changed (kills buffers
of deleted entries, retargets buffers of moved ones).

| Command | Key | Does |
|---|---|---|
| `helia-extract-section` | `C-c C-x x` | the section containing point into a new entry (prefix: prompt for kind and ID), leaving `#helia.transclude` |
| `helia-inline-transclusion` | `C-c C-x i` | the transclusion on the current line replaced by the child's body (prefix: delete the child when unreferenced) |
| `helia-refile-section` | `C-c C-w` | the section at point into another entry, at its end or under a heading |
| `helia-archive-done` | `C-c C-x A` | done/cancelled todos older than N into the archive directory (prefix: mode move/tag/both) |

`helia-structure-rewrite-links` (default nil) also rewrites references from
other entries to moved labels (otherwise they are listed as broken).
Tests: `test/helia-structure-test.el` (fake daemon).

## Configuration (defcustoms)

- `helia-executable` — path to the `helia` binary (CLI fallback), default `"helia"`.
- `helia-daemon-socket` — string (relative to the project root, or absolute) or a
  function `(root) -> path`; default `".helia/daemon.sock"`.
- `helia-daemon-framing` (in `helia-daemon.el`) — `'newline` (default,
  newline-delimited JSON) or `'content-length` (LSP-style header framing).
- `helia-daemon-request-timeout` / `helia-daemon-connect-timeout` — seconds.
- `helia-serve-port` / `helia-pretty-urls` — used to build the `helia-preview` fallback
  URL when previewing without a daemon.
- `helia-status-cycle` — the statuses `helia-set-status` cycles through.
- `helia-todo-statuses` — the full `status` enum, for reference/future use.

## Tests

Previews and the note-taking workflow: `test/helia-view-test.el` and
`test/helia-notes-test.el` (daemon stubbed).

Go to definition: `test/helia-xref-test.el` (a temp project, no daemon) and
`helia-view-goto-definition` in `test/helia-view-test.el`.

```sh
emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-test.el \
  -f ert-run-tests-batch-and-exit
```

Covers: JSON-RPC request encoding, both wire framings (newline and
Content-Length), project root discovery, todo status-cycling logic,
query-row-to-`tabulated-list` conversion, and an end-to-end pass against a
fake daemon — a `make-network-process :server t :family 'local` listener
living in the same Emacs process — that answers `entries.list`,
`kinds.list`, `query.run`, and `entry.set`.


Fragment previews:

```sh
cargo build -p helia-cli     # the end-to-end tests start target/{preview/,}debug/helia (or $HELIA_BIN); skipped without it
emacs -Q --batch -L clients/emacs -l clients/emacs/test/helia-preview-test.el \
  -f ert-run-tests-batch-and-exit
HELIA_PREVIEW_BENCH=1 emacs -Q --batch ... # also print the 500-formula benchmark
```

Covers: byte offset <-> position mapping with non-ASCII text (and
narrowing), ascent from the baseline, image specs (`svg`, `:ascent`,
`:scale`), overlay removal on edits inside a fragment, error and pending
overlays, splices and reconciliation of the fragment list, streamed SVGs,
edit tracking in UTF-8 bytes (replayed against the old bytes), the
persistent cache and eviction; end to end against a real `helia daemon` on a
temp copy of `fixtures/minimal`: whole-buffer previews (an SVG overlay
over each `$..$`), client-cache reuse, fragment at point, dwim, auto mode
(non-ASCII edits, an edit in one formula re-rendering only it, formulas
added and deleted), and the CLI fallback with an unsaved buffer.

Byte-compile check:

```sh
emacs -Q --batch -L clients/emacs -f batch-byte-compile clients/emacs/*.el
```

## Assumptions about the daemon protocol

This client was built against the manual pages [Concepts](../../docs/manual/concepts.md),
[Kinds](../../docs/manual/kinds.md), [Facts and queries](../../docs/manual/facts-and-queries.md)
and [CLI and daemon API](../../docs/manual/cli.md), without a running daemon or CLI
to test against. Where the manual is silent on wire-level detail, this client assumes:

- **Transport**: JSON-RPC 2.0, one Unix-domain socket per project, framed as
  **newline-delimited JSON by default** (one compact JSON document per line;
  no embedded raw newlines in a request/response). Content-Length framing
  (LSP-style) is supported as an alternative via `helia-daemon-framing`, but
  newline is what this client uses unless reconfigured. **If the daemon uses
  Content-Length framing by default, either the daemon should also accept
  newline framing, or the default in `helia-daemon-framing` needs to flip.**
- **Socket path**: `<project-root>/.helia/daemon.sock`, matching the task
  description. `helia daemon --socket PATH` should honor an explicit path.
- **`kinds.list()`** returns a JSON array of objects shaped roughly like:
  `{"name": "todo", "extends": "note", "fields": {...}, "skeletons": {"default": "...", "with-due": "..."}}`.
  This client only reads `name` and the *keys* of `skeletons` (not their
  text — skeleton substitution happens server-side).
- **`entry.create(kind, skeleton, fields)`** returns an object with at least
  `"path"` (string, absolute or project-root-relative), and optionally
  `"cursor"` reporting where to place point in the new buffer — as a raw
  integer character offset, or an object `{"offset": N}`, or an object
  `{"line": N, "column": N}` (1-based line, 0-based column). If `cursor` is
  absent, this client searches the new buffer for a literal `$CURSOR` marker
  before falling back to end-of-buffer, so **the daemon does not strictly
  need to strip `$CURSOR` from the skeleton itself** as long as either it
  reports a cursor position or leaves the marker in place.
- **`entries.list()`** returns objects with (at least) `id`, `title`, `kind`.
  This client does **not** assume a `path` field is present — the manual's
  table for `entries.list` doesn't list one — and instead locates an entry's
  file by searching the project root for a file named `<id>.hel` (valid per
  the manual: an entry ID is the file name stem). If `entries.list`/`entry.get` *do*
  include a `path` field, this client will already prefer it (see
  `helia--entry-path` in `helia.el`), so adding one is backward compatible and
  saves a filesystem walk — worth doing for performance on large projects.
- **`entry.get(id)`** returns an object with at least `id`, `kind`, and
  `meta` (an object of the entry's declared/ad hoc fields, e.g.
  `{"status": "pending", ...}`). Used only for `helia-set-status`'s "what's the
  current status" step.
- **`entry.set(id, field, value)`** takes `field` and `value` as plain
  strings (e.g. `field: "status", value: "done"`); return value is ignored.
- **`entry.render(id, profile?)`** returns either a bare JSON string of body
  HTML, or an object `{"html": "..."}`. This client tries both.
- **`entry.backlinks(id)`** returns either a bare array of entry ID strings,
  or an array of row-like objects with an entry-ref field (see below); both
  are normalized into rows for display.
- **`query.run(program, shape?)`** returns rows as a JSON array of objects
  keyed by variable name (matching the manual: arrays of
  dictionaries keyed by variable name). The open question this client had
  to guess at is **how an `entry-ref`-typed column is represented**: this
  client assumes such a cell is a JSON object `{"id": "...", "title": "..."}`
  (title optional) rather than a bare ID string, and detects it structurally
  (an object with an `id` key) to decide what `RET` in the results buffer
  should visit, and what to display when it's not the id itself. If
  `query.run` instead returns entry-refs as bare strings, `helia-query`'s
  display still works (the ID is shown), but `RET`-to-visit on that column
  won't fire — worth confirming either way and adjusting
  `helia--entry-ref-p`/`helia--row-entry-ref` in `helia.el` if the representation
  differs.
- **CLI fallback for `kinds.list`/`entry.render`/`entry.backlinks`**: section
  12's CLI command list has no direct equivalent for these, so without a
  daemon this client (a) requires free-text kind entry for `helia-new`, (b)
  refuses `helia-preview` and instead opens the `helia serve` URL, and (c)
  approximates `entries.list`/`entry.backlinks` via `helia query PROGRAM
  --json` against the `entry`/`title`/`kind`/`backlink` relations. If `helia`
  grows dedicated flags for these, the corresponding `helia--*-via-cli`
  functions in `helia.el` are the place to wire them in.
- **JSON-RPC error shape**: standard JSON-RPC 2.0, `{"error": {"code":
  ..., "message": "..."}}`.

None of these are load-bearing for the client's *structure* — `helia-daemon.el`
and the `helia--*` accessor functions in `helia.el` are the only places that would
need to change if the daemon's actual shapes differ.
