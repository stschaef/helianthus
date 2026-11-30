# Externs: foreign renderers

An extern is a function whose body is a command (or an in-process renderer)
and whose result is cached by content hash. It is the single mechanism behind
LaTeX, TikZ, Graphviz, plots, code execution and typst blocks. An extern is
declared in an entry and called like any function; a call inside prose is an
*island*.

## Declaring

```typst
// entry: @base/latex
#let latex = helia.extern(
  name: "latex",
  args: (src: "string", preamble: "string"),
  returns: "svg",
  run: (
    command: ("latex-to-svg",),          // a script on PATH or under the project's bin/
    stdin: (src, preamble) => preamble + "\n\\begin{document}\n" + src + "\n\\end{document}",
    stdout: "svg",
    timeout: 60,
    network: false,
  ),
  version: "latex-2026.09",
)
```

| Key | Meaning |
|---|---|
| `name` | the extern's name (in `uses-extern` facts and diagnostics) |
| `args` | argument names and types: `string`, `content`, `int`, `float`, `number`, `bool`, `json`, `capture`, `asset`, `any` |
| `returns` | `svg`, `html`, `text`, `json`, `png` or `asset` |
| `run.command` | argv; `argv[0]` is resolved under the project's `bin/`, then the base library's `bin/`, then on `PATH` |
| `run.stdin` | a function of the arguments (in declaration order) computing the command's stdin |
| `run.stdout` | how to read stdout: `svg`, `html`, `text`, `json`, `png`, or `asset:<ext>` |
| `run.timeout` | seconds |
| `run.network` | whether the command may use the network (off under the `public` profile unless `[externs] allow-network`) |
| `run.read-paths` | extra paths the command may read |
| `run.files` | files to materialize in the scratch directory: file name → argument name |
| `version` | a string mixed into the cache key; bump it to rerun every call |
| `trusted` | skip sanitization of `svg`/`html` results (default `false`) |
| `concurrency` | maximum concurrent runs of this extern |

## Calling

```typst
#import "@base/latex": latex
#import "latex-preamble": preamble
#let tikz(body) = latex(src: body.text, preamble: preamble.text)

#tikz(```
  \begin{tikzcd} A \arrow[r] & B \end{tikzcd}
```)
```

The checker types each call site against the declaration: argument names and
types, and the result (`svg`/`html`/`png` are content, `text` a string,
`json` data, `asset` an asset record).

## Semantics

- **Caching.** A result is cached by the hash of all argument values, the
  `version`, the declaration and the command (a command in the project's or the
  base library's `bin/` by its relative path and content hash, so a copied
  project still hits the cache and an edited script reruns; any other command
  by its resolved path), in the
  content-addressed store. The store is committed, so results travel through
  git: a second machine does not rerun LaTeX for diagrams already rendered.
- **Scheduling.** Externs run after elaboration, in parallel, with a
  per-extern concurrency limit (`[externs] concurrency` globally). A missing
  result blocks only the pages that need it; other pages are written first.
- **Data versus rendering.** `json` and `text` results are language data:
  they are awaited during the first pass (externs never depend on facts), so
  code execution can feed metadata and facts. `svg`, `html`, `png` and
  `asset` results are placeholders in the first pass and are resolved later,
  so a slow LaTeX render never delays fact extraction. `asset` results land in
  the store and return an asset record.
- **Sanitization.** `svg` and `html` results are sanitized with an allowlist
  unless the extern is `trusted`.
- **Sandbox.** An extern runs in a scratch directory containing only its
  declared inputs, with read-only access to the paths it declares, and no
  network unless declared. v1 enforces this by path discipline; an
  OS-level sandbox (`sandbox-exec` on macOS) is a follow-up.
- **Failure.** A failing extern (nonzero exit, timeout, malformed output) is
  a diagnostic on the calling entry (`E-EXTERN`, `E-EXTERN-TIMEOUT`,
  `E-EXTERN-OUTPUT`); the page renders with an error placeholder instead of
  failing the build, except under `helia check`.

## In-process externs

Two externs ship inside helia rather than as commands, and use a persistent
typst world so fonts and packages load once per daemon lifetime:

- `typst-math`, used by `$...$`: typst math. For site pages it returns
  MathML from typst's HTML export (argument `mathml: true`), or typst's SVG
  with class-based coloring when the formula needs it or `[math] html =
  "svg"`; elsewhere (PDF, previews, scenes) it is always SVG;
- `typst`: a full typst document fragment, with package access, rendered to
  SVG.

Typst packages are fetched into the package cache by `helia typst fetch` or on
first use when network is allowed; a missing package with network off is a
diagnostic (`E-PACKAGE`), not a hang.

## Code execution

Code execution is an extern whose command is a language runner and whose
result is `json` or `text`. The chunk to run is an argument, written inline or
taken from a [capture](captures.md); for a pinned jujutsu or git capture the
runner materializes the revision in a workspace or worktree under the store
and runs there. Org-style tangling is an extern returning `asset`.

## The base externs

The base library ships these externs as entries; none is privileged, and
each is a model for writing your own. Functions that take code accept a
string, a raw block or a capture record.

| Import | Call | Returns | Needs |
|---|---|---|---|
| `#import "@base/latex": latex, tex` | `latex(src: .., preamble: ..)`; `tex(src)` with a default standalone + TikZ preamble | svg | `latex`, `dvisvgm` |
| `#import "@base/katex": katex` | `katex(src, display: false, macros: "")` | html (sanitized) | `katex` (npm) |
| `#import "@base/graphviz": graphviz, dot` | `graphviz(src: .., engine: "neato")`; `dot(src)` | svg | `dot` |
| `#import "@base/shell": shell` | `shell(script)`: runs under `bash -euo pipefail` | text | `bash` |
| `#import "@base/python": python, python-json` | `python(code)`; `python-json(code)` parses stdout as JSON | text; json | `python3` |
| `#import "@base/agda-check": agda-check` | `agda-check(code, include-path: "")`: type-checks the module | text | `agda` |

```typst
#import "@base/graphviz": dot
#import "@base/python": python-json

#dot(```dot
digraph { q0 -> q1 [label="a"] }
```)

#let stats = python-json(```
import json; print(json.dumps({"primes": [2, 3, 5, 7]}))
```)
There are #stats.primes.len() primes below ten.
```

LaTeX is not the intended path for ordinary content (typst math and the
`typst` extern are); use it for TikZ and legacy diagrams, with a preamble
kept in an `extern-preamble` entry. The KaTeX extern exists mainly for math
that has no typst equivalent (or is kept as LaTeX); pages using it need
KaTeX's stylesheet in `[theme] css`. `agda-check` reads the module name from
its `module ... where` line; library directories passed in `include-path`
must be readable under the sandbox, so declare them in a project-local copy of
the entry with `read-paths`.

The helper scripts live in the base library's `bin/`. Each honours
`HELIA_FAKE_TOOLS=1`, which replaces the real tool with a deterministic stand-in
(used in CI), and an override for its tool command: `HELIA_LATEX`,
`HELIA_DVISVGM`, `HELIA_KATEX`, `HELIA_DOT`, `HELIA_BASH`, `HELIA_PYTHON`, `HELIA_AGDA`. A
missing tool exits with status 127 and a message naming it.
