# Captures

A capture is a build-time reference to code in a file or a repository,
optionally pinned to a revision. Its text is snapshotted into the store, so
the project builds on a machine without the repository.

```typst
#let proj(p, ..opts) = helia.capture("~/my-agda-project", p, ..opts)
#let parser = proj("src/Parser.agda", rev: "kqxmtrly")

I have code in #parser.path, some of it here:

#parser.code(lines: (10, 20))
```

## `helia.capture`

```
helia.capture(source, path, rev: none, lines: none, symbol: none, between: none, lang: auto)
```

returns a record:

| Field | Value |
|---|---|
| `path`, `source` | as given (`~` expanded; a relative source is relative to the project root) |
| `rev` | the requested revision, or `none` |
| `commit` | the resolved commit (git, jujutsu and remote sources) |
| `hash` | hash of the full-file snapshot in the store |
| `text` | the selected text |
| `url` | a link to the source (below) |
| `lang` | the language, from `lang:` or the file extension |
| `stale` | whether the working copy differs from the stored snapshot |
| `start-line` | the first line number of `text` in the file |
| `code(lines:, symbol:, between:)` | a raw block of the selection, with provenance (path, revision, commit, lines) |

## Sources

Detection walks up from the source directory: a `.jj` directory means
jujutsu, a `.git` directory or file means git, otherwise a plain path. A URL
(`https://`, `git@`, `ssh://`, `file://`) is a remote.

| Source | Unpinned | Pinned (`rev:`) |
|---|---|---|
| local path | content hash of the file; the daemon watches it | — |
| local git repository | the working tree, as a local path | a commit; immutable, cached forever |
| local jujutsu repository | the working copy, as a local path | a change ID, resolved to a commit at build; the dependency is the commit |
| remote git repository | must name a branch or commit | a commit is immutable; a branch is resolved only by `helia capture refresh` |

Remote repositories are mirrored under the store's `mirrors/` directory
(not committed). `helia build` never fetches: `helia capture refresh [SOURCE]`
does.

## Selectors

| Selector | Selects |
|---|---|
| `lines: (a, b)` | lines `a` to `b`, 1-based, inclusive |
| `between: (start-regex, end-regex)` | the lines strictly between the first match of the first pattern and the next match of the second |
| `symbol: "name"` | a definition by name, via tree-sitter *(planned for v2)* |

Selectors given to `helia.capture` compose with those given to `.code()`.

## Links to the source

`url` points at the configured forge when the source is a remote or has a
configured remote:

```toml
[captures]
forge-url = { "~/my-agda-project" = "https://github.com/user/repo/blob/{commit}/{path}#L{start}-L{end}" }
```

otherwise it is a `file://` URL.

## Dependencies and staleness

Captures are resolved during the first pass, because their records feed
facts (`capture(id, source, path, rev, hash)`): they are inputs, not effects,
and take part in early cutoff like source files. Pinned captures never
invalidate. The text is stored at first resolution, so builds are hermetic;
when the repository is present, `stale` reports whether the working copy has
drifted from the snapshot. A stale capture is a warning (`W-STALE-CAPTURE`)
and a `capture-stale(id, path)` fact.

## Running captured code

The code-execution externs accept a capture record (see
[Externs](externs.md#code-execution)): for jujutsu sources the runner
materializes the revision in a workspace under the store, for git sources a
worktree.
