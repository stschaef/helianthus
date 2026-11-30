# helia-texmath

LaTeX math to typst math, plus small helpers for printing typst source
(`typst::{str_lit, escape_markup, raw_block, raw_inline}`). helia-external
uses it for math in imported nLab/Wikipedia pages and remote sites and for
printing imported references; helia-export's tests use it for round trips
with its typst → TeX translator.

```rust
let typ = helia_texmath::tex_to_typst("\\frac{a}{b}", &helia_texmath::MacroTable::new())?;
assert_eq!(typ, "frac(a, b)");
```

## Math

`tex_to_typst` translates mechanically: atoms separated by spaces (`ab` is
`a b`, since typst reads `ab` as one identifier); Greek and operators by
name (`alpha`, `lim`) or as Unicode characters (`⊗`, `⟨`, `->`), which are
stable across typst versions; `\frac`, `\binom`, `\sqrt[n]`, scripts with
braces, `\left..\right` to `lr(..)`, `\middle`, `\big..`, accents, font
commands (`\mathbb` → `bb`, `\mathcal` → `cal`, `\mathsf{Fin}` →
`sans("Fin")`, `\mathbf{Set}` → `bold("Set")`, `\mathrm{hom}` → `"hom"`: runs of
letters are quoted so typst sets them upright, as LaTeX does), `\text..`,
`\operatorname`, spacing, `\not`, `\xrightarrow`, `\overset`/`\underset`/
`\stackrel`, `\limits`, `\mathchoice` (the display or text branch),
`\displaystyle`..., `\pmod`, `\substack`, and the environments `aligned`,
`align`, `gather`, `split`, `equation` (alignment), `matrix`, `pmatrix`,
`bmatrix`, `Bmatrix`, `vmatrix`, `Vmatrix`, `array` (`mat(..)`), `cases`.
Commas, semicolons and colons from the source are escaped inside typst
function arguments; scripts on relations are wrapped in `scripts(..)` (typst
would set them as limits). KaTeX's `\htmlStyle{..rotate(180deg)..}` on `⊸`
and `&` (the author's `\tol` and `\parr`) becomes `⟜` and `⅋`.

Anything else (unknown commands, `\color`, `\href`, `\hspace`, unsupported
environments such as `tikzcd`) is reported as `Unsupported` with a reason;
callers fall back to the `katex` extern. `MacroTable` holds plain TeX macros
(`\newcommand`-style) expanded before translation, and commands registered
with `MacroTable::define_variable_command` (`\param{x}` becomes `#x`, a typst
variable inside math; the Forester converter in `scripts/forester-convert`
uses it for macro parameters). `tex_to_typst_mode`
selects display or inline style.

## Tests

- `tests/math_corpus.rs`: `fixtures/texmath/math-corpus.tsv` (TeX, then the
  expected typst or `!katex <reason>`); every translation also parses as
  typst math, and compiles with the typst CLI when it is installed.
- Unit tests in `src/math.rs` and `src/typst.rs`.

`examples/tex2typst.rs` translates formulas from stdin
(`cargo run -p helia-texmath --example tex2typst`).
