table, a predictive parse of `id + id` with stack, input and growing tree).
# Interactive demos

Sources of three educational widgets, written in self-contained TypeScript
(no npm; bundled with esbuild):

| Widget | Source | Bundle | Page |
|---|---|---|---|
| `base-playground` (`@base/playground`) | `src/playground`, `src/heliawasm.ts` | `base/assets/playground.js` (+ `base/assets/helia.wasm`) | `fixtures/demos/entries/playground.hel` |
| `stlc` | `src/stlc` | `fixtures/demos/assets/stlc.js` | `fixtures/demos/entries/stlc.hel` |
| `ll1` | `src/ll1` | `fixtures/demos/assets/ll1.js` | `fixtures/demos/entries/ll1.hel` |

Slide decks (`@base/slides`, animated with `@base/scene`, ending on the live widget):
`fixtures/demos/entries/stlc-slides.hel` (typing derivation goal by goal, CBV
reduction as glyph morphs, capture-avoiding substitution) and
`fixtures/demos/entries/ll1-slides.hel` (FIRST and FOLLOW fixpoint rounds, the
table, a predictive parse of `id + id` with stack, input and growing tree).

`src/common` holds the DOM helpers, the shared styles (on the helia theme's
tokens, so light and dark themes work) and the playground's typst-math
fallback renderer.

```sh
demos/build.sh                          # rebuild the three bundles
nix develop .#wasm -c demos/build.sh wasm   # also rebuild helia.wasm (crates/helia-wasm/README.md)
demos/test.sh                           # node tests (all); demos/test.sh stlc ll1 ... for some
helia build fixtures/demos                 # the demo project
```

Tests (`test/*.test.ts`, run with `node --test` after bundling):

- `stlc`: parser and printer, typing rules and derivations, localized type
  errors, capture-avoiding substitution, call-by-value / call-by-name /
  normal-order reduction sequences, type preservation on examples.
- `ll1`: grammar parsing, nullable / FIRST / FOLLOW of the dragon-book
  expression grammar with their fixpoint rounds, the parse table, parse
  steps, panic-mode recovery, conflicts of the left-recursive and dangling
  else grammars, the tokenizer.
- `playground`: `base/assets/helia.wasm` compiles, reports UTF-16 diagnostic
  ranges and recovers from overflow; every lesson's solution meets all its
  goals and every starter leaves one open; the math fallback; the widget
  mounted in a DOM shim compiles, checks goals, shows problems and facts.
- `widgets`: the STLC and LL(1) widgets mounted in the DOM shim of
  `crates/helia-widgets/tests` and driven through tabs and steppers.

Rust: `cargo test -p helia-wasm` checks native/wasm parity (`tests/parity.rs`)
and builds `fixtures/demos` end to end (`tests/demos.rs`: no errors or
warnings, per-page widgets, decks with compiled scenes and no scene warnings).
