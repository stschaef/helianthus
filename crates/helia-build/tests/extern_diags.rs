//! Extern failures through helia-build (conformance bugs B-12, B-13, B-15):
//! codes survive the effects stage, `check` runs render externs, and the
//! guessed span is a call of the extern.

use helia_build::{Project, ProjectOptions};

fn opts() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

const DECL: &str = "#let slow = helia.extern(name: \"slow\", args: (src: \"string\"), returns: \"svg\",\n  run: (command: (\"fake-extern\", \"sleep:3000\"), stdin: (src) => src, timeout: 1))\n\
#let bad = helia.extern(name: \"bad\", args: (src: \"string\"), returns: \"svg\",\n  run: (command: (\"fake-extern\", \"fail\"), stdin: (src) => src))\n";

fn project(body: &str) -> (tempfile::TempDir, camino::Utf8PathBuf, Project) {
    let (t, root) = helia_testing::temp_fixture("minimal");
    std::fs::write(root.join("entries/ext-0001.hel"), format!("#helia.meta(title: [E])\n{DECL}{body}")).unwrap();
    let f = Project::open_with(&root, opts()).unwrap();
    (t, root, f)
}

#[test]
fn render_extern_timeout_keeps_its_code() {
    let (_t, _root, mut f) = project("A #slow(\"a\")\n");
    let r = f.build(Some("public"));
    assert!(r.diagnostics.iter().any(|d| d.diagnostic.code == "E-EXTERN-TIMEOUT"), "{:#?}", r.diagnostics);
}

#[test]
fn check_runs_render_externs_and_spans_the_call() {
    let (_t, _root, mut f) = project("#let note(x) = x\n#note[hi] and #bad(\"q\")\n");
    let c = f.check(false);
    assert!(c.failed, "{:#?}", c.diagnostics);
    let d = c.diagnostics.iter().find(|d| d.diagnostic.code == "E-EXTERN").expect("E-EXTERN");
    let src = std::fs::read_to_string(_root.join("entries/ext-0001.hel")).unwrap();
    let s = d.diagnostic.span.as_ref().expect("span");
    assert_eq!(&src[s.range.clone()], "bad", "{d:#?}");
}
