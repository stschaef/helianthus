//! Hand-built content fixtures for helia-pdf tests (helia-elab is developed
//! concurrently, so pages are constructed directly).

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use camino::Utf8PathBuf;
use helia_core::*;
use helia_testing::StubRenderCtx;

pub fn t(s: &str) -> Inline {
    Inline::text(s)
}
pub fn p(v: Vec<Inline>) -> Block {
    Block::Paragraph(v)
}
pub fn para(s: &str) -> Block {
    Block::Paragraph(vec![t(s)])
}
pub fn h(level: u8, s: &str) -> Block {
    Block::Heading { level, body: vec![t(s)], numbering: None, outlined: true }
}
pub fn tr(id: &str) -> Block {
    Block::Transclude { id: id.into(), opts: TranscludeOpts::default() }
}
pub fn labelled(l: &str, b: Block) -> Block {
    Block::Labelled { label: l.into(), body: Box::new(b) }
}
pub fn header(title: &str) -> Block {
    Block::Group {
        role: "header".into(),
        attrs: vec![],
        body: Content::Block(vec![Block::Heading { level: 1, body: vec![t(title)], numbering: None, outlined: false }]),
    }
}

pub fn asset(name: &str, mime: &str) -> (AssetRecord, Vec<u8>) {
    let bytes = std::fs::read(helia_testing::fixture_dir("minimal").join("assets").join(name)).unwrap();
    let hash = Hash::of(&bytes);
    let ext = name.rsplit_once('.').unwrap().1;
    (
        AssetRecord {
            name: name.into(),
            hash,
            mime: mime.into(),
            size: bytes.len() as u64,
            url: format!("/assets/{}.{ext}", hash.to_hex()),
        },
        bytes,
    )
}

pub fn fake_svg_island() -> ExternRequest {
    let spec = Arc::new(ExternSpec {
        name: "fakesvg".into(),
        args: vec![("src".into(), ArgType::String)],
        returns: ReturnType::Svg,
        run: RunSpec::Command {
            command: vec!["fake-extern".into(), "svg".into()],
            stdout: "svg".into(),
            timeout_secs: 10,
            network: false,
            read_paths: vec![],
            files: BTreeMap::new(),
        },
        version: "fake-1".into(),
        trusted: false,
        concurrency: None,
    });
    ExternRequest::new(spec, vec![("src".into(), Value::str("hello"))], Some("hello".into()))
}

pub fn extern_island(name: &str, returns: ReturnType, src: &str) -> ExternRequest {
    let mut s = (*fake_svg_island().spec).clone();
    s.name = name.into();
    s.returns = returns;
    ExternRequest::new(Arc::new(s), vec![("src".into(), Value::str(src))], Some(src.into()))
}

pub const FAKE_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"10\"><rect width=\"20\" height=\"10\" fill=\"#336\"/></svg>";

/// The minimal fixture's elements (min-0001 and min-0004/min-0005 pieces) as
/// one page, plus the context and store bytes it needs.
pub struct Fixture {
    pub page: Content,
    pub id: EntryId,
    pub ctx: StubRenderCtx,
    pub assets: Vec<Vec<u8>>,
}

pub fn every_element() -> Fixture {
    let (diagram, diagram_bytes) = asset("diagram.svg", "image/svg+xml");
    let (tiny, tiny_bytes) = asset("tiny.pdf", "application/pdf");
    let island = fake_svg_island();
    let text_island = extern_island("runner", ReturnType::Text, "print(1)");
    let html_island = extern_island("htmlgen", ReturnType::Html, "x");
    let failed_island = extern_island("broken", ReturnType::Svg, "y");
    let pending_island = extern_island("slow", ReturnType::Svg, "z");
    let typst_island = ExternRequest::new(
        ExternSpec::typst_fragment(),
        vec![("src".into(), Value::str("#rect(width: 1cm, height: 0.5cm)"))],
        None,
    );
    let page = Content::Block(vec![
        header("Every element"),
        labelled("intro", h(1, "Headings and paragraphs")),
        p(vec![
            t("A paragraph with "),
            Inline::Emph(vec![t("emphasis")]),
            t(", "),
            Inline::Strong(vec![t("strong")]),
            t(", "),
            Inline::RawSpan { lang: None, text: "raw span".into() },
            t(", a "),
            Inline::Link { url: "https://typst.app".into(), body: vec![t("link")] },
            t(", an entry link "),
            Inline::EntryLink { id: "min-0002".into(), label: None, body: None },
            t(", a labelled reference "),
            Inline::LabelRef { label: "intro".into(), supplement: None },
            t(", a line break"),
            Inline::Break,
            t("and inline math "),
            Inline::Math { src: "a^2 + b^2 = c^2".into() },
            t(" and a footnote."),
            Inline::Footnote(Content::text("The footnote body.")),
        ]),
        Block::Math { src: "sum_(i=1)^n i = (n(n+1))/2".into() },
        h(2, "Lists"),
        Block::List {
            marker: None,
            tight: true,
            items: vec![
                Content::text("first bullet"),
                Content::Block(vec![
                    para("second bullet"),
                    Block::List { marker: None, tight: true, items: vec![Content::text("nested bullet")] },
                ]),
            ],
        },
        Block::Enum {
            numbering: None,
            start: 1,
            tight: true,
            items: vec![
                EnumItem { number: None, body: Content::text("first enumerated") },
                EnumItem { number: None, body: Content::text("second enumerated") },
            ],
        },
        Block::Enum {
            numbering: Some("a)".into()),
            start: 3,
            tight: false,
            items: vec![EnumItem { number: None, body: Content::text("starts at three") }],
        },
        Block::Terms {
            tight: true,
            items: vec![
                TermItem { term: vec![t("Term")], description: Content::text("its description.") },
                TermItem { term: vec![t("Other")], description: Content::text("another description.") },
            ],
        },
        h(2, "Code and quotes"),
        Block::Raw { lang: Some("python".into()), text: "def hello():\n    return \"world\"".into() },
        Block::Raw { lang: None, text: "    indented ```fences``` inside".into() },
        Block::Quote { attribution: Some(vec![t("Someone")]), body: Content::text("A block quotation.") },
        Block::Figure {
            body: Content::Block(vec![Block::Table {
                columns: 2,
                header: Some(vec![
                    Content::Inline(vec![Inline::Strong(vec![t("A")])]),
                    Content::Inline(vec![Inline::Strong(vec![t("B")])]),
                ]),
                rows: vec![vec![Content::text("1"), Content::text("2")]],
            }]),
            caption: Some(vec![t("A small table.")]),
            kind: Some("table".into()),
        },
        Block::Image { src: ImageSrc::Asset(diagram), alt: Some("A diagram".into()) },
        Block::Html {
            tag: "aside".into(),
            attrs: vec![("class".into(), "note".into())],
            body: Content::text("Raw HTML aside."),
        },
        p(vec![t("Escapes: #, $, *, _, @, <, >, [, ], ~, //, /* and -- and 1. at the start.")]),
        para("- not a list item"),
        h(2, "Islands and widgets"),
        p(vec![t("An island: "), Inline::Island(island.clone())]),
        Block::Island(text_island.clone()),
        Block::Island(html_island.clone()),
        Block::Island(failed_island.clone()),
        Block::Island(pending_island.clone()),
        Block::Island(typst_island),
        Block::Island(ExternRequest::typst_math("x^2", true)),
        Block::Group {
            role: "capture".into(),
            attrs: vec![
                ("path".into(), "hello.py".into()),
                ("rev".into(), "kqxmtrly".into()),
                ("lines".into(), "1-2".into()),
            ],
            body: Content::Block(vec![Block::Raw {
                lang: Some("python".into()),
                text: "def hello():\n    return \"hello\"".into(),
            }]),
        },
        Block::Widget {
            name: "counter".into(),
            props: Value::None,
            slot: Some(Content::text("Counter fallback text.")),
        },
        Block::Widget { name: "tetris".into(), props: Value::None, slot: None },
        h(2, "Citations and embeds"),
        p(vec![
            t("As shown by "),
            Inline::Cite {
                key: "knuth84".into(),
                supplement: Some(vec![t("p. 3")]),
                rendered: Some("[1, p. 3]".into()),
            },
            t(", literate programming works."),
        ]),
        Block::Pdf { asset: tiny, page: Some(1) },
        Block::Rule,
        Block::Error { code: "E-RUNTIME".into(), message: "something failed".into() },
        Block::Group {
            role: "references".into(),
            attrs: vec![],
            body: Content::Block(vec![
                h(2, "References"),
                para("[1] D. E. Knuth, “Literate Programming,” The Computer Journal, 1984."),
            ]),
        },
    ]);
    let ctx = StubRenderCtx::new(Target::Pdf)
        .with_title("min-0001", "Every element")
        .with_title("min-0002", "Pancakes")
        .with_extern(&island, Ok(ExternResult::Svg(FAKE_SVG.into())))
        .with_extern(&text_island, Ok(ExternResult::Text("1\n".into())))
        .with_extern(&html_island, Ok(ExternResult::Html("<div>Generated <b>HTML</b> &amp; more</div>".into())))
        .with_extern(&failed_island, Err("exited with 3".into()));
    Fixture { page, id: "min-0001".into(), ctx, assets: vec![diagram_bytes, tiny_bytes] }
}

/// Root → `lvl-a` → `lvl-b` → `lvl-c`: three levels of transclusion, plus a
/// private child and a link to a non-transcluded entry.
pub fn three_levels() -> Fixture {
    let page = Content::Block(vec![
        header("Three levels"),
        para("Root body text."),
        p(vec![
            t("See "),
            Inline::EntryLink { id: "lvl-b".into(), label: None, body: None },
            t(" (transcluded) and "),
            Inline::EntryLink { id: "elsewhere".into(), label: None, body: Some(vec![t("an outside entry")]) },
            t(" (not transcluded), and "),
            Inline::EntryLink {
                id: "lvl-a".into(),
                label: Some("sec".into()),
                body: Some(vec![t("a labelled section")]),
            },
            t("."),
        ]),
        tr("lvl-a"),
        tr("secret"),
    ]);
    let a = Content::Block(vec![
        para("Child A body text."),
        labelled("sec", h(1, "Section in A")),
        p(vec![t("A footnote in A."), Inline::Footnote(Content::text("Footnote from child A."))]),
        tr("lvl-b"),
    ]);
    let b = Content::Block(vec![para("Grandchild B body text."), tr("lvl-c")]);
    let c = Content::Block(vec![para("Great-grandchild C body text."), h(1, "Heading in C")]);
    let mut ctx = StubRenderCtx::new(Target::Pdf)
        .with_title("root", "Three levels")
        .with_child("lvl-a", "Child A", a)
        .with_child("lvl-b", "Grandchild B", b)
        .with_child("lvl-c", "Great-grandchild C", c)
        .with_child("secret", "Private child", Content::Block(vec![para("Private text.")]))
        .with_title("elsewhere", "Elsewhere");
    ctx.hidden.push("secret".into());
    Fixture { page, id: "root".into(), ctx, assets: vec![] }
}

pub fn store() -> (tempfile::TempDir, helia_store::Store) {
    let t = tempfile::tempdir().unwrap();
    let s = helia_store::Store::open(Utf8PathBuf::from_path_buf(t.path().join("store")).unwrap()).unwrap();
    (t, s)
}

pub fn world() -> &'static helia_extern::TypstWorld {
    static W: std::sync::OnceLock<helia_extern::TypstWorld> = std::sync::OnceLock::new();
    W.get_or_init(|| helia_extern::TypstWorld::new(Default::default()))
}

pub fn opts() -> helia_pdf::PdfOpts {
    helia_pdf::PdfOpts { base_url: Some("https://example.net".into()), ..Default::default() }
}
