# Facts and queries

Every entry contributes *facts*, tuples in named relations, extracted from
its elaborated source (never from rendered output). Queries are Datalog
programs over all facts of the project, run by the host and returned to the
language as arrays of dictionaries. Layouts use them for backlinks, indexes
and dashboards; `helia query` and the daemon's `query.run` use them from
outside.

## Core relations

Extracted by the compiler for every entry. The first column is the entry
unless stated otherwise. Missing optional values are the empty string. No
relation depends on filesystem timestamps, so facts are identical on every
machine.

| Relation | Columns |
|---|---|
| `entry` | id |
| `kind` | id, kind name (`"note"` when no kind is applied) |
| `kind-of` | kind, parent kind (emitted by the entry declaring the kind) |
| `title` | id, title (content) |
| `author` | id, name |
| `date` | id, date (or datetime) |
| `tag` | id, tag |
| `meta` | id, key, value (every scalar field and every unknown field) |
| `visibility` | id, `"private"` / `"draft"` / `"public"` / a declared level |
| `path` | id, source path relative to the project |
| `link` | from, to |
| `link-label` | from, to, label |
| `transclude` | parent, child |
| `cites` | from, citation key |
| `import` | from, to, imported name |
| `capture` | id, source, path, rev, hash |
| `capture-stale` | id, path |
| `uses-widget` | id, widget |
| `widget-source` | widget, asset hash |
| `uses-extern` | id, extern name |
| `asset-ref` | id, asset hash |
| `heading` | id, label (or `""`), level, content |
| `label` | id, label |

Kinds add their declared relations: `todo(entry, status, due)` exists because
the `todo` kind declares it. See [Kinds](kinds.md#relations).

## Derived relations

Defined in Datalog in the base library's `rules.dl`, loaded as a prelude for
every query, and overridable by a project-local `base/rules.dl`:

| Relation | Meaning |
|---|---|
| `backlink(to, from)` | `from` links to `to` or cites it (so a reference's backlinks are what cites it) |
| `ancestor(a, b)` | `a` transcludes `b`, directly or transitively |
| `related(a, b)` | `a` and `b` share a tag or one links to the other; never `a = b`; an unlisted `b` only when `a` is unlisted too (`related-any` has no such filter) |
| `unlisted(id)` | the entry is tagged `unlisted` or with a tag in `[project] unlisted-tags`; listings leave it out unless asked |
| `orphan(id)` | nothing links to, cites or transcludes `id`; base library entries and references are excluded |
| `kind-ancestor(k, a)` | kind `k` extends `a`, transitively |
| `is-kind(id, k)` | `id`'s kind is `k` or extends `k` |
| `open-todo`, `resolved`, `blocked`, `actionable`, `overdue(id, deadline)`, `due-today`, `due-this-week` | task views over the task relations (`scheduled`, `deadline`, `blocks`, ...) helia-build derives from todo metadata, and `clock`, `clock-day`; see [Tasks](tasks.md#relations) |

```
% base/rules.dl (excerpt)
backlink ?To ?From <- link ?From ?To
backlink ?To ?From <- cites ?From ?To
ancestor ?A ?B <- transclude ?A ?B
ancestor ?A ?C <- transclude ?A ?B, ancestor ?B ?C
```

## The dialect

The syntax follows Forester's Datalog closely, so existing queries convert
mechanically.

### Programs

A program is a sequence of rules and facts and at most one query. Programs
are strings or raw blocks in the language:

```typst
#let rows = helia.query(```
overdue ?X ?Due <- todo ?X "pending" ?Due, ?Due < today
?X, ?Due -: overdue ?X ?Due
order by ?Due
limit 20
```)
#for r in rows [- #helia.link(r.X) (due #r.Due)]
```

- **Query:** `?A, ?B -: body` with optional `order by` and `limit`. The head
  lists the result columns.
- **Rule:** `head ?X ?Y <- body`. The head is a relation name followed by
  variables or constants.
- **Fact:** `rel "a" "b"`, a rule with a ground head and no body.
- Statements may end with `.`; line comments start with `%` or `//`.

### Terms

| Term | Syntax |
|---|---|
| variable | `?X`, `?Due` (any name after `?`) |
| wildcard | `_` or `?_` |
| string | `"text"` with escapes `\"`, `\\`, `\n`, `\t`; also Forester's `'{text}` |
| number | `42`, `-3`, `2.5` |
| date | `2026-09-24` |
| datetime | `2026-09-24T10:30` or `2026-09-24T10:30:00` |
| boolean | `true`, `false` |
| today | `today`, the build date |

A string constant matches a string, an entry ID or a label with the same
text: `tag ?X "algebra"` and `link "sss-0001" ?Y` both work. Relation names
may contain `-` (`kind-of`, `uses-widget`).

### Body literals

Separated by commas:

| Literal | Meaning |
|---|---|
| `rel t1 .. tn` | an atom |
| `not rel t1 .. tn` | negation (stratified; every variable must be bound by a positive literal) |
| `e1 OP e2` | comparison, with `OP` one of `=` (also `==`), `!=`, `<`, `<=`, `>`, `>=`, on numbers, strings, dates and datetimes |
| `prefix s p`, `contains s p`, `regex s pattern` | string predicates (may be negated) |

Expressions in comparisons: terms, `+`, `-`, `*` on numbers,
`date-add d n` (the date `n` days after `d`), `days-between d1 d2`,
`date-key d` (a date as the number YYYYMMDD; a number stays itself), and
`today`. The base rule `sort-date ?X ?K` gives every entry such a key (a
partial date's missing parts 00, undated 0), so `order by ?K desc` lists
newest first across kinds:

```
?X, ?Due -:
  todo ?X "pending" ?Due,
  tag ?X "project-a",
  not tag ?X "icebox",
  ?Due <= date-add today 7
order by ?Due
limit 20
```

Comparison semantics: numbers compare numerically (integers and floats mix);
dates and datetimes chronologically (a date is midnight), and a string that
parses as a date compares as one; strings, IDs, labels and content compare as
text. Dates also support `+` and `-` with a number of days, and `d1 - d2`
gives days. Comparing incomparable values fails, except `!=`, which holds: a
todo with no due date (the empty string) is not matched by `?Due < today`.

### Aggregates

In a query head, `?N = agg ?X`; in a rule head, `(agg ?X)`. The other head
columns group the rows. Aggregates: `count`, `sum`, `min`, `max`, `collect`
(the distinct values, sorted, joined with `", "` into one string;
provisional), and `first ?X by ?K` / `last ?X by ?K` (the `?X` with the
smallest / largest `?K`):

```
?T, ?N = count ?X -: tag ?X ?T
order by ?N desc
```

```
tag-count ?T (count ?X) <- tag ?X ?T
latest ?T (last ?X by ?D) <- tag ?X ?T, date ?X ?D
```

### Ordering and limits

`order by ?A desc, ?B` sorts by one or more variables, ascending unless
`desc` is given (`asc` is accepted); with aggregates only result columns may
be used. `limit N` keeps the first `N` rows. Results are deterministic: rows
without an `order by` come in a stable order.

### Results

`helia.query` returns an array of dictionaries keyed by the head's variable
names, without the `?`: `r.X`, `r.Due`. Values are typed as entry IDs
(strings in the language), strings, numbers, dates or content. `shape`
optionally declares the column types so the checker can type the code
consuming the rows; without it the columns are dynamic, and a result that
does not fit a declared shape is `E-QUERY-SHAPE`.

### Rule sets in entries

Rules are values like everything else: a raw block of rules can be exported
from one entry, imported by others, and included in their programs:

````typst
// entry: todo-rules
#let overdue = ```
overdue ?X ?Due <- todo ?X "pending" ?Due, ?Due < today
```

// elsewhere
#import "todo-rules": overdue
#let late = helia.query(overdue.text + "\n?X -: overdue ?X ?D")
````

Rule sets are compiled once per content hash.

### Errors

Syntax errors are `E-DATALOG-PARSE` with a span into the program; a variable
that appears only under negation, in a comparison, or in the head is
`E-DATALOG-UNSAFE`; recursion through negation is
`E-DATALOG-UNSTRATIFIABLE`.

## Stratification

Facts come from each entry's *first* elaboration pass, in which every
`helia.query` returns no rows, `helia.entry` returns `none` and `helia.backlinks` returns an empty array.
Queries are answered in the second pass, against the complete fact database.
So facts never depend on query results and there is no fixpoint between
entries. This is enforced: a `helia.meta` or `helia.kind` whose fields
depend, by dataflow, on a query result is rejected with `E-STRATIFY`.

```typst
#let n = helia.query("?X -: entry ?X").len()
#helia.meta(title: [Count], tags: (str(n),))    // E-STRATIFY
```

## Evaluation and caching

Evaluation is semi-naive over an in-memory, per-relation indexed fact store.
Query results are memoized on the hashes of the relations they read, so
editing a note that changes no tags leaves every tag query cached. A query
mentioning `today` is also keyed on the build date, and the entry running it
is re-rendered when the date changes.
