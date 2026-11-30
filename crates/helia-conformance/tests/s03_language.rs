//! Conformance: syntax, evaluation (set/show, rejected constructs, deliberate
//! differences), values and content (the checker's guarantees) and the `helia`
//! namespace, per `docs/manual/language.md` and the "Supported subset" of
//! `crates/helia-elab/README.md`. Test IDs: `S3.1-NN` .. `S3.5-NN`, `Relab-NN`.

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

const BIB: &str = "@book{knuth84,
  author = {Donald Knuth},
  title = {The TeXbook},
  year = {1984},
  publisher = {Addison-Wesley},
}
";

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"/>";

/// The `<div class="helia-body">` part of a page (up to the end of the article).
fn body(html: &str) -> &str {
    let start = html.find("<div class=\"helia-body\">").unwrap_or_else(|| panic!("no helia-body in page:\n{html}"));
    let rest = &html[start..];
    let end = rest.find("</article>").unwrap_or(rest.len());
    &rest[..end]
}

/// Build with `helia build` and require exit 0 with no diagnostics on stderr.
#[track_caller]
fn build_clean(f: &TempProject) {
    let r = f.build(&[]);
    r.ok();
    assert!(!r.stderr.contains("error[") && !r.stderr.contains("warning["), "diagnostics:\n{}", r.stderr);
}

/// Text with all whitespace removed (inline code values render with padding).
fn tight(s: &str) -> String {
    s.split_whitespace().collect()
}

/// Diagnostics of one entry.
fn of<'a>(d: &'a Diags, id: &str) -> Vec<&'a Diag> {
    d.0.iter().filter(|x| x.entry.as_deref() == Some(id)).collect()
}

// ================================================================== 3.1 syntax

const ALL_MARKUP: &str = r##"#helia.meta(title: [Markup])
= Heading <h1>

Some _emph_ and *strong* text, `raw span`, https://example.com and #link("https://x.org")[x].

- item a
- item b

+ one
+ two

/ Term: description

Line \
break \# escaped // a line comment
/* a block comment */
Inline math $x^2$ and a footnote#footnote[The note.].

```rust
fn main() {}
```

See @t-0002, @h1 and @t-0002:lab.
"##;

/// S3.1-03, S3.1-05, S3.1-09, S3.1-10, S3.1-11, S3.1-12: every markup
/// construct of 3.1 elaborates with no diagnostics and renders the expected
/// element.
#[test]
fn s3_1_markup_constructs_build_and_render() {
    let f = TestProject::new()
        .entry("t-0001", ALL_MARKUP)
        .entry("t-0002", "#helia.meta(title: [Two])\nPara <lab>\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    // headings (with label -> id)
    assert!(b.contains("id=\"h1\">Heading</h"), "{b}");
    // emphasis, strong, raw span
    assert!(b.contains("<em>emph</em>") && b.contains("<strong>strong</strong>"), "{b}");
    assert!(b.contains("<code class=\"helia-raw-inline\">raw span</code>"), "{b}");
    // links (bare URL and #link)
    assert!(b.contains("href=\"https://example.com\""), "{b}");
    assert!(b.contains("href=\"https://x.org\">x</a>"), "{b}");
    // lists, enumerations, term lists
    assert!(b.contains("<ul>\n<li>item a</li>\n<li>item b</li>\n</ul>"), "{b}");
    assert!(b.contains("<ol>\n<li>one</li>\n<li>two</li>\n</ol>"), "{b}");
    assert!(b.contains("<dt>Term</dt><dd>description</dd>"), "{b}");
    // line break, escapes, comments
    assert!(b.contains("<br>"), "{b}");
    assert!(b.contains("break # escaped"), "{b}");
    assert!(!b.contains("comment"), "comments leave no text: {b}");
    // math (MathML from the typst-math extern) and footnotes
    assert!(b.contains("class=\"helia-math helia-math-inline") && b.contains("<math"), "{b}");
    assert!(b.contains("helia-footnote-ref") && html.contains("helia-footnote-back"), "footnote ref + definition: {b}");
    // raw block with language tag, highlighted
    assert!(b.contains("<pre class=\"helia-raw\"><code class=\"language-rust\">"), "{b}");
    assert!(b.contains("hl-rust"), "{b}");
    // references: entry, local label, label in another entry
    assert!(b.contains("<a class=\"helia-entry-link\" href=\"t-0002.html\" data-entry=\"t-0002\">Two</a>"), "{b}");
    assert!(b.contains("<a class=\"helia-label-ref\" href=\"#h1\">"), "{b}");
    assert!(b.contains("href=\"t-0002.html#lab\""), "{b}");
    assert!(html_text(b).contains("Some emph and strong text"), "{b}");
}

/// S3.1-04, S3.1-06: code mode with `#`, content blocks, `let`, `if`,
/// `for`, `while`, closures elaborate and evaluate.
#[test]
fn s3_1_code_constructs_evaluate() {
    let src = r##"#helia.meta(title: [Code])
#let f(x) = x + 1
#let g = (x) => [<#x>]
IF[#if f(1) == 2 [yes] else [no]]
FOR[#for i in range(3) [#i]]
#let n = 0
#while n < 3 { n += 1 }
WHILE[#n]
CLOSURE[#g("c")]
BLOCK[#{ let y = 2; y * 3 }]
CONTENT[#[*bold* in a content block]]
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    for want in ["IF[yes]", "FOR[012]", "WHILE[3]", "CLOSURE[<c>]", "BLOCK[6]", "CONTENT[boldinacontentblock]"] {
        assert!(tight(&t).contains(&tight(want)), "{want} in {t}");
    }
}

/// S3.1-07: `#import` and `#include` are supported syntax.
#[test]
fn s3_1_import_and_include_elaborate() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Lib])\n#let greet(x) = [Hello #x]\n")
        .entry("t-0002", "#helia.meta(title: [User])\n#import \"t-0001\": greet\n#greet[world]\n#include \"t-0003\"\n")
        .entry("t-0003", "#helia.meta(title: [Inc])\nIncluded body.\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0002.html")));
    assert!(t.contains("Hello world") && t.contains("Included body."), "{t}");
}

// ================================================================== 3.2 evaluation

/// S3.2-01: typst semantics for the pure subset (functions, closures,
/// recursion, arrays/dicts/strings with methods, numbers, none/auto, spread
/// and named arguments, destructuring, type/repr/str/int/float/range, calc,
/// datetime, json/yaml/toml decoding). Self-checking with `assert`.
/// Mlanguage-03: in-place methods such as `push` on a `let` binding.
#[test]
fn s3_2_pure_subset_semantics() {
    let src = r##"#helia.meta(title: [Pure])
#let add(a, b: 1) = a + b
#assert.eq(add(1), 2)
#assert.eq(add(1, b: 3), 4)
#let fact(n) = if n <= 1 { 1 } else { n * fact(n - 1) }
#assert.eq(fact(5), 120)
#let mk(x) = y => x + y
#assert.eq(mk(2)(3), 5)
#let sum(..xs) = xs.pos().sum()
#assert.eq(sum(..(1, 2, 3)), 6)
#let opts(..xs) = xs.named().keys()
#assert.eq(opts(a: 1, ..(b: 2)), ("a", "b"))
#let (a, b, ..rest) = (1, 2, 3, 4)
#assert.eq(rest, (3, 4))
#let (x: xx, y: yy) = (x: 1, y: 2)
#assert.eq(xx + yy, 3)
#assert.eq((1, 2, 3).map(v => v * 2), (2, 4, 6))
#assert.eq((3, 1, 2).sorted(), (1, 2, 3))
#assert.eq((1, 2, 3, 4).filter(v => calc.even(v)), (2, 4))
#assert.eq((a: 1, b: 2).keys(), ("a", "b"))
#assert.eq((a: 1).at("b", default: 7), 7)
#assert.eq("Hello".len(), 5)
#assert.eq("a,b".split(","), ("a", "b"))
#assert.eq("abc".slice(1), "bc")
#assert.eq(upper("ab"), "AB")
#assert.eq(type(1), int)
#assert.eq(type(1.5), float)
#assert.eq(type(true), bool)
#assert.eq(repr(none), "none")
#assert.eq(repr(auto), "auto")
#assert.eq(str(42), "42")
#assert.eq(int("7"), 7)
#assert.eq(float("1.5"), 1.5)
#assert.eq(range(3), (0, 1, 2))
#assert.eq(range(1, 7, step: 2), (1, 3, 5))
#assert.eq(calc.max(1, 5), 5)
#assert.eq(calc.pow(2, 10), 1024)
#assert.eq(datetime(year: 2026, month: 1, day: 2).display(), "2026-01-02")
#assert.eq(json("{\"a\": [1, 2]}").a, (1, 2))
#assert.eq(yaml("a: 1").a, 1)
#assert.eq(toml("a = 1").a, 1)
#assert.eq(repr((1, "a")), "(1, \"a\")")
#let arr = (1,)
#arr.push(2)
#assert.eq(arr, (1, 2))
PURE-OK
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(html_text(body(&f.read("output/t-0001.html"))).contains("PURE-OK"));
}

/// S3.2-02 (black-box part): a host call (extern) made twice with the same
/// arguments is run once (memoized).
#[test]
fn s3_2_host_calls_are_memoized() {
    let src = r##"#helia.meta(title: [Memo])
#let pic = helia.extern(name: "pic", args: (src: "string"), returns: "svg", run: (command: ("fake-extern", "svg"), stdin: (src) => src))
#pic("same")

#pic("same")
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    let mut project = f.open();
    let r = project.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    let starts = project.take_events().into_iter().filter(|e| matches!(e, helia_build::Event::ExternStart(_))).count();
    assert_eq!(starts, 1, "one extern run for two identical calls");
    let html = f.read("output/t-0001.html");
    assert_eq!(count(body(&html), "helia-island"), 2, "both calls render the result");
}

/// S3.2-03..07: the supported `#set` rules take effect.
#[test]
fn s3_2_supported_set_rules() {
    let src = r##"#helia.meta(title: [Sets])
#set heading(numbering: "1.")
#set enum(numbering: "a)")
#set list(marker: "*")
#set raw(lang: "rust")
#set text(lang: "de")
= First
== Second
+ lettered
- starred
`fn x() {}`
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    assert!(b.contains("<span class=\"helia-number\">1.</span> First"), "heading numbering: {b}");
    assert!(b.contains("<span class=\"helia-number\">1.1.</span> Second"), "heading numbering: {b}");
    assert!(b.contains("<ol type=\"a\">"), "enum numbering: {b}");
    assert!(b.contains("<ul data-marker=\"*\">"), "list marker: {b}");
    assert!(b.contains("language-rust"), "raw lang: {b}");
    // set text(lang) is recorded as the `lang` metadata field (helia-elab README).
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("meta", &["t-0001", "lang", "de"]), "{:?}", facts.rel("meta"));
}

/// Mlanguage-06: `set text(lang: ..)` sets the document language, i.e. the
/// page's `<html lang>`.
#[test]
fn mlanguage_set_text_lang_sets_document_language() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [De])\n#set text(lang: \"de\")\nHallo.\n").build();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert!(html.contains("<html lang=\"de\">"), "{}", &html[..200.min(html.len())]);
}

/// S3.2-08: `#set document(title, author, date)` is an alias for
/// `helia.meta`.
#[test]
fn s3_2_set_document_is_helia_meta() {
    let f = TestProject::new()
        .entry("t-0001", "#set document(title: [Doc Title], author: \"Ann\", date: \"2026-01-02\")\nBody.\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let facts = f.sidecar_facts("output", "t-0001");
    assert_eq!(facts.rel("title"), vec![vec!["t-0001".to_string(), "Doc Title".to_string()]]);
    assert!(facts.has("author", &["t-0001", "Ann"]), "{:?}", facts.0);
    assert!(facts.has("date", &["t-0001", "2026-01-02"]), "{:?}", facts.0);
    assert!(f.read("output/t-0001.html").contains("<title>Doc Title</title>"));
}

/// S3.2-09: `show: f` applies `f` to the rest of the entry.
#[test]
fn s3_2_show_template_applies_to_rest() {
    let src = "#helia.meta(title: [T])\nBefore.\n#let template(body) = [START #body END]\n#show: template\nMiddle.\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    assert!(t.contains("Before."), "{t}");
    let s = t.find("START").expect("template applied");
    assert!(t[s..].contains("Middle.") && t[s..].contains("END"), "{t}");
    assert!(t.find("Before.").unwrap() < s, "show: f applies only to the rest: {t}");
}

/// S3.2-10: `#show: kind` applies a kind (here `@base/todo`).
#[test]
fn s3_2_show_kind_applies_kind() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Task], status: \"done\")\nSELF[#helia.self.kind]\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("kind", &["t-0001", "todo"]), "{:?}", facts.rel("kind"));
    assert!(html_text(&f.read("output/t-0001.html")).contains("SELF[todo]"));
}

/// S3.2-11, S3.2-12, S3.2-13: `show heading/raw/link/emph/strong: f` and
/// `show <label>: f` transform elements; Relab-10: `heading.where(level:)`
/// selectors.
#[test]
fn s3_2_show_rules_transform_elements() {
    let src = r##"#helia.meta(title: [Shows])
#show heading: it => [HEAD: #it.body]
#show heading.where(level: 2): it => [LEVEL-TWO: #it.body]
#show raw: it => [RAW(#it.text)]
#show link: it => [LINK(#it.body)]
#show emph: it => [EMPH(#it.body)]
#show strong: it => [STRONG(#it.body)]
#show <special>: it => [REPLACED]
= Title
== Sub
`code` and _em_ and *st* and #link("https://a.b")[ab].

Special paragraph. <special>
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    for want in ["HEAD: Title", "LEVEL-TWO: Sub", "RAW(code)", "EMPH(em)", "STRONG(st)", "LINK(ab)", "REPLACED"] {
        assert!(t.contains(want), "{want} in {t}");
    }
    assert!(!t.contains("Special paragraph"), "{t}");
}

/// S3.2-14, T1: each rejected construct gives exactly one diagnostic,
/// `E-UNSUPPORTED` (error), whose span is on the construct. Relab-12: also
/// the README's further rejected constructs.
#[test]
fn s3_2_rejected_constructs_are_e_unsupported() {
    // (entry source, text the span must cover)
    let cases: &[(&str, &str)] = &[
        ("#page[x]", "page"),
        ("#set page(width: 10cm)", "page"),
        ("#context text.lang", "context text.lang"),
        ("#let s = state(\"x\", 0)", "state"),
        ("#counter(heading).display()", "counter"),
        ("#measure[x]", "measure"),
        ("#place[x]", "place"),
        ("#layout(size => size)", "layout"),
        ("#locate(loc => loc)", "locate"),
        ("#query(heading)", "query"),
        ("#bibliography(\"refs.bib\")", "bibliography"),
        ("#let p = plugin(\"x.wasm\")", "plugin"),
        ("#read(\"data.txt\")", "read"),
        // README extras
        ("#box[x]", "box"),
        ("#block[x]", "block"),
        ("#align(center)[x]", "align"),
        ("#grid(columns: 2, [a], [b])", "grid"),
        ("A #h(1em) B", "h"),
        ("#here()", "here"),
        ("#eval(\"1 + 1\")", "eval"),
        ("#outline()", "outline"),
        ("#metadata(\"x\")", "metadata"),
        ("#let w = 12pt", "12pt"),
        ("#let c = rgb(\"#fff\")", "rgb"),
        ("#let f = math.frac", "math"),
        ("#sym.arrow", "sym"),
        ("#show \"foo\": [bar]", "\"foo\""),
        ("#show heading: set text(lang: \"de\")", "set text(lang: \"de\")"),
        ("#set text(size: 12)", "set text(size: 12)"),
        ("#let d = datetime.today()", "datetime.today()"),
    ];
    let mut tf = TestProject::new();
    for (i, (src, _)) in cases.iter().enumerate() {
        tf = tf.entry(&format!("t-{:04}", i + 1), &format!("{src}\n"));
    }
    let f = tf.build();
    let d = f.check();
    let mut failures = vec![];
    for (i, (src, needle)) in cases.iter().enumerate() {
        let id = format!("t-{:04}", i + 1);
        let src = format!("{src}\n");
        let ds = of(&d, &id);
        let ok = ds.len() == 1
            && ds[0].code == "E-UNSUPPORTED"
            && ds[0].severity == "error"
            && ds[0].text(&src) == Some(*needle)
            && ds[0].message.contains("not supported");
        if !ok {
            failures.push(format!(
                "{id} `{}`: expected one E-UNSUPPORTED on `{needle}`, got {:?}",
                src.trim(),
                ds.iter()
                    .map(|x| (x.code.clone(), x.text(&src).map(str::to_string), x.message.clone()))
                    .collect::<Vec<_>>()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// S3.1-02 / S3.2-15: the E-UNSUPPORTED message names the construct.
#[test]
fn s3_2_unsupported_message_names_construct() {
    let names = [
        "page",
        "context",
        "state",
        "counter",
        "measure",
        "place",
        "layout",
        "locate",
        "query",
        "bibliography",
        "plugin",
        "read",
    ];
    let srcs = [
        "#page[x]",
        "#context 1",
        "#state(\"x\", 0)",
        "#counter(heading)",
        "#measure[x]",
        "#place[x]",
        "#layout(s => s)",
        "#locate(l => l)",
        "#query(heading)",
        "#bibliography(\"r.bib\")",
        "#plugin(\"x.wasm\")",
        "#read(\"x\")",
    ];
    let mut tf = TestProject::new();
    for (i, s) in srcs.iter().enumerate() {
        tf = tf.entry(&format!("t-{:04}", i + 1), &format!("{s}\n"));
    }
    let f = tf.build();
    let d = f.check();
    let mut failures = vec![];
    for (i, name) in names.iter().enumerate() {
        let id = format!("t-{:04}", i + 1);
        let ds = of(&d, &id);
        if !(ds.len() == 1 && ds[0].message.contains(&format!("`{name}`"))) {
            failures.push(format!("{id} ({name}): {:?}", ds.iter().map(|x| &x.message).collect::<Vec<_>>()));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// S3.2-17: content has no dimensions (lengths are rejected); S3.2-19:
/// strings and content are distinct.
#[test]
fn s3_2_deliberate_differences_values() {
    let src = r##"#helia.meta(title: [Diff])
#assert.eq(type("a"), str)
#assert.eq(type([a]), content)
#assert("a" != [a])
#assert.eq(repr([a b]), "[a b]")
OK-DIFF
"##;
    let f = TestProject::new().entry("t-0001", src).entry("t-0002", "#let w = 3em\n").build();
    let d = f.check();
    assert!(of(&d, "t-0001").is_empty(), "{:#?}", of(&d, "t-0001"));
    d.expect_at("E-UNSUPPORTED", "error", "t-0002", "#let w = 3em\n", "3em");
}

/// S3.2-18: show rules work on helia's element tree, so they also transform
/// elements produced by function calls.
#[test]
fn s3_2_show_rules_apply_to_function_output() {
    let src = "#helia.meta(title: [T])\n#let f() = emph[made]\n#show emph: it => strong(it.body)\n#f()\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let b = f.read("output/t-0001.html");
    assert!(body(&b).contains("<strong>made</strong>"), "{}", body(&b));
}

/// S3.2-21, S3.4 (`#include` sugar): `#include "id"` transcludes an entry
/// (a `transclude` fact and a transclusion element); it does not splice the
/// entry's definitions into the includer.
#[test]
fn s3_2_include_transcludes_entry() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Parent])\n#include \"t-0002\"\n")
        .entry("t-0002", "#helia.meta(title: [Child])\n#let secret = 1\nChild body.\n")
        .entry("t-0003", "#helia.meta(title: [P2])\n#include \"t-0002\"\n#secret\n")
        .entry("t-0004", "#helia.meta(title: [P3])\n#helia.transclude(\"t-0002\")\n")
        .build();
    let d = f.check();
    assert!(of(&d, "t-0001").is_empty(), "{:#?}", d);
    d.expect_at(
        "E-UNKNOWN-NAME",
        "error",
        "t-0003",
        "#helia.meta(title: [P2])\n#include \"t-0002\"\n#secret\n",
        "secret",
    );
    f.build(&[]);
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("transclude", &["t-0001", "t-0002"]), "{:?}", facts.0);
    let a = f.read("output/t-0001.html");
    assert!(body(&a).contains("<section class=\"helia-transclusion\" data-entry=\"t-0002\""), "{}", body(&a));
    // Same result as helia.transclude.
    let b = f.read("output/t-0004.html");
    assert_eq!(body(&a), body(&b));
    assert_eq!(
        f.sidecar_facts("output", "t-0004").rel("transclude"),
        vec![vec!["t-0004".to_string(), "t-0002".to_string()]]
    );
}

// ================================================================== 3.3 values and content

/// S3.3-02: block elements render as blocks (paragraph, blockquote, raw
/// block, figure with caption, table, block island, block widget, html
/// block, pdf embed, image, footnote definition, transclusion).
/// S3.3-03: inline elements (inline island, inline widget, html inline,
/// image, footnote reference, line break, spans).
#[test]
fn s3_3_block_and_inline_elements() {
    let src = r##"#helia.meta(title: [Blocks])
#let pic = helia.extern(name: "pic", args: (src: "string"), returns: "svg", run: (command: ("fake-extern", "svg"), stdin: (src) => src))

Para one.

#quote(block: true)[Quoted.]

#figure(image("pic.svg"), caption: [Cap.])

#table(columns: 2, [a], [b], [c], [d])

#pic("x")

#helia.widget("counter", (start: 1))

#helia.html("aside", (class: "n"), [Aside.])

#helia.embed-pdf(helia.asset("doc.pdf"))

#image("pic.svg")

#helia.transclude("t-0002")

Inline: #pic("y") and #helia.widget("counter", (start: 2)) and #helia.html("kbd", (:), [K]) and #image("pic.svg") and #smallcaps[Sc] note#footnote[Fn.] end \
next.
"##;
    let f = TestProject::new()
        .file("assets/pic.svg", SVG)
        .file("assets/doc.pdf", "%PDF-1.4\n%fake\n")
        .entry("t-0001", src)
        .entry("t-0002", "#helia.meta(title: [Child])\nChild.\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    for want in [
        "<p>Para one.</p>",
        // A one-paragraph quote may print tight (no <p>): not normative.
        "<blockquote>\n",
        "Cap.</figcaption>",
        "<table>",
        "<div class=\"helia-island helia-svg\" data-extern=\"pic\">",
        "<div class=\"helia-widget\" data-widget=\"counter\"",
        "<aside class=\"n\">Aside.</aside>",
        "<div class=\"helia-pdf\">",
        "<section class=\"helia-transclusion\" data-entry=\"t-0002\"",
        "<span class=\"helia-island helia-svg\" data-extern=\"pic\">",
        "<span class=\"helia-widget\" data-widget=\"counter\"",
        "<kbd>K</kbd>",
        "<span class=\"helia-smallcaps\">Sc</span>",
        "helia-footnote-ref",
        "<br>",
    ] {
        assert!(b.contains(want), "{want} in:\n{b}");
    }
    let q = &b[b.find("<blockquote>").unwrap()..];
    assert!(q[..q.find("</blockquote>").unwrap()].contains("Quoted."), "{b}");
    assert!(html.contains("helia-footnote-back"), "footnote definition");
    // A paragraph holding only an image is the block image; inline images stay in text.
    assert!(count(b, "class=\"helia-image\"") >= 3, "{b}");
}

/// S3.3-04: meta elements (metadata records, facts, labels) are zero-width in
/// the output.
#[test]
fn s3_3_meta_elements_are_zero_width() {
    let src = "#helia.meta(title: [Meta], tags: (\"a\",))\nA <lbl>\n#let k = helia.kind(name: \"thing\", fields: (:))\n#let e = helia.extern(name: \"e\", args: (:), returns: \"svg\", run: (command: \"x\"))\nZ\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert_eq!(html_text(body(&html).split("helia-definitions").next().unwrap()), "A Z");
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("tag", &["t-0001", "a"]) && facts.has("label", &["t-0001", "lbl"]), "{:?}", facts.0);
}

/// S3.3-04: kind and extern declarations are zero-width, also when the
/// declaration expression stands in markup.
#[test]
fn s3_3_bare_kind_and_extern_declarations_are_zero_width() {
    let src = "#helia.meta(title: [Meta])\nA\n#helia.kind(name: \"thing\", fields: (:))\n#helia.extern(name: \"ext\", args: (:), returns: \"svg\", run: (command: \"x\"))\nZ\n";
    let f = TestProject::new().entry("t-0001", src).build();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert_eq!(html_text(body(&html)), "A Z");
}

/// S3.3-05: block content never lands in an inline-only slot (E-CATEGORY at
/// the call site).
#[test]
fn s3_3_block_in_inline_slot_is_e_category() {
    let a = "#let b = [= Heading]\n#emph(b)\n";
    let c = "#helia.link(\"t-0001\", [= Head])\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", c).build();
    let d = f.check();
    d.expect_at("E-CATEGORY", "error", "t-0001", a, "emph(b)");
    d.expect_at("E-CATEGORY", "error", "t-0002", c, "[= Head]");
}

/// S3.3-06: arity at every call site, including named and spread arguments.
#[test]
fn s3_3_arity_errors_at_call_sites() {
    let a = "#let f(x) = x + 1\n#f(1, 2)\n";
    let b = "#let g(x, y: 1) = x + y\n#g(1, z: 2)\n";
    let c = "#let h(x) = x\n#h(..(1, 2))\n";
    let e = "#let k(x, y) = x + y\n#k(1)\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).entry("t-0003", c).entry("t-0004", e).build();
    let d = f.check();
    d.expect_at("E-ARITY", "error", "t-0001", a, "(1, 2)");
    d.expect_at("E-ARITY", "error", "t-0002", b, "z: 2");
    assert!(of(&d, "t-0003").iter().any(|x| x.code == "E-ARITY"), "{:#?}", d);
    assert!(of(&d, "t-0004").iter().any(|x| x.code == "E-ARITY"), "{:#?}", d);
}

/// S3.3-07, S3.3-12: argument types at call sites (E-TYPE) with a source
/// span.
#[test]
fn s3_3_argument_type_errors() {
    let a = "#let f(x) = x + 1\n#f(\"a\")\n";
    let f = TestProject::new().entry("t-0001", a).build();
    let d = f.check();
    let x = d.expect_at("E-TYPE", "error", "t-0001", a, "x + 1");
    assert!(x.line.is_some() && x.column.is_some());
}

/// S3.3-08: entry links resolve to existing IDs, label references to labels
/// of the target entry, citations to reference entries.
#[test]
fn s3_3_links_labels_and_citations_are_checked() {
    let a = "#helia.meta(title: [One])\nSee @t-9999 and @t-0002:nolab.\n";
    let b = "#helia.meta(title: [Two])\n#helia.cite(\"t-0001\")\n";
    let c = "#helia.meta(title: [Three])\n#helia.link(\"t-9998\")\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).entry("t-0003", c).build();
    let d = f.check();
    d.expect_at("E-DANGLING-LINK", "error", "t-0001", a, "@t-9999");
    d.expect_at("E-UNRESOLVED-LABEL", "error", "t-0001", a, "@t-0002:nolab");
    d.expect_at("E-CITE", "error", "t-0002", b, "helia.cite(\"t-0001\")");
    d.expect_at("E-DANGLING-LINK", "error", "t-0003", c, "helia.link(\"t-9998\")");
}

/// S3.3-09: metadata validates against the kind's schema.
#[test]
fn s3_3_metadata_validates_against_kind() {
    let a = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Task], status: \"bogus\")\n";
    let f = TestProject::new().entry("t-0001", a).build();
    let d = f.check();
    let x = d.expect_at("E-SCHEMA", "error", "t-0001", a, "status: \"bogus\"");
    assert!(x.message.contains("status"), "{x:?}");
}

/// S3.3-10: query results have the declared shape, so consuming code is
/// checked.
#[test]
fn s3_3_query_shape_is_checked() {
    let a = "#helia.meta(title: [Q])\n#let rows = helia.query(\"?X -: entry ?X\", (X: \"entry-ref\"))\n#for r in rows [#r.Y]\n";
    let f = TestProject::new().entry("t-0001", a).build();
    let d = f.check();
    d.expect_at("E-TYPE", "error", "t-0001", a, "r.Y");
}

/// S3.3-11: extern arguments match the extern's declaration.
#[test]
fn s3_3_extern_arguments_are_checked() {
    let a = r##"#helia.meta(title: [E])
#let e = helia.extern(name: "fe", args: (src: "string"), returns: "text", run: (command: ("fake-extern", "text"), stdin: (src) => src))
#e(3)
#e("a", "b")
"##;
    let f = TestProject::new().entry("t-0001", a).build();
    let d = f.check();
    d.expect_at("E-EXTERN-ARGS", "error", "t-0001", a, "(3)");
    d.expect_at("E-EXTERN-ARGS", "error", "t-0001", a, "(\"a\", \"b\")");
}

/// S3.3-13: no false positives: a value the checker cannot type (runtime
/// dictionary keys, mutated variables) is dynamic and reports nothing.
#[test]
fn s3_3_dynamic_fallback_reports_nothing() {
    let a = r##"#helia.meta(title: [Dyn])
#let d = (:)
#for (i, k) in ("a", "b").enumerate() { d.insert(k, i) }
#let key = "a" + ""
#let v = d.at(key)
#(v + 1)
#let x = 1
#(x = "now a string")
#x.len()
"##;
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
}

/// S3.3-14: a dynamic mismatch surfaces as a runtime error with a span;
/// Relab-05: the rest of the entry is still evaluated and the error is a
/// placeholder in the page.
#[test]
fn s3_3_runtime_errors_carry_spans() {
    let a = "#helia.meta(title: [R])\n#let d = (a: 1)\n#let k = \"b\" + \"\"\n#d.at(k)\nSTILL-HERE\n";
    let f = TestProject::new().entry("t-0001", a).build();
    let d = f.check();
    let x = d.expect_at("E-RUNTIME", "error", "t-0001", a, "d.at(k)");
    assert!(x.message.contains("\"b\""), "{x:?}");
    let r = f.build(&[]);
    r.code(1);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    assert!(b.contains("class=\"helia-error\" data-code=\"E-RUNTIME\""), "{b}");
    assert!(html_text(b).contains("STILL-HERE"), "{b}");
}

/// Relab-06: an unknown name is `E-UNKNOWN-NAME`; Relab-07: an infinite loop
/// hits the step budget (`E-STEP-LIMIT`).
#[test]
fn relab_unknown_name_and_step_limit() {
    let a = "#nosuchthing\n";
    let b = "#while true {}\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    let d = f.check();
    d.expect_at("E-UNKNOWN-NAME", "error", "t-0001", a, "nosuchthing");
    d.expect_at("E-STEP-LIMIT", "error", "t-0002", b, "{}");
}

// ================================================================== 3.5 the helia namespace

/// S3.5-01: every member of the `helia` namespace is available without
/// import and has the documented type.
#[test]
fn s3_5_namespace_members_exist() {
    let mut src = String::from("#helia.meta(title: [NS])\n");
    for m in [
        "meta",
        "link",
        "transclude",
        "query",
        "backlinks",
        "extern",
        "capture",
        "widget",
        "asset",
        "embed-pdf",
        "html",
        "kind",
        "cite",
        "references",
        "group",
        "span",
    ] {
        src.push_str(&format!("#assert.eq(type(helia.{m}), function, message: \"{m}\")\n"));
    }
    src.push_str("#assert.eq(type(helia.date.today), function)\n");
    src.push_str("#assert.eq(type(helia.target), str)\n");
    src.push_str("#assert.eq(type(helia.self), dictionary)\n");
    src.push_str("NS-OK\n");
    let f = TestProject::new().entry("t-0001", &src).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(html_text(&f.read("output/t-0001.html")).contains("NS-OK"));
}

/// `forest.*` is the deprecated alias of `helia.*`: the same members, silent
/// outside `--strict` (where it is one `W-DEPRECATED-FOREST` per entry).
#[test]
fn s3_5_forest_is_a_deprecated_alias_of_helia() {
    let mut src = String::from("#forest.meta(title: [Old])\n");
    for m in ["meta", "link", "transclude", "query", "backlinks", "kind", "cite", "group", "span", "link-type"] {
        src.push_str(&format!("#assert.eq(forest.{m}, helia.{m}, message: \"{m}\")\n"));
    }
    src.push_str("#assert.eq(forest.target, helia.target)\n");
    src.push_str("#assert.eq(forest.self.id, helia.self.id)\n");
    src.push_str("#assert.eq(forest.date.today(), helia.date.today())\n");
    src.push_str("ALIAS-OK #forest.link(\"t-0001\")[self]\n");
    let f = TestProject::new().entry("t-0001", &src).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(html_text(&f.read("output/t-0001.html")).contains("ALIAS-OK"));
    let mut project = f.open();
    let r = project.check(true);
    let w: Vec<_> = r.diagnostics.iter().filter(|d| d.diagnostic.code == "W-DEPRECATED-FOREST").collect();
    assert_eq!(w.len(), 1, "{:?}", r.diagnostics);
    assert!(r.failed);
}

/// S3.5-03: `helia.meta(..fields)` declares metadata (title, author, date,
/// tags, visibility, unknown scalar fields as `meta` facts).
#[test]
fn s3_5_meta_declares_metadata() {
    let a = "#helia.meta(title: [Meta], author: \"a\", date: \"2026-01-02\", tags: (\"x\", \"y\"), visibility: \"draft\", custom: 3)\n";
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    let mut project = f.open();
    let _ = project.build(None);
    let facts = entry_facts(&mut project, "t-0001");
    assert!(facts.has("title", &["t-0001", "Meta"]), "{:?}", facts.0);
    assert!(facts.has("author", &["t-0001", "a"]));
    assert!(facts.has("date", &["t-0001", "2026-01-02"]));
    assert!(facts.has("tag", &["t-0001", "x"]) && facts.has("tag", &["t-0001", "y"]));
    assert!(facts.has("visibility", &["t-0001", "draft"]));
    assert!(facts.has("meta", &["t-0001", "custom", "3"]), "{:?}", facts.rel("meta"));
}

/// S3.5-05, Mlanguage-08: `helia.link(id, body?)` links to an entry;
/// without a body the target's title is the link text.
#[test]
fn s3_5_link_to_entry() {
    let a = "#helia.meta(title: [A])\n#helia.link(\"t-0002\") #helia.link(\"t-0002\")[custom] #helia.link(\"t-0002:sec\")\n";
    let b = "#helia.meta(title: [Target])\n= S <sec>\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let x = body(&html);
    assert!(x.contains("<a class=\"helia-entry-link\" href=\"t-0002.html\" data-entry=\"t-0002\">Target</a>"), "{x}");
    assert!(x.contains("<a class=\"helia-entry-link\" href=\"t-0002.html\" data-entry=\"t-0002\">custom</a>"), "{x}");
    assert!(x.contains("href=\"t-0002.html#sec\""), "{x}");
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("link", &["t-0001", "t-0002"]) && facts.has("link-label", &["t-0001", "t-0002", "sec"]));
}

/// S3.5-06: `helia.link(<id:label>)` links to a labelled block of another
/// entry (manual "Links, labels and transclusion").
#[test]
fn s3_5_link_with_label_value() {
    let a = "#helia.meta(title: [A])\n#helia.link(<t-0002:sec>)\n";
    let b = "#helia.meta(title: [Target])\n= S <sec>\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(body(&f.read("output/t-0001.html")).contains("href=\"t-0002.html#sec\""));
}

/// S3.5-07, Mlanguage-10: plain `@id` links to an entry, `@label` to a label
/// in this entry, `@id:label` to a label in another entry, `@key` cites a
/// reference entry.
#[test]
fn s3_5_at_references() {
    let a = "#helia.meta(title: [A])\n= Here <here>\n@t-0002, @here, @t-0002:sec and @knuth84.\n";
    let b = "#helia.meta(title: [Target])\n= S <sec>\n";
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\"]\n"))
        .file("refs/refs.bib", BIB)
        .entry("t-0001", a)
        .entry("t-0002", b)
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let x = body(&html);
    assert!(x.contains("<a class=\"helia-entry-link\" href=\"t-0002.html\" data-entry=\"t-0002\">Target</a>"), "{x}");
    assert!(x.contains("<a class=\"helia-label-ref\" href=\"#here\">"), "{x}");
    assert!(x.contains("href=\"t-0002.html#sec\""), "{x}");
    assert!(x.contains("<cite class=\"helia-cite\" data-entry=\"knuth84\">"), "{x}");
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("link", &["t-0001", "t-0002"]), "{:?}", facts.0);
    assert!(facts.has("link-label", &["t-0001", "t-0002", "sec"]), "{:?}", facts.0);
    assert!(facts.has("cites", &["t-0001", "knuth84"]), "{:?}", facts.0);
}

/// S3.5-07: a label literal used as a value elsewhere in the entry does not
/// turn `@id:label` into a local label reference.
#[test]
fn s3_5_label_literal_value_does_not_shadow_entry_label() {
    let a = "#helia.meta(title: [A])\n#let l = <t-0002:sec>\nSee @t-0002:sec.\n";
    let b = "#helia.meta(title: [Target])\n= S <sec>\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    build_clean(&f);
    assert!(body(&f.read("output/t-0001.html")).contains("href=\"t-0002.html#sec\""));
}

/// S3.5-08, Mlanguage-09: `helia.transclude(id, expanded, numbered, title,
/// level)`: `expanded: false` is collapsed with the title visible; `title:
/// none` hides the title; `numbered: false` drops the number; `level` fixes
/// the heading level.
#[test]
fn s3_5_transclude_options() {
    let a = r##"#helia.meta(title: [Parent])
#helia.transclude("t-0002", expanded: false)
#helia.transclude("t-0002", numbered: false, title: none)
#helia.transclude("t-0002", title: [Custom], level: 4)
"##;
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", "#helia.meta(title: [Child])\nChild body.\n").build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let parts: Vec<&str> = body(&html).split("<section class=\"helia-transclusion\"").skip(1).collect();
    assert_eq!(parts.len(), 3, "{html}");
    // collapsed, title visible
    assert!(parts[0].contains("<details>\n") && !parts[0].contains("<details open>"), "{}", parts[0]);
    assert!(parts[0].contains("<span class=\"helia-title\">Child</span>"), "{}", parts[0]);
    // no title, no number
    assert!(!parts[1].contains("helia-transclusion-title") && !parts[1].contains("helia-number"), "{}", parts[1]);
    assert!(parts[1].contains("Child body."), "{}", parts[1]);
    // custom title, level 4 (h5 under the page's h1-level entry title offset)
    assert!(parts[2].contains("data-depth=\"4\""), "{}", parts[2]);
    assert!(parts[2].contains("<span class=\"helia-title\">Custom</span>"), "{}", parts[2]);
    assert!(parts.iter().all(|p| p.contains("Child body.")));
}

/// S3.5-09: transclusion cycles are build errors.
#[test]
fn s3_5_transclusion_cycle_is_error() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [A])\n#include \"t-0002\"\n")
        .entry("t-0002", "#helia.meta(title: [B])\n#helia.transclude(\"t-0001\")\n")
        .entry("t-0003", "#helia.meta(title: [C])\n#include \"t-0003\"\n")
        .build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    assert!(d.with_code("E-TRANSCLUDE-CYCLE").iter().any(|x| x.entry.as_deref() == Some("t-0001")), "{d:#?}");
    let c = "#helia.meta(title: [C])\n#include \"t-0003\"\n";
    d.expect_at("E-TRANSCLUDE-CYCLE", "error", "t-0003", c, "include \"t-0003\"");
    f.build(&[]).code(1);
}

/// S3.5-09 / T0: the diagnostic of a transclusion cycle across entries
/// carries a span on the transclusion.
#[test]
fn s3_5_transclusion_cycle_has_span() {
    let a = "#helia.meta(title: [A])\n#include \"t-0002\"\n";
    let f =
        TestProject::new().entry("t-0001", a).entry("t-0002", "#helia.meta(title: [B])\n#include \"t-0001\"\n").build();
    let d = f.check();
    d.expect_at("E-TRANSCLUDE-CYCLE", "error", "t-0001", a, "include \"t-0002\"");
}

/// S3.5-10: `helia.query(program, shape?)` returns rows as an array of
/// dictionaries keyed by variable name; S3.5-11: in the first pass it
/// returns no rows (facts come from pass 1, so no link facts result).
#[test]
fn s3_5_query_rows_and_first_pass() {
    let a = r##"#helia.meta(title: [Q])
#let rows = helia.query("?X, ?T -: title ?X ?T, tag ?X \"q\" order by ?X", (X: "entry-ref", T: "content"))
ROWS[#rows.map(r => r.X).join(",")]
KEYS[#rows.map(r => r.keys().join("+")).dedup().join(",")]
#for r in rows [#helia.link(r.X) ]
"##;
    let f = TestProject::new()
        .entry("t-0001", a)
        .entry("t-0002", "#helia.meta(title: [B], tags: (\"q\",))\n")
        .entry("t-0003", "#helia.meta(title: [C], tags: (\"q\",))\n")
        .entry("t-0004", "#helia.meta(title: [D])\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    assert!(t.contains("ROWS[t-0002,t-0003]"), "{t}");
    assert!(t.contains("KEYS[X+T]") || t.contains("KEYS[T+X]"), "{t}");
    // Pass 1 saw no rows: the links built from rows are not facts.
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.rel("link").is_empty(), "{:?}", facts.rel("link"));
}

/// S3.5-12, Mlanguage-12: `helia.backlinks(id?)` gives the sorted IDs of
/// entries linking to (or citing) `id`, default this entry; empty in pass 1.
#[test]
fn s3_5_backlinks() {
    let a = "#helia.meta(title: [A])\nBL[#helia.backlinks().join(\",\")] REF[#helia.backlinks(\"knuth84\").join(\",\")]\n#for b in helia.backlinks() [#helia.link(b) ]\n";
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\"]\n"))
        .file("refs/refs.bib", BIB)
        .entry("t-0001", a)
        .entry("t-0003", "#helia.meta(title: [C])\n@t-0001 and @knuth84\n")
        .entry("t-0002", "#helia.meta(title: [B])\n#helia.link(\"t-0001\")\n")
        .entry("t-0004", "#helia.meta(title: [D])\n#helia.cite(\"knuth84\")\n")
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    assert!(t.contains("BL[t-0002,t-0003]"), "{t}");
    assert!(t.contains("REF[t-0003,t-0004]"), "{t}");
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.rel("link").is_empty(), "pass 1 saw no backlinks: {:?}", facts.rel("link"));
}

/// S3.5-13: `helia.extern(spec)` declares a foreign renderer: a callable
/// value (kind "extern" in the entry's definitions) whose call renders an
/// island.
#[test]
fn s3_5_extern_returns_callable() {
    let a = r##"#helia.meta(title: [E])
#let pic = helia.extern(name: "pic", args: (src: "string"), returns: "svg", run: (command: ("fake-extern", "svg"), stdin: (src) => src))
TYPE[#(type(pic) == function)]

#pic("hello")
"##;
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert!(tight(&html_text(body(&html))).contains("TYPE[true]"));
    assert!(body(&html).contains("<div class=\"helia-island helia-svg\" data-extern=\"pic\">"), "{}", body(&html));
    assert!(html.contains("data-name=\"pic\" data-kind=\"extern\""));
    assert!(f.sidecar_facts("output", "t-0001").has("uses-extern", &["t-0001", "pic"]));
}

/// S3.5-14: `helia.capture(source, path, ..opts)` returns a record with the
/// documented fields and a `code` method.
#[test]
fn s3_5_capture_record_shape() {
    let a = r##"#helia.meta(title: [Cap])
#let c = helia.capture("src", "a.py")
#for k in ("path", "source", "rev", "commit", "hash", "text", "url", "lang", "stale", "start-line", "code") {
  assert(k in c, message: "missing " + k)
}
CAP[#c.path|#c.lang|#c.at("start-line")|#(type(c.text) == str)]
#c.code(lines: (1, 2))
"##;
    let f = TestProject::new().file("src/a.py", "print(1)\nprint(2)\nprint(3)\n").entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert!(tight(&html_text(body(&html))).contains("CAP[a.py|python|1|true]"), "{}", html_text(body(&html)));
    assert!(body(&html).contains("<div class=\"helia-capture\" data-path=\"a.py\""), "{}", body(&html));
    assert!(f.sidecar_facts("output", "t-0001").has("capture", &["t-0001", "src", "a.py"]));
}

/// S3.5-15: `helia.widget(name, props, body?)` mounts a widget (props as
/// JSON, body as fallback) and records `uses-widget`.
#[test]
fn s3_5_widget_mounts() {
    let a = "#helia.meta(title: [W])\n#helia.widget(\"counter\", (start: 1), [fallback])\n";
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert!(
        body(&html).contains("data-widget=\"counter\" data-props=\"{&quot;start&quot;:1}\">fallback<"),
        "{}",
        body(&html)
    );
    assert!(f.sidecar_facts("output", "t-0001").has("uses-widget", &["t-0001", "counter"]));
}

/// S3.5-16 (manual shape): `helia.asset(name)` is a record
/// with `name`, `url`, `hash`, `mime`, `size`; it records `asset-ref`.
#[test]
fn s3_5_asset_record() {
    let a = "#helia.meta(title: [As])\n#let a = helia.asset(\"pic.svg\")\nA[#a.name|#a.mime|#a.size|#a.url|#a.hash]\n";
    let f = TestProject::new().file("assets/pic.svg", SVG).entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    let inner = t.split("A[").nth(1).unwrap().split(']').next().unwrap().to_string();
    let parts: Vec<&str> = inner.split('|').collect();
    assert_eq!(parts[0], "pic.svg");
    assert_eq!(parts[1], "image/svg+xml");
    assert_eq!(parts[2], SVG.len().to_string());
    assert_eq!(parts[4].len(), 64, "hex hash: {inner}");
    assert_eq!(parts[3], format!("assets/{}.svg", parts[4]));
    assert!(f.exists(&format!("output/{}", parts[3])), "asset written");
    assert!(f.sidecar_facts("output", "t-0001").has("asset-ref", &["t-0001", parts[4]]));
}

/// S3.5-17: `helia.embed-pdf(asset, page: none)` embeds a PDF asset as a
/// block.
#[test]
fn s3_5_embed_pdf_block() {
    let a = "#helia.meta(title: [P])\nText #helia.embed-pdf(helia.asset(\"doc.pdf\"), page: 2) more.\n";
    let f = TestProject::new().file("assets/doc.pdf", "%PDF-1.4\n%fake\n").entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    assert!(b.contains("<div class=\"helia-pdf\""), "{b}");
    assert!(!b.contains("<p>Text <div"), "embed-pdf is a block, not inside a paragraph: {b}");
}

/// S3.5-18, S3.5-19, Mlanguage-13: `helia.html(tag, attrs, body)` emits a
/// raw element; it is refused under a profile with `allow-html = false`
/// (E-HTML-DISALLOWED, with a span) and allowed otherwise.
#[test]
fn s3_5_html_escape_hatch_and_profiles() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\nallow-html = false\n\n[profiles.private]\nvisibilities = [\"public\", \"draft\", \"private\"]\noutput = \"output/private\"\nallow-html = true\n"
    );
    let a = "#helia.meta(title: [Html])\n#helia.html(\"aside\", (class: \"note\"), [Block html.])\n";
    let f = TestProject::new().config(&cfg).entry("t-0001", a).build();
    let (r, v) = f.build_json(&["--profile", "private"]);
    r.ok();
    assert_eq!(v["errors"], 0, "{v}");
    assert!(body(&f.read("output/private/t-0001.html")).contains("<aside class=\"note\">Block html.</aside>"));
    let (r, v) = f.build_json(&["--profile", "public"]);
    r.code(1);
    let d = Diags::from_json(&v["diagnostics"]);
    d.expect_at("E-HTML-DISALLOWED", "error", "t-0001", a, "helia.html(\"aside\"");
    assert_eq!(d.errors().len(), 1, "{d:#?}");
    assert!(!f.read("output/public/t-0001.html").contains("<aside"), "refused element is not emitted");
}

/// S3.5-20: with no `allow-html` key a profile allows `helia.html` (manual
/// default `true`), except a profile named `public`, which refuses it unless
/// configured (B-24; the refusal is T16-03b).
#[test]
fn s3_5_html_allowed_by_default() {
    let cfg = format!("{DEFAULT_CONFIG}\n[profiles.web]\nvisibilities = [\"public\"]\noutput = \"output/web\"\n");
    let a = "#helia.meta(title: [Html])\n#helia.html(\"kbd\", (:), [K])\n";
    let f = TestProject::new().config(&cfg).entry("t-0001", a).build();
    f.build(&["--profile", "web"]).ok();
    assert!(f.read("output/web/t-0001.html").contains("<kbd>K</kbd>"));
}

/// S3.5-21: `helia.kind(spec)` declares a kind (a `kind-of` fact, a
/// definition of kind "kind") that entries can apply.
#[test]
fn s3_5_kind_declares_kind() {
    let lib = "#helia.meta(title: [Kinds])\n#let thing = helia.kind(name: \"thing\", fields: (color: (type: \"string\", default: \"red\")))\n";
    let user = "#import \"t-0001\": thing\n#show: thing\n#helia.meta(title: [A thing])\nBody.\n";
    let f = TestProject::new().entry("t-0001", lib).entry("t-0002", user).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(f.sidecar_facts("output", "t-0001").has("kind-of", &["thing", "note"]));
    assert!(f.read("output/t-0001.html").contains("data-name=\"thing\" data-kind=\"kind\""));
    assert!(f.sidecar_facts("output", "t-0002").has("kind", &["t-0002", "thing"]));
}

/// S3.5-22: `helia.cite(key, ..opts)` is a citation (inline element,
/// `cites` fact; a `supplement` is accepted); plain `@key` also cites.
#[test]
fn s3_5_cite() {
    let a = "#helia.meta(title: [C])\nAs #helia.cite(\"knuth84\", supplement: [p. 3]) and @knuth84.\n";
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\"]\n"))
        .file("refs/refs.bib", BIB)
        .entry("t-0001", a)
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    assert_eq!(count(body(&html), "<cite class=\"helia-cite\" data-entry=\"knuth84\">"), 2, "{}", body(&html));
    // The supplement itself is checked by s03_modules.rs::s3_6_06_helia_cite_with_supplement.
    assert!(f.sidecar_facts("output", "t-0001").has("cites", &["t-0001", "knuth84"]));
}

/// S3.5-23: `helia.self` is the current entry's record: `id`, `kind`,
/// `meta`, `title`.
#[test]
fn s3_5_self_record() {
    let a = "#helia.meta(title: [Self Title], author: \"Ann\", custom: \"v\")\nS[#helia.self.id|#helia.self.kind|#helia.self.title|#helia.self.meta.custom|#helia.self.meta.author]\n";
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(body(&f.read("output/t-0001.html")));
    assert!(t.contains("S[t-0001|note|Self Title|v|Ann]"), "{t}");
}

/// S3.5-24: `helia.date.today()` is the build date (`HELIA_TODAY`), a
/// datetime. S3.5-25: an entry that uses it is re-rendered when the date
/// changes, others are not rewritten.
#[test]
fn s3_5_date_today() {
    let a = "#helia.meta(title: [D])\n#assert.eq(type(helia.date.today()), datetime)\nTODAY[#helia.date.today().display()]\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", "#helia.meta(title: [Other])\nStatic.\n").build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(html_text(&f.read("output/t-0001.html")).contains(&format!("TODAY[{TODAY}]")));
    let other = f.read("output/t-0002.html");
    let r = f.helia_env(&["build", "--json"], &[("HELIA_TODAY", "2027-01-15")]);
    r.ok();
    assert!(html_text(&f.read("output/t-0001.html")).contains("TODAY[2027-01-15]"), "re-rendered for the new date");
    assert_eq!(f.read("output/t-0002.html"), other);
}

/// S3.5-26: `helia.target` is `"html"` in an HTML build and `"pdf"` when
/// rendering for PDF.
#[test]
fn s3_5_target() {
    let a = "#helia.meta(title: [T])\n#assert(helia.target == \"pdf\", message: \"TARGET-WAS-\" + helia.target)\n";
    let f = TestProject::new().entry("t-0001", a).build();
    let r = f.build(&[]);
    r.code(1);
    assert!(r.stderr.contains("TARGET-WAS-html"), "{}", r.stderr);
    let out = f.root.join("t.pdf");
    let p = f.helia(&["pdf", "t-0001", "--out", out.as_str()]);
    p.ok();
    assert!(!p.stderr.contains("TARGET-WAS"), "no assertion failure when rendering for pdf: {}", p.stderr);
    assert!(f.read_bytes("t.pdf").starts_with(b"%PDF"));
}

/// S3.5-27, Mlanguage-11: math `$..$` is syntax rendered by the built-in
/// typst-math extern: MathML by default, SVG with class-based coloring
/// (`currentColor`) under `[math] html = "svg"`.
#[test]
fn s3_5_math_is_rendered_svg() {
    let a = "#helia.meta(title: [M])\nInline $x^2$ and block:\n\n$ sum_(i=0)^n i $\n";
    let f = TestProject::new().entry("t-0001", a).build();
    build_clean(&f);
    let b = f.read("output/t-0001.html");
    assert!(b.contains("helia-mathml\"><math><msup>") && b.contains("<math display=\"block\">"), "{b}");
    let f = TestProject::new()
        .config(&format!("{}\n[math]\nhtml = \"svg\"\n", helia_conformance::DEFAULT_CONFIG))
        .entry("t-0001", a)
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    assert!(b.contains("helia-math-inline") && b.contains("<svg"), "{b}");
    assert!(b.contains("currentColor"), "{b}");
    assert!(count(b, "class=\"helia-math") >= 2, "{b}");
}

/// Mlanguage-14: `helia.group(role, body, ..attrs)` renders `<div
/// class="helia-ROLE" data-KEY="VALUE">`; `helia.span` is the inline
/// counterpart.
#[test]
fn mlanguage_group_and_span() {
    let a = "#helia.meta(title: [G])\n#helia.group(\"box\", [Grouped], kind: \"x\")\nSome #helia.span(\"tag\", [spanned], data: \"y\") text.\n";
    let f = TestProject::new().entry("t-0001", a).build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let b = body(&html);
    assert!(b.contains("<div class=\"helia-box\" data-kind=\"x\">Grouped</div>"), "{b}");
    assert!(b.contains("<p>Some <span class=\"helia-tag\" data-data=\"y\">spanned</span> text.</p>"), "{b}");
}

/// Mlanguage-15: `helia.references(style: auto)` is the entry's formatted
/// reference list, and `none` when there is nothing to list.
#[test]
fn mlanguage_references() {
    let a = "#helia.meta(title: [R])\nSee @knuth84.\n#let r = helia.references()\n#r\n";
    let b = "#helia.meta(title: [N])\nIS-NONE[#(helia.references() == none)]\n";
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}bibliography = [\"refs/refs.bib\"]\n"))
        .file("refs/refs.bib", BIB)
        .entry("t-0001", a)
        .entry("t-0002", b)
        .build();
    f.check().assert_clean();
    build_clean(&f);
    let html = f.read("output/t-0001.html");
    let x = body(&html);
    assert!(x.contains("<div class=\"helia-reference\" data-key=\"knuth84\""), "{x}");
    assert!(html_text(x).contains("The TeXbook"), "{x}");
    assert!(tight(&html_text(&f.read("output/t-0002.html"))).contains("IS-NONE[true]"));
}

/// Mlanguage-16: private is infective. A link from an entry some profile
/// publishes to one it does not is `E-VISIBILITY` (in every build), and the
/// published page names neither the target's ID nor its title.
#[test]
fn mlanguage_link_to_unwritten_entry_is_plain_text() {
    let cfg = format!("{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n");
    let src = "#helia.meta(title: [Pub])\nSee @t-0002.\n";
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0001", src)
        .entry("t-0002", "#helia.meta(title: [Secret], visibility: \"private\")\n")
        .build();
    f.check().expect_at("E-VISIBILITY", "error", "t-0001", src, "@t-0002");
    f.build(&["--profile", "public"]).code(1);
    assert!(!f.exists("output/public/t-0002.html"));
    let html = f.read("output/public/t-0001.html");
    let b = body(&html);
    assert!(!b.contains("t-0002") && !b.contains("Secret"), "{b}");
}

/// Relab-11: `set .. if cond` applies the set rule only when `cond` holds.
#[test]
fn relab_conditional_set_rule() {
    let a = "#helia.meta(title: [S])\n#set heading(numbering: \"1.\") if false\n= Plain\n";
    let b = "#helia.meta(title: [S])\n#set heading(numbering: \"1.\") if true\n= Numbered\n";
    let f = TestProject::new().entry("t-0001", a).entry("t-0002", b).build();
    f.check().assert_clean();
    build_clean(&f);
    assert!(!body(&f.read("output/t-0001.html")).contains("helia-number"));
    assert!(body(&f.read("output/t-0002.html")).contains("<span class=\"helia-number\">1.</span> Numbered"));
}

/// Relab-13 (README "Entry record ... also bound to `helia.self`"):
/// `helia.self.meta`
/// includes kind defaults and the resolved visibility.
#[test]
fn relab_self_meta_has_defaults_and_visibility() {
    let lib = "#helia.meta(title: [Kinds])\n#let thing = helia.kind(name: \"thing\", fields: (color: (type: \"string\", default: \"red\")))\n";
    let user = "#import \"t-0001\": thing\n#show: thing\n#helia.meta(title: [A thing])\nC[#helia.self.meta.at(\"color\", default: \"?\")|#helia.self.meta.at(\"visibility\", default: \"?\")]\n";
    let f = TestProject::new().entry("t-0001", lib).entry("t-0002", user).build();
    f.check().assert_clean();
    build_clean(&f);
    let t = html_text(&f.read("output/t-0002.html"));
    assert!(t.contains("C[red|public]"), "{t}");
}
