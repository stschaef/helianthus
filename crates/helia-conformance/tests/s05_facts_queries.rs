//! Conformance: facts and queries, per `docs/manual/facts-and-queries.md` and
//! the derived-relations part of `base/README.md`. Test IDs: `S5.1-NN`,
//! `S5.2-NN`, `S5.3-NN`, `Mfacts-NN`, `Rbase-NN`. The dialect itself is tested exhaustively in
//! `crates/helia-datalog/tests/semantics.rs`; here every feature gets one
//! end-to-end test through `helia query` or an entry's `helia.query`.

use helia_conformance::*;

// ------------------------------------------------------------------ helpers

/// `helia query PROGRAM --json`, asserting success.
#[track_caller]
fn q(f: &TempProject, prog: &str) -> Vec<Value> {
    let r = f.helia(&["query", prog, "--json"]);
    r.ok();
    r.json().as_array().cloned().unwrap_or_default()
}

/// `helia query PROGRAM`, asserting failure with `code` on stderr.
#[track_caller]
fn q_err(f: &TempProject, prog: &str, code: &str) -> String {
    let r = f.helia(&["query", prog, "--json"]);
    r.code(1);
    assert!(r.stderr.contains(code), "expected {code}:\n{}", r.stderr);
    r.stderr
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

/// A one-column result as a flat list.
fn col1(rs: &[Value], c: &str) -> Vec<String> {
    rs.iter().map(|r| cell(&r[c])).collect()
}

fn v(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

/// The `<body>` of a built page as visible text.
#[track_caller]
fn page_text(f: &TempProject, id: &str) -> String {
    html_text(&f.read(&format!("output/{id}.html")))
}

/// An empty project (only the base library) for pure-program queries.
fn empty() -> TempProject {
    TestProject::new().entry("t-0001", "#helia.meta(title: [Only])\n").build()
}

/// A project exercising every core relation.
fn core_project() -> TempProject {
    TestProject::new()
        .config(&format!("{DEFAULT_CONFIG}assets = [\"assets\"]\n"))
        .file("assets/pic.svg", "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
        .file("assets/w.js", "export default 1;\n")
        .entry(
            "t-0001",
            r##"#import "t-0002": helper
#helia.meta(title: [One], author: "Ada", date: "2026-09-20", tags: ("x", "y"), visibility: "draft", mood: "calm")
= Intro <intro>
Hello @t-0002 and @t-0002:sec. #helper
#helia.cite("t-0003")
#helia.transclude("t-0004")
#let a = helia.asset("pic.svg")
#let sh = helia.extern(name: "fk", args: (src: "string"), returns: "text", run: (command: ("fake-extern", "text")))
#sh("hi")
#helia.widget("counter", (n: 1))
"##,
        )
        .entry("t-0002", "#helia.meta(title: [Two], tags: (\"x\",))\n#let helper = [help]\n== Section <sec>\nText.\n")
        .entry(
            "t-0003",
            "#import \"@base/reference\": reference\n#show: reference\n#helia.meta(title: [A Paper], author: (\"A. Author\",), year: 2020)\n",
        )
        .entry("t-0004", "#helia.meta(title: [Four])\nChild.\n#helia.transclude(\"t-0005\")\n")
        .entry("t-0005", "#helia.meta(title: [Five], date: \"2026-09-22T08:00:00\")\nGrandchild.\n")
        .entry("t-0006", "#helia.meta(title: [Lonely])\n")
        .entry(
            "t-0007",
            "#import \"@base/widget\": widget\n#show: widget\n#helia.meta(title: [Counter], widget: \"counter\", source: helia.asset(\"w.js\"))\n",
        )
        .build()
}

// ------------------------------------------------------------------ 5.1 core relations

/// S5.1-01: entry, kind, title, author, date, tag, meta, visibility, path.
#[test]
fn s5_1_01_entry_metadata_relations() {
    let f = core_project();
    f.check().assert_no_errors();
    let t = |prog: &str, cols: &[&str]| rows(&q(&f, prog), cols);
    assert!(col1(&q(&f, "?X -: entry ?X"), "X").contains(&"t-0006".to_string()));
    assert_eq!(t("?K -: kind \"t-0003\" ?K", &["K"]), vec![v(&["reference"])]);
    assert_eq!(t("?K -: kind \"t-0001\" ?K", &["K"]), vec![v(&["note"])]);
    assert_eq!(t("?T -: title \"t-0001\" ?T", &["T"]), vec![v(&["One"])]);
    assert_eq!(t("?A -: author \"t-0001\" ?A", &["A"]), vec![v(&["Ada"])]);
    assert_eq!(
        t("?X, ?D -: date ?X ?D\norder by ?X", &["X", "D"]),
        vec![v(&["t-0001", "2026-09-20"]), v(&["t-0005", "2026-09-22T08:00:00"])]
    );
    assert_eq!(t("?T -: tag \"t-0001\" ?T", &["T"]), vec![v(&["x"]), v(&["y"])]);
    assert_eq!(t("?V -: meta \"t-0001\" \"mood\" ?V", &["V"]), vec![v(&["calm"])]);
    assert_eq!(t("?L -: visibility \"t-0001\" ?L", &["L"]), vec![v(&["draft"])]);
    assert_eq!(t("?L -: visibility \"t-0002\" ?L", &["L"]), vec![v(&["public"])]);
    assert_eq!(t("?P -: path \"t-0004\" ?P", &["P"]), vec![v(&["entries/t-0004.hel"])]);
}

/// S5.1-02: link, link-label, transclude, cites.
#[test]
fn s5_1_02_link_relations() {
    let f = core_project();
    let t = |prog: &str, cols: &[&str]| rows(&q(&f, prog), cols);
    assert_eq!(t("?A, ?B -: link ?A ?B, prefix ?A \"t-\"", &["A", "B"]), vec![v(&["t-0001", "t-0002"])]);
    assert_eq!(t("?A, ?B, ?L -: link-label ?A ?B ?L", &["A", "B", "L"]), vec![v(&["t-0001", "t-0002", "sec"])]);
    assert_eq!(
        t("?A, ?B -: transclude ?A ?B\norder by ?A", &["A", "B"]),
        vec![v(&["t-0001", "t-0004"]), v(&["t-0004", "t-0005"])]
    );
    assert_eq!(t("?A, ?K -: cites ?A ?K", &["A", "K"]), vec![v(&["t-0001", "t-0003"])]);
}

/// S5.1-03: import(from, to, name).
#[test]
fn s5_1_03_import_relation() {
    let f = core_project();
    let r = rows(&q(&f, "?B, ?N -: import \"t-0001\" ?B ?N"), &["B", "N"]);
    assert_eq!(r, vec![v(&["t-0002", "helper"])]);
    let r = rows(&q(&f, "?B, ?N -: import \"t-0003\" ?B ?N"), &["B", "N"]);
    assert_eq!(r, vec![v(&["@base/reference", "reference"])]);
}

/// S5.1-04: uses-widget, uses-extern, asset-ref (and widget-source, Mfacts).
#[test]
fn s5_1_04_widget_extern_asset_relations() {
    let f = core_project();
    let t = |prog: &str, cols: &[&str]| rows(&q(&f, prog), cols);
    assert_eq!(t("?W -: uses-widget \"t-0001\" ?W", &["W"]), vec![v(&["counter"])]);
    assert_eq!(t("?E -: uses-extern \"t-0001\" ?E", &["E"]), vec![v(&["fk"])]);
    let h = t("?H -: asset-ref \"t-0001\" ?H", &["H"]);
    assert_eq!(h.len(), 1, "{h:?}");
    assert!(h[0][0].len() == 64 && h[0][0].chars().all(|c| c.is_ascii_hexdigit()), "{h:?}");
    let ws: Vec<_> = t("?W -: widget-source ?W ?H", &["W"]).into_iter().filter(|r| !is_base_widget(&r[0])).collect();
    assert_eq!(ws, vec![v(&["counter"])]);
}

/// S5.1-05: heading(id, label, level, content), label(id, label).
#[test]
fn s5_1_05_heading_and_label_relations() {
    let f = TestProject::new().entry("t-0001", "#helia.meta(title: [H])\n= Intro <intro>\n== Unlabelled\n").build();
    let r = rows(&q(&f, "?L, ?N, ?C -: heading \"t-0001\" ?L ?N ?C\norder by ?N"), &["L", "N", "C"]);
    assert_eq!(r, vec![v(&["intro", "1", "Intro"]), v(&["", "2", "Unlabelled"])]);
    assert_eq!(rows(&q(&f, "?L -: label \"t-0001\" ?L"), &["L"]), vec![v(&["intro"])]);
}

/// S5.1-06, Mfacts-10, Rbase-11: derived relations backlink (links and
/// citations), ancestor (transitive transclusion), related (shared tag or
/// link either way, never reflexive), orphan (base entries and references
/// excluded), kind-ancestor, is-kind, sort-date.
#[test]
fn s5_1_06_derived_relations() {
    let f = core_project();
    let t = |prog: &str, cols: &[&str]| rows(&q(&f, prog), cols);
    assert_eq!(t("?F -: backlink \"t-0002\" ?F", &["F"]), vec![v(&["t-0001"])]);
    assert_eq!(t("?F -: backlink \"t-0003\" ?F", &["F"]), vec![v(&["t-0001"])], "citations are backlinks");
    assert_eq!(t("?B -: ancestor \"t-0001\" ?B\norder by ?B", &["B"]), vec![v(&["t-0004"]), v(&["t-0005"])]);
    let rel = t("?B -: related \"t-0001\" ?B\norder by ?B", &["B"]);
    assert_eq!(rel, vec![v(&["t-0002"])], "shared tag x and a link");
    assert!(t("?A -: related ?A ?A", &["A"]).is_empty(), "never reflexive");
    let orphans = t("?X -: orphan ?X\norder by ?X", &["X"]);
    // t-0003 is a reference (excluded), t-0002/4/5 are linked/transcluded.
    assert_eq!(orphans, vec![v(&["t-0001"]), v(&["t-0006"]), v(&["t-0007"])]);
    assert_eq!(t("?A -: kind-ancestor \"reference\" ?A", &["A"]), vec![v(&["note"])]);
    let isk = t("?K -: is-kind \"t-0003\" ?K\norder by ?K", &["K"]);
    assert_eq!(isk, vec![v(&["note"]), v(&["reference"])]);
    let sd = t("?X, ?D -: sort-date ?X ?D, prefix ?X \"t-000\"\norder by ?D desc, ?X\nlimit 3", &["X", "D"]);
    // One number, YYYYMMDD, for every kind of date: t-0003's year 2020 is 20200000; undated is 0.
    assert_eq!(sd, vec![v(&["t-0005", "20260922"]), v(&["t-0001", "20260920"]), v(&["t-0003", "20200000"])]);
}

/// S5.1-07, Rbase-02: derived relations are overridable by a project-local
/// `base/rules.dl`.
#[test]
fn s5_1_07_derived_relations_overridable() {
    let f = TestProject::new()
        .file("base/rules.dl", "% local prelude\nbacklink ?To ?From <- link ?From ?To\nspecial ?X <- tag ?X \"s\"\n")
        .entry("t-0001", "#helia.meta(title: [A], tags: (\"s\",))\n@t-0002\n")
        .entry("t-0002", "#helia.meta(title: [B])\n")
        .build();
    assert_eq!(col1(&q(&f, "?X -: special ?X"), "X"), v(&["t-0001"]));
    assert_eq!(col1(&q(&f, "?X -: backlink \"t-0002\" ?X"), "X"), v(&["t-0001"]));
    // The shipped `related` rules are replaced, not merged.
    assert!(q(&f, "?A, ?B -: related ?A ?B").is_empty());
}

/// S5.1-08: no relation is derived from filesystem timestamps: facts are
/// identical whatever the files' modification times (and wherever the
/// project lives).
#[test]
fn s5_1_08_facts_independent_of_timestamps() {
    let mk = || core_project();
    let a = mk();
    let b = mk();
    for rel in b.list("entries") {
        let st = std::process::Command::new("touch")
            .args(["-d", "2001-01-01 00:00:00"])
            .arg(b.path(&format!("entries/{rel}")))
            .status()
            .expect("touch");
        assert!(st.success());
    }
    a.build(&[]);
    b.build(&[]);
    assert_eq!(a.read("output/facts.json"), b.read("output/facts.json"));
    for id in ["t-0001", "t-0005"] {
        assert_eq!(a.read(&format!("output/{id}.json")), b.read(&format!("output/{id}.json")));
    }
}

/// S5.1-09: kind-declared relations extend the core set.
#[test]
fn s5_1_09_kind_relations_extend_the_set() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [K])\n#let bug = helia.kind(name: \"bug\", fields: (severity: (enum: (\"low\", \"high\"))), relations: (bug-severity: (\"severity\",)))\n",
        )
        .entry("t-0002", "#import \"t-0001\": bug\n#show: bug\n#helia.meta(title: [Crash], severity: \"high\")\n")
        .build();
    assert_eq!(rows(&q(&f, "?X, ?S -: bug-severity ?X ?S"), &["X", "S"]), vec![v(&["t-0002", "high"])]);
}

// ------------------------------------------------------------------ 5.2 dialect

/// S5.2-01, Mfacts-05: stratified negation (`not`).
#[test]
fn s5_2_01_stratified_negation() {
    let f = core_project();
    let r = col1(&q(&f, "?X -: tag ?X \"x\", not tag ?X \"y\""), "X");
    assert_eq!(r, v(&["t-0002"]));
}

/// S5.2-02, Mfacts-14: recursion through negation is
/// E-DATALOG-UNSTRATIFIABLE.
#[test]
fn s5_2_02_unstratifiable() {
    let f = empty();
    q_err(&f, "p ?X <- entry ?X, not q ?X\nq ?X <- entry ?X, not p ?X\n?X -: p ?X", "E-DATALOG-UNSTRATIFIABLE");
}

/// S5.2-03, Mfacts-07: aggregates count, sum, min, max, first/last by, in
/// query heads and rule heads.
#[test]
fn s5_2_03_aggregates() {
    let f = empty();
    let facts = "v \"a\" \"x\" 3. v \"a\" \"y\" 5. v \"a\" \"z\" 4. v \"b\" \"w\" 2.5.\n";
    let agg = |a: &str| rows(&q(&f, &format!("{facts}?K, ?R = {a} -: v ?K ?X ?N")), &["K", "R"]);
    assert_eq!(agg("count ?X"), vec![v(&["a", "3"]), v(&["b", "1"])]);
    assert_eq!(agg("sum ?N"), vec![v(&["a", "12"]), v(&["b", "2.5"])]);
    assert_eq!(agg("min ?N"), vec![v(&["a", "3"]), v(&["b", "2.5"])]);
    assert_eq!(agg("max ?N"), vec![v(&["a", "5"]), v(&["b", "2.5"])]);
    assert_eq!(agg("first ?X by ?N"), vec![v(&["a", "x"]), v(&["b", "w"])]);
    assert_eq!(agg("last ?X by ?N"), vec![v(&["a", "y"]), v(&["b", "w"])]);
    // Rule-head form.
    let r = rows(&q(&f, &format!("{facts}n ?K (count ?X) <- v ?K ?X ?N\n?K, ?C -: n ?K ?C")), &["K", "C"]);
    assert_eq!(r, vec![v(&["a", "3"]), v(&["b", "1"])]);
    let r = rows(&q(&f, &format!("{facts}top ?K (last ?X by ?N) <- v ?K ?X ?N\n?K, ?T -: top ?K ?T")), &["K", "T"]);
    assert_eq!(r, vec![v(&["a", "y"]), v(&["b", "w"])]);
}

/// S5.2-03b, Mfacts-07: `collect` gives an array (manual). Deviation: the
/// helia-datalog README documents a provisional joined string.
#[test]
fn s5_2_03b_collect() {
    let f = empty();
    let r = q(&f, "v \"a\" \"y\". v \"a\" \"x\".\n?K, ?S = collect ?X -: v ?K ?X");
    // helia-datalog README ("Provisional: collect returns a joined string").
    assert_eq!(rows(&r, &["K", "S"]), vec![v(&["a", "x, y"])]);
}

/// S5.2-04, Mfacts-06: comparisons on numbers (ints and floats mix), dates,
/// datetimes (a date is midnight), strings; a string that parses as a date
/// compares as one; incomparable values fail except `!=`.
#[test]
fn s5_2_04_comparisons() {
    let f = empty();
    let one = |p: &str| col1(&q(&f, p), "V");
    assert_eq!(one("v 1. v 2.5. v 10. v 3.\n?V -: v ?V, ?V > 2\norder by ?V"), v(&["2.5", "3", "10"]));
    assert_eq!(one("v 3. v 4.\n?V -: v ?V, ?V == 3.0"), v(&["3"]));
    assert_eq!(one("v 3. v 4.\n?V -: v ?V, ?V = 4"), v(&["4"]));
    assert_eq!(one("v \"b\". v \"a\". v \"c\".\n?V -: v ?V, ?V >= \"b\"\norder by ?V"), v(&["b", "c"]));
    assert_eq!(
        one("v 2026-09-24T10:30:00. v 2026-09-24T09:00.\n?V -: v ?V, ?V > 2026-09-24T09:30"),
        v(&["2026-09-24T10:30:00"])
    );
    // A datetime on the build date is after the date (midnight).
    assert_eq!(one("v 2026-09-24T10:30. v 2026-09-23.\n?V -: v ?V, ?V < today"), v(&["2026-09-23"]));
    // A string that parses as a date compares as a date; others fail.
    assert_eq!(
        one("v \"2026-09-02\". v \"abc\". v \"\". v 2026-10-01.\n?V -: v ?V, ?V < 2026-09-10"),
        v(&["2026-09-02"])
    );
    // `!=` holds for incomparable values.
    let ne = one("v \"\". v 2026-10-01.\n?V -: v ?V, ?V != today\norder by ?V");
    assert_eq!(ne.len(), 2, "{ne:?}");
    // The manual's example: a todo without due date is not overdue.
    let g = TestProject::new()
        .entry("t-0001", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [NoDue])\n")
        .entry("t-0002", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Late], due: \"2026-09-01\")\n")
        .build();
    assert_eq!(col1(&q(&g, "?X -: todo ?X ?S ?Due, ?Due < today"), "X"), v(&["t-0002"]));
}

/// S5.2-05, Mfacts-05: string predicates prefix, contains, regex (and their
/// negations).
#[test]
fn s5_2_05_string_predicates() {
    let f = empty();
    let one = |p: &str| col1(&q(&f, p), "V");
    let facts = "v \"apple\". v \"banana\". v \"apricot\".\n";
    assert_eq!(one(&format!("{facts}?V -: v ?V, prefix ?V \"ap\"\norder by ?V")), v(&["apple", "apricot"]));
    assert_eq!(one(&format!("{facts}?V -: v ?V, contains ?V \"nan\"")), v(&["banana"]));
    assert_eq!(one(&format!("{facts}?V -: v ?V, regex ?V \"^a.*t$\"")), v(&["apricot"]));
    assert_eq!(one(&format!("{facts}?V -: v ?V, not prefix ?V \"ap\"")), v(&["banana"]));
}

/// S5.2-06, Mfacts-06: date arithmetic: date-add, days-between, today, `+`
/// and `-` with days, `d1 - d2` in days; `+ - *` on numbers.
#[test]
fn s5_2_06_date_arithmetic() {
    let f = empty();
    let one = |p: &str| col1(&q(&f, p), "D");
    assert_eq!(one("?D -: ?D = date-add today 7"), v(&["2026-10-01"]));
    assert_eq!(one("?D -: ?D = days-between 2026-09-01 2026-09-24"), v(&["23"]));
    assert_eq!(one("?D -: ?D = today"), v(&["2026-09-24"]));
    assert_eq!(one("?D -: ?D = 2026-09-24 + 3"), v(&["2026-09-27"]));
    assert_eq!(one("?D -: ?D = 2026-09-24 - 2026-09-20"), v(&["4"]));
    assert_eq!(one("?D -: ?D = 2 * 3 + 1"), v(&["7"]));
}

/// S5.2-07, Mfacts-08: `order by` (several keys, desc/asc) and `limit`;
/// with aggregates, ordering by result columns.
#[test]
fn s5_2_07_order_and_limit() {
    let f = empty();
    let facts = "v \"a\" 2. v \"b\" 1. v \"c\" 2. v \"d\" 3.\n";
    let r = rows(&q(&f, &format!("{facts}?K, ?N -: v ?K ?N\norder by ?N desc, ?K asc\nlimit 3")), &["K", "N"]);
    assert_eq!(r, vec![v(&["d", "3"]), v(&["a", "2"]), v(&["c", "2"])]);
    let r = rows(&q(&f, &format!("{facts}?N, ?C = count ?K -: v ?K ?N\norder by ?C desc, ?N\nlimit 1")), &["N", "C"]);
    assert_eq!(r, vec![v(&["2", "2"])]);
}

/// Mfacts-08: rows without `order by` come in a stable, deterministic order.
#[test]
fn mfacts_08_stable_order_without_order_by() {
    let f = core_project();
    let a = f.helia(&["query", "?X, ?T -: tag ?X ?T", "--json"]);
    let b = f.helia(&["query", "?X, ?T -: tag ?X ?T", "--json"]);
    assert_eq!(a.stdout, b.stdout);
}

/// S5.2-08: Forester-style syntax: the design's example query (upcoming
/// pending todos of a project, minus the icebox) runs verbatim.
#[test]
fn s5_2_08_spec_example_query() {
    let todo =
        |t: &str, extra: &str| format!("#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [{t}]{extra})\n");
    let f = TestProject::new()
        .entry("t-0001", &todo("Soon", ", due: \"2026-09-28\", tags: (\"project-a\",)"))
        .entry("t-0002", &todo("Iced", ", due: \"2026-09-26\", tags: (\"project-a\", \"icebox\")"))
        .entry("t-0003", &todo("Far", ", due: \"2026-12-01\", tags: (\"project-a\",)"))
        .entry("t-0004", &todo("Sooner", ", due: \"2026-09-25\", tags: (\"project-a\",)"))
        .entry("t-0005", &todo("Done", ", status: \"done\", due: \"2026-09-25\", tags: (\"project-a\",)"))
        .build();
    let prog = "?X, ?Due -:\n  todo ?X \"pending\" ?Due,\n  tag ?X \"project-a\",\n  not tag ?X \"icebox\",\n  ?Due <= date-add today 7\norder by ?Due\nlimit 20";
    assert_eq!(col1(&q(&f, prog), "X"), v(&["t-0004", "t-0001"]));
    // A derived rule (`overdue`), with a query.
    let prog = "overdue ?X ?Due <- todo ?X \"pending\" ?Due, ?Due < date-add today 3\n?X -: overdue ?X ?D\norder by ?X";
    assert_eq!(col1(&q(&f, prog), "X"), v(&["t-0002", "t-0004"]));
}

/// Mfacts-02, Mfacts-03: comments `%` and `//`, statements ending with `.`,
/// Forester `'{text}` strings, escapes, facts in programs.
#[test]
fn mfacts_02_lexical_syntax() {
    let f = core_project();
    let r = col1(&q(&f, "% a comment\n// another\n?X -: tag ?X '{x}, // trailing\n  tag ?X \"y\"."), "X");
    assert_eq!(r, v(&["t-0001"]));
    let g = empty();
    let r = q(&g, "v \"a\\\"b\\\\c\\td\\ne\".\n?V -: v ?V");
    assert_eq!(r[0]["V"], json!("a\"b\\c\td\ne"));
    let r = rows(&q(&g, "color \"a\" \"red\"\ncolor \"b\" \"blue\".\n?X, ?C -: color ?X ?C"), &["X", "C"]);
    assert_eq!(r, vec![v(&["a", "red"]), v(&["b", "blue"])]);
}

/// Mfacts-03: terms: wildcards `_` and `?_`, numbers (negative, float),
/// booleans, dates, datetimes; relation names containing `-`.
#[test]
fn mfacts_03_terms() {
    let f = empty();
    assert_eq!(col1(&q(&f, "v \"x\" 1.\n?A -: v ?A _, v ?A ?_"), "A"), v(&["x"]));
    let r = q(&f, "v 42. v -3. v 2.5.\n?V -: v ?V\norder by ?V");
    assert_eq!(r.iter().map(|r| r["V"].clone()).collect::<Vec<_>>(), vec![json!(-3), json!(2.5), json!(42)]);
    let r = q(&f, "v true. v false.\n?V -: v ?V, ?V = true");
    assert_eq!(r, vec![json!({"V": true})]);
    assert_eq!(col1(&q(&f, "my-rel \"a\" 2026-09-24T10:30.\n?D -: my-rel \"a\" ?D"), "D"), v(&["2026-09-24T10:30:00"]));
    // A core relation with a dash.
    assert!(!q(&f, "?K, ?P -: kind-of ?K ?P").is_empty());
}

/// Mfacts-04: a string constant matches a string, an entry ID or a label
/// with the same text.
#[test]
fn mfacts_04_string_matches_entry_and_label() {
    let f = core_project();
    assert_eq!(col1(&q(&f, "?Y -: link \"t-0001\" ?Y"), "Y"), v(&["t-0002"]));
    assert_eq!(col1(&q(&f, "?X -: label ?X \"sec\""), "X"), v(&["t-0002"]));
    // An entry-valued variable joins with a string with the same text.
    assert_eq!(col1(&q(&f, "s \"t-0002\".\n?X -: s ?X, title ?X ?T"), "X"), v(&["t-0002"]));
}

/// S5.2-09, Mfacts-12: rule sets are values exported from one entry,
/// imported by others and included in their programs; programs may be
/// strings or raw blocks; results are arrays of dictionaries keyed by the
/// head's variables.
#[test]
fn s5_2_09_rule_sets_as_values_and_results() {
    let rules = "#helia.meta(title: [Rules])\n#let overdue = ```\noverdue ?X ?Due <- todo ?X \"pending\" ?Due, ?Due < today\n```\n";
    let user = r##"#import "t-0001": overdue
#helia.meta(title: [Dashboard])
#let late = helia.query(overdue.text + "\n?X, ?D -: overdue ?X ?D\norder by ?X")
#for r in late [ROW(#r.X|#r.D|#type(r) |#r.keys().join(",")) ]
#let raw = helia.query(```
?N = count ?X -: entry ?X, prefix ?X "t-"
```)
#for r in raw [COUNT=#r.N TYPE-N=#type(r.N) END]
"##;
    let f = TestProject::new()
        .entry("t-0001", rules)
        .entry("t-0002", user)
        .entry("t-0003", "#import \"@base/todo\": todo\n#show: todo\n#helia.meta(title: [Late], due: \"2026-09-01\")\n")
        .build();
    f.check().assert_no_errors();
    f.build(&[]).ok();
    let t = page_text(&f, "t-0002");
    assert!(t.contains("ROW(t-0003|") && t.contains("datetime") && t.contains("2026"), "dates are typed: {t}");
    assert!(t.contains("dictionary") && t.contains("|X,D)"), "{t}");
    assert!(t.contains("COUNT=3") && t.contains("int"), "{t}");
}

/// S5.2-10, Mfacts-13: `shape` declares column types; a result that does not
/// fit is E-QUERY-SHAPE; with a matching shape the entry is clean.
#[test]
fn s5_2_10_shape() {
    let src = "#helia.meta(title: [S])\n#let bad = helia.query(\"?X -: entry ?X\", (X: \"number\"))\n";
    let f = TestProject::new()
        .entry("t-0001", src)
        .entry("t-0002", "#helia.meta(title: [S2])\n#let ok = helia.query(\"?X -: entry ?X\", (X: \"entry-ref\"))\n#for r in ok [#r.X]\n")
        .build();
    let d = f.check();
    d.expect_at("E-QUERY-SHAPE", "error", "t-0001", src, "helia.query(\"?X -: entry ?X\", (X: \"number\"))");
    assert!(d.0.iter().all(|x| x.entry.as_deref() != Some("t-0002")), "{d:#?}");
}

/// S5.2-11, Mfacts-14: E-DATALOG-PARSE (with a byte range into the program)
/// and E-DATALOG-UNSAFE (a variable only under negation, in a comparison or
/// in the head) through `helia query`.
#[test]
fn s5_2_11_datalog_errors_via_helia_query() {
    let f = empty();
    let e = q_err(&f, "?X -: entry ?X ((", "E-DATALOG-PARSE");
    assert!(e.contains("15..16"), "{e}");
    q_err(&f, "?X -: not tag ?X \"a\"", "E-DATALOG-UNSAFE");
    q_err(&f, "?X -: entry ?Y, ?X > 3", "E-DATALOG-UNSAFE");
    q_err(&f, "p ?X ?Y <- entry ?X\n?X -: p ?X ?Z", "E-DATALOG-UNSAFE");
}

/// Mfacts-14: Datalog errors in an entry's program are diagnostics of that
/// entry, spanning the query in the entry's source.
#[test]
fn mfacts_14b_datalog_error_span_in_entry() {
    let src =
        "#helia.meta(title: [Bad query])\nSome text before the query.\n#let p = helia.query(\"?X -: entry ?X ((\")\n";
    let f = TestProject::new().entry("t-0001", src).build();
    let d = f.check();
    let e = d.expect("E-DATALOG-PARSE", "error");
    assert_eq!(e.entry.as_deref(), Some("t-0001"));
    assert!(e.line.is_some(), "a line/column in the entry: {e:#?}");
    d.expect_at("E-DATALOG-PARSE", "error", "t-0001", src, "\"?X -: entry ?X ((\"");
}

/// Mfacts-14: the error codes of entry programs are reported by `helia check`.
#[test]
fn mfacts_14_datalog_error_codes_in_entries() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [P])\n#let p = helia.query(\"?X -: entry ?X ((\")\n")
        .entry("t-0002", "#helia.meta(title: [U])\n#let p = helia.query(\"?X -: not tag ?X \\\"a\\\"\")\n")
        .entry("t-0003", "#helia.meta(title: [S])\n#let p = helia.query(\"p ?X <- entry ?X, not q ?X\\nq ?X <- entry ?X, not p ?X\\n?X -: p ?X\")\n")
        .build();
    let (run, d) = f.check_with(&[]);
    run.code(1);
    for (id, code) in
        [("t-0001", "E-DATALOG-PARSE"), ("t-0002", "E-DATALOG-UNSAFE"), ("t-0003", "E-DATALOG-UNSTRATIFIABLE")]
    {
        assert!(
            d.with_code(code).iter().any(|x| x.entry.as_deref() == Some(id) && x.severity == "error"),
            "{code} on {id}: {d:#?}"
        );
    }
}

// ------------------------------------------------------------------ 5.3 stratification

/// S5.3-01, S5.3-02: facts come from the first pass, in which
/// `helia.query` returns no rows and `helia.backlinks` an empty array: a
/// link made from a query result or a backlink is not a `link` fact; the
/// second pass sees the complete database (S5.3-04).
#[test]
fn s5_3_01_first_pass_queries_are_empty() {
    let f = TestProject::new()
        .entry(
            "t-0001",
            "#helia.meta(title: [Q], tags: (\"s\",))\n#for r in helia.query(\"?X -: tag ?X \\\"t\\\"\") [QLINK #helia.link(r.X) ]\n#for b in helia.backlinks() [BLINK #helia.link(b) ]\n",
        )
        .entry("t-0002", "#helia.meta(title: [Tagged], tags: (\"t\",))\n")
        .entry("t-0003", "#helia.meta(title: [Linker])\n@t-0001\n")
        .build();
    f.check().assert_no_errors();
    let links = rows(&q(&f, "?A, ?B -: link ?A ?B, prefix ?A \"t-\""), &["A", "B"]);
    assert_eq!(links, vec![v(&["t-0003", "t-0001"])]);
    f.build(&[]).ok();
    let t = page_text(&f, "t-0001");
    assert!(t.contains("QLINK Tagged") && t.contains("BLINK Linker"), "second pass sees all facts: {t}");
}

/// S5.3-03: the checker rejects a `helia.meta` or `helia.kind` whose
/// fields depend on a query result (E-STRATIFY).
#[test]
fn s5_3_03_stratify() {
    let m = "#let n = helia.query(\"?X -: entry ?X\").len()\n#helia.meta(title: [Count], tags: (str(n),))\n";
    let k = "#helia.meta(title: [K])\n#let rows = helia.query(\"?X -: entry ?X\")\n#let k = helia.kind(name: \"dyn\", fields: (x: (type: \"string\", default: str(rows.len()))))\n";
    let bl = "#let b = helia.backlinks()\n#if b.len() > 0 { helia.meta(title: [Popular]) } else { helia.meta(title: [Unpopular]) }\n";
    let f = TestProject::new()
        .entry("t-0001", m)
        .entry("t-0002", k)
        .entry("t-0003", bl)
        .entry("t-0004", "#helia.meta(title: [Fine])\n#for r in helia.query(\"?X -: entry ?X\") [#r.X]\n")
        .build();
    let d = f.check();
    d.expect_at("E-STRATIFY", "error", "t-0001", m, "(str(n),)");
    assert!(d.with_code("E-STRATIFY").iter().any(|x| x.entry.as_deref() == Some("t-0002")), "helia.kind: {d:#?}");
    assert!(
        d.with_code("E-STRATIFY").iter().any(|x| x.entry.as_deref() == Some("t-0003")),
        "control dependence: {d:#?}"
    );
    assert!(d.0.iter().all(|x| x.entry.as_deref() != Some("t-0004")), "{d:#?}");
}

/// S5.3-05, Mfacts-15: query results are memoized on the hashes of the
/// relations they read: an edit that changes no `tag` fact leaves a tag
/// query's entry un-re-run; adding a tag re-runs it.
#[test]
fn s5_3_05_query_memo_on_relation_hashes() {
    let tf = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Dash])\n#for r in helia.query(\"?X -: tag ?X \\\"a\\\"\") [#r.X]\n")
        .entry("t-0002", "#helia.meta(title: [Two], tags: (\"a\",))\n")
        .entry("t-0003", "#helia.meta(title: [Three])\n")
        .build();
    let mut f = tf.open();
    let r = f.build(None);
    assert_eq!(r.errors, 0, "{:#?}", r.diagnostics);
    events(&f);
    // Add a link (changes `link`, not `tag`).
    tf.write("entries/t-0003.hel", "#helia.meta(title: [Three])\n@t-0002\n");
    f.apply_changes(&[tf.path("entries/t-0003.hel")]);
    f.build(None);
    let ev = events(&f);
    let e2 = events_of(&ev, "elab2");
    assert!(!e2.contains(&"t-0001".to_string()), "tag query not re-run: {ev:?}");
    // Add a tag: the query's entry re-runs.
    tf.write("entries/t-0003.hel", "#helia.meta(title: [Three], tags: (\"a\",))\n@t-0002\n");
    f.apply_changes(&[tf.path("entries/t-0003.hel")]);
    f.build(None);
    let ev = events(&f);
    assert!(events_of(&ev, "elab2").contains(&"t-0001".to_string()), "{ev:?}");
}

/// S5.3-06, Mfacts-15: a query mentioning `today` marks its entry
/// date-dependent (its sidecar records the build date; others do not).
#[test]
fn s5_3_06_today_marks_entry_date_dependent() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [Due])\n#let r = helia.query(\"?X -: date ?X ?D, ?D < today\")\n")
        .entry("t-0002", "#helia.meta(title: [Static])\n#let r = helia.query(\"?X -: entry ?X\")\n")
        .build();
    f.build(&[]).ok();
    assert_eq!(f.read_json("output/t-0001.json")["today"], json!("2026-09-24"));
    assert!(f.read_json("output/t-0002.json").get("today").is_none());
    // A different build date re-renders it and updates the sidecar.
    f.helia_env(&["build"], &[("HELIA_TODAY", "2026-10-01")]).ok();
    assert_eq!(f.read_json("output/t-0001.json")["today"], json!("2026-10-01"));
}
