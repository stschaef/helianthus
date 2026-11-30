# Literate programming and running code in the browser

helia supports literate programming in the style of noweb, org-babel's
`:tangle` and literate Agda: code *chunks* live in entries, among the prose
that explains them, and `helia tangle` assembles them into source files.
Chunks can come from many entries, so a whole program can be spread across a
project and its narrative composed by transclusion. Chunks can also be run in
the reader's browser.

Everything here is ordinary base-library code (`@base/literate`,
`@base/runner`) on top of three small builtins (`helia.chunk`,
`helia.tangle`, `helia.chunk-code`) and one Rust crate (`helia-literate`)
shared by the builtins, the build and the CLI.

## Chunks

```typst
#import "@base/literate": chunk

#chunk(file: "src/Greet.agda")[```agda
module Greet where

<<imports>>

main : IO ⊤
main = putStrLn "hello"
```]

#chunk(name: "imports")[```agda
open import Agda.Builtin.IO
```]
```

`chunk(body, name: none, lang: auto, file: none, order: 0, after: none,
run: none, stdin: "", agda: true, agda-flags: "", header: true)`:

| Argument | Meaning |
|---|---|
| `body` | A raw block (or content holding exactly one), a string, or a capture record (`helia.capture(..)`). |
| `name` | Chunk name. Pieces with the same name, in any entries, form one chunk. Defaults to `file`. A piece with neither is *anonymous*: displayed and runnable, never tangled. |
| `lang` | Defaults to the raw block's language, then the file extension. |
| `file` | Makes the chunk a *root*: `helia tangle` writes its expansion to this path (relative, no `..`). |
| `order`, `after` | Placement among the pieces of the chunk (below). |
| `run` | `true` (the language's default runner), `"auto"` (run when the page loads), a runner (see below), or `none`. |
| `stdin` | Initial contents of the runner's stdin box. |
| `agda`, `agda-flags` | For Agda chunks in a tangled file: type-check and semantically highlight (below). |
| `header` | Show the chunk header. |

A chunk renders as a header and its code. The header shows the name (as
`⟨name⟩ ≡`, or `⟨name⟩ +≡` for a continuation), the output file, a
permalink (each piece has a project-unique anchor, `chunk-<entry>-<name>[-k]`),
links to the previous and next piece of the same chunk ("◂ continues",
"continued ▸"), and the chunks that use it ("used in ⟨main⟩"). References in
the code are links to the referenced chunk, in whichever entry defines it.

### Noweb references

A line of a chunk that is exactly `<<name>>` (surrounding whitespace allowed)
is replaced by the expansion of chunk `name`, every non-empty line prefixed
with the reference's indentation. References may nest; a cycle is an error.

### Appending and ordering

All pieces named `name` are concatenated. Their order is the key
`(order, entry ID, source position)`: the `order:` argument (an integer,
default 0, lower first), then the entry ID (IDs come from a counter, so this
is creation order), then the position of the piece within its entry. A piece
with `after: "ID"` is placed directly after the last piece of the same chunk
from entry `ID` (or placed after `ID` itself); if `ID` has no piece of the
chunk, the piece keeps its default place and `W-TANGLE-AFTER` is reported.

Transclusion does not change the order (it is a presentation choice); use
`order` or `after` when the narrative order and the program order differ.

### Facts

`helia.chunk` emits, for each piece:

| Relation | Arguments |
|---|---|
| `chunk` | Entry, Str name (`""` anonymous), Str lang, Str file (`""` none), Str order-key, Str hash |
| `chunk-body` | Entry, Str hash, Str anchor, Int line (first code line in the entry source), Str after, Str text |
| `chunk-ref` | Entry, Str name, Str referenced-name (one per `<<ref>>` line) |

so ordinary queries work: `?F -: chunk ?E ?N ?L ?F ?O ?H, ?F != ""` lists
the tangled files, `?E -: chunk-ref ?E ?N "imports"` the entries using
`⟨imports⟩`. `tangled-files()` from `@base/literate` renders such a list.

### Diagnostics

Reported on the piece's line in its entry, in `helia check`, `helia build`, the
daemon and the editor, and by `helia tangle`:

| Code | Meaning |
|---|---|
| `E-TANGLE-UNDEFINED` | `<<name>>` names no chunk (the line is kept verbatim in the output) |
| `E-TANGLE-CYCLE` | chunk references form a cycle (the message lists it) |
| `E-TANGLE-LANG` | pieces of one chunk declare different languages |
| `E-TANGLE-FILE` | a chunk names two files, or two chunks claim one file |
| `E-TANGLE-PATH` | `file:` is absolute or contains `..` |
| `W-TANGLE-AFTER` | `after:` names an entry with no piece of the chunk |
| `E-CHUNK` | invalid `helia.chunk` arguments (no raw block, bad name) |
| `E-CHUNK-CHECK` | the checker (Agda) reported an error on this line of the chunk |
| `E-DETANGLE` | `helia detangle` could not map an edit back |

Under a build profile, chunks see only the entries that profile publishes,
so a public page never shows (or tangles) code from a private entry.

## Tangling

```
$ helia tangle [--out DIR] [FILE...] [--line-directives | --no-line-directives] [--dry-run] [--json]
$ helia build --tangle
```

writes every root chunk (or only the named files) under the output
directory: `--out`, else `[literate] out` in `helia.toml`, else
`<root>/tangle`. Files whose contents are unchanged are not touched (their
modification time is kept, so `make` and Agda's interface files stay
valid). The JSON form lists each file with its status (`written`,
`unchanged`, `dry-run`), line count and contributing pieces, plus the
diagnostics. The daemon method is `tangle.run` (params `out`, `files`,
`line_directives`, `dry_run`; mutating).

`helia build` also writes the tangled files of the entries the profile
publishes under `tangle/` in the output, with `tangle/index.html` listing
them (download links, and links to every chunk each file is made of).

### Line directives

With line directives on, every piece is delimited by comments naming its
entry, anchor and source line:

```js
// helia:begin lit-0003 chunk-lit-0003-fib 20
function fib(n) { ... }
// helia:end lit-0003 chunk-lit-0003-fib
```

The comment syntax is per language (`-- ` Agda/Haskell/Lua/SQL, `// `
Rust/JS/TS/C/C++/Go/Java/Zig/typst, `# ` Python/shell/Ruby/Nix/TOML/YAML,
`;; ` Lisps, `% ` TeX, `(* *)` OCaml/Coq, `<!-- -->` HTML/Markdown, `/* */`
CSS). They are on by default for every language with a known syntax except
Agda (so tangled Agda modules stay clean). Configure:

```toml
[literate]
out = "src"                        # helia tangle's default output directory
line-directives = ["python", "sh"] # or true / false
comment = { lua = "-- ", ocaml = ["(* ", " *)"] }
```

### Detangling

```
$ helia detangle FILE [--dry-run] [--json]
```

maps edits of a tangled file back into the entries, when it was tangled with
line directives: each `helia:begin`/`helia:end` region becomes the new text of its
piece (nested regions stand for the `<<ref>>` lines), and every changed
piece's raw block is rewritten in its entry, keeping the block's
indentation. Adding or deleting `<<references>>`, or text outside any region,
is refused with `E-DETANGLE`, as is a piece whose entry changed since the
last build or whose code is not a raw block in the entry.

## Literate Agda

Agda chunks that belong to a tangled `.agda` file are type-checked and
highlighted by Agda itself, through the `agda-literate` extern
(`base/bin/agda-literate`, a `text` extern cached by content like any other):

- the helper receives the file's module and every tangled module it imports
  (`helia.tangle(file:).bundle`), writes them as `Module/Path.agda`, and runs
  `agda --html --html-highlight=code` on the main module;
- the chunk is rendered from Agda's token stream: every identifier is
  classified by Agda (`agda-Function`, `agda-Datatype`, `agda-Bound`, ...,
  mapped to the theme's `hl-*` classes), and every use links to its
  definition, in whichever chunk and entry that is (definitions carry ids
  `agda-<module>-<offset>`);
- Agda's errors and warnings are mapped from tangled lines back to chunk
  lines: they are reported as `E-CHUNK-CHECK` on the entry's source line,
  underlined in the rendered chunk, and listed under it; the header shows
  "✓ checked" or "✗ does not check";
- without Agda installed the helper reports `missing` and chunks fall back to
  helia-highlight's lexical Agda highlighting ("agda unavailable" in the header).

The check reruns only when the module text (or an imported tangled module)
changes. Pass library flags with `agda-flags: "-l standard-library"` (or
`#let chunk = chunk.with(agda-flags: ..)` once per entry). `@base/agda-check`
remains available for checking captured or inline modules.

### Literate Agda's own typst mode

Agda 2.9 reads literate Typst files (`.lagda.typ`): code blocks fenced with
```` ```agda ```` at the start of a line are Agda, everything else is typst.
We checked that a helia entry whose Agda blocks are written that way (fence
lines on their own, e.g. `#chunk(name: "x")[` newline ```` ```agda ````
newline code newline ```` ``` ```` newline `]`) is accepted verbatim by
`agda --literate-markdown-only-agda-blocks X.lagda.typ`, and that
`--html --html-highlight=code` rewrites such a file with every Agda block
replaced by highlighted HTML at the same place. So an entry can itself be a
literate Agda module, with Agda's error positions equal to entry positions.
helia does not implement this mode yet (it would need the entry source handed
to the helper and the raw-block show rule to consume the highlighted
blocks); chunks plus tangling cover the same ground and also allow a module
to be spread over several entries.

## Running code in the browser

A chunk with `run:` gets a console under its code: Run, Stop and Clear
buttons, a stdin box, and the program's stdout and stderr. The program is
the tangled file the chunk belongs to, else the chunk's expansion, so a
literate program runs exactly as tangled.

```typst
#chunk(run: "auto")[```js
console.log("2 ** 64 =", 2n ** 64n)
```]
```

### Runners

A runner (`@base/runner`) is a dictionary with two halves:

```typst
#let runner(name: none, lang: none, build: none, runtime: "helia-runner", engine: "js", timeout: 10)
```

- `build`: an optional build-time step, a function from the program text to
  content holding the artifact. It is normally an extern whose `returns` is
  `asset`, so it is cached in the store by content hash (a second build, or
  another machine with the committed store, does not recompile). The
  artifact is copied to `assets/<hash>.<ext>` in the output.
- `runtime`: the widget that runs it. The base runtime is `helia-runner`, which
  helia ships prebuilt (no bundler needed) and includes only on pages that mount
  it. It runs the program in a Web Worker (no DOM access), terminates it on
  Stop or after `timeout` seconds, and removes network and storage APIs from
  the worker before user code runs. Stdin is the box's contents when Run is
  pressed (programs cannot prompt interactively).

`helia-runner` engines:

| Engine | Runs |
|---|---|
| `js` | JavaScript text (no build step), as the body of an async function: `console`, `process.stdout.write`, `process.exit`, `readline()`/`prompt()` (next stdin line) and `input` (all of stdin) are in scope. |
| `script` | The same, for a JavaScript artifact of a build step. |
| `wasi` | A WebAssembly module targeting WASI preview 1, through a small WASI shim written for helia: stdout/stderr (`fd_write`), stdin (`fd_read`), arguments, clocks, random, `proc_exit`; no filesystem or sockets (`ENOSYS`/`EBADF`). |

Shipped runners (`runners` maps a language to its default):

| Runner | Language | Build step | Needs at build time |
|---|---|---|---|
| `js` | JavaScript | none | nothing |
| `agda-js` | Agda | `agda --js --js-es6`, linked into one script (`base/bin/agda-to-js`) | `agda` |
| `c-wasm` | C | `zig cc -target wasm32-wasi -Os` (`base/bin/c-to-wasm`) | `zig` (in the flake's dev shells) |

An Agda program is a module with `main : IO ⊤`. Agda's builtin `IO` has no
primitives, so output goes through postulates compiled to JavaScript:

```agda
postulate putStrLn : String → IO ⊤
{-# COMPILE JS putStrLn = s => cb => { process.stdout.write(s + "\n"); cb(0); } #-}
```

When a build tool is missing the build step fails with an `E-EXTERN`
diagnostic, the chunk still renders, and its console says the build failed.

Declaring a runner for another language is declaring its build extern:

```typst
#import "@base/runner": runner
#let rust-wasm = helia.extern(name: "rust-wasm", args: (code: "string"), returns: "asset",
  run: (command: ("my-rust-to-wasi",), stdin: code => code, stdout: "asset:wasm"), version: "1")
#let rust = runner(name: "rust", lang: "rust", engine: "wasi", build: c => rust-wasm(code: c))

#chunk(run: rust)[```rust
fn main() { println!("hi") }
```]
```

### Which languages can run in the browser, and why

Whether a language can run in a browser depends on how it can be turned into
something a browser executes, JavaScript or WebAssembly:

- **Languages with a JavaScript or WebAssembly compilation target** run as
  compiled artifacts: C and C++ (clang/zig to `wasm32-wasi`), Rust
  (`wasm32-wasip1`), Zig, Go (`GOOS=wasip1`), Agda, PureScript and Elm (to
  JavaScript), OCaml (js_of_ocaml, wasm_of_ocaml), Haskell (GHC's wasm and
  JavaScript backends). The compiler runs at build time; the browser gets
  only the artifact. With WASI preview 1 and the shim, anything that only
  needs stdin/stdout, clocks and randomness works.
- **Interpreted languages** need their interpreter compiled to WebAssembly and
  shipped to the page: Python (Pyodide, several megabytes, typically loaded
  from a CDN), Lua, Scheme, Ruby. That is a runtime widget plus an asset
  (the interpreter) rather than a build step; helia does not ship one (a
  Pyodide runtime would load from a CDN at view time and therefore needs the
  network, so it would be opt-in).
- **Programs that need operating-system features** a browser does not
  offer (processes, the filesystem, sockets, threads with shared memory
  without cross-origin isolation) cannot run: shell scripts, most build
  tools, anything calling native libraries. They can still be tangled, and
  run at build time by an extern (`@base/shell`, `@base/python`).

## Evaluating chunks

A chunk with `eval: true` runs **at build time**, like an org-babel source
block, and its result is shown under the code:

```typst
#import "@base/literate": chunk, chunk-result, query-var

#chunk(name: "squares", eval: true, results: "value", vars: (n: 4))[```python
[[i, i * i] for i in range(1, n + 1)]
```]

#chunk(name: "total", eval: true, results: "value", vars: (rows: <squares>))[```python
sum(r[1] for r in rows)
```]

The squares add up to #chunk-result("total").
```

Languages: `python` (through `helia-python`, `HELIA_PYTHON`), `sh`/`bash`
(`helia-shell`), `js` (`helia-node`, `HELIA_NODE`). The program is a data extern
(`evaluators` in `@base/literate`) whose only input is the text actually
run (variable preamble, the chunk's noweb expansion, the value wrapper), so
results are cached in the store by that text: rebuilding runs nothing,
changing a chunk or one of its variables re-runs exactly that chunk.

| Option | Values |
|---|---|
| `results` | `"output"` (stdout, verbatim; default), `"value"` (the value of the last expression, python/js; stdout for sh: data, shown as a table for lists of rows or dictionaries), `"table"` (the value, or JSON / tab- / comma-separated output, as a table), `"image"` (stdout is an SVG, or a PNG with `image: "png"`), `"none"` (run, show nothing) |
| `exports` | `"both"` (default), `"code"`, `"results"`, `"none"` |
| `vars` | `(name: value, ..)`, defined before the code (see below) |
| `image` | `"svg"` (default) or `"png"` |

Result values are language data: `chunk-result("name")` returns the last
result of chunk `name` (a string for `output`, decoded JSON for
`value`/`table`, `none` for images), for prose or further computation.

### Variables

- A literal (any JSON-representable value) is defined as a variable of the
  language (python: `json.loads`, js: `const`, sh: a quoted string, JSON
  for non-strings).
- `<name>`: the result of chunk `name`. This is a dependency edge (fact
  `chunk-var(entry, chunk, var, ref)`); a cycle through such edges is
  `E-CHUNK-CYCLE` at the chunk.
- `query-var("..")`: the rows of a Datalog query (as a list of dictionaries).

### Which pass

Facts come from the first pass, so a result can feed `helia.meta(..)` only
when the chunk runs then: its own text has no noweb references and its
variables are literals or results of chunks evaluated **earlier in the same
entry**. Such results are also facts, `chunk-result(entry, name, anchor,
results, value-json)`, which is how other entries read them.

Everything else runs in the second pass: query variables, noweb references
(the expansion needs the whole project), and results of chunks in other
entries or later in the entry (read from `chunk-result` facts). Its result
is `none` in the first pass; `chunk-result("name")` inside `helia.meta(..)`
warns (`W-CHUNK-PASS2`) instead of silently storing `none`. To share a
first-pass value across entries, export it: `#let total = chunk-result("total")`.

### Diagnostics

`E-CHUNK-CYCLE` (variable cycle), `E-CHUNK-VAR` (no result for a `<name>`
variable, a failing query), `E-CHUNK-EVAL` (no evaluator for the language),
`E-EXTERN*` (the program failed: its stderr is shown in place of the
result, the page still renders), `E-TYPE` (bad `results`, `image`, variable
names or values), `W-CHUNK-PASS2`.

### In Emacs

`C-c C-v C-e` (`helia-babel-eval`, clients/emacs/helia-babel.el) sends the buffer
to the daemon and shows the result of the chunk at point in an overlay after
the chunk; `C-c C-v C-k` clears them. The daemon method is `chunk.eval`
(`id`, `line` or `anchor`), returning the result as text.

## Limitations

- Lexical highlighting (non-Agda chunks, or Agda without Agda installed) is
  applied per run of lines between `<<references>>`, so a construct that
  spans a reference (a block opened before it and closed after it) may be
  mis-coloured after the reference.
- Runner stdin is batch input (the box's contents at Run); interactive
  prompting would need `SharedArrayBuffer` and cross-origin isolation.
- The worker sandbox removes network and storage APIs from the worker's
  global scope before user code runs; it is not a security boundary against
  hostile code (use a CSP for that). Artifacts are loaded with `fetch`, so
  pages opened from `file://` cannot run built artifacts in some browsers;
  use `helia serve`.
- Python (Pyodide) and other interpreter runtimes are not shipped.
- Agda's own `.lagda.typ` mode is investigated (above) but not implemented.

## Tests

- `crates/helia-literate`: expansion, indentation, appends and ordering
  (`order`, `after`), cross-entry chunks, every diagnostic, line directives,
  detangling, only-changed writes, Agda HTML/error parsing.
- `crates/helia-build/tests/literate.rs`: the `fixtures/literate` project: facts,
  the site's `tangle/` output, runner pages (scripts only where used),
  `Project::tangle` (only changed files written), detangling, diagnostics with
  spans; with Agda installed, the tangled module type-checks, semantic
  highlighting (snapshot), cross-entry definition links, the Agda→JS artifact
  running under node, and error mapping.
- `crates/helia-build/tests/literate_fake.rs`: build steps are cached (second
  build and fresh process do not recompile), artifacts copied and linked,
  failed builds are diagnostics, checker errors map to chunk lines.
- `crates/helia-build/tests/babel.rs`: `fixtures/babel`: every result kind,
  `exports`, literal / chunk / query variables, cross-entry results, caching
  (an unrelated edit runs nothing, a changed variable re-runs one chunk),
  cycles, failures, `W-CHUNK-PASS2`; python and js parts when those are
  installed. Unit tests in `helia-elab` (`babel.rs`: programs, tables, cycles);
  `clients/emacs/test/helia-babel-test.el`; the daemon contract test.
- `crates/helia-widgets/tests/runner.rs`: the worker under node: the JS
  engine, the WASI shim on committed zig-compiled `hello` and stdin-echo
  modules (`fixtures/literate/wasm`), a fresh `c-to-wasm` compile (needs
  zig), and an Agda program compiled by `agda-to-js` (needs agda).
