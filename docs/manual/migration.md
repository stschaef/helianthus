# Migration

## From Forester

The `helia` binary does not convert Forester forests. The repository
has a separate converter for that, `scripts/forester-convert`. It is
licensed **GPL-3.0-or-later**, because parts of it (the `.tree` parser
and evaluator) are ported from
[Forester](https://git.sr.ht/~jonsterling/ocaml-forester). It is not part
of the 0BSD helianthus crates or the `helia` binary (see
`scripts/forester-convert/README.md`).

```
$ cd scripts/forester-convert
$ cargo run --release -- ~/forest ~/forest-helia
$ cd ~/forest-helia && helia build
```

Or, with Nix, `nix run .#forester-convert -- ~/forest ~/forest-helia`.

This translates a Forester forest of `.tree` files into a Helianthus
project: `helia.toml` (with a `[project]` table), `entries/**/<id>.hel`
(the directory layout under `trees/` is kept), `assets/**`, and
`migration-report.md`. Tree IDs become entry IDs, so links and URLs keep
working. The converter replaces `entries/` and `assets/` under the
destination and leaves the other files there alone. Your Forester forest
is only read.

### What converts

| Forester | Helianthus |
|---|---|
| `\title{..}`, `\author{..}`, `\date{..}`, `\tag{..}`, `\meta{k}{v}` | `#helia.meta(title: [..], author: "..", date: "..", tags: (..), k: ..)` |
| `\taxon{Theorem}` | `#show: theorem` with the base kind (Definition, Theorem, Lemma, Proposition, Corollary, Proof, Example, Remark, Reference, Daily, Journal, TODO); other taxons are kept as a `taxon` field, which the base layouts show as the kind label |
| `\meta{status}{..}` and `status-*` tags | the `todo` kind's `status` field |
| `\import{m}`, `\export{m}`, `\def\name[arg]{..}` | macros are expanded where they are used; `#import "m": *`, and macro trees also export `#let name(arg) = ..` for new writing |
| `\p`, `\em`, `\strong`, `\ul`, `\ol`, `\li`, `\code`, `\pre`, `\verb`, `\blockquote` | paragraphs, `_.._`, `*..*`, lists, raw, `#quote(block: true)[..]` |
| `\transclude{id}` | `#helia.transclude("id")` |
| `[text](id)`, `[[id]]`, `[text](url)` | `#helia.link("id")[text]`, `#helia.link("id")`, `#link("url")[text]` |
| `#{..}`, `##{..}` | `$..$`, `$ .. $` (see below) |
| `\query\datalog{..}` | `#for r in helia.query(..) { helia.transclude(r.X, expanded: false) }`, the program translated to the [query dialect](facts-and-queries.md) |
| `\subtree{..}` | a separate entry, transcluded where it stood |
| `\ref{id}`, `\cite{key}` | `@id`, `@key` |
| `\route-asset{..}` | `helia.asset(..)` |
| `\tex{preamble}{body}` | `#latex(..)` from `@base/latex` |
| `\<html:tag>[attr]{v}{..}` | `#helia.html("tag", ("attr": "v"), [..])` |

### Math

Forester math is LaTeX. The converter translates it to typst math where the
translation is mechanical (operators, fractions, scripts, fonts, common
environments, after expanding your macros) using `helia-texmath`. Anything
else is kept as LaTeX: the formula becomes a call to the
[`katex` extern](externs.md#the-base-externs) (or `tex` from `@base/latex`
for `tikzcd`), the entry is tagged `migrate-math`, the converter prints a
`W-MIGRATE-MATH` warning located in the emitted entry, and the site is
listed in `migration-report.md`, to fix at leisure:

```typst
#import "@base/katex": katex
The functor #katex("\\mathcal{C}(-, A) \\Rightarrow F") is representable.
```

### After converting

1. Run `helia check` in the new project and fix what the report lists
   (flagged math, macros left as comments, trees Forester's grammar
   rejects, which become `migrate-error` stubs).
2. Optionally compare with Forester: `forester-convert SRC DST --parity
   sources` (or `--parity` with a Forester output directory) checks that
   the link, transclude and tag facts of the result match Forester's.
3. Replace your Forester templates by kinds (a `\taxon{TODO}` template
   becomes the `todo` kind, already provided) and your theme overrides by a
   CSS file of token overrides.

Helianthus can also read a published Forester site as a remote source,
without converting it (`external-site(.., format: "forester")` from
`@base/external`; see [external sources](external-sources.md)).

## From fx (before the rename to Helianthus)

The tool was called `fx` while it was drafted. Projects and setups from then keep working; to move them over:

- **Entry files.** Entries are now `<id>.hel` (encrypted: `<id>.hel.age`).
  `<id>.fx` and `<id>.fx.age` are still read, and a build or check reports
  one `I-LEGACY-EXT` info diagnostic while any are left. `helia migrate-ext`
  renames them (with `git mv` for files git tracks, so history follows);
  `helia migrate-ext --dry-run` only lists what it would do.
- **Configuration.** See the next section: `forest.toml` is now
  `helia.toml`, and `helia migrate-ext` renames it.
- **Environment variables.** `FX_*` became `HELIA_*` (`HELIA_TODAY`,
  `HELIA_NOW`, `HELIA_BASE_DIR`, `HELIA_NO_DAEMON`, `HELIA_DAEMON_SOCKET`,
  `HELIA_AGE_IDENTITY`, `HELIA_ESBUILD`, `HELIA_LATEX`, ...). The old name
  is still read when the new one is unset, and externs see both names.
- **Local state.** `.fx/` (daemon socket, running clock,
  Emacs preview cache) became `.helia/`; the first `helia` run in a
  project renames it. Add `.helia/` where `.gitignore` listed `.fx/`.
- **The store** is unchanged: cached extern results (LaTeX, KaTeX,
  graphviz, Agda) stay valid.
- **Emacs.** The package is `helia` (`helia.el`, `helia-mode`, commands and
  options `helia-…` instead of `fx-…`); it opens both `.hel` and `.fx`
  files in `helia-mode`. Rename `fx-` settings in your init file.
- **Tangled files** written with `fx:begin`/`fx:end` markers still
  detangle; new ones use `helia:begin`/`helia:end`.
- **Themes and custom CSS**: classes and tokens are `helia-…`
  (`.helia-transclusion`, `--helia-accent`, ...) instead of `fx-…`.

## From the Forester vocabulary

Early Helianthus borrowed Forester's words. It no longer does, and projects
written then keep working:

- **Configuration.** The file is `helia.toml`, and its first table is
  `[project]`. A project with only a `forest.toml` is still found and read
  (its `[forest]` table too), with one `I-LEGACY-CONFIG` info diagnostic.
  `helia migrate-ext` renames `forest.toml` to `helia.toml` (with `git mv`
  when git tracks it) and its `[forest]` table to `[project]`. The Emacs
  client finds a project root by either file.
- **Language namespace.** `helia.meta`, `helia.link`, `helia.transclude`,
  `helia.query`, ... replace `forest.meta`, `forest.link`, ... Every
  `forest.*` name remains a deprecated alias with the same value, so old
  entries build unchanged.
  `helia check --strict` reports one `W-DEPRECATED-FOREST` warning per entry
  that still uses it; other commands say nothing. A search and replace of
  `forest.` by `helia.` in your entries finishes the move.
- **Remote sites.** `external-forest(..)` from `@base/external` is now
  `external-site(..)`; the old name is kept as an alias.
