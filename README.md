# Helianthus

Helianthus is a zettelkasten note-taking tool, and its name is the genus of the sunflower.
It is heavily inspired by [Forester](https://www.forester-notes.org) and
[Kodama](https://github.com/kodama-community/kodama). You write your notes as
a directory of small, densely linked entries. Each entry has a permanent ID
and is written in a language that reads like [typst](https://typst.app).
`helia`, the command-line tool, compiles them into a website, and any entry
together with what it transcludes into a PDF.

I built Helianthus as a personal productivity tool, for my own use. It is
developed with AI as an experiment in how effective current LLMs are at
willing my ideal productivity software into existence. So far I have found
them quite effective.

You are welcome to open issues and pull requests, but I aim to be a user of
this tool rather than its maintainer, so don't expect me to be very involved.

## What it does

- **Entries and links.** Each note is one `.hel` file with a permanent ID.
  Notes link to and transclude one another, and backlinks come for free.
- **Kinds.** An entry declares what it is (`definition`, `theorem`, `todo`,
  `person`, `reference`, or a kind you define), which sets its fields,
  its layout and the facts it contributes.
- **Facts and queries.** Metadata from every entry goes into a fact database
  that you query in Datalog, from the command line or inside an entry, where
  the result renders as a live list.
- **Fast, incremental builds.** A resident daemon recompiles only what
  changed, so an edit to one entry shows up in the browser in tens of
  milliseconds.
- **PDF export.** Any entry, with its transclusions, is printed as typst and
  compiled by an embedded typst engine.
- **Externs.** LaTeX, Graphviz and other renderers run in a sandbox, and
  their results are cached by content hash.
- **Tasks.** Todos with scheduled and deadline dates, repeaters, agendas,
  clocking and a calendar feed.
- **More.** Typed links (`doi:`, `arxiv:`, `nlab:`, …), reference import,
  snapshots of external pages, captured code, interactive widgets, slides
  and animated scenes, literate programming (including literate Agda),
  encrypted entries, per-profile visibility (public, draft, private, …),
  `helia fmt`, and sync across devices.
- **Editors.** A language server, and an Emacs client in
  [`clients/emacs`](clients/emacs/README.md).

## Install

With Nix:

```
$ nix run github:stschaef/helianthus -- --help
$ nix profile install github:stschaef/helianthus
```

`nix develop` gives a shell with the toolchain. `nix develop .#tex` adds LaTeX
and KaTeX.

With Cargo (Rust 1.85 or later):

```
$ cargo install --git https://github.com/stschaef/helianthus helia-cli
```

## Usage

A project is a directory with a `helia.toml` and an `entries/` directory:

```
$ mkdir notes && cd notes
$ printf '[project]\nid-prefix = "me"\n' > helia.toml
$ mkdir entries
$ helia new --kind definition --title Monoid   # allocates me-0001 from a skeleton
```

An entry looks like this:

```typst
#import "@base/definition": definition
#show: definition
#helia.meta(title: [Monoid], tags: ("algebra",))

A *monoid* is a set with an associative operation and a unit.
See #helia.link("me-0002")[uniqueness of units].
```

Then:

```
$ helia serve                     # build, watch, and serve on http://127.0.0.1:1313/
$ helia build                     # write the site to output/
$ helia check                     # report diagnostics without writing
$ helia query '?X -: todo ?X "pending" ?Due order by ?Due'
$ helia pdf me-0002 --out units.pdf
```

The [manual](docs/manual/index.md) covers everything else. Start with the
[quickstart](docs/manual/quickstart.md).

## License

Helianthus is released under the [Zero-Clause BSD license](LICENSE) (0BSD).
You may use, copy, modify and distribute it for any purpose, with or without
attribution. Third-party code, fonts and data compiled into the binary keep
their own licenses; see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

The one exception is the Forester converter in
[`scripts/forester-convert`](scripts/forester-convert/README.md). It
contains code derived from Forester, so it is GPL-3.0-or-later. It is a
separate program and is not part of the `helia` binary.
