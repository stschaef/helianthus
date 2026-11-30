//! Sanitization corpus (T5, T16): hostile HTML and SVG must come out inert
//! under the default policy and pass through only when `trusted`.

use crate::common;

use common::*;
use helia_core::*;
use helia_render::{render_body, sanitize_html, sanitize_svg};

const HOSTILE_HTML: &[&str] = &[
    "<script>alert(1)</script>",
    "<SCRIPT SRC=//evil.example/x.js></SCRIPT>",
    "<img src=x onerror=alert(1)>",
    "<img src=\"javascript:alert(1)\">",
    "<a href=\"javascript:alert(1)\">x</a>",
    "<a href=\"JaVaScRiPt:alert(1)\">x</a>",
    "<a href=\"java\tscript:alert(1)\">x</a>",
    "<a href=\"&#106;avascript:alert(1)\">x</a>",
    "<a href=\"vbscript:msgbox(1)\">x</a>",
    "<a href=\"data:text/html,<script>alert(1)</script>\">x</a>",
    "<div onclick=\"alert(1)\" onmouseover='alert(2)'>x</div>",
    "<body onload=alert(1)>",
    "<svg onload=alert(1)>",
    "<svg><script>alert(1)</script></svg>",
    "<iframe src=\"https://evil.example\"></iframe>",
    "<object data=\"evil.swf\"></object><embed src=\"evil.swf\">",
    "<form action=\"javascript:alert(1)\"><input type=submit></form>",
    "<style>body{background:url(javascript:alert(1))}</style>",
    "<div style=\"background:url(https://evil.example/track.png)\">x</div>",
    "<div style=\"width: expression(alert(1))\">x</div>",
    "<meta http-equiv=\"refresh\" content=\"0;url=javascript:alert(1)\">",
    "<link rel=stylesheet href=\"https://evil.example/x.css\">",
    "<base href=\"https://evil.example/\">",
    "<math><mtext><table><mglyph><style><img src=x onerror=alert(1)>",
    "<noscript><p title=\"</noscript><img src=x onerror=alert(1)>\">",
    "<template><script>alert(1)</script></template>",
    "<details open ontoggle=alert(1)>",
    "<video><source onerror=alert(1)></video>",
    "<!--<img src=x onerror=alert(1)>-->",
    "<a href=\"#\" data-x=\"1\" formaction=\"javascript:alert(1)\">x</a>",
];

const HOSTILE_SVG: &[&str] = &[
    "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"><rect width=\"1\" height=\"1\"/></svg>",
    "<svg><script>alert(1)</script><circle r=\"1\"/></svg>",
    "<svg><script xlink:href=\"https://evil.example/x.js\"/></svg>",
    "<svg><a xlink:href=\"javascript:alert(1)\"><text>x</text></a></svg>",
    "<svg><a href=\"javascript:alert(1)\"><text>x</text></a></svg>",
    "<svg><use href=\"https://evil.example/sprite.svg#icon\"/></svg>",
    "<svg><use xlink:href=\"https://evil.example/sprite.svg#icon\"/></svg>",
    "<svg><image href=\"https://evil.example/track.png\"/></svg>",
    "<svg><image xlink:href=\"javascript:alert(1)\"/></svg>",
    "<svg><foreignObject><iframe src=\"javascript:alert(1)\"></iframe></foreignObject></svg>",
    "<svg><foreignObject><div onclick=\"alert(1)\">x</div></foreignObject></svg>",
    "<svg><style>@import url(https://evil.example/x.css);</style></svg>",
    "<svg><rect style=\"fill:url(https://evil.example/x.svg#g)\"/></svg>",
    "<svg><rect fill=\"url(https://evil.example/x.svg#g)\"/></svg>",
    "<svg><rect filter=\"url('https://evil.example/f.svg#f')\"/></svg>",
    "<svg><animate attributeName=\"href\" to=\"javascript:alert(1)\"/></svg>",
    "<svg><set attributeName=\"onmouseover\" to=\"alert(1)\"/></svg>",
    "<svg><animate onbegin=\"alert(1)\" attributeName=\"x\" dur=\"1s\"/></svg>",
    "<svg><handler type=\"text/javascript\">alert(1)</handler></svg>",
    "<?xml version=\"1.0\"?><!DOCTYPE svg [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><svg><text>&x;</text></svg>",
    "<svg><iframe src=\"javascript:alert(1)\"></iframe></svg>",
    "<svg><g onclick=\"alert(1)\"><path d=\"M0 0\"/></g></svg>",
];

/// Lowercased output with entity-decoded colons, for pattern checks.
fn flat(s: &str) -> String {
    s.to_ascii_lowercase().replace("&#58;", ":").replace("&colon;", ":")
}

fn assert_inert(out: &str, input: &str) {
    let f = flat(out);
    for bad in [
        "<script",
        "javascript:",
        "vbscript:",
        "<iframe",
        "<object",
        "<embed",
        "<form",
        "<style",
        "<meta",
        "<link",
        "<base",
        "foreignobject",
        "evil.example",
        "expression(",
        "<animate",
        "<set",
        "<handler",
        "data:text/html",
        "file:///",
    ] {
        assert!(!f.contains(bad), "{bad:?} survived in {out:?} (input {input:?})");
    }
    // No event-handler attributes: ` on<letters>=` inside a tag.
    let mut rest = f.as_str();
    while let Some(i) = rest.find(" on") {
        let after = &rest[i + 3..];
        let name: String = after.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
        assert!(
            !(after[name.len()..].starts_with('=') && !name.is_empty() && inside_tag(&f, f.len() - rest.len() + i)),
            "event handler on{name} survived in {out:?} (input {input:?})"
        );
        rest = &rest[i + 3..];
    }
}

fn inside_tag(s: &str, pos: usize) -> bool {
    let before = &s[..pos];
    matches!((before.rfind('<'), before.rfind('>')), (Some(lt), gt) if gt.is_none_or(|g| g < lt))
}

#[test]
fn hostile_html_is_inert() {
    for input in HOSTILE_HTML {
        let out = sanitize_html(input);
        assert_inert(&out, input);
    }
}

#[test]
fn hostile_svg_is_inert() {
    for input in HOSTILE_SVG {
        let out = sanitize_svg(input);
        assert_inert(&out, input);
    }
}

#[test]
fn hostile_svg_also_inert_through_html_sanitizer() {
    for input in HOSTILE_SVG {
        assert_inert(&sanitize_html(input), input);
    }
}

#[test]
fn benign_html_survives() {
    let out = sanitize_html(
        "<p class=\"note\" id=\"n1\" data-k=\"v\" aria-label=\"L\">Hi <a href=\"https://example.org/x\">link</a> <a href=\"/rel\">rel</a> <code>c</code></p><table><tr><td colspan=\"2\">x</td></tr></table><details open><summary>S</summary>D</details>",
    );
    for want in [
        "class=\"note\"",
        "id=\"n1\"",
        "data-k=\"v\"",
        "aria-label=\"L\"",
        "href=\"https://example.org/x\"",
        "href=\"/rel\"",
        "<code>c</code>",
        "colspan=\"2\"",
        "<details open=\"\">",
        "<summary>S</summary>",
    ] {
        assert!(out.contains(want), "{want:?} missing from {out}");
    }
}

#[test]
fn benign_svg_survives() {
    let input = "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" viewBox=\"0 0 20 20\" width=\"20pt\" height=\"20pt\"><defs><path id=\"g0-1\" d=\"M0 0L5 5\"/><linearGradient id=\"lg\"><stop offset=\"0\" stop-color=\"red\"/></linearGradient><clipPath id=\"c\"><rect width=\"5\" height=\"5\"/></clipPath></defs><g transform=\"translate(1,2)\" fill=\"url(#lg)\" clip-path=\"url(#c)\"><use xlink:href=\"#g0-1\" x=\"1\" y=\"2\"/><use href=\"#g0-1\"/><text x=\"0\" y=\"10\" font-size=\"4\">T<tspan>s</tspan></text></g><image href=\"data:image/png;base64,iVBORw0KGgo=\" width=\"2\" height=\"2\"/></svg>";
    let out = sanitize_svg(input);
    for want in [
        "viewBox=\"0 0 20 20\"",
        "<linearGradient id=\"lg\">",
        "<clipPath id=\"c\">",
        "xlink:href=\"#g0-1\"",
        "href=\"#g0-1\"",
        "fill=\"url(#lg)\"",
        "clip-path=\"url(#c)\"",
        "<tspan>s</tspan>",
        "data:image/png;base64",
        "transform=\"translate(1,2)\"",
    ] {
        assert!(out.contains(want), "{want:?} missing from {out}");
    }
}

#[test]
fn islands_sanitized_unless_trusted() {
    for input in HOSTILE_SVG {
        let untrusted = req("x", ReturnType::Svg, false, input);
        let trusted = req("x", ReturnType::Svg, true, input);
        let ctx = ctx()
            .with_extern(&untrusted, Ok(ExternResult::Svg((*input).into())))
            .with_extern(&trusted, Ok(ExternResult::Svg((*input).into())));
        let out = render_body(&blocks(vec![Block::Island(untrusted)]), &ctx);
        assert_inert(&out, input);
        let out = render_body(&blocks(vec![Block::Island(trusted)]), &ctx);
        assert!(out.contains(input), "trusted output must pass through verbatim: {out}");
    }
    for input in HOSTILE_HTML {
        let untrusted = req("x", ReturnType::Html, false, input);
        let trusted = req("x", ReturnType::Html, true, input);
        let ctx = ctx()
            .with_extern(&untrusted, Ok(ExternResult::Html((*input).into())))
            .with_extern(&trusted, Ok(ExternResult::Html((*input).into())));
        let out = render_body(&blocks(vec![Block::Island(untrusted)]), &ctx);
        assert_inert(&out, input);
        let out = render_body(&blocks(vec![Block::Island(trusted)]), &ctx);
        assert!(out.contains(input), "trusted output must pass through verbatim: {out}");
    }
}

#[test]
fn helia_html_elements_are_filtered() {
    let ctx = ctx();
    let cases: Vec<Block> = vec![
        Block::Html { tag: "script".into(), attrs: vec![], body: Content::text("alert(1)") },
        Block::Html {
            tag: "iframe".into(),
            attrs: vec![("src".into(), "https://evil.example".into())],
            body: Content::empty(),
        },
        Block::Html {
            tag: "div".into(),
            attrs: vec![
                ("onclick".into(), "alert(1)".into()),
                ("style".into(), "background:url(https://evil.example)".into()),
            ],
            body: Content::text("x"),
        },
        Block::Html {
            tag: "img".into(),
            attrs: vec![("src".into(), "javascript:alert(1)".into()), ("alt".into(), "a".into())],
            body: Content::empty(),
        },
        Block::Html {
            tag: "a".into(),
            attrs: vec![("href".into(), " javascript:alert(1)".into())],
            body: Content::text("x"),
        },
        Block::Html {
            tag: "div".into(),
            attrs: vec![("x\" onload=\"alert(1)".into(), "v".into())],
            body: Content::text("x"),
        },
    ];
    for b in cases {
        let out = render_body(&blocks(vec![b.clone()]), &ctx);
        assert_inert(&out, &format!("{b:?}"));
    }
}

#[test]
fn links_and_images_with_unsafe_urls() {
    let ctx = ctx();
    let c = blocks(vec![
        p(vec![Inline::Link { url: "javascript:alert(1)".into(), body: vec![t("x")] }]),
        Block::Image { src: content::ImageSrc::Url("javascript:alert(1)".into()), alt: Some("a".into()) },
        Block::Group {
            role: "x".into(),
            attrs: vec![("href".into(), "javascript:alert(1)".into())],
            body: Content::text("x"),
        },
    ]);
    assert_inert(&render_body(&c, &ctx), "unsafe urls");
}

#[test]
fn text_is_escaped_everywhere() {
    let ctx = ctx();
    let evil = "<script>alert(1)</script>";
    let c = blocks(vec![
        para(evil),
        h(1, evil),
        Block::Raw { lang: None, text: evil.into() },
        Block::Error { code: evil.into(), message: evil.into() },
        Block::Widget { name: evil.into(), props: Value::str(evil), slot: None },
        Block::Group {
            role: evil.into(),
            attrs: vec![("title".into(), evil.into()), ("k".into(), evil.into())],
            body: Content::text(evil),
        },
        p(vec![
            Inline::EntryLink { id: evil.into(), label: Some(evil.into()), body: None },
            Inline::Cite { key: evil.into(), supplement: None, rendered: None },
        ]),
        p(vec![Inline::Math { src: evil.into() }]),
    ]);
    let out = render_body(&c, &ctx);
    assert!(!out.contains("<script"), "{out}");
}
