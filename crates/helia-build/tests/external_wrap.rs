//! Wrapped external pages (`source.page(..)`, `wrap: true`): virtual entries
//! `<source>--<slug>` with facts, pages, rewritten links, backlinks, search
//! and profiles; multi-section transclusions with heading shifts. Remote
//! pages are trimmed real nLab snapshots (`fixtures/external/http`) served
//! by a local mock; builds make no connection.

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{BuildReport, Project, ProjectOptions};
use helia_core::config::ExternalSection;
use helia_external::RefreshOpts;
use helia_external::http::{HttpClient, HttpOpts};
use helia_external::mock::{MockServer, Route};

const TOML: &str = "[project]\nentries = [\"entries\"]\nstore = \".store\"\ndefault-visibility = \"public\"\n\n\
[profiles.public]\nvisibilities = [\"public\"]\noutput = \"out/public\"\n\n[external]\nrate-limit-ms = 0\n";

const HOST: &str = r#"#import "@base/nlab": nlab
#helia.meta(title: [Host])

Wrapped: #nlab.page("Kleisli category") and #nlab.page("monad").
Linked: #nlab.link("monad"), and #nlab.link("monad", external: true)[the original].

= Sections

#nlab.transclude("monad", section: ("Idea", "Definition"), depth: 1)

= Whole

#nlab.transclude("Kleisli category", expanded: false)
"#;

const BY_ID: &str = r#"#import "@base/nlab": nlab
#let every = nlab.with(wrap: true)
#helia.meta(title: [By ID])

See #helia.link("nlab--monad"); #every.link("category") is wrapped by its source.

#helia.transclude("nlab--monad")
"#;

const PRIVATE: &str = r#"#import "@base/nlab": nlab
#let hidden = nlab.with(name: "nlabp", visibility: "private")
#helia.meta(title: [Private wrap], visibility: "private")

#hidden.page("category")
"#;

const MISSING: &str = r#"#import "@base/nlab": nlab
#helia.meta(title: [Missing])

#nlab.page("functor")
"#;

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(helia_testing::fixture_dir("external/http").join(name)).unwrap()
}

fn mock() -> MockServer {
    let m = MockServer::start();
    m.route("/nlab/show/monad", Route::ok("text/html", fixture("nlab-monad.html")));
    m.route("/nlab/show/Kleisli+category", Route::ok("text/html", fixture("nlab-kleisli-category.html")));
    m.route("/nlab/show/category", Route::ok("text/html", fixture("nlab-category.html")));
    m
}

fn project() -> (tempfile::TempDir, Utf8PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(t.path().to_path_buf()).unwrap();
    std::fs::create_dir_all(root.join("entries")).unwrap();
    std::fs::write(root.join("helia.toml"), TOML).unwrap();
    for (id, src) in [("host", HOST), ("by-id", BY_ID), ("private", PRIVATE), ("missing", MISSING)] {
        std::fs::write(root.join(format!("entries/{id}.hel")), src).unwrap();
    }
    (t, root)
}

fn open(root: &Utf8Path) -> Project {
    Project::open_with(root, ProjectOptions::default()).unwrap()
}

fn codes(r: &BuildReport) -> Vec<String> {
    r.diagnostics
        .iter()
        .filter(|d| d.is_error())
        .map(|d| format!("{}: {}", d.diagnostic.code, d.diagnostic.message))
        .collect()
}

fn rows(f: &mut Project, program: &str) -> Vec<Vec<String>> {
    let r = f.query(program).unwrap_or_else(|d| panic!("{program}: {}", d.message));
    r.rows
        .iter()
        .map(|row| row.iter().map(|t| t.as_text().map(str::to_string).unwrap_or_else(|| t.to_string())).collect())
        .collect()
}

/// Build once without snapshots, refresh from the mock, reopen and build.
fn built() -> (tempfile::TempDir, Utf8PathBuf, Project, BuildReport) {
    let (t, root) = project();
    let m = mock();
    let mut f = open(&root);
    let r = f.build(Some("public"));
    assert!(codes(&r).iter().any(|c| c.contains("E-EXTERNAL-MISSING")), "{:?}", codes(&r));
    assert!(!root.join("out/public/nlab--monad.html").exists(), "no page without a snapshot");
    assert_eq!(m.connections(), 0, "a build never fetches");
    let client = HttpClient::new(HttpOpts {
        rewrites: vec![("https://ncatlab.org".into(), m.url().into())],
        rate_limit: std::time::Duration::ZERO,
        ..HttpOpts::default()
    });
    let cfg = ExternalSection { rate_limit_ms: 0, ..ExternalSection::default() };
    let opts = RefreshOpts { source: None, page: None, force: false, missing_only: false };
    helia_external::refresh_with(f.store(), &cfg, &client, &opts).unwrap();
    drop(f);
    let mut f = open(&root);
    let r = f.build(Some("public"));
    (t, root, f, r)
}

#[test]
fn virtual_entries_pages_links_backlinks_search_profiles() {
    let (_t, root, mut f, r) = built();
    // Only the never-fetched page is an error; its page is not written.
    let errs = codes(&r);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("E-EXTERNAL-MISSING") && errs[0].contains("functor"), "{errs:?}");
    let d = r.diagnostics.iter().find(|d| d.is_error()).unwrap();
    assert!(d.diagnostic.notes.iter().any(|n| n.contains("nlab--functor")), "{:?}", d.diagnostic.notes);
    assert!(!root.join("out/public/nlab--functor.html").exists());

    // Facts.
    assert_eq!(rows(&mut f, "?K -: kind \"nlab--monad\" ?K"), vec![vec!["external-page".to_string()]]);
    assert_eq!(rows(&mut f, "?X -: entry ?X, tag ?X \"nlab\"\norder by ?X").len(), 3);
    assert!(root.join("out/public/nlab--category.html").exists(), "wrap: true");
    let t = rows(&mut f, "?T -: title \"nlab--kleisli-category\" ?T");
    assert_eq!(t.len(), 1);
    assert!(t[0][0].contains("Kleisli category"), "{t:?}");
    assert_eq!(
        rows(&mut f, "?U -: meta \"nlab--monad\" \"url\" ?U"),
        vec![vec!["https://ncatlab.org/nlab/show/monad".to_string()]]
    );
    // Links: host -> wrapped pages; the wrapped Kleisli page -> wrapped monad
    // (a source link inside the fetched page, rewritten).
    let links = rows(&mut f, "?B -: link \"host\" ?B\norder by ?B");
    assert!(links.contains(&vec!["nlab--monad".to_string()]), "{links:?}");
    assert!(rows(&mut f, "?X -: link \"nlab--kleisli-category\" ?X").contains(&vec!["nlab--monad".to_string()]));
    assert!(rows(&mut f, "?X -: transclude \"by-id\" ?X").contains(&vec!["nlab--monad".to_string()]));

    // Pages.
    let host = std::fs::read_to_string(root.join("out/public/host.html")).unwrap();
    assert!(host.contains("href=\"nlab--monad.html\""), "links go to the wrapped page");
    assert!(host.contains("href=\"https://ncatlab.org/nlab/show/monad\">the original</a>"), "external: true");
    let page = std::fs::read_to_string(root.join("out/public/nlab--monad.html")).unwrap();
    assert!(page.contains("class=\"helia-ext-page-header helia-ext helia-ext-nlab\""), "{page}");
    assert!(page.contains("CC BY-SA 4.0") && page.contains("fetched "));
    assert!(page.contains("href=\"https://ncatlab.org/nlab/show/monad\""), "the original URL");
    assert!(page.contains("<a class=\"helia-link\" href=\"#idea\">Idea</a>"), "table of contents");
    assert!(page.contains("id=\"idea\""), "anchors");
    assert!(page.contains("<math"), "MathML kept");
    // Backlinks: the local entries that link to or transclude it.
    let bl = &page[page.find("helia-backlinks").expect("backlinks")..];
    for e in ["host.html", "by-id.html"] {
        assert!(bl.contains(e), "{e} in backlinks");
    }
    // Wrapped Kleisli page links to the wrapped monad page, and keeps other
    // nLab links external.
    let kl = std::fs::read_to_string(root.join("out/public/nlab--kleisli-category.html")).unwrap();
    assert!(kl.contains("href=\"nlab--monad.html\""));
    assert!(kl.contains("href=\"https://ncatlab.org/nlab/show/Eilenberg-Moore+category\""));

    // Search: indexed, filterable by source.
    let hits: Vec<String> = f.search("source:nlab kleisli", 10, Some("public")).into_iter().map(|h| h.id).collect();
    assert!(hits.contains(&"nlab--kleisli-category".to_string()), "{hits:?}");
    let hits: Vec<String> = f.search("kind:external-page", 10, Some("public")).into_iter().map(|h| h.id).collect();
    assert_eq!(hits.len(), 3, "{hits:?}");

    // Profiles: a private source's wrapped pages are not published.
    assert!(!root.join("out/public/nlabp--category.html").exists());
    assert_eq!(rows(&mut f, "?V -: visibility \"nlabp--category\" ?V"), vec![vec!["private".to_string()]]);
    assert!(f.wrapped_pages().iter().any(|i| i.as_str() == "nlabp--category"));
}

#[test]
fn multi_section_transclusion_shifts_headings_and_numbers() {
    let (_t, root, _f, _r) = built();
    let host = std::fs::read_to_string(root.join("out/public/host.html")).unwrap();
    // A proper transclusion of the virtual entry ID, numbered, with the
    // source-styled header and a link to the wrapped page.
    let i = host.find("<section class=\"helia-transclusion\" data-entry=\"nlab--monad\"").expect("transclusion");
    let sec = &host[i..];
    let sec = &sec[..sec.find(">Whole</h2>").unwrap()];
    assert!(sec.contains("<span class=\"helia-number\">1</span>"), "{sec}");
    assert!(sec.contains("nLab · monad § Idea, Definition"), "{sec}");
    // Headings shifted below the transclusion title (h2): h3.
    assert!(sec.contains("<h3 class=\"helia-heading\">Idea</h3>"), "{sec}");
    assert!(sec.contains("<h3 class=\"helia-heading\">Definition</h3>"), "{sec}");
    // depth: 1 drops the subsections; the page's other sections are absent.
    assert!(!sec.contains(">Monads</h") && !sec.contains("Properties"), "{sec}");
    assert!(sec.contains("wrapped page</a>") && sec.contains("§ Idea, Definition · CC BY-SA 4.0"), "{sec}");
    // The whole Kleisli page, collapsed, numbered 2.
    let k = &host[host.find("data-entry=\"nlab--kleisli-category\" data-depth=\"1\"").expect("whole page")..];
    assert!(k.contains("<details>\n"), "collapsed");
    assert!(k.contains("<span class=\"helia-number\">2</span>"));
}

/// The HTML structure of a wrapped page (tags and classes only, text and
/// attribute values other than classes dropped), from a trimmed real nLab
/// snapshot.
#[test]
fn wrapped_page_structure_snapshot() {
    let (_t, root, _f, _r) = built();
    let page = std::fs::read_to_string(root.join("out/public/nlab--kleisli-category.html")).unwrap();
    let a = page.find("<article class=\"helia-article\"").expect("article");
    let b = page.find("</article>").expect("article end") + "</article>".len();
    insta::assert_snapshot!("wrapped_page_structure", structure(&page[a..b]));
}

/// classes; MathML, SVG and stylesheets collapsed to their root.
fn structure(html: &str) -> String {
    let mut html = html.to_string();
    for tag in ["math", "svg", "style"] {
        let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
        let mut from = 0;
        while let Some(i) = html[from..].find(&open).map(|i| i + from) {
            let Some(j) = html[i..].find(&close).map(|j| j + i + close.len()) else { break };
            html.replace_range(i..j, &format!("<{tag}/>"));
            from = i + 1;
        }
    }
    const VOID: &[&str] = &["br", "img", "hr", "input", "meta", "link", "math", "svg", "style", "wbr"];
    let mut out = String::new();
    let mut depth = 0usize;
    let mut rest = html.as_str();
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        rest = &rest[end.min(rest.len())..];
        if tag.starts_with('!') {
            continue;
        }
        if tag.starts_with('/') {
            depth = depth.saturating_sub(1);
            continue;
        }
        let name = tag.split(|c: char| c.is_whitespace() || c == '/').next().unwrap_or("");
        let class = tag
            .find("class=\"")
            .map(|c| {
                let s = &tag[c + 7..];
                format!(".{}", s[..s.find('"').unwrap_or(0)].replace(' ', "."))
            })
            .unwrap_or_default();
        out.push_str(&format!("{}{name}{class}\n", "  ".repeat(depth)));
        if !tag.ends_with('/') && !VOID.contains(&name) {
            depth += 1;
        }
    }
    out
}
