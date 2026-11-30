# helia-fmt

The source formatter of `.hel` files (docs/manual/fmt.md), behind `helia
fmt`, the language server's formatting requests and M-q in Emacs. Pure:
text in, edits out, over the lossless `typst-syntax` tree.

```rust
let out = helia_fmt::edits(src, &helia_fmt::Options { width: 80, range: None });
// out.edits: sorted, disjoint byte-range replacements; out.rejected: edits
// dropped because the result would parse differently; out.skipped: syntax errors
let text = helia_fmt::apply(src, &out.edits);
let para = helia_fmt::Options { range: Some(helia_fmt::line_range(src, 12, 12)), ..Default::default() };
```
