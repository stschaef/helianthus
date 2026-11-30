# helia-highlight

Build-time, class-based syntax highlighting for raw blocks (see
[Syntax highlighting](../../docs/manual/language.md#syntax-highlighting)).

```rust
let h = helia_highlight::Highlighter::new(&config.highlight.tree_sitter); // e.g. ["agda"]
let inner: Arc<str> = h.highlight("rust", "fn main() {}"); // inner HTML of <code>
h.supports("agda"); // true
let css = helia_highlight::theme_css("GitHub", "OneHalfDark");
```

- `Highlighter` is `Send + Sync`; syntax definitions load once per process.
  Results are memoized by `blake3(lang, text)` (equal inputs return the same
  `Arc`; the memo is cleared when it passes 16k entries).
- Output is deterministic, HTML-escaped, and uses only `class` attributes:
  a TextMate scope `constant.numeric.rust` becomes
  `<span class="hl-constant hl-numeric hl-rust">`. Every engine uses this
  vocabulary, so one stylesheet themes all languages.
- Unknown language (or `""`, `text`, `plain`): escaped plain text. The
  renderer keeps `class="language-x"` on `<code>`.

## Languages

| Engine | Languages |
|---|---|
| hand-written lexer, refined by tree-sitter | `agda`, `lagda` |
| `typst_syntax::highlight` | `typ`, `typst`, `helia` (markup mode), `typc` (code mode) |
| syntect (default syntaxes + bat's extras via `two-face`, pure-Rust regex) | rust, python, haskell, typescript/tsx, javascript/jsx, bash/sh/zsh, json, toml, yaml, nix, c, c++, java, go, ocaml, latex, markdown, html, css, sql, make, dockerfile, ... (anything syntect finds by name or extension) |

Aliases: `rs`, `py`, `hs`, `ts`, `js`, `sh`, `shell`, `zsh`, `console`,
`yml`, `md`, `tex`, `c++`.

**Agda.** The lexer classifies keywords, `-- line` and nested `{- block -}`
comments, `{-# pragmas #-}`, strings, characters, numbers, holes (`?`,
`{! !}`, class `hl-hole`), reserved symbols (`→ : = | λ ∀ \`), sorts
(`Set`, `Set₁`, `Setω`, `Prop`, `Type`), names in type signatures
(`f g : A` at the start of a line), `data`/`record` names and module names.
When `[highlight] tree-sitter` contains `agda`, the `tree-sitter-agda`
grammar's highlight queries (run through `tree-sitter-highlight`) refine
plain names: binders become `hl-variable hl-parameter`. The grammar's
coarse or lexical captures are ignored (it colours every identifier as a
function and mis-parses nested comments), so the output is the same shape
with or without tree-sitter and a parse error only loses refinements.

## Theme CSS

`theme_css(light, dark)` renders CSS for the `hl-` classes from syntect/bat
theme names. Light applies unless the reader prefers dark; `data-theme="light"`
or `data-theme="dark"` on `<html>` overrides the preference (the same
convention as `base/theme/theme.css`). The two rule sets are mutually
exclusive, so colours never leak between themes. It also styles `.hl-hole`.

`base/theme/highlight.css` is generated with the defaults (`GitHub`,
`OneHalfDark`) and kept current by the test
`base_theme_highlight_css_is_current` (which rewrites it when it differs).

## Tests

`cargo test -p helia-highlight`: a snapshot per bundled language
(`fixtures/highlight/sample.*`), Agda with and without tree-sitter,
text preservation, unknown-language escaping, memoization, determinism
across threads, and the theme CSS.
