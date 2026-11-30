# helia-search

Site search for the Helianthus compiler: the index written by helia-build under
every profile's output (`search/`), the palette on every page
(`base/theme/search.js`, `base/theme/search.css`), and the Rust search used
by `helia search` and the daemon method `search.run`.

The browser and Rust implement the same spec (below); the tests in
`tests/js.rs` (and `helia-build`'s `tests/search.rs`) run both on the same built index and compare the ranked
results.

## Configuration

```toml
[search]
enabled = true              # write search/ and put the palette on pages
exclude-kinds = ["daily"]   # kinds left out of the index
exclude-tags = ["noindex"]  # entries with any of these tags are left out
max-snippet-length = 160    # characters
```

## What is indexed

One document per page the profile publishes (so a public index never
contains a private entry), minus excluded kinds and tags:

| Field | Source |
|---|---|
| `id`, `url` | entry ID; page URL as the site links it (`<id>.html` or `/<id>/`) |
| `title` | plain text of the title |
| `kind`, `tags`, `authors`, `date` | `kind`, `tag`, `author`, `date` facts |
| `headings` | `[text, anchor, level]` for every heading of the body; `anchor` is the heading's label as an HTML id (labelled headings only) |
| `body` | plain text of the entry's first-pass body: the content before the kind's layout, so no backlinks, related entries, definitions, references or rail; transclusions are left out (the child is its own document); code source is text like any other, and each formula is one U+FFFC (not a word character, so formulas are not indexed) |
| `math` | the body's formulas in order, one per U+FFFC: `[MathML or null, source]` (the MathML the page shows, from the extern cache; `null` when the build has none); omitted when there are none |

Results deep-link to the first heading that matches: `url#anchor`, or a
text fragment `url#:~:text=<heading>` for unlabelled headings.

## Text

Both implementations, character by character:

1. **Fold**: lowercase, NFKD, drop combining marks (`General_Category=Mark`),
   lowercase again (`fold_char` / `foldChar`).
2. **Tokens**: maximal runs of folded characters that are `Alphabetic` or
   `Numeric` (`char::is_alphanumeric`; JS `/[\p{Alphabetic}\p{N}]/u`).
   So `$x^2 + alpha$` gives `x`, `2`, `alpha`, and `arrow.r` gives `arrow`, `r`.
3. **Words**: tokens of 2..=40 characters that are not stop words
   (`an and are as at be but by for from has have in is it its of on or
   that the this to was were will with`).
4. **Stem** (light plural folding): `-ies` → `-y` when longer than four
   characters; a final `s` is dropped when longer than three characters and
   not after `s`, `u` or `i`.

## Index format

Every file is a script `heliaSearchData(KEY, JSON);` so the palette loads it
with a `<script>` element (works over `file://` without a server). JSON is
compact and deterministic (terms sorted, stable key order).

| File | KEY | Content |
|---|---|---|
| `search/index.js` | `"index"` | manifest (below) |
| `search/entries.js` | `"entries"` | `[[id, title, kind, tags, url, date], ...]` in `ids` order: the palette's fzf candidates |
| `search/t/<shard>.js` | `"t/<shard>"` | `{term: postings}` for the terms of one shard |
| `search/d/<bucket>.js` | `"d/<bucket>"` | `{id: document, ...}` for the documents of one bucket, by ID; a document is `{id, title, kind, tags, authors, venue, date, url, headings, body, math?}` (body cut at 20000 characters, `math` to the formulas it keeps) |

Shard file names pass the key through `safe_name`: `[A-Za-z0-9_.-]`
kept, every other UTF-8 byte as `~XX`.

**Buckets**: a document's bucket is the 32-bit FNV-1a hash of its ID's
UTF-8 bytes modulo 512 (`BUCKETS`), written in decimal. The count is fixed,
so a site has at most 512 document files however many entries it has, and a
document's bucket depends on its ID alone: adding, removing or editing a
document re-serializes only its own bundle. Only non-empty buckets have a
file.

Manifest: `{"version": 2, "n": N, "prefix": P, "snippet": S, "ids": [...],
"buckets": [...], "bundles": {bucket: hash}, "dates": [...], "shards": {key: hash},
"entries": hash}`. Documents are numbered by position in `ids` (sorted by ID);
`buckets[n]` is document `n`'s bucket; `dates[n]` is `YYYYMMDD` or 0;
`bundles[bucket]` / `shards[key]` are 8 hex digits of the file's BLAKE3 hash, used
as `?hash` query strings so a browser never mixes stale shards with a new
manifest.

**Terms**: stemmed words, plus filter terms `tag:<folded tag>`,
`kind:<folded kind>`, `author:<word of an author name>`.

**Postings**: a flat array `[Δdoc, weight, Δdoc, weight, ...]` sorted by
document number (deltas from the previous document; the first is absolute).
Weight bits: 128 title, 64 heading, 32 tags/authors/ID, low five bits the
body occurrence count (saturating at 31). Filter terms have weight 0.

**Shards**: when the index has fewer than 6000 postings, one shard `all`
(`prefix` 0). Otherwise (`prefix` 2) a word's shard is its first two
characters and a filter term's shard is its field name (`tag`, `kind`,
`author`). A query of `k` words loads at most `k + 1` word shards plus one
shard per filter field; document bundles are loaded only for displayed
results.

**Incrementality**: the index is resident per profile. A document is
re-extracted only when its entry's first pass re-ran; an update with the same
set of IDs touches only the postings of changed documents and re-serializes
only the shards containing those terms, the bundles of the changed documents and the
manifest. Unchanged files are not rewritten (the build's event log shows
`search` events `doc:<id>`, `shard:<key>`, `manifest`; `index` for a full
rebuild when entries are added or removed).

## Queries

Whitespace-separated chunks. `tag:V`, `kind:V`, `author:V` (field name case
insensitive) are filters; for `author`, each word of `V` is a filter.
Everything else is tokenized into words. The last word is also matched as a
prefix when the query does not end in whitespace and its last chunk ends in
a word character (so results appear while typing).

## Titles (fzf)

The browser palette also matches titles with fzf's own algorithm
(`helia/fzf.js`: the fzf-for-js port, v0.5.2, BSD-3-Clause, loaded when the
palette opens), in extended mode (`'exact`, `^prefix`, `suffix$`, `!not`,
`a | b`), over one line per entry as the Emacs client lists them:
`Title  id  kind  :tag1:tag2`. Its matches come first, in fzf's order; the
full-text matches below follow, without the entries already listed (none
when the query uses an fzf operator). A query with filters, and
`helia search`, use the index alone.

## Ranking

- For each query word `w`: the matching terms are `stem(w)`, for the
  prefix word every word term starting with `w`, and (**fuzzy**) every word
  term of `stem(w)`'s shard within `fuzz(stem(w))` edits of it: optimal
  string alignment distance in characters (insertions, deletions,
  substitutions, swaps of adjacent characters), where `fuzz` is 0 under four
  characters, 1 from four, 2 from eight. So a typo in the first `prefix`
  characters is not found in a sharded index.
- A document's score for `w` is the maximum over matching terms of
  `field(weight) + (term == stem(w) ? 2 : 0)` (for a term matched only
  fuzzily, `floor(field(weight) / 2)`, so exact and prefix matches rank first), where
  `field = 100·title + 30·heading + 20·meta + (count > 0 ? 5 + min(count, 4) : 0)`.
- A document matches when every word has a positive score and, for every
  filter `(field, v)`, it has some term `field:x` with `x` starting with `v`.
- Score = `floor(sum over words · weight(kind) / 100)`, where `weight` is the
  document's kind weight in percent (`[search] kind-weights`, default 100;
  the manifest's `weights` lists it per document). Order: score descending, then date descending
  (undated last), then document number ascending. A query with only filters
  lists the matching documents by date.

## Snippets

Around the first body token matching a query word (same matching as
ranking, fuzzy included): start `max/3` characters before it, snapped forward to a word
start; at most `max` characters, snapped back to a space; `…` marks cuts.
Every matching token inside is highlighted. Without a match: the start of
the body. A snippet counts each formula as its one U+FFFC; the palette
shows the formula's MathML there (its source in `code` without one), and
text output (`helia search`, the Rust `Hit`) prints it as `$source$`, the
highlights moved along.

## Tests

```sh
cargo test -p helia-search                      # tokenizer, ranking, index format, incremental updates, JS parity
cargo test -p helia-build --test search         # per-profile index, event log, determinism, e2e sizes and timings
```
