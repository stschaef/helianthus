// Stub of the helia `helia` namespace for evaluating base layouts with the
// typst CLI (tests/typst_eval.rs). Mimics the documented signatures: groups
// and spans assert that attributes are strings, queries return one row with
// the columns the base layouts read, backlinks return two IDs. driver.typ
// calls every layout with representative entry records. This checks that the
// layouts are typst whose evaluation succeeds; it is not the helia evaluator.
#import "date.typ"
#let _rows(p) = ((X: "row-x", S: "pending", B: "row-b", P: "row-p", K: "k1", D: datetime(year: 2026, month: 9, day: 1), T: "a-title", F: "out.js", V: "10.1/x"),)
#let group(role, body, ..attrs) = { assert(type(role) == str); for (k, v) in attrs.named() { assert(type(v) == str, message: "attr " + k + " not a string: " + repr(v)) }; block(stroke: 0.5pt, inset: 2pt)[#text(size: 6pt)[#role #repr(attrs.named())] #body] }
#let span(role, body, ..attrs) = { for (k, v) in attrs.named() { assert(type(v) == str, message: "attr " + k) }; box[#body] }
#let query(program, ..shape) = { assert(type(program) == str); _rows(program) }
#let backlinks(..id) = ("bl-1", "bl-2")
#let entry(id) = (id: id, kind: "note", title: [Entry #id], meta: (:))
#let link(target, ..body) = if body.pos().len() > 0 { underline(body.pos().first()) } else { underline(repr(target)) }
#let references(..a) = [REFS]
#let cite-data(..a) = (key: "k1", bibtex: "@misc{k1,\n  title = {T}\n}", hayagriva: "k1:\n  type: Misc\n", bib-file: "k1.bib", yml-file: "k1.yml")
#let target = sys.inputs.at("target", default: "html")
#let kind(..a) = a.named()
#let extern(..a) = (..x) => [EXTERN #repr(x.named())]
#let meta(..a) = none
#let transclude(id, ..o) = [TRANSCLUDE #id]
#let widget(..a) = [WIDGET]
#let asset(n) = (name: n)
// Link types (@base/links): the record with a `link` method.
#let chunk-eval(c, ..a) = (status: "ok", content: [RESULT], value: none, results: "output", error: none, pass: 1)
#let chunk-result(name, default: none) = default
#let link-type(name: none, url: none, ..a) = (name: name, url: url, link: (t, ..b) => underline(t))
// Literate programming (@base/literate): a chunk record with the second-pass
// fields filled, a tangle result, and chunk-code's record.
#let _piece = (entry: "x-0002", anchor: "chunk-x-0002-n", name: "n", url: "x-0002.html#chunk-x-0002-n", line: 3)
#let chunk(code, name: none, lang: auto, file: none, order: 0, after: none) = (
  name: if name == none { if file == none { "" } else { file } } else { name },
  lang: if lang == auto { "js" } else { lang },
  file: file,
  text: if type(code) == str { code } else { code.text },
  anchor: "chunk-x-0001-n",
  seq: 1,
  line: 3,
  hash: "0123456789abcdef",
  entry: "x-0001",
  refs-names: ("m",),
  pieces: (_piece, _piece),
  index: 2,
  prev: _piece,
  next: none,
  used-in: (_piece,),
  files: ("out.js",),
  refs: ((name: "m", url: "#chunk-x-0001-m", entry: "x-0001", anchor: "chunk-x-0001-m"),),
  program: "console.log(1)\n",
  diagnostics: ((code: "E-TANGLE-UNDEFINED", message: "undefined chunk <<m>>", error: true),),
)
#let tangle(..a) = (text: "console.log(1)\n", lang: "js", file: a.named().at("file", default: none), chunk: "n", pieces: (_piece,), module: none, bundle: none, diagnostics: ())
#let chunk-code(c, check: none) = (code: raw(c.text, block: true), status: "error", messages: ((line: 1, source-line: 3, text: "msg", error: true),))
// Actions (@base/actions) and settings (@base/paper-search).
#let action(name: none, run: none, ..a) = (action: name, name: name, run: run)
#let setting(key) = none
