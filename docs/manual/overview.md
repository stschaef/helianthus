# Overview

helia compiles your notes, a directory of small, densely linked entries, into a
website, and any note with its transclusions into a PDF. It follows Forester
and Kodama in spirit: every note has a permanent ID, notes embed
(*transclude*) other notes, metadata is queryable, and backlinks come for
free. Its source language is typst's.

## Constraints

In priority order:

1. **Speed.** A single-entry edit re-renders in tens of milliseconds. A cold
   build of a 700-entry project takes a few seconds, once; after that
   everything is incremental. For comparison, measured on an Apple Silicon
   laptop:

   | Build | Time |
   |---|---|
   | Forester, full build, 690 trees, no incremental mode | 5.5 s |
   | Kodama cold, 600 markdown sections | 0.32 s |
   | Kodama cold, 600 markdown + 100 typst sections, subprocess per typst file | 14.9 s |
   | Kodama, one markdown edit | 0.13 s |
   | One `typst compile --format html` subprocess | 0.15 s |

   helia's targets: one-entry edit to updated HTML under 50 ms (excluding
   uncached externs); cold build of 700 entries under 3 s (excluding
   externs).

2. **Extensibility without predeclaration.** New kinds of content, foreign
   renderers, widgets and relations are declared in ordinary entries, never
   in the compiler. Even the built-in kinds (`theorem`, `todo`, ...) and the
   LaTeX renderer are entries of the base library.

3. **Typst is the intended experience.** Default syntax does what typst does,
   with no annotation. `$...$` is typst math. Departures from typst are either
   features typst lacks (links, transclusion, queries) or explicit errors at
   elaboration time.

4. **A small, fixed core API** that editors script against, so editor modes
   stay thin (see [CLI and daemon API](cli.md)).

5. **Portability.** Any entry, with its transclusions, exports to a
   self-contained PDF through the embedded typst engine. This is why layouts
   produce a content tree rather than HTML.

## Non-goals for v1

Dependent typing; org-style sessions for code execution; a mobile client
(the daemon API is designed so one is possible later); a WYSIWYG editor;
CJK-specific typography; PDF export of interactive widgets beyond a static
fallback.

## How it fits together

```
entry source ──parse──▶ syntax tree ──elaborate (pass 1)──▶ facts, exports, body
                                                   │
                        fact database + derived relations (Datalog)
                                                   │
             ──elaborate (pass 2)──▶ page content (queries answered, layout applied)
                                                   │
                        backend: HTML (theme CSS)  or  typst ──▶ PDF
```

The first pass of every entry produces its facts; queries run in the second
pass against the complete fact database, so facts never depend on query
results. Externs (LaTeX, Graphviz, ...) run in parallel after elaboration and
are cached by content hash. The compiler is a library held resident by a
daemon; `helia build` and `helia serve` are clients of it. See
[Build model](build.md).
