# forester-convert

Converts a [Forester](https://git.sr.ht/~jonsterling/ocaml-forester) forest
(`.tree` files) into a Helianthus project (`helia.toml` and `.hel` entries).

## License

`forester-convert` is licensed under the **GNU General Public License,
version 3 or (at your option) any later version** (GPL-3.0-or-later); the
full text is in [LICENSE](LICENSE).

It is derived in part from Forester
(<https://git.sr.ht/~jonsterling/ocaml-forester>, © Jon Sterling and
contributors, GPL-3.0-or-later): `src/syntax.rs` is a port of Forester's
lexer and grammar, and parts of `src/eval.rs` and `src/ir.rs` follow
Forester's evaluator and intermediate representation.

This directory is a **separate program**. It is not part of the
0BSD-licensed helianthus code in the rest of the repository: it has its own
Cargo workspace (the root workspace excludes `scripts/`), it is not linked
into the `helia` binary, and the `helia` Nix package does not contain it.
It uses the 0BSD crates `crates/helia-core` and `crates/helia-texmath` as
libraries; they stay 0BSD, and a `forester-convert` binary built from this
directory is covered by the GPL as a whole.

## Build and run

With Rust (1.85 or later), from this directory:

```sh
cargo run --release -- ~/forest ~/forest-helia
# or build once and use the binary:
cargo build --release && ./target/release/forester-convert ~/forest ~/forest-helia
```

With Nix, from the repository root:

```sh
nix run .#forester-convert -- ~/forest ~/forest-helia
```

Then build the result with `helia`:

```sh
cd ~/forest-helia && helia check && helia build
```

Usage:

```
forester-convert [--from forester] SRC DST [--id-prefix P] [--macro-tree ID]... [--no-assets] [--parity DIR|sources]
```

It writes `DST/helia.toml`, `DST/entries/**/<id>.hel` (the source directory
layout under `trees/` is kept), `DST/assets/**`, and
`DST/migration-report.md`. `DST/entries` and `DST/assets` are replaced;
other files under `DST` are kept. `SRC` is only read. Warnings (flagged
math, located in the emitted entries) go to stderr, and a one-line summary
to stdout; the exit status is nonzero when an emitted file does not parse.

- `--from forester`: accepted for compatibility with the old
  `helia convert --from forester` interface (the only source format).
- `--id-prefix P`: the ID prefix for `helia.toml` (default: detected from
  the tree IDs).
- `--macro-tree ID` (repeatable): trees whose `\def`s are exported as typst
  functions (default: every tree some other tree imports).
- `--no-assets`: do not copy assets.
- `--parity DIR`: compare the link, transclude and tag facts of the result
  with a Forester build output directory (`<id>/index.xml` +
  `forest.json`), or, with `sources`, with the facts of the `.tree` files.

## What it converts

1. **Parsing** (`syntax`): Forester 5's lexer and grammar, plus `\each`. It
   is lenient where Forester is strict: top-level text is accepted.
2. **Evaluation** (`eval`): lexical scope for `\def`/`\let`/`\import`/
   `\export`, `\scope`, dynamic variables (`\put`, `\put?`, `\get`,
   `\alloc`), frontmatter, links (`[text](dest)`, `[[id]]`), XML elements,
   `\subtree`, `\query`/`\execute` Datalog, `\tex`, `\route-asset`. Math is
   evaluated in TeX mode and serialized to TeX, as Forester does before
   handing it to KaTeX.
3. **Emission** (`emit`): prints `.hel` source in the `helia.*` namespace,
   using the base library (`@base/<kind>`, `@base/katex`, `@base/latex`).
4. **Math**: TeX to typst math through `helia-texmath`.
5. **Parity** (`parity`): fact extraction for `--parity` and the tests.

Design decisions:

- **Macros are expanded at every use site**, as Forester itself does, so a
  macro that expands to math, links, HTML, subtrees or Datalog is converted
  construct by construct. `\import{X}` still becomes `#import "X": *`, and
  every macro tree additionally exports its `\def`s as typst functions
  (`#let prn(x) = [$lr(( #x ))$]`) for new writing. Macros whose bodies
  cannot be functions (they create subtrees, put a parameter inside raw
  LaTeX, or use LaTeX outside the subset) are left as comments and listed in
  the report. Exported names that would shadow typst's standard library or
  names the math translator emits (`table`, `grid`, `sup`, ...) get a `_`
  suffix.
- **Kinds.** Taxons map case-insensitively to base kinds (`definition`,
  `theorem`, `lemma`, `proposition`, `corollary`, `proof`, `example`,
  `remark`, `reference`, `daily`, `journal`, `todo`):
  `#import "@base/K": K` and `#show: K`. Other taxons (`person`, `Recipe`,
  ...) keep the base kind `note` and are recorded as `taxon: "..."`, which
  `note` declares and the layouts print.
- **Status.** `\meta{status}{..}` (first) or a `status-*` tag becomes the
  todo kind's `status` (pending / in-progress / done / cancelled; synonyms
  such as `todo`, `doing`, `completed`, `canceled`, `icebox` are mapped). A
  tree with a status and no taxon gets the todo kind. `\meta{due}` and
  `\meta{priority}` become `due` and `priority`. The `status-*` tags are
  kept.
- **Metadata.** One `#helia.meta(...)`: `title`, `author` (a string, or a
  list when there are several and always for references), `contributors`,
  `date`, `tags`, `visibility`, kind fields, then every other `\meta` in
  source order. A reference whose date is partial ("1984", "2023-06") gets
  `year:` (and `month:`) instead of `date:`; other kinds keep such text as
  `forester-date`. References also get `entry-type` from `\meta{bibtex}`
  and `url` from `\meta{external}`. `\meta{author}{false}` becomes
  `show-author: false`. Keys that collide with fields the converter sets
  are renamed `forester-<key>`.
- **Visibility.** `private`/`draft` tags give that visibility (the tags are
  kept); trees under a `public/` directory get `public`; the rest take
  `default-visibility = "private"` from the generated `helia.toml`.
- **Subtrees.** Every `\subtree` becomes its own entry, transcluded from the
  parent with `#helia.transclude("id")`. Addressed subtrees keep their
  address; anonymous ones get `<root>-<n>` in document order (skipping IDs
  that exist) and record `subtree-of: "<root>"`. Split subtrees inherit
  their root's visibility, author and date. Transclusion flags
  (`\put\transclude/expanded`, `/numbered`, `/heading false`) become
  arguments of `helia.transclude`.
- **Links.** `[text](id)` / `[[id]]` become `#helia.link("id")[text]` /
  `#helia.link("id")`; URLs become `#link("url")[text]`; `\ref{id}` and
  `\cite{key}` become `@id`.
- **Queries.** `\query\datalog{..}` becomes
  `#for r in helia.query(```..```) { helia.transclude(r.X, expanded: false) }`
  in Helianthus's query dialect (`has-tag` to `tag`, `has-taxon` to `kind`
  or `meta ?X "taxon" ".."`, `links-to` to `link`, transitive closures to
  `ancestor`, negation to `not ..`, `\put\query/limit{n}` to `limit n`),
  ordered newest first as Forester orders them. `\execute`d rules become
  rule lines prepended to the queries that use them.
- **LaTeX figures.** `\tex{preamble}{body}` becomes `#latex(..)` from
  `@base/latex`, with Forester's `\documentclass[crop,dvisvgm]{standalone}`
  preamble.
- **Raw HTML.** `\<html:tag>[attr]{v}{body}` becomes
  `#helia.html("tag", ("attr": "v"), [body])`; the generated profiles allow
  HTML.
- **Text** is escaped for typst markup; paragraphs split around block
  content, lists nest, `\pre` and multi-line verbatim become raw blocks,
  `\blockquote` becomes `#quote(block: true)[..]`.

## Known limitations and the report

- **Math fallback.** Formulas outside the translatable subset (unknown
  commands, `\color`, `\href`, `\hspace`, unsupported environments) are kept
  as LaTeX: the formula becomes `#katex("..")` (or `#tex("..")` from
  `@base/latex` for `tikzcd`, which KaTeX cannot draw), the entry is tagged
  `migrate-math`, a `W-MIGRATE-MATH` warning is printed, and the site is
  listed in `migration-report.md` with its reason. Building such entries
  needs the `katex` CLI (or LaTeX). `W-MIGRATE-MATH` is the converter's own
  code; `helia check` does not report it later, so use the report and the
  `migrate-math` tag to find the sites.
- **Subtree splitting.** Anonymous subtrees become entries named
  `<root>-<n>`; these IDs are new, so external links to an anonymous
  subtree's position in Forester's output do not carry over.
- **Macros** that cannot become typst functions stay as comments in their
  macro tree (their uses are still expanded) and are listed in the report.
- **Trees Forester's grammar rejects** become stubs tagged `migrate-error`
  that still parse, and are listed in the report.
- **Templates and themes** are not converted: replace Forester templates by
  kinds and theme overrides by a CSS file of token overrides.
- Only Forester's `.tree` format is read (Forester 5's grammar); OCaml
  plugins and XSL customizations have no equivalent.

## Tests

```sh
cargo test          # inside scripts/forester-convert
```

- `tests/fixtures.rs`: `tests/cases/*.tree` with expected `.hel` output
  (one file per tree, entries of split subtrees separated by headers;
  `HELIA_BLESS=1 cargo test --test fixtures` rewrites them), plus targeted
  assertions per construct.
- `tests/math_corpus.rs`: the formulas of helia-texmath's corpus
  (`fixtures/texmath/math-corpus.tsv` in the repository root) that fall back
  to `katex`, checked through the converter (the translations themselves
  are tested in `crates/helia-texmath`).
- `tests/forest.rs`: `convert_forest` end to end on a forest built from the
  cases (assets, `helia.toml` accepted by `helia_core::Config`, the report,
  `W-MIGRATE-MATH` spans, stubs for broken trees).
- `tests/real_forest.rs`: converts `~/forest` (or `HELIA_REAL_FOREST`;
  skipped when absent), requires zero typst parse errors and equal
  link/transclude/tag facts against the sources, and against Forester's
  output in `fixtures/forest-real/_forester` (or `HELIA_FORESTER_OUTPUT`)
  when that output is newer than the sources.

`examples/math_dump.rs` lists every math site of a Forester forest with its
translation; `examples/output_parity.rs` compares a built converted project
with Forester's output (facts, backlinks, transclusion parents).
