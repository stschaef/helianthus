//! Whole-project fixtures elaborated through an on-demand host.

use crate::common;

use common::project_host::ProjectHost;
use helia_core::*;

fn run_project(name: &str, skip: &[&str]) -> Vec<String> {
    helia_testing::pin_time();
    let h = ProjectHost::for_fixture(name);
    let mut failures = Vec::new();
    for id in h.ids() {
        if skip.iter().any(|s| id.as_str().starts_with(s)) {
            continue;
        }
        let src = h.sources[&id].clone();
        for pass in [Pass::Facts, Pass::Render { target: Target::Html }] {
            let m = helia_elab::elaborate(&h, &id, &src, pass);
            let errs: Vec<String> =
                m.diagnostics.iter().filter(|d| d.is_error()).map(|d| d.render_human(Some(&src))).collect();
            if !errs.is_empty() {
                failures.push(format!("{id} {pass:?}:\n  {}", errs.join("\n  ")));
            }
        }
    }
    failures
}

#[test]
fn base_library_elaborates() {
    let h = ProjectHost::for_fixture("minimal");
    assert!(h.ids().iter().filter(|i| i.is_base()).count() >= 16, "base library not found");
    let f = run_project("minimal", &["min-"]);
    assert!(f.is_empty(), "{}", f.join("\n"));
}

#[test]
fn kinds_fixture_valid_entries() {
    let f = run_project("kinds", &["kin-bad"]);
    assert!(f.is_empty(), "{}", f.join("\n"));
}

#[test]
fn kinds_fixture_invalid_entries() {
    helia_testing::pin_time();
    let h = ProjectHost::for_fixture("kinds");
    for id in h.ids().into_iter().filter(|i| i.as_str().starts_with("kin-bad")) {
        let src = h.sources[&id].clone();
        let expected = src
            .lines()
            .next()
            .and_then(|l| l.split("Expected: ").nth(1))
            .and_then(|s| s.split_whitespace().next())
            .unwrap_or("");
        let m = helia_elab::elaborate(&h, &id, &src, Pass::Facts);
        let codes: Vec<String> = m.diagnostics.iter().map(|d| d.code.to_string()).collect();
        assert!(codes.iter().any(|c| c == expected), "{id}: expected {expected}, got {:#?}", m.diagnostics);
    }
}
