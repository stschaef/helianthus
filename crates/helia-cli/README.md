# helia-cli

The `helia` binary (see [CLI and daemon API](../../docs/manual/cli.md)). Every command runs the compiler
in-process through `helia_build::Project`, except that `build`, `check`, `new`,
`query`, `set`, `get`, `pdf`, `gc` and `capture` first try a running daemon
(`helia daemon`, or `helia serve`), falling back to in-process; `--no-daemon` (or
`HELIA_NO_DAEMON=1`) forces in-process. The project root is `--root DIR` or the nearest
ancestor directory containing `helia.toml` (or, from before the rename, only
`forest.toml`).

```
helia build [--profile NAME] [--watch] [--pdf] [--json]
helia serve [--profile NAME] [--port N] [--no-server] [--print-json] [--allow-edit]
helia check [--strict] [--json]
helia new --kind KIND [--skeleton NAME] [--title T] [--field K=V]... [--print-path] [--json]
helia query 'PROGRAM' [--json]
helia set ID FIELD VALUE [--expr]
helia get ID [FIELD]
helia capture refresh [SOURCE]
helia pdf ID [--out PATH] [--depth N] [--profile NAME]
helia gc
helia tangle [--out DIR] [FILE...] [--line-directives|--no-line-directives] [--dry-run] [--json]
helia detangle FILE [--dry-run] [--json]
helia typst fetch [PACKAGE]
helia external refresh [SOURCE] [PAGE] [--force] [--missing] [--json]
helia external status [--json]
helia build --fetch
helia ref add INPUT... [--key K] [--no-pdf] [--force] [--json]
helia ref import FILE.bib [--rename] [--force] [--json]
helia extract ID --heading LABEL|LINE [--kind K] [--id NEW] [--inherit-tags] [--rewrite-links] [--dry-run] [--json]
helia inline ID --transclusion LINE|CHILD-ID [--delete-child] [--dry-run] [--json]
helia refile SRC --heading LABEL|LINE --to DST [--after HEADING] [--rewrite-links] [--dry-run] [--json]
helia archive [--older-than 30d] [--mode move|tag|both] [--dir DIR] [--dry-run] [--json]
helia daemon [--socket PATH] [--profile NAME] [--no-watch] [--no-build] [--print-json]
helia lsp
helia fmt [PATH...] [--check] [--stdin] [--lines A:B|--range A:B] [--width N]
```

The structure edits (`extract`, `inline`, `refile`, `archive`; helia-build
README, "Structure edits") go through a running daemon when there is one;
`--dry-run` prints the unified diff and the report, otherwise the edit is
applied atomically; a refused edit exits 1 with an `E-STRUCTURE` message.

## Output and exit codes

| Exit | Meaning |
|---|---|
| 0 | success |
| 1 | diagnostics with errors (`build`, `check`), or warnings under `check --strict`; a failed `new`/`set`/`get`/`query`/`pdf` |
| 2 | usage or fatal error (no `helia.toml`, unknown `--from`, unknown `--profile`) |

- Human diagnostics (`build` on stderr, `check` on stdout) look like
  `error[E-DANGLING-LINK]: link to unknown entry `x`` followed by
  `  --> entries/min-0005.hel:7:5 (min-0005)` and `= note:` lines.
- `--json` (`build`, `check`, `new`, `query`) prints one JSON document on
  stdout. Diagnostics in JSON (`check --json`, `build --json`):
  `{entry, path, code, severity, message, notes, range: [start, end], line,
  column, end_line, end_column}` with 1-based lines and columns (UTF-8 byte
  columns). Query rows: an array of objects keyed by column; entry
  references are `{"id", "title"}`.
- `build` prints `built N pages (W written, U unchanged, R removed) in T ms
  -> OUTPUT; E errors, W warnings`.
- `new` prints the ID (`--print-path`: the file path; `--json`: `{id, path,
  cursor}` with the byte offset where `$CURSOR` was).
- `set` edits the `helia.meta` call by syntax tree (see `helia_build::edit`);
  VALUE is printed according to the field's declared type (strings quoted,
  content in brackets, numbers verbatim, lists split on commas), or verbatim
  with `--expr`. It prints the edited file's path.
- `get ID` prints the metadata as pretty JSON; `get ID FIELD` prints a string
  value raw and anything else as JSON (`null` when absent).

## serve

`helia serve` builds, watches (debounced), and serves the profile's output
directory on `127.0.0.1:PORT` (`--port 0` picks a free port; the first
stdout line is `serving http://127.0.0.1:PORT/`). HTML responses get a
small script that reloads the page on `/_helia/live` server-sent events after
every rebuild. `/api` is the daemon's JSON-RPC endpoint (`helia serve` runs the
daemon in-process; mutating methods need `--allow-edit`). `--no-server` only watches;
`--print-json` prints watch events as JSON lines (`ready`, `rebuilt` with
`ids` and `changed`, `diagnostics`, `error`). `helia build --watch` is the
same without a server, printing build summaries.

## Tests

```sh
export CARGO_TARGET_DIR=target/track-j
cargo test -p helia-cli          # tests/e2e: every command on temp copies of fixtures/minimal
```

`tests/e2e/` asserts exit codes, stdout shape and filesystem effects for
each command (`build.rs`: build/check; `edit.rs`: new/set/get/query plus
the T14 `set` round-trip fixture `fixtures/build/set`; `serve.rs`:
serve, `--no-server --print-json`, `build --watch`; `misc.rs`: capture
refresh, pdf, gc, typst fetch, help).
Expectations are derived from the fixture files so the evolving
`fixtures/minimal` does not break them.
