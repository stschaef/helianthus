# helia-build

The incremental build graph of the Helianthus compiler (see
[Build model](../../docs/manual/build.md)). The compiler is a library: a
`Project` holds the resident graph, and the CLI (`helia-cli`), the daemon
(`helia-daemon`) and the LSP (`helia-lsp`) are thin layers over its methods.

## API (the contract for the daemon and the LSP)

```rust
use helia_build::{Project, ProjectOptions, BuildOptions, FieldValue, ListFilter, SortKey};

let mut f = Project::open(root)?;                  // parse helia.toml, scan sources; nothing elaborated
let report = f.build(Some("public"));             // incremental build -> BuildReport
let report = f.build_with(None, &BuildOptions { pdf: true, run_externs: true });
let check = f.check(strict);                      // CheckReport (nothing written)
f.apply_changes(&[path1, path2]);                 // files changed on disk (bool: anything relevant?)
f.set_source(&id, text);                          // unsaved editor buffer
let rows = f.query(program)?;                     // helia_core::Rows; f.rows_json(&rows) for JSON
let rows = f.query_as(program, shape, Some("public"))?; // only the facts that profile publishes
let facts = f.entry_facts(&id);                   // Option<Vec<Fact>>
let from = f.backlinks(&id);                      // Vec<EntryId>
let html = f.render_entry(&id, profile)?;         // body HTML for previews
let islands = f.entry_islands(&id)?;             // Vec<ExternRequest>: extern calls of the page, in order (editor previews)
let pdf = f.pdf(&id, depth, profile)?;            // PdfResult { path (in the store), bytes, cached, diagnostics }
let new = f.new_entry("todo", None, &[("due".into(), "2026-10-01".into())], Some("Title"))?; // NewEntry { id, path, cursor }
let path = f.set(&id, "status", FieldValue::Auto("done".into()))?;  // edit by syntax tree
let t = f.tangle(&TangleRequest::default());     // literate chunks -> files (TangleReport; only changed files written)
let d = f.detangle(&path, dry_run);               // tangled file with line directives -> entry edits (DetangleReport)
let report = f.apply_edits(&edits_json, ApplyOptions { force, dry_run }); // widget edits (helia apply): ApplyReport
let ics = f.calendar(Some("public"), &CalendarOptions { query, include_done, name })?; // calendar.ics text
let cfg = f.data_config();                        // [widgets] / [calendar] of helia.toml
let v = f.get(&id, Some("status"))?;             // serde_json::Value (all metadata when None)
let v = f.entry_get(&id)?;                        // id, kind, path, visibility, meta, source
let diags = f.diagnostics(Some(&id));             // Vec<EntryDiagnostic>
let kinds = f.kinds();                            // Vec<KindInfo> (fields, skeletons)
let list = f.entries_list(&ListFilter::default(), SortKey::Id); // Vec<EntrySummary> (id, title, kind, path, ...)
let st = f.status();                              // GraphStatus (counts, last build timings)
let gc = f.gc()?;                                 // GcReport
let changes = f.capture_refresh(Some(source))?;   // Vec<helia_capture::RefreshChange>
let link = f.link_resolve("id:label", Some(&from)); // JSON: id, label, exists, label_exists, title, kind, path, href
let hits = f.search("monad tag:logic", 20, Some("public")); // Vec<SearchHit> (site search ranking)
let events = f.take_events();                     // Vec<Event>: what re-executed (tests, build.status)
f.diagnostic_json(&d); f.render_diagnostic(&d);   // editor JSON (1-based line/column) and human text

// Watching (debounced notify; emits Ready, Rebuilt { ids, changed, report }, Diagnostics, Error):
let project = Arc::new(Mutex::new(f));
let (watcher, rx) = helia_build::watch::watch(project.clone(), WatchOptions { profile, ..Default::default() })?;
```

All methods are synchronous. The daemon owns one `Project` behind a mutex;
`watch` locks it for each rebuild. Every JSON-able result type implements
`serde::Serialize`. Shapes chosen for the editor clients
(`clients/emacs/README.md`): `entries_list` items carry `id`, `title`,
`kind`, `path`, `visibility`, `tags`, `date`, `mtime`; `new_entry` returns
`path` and the byte offset `cursor` where `$CURSOR` was; query rows in JSON
are objects keyed by column, with entry references as `{"id", "title"}`.

`ProjectOptions { extra_bin_dirs, esbuild }` adds extern command directories
(tests put the `fake-extern` binary there) and overrides the esbuild binary.

## Architecture

### Inputs

Source texts (project entries under `[project] entries`, base library entries
under the shipped `base/entries` overridden file by file by
`<root>/base/entries`, and bibliography items as virtual entries),
`helia.toml`, asset bytes, capture fingerprints, extern results,
bibliography files, and `base/rules.dl`. The shipped base directory is found
through `[project] base`, then `HELIA_BASE_DIR`, then next to the executable
(`base/`, `../share/helia/base`, or the workspace when running from `target/`),
then the workspace this crate was compiled from.

### Derived computations

Each memo stores the `(dependency key, hash)` pairs it observed. A memo is
reused when its own input is unchanged and every recorded key still has the
recorded hash; values are compared by stable BLAKE3 hash, so a dependency
that recomputes to an equal value never invalidates its readers (early
cutoff). Function values are hashed without their definition spans, so
editing text above a definition does not change the definition's hash.

| Node | Executes | Depends on |
|---|---|---|
| parse | read + hash a file, syntactic prescan (literal imports, kind declarations, `#show: reference`) | the file |
| elab1 | `helia_elab::elaborate(Pass::Facts)` | source; `Export(entry, name)` per definition actually imported; kinds by name; first-pass view of linked entries (existence, is-reference, from the prescan, so no cycles); assets; capture fingerprints; data externs; settings; entry path; `today` |
| facts | diff the entry's facts into the `FactStore` (reference counted) | elab1 facts hash |
| query | `Engine::run` | `Engine::memo_key` (program, hashes of relations read, rule sets, `today` if used) + shape |
| elab2 | `helia_elab::elaborate(Pass::Render{Html})` | as elab1, plus rows of every query run, full info (title, kind, labels, visibility) of linked entries, table of contents, formatted citations (bibliography hash), profile `allow-html` |
| render | `helia_render::render_page` | page content hash; transcluded content of children; titles and URLs (visibility) of linked entries; extern results; `allow-html` |
| write | page document, sidecars, globals | skipped when the bytes (or the inputs of global files) are unchanged |

Tables of contents come from the first-pass bodies (labelled headings and
transclusions, in document order). Backlinks and related entries come from
queries against `base/rules.dl`; since the rows of a query are compared by
hash, adding a link A → B re-runs every `backlink`/`related` query but
re-elaborates only A and B.

### Scheduling

The first pass is demand-driven and parallel (rayon): elaborating A asks for
B's exports; B is verified or computed once per build and other threads
wait for it. Static cycles (from the prescan: literal imports and kind
parents) give `E-IMPORT-CYCLE` deterministically; dynamic cycles are caught
by a wait-for check. The second pass and rendering are embarrassingly
parallel. Output order never depends on thread timing.

### Effects

In-process externs (typst math, typst fragments) run synchronously during
rendering (the typst world is created once per `Project`; results are cached
in memory and in the store). Data externs (`json`/`text`) run during
elaboration. Other command externs: pages whose islands are all available
are written first; the missing results run in parallel (bounded by
`[externs] concurrency`), and each waiting page is re-rendered and written
as soon as its last extern finishes. Failures render an error placeholder
and an `E-EXTERN` diagnostic (spanned at the first call of the extern).

### Output

Under the profile's `output` directory: `<id>.html` (or `<id>/index.html`
with `[build] pretty-urls`), a JSON sidecar of the entry's facts
(`<id>.json` / `<id>/facts.json`, with `today` when the page used it),
`graph.json` (nodes and link/transclude/cites edges among written
entries), `facts.json` (facts of written entries), `assets/<hash>.<ext>`,
`helia/theme.css`, `helia/highlight.css`, `helia/runtime.js` (from the base theme, or
the project's `base/theme/` overrides), `[theme] css` files at their
relative paths, `widgets/` bundles and runtime (only when a written page
uses a widget; script tags only on those pages), `widgets/data/<hash16>.json`
props sidecars (props longer than `[widgets] inline-props-limit`; the mount
element gets `data-props-src`), `calendar.ics` (with `[calendar]`; see
`src/calendar.rs`), `tangle/<file>` and `tangle/index.html` (the tangled
literate chunks of the written entries; `src/literate.rs`), artifacts of
`asset` externs used by written pages under `assets/`, the site search index
`search/index.js`, `search/t/<shard>.js`, `search/d/<bucket>.js` (at most 512 document bundles) with
`helia/search.js` and `helia/search.css` (unless `[search] enabled = false`; see
`src/search.rs` and `crates/helia-search/README.md`), `feed.json` (JSON Feed) with
`[build] feed`, `<id>.pdf` for kinds with `pdf.export` under `build --pdf`, and
`.helia-manifest` (the list of produced files, used to delete files an earlier
build produced and this one did not). URLs: flat mode uses relative
`<id>.html`/`assets/..`; pretty mode uses absolute `/<id>/`.

Profiles select written entries by the `visibility` fact; links to
unwritten entries render as plain text (the render context returns no URL
or title for them). Queries run for pages under a profile see a per-profile
*fact view* (`src/views.rs`): the facts of entries visible under the
profile, of the base library and of the bibliography, maintained
incrementally per entry like the global store (so memo keys and the
derived-relation cache work unchanged). A public page therefore never
lists a private entry, not even as plain text (`tests/profiles.rs`). When
a profile sees every entry the global store is used directly. Before the
parallel second pass, `Engine::warm` evaluates the derived relations
(`backlink`, `related`, ...) of the view once. `helia.html` under `allow-html = false` is
`E-HTML-DISALLOWED`.

Builds are deterministic: two clean builds are byte-identical, and an
incremental build after any edit sequence equals a clean build (tested).

### Events

`Project::take_events()` drains the log of re-executed computations:
`Parse`, `Elab1`, `Facts`, `Query`, `Elab2`, `Render`, `Write`, `Remove`,
`ExternStart`, `ExternDone`, `Search` (`doc:<id>` re-extracted, `shard:<key>`
re-serialized, `manifest`, `index` for a full rebuild). The T12 tests
assert exact sets per scenario (writes under `search/` are asserted by
`tests/search.rs`).

## Tests

```sh
export CARGO_TARGET_DIR=target/track-j
cargo test -p helia-build                                   # unit, T12 incrementality, determinism, effects
cargo test --release -p helia-build --test it perf:: -- --nocapture   # T13 thresholds (asserted in release)
cargo bench -p helia-build                                  # criterion benches (see bench/README.md)
```

| File | Covers |
|---|---|
| `tests/incremental.rs` | T12: every edit scenario with exact `elab1`/`elab2`/`render`/`write` sets; early cutoff |
| `tests/determinism.rs` | clean×2 byte-identical (minimal private/public, incr); 40-step random edit sequence incremental = clean; effects scheduling with `fake-extern sleep:1500` |
| `tests/perf.rs` | T13 on `fixtures/synthetic-700` |
| `tests/fixtures.rs` | minimal (both profiles), base, kinds, forest-real builds |
| `tests/profiles.rs` | T16: queries under a profile see only facts of visible entries (incremental and clean) |
| `tests/search.rs` | site search: per-profile index (no private entries in public), document contents, config, determinism, prose-edit event log, Rust/JS agreement, e2e sizes and timings on minimal and synthetic-700 |

Fixtures: `fixtures/build/incr` (T12), `fixtures/build/set` (T14 `set`
round-trip, used by `helia-cli`).

## External sources (helia-external)

`Project` holds an `helia_external::Resolver`; `ctx.rs` routes data externs
with `RunSpec::InProcess("external")` to it (store snapshots only; the
dependency hash is the request key plus the snapshot record, so
`external_refresh` invalidates exactly the readers). `src/external.rs`:
`external_refresh`, `external_status`, `external_missing`,
`build_fetching` (`helia build --fetch`), `ref_add`, `ref_import`, and
`content_docs`, which writes `<id>.content.json` next to every page
(`[external] publish-content`). `gc` keeps `helia_external::gc_roots`.

## Structure edits (`src/structure/`)

Syntax-tree based restructuring, exposed as daemon
methods `entry.extract` / `entry.inline` / `entry.refile` /
`todos.archive`, `helia extract|inline|refile|archive`, LSP code actions and
`clients/emacs/helia-structure.el`:

```rust
use helia_build::structure::*;
let r = f.extract_section(&ExtractRequest { id, heading: HeadingSel::parse("intro"), kind: None, new_id: None,
                                           inherit_tags: false, rewrite_external: false, dry_run: true })?;
let r = f.inline_transclusion(&InlineRequest { id, transclusion: TranscludeSel::parse("12"), delete_child: true, dry_run })?;
let r = f.refile_section(&RefileRequest { src, heading, dst, after: Some(HeadingSel::parse("first")), rewrite_external, dry_run })?;
let r = f.archive_todos(&ArchiveRequest { older_than_days: Some(30), dir: None, mode: ArchiveMode::Move, dry_run })?;
let r = structure::run_json(&mut f, "entry.extract", &params);   // JSON params (daemon, LSP, CLI fallback)
```

Every call returns a `StructureReport` (`op`, `dry_run`, `applied`,
`new_id`, `deleted`, `files: [{path, id, action: create|modify|delete|move,
to, before, after, diff}]`, `diff`, `rewritten`, `broken`, `warnings`,
`todos`, `paths`). Dry runs start from the in-memory source (editor
overlays); applying reads the files on disk and writes all files through
`structure::txn` (temp files, originals moved aside, renames; any failure
restores everything). Selectors: headings by label, 1-based line (any line
of a section picks the innermost section), `byte:N` or `title:..`;
transclusions by line, `byte:N` or child ID.

- **Extract**: the section (heading to the next heading of the same or a
  higher level, trailing blank lines left in place) becomes a new entry
  (ID like `helia new`, or `--id`; title from the heading; the source's
  `#import` items the moved text uses; `visibility:` always and `tags:`
  optionally copied; a `kind` adds its `#import`/`#show`); subheadings
  shift up by the section level. The section is replaced by
  `#helia.transclude("<new>"[, level: L])` followed by the heading's label
  and the rest of its line (comments); `level:` is written when the
  section level is not 1, the default transclusion level in an entry's own
  markup (`helia_core::expand`).
- **Labels**: labels in moved text move. `@lbl` in the remaining text
  pointing into it becomes `@<new>:lbl`; in the moved text, references to
  labels left behind become `@<src>:lbl` and `@<new>:lbl` becomes `@lbl`.
  Other entries' references (`link-label` facts, found syntactically as
  `@src:lbl` refs and `helia.link("src:lbl")` strings) are `broken`, or
  rewritten with `rewrite_external`. The heading's own label stays on the
  transclusion line (a label after a transclusion labels it).
- **Inline**: the inverse (child title as a heading at the transclusion
  level, headings shifted down, imports merged, `@child:lbl` → `@lbl`),
  refused on label clashes or for a transclusion that is not alone on its
  line; `delete_child` deletes the child unless another entry links to,
  transcludes, cites or imports it (a warning then). Extract followed by
  inline gives back the original text (property-tested) as long as the
  heading had one space after its `=` marker.
- **Refile**: the section moves to the end of the destination (level 1) or
  becomes the last subsection of an `after` heading; label handling as for
  extract with the destination in place of the new entry; imports merged.
- **Archive**: todos (kind `todo` or extending it) with status `done` or
  `cancelled`, at least `older_than` days old (last `done-on`, else `date`,
  else mtime), move to `<entry root>/<dir>` (default `archive`) and/or get
  the tag `archived` (`mode`: move, tag, both). IDs are file stems, so links
  keep working.

Tests: `src/structure/tests.rs` (text cores: odd-spacing fixtures, round
trips, a proptest over generated heading structures, refile positions,
imports), `src/structure/txn.rs` (failure injected at every step leaves
the tree unchanged), `tests/structure.rs` (on `fixtures/structure`: dry
runs, ID allocation, broken/rewritten cross-entry references, `check`
clean after every edit, round trips on disk, archive, atomicity, overlays).

## Encryption at rest (`src/crypt.rs`, crate `helia-crypt`)

Entries stored as `<id>.hel.age` (age) are decrypted in memory while
scanning (`$HELIA_AGE_IDENTITY` / `[encryption] identity`). Without an identity
they are *locked*: a slot with an empty source (links resolve, rendered as
plain text), no facts, excluded from every profile's written set, one
`I-ENCRYPTED-SKIPPED` info diagnostic. Encrypted entries are always
private (`adjust_p1` forces the `visibility` fact and info), cannot be
imported by non-encrypted entries (`E-ENCRYPTED-IMPORT`), and their extern
results are moved to the store's gitignored `private/` overlay after every
build (`crypt_quarantine`). API: `encrypt_entries`, `decrypt_entry`,
`decrypt_file`, `save_encrypted`, `encryption_rekey`, `encryption_status`,
`encryption_check_staged`, `install_pre_commit_hook`, `encryption_reload`;
`set` reads and writes through decryption. Tests: `tests/encryption.rs`
(round trip, keyless builds, public-profile canary over every output type,
store canary, identity-independence of public output, `set` formatting,
wrong identity, rekey, imports, marked entries and the pre-commit check).
Manual: docs/manual/storage.md "Encryption".
