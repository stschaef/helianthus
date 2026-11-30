//! Shared builders and the element corpus for helia-render tests.

use std::sync::Arc;

use helia_core::content::{EnumItem, ImageSrc, TermItem};
use helia_core::*;
use helia_testing::StubRenderCtx;

pub fn t(s: &str) -> Inline {
    Inline::text(s)
}

pub fn p(v: Vec<Inline>) -> Block {
    Block::Paragraph(v)
}

pub fn para(s: &str) -> Block {
    p(vec![t(s)])
}

pub fn h(level: u8, s: &str) -> Block {
    Block::Heading { level, body: vec![t(s)], numbering: None, outlined: true }
}

pub fn hn(level: u8, s: &str) -> Block {
    Block::Heading { level, body: vec![t(s)], numbering: Some("1.1".into()), outlined: true }
}

pub fn blocks(b: Vec<Block>) -> Content {
    Content::Block(b)
}

pub fn tr(id: &str) -> Block {
    Block::Transclude { id: id.into(), opts: TranscludeOpts::default() }
}

pub fn tr_with(id: &str, opts: TranscludeOpts) -> Block {
    Block::Transclude { id: id.into(), opts }
}

pub fn asset(name: &str, mime: &str) -> AssetRecord {
    let hash = Hash::of(name.as_bytes());
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or("bin");
    AssetRecord {
        name: name.into(),
        hash,
        mime: mime.into(),
        size: 3,
        url: format!("/assets/{}.{ext}", &hash.to_hex()[..12]),
    }
}

pub fn spec(name: &str, returns: ReturnType, trusted: bool) -> Arc<ExternSpec> {
    Arc::new(ExternSpec {
        name: name.into(),
        args: vec![("src".into(), ArgType::String)],
        returns,
        run: RunSpec::Command {
            command: vec![name.into()],
            stdout: "svg".into(),
            timeout_secs: 10,
            network: false,
            read_paths: vec![],
            files: Default::default(),
        },
        version: "1".into(),
        trusted,
        concurrency: None,
    })
}

pub fn req(name: &str, returns: ReturnType, trusted: bool, src: &str) -> ExternRequest {
    ExternRequest::new(spec(name, returns, trusted), vec![("src".into(), Value::str(src))], None)
}

/// A render context with a few titles, externs and one hidden entry.
pub fn ctx() -> StubRenderCtx {
    let mut c = StubRenderCtx::default()
        .with_title("target", "Target entry")
        .with_title("ref-knuth", "The Art of Computer Programming")
        .with_title("hidden", "Hidden entry");
    c.hidden.push("hidden".into());
    let math_i = ExternRequest::typst_math("x^2", false);
    let math_d = ExternRequest::typst_math("sum_(i=0)^n i", true);
    let math_err = ExternRequest::typst_math("bad(", false);
    c = c
        .with_extern(
            &math_i,
            Ok(ExternResult::Svg(
                "<svg class=\"typst\" viewBox=\"0 0 10 10\"><path d=\"M0 0\" fill=\"#000000\"/></svg>".into(),
            )),
        )
        .with_extern(
            &math_d,
            Ok(ExternResult::Svg("<svg class=\"typst\" viewBox=\"0 0 30 10\"><path d=\"M0 0L1 1\"/></svg>".into())),
        )
        .with_extern(&math_err, Err("unclosed delimiter".into()));
    for (r, res) in island_results() {
        c = c.with_extern(&r, res);
    }
    c
}

/// Island requests with their results (`None` result = pending, not
/// registered).
pub fn island_results() -> Vec<(ExternRequest, Result<ExternResult, String>)> {
    vec![
        (
            req("tikz", ReturnType::Svg, false, "svg"),
            Ok(ExternResult::Svg("<svg viewBox=\"0 0 5 5\"><circle cx=\"2\" cy=\"2\" r=\"1\"/></svg>".into())),
        ),
        (
            req("mermaid", ReturnType::Html, false, "html"),
            Ok(ExternResult::Html("<div class=\"m\"><b>bold</b></div>".into())),
        ),
        (req("echo", ReturnType::Text, false, "text"), Ok(ExternResult::Text("a < b & c".into()))),
        (
            req("data", ReturnType::Json, false, "json"),
            Ok(ExternResult::Json(Value::dict([
                (Arc::from("k"), Value::Int(1)),
                (Arc::from("v"), Value::array([Value::Bool(true)])),
            ]))),
        ),
        (req("plot", ReturnType::Png, false, "png"), Ok(ExternResult::Png(Arc::from(&b"\x89PNG"[..])))),
        (
            req("render", ReturnType::Asset, false, "asset-img"),
            Ok(ExternResult::Asset(asset("plot.svg", "image/svg+xml"))),
        ),
        (req("render", ReturnType::Asset, false, "asset-file"), Ok(ExternResult::Asset(asset("data.csv", "text/csv")))),
        (req("broken", ReturnType::Svg, false, "err"), Err("exit status 1".into())),
    ]
}

/// One content tree per element, named. Covers every `Block` and `Inline`
/// variant (checked by `corpus_is_total`).
pub fn corpus() -> Vec<(&'static str, Content)> {
    let props = Value::dict([(Arc::from("size"), Value::Int(12)), (Arc::from("label"), Value::str("it's <ok>"))]);
    let mut v: Vec<(&'static str, Content)> = vec![
        ("paragraph", blocks(vec![para("Hello, world & friends <3")])),
        ("heading", blocks(vec![h(1, "Intro"), h(2, "Details"), h(3, "Deep")])),
        ("heading-numbered", blocks(vec![hn(1, "One"), hn(2, "One.one"), hn(1, "Two")])),
        ("heading-labelled", blocks(vec![Block::Labelled { label: "intro".into(), body: Box::new(h(1, "Intro")) }])),
        (
            "list-tight",
            blocks(vec![Block::List {
                marker: None,
                tight: true,
                items: vec![Content::text("a"), blocks(vec![para("b")])],
            }]),
        ),
        (
            "list-loose",
            blocks(vec![Block::List {
                marker: Some("-".into()),
                tight: false,
                items: vec![Content::text("a"), blocks(vec![para("b"), para("c")])],
            }]),
        ),
        (
            "enum",
            blocks(vec![Block::Enum {
                numbering: Some("a)".into()),
                start: 3,
                tight: true,
                items: vec![
                    EnumItem { number: None, body: Content::text("x") },
                    EnumItem { number: Some(7), body: Content::text("y") },
                ],
            }]),
        ),
        (
            "terms",
            blocks(vec![Block::Terms {
                tight: true,
                items: vec![TermItem { term: vec![t("Term")], description: Content::text("Its description.") }],
            }]),
        ),
        ("quote", blocks(vec![Block::Quote { attribution: None, body: Content::text("To be.") }])),
        (
            "quote-attributed",
            blocks(vec![Block::Quote { attribution: Some(vec![t("Hamlet")]), body: blocks(vec![para("To be.")]) }]),
        ),
        ("raw", blocks(vec![Block::Raw { lang: Some("rust".into()), text: "fn main() { 1 < 2 }".into() }])),
        ("raw-nolang", blocks(vec![Block::Raw { lang: None, text: "<b>not bold</b>\n  indented".into() }])),
        ("math-display", blocks(vec![Block::Math { src: "sum_(i=0)^n i".into() }])),
        ("math-pending", blocks(vec![Block::Math { src: "a <b".into() }])),
        (
            "figure",
            blocks(vec![Block::Figure {
                body: blocks(vec![Block::Image {
                    src: ImageSrc::Asset(asset("cat.png", "image/png")),
                    alt: Some("A cat".into()),
                }]),
                caption: Some(vec![t("A cat.")]),
                kind: Some("image".into()),
            }]),
        ),
        (
            "table",
            blocks(vec![Block::Table {
                columns: 2,
                header: Some(vec![Content::text("A"), Content::text("B")]),
                rows: vec![vec![Content::text("1"), blocks(vec![para("2")])]],
            }]),
        ),
        ("transclude-unexpanded", blocks(vec![tr("target")])),
        (
            "transcluded",
            blocks(vec![Block::Transcluded {
                id: "target".into(),
                title: Some(vec![t("Target entry")]),
                expanded: true,
                numbered: true,
                depth: 1,
                body: blocks(vec![para("child body")]),
            }]),
        ),
        (
            "widget",
            blocks(vec![Block::Widget {
                name: "tetris".into(),
                props: props.clone(),
                slot: Some(Content::text("fallback")),
            }]),
        ),
        (
            "html-block",
            blocks(vec![Block::Html {
                tag: "div".into(),
                attrs: vec![
                    ("class".into(), "box".into()),
                    ("onclick".into(), "evil()".into()),
                    ("data-x".into(), "1".into()),
                ],
                body: blocks(vec![para("inside")]),
            }]),
        ),
        ("pdf", blocks(vec![Block::Pdf { asset: asset("paper.pdf", "application/pdf"), page: Some(2) }])),
        (
            "image-block",
            blocks(vec![Block::Image { src: ImageSrc::Url("https://example.org/a.png".into()), alt: None }]),
        ),
        ("footnote-def", blocks(vec![Block::FootnoteDef { number: 1, body: Content::text("A note.") }])),
        (
            "group-header",
            blocks(vec![Block::Group {
                role: "header".into(),
                attrs: vec![
                    ("class".into(), "extra".into()),
                    ("kind".into(), "todo".into()),
                    ("title".into(), "T \"q\"".into()),
                ],
                body: blocks(vec![para("header content")]),
            }]),
        ),
        (
            "group-meta",
            blocks(vec![Block::Group {
                role: "meta".into(),
                attrs: vec![],
                body: Content::text("2026-09-24 · Steven"),
            }]),
        ),
        (
            "sections-nested",
            blocks(vec![
                para("lead"),
                h(1, "One"),
                para("one body"),
                h(2, "One.one"),
                para("deeper"),
                Block::Labelled { label: "two".into(), body: Box::new(h(1, "Two")) },
                para("two body"),
            ]),
        ),
        (
            "group-collapsible-heading",
            blocks(vec![Block::Group {
                role: "references".into(),
                attrs: vec![("collapsible".into(), "true".into())],
                body: blocks(vec![h(1, "References"), para("[1] Knuth.")]),
            }]),
        ),
        (
            "group-collapsible-summary",
            blocks(vec![Block::Group {
                role: "definitions".into(),
                attrs: vec![
                    ("collapsible".into(), "true".into()),
                    ("open".into(), "false".into()),
                    ("summary".into(), "Definitions (2)".into()),
                ],
                body: blocks(vec![para("greet, recipe")]),
            }]),
        ),
        (
            "transcluded-env",
            blocks(vec![Block::Transcluded {
                id: "kleene".into(),
                title: Some(vec![t("Kleene")]),
                expanded: true,
                numbered: true,
                depth: 1,
                body: blocks(vec![Block::Group {
                    role: "env".into(),
                    attrs: vec![("label".into(), "Theorem".into()), ("numbered".into(), "true".into())],
                    body: blocks(vec![para("Regular iff finite.")]),
                }]),
            }]),
        ),
        ("rule", blocks(vec![Block::Rule])),
        ("error-block", blocks(vec![Block::Error { code: "E-RUNTIME".into(), message: "boom <here>".into() }])),
    ];
    // Islands in block position.
    for (i, (r, _)) in island_results().into_iter().enumerate() {
        let name: &'static str = [
            "island-svg",
            "island-html",
            "island-text",
            "island-json",
            "island-png",
            "island-asset-img",
            "island-asset-file",
            "island-error",
        ][i];
        v.push((name, blocks(vec![Block::Island(r)])));
    }
    v.push(("island-pending", blocks(vec![Block::Island(req("slow", ReturnType::Svg, false, "pending"))])));
    // Inlines, each in a paragraph.
    let inl: Vec<(&'static str, Vec<Inline>)> = vec![
        ("text", vec![t("a & b < c > d \"e\"")]),
        ("emph-strong", vec![Inline::Emph(vec![t("em")]), t(" "), Inline::Strong(vec![t("strong")])]),
        (
            "raw-span",
            vec![
                Inline::RawSpan { lang: None, text: "x < y".into() },
                t(" "),
                Inline::RawSpan { lang: Some("py".into()), text: "f()".into() },
            ],
        ),
        ("link", vec![Inline::Link { url: "https://example.org/?a=1&b=2".into(), body: vec![t("example")] }]),
        ("link-empty-body", vec![Inline::Link { url: "/local.html".into(), body: vec![] }]),
        ("link-unsafe", vec![Inline::Link { url: "javascript:alert(1)".into(), body: vec![t("click")] }]),
        ("entry-link", vec![Inline::EntryLink { id: "target".into(), label: None, body: Some(vec![t("see this")]) }]),
        ("entry-link-title", vec![Inline::EntryLink { id: "target".into(), label: Some("sec".into()), body: None }]),
        ("entry-link-untitled", vec![Inline::EntryLink { id: "nobody".into(), label: None, body: None }]),
        ("entry-link-hidden", vec![Inline::EntryLink { id: "hidden".into(), label: None, body: None }]),
        (
            "label-ref",
            vec![
                Inline::LabelRef { label: "intro".into(), supplement: None },
                t(" "),
                Inline::LabelRef { label: "intro".into(), supplement: Some(vec![t("Section 1")]) },
            ],
        ),
        ("cite", vec![Inline::Cite { key: "ref-knuth".into(), supplement: None, rendered: Some("[1, p. 3]".into()) }]),
        (
            "cite-fallback",
            vec![
                Inline::Cite { key: "ref-knuth".into(), supplement: Some(vec![t("ch. 2")]), rendered: None },
                t(" "),
                Inline::Cite { key: "hidden".into(), supplement: None, rendered: None },
            ],
        ),
        ("math-inline", vec![t("Let "), Inline::Math { src: "x^2".into() }, t(".")]),
        ("math-error", vec![Inline::Math { src: "bad(".into() }]),
        ("island-inline", vec![Inline::Island(req("echo", ReturnType::Text, false, "text"))]),
        (
            "widget-inline",
            vec![Inline::Widget { name: "counter".into(), props: Value::None, slot: Some(vec![t("0")]) }],
        ),
        ("footnote-uncollected", vec![t("a"), Inline::Footnote(Content::text("note"))]),
        ("footnote-ref", vec![t("a"), Inline::FootnoteRef(1)]),
        (
            "image-inline",
            vec![Inline::Image { src: ImageSrc::Asset(asset("icon.png", "image/png")), alt: Some("icon".into()) }],
        ),
        (
            "html-inline",
            vec![Inline::Html {
                tag: "abbr".into(),
                attrs: vec![("title".into(), "HyperText".into()), ("style".into(), "x".into())],
                body: vec![t("HTML")],
            }],
        ),
        (
            "span",
            vec![Inline::Span {
                role: "tag".into(),
                attrs: vec![("value".into(), "math".into())],
                body: vec![t("math")],
            }],
        ),
        ("break", vec![t("a"), Inline::Break, t("b")]),
        ("error-inline", vec![Inline::Error { code: "E-TYPE".into(), message: "expected content".into() }]),
    ];
    for (n, is) in inl {
        v.push((n, blocks(vec![p(is)])));
    }
    v
}
