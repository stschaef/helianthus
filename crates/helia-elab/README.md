# helia-elab

The evaluator and type checker of the Helianthus compiler. It parses an
entry with `typst-syntax`, evaluates it with its own tree-walking evaluator, and
produces an `helia_core::Module`: the HTML-oriented content tree, facts, exports,
metadata, dependency edges and diagnostics. In the second pass it also runs
queries, checks references, renders citation labels and applies the kind's
layouts.

## Public API

```rust
pub fn elaborate(host: &dyn Host, id: &EntryId, src: &str, pass: Pass) -> Module;
pub fn elaborate_with(host: &dyn Host, id: &EntryId, src: &str, pass: Pass, opts: &ElabOptions) -> Module;
pub fn infer(host: &dyn Host, id: &EntryId, src: &str) -> (BTreeMap<Symbol, Type>, Vec<Diagnostic>);
pub fn eval_repr(src: &str) -> Result<String, Diagnostic>;   // pure code, typst `repr`
pub fn eval_value(src: &str) -> Result<Value, Diagnostic>;
pub fn call_func(host: &dyn Host, f: &Value, args: Args, pass: Pass) -> Result<Value, Diagnostic>;
```

`ElabOptions { strict, step_limit, check_types }`: `strict` turns on
`W-UNKNOWN-FIELD`, `step_limit` is the evaluation budget (`E-STEP-LIMIT`,
default 3 000 000 steps), and `check_types` turns type inference and the
stratification check on or off (default on).

`elaborate` never panics: an internal panic becomes an `E-RUNTIME` diagnostic
that says "internal error". Runtime errors become diagnostics with spans and
`Inline::Error` / `Block::Error` placeholders. The rest of the entry is still
evaluated. Diagnostics are deduplicated by (code, span) and sorted by position.

## Running it alone

```sh
cargo test -p helia-elab                       # everything (T1, T2, T3, fixtures)
cargo test -p helia-elab --test it differential::  # T2 against the real typst evaluator
cargo run -p helia-elab --example repr -- '(1, 2).map(x => x * 2)'
cargo run -p helia-elab --example types -- path/to/entry.hel      # inferred types
cargo run -p helia-elab --example elab -- -e '#let x = 1'        # timing and diagnostics
cargo run --release -p helia-elab --example bench -- synthetic-700   # whole project, both passes
cargo +nightly fuzz run elaborate           # from crates/helia-elab (cargo-fuzz target)
```

Tests:

- `tests/subset.rs` is T1. Every supported construct in `fixtures/elab/supported`
  elaborates in both passes with no diagnostics; the fixtures check themselves
  with `assert`. Every rejected construct in `fixtures/elab/rejected` gives
  exactly one `E-UNSUPPORTED`, with the span named on the fixture's first line.
- `tests/fuzz.rs` is the T1 fuzz invariant as a proptest over arbitrary strings,
  typst token soups and pathological inputs. The same check runs under
  `cargo-fuzz` in `fuzz/`.
- `tests/differential.rs` is T2. A corpus of 700+ pure programs plus a proptest
  grammar is run through our evaluator and `typst_eval::eval_string`, and the
  `repr()` outputs are compared. Intentional differences are listed in
  `tests/differential/allowed-diffs.toml`. An allowed diff that stops differing
  fails the test.
- `tests/markup_parity.rs` extends T2 to content. About 400 typst documents in
  `tests/markup_parity/corpus.txt`, grouped by feature (paragraphs,
  shorthands, escapes, emphasis, raw, headings and numbering, lists, enums,
  terms, links, labels and references, footnotes, quotes, figures, tables,
  inline functions, math placement, code producing content, show and set
  rules, rejected constructs), go through our pipeline (`elaborate` +
  `helia_render::render_page`) and through typst's own HTML export
  (`typst::compile::<HtmlDocument>`). Both HTML strings are normalized into a
  small element tree (theme wrappers, classes and unreferenced ids ignored;
  math compared by placement only) and compared. Intentional differences are
  listed with reasons in `tests/markup_parity/allowed-diffs.toml`; a listed
  case that stops differing fails. `HELIA_PARITY_DUMP=1` prints both normal
  forms, `HELIA_PARITY_ONLY=group/` selects cases.
- `tests/types.rs` is T3:
  - golden inferred types (insta snapshots in `tests/snapshots`);
  - negative tests for every guarantee;
  - `E-STRATIFY`;
  - a soundness and no-false-positive spot check over the whole fixture corpus
    and the base library.
- `tests/diagnostics.rs` triggers every diagnostic code and asserts its span.
- `tests/elaboration.rs` covers facts, deps, exports and the second pass
  (layouts, citations, queries), and snapshots the bodies and facts of
  `fixtures/minimal`.
- `tests/minimal.rs` and `tests/projects.rs` run the minimal project, the `kinds`
  project (valid and invalid entries) and the base library through an on-demand
  host (`tests/common/project_host.rs`) that elaborates imports lazily.

Performance, release build, `bench` example on `fixtures/synthetic-700` with the
base library: 700 entries in both passes take about 200 ms. Pass 1 is about
80 µs per entry. Pass 2 is about 200 µs per entry, most of it running the base
note layout.

## Supported subset

**Markup.**
- Paragraphs, formed from paragraph breaks.
- Headings (with a trailing `<label>`), lists, enumerations with explicit
  numbers, and term lists. Adjacent items merge into one list; a blank line
  makes the list loose.
- Emphasis and strong.
- Raw spans and blocks, with language tags.
- Bare URLs and `#link`.
- `@ref` and `@ref[supplement]`, resolved as follows:
  - `@label` is a local label → `LabelRef`;
  - `@id:label` → `EntryLink` to that label;
  - an entry whose kind is `reference` → `Cite`;
  - anything else → `EntryLink`.
- Labels, which attach to the preceding block or paragraph as `Block::Labelled`.
- Line breaks, escapes, shorthands, smart quotes and comments.
- `$..$` becomes `Inline::Math`. With spaces inside the dollars it becomes
  `Block::Math`. The source inside is kept verbatim.
- A paragraph that holds only an island, image or widget becomes the block form
  of that element.

**Code.**
- `let`, including function definitions, destructuring (`..rest`, `_`, named
  patterns) and destructuring assignment.
- Closures that capture by value, recursion, named and default parameters, and
  argument sinks.
- `if`/`else`, `for` (over arrays, dictionaries and strings), and `while` (with
  the step budget).
- `break`, `continue` and `return`, with typst's join semantics for code blocks
  and loops.
- Spread and named arguments.
- `none`, `auto`, bool, int (overflow-checked), float, str, array, dictionary,
  datetime, label and type values.
- typst's methods on strings, arrays, dictionaries, content, numbers, datetimes
  and functions (`.with`, `.where`), including methods called through their type
  (`str.len("a")`). Assignable places: `x`, `x.f`, `x.at(i)`, `x.first()`,
  `x.last()`. Mutating methods act on places.
- `type`, `repr`, `str`, `int`, `float`, `label`, `range`, `panic`,
  `assert(.eq/.ne)`, `regex`, and `lower`/`upper`.
- `calc`. It uses `libm`, as typst does, so results match bit for bit.
- `datetime(year:, month:, day:, hour:, minute:, second:)` and
  `.display(pattern)` (`[year]`, `[month]`, `[day]`, `[weekday]`,
  `[week_number]`, `[hour]`, `[minute]`, `[second]`, `[ordinal]`, `[period]`
  with `padding:` and `repr:`).
- `json`, `yaml` and `toml` decoding of strings (TOML keeps document order),
  plus `.encode`.

**Content functions.**
- `emph`, `strong`, `heading`, `list`, `enum` (`enum.item`), `terms`
  (`terms.item`), `quote`, `raw`, `figure`, `table` (`table.header`), `image`
  (through `Host::asset`), `link`, `ref`, `cite`, `footnote`, `linebreak` and
  `parbreak`.
- `table.cell(colspan:, rowspan:)` keeps its spans: the cell becomes a
  `Group("table-cell")` with `colspan`/`rowspan` attributes, cells are placed
  as typst's grid places them (positions covered by a span are skipped), and
  the backends print the spans.
- `quote(quotes:)`: `auto` means marks for inline quotes only, as in typst;
  nested inline quotes alternate between double and single marks.
- Smart quotes follow typst's `SmartQuoter`: a prime after a digit, an
  apostrophe after a letter or an object, otherwise open/close by a
  per-paragraph stack; the characters depend on `set text(lang)` (typst's
  table without regions or alternatives).
- A string displayed in markup turns its newlines into line breaks.
- `text(..)` passes its body through.
- `smallcaps`, `underline`, `strike`, `sub`, `super`, `highlight` and `overline`
  become `Inline::Span { role }`.

**Set rules.**
- `heading(numbering)`, `enum(numbering)`, `list(marker)` and `raw(lang)`.
- `text(lang)` is recorded as the `lang` metadata field and selects the smart
  quote style for the rest of the entry.
- `document(title, author, date, keywords)` is an alias for `helia.meta`.
- `set .. if cond`.

**Show rules.**
- `show: f` calls `f(rest)`.
- `show: kind` applies the kind.
- `show: set ..`.
- `show sel: f` or `show sel: [content]`, where `sel` is one of `heading`,
  `heading.where(level:)`, `raw`, `raw.where(lang:)`, `link`, `emph`, `strong`
  or `<label>`. `f` receives the element as content with fields (`it.body`,
  `it.level`, `it.text`, `it.lang`, `it.dest`, `it.label`, ...). Children are
  transformed before their parent, and a rule never applies to its own output.

**Modules.**
- `#import "id": a, b as c`, `#import "id": *`, `#import "id"` and
  `#import "id" as m`.
- `@base/..` IDs pass through to the host.
- `#include "id"` is `helia.transclude("id")`.
- A top-level `let` whose name does not start with `_` is exported. Imports are
  resolved lazily. Only definitions that are actually referenced end up in
  `deps.imports` and in `import` facts. An explicit import that is never used
  gives `W-UNUSED-IMPORT`.

**The `helia` namespace** follows
[The `helia` namespace](../../docs/manual/language.md#the-helia-namespace):
- `meta`, `link`, `transclude`, `query`, `backlinks`, `extern`, `capture`,
  `widget`, `asset`, `embed-pdf`, `html`, `kind` and `cite`;
- `references(style: auto)`, which in pass 2 gives a `Group("references")` of
  `Group("reference", attrs: key, label)`, and `none` when there is nothing to
  list (pass 1, no citations, or no reference the host could format), so a
  layout can test `refs != none` to omit an empty section;
- `group(role, body, ..attrs)` and `span(role, body, ..attrs)`;
- `self`, `target` and `date.today()`.

**Rejected** with `E-UNSUPPORTED`, which names the construct and has a span:
- page and layout functions (`page`, `place`, `box`, `block`, `align`, `grid`,
  `h`, ...);
- `context`, `state`, `counter`, `measure`, `locate`, `here`, typst's `query`
  and `bibliography`, `plugin`, `read`, `eval`, `outline` and `metadata`;
- lengths and other units;
- colors;
- the `math` and `sym` modules in code;
- text and regex show rules, and show-set rules;
- `set` of anything outside the subset;
- typst package imports (`#import "@preview/.."`). Packages need typst's
  layout engine; the diagnostic names the package and its notes show the
  typst-island route (`#import "@base/typst": typst`, then the package
  import inside `#typst(```...```)` or `typst(src, imports: (..))`) and
  `helia typst fetch`. `$..$` math is plain typst math, so package math
  functions (physica, unify, ...) also belong in an island;
- `datetime.today()` (use `helia.date.today()`).

Any other unknown name is `E-UNKNOWN-NAME`.

## Conventions other crates rely on

- **Entry record**, passed to layouts as `(entry, body)` and also bound to
  `helia.self`: a `Value::Record` with these fields:
  - `id` (str);
  - `kind` (str, `"note"` when no kind is applied);
  - `title` (content or none);
  - `meta` (a dictionary of all metadata, including kind defaults and the
    resolved `visibility`);
  - `path` (str or none);
  - `toc` (pass 2 only): an array of dictionaries with `entry`, `label`,
    `level`, `title` and `children`.
  - `definitions`: the entry's exported top-level `let` bindings in source
    order, an array of dictionaries `(name, kind, signature, source)`. `kind` is
    `"function"`, `"kind"`, `"extern"` or `"value"` (from the evaluated
    export); `signature` is `name(params)` for functions (else `none`);
    `source` is the binding's text from the syntax tree, starting `#let`. A
    destructuring `let` gives one dictionary per exported name. Filled after the
    body is evaluated, so layouts (pass 2) see it; `helia.self` during the body
    has an empty array.
- **Layouts.** Pass 2 calls `kind.layouts.page` (for `Target::Pdf`,
  `layouts.pdf` if present, else `page`) with `(entry, body)` and fills
  `Module.page`. `layouts.transcluded`, or the bare body, fills
  `Module.transcluded`. With no kind applied, `Host::kind("note")` is used, and
  the identity layout if that is missing too. A layout that raises an error
  gives a diagnostic and a page that is an error block followed by the body.
- **Kinds.** `helia.kind(..)` returns `FuncRepr::Kind(spec)`. A relation column
  `"field.key"` projects `key` from each element of a list field (dictionary
  key, or array index): `ingredient: ("ingredients.item",)` emits one
  `ingredient(entry, item)` fact per element that has the key. A plain list
  field fans out one fact per element. Inheritance is
  resolved through `Host::kind(extends)`; `extends` defaults to `"note"`, and a
  missing `note` is not an error. The kind named `note` is taken from the entry
  that defines it, so elaborating `@base/note` never asks the host for itself.
- **Externs.** `helia.extern(..)` without a `stdin` builder returns
  `FuncRepr::Extern(spec)`. With a `stdin` closure it returns
  `FuncRepr::With { func: <Extern>, args: { "$stdin": closure } }`, because
  `ExternSpec` has nowhere to keep the closure. Code that inspects extern values
  should unwrap one `With`. The closure is applied to the arguments, in their
  declared order, at call time, and the resulting string goes into
  `ExternRequest.stdin`. Positional and named arguments map onto the declared
  arguments; a mismatch is `E-EXTERN-ARGS`. `json`/`text` externs call
  `Host::call_extern` in both passes. Other externs return `Inline::Island`,
  which becomes a `Block::Island` when it is alone in a paragraph.
- **Captures.** The record fields are those of
  [Captures](../../docs/manual/captures.md). `code(lines: (a, b))`
  lines are relative to the record's `text`. The `lines` attribute of the
  `Group("capture")` is in file lines (`start-line + a - 1`).
- **`arguments`** values (`..sink`) are a `Value::Record` with the marker key
  `$args` and the fields `pos` and `named`.
- **Queries.** `QueryRequest.reads` is left empty; helia-build computes it. Pass 1
  returns `()`. `helia.backlinks(id)` runs
  `?from -: backlink "id" ?from order by ?from` and returns an array of IDs
  (strings).
- **References** are checked in pass 2: `E-DANGLING-LINK` (links and
  transclusions), `E-UNRESOLVED-LABEL` and `E-CITE`. Each `Cite.rendered` comes
  from `Host::format_citations`, with keys in first-citation order.
- **Facts** follow the built-in relations of
  [Facts and queries](../../docs/manual/facts-and-queries.md), sorted and deduplicated.
  - `link`, `link-label`, `transclude` and `cites` come from the final body tree
    (and the title).
  - `meta` facts cover every scalar field, plus unknown fields that hold arrays
    or content.
  - `visibility` falls back to `Host::setting("default-visibility")`.

## Deliberate differences from typst

- Content is a typed, HTML-oriented tree without dimensions, split into block
  and inline. Joining inline content with block content keeps the inline run as
  its own paragraph; it never merges into a neighbouring paragraph of the block
  content, because content values carry no trailing-paragraph-break
  information.
- Set rules fill fields that are still unset on matching elements in the rest of
  the scope. Show rules transform the rest of the enclosing sequence at
  elaboration time.
- `json("..")`, `yaml("..")` and `toml("..")` decode a *string*, not a file.
  There is no `bytes` type.
- `str()` accepts datetimes (ISO format); typst rejects them.
- A date-only datetime compares with a datetime as its midnight; typst rejects
  the comparison. (Metadata dates, `helia.date.today()` and datetime fields
  meet in layouts.)
- `regex(..)` values, and the alignments `start` and `end` (only usable in
  `str.trim(at:)`), are represented as functions, so `type()` says `function`.
- `calc.atan2` and the inverse trigonometric functions return floats in
  radians, not angles. There are no durations: subtracting datetimes is an
  error.
- The content `repr` is `[plain text]`.
- `text(..)` ignores its styling arguments. `image(..)`, `figure(..)` and
  `table(..)` ignore layout arguments.
- Block content next to inline text in markup is not merged into one paragraph.
- A closure's parameter defaults are evaluated at call time, in the captured
  environment.

Differences found by the markup parity suite (`tests/markup_parity`, listed
with reasons in its `allowed-diffs.toml`):

- Labels attach to the preceding block or paragraph, never to an inline
  element: `A#footnote[n] <fn>` labels the paragraph, so `@fn` links to it
  rather than repeating the footnote marker, and a label on `_emph_` is
  not an id on the `<em>`.
- A reference to an unnumbered heading links and prints the label (or the
  supplement); typst rejects it. References to numbered headings and to
  figures print typst's "Section 1.2" / "Figure 3" (helia-render).
- A block quote with an attribution prints as `figure > blockquote +
  figcaption`; typst prints the attribution as a paragraph after the quote.
- `enum(reversed: true)` is accepted but not represented (items ascend).
- A show rule whose output is inline replaces each matched block in place;
  typst merges adjacent inline replacements into one paragraph.
- `sym.*`, `smartquote()` and fractional/length column widths
  (`columns: (1fr, 2fr)`) are rejected; use `-?`/`\u{ad}`, `"`, and
  `columns: 2` or `(auto, auto)`.

## Type checker

The type checker is structural and row-polymorphic. It covers records, lists,
content indexed by category, functions with named and optional parameters,
let-generalization and bidirectional typing of callback literals. Its contract
is **no false positives**. Mutated variables, heterogeneous collections, runtime
keys and overloaded operators on unknown operands all fall back to `dynamic`. It
reports only definite conflicts:
- `E-TYPE`;
- `E-ARITY` at call sites;
- `E-CATEGORY` for block content in an inline-only slot.

Imported closures are typed from their syntax and captured environment. The
stratification check (facts never depend on query results) is a scope-insensitive taint analysis. It
separates tainted values from functions whose calls are tainted, so passing a
querying layout to `helia.kind` is fine. It also follows imported closures and
control dependence.
