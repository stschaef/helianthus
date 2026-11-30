//! Extraction: select/drop, link rewriting, sanitization, section selection,
//! math modes, remote Forester trees.

use crate::common;

use common::*;
use helia_core::{Block, Content, Inline};
use helia_external::extract::{self, Images};

fn walk_inlines(bs: &[Block], f: &mut dyn FnMut(&Inline)) {
    fn inl(is: &[Inline], f: &mut dyn FnMut(&Inline)) {
        for i in is {
            f(i);
            match i {
                Inline::Emph(b) | Inline::Strong(b) | Inline::Span { body: b, .. } | Inline::Link { body: b, .. } => {
                    inl(b, f)
                }
                _ => {}
            }
        }
    }
    fn content(c: &Content, f: &mut dyn FnMut(&Inline)) {
        match c {
            Content::Block(b) => walk_inlines(b, f),
            Content::Inline(i) => inl(i, f),
        }
    }
    for b in bs {
        match b {
            Block::Paragraph(i) | Block::Heading { body: i, .. } => inl(i, f),
            Block::List { items, .. } => items.iter().for_each(|c| content(c, f)),
            Block::Quote { body, .. } | Block::Group { body, .. } | Block::Figure { body, .. } => content(body, f),
            Block::Table { header, rows, .. } => {
                header.iter().flatten().for_each(|c| content(c, f));
                rows.iter().flatten().for_each(|c| content(c, f));
            }
            _ => {}
        }
    }
}

fn plain(bs: &[Block]) -> String {
    Content::Block(bs.to_vec()).plain_text()
}

fn nlab_page(section: Option<&str>, math: &str) -> extract::Extracted {
    let mut src = nlab();
    src.math = math.into();
    extract::html(
        &src,
        "https://ncatlab.org/nlab/show/adjoint+functor",
        "https://ncatlab.org/nlab/show/adjoint+functor",
        &fixture_str("nlab-adjoint-functor.html"),
        Images::Link,
        section,
    )
    .unwrap()
}

#[test]
fn nlab_select_drop_title() {
    let ex = nlab_page(None, "mathml");
    assert_eq!(ex.title_text, "adjoint functor");
    let text = plain(&ex.blocks);
    // Dropped: sidebar, table of contents, navigation, footer, scripts.
    for gone in ["Concepts", "Contents", "Home Page", "Last revised", "inline script", "Search"] {
        assert!(!text.contains(gone), "`{gone}` should be dropped: {text}");
    }
    assert!(text.contains("Adjunctions are ubiquitous"));
    // Headings shifted: the topmost remote level (h2) becomes level 2.
    let heads: Vec<(u8, String)> = ex
        .blocks
        .iter()
        .flat_map(|b| match b {
            Block::Heading { level, body, .. } => vec![(*level, Content::Inline(body.clone()).plain_text())],
            Block::Group { body: Content::Block(inner), .. } => inner
                .iter()
                .filter_map(|b| match b {
                    Block::Heading { level, body, .. } => Some((*level, Content::Inline(body.clone()).plain_text())),
                    _ => None,
                })
                .collect(),
            _ => vec![],
        })
        .collect();
    assert!(heads.contains(&(2, "Idea".into())), "{heads:?}");
    assert!(heads.contains(&(3, "Examples".into())), "{heads:?}");
    assert_eq!(
        ex.sections.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["Idea", "Definition", "definition", "examples", "references"]
    );
    // Blocks: a simple table becomes a table, code keeps its language, the
    // nLab's definition box keeps its class for the source's CSS.
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Table { columns: 2, header: Some(_), .. })));
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Raw { lang: Some(l), .. } if l == "haskell")));
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Group { role, attrs, .. } if role.as_str() == "ext-div" && attrs.iter().any(|(k, v)| k.as_str() == "class" && v == "num_defn"))));
}

#[test]
fn nlab_links_rewritten_and_sanitized() {
    let ex = nlab_page(None, "mathml");
    let mut source_links = Vec::new();
    let mut links = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| match i {
        Inline::Span { role, attrs, .. } if role.as_str() == "ext-link" => {
            source_links.push(attrs.iter().find(|(k, _)| k.as_str() == "page").unwrap().1.clone())
        }
        Inline::Link { url, .. } => links.push(url.clone()),
        _ => {}
    });
    // Same-source links become source links (page names decoded).
    for p in ["Cat", "adjunction", "functor", "monoid", "Saunders Mac Lane"] {
        assert!(source_links.contains(&p.to_string()), "{p}: {source_links:?}");
    }
    // Relative links are absolute; fragment links point at the remote page.
    assert!(links.contains(&"https://ncatlab.org/nlab/show/functor".to_string()), "{links:?}");
    assert!(links.contains(&"https://en.wikipedia.org/wiki/Adjoint_functors".to_string()));
    assert!(links.contains(&"https://ncatlab.org/nlab/show/adjoint+functor#Definition".to_string()), "{links:?}");
    // javascript: links lose their target; the image became a link.
    assert!(!links.iter().any(|l| l.starts_with("javascript")));
    assert!(plain(&ex.blocks).contains("bad link"));
    assert!(links.contains(&"https://ncatlab.org/nlab/files/adjunction.png".to_string()));
    // Nothing executable survives anywhere, including ext-html payloads.
    let json = serde_json::to_string(&ex.blocks).unwrap();
    for bad in ["<script", "onclick", "javascript:", "onfocus"] {
        assert!(!json.contains(bad), "{bad} in {json}");
    }
}

#[test]
fn math_modes() {
    // mathml: MathML kept as sanitized ext-html with the TeX as fallback.
    let ex = nlab_page(Some("Idea"), "mathml");
    let mut html = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| {
        if let Inline::Span { role, attrs, body } = i
            && role.as_str() == "ext-html"
        {
            html.push((attrs[0].1.clone(), Content::Inline(body.clone()).plain_text()));
        }
    });
    assert!(
        html.iter().any(|(h, fb)| h.contains("<math") && h.contains("<mi>L</mi>") && fb == "L \\dashv R"),
        "{html:?}"
    );
    // tex: TeX annotations become typst math.
    let ex = nlab_page(Some("Idea"), "tex");
    let mut math = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| {
        if let Inline::Math { src } = i {
            math.push(src.to_string());
        }
    });
    assert_eq!(math.len(), 3, "{math:?}");
    assert!(math[1].contains("->") || math[1].contains("→"), "{math:?}");
    // Display math in tex mode is a math block.
    let ex = nlab_page(Some("Definition"), "tex");
    let has_block_math = |bs: &[Block]| {
        fn go(bs: &[Block]) -> bool {
            bs.iter().any(|b| match b {
                Block::Math { .. } => true,
                Block::Group { body: Content::Block(i), .. } => go(i),
                _ => false,
            })
        }
        go(bs)
    };
    assert!(has_block_math(&ex.blocks));
    // keep: TeX text for a client-side renderer.
    let ex = nlab_page(Some("Idea"), "keep");
    let mut tex = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| {
        if let Inline::Span { role, body, .. } = i
            && role.as_str() == "ext-tex"
        {
            tex.push(Content::Inline(body.clone()).plain_text());
        }
    });
    assert!(tex.contains(&"\\(L \\dashv R\\)".to_string()), "{tex:?}");
}

#[test]
fn section_selection() {
    let ex = nlab_page(Some("Definition"), "mathml");
    let text = plain(&ex.blocks);
    assert!(text.starts_with("Definition"), "{text}");
    assert!(text.contains("natural isomorphism"));
    assert!(text.contains("free")); // the Examples subsection (h3) is inside
    assert!(!text.contains("Mac Lane")); // References is a sibling section
    assert!(!text.contains("ubiquitous")); // Idea precedes it
    // By heading text too, case-insensitively; unknown sections are errors.
    assert_eq!(plain(&nlab_page(Some("idea"), "mathml").blocks), plain(&nlab_page(Some("Idea"), "mathml").blocks));
    let err = extract::html(
        &nlab(),
        "https://ncatlab.org/x",
        "https://ncatlab.org/x",
        &fixture_str("nlab-adjoint-functor.html"),
        Images::Link,
        Some("Nope"),
    );
    assert!(err.unwrap_err().contains("no section `Nope`"));
}

#[test]
fn wikipedia_rest_html() {
    let src = wikipedia();
    let url = "https://en.wikipedia.org/api/rest_v1/page/html/Adjoint_functors";
    let page = "https://en.wikipedia.org/wiki/Adjoint_functors";
    let raw = fixture_str("wikipedia-adjoint-functors.html");
    let ex = extract::html(&src, url, page, &raw, Images::Link, None).unwrap();
    assert_eq!(ex.title_text, "Adjoint functors");
    let text = plain(&ex.blocks);
    for gone in ["redirects here", "Relationship between two functors", "[1]", "edit", "Baez"] {
        assert!(!text.contains(gone), "`{gone}` should be dropped: {text}");
    }
    // `<base href="//en.wikipedia.org/wiki/">` resolves `./Functor`.
    let mut pages = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| {
        if let Inline::Span { role, attrs, .. } = i
            && role.as_str() == "ext-link"
        {
            pages.push(attrs.iter().find(|(k, _)| k.as_str() == "page").unwrap().1.clone());
        }
    });
    assert!(pages.contains(&"Category theory".to_string()), "{pages:?}");
    assert!(pages.contains(&"Functor".to_string()));
    // Excerpt: the first paragraph of the lead.
    let exc = plain(&extract::excerpt(&ex.blocks, 1));
    assert!(exc.starts_with("In mathematics, specifically category theory, adjunction"), "{exc}");
    // Display math inside <dl><dd><span> is a block; fallback images gone.
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Group { role, attrs, .. } if role.as_str() == "ext-html" && attrs.iter().any(|(k, v)| k.as_str() == "display" && v == "block"))));
    assert!(!serde_json::to_string(&ex.blocks).unwrap().contains("wikimedia.org/api"));
    // A section inside Parsoid's <section> wrapper.
    let hist = extract::html(&src, url, page, &raw, Images::Hotlink, Some("History")).unwrap();
    let t = plain(&hist.blocks);
    assert!(t.contains("Daniel Kan") && !t.contains("adjoint and adjunct"), "{t}");
    assert!(hist.blocks.iter().any(|b| matches!(b, Block::Figure { caption: Some(_), .. })));
    // Hotlinked image: absolute https URL.
    let mut imgs = Vec::new();
    walk_inlines(&hist.blocks, &mut |i| {
        if let Inline::Image { src: helia_core::ImageSrc::Url(u), .. } = i {
            imgs.push(u.clone());
        }
    });
    assert_eq!(imgs, ["https://upload.wikimedia.org/wikipedia/commons/k/kan.jpg"]);
}

#[test]
fn forester_tree() {
    let src = project_src();
    let ctx = extract::Ctx {
        src: &src,
        base: url::Url::parse("https://project.example/").ok(),
        page_url: "https://project.example/jms-0001/".into(),
        images: Images::Link,
        shift: (1, 2),
    };
    let ex = helia_external::forester::forester(&ctx, &fixture_str("forester-jms-0001.xml")).unwrap();
    assert_eq!(ex.title_text, "Kleisli categories");
    assert!(ex.meta.contains(&("taxon".into(), "Definition".into())));
    assert!(ex.meta.contains(&("date".into(), "2025-03-09".into())));
    assert!(ex.meta.contains(&("authors".into(), "Alice Example".into())));
    // fr:tex -> typst math (inline and display).
    let mut math = Vec::new();
    let mut tree_links = Vec::new();
    let mut ext = Vec::new();
    walk_inlines(&ex.blocks, &mut |i| match i {
        Inline::Math { src } => math.push(src.to_string()),
        Inline::Span { role, attrs, body } if role.as_str() == "ext-link" => {
            if let Some(Inline::Link { url, .. }) = body.first() {
                tree_links.push((attrs.iter().find(|(k, _)| k.as_str() == "page").unwrap().1.clone(), url.clone()));
            }
        }
        Inline::Link { url, .. } => ext.push(url.clone()),
        _ => {}
    });
    assert!(math.contains(&"T".to_string()), "{math:?}");
    assert!(math.iter().any(|m| m.contains("cal(C)")), "{math:?}");
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Math { .. })));
    // Links to other trees resolve to pages of the remote project.
    assert!(tree_links.contains(&("jms-0002".into(), "https://project.example/jms-0002/".into())), "{tree_links:?}");
    assert!(ext.contains(&"https://ncatlab.org/nlab/show/Kleisli+category".to_string()));
    // Inlined subtrees become collapsible groups titled like Forester.
    assert!(ex.blocks.iter().any(|b| matches!(b, Block::Group { role, attrs, .. }
        if role.as_str() == "ext-tree" && attrs.iter().any(|(k, v)| k.as_str() == "summary" && v == "Lemma. Free algebras"))));
    assert_eq!(ex.sections, [("jms-0003".to_string(), "Lemma. Free algebras".to_string())]);
    // Backmatter is not content.
    assert!(!plain(&ex.blocks).contains("Backlinks"));
}

#[test]
fn real_forester_xml_parses() {
    // The converted real project's Forester output (never published; absent
    // on most machines): every tree parses and yields a title.
    let dir = fixtures().join("../forest-real/_forester");
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let src = project_src();
    let ctx = extract::Ctx {
        src: &src,
        base: url::Url::parse("https://x.example/").ok(),
        page_url: String::new(),
        images: Images::Link,
        shift: (1, 2),
    };
    let mut n = 0;
    for e in rd.flatten().take(200) {
        let p = e.path().join("index.xml");
        let Ok(raw) = std::fs::read_to_string(&p) else { continue };
        let ex = helia_external::forester::forester(&ctx, &raw).unwrap_or_else(|err| panic!("{}: {err}", p.display()));
        assert!(!ex.title_text.is_empty() || ex.title.is_none(), "{}", p.display());
        n += 1;
    }
    eprintln!("parsed {n} real Forester trees");
}
