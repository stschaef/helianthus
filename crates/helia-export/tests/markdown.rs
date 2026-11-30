//! Markdown printer: snapshots of every element, structure checks by
//! parsing the output with pulldown-cmark, math modes, pandoc dialect.

use crate::common;

use common::*;
use helia_core::{Block, Content, EntryId, Inline, Target};
use helia_export::{CiteStyle, Env, ExportOpts, Flavor, MathMode, print_markdown};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

fn md(f: &Fixture, o: &ExportOpts) -> helia_export::Exported {
    let lookup = asset_lookup(f);
    print_markdown(&f.page, &f.id, &f.ctx, o, Env { asset_bytes: Some(&lookup), svg_to_pdf: None })
}

fn parse(s: &str) -> Vec<Event<'_>> {
    let mut o = Options::empty();
    o.insert(Options::ENABLE_TABLES);
    o.insert(Options::ENABLE_FOOTNOTES);
    o.insert(Options::ENABLE_MATH);
    o.insert(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS);
    o.insert(Options::ENABLE_DEFINITION_LIST);
    Parser::new_ext(s, o).collect()
}

fn diag_lines(e: &helia_export::Exported) -> String {
    let mut v: Vec<String> = e.diagnostics.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
    v.sort();
    v.join("\n")
}

fn files_list(e: &helia_export::Exported) -> String {
    e.files.iter().map(|(p, b)| format!("{p} ({} bytes)", b.len())).collect::<Vec<_>>().join("\n")
}

#[test]
fn every_element_gfm() {
    let f = every_element();
    let e = md(&f, &opts());
    insta::assert_snapshot!(e.text);
    insta::assert_snapshot!("every_element_gfm_diagnostics", diag_lines(&e));
    insta::assert_snapshot!("every_element_gfm_files", files_list(&e));
    assert_eq!(e.cited, vec![EntryId::new("knuth84")]);
}

#[test]
fn every_element_pandoc_tex_math() {
    let f = every_element();
    let o = ExportOpts { flavor: Flavor::Pandoc, citations: CiteStyle::Pandoc, math: MathMode::Tex, ..opts() };
    let e = md(&f, &o);
    insta::assert_snapshot!(e.text);
    assert!(e.text.contains("[@knuth84, p. 3]"), "{}", e.text);
    assert!(e.text.contains("bibliography: \"references.bib\""));
    assert!(e.text.contains("$$\n\\sum_{i=1}^n i = \\frac{n(n+1)}{2}\n$$"), "{}", e.text);
    assert!(e.text.contains("$a^2 + b^2 = c^2$"));
    assert!(e.text.contains("Term\n:   its description."), "definition list: {}", e.text);
    assert!(e.text.contains("::: {#refs}"));
}

#[test]
fn typst_math_is_verbatim() {
    let f = every_element();
    let e = md(&f, &opts());
    assert!(e.text.contains("$a^2 + b^2 = c^2$"));
    assert!(e.text.contains("$$\nsum_(i=1)^n i = (n(n+1))/2\n$$"), "{}", e.text);
}

#[test]
fn three_levels_snapshot_and_links() {
    let f = three_levels();
    let e = md(&f, &opts());
    insta::assert_snapshot!(e.text);
    // Headings shift with depth.
    assert!(e.text.contains("\n# <a id=\"entry-lvl-a\"></a>Child A\n"), "{}", e.text);
    assert!(e.text.contains("\n## <a id=\"entry-lvl-b\"></a>Grandchild B\n"));
    assert!(e.text.contains("\n### <a id=\"entry-lvl-c\"></a>Great-grandchild C\n"));
    assert!(e.text.contains("\n#### Heading in C"));
    // Internal link to a transcluded entry, external URL otherwise.
    assert!(e.text.contains("[Grandchild B](#entry-lvl-b)"));
    assert!(e.text.contains("[an outside entry](https://example.net/elsewhere.html)"));
    assert!(e.text.contains("[a labelled section](#lvl-a-sec)"));
    assert!(!e.text.contains("Private text."), "hidden child omitted");
    let d1 = md(&f, &ExportOpts { max_depth: Some(1), ..opts() });
    assert!(d1.text.contains("Child A body text."));
    assert!(!d1.text.contains("Grandchild B body text."));
    assert!(d1.text.contains("https://example.net/lvl-b.html"));
}

#[test]
fn set_mode_links_are_relative() {
    let f = three_levels();
    let set = ["root", "elsewhere"].into_iter().map(EntryId::new).collect();
    let e = md(&f, &ExportOpts { set: Some(set), ..opts() });
    assert!(e.text.contains("[an outside entry](elsewhere.md)"), "{}", e.text);
}

#[test]
fn theorems_gfm_and_pandoc() {
    let f = theorems();
    let e = md(&f, &opts());
    insta::assert_snapshot!(e.text);
    assert!(e.text.contains("# <a id=\"entry-thm-thm\"></a>Theorem. Bounds on pancake flipping"));
    let p = md(&f, &ExportOpts { flavor: Flavor::Pandoc, ..opts() });
    insta::assert_snapshot!("theorems_pandoc", p.text);
    assert!(p.text.contains("::: {#entry-thm-thm .theorem}"), "{}", p.text);
    assert!(p.text.contains("::: {#entry-thm-prf .proof}"));
}

#[test]
fn front_matter_and_header() {
    let f = every_element();
    let mut o = opts();
    o.meta = helia_export::DocMeta {
        title: Some("Every \"element\"".into()),
        authors: vec!["helia".into()],
        date: Some("2026-09-24".into()),
        tags: vec!["fixture".into(), "elements".into()],
        kind: None,
    };
    let e = md(&f, &o);
    assert!(
        e.text.starts_with(
            "---\ntitle: \"Every \\\"element\\\"\"\nauthor:\n  - \"helia\"\ndate: \"2026-09-24\"\ntags:\n  - \"fixture\"\n"
        ),
        "{}",
        e.text
    );
    assert!(!e.text.contains("\n# Every element"), "header omitted with front matter");
    let n = md(&f, &ExportOpts { front_matter: false, ..opts() });
    assert!(n.text.starts_with("# Every element"), "{}", n.text);
}

/// The GFM output parses into the expected structure.
#[test]
fn gfm_structure() {
    let f = every_element();
    let e = md(&f, &opts());
    let ev = parse(&e.text);
    let count = |pred: &dyn Fn(&Event) -> bool| ev.iter().filter(|e| pred(e)).count();
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::MetadataBlock(_)))), 1);
    assert!(count(&|e| matches!(e, Event::Start(Tag::Heading { .. }))) >= 4);
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::Table(_)))), 1);
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::TableCell))), 4);
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::BlockQuote(_)))), 2, "quote + error");
    assert!(count(&|e| matches!(e, Event::Start(Tag::CodeBlock(_)))) >= 4);
    assert_eq!(count(&|e| matches!(e, Event::FootnoteReference(_))), 1);
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::FootnoteDefinition(_)))), 1);
    assert_eq!(count(&|e| matches!(e, Event::InlineMath(_))), 1);
    assert_eq!(count(&|e| matches!(e, Event::DisplayMath(_))), 2, "display math + math island");
    assert_eq!(
        count(&|e| matches!(e, Event::Start(Tag::Emphasis))),
        5,
        "emph, caption, capture, pending, widget placeholder"
    );
    assert!(count(&|e| matches!(e, Event::Start(Tag::Strong))) >= 3);
    assert_eq!(count(&|e| matches!(e, Event::Start(Tag::List(Some(3))))), 1, "enum starting at 3");
    assert!(count(&|e| matches!(e, Event::Start(Tag::Image { .. }))) >= 2);
    assert!(count(&|e| matches!(e, Event::HardBreak)) == 1);
    // Links: typst.app, entry link, label ref.
    let links: Vec<String> = ev
        .iter()
        .filter_map(|e| match e {
            Event::Start(Tag::Link { dest_url, .. }) => Some(dest_url.to_string()),
            _ => None,
        })
        .collect();
    assert!(links.contains(&"https://typst.app".to_string()), "{links:?}");
    assert!(links.contains(&"https://example.net/min-0002.html".to_string()));
    assert!(links.contains(&"#min-0001-intro".to_string()));
    // The escaped paragraph comes back as the same text.
    let text: String = ev
        .iter()
        .skip_while(|e| !matches!(e, Event::Text(t) if t.starts_with("Escapes")))
        .take_while(|e| !matches!(e, Event::End(TagEnd::Paragraph)))
        .filter_map(|e| if let Event::Text(t) = e { Some(t.to_string()) } else { None })
        .collect();
    assert_eq!(text, "Escapes: #, $, *, _, @, <, >, [, ], ~, //, /* and -- and 1. at the start.");
}

#[test]
fn nested_lists_and_items() {
    let page = Content::Block(vec![Block::List {
        marker: None,
        tight: true,
        items: vec![
            Content::Block(vec![
                para("outer"),
                Block::Enum {
                    numbering: None,
                    start: 1,
                    tight: true,
                    items: vec![helia_core::EnumItem { number: None, body: Content::text("inner") }],
                },
            ]),
            Content::Block(vec![para("para one"), para("para two")]),
            Content::Block(vec![Block::Raw { lang: Some("rust".into()), text: "fn main() {}".into() }]),
        ],
    }]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let e =
        print_markdown(&page, &EntryId::new("e"), &ctx, &ExportOpts { front_matter: false, ..opts() }, Env::default());
    assert_eq!(e.text, "- outer\n  1. inner\n- para one\n\n  para two\n- ```rust\n  fn main() {}\n  ```\n");
    let ev = parse(&e.text);
    assert_eq!(ev.iter().filter(|e| matches!(e, Event::Start(Tag::List(_)))).count(), 2);
    assert!(ev.iter().any(|e| matches!(e, Event::Start(Tag::CodeBlock(_)))));
}

#[test]
fn untranslatable_math_falls_back() {
    let page = Content::Block(vec![
        p(vec![t("x "), Inline::Math { src: "#myfunc(1) + 2".into() }]),
        Block::Math { src: "unknownident + 1".into() },
    ]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let o = ExportOpts { math: MathMode::Tex, front_matter: false, ..opts() };
    let e = print_markdown(&page, &EntryId::new("e"), &ctx, &o, Env::default());
    assert!(e.text.contains("`#myfunc(1) + 2`"), "{}", e.text);
    assert!(e.text.contains("```typst\nunknownident + 1\n```"), "{}", e.text);
    assert_eq!(e.diagnostics.iter().filter(|d| d.code == helia_export::codes::W_EXPORT_MATH).count(), 2);
}

#[test]
fn emphasis_edges() {
    let page = Content::Block(vec![p(vec![
        t("a"),
        Inline::Emph(vec![t(" b ")]),
        t("c"),
        Inline::Strong(vec![t("(d)")]),
        t("e"),
        Inline::Emph(vec![]),
    ])]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let e =
        print_markdown(&page, &EntryId::new("e"), &ctx, &ExportOpts { front_matter: false, ..opts() }, Env::default());
    assert_eq!(e.text, "a *b* c<strong>(d)</strong>e\n");
}

#[test]
fn deterministic() {
    let f = every_element();
    assert_eq!(md(&f, &opts()), md(&f, &opts()));
}
