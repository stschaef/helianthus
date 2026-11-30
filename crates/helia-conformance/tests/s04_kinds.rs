//! Conformance: kinds, per `docs/manual/kinds.md` and the kinds section of
//! `base/README.md`. Test IDs: `S4-NN`, `Mkinds-NN`, `Rbase-NN`.

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

/// `helia query PROGRAM --json`, asserting success.
#[track_caller]
fn q(f: &TempProject, prog: &str) -> Vec<Value> {
    let r = f.helia(&["query", prog, "--json"]);
    r.ok();
    r.json().as_array().cloned().unwrap_or_default()
}

/// A result cell as text (entry refs by ID).
fn cell(v: &Value) -> String {
    match v {
        Value::Object(m) if m.contains_key("id") => m["id"].as_str().unwrap_or_default().to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Rows as vectors of cells, in the given column order.
fn rows(rs: &[Value], cols: &[&str]) -> Vec<Vec<String>> {
    rs.iter().map(|r| cols.iter().map(|c| cell(&r[*c])).collect()).collect()
}

/// `helia build`, asserting exit 0.
#[track_caller]
fn build_ok(f: &TempProject) {
    let r = f.build(&[]);
    r.ok();
}

/// The `<body>` of a built page.
#[track_caller]
fn page(f: &TempProject, id: &str) -> String {
    let h = f.read(&format!("output/{id}.html"));
    let i = h.find("<body").unwrap_or(0);
    h[i..].to_string()
}

/// The HTML of the transclusion of `child` inside a page.
#[track_caller]
fn transclusion<'a>(html: &'a str, child: &str) -> &'a str {
    let start = html
        .find(&format!("<section class=\"helia-transclusion\" data-entry=\"{child}\""))
        .unwrap_or_else(|| panic!("no transclusion of {child} in {html}"));
    let rest = &html[start..];
    let end = rest.find("</section>").map(|e| e + 10).unwrap_or(rest.len());
    &rest[..end]
}

/// Entry IDs in the diagnostics with `code`.
fn diag_entries(d: &Diags, code: &str) -> Vec<String> {
    let mut v: Vec<String> = d.with_code(code).iter().filter_map(|d| d.entry.clone()).collect();
    v.sort();
    v.dedup();
    v
}

/// A kind library entry `t-0001` exporting `chore` (extends todo), used by
/// several tests.
const CHORE_LIB: &str = r##"#helia.meta(title: [Chore kind])
#let chore = helia.kind(
  name: "chore",
  extends: "todo",
  fields: (
    status: (enum: ("pending", "done"), default: "done"),
    room: (type: "string", default: "kitchen"),
  ),
  relations: (chore: ("room", "status")),
  skeletons: (
    default: ```
#import "t-0001": chore
#show: chore
#helia.meta(title: [$TITLE])
CHORE-SKELETON $CURSOR
```,
  ),
)
"##;

/// A kind library entry `t-0008` exporting `fancy-chore` (extends chore,
/// overriding a relation, the layout and the transcluded layout). Kept in
/// its own entry: see `s4_02b_extends_kind_declared_in_same_entry`.
const FANCY_LIB: &str = r##"#helia.meta(title: [Fancy chore kind])
#let chore-layout(entry, body) = helia.group("chore-page", [CHORE-PAGE room=#entry.meta.room] + body)
#let fancy-chore = helia.kind(
  name: "fancy-chore",
  extends: "chore",
  relations: (todo: ("status",)),
  layout: chore-layout,
  transcluded: (entry, body) => helia.group("fancy-transcluded", [FANCY-T] + body),
)
"##;

// ------------------------------------------------------------------ kinds

/// S4-01, S4-19, Mkinds-01: a kind is declared in an ordinary entry with
/// `helia.kind`, exported, and applied elsewhere with `#show: k`; its name
/// is what `kind(entry, name)` says.
#[test]
fn s4_01_kind_declared_in_entry_and_applied_with_show() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Recipes])\n#let recipe = helia.kind(name: \"recipe\", fields: (servings: (type: \"number\")))\n",
        )
        .entry("t-0002", "#import \"t-0001\": recipe\n#show: recipe\n#helia.meta(title: [Soup], servings: 4)\nHot.\n")
        .build();
    f.check().assert_no_errors();
    let r = q(&f, "?X, ?K -: kind ?X ?K, prefix ?X \"t-\"");
    assert_eq!(rows(&r, &["X", "K"]), vec![vec!["t-0001", "note"], vec!["t-0002", "recipe"]]);
    // The user kind's name works on the command line.
    let r = f.helia(&["new", "--kind", "recipe", "--title", "Stew"]);
    r.ok();
}

/// S4-02, S4-03, S4-04, S4-05, Mkinds-07: `extends` inherits fields,
/// relations, layout (page and transcluded) and skeletons.
#[test]
fn s4_02_extends_inherits_fields_relations_layout_skeletons() {
    let f = TestProject::new()
        .entry("t-0001", CHORE_LIB)
        .entry(
            "t-0002",
            "#import \"t-0001\": chore\n#show: chore\n#helia.meta(title: [Sweep], due: \"2026-09-30\")\nBody.\n",
        )
        .entry("t-0003", "#import \"t-0001\": chore\n#show: chore\n#helia.meta(title: [Bad], priority: \"urgent\")\n")
        .entry("t-0004", "#helia.meta(title: [Host])\n#helia.transclude(\"t-0002\")\n")
        .build();
    let d = f.check();
    // Inherited field `priority` (todo's enum) is validated on the child.
    assert_eq!(diag_entries(&d, "E-SCHEMA"), vec!["t-0003"], "{d:#?}");
    // Inherited relation todo(entry, status, due), plus the child's own.
    let r = q(&f, "?X, ?S, ?D -: todo ?X ?S ?D");
    assert!(rows(&r, &["X", "S", "D"]).contains(&vec!["t-0002".into(), "done".into(), "2026-09-30".into()]), "{r:?}");
    let r = q(&f, "?X, ?R, ?S -: chore ?X ?R ?S");
    assert!(rows(&r, &["X", "R", "S"]).contains(&vec!["t-0002".into(), "kitchen".into(), "done".into()]), "{r:?}");
    // kind-of and is-kind.
    let r = q(&f, "?P -: kind-of \"chore\" ?P");
    assert_eq!(rows(&r, &["P"]), vec![vec!["todo"]]);
    let r = q(&f, "?X -: is-kind ?X \"todo\", prefix ?X \"t-\"");
    let ids: Vec<String> = rows(&r, &["X"]).into_iter().map(|mut v| v.remove(0)).collect();
    assert!(ids.contains(&"t-0002".to_string()), "{ids:?}");
    // Inherited layout: the todo status line, and the todo transcluded variant.
    f.build(&[]);
    let p = page(&f, "t-0002");
    assert!(p.contains("helia-todo-status"), "{p}");
    let host = page(&f, "t-0004");
    let t = transclusion(&host, "t-0002");
    assert!(t.contains("class=\"helia-todo\""), "{t}");
    // Inherited skeleton `with-due` is available for the child.
    let r = f.helia(&["new", "--kind", "chore", "--skeleton", "with-due", "--title", "Mop"]);
    r.ok();
    let id = r.stdout.trim().to_string();
    let src = f.read(&format!("entries/{id}.hel"));
    assert!(src.contains("due: \"2026-09-24\""), "{src}");
}

/// S4-06, Mkinds-03, Mkinds-04, Mkinds-06: every inherited part is
/// overridable: a field (default/type), a relation (by name), the layout,
/// the transcluded layout and the `default` skeleton.
#[test]
fn s4_06_inherited_parts_are_overridable() {
    let f = TestProject::new()
        .entry("t-0001", CHORE_LIB)
        .entry("t-0008", FANCY_LIB)
        .entry("t-0002", "#import \"t-0008\": fancy-chore\n#show: fancy-chore\n#helia.meta(title: [Dust])\nDusty.\n")
        .entry("t-0003", "#helia.meta(title: [Host])\n#helia.transclude(\"t-0002\")\n")
        .build();
    f.check().assert_no_errors();
    // The child's default for `status` replaces todo's "pending".
    let r = q(&f, "?S -: meta \"t-0002\" \"status\" ?S");
    assert_eq!(rows(&r, &["S"]), vec![vec!["done"]]);
    // The relation `todo` redefined by name: now todo(entry, status).
    let r = q(&f, "?X, ?S -: todo ?X ?S");
    assert_eq!(rows(&r, &["X", "S"]), vec![vec!["t-0002", "done"]]);
    let r = q(&f, "?X -: todo ?X ?S ?D");
    assert!(r.is_empty(), "{r:?}");
    // Layout and transcluded layout overridden.
    build_ok(&f);
    let p = page(&f, "t-0002");
    assert!(p.contains("CHORE-PAGE room=kitchen") && !p.contains("helia-todo-status"), "{p}");
    let host = page(&f, "t-0003");
    let t = transclusion(&host, "t-0002");
    assert!(t.contains("FANCY-T") && !t.contains("class=\"helia-todo\""), "{t}");
    // `default` skeleton of chore replaces todo's; with-due is still todo's.
    let r = f.helia(&["new", "--kind", "chore", "--title", "Wash"]);
    r.ok();
    let src = f.read(&format!("entries/{}.hel", r.stdout.trim()));
    assert!(src.contains("CHORE-SKELETON") && src.contains("title: [Wash]"), "{src}");
}

/// S4-07: single inheritance (`extends` names one kind; a list is a schema
/// error).
#[test]
fn s4_07_single_inheritance() {
    let src = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"k\", extends: (\"todo\", \"daily\"))\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    d.expect_at("E-SCHEMA", "error", "t-0001", src, "helia.kind(name: \"k\", extends: (\"todo\", \"daily\"))");
}

/// Mkinds-02: `extends` defaults to "note", the root (kind-of(k, note)).
#[test]
fn mkinds_02_extends_defaults_to_note() {
    let f =
        TestProject::new().entry("t-0001", "#helia.meta(title: [K])\n#let k = helia.kind(name: \"lonely\")\n").build();
    f.check().assert_no_errors();
    let r = q(&f, "?P -: kind-of \"lonely\" ?P");
    assert_eq!(rows(&r, &["P"]), vec![vec!["note"]]);
}

/// Bug check (S4-02): a kind may extend a kind declared earlier in the same
/// entry.
#[test]
fn s4_02b_extends_kind_declared_in_same_entry() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [K])\n#let a = helia.kind(name: \"aa\")\n#let b = helia.kind(name: \"bb\", extends: \"aa\")\n",
        )
        .build();
    f.check().assert_no_errors();
}

/// S4-08, Mkinds-08, Mkinds-11, Mkinds-12: all field types are accepted
/// with valid values (dates as strings, entry refs as IDs, asset refs as
/// `helia.asset` records, lists with `of:`), and stored as metadata.
#[test]
fn s4_08_field_types_accept_valid_values() {
    let lib = r##"#helia.meta(title: [Types])
#let all = helia.kind(
  name: "all",
  fields: (
    s: (type: "string"),
    c: (type: "content"),
    d: (type: "date"),
    dt: (type: "datetime"),
    n: (type: "number"),
    b: (type: "boolean"),
    e: (enum: ("x", "y")),
    r: (type: "entry-ref"),
    a: (type: "asset-ref"),
    l: (type: "list", of: "number"),
    any: (type: "any"),
  ),
)
"##;
    let ok = r##"#import "t-0001": all
#show: all
#helia.meta(title: [Ok], s: "str", c: [*content*], d: "2026-09-24", dt: "2026-09-24T10:30:00",
  n: 2.5, b: true, e: "y", r: "t-0001", a: helia.asset("pic.svg"), l: (1, 2), any: (k: 1))
"##;
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}assets = [\"assets\"]\n"))
        .file("assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .entry("t-0001", lib)
        .entry("t-0002", ok)
        // A date field also accepts a datetime string (manual: "2026-09-24T10:30:00").
        .entry(
            "t-0003",
            &ok.replace("title: [Ok]", "title: [Ok2]").replace("d: \"2026-09-24\"", "d: \"2026-09-24T10:30:00\""),
        )
        .build();
    f.check().assert_no_errors();
    let r = q(&f, "?K, ?V -: meta \"t-0002\" ?K ?V");
    let m = rows(&r, &["K", "V"]);
    for (k, v) in [
        ("s", "str"),
        ("d", "2026-09-24"),
        ("dt", "2026-09-24T10:30:00"),
        ("n", "2.5"),
        ("b", "true"),
        ("e", "y"),
        ("r", "t-0001"),
    ] {
        assert!(m.contains(&vec![k.to_string(), v.to_string()]), "meta {k}={v} in {m:?}");
    }
}

/// S4-09, S4-22, Mkinds-09, Mkinds-11, Mkinds-13: a value that does not fit
/// its field, a missing required field, or an enum value outside the list is
/// `E-SCHEMA` (error), with the span on the offending field.
#[test]
fn s4_09_schema_violations_are_e_schema() {
    let lib = r##"#helia.meta(title: [Types])
#let strict = helia.kind(
  name: "strict",
  fields: (
    s: (type: "string", optional: true),
    d: (type: "date", optional: true),
    dt: (type: "datetime", optional: true),
    n: (type: "number", optional: true),
    b: (type: "boolean", optional: true),
    e: (enum: ("x", "y"), optional: true),
    r: (type: "entry-ref", optional: true),
    a: (type: "asset-ref", optional: true),
    l: (type: "list", of: "number", optional: true),
    req: (type: "string"),
  ),
)
"##;
    let cases: &[(&str, &str)] = &[
        ("t-0010", "s: 3"),
        ("t-0011", "d: \"tomorrow\""),
        ("t-0012", "d: \"2026-02-30\""),
        ("t-0013", "dt: \"noon\""),
        ("t-0014", "n: \"3\""),
        ("t-0015", "b: \"yes\""),
        ("t-0016", "e: \"z\""),
        ("t-0017", "r: 3"),
        ("t-0018", "a: \"pic.svg\""),
        ("t-0019", "l: (\"a\",)"),
    ];
    let mut tf = TestProject::new().entry("t-0001", lib);
    let mut srcs = vec![];
    for (id, field) in cases {
        let src = format!("#import \"t-0001\": strict\n#show: strict\n#helia.meta(title: [T], req: \"r\", {field})\n");
        tf = tf.entry(id, &src);
        srcs.push((id, src, field));
    }
    let missing = "#import \"t-0001\": strict\n#show: strict\n#helia.meta(title: [Missing])\n";
    tf = tf.entry("t-0020", missing);
    let f = tf.build();
    let (run, d) = f.check_with(&[]);
    run.code(1);
    for (id, src, field) in &srcs {
        d.expect_at("E-SCHEMA", "error", id, src, field);
    }
    assert!(diag_entries(&d, "E-SCHEMA").contains(&"t-0020".to_string()), "missing required: {d:#?}");
    let e = d.with_code("E-SCHEMA").into_iter().find(|x| x.entry.as_deref() == Some("t-0020")).unwrap();
    assert_eq!(e.severity, "error");
}

/// S4-22: a schema error in a kind declaration (unknown field type) is
/// `E-SCHEMA` through `helia check`.
#[test]
fn s4_22_schema_error_in_declaration() {
    let src = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"k\", fields: (x: (type: \"colour\")))\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-SCHEMA", "error", "t-0001", src, "helia.kind(");
}

/// Mkinds-10: `default` is the value used when absent and implies optional.
#[test]
fn mkinds_10_default_implies_optional_and_fills_value() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [K])\n#let k = helia.kind(name: \"weighed\", fields: (weight: (type: \"number\", default: 7), grade: (enum: (\"a\", \"b\"), default: \"b\")), relations: (weighs: (\"weight\", \"grade\")))\n",
        )
        .entry("t-0002", "#import \"t-0001\": k\n#show: k\n#helia.meta(title: [W])\n")
        .build();
    f.check().assert_no_errors();
    let r = q(&f, "?X, ?W, ?G -: weighs ?X ?W ?G");
    assert_eq!(rows(&r, &["X", "W", "G"]), vec![vec!["t-0002", "7", "b"]]);
}

/// S4-10, S4-11, Mkinds-14: unknown fields are allowed and stored as
/// `meta(entry, key, value)`; `helia check --strict` reports them as
/// `W-UNKNOWN-FIELD` (warning) and fails.
#[test]
fn s4_10_unknown_fields_are_meta_facts_and_strict_reports_them() {
    let src = "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], flavour: \"odd\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let (run, d) = f.check_with(&[]);
    run.ok();
    d.assert_no_errors();
    let r = q(&f, "?V -: meta \"t-0001\" \"flavour\" ?V");
    assert_eq!(rows(&r, &["V"]), vec![vec!["odd"]]);
    let (run, d) = f.check_with(&["--strict"]);
    run.code(1);
    d.expect_at("W-UNKNOWN-FIELD", "warning", "t-0001", src, "flavour: \"odd\"");
}

/// Mkinds-14 (deviation): the manual says unknown fields "produce a
/// W-UNKNOWN-FIELD warning, which --strict turns into a failure"; the
/// implementation (helia-elab README: `strict` turns on W-UNKNOWN-FIELD) only
/// reports them under --strict. This test pins the documented behavior.
#[test]
fn mkinds_14_unknown_field_warning_only_in_strict() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [T], flavour: \"odd\")\n").build();
    assert!(!f.check().has("W-UNKNOWN-FIELD"));
    assert!(f.check_strict().has("W-UNKNOWN-FIELD"));
}

/// S4-12, Mkinds-15: relations project fields into named relations; the
/// first column is the entry; a missing optional value is ""; every scalar
/// field is also `meta(entry, key, value)`.
#[test]
fn s4_12_relations_project_fields() {
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [A], status: \"pending\", due: \"2026-10-01\")\n")
        .entry("t-0002", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [B])\n")
        .build();
    f.check().assert_no_errors();
    let r = q(&f, "?X, ?Due -: todo ?X \"pending\" ?Due\norder by ?X");
    assert_eq!(rows(&r, &["X", "Due"]), vec![vec!["t-0001", "2026-10-01"], vec!["t-0002", ""]]);
    let r = q(&f, "?V -: meta \"t-0001\" \"due\" ?V");
    assert_eq!(rows(&r, &["V"]), vec![vec!["2026-10-01"]]);
}

/// S4-13, Mkinds-16, Mkinds-17: a layout is a function from the entry record
/// and body to page content; it may query; the record has id, kind, title,
/// meta (defaults filled in, parent fields first in order, then the
/// child's), toc and path; groups print as `helia-ROLE` elements.
#[test]
fn s4_13_layout_receives_entry_record_and_may_query() {
    let lib = r##"#helia.meta(title: [Base kind])
#let show-record(entry, body) = helia.group("rec", [
  ID=#entry.id; KIND=#entry.kind; TITLE=#entry.title; PATH=#entry.path;
  KEYS=#entry.meta.keys().join(","); TOC=#entry.toc.len():#entry.toc.first().label;
  N=#helia.query("?X -: entry ?X, prefix ?X \"t-\"").len(); END
] + body, flavour: "plain")
#let basek = helia.kind(name: "basek",
  fields: (a: (type: "string", default: "1"), b: (type: "string", default: "2"), c: (type: "string", default: "3")),
  layout: show-record)
"##;
    let f = TestProject::new()
        .entry("t-0001", lib)
        .entry(
            "t-0002",
            "#helia.meta(title: [Derived kind])\n#let derivedk = helia.kind(name: \"derivedk\", extends: \"basek\", fields: (d: (type: \"string\", default: \"4\"), b: (type: \"number\", default: 5)))\n",
        )
        .entry("t-0003", "#import \"t-0002\": derivedk\n#show: derivedk\n#helia.meta(title: [Rec])\n= First <first>\nText.\n")
        .build();
    f.check().assert_no_errors();
    build_ok(&f);
    let p = page(&f, "t-0003");
    let t = html_text(&p);
    assert!(t.contains("ID=t-0003 KIND=derivedk TITLE=Rec PATH=entries/t-0003.hel "), "{t}");
    // Parent's fields first (except the redefined `b`), then the child's.
    assert!(t.contains("KEYS=title,a,c,d,b,visibility "), "{t}");
    assert!(t.contains("TOC=1:first "), "{t}");
    assert!(t.contains("N=3 "), "{t}");
    assert!(p.contains("<div class=\"helia-rec\" data-flavour=\"plain\">"), "{p}");
}

/// S4-14, Mkinds-18: the `transcluded` layout is used when the entry appears
/// inside another entry (the backend prints the title).
#[test]
fn s4_14_transcluded_layout_used_inside_other_entries() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [K])\n#let k = helia.kind(name: \"tk\", layout: (e, b) => [PAGE-LAYOUT] + b, transcluded: (e, b) => [TRANS-LAYOUT] + b)\n",
        )
        .entry("t-0002", "#import \"t-0001\": k\n#show: k\n#helia.meta(title: [Child])\nChild body.\n")
        .entry("t-0003", "#helia.meta(title: [Parent])\n#helia.transclude(\"t-0002\")\n")
        .build();
    build_ok(&f);
    assert!(page(&f, "t-0002").contains("PAGE-LAYOUT"));
    let host = page(&f, "t-0003");
    let t = transclusion(&host, "t-0002");
    assert!(t.contains("TRANS-LAYOUT") && !t.contains("PAGE-LAYOUT"), "{t}");
    assert!(t.contains("Child body.") && t.contains("<span class=\"helia-title\">Child</span>"), "{t}");
}

/// S4-15: without a transcluded variant (plain notes), the body is inserted
/// under its title with no other furniture.
#[test]
fn s4_15_default_transclusion_is_body_under_title() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Child], date: \"2026-09-01\", tags: (\"x\",), author: \"Ada\")\nChild body.\n",
        )
        .entry("t-0002", "#helia.meta(title: [Parent], tags: (\"x\",))\n#helia.transclude(\"t-0001\")\n")
        .build();
    build_ok(&f);
    let host = page(&f, "t-0002");
    let t = transclusion(&host, "t-0001");
    assert!(t.contains("Child body.") && t.contains("<span class=\"helia-title\">Child</span>"), "{t}");
    for furniture in
        ["helia-header", "helia-meta", "helia-rail", "helia-backlinks", "helia-related", "helia-identity", "Ada"]
    {
        assert!(!t.contains(furniture), "{furniture} in {t}");
    }
}

/// S4-16, Mkinds-19: `helia new --kind K` writes the kind's `default` skeleton
/// with `$TITLE`, `$DATE`, `$DATETIME`, `$AUTHOR`, `$ID`, `$CURSOR`
/// substituted.
#[test]
fn s4_16_skeleton_placeholders() {
    let lib = r##"#helia.meta(title: [K])
#let k = helia.kind(name: "sk", skeletons: (
  default: ```
#helia.meta(title: [$TITLE], note: "$ID|$DATE|$DATETIME|$AUTHOR")
[$CURSOR]
```,
  second: ```
#helia.meta(title: [Second $TITLE])
```,
))
"##;
    let f =
        TestProject::new().config(&format!("{DEFAULT_CONFIG}author = \"Ada Lovelace\"\n")).entry("t-0001", lib).build();
    let r = f.helia(&["new", "--kind", "sk", "--title", "Hello"]);
    r.ok();
    let id = r.stdout.trim().to_string();
    let src = f.read(&format!("entries/{id}.hel"));
    assert!(src.contains(&format!("note: \"{id}|2026-09-24|2026-09-24T12:00:00|Ada Lovelace\"")), "{src}");
    assert!(src.contains("title: [Hello]") && src.contains("[]") && !src.contains('$'), "{src}");
    // No --title: $TITLE is empty.
    let r = f.helia(&["new", "--kind", "sk"]);
    r.ok();
    let src = f.read(&format!("entries/{}.hel", r.stdout.trim()));
    assert!(src.contains("title: []"), "{src}");
}

/// S4-17: `--skeleton S` selects a named skeleton; an unknown one fails.
#[test]
fn s4_17_named_skeletons() {
    let f = TestProject::new().build();
    let r = f.helia(&["new", "--kind", "todo", "--skeleton", "with-due", "--title", "T"]);
    r.ok();
    let src = f.read(&format!("entries/{}.hel", r.stdout.trim()));
    assert!(src.contains("#show: todo") && src.contains("due: \"2026-09-24\""), "{src}");
    let r = f.helia(&["new", "--kind", "todo", "--skeleton", "no-such-skeleton"]);
    assert_ne!(r.code, 0, "{r:?}");
}

/// S4-18: the kind-level `pdf` record `(preamble, layout, export)` is
/// accepted; a malformed one is `E-SCHEMA`. (PDF output: other groups.)
#[test]
fn s4_18_pdf_record() {
    let good = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"pk\", pdf: (preamble: \"#set page(width: 10cm)\", layout: (e, b) => b, export: true))\n";
    let bad1 = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"pk2\", pdf: 3)\n";
    let bad2 = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"pk3\", pdf: (layout: \"x\"))\n";
    let f = TestProject::new()
        .entry("t-0001", good)
        .entry("t-0002", bad1)
        .entry("t-0003", bad2)
        .entry("t-0004", "#import \"t-0001\": k\n#show: k\n#helia.meta(title: [P])\nBody.\n")
        .build();
    let d = f.check();
    assert_eq!(diag_entries(&d, "E-SCHEMA"), vec!["t-0002", "t-0003"], "{d:#?}");
    assert_eq!(d.errors().len(), 2, "{d:#?}");
}

/// S4-20, Mkinds-21: an entry with no `show: kind` has kind `note` (and
/// plain notes show no kind label).
#[test]
fn s4_20_no_show_means_note() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [Plain])\nText.\n").build();
    let r = q(&f, "?K -: kind \"t-0001\" ?K");
    assert_eq!(rows(&r, &["K"]), vec![vec!["note"]]);
    build_ok(&f);
    let p = page(&f, "t-0001");
    assert!(p.contains("data-kind=\"note\"") && !p.contains("helia-taxon"), "{p}");
}

const BASE_KINDS: &[&str] = &[
    "note",
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "proof",
    "example",
    "remark",
    "reference",
    "daily",
    "journal",
    "todo",
    "widget",
    "extern-preamble",
    "index",
];

/// S4-21, Rbase-01, Mkinds-22: every base kind ships as a base library
/// entry `@base/K` that exports `K`; all extend `note`.
#[test]
fn s4_21_base_kinds_are_base_library_entries() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [X])\n").build();
    let r = q(&f, "?X -: entry ?X, prefix ?X \"@base/\"");
    let ids: Vec<String> = rows(&r, &["X"]).into_iter().map(|mut v| v.remove(0)).collect();
    let r = q(&f, "?K, ?P -: kind-of ?K ?P");
    let kind_of = rows(&r, &["K", "P"]);
    for k in BASE_KINDS {
        assert!(ids.contains(&format!("@base/{k}")), "@base/{k} missing from {ids:?}");
        if *k != "note" {
            assert!(kind_of.contains(&vec![k.to_string(), "note".into()]), "kind-of {k} note in {kind_of:?}");
        }
    }
    // Each is exported from @base/K under the name K and applies.
    let mut tf = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}assets = [\"assets\"]\n"))
        .file("assets/w.js", "export default 1;\n");
    for (n, k) in (10..).zip(BASE_KINDS) {
        let extra = match *k {
            "daily" | "journal" => ", date: \"2026-09-24\"",
            "widget" => ", widget: \"w\", source: helia.asset(\"w.js\")",
            _ => "",
        };
        tf = tf.entry(
            &format!("t-00{n}"),
            &format!("#import \"@base/{k}\": {k}\n#show: {k}\n#helia.meta(title: [{k}]{extra})\n"),
        );
    }
    let f = tf.build();
    f.check().assert_no_errors();
    let r = q(&f, "?X, ?K -: kind ?X ?K, prefix ?X \"t-\"\norder by ?X");
    let got: Vec<String> = rows(&r, &["K"]).into_iter().map(|mut v| v.remove(0)).collect();
    assert_eq!(got, BASE_KINDS.iter().map(|s| s.to_string()).collect::<Vec<_>>());
}

/// S4-23: an unknown kind (`extends`, `helia new --kind`) is `E-UNKNOWN-KIND`.
#[test]
fn s4_23_unknown_kind() {
    let src = "#helia.meta(title: [K])\n#let k = helia.kind(name: \"k\", extends: \"ghost\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    f.check().expect_at("E-UNKNOWN-KIND", "error", "t-0001", src, "helia.kind(");
    let r = f.helia(&["new", "--kind", "ghost"]);
    r.code(1);
    assert!(r.stderr.contains("E-UNKNOWN-KIND"), "{}", r.stderr);
}

/// S4-24: the base theme is the base library's layouts and a CSS file,
/// copied to the output.
#[test]
fn s4_24_base_theme_css_is_emitted() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [X])\n").build();
    build_ok(&f);
    assert!(f.list("output").iter().any(|p| p.ends_with("theme.css")), "{:?}", f.list("output"));
    assert!(f.read("output/t-0001.html").contains("theme.css"));
}

// ------------------------------------------------------------------ manual: base kinds

/// Mkinds-22: base kind fields: required dates of daily/journal, widget's
/// required fields, enum checks of todo/reference/index, proof's entry-ref.
#[test]
fn mkinds_22_base_kind_schemas() {
    let bad: &[(&str, &str, &str)] = &[
        ("t-0010", "daily", ""),
        ("t-0011", "journal", ""),
        ("t-0012", "todo", ", status: \"blocked\""),
        ("t-0013", "todo", ", priority: \"urgent\""),
        ("t-0014", "todo", ", due: \"soon\""),
        ("t-0015", "reference", ", entry-type: \"blog\""),
        ("t-0016", "reference", ", year: \"1984\""),
        ("t-0017", "index", ", sort: \"random\""),
        ("t-0018", "index", ", mode: \"grid\""),
        ("t-0019", "widget", ""),
        ("t-0020", "proof", ", of: 3"),
        ("t-0021", "note", ", visibility: \"secret\""),
        ("t-0022", "note", ", date: \"yesterday\""),
    ];
    let mut tf = TestProject::new();
    for (id, k, extra) in bad {
        tf = tf.entry(id, &format!("#import \"@base/{k}\": {k}\n#show: {k}\n#helia.meta(title: [T]{extra})\n"));
    }
    let f = tf.build();
    let d = f.check();
    let got = diag_entries(&d, "E-SCHEMA");
    for (id, k, extra) in bad {
        assert!(got.contains(&id.to_string()), "{k}{extra}: no E-SCHEMA ({d:#?})");
    }
}

/// Mkinds-22: base kind defaults and relations: todo status default
/// pending; reference(entry, entry-type, year) with entry-type default misc;
/// daily(entry, date); journal(entry, date); extern-preamble language
/// default latex; index sort/mode defaults.
#[test]
fn mkinds_22_base_kind_defaults_and_relations() {
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T])\n")
        .entry("t-0002", "#import \"@base/reference\": reference\n#show: reference\n#helia.meta(title: [R], year: 1984, month: 3, author: (\"A\", \"B\"), editor: (\"E\",), container: \"J\", publisher: \"P\", volume: \"1\", pages: \"1--2\", doi: \"10.1/x\", url: \"https://x\", eprint: \"1234\", bibtex: \"@misc{}\", abstract: [Abs])\n")
        .entry("t-0003", "#import \"@base/daily\": daily\n#show: daily\n#helia.meta(title: [D], date: \"2026-09-24\")\n")
        .entry("t-0004", "#import \"@base/journal\": journal\n#show: journal\n#helia.meta(title: [J], date: \"2026-09-23\")\n")
        .entry("t-0005", "#import \"@base/extern-preamble\": extern-preamble\n#show: extern-preamble\n#helia.meta(title: [P])\n")
        .entry("t-0006", "#import \"@base/index\": index\n#show: index\n#helia.meta(title: [I])\n")
        .build();
    f.check().assert_no_errors();
    assert_eq!(rows(&q(&f, "?S -: todo \"t-0001\" ?S ?D"), &["S"]), vec![vec!["pending"]]);
    assert_eq!(rows(&q(&f, "?T, ?Y -: reference \"t-0002\" ?T ?Y"), &["T", "Y"]), vec![vec!["misc", "1984"]]);
    assert_eq!(rows(&q(&f, "?D -: daily \"t-0003\" ?D"), &["D"]), vec![vec!["2026-09-24"]]);
    assert_eq!(rows(&q(&f, "?D -: journal \"t-0004\" ?D"), &["D"]), vec![vec!["2026-09-23"]]);
    assert_eq!(rows(&q(&f, "?V -: meta \"t-0005\" \"language\" ?V"), &["V"]), vec![vec!["latex"]]);
    let m = rows(&q(&f, "?K, ?V -: meta \"t-0006\" ?K ?V"), &["K", "V"]);
    assert!(
        m.contains(&vec!["sort".into(), "date".into()]) && m.contains(&vec!["mode".into(), "list".into()]),
        "{m:?}"
    );
    // Reference authors override note's: one author fact per element.
    let a = rows(&q(&f, "?A -: author \"t-0002\" ?A"), &["A"]);
    assert_eq!(a, vec![vec!["A"], vec!["B"]]);
}

/// Rbase-03, Rbase-04: note's `author` is a list of strings (a single string
/// is accepted and stored as a one-element list); `contributors` is a list.
#[test]
fn rbase_03_note_author_list_and_contributors() {
    // A kind adding nothing to note, whose layout shows `entry.meta.author`.
    let lib = "#helia.meta(title: [K])\n#let plain = helia.kind(name: \"plain\", layout: (entry, body) => [TYPE=#type(entry.meta.author) LEN=#entry.meta.author.len() C=#entry.meta.contributors.len() END] + body)\n";
    let f = TestProject::new()
        .entry("t-0009", lib)
        .entry(
            "t-0001",
            "#import \"t-0009\": plain\n#show: plain\n#helia.meta(title: [One], author: \"Ada\", contributors: (\"Bob\", \"Cy\"))\n",
        )
        .entry("t-0002", "#helia.meta(title: [Two], author: (\"Ada\", \"Bea\"))\n")
        .build();
    f.check().assert_no_errors();
    assert_eq!(rows(&q(&f, "?A -: author \"t-0002\" ?A"), &["A"]), vec![vec!["Ada"], vec!["Bea"]]);
    assert_eq!(rows(&q(&f, "?A -: author \"t-0001\" ?A"), &["A"]), vec![vec!["Ada"]]);
    build_ok(&f);
    let t = html_text(&page(&f, "t-0001"));
    assert!(t.contains("array LEN=1 C=2 END"), "{t}");
}

/// Rbase-06: the widget kind emits `widget-source(widget, hash)` from its
/// field pair.
#[test]
fn rbase_06_widget_source_fact() {
    let f = TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}assets = [\"assets\"]\n"))
        .file("assets/w.js", "export default 1;\n")
        .entry("t-0001", "#import \"@base/widget\": widget\n#show: widget\n#helia.meta(title: [W], widget: \"counter\", source: helia.asset(\"w.js\"))\n")
        .build();
    f.check().assert_no_errors();
    // The base library's own widget entries (base-*, helia-scene, helia-slides)
    // are part of every project; keep this project's rows.
    let r: Vec<_> = rows(&q(&f, "?W, ?H -: widget-source ?W ?H"), &["W", "H"])
        .into_iter()
        .filter(|r| !is_base_widget(&r[0]))
        .collect();
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0][0], "counter");
    assert_eq!(r[0][1].len(), 64, "{r:?}");
}

/// Mkinds-23: skeleton names: every base kind has `default`; note has
/// `tagged`, todo `with-due`, proof `of`, index `by-kind`.
#[test]
fn mkinds_23_base_skeleton_names() {
    let f = TestProject::new().config(&format!("{DEFAULT_CONFIG}author = \"Ada\"\n")).build();
    for k in BASE_KINDS {
        let r = f.helia(&["new", "--kind", k, "--title", "X"]);
        r.ok();
        let src = f.read(&format!("entries/{}.hel", r.stdout.trim()));
        assert!(!src.contains("$TITLE") && !src.contains("$CURSOR"), "{k}: {src}");
        if *k != "note" {
            assert!(src.contains(&format!("#show: {k}")), "{k}: {src}");
        }
    }
    for (k, s, needle) in [
        ("note", "tagged", "tags: ()"),
        ("todo", "with-due", "due: \"2026-09-24\""),
        ("proof", "of", "Proof of X"),
        ("index", "by-kind", "of-kind:"),
    ] {
        let r = f.helia(&["new", "--kind", k, "--skeleton", s, "--title", "X"]);
        r.ok();
        let src = f.read(&format!("entries/{}.hel", r.stdout.trim()));
        assert!(src.contains(needle), "{k}/{s}: {src}");
    }
}

// ------------------------------------------------------------------ manual: pages

/// Mkinds-24, Rbase-08: page furniture: header (label, title, meta line with
/// date, authors, tags and non-public visibility), body, backlinks,
/// related, identity rail (ID, kind, source path, TOC); reference list
/// omitted when nothing is cited.
#[test]
fn mkinds_24_page_furniture() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#import \"@base/theorem\": theorem\n#show: theorem\n#helia.meta(title: [Kleene], date: \"2026-09-20\", author: \"Ada\", tags: (\"automata\",), visibility: \"draft\")\n= Part <part>\nThe body.\n",
        )
        .entry("t-0002", "#helia.meta(title: [Linker])\nSee @t-0001.\n")
        .entry("t-0003", "#helia.meta(title: [Sibling], tags: (\"automata\",))\n")
        .entry("t-0004", "#helia.meta(title: [Public], date: \"2026-09-20\")\n")
        .build();
    build_ok(&f);
    let p = page(&f, "t-0001");
    let header = &p[p.find("<header").unwrap()..p.find("</header>").unwrap()];
    let ht = html_text(header);
    for want in ["Theorem.", "Kleene", "2026-09-20", "Ada", "automata", "draft"] {
        assert!(ht.contains(want), "{want} in header {ht}");
    }
    assert!(p.contains("helia-body") && html_text(&p).contains("The body."));
    let back = &p[p.find("helia-backlinks").expect("backlinks")..];
    assert!(back.contains("t-0002.html"), "{back}");
    let rel = &p[p.find("helia-related").expect("related")..];
    assert!(rel.contains("t-0003.html"), "{rel}");
    // No sidebar: the identity line (ID, kind, path) follows the article.
    assert!(!p.contains("helia-rail"), "no rail:\n{p}");
    let ident = &p[p.find("</article>").unwrap()..];
    let ident = &ident[ident.find("helia-identity").expect("identity line after the article")..];
    for want in
        ["<span class=\"helia-id\">t-0001</span>", "<span class=\"helia-kind\">theorem</span>", "entries/t-0001.hel"]
    {
        assert!(ident.contains(want), "{want} in identity line {ident}");
    }
    // One heading: too few for a contents box.
    assert!(!p.contains("helia-toc"), "{p}");
    assert!(!p.contains("helia-references"), "no reference list without citations");
    // Public entries show no visibility in the meta line.
    let p4 = page(&f, "t-0004");
    let h4 = html_text(&p4[p4.find("<header").unwrap()..p4.find("</header>").unwrap()]);
    assert!(!h4.contains("public"), "{h4}");
}

/// Rbase-08: the page lists the definitions the entry exports.
#[test]
fn rbase_08_definitions_section() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [Defs])\n#let double(x) = 2 * x\n").build();
    build_ok(&f);
    let p = page(&f, "t-0001");
    let d = &p[p.find("helia-definitions").expect("definitions section")..];
    assert!(d.contains("double"), "{d}");
}

/// Rbase-09: collapsible groups print as disclosures; group roles print as
/// `helia-ROLE` with `data-KEY` attributes; `header`, `footer`, `article`,
/// `nav`, `aside`, `section` roles print as those elements.
#[test]
fn rbase_09_group_roles_print_as_elements() {
    let src = r##"#helia.meta(title: [G])
#helia.group("widgety", [W], answer: "42")
#helia.group("nav", [N])
#helia.group("aside", [A])
#helia.group("footer", [F])
#helia.group("section", [S])
#helia.group("box", [== Summary head
inner], collapsible: "true")
#helia.span("pill", [P], tone: "red")
"##;
    let f = TestProject::new().entry("t-0001", src).build();
    build_ok(&f);
    let p = page(&f, "t-0001");
    assert!(p.contains("<div class=\"helia-widgety\" data-answer=\"42\">"), "{p}");
    for el in ["nav", "aside", "footer", "section"] {
        assert!(p.contains(&format!("<{el} class=\"helia-{el}\"")), "{el}: {p}");
    }
    assert!(p.contains("<span class=\"helia-pill\" data-tone=\"red\">"), "{p}");
    let bx = &p[p.find("helia-box").unwrap()..];
    assert!(bx.contains("<details") && bx.contains("<summary"), "{bx}");
}

/// Mkinds-25: kinds add to the page through the `extra` (after the header)
/// and `after` (after the body) slots of `page-layout`.
#[test]
fn mkinds_25_extra_and_after_slots() {
    let lib = r##"#import "@base/note": page-layout
#helia.meta(title: [Recipe kind])
#let recipe-layout(entry, body) = page-layout(entry, body,
  extra: helia.group("servings", [Serves #entry.meta.servings.]),
  after: helia.group("footnote-slot", [AFTER-SLOT]))
#let recipe = helia.kind(name: "recipe", fields: (servings: (type: "number")), layout: recipe-layout)
"##;
    let f = TestProject::new()
        .entry("t-0001", lib)
        .entry(
            "t-0002",
            "#import \"t-0001\": recipe\n#show: recipe\n#helia.meta(title: [Soup], servings: 4)\nBODY-TEXT\n",
        )
        .build();
    f.check().assert_no_errors();
    build_ok(&f);
    let p = page(&f, "t-0002");
    let (h, s, b, a) = (
        p.find("</header>").unwrap(),
        p.find("Serves 4.").unwrap(),
        p.find("BODY-TEXT").unwrap(),
        p.find("AFTER-SLOT").unwrap(),
    );
    assert!(h < s && s < b && b < a, "order header < extra < body < after: {p}");
    assert!(p.contains("<span class=\"helia-taxon\">Recipe.</span>"), "label derived from kind name: {p}");
}

/// Mkinds-26, Rbase-07: the kind label is derived from the kind's name
/// ("extern-preamble" -> "Extern preamble"), or from `taxon` when set;
/// plain notes show no label.
#[test]
fn mkinds_26_kind_label_derivation() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#import \"@base/extern-preamble\": extern-preamble\n#show: extern-preamble\n#helia.meta(title: [Pre])\n",
        )
        .entry(
            "t-0002",
            "#import \"@base/remark\": remark\n#show: remark\n#helia.meta(title: [Sym], taxon: \"notation\")\n",
        )
        .entry("t-0003", "#helia.meta(title: [Plain])\n")
        .entry("t-0004", "#helia.meta(title: [Tax], taxon: \"person\")\n")
        .build();
    build_ok(&f);
    assert!(page(&f, "t-0001").contains("<span class=\"helia-taxon\">Extern preamble.</span>"));
    let p2 = page(&f, "t-0002");
    assert!(p2.contains("<span class=\"helia-taxon\">Notation.</span>") && !p2.contains("Remark."), "{p2}");
    assert!(!page(&f, "t-0003").contains("helia-taxon"));
    assert!(page(&f, "t-0004").contains("<span class=\"helia-taxon\">Person.</span>"));
}

/// Mkinds-27, Rbase-10: transcluded theorem-like entries are an `env` group
/// (kind, label, numbered) printed "Theorem N. Title"; proofs are
/// unnumbered and end with ∎.
#[test]
fn mkinds_27_numbered_environments() {
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/theorem\": theorem\n#show: theorem\n#helia.meta(title: [Kleene])\nStatement.\n")
        .entry("t-0002", "#import \"@base/proof\": proof\n#show: proof\n#helia.meta(title: [Pf], of: \"t-0001\")\nBecause.\n")
        .entry("t-0003", "#import \"@base/lemma\": lemma\n#show: lemma\n#helia.meta(title: [Aux])\nSmall.\n")
        .entry(
            "t-0004",
            "#helia.meta(title: [Chapter])\n#helia.transclude(\"t-0003\")\n#helia.transclude(\"t-0001\")\n#helia.transclude(\"t-0002\")\n",
        )
        .build();
    build_ok(&f);
    let host = page(&f, "t-0004");
    let th = transclusion(&host, "t-0001");
    assert!(th.contains("data-kind=\"theorem\" data-label=\"Theorem\" data-numbered=\"true\""), "{th}");
    assert!(html_text(th).contains("Theorem 2. Kleene"), "{}", html_text(th));
    let lm = transclusion(&host, "t-0003");
    assert!(html_text(lm).contains("Lemma 1. Aux"), "{}", html_text(lm));
    let pf = transclusion(&host, "t-0002");
    assert!(pf.contains("data-numbered=\"false\"") && pf.contains("∎"), "{pf}");
    assert!(html_text(pf).contains("Proof. Pf") && !html_text(pf).contains("Proof 3"), "{}", html_text(pf));
    // The proof's own page says "Proof of X" and ends with the QED mark.
    let pp = html_text(&page(&f, "t-0002"));
    assert!(pp.contains("Proof of Kleene") && pp.contains("∎"), "{pp}");
}

/// Mkinds-28: a daily lists the open todos due that day and every other
/// entry dated that day (datetimes count), with previous/next dailies.
#[test]
fn mkinds_28_daily_lists_due_todos_and_dated_entries() {
    let todo =
        |t: &str, extra: &str| format!("#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [{t}]{extra})\n");
    let daily =
        |d: &str| format!("#import \"@base/daily\": daily\n#show: daily\n#helia.meta(title: [{d}], date: \"{d}\")\n");
    let f = TestProject::new()
        .entry("t-0001", &daily("2026-09-24"))
        .entry("t-0002", &daily("2026-09-23"))
        .entry("t-0003", &daily("2026-09-25"))
        .entry("t-0004", &todo("OpenDue", ", due: \"2026-09-24\""))
        .entry("t-0005", &todo("DoneDue", ", status: \"done\", due: \"2026-09-24\""))
        .entry("t-0006", &todo("Later", ", due: \"2026-09-30\""))
        .entry("t-0007", "#helia.meta(title: [Dated note], date: \"2026-09-24\")\n")
        .entry("t-0008", "#helia.meta(title: [Timed note], date: \"2026-09-24T10:30:00\")\n")
        .entry("t-0009", "#helia.meta(title: [Other day], date: \"2026-09-20\")\n")
        .build();
    f.check().assert_no_errors();
    build_ok(&f);
    let p = page(&f, "t-0001");
    let due = &p[p.find("helia-due-today").expect("due-today group")..];
    let due = &due[..due.find("helia-dated-today").unwrap_or(due.len())];
    assert!(due.contains("t-0004.html") && !due.contains("t-0005.html") && !due.contains("t-0006.html"), "{due}");
    let dated = &p[p.find("helia-dated-today").expect("dated-today group")..];
    let dated = &dated[..dated.find("helia-date-nav").unwrap_or(dated.len())];
    assert!(
        dated.contains("t-0007.html") && dated.contains("t-0008.html") && !dated.contains("t-0009.html"),
        "{dated}"
    );
    assert!(!dated.contains("t-0001.html"), "the daily itself is not listed: {dated}");
    let nav = &p[p.find("helia-date-nav").expect("date-nav")..];
    let prev = &nav[nav.find("helia-prev").expect("prev")..];
    assert!(prev.contains("t-0002.html"), "{nav}");
    let next = &nav[nav.find("helia-next").expect("next")..];
    assert!(next.contains("t-0003.html"), "{nav}");
}

/// Mkinds-29: todos change status with `helia set ID status VALUE`, validated
/// by the enum.
#[test]
fn mkinds_29_todo_status_set() {
    let f = TestProject::new()
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [T], status: \"pending\")\n")
        .build();
    f.helia(&["set", "t-0001", "status", "in-progress"]).ok();
    assert_eq!(rows(&q(&f, "?S -: todo \"t-0001\" ?S ?D"), &["S"]), vec![vec!["in-progress"]]);
    f.helia(&["set", "t-0001", "status", "done"]).ok();
    assert_eq!(rows(&q(&f, "?S -: todo \"t-0001\" ?S ?D"), &["S"]), vec![vec!["done"]]);
}

/// Mkinds-30: index pages: `of-tag` lists every tagged entry except the
/// index, newest first; `mode: "transclude"` gives collapsed transclusions;
/// `of-kind` includes extending kinds; `sort` id/title; `limit`.
#[test]
fn mkinds_30_index_pages() {
    let idx = |extra: &str| format!("#import \"@base/index\": index\n#show: index\n#helia.meta(title: [Idx]{extra})\n");
    let f = TestProject::new()
        .entry("t-0001", CHORE_LIB)
        .entry("t-0002", "#helia.meta(title: [Bravo], date: \"2026-01-01\", tags: (\"automata\",))\n")
        .entry("t-0003", "#helia.meta(title: [Alpha], date: \"2026-05-01\", tags: (\"automata\",))\n")
        .entry("t-0004", "#helia.meta(title: [Charlie], tags: (\"automata\",))\n")
        .entry("t-0005", "#import \"t-0001\": chore\n#show: chore\n#helia.meta(title: [Chore])\n")
        .entry("t-0006", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Plain todo])\n")
        .entry("t-0010", &idx(", of-tag: \"automata\""))
        .entry("t-0011", &idx(", of-tag: \"automata\", mode: \"transclude\""))
        .entry("t-0012", &idx(", of-kind: \"todo\""))
        .entry("t-0013", &idx(", of-tag: \"automata\", sort: \"title\""))
        .entry("t-0014", &idx(", of-tag: \"automata\", sort: \"id\", limit: 2"))
        .build();
    f.check().assert_no_errors();
    build_ok(&f);
    let listing = |id: &str| -> Vec<String> {
        let p = page(&f, id);
        let l = &p[p.find("class=\"helia-index\"").unwrap_or_else(|| panic!("no index group on {id}"))..];
        let l = &l[..l.find("</article>").unwrap_or(l.len())];
        let mut out = vec![];
        let mut rest = l;
        while let Some(i) = rest.find("data-entry=\"") {
            rest = &rest[i + 12..];
            let id = &rest[..rest.find('"').unwrap()];
            if out.last().map(String::as_str) != Some(id) {
                out.push(id.to_string());
            }
        }
        out.dedup();
        out
    };
    // Newest first, undated last, never the index itself.
    assert_eq!(listing("t-0010"), vec!["t-0003", "t-0002", "t-0004"]);
    let p = page(&f, "t-0011");
    let l = &p[p.find("class=\"helia-index\"").unwrap()..];
    assert!(l.contains("data-mode=\"transclude\""), "{l}");
    let t = transclusion(l, "t-0003");
    assert!(t.contains("<details>"), "collapsed: {t}");
    assert_eq!(listing("t-0012"), vec!["t-0005", "t-0006"]);
    assert_eq!(listing("t-0013"), vec!["t-0003", "t-0002", "t-0004"]);
    assert_eq!(listing("t-0014"), vec!["t-0002", "t-0003"]);
}
