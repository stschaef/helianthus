//! Custom link types end to end on `fixtures/links`: `@base/links` plus a
//! project-local entry registered through `[links] types`; `link-ext`,
//! `link` and `cites` facts; resolution of `doi:`/`arxiv:` to reference
//! entries (and its invalidation when references come and go); HTML
//! rendering (badge, accent style once per page, classes); unknown-scheme
//! diagnostics with spans; declaration errors; PDF plain links.

use helia_build::Project;
use helia_core::{EntryId, Severity};

fn read(p: impl AsRef<std::path::Path>) -> String {
    std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
}

fn rows(f: &mut Project, prog: &str) -> Vec<Vec<String>> {
    let r = f.query(prog).unwrap_or_else(|d| panic!("{prog}: {}", d.message));
    r.rows
        .iter()
        .map(|row| row.iter().map(|t| t.as_text().map(str::to_string).unwrap_or_else(|| t.to_string())).collect())
        .collect()
}

fn links_of(f: &mut Project, from: &str) -> Vec<String> {
    rows(f, &format!("?X -: link \"{from}\" ?X\norder by ?X")).into_iter().map(|r| r[0].clone()).collect()
}

fn errors(f: &Project, r: &helia_build::BuildReport) -> Vec<String> {
    r.diagnostics.iter().filter(|d| d.is_error()).map(|d| f.render_diagnostic(d)).collect()
}

fn warnings(r: &helia_build::BuildReport, code: &str) -> Vec<helia_core::Diagnostic> {
    r.diagnostics
        .iter()
        .filter(|d| d.diagnostic.code == code && d.diagnostic.severity == Severity::Warning)
        .map(|d| d.diagnostic.clone())
        .collect()
}

fn setup() -> (tempfile::TempDir, camino::Utf8PathBuf, Project) {
    helia_testing::pin_time();
    let (t, root) = helia_testing::temp_fixture("links");
    let f = Project::open(&root).unwrap();
    (t, root, f)
}

#[test]
fn facts_resolution_and_rendering() {
    let (_t, root, mut f) = setup();
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty(), "{:#?}", errors(&f, &r));

    // link-ext(entry, scheme, target, url) for every typed link.
    let ext = rows(&mut f, "?S, ?T, ?U -: link-ext \"lk-0001\" ?S ?T ?U\norder by ?S, ?T");
    let get = |s: &str, t: &str| ext.iter().find(|r| r[0] == s && r[1] == t).map(|r| r[2].clone());
    assert_eq!(ext.len(), 15, "{ext:#?}");
    assert_eq!(get("doi", "10.1016/0890-5401(91)90052-4").unwrap(), "https://doi.org/10.1016/0890-5401(91)90052-4");
    assert_eq!(get("doi", "10.9999/NOPE").unwrap(), "https://doi.org/10.9999/NOPE");
    assert_eq!(get("arxiv", "1501.00001v2").unwrap(), "https://arxiv.org/abs/1501.00001v2");
    assert_eq!(get("isbn", "978-0-262-51087-5").unwrap(), "https://openlibrary.org/isbn/9780262510875");
    assert!(get("file", "draft.txt").unwrap().starts_with("assets/"), "{ext:#?}");
    assert_eq!(
        get("agda", "Data.Nat.Base#1234").unwrap(),
        "https://agda.github.io/agda-stdlib/master/Data.Nat.Base.html#1234"
    );
    assert_eq!(get("github", "typst/typst#1").unwrap(), "https://github.com/typst/typst/issues/1");
    assert_eq!(get("github", "typst/typst").unwrap(), "https://github.com/typst/typst");
    assert_eq!(get("nlab", "adjoint functor").unwrap(), "https://ncatlab.org/nlab/show/adjoint+functor");
    assert_eq!(
        get("wiki", "Monad (category theory)").unwrap(),
        "https://en.wikipedia.org/wiki/Monad_(category_theory)"
    );
    assert_eq!(get("mailto", "someone@example.org").unwrap(), "mailto:someone@example.org");
    assert_eq!(
        get("lean", "Nat.succ").unwrap(),
        "https://leanprover-community.github.io/mathlib4_docs/find/?pattern=Nat.succ"
    );
    assert_eq!(get("ticket", "42").unwrap(), "https://tracker.example/42");
    assert_eq!(get("ticket", "lk-0002").unwrap(), "", "an entry result has no URL");
    // Plain web links are not typed.
    assert!(!ext.iter().any(|r| r[0] == "https"));

    // doi → reference with that DOI; arXiv versions → the unversioned eprint;
    // a ticket returning `(entry:)` → a normal link.
    assert_eq!(links_of(&mut f, "lk-0001"), vec!["lk-0002", "moggi1991notions", "wadler2015"]);
    let cites = rows(&mut f, "?X -: cites \"lk-0001\" ?X\norder by ?X");
    assert_eq!(cites, vec![vec!["moggi1991notions".to_string()], vec!["wadler2015".to_string()]]);
    let back = rows(&mut f, "?X -: backlink \"moggi1991notions\" ?X");
    assert_eq!(back, vec![vec!["lk-0001".to_string()]]);

    // The declared types are facts too (for editors), with templates.
    let types = rows(&mut f, "?E, ?S, ?U, ?B -: link-type ?E ?S ?U ?B ?D\norder by ?S");
    assert!(
        types.iter().any(|r| r[0] == "@base/links" && r[1] == "doi" && r[2] == "https://doi.org/{}" && r[3] == "DOI")
    );
    assert!(types.iter().any(|r| r[0] == "my-links" && r[1] == "ticket" && r[2].is_empty()));

    // HTML.
    let out = root.join("output/public");
    let p = read(out.join("lk-0001.html"));
    assert!(
        p.contains(
            r#"<span class="helia-link-ext" data-scheme="doi" data-badge="DOI" title="doi:10.1016/0890-5401(91)90052-4">"#
        ),
        "{p}"
    );
    assert!(p.contains(r#"href="moggi1991notions.html""#), "doi resolved to the reference page");
    assert!(p.contains("Notions of Computation and Monads"), "entry title as link text");
    assert!(p.contains(r#"href="https://doi.org/10.9999/NOPE">a paper</a>"#), "{p}");
    assert_eq!(p.matches(r#"<style data-helia-ext="link-doi">"#).count(), 1, "accent style printed once per page");
    assert!(p.contains(r#".helia-link-ext[data-scheme="doi"]{--helia-link-accent:#b5651d}"#));
    assert!(p.contains(r#"class="helia-link-ext lean-link" data-scheme="lean" data-badge="Lean""#), "{p}");
    assert!(p.contains("<code>Nat.succ</code>") || p.contains(">Nat.succ<"), "title function renders raw");
    assert!(p.contains(r#"title="ticket:lk-0002"><a class="helia-entry-link" href="lk-0002.html""#), "{p}");
    assert!(p.contains(r#"href="https://github.com/typst/typst">the repo</a>"#), "a link type's own `link` method");
    assert!(p.contains(r#"<a class="helia-link helia-external" href="https://example.org">plain</a>"#));
    assert!(p.contains(">arXiv:2101.99999</a>"), "title template");
    let css = read(out.join("helia/theme.css"));
    assert!(css.contains(".helia-link-ext[data-badge]::before"));

    // Unknown scheme: a warning at the link, listing the registered types;
    // scheme matching is case-insensitive (`Mailto:`).
    let w = warnings(&r, "W-LINK-SCHEME");
    assert_eq!(w.len(), 1, "{w:#?}");
    assert!(w[0].message.contains("`bogus:`"));
    let span = w[0].span.as_ref().expect("span");
    let src = read(root.join("entries/lk-0002.hel"));
    assert!(
        src[span.range.clone()].starts_with("link(\"bogus:thing\")") || src[span.range.clone()].contains("bogus"),
        "{:?}",
        &src[span.range.clone()]
    );
    assert!(
        w[0].notes.iter().any(|n| n.contains("doi") && n.contains("lean") && n.contains("ticket")),
        "{:?}",
        w[0].notes
    );
    let p2 = read(out.join("lk-0002.html"));
    assert!(p2.contains(r#"href="bogus:thing""#) || p2.contains("bogus"), "rendered as a plain link");
    assert!(p2.contains(r#"data-scheme="mailto""#));
}

#[test]
fn references_arriving_and_leaving_reresolve() {
    let (_t, root, mut f) = setup();
    let _ = f.build(Some("public"));
    assert!(!links_of(&mut f, "lk-0001").contains(&"nope2024".to_string()));
    // A new reference carrying the unknown DOI (different case).
    let p = root.join("entries/references/nope2024.hel");
    std::fs::write(
        &p,
        "#import \"@base/reference\": reference\n#show: reference\n#helia.meta(title: [Nope], doi: \"10.9999/nope\")\n",
    )
    .unwrap();
    f.apply_changes(std::slice::from_ref(&p));
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty(), "{:#?}", errors(&f, &r));
    assert!(links_of(&mut f, "lk-0001").contains(&"nope2024".to_string()));
    let page = read(root.join("output/public/lk-0001.html"));
    assert!(page.contains(r#"href="nope2024.html""#) && page.contains(">a paper</a>"), "explicit body kept");
    // And gone again.
    std::fs::remove_file(&p).unwrap();
    f.apply_changes(std::slice::from_ref(&p));
    let r = f.build(Some("public"));
    assert!(errors(&f, &r).is_empty(), "{:#?}", errors(&f, &r));
    assert!(!links_of(&mut f, "lk-0001").contains(&"nope2024".to_string()));
    let page = read(root.join("output/public/lk-0001.html"));
    assert!(page.contains(r#"href="https://doi.org/10.9999/NOPE""#));
}

#[test]
fn registration_follows_config() {
    let (_t, root, _f) = setup();
    // Without `my-links`, `lean:` and `ticket:` are unknown; base types stay.
    let toml =
        read(root.join("helia.toml")).replace(r#"types = ["my-links", "@base/links"]"#, r#"types = ["@base/links"]"#);
    std::fs::write(root.join("helia.toml"), toml).unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let w: Vec<String> = warnings(&r, "W-LINK-SCHEME").into_iter().map(|d| d.message).collect();
    assert!(w.iter().any(|m| m.contains("`lean:`")) && w.iter().any(|m| m.contains("`ticket:`")), "{w:#?}");
    let ext = rows(&mut f, "?S -: link-ext \"lk-0001\" ?S ?T ?U");
    assert!(ext.iter().any(|r| r[0] == "doi") && !ext.iter().any(|r| r[0] == "lean"));

    // No registered types at all: every non-web scheme is unknown.
    let toml = read(root.join("helia.toml")).replace(r#"types = ["@base/links"]"#, "types = []");
    std::fs::write(root.join("helia.toml"), toml).unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let w = warnings(&r, "W-LINK-SCHEME");
    assert!(w.iter().any(|d| d.message.contains("`doi:`")));
    assert!(w.iter().all(|d| d.notes.iter().any(|n| n.contains("no link types are registered"))));
    // Only a link type's own `link` method still works (`github.link(..)`).
    let left = rows(&mut f, "?S -: link-ext ?E ?S ?T ?U");
    assert_eq!(left, vec![vec!["github".to_string()]]);
}

#[test]
fn declaration_errors_and_precedence() {
    let (_t, root, _f) = setup();
    std::fs::write(
        root.join("entries/lk-0003.hel"),
        "#helia.meta(title: [Bad])\n#let a = helia.link-type(name: \"https\", url: \"x{}\")\n\
         #let b = helia.link-type(name: \"no good\", url: \"x{}\")\n#let c = helia.link-type(name: \"c\", url: 3)\n\
         #let d = helia.link-type(url: \"x\")\n#let e = helia.link-type(name: \"e\", url: \"x\", style: \"red\")\n\
         #let ok = helia.link-type(name: \"ok\", url: t => 5)\n#ok.link(\"z\")\n",
    )
    .unwrap();
    // First registered entry wins: my-links declares `doi:` too.
    let ml = root.join("entries/my-links.hel");
    let mut s = read(&ml);
    s.push_str("\n#let mydoi = helia.link-type(name: \"doi\", url: \"https://my.doi/{}\")\n");
    std::fs::write(&ml, s).unwrap();
    let mut f = Project::open(&root).unwrap();
    let r = f.build(Some("public"));
    let bad: Vec<&helia_core::Diagnostic> = r
        .diagnostics
        .iter()
        .filter(|d| d.entry.as_ref().map(|e| e.as_str()) == Some("lk-0003"))
        .map(|d| &d.diagnostic)
        .collect();
    let msgs: Vec<&str> = bad.iter().map(|d| d.message.as_str()).collect();
    assert!(msgs.iter().any(|m| m.contains("cannot be redefined")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("invalid link scheme")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("string template or a function")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("needs `name:`")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("`style:` must be a dictionary")), "{msgs:#?}");
    assert!(msgs.iter().any(|m| m.contains("`url` returned integer")), "{msgs:#?}");
    assert!(bad.iter().all(|d| d.span.is_some()));
    let u = rows(&mut f, "?U -: link-ext \"lk-0001\" \"doi\" \"10.9999/NOPE\" ?U");
    assert_eq!(u, vec![vec!["https://my.doi/10.9999/NOPE".to_string()]]);
}

#[test]
fn pdf_prints_plain_links() {
    let (_t, _root, mut f) = setup();
    let _ = f.build(Some("public"));
    let r = f.pdf(&EntryId::new("lk-0001"), None, Some("public"));
    match r {
        Ok(p) => {
            assert!(p.bytes.starts_with(b"%PDF"));
            assert!(!p.diagnostics.iter().any(|d| d.is_error()), "{:#?}", p.diagnostics);
        }
        Err(d) => panic!("{d:#?}"),
    }
    // The printer: the link, no badge, no stylesheet.
    use helia_core::{Inline, Symbol};
    let span = Inline::Span {
        role: Symbol::new("link-ext"),
        attrs: vec![(Symbol::new("scheme"), "doi".into()), (Symbol::new("badge"), "DOI".into())],
        body: vec![
            Inline::Span {
                role: Symbol::new("ext-style"),
                attrs: vec![(Symbol::new("source"), "link-doi".into()), (Symbol::new("css"), ".x{}".into())],
                body: vec![],
            },
            Inline::Link { url: "https://doi.org/10.1/x".into(), body: vec![Inline::Text("10.1/x".into())] },
        ],
    };
    let page = helia_core::Content::Block(vec![helia_core::Block::Paragraph(vec![span])]);
    let ctx = helia_testing::StubRenderCtx { target: helia_core::Target::Pdf, ..Default::default() };
    let (src, _) = helia_pdf::print_typst(&page, &EntryId::new("x"), &ctx, &Default::default());
    assert!(src.contains("#link(\"https://doi.org/10.1/x\")"), "{src}");
    assert!(!src.contains("DOI") && !src.contains(".x{}"), "{src}");
}
