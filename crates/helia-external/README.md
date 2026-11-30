# helia-external

External sources and reference import for the Helianthus compiler. User
documentation: `docs/manual/external-sources.md` and
`docs/manual/cli.md#reference-import`.

## Pieces

| Module | Does |
|---|---|
| `request` | the request `@base/external` sends (`op`, source config, page, URLs, section) |
| `resolve` | `Resolver`: the wrapped set (`set_wrapped`: `entry` of links, rewritten source links, dependency hashes); the build-time service behind `RunSpec::InProcess("external")`; reads snapshots, extracts, notes requests; no HTTP client |
| `snapshot` | store namespaces `external-doc` / `external-seen`, gc roots |
| `wrap` | wrapped pages: virtual entry IDs `<source>--<slug>`, the generated source of an `external-page` entry, link rewriting to wrapped pages, heading labels, section depth |
| `refresh` | `helia external refresh` / `status`: fetch what builds asked for |
| `http` | the only HTTP client: ureq + rustls, User-Agent, per-host rate limit, `robots.txt`, size limit, URL rewrites (`HELIA_HTTP_REWRITE`) |
| `dom` | html5ever parsing, CSS selector subset |
| `extract` | HTML snapshot → helia `Content` (select, drop, sections, link rewriting, math modes, `ext-html` fallback) |
| `forester` | Forester XML trees and helia content documents → `Content`; `ContentDoc` |
| `publish` | `<id>.content.json` for helia-build |
| `css` | per-source theme CSS scoped under `.helia-ext-<name>` |
| `refs` | `helia ref add` (arXiv, Crossref, DOI negotiation, Highwire landing pages, DBLP), `helia ref import` (BibTeX), keys, PDFs (arXiv, open `citation_pdf_url`, Unpaywall with an email only) |
| `search` | reference search: arXiv, Crossref, OpenAlex, Semantic Scholar, DBLP in parallel; parsers, merge (DOI, arXiv ID, normalized title), ranking (mirrored by `base/assets/paper-search.js`) |
| `mock` | a tiny canned-response HTTP server for tests (doc-hidden) | `PATH?*` routes match any query

Build-side integration lives in helia-build (`ctx.rs`: the extern's dependency
hash follows the snapshot record and the wrapped set; `external.rs`: `Project` methods,
`sync_wrapped` (after the first pass: wrap requests become virtual entries, `Origin::Wrapped`);
the `ext-transclusion` group is expanded like a transclusion by `helia_core::expand`;
`content_docs` in the output writer). Rendering of `ext-html` / `ext-svg`
/ `ext-style` groups is in helia-render (`src/external.rs`).

## Network policy

- `Resolver` has no client: builds cannot fetch. Tests assert that a build
  makes zero connections to the mock server.
- `refresh` and `refs` send `[external] user-agent`, wait
  `rate-limit-ms` per host, honour `robots.txt` `Disallow` for our agent,
  cap bodies at `max-bytes`, never send cookies or credentials.
- PDFs are kept only when the response starts with `%PDF-`; an HTML answer
  (a login page) means "no PDF". Unpaywall is asked only when
  `[references] unpaywall-email` is configured.

## Tests

```sh
export CARGO_TARGET_DIR=target/external
cargo test -p helia-external                 # unit + tests/{extract,render,refresh,refs,wrap}.rs (mock server)
cargo test -p helia-build --test it external_wrap:: # virtual entries: facts, pages, links, backlinks, search, profiles, snapshot
cargo test -p helia-external -- --ignored    # live smoke test: real arXiv + Crossref (and tests/search.rs: all five search APIs)
cargo test -p helia-cli --test e2e external  # CLI end to end on fixtures/external/project
```

Fixtures: `fixtures/external/http/` (hand-written nLab-like and Wikipedia
REST pages; trimmed real snapshots `nlab-monad.html`, `nlab-kleisli-category.html`,
`nlab-category.html`, `wikipedia-monad-category-theory.html` (CC BY-SA 4.0); a Forester tree, arXiv Atom, Crossref JSON, landing pages with
Highwire tags, an Unpaywall answer, a tiny PDF), `fixtures/external/refs.bib`,
and the demo project `fixtures/external/project/`, whose committed `.store` holds
snapshots of those `http/` fixtures (the nLab pages "adjoint functor", "monad",
"Kleisli category", "category", the Wikipedia articles "Adjoint functors",
"Monad (category theory)" and the remote tree `jms-0001`), so `helia build` there
publishes the wrapped `nlab--*` pages offline. To regenerate it, serve
`fixtures/external/http/` on the routes of `tests/e2e/external.rs`'s `mock()`
(helia-cli), then in a copy of the project with an empty `.store/` (keep its
`.gitignore`) run `helia external refresh` with
`HELIA_HTTP_REWRITE="https://ncatlab.org=URL;https://en.wikipedia.org=URL;https://project.example=URL"`,
`helia build --profile public` and `helia gc`, and copy `.store/` back.
