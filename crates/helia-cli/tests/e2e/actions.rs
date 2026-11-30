//! `helia action list|run`, `helia apply` of outbox action invocations and `helia
//! ref search` on a temp copy of `fixtures/actions`, with the search APIs
//! and arXiv served by the mock (`HELIA_*` endpoint variables).

use std::process::Output;

use camino::Utf8Path;
use helia_external::mock::{MockServer, Route};
use serde_json::Value;

use crate::*;

fn run(root: &Utf8Path, m: Option<&MockServer>, args: &[&str]) -> Output {
    let mut c = cmd(root, args);
    c.env("HELIA_NO_DAEMON", "1");
    if let Some(m) = m {
        let b = m.url();
        c.env("HELIA_ARXIV_API", format!("{b}/arxiv/api/query"))
            .env("HELIA_ARXIV_PDF", format!("{b}/arxiv/pdf"))
            .env("HELIA_CROSSREF_API", format!("{b}/crossref"))
            .env("HELIA_OPENALEX_API", format!("{b}/openalex"))
            .env("HELIA_S2_API", format!("{b}/s2"))
            .env("HELIA_DBLP", format!("{b}/dblp"))
            .env(helia_external::http::LOOPBACK_ALLOW_ENV, b.trim_start_matches("http://"));
    }
    c.output().expect("run helia")
}

fn read(root: &Utf8Path, id: &str) -> String {
    std::fs::read_to_string(root.join(format!("entries/{id}.hel"))).unwrap()
}

fn fixture(dir: &str, name: &str) -> Vec<u8> {
    std::fs::read(helia_testing::workspace_root().join("fixtures/external").join(dir).join(name)).unwrap()
}

#[test]
fn action_list_and_run() {
    let (_t, root) = helia_testing::temp_fixture("actions");
    let o = run(&root, None, &["action", "list"]);
    code(&o, 0);
    assert!(stdout(&o).contains("bump (id: entry, by: int = 1) [edit]  ac-0004"), "{}", stdout(&o));
    let o = run(&root, None, &["action", "list", "--json"]);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert!(v.as_array().unwrap().iter().any(|a| a["name"] == "add-paper"));

    let o = run(&root, None, &["action", "run", "bump", "--param", "id=ac-0001", "-p", "by=3", "--dry-run"]);
    code(&o, 0);
    assert!(
        stdout(&o).contains("set ac-0001 count = 4") && stdout(&o).contains("would apply 1 edit"),
        "{}",
        stdout(&o)
    );
    assert!(read(&root, "ac-0001").contains("count: 1"));
    let o = run(&root, None, &["action", "run", "bump", "-p", "id=ac-0001", "-p", "by=3", "--json"]);
    code(&o, 0);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!((v["ok"].clone(), v["applied"].clone()), (Value::Bool(true), Value::from(1)));
    assert!(read(&root, "ac-0001").contains("count: 4"));

    let o = run(&root, None, &["action", "run", "new-meeting", "-p", "title=Sync", "-p", "topic=Linear logic"]);
    code(&o, 0);
    assert!(read(&root, "ac-0005").contains("Agenda for Linear logic on 2026-09-24."));
    // Errors: unknown action, missing parameter, permissions, network.
    code(&run(&root, None, &["action", "run", "nope"]), 1);
    let o = run(&root, None, &["action", "run", "add-todo"]);
    code(&o, 1);
    assert!(stderr(&o).contains("missing parameter `title`"), "{}", stderr(&o));
    code(&run(&root, None, &["action", "run", "sneaky"]), 1);
    let o = run(&root, None, &["action", "run", "add-paper", "-p", "id=arXiv:2301.00001"]);
    assert_ne!(o.status.code(), Some(0));
    assert!(stderr(&o).contains("allow-network"), "{}", stderr(&o));
    code(&run(&root, None, &["action", "run", "bump", "-p", "oops"]), 2);
}

#[test]
fn apply_evaluates_outbox_invocations_later() {
    let (_t, root) = helia_testing::temp_fixture("actions");
    let file = root.join("helia-edits.json");
    std::fs::write(
        &file,
        r#"{"helia-edits": 1, "site": "https://example.net/", "edits": [
            {"op": "action", "name": "bump", "params": {"id": "ac-0001", "by": 10}, "page": "ac-0001", "widget": "base-counter"}]}"#,
    )
    .unwrap();
    // The project changes after the page was built.
    code(&run(&root, None, &["set", "ac-0001", "count", "7"]), 0);
    let o = run(&root, None, &["apply", "helia-edits.json", "--dry-run"]);
    code(&o, 0);
    assert!(read(&root, "ac-0001").contains("count: 7"));
    code(&run(&root, None, &["apply", "helia-edits.json"]), 0);
    assert!(read(&root, "ac-0001").contains("count: 17"), "{}", read(&root, "ac-0001"));
}

#[test]
fn add_paper_through_the_cli_with_the_network_flag() {
    let (_t, root) = helia_testing::temp_fixture("actions");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(
        root.join("helia.toml"),
        format!("{toml}\n[actions]\nallow-network = true\n[external]\nrate-limit-ms = 0\n"),
    )
    .unwrap();
    let m = MockServer::start();
    m.route(
        "/arxiv/api/query?id_list=2301.00001",
        Route::ok("application/atom+xml", fixture("http", "arxiv-2301.00001.xml")),
    );
    m.route("/arxiv/pdf/2301.00001", Route::ok("application/pdf", fixture("http", "tiny.pdf")));
    let o = run(
        &root,
        Some(&m),
        &["action", "run", "add-paper", "-p", "id=arXiv:2301.00001", "-p", "tags=logic", "-p", "tags=monads"],
    );
    code(&o, 0);
    let src =
        std::fs::read_to_string(root.join("entries/references/lovelace2023graded/lovelace2023graded.hel")).unwrap();
    assert!(src.contains("tags: (\"logic\", \"monads\")"), "{src}");
    assert!(root.join("assets/pdfs/lovelace2023graded.pdf").exists());
}

#[test]
fn ref_search_end_to_end() {
    let (_t, root) = helia_testing::temp_fixture("actions");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[external]\nrate-limit-ms = 0\n")).unwrap();
    let m = MockServer::start();
    m.route("/arxiv/api/query?*", Route::ok("application/atom+xml", fixture("search", "arxiv.xml")));
    m.route("/crossref/works?*", Route::ok("application/json", fixture("search", "crossref.json")));
    m.route("/openalex/works?*", Route::ok("application/json", fixture("search", "openalex.json")));
    m.route("/s2/graph/v1/paper/search?*", Route::ok("application/json", fixture("search", "s2.json")));
    m.route("/dblp/search/publ/api?*", Route::ok("application/json", fixture("search", "dblp.json")));
    let o = run(&root, Some(&m), &["ref", "search", "linear logic"]);
    code(&o, 0);
    let out = stdout(&o);
    assert!(out.starts_with(" 1. Linear logic (1987)"), "{out}");
    assert!(out.contains("helia ref add doi:10.1016/0304-3975(87)90045-4"), "{out}");
    assert!(out.contains("helia ref add arXiv:2405.12345"), "{out}");
    let o = run(
        &root,
        Some(&m),
        &["ref", "search", "linear logic", "--json", "--limit", "2", "--source", "crossref", "--source", "openalex"],
    );
    code(&o, 0);
    let v: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["hits"].as_array().unwrap().len(), 2);
    assert_eq!(v["sources"].as_array().unwrap().len(), 2);
    code(&run(&root, Some(&m), &["ref", "search", "x", "--source", "google"]), 2);
    // Every source failing is an error exit.
    let dead = MockServer::start();
    let o = run(&root, Some(&dead), &["ref", "search", "linear logic"]);
    code(&o, 1);
    assert!(stderr(&o).contains("warning: crossref: HTTP 404"), "{}", stderr(&o));
}

#[test]
fn paper_search_widget_builds_with_contact_only_when_configured() {
    let (_t, root) = helia_testing::temp_fixture("actions");
    code(&run(&root, None, &["build"]), 0);
    let html = std::fs::read_to_string(root.join("output/public/papers.html")).unwrap();
    assert!(html.contains("data-widget=\"base-paper-search\""), "{html}");
    assert!(html.contains("&quot;contact&quot;:null"), "no email by default");
    let toml = std::fs::read_to_string(root.join("helia.toml")).unwrap();
    std::fs::write(root.join("helia.toml"), format!("{toml}\n[references]\ncontact-email = \"me@example.org\"\n"))
        .unwrap();
    code(&run(&root, None, &["build"]), 0);
    let html = std::fs::read_to_string(root.join("output/public/papers.html")).unwrap();
    assert!(html.contains("&quot;contact&quot;:&quot;me@example.org&quot;"));
}
