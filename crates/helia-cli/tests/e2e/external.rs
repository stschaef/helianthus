//! External sources and reference import, end to end on a copy of
//! `fixtures/external/project`, with every remote served by a local mock
//! (`HELIA_HTTP_REWRITE`, `HELIA_ARXIV_API`, ...).

use std::process::Output;

use camino::{Utf8Path, Utf8PathBuf};
use helia_external::mock::{Gate, MockServer, Route};

use crate::{code, stderr, stdout};

fn http_fixture(name: &str) -> Vec<u8> {
    std::fs::read(helia_testing::fixture_dir("external/http").join(name)).unwrap()
}

fn mock() -> MockServer {
    let m = MockServer::start();
    m.route("/nlab/show/adjoint+functor", Route::ok("text/html", http_fixture("nlab-adjoint-functor.html")));
    m.route(
        "/api/rest_v1/page/html/Adjoint_functors",
        Route::ok("text/html", http_fixture("wikipedia-adjoint-functors.html")),
    );
    m.route("/nlab/show/monad", Route::ok("text/html", http_fixture("nlab-monad.html")));
    m.route("/nlab/show/Kleisli+category", Route::ok("text/html", http_fixture("nlab-kleisli-category.html")));
    m.route("/nlab/show/category", Route::ok("text/html", http_fixture("nlab-category.html")));
    m.route(
        "/api/rest_v1/page/html/Monad_(category_theory)",
        Route::ok("text/html", http_fixture("wikipedia-monad-category-theory.html")),
    );
    m.route("/jms-0001/index.xml", Route::ok("application/xml", http_fixture("forester-jms-0001.xml")));
    m.route(
        "/arxiv/api/query?id_list=2301.00001",
        Route::ok("application/atom+xml", http_fixture("arxiv-2301.00001.xml")),
    );
    m.route("/arxiv/pdf/2301.00001", Route::ok("application/pdf", http_fixture("tiny.pdf")));
    m
}

/// Run helia with every remote pointed at `m` (or at a dead port).
fn helia_net(root: &Utf8Path, m: Option<&MockServer>, args: &[&str]) -> Output {
    let base = m.map(|m| m.url().to_string()).unwrap_or_else(|| "http://127.0.0.1:9".into());
    crate::cmd(root, args)
        .env("HELIA_NO_DAEMON", "1")
        .env(
            "HELIA_HTTP_REWRITE",
            format!("https://ncatlab.org={base};https://en.wikipedia.org={base};https://project.example={base}"),
        )
        .env("HELIA_ARXIV_API", format!("{base}/arxiv/api/query"))
        .env("HELIA_ARXIV_PDF", format!("{base}/arxiv/pdf"))
        .env("HELIA_CROSSREF_API", format!("{base}/crossref"))
        .env(helia_external::http::LOOPBACK_ALLOW_ENV, base.trim_start_matches("http://"))
        .output()
        .unwrap()
}

fn demo() -> (tempfile::TempDir, Utf8PathBuf) {
    let (t, root) = helia_testing::temp_fixture("external/project");
    // Start from no snapshots and no references, whatever is committed.
    let _ = std::fs::remove_dir_all(root.join(".store"));
    let _ = std::fs::remove_dir_all(root.join("output"));
    let _ = std::fs::remove_dir_all(root.join("entries/references"));
    let _ = std::fs::remove_dir_all(root.join("assets"));
    (t, root)
}

fn add_refs(root: &Utf8Path, m: &MockServer) {
    let o = helia_net(root, Some(m), &["ref", "add", "arXiv:2301.00001"]);
    code(&o, 0);
    assert!(stdout(&o).contains("lovelace2023graded"), "{}", stdout(&o));
    let bib = helia_testing::fixture_dir("external").join("refs.bib");
    let o = helia_net(root, Some(m), &["ref", "import", bib.as_str()]);
    code(&o, 0);
}

#[test]
fn build_never_fetches_refresh_then_hermetic() {
    let (_t, root) = demo();
    let m = mock();
    add_refs(&root, &m);
    let after_refs = m.connections();

    // 1. Build: no snapshot yet -> E-EXTERNAL-MISSING with the remedy, and
    //    no connection at all.
    let o = helia_net(&root, Some(&m), &["build", "--profile", "public"]);
    code(&o, 1);
    let err = stderr(&o);
    assert!(err.contains("E-EXTERNAL-MISSING"), "{err}");
    assert!(err.contains("helia external refresh nlab"), "{err}");
    assert_eq!(m.connections(), after_refs, "a build must not touch the network");

    // 2. `helia build --fetch` without allow-network is refused.
    let o = helia_net(&root, Some(&m), &["build", "--fetch"]);
    code(&o, 2);
    assert!(stderr(&o).contains("allow-network"));

    // 3. Refresh fetches exactly what builds asked for.
    let o = helia_net(&root, Some(&m), &["external", "refresh"]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.contains("nlab \"adjoint functor\": fetched"), "{out}");
    assert!(out.contains("wikipedia \"Adjoint functors\": fetched"), "{out}");
    assert!(out.contains("jms \"jms-0001\": fetched"), "{out}");
    let o = helia_net(&root, Some(&m), &["external", "status", "--json"]);
    code(&o, 0);
    let st: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(st.as_array().unwrap().len(), 7);

    // 4. Build: clean, themed, attributed.
    let o = helia_net(&root, Some(&m), &["build", "--profile", "public"]);
    code(&o, 0);
    let html = std::fs::read_to_string(root.join("output/public/ext-0001.html")).unwrap();
    check_page(&html);
    // Wrapped pages: pages of their own, attributed, with backlinks.
    for p in ["nlab--adjoint-functor", "nlab--monad", "nlab--kleisli-category", "nlab--category"] {
        let w = std::fs::read_to_string(root.join(format!("output/public/{p}.html"))).unwrap();
        assert!(w.contains("helia-ext-page-header") && w.contains("CC BY-SA 4.0"), "{p}");
    }
    let w = std::fs::read_to_string(root.join("output/public/nlab--adjoint-functor.html")).unwrap();
    let bl = &w[w.find("helia-backlinks").unwrap()..];
    for e in ["ext-0001.html", "ext-0003.html", "ext-0004.html"] {
        assert!(bl.contains(e), "{e} links to the wrapped page");
    }
    let h3 = std::fs::read_to_string(root.join("output/public/ext-0003.html")).unwrap();
    assert!(h3.contains("nLab · monad § Idea, Definition"), "two-section transclusion");
    assert!(h3.contains("data-entry=\"nlab--kleisli-category\""), "full-page transclusion");
    assert!(h3.contains("Read the full page"), "wrap card expander");
    // The published content document of a plain entry.
    let cj: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("output/public/ext-0002.content.json")).unwrap())
            .unwrap();
    assert_eq!(cj["format"], "helia-content");
    assert_eq!(cj["title_text"], "Monads, briefly");

    // 5. Hermetic: the mock is gone and the output deleted; the build still
    //    succeeds from the store alone and makes no connection.
    drop(m);
    std::fs::remove_dir_all(root.join("output")).unwrap();
    let o = helia_net(&root, None, &["build", "--profile", "public"]);
    code(&o, 0);
    let html2 = std::fs::read_to_string(root.join("output/public/ext-0001.html")).unwrap();
    assert_eq!(html, html2, "deterministic and hermetic");

    // 6. PDF export prints the text fallbacks.
    let o = helia_net(&root, None, &["pdf", "ext-0001", "--out", "demo.pdf"]);
    code(&o, 0);
    assert!(std::fs::read(root.join("demo.pdf")).unwrap().starts_with(b"%PDF-"));
}

fn check_page(html: &str) {
    // Links: source-styled, the remote title as text and hover.
    assert!(html.contains("class=\"helia-ext-link helia-ext-nlab\""), "{html}");
    assert!(html.contains("title=\"nLab: adjoint functor\""));
    assert!(html.contains(">the nLab page</a>"));
    assert!(html.contains("href=\"https://en.wikipedia.org/wiki/Adjoint_functors\""));
    // One scoped stylesheet per source.
    assert_eq!(html.matches("<style data-helia-ext=\"nlab\">").count(), 1);
    assert!(html.contains("--helia-ext-badge: \"nLab\""));
    // Transclusions: collapsible, attributed, the second closed.
    assert!(html.contains("<span class=\"helia-title\">nLab · adjoint functor § Idea</span>"), "{html}");
    assert!(html.contains("<span class=\"helia-title\">nLab · adjoint functor § Definition</span>"));
    // The page is wrapped (by ext-0003): its links go to the wrapped page.
    assert!(html.contains("href=\"nlab--adjoint-functor.html\""), "{html}");
    assert!(html.contains("CC BY-SA 4.0"));
    assert!(html.contains("fetched 2026-09-24"));
    assert!(html.contains("<math"));
    assert!(!html.contains("<script>alert"));
    // Wrap: excerpt plus commentary.
    assert!(html.contains("class=\"helia-ext-wrap helia-ext-wikipedia\""));
    assert!(html.contains("<strong>adjunction</strong> is a relationship"));
    assert!(html.contains("weak form of equivalence"));
    // Remote Forester tree: link to its page, title, subtree.
    assert!(html.contains("href=\"https://project.example/jms-0001/\""));
    assert!(html.contains("Kleisli categories"));
    assert!(html.contains("Lemma. Free algebras"));
    // Imported references are cited.
    assert!(html.contains("data-entry=\"lovelace2023graded\""));
    assert!(html.contains("data-entry=\"moggi1991notions\""));
}

#[test]
fn helia_to_helia_transclusion() {
    // Project A publishes content documents; project B transcludes one.
    let (_ta, a) = demo();
    let o = helia_net(&a, None, &["build", "--profile", "public"]);
    // (A's external pages are not fetched: errors, but ext-0002 is written.)
    let _ = o;
    let doc = std::fs::read(a.join("output/public/ext-0002.content.json")).unwrap();
    let m = MockServer::start();
    m.route("/ext-0002.content.json", Route::ok("application/json", doc));

    let tb = tempfile::tempdir().unwrap();
    let b = Utf8PathBuf::from_path_buf(tb.path().to_path_buf()).unwrap();
    std::fs::create_dir_all(b.join("entries")).unwrap();
    std::fs::write(b.join("helia.toml"), "[project]\nid-prefix = \"b\"\n[external]\nrate-limit-ms = 0\n").unwrap();
    std::fs::write(
        b.join("entries/b-0001.hel"),
        "#import \"@base/external\": external-site\n#let demo = external-site(name: \"demo\", base-url: \"https://demo.example\", format: \"helia\")\n#helia.meta(title: [Borrowed])\n\n#demo.transclude(\"ext-0002\")\n\nSee #demo.link(\"ext-0002\").\n",
    )
    .unwrap();
    let run = |args: &[&str]| {
        crate::cmd(&b, args)
            .env("HELIA_NO_DAEMON", "1")
            .env("HELIA_HTTP_REWRITE", format!("https://demo.example={}", m.url()))
            .output()
            .unwrap()
    };
    code(&run(&["build"]), 1);
    code(&run(&["external", "refresh", "demo"]), 0);
    let o = run(&["build"]);
    code(&o, 0);
    let html = std::fs::read_to_string(b.join("output/b-0001.html")).unwrap();
    assert!(html.contains("A <strong>monad</strong> on a category"), "{html}");
    assert!(html.contains("helia-math"), "math is re-rendered by the consumer");
    assert!(html.contains("href=\"https://demo.example/ext-0002.html\""));
    assert!(html.contains("demo · Monads, briefly"));
}

#[test]
fn ref_add_and_import() {
    let (_t, root) = demo();
    let m = mock();
    add_refs(&root, &m);
    let src =
        std::fs::read_to_string(root.join("entries/references/lovelace2023graded/lovelace2023graded.hel")).unwrap();
    assert!(src.contains("#show: reference"));
    assert!(src.contains("pdf: helia.asset(\"pdfs/lovelace2023graded.pdf\")"));
    assert!(root.join("assets/pdfs/lovelace2023graded.pdf").is_file());
    for k in ["moggi1991notions", "wadler2023monads", "maclane"] {
        assert!(root.join(format!("entries/references/{k}/{k}.hel")).is_file(), "{k}");
    }
    // Again: duplicates are recognised, taken keys collide.
    let o = helia_net(&root, Some(&m), &["ref", "add", "arXiv:2301.00001", "--json"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v[0]["status"], "exists");
    let bib = helia_testing::fixture_dir("external").join("refs.bib");
    let o = helia_net(&root, Some(&m), &["ref", "import", bib.as_str()]);
    // moggi and wadler exist (DOI, arXiv ID); `maclane` has neither, but its
    // key is the entry the first import wrote from the same item: exists too.
    code(&o, 0);
    assert!(stdout(&o).contains("already in the project as `moggi1991notions`"), "{}", stdout(&o));
    assert!(stdout(&o).contains("already in the project as `maclane`"), "{}", stdout(&o));
    let o = helia_net(&root, Some(&m), &["ref", "add", "doi:10.1/x", "--key", "maclane"]);
    code(&o, 1);
    // The imported entries check cleanly.
    let o = helia_net(&root, Some(&m), &["check"]);
    let out = stdout(&o);
    assert!(!out.contains("references/"), "{out}");
}

/// `ref.fetch_pdf` through a running daemon: an arXiv reference's PDF, then
/// "exists"; a DOI reference's from its landing page's `citation_pdf_url`;
/// a local file given with `from`; nothing found (what was tried, and where
/// to look by hand); and the refusals.
#[test]
fn ref_fetch_pdf_through_the_daemon() {
    let (_t, root) = demo();
    let m = mock();
    let o = helia_net(&root, Some(&m), &["ref", "add", "arXiv:2301.00001", "--no-pdf"]);
    code(&o, 0);
    let dir = root.join("entries/references");
    std::fs::create_dir_all(dir.join("moggi")).unwrap();
    std::fs::write(
        dir.join("moggi/moggi.hel"),
        "#import \"@base/reference\": reference\n#show: reference\n\
         #helia.meta(title: [Notions of Computation and Monads], doi: \"10.1/moggi\")\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("nowhere")).unwrap();
    std::fs::write(
        dir.join("nowhere/nowhere.hel"),
        "#import \"@base/reference\": reference\n#show: reference\n\
         #helia.meta(title: [Nowhere], doi: \"10.1/nowhere\")\n",
    )
    .unwrap();
    m.route(
        "/doi/10.1/moggi",
        Route::ok(
            "text/html",
            "<html><head><meta name=\"citation_pdf_url\" content=\"/files/moggi.pdf\"></head></html>",
        ),
    );
    m.route("/files/moggi.pdf", Route::ok("application/pdf", http_fixture("tiny.pdf")));
    let base = m.url().to_string();
    let mut daemon = crate::cmd(&root, &["daemon", "--no-watch"])
        .env(helia_external::http::LOOPBACK_ALLOW_ENV, base.trim_start_matches("http://"))
        .env("HELIA_ARXIV_API", format!("{base}/arxiv/api/query"))
        .env("HELIA_ARXIV_PDF", format!("{base}/arxiv/pdf"))
        .env("HELIA_CROSSREF_API", format!("{base}/crossref"))
        .env("HELIA_DOI_RESOLVER", format!("{base}/doi"))
        .env("HELIA_UNPAYWALL_API", format!("{base}/unpaywall/v2"))
        .env("HELIA_S2_API", format!("{base}/s2"))
        .env("HELIA_OPENALEX_API", format!("{base}/openalex"))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let socket = root.join(".helia/daemon.sock");
    let t0 = std::time::Instant::now();
    let mut c = loop {
        if let Ok(c) = helia_daemon::Client::connect(&socket) {
            break c;
        }
        assert!(t0.elapsed() < std::time::Duration::from_secs(60), "the daemon did not start");
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    let mut fetch = |p: serde_json::Value| {
        let v = c.call("ref.fetch_pdf", p.clone());
        if let Ok(v) = &v {
            helia_daemon::schema::validate_result("ref.fetch_pdf", v).unwrap();
        }
        v
    };
    let id = "lovelace2023graded";
    let r = fetch(serde_json::json!({ "id": id })).unwrap();
    assert_eq!(r["status"], "fetched", "{r}");
    assert_eq!(r["pdf"], format!("pdfs/{id}.pdf"));
    assert_eq!(std::fs::read(r["path"].as_str().unwrap()).unwrap(), http_fixture("tiny.pdf"));
    let src = std::fs::read_to_string(dir.join(format!("{id}/{id}.hel"))).unwrap();
    assert!(src.contains(&format!("pdf: helia.asset(\"pdfs/{id}.pdf\")")), "{src}");
    // It has one now.
    let r = fetch(serde_json::json!({ "id": id })).unwrap();
    assert_eq!(r["status"], "exists", "{r}");
    // From the landing page.
    let r = fetch(serde_json::json!({ "id": "moggi" })).unwrap();
    assert_eq!(r["status"], "fetched", "{r}");
    assert!(r["source"].as_str().unwrap().contains("/files/moggi.pdf"), "{r}");
    assert!(root.join("assets/pdfs/moggi.pdf").is_file());
    // A file the caller has, again with force.
    let local = root.join("given.pdf");
    std::fs::write(&local, b"%PDF-1.4 given").unwrap();
    let r = fetch(serde_json::json!({ "id": "moggi", "force": true, "from": local.as_str() })).unwrap();
    assert_eq!(r["source"], "the file given", "{r}");
    assert_eq!(std::fs::read(root.join("assets/pdfs/moggi.pdf")).unwrap(), b"%PDF-1.4 given");
    std::fs::write(&local, b"<html>login</html>").unwrap();
    assert!(fetch(serde_json::json!({ "id": "moggi", "force": true, "from": local.as_str() })).is_err());
    // Nothing anywhere: what was tried, and the page to look on.
    let r = fetch(serde_json::json!({ "id": "nowhere" })).unwrap();
    assert_eq!(r["status"], "none", "{r}");
    assert_eq!(r["landing"], "https://doi.org/10.1/nowhere");
    assert!(r["pdf"].is_null() && !root.join("assets/pdfs/nowhere.pdf").exists());
    // Not a reference, and no entry.
    let e = fetch(serde_json::json!({ "id": "ext-0001" })).unwrap_err();
    assert!(e.to_string().contains("not a reference"), "{e}");
    assert!(fetch(serde_json::json!({ "id": "no-such" })).is_err());
    let _ = daemon.kill();
    let _ = daemon.wait();
}

/// `ref.add` fetches without the project's lock: while its fetch waits on
/// the network, the daemon answers other requests that need the project. Two
/// adds of one reference at once write it once: the second finds the first's
/// entry when it takes the lock to write, and says it exists.
#[test]
fn ref_add_fetches_without_the_lock_and_a_concurrent_add_of_the_same_ref_exists() {
    let (_t, root) = demo();
    let m = mock();
    let gate = Gate::new();
    m.route(
        "/arxiv/api/query?id_list=2301.00001",
        Route::ok("application/atom+xml", http_fixture("arxiv-2301.00001.xml")).held(&gate),
    );
    let allow = m.url().trim_start_matches("http://").to_string();
    let (_daemon, mut c) = net_daemon(&root, m.url(), Some(&allow));
    let socket = root.join(".helia/daemon.sock");
    let add = || {
        let socket = socket.clone();
        std::thread::spawn(move || {
            let mut c = helia_daemon::Client::connect(&socket).unwrap();
            c.call("ref.add", serde_json::json!({ "inputs": ["arXiv:2301.00001"] })).unwrap()
        })
    };
    let first = add();
    let second = add();
    // Both are fetching: each asked the (held) arXiv API.
    let t0 = std::time::Instant::now();
    while m.paths().iter().filter(|p| p.starts_with("/arxiv/api/query")).count() < 2 {
        assert!(t0.elapsed() < std::time::Duration::from_secs(30), "the adds never fetched: {:?}", m.paths());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Meanwhile a request that needs the project is answered at once.
    let (tx, rx) = std::sync::mpsc::channel();
    let s = socket.clone();
    std::thread::spawn(move || {
        let mut c = helia_daemon::Client::connect(&s).unwrap();
        let _ = tx.send(c.call("entries.list", serde_json::json!({})).is_ok());
    });
    let answered = rx.recv_timeout(std::time::Duration::from_secs(10));
    gate.open();
    assert_eq!(answered, Ok(true), "entries.list waited for ref.add's fetch");
    let (a, b) = (first.join().unwrap(), second.join().unwrap());
    let mut statuses = [a[0]["status"].as_str().unwrap().to_string(), b[0]["status"].as_str().unwrap().to_string()];
    statuses.sort();
    assert_eq!(statuses, ["created", "exists"], "{a} {b}");
    let id = if a[0]["status"] == "created" { &a[0]["id"] } else { &b[0]["id"] };
    let other = if a[0]["status"] == "exists" { &a[0]["id"] } else { &b[0]["id"] };
    assert_eq!(id, other, "{a} {b}");
    let dirs: Vec<_> = std::fs::read_dir(root.join("entries/references")).unwrap().flatten().collect();
    assert_eq!(dirs.len(), 1, "one entry written: {dirs:?}");
    let listed = c.call("entries.list", serde_json::json!({})).unwrap();
    assert!(listed.to_string().contains(id.as_str().unwrap()), "{listed}");
}

/// A daemon on `root` whose services are all at `base`, letting it reach
/// `allow` on this machine (the test's own mock server), or nothing.
/// A daemon process, killed when dropped (a failing test leaves none running).
struct Killed(std::process::Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn net_daemon(root: &Utf8Path, base: &str, allow: Option<&str>) -> (Killed, helia_daemon::Client) {
    let mut c = crate::cmd(root, &["daemon", "--no-watch"]);
    if let Some(a) = allow {
        c.env(helia_external::http::LOOPBACK_ALLOW_ENV, a);
    }
    for (k, v) in [
        ("HELIA_ARXIV_API", "arxiv/api/query"),
        ("HELIA_ARXIV_PDF", "arxiv/pdf"),
        ("HELIA_CROSSREF_API", "crossref"),
        ("HELIA_DOI_RESOLVER", "doi"),
        ("HELIA_UNPAYWALL_API", "unpaywall/v2"),
        ("HELIA_S2_API", "s2"),
        ("HELIA_OPENALEX_API", "openalex"),
        ("HELIA_DBLP", "dblp"),
        ("HELIA_PLDB_API", "pldb"),
    ] {
        c.env(k, format!("{base}/{v}"));
    }
    let daemon = Killed(c.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().unwrap());
    let socket = root.join(".helia/daemon.sock");
    let t0 = std::time::Instant::now();
    loop {
        if let Ok(c) = helia_daemon::Client::connect(&socket) {
            return (daemon, c);
        }
        assert!(t0.elapsed() < std::time::Duration::from_secs(60), "the daemon did not start");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn reference(root: &Utf8Path, id: &str, fields: &str) {
    let dir = root.join("entries/references").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.hel")),
        format!(
            "#import \"@base/reference\": reference\n#show: reference\n\
             #helia.meta(title: [An example paper], {fields})\n"
        ),
    )
    .unwrap();
}

/// What edom refused before helia fetched references' PDFs (edom's
/// `hosts_on_this_machine_or_the_local_network_are_never_fetched`): every
/// address on this machine or the local network an answer names, in any form,
/// a redirect there, and a non-HTTP URL, are not fetched; nothing is written.
#[test]
fn ref_fetch_pdf_never_fetches_this_machine_or_the_local_network() {
    let (_t, root) = demo();
    let m = MockServer::start();
    // Another server on this machine, which would give a PDF: never reached.
    let inside = MockServer::start();
    inside.route("/p.pdf", Route::ok("application/pdf", http_fixture("tiny.pdf")));
    inside.route(
        "/landing",
        Route::ok("text/html", format!("<meta name=\"citation_pdf_url\" content=\"{}/p.pdf\">", inside.url())),
    );
    let port = inside.url().rsplit(':').next().unwrap().to_string();
    let doi = "10.1/local";
    m.route(
        &format!("/openalex/works/doi:{doi}?*"),
        Route::ok(
            "application/json",
            serde_json::json!({
                "title": "An example paper",
                "best_oa_location": {"is_oa": true, "pdf_url": "http://192.168.1.5/p.pdf"},
                "locations": [
                    {"is_oa": true, "pdf_url": "file:///etc/passwd"},
                    {"is_oa": true, "pdf_url": "http://localhost:8080/p.pdf"},
                    {"is_oa": true, "pdf_url": format!("http://[::ffff:127.0.0.1]:{port}/p.pdf")},
                    {"is_oa": true, "pdf_url": "http://169.254.169.254/latest/meta-data"},
                    {"is_oa": true, "pdf_url": "http://100.64.0.1/p.pdf"},
                    {"is_oa": true, "pdf_url": "http://[fd00::1]/p.pdf"},
                ],
            })
            .to_string(),
        ),
    );
    m.route(
        &format!("/s2/paper/DOI:{doi}?*"),
        Route::ok(
            "application/json",
            serde_json::json!({"title": "An example paper", "openAccessPdf": {"url": "http://10.0.0.1/p.pdf"}})
                .to_string(),
        ),
    );
    // The DOI's landing page redirects to this machine.
    m.route(&format!("/doi/{doi}"), Route::redirect(&format!("{}/landing", inside.url())));
    reference(&root, "local", &format!("doi: \"{doi}\""));
    let allow = m.url().trim_start_matches("http://").to_string();
    let (_daemon, mut c) = net_daemon(&root, m.url(), Some(&allow));
    let r = c.call("ref.fetch_pdf", serde_json::json!({ "id": "local" })).unwrap();
    assert_eq!(r["status"], "none", "{r}");
    let notes = r["notes"].to_string();
    assert!(notes.contains("local network"), "{notes}");
    assert_eq!(inside.connections(), 0, "{:?}", inside.paths());
    assert!(!root.join("assets/pdfs/local.pdf").exists());
    // The services themselves were asked (the refusals are of what they named).
    assert!(m.paths().iter().any(|p| p.starts_with("/openalex/")), "{:?}", m.paths());
}

/// Without a test's allowance a daemon reaches nothing on this machine, its
/// services' addresses included, for `ref.fetch_pdf` and `ref.add` alike.
#[test]
fn without_the_test_allowance_this_machine_is_never_fetched() {
    let (_t, root) = demo();
    let m = mock();
    reference(&root, "arx", "eprint: \"2301.00001\"");
    let (_daemon, mut c) = net_daemon(&root, m.url(), None);
    let r = c.call("ref.fetch_pdf", serde_json::json!({ "id": "arx" })).unwrap();
    assert_eq!(r["status"], "none", "{r}");
    assert!(r["notes"].to_string().contains("local network"), "{r}");
    let added = c.call("ref.add", serde_json::json!({ "inputs": ["arXiv:2301.00002"] })).unwrap();
    assert_eq!(added[0]["status"], "failed", "{added}");
    assert!(m.paths().is_empty(), "{:?}", m.paths());
}
