# Quickstart

This walks through a project of three entries: a definition, a theorem that
transcludes it, and a todo, then builds and serves it.

## 1. Create a project

A project is a directory with a `helia.toml`. Every section of the file has
defaults, so this is enough:

```
$ mkdir myproject && cd myproject
$ git init
$ cat > helia.toml <<'TOML'
[project]
id-prefix = "me"
default-visibility = "public"
author = "Ada"
TOML
$ mkdir entries
```

Entries live under `entries/` (configurable), assets under `assets/`, and the
content-addressed store in `.store/` (commit it: it caches extern results).

## 2. Write entries

`helia new` allocates the next ID (`me-0001`, `me-0002`, ... in base 36), writes
the kind's skeleton with placeholders filled in, and prints the new ID (with
`--print-path`, the file's absolute path instead, such as
`/home/ada/myproject/entries/me-0001.hel`):

```
$ helia new --kind definition --title "Monoid" --print-path
```

The file now contains the `definition` kind's skeleton:

```typst
#import "@base/definition": definition
#show: definition
#helia.meta(title: [Monoid], author: "Ada", date: "2026-09-24")

A *monoid* is a set $M$ with an associative operation $dot$ and a unit $e$:
$ (a dot b) dot c = a dot (b dot c) quad e dot a = a = a dot e $
```

(Everything after `#helia.meta` is what you type; `$...$` is typst math.)

A theorem that links to and transcludes the definition:

```
$ helia new --kind theorem --title "Uniqueness of units"
```

```typst
#import "@base/theorem": theorem
#show: theorem
#helia.meta(title: [Uniqueness of units], author: "Ada", date: "2026-09-24", tags: ("algebra",))

A monoid (@me-0001) has exactly one unit.

#helia.transclude("me-0001")

= Proof <proof>

If $e$ and $e'$ are units, $e = e dot e' = e'$.
```

`@me-0001` is a link to the entry; `helia.transclude` embeds its body under
its title ("Definition 1. Monoid") as a collapsible section; `<proof>` labels
the heading, so other entries can link to it as `@me-0002:proof`.

A todo, with a due date:

```
$ helia new --kind todo --skeleton with-due --title "Write up the proof"
```

```typst
#import "@base/todo": todo
#show: todo
#helia.meta(title: [Write up the proof], status: "pending", due: "2026-09-24")

About @me-0002.
```

An entry without `#show:` is a plain `note`.

## 3. Build

```
$ helia build
```

writes one HTML file per entry to the profile's output directory (with no
profiles defined, `output/`), a JSON sidecar of each entry's facts,
`graph.json`, `facts.json`, and copied assets. `helia check` reports
diagnostics without writing; a dangling link or a schema violation is an
error, reported with the entry, the source span and a stable code, for example:

```
$ helia check
error[E-DANGLING-LINK]: link to unknown entry `me-0009`
  --> entries/me-0003.hel:5:7 (me-0003)
```

## 4. Serve and edit

```
$ helia serve
serving http://127.0.0.1:1313/
```

starts the daemon, rebuilds on every save, and reloads the browser. Editing
one entry re-renders it (and only the pages whose inputs changed, such as
the backlinks of a page you just linked to) in tens of milliseconds.

## 5. Ask questions

Facts extracted from every entry are queryable in Datalog (`--json` for
machine-readable rows):

```
$ helia query '?X, ?Due -: todo ?X "pending" ?Due, ?Due <= date-add today 7 order by ?Due'
?X       | ?Due
---------+-----------
@me-0003 | 2026-09-24
(1 row)
```

The same query inside an entry renders a live list:

```typst
#for r in helia.query(```
?X -: todo ?X "pending" ?Due
order by ?Due
```) [- #helia.link(r.X)]
```

## 6. Export a PDF

```
$ helia pdf me-0002 --out uniqueness.pdf
```

prints the theorem (with the transcluded definition) as typst and compiles it
with the embedded typst engine.

## Next

- [Language](language.md) for what you can write.
- [Kinds](kinds.md) to define your own kinds (a `recipe`, a `paper`, ...).
- [Migration](migration.md) for projects from earlier versions and for converting a Forester forest.
