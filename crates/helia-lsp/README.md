# helia-lsp

The language server of the Helianthus compiler (see
[Language server](../../docs/manual/cli.md#language-server)).
It speaks LSP 3.17 over stdio: run it with `helia lsp`, or embed it with
`helia_lsp::run_stdio(Options)` / `helia_lsp::run(Connection, Options)`.

## Features

| LSP request | What it does |
|---|---|
| `publishDiagnostics` | On open, change and save, and when files change on disk. Every helia diagnostic of the open entry, with byte spans mapped to UTF-16 ranges, `code` = the stable helia code (`E-DANGLING-LINK`, ...), notes appended to the message. See "Diagnostics pipeline" below. |
| `definition` | `#import "id"` / `#include "id"` / `helia.link("id")` / `helia.transclude("id")` / `@id`: the entry's file (base library entries too). `@id:label` / `helia.link("id:label")`: the `<label>` in that entry. `@label` of this entry: the label. A name defined by a top-level `#let` here, or imported (`#import "id": name`, `name as other`, `*`): its `let` in the defining entry. |
| `hover` | On an entry reference: title, ID, kind, visibility, a metadata summary and the source path (or "No entry `x`" for a dangling link). On a `helia.meta` field: its type, enum values, default, optionality, from the applied kind. On a name: `let name(params)` with its `///` doc comment and the entry it comes from. |
| `completion` | After `@`: entry IDs (title and kind as detail) and this entry's labels; after `@id:`: the labels of `id`. Inside the string argument of `helia.link`, `helia.transclude`, `helia.backlinks`, `#include`: entry IDs; of `#import`: IDs including `@base/...`; of `helia.cite`: reference entries. Inside `helia.meta(...)` (and `set document(...)`): the fields of the applied kind, inherited fields included, minus those already present; at a field's value: enum values (quoted when no quote is open), `true`/`false`, entry IDs for `entry-ref` fields. Works on half-typed code (unclosed strings and calls). |
| `documentSymbol` | Headings nested by level, labels and top-level `let` definitions under the heading whose section contains them. |
| `codeAction` | On a dangling link (or its `E-DANGLING-LINK` diagnostic): **Create entry `<id>`** (quickfix, command `helia.createEntry`: writes `<entry root>/<id>.hel` with a note skeleton, since IDs are file stems; the editor is asked to show it when it supports `window/showDocument`). On an enum field in `helia.meta`: **Cycle `<field>` to `<next>`** (a text edit of the buffer, wrapping around). Structure edits (`src/server/structure.rs`): on a top-level heading line, **Extract section to new entry** (`refactor.extract`, command `helia.extractSection`) and **Refile section to <title> (<id>)** (`helia.refileSection`, one per candidate: entries transcluding this one, then entries it links to, at most 8); on a transclusion alone on its line, **Inline transclusion** and **Inline transclusion and delete <child>** (`refactor.inline`, `helia.inlineTransclusion`). Executing one asks the backend for a dry-run plan (from the unsaved buffers, which are overlays) and sends it as one `workspace/applyEdit` (versioned text edits plus `create`/`delete` file operations) when the client declares `workspaceEdit.documentChanges` and create+delete `resourceOperations`; otherwise the backend applies the edit on disk. The new entry is shown with `window/showDocument` when supported. |
| `prepareRename` / `rename` | Refused with an explanation: entry IDs are immutable (the ID is the file name and every link to it). |

Positions are UTF-16 (the LSP default); documents sync incrementally.

## Backends

The server reaches the compiler through the `Backend` trait
(`src/backend.rs`): entries, entry details, diagnostics, link resolution,
kinds, unsaved-buffer overlays, file changes, entry roots.

- **`DaemonBackend`** (feature `daemon`, on by default): when a daemon
  answers on `$HELIA_DAEMON_SOCKET` (or `Options::socket`) or `<root>/.helia/daemon.sock`,
  the server is its client. Buffers become overlays with
  `entry.source.set` / `entry.source.clear`; full diagnostics come from
  `check.run`, quick ones from `entry.diagnostics`; the server subscribes to
  `watch.subscribe` and republishes after `rebuilt`/`ready` notifications
  (files changed outside the editor). `helia --no-daemon lsp` never uses a daemon.
- **`InProcessBackend`**: otherwise the server opens the project itself
  (`helia_build::Project`) and feeds it buffers with `Project::set_source`,
  disk changes (`didSave`, `didChangeWatchedFiles`, registered dynamically
  for `**/*.hel`) with `Project::apply_changes`.

The window log says which one is in use (`helia-lsp: project <root> (daemon
backend)`). The project root is `Options::root` (`helia --root DIR lsp`), else
the nearest ancestor with `helia.toml` of the workspace folder, else of the
first opened document.

## Diagnostics pipeline

Link and label checks are second-pass diagnostics, and a full second pass
over a large project after an edit that changes links costs ~200 ms (every
backlink query re-runs). So the server publishes twice per edit, both with
the document's version:

1. **Quick**, as soon as the message queue is drained: the backend's
   first-pass diagnostics; the link and label checks of the open buffers,
   done by the server on the syntax tree (`@ref`s, `helia.link` /
   `helia.transclude` with a literal first argument, `#include`; bodies of
   functions, conditionals, loops and rules are skipped so nothing is
   reported that the compiler would not), resolved with `link.resolve` and
   worded exactly as the compiler words them; and the second-pass-only
   diagnostics of the last full run, moved along with the edit (dropped if
   the edit overlaps them).
2. **Full**, once the editor has been idle for 150 ms: both passes
   (`Project::check`, or `check.run` on the daemon).

T15 measures step 1: on `fixtures/synthetic-700`, diagnostics arrive a
median **3 ms** (max 4 ms) after `didChange` in a release build (cold open
with the first diagnostics: ~30 ms). The test asserts < 100 ms in release.

## Editor setup

The file extension is `.hel`; any typst major mode works for highlighting.

**Emacs (eglot)**, with the `helia-mode` of `clients/emacs`:

```elisp
(with-eval-after-load 'eglot
  (add-to-list 'eglot-server-programs '(helia-mode . ("helia" "lsp"))))
(add-hook 'helia-mode-hook #'eglot-ensure)
```

Code actions: `M-x eglot-code-actions` (create entry, cycle status, extract/refile section, inline transclusion);
`eglot` runs the `helia.createEntry` command through
`workspace/executeCommand`.

**VS Code**: there is no helia extension; use any generic LSP client extension
and point it at the command `helia lsp` for `.hel` files. With "Generic LSP
Client" (`llllvvuu.glspc`) that is roughly (check the extension's setting
names):

```json
{
  "files.associations": { "*.hel": "typst" },
  "glspc.server.command": "helia",
  "glspc.server.commandArguments": ["lsp"],
  "glspc.server.languageId": ["typst"]
}
```

**Neovim** (0.11+):

```lua
vim.filetype.add({ extension = { helia = "helia" } })
vim.lsp.config("helia", {
  cmd = { "helia", "lsp" },
  filetypes = { "helia" },
  root_markers = { "helia.toml" },
})
vim.lsp.enable("helia")
```

(Older Neovim: `vim.lsp.start({ name = "helia", cmd = { "helia", "lsp" }, root_dir =
vim.fs.root(0, { "helia.toml" }) })` from a `FileType helia` autocommand.)

To use the daemon backend, start `helia daemon` (or `helia serve`) in the project
first; the language server connects to it when it starts.

## Layout

| File | Contents |
|---|---|
| `src/lib.rs` | `Options`, `run`, `run_stdio`, backend selection |
| `src/server.rs` | message loop, documents, diagnostics pipeline, every handler |
| `src/syntax.rs` | `typst-syntax` analysis: what is under the cursor, completion contexts (tolerant of unclosed strings/calls), symbols, `let`s with doc comments, imports, labels, literal link references |
| `src/text.rs` | byte offset <-> UTF-16 position, incremental edits |
| `src/backend.rs` | `Backend` trait, shared result types, `InProcessBackend` |
| `src/daemon.rs` | `DaemonBackend` (feature `daemon`) |

## Tests

```sh
export CARGO_TARGET_DIR=target/track-m
cargo test -p helia-lsp                                            # unit + T15 harness
cargo test --release -p helia-lsp --test it latency:: -- --nocapture    # T15 latency (asserted in release)
cargo test -p helia-lsp --no-default-features                      # without the daemon backend
```

| File | Covers |
|---|---|
| `tests/common/mod.rs` | the lsp-test-style harness: the server on an in-memory `lsp_server::Connection`, requests, notification queue, server-to-client requests answered |
| `tests/lsp.rs` | T15 on a temp copy of `fixtures/minimal` (IDs and titles read from the fixture files): diagnostics on open/change (full and incremental)/save/close, quick-then-full publishes agreeing, definition, hover, completion, symbols, both code actions (and executing `helia.createEntry`), refused rename |
| `tests/daemon.rs` | the same server against a live `helia_daemon::Daemon` on the project's socket: overlays, diagnostics, hover, completion, base-entry definition, overlay dropped on close |
| `tests/latency.rs` | T15 latency on `fixtures/synthetic-700` (regenerate with `node fixtures/synthetic-700/generate.mjs`) |
| unit tests | UTF-16 conversion and edits; completion contexts; hits; symbols; diagnostics moved along edits |
