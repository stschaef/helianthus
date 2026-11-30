# helia-datalog

The fact store and Datalog engine of the Helianthus compiler. Every entry
contributes facts (`tag`, `kind`, `link`, `todo`, ...). Queries in entries
(`helia.query`) and in `helia query` are written in the dialect described here.
The engine evaluates them bottom-up with stratified negation, using
semi-naive iteration over per-column indexes.

- [Quick tour](#quick-tour)
- [Embedding queries in entries](#embedding-queries-in-entries)
- [Grammar](#grammar)
- [Semantics](#semantics)
- [Built-in relations and the prelude](#built-in-relations-and-the-prelude)
- [Converting Forester queries](#converting-forester-queries)
- [Diagnostics](#diagnostics)
- [Rust API](#rust-api)
- [Running the tests and benchmarks](#running-the-tests-and-benchmarks)

## Quick tour

```
% Pending todos tagged project-a, due within a week, not in the icebox.
?X, ?Due -:
  todo ?X "pending" ?Due,
  tag ?X "project-a",
  not tag ?X "icebox",
  ?Due <= date-add today 7
order by ?Due
limit 20
```

- `?X, ?Due -: body` is the **query**. The variables before `-:` are the
  result columns. Each row is a dictionary keyed by variable name (without the
  `?`): `(X: "sss-00A1", Due: 2026-10-01)`.
- `todo ?X "pending" ?Due` is an **atom**: relation name, then arguments.
  There are no parentheses and no commas between arguments.
- **Literals** in a body are separated by commas.
- `not` negates an atom, a comparison or a string predicate.
- `order by` and `limit` apply to the result.

A **rule** defines a derived relation:

```
overdue ?X ?Due <- todo ?X "pending" ?Due, ?Due < today

?X, ?Due -: overdue ?X ?Due order by ?Due
```

A **fact** is a rule without a body. Its arguments must be constants:

```
colour "sss-00A1" "red".
```

## Embedding queries in entries

In the language, programs are strings, usually raw blocks:

````typst
#let rows = helia.query(```
  ?X, ?D -:
    is-kind ?X "handwriting",
    date ?X ?D
  order by ?D desc
  limit 10
```)
````

The parser ignores layout, so the program can be indented however the
surrounding code is. Leading and trailing blank lines, indentation and
newlines inside a body don't matter. Two comment styles are accepted:
`// comment` and `% comment` (Forester style), each running to the end of the
line.

A rule set is also a string. An entry can export it, and `helia-build` registers
it with the engine. The base library's `base/rules.dl` is a rule set that is
always loaded. Its rules are visible to every query, and each program can add
its own local rules.

Statements need no terminator. A statement ends when a body literal is not
followed by a comma. An optional `.` may end any statement. Add a `.` in
these two cases:

- a fact directly followed by a query (`colour "a" "red". ?X -: ...`), which
  would otherwise read as a rule `colour "a" "red" ?X -: ...`;
- a query that follows a rule body and has space-separated result variables
  (`?A ?B -:`). Comma-separated heads (`?A, ?B -:`) need no `.`.

## Grammar

```ebnf
program    = { statement } ;
statement  = query | rule | fact | "." ;

query      = { head-item [","] } "-:" body [ order ] [ limit ] ["."] ;
head-item  = VAR | VAR "=" aggregate ;
order      = "order" "by" order-key { "," order-key } ;
order-key  = VAR [ "asc" | "desc" ] ;
limit      = "limit" INT ;

rule       = NAME { head-arg } ( "<-" | "-:" ) body ["."] ;
fact       = NAME { constant } ["."] ;
head-arg   = VAR | constant | "(" aggregate ")" ;
aggregate  = ( "count" | "sum" | "min" | "max" | "collect" ) VAR
           | ( "first" | "last" ) VAR "by" VAR ;

body       = literal { "," literal } [","] ;
literal    = [ "not" ] ( atom | strpred | comparison ) ;
atom       = NAME { VAR | "_" | constant } ;
strpred    = ( "prefix" | "contains" | "regex" ) unary unary ;
comparison = expr ( "=" | "!=" | "<" | "<=" | ">" | ">=" ) expr ;

expr       = term { ( "+" | "-" ) term } ;
term       = unary { "*" unary } ;
unary      = "date-add" unary unary
           | "days-between" unary unary
           | "-" unary
           | primary ;
primary    = VAR | constant | "today" | "(" expr ")" ;

constant   = STRING | INT | FLOAT | DATE | DATETIME | "true" | "false" ;
```

Tokens:

| Token | Syntax | Examples |
|---|---|---|
| `VAR` | `?` then letters, digits, `_`, inner `-` | `?X`, `?Due`, `?due-date` |
| `_`, `?_` | anonymous variable (each occurrence is fresh) | `todo ?X _ _` |
| `NAME` | letter, then letters, digits, `_`, inner `-` `.` `/` | `tag`, `link-label`, `kind-of`, `my.rel` |
| `STRING` | `"..."` with `\" \\ \n \t`, or Forester's `'{...}` | `"project-a"`, `'{status-done}` |
| `INT`, `FLOAT` | decimal (a leading `-` makes it negative) | `7`, `-3`, `2.5` |
| `DATE` | `YYYY-MM-DD` | `2026-09-24` |
| `DATETIME` | `YYYY-MM-DDTHH:MM[:SS]` | `2026-09-24T10:30` |

A `-` is part of a name or variable only when a letter or digit follows it,
so `?A - 1` subtracts and `?A-1` is the variable `A-1`. Write `?A < -1`
with a space, because `<-` is the rule arrow.

Reserved words, which cannot be relation names: `not`, `order`, `by`,
`limit`, `today`, `prefix`, `contains`, `regex`, `date-add`, `days-between`,
`true`, `false`. The aggregate names (`count`, `first`, ...) are special only
after `=` in a query head or inside `( )` in a rule head.

A program contains at most one query. A program passed to `Engine::run` must
have one. A rule set must have none.

## Semantics

### Terms and unification

Facts hold typed terms: entry ids, strings, labels, integers, floats,
booleans, dates, datetimes and content (titles, headings).

- **String-like terms unify by text.** A string literal `"a"` matches the
  entry id `a`, the label `<a>` and the string `"a"`. A variable bound to an
  entry id joins with a string or label that has the same text. Other terms
  unify only with equal terms of the same type (the integer `1` does not
  match the float `1.0` in an atom, but `?X = 1.0` compares numerically, see
  below).
- Results keep the original terms. When one variable matches several
  string-like terms with the same text, the row keeps the most specific one:
  entry id, then label, then string.
- An atom whose arity differs from a fact's arity does not match that fact.
  A relation with no facts and no rules is empty.

### Rules and recursion

Rules may be recursive (`ancestor`, reachability). Several rules for one
relation are a union, and this includes rules from different rule sets. A
relation can have both stored facts and rules. The rules then add to the
facts.

### Negation and stratification

`not atom` succeeds when no fact matches. Negation must be **stratified**: a
relation may not depend on its own negation through a cycle of rules. For
example, `win ?X <- move ?X ?Y, not win ?Y` is rejected with
`E-DATALOG-UNSTRATIFIABLE`. Aggregates follow the same rule: a relation
cannot aggregate over itself.

### Safety (range restriction)

Every variable must be bound by a positive atom, or by an assignment
`?V = expr` whose right side is already bound. This applies to variables in
the head, in a negation, in a comparison and in a string predicate.
Otherwise the program is rejected with `E-DATALOG-UNSAFE`. Wildcards `_`
never need binding: `not link _ ?X` means that nothing links to `?X`.

The engine chooses the evaluation order itself, so literals may appear in
any order. `?D < today, date ?X ?D` is fine.

### Comparisons

`=`, `!=`, `<`, `<=`, `>`, `>=` compare by meaning:

| Operands | Compared as |
|---|---|
| int, float | numbers (`2 < 2.5`) |
| date, datetime | time; a date is midnight (`2026-09-20 < 2026-09-20T10:00`) |
| date and a string such as `"2026-09-25"` | dates (the string is parsed) |
| string, entry id, label, content | text (content by its plain text) |
| bool, bool | `false < true` |
| anything else | incomparable: only `!=` holds |

`?V = expr` with an unbound `?V` is an assignment. With `?V` bound, it is a
test.

### Expressions and dates

| Expression | Value |
|---|---|
| `today` | the build date (`HELIA_TODAY` in tests) |
| `date-add D N` | `D` plus `N` days (`D` may be a date, a datetime or a date string) |
| `days-between A B` | `B - A` in days, signed |
| `A + B`, `A - B`, `A * B` | arithmetic on ints and floats (int overflow is undefined) |
| `D + N`, `D - N` | date plus or minus `N` days |
| `D1 - D2` | days between two dates |

An expression that is undefined (wrong types, overflow, a string that is
not a date) makes its literal **fail** rather than raise an error.

### String predicates

`prefix S P`, `contains S P` and `regex S PATTERN` test the text of `S`.
`regex` uses the `regex-lite` syntax and matches anywhere unless anchored.
Strings, entry ids and labels are used as text. Content uses its plain
text, and dates and numbers use their printed form (so
`prefix ?D "2026-09"` works). An invalid constant pattern is a parse error.

### Aggregates

```
?Tag, ?N = count ?X -: tag ?X ?Tag order by ?N desc
tag-count ?T (count ?X) <- tag ?X ?T
?K, ?Latest = last ?X by ?D -: kind ?X ?K, date ?X ?D
```

The non-aggregate head variables form the group. Each aggregate ranges over
the **distinct** values of its variable within the group:

| Aggregate | Result |
|---|---|
| `count ?X` | number of distinct `?X` |
| `sum ?X` | sum of the distinct numeric `?X` (int if all ints, else float) |
| `min ?X`, `max ?X` | least or greatest `?X` in result order (see below) |
| `first ?X by ?K`, `last ?X by ?K` | the `?X` with the least or greatest `?K` (ties broken by `?X`) |
| `collect ?X` | the distinct `?X`, sorted, joined with `", "` into one string (provisional, see below) |

If the body has no solutions and there are no group variables, `count` and
`sum` give `0` and `collect` gives `""`. `min`, `max`, `first` and `last`
then give no row.

Because the values are distinct, `sum` adds each value once. If two entries
each have 3 hours, the sum counts 3 once. To add values per entry,
aggregate in two steps, or use `count`.

### Ordering, limits and determinism

Results are deterministic. The steps are:

1. With no `order by`, rows are in ascending order.
2. With `order by`, rows are sorted by the listed keys (each `asc` by
   default, or `desc`). Ties keep ascending row order.
3. Duplicate rows are removed. The first, best-ranked occurrence is kept.
4. `limit N` keeps the first `N` rows.

An `order by` key does not have to be a result column. For example,
`?X -: entry ?X, date ?X ?D order by ?D desc limit 10` lists the ten newest
entries. With aggregates, keys must be result columns.

Result order puts numbers first (by value), then dates and datetimes (by
time), then text-like terms (by text), then booleans.

## Built-in relations and the prelude

Relations extracted by the compiler (see
[Facts and queries](../../docs/manual/facts-and-queries.md)):

`entry(id)`, `kind(id, kind)`, `kind-of(kind, parent)`, `title(id, content)`,
`author(id, name)`, `date(id, date)`, `tag(id, tag)`, `meta(id, key, value)`,
`visibility(id, level)`, `path(id, relpath)`, `link(from, to)`,
`link-label(from, to, label)`, `transclude(parent, child)`,
`cites(from, key)`, `import(from, to, name)`, `capture(...)`,
`uses-widget(id, widget)`, `uses-extern(id, extern)`, `asset-ref(id, hash)`,
`heading(id, label, level, content)` and `label(id, label)`. Kinds add more
relations: `todo(id, status, due)`, where a missing due date is `""`.

Derived relations come from `base/rules.dl`. The draft is
`tests/data/rules.dl`:

| Relation | Meaning |
|---|---|
| `backlink ?To ?From` | `?From` links to `?To` |
| `ancestor ?A ?B` | `?A` transitively transcludes `?B` |
| `related ?A ?B` | distinct entries that share a tag or are linked (either direction) |
| `orphan ?X` | no entry links to or transcludes `?X` |
| `kind-ancestor ?K ?P` | kind `?K` extends `?P`, transitively |
| `is-kind ?X ?K` | `?X` has kind `?K` or a kind that extends it |
| `has-backlink ?X`, `has-parent ?X` | helpers used by `orphan` |

An entry's exported rule set can add rules to any of these, for example
`related ?A ?B <- transclude ?A ?B`.

## Converting Forester queries

Forester queries convert line by line:

| Forester | helia |
|---|---|
| `?X -: {\rel/has-tag ?X '{project-a}}` | `?X -: tag ?X "project-a"` |
| two braced atoms in a row | two atoms separated by `,` |
| `{\rel/has-taxon ?X '{Reference}}` | `is-kind ?X "reference"` (taxons became kinds) |
| `{\rel/has-tag ?X '{status-pending}}` | `todo ?X "pending" _` (status tags became the todo field) |
| `{\rel/is-article ?X}` | `entry ?X` |
| `\execute\datalog{ \rel/active ?X -: body }` | `active ?X <- body` (`-:` is also accepted in rules) |
| `\put\query/limit{10}` | `... limit 10` (with `order by ?D desc` on `date ?X ?D` for "recent") |
| `'{text}` quoting | accepted as is, or `"text"` |

`fixtures/queries/sample/` holds 30 sample programs with the shapes such
converted queries take (tag, kind and status filters, dashboard-style local
rules, per-topic bibliographies, "recent" lists), plus negation, aggregates and
date arithmetic, over an invented fact set (`sample.facts`).

## Diagnostics

| Code | When |
|---|---|
| `E-DATALOG-PARSE` | syntax errors, a second query, a query in a rule set, no query in `run`, an invalid regex |
| `E-DATALOG-UNSAFE` | an unbound variable in a head, negation, comparison or string predicate |
| `E-DATALOG-UNSTRATIFIABLE` | negation or aggregation through a recursive cycle (the message names the cycle) |
| `E-QUERY-SHAPE` | a declared `shape` names a missing column or a column holds the wrong type |

Every diagnostic has a span. `span.range` is a byte range **relative to the
program string**, and the message and a note repeat it ("at bytes 17..18").
`span.entry` is empty. The caller, which knows the entry and the raw block's
offset, should fill in the entry and shift the range.

## Rust API

```rust
use helia_datalog::{Engine, FactStore, parse, textfmt};

let mut store = FactStore::new();
store.insert(fact);                        // -> bool (new?)
store.remove(&fact);                       // -> bool (was present?)
store.replace_entry_facts(&old, &new);     // diff-apply one entry's facts
store.relation_hash(&"tag".into());        // order-independent, incremental (XOR of fact hashes)

let mut engine = Engine::new();
engine.define_rules(hash, RULES_DL)?;      // base prelude and exported rule sets
engine.remove_rules(&hash);
let rows = engine.run(&store, src, shape, today)?;   // helia_core::Rows
let key = engine.memo_key(&store, src, today)?;      // memo key for the query graph
let reads = engine.reads(src)?;            // relations read, transitively through rules
let dated = engine.uses_today(src)?;       // does the result depend on today?

let p = parse(src)?;                       // Program: reads(), uses_today(), rules_defined(), columns()
```

- **Memo keys** cover the program text, the `RelationHash` of every relation
  the query reads (transitively through rules), the hashes of the rule sets
  that define those derived relations, and `today`, but only if the query or
  one of its rules uses it. Inserting into relation `R` changes exactly the
  keys of queries that read `R`.
- **Derived-relation cache.** Derived relations defined only by registered
  rule sets (`related`, `is-kind`, ...) are cached inside the `Engine`, keyed
  on the same input hashes, so 700 per-entry `related "X" ?Y` queries
  evaluate `related` once. A program's own rules that extend a relation
  bypass the cache. `Engine::clear_cache` drops it, and a clone starts with
  an empty cache.
- `textfmt::parse_facts` and `format_rows` provide a plain-text fact format
  (`tag @sss-0001 "project-a"`, with `@` for entry ids, `<l>` for labels and
  `[text]` for content) and a stable table rendering. The fixtures and
  snapshots use them, and `helia query` can use them for debugging.
- `helia_datalog::naive::run` is a slow reference evaluator used by the property
  tests. It is not a stable API.

Provisional: `collect` returns a joined string because `helia_core::Term` has no
list variant yet.

## Running the tests and benchmarks

```sh
export CARGO_TARGET_DIR=target/track-b      # optional, avoids lock contention
cargo test  -p helia-datalog                   # unit, table-driven, snapshot, memo, property tests
cargo clippy -p helia-datalog --all-targets -- -D warnings
cargo bench -p helia-datalog --bench queries   # T13 Datalog benchmark
cargo insta review                          # after changing sample-query fixtures
```

| Test file | What it covers |
|---|---|
| `tests/semantics.rs` | table-driven joins, negation, comparisons, string predicates, date arithmetic, aggregates, ordering and limits; every `E-DATALOG-*` code with spans |
| `tests/sample_queries.rs` | the 30 sample queries against `fixtures/queries/sample/sample.facts` (insta snapshots, reviewed by hand), and against the synthetic 700-entry project |
| `tests/rules.rs` | the prelude's derived relations, rule-set union, cache invalidation |
| `tests/memo.rs` | memo keys change only for readers of a changed relation; `today` only for queries that use it |
| `tests/naive_equivalence.rs` | proptest: semi-naive results equal the naive reference on random programs and databases |

The benchmark generates a deterministic 700-entry synthetic project
(`tests/common/synth.rs`) and runs all 30 sample queries with the prelude
loaded.
