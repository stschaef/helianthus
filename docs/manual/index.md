# Helianthus user manual

Helianthus (the `helia` command) is a compiler for zettelkasten-style networks of notes, in the lineage of
Forester and Kodama. Entries are written in a language that reads and behaves
like typst, render to templateable HTML (and to PDF through an embedded typst
engine), and rebuild incrementally in tens of milliseconds.

## Contents

| Page | Covers |
|---|---|
| [Quickstart](quickstart.md) | A tiny project: `helia new`, `helia build`, `helia serve` |
| [Overview](overview.md) | What helia is for, its constraints and non-goals |
| [Concepts](concepts.md) | Project, entry, ID, label, kind, layout, fact, query, extern, capture, widget, asset, reference |
| [Language](language.md) | Syntax, the supported typst subset, deliberate differences from typst, modules, the `helia` namespace, citations, highlighting |
| [Kinds](kinds.md) | Declaring kinds; fields, relations, layouts, skeletons, PDF options; the base kinds |
| [Facts and queries](facts-and-queries.md) | Core relations, derived relations, the Datalog dialect, stratification |
| [Rendering and themes](rendering.md) | Layouts and page furniture, transclusion, TOC, backlinks, theme, output, visibility, diagnostics |
| [PDF export](pdf.md) | `helia pdf`, element mapping, preambles, `helia build --pdf` |
| [Externs](externs.md) | Foreign renderers: declaring, calling, caching, sandboxing; the base externs |
| [Captures](captures.md) | Referencing code in files and repositories, pinned or not |
| [External sources](external-sources.md) | Linking, wrapping and transcluding pages of other websites (nLab, Wikipedia) and other projects; snapshots and `helia external refresh`; reference import |
| [Link types](links.md) | Typed links (`doi:`, `arxiv:`, `file:`, `agda:`, `nlab:`, `wiki:`, ...) declared in entries with `helia.link-type`, `[links] types`, resolution to reference entries, `link-ext` facts |
| [Widgets](widgets.md) | Interactive elements, bundling, the mount contract |
| [Tasks, agendas and clocking](tasks.md) | Scheduled and deadline dates, repeaters (`+1w`, `++1m`, `.+1d`), habits, effort, `blocked-by`, completion logs, the agenda views, `calendar.ics` VTODOs, `helia clock` and clock tables |
| [Actions](actions.md) | Named callbacks declared in entries (`helia.action`) producing project edits; `helia action`, `action.run`, `api.action`, `helia-run-action`; permissions and dry runs |
| [Sync across devices](sync.md) | `helia sync serve` and `run`: one CRDT document for the tree, replicas bridging it to files, merges without conflicts, history at quiet points (`helia history`), deploys from the hub (`helia deploy`), the web app, live Emacs buffers, security, setup |
| [Slides and scenes](slides-and-scenes.md) | Slide decks (`@base/slides`), programmable animations with interactive inputs (`@base/scene`) |
| [Literate programming](literate.md) | Chunks, noweb references, `helia tangle`/`helia detangle`, literate Agda (checking, semantic highlighting), running code in the browser |
| [Build model](build.md) | Pipeline, incrementality, determinism, the daemon |
| [Configuration](configuration.md) | `helia.toml` reference |
| [CLI and daemon API](cli.md) | Commands, JSON-RPC methods, the language server |
| [Formatting](fmt.md) | `helia fmt`: `#helia.meta` layout, filling overlong paragraphs with math kept whole, LSP formatting, M-q and format-on-save in Emacs |
| [Storage and history](storage.md) | The content-addressed store, git, `helia gc` |
| [Migration](migration.md) | From Forester (the separate `scripts/forester-convert` tool), fx and the Forester vocabulary |

The base library (kinds, layouts, externs and derived relations shipped with
helia) is described in [Kinds](kinds.md#the-base-kinds),
[Externs](externs.md#the-base-externs) and
[Facts and queries](facts-and-queries.md#derived-relations); its source is
`base/` in the helia distribution (see `base/README.md`).

Conventions: shell commands start with `$`; entry source is typst-syntax
highlighted; *helia* means the tool and `helia` its command.

## License

helia is licensed under the Zero-Clause BSD license (0BSD, see `LICENSE` at
the root of the repository): use, copy, modify and distribute it for any
purpose, with or without attribution. Third-party code, fonts and data
compiled into the `helia` binary keep their own licenses and are listed,
with the notices a redistributed binary must carry, in
`THIRD-PARTY-NOTICES.md` and `third-party/`. Some test data in the
repository carries another license: the nLab and Wikipedia page snapshots
under `fixtures/external/` (CC BY-SA 4.0); see `THIRD-PARTY-NOTICES.md`.
The Forester converter in `scripts/forester-convert` is licensed
GPL-3.0-or-later, because it contains code derived from Forester; it is a
separate program, not part of the 0BSD helianthus crates or the `helia`
binary (see [Migration](migration.md#from-forester)).
