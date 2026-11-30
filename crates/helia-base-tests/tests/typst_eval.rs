//! Evaluate every base layout with the typst CLI against a stub `project`
//! namespace (`typst-stub/`), for both targets. Catches layout code that
//! parses but does not evaluate (wrong arity, bad method, type errors).
//! Skipped, with a note on stderr, when `typst` is not on PATH.

use std::process::Command;

use helia_base_tests::*;

/// Base entries in dependency order (importers after what they import).
const ORDER: &[&str] = &[
    "note",
    "template",
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "example",
    "remark",
    "proof",
    "todo",
    "daily",
    "weekly",
    "journal",
    "reference",
    "actions",
    "widget",
    "playground",
    "scene",
    "slides",
    "library",
    "agenda",
    "clock",
    "counter",
    "video",
    "paper-search",
    "graph",
    "extern-preamble",
    "index",
    "query",
    "relations",
    "latex",
    "katex",
    "graphviz",
    "shell",
    "python",
    "agda-check",
    "typst",
    "runner",
    "literate",
    "external",
    "nlab",
    "wikipedia",
    "links",
];

fn typst_available() -> bool {
    Command::new("typst").arg("--version").output().is_ok_and(|o| o.status.success())
}

/// One typst document: the stub import, every base entry with its
/// `@base` imports and `#show: <kind>` lines removed (an entry applying a
/// kind it imports; the stub `helia.kind` is a dictionary), then the driver.
fn assemble() -> String {
    let stub = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("typst-stub");
    let mut doc = String::from("#import \"helia.typ\"\n");
    for name in ORDER {
        let src = std::fs::read_to_string(base_entries().join(format!("{name}.hel"))).unwrap();
        doc.push_str(&format!("// ---- @base/{name}\n"));
        for line in src.lines().filter(|l| !l.starts_with("#import \"@base/") && !l.starts_with("#show: ")) {
            doc.push_str(line);
            doc.push('\n');
        }
    }
    doc.push_str(&std::fs::read_to_string(stub.join("driver.typ")).unwrap());
    doc
}

#[test]
fn every_base_entry_is_covered() {
    let mut names: Vec<String> =
        helia_files(&base_entries()).iter().map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect();
    names.sort();
    let mut order: Vec<String> = ORDER.iter().map(|s| s.to_string()).collect();
    order.sort();
    assert_eq!(names, order, "tests/typst_eval.rs ORDER must list every base entry");
}

#[test]
fn layouts_evaluate_under_typst_with_a_stub_project() {
    if !typst_available() {
        eprintln!("skipped: typst CLI not on PATH");
        return;
    }
    let stub = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("typst-stub");
    let dir = tempfile::tempdir().unwrap();
    for f in ["helia.typ", "date.typ"] {
        std::fs::copy(stub.join(f), dir.path().join(f)).unwrap();
    }
    std::fs::write(dir.path().join("all.typ"), assemble()).unwrap();
    for target in ["html", "pdf"] {
        let out = Command::new("typst")
            .current_dir(dir.path())
            .args(["compile", "--input", &format!("target={target}"), "all.typ", "all.pdf"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "target {target}: typst failed:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn base_pdf_preamble_compiles() {
    if !typst_available() {
        eprintln!("skipped: typst CLI not on PATH");
        return;
    }
    let note = std::fs::read_to_string(base_entries().join("note.hel")).unwrap();
    let preamble = raw_blocks(&note)
        .into_iter()
        .find(|r| r.contains("#set page("))
        .expect("note.hel has a typst preamble raw block");
    let doc = format!(
        "{preamble}\n= A heading\n\nSome text with $x^2$, a #link(\"https://example.net\")[link] and code:\n\n```rust\nfn main() {{}}\n```\n"
    );
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("p.typ"), doc).unwrap();
    let out = Command::new("typst").current_dir(dir.path()).args(["compile", "p.typ", "p.pdf"]).output().unwrap();
    assert!(out.status.success(), "preamble does not compile:\n{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        out.stderr.is_empty() || !String::from_utf8_lossy(&out.stderr).contains("warning"),
        "preamble compiles with warnings:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
