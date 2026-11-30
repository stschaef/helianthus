# helia-literate

Literate programming for helia (docs/manual/literate.md): chunk facts, noweb
expansion, tangling with optional line directives, detangling, and Agda
support (module bundles, `--html-highlight=code` tokens sliced per chunk,
error messages mapped back to chunk lines). Pure: no I/O except
`write_if_changed` and `LiterateConfig::load`.

```rust
use helia_literate::{Index, TangleOptions, LiterateConfig};

let ix = Index::from_facts(facts.iter());          // or Index::new(pieces_from_rows(&rows))
for d in ix.diagnostics() { /* E-TANGLE-*, W-TANGLE-AFTER, with entry + line */ }
let cfg = LiterateConfig::load(root)?;             // [literate] in helia.toml
for f in ix.files() {
    let ex = ix.tangle(&f.file, &TangleOptions { markers: cfg.markers(&f.lang, None) }).unwrap();
    // ex.text, ex.lines[i] = Origin::Piece { piece, line, indent } | Origin::Marker
    helia_literate::write_if_changed(&cfg.out_dir(root).join(&f.file), &ex.text)?;
}
ix.expand_chunk("name", &opts); ix.expand_piece(i, &opts);
ix.chunk("name"); ix.used_in("name"); ix.files_of(i); ix.find(entry, anchor);
ix.agda_bundle("Main.agda");                        // input of base/bin/agda-literate
let r = helia_literate::agda::parse_check(&helper_output); // status, html per module, messages
helia_literate::agda::piece_segments(&ix, i, module, &ex, &tokens, &modules);
helia_literate::detangle::detangle(&ix, &edited_text, &comment, &source_of);
```

Facts (emitted by helia-elab's `helia.chunk` through `Piece::facts`, read back
by `pieces_from_facts` / `pieces_from_rows(PIECES_QUERY)`): `chunk(entry,
name, lang, file, order-key, hash)`, `chunk-body(entry, hash, anchor, line,
after, text)`, `chunk-ref(entry, name, ref)`.

Ordering of the pieces of a chunk: `(order, entry, seq)`, then `after:`
placement (see the crate docs). Line directives: `<comment>helia:begin ENTRY
ANCHOR LINE` / `<comment>helia:end ENTRY ANCHOR` around every piece; a leading
`#!` line stays first.

## Tests

`cargo test -p helia-literate`: unit tests (order keys, refs, slugs, Agda HTML
and message parsing, config) and `tests/tangle.rs` (indentation, appends,
`order`/`after`, cross-entry pieces, every diagnostic with spans, markers,
detangle round trip and refusals, shebangs, facts round trip, only-changed
writes, Agda bundles).
