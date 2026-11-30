//! `helia build`, `helia check`. Expectations are derived from the fixture files
//! (`fixtures/minimal` evolves), not hard-coded.

use crate::*;

#[test]
fn build_private() {
    let (_t, root) = minimal();
    let n = page_count(&root);
    let o = helia(&root, &["build", "--profile", "private"]);
    code(&o, 0);
    assert!(stdout(&o).starts_with(&format!("built {n} pages (")), "{}", stdout(&o));
    let out = root.join("output/private");
    for id in entry_ids(&root).into_iter().chain(bib_keys(&root)) {
        assert!(out.join(format!("{id}.html")).is_file(), "{id}.html");
        assert!(out.join(format!("{id}.json")).is_file(), "{id}.json");
    }
    for f in
        ["graph.json", "facts.json", "helia/theme.css", "helia/highlight.css", "helia/runtime.js", ".helia-manifest"]
    {
        assert!(out.join(f).is_file(), "{f}");
    }
    let graph: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("graph.json")).unwrap()).unwrap();
    assert_eq!(graph["nodes"].as_array().unwrap().len(), n);
    let sidecar: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(out.join("min-0001.json")).unwrap()).unwrap();
    assert_eq!(sidecar["id"], "min-0001");
    assert!(sidecar["facts"].as_array().unwrap().iter().any(|f| f["relation"] == "entry"));
    // Second build: nothing rewritten.
    let o = helia(&root, &["build", "--profile", "private"]);
    code(&o, 0);
    assert!(stdout(&o).contains("(0 written"), "{}", stdout(&o));
}

#[test]
fn build_public_refuses_html() {
    let (_t, root) = minimal();
    let o = helia(&root, &["build", "--profile", "public"]);
    let err = stderr(&o);
    let users: Vec<(String, String)> = sources(&root).into_iter().filter(|(_, s)| s.contains("helia.html(")).collect();
    assert!(!users.is_empty(), "fixtures/minimal uses helia.html");
    code(&o, 1);
    assert!(err.contains("error[E-HTML-DISALLOWED]"), "{err}");
    for line in err.lines().filter(|l| l.starts_with("error[")) {
        assert!(line.starts_with("error[E-HTML-DISALLOWED]"), "only E-HTML-DISALLOWED: {err}");
    }
    let (id, src) = &users[0];
    if !src.contains("#show:") {
        let (l, c) = line_col(src, "helia.html(").unwrap();
        assert!(err.contains(&format!("--> entries/{id}.hel:{l}:{c}")), "line:col {l}:{c} in {err}");
    }
    // Pages are still written for every public entry.
    for (id, s) in sources(&root) {
        if s.contains("visibility: \"public\"") {
            assert!(root.join(format!("output/public/{id}.html")).is_file(), "{id}");
        }
    }
}

#[test]
fn build_json_and_pdf() {
    let (_t, root) = minimal();
    let o = helia(&root, &["build", "--json", "--pdf"]);
    code(&o, 0);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(v["pages"], page_count(&root));
    assert_eq!(v["profile"], "private");
    assert!(v["diagnostics"].as_array().unwrap().is_empty());
    assert!(v["timings"]["total_ms"].is_number());
}

#[test]
fn check_clean_and_json() {
    let (_t, root) = minimal();
    let n = entry_ids(&root).len();
    let o = helia(&root, &["check"]);
    code(&o, 0);
    assert!(stdout(&o).trim().ends_with(&format!("checked {n} entries: 0 errors, 0 warnings")), "{}", stdout(&o));
    let o = helia(&root, &["check", "--json"]);
    code(&o, 0);
    assert_eq!(stdout(&o).trim(), "[]");
    // Nothing written.
    assert!(!root.join("output").exists());
}

#[test]
fn check_reports_errors_with_positions() {
    let (_t, root) = minimal();
    let p = root.join("entries/min-0005.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    let s = format!("{}\nSee @no-such-entry.\n", s.trim_end());
    std::fs::write(&p, &s).unwrap();
    let (line, col) = line_col(&s, "@no-such-entry").unwrap();
    let o = helia(&root, &["check"]);
    code(&o, 1);
    let out = stdout(&o);
    assert!(out.contains("error[E-DANGLING-LINK]"), "{out}");
    assert!(out.contains(&format!("--> entries/min-0005.hel:{line}:{col}")), "{out}");
    let o = helia(&root, &["check", "--json"]);
    code(&o, 1);
    let v: serde_json::Value = serde_json::from_str(&stdout(&o)).unwrap();
    let d = v.as_array().unwrap().iter().find(|d| d["code"] == "E-DANGLING-LINK").unwrap();
    assert_eq!(d["entry"], "min-0005");
    assert_eq!(d["path"], "entries/min-0005.hel");
    assert_eq!(d["line"], line);
    assert_eq!(d["column"], col);
    assert_eq!(d["severity"], "error");
    assert!(d["range"].is_array() && d["end_line"].is_number());
}

#[test]
fn check_strict_fails_on_warnings() {
    let (_t, root) = minimal();
    let p = root.join("entries/min-0005.hel");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, s.replacen("#helia.meta(", "#helia.meta(flavour: \"odd\", ", 1)).unwrap();
    let o = helia(&root, &["check"]);
    code(&o, 0);
    let o = helia(&root, &["check", "--strict"]);
    code(&o, 1);
    assert!(stdout(&o).contains("W-UNKNOWN-FIELD"), "{}", stdout(&o));
}

#[test]
fn no_project_is_a_usage_error() {
    let tmp = tempfile::tempdir().unwrap();
    let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
    let o = helia(&root, &["build"]);
    code(&o, 2);
    assert!(stderr(&o).contains("no helia.toml"), "{}", stderr(&o));
    // --root from elsewhere, and discovery from a subdirectory.
    let (_t, project) = minimal();
    let o = helia(&root, &["--root", project.as_str(), "check"]);
    code(&o, 0);
    let o = helia(&project.join("entries"), &["check"]);
    code(&o, 0);
}
