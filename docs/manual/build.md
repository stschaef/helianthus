# Build model

## Pipeline

Per entry:

1. source text
2. parse tree (typst-syntax)
3. elaborated module (pass 1): definitions, types, facts, dependency edges,
   extern and capture requests, the body before layout
4. page content (pass 2): queries answered, the kind's layout applied
5. backend output: HTML, or typst source then PDF
6. the written file

Global stages: fact database assembly, derived relations, query memo, extern
execution, asset copy, widget bundles, sidecar JSON.

Rendering never produces facts, so the graph is acyclic by construction.

## Incrementality

The build is a memoized query graph in the style of salsa:

- Every node hashes its output; downstream nodes rerun only when an input
  hash changed, never merely because an input was recomputed (early cutoff).
  Re-saving a file unchanged re-runs only its parse.
- Inputs are source files, captured files, resolved revisions, asset bytes,
  extern results, bibliography files and configuration, each fingerprinted.
- Relations carry hashes, and a query's memo is keyed on the hashes of the
  relations it reads: editing a note that changes no tags leaves every tag
  query cached.
- `backlink` is keyed by target, so a new link from A to B changes B's page
  and nothing else.
- Imports are edges per definition, not per module: editing one macro
  re-renders only the entries using it.
- Changing configuration invalidates what depends on the changed keys.

Targets: a one-entry edit reaches updated HTML in under 50 ms (excluding
uncached externs); a cold build of 700 entries takes under 3 s (excluding
externs).

## Effects

Externs and captures run in parallel on a bounded pool. Pages that need a
pending extern result are deferred, not blocked: everything else is written
first, and the deferred pages follow as results arrive.

## Determinism

The same inputs produce byte-identical output, including the order of query
results, facts and JSON sidecars. `helia.date.today()` is the one exception:
entries that use it (or run queries mentioning `today`) are re-rendered when
the date changes, and the build date is recorded in the sidecar. For tests,
`HELIA_TODAY` and `HELIA_NOW` pin the build date and the PDF creation time.

## The daemon

The compiler is a library; the daemon holds the graph resident. `helia build` is
a client that connects to a running daemon or runs one in-process. Watchers
cover the entries roots, captured paths, asset directories, bibliography
files and configuration.
