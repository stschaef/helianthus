//! Facts, dependencies, exports, content and the second pass.

use crate::common;

use std::sync::Arc;

use common::*;
use helia_core::*;
use helia_testing::StubHost;

fn facts_text(m: &Module) -> String {
    m.facts.iter().map(|f| format!("{f}\n")).collect()
}

#[test]
fn minimal_facts_snapshot() {
    helia_testing::pin_time();
    let h = minimal_host();
    let mut out = String::new();
    for (id, _, src) in helia_testing::load_fixture("minimal") {
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        out.push_str(&format!("## {id}\n{}", facts_text(&m)));
    }
    helia_testing::assert_snapshot!(out);
}

#[test]
fn minimal_bodies_snapshot() {
    helia_testing::pin_time();
    let h = minimal_host();
    for (id, _, src) in helia_testing::load_fixture("minimal") {
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        helia_testing::insta::with_settings!({ snapshot_suffix => id.as_str().to_string() }, {
            helia_testing::assert_debug_snapshot!(m.body);
        });
    }
}

#[test]
fn markup_bodies_snapshot() {
    let h = StubHost::new().with_info("elab-other", "Other");
    for (id, _, src) in helia_testing::load_fixture("elab/supported") {
        if !id.as_str().starts_with("markup-") {
            continue;
        }
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        helia_testing::insta::with_settings!({ snapshot_suffix => id.as_str().to_string() }, {
            helia_testing::assert_debug_snapshot!(m.body);
        });
    }
}

#[test]
fn facts_are_sorted_and_deduplicated() {
    let h = minimal_host();
    for (id, _, src) in helia_testing::load_fixture("minimal") {
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        let mut sorted = m.facts.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted, m.facts, "{id}");
    }
}

#[test]
fn deps_are_recorded() {
    let h = minimal_host();
    let m = helia_elab::elaborate(&h, &EntryId::new("min-0002"), &fixture_src("minimal", "min-0002"), Pass::Facts);
    let imports: Vec<String> = m.deps.imports.iter().map(|(e, n)| format!("{e}:{n}")).collect();
    assert_eq!(imports, ["min-0003:greet", "min-0003:recipe"]);
    assert!(m.deps.transcludes.contains(&EntryId::new("min-0004")));
    assert!(m.deps.transcludes.contains(&EntryId::new("min-0005")));
    assert_eq!(m.deps.queries.len(), 1);
    assert!(m.deps.queries[0].program.contains("tag ?X \"fixture\""));
    assert!(m.deps.entry_infos.contains(&EntryId::new("knuth84")));

    let m = helia_elab::elaborate(&h, &EntryId::new("min-0004"), &fixture_src("minimal", "min-0004"), Pass::Facts);
    assert_eq!(m.deps.externs.len(), 1);
    assert_eq!(m.deps.externs[0].stdin.as_deref(), Some("hello"));
    assert_eq!(m.deps.captures.len(), 1);

    let m = helia_elab::elaborate(&h, &EntryId::new("min-0001"), &fixture_src("minimal", "min-0001"), Pass::Facts);
    assert!(m.deps.assets.contains("diagram.svg"));
    assert!(m.deps.kinds.contains(&Symbol::new("note")));

    let m = helia_elab::elaborate(&h, &EntryId::new("x"), "#let d = helia.date.today()", Pass::Facts);
    assert!(m.deps.uses_today);
}

#[test]
fn exports_exclude_private_and_imports() {
    let h = minimal_host();
    let m = helia_elab::elaborate(&h, &EntryId::new("min-0003"), &fixture_src("minimal", "min-0003"), Pass::Facts);
    let names: Vec<&str> = m.exports.keys().map(|k| k.as_str()).collect();
    assert_eq!(
        names,
        [
            "fakesvg",
            "fmt-minutes",
            "greet",
            "ingredient-line",
            "ingredient-list",
            "method-of",
            "recipe",
            "recipe-card",
            "recipe-facts",
            "recipe-layout"
        ]
    );
    assert!(!m.exports.contains_key("page-layout"), "imports are not exports");
    let m = helia_elab::elaborate(&h, &EntryId::new("min-0002"), &fixture_src("minimal", "min-0002"), Pass::Facts);
    assert!(!m.exports.contains_key("_rows"), "private");
    assert!(!m.exports.contains_key("greet"));
}

#[test]
fn second_pass_applies_layout_and_renders_citations() {
    helia_testing::pin_time();
    let mut h = minimal_host();
    h = h.with_query(
        "?X -: tag ?X \"fixture\"\norder by ?X",
        Rows {
            columns: vec![Symbol::new("X")],
            rows: vec![vec![Term::Entry(EntryId::new("min-0001"))], vec![Term::Entry(EntryId::new("min-0002"))]],
        },
    );
    let src = fixture_src("minimal", "min-0002");
    let m = helia_elab::elaborate(&h, &EntryId::new("min-0002"), &src, Pass::Render { target: Target::Html });
    assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    let page = m.page.clone().expect("page");
    let Content::Block(blocks) = &page else { panic!("page is block content") };
    // The recipe layout builds on the base page layout.
    assert!(matches!(&blocks[0], Block::Group { role, .. } if role.as_str() == "page"), "{blocks:#?}");
    let text = page.plain_text();
    for want in ["Pancakes", "Prep 10 min", "Total 30 min", "Serves 4", "Ingredients", "200 g flour", "Method"] {
        assert!(text.contains(want), "{want:?} in {text:?}");
    }
    // The transcluded layout is the recipe card: method only, no notes.
    let card = m.transcluded.clone().expect("transcluded").plain_text();
    assert!(card.contains("Whisk the flour") && card.contains("200 g flour"), "{card}");
    assert!(!card.contains("Notes") && !card.contains("hungry reader"), "{card}");
    // Query results render as a list of links.
    let mut links = Vec::new();
    helia_elab_visit(&m.body, &mut |i| {
        if let Inline::EntryLink { id, .. } = i {
            links.push(id.to_string())
        }
    });
    assert!(
        links.contains(&"min-0002".to_string()) && links.iter().filter(|l| *l == "min-0001").count() == 2,
        "{links:?}"
    );
    // Citation labels are filled in.
    let mut rendered = Vec::new();
    helia_elab_visit(&m.body, &mut |i| {
        if let Inline::Cite { rendered: r, .. } = i {
            rendered.push(r.clone())
        }
    });
    assert_eq!(rendered, [Some("[1]".to_string())]);
    // Pass 1 stubs the query (the body's, plus the layout's queries, ran in
    // pass 2 only): Context's two (transcluding parents, unlisted), unlisted,
    // backlinks, and Related's five (links both ways, cites, backlinks,
    // related, shared tags); `newest-first` queries one date per listed
    // entry, and these lists are empty.
    assert_eq!(helia_testing::Calls::get(&h.calls.query), 11);
    let m1 = helia_elab::elaborate(&h, &EntryId::new("min-0002"), &src, Pass::Facts);
    assert!(m1.page.is_none() && m1.transcluded.is_none());
    assert_eq!(helia_testing::Calls::get(&h.calls.query), 11);
}

fn helia_elab_visit(c: &Content, f: &mut dyn FnMut(&Inline)) {
    let mut c = c.clone();
    use helia_core::content::Walk;
    c.walk_inlines(&mut |i| f(i));
}

#[test]
fn entry_record_and_transcluded_layout() {
    let h = StubHost::new();
    let src = r#"
#let layout(entry, body) = helia.group("page", [#entry.id #entry.kind #entry.meta.level #entry.title] + body)
#let small(entry, body) = helia.group("small", body)
#let k = helia.kind(name: "k", fields: (level: (type: "number", default: 3)), layout: layout, transcluded: small, pdf: (layout: (e, b) => helia.group("pdf", b)))
#show: k
#helia.meta(title: [My title])
Body text.
"#;
    let m = helia_elab::elaborate(&h, &EntryId::new("e1"), src, Pass::Render { target: Target::Html });
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    let page = m.page.unwrap();
    assert_eq!(page.plain_text(), "e1 k 3 My title\n\nBody text.");
    assert!(
        matches!(&page, Content::Block(b) if matches!(&b[0], Block::Group { role, .. } if role.as_str() == "page"))
    );
    let tr = m.transcluded.unwrap();
    assert!(matches!(&tr, Content::Block(b) if matches!(&b[0], Block::Group { role, .. } if role.as_str() == "small")));
    assert_eq!(m.meta.get("level"), Some(&Value::Int(3)));
    let m = helia_elab::elaborate(&h, &EntryId::new("e1"), src, Pass::Render { target: Target::Pdf });
    assert!(
        matches!(&m.page.unwrap(), Content::Block(b) if matches!(&b[0], Block::Group { role, .. } if role.as_str() == "pdf"))
    );
}

#[test]
fn default_visibility_fills_meta() {
    let mut h = StubHost::new();
    h.settings.insert("default-visibility".into(), Value::str("draft"));
    let m = elab1(&h, "#helia.meta(title: [x])");
    assert_eq!(m.meta.get("visibility"), Some(&Value::str("draft")));
    assert!(m.facts.contains(&Fact::new("visibility", [Term::Entry(EntryId::new("test")), Term::str("draft")])));
    let m = elab1(&h, "#helia.meta(title: [x], visibility: \"public\")");
    assert_eq!(m.meta.get("visibility"), Some(&Value::str("public")));
}

#[test]
fn references_list_in_second_pass() {
    let h = StubHost::new();
    let mut h = h;
    h.infos.insert(
        EntryId::new("k1"),
        EntryInfo { id: EntryId::new("k1"), kind: Some(Symbol::new("reference")), ..Default::default() },
    );
    let src = "See @k1.\n\n#helia.references()";
    let m = elab2(&h, src);
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    let Content::Block(b) = &m.body else { panic!() };
    let refs = b.iter().find_map(|x| match x {
        Block::Group { role, body, .. } if role.as_str() == "references" => Some(body.clone()),
        _ => None,
    });
    let Some(Content::Block(items)) = refs else { panic!("no references group: {b:#?}") };
    assert!(
        matches!(&items[0], Block::Group { role, attrs, .. } if role.as_str() == "reference" && attrs.contains(&(Symbol::new("label"), "[1]".into())))
    );
    let m1 = elab1(&h, src);
    assert!(m1.body.plain_text().starts_with("See"));
}

#[test]
fn islands_widgets_and_promotion() {
    let h = StubHost::new();
    let src = "#let e = helia.extern(name: \"e\", args: (s: \"string\"), run: (command: \"x\"))\n#e(\"alone\")\n\nInline #e(\"here\") island.\n\n#helia.widget(\"w\", (a: 1))";
    let m = elab1(&h, src);
    let Content::Block(b) = &m.body else { panic!() };
    assert!(matches!(&b[0], Block::Island(r) if r.arg("s") == Some(&Value::str("alone"))));
    assert!(matches!(&b[1], Block::Paragraph(p) if matches!(p[1], Inline::Island(_))));
    assert!(matches!(&b[2], Block::Widget { .. }));
    assert!(m.facts.iter().any(|f| f.relation.as_str() == "uses-extern"));
}

#[test]
fn heading_label_facts() {
    let m = elab1(&StubHost::new(), "= Intro <intro>\n== Plain\nText <para>");
    let facts = facts_text(&m);
    assert!(facts.contains("heading test <intro> 1 [Intro]"), "{facts}");
    assert!(facts.contains("heading test \"\" 2 [Plain]"), "{facts}");
    assert!(facts.contains("label test <para>"), "{facts}");
    assert_eq!(facts.matches("heading test").count(), 2);
}

#[test]
fn links_and_label_refs() {
    let h = StubHost::new().with_info("other", "Other");
    let m = elab1(&h, "= Sec <sec>\n@sec @other @other:lbl #helia.link(\"other\")[x]");
    let f = facts_text(&m);
    assert!(f.contains("link test other"));
    assert!(f.contains("link-label test other <lbl>"));
    assert!(!f.contains("link test sec"));
}

#[test]
fn kind_relation_facts() {
    let src = "#let k = helia.kind(name: \"todo2\", fields: (status: (enum: (\"a\", \"b\"), default: \"a\"), due: (type: \"date\", optional: true), who: (type: \"list\", of: \"string\", optional: true)), relations: (todo2: (\"status\", \"due\"), assigned: (\"who\",)))\n#show: k\n#helia.meta(who: (\"x\", \"y\"))";
    let m = elab1(&StubHost::new(), src);
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    let f = facts_text(&m);
    assert!(f.contains("todo2 test \"a\" \"\""), "{f}");
    assert!(f.contains("assigned test \"x\"") && f.contains("assigned test \"y\""), "{f}");
    assert!(f.contains("kind test \"todo2\""));
    assert!(f.contains("kind-of \"todo2\" \"note\""));
}

#[test]
fn call_func_applies_layouts() {
    let h = minimal_host();
    let card = h.imports.get(&(EntryId::new("min-0003"), Symbol::new("recipe-card"))).cloned().unwrap();
    let ingredient =
        |q: &str, i: &str| Value::dict([(Arc::from("qty"), Value::str(q)), (Arc::from("item"), Value::str(i))]);
    let entry = Value::record([
        (Symbol::new("id"), Value::str("r")),
        (Symbol::new("kind"), Value::str("recipe")),
        (Symbol::new("title"), Value::content(Content::text("T"))),
        (
            Symbol::new("meta"),
            Value::dict([
                (Arc::from("servings"), Value::Int(2)),
                (Arc::from("prep"), Value::Int(5)),
                (Arc::from("cook"), Value::Int(60)),
                (Arc::from("ingredients"), Value::array([ingredient("1 cup", "rice"), Value::str("water")])),
            ]),
        ),
    ]);
    let args = Args { pos: vec![entry, Value::content(Content::text("Boil."))], named: Default::default() };
    let v = helia_elab::call_func(&h, &card, args, Pass::Render { target: Target::Html }).unwrap();
    let Value::Content(c) = v else { panic!() };
    let text = c.plain_text();
    for want in ["Prep 5 min", "Cook 1 h", "Total 1 h 5 min", "Serves 2", "1 cup rice", "water", "Boil."] {
        assert!(text.contains(want), "{want:?} in {text:?}");
    }
    let err = helia_elab::call_func(&h, &Value::Int(1), Args::default(), Pass::Facts).unwrap_err();
    assert_eq!(err.code, codes::E_TYPE);
}

#[test]
fn entry_record_definitions() {
    let src = r#"
#let greet(name, punct: "!") = [Hello, #name#punct]
#let _hidden = 1
#let k = helia.kind(name: "k", layout: (entry, body) => {
  for d in entry.definitions [#d.name:#d.kind:#repr(d.signature), ]
})
#let e = helia.extern(name: "e", args: (s: "string"), run: (command: "x"))
#let (a, _b) = (1, 2)
#let f = x => x
#show: k
"#;
    let m = elab2(&StubHost::new(), src);
    assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    let text = m.page.as_ref().unwrap().plain_text();
    assert_eq!(
        text.trim(),
        "greet:function:\"greet(name, punct: \\\"!\\\")\", k:kind:none, e:extern:none, a:value:none, f:function:\"f(x)\",",
    );
    // Sources are the binding text, `#let …`, in source order.
    let h = StubHost::new();
    let src = "#let x = 1\n#let y(a) = a\n#let k = helia.kind(name: \"k\", layout: (entry, body) => entry.definitions.map(d => d.source).join(\"|\"))\n#show: k\n";
    let m = elab2(&h, src);
    let Some(Content::Block(b)) = &m.page else { panic!() };
    assert_eq!(
        Content::Block(b.clone()).plain_text(),
        "#let x = 1|#let y(a) = a|#let k = helia.kind(name: \"k\", layout: (entry, body) => entry.definitions.map(d => d.source).join(\"|\"))"
    );
}

#[test]
fn relation_projection_of_list_elements() {
    let src = r#"
#let k = helia.kind(
  name: "dish",
  fields: (items: (type: "list"), pairs: (type: "list", optional: true)),
  relations: (uses: ("items.item",), second: ("pairs.1",)),
)
#show: k
#helia.meta(items: ((qty: "1", item: "egg"), (item: "salt"), "loose string"), pairs: (("a", "b"), ("c", "d")))
"#;
    let m = elab1(&StubHost::new(), src);
    assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    let f = facts_text(&m);
    assert!(f.contains("uses test \"egg\"") && f.contains("uses test \"salt\""), "{f}");
    assert!(!f.contains("loose string"), "{f}");
    assert!(f.contains("second test \"b\"") && f.contains("second test \"d\""), "{f}");
    // The base of a projection must be a field.
    let m = elab1(&StubHost::new(), "#let k = helia.kind(name: \"k\", relations: (r: (\"nope.x\",)))");
    assert!(codes_of(&m).contains(&codes::E_SCHEMA.to_string()), "{:?}", m.diagnostics);
}

#[test]
fn references_are_none_without_citations() {
    let h = StubHost::new();
    let src = "#let r = helia.references()\n#repr(r)";
    for m in [elab1(&h, src), elab2(&h, src)] {
        assert_eq!(m.body.plain_text().trim(), "none");
    }
}

#[test]
fn dates_and_datetimes_compare() {
    helia_testing::pin_time();
    let src = r#"
#let d = datetime(year: 2026, month: 9, day: 24)
#let t = datetime(year: 2026, month: 9, day: 24, hour: 8, minute: 0, second: 0)
#let today = helia.date.today()
#assert(d < t)
#assert(t > d)
#assert(d <= today and today <= d)
#assert(datetime(year: 2026, month: 9, day: 23) < today)
#assert(t >= today)
#let k = helia.kind(name: "k", fields: (due: (type: "datetime")), layout: (entry, body) => [#repr(entry.meta.due < helia.date.today())])
#show: k
#helia.meta(due: "2026-09-30T09:00:00")
"#;
    let h = StubHost::new();
    let m = elab2(&h, src);
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    // A datetime field (due) against a date (today), in a layout.
    assert_eq!(m.page.as_ref().unwrap().plain_text().trim(), "false");
}

#[test]
fn missing_asset_in_meta_keeps_other_fields() {
    let src = "#helia.meta(title: [T], tags: (\"a\",), pdf: helia.asset(\"nope.pdf\"))\nBody";
    let m = elab1(&StubHost::new(), src);
    assert_eq!(codes_of(&m), vec!["E-ASSET".to_string()], "{:#?}", m.diagnostics);
    let f = facts_text(&m);
    assert!(f.contains("title test [T]"), "{f}");
    assert!(f.contains("tag test \"a\""), "{f}");
    assert!(!f.contains("asset-ref"), "{f}");
}

#[test]
fn links_in_meta_content_are_links() {
    let h = StubHost::new().with_info("ucam", "Cambridge");
    let m = elab1(&h, "#helia.meta(title: [T], institution: [#helia.link(\"ucam\")])");
    assert!(m.diagnostics.is_empty(), "{:#?}", m.diagnostics);
    assert!(facts_text(&m).contains("link test ucam"), "{}", facts_text(&m));
}

/// B-07: a bare kind or extern declaration in markup is zero-width
/// meta, not its name as inline code.
#[test]
fn bare_kind_and_extern_declarations_render_nothing() {
    let h = StubHost::new();
    let src = "A\n#helia.kind(name: \"thing\", fields: (:))\n#helia.extern(name: \"ext\", args: (:), returns: \"svg\", run: (command: \"x\"))\nZ\n";
    let m = helia_elab::elaborate(&h, &EntryId::new("t-0001"), src, Pass::Facts);
    assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    let text = m.body.plain_text();
    assert!(!text.contains("thing") && !text.contains("ext"), "{text:?}");
    assert!(text.contains('A') && text.contains('Z'), "{text:?}");
}
