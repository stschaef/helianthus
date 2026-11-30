# External sources

An *external source* is a website (the nLab, Wikipedia, a journal's HTML) or
another published site (a Forester forest or a Helianthus site) whose pages you want to link,
quote and transclude as if they were entries: with the remote title as link
text, a themed and attributed snapshot of the page (or one section), and a
card that pairs an excerpt with your commentary. Sources are *declared in
entries* (nothing about any website is built into helia), and they follow the
[captures](captures.md) discipline: **builds never use the network**;
`helia external refresh` fetches, and the snapshots are committed with the
store, so a second machine builds hermetically.

## Using a ready-made source

The base library ships two sources built on `@base/external`:

```typst
#import "@base/nlab": nlab
#import "@base/wikipedia": wikipedia

An #nlab.link("adjoint functor") is ...              // link, remote title as text
... as #nlab.link("adjoint functor")[the nLab] says. // link with your text

#nlab.page("adjoint functor")                        // wrap: a page of this site, and a link to it
#nlab.link("monad", external: true)                  // always the remote page

#nlab.transclude("adjoint functor")                   // the whole page
#nlab.transclude("adjoint functor", section: "Idea")  // one section
#nlab.transclude("monad", section: ("Idea", "Definition"), depth: 1)  // several, no subsections
#nlab.transclude("monad", expanded: false)            // collapsed
#helia.transclude("nlab--adjoint-functor")           // a wrapped page, by entry ID

#wikipedia.wrap("Adjoint functors")[
  Your commentary on the excerpt.                     // excerpt + commentary card
]                                                     // (+ "Read the full page")

#let c = nlab.cite("adjoint functor")                 // a reference-like record
#c.display                                            // "nLab, adjoint functor, <url> (fetched ...)"
#nlab.title("monad")                                  // the remote title (content)
```

Pages are named as the site names them (`"adjoint functor"`, `"Monad
(category theory)"`); the source's `url` function turns the name into a URL.
`section:` is a heading's `id` or its text (case-insensitive). The first
build after adding a page reports

```
error[E-EXTERNAL-MISSING]: external page `adjoint functor` of source `nlab` has not been fetched
  = note: run `helia external refresh nlab "adjoint functor"` (fetches https://ncatlab.org/nlab/show/adjoint+functor)
```

for transclusions and wraps (a `link` to an unfetched page just shows the
page name). Then:

```sh
helia external refresh            # every page builds asked for that is missing or stale
helia external refresh nlab       # one source
helia external refresh nlab "adjoint functor" --force
helia external status             # what is fetched, when
helia build
```

With `[externs] allow-network = true`, `helia build --fetch` does the same in
one step (build, fetch exactly the missing pages, build again).

## Wrapped pages

A *wrapped* page is an external page published as a page of your site: a
virtual entry with the ID `<source>--<page slug>` (`nlab--adjoint-functor`,
`wikipedia--monad-category-theory`: the source name and the page name
lowercased, runs of other characters as `-`; URL- and file-safe and valid in
`<id>` links). Wrap a page with `source.page(name)` (which also links to
it), or every page a source is used for with `wrap: true`:

```typst
#import "@base/nlab": nlab
#nlab.page("adjoint functor")                 // wraps it; renders a link to nlab--adjoint-functor
#nlab.page("monad")[monads]                   // with your link text
#let nlab-all = nlab.with(wrap: true)         // the same source, wrapping every page it links,
#nlab-all.link("Kleisli category")            // transcludes or wraps (once fetched)
#let notes = nlab.with(name: "nlab-private", visibility: "private")  // not in public profiles
```

The build collects the wrap requests after its first pass and adds one entry
per page *that has a snapshot* (a never-fetched page is not written:
`page(..)` reports `E-EXTERNAL-MISSING`, noting the entry that is not
written; a `link` stays a link to the remote page). The entry is of the base
kind `external-page` (`@base/external`) and has:

- the whole extracted article (all sections, MathML or typst math, tables,
  figures, images per the source's `images` policy), in the site's
  typography with the source's accent, badge and scoped CSS;
- a header with the badge, the original URL, the license and the fetch
  date, a table of contents of the page's headings (anchors on the page),
  and the attribution footer;
- the normal furniture: **backlinks** (your entries that link to it, with
  `link`, `page`, `helia.link("nlab--..")` or a transclusion's "wrapped
  page" link, or transclude it by ID), related entries, references;
- facts like any entry: `entry`, `kind(id, "external-page")`, `title`,
  `tag(id, "external")`, `tag(id, <source>)`, `meta(id, "url"|"source"|
  "page"|"license"|"fetched", ..)`, `visibility` (`public` unless the
  source sets `visibility:`), and `link` facts to the other wrapped pages
  it links to; it is in the graph view and the search index
  (`source:nlab` or `tag:nlab`, `kind:external-page` filter them).

Links follow the wrapping: `source.link(page)` points at the wrapped page
when there is one (`external: true` forces the remote page), and links
inside fetched content to other pages of the same source point at their
wrapped pages when those are wrapped too (links to an anchor of a page keep
the original). Transclusion and wrap cards link to the wrapped page in their
attribution line ("wrapped page") as well as to the original.

`helia.transclude("nlab--adjoint-functor")` and `helia.link(..)` work on
the ID exactly as on a local entry (a link to such an ID that is not wrapped
is `E-DANGLING-LINK`, with a note on how to wrap it). Wrapped pages are
regenerated from the snapshot: `helia external refresh` updates them.

## Declaring a source

```typst
#import "@base/external": external-source

#let nlab = external-source(
  name: "nlab",
  url: page => "https://ncatlab.org/nlab/show/" + page.replace(" ", "+"),
  format: "html",                         // "html" | "forester-xml" | "helia-json" | "json"
  select: "#revision",                    // the content region
  drop: (".rightHandSide", ".maruku_toc", "h1#contents"),
  title: "#pageName",                     // selector, or a function of the fetched record
  math: "mathml",                         // "mathml" | "tex" | "keep"
  theme: (badge: "nLab", accent: "#226622", css: ```css
    .num_defn { border-left: 2px solid var(--helia-ext-accent); padding-left: .75em }
  ```),
  license: "CC BY-SA 4.0",
  refresh: (days: 30),
)
```

| Parameter | Meaning |
|---|---|
| `name` | the source's name: store keys, the CSS scope `.helia-ext-<name>`, `helia external refresh <name>` |
| `url` | page name → URL fetched |
| `page-url` | page name → URL of the human-readable page (default `url`). Wikipedia fetches the REST API but links to `/wiki/..` |
| `format` | `html`; `forester-xml` and `helia-json` for published sites (use `external-site`); `json` (the record's `data` field is the decoded document) |
| `select` | CSS selector of the content region (default `<body>`) |
| `drop` | selectors removed from the whole document first (navigation, sidebars, edit links) |
| `title` | selector of the title (default `<title>`), or `r => ...` over the fetched record |
| `math` | `mathml` keeps the page's MathML; `tex` translates its TeX annotations to typst math (a mechanical LaTeX subset), keeping MathML where the translation fails; `keep` keeps the TeX as text (`\(..\)`) for a client-side renderer |
| `theme` | `badge` (text), `accent` (a color), `css` (a string or raw block, scoped under `.helia-ext-<name>`: every selector is prefixed, `&` is the wrapper itself, `@media` is kept, other at-rules and `url(..)` are dropped) |
| `license` | shown in the attribution footer |
| `refresh` | `(days: N)`: `helia external refresh` refetches snapshots older than N days; `none`: only with `--force` |
| `images` | `hotlink` (needs `[external] allow-hotlink-images`), `link` (images become links; the default without hotlinking), `drop` |
| `heading-level` | level of the topmost heading of fetched content (default 2) |
| `excerpt` | paragraphs shown by `wrap` (default 1) |
| `robots` | check `robots.txt` before fetching (default `true`; `@base/wikipedia` sets `false`: its REST API is meant for programs) |
| `wrap` | `true`: every page the source is used for (and that is fetched) is wrapped as a page of the site (see [Wrapped pages](#wrapped-pages)); default `false`: only pages named by `page(..)` |
| `visibility` | visibility of the wrapped pages' entries (default `"public"`) |

Every source also has `with(..)`: the same declaration with some options
changed (`nlab.with(wrap: true)`, `nlab.with(name: "nlab2", visibility:
"private")`).

The CSS selector subset: type (`div`), `*`, `#id`, `.class`, attributes
(`[a]`, `[a=v]`, `[a~=v]`, `[a^=v]`, `[a$=v]`, `[a*=v]`), compounds
(`div.toc#x`), the descendant and `>` combinators, and `,` lists.
Pseudo-classes and sibling combinators are errors.

Wikipedia is declared the same way (`base/entries/wikipedia.hel`); other
languages: `#import "@base/wikipedia": wikipedia-in` and
`#let dewiki = wikipedia-in("de")`.

## What a snapshot becomes

Extraction happens at build time from the stored raw document, so changing
`select` or `drop` needs no network:

1. `drop` selectors (and scripts, styles, forms, iframes) are removed; the
   title is taken; the `select` region (or one section of it) is kept.
2. Relative links become absolute (honouring `<base href>`); fragment links
   point at the remote page; links to other pages of the same source (those
   starting with `page-url("")`) become *source links*, styled like
   `nlab.link`; `javascript:` and other unsafe links lose their target.
3. Elements with a clean mapping become helia content: paragraphs, headings
   (shifted to `heading-level`), lists, term lists, quotes, code blocks
   (with their language), emphasis, links, images, figures with captions,
   and regular tables. Classes on `div`/`span` are kept (as `ext-div` /
   `ext-span` groups) so the source's scoped CSS can style them.
4. The rest (MathML under `math: "mathml"`, irregular tables) is kept as
   sanitized HTML (helia's HTML allowlist plus MathML presentation markup),
   with a text fallback that the PDF backend prints (for math, its TeX).

Content then renders through the normal backends with the site's theme:
typography is the site's; a source contributes only its accent, badge and
scoped CSS.

`transclude(page, section:, depth:, expanded:, numbered:, level:, title:)`
is a proper transclusion, as `helia.transclude` of the page's entry ID
would print it (whether or not the page is wrapped): collapsible, with the
source-styled title "nLab · adjoint functor § Idea", numbered like the
entry's other transclusions (`numbered: false` turns it off), the page's
headings shifted below the transclusion title (its top heading is one
level below the title; `level:` sets the title level), and an attribution
footer linking to the original and, when the page is wrapped, to the
wrapped page. `section:` is one heading (id or text), a list of headings
(their sections in that order), or `none` for the whole page; `depth: N`
keeps only headings at most `N` levels below the top of each section (with
their content). In HTML:

```html
<section class="helia-transclusion" data-entry="nlab--monad" data-depth="1">
  <details open><summary class="helia-transclusion-summary"><h2 class="helia-transclusion-title">
    <span class="helia-number">1</span> <span class="helia-title">nLab · monad § Idea, Definition</span>
    <a class="helia-slug" href="nlab--monad.html">nlab--monad</a></h2></summary>   <!-- slug only when wrapped -->
  <div class="helia-transclusion-body">
    <div class="helia-ext helia-ext-nlab" data-source="nlab" data-page="monad" data-url="...">
      <style data-helia-ext="nlab">.helia-ext-nlab { --helia-ext-accent: #226622; --helia-ext-badge: "nLab"; } ...</style>
      <div class="helia-ext-body">…the sections, headings as h3…</div>
      <div class="helia-ext-source"><span class="helia-ext-badge">nLab</span> <a href="...">monad</a> § Idea, Definition
        · CC BY-SA 4.0 · fetched 2026-09-25 · <span class="helia-ext-wrapped"><a href="nlab--monad.html">wrapped page</a></span></div>
    </div>
  </div></details>
</section>
```

(The group behind it is `ext-transclusion`, expanded by
`helia_core::expand` like a `Block::Transclude` of its `entry` attribute.)
The stylesheet of a source is printed once per page. Links are
`<span class="helia-ext-link helia-ext-nlab" title="nLab: adjoint functor"><a ...>`
(an entry link when the page is wrapped); wraps are `helia-ext-wrap` groups
with `helia-ext-card-title`, `helia-ext-excerpt`, `helia-ext-commentary`, a
collapsed `helia-ext-full` "Read the full page" expander (`full: false`
leaves it out) and `helia-ext-source` parts. In PDF export all of this is
the plain content with its attribution line.

## Other published sites

```typst
#import "@base/external": external-site

#let jms = external-site(name: "jms", base-url: "https://project.example", format: "forester")
#let kb = external-site(name: "kb", base-url: "https://kb.example", format: "helia")

#jms.link("jms-0001")           // title from the remote tree
#jms.title("jms-0001")
#jms.transclude("jms-0001")     // the tree, with its inlined subtrees
#kb.transclude("kb-0042")       // a helia entry, faithfully
```

- **Forester** forests are read from their published XML:
  `<base>/<id>/index.xml` (Forester 5; `layout: "forester-4"` for
  `<base>/<id>.xml`). Paragraphs, emphasis, lists, code, links
  (`fr:link` to other trees resolves to `<base>/<id>/` on the remote site),
  `fr:tex` (typst math through the TeX translator, else TeX text), inlined
  subtrees (collapsible, titled "Taxon. Title"), images and resources are
  converted; the frontmatter gives the title, taxon, date and authors.
- **Helianthus** sites publish `<id>.content.json` next to every page
  (`[external] publish-content`, on by default): the entry's transcluded
  content as helia content, with extern results inlined (SVG, HTML, text), so
  another Helianthus site renders it with its own theme, re-rendering typst math
  itself. Links to the remote site's entries resolve to its pages
  (`pretty: true` for sites built with pretty URLs). Transclusions inside
  a remote entry are shown as links, not expanded.

Remote backlinks are out of scope: a remote site does not learn that you
link to it, and your backlink queries do not see remote links.

`external-forest(..)`, the name before Helianthus dropped Forester's
vocabulary, remains an alias of `external-site(..)`.

## Snapshots and the store

| Store namespace | Holds |
|---|---|
| `external-doc` | one record per fetched page (source, page, URL, final URL, fetch date, ETag, `Last-Modified`) pointing at the raw bytes (gzip-compressed when over 32 KiB: `encoding`, `plain`) |
| `external-seen` | every page a build asked for (what `helia external refresh` fetches) |

Both are committed with the store and kept by `helia gc`. Refresh sends a
proper `User-Agent` (`[external] user-agent`; add a contact address),
waits `rate-limit-ms` between requests to one host, honours `robots.txt`,
and revalidates with `If-None-Match` / `If-Modified-Since`. A refreshed
snapshot invalidates exactly the entries that read it.

## Reference import

`helia ref add arXiv:2301.00001 doi:10.1145/3729281 https://ieeexplore.ieee.org/document/8785708`
and `helia ref import zotero.bib` write `reference` entries (and fetch
open-access PDFs); see [CLI: reference import](cli.md#reference-import).

## Reference search

`helia ref search "linear logic"` (daemon `ref.search`) asks arXiv, Crossref,
OpenAlex, Semantic Scholar and DBLP in parallel, one request each, and
merges the answers: hits sharing a DOI, an arXiv ID or a normalized title
(accents and punctuation dropped, lowercased) become one, with the
metadata of the first source in the order Crossref, OpenAlex, Semantic
Scholar, DBLP, arXiv, the longest author list and the largest citation
count. Ranking favours an exact title match, then the query contained in
the title, word overlap, citations (logarithmically), recency, agreement
between sources and an open-access PDF. Each hit shows title, authors,
venue, year, abstract, the open PDF (OpenAlex `best_oa_location` when the
work is open access, Semantic Scholar `openAccessPdf`, arXiv; never a
publisher link that may be paywalled) and the input for `helia ref add`
(`doi:..`, else `arXiv:..`, else the URL). A failing source is reported and
the others still answer; `--source` limits the sources, `--limit` the hits.

Politeness: the `[external] user-agent` and per-host rate limit; the
`mailto` parameter of the Crossref and OpenAlex polite pools is sent only
when `[references] contact-email` is configured, never by default.
Endpoints can be redirected with `HELIA_ARXIV_API`, `HELIA_CROSSREF_API`,
`HELIA_OPENALEX_API`, `HELIA_S2_API` and `HELIA_DBLP`.

The widget `@base/paper-search` puts the search on a page:

```typst
#import "@base/paper-search": paper-search
#paper-search()                                   // all five sources
#paper-search(sources: ("crossref", "openalex"), limit: 5)
```

It is a debounced search box (400 ms, at least 3 characters, per-API
minimum intervals, results cached per query). Under `helia serve` it asks the
daemon (`ref.search`). On a static site it queries only the APIs that send
CORS headers (Crossref, OpenAlex, Semantic Scholar) straight from the
browser, and says that arXiv and DBLP results need `helia serve` (their APIs
do not allow browser requests). Papers already in your notes (by DOI or
`eprint`) are marked "In your notes"; the others have an **Add** button that
runs the base action `add-paper` ([Actions](actions.md)): `ref.add` with
full metadata and the open PDF, then `reading` and `tags`. Served with
`--allow-edit` (and `[actions] allow-network = true`) it runs at once;
otherwise the invocation is queued in the edit outbox and `helia apply`
runs it later.

## Diagnostics

| Code | When |
|---|---|
| `E-EXTERNAL-MISSING` | a transcluded, wrapped or `page(..)` page has no snapshot: run `helia external refresh` (a `page(..)` also notes the entry that is not written) |
| `E-ID-COLLISION` | a wrapped page's ID `<source>--<slug>` is taken by an entry (the page is not wrapped) |
| `E-EXTERNAL` | a malformed source declaration, a selector the subset does not support, `select` matching nothing, an unknown section |
| `E-REF` | an input `helia ref add` cannot resolve |
| `E-ID-COLLISION` | a reference key that is already an entry ID or bibliography key |
