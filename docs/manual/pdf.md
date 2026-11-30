# PDF export

```
$ helia pdf ID [--out PATH] [--depth N] [--profile NAME]
```

produces a self-contained PDF of one entry and its transclusions. There is no
subprocess and no LaTeX: the entry's second-pass content, with transclusions
expanded to the requested depth and the kind's PDF layout applied, is printed
as typst source and compiled by the embedded typst engine, which keeps fonts
and packages loaded for the daemon's lifetime.

## Options

| Option | Effect |
|---|---|
| `--depth N` | transclusion depth (default unlimited; `--depth 1` keeps children, drops grandchildren) |
| `--profile NAME` | respect that profile's visibilities: transclusions of entries it does not write are omitted |
| `--out PATH` | where to write the PDF |

`helia build --pdf` exports every entry whose kind sets `pdf.export: true`,
writing each PDF next to its HTML.

## Preambles and layouts

A kind's `pdf` record controls export:

```typst
#let paper = helia.kind(
  name: "paper",
  ...,
  pdf: (
    preamble: ```typ
      #set page(paper: "us-letter", margin: 1in)
      #set text(font: "New Computer Modern", size: 10pt)
      ```.text,
    layout: paper-pdf-layout,     // optional; default: the kind's layout
    export: true,
  ),
)
```

The printed document is: the project-level preamble (the entry named by
`[pdf] preamble` in helia.toml, whose exported `preamble` is used), then the
kind's `pdf.preamble` (inherited from its parent when unset; the base kind
`note` supplies A4 pages, Libertinus Serif, justified paragraphs and numbered
headings), then the content. A layout can also branch on `helia.target ==
"pdf"` instead of providing a separate `pdf.layout`.

## Element mapping

| Content | In the PDF |
|---|---|
| paragraphs, headings, lists, quotes, tables, figures, footnotes, emphasis, strong, labels | their typst counterparts |
| raw blocks | typst `raw`, highlighted by typst |
| `$...$` math, typst islands | verbatim (they are typst already) |
| `svg` and `png` extern results | embedded with `image` |
| `html` extern results | their text content, with a warning |
| `text` extern results | raw |
| entry links | internal references when the target is transcluded in the same document, else links to the entry's public URL (`[project] base-url`) |
| citations and reference lists | formatted by hayagriva, as in HTML, so numbering agrees |
| widgets | their slot content if any, else a placeholder naming the widget and linking to the entry's URL |
| captures | raw blocks with a caption carrying path and revision |
| `helia.html` | its text content, with a warning (`W-PDF-FALLBACK`) |
| groups and spans | their body |
| images | embedded |
| PDF assets | embedded page by page as images (rasterized by a `pdftoppm` extern by default) |

## Caching

A PDF is a build product cached in the store under the hash of the printed
typst source and preamble, so exporting again is free when nothing changed.
Exports are deterministic: with the creation date pinned (`HELIA_NOW`), the same
entry yields byte-identical PDFs.
