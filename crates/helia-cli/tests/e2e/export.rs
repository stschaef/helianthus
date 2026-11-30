//! `helia export --to md|latex` (work queue item 11): one entry with its
//! supporting files and `.bib`, `--stdout`, `--fragment`, `--math tex`,
//! `--all`, determinism, bad arguments.

use crate::*;

#[test]
fn export_markdown_and_latex() {
    let (_t, root) = minimal();
    // Markdown, TeX math: document + bibliography + supporting files.
    let o = helia(&root, &["--no-daemon", "export", "--to", "md", "min-0005", "--math", "tex"]);
    code(&o, 0);
    assert!(stdout(&o).trim().ends_with("min-0005.md"), "{}", stdout(&o));
    let md = std::fs::read_to_string(root.join("min-0005.md")).unwrap();
    assert!(md.starts_with("---\ntitle: \"A cited, embedded note\""), "{md}");
    assert!(root.join("min-0005.bib").is_file());
    assert!(std::fs::read_to_string(root.join("min-0005.bib")).unwrap().contains("knuth84"));
    assert!(root.join("min-0005_files/tiny.pdf").is_file());

    // Re-export is byte-identical (deterministic).
    code(&helia(&root, &["--no-daemon", "export", "--to", "md", "min-0005", "--math", "tex", "--out", "again.md"]), 0);
    assert_eq!(std::fs::read_to_string(root.join("again.md")).unwrap().replace("again_files", "min-0005_files"), md);

    // LaTeX fragment to stdout: no preamble, natbib citation with locator.
    let o = helia(&root, &["--no-daemon", "export", "--to", "latex", "min-0005", "--fragment", "--stdout"]);
    code(&o, 0);
    let tex = stdout(&o);
    assert!(!tex.contains("\\documentclass"), "{tex}");
    assert!(tex.contains("\\cite[p.~3]{knuth84}"), "{tex}");
    assert!(!root.join("min-0005.tex").exists(), "--stdout writes nothing");

    // Standalone LaTeX with biblatex.
    let o = helia(
        &root,
        &["--no-daemon", "export", "--to", "latex", "min-0005", "--bib", "biblatex", "--out", "paper.tex"],
    );
    code(&o, 0);
    let tex = std::fs::read_to_string(root.join("paper.tex")).unwrap();
    assert!(tex.contains("\\documentclass") && tex.contains("\\begin{document}"), "{tex}");
    assert!(tex.contains("biblatex") && tex.contains("\\printbibliography"), "{tex}");
    assert!(root.join("paper.bib").is_file());
}

#[test]
fn export_all_and_errors() {
    let (_t, root) = minimal();
    let o = helia(&root, &["--no-daemon", "export", "--to", "md", "--all", "--out", "md"]);
    code(&o, 0);
    let n = stdout(&o).lines().count();
    assert!(n >= 5, "{}", stdout(&o));
    assert!(root.join("md/min-0005.md").is_file());
    assert!(root.join("md/references.bib").is_file() || root.join("md/assets").is_dir());

    code(&helia(&root, &["--no-daemon", "export", "--to", "docx", "min-0005"]), 2);
    code(&helia(&root, &["--no-daemon", "export", "--to", "md"]), 2);
    code(&helia(&root, &["--no-daemon", "export", "--to", "md", "min-0005", "--math", "mathml"]), 2);
    let o = helia(&root, &["--no-daemon", "export", "--to", "md", "no-such-entry"]);
    code(&o, 1);
    assert!(stderr(&o).contains("no-such-entry"));
}

/// `helia export --to bib|hayagriva`: every reference (hand-written and the
/// bibliography's), a `--query` subset, stdout, determinism, and the
/// per-entry `.bib` / `.yml` files `helia build` writes next to pages.
#[test]
fn export_references_bib_and_hayagriva() {
    let (_t, root) = minimal();
    std::fs::write(
        root.join("entries/thesis-ref.hel"),
        "#import \"@base/reference\": reference\n#show: reference\n#helia.meta(title: [A Thesis on Types & Things], entry-type: \"thesis\", author: (\"Steven Schaefer\",), year: 2026, container: \"University of Michigan\", tags: (\"thesis\",))\n",
    )
    .unwrap();
    // Everything, to the default file.
    let o = helia(&root, &["--no-daemon", "export", "--to", "bib"]);
    code(&o, 0);
    let bib = std::fs::read_to_string(root.join("references.bib")).unwrap();
    assert!(bib.contains("@article{knuth84,\n") && bib.contains("@phdthesis{thesis-ref,\n"), "{bib}");
    assert!(bib.contains("title = {A Thesis on Types \\& Things}"), "{bib}");
    assert!(bib.find("@article{knuth84").unwrap() < bib.find("@phdthesis{thesis-ref").unwrap(), "sorted by key");
    // Deterministic.
    code(&helia(&root, &["--no-daemon", "export", "--to", "bib", "--out", "again.bib"]), 0);
    assert_eq!(std::fs::read_to_string(root.join("again.bib")).unwrap(), bib);
    // A query-selected subset as hayagriva YAML on stdout.
    let o =
        helia(&root, &["--no-daemon", "export", "--to", "hayagriva", "--query", "?X -: tag ?X \"thesis\"", "--stdout"]);
    code(&o, 0);
    let yml = stdout(&o);
    assert!(yml.starts_with("thesis-ref:\n") && yml.contains("type: thesis"), "{yml}");
    assert!(!yml.contains("knuth84"), "{yml}");
    assert!(helia_extern::Bibliography::from_yaml(&yml).is_ok(), "{yml}");
    // A query matching no reference is an error.
    let o = helia(&root, &["--no-daemon", "export", "--to", "bib", "--query", "?X -: tag ?X \"none\"", "--stdout"]);
    code(&o, 1);
    assert!(stderr(&o).contains("E-CITE"), "{}", stderr(&o));
    // The build writes <id>.bib / <id>.yml next to each reference page.
    code(&helia(&root, &["--no-daemon", "build", "--profile", "private"]), 0);
    let out = root.join("output/private");
    assert_eq!(
        std::fs::read_to_string(out.join("thesis-ref.bib")).unwrap().trim(),
        bib[bib.find("@phdthesis").unwrap()..].trim()
    );
    assert!(out.join("thesis-ref.yml").is_file() && out.join("knuth84.bib").is_file());
}
