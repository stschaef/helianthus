# Benchmarks

Build-graph benchmarks live in `crates/helia-build` (other crates keep their
own: `helia-datalog` queries, `helia-extern` math, `helia-pdf` export).

```sh
export CARGO_TARGET_DIR=target/track-j
node fixtures/synthetic-700/generate.mjs              # deterministic 701-entry project

# Thresholds, asserted in release builds:
cargo test --release -p helia-build --test perf -- --nocapture

# Criterion (statistics, HTML reports under target/.../criterion):
cargo bench -p helia-build --bench build
```

| Benchmark | Threshold | Measured (2026-09-24, 12-core Linux, release) |
|---|---|---|
| Cold build, synthetic-700, externs cached (`build/synthetic-700/cold-warm-store`) | < 3 s | ≈ 0.21 s |
| One prose edit to written HTML (`build/synthetic-700/prose-edit`) | < 50 ms | ≈ 13 ms |
| One tag edit affecting three query pages (`build/synthetic-700/tag-edit`) | < 150 ms | ≈ 105 ms |
| Cold build of `fixtures/minimal` (`build/minimal/cold-warm-store`) | — | see criterion |

"Cold" means a fresh `Project` (new process state, empty output directory)
with a warm store: math is an in-process extern whose results are cached in
the store, which the T13 row allows. The very first build with an empty
store (typst world creation plus every formula) is also printed by the perf
test (≈ 0.3 s).

Where the time goes (tag edit): every page's `related` query reads `tag`, so
~700 queries re-run; the derived relation `related` is evaluated once
(`Project::warm_derived` before the parallel second pass) and the per-page
query results are compared by hash, so only pages whose rows changed are
re-elaborated. Writing `facts.json`/`graph.json` (which depend on the `tag`
relation) is most of the rest.

## Profiling with samply

```sh
cargo install samply                                  # once
export CARGO_TARGET_DIR=target/track-j
cargo build --release -p helia-cli                       # release profile keeps debug = 1
cp -r fixtures/synthetic-700/project /tmp/syn && cd /tmp/syn
helia() { "$OLDPWD"/target/track-j/release/helia "$@"; }
helia build --profile public >/dev/null                   # warm the store
rm -rf output
samply record "$OLDPWD"/target/track-j/release/helia build --profile public
```

`samply record` opens the Firefox profiler with the recording. To profile
an incremental edit instead, record the perf test:

```sh
cargo test --release -p helia-build --test perf --no-run 2>&1 | grep -o 'target/[^)]*perf-[^)]*'
samply record target/track-j/release/deps/perf-<hash> --nocapture
```

Look for `helia_elab::elaborate_with` (pass 1 and 2), `helia_datalog::Engine::run_parsed`
(queries), `helia_render::render_page`, and `helia_build::output::Writer::write_all`.
