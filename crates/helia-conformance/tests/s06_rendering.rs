//! Conformance: rendering, per `docs/manual/rendering.md` and the HTML
//! conventions of `crates/helia-render/README.md` (spot checks; the exhaustive
//! element table is covered by `crates/helia-render/tests/*`).
//! Test IDs: `S6-NN`.

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

/// A kind entry `t-0100` declaring `bare`: a layout that prints only what it
/// is asked to (a target marker and the body, with a `show strong` rule),
/// and a `transcluded` variant with its own marker.
const BARE_KIND: &str = r#"#helia.meta(title: [Bare kind])
#let bare-layout(entry, body) = {
  show strong: it => [STRONG(#it.body)]
  if helia.target == "html" [TARGET-HTML] else [TARGET-PDF]
  body
}
#let bare-tr(entry, body) = [TRANSCLUDED-VARIANT #body]
#let bare = helia.kind(name: "bare", layout: bare-layout, transcluded: bare-tr)
"#;

/// The `<body>` part of a page.
fn body(html: &str) -> &str {
    let i = html.find("<body").unwrap_or(0);
    &html[i..]
}

/// The part of a page from the `<section class="helia-transclusion" data-entry="ID"`
/// to the end.
fn from_transclusion<'a>(html: &'a str, id: &str) -> &'a str {
    let needle = format!("<section class=\"helia-transclusion\" data-entry=\"{id}\"");
    let i = html.find(&needle).unwrap_or_else(|| panic!("no transclusion of {id} in:\n{html}"));
    &html[i..]
}

/// The opening tag of the first element whose text contains `needle`.
fn tag_with<'a>(html: &'a str, needle: &str) -> &'a str {
    let i = html.find(needle).unwrap_or_else(|| panic!("{needle:?} not in:\n{html}"));
    let start = html[..i].rfind('<').unwrap();
    let end = i + html[i..].find('>').unwrap() + 1;
    &html[start..end]
}

// ------------------------------------------------------------------ layouts

/// S6-01, S6-02, S6-03, S6-04: layouts return content, which the backend
/// prints as HTML; a `show` rule in a layout overrides an element's
/// printing; the layout branches on `helia.target` ("html" in a build); and
/// page assembly is the layout's: a layout that asks for nothing gets no
/// header, table of contents, backlinks or related entries.
#[test]
fn s6_01_layout_returns_content_show_rules_target_and_assembly() {
    let f = TestProject::new()
        .entry("t-0100", BARE_KIND)
        .entry(
            "t-0001",
            "#import \"t-0100\": bare\n#show: bare\n#helia.meta(title: [Bare entry], tags: (\"x\",))\n= Head <h>\nSome *bold* text.\n",
        )
        .entry("t-0002", "#helia.meta(title: [Linker], tags: (\"x\",))\nSee @t-0001.\n")
        .entry("t-0003", "#helia.meta(title: [Sibling], tags: (\"x\",))\nApart.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let b = body(&page);
    assert!(b.contains("TARGET-HTML") && !b.contains("TARGET-PDF"), "helia.target is \"html\":\n{b}");
    assert!(b.contains("STRONG(bold)") && !b.contains("<strong>"), "show strong rule applied:\n{b}");
    // Nothing the layout did not ask for: no header/title, toc, backlinks,
    // related, tags, although t-0002 links here and shares a tag.
    for absent in [
        "helia-header",
        "helia-toc",
        "helia-backlinks",
        "helia-related",
        "helia-tags",
        "Bare entry",
        "Linker",
        "Sibling",
    ] {
        assert!(!b.contains(absent), "{absent:?} not asked for by the layout:\n{b}");
    }
    // The base layout (note) does assemble header, backlinks and related.
    let p2 = f.read("output/t-0002.html");
    assert!(p2.contains("helia-header") && p2.contains("helia-related"), "{p2}");
}

/// S6-05, S6-06, Rrender-01: transclusion shifts the child's headings by the
/// parent's depth and numbers transclusions hierarchically; an entry heading
/// of level n prints as `<h{n+1} class="helia-heading">`.
#[test]
fn s6_05_transclusion_shifts_headings_and_numbers() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [P])\n= Top\n#helia.transclude(\"t-0002\")\n#helia.transclude(\"t-0003\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [C])\n= Sub\nChild body.\n#helia.transclude(\"t-0004\")\n")
        .entry("t-0003", "#helia.meta(title: [D])\nSecond.\n")
        .entry("t-0004", "#helia.meta(title: [G])\n= Deep\nGrand body.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    // Own heading: level 1 -> h2.
    assert!(tag_with(&page, "Top</h").starts_with("<h2 class=\"helia-heading\""), "{page}");
    // Child at depth 1: title h2; its level-1 heading shifted to level 2 -> h3.
    let c = from_transclusion(&page, "t-0002");
    assert!(c.contains("data-depth=\"1\""));
    assert!(
        tag_with(c, "<span class=\"helia-number\">1</span>").starts_with("<h2 class=\"helia-transclusion-title\""),
        "{c}"
    );
    assert!(tag_with(&page, "Sub</h").starts_with("<h3 class=\"helia-heading\""), "{page}");
    // Grandchild at depth 2: title h3 numbered 1.1; its heading -> h4.
    let g = from_transclusion(&page, "t-0004");
    assert!(g.contains("data-depth=\"2\""));
    assert!(
        tag_with(g, "<span class=\"helia-number\">1.1</span>").starts_with("<h3 class=\"helia-transclusion-title\""),
        "{g}"
    );
    assert!(tag_with(&page, "Deep</h").starts_with("<h4 class=\"helia-heading\""), "{page}");
    // Second child: number 2.
    let d = from_transclusion(&page, "t-0003");
    assert!(d.contains("<span class=\"helia-number\">2</span>"), "{d}");
}

/// S6-07: the child's own page layout is not applied when transcluded; its
/// kind's `transcluded` variant is used instead.
#[test]
fn s6_07_transcluded_variant_replaces_page_layout() {
    let f = TestProject::new()
        .entry("t-0100", BARE_KIND)
        .entry("t-0001", "#import \"t-0100\": bare\n#show: bare\n#helia.meta(title: [Child])\nChild *text*.\n")
        .entry("t-0002", "#helia.meta(title: [Parent])\n#helia.transclude(\"t-0001\")\n")
        // A child of the base kind: its page header is not repeated.
        .entry("t-0003", "#helia.meta(title: [Plain child])\nPlain body.\n")
        .entry("t-0004", "#helia.meta(title: [Parent 2])\n#helia.transclude(\"t-0003\")\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0002.html");
    let t = from_transclusion(&page, "t-0001");
    assert!(t.contains("TRANSCLUDED-VARIANT"), "transcluded variant applied:\n{t}");
    assert!(!page.contains("TARGET-HTML"), "page layout of the child not applied:\n{page}");
    assert!(!page.contains("STRONG("), "the child's page-layout show rule is not applied:\n{page}");
    let p = f.read("output/t-0004.html");
    let t = from_transclusion(&p, "t-0003");
    assert!(!t.contains("helia-header"), "no page header for a transcluded note:\n{t}");
    assert!(t.contains("Plain body."));
}

/// S6-08, Mrendering-03, Mrendering-04: `expanded: false` renders collapsed
/// (`<details>` without `open`) with the title visible; `title: none` omits
/// the title (no `<details>`); `level:` fixes the heading level;
/// `numbered: false` omits the number.
#[test]
fn s6_08_transclusion_options() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [P])\n\
             #helia.transclude(\"t-0002\", expanded: false)\n\
             #helia.transclude(\"t-0003\", title: none)\n\
             #helia.transclude(\"t-0004\", level: 4, numbered: false)\n\
             #helia.transclude(\"t-0005\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [Collapsed])\nCollapsed body.\n")
        .entry("t-0003", "#helia.meta(title: [Untitled])\nUntitled body.\n")
        .entry("t-0004", "#helia.meta(title: [Levelled])\nLevelled body.\n")
        .entry("t-0005", "#helia.meta(title: [Normal])\nNormal body.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let c = from_transclusion(&page, "t-0002");
    let c = &c[..c.find("</section>").unwrap()];
    assert!(c.contains("<details>") && !c.contains("<details open"), "collapsed:\n{c}");
    assert!(
        c.contains("<summary") && c.contains("<span class=\"helia-title\">Collapsed</span>"),
        "title visible:\n{c}"
    );
    assert!(c.contains("Collapsed body."), "body still present (collapsed, not dropped)");
    let u = from_transclusion(&page, "t-0003");
    let u = &u[..u.find("</section>").unwrap()];
    assert!(!u.contains("<details") && !u.contains("Untitled</span>"), "title: none:\n{u}");
    assert!(u.contains("Untitled body."));
    let l = from_transclusion(&page, "t-0004");
    let l = &l[..l.find("</section>").unwrap()];
    assert!(l.contains("<h5 class=\"helia-transclusion-title\" id=\"t-0004\">"), "level: 4 -> h5:\n{l}");
    assert!(!l.contains("helia-number"), "numbered: false:\n{l}");
    // Unnumbered/untitled transclusions consume no number: after the
    // collapsed one (1), the normal one is 2.
    let n = from_transclusion(&page, "t-0005");
    assert!(n.contains("<span class=\"helia-number\">2</span>"), "{n}");
}

/// Mrendering-14: `#include "id"` is a transclusion.
#[test]
fn mrendering_14_include_is_transclusion() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [P])\n#include \"t-0002\"\n")
        .entry("t-0002", "#helia.meta(title: [C])\nIncluded body.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(from_transclusion(&page, "t-0002").contains("Included body."), "{page}");
    assert!(f.sidecar_facts("output", "t-0001").has("transclude", &["t-0001", "t-0002"]));
}

/// S6-09, Rrender-01: transclusion depth is unlimited; beyond `h6` the title
/// stays `<h6>` with `aria-level`.
#[test]
fn s6_09_transclusion_depth_unlimited() {
    let n = 9;
    let mut tf = TestProject::new();
    for i in 1..=n {
        let next = if i < n { format!("#helia.transclude(\"t-{:04}\")\n", i + 1) } else { String::new() };
        tf = tf.entry(&format!("t-{i:04}"), &format!("#helia.meta(title: [Level {i}])\nBody {i}.\n{next}"));
    }
    let f = tf.build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    for i in 2..=n {
        assert!(page.contains(&format!("Body {i}.")), "depth {} present", i - 1);
    }
    let deep = from_transclusion(&page, &format!("t-{n:04}"));
    assert!(deep.contains(&format!("data-depth=\"{}\"", n - 1)), "{deep}");
    assert!(deep.contains(&format!("<h6 class=\"helia-transclusion-title\" aria-level=\"{n}\"")), "{deep}");
}

/// S6-10, S6-19 (cycle): a transclusion cycle is an error
/// (`E-TRANSCLUDE-CYCLE`) rendered as an error block; the build fails.
#[test]
fn s6_10_transclusion_cycle_is_an_error_block() {
    let a = "#helia.meta(title: [A])\n#helia.transclude(\"t-0002\")\n";
    let f = TestProject::new()
        .entry("t-0001", a)
        .entry("t-0002", "#helia.meta(title: [B])\n#helia.transclude(\"t-0001\")\n")
        .build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    let e = d.expect("E-TRANSCLUDE-CYCLE", "error");
    assert!(e.entry.is_some());
    let b = f.build(&[]);
    b.code(1);
    let page = f.read("output/t-0001.html");
    assert!(page.contains("<div class=\"helia-error\" data-code=\"E-TRANSCLUDE-CYCLE\">"), "{page}");
}

/// Mrendering-05, S6-17: children not written under the current profile are
/// omitted from the parent's page, links to unwritten entries render as their
/// text only (no ID), and the profile writes only the selected visibilities.
/// Publishing such links at all is `E-VISIBILITY` (private is infective).
#[test]
fn mrendering_05_unwritten_children_omitted_and_links_plain() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n\n\
         [profiles.all]\nvisibilities = [\"public\", \"draft\", \"private\"]\noutput = \"output/all\"\n"
    );
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0001", "#helia.meta(title: [P])\nSee @t-0002 and @t-0003.\n#helia.transclude(\"t-0002\")\n#helia.transclude(\"t-0003\")\n")
        .entry("t-0002", "#helia.meta(title: [Secret], visibility: \"private\")\nPRIVATE-BODY\n")
        .entry("t-0003", "#helia.meta(title: [Drafty], visibility: \"draft\")\nDRAFT-BODY\n")
        .build();
    f.build(&["--profile", "public"]).code(1);
    f.build(&["--profile", "all"]).code(1);
    assert_eq!(f.check().with_code("E-VISIBILITY").len(), 4, "two links, two transclusions");
    assert!(f.exists("output/public/t-0001.html"));
    assert!(!f.exists("output/public/t-0002.html") && !f.exists("output/public/t-0003.html"));
    let p = f.read("output/public/t-0001.html");
    for s in ["PRIVATE-BODY", "DRAFT-BODY", "t-0002", "t-0003", "Secret", "Drafty"] {
        assert!(!p.contains(s), "{s:?} leaked under public:\n{p}");
    }
    assert!(
        !p.contains("href=\"t-0002.html\"") && !p.contains("href=\"t-0003.html\""),
        "no links to unwritten pages:\n{p}"
    );
    assert!(p.contains("<span class=\"helia-entry-link helia-unavailable\">"), "plain text:\n{p}");
    let all = f.read("output/all/t-0001.html");
    assert!(all.contains("PRIVATE-BODY") && all.contains("DRAFT-BODY"));
    assert!(all.contains("href=\"t-0002.html\""));
}

/// S6-11, Mrendering-06: the table of contents is derived from `heading` and
/// `transclude`, recursively (a transcluded entry contributes its title and
/// its own headings), and handed to the layout as data (`entry.toc`).
/// Labelled headings are used.
#[test]
fn s6_11_toc_is_data_for_the_layout() {
    let kind = r#"#helia.meta(title: [Toc kind])
#let show-toc(items) = for it in items [TOC(#it.entry|#it.level|#it.title) #show-toc(it.children)]
#let toc-layout(entry, body) = { [TOCSTART ]; show-toc(entry.toc); [ TOCEND]; body }
#let tk = helia.kind(name: "tk", layout: toc-layout)
"#;
    let f = TestProject::new()
        .entry("t-0100", kind)
        .entry(
            "t-0001",
            "#import \"t-0100\": tk\n#show: tk\n#helia.meta(title: [Root])\n= Intro <intro>\nText.\n#helia.transclude(\"t-0002\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [Child])\n= Inner <inner>\nC.\n#helia.transclude(\"t-0003\")\n")
        .entry("t-0003", "#helia.meta(title: [Grand])\nG.\n")
        .build();
    f.build(&[]).ok();
    let text = html_text(&f.read("output/t-0001.html"));
    let toc = &text[text.find("TOCSTART").unwrap()..text.find("TOCEND").unwrap()];
    let want = ["TOC(t-0001|1|Intro)", "TOC(t-0002|1|Child)", "TOC(t-0002|2|Inner)", "TOC(t-0003|2|Grand)"];
    let mut at = 0;
    for w in want {
        let i = toc[at..].find(w).unwrap_or_else(|| panic!("{w:?} missing (in order) from {toc:?}"));
        at += i + w.len();
    }
}

/// S6-12, Mrendering-06: backlinks come from the `backlink` relation
/// (`helia.backlinks(id)`, sorted IDs); showing them is the layout's choice.
#[test]
fn s6_12_backlinks_are_the_layouts_choice() {
    let kind = r#"#helia.meta(title: [BL kind])
#let bl-layout(entry, body) = { for b in helia.backlinks(entry.id) [BL(#b) ]; body }
#let bl = helia.kind(name: "bl", layout: bl-layout)
"#;
    let f = TestProject::new()
        .entry("t-0100", kind)
        .entry("t-0101", BARE_KIND)
        .entry("t-0001", "#import \"t-0100\": bl\n#show: bl\n#helia.meta(title: [Target])\nT.\n")
        .entry("t-0003", "#helia.meta(title: [Z])\nTo @t-0001 and @t-0002.\n")
        .entry("t-0004", "#helia.meta(title: [Y])\nTo @t-0001.\n")
        .entry("t-0002", "#import \"t-0101\": bare\n#show: bare\n#helia.meta(title: [Other])\nO.\n")
        .build();
    f.build(&[]).ok();
    let text = html_text(&f.read("output/t-0001.html"));
    assert!(text.contains("BL(t-0003) BL(t-0004)"), "sorted backlinks: {text}");
    assert!(f.sidecar_facts("output", "t-0003").has("link", &["t-0003", "t-0001"]));
    // The bare layout does not show backlinks although t-0003 links to it.
    let other = f.read("output/t-0002.html");
    assert!(!other.contains("t-0003") && !other.contains("helia-backlinks"), "{other}");
}

/// Mrendering-07: adding a link from A to B re-renders B's page (and A's),
/// nothing else.
#[test]
fn mrendering_07_new_link_rerenders_only_target() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [A])\nA.\n")
        .entry("t-0002", "#helia.meta(title: [B])\nB.\n")
        .entry("t-0003", "#helia.meta(title: [C])\nC.\n")
        .entry("t-0004", "#helia.meta(title: [D])\nD links @t-0003.\n")
        .build();
    let mut fo = f.open();
    let r = fo.build(None);
    assert_eq!(r.errors, 0);
    let _ = events(&fo);
    fo.set_source(&helia_core::EntryId::new("t-0001"), "#helia.meta(title: [A])\nA links @t-0002.\n");
    fo.build(None);
    let evs = events(&fo);
    let rendered = events_of(&evs, "render");
    assert_eq!(rendered, vec!["t-0001".to_string(), "t-0002".to_string()], "{evs:#?}");
}

// ------------------------------------------------------------------ theme

/// S6-13, Mrendering-15: one base CSS file with color custom properties,
/// light values by default, dark values under `prefers-color-scheme` and a
/// `data-theme` override; math and highlighted code are class-based; the
/// runtime script handles the theme toggle and collapsibles.
#[test]
fn s6_13_theme_css_tokens_and_classes() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [M])\nMath $x^2$.\n```rust\nfn main() {}\n```\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(page.contains("<link rel=\"stylesheet\" href=\"helia/theme.css\">"), "{page}");
    let css = f.read("output/helia/theme.css");
    assert!(css.contains(":root") && css.contains("--helia-"), "custom properties");
    assert!(css.contains("@media (prefers-color-scheme: dark)"), "dark via prefers-color-scheme");
    assert!(css.contains("[data-theme=\"dark\"]") && css.contains("[data-theme=\"light\"]"), "data-theme override");
    assert!(css.contains(".helia-math"), "math class styled");
    assert!(css.contains("--hl-") || f.read("output/helia/highlight.css").contains(".hl-"), "highlight classes styled");
    // Class-based math and code in the page.
    assert!(page.contains("class=\"helia-math helia-math-inline"), "{page}");
    assert!(page.contains("class=\"language-rust\"") && page.contains("<span class=\"hl-"), "{page}");
    // No inline colours on highlighted code: classes only.
    let code = &page[page.find("language-rust").unwrap()..];
    let code = &code[..code.find("</code>").unwrap()];
    assert!(!code.contains("style="), "{code}");
    let js = f.read("output/helia/runtime.js");
    assert!(
        !js.contains("helia-theme-toggle") && js.contains("details"),
        "runtime handles collapsibles, and has no theme toggle"
    );
}

/// S6-14: a project overrides tokens in its own CSS file listed in `[theme]
/// css`; it is copied into the output and linked after the base theme.
#[test]
fn s6_14_theme_override_css_after_base() {
    let cfg = format!("{DEFAULT_CONFIG}\n[theme]\ncss = [\"theme/overrides.css\"]\n");
    let f = TestProject::new()
        .config(&cfg)
        .file("theme/overrides.css", ":root { --helia-accent: #7a3e9d; }\n")
        .entry("t-0001", "#helia.meta(title: [A])\nA.\n")
        .build();
    f.build(&[]).ok();
    assert_eq!(f.read("output/theme/overrides.css"), ":root { --helia-accent: #7a3e9d; }\n");
    let page = f.read("output/t-0001.html");
    let base = page.find("href=\"helia/theme.css\"").expect("base theme linked");
    let over = page.find("href=\"theme/overrides.css\"").expect("override linked");
    assert!(base < over, "override after base:\n{page}");
}

// ------------------------------------------------------------------ output

/// S6-15: one HTML file per entry, a JSON sidecar of its facts, global
/// `graph.json` and `facts.json`, assets under `assets/<hash>.<ext>`, widget
/// bundles; no RSS unless configured; URLs `/<id>.html` by default.
#[test]
fn s6_15_output_layout() {
    let svg =
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\"/></svg>";
    let widget_js = "export default function mount(el, props, slot) { el.textContent = 'w'; }\n";
    let f = TestProject::new()
        .file("assets/pic.svg", svg)
        .file("assets/w.js", widget_js)
        .entry("t-0001", "#helia.meta(title: [A])\nSee @t-0002.\n#image(\"pic.svg\", alt: \"pic\")\n")
        .entry(
            "t-0002",
            "#helia.meta(title: [W], widget: \"wid\", source: helia.asset(\"w.js\"))\n#helia.widget(\"wid\", (n: 1), [slot])\n",
        )
        .build();
    f.build(&[]).ok();
    for id in ["t-0001", "t-0002"] {
        assert!(f.exists(&format!("output/{id}.html")), "{id}.html");
        let side = f.read_json(&format!("output/{id}.json"));
        assert_eq!(side["id"], id);
        assert!(f.sidecar_facts("output", id).has("entry", &[id]), "sidecar holds the entry's facts");
    }
    let facts = f.read_json("output/facts.json");
    assert!(facts.to_string().contains("\"t-0001\"") && facts.to_string().contains("\"t-0002\""));
    let graph = f.read_json("output/graph.json");
    assert!(graph["nodes"].as_array().is_some_and(|n| n.iter().any(|n| n["id"] == "t-0001")), "{graph}");
    let files = f.list("output");
    let assets: Vec<&String> = files.iter().filter(|p| p.starts_with("assets/")).collect();
    assert!(
        assets.iter().any(|p| {
            let name = p.trim_start_matches("assets/");
            name.ends_with(".svg") && name.len() == 64 + 4 && name[..64].chars().all(|c| c.is_ascii_hexdigit())
        }),
        "assets/<hash>.svg: {files:?}"
    );
    assert!(files.iter().any(|p| p.starts_with("widgets/wid")), "widget bundle: {files:?}");
    assert!(!files.iter().any(|p| p.ends_with(".xml")), "no RSS by default: {files:?}");
    let page = f.read("output/t-0001.html");
    assert!(page.contains("href=\"t-0002.html\""), "/<id>.html URLs:\n{page}");
}

/// S6-15: pretty URLs (`/<id>/`) and the feeds by configuration: Atom (`feed.xml`), which pages
/// advertise first, and the same entries as JSON Feed (`feed.json`).
#[test]
fn s6_15_pretty_urls_and_feed() {
    let cfg = format!("{DEFAULT_CONFIG}base-url = \"https://ex.org\"\n\n[build]\npretty-urls = true\nfeed = true\n");
    let f = TestProject::new()
        .config(&cfg)
        .entry("t-0001", "#helia.meta(title: [A], date: \"2026-09-01\")\nSee @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [B], date: \"2026-09-02\")\nB.\n")
        .build();
    f.build(&[]).ok();
    assert!(f.exists("output/t-0001/index.html"), "{:?}", f.list("output"));
    let page = f.read("output/t-0001/index.html");
    assert!(page.contains("href=\"/t-0002/\""), "{page}");
    let atom_link = page.find("type=\"application/atom+xml\"").expect("Atom feed advertised");
    let json_link = page.find("type=\"application/feed+json\"").expect("JSON Feed advertised");
    assert!(atom_link < json_link, "Atom first: {page}");
    let atom = f.read("output/feed.xml");
    assert!(atom.starts_with("<?xml") && atom.contains("<feed xmlns=\"http://www.w3.org/2005/Atom\">"), "{atom}");
    assert!(
        atom.contains("<link rel=\"self\" type=\"application/atom+xml\" href=\"https://ex.org/feed.xml\"/>"),
        "{atom}"
    );
    // the same entries, newest first, with escaped HTML content
    let b = atom.find("<id>https://ex.org/t-0002/</id>").expect("B");
    let a = atom.find("<id>https://ex.org/t-0001/</id>").expect("A");
    assert!(b < a, "{atom}");
    assert!(atom.contains("<content type=\"html\">") && atom.contains("&lt;"), "{atom}");
    let feed = f.read_json("output/feed.json");
    let urls: Vec<&str> = feed["items"].as_array().unwrap().iter().filter_map(|i| i["url"].as_str()).collect();
    assert_eq!(urls, ["https://ex.org/t-0002/", "https://ex.org/t-0001/"], "{feed}");
    // Links in item bodies are absolute.
    let body = feed["items"][1]["content_html"].as_str().unwrap();
    assert!(body.contains("href=\"https://ex.org/t-0002/\""), "{body}");
}

/// S6-16: client-side script is limited to what widgets and the theme
/// request: pages without widgets load only the theme runtime (and the site
/// search script); widget pages also load
/// the widget runtime.
#[test]
fn s6_16_widget_scripts_only_where_used() {
    let f = TestProject::new()
        .file("assets/w.js", "export default function mount(el) { el.textContent = 'w'; }\n")
        .entry("t-0001", "#helia.meta(title: [W], widget: \"wid\", source: helia.asset(\"w.js\"))\n#helia.widget(\"wid\", (n: 1), [slot])\n")
        .entry("t-0002", "#helia.meta(title: [Plain])\nNo widgets here.\n")
        .build();
    f.build(&[]).ok();
    let plain = f.read("output/t-0002.html");
    let scripts: Vec<&str> =
        plain.match_indices("<script").map(|(i, _)| &plain[i..i + plain[i..].find('>').unwrap()]).collect();
    assert!(
        scripts.iter().all(|s| !s.contains("src=") || s.contains("helia/runtime.js") || s.contains("helia/search.js")),
        "{scripts:?}"
    );
    assert!(!plain.contains("widgets/"), "no widget scripts:\n{plain}");
    let w = f.read("output/t-0001.html");
    assert!(w.contains("widgets/runtime.js") && w.contains("data-widget=\"wid\""), "{w}");
}

/// S6-17: `visibility` defaults from `[project] default-visibility`.
#[test]
fn s6_17_visibility_default_from_config() {
    let cfg = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"private\"\n\n\
               [profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n";
    let f = TestProject::new()
        .config(cfg)
        .entry("t-0001", "#helia.meta(title: [Default])\nD.\n")
        .entry("t-0002", "#helia.meta(title: [Pub], visibility: \"public\")\nP.\n")
        .build();
    f.build(&["--profile", "public"]).ok();
    assert!(!f.exists("output/public/t-0001.html"), "default private is not public");
    assert!(f.exists("output/public/t-0002.html"));
    let mut fo = f.open();
    assert!(entry_facts(&mut fo, "t-0001").has("visibility", &["t-0001", "private"]));
}

// ------------------------------------------------------------------ diagnostics

/// S6-18: diagnostics carry entry ID, span, severity and a stable code, in a
/// human format and as JSON; `helia check` exits nonzero on errors, zero on
/// warnings alone, and nonzero on warnings with `--strict`.
#[test]
fn s6_18_diagnostic_formats_and_exit_codes() {
    let bad = "#helia.meta(title: [A])\nSee @t-0999.\n";
    let f = TestProject::new().entry("t-0001", bad).build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    let e = d.expect_at("E-DANGLING-LINK", "error", "t-0001", bad, "t-0999");
    assert_eq!(e.path.as_deref(), Some("entries/t-0001.hel"));
    let h = f.helia(&["check"]);
    h.code(1);
    assert!(h.stdout.contains("error[E-DANGLING-LINK]") || h.stderr.contains("error[E-DANGLING-LINK]"), "{h:?}");
    let all = format!("{}{}", h.stdout, h.stderr);
    assert!(all.contains("--> entries/t-0001.hel:2:5 (t-0001)"), "{all}");

    let warn = "#import \"@base/theorem\": theorem\n#helia.meta(title: [W])\nW.\n";
    let f = TestProject::new().entry("t-0001", warn).build();
    let (r, d) = f.check_with(&[]);
    r.code(0);
    d.expect_at("W-UNUSED-IMPORT", "warning", "t-0001", warn, ": theorem");
    let (r, _) = f.check_with(&["--strict"]);
    r.code(1);
}

/// S6-19: dangling links, unresolved labels, unknown kinds, schema
/// violations and transclusion cycles are errors.
#[test]
fn s6_19_error_classification() {
    let dangling = "#helia.meta(title: [A])\nSee @t-0999.\n";
    let label = "#helia.meta(title: [L])\nSee @t-0005:nope.\n";
    let kind = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"k\", extends: \"nope\")\n";
    let schema = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], status: \"bogus\")\n";
    let f = TestProject::new()
        .entry("t-0001", dangling)
        .entry("t-0002", label)
        .entry("t-0003", kind)
        .entry("t-0004", schema)
        .entry("t-0005", "#helia.meta(title: [Target])\n= H <yes>\n")
        .entry("t-0006", "#helia.meta(title: [C1])\n#helia.transclude(\"t-0007\")\n")
        .entry("t-0007", "#helia.meta(title: [C2])\n#helia.transclude(\"t-0006\")\n")
        .build();
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect_at("E-DANGLING-LINK", "error", "t-0001", dangling, "t-0999");
    d.expect_at("E-UNRESOLVED-LABEL", "error", "t-0002", label, "t-0005:nope");
    d.expect_at("E-UNKNOWN-KIND", "error", "t-0003", kind, "helia.kind");
    d.expect_at("E-SCHEMA", "error", "t-0004", schema, "status");
    d.expect("E-TRANSCLUDE-CYCLE", "error");
}

/// S6-20: unknown metadata fields (reported by `--strict`) and unused
/// imports are warnings.
#[test]
fn s6_20_warning_classification() {
    let src = "#import \"@base/theorem\": theorem\n#helia.meta(title: [A], bogus: 3)\nA.\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check_strict();
    d.expect_at("W-UNKNOWN-FIELD", "warning", "t-0001", src, "bogus");
    d.expect_at("W-UNUSED-IMPORT", "warning", "t-0001", src, ": theorem");
    assert!(d.errors().is_empty(), "{d:#?}");
}

/// Mrendering-08: raw HTML under a profile that refuses it is an error
/// (`E-HTML-DISALLOWED`); unsupported constructs are errors (`E-UNSUPPORTED`).
#[test]
fn mrendering_08_html_disallowed_and_unsupported_are_errors() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\nallow-html = false\n"
    );
    let src = "#helia.meta(title: [H])\n#helia.html(\"aside\", (class: \"n\"), [Raw aside.])\n";
    let f = TestProject::new().config(&cfg).entry("t-0001", src).build();
    let (r, v) = f.build_json(&["--profile", "public"]);
    r.code(1);
    let d = Diags::from_json(&v["diagnostics"]);
    d.expect_at("E-HTML-DISALLOWED", "error", "t-0001", src, "helia.html");
    let page = f.read("output/public/t-0001.html");
    assert!(!page.contains("<aside"), "raw HTML not emitted:\n{page}");

    let uns = "#helia.meta(title: [U])\n#place(top)[x]\n";
    let f = TestProject::new().entry("t-0001", uns).build();
    let d = f.check();
    d.expect("E-UNSUPPORTED", "error");
}

/// Mrendering-09: `helia.group`/`helia.span` HTML mapping: `<div
/// class="helia-ROLE">`, semantic roles print as their element, `<span
/// class="helia-ROLE">`; `id`, `title`, `href` pass through, `class` adds
/// classes, other attributes become `data-*`; allowed under every profile.
#[test]
fn mrendering_09_groups_and_spans() {
    let cfg = format!(
        "{DEFAULT_CONFIG}\n[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\nallow-html = false\n"
    );
    let src = "#helia.meta(title: [G])\n\
               #helia.group(\"box\", [hi], id: \"g1\", title: \"T\", href: \"https://x.org\", class: \"extra\", foo: \"bar\")\n\
               #helia.group(\"aside\", [side])\n\
               #helia.group(\"nav\", [navv])\n\
               #helia.span(\"tag\", [automata], tag: \"automata\")\n";
    let f = TestProject::new().config(&cfg).entry("t-0001", src).build();
    let (r, v) = f.build_json(&["--profile", "public"]);
    r.ok();
    assert!(Diags::from_json(&v["diagnostics"]).errors().is_empty());
    let page = f.read("output/public/t-0001.html");
    let g = tag_with(&page, ">hi<");
    let g = &page[page.find(g).unwrap()..];
    let open = &g[..g.find('>').unwrap()];
    for want in
        ["<div ", "class=\"helia-box extra\"", "id=\"g1\"", "title=\"T\"", "href=\"https://x.org\"", "data-foo=\"bar\""]
    {
        assert!(open.contains(want), "{want:?} in {open}");
    }
    assert!(page.contains("<aside class=\"helia-aside\">"), "{page}");
    assert!(page.contains("<nav class=\"helia-nav\">"), "{page}");
    assert!(page.contains("<span class=\"helia-tag\" data-tag=\"automata\">automata</span>"), "{page}");
}

/// Mrendering-10, Mrendering-11: a failed extern is a diagnostic on the
/// calling entry; the page still renders, with an error placeholder
/// (`helia-error`), and the rest of the content.
#[test]
fn mrendering_10_failed_extern_placeholder() {
    let src = "#helia.meta(title: [F])\n\
               #let bad = helia.extern(name: \"bad\", args: (src: \"string\"), returns: \"svg\", run: (command: (\"fake-extern\", \"fail\"), stdin: (src) => src, stdout: \"svg\", timeout: 10, network: false), version: \"1\")\n\
               Before #bad(\"x\") after.\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let (r, v) = f.build_json(&[]);
    r.code(1);
    let d = Diags::from_json(&v["diagnostics"]);
    let e = d.expect("E-EXTERN", "error");
    assert_eq!(e.entry.as_deref(), Some("t-0001"));
    let page = f.read("output/t-0001.html");
    assert!(page.contains("class=\"helia-island helia-error\"") && page.contains("data-extern=\"bad\""), "{page}");
    assert!(html_text(&page).contains("after."), "{page}");
}

/// Mrendering-11: class names: transclusions `helia-transclusion`, math
/// `helia-math`, widget mounts carry `data-widget` and `data-props`.
#[test]
fn mrendering_11_class_names() {
    let f = TestProject::new()
        .file("assets/w.js", "export default function mount(el) {}\n")
        .entry(
            "t-0001",
            "#helia.meta(title: [W], widget: \"wid\", source: helia.asset(\"w.js\"))\n$ a + b $\n#helia.widget(\"wid\", (n: 1), [SLOT])\n#helia.transclude(\"t-0002\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [C])\nC.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(page.contains("class=\"helia-transclusion\""));
    assert!(page.contains("class=\"helia-math helia-math-display"), "{page}");
    assert!(page.contains("data-widget=\"wid\" data-props=\"{&quot;n&quot;:1}\">SLOT<"), "{page}");
}

/// Mrendering-13: theorem-like base kinds put the kind label and number
/// before the title of a transclusion ("Theorem 1.").
#[test]
fn mrendering_13_theorem_label_and_number() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Paper])\n#helia.transclude(\"t-0002\")\n")
        .entry(
            "t-0002",
            "#import \"@base/theorem\": theorem\n#show: theorem\n#helia.meta(title: [Kleene])\nStatement.\n",
        )
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let t = from_transclusion(&page, "t-0002");
    assert!(
        t.contains("<span class=\"helia-env-label\">Theorem 1.</span> <span class=\"helia-title\">Kleene</span>"),
        "{t}"
    );
    assert!(html_text(t).contains("Theorem 1. Kleene"));
}

/// W-EMPTY-QUERY (S6-20): an empty query result in a layout that expects
/// rows is a warning. The code exists in helia-core but nothing emits it, and
/// there is no way for a layout to declare that it expects rows.
#[test]
#[ignore = "NOT IMPLEMENTED: W-EMPTY-QUERY is never emitted (S6-20)"]
fn s6_20_empty_query_warning() {
    let kind = r#"#helia.meta(title: [Q kind])
#let q-layout(entry, body) = { let rows = helia.query("?X -: tag ?X \"nothing-has-this\""); for r in rows [#r.X]; body }
#let qk = helia.kind(name: "qk", layout: q-layout)
"#;
    let f = TestProject::new()
        .entry("t-0100", kind)
        .entry("t-0001", "#import \"t-0100\": qk\n#show: qk\n#helia.meta(title: [A])\nA.\n")
        .build();
    let (_r, v) = f.build_json(&[]);
    Diags::from_json(&v["diagnostics"]).expect("W-EMPTY-QUERY", "warning");
}

// ------------------------------------------------------------------ helia-render README spot checks

/// Rrender-02: inside a transclusion of X, ids and label references are
/// scoped (`id="X:label"`); on the page's own entry they are bare; entry
/// links with a label point at `url#label`.
#[test]
fn rrender_02_label_scoping() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [P])\n= Own <own>\nSee @own and @t-0002:sec.\n#helia.transclude(\"t-0002\")\n",
        )
        .entry("t-0002", "#helia.meta(title: [C])\n= Sec <sec>\nRef @sec.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(page.contains("id=\"own\""), "{page}");
    assert!(page.contains("href=\"#own\""), "{page}");
    assert!(page.contains("id=\"t-0002:sec\"") && page.contains("href=\"#t-0002:sec\""), "{page}");
    assert!(page.contains("href=\"t-0002.html#sec\""), "{page}");
}

/// Rrender-03: footnotes are collected into a footnotes section with
/// back-references.
#[test]
fn rrender_03_footnotes() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [F])\nText#footnote[The note.] more.\n").build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(
        page.contains(
            "<sup class=\"helia-footnote-ref\" id=\"fnref-1\"><a href=\"#fn-1\" role=\"doc-noteref\">1</a></sup>"
        ),
        "{page}"
    );
    assert!(page.contains("<section class=\"helia-footnotes\" aria-label=\"Footnotes\">"), "{page}");
    assert!(page.contains("id=\"fn-1\"") && page.contains("The note."));
}

/// Rrender-04, Rrender-09: raw blocks print as collapsible code blocks with a
/// language · line-count summary; headings form nested collapsible sections.
#[test]
fn rrender_04_code_blocks_and_sections() {
    let f =
        TestProject::new().entry("t-0001", "#helia.meta(title: [C])\n= Intro\n```python\nx = 1\ny = 2\n```\n").build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(
        page.contains("<details class=\"helia-code\" open><summary class=\"helia-code-summary\"><span class=\"helia-code-lang\">python</span> · <span class=\"helia-code-lines\">2 lines</span></summary><pre class=\"helia-raw\"><code class=\"language-python\">"),
        "{page}"
    );
    assert!(page.contains("<section class=\"helia-heading-section\" data-level=\"1\">\n<details open>\n<summary class=\"helia-heading-summary\"><h2 class=\"helia-heading\">Intro</h2>"), "{page}");
}

/// Rrender-05, Rrender-06: text and attributes are escaped; external links
/// get `helia-external`; unsafe URLs render as spans.
#[test]
fn rrender_05_escaping_and_links() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [E])\n1 \\< 2 & \"q\" \\<script\\>.\n#link(\"https://ex.org/?a=1&b=2\")[ext]\n#link(\"javascript:alert(1)\")[bad]\n",
        )
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let b = body(&page);
    assert!(!b.contains("<script>"), "{b}");
    assert!(b.contains("&lt;script&gt;") && b.contains("1 &lt; 2 &amp;"), "{b}");
    assert!(b.contains("<a class=\"helia-link helia-external\" href=\"https://ex.org/?a=1&amp;b=2\""), "{b}");
    assert!(b.contains("<span class=\"helia-link helia-unsafe\">bad</span>") && !b.contains("javascript:"), "{b}");
}

/// Rrender-08: `render_document` emits meta charset, viewport, color-scheme,
/// title, stylesheets, the inline theme-init script, then deferred scripts;
/// `lang` defaults to `en`.
#[test]
fn rrender_08_document_shell_order() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [Shell])\nS.\n").build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    assert!(page.starts_with("<!DOCTYPE html>"), "{page}");
    assert!(page.contains("<html lang=\"en\">"));
    let order = [
        "<meta charset=\"utf-8\">",
        "<meta name=\"viewport\"",
        "<meta name=\"color-scheme\" content=\"light dark\">",
        "<title>Shell</title>",
        "<link rel=\"stylesheet\" href=\"helia/theme.css\">",
        "<script defer src=\"helia/runtime.js\"></script>",
        "</head>",
    ];
    let mut at = 0;
    for o in order {
        let i = page[at..].find(o).unwrap_or_else(|| panic!("{o:?} out of order in:\n{page}"));
        at += i + o.len();
    }
    // No theme toggle, so no pre-paint script restoring a stored theme.
    assert!(!page.contains("helia-theme"), "{page}");
}

/// Rrender-12: output is deterministic: two clean builds are byte-identical.
#[test]
fn rrender_12_deterministic_output() {
    let tf = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [A])\n= H <h>\nMath $x$ and @t-0002.\n#helia.transclude(\"t-0002\")\n")
        .entry("t-0002", "#helia.meta(title: [B])\nB#footnote[n].\n");
    let a = tf.clone().build();
    let b = tf.build();
    a.build(&[]).ok();
    b.build(&[]).ok();
    for p in
        ["output/t-0001.html", "output/t-0002.html", "output/facts.json", "output/graph.json", "output/t-0001.json"]
    {
        assert_eq!(a.read(p), b.read(p), "{p}");
    }
}

/// Rrender-02 / Mrendering-12: `helia.link(<id:label>)` (documented in
/// `docs/manual/language.md` and used by the base TOC with `label(..)`)
/// links to a block of another entry without a type error.
#[test]
fn mrendering_12_helia_link_to_label_typechecks() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [P])\nA #helia.link(<t-0002:sec>) and #helia.link(label(\"t-0002:sec\"))[x].\n",
        )
        .entry("t-0002", "#helia.meta(title: [C])\n= Sec <sec>\n")
        .build();
    f.check().assert_no_errors();
    f.build(&[]).ok();
    assert!(f.read("output/t-0001.html").contains("href=\"t-0002.html#sec\""));
}

/// The base layout's table of contents links in-page: every item is a
/// `#anchor` link (never another page) to an id printed on this page — the
/// page's own labelled headings by label, a transcluded entry by its ID (on
/// its title), a labelled heading inside a transclusion as `entry:label` —
/// and the contents box appears only for entries with enough items.
#[test]
fn toc_links_are_in_page_anchors() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Main])\n= Own <own>\nText.\n#helia.transclude(\"t-0002\", expanded: false)\n",
        )
        .entry("t-0002", "#helia.meta(title: [Kid])\n= Kid part <part>\nKid body.\n#helia.transclude(\"t-0003\")\n")
        .entry("t-0003", "#helia.meta(title: [Grandkid])\nDeep.\n")
        .entry("t-0004", "#helia.meta(title: [Short])\n= Only <only>\nText.\n")
        .build();
    f.build(&[]).ok();
    let page = f.read("output/t-0001.html");
    let toc = &page[page.find("class=\"helia-toc").expect("contents box")..];
    let toc = &toc[..toc.find("</details>").unwrap()];
    let hrefs: Vec<&str> = toc.split("href=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert_eq!(hrefs, ["#own", "#t-0002", "#t-0002:part", "#t-0003"], "{toc}");
    for h in &hrefs {
        let id = format!("id=\"{}\"", &h[1..]);
        assert_eq!(page.matches(&id).count(), 1, "{id} printed once on the page:\n{page}");
    }
    // The transclusion's anchor is on its title, inside the folded <details>.
    assert!(tag_with(&page, "id=\"t-0002\"").starts_with("<h2 class=\"helia-transclusion-title\""), "{page}");
    // The box is folded, and before the body.
    assert!(toc.contains("<details>\n"), "{toc}");
    assert!(page.find("helia-toc").unwrap() < page.find("helia-body").unwrap());
    // One heading: no contents box.
    assert!(!f.read("output/t-0004.html").contains("helia-toc"));
}
