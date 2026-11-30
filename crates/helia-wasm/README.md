# helia-wasm

The helia front end in the browser: `helia-elab` (both passes), `helia-datalog`
(queries, with `base/rules.dl`) and `helia-render` (HTML), over an in-memory
mini project (the caller's entries plus the base library, embedded at build
time), compiled to `wasm32-unknown-unknown`. It powers the
`@base/playground` widget (source in `demos/src/playground`, demo page in
`fixtures/demos`).

## Interface

No wasm-bindgen: a C ABI with JSON strings in linear memory, and no imports.

| Export | |
|---|---|
| `helia_alloc(len) -> ptr` | allocate an input buffer |
| `helia_compile(ptr, len) -> ptr` | JSON `Input` → JSON `Output` (frees the input) |
| `helia_highlight(ptr, len) -> ptr` | helia source → `hl-`-classed HTML for editor overlays (text preserved exactly) |
| `helia_version() -> ptr` | `"helia-wasm 0.1.0"` |
| `helia_result_len() -> len` | length of the last result (valid until the next call) |
| `helia_panic_ptr()`, `helia_panic_len()` | the last panic message, readable after the trap |

`demos/src/heliawasm.ts` is the loader (`loadHelia(url | bytes)` →
`{compile, highlight, version}`); `tests/run_wasm.mjs` is a minimal one.

```jsonc
// Input (every field optional)
{ "entries": { "hello": "#helia.meta(title: [Hi])\nHello." },
  "paths":   { "hello": "entries/hello.hel" },    // default entries/<id>.hel
  "today":   "2026-09-24",                        // default 1970-01-01: wasm has no clock
  "render":  ["hello"],                           // default: every entry
  "base":    { "@base/note": "..." },             // override/add base entries
  "assets":  { "diagram.svg": "https://..." },    // name -> URL for helia.asset
  "config":  { "default-visibility": "private", "allow-html": true, "id-prefix": "helia",
               "citation-style": "ieee", "profile": "default",
               "visibilities": ["public", "draft", "private"] },
  "facts": true }
// Output
{ "pages": { "hello": "<div class=\"helia-page\" ...>" },  // what helia build puts in <body>
  "titles": {...}, "kinds": {...}, "widgets": { "hello": [] },
  "diagnostics": [ { "entry", "code", "severity", "message", "notes",
                     "start", "end",        // byte range
                     "from", "to",          // UTF-16 range (JS string indices)
                     "line", "col", "end_line", "end_col" } ],
  "facts": [ { "relation": "tag", "args": ["hello", "helia"], "text": "tag \"hello\" \"helia\"" } ] }
```

The pipeline mirrors one `helia build` under the default profile: pass 1 for
every entry (on demand, import cycles detected), the profile's fact view
(visible entries plus the base library), pass 2 with queries on
`helia-datalog`, the table of contents from headings and transclusions, then
`helia_render::render_page`. `tests/parity.rs` checks that the page bodies and
facts equal `helia_build::Project::render_entry`'s for a fixture project, and
that the wasm module prints the same JSON as the native crate.

Base first passes are cached between calls (keyed by base sources,
settings, date and kind declarers): a typical recompile takes 15-20 ms in
V8 after warm-up.

## What differs from `helia build`

- **Math** is not typeset: typst is far too heavy for the browser (tens of
  MB with fonts). `$..$` prints as a pending math element with its source
  (`<span class="helia-math helia-math-inline helia-pending"><code>a^2</code></span>`),
  and the playground turns it into HTML with a small typst-math renderer
  (`demos/src/common/typstmath.ts`: symbols, scripts, fractions, roots).
- **Externs** and **captures** do not run: islands print an error
  placeholder, data externs and captures report `E-EXTERN` / `E-CAPTURE`.
- **Assets** resolve only from `Input.assets`; **citations** are numbered
  with the entry title (no hayagriva/bibliography).
- **Highlighting** covers typst/helia code blocks (the same implementation file
  as `helia-highlight`); other languages are escaped (syntect and tree-sitter
  need C).
- **Stack**: `helia-elab` is built without its default `stacker` feature, which
  cannot switch stacks on wasm; nesting is limited to 1500 evaluation levels
  (`E-STEP-LIMIT`), below where V8 overflows its native stack. The module
  links with an 8 MiB shadow stack.
- **Panics** abort (wasm has no unwinding): the loader reads the panic
  message, re-instantiates the module and reports an `E-RUNTIME` diagnostic.

Native builds are unaffected: `helia-elab`'s `stacker` feature is on by
default, and `helia-core`'s clock is only stubbed on `wasm32-unknown-unknown`.

## Building

The system `rustc` has no wasm32 standard library; the flake's `wasm` shell
adds stable Rust with the `wasm32-unknown-unknown` target (rust-overlay) and
binaryen's `wasm-opt`:

```sh
nix develop .#wasm -c demos/build.sh wasm     # base/assets/helia.wasm + the widget bundles
# or, by hand:
nix develop .#wasm -c cargo build -p helia-wasm --target wasm32-unknown-unknown --profile wasm
wasm-opt -Oz target/wasm32-unknown-unknown/wasm/helia_wasm.wasm -o base/assets/helia.wasm
```

The `wasm` profile (workspace `Cargo.toml`) is `opt-level = "z"`, fat LTO,
one codegen unit, stripped, `panic = "abort"`. Output: about 3.9 MB, 3.3 MB
after `wasm-opt -Oz`, 1.3 MB gzipped. `base/assets/helia.wasm` is a committed
build artifact: rebuild it after changing `helia-elab`, `helia-render`,
`helia-datalog`, `helia-core` or the base library (the base entries are embedded).

## Tests

```sh
cargo test -p helia-wasm            # parity with helia-build; wasm vs native when helia.wasm and node exist
demos/test.sh                    # widget and lesson tests (node), using base/assets/helia.wasm
cargo run -p helia-wasm --example compile < input.json   # the JSON protocol, natively
```
