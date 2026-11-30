# Formatting

`helia fmt` lays out `.hel` sources. It edits whitespace only, keeps
everything else byte for byte, and leaves alone what already fits, so
your own line breaks survive.

```sh
$ helia fmt                       # the project's entry directories
$ helia fmt entries/category a.hel
$ helia fmt --check               # list what would change; exit 1 if anything would
$ helia fmt --stdin < a.hel       # stdin to stdout
$ helia fmt --stdin --lines 12:12 < a.hel   # only the paragraph(s) on line 12
```

`--lines A:B` (1-based, inclusive) or `--range A:B` (bytes) restrict the
edits to what meets the range, and refill the paragraphs there even if
they fit; they take one file or `--stdin`. `--width N` (default 80). Files
with syntax errors are reported and skipped.

## Rules

- `#helia.meta(..)` is always one named argument per line, two spaces in,
  with a trailing comma and `)` alone:

  ```typst
  #helia.meta(
    title: [Nominal Sets],
    visibility: "public",
    tags: ("category-theory", "nominal-set"),
    date: "2026-10-01",
  )
  ```

  Other calls standing on their own line(s) get this layout only when a
  line is wider than 80 columns. Values are kept verbatim; a single-line
  content value (`title: [..]`) too wide for its line is filled, four
  spaces in.
- A prose paragraph is refilled, greedily, only when one of its lines is
  wider than 80 columns (or it meets `--lines`/`--range`). Inline math
  `$..$` is never broken: it moves to the next line whole. A formula wider
  than a line of its own is broken at its top-level spaces (never inside
  parentheses or a call's arguments), preferably before a relation or
  operator (`=`, `->`, `iso`, `tack.r`, `:=`, ..), continuation lines two
  spaces in; the prose after it starts a new line.
- Display math (`$ .. $`) is never joined with prose; its lines wider than
  80 columns are broken the same way.
- List, enum and term items fill with a two-space hanging indent; content
  blocks (`#definition[..]`, `#helia.link(..)[..]`) fill like prose.
- Never touched: strings, raw text and blocks (`#cd(```..```)` too), code,
  `#let`, `#import`, `#show`, `#set`, headings, comments.
- A line never starts with a word that would read as a list marker or a
  heading (`-`, `+`, `/`, `=`, `1.`).

Formatting is idempotent, and does not change what an entry renders to:
the result is parsed again and compared with the original modulo
whitespace and trailing commas, and an edit that would change the parse is
dropped (and counted in the summary). Math broken over lines keeps its
rendering, but a formula's source text (the `aria-label` of rendered math,
the search index) carries the new line breaks.

## Editors

The language server answers `textDocument/formatting` and
`textDocument/rangeFormatting` with the same edits. In Emacs (`helia-mode`),
M-q formats the paragraph at point (or the lines of the region) through
`helia fmt --stdin --lines`, and lays out a `#helia.meta(..)` with point in
it; `helia-fmt-buffer` formats the buffer, and `helia-fmt-on-save` does so
before every save. `fill-column` is `helia-fmt-width` (80). Auto-fill
agrees with the formatter: it never breaks inside math or before a list
marker. With an older `helia` that has no `fmt`, M-q falls back to Emacs'
own filling.
