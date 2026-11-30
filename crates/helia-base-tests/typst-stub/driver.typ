// Calls every base layout with a representative entry record.
#let toc = ((entry: "x", label: "intro", level: 1, title: [Intro], children: ((entry: "x", label: none, level: 2, title: [Child], children: ()),)),)
#let mk(kind, meta) = (id: "x-0001", kind: kind, title: [The title], meta: meta, toc: toc, path: "entries/x.hel")
#let base-meta = (date: datetime(year: 2026, month: 9, day: 24), author: "helia", tags: ("a", "b"), visibility: "draft")
= note
#note-layout(mk("note", base-meta), [Body.])
#note-transcluded(mk("note", base-meta), [Body.])
= theorem
#page-layout(mk("theorem", base-meta), [Body.])
#env-transcluded(mk("theorem", base-meta), [Body.])
#env-transcluded(mk("remark", base-meta + (taxon: "notation")), [Body.])
= proof
#proof-layout(mk("proof", (of: "thm-1")), [Body.])
#proof-transcluded(mk("proof", (:)), [Body.])
= todo
#todo-layout(mk("todo", (status: "pending", due: datetime(year: 2026, month: 9, day: 1), priority: "high")), [Body.])
#todo-transcluded(mk("todo", (status: "done")), [Body.])
#todo-layout(mk("todo", (status: "in-progress", scheduled: datetime(year: 2026, month: 9, day: 20), deadline: "2026-09-30", repeat: ".+1d", habit: true, effort: "1h30m", blocked-by: ("row-b",), log: ("2026-09-23",), clock: (("2026-09-24T09:00+02:00", "2026-09-24T10:00+02:00"),))), [Body.])
= clock
#clock-table()
#clock-table(range: "month", group-by: "tag")
#clock-table(range: (from: "2026-09-01", to: "2026-09-30"), group-by: "day", title: none)
#clock-table(range: "all", select: "tag ?X \"a\"")
= daily
#daily-layout(mk("daily", (date: datetime(year: 2026, month: 9, day: 24))), [Body.])
= journal
#journal-layout(mk("journal", (date: datetime(year: 2026, month: 9, day: 24))), [Body.])
= reference
#(reference-template.layout)(mk("reference", (author: ("A", "B"), year: 1956, container: "Studies", doi: "10.1/x", url: "https://x.org", eprint: "1234.5678", bibtex: "@misc{x}", abstract: [Abs])), [Body.])
= widget
#widget-layout(mk("widget", (widget: "counter")), [Body.])
= extern-preamble
#extern-preamble-layout(mk("extern-preamble", (language: "latex")), [Body.])
= index
#index-layout(mk("index", (of-tag: "math", sort: "date", mode: "list")), [Body.])
#index-layout(mk("index", (of-kind: "todo", sort: "title", mode: "transclude", limit: 1)), [Body.])
#index-transcluded(mk("index", (sort: "id")), [Body.])
= externs
#tex("x") #katex("x", display: true) #dot("digraph {}") #shell(```ls```) #python("1") #python-json("1") #agda-check("module A where")
= kinds
#repr(todo.at("fields"))
= literate
#chunk(```js
console.log(1)
```, name: "n", run: true, stdin: "x")
#chunk("x", file: "out.js", run: "auto")
#chunk("x", run: (name: "r", lang: "js", build: c => [ARTIFACT], runtime: "helia-runner", engine: "wasi", timeout: 5))
#tangled-files()
#run-widget(c-wasm, "int main(){}", autorun: true)
