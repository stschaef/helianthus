//! End-to-end checks of the base library: every base kind
//! fixture in `fixtures/base` elaborates without diagnostics in both passes
//! and renders to a snapshot; the kind fixtures in `fixtures/kinds` resolve
//! inheritance as documented in their headers.
//!
//! Off by default. To enable, add to this crate's
//! Cargo.toml:
//!
//! ```toml
//! [dependencies]
//! helia-elab = { workspace = true, optional = true }
//! helia-render = { workspace = true, optional = true }
//! [features]
//! integration = ["datalog", "dep:helia-elab", "dep:helia-render"]
//! ```
//!
//! then run `cargo test -p helia-base-tests --features integration -- --ignored`.
#![cfg(feature = "integration")]

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_base_tests::{base_entries, helia_files, repo_root};
use helia_core::*;
use helia_datalog::{Engine, FactStore};
use helia_testing::{StubHost, StubRenderCtx, normalize_html, pin_time};

/// Base entries in dependency order.
const BASE_ORDER: &[&str] = &[
    "note",
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "example",
    "remark",
    "proof",
    "todo",
    "clock",
    "daily",
    "weekly",
    "journal",
    "reference",
    "widget",
    "extern-preamble",
    "index",
    "latex",
    "katex",
    "graphviz",
    "shell",
    "python",
    "agda-check",
    "typst",
    "actions",
];

/// First-pass results accumulated so far: exports, kinds, entry infos, facts.
#[derive(Default)]
struct World {
    sources: BTreeMap<EntryId, Arc<str>>,
    imports: BTreeMap<(EntryId, Symbol), Value>,
    kinds: BTreeMap<Symbol, Arc<KindSpec>>,
    infos: BTreeMap<EntryId, EntryInfo>,
    facts: BTreeMap<EntryId, Vec<Fact>>,
    modules: BTreeMap<EntryId, Module>,
}

impl World {
    fn host(&self, store: Option<Arc<(Engine, FactStore)>>) -> StubHost {
        let mut h = StubHost::new();
        h.sources = self.sources.clone();
        h.imports = self.imports.clone();
        h.kinds = self.kinds.clone();
        h.infos = self.infos.clone();
        for (dir, name, mime) in [("base", "counter.js", "text/javascript"), ("kinds", "cover.svg", "image/svg+xml")] {
            let bytes = std::fs::read(repo_root().join("fixtures").join(dir).join("assets").join(name)).unwrap();
            h = h.with_asset(name, &bytes, mime);
        }
        h.extern_fn = Some(Box::new(fake_toolchain));
        if let Some(db) = store {
            h.query_fn =
                Some(Box::new(move |program: &str| db.0.run(&db.1, program, None, Date::new(2026, 9, 24).unwrap())));
        }
        h
    }

    /// Elaborate `id` in the first pass and record what it exports.
    fn add(&mut self, id: &str, src: &str) -> Vec<Diagnostic> {
        let id = EntryId::new(id);
        self.sources.insert(id.clone(), Arc::from(src));
        let host = self.host(None);
        let m = helia_elab::elaborate(&host, &id, src, Pass::Facts);
        for (name, v) in &m.exports {
            self.imports.insert((id.clone(), name.clone()), v.clone());
            if let Value::Func(f) = v
                && let FuncRepr::Kind(spec) = &f.repr
            {
                self.kinds.insert(spec.name.clone(), spec.clone());
            }
        }
        self.infos.insert(
            id.clone(),
            EntryInfo {
                id: id.clone(),
                title: None,
                kind: m.kind.clone(),
                labels: Default::default(),
                visibility: None,
            },
        );
        self.facts.insert(id.clone(), m.facts.clone());
        let diags = m.diagnostics.clone();
        self.modules.insert(id, m);
        diags
    }

    fn database(&self) -> Arc<(Engine, FactStore)> {
        let rules = std::fs::read_to_string(repo_root().join("base/rules.dl")).unwrap();
        let mut eng = Engine::new();
        eng.define_rules(Hash::of(rules.as_bytes()), &rules).unwrap();
        let mut st = FactStore::new();
        for f in self.facts.values().flatten() {
            st.insert(f.clone());
        }
        Arc::new((eng, st))
    }
}

/// Answer data externs by running the base helper scripts in fake mode
/// (`HELIA_FAKE_TOOLS=1`), so the fixtures exercise the real scripts.
fn fake_toolchain(req: &ExternRequest) -> Result<ExternResult, Diagnostic> {
    use std::io::Write;
    let RunSpec::Command { command, stdout, .. } = &req.spec.run else {
        return Err(Diagnostic::error(codes::E_EXTERN, "in-process extern in a base fixture"));
    };
    let mut child = std::process::Command::new(helia_base_tests::base_bin().join(&command[0]))
        .args(&command[1..])
        .env("HELIA_FAKE_TOOLS", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Diagnostic::error(codes::E_EXTERN, format!("{}: {e}", command[0])))?;
    child.stdin.take().unwrap().write_all(req.stdin.as_deref().unwrap_or("").as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    if !out.status.success() {
        return Err(Diagnostic::error(codes::E_EXTERN, String::from_utf8_lossy(&out.stderr).into_owned()));
    }
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    Ok(match stdout.as_str() {
        "json" => ExternResult::Json(Value::from_json(
            &serde_json::from_str(&text).map_err(|e| Diagnostic::error(codes::E_EXTERN_OUTPUT, e.to_string()))?,
        )),
        "svg" => ExternResult::Svg(text.into()),
        "html" => ExternResult::Html(text.into()),
        _ => ExternResult::Text(text.into()),
    })
}

fn errors(diags: &[Diagnostic]) -> Vec<&Diagnostic> {
    diags.iter().filter(|d| d.severity == Severity::Error).collect()
}

fn base_world() -> World {
    let mut w = World::default();
    for name in BASE_ORDER {
        let src = std::fs::read_to_string(base_entries().join(format!("{name}.hel"))).unwrap();
        let diags = w.add(&format!("@base/{name}"), &src);
        assert!(errors(&diags).is_empty(), "@base/{name}: {diags:#?}");
    }
    w
}

/// Elaborate every entry of a fixture project in the first pass, twice: the
/// second round sees every entry's info (kinds of later entries decide
/// whether `@key` is a citation), as a real host would.
fn load(w: &mut World, fixture: &str) -> Vec<EntryId> {
    load_once(w, fixture);
    load_once(w, fixture)
}

fn load_once(w: &mut World, fixture: &str) -> Vec<EntryId> {
    let mut ids = Vec::new();
    for p in helia_files(&repo_root().join("fixtures").join(fixture).join("entries")) {
        let id = p.file_stem().unwrap().to_string_lossy().into_owned();
        let src = std::fs::read_to_string(&p).unwrap();
        let diags = w.add(&id, &src);
        assert!(errors(&diags).is_empty(), "{id} (pass 1): {diags:#?}");
        ids.push(EntryId::new(&id));
    }
    ids
}

#[test]
#[ignore = "needs helia-elab"]
fn base_entries_elaborate() {
    let w = base_world();
    for k in ["note", "theorem", "todo", "daily", "reference", "widget", "index"] {
        assert!(w.kinds.contains_key(&Symbol::new(k)), "kind {k} not declared");
    }
    let todo = &w.kinds[&Symbol::new("todo")];
    assert_eq!(todo.extends.as_ref().map(|s| s.as_str()), Some("note"));
    assert!(todo.relations.iter().any(|r| r.name.as_str() == "todo"));
    assert!(todo.skeletons.contains_key(&Symbol::new("with-due")));
    assert!(todo.field("visibility").is_some(), "inherited from note");
    assert!(w.kinds[&Symbol::new("note")].pdf.preamble.as_deref().is_some_and(|p| p.contains("#set page(")));
}

#[test]
#[ignore = "needs helia-elab"]
fn base_fixtures_elaborate_and_render() {
    pin_time();
    let mut w = base_world();
    let ids = load(&mut w, "base");
    let db = w.database();
    let host = w.host(Some(db));
    let mut pages = BTreeMap::new();
    let mut ctx = StubRenderCtx::default();
    for id in &ids {
        let src = w.sources[id].clone();
        let m = helia_elab::elaborate(&host, id, &src, Pass::Render { target: Target::Html });
        assert!(m.diagnostics.is_empty(), "{id} (pass 2): {:#?}", m.diagnostics);
        let page = m.page.clone().unwrap_or_else(|| panic!("{id}: no page"));
        if let Some(t) = &m.transcluded {
            ctx.children.insert(id.clone(), Arc::new(t.clone()));
        }
        if let Some(Value::Content(c)) = m.meta.get("title")
            && let Some(t) = c.as_inlines()
        {
            ctx.titles.insert(id.clone(), t);
        }
        pages.insert(id.clone(), page);
    }
    for (id, page) in &pages {
        let out = helia_render::render_page(page, id, &ctx, &helia_render::RenderOpts::default());
        assert!(errors(&out.diagnostics).is_empty(), "{id}: {:#?}", out.diagnostics);
        helia_testing::insta::assert_snapshot!(format!("base-{id}"), normalize_html(&out.body_html));
    }
}

#[test]
#[ignore = "needs helia-elab"]
fn base_fixtures_render_for_pdf() {
    let mut w = base_world();
    let ids = load(&mut w, "base");
    let host = w.host(Some(w.database()));
    for id in &ids {
        let src = w.sources[id].clone();
        let m = helia_elab::elaborate(&host, id, &src, Pass::Render { target: Target::Pdf });
        assert!(m.diagnostics.is_empty(), "{id} (pdf): {:#?}", m.diagnostics);
        assert!(m.page.is_some(), "{id}: no pdf page");
    }
}

#[test]
#[ignore = "needs helia-elab"]
fn kind_fixtures_resolve_inheritance() {
    let mut w = base_world();
    load(&mut w, "kinds");
    let cp = &w.kinds[&Symbol::new("conference-paper")];
    let names: Vec<&str> = cp.fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        ["title", "author", "date", "tags", "visibility", "taxon", "venue", "coauthors", "stage", "deadline"],
        "parent fields first, overrides and additions after"
    );
    assert_eq!(cp.field("stage").unwrap().default, Some(Value::str("drafting")));
    let rels: Vec<&str> = cp.relations.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(rels, ["paper", "deadline"]);
    assert!(cp.skeletons.contains_key(&Symbol::new("submitted")), "inherited skeleton");
    assert!(cp.layouts.transcluded.is_some());
    let bug = &w.kinds[&Symbol::new("bug")];
    assert!(bug.relations.iter().any(|r| r.name.as_str() == "todo"), "inherits todo relation from @base/todo");
    assert!(bug.skeletons.contains_key(&Symbol::new("with-due")));

    let has = |f: Fact| w.facts.values().flatten().any(|g| *g == f);
    let e = |s: &str| Term::Entry(EntryId::new(s));
    assert!(has(Fact::new("paper", [e("kin-0003"), Term::str("unsubmitted"), Term::str("idea")])));
    assert!(has(Fact::new("paper", [e("kin-0004"), Term::str("POPL"), Term::str("drafting")])));
    assert!(has(Fact::new("deadline", [e("kin-0004"), Term::Date(Date::new(2026, 7, 10).unwrap())])));
    assert!(has(Fact::new("bug", [e("kin-0008"), Term::str("parser")])));
    assert!(has(Fact::new("kind", [e("kin-0009"), Term::str("note")])));
    assert!(has(Fact::new("kind-of", [Term::str("conference-paper"), Term::str("paper")])));
}

#[test]
#[ignore = "needs helia-elab"]
fn invalid_kind_fixtures_report_their_diagnostic() {
    let mut w = base_world();
    load(&mut w, "kinds");
    let mut missing = Vec::new();
    for p in helia_files(&repo_root().join("fixtures/kinds/invalid")) {
        let src = std::fs::read_to_string(&p).unwrap();
        let expected = src
            .lines()
            .next()
            .and_then(|l| l.strip_prefix("// Expected: "))
            .and_then(|l| l.split_whitespace().next())
            .unwrap_or_else(|| panic!("{}: no `// Expected: CODE` header", p.display()))
            .to_string();
        let id = p.file_stem().unwrap().to_string_lossy().into_owned();
        let diags = w.add(&id, &src);
        if !diags.iter().any(|d| d.code == expected) {
            missing.push(format!("{id}: expected {expected}, got {diags:#?}"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}
