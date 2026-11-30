# helia-extern

Externs for the Helianthus compiler (see [Externs](../../docs/manual/externs.md)): the command
runner, the persistent in-process typst world, and hayagriva bibliographies.

## API

```rust
let runner = ExternRunner::new(store, RunnerConfig::from_config(&cfg, profile_public));
runner.cached(&req);      // store lookup only, never spawns
runner.run(&req)?;        // cache or execute; failures are not cached
runner.store_key(&req);   // blake3(req.key ‖ command): project/base bin/ commands by relative path + content hash, others by resolved path; req.key for in-process

let world = TypstWorld::new(TypstOpts { package_cache: Some(dir), ..Default::default() });
world.render_math("x^2", false)?;          // themable SVG (memoized in the world)
world.render_math_uncached("x^2", false)?; // bypass the in-memory memo
world.render_fragment("#rect()")?;
world.compile_pdf(source, DateTime::now())?;   // used by helia-pdf
world.add_file("helia-assets/<hash>.png", bytes); // virtual files for compiles

let bib = Bibliography::load(&paths)?;     // .bib (BibLaTeX) and .yml/.yaml
bib.format(&keys, "ieee")?;                // FormattedCitations; unknown keys: E-CITE
bib.reference_modules("ieee");             // `reference` virtual entries

fetch_package("@preview/fletcher:0.5.8", &cache)?; // `helia typst fetch`; also fetches its dependencies
```

## Command externs

- `argv[0]` resolves against `<project>/bin`, then `RunnerConfig::bin_dirs`,
  then `PATH`; a path containing `/` is taken relative to the project root.
  The resolved path is part of the store key.
- Each run gets a fresh scratch directory under `<store>/tmp/` holding only
  the declared inputs (`RunSpec::Command.files`; string, content, or a record
  with a `text` field or a stored `hash`). cwd is the scratch dir; the
  environment is cleared except `PATH` (project bin dirs prepended), `HOME`,
  `LANG`, `RunnerConfig::pass_env`, `RunnerConfig::env` and `HELIA_SCRATCH`.
- stdin is `req.stdin`. Timeout kills the process group
  (`E-EXTERN-TIMEOUT`); nonzero exit is `E-EXTERN` with the stderr tail as a
  note; output that does not match `stdout` (non-UTF-8 text/svg/html, SVG
  without `<svg`, invalid JSON, non-PNG) is `E-EXTERN-OUTPUT`.
  `asset:<ext>` output is stored in the store and returned as an
  `AssetRecord`. Diagnostics carry no span: the caller knows the call site.
- Results are cached in the store under namespace `extern`. Concurrent
  identical requests run once. Concurrency: a global semaphore plus one per
  extern name (`ExternSpec::concurrency`, default the global limit).
- In-process externs: `typst-math` (args `src`, `block`, optional
  `mathml: true`: an HTML `<math>` element from typst's HTML export, or the
  SVG when the formula needs the fallback; see `TypstWorld::render_math_html`
  and `mathml.rs`), `typst` and `hayagriva` (args `keys`,
  `style`; returns JSON `{labels, references}`; needs
  `ExternRunner::with_bibliography`).
- Sanitization of `svg`/`html` results (for untrusted externs) is the HTML
  backend's job; results are stored verbatim.

## Sandbox

`SandboxMode::PathDiscipline` (default): scratch dir + cleared
environment, and argv may not mention absolute paths outside the scratch dir
and declared `read_paths`, `..` escapes or `~` (`E-SANDBOX`, before
spawning). It cannot stop a program from opening files on its own, nor block
the network.

`SandboxMode::Strict` / `Auto` use bubblewrap: a new mount/pid/net/ipc/uts
namespace containing read-only system software dirs (`/nix/store`, `/usr`,
`/bin`, `/lib*`, `/run/current-system/sw`), the command's directory and the
project bin dirs, declared `read_paths` read-only, a tmpfs `/tmp`, and the
scratch dir read-write. The network is unshared unless the extern declares
`network: true`, config allows it, and (under the `public` profile)
`allow_network_public` is set. `HELIA_SANDBOX_STRICT=1|auto|0` overrides the
configured mode. Strict without a working `bwrap` is `E-SANDBOX`.

## Typst world

Fonts: the embedded `typst-assets` set plus `TypstOpts::font_dirs` (never
system fonts implicitly, so output is machine independent). No real project
root: typst sees only `add_file` virtual files and package files. Packages
are searched in `package_dirs`, then `package_cache`; with
`allow_network` missing `@preview` packages are downloaded (via `curl`, with a
timeout); otherwise a missing package is an immediate `E-PACKAGE` whose note
names the package and `helia typst fetch`. `fetch_package` also fetches, best
effort, every `@ns/name:x.y.z` spec in the downloaded package's `.typ` files
(fletcher imports cetz), so a fetched package renders offline; unpacking
goes through a per-call temp dir and a rename, so concurrent fetches of one
package are safe. Positions
in `E-TYPST` messages are relative to the user source (the prelude is
subtracted).

Math SVG post-processing (`svg.rs`): root gets `class="helia-math-svg
helia-math-inline|helia-math-block"` (`helia-typst-svg` for fragments), `width` and
`height` in `em` (render size 10pt), inline math gets
`style="vertical-align: -<depth>em"` computed from the typst frame baseline;
black fills/strokes become `currentColor`; every id is prefixed with a hash
of the SVG so many SVGs can share one page. Glyphs are outlines: no fonts are
embedded.

Long-running processes should call `TypstWorld::evict(n)` periodically to
bound typst's memoization cache.

## Tests and benches

`cargo test -p helia-extern`: runner (cache, timeout, exit, output, sandbox with
and without bwrap, concurrency, in-process), typst (corpus, snapshot,
baseline, packages, diagnostics, PDF determinism), bibliography (two CSL
styles, `reference` modules), `world_perf` (warm world at least 5x faster),
and `packages` (offline `E-PACKAGE` with the fetch hint; real registry
packages: cetz, fletcher and physica fetched with their dependencies into
`target/typst-packages-test` or `HELIA_TEST_PACKAGE_CACHE`, rendered offline
and snapshotted as a normalized summary, themed with `currentColor`; cached
re-render through the runner memo and store; package functions unavailable
in plain math). The registry tests skip when the network is unreachable or
`HELIA_OFFLINE=1`.
`cargo bench -p helia-extern`: `typst-math/corpus-2000-warm` (T13: < 1 s).

`cargo run --release -p helia-extern --example mathml_compare -- MODE DIR...`
compares the SVG and MathML math paths on the equations of the `.hel` files
(and math corpora) under the given directories: `svg` / `mathml` time a cold
and a warm pass and report output bytes (run each in its own process, since
typst's memoization is process-wide), `report` lists the formulas that fall
back to SVG and why, `css` prints typst's equation CSS.
