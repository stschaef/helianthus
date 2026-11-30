# Link types

`link("doi:10.1016/0890-5401(91)90052-4")` links a DOI: to the reference
entry that has that DOI when the project has one, to `https://doi.org/..`
otherwise. Schemes like `doi:` are *link types*: values declared in
entries, not built into the compiler.

```typst
See #link("doi:10.1016/0890-5401(91)90052-4") and #link("arxiv:1501.00001")[the preprint].
Code: #link("agda:Data.Nat.Base"), #link("github:typst/typst#1"), #link("file:notes/draft.pdf").
Elsewhere: #helia.link("nlab:adjoint functor"), #link("wiki:Monad (category theory)"), #link("mailto:me@example.org").
```

## The base types

`@base/links` exports `doi`, `arxiv`, `isbn`, `file` (a project asset),
`agda` (the Agda standard library's HTML, `agda:Module#anchor`), `github`
(`owner/repo`, `owner/repo#12`), `nlab`, `wiki` (English Wikipedia) and
`mailto`. `doi:`, `arxiv:` (any version) and `isbn:` resolve to the entry whose
literal `doi`, `eprint` or `isbn` field has that value (case-insensitively),
and bibliography items count too.

## Declaring a type

```typst
// entries/my-links.hel
#let lean = helia.link-type(
  name: "lean",
  url: "https://leanprover-community.github.io/mathlib4_docs/find/?pattern={}",
  badge: "Lean",
  title: t => raw(t),
  style: (accent: "#5a3fa0", class: "lean-link"),
  description: "Mathlib 4 declarations.",
)
#let ticket = helia.link-type(name: "ticket", badge: "#",
  url: t => if t.starts-with("lk-") { (entry: t) } else { "https://tracker.example/" + t })
```

| Argument | Meaning |
|---|---|
| `name` | the scheme (letters, digits, `+ - .`); web schemes (`http`, `https`, `ftp`, `data`, ...) cannot be redefined |
| `url` | a template (`{}` is the target) or a function of the target returning a URL string, a dictionary `(url:, entry:, body:)`, or content (used as the link) |
| `title` | the default link text: a template or a function (default: the target; links to entries show the entry's title) |
| `badge` | a short label shown before the link in HTML |
| `style` | `(accent: colour, class: "..")` |
| `resolve` | `"doi"`, `"eprint"`, `"isbn"` or `"arxiv"`: link to the entry with that field |
| `description` | shown by editors |

Every link type has a `link` method: `lean.link("Nat.succ")` works
wherever `lean` is in scope, registered or not.

## Registration

There is no predeclaration inside entries: what `link("scheme:..")` means
cannot depend on which entry happened to be elaborated first. Instead
`helia.toml` lists the entries whose exported link types apply project-wide,
in priority order (the first entry declaring a scheme wins):

```toml
[links]
types = ["my-links", "@base/links"]   # default: ["@base/links"]
```

An entry reads the registered types as imports (it is re-elaborated when
they change). An entry listed there does not see its own types through
`link(..)`; it can use their `link` method.

In `helia.link(..)` a registered scheme takes precedence over the
`id:label` form, unless an entry has the whole string as its ID.

## Facts

| Relation | Arguments |
|---|---|
| `link-ext` | Entry, Str scheme, Str target, Str url (`""` when the type returned an entry) |
| `link-type` | Entry (declaring), Str scheme, Str url template (`""` for functions), Str badge, Str description |

A typed link that resolves to an entry also emits the ordinary `link` fact,
and `cites` when the entry is a reference, so the reference's page lists
the entries linking its DOI among its backlinks. Adding or removing the
reference re-resolves the links.

## Rendering

HTML: `<span class="helia-link-ext" data-scheme="doi" data-badge="DOI"
title="doi:..">` around the link; the badge is drawn by the theme
(`.helia-link-ext[data-badge]::before`) in the type's accent colour
(`--helia-link-accent`, a scoped `<style>` printed once per page). PDF and
other backends print a plain link without the badge.

## Diagnostics

- `W-LINK-SCHEME`: `link("bogus:x")` with a scheme that is neither a web
  scheme nor registered; the note lists the registered types. The link is
  kept as a plain URL.
- `E-TYPE`: a malformed `helia.link-type(..)` (missing or invalid `name`,
  a web scheme, `url` that is not a template or function, `style` that is
  not a dictionary, a `url` function returning something else).

## Editors

helia-lsp completes registered schemes inside `link("` and `helia.link("`
(with badge, template and description), hovers a typed link with its type
and the URL the compiler resolved (from `link-ext`), and jumps to the
declaration of a link type.

## Tests

`cargo test -p helia-build --test it links::` (fixtures/links: every base type,
facts, resolution and invalidation, rendering, registration order,
declaration errors, PDF), `cargo test -p helia-lsp --test it links::`, and unit
tests in `helia-elab` (`links.rs`), `helia-build` (`links.rs`, normalisation).
