//! T1 fuzz invariant as a property test that runs in `cargo test`: arbitrary
//! strings and typst token soups elaborate (both passes), infer and
//! evaluate without panicking and within the step budget. The same check as
//! the `cargo-fuzz` target in `crates/helia-elab/fuzz`.

use helia_core::{EntryId, Pass, Target};
use proptest::prelude::*;

const TOKENS: &[&str] = &[
    "#",
    "let",
    " ",
    "\n",
    "\n\n",
    "x",
    "y",
    "f",
    "=",
    "(",
    ")",
    "[",
    "]",
    "{",
    "}",
    ",",
    ":",
    ";",
    "..",
    "=>",
    "+",
    "-",
    "*",
    "/",
    "==",
    "<",
    "and",
    "not",
    "in",
    "if",
    "else",
    "for",
    "while",
    "break",
    "continue",
    "return",
    "true",
    "none",
    "auto",
    "1",
    "2.5",
    "\"s\"",
    "`r`",
    "```py\nx\n```",
    "$x$",
    "$ y $",
    "_",
    "\\",
    "@x",
    "<l>",
    "= ",
    "- ",
    "+ ",
    "/ t: ",
    "show",
    "set",
    "heading",
    "emph",
    "strong",
    "import",
    "include",
    "\"lib\"",
    "context",
    "helia.meta(",
    "helia.query(",
    "helia.link(",
    "helia.kind(",
    "title:",
    "range(",
    ".map(",
    ".at(",
    "calc.pow(",
    "str(",
    "type(",
    "repr(",
    "json(",
    "\"{}\"",
    "while true {}",
    "f(f)",
    "12pt",
    "<",
    ">",
    "//",
    "/*",
    "*/",
    "~",
    "--",
    "...",
    "'",
    "\"",
];

fn check(src: &str) {
    let host = helia_testing::StubHost::new();
    let opts = helia_elab::ElabOptions { step_limit: 20_000, ..Default::default() };
    for pass in [Pass::Facts, Pass::Render { target: Target::Html }] {
        let m = helia_elab::elaborate_with(&host, &EntryId::new("fuzz"), src, pass, &opts);
        assert!(
            !m.diagnostics.iter().any(|d| d.message.contains("internal error")),
            "panic inside the elaborator for {src:?}: {:?}",
            m.diagnostics
        );
        // Every diagnostic span lies within the source.
        for d in &m.diagnostics {
            if let Some(s) = &d.span {
                assert!(s.range.start <= s.range.end && s.range.end <= src.len(), "bad span {s:?} for {src:?}");
            }
        }
    }
    let (_, diags) = helia_elab::infer(&host, &EntryId::new("fuzz"), src);
    for d in diags {
        if let Some(s) = &d.span {
            assert!(s.range.end <= src.len());
        }
    }
    if src.len() < 200 {
        let _ = helia_elab::eval_repr(src);
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_strings_never_panic(s in "\\PC{0,200}") {
        check(&s);
    }

    #[test]
    fn token_soup_never_panics(toks in prop::collection::vec(prop::sample::select(TOKENS), 0..80)) {
        check(&toks.concat());
    }
}

#[test]
fn pathological_inputs_terminate() {
    // Unoptimized builds recurse deeper than the 2 MiB test-thread default
    // allows on the 5000-deep inputs (on macOS at least).
    std::thread::Builder::new().stack_size(16 << 20).spawn(pathological_inputs).unwrap().join().unwrap();
}

fn pathological_inputs() {
    for src in [
        "#while true {}",
        "#let f(x) = f(x)\n#f(1)",
        "#let s = \"a\"\n#while true { s = s + s }",
        "#let c = [x]\n#while true { c = [#c #c] }",
        "#range(100000000)",
        "#(\"a\" * 100000000)",
        "#((1,) * 100000000)",
        "#let f(n) = if n == 0 { 0 } else { f(n - 1) + 1 }\n#f(100000)",
        &"(".repeat(5000),
        &"[".repeat(5000),
        &"#{".repeat(3000),
        &"- ".repeat(3000),
        &"#let x = 1\n".repeat(2000),
        "#let c = [x]\n#for i in range(40) { c = emph(c) }\n#c",
    ] {
        check(src);
    }
}
