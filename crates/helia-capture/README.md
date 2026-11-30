# helia-capture

Code captures for `helia` (see [Captures](../../docs/manual/captures.md)). It resolves a
`helia.capture(source, path, rev:, lines:, between:, lang:)` request into a
`helia_core::CaptureRecord` and snapshots the full file into the content store.

## API

```rust
let cap = Capturer::new(store, project_root, config.captures);
cap.resolve(&req)?;          // CaptureRecord; never uses the network
cap.fingerprint(&req)?;      // Hash for the build graph
cap.watch_paths(&req);       // files for the daemon to watch
cap.refresh(Some(&source))?; // `helia capture refresh [SOURCE]`, returns Vec<RefreshChange>
Capturer::select(text, &selector)?; // (text, start line), also `helia_capture::select`
detect(&source, project_root); // SourceKind::{Path, Git, Jj, Remote}
```

## Sources

Detection: a URL (`https://`, `http://`, `git@`, `ssh://`, `file://`) is
remote. Anything else has `~` expanded, is resolved relative to the project
root, and then helia-capture walks up from that directory. A `.jj` directory
means jujutsu (it is checked first, so colocated repos count as jj), a `.git`
directory or file means git, and otherwise it is a plain path. `path` is
relative to the source directory, which may be a subdirectory of the
repository.

| Kind | `rev: none` | `rev: R` |
|---|---|---|
| path | reads the file from disk | E-CAPTURE |
| git | working tree, same as path | `git rev-parse R^{commit}` + `git cat-file blob`; `(source, path, rev)` is cached forever and git never runs again for it |
| jj | working copy, same as path | `jj log -r R -T commit_id --ignore-working-copy` on every resolution; content from jj's backing git repo (`jj file show` for non-git backends) |
| remote | E-CAPTURE (must name a branch or commit) | hex rev: a commit, resolved in the mirror; otherwise a branch or tag, resolved **only** from what `refresh` recorded |

- `commit` is `None` for unpinned sources. Their text comes from the working
  copy, which need not match any commit. Otherwise it is the full commit id.
- `stale`: `None` when the source directory is absent or the source is
  remote. For pinned local sources it is `Some(working-copy file != snapshot)`,
  and a missing file counts as different. For unpinned sources it is
  `Some(false)`, because they are re-snapshotted on each resolution, or
  `Some(true)` when the file was deleted and the last snapshot is served.
- `hash` is the BLAKE3 hash of the full file. `text` is the selected part, and
  `start_line` is its first line.
- `lang` is `req.lang`, or else inferred from the extension (agda, python,
  rust, haskell, ocaml, typescript, javascript, bash, typst, latex, ...).
- `url`: when `[captures] forge-url` has a template keyed by the source string
  exactly as written, it is filled in with `{commit}` (the commit, else the
  rev, else `HEAD`), `{path}` (relative to the repository root), `{start}` and
  `{end}`. Without a template, remotes get a best-effort GitHub or GitLab blob
  URL (`None` for other hosts), and local sources get `file://<absolute path>`
  pointing at the working copy.

## Selectors

- `lines: (a, b)` is 1-based and inclusive, with `1 <= a <= b <= line count`.
  The result is joined with `\n` and has no trailing newline.
- `between: (re1, re2)` (regex-lite) takes the lines strictly between the
  first line matching `re1` and the next line matching `re2`. The result may
  be empty.
- `symbol` gives E-CAPTURE ("symbol selectors are v2").
- Using both `lines` and `between` in one selector gives E-CAPTURE. To apply
  a second selector, use `.code(..)` on the record. The start line that
  `select` returns is relative to the text you pass it, so a caller that
  re-selects `record.text` must add `record.start_line - 1`.
- An empty selector returns the whole file unchanged.

## Hermeticity and the store

- The objects are full-file snapshots.
- Namespace `capture` holds two kinds of key:
  - `(source, path, rev)` maps to `{commit, hash}`, the last resolution.
  - `(source, path, commit)` maps to the snapshot.
  If the source directory disappears, `resolve` serves the last resolution
  from the store with `stale: None`.
- Namespace `capture-branch` holds `(url, branch)` → `{source, branch,
  commit}`. Only `refresh` writes it. It is committed with the store, so a
  second machine resolves remote branches without a mirror (as long as the
  commit's snapshot is stored).
- Namespace `capture-remote` lists the remote URLs that `resolve` has seen, so
  that a bare `helia capture refresh` knows what to fetch.
- Mirrors are `git clone --mirror` copies under
  `store.mirrors_dir()/<sanitized-url>-<hash12>`. Only `refresh` creates or
  fetches them. A refresh records every branch and tag, with branches
  shadowing tags of the same name.

## Network policy (T16)

Every git command that `resolve` and `fingerprint` run is built by
`vcs::offline_git`. It sets `GIT_ALLOW_PROTOCOL` to a protocol that does not
exist, `-c protocol.allow=never`, `GIT_NO_LAZY_FETCH=1` and
`GIT_TERMINAL_PROMPT=0`, so no transport can be used, `file://` included. A
unit test checks this. jj commands run with `--ignore-working-copy` and never
fetch.

## Fingerprints and watching

The fingerprint is `hash(request, commit, snapshot hash, stale)`. For unpinned
sources that means hashing the file, with nothing written. Pinned git needs
one store lookup plus hashing the working-copy file. Pinned jj needs one
`jj log`. Remote needs store lookups only. `watch_paths` returns the local
file, and for pinned jj also `.jj/repo/op_heads`, because a rewrite moves the
change's commit.

## Tests

`cargo test -p helia-capture`. Unit tests cover selectors, language inference,
forge URLs, path normalization and the offline guard. `tests/t7_captures.rs`
covers T7: plain path, git working tree, git pinned (commit, tag, short sha,
subdirectory source, cache-forever), a jj change ID across `jj describe` and
`jj rebase`, a `file://` bare remote, refresh semantics, the selectors,
`stale`, hermeticity after deleting repositories and mirrors, fingerprints,
`watch_paths`, E-CAPTURE cases and concurrent resolution.
