//! Noweb expansion, ordering, diagnostics, markers, detangling.

use helia_core::codes;
use helia_literate::{
    Comment, Index, Origin, Piece, TangleOptions, anchor_for, default_comment, detangle, pieces_from_facts,
    write_if_changed,
};

fn piece(entry: &str, seq: u32, name: &str, file: &str, lang: &str, line: u32, text: &str) -> Piece {
    Piece {
        entry: entry.into(),
        name: name.into(),
        lang: lang.into(),
        file: file.into(),
        order: 0,
        seq,
        hash: Piece::compute_hash(entry, seq, name, text),
        anchor: anchor_for(entry, name, seq, 0),
        line,
        after: String::new(),
        text: text.into(),
    }
}

fn opts() -> TangleOptions {
    TangleOptions::default()
}

#[test]
fn noweb_indentation_and_multiple_refs() {
    let ix = Index::new(vec![
        piece("a", 1, "main.py", "main.py", "python", 3, "def main():\n    <<body>>\n\n<<footer>>\n"),
        piece("a", 2, "body", "", "python", 9, "x = 1\nif x:\n    print(x)\n"),
        piece("b", 1, "footer", "", "python", 4, "main()\n"),
    ]);
    assert!(ix.diagnostics().is_empty(), "{:?}", ix.diagnostics());
    let t = ix.tangle("main.py", &opts()).unwrap();
    assert_eq!(t.text, "def main():\n    x = 1\n    if x:\n        print(x)\n\nmain()\n");
    // Origins: line 3 of the file is line 1 (0-based) of `body`, indented by 4.
    assert_eq!(t.lines[2], Origin::Piece { piece: 1, line: 1, indent: 4 });
    assert_eq!(ix.origin(&t, 6), Some((2, 0)));
    assert_eq!(ix.files_of(1), vec!["main.py".to_string()]);
    assert_eq!(ix.used_in("body"), &[0]);
}

#[test]
fn appends_order_by_order_then_entry_then_seq_and_after() {
    let mut ps = vec![
        piece("e2", 1, "r", "out.sh", "sh", 1, "two\n"),
        piece("e1", 2, "r", "", "sh", 1, "one-b\n"),
        piece("e1", 1, "r", "", "sh", 1, "one-a\n"),
        piece("e3", 1, "r", "", "sh", 1, "first\n"),
        piece("e0", 1, "r", "", "sh", 1, "after-e2\n"),
        piece("e0", 2, "r", "", "sh", 1, "after-e2-second\n"),
    ];
    ps[3].order = -1;
    ps[4].after = "e2".into();
    ps[5].after = "e2".into();
    let ix = Index::new(ps);
    assert!(ix.diagnostics().is_empty(), "{:?}", ix.diagnostics());
    let t = ix.tangle("out.sh", &opts()).unwrap();
    assert_eq!(t.text, "first\none-a\none-b\ntwo\nafter-e2\nafter-e2-second\n");
}

#[test]
fn after_unknown_entry_warns_and_keeps_default_order() {
    let mut ps = vec![piece("a", 1, "r", "r.txt", "", 5, "a\n"), piece("b", 1, "r", "", "", 7, "b\n")];
    ps[1].after = "zzz".into();
    let ix = Index::new(ps);
    let d = ix.diagnostics();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].code, codes::W_TANGLE_AFTER);
    assert!(!d[0].error);
    assert_eq!((d[0].entry.as_str(), d[0].line), ("b", 6));
    assert_eq!(ix.tangle("r.txt", &opts()).unwrap().text, "a\nb\n");
}

#[test]
fn diagnostics_undefined_cycle_lang_file() {
    let ix = Index::new(vec![
        piece("a", 1, "root", "x.js", "js", 10, "<<missing>>\n<<loop1>>\n"),
        piece("a", 2, "loop1", "", "js", 20, "  <<loop2>>\n"),
        piece("b", 1, "loop2", "", "js", 30, "<<loop1>>\n"),
        piece("b", 2, "root", "", "python", 40, "oops\n"),
        piece("c", 1, "other", "x.js", "js", 50, "second root\n"),
        piece("c", 2, "abs", "/etc/passwd", "", 60, "no\n"),
    ]);
    let got: Vec<(&str, &str, u32)> = ix.diagnostics().iter().map(|d| (d.code, d.entry.as_str(), d.line)).collect();
    assert!(got.contains(&(codes::E_TANGLE_UNDEFINED, "a", 10)), "{got:?}");
    assert!(got.contains(&(codes::E_TANGLE_CYCLE, "b", 30)), "{got:?}");
    assert!(got.contains(&(codes::E_TANGLE_LANG, "b", 39)), "{got:?}");
    assert!(got.contains(&(codes::E_TANGLE_FILE, "c", 49)), "{got:?}");
    assert!(got.contains(&(codes::E_TANGLE_PATH, "c", 59)), "{got:?}");
    // The cycle message names the chunks.
    let cyc = ix.diagnostics().iter().find(|d| d.code == codes::E_TANGLE_CYCLE).unwrap();
    assert!(cyc.message.contains("<<loop1>> -> <<loop2>> -> <<loop1>>"), "{}", cyc.message);
    // Tangling still terminates; undefined refs stay verbatim.
    let t = ix.tangle("x.js", &opts()).unwrap();
    assert!(t.text.starts_with("<<missing>>\n"));
    // Spans: line 10 of a source.
    let src = (1..=12).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    let d = ix.diagnostics().iter().find(|d| d.code == codes::E_TANGLE_UNDEFINED).unwrap();
    let r = d.span_in(&src).unwrap();
    assert_eq!(&src[r], "line 10");
}

#[test]
fn markers_and_detangle_roundtrip() {
    let src_a = "#import \"@base/literate\": chunk\n#chunk(file: \"m.js\")[\n  ```js\n  function main() {\n    <<body>>\n  }\n  ```\n]\n";
    let src_b = "#chunk(name: \"body\")[\n```js\nconsole.log(1)\nconsole.log(2)\n```\n]\n";
    let ix = Index::new(vec![
        piece("a", 1, "m.js", "m.js", "js", 4, "function main() {\n  <<body>>\n}\n"),
        piece("b", 1, "body", "", "js", 3, "console.log(1)\nconsole.log(2)\n"),
    ]);
    let c = default_comment("js").unwrap();
    let t = ix.tangle("m.js", &TangleOptions { markers: Some(c.clone()) }).unwrap();
    let a = &ix.pieces[0].anchor;
    let b = &ix.pieces[1].anchor;
    assert_eq!(
        t.text,
        format!(
            "// helia:begin a {a} 4\nfunction main() {{\n  // helia:begin b {b} 3\n  console.log(1)\n  console.log(2)\n  // helia:end b {b}\n}}\n// helia:end a {a}\n"
        )
    );
    assert_eq!(t.lines[0], Origin::Marker);

    // Unchanged file: no edits.
    let source = |e: &str| Some(if e == "a" { src_a.to_string() } else { src_b.to_string() });
    let d = detangle::detangle(&ix, &t.text, &c, &source);
    assert!(d.edits.is_empty() && d.diagnostics.is_empty(), "{d:?}");
    assert_eq!(d.regions, 2);

    // Edit a line of the nested chunk and one of the root.
    let edited =
        t.text.replace("console.log(2)", "console.log(42)").replace("function main() {", "function main(argv) {");
    let d = detangle::detangle(&ix, &edited, &c, &source);
    assert!(d.diagnostics.is_empty(), "{:?}", d.diagnostics);
    assert_eq!(d.edits.len(), 2);
    let ea = d.edits.iter().find(|e| e.entry == "a").unwrap();
    assert!(ea.source.contains("  function main(argv) {\n    <<body>>\n  }\n"), "{}", ea.source);
    let eb = d.edits.iter().find(|e| e.entry == "b").unwrap();
    assert_eq!(eb.source, src_b.replace("console.log(2)", "console.log(42)"));

    // Deleting an expansion is refused.
    let broken = format!("// helia:begin a {a} 4\nfunction main() {{\n}}\n// helia:end a {a}\n");
    let d = detangle::detangle(&ix, &broken, &c, &source);
    assert!(d.edits.is_empty());
    assert_eq!(d.diagnostics[0].code, codes::E_DETANGLE);
}

#[test]
fn comment_unwrap_block_syntax() {
    let c = Comment { start: "(* ".into(), end: " *)".into() };
    assert_eq!(c.unwrap("  (* helia:end a b *)"), Some("helia:end a b"));
    assert_eq!(c.unwrap("let x = 1"), None);
}

#[test]
fn facts_roundtrip() {
    let p = piece("ent", 3, "n", "f.agda", "agda", 12, "a\n<<m>>\n");
    let facts = p.facts();
    assert_eq!(facts.len(), 3);
    assert_eq!(facts[2].relation.as_str(), "chunk-ref");
    let back = pieces_from_facts(facts.iter());
    assert_eq!(back, vec![p]);
}

#[test]
fn write_only_changed() {
    let dir = tempfile::tempdir().unwrap();
    let p = camino::Utf8PathBuf::from_path_buf(dir.path().join("sub/x.txt")).unwrap();
    assert!(write_if_changed(&p, "a\n").unwrap());
    let m1 = std::fs::metadata(&p).unwrap().modified().unwrap();
    assert!(!write_if_changed(&p, "a\n").unwrap());
    assert_eq!(std::fs::metadata(&p).unwrap().modified().unwrap(), m1);
    assert!(write_if_changed(&p, "b\n").unwrap());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "b\n");
}

#[test]
fn agda_bundle_follows_imports() {
    let ix = Index::new(vec![
        piece("a", 1, "Main.agda", "Main.agda", "agda", 1, "module Main where\nopen import Lib\n"),
        piece("a", 2, "Lib.agda", "Lib.agda", "agda", 5, "module Lib where\n"),
        piece("a", 3, "Other.agda", "Other.agda", "agda", 9, "module Other where\n"),
    ]);
    let b = ix.agda_bundle("Main.agda").unwrap();
    assert_eq!(
        b,
        "@@fx-main Main\n@@fx-file Lib\nmodule Lib where\n@@fx-file Main\nmodule Main where\nopen import Lib\n"
    );
}

#[test]
fn shebang_stays_first_and_detangles() {
    let src = "#chunk(file: \"run.sh\")[```sh\n#!/bin/sh\necho hi\n```]\n";
    let ix = Index::new(vec![piece("s", 1, "run.sh", "run.sh", "sh", 2, "#!/bin/sh\necho hi\n")]);
    let c = default_comment("sh").unwrap();
    let t = ix.tangle("run.sh", &TangleOptions { markers: Some(c.clone()) }).unwrap();
    let a = &ix.pieces[0].anchor;
    assert_eq!(t.text, format!("#!/bin/sh\n# helia:begin s {a} 2\necho hi\n# helia:end s {a}\n"));
    let edited = t.text.replace("echo hi", "echo bye");
    let d = detangle::detangle(&ix, &edited, &c, &|_| Some(src.to_string()));
    assert!(d.diagnostics.is_empty(), "{:?}", d.diagnostics);
    assert_eq!(d.edits[0].source, src.replace("echo hi", "echo bye"));
}
