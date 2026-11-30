//! Self-test of the suite's helpers (`src/lib.rs`): the `helia` binary is
//! found, projects are written, `helia check --json` is parsed, sidecar facts
//! are decoded. Not a spec row by itself; every other test file depends on
//! these helpers behaving.

use helia_conformance::*;

#[test]
fn helpers_build_check_and_decode_facts() {
    let f = TestProject::new()
        .entry("t-0001", "#helia.meta(title: [One])\nHello @t-0002.\n")
        .entry("t-0002", "#helia.meta(title: [Two])\nSee @t-0009.\n")
        .build();
    let src = f.read("entries/t-0002.hel");
    let (r, d) = f.check_with(&[]);
    r.code(1);
    d.expect_at("E-DANGLING-LINK", "error", "t-0002", &src, "@t-0009");
    let b = f.build(&[]);
    b.code(1);
    assert!(f.exists("output/t-0001.html") && f.exists("output/t-0002.html"), "{:?}", f.list("output"));
    let facts = f.sidecar_facts("output", "t-0001");
    assert!(facts.has("link", &["t-0001", "t-0002"]), "{facts:?}");
    assert!(facts.has("title", &["t-0001", "One"]), "{facts:?}");
    let mut project = f.open();
    let _ = project.build(None);
    assert!(entry_facts(&mut project, "t-0001").has("kind", &["t-0001", "note"]));
}

#[test]
fn doc_harness_extracts_fences() {
    let md = "text\n```typst helia:skip\n#let x = 1\n```\n\n````typst\n```\ninner\n```\n````\n";
    let blocks = code_blocks("x.md", md);
    assert_eq!(blocks.len(), 2);
    assert!(blocks[0].skipped() && blocks[0].lang() == "typst" && blocks[0].line == 2);
    assert_eq!(blocks[1].text, "```\ninner\n```\n");
    assert!(!blocks[1].skipped());
}
