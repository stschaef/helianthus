# helia-export

Markdown and LaTeX export of one entry (with its transclusions) or of every
entry of a profile (work queue item 11). Like `helia-pdf`, the printers take
the entry's second-pass content elaborated for the non-web target
(`helia.target == "pdf"`), expand transclusions with
`helia_core::expand::expand` (depth limit; children hidden under the profile
are omitted) and collect footnotes.

```
helia export --to md|latex ID [--depth N] [--profile P] [--out PATH]
          [--math typst|tex] [--flavor gfm|pandoc] [--citations pandoc|text]
          [--no-front-matter] [--fragment] [--code verbatim|listings|minted]
          [--bib natbib|biblatex|bibtex] [--shift-headings N] [--stdout]
helia export --to md --all [--profile P] [--out DIR]
```

One entry: `<stem>.md|tex` (stem from `--out`, else the ID), supporting
files under `<stem>_files/`, citations in `<stem>.bib`. `--all`: one
`<ID>.md` per entry the profile writes (links between them relative,
usable by other static site generators or Obsidian), shared `assets/`,
one `references.bib`. Files are rewritten only when their bytes change.
Daemon: `entry.export(id, format, opts)` returns the text, the BibTeX and
the names of the supporting files (nothing is written).

Library: `helia_export::print_markdown` / `print_latex(page, id, ctx, opts,
env)` (hand-built content, as in the tests) and `helia_export::export(project,
request)` + `write_result` (through `helia_build::Project::with_export_pages`).

## Configuration

```toml
[export.markdown]
flavor = "gfm"          # or "pandoc"
math = "typst"          # or "tex"
citations = "text"      # or "pandoc" (default with flavor = "pandoc")
front-matter = true

[export.latex]
preamble = "tex/preamble.tex"   # inserted after the packages
documentclass = "article"
bibliography = "natbib"         # natbib | biblatex | bibtex
code = "verbatim"               # verbatim | listings | minted
```

Command-line options win over the configuration.

## Element mapping

| Content | Markdown | LaTeX |
|---|---|---|
| root header group | YAML front matter (title, author, date, tags, id, kind, `bibliography`); printed as body with `--no-front-matter` | `\title`/`\author`/`\date` + `\maketitle`; omitted in fragments |
| heading | `#`×level (clamped to 6) | `\section` … `\subparagraph` by level (+ `--shift-headings`) |
| transcluded entry | heading at the shifted level with anchor `entry-ID` | sectioning command with `\label{entry:ID}` (starred when `numbered: false`) |
| transcluded `env` group (theorem, lemma, definition, proof, remark, …) | heading `Theorem. Title` (GFM); fenced div `::: {#entry-ID .theorem}` (pandoc) | amsthm environment `\begin{theorem}[Title]\label{entry:ID}`; unnumbered kinds use `name*`; `proof` is amsthm's (the ∎ span is dropped); `\newtheorem`s generated (shared counter, `plain`/`definition`/`remark` styles, guarded by `\@ifundefined`) |
| exported entry of a theorem kind | — | its body wrapped in the environment |
| paragraph, emph, strong | text, `*..*`, `**..**` (`<em>`/`<strong>` when the content starts/ends with punctuation) | `\emph`, `\textbf` |
| list / enum / terms | `- `, `N. ` (start kept), GFM `- **Term**: …` / pandoc definition list | `itemize`, `enumerate` (`\setcounter` for the start, `\item[N.]` for jumps), `description` |
| quote | `> ` with `— attribution` | `quote` + `\hfill--- attribution` |
| raw block / span | fenced block with language / code span | `verbatim`, `lstlisting[language=..]` or `minted`; `\texttt` lines inside arguments (footnotes, cells); `\texttt` spans |
| math | `$..$`, `$$..$$`: typst verbatim, or TeX (`--math tex`) | `$..$`, `\[..\]`; labelled → `equation` + `\label`; multi-line → `aligned`/`gathered` |
| untranslatable math | code span / ` ```typst ` block + `W-EXPORT-MATH` | `\texttt{..}` + `W-EXPORT-MATH` |
| figure | body + `*caption*`; pandoc: `![caption](img)` or `Table: caption` | `figure` / `table` env with `\caption` and `\label` |
| table | pipe table (`<br>` for multi-paragraph cells) | `tabular` with booktabs rules |
| label | GFM `<a id="ID-label"></a>`; pandoc `{#ID-label}` / `[]{#..}` / fenced div | `\label{ID:label}` (after sections, in equations/figures, else `\phantomsection`) |
| label reference | link to the anchor, text = supplement or heading | `\autoref` (headings, figures, tables), `\eqref` (equations), `\hyperref[..]{supplement}` |
| entry link | `#entry-ID` when transcluded here; `ID.md` in `--all`; else the public URL from `base-url`; else plain text | `\hyperref[entry:ID]{..}` / `\href{url}{..}` / text |
| citation | pandoc: `[@key]`, `[@key, p. 3]`; text: the formatted citation | `\cite{key}`, `\cite[p.~3]{key}` |
| references group | pandoc citations: its heading + `::: {#refs}`; text: printed | `\bibliography{stem}` (natbib/bibtex) or `\printbibliography`; omitted in fragments |
| footnote | `[^n]` + definitions at the end | `\footnote{..}` |
| image / PDF asset | copied to the asset directory, `![alt](path)` / `[PDF: name, page N](path)` | `\includegraphics`; SVG converted to PDF through the embedded typst (`\includesvg` + warning when no converter); PDFs by `page=` |
| islands | typst-math → math; typst fragments → their rendered SVG; SVG/PNG results written out as images; HTML raw (when the profile allows HTML) else text; text/json → code | same, with images through `\includegraphics`; HTML → text + warning |
| widget | slot content, else a placeholder linking to the entry's URL + warning | same |
| capture group | `*path @ rev, lines a-b*` + code block | `\textit{..}` + code |
| `helia.html`, spans, other groups | content (warning for `helia.html`) | same |
| rule, error | `* * *`, `> **Error CODE:** message` | `\rule`, `\fbox{..}` |

Escaping: Markdown backslash-escapes every ASCII punctuation character with
a meaning in CommonMark/GFM/pandoc and line-start markers (`-`, `+`, `N.`,
`#`, leading spaces); LaTeX turns `\ { } $ & # _ % ^ ~ < > | "` into
commands, breaks ligature pairs (`-{}-`, `'{}'`, ``` `{}` ```), and prints
Unicode symbols as `\ensuremath{..}` (Latin-1 and typographic punctuation
pass through `inputenc`). Property tests check that arbitrary text reads
back unchanged (pulldown-cmark for Markdown, `escape::latex_unescape`).

## The typst-math → TeX translator (`math.rs`)

Parses with `typst-syntax` and prints TeX that KaTeX, MathJax, pandoc and
pdflatex accept (`amsmath`, `amssymb`, `mathtools`, `stmaryrd`; `cancel` and
`mathrsfs` only when used). Symbols by name (`alpha`, `arrow.r.long`,
`lt.eq`, `NN`) resolve through `codex` (typst's own table) to Unicode, and
Unicode (as helia-texmath emits it) maps to TeX commands. Covered: fractions
(`a/b`, `frac`, typst's parenthesis stripping), `binom`, sub/superscripts,
primes, `attach` (all six positions), `limits`/`scripts`, big operators,
operators (`sin`, `lim`, … and `\operatorname` for typst-only ones),
`op("..", limits: #true)`, roots, `lr`/`mid`/`abs`/`norm`/`floor`/`ceil`/
`round`, `vec`/`mat` (all delimiters)/`cases` (`reverse` → `rcases`),
accents (`hat`, `tilde` with wide variants, `macron`, `dot`, `dot.double`,
`arrow`, `breve`, `acute`, `grave`, `caron`, `overline`, `underline`,
`accent(..)`), fonts (`bb`, `cal`, `scr`, `frak`, `bold` (→ `\boldsymbol`
for symbols), `italic`, `upright`, `sans`, `mono`; string arguments keep
spaces through `\textsf` etc.), `class(..)`, `display`/`inline`/`script`/
`sscript`, `cancel`, `over/underbrace` with annotations, spacing (`thin`,
`med`, `thick`, `quad`, `wide`, `space`), strings as `\text{..}`, escapes,
alignment points and line breaks, `#h(..)`. Code expressions and unknown
identifiers (user definitions) are untranslatable.

## Tests

`cargo test -p helia-export`: printer snapshots for every element in both
formats (hand-built content, theorems, three-level transclusion), GFM
structure checked by parsing with pulldown-cmark, math corpus
(`tests/math-corpus.tsv`, typst → expected TeX), round trips with
helia-texmath (TeX → typst → TeX reaches a fixpoint) over helia-texmath's corpus
and every formula of the real project's Forester output, escaping property
tests, end-to-end exports of `fixtures/minimal` (min-0001, min-0007,
base theorem kinds, profiles, `--all`). With `pdflatex` on `PATH` or in
`$HELIA_TEX_BIN` (e.g. `$(nix build .#tex --print-out-paths)/bin`), LaTeX
output and the whole math corpus are compiled (with bibtex for citations);
otherwise those checks are skipped.
