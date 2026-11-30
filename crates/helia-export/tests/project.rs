//! End to end through helia-build on a temp copy of `fixtures/minimal`:
//! min-0001 (every element), min-0007 (math + transclusions), theorem
//! kinds from the base library, `--all`, profiles, and compilation of the
//! LaTeX output when pdflatex is available.

use crate::common;

use camino::Utf8Path;
use helia_build::Project;
use helia_core::EntryId;
use helia_export::project::ExportOverrides;
use helia_export::{ExportRequest, Format, MathMode, export, write_result};

fn project() -> (tempfile::TempDir, Project) {
    let (tmp, root) = helia_testing::temp_fixture("minimal");
    // Theorem kinds from the base library, transcluded into a paper.
    let e = root.join("entries");
    std::fs::write(e.join("min-0101.hel"), "#import \"@base/definition\": definition\n#show: definition\n#helia.meta(title: [Stack], visibility: \"public\")\n\nA *stack* of $n$ pancakes is a permutation $sigma in S_n$.\n").unwrap();
    std::fs::write(e.join("min-0102.hel"), "#import \"@base/lemma\": lemma\n#show: lemma\n#helia.meta(title: [Two flips], visibility: \"public\")\n\nEvery pancake reaches its place in two flips:\n$ f(n) <= 2n - 3. $ <flips>\n\nSee @flips.\n").unwrap();
    std::fs::write(e.join("min-0103.hel"), "#import \"@base/proof\": proof\n#show: proof\n#helia.meta(title: [Proof], of: \"min-0102\", visibility: \"public\")\n\nBring the largest pancake up, then down.\n").unwrap();
    std::fs::write(
        e.join("min-0104.hel"),
        "#helia.meta(title: [A secret], visibility: \"private\")\n\nPrivate text.\n",
    )
    .unwrap();
    std::fs::write(e.join("min-0105.hel"), "#helia.meta(title: [Flipping, formally], author: \"helia\", date: \"2026-09-24\", visibility: \"public\")\n\n= Setting\n\nWe follow #helia.cite(\"knuth84\").\n\n#helia.transclude(\"min-0101\")\n\n#helia.transclude(\"min-0102\")\n\n#helia.transclude(\"min-0103\")\n\n#helia.transclude(\"min-0104\")\n\nBy #helia.link(\"min-0102\")[the lemma], done.\n").unwrap();
    let f = Project::open(&root).unwrap();
    (tmp, f)
}

fn req(id: &str, format: Format) -> ExportRequest {
    ExportRequest { ids: vec![EntryId::new(id)], format, profile: Some("public".into()), ..Default::default() }
}

fn compile(res: &helia_export::project::ExportResult) {
    if common::pdflatex().is_none() {
        eprintln!("pdflatex not found (set HELIA_TEX_BIN); skipping compilation");
        return;
    }
    let doc = &res.docs[0];
    let bib = res.bib.as_ref().map(|(n, t)| (n.as_str(), t.as_str()));
    // bibtex reads `<jobname>.bib` through \bibliography{stem}: compile as the stem.
    let text = doc.text.clone();
    let bibname = bib.map(|(n, _)| n.to_string());
    let files = res.files.clone();
    let r = match (&bibname, bib) {
        (Some(n), Some((_, t))) => common::compile_latex(&text, &files, Some((n, t))),
        _ => common::compile_latex(&text, &files, None),
    };
    if let Err(log) = r {
        let tail: Vec<&str> = log.lines().rev().take(40).collect();
        panic!("{}\n---\n{}", tail.into_iter().rev().collect::<Vec<_>>().join("\n"), doc.text);
    }
}

#[test]
fn min_0001_markdown_and_latex() {
    let (_t, mut f) = project();
    let md = export(&mut f, &req("min-0001", Format::Markdown)).unwrap();
    let text = &md.docs[0].text;
    assert_eq!(md.docs[0].path, "min-0001.md");
    assert!(text.starts_with("---\ntitle: \"Every element\"\nauthor:\n  - \"helia\"\ndate: \"2026-09-24\""), "{text}");
    assert!(text.contains("# <a id=\"min-0001-intro\"></a>Headings and paragraphs"), "{text}");
    assert!(text.contains("[Pancakes](https://example.net/min-0002.html)"), "{text}");
    assert!(text.contains("![A diagram](min-0001_files/diagram.svg)"), "{text}");
    assert!(md.files.contains_key("min-0001_files/diagram.svg"));
    assert!(text.contains("[^1]: The footnote body."));
    assert!(text.contains("```python\ndef hello():"));
    let tex = export(&mut f, &req("min-0001", Format::Latex)).unwrap();
    let t = &tex.docs[0].text;
    assert!(t.contains("\\title{Every element}") && t.contains("\\author{helia}"), "{t}");
    assert!(
        t.contains("\\includegraphics[width=0.8\\linewidth,keepaspectratio]{min-0001_files/diagram.pdf}"),
        "SVG converted to PDF: {t}"
    );
    assert!(tex.files.get("min-0001_files/diagram.pdf").is_some_and(|b| b.starts_with(b"%PDF")));
    compile(&tex);
}

#[test]
fn min_0007_math_and_transclusions() {
    let (_t, mut f) = project();
    let mut r = req("min-0007", Format::Markdown);
    r.overrides = ExportOverrides { math: Some(MathMode::Tex), ..Default::default() };
    let md = export(&mut f, &r).unwrap();
    let text = &md.docs[0].text;
    assert!(text.contains("$\\sigma \\in S_n$"), "{text}");
    assert!(text.contains("$$\nr_k = (1 \\ k)(2 \\ k - 1) \\cdots, \\quad 2 \\leq k \\leq n.\n$$"), "{text}");
    assert!(text.contains("Theorem. Bounds on pancake flipping"), "{text}");
    assert!(text.contains("[recipe below](#entry-min-0002)"), "internal link to the transcluded recipe: {text}");
    let typ = export(&mut f, &req("min-0007", Format::Markdown)).unwrap();
    assert!(typ.docs[0].text.contains("$sigma in S_n$"));
    let d1 = {
        let mut r = req("min-0007", Format::Markdown);
        r.overrides.max_depth = Some(1);
        export(&mut f, &r).unwrap()
    };
    assert!(!d1.docs[0].text.contains("Blueberry compote"), "grandchild omitted at depth 1");
    let tex = export(&mut f, &req("min-0007", Format::Latex)).unwrap();
    let t = &tex.docs[0].text;
    assert!(t.contains("\\begin{theorem}[{Bounds on pancake flipping}]\\label{entry:min-0009}"), "{t}");
    assert!(t.contains("\\frac{15 n}{14} \\leq f(n) \\leq \\frac{18 n}{11}."), "{t}");
    assert!(t.contains("\\hyperref[entry:min-0002]{recipe below}"));
    compile(&tex);
}

#[test]
fn theorem_kinds_and_profiles() {
    let (_t, mut f) = project();
    let tex = export(&mut f, &req("min-0105", Format::Latex)).unwrap();
    let t = &tex.docs[0].text;
    assert!(t.contains("\\begin{definition}[{Stack}]\\label{entry:min-0101}"), "{t}");
    assert!(t.contains("\\begin{lemma}[{Two flips}]\\label{entry:min-0102}"), "{t}");
    assert!(t.contains("\\begin{proof}\\label{entry:min-0103}"), "{t}");
    assert!(t.contains("\\begin{equation}\\label{min-0102:flips}"), "{t}");
    assert!(t.contains("\\eqref{min-0102:flips}"), "{t}");
    assert!(t.contains("\\cite{knuth84}"));
    assert!(!t.contains("Private text."), "private transclusion omitted under public");
    let (bibname, bib) = tex.bib.clone().unwrap();
    assert_eq!(bibname, "min-0105.bib");
    assert!(bib.contains("@article{knuth84,") && bib.contains("Literate Programming"));
    compile(&tex);
    // Under the private profile the secret appears.
    let mut r = req("min-0105", Format::Markdown);
    r.profile = Some("private".into());
    let md = export(&mut f, &r).unwrap();
    assert!(md.docs[0].text.contains("Private text."));
    // Exporting a theorem entry itself wraps its body in the environment.
    let lemma = export(&mut f, &req("min-0102", Format::Latex)).unwrap();
    assert!(lemma.docs[0].text.contains("\\begin{lemma}\\label{entry:min-0102}"), "{}", lemma.docs[0].text);
    compile(&lemma);
}

#[test]
fn all_entries_directory_with_cross_links() {
    let (tmp, mut f) = project();
    let r = ExportRequest { all: true, format: Format::Markdown, profile: Some("public".into()), ..Default::default() };
    let res = export(&mut f, &r).unwrap();
    let names: Vec<&str> = res.docs.iter().map(|d| d.path.as_str()).collect();
    assert!(names.contains(&"min-0001.md") && names.contains(&"min-0105.md"), "{names:?}");
    assert!(!names.contains(&"min-0104.md"), "private entry not exported");
    let p2 = res.docs.iter().find(|d| d.path == "min-0002.md").unwrap();
    assert!(p2.text.contains("[Every element](min-0001.md)"), "relative cross-link: {}", p2.text);
    let out = Utf8Path::from_path(tmp.path()).unwrap().join("out");
    let written = write_result(&res, &out).unwrap();
    assert!(out.join("min-0001.md").is_file());
    assert!(out.join("assets/diagram.svg").is_file());
    assert!(out.join("references.bib").is_file());
    assert!(written.len() > res.docs.len());
    // Every relative link resolves to a written file.
    let re = regex_lite::Regex::new(r"\]\(([^)#:]+\.md)(#[^)]*)?\)").unwrap();
    for d in &res.docs {
        for c in re.captures_iter(&d.text) {
            assert!(out.join(&c[1]).is_file(), "{} links to missing {}", d.path, &c[1]);
        }
    }
    // Deterministic.
    let again = export(&mut f, &r).unwrap();
    assert_eq!(res, again);
}

#[test]
fn missing_entry_is_an_error() {
    let (_t, mut f) = project();
    assert!(export(&mut f, &req("nope-0000", Format::Markdown)).is_err());
}
