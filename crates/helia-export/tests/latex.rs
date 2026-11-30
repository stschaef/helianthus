//! LaTeX printer: snapshots, environments, escaping, and (when pdflatex
//! is available: `$PATH` or `$HELIA_TEX_BIN`, e.g. from `nix build .#tex`)
//! compilation of the output.

use crate::common;

use common::*;
use helia_core::{Block, Content, EntryId, Inline, Target};
use helia_export::{BibStyle, CodeStyle, Env, ExportOpts, print_latex};

fn tex(f: &Fixture, o: &ExportOpts) -> helia_export::Exported {
    let lookup = asset_lookup(f);
    print_latex(&f.page, &f.id, &f.ctx, o, Env { asset_bytes: Some(&lookup), svg_to_pdf: Some(&fake_svg_to_pdf) })
}

const KNUTH: &str = "@article{knuth84,\n  author = {Knuth, Donald E.},\n  title = {Literate Programming},\n  journal = {The Computer Journal},\n  year = {1984}\n}\n";

#[test]
fn every_element_standalone() {
    let f = every_element();
    let e = tex(&f, &opts());
    insta::assert_snapshot!(e.text);
    let mut w: Vec<String> = e.diagnostics.iter().map(|d| format!("{}: {}", d.code, d.message)).collect();
    w.sort();
    insta::assert_snapshot!("every_element_latex_diagnostics", w.join("\n"));
    assert!(e.text.contains("\\cite[p.~3]{knuth84}"));
    assert!(e.text.contains("\\bibliographystyle{plainnat}\n\\bibliography{references}"));
    assert!(e.text.contains("\\begin{description}"));
    assert!(e.text.contains("\\setcounter{enumi}{2}"), "enum starting at 3");
    assert!(e.text.contains("\\toprule"));
    assert!(e.text.contains("\\footnote{The footnote body.}"));
    assert!(e.text.contains("\\[\n\\sum_{i=1}^n i = \\frac{n(n+1)}{2}\n\\]"));
    assert!(e.text.contains("\\href{https://example.net/min-0002.html}{Pancakes}"));
    assert!(e.text.contains("\\section{Headings and paragraphs}\\label{min-0001:intro}"));
    assert!(e.text.contains("\\autoref{min-0001:intro}"));
}

#[test]
fn every_element_fragment_listings_biblatex() {
    let f = every_element();
    let e = tex(&f, &ExportOpts { fragment: true, code: CodeStyle::Listings, bib: BibStyle::Biblatex, ..opts() });
    insta::assert_snapshot!(e.text);
    assert!(!e.text.contains("\\documentclass"));
    assert!(!e.text.contains("\\begin{document}"));
    assert!(e.text.contains("\\begin{lstlisting}[language=Python]"));
    assert!(!e.text.contains("\\printbibliography"), "fragments leave the bibliography to the paper");
}

#[test]
fn theorems_environments() {
    let f = theorems();
    let e = tex(&f, &opts());
    insta::assert_snapshot!(e.text);
    assert!(e.text.contains("\\begin{definition}[{Prefix reversal}]\\label{entry:thm-def}"));
    assert!(e.text.contains("\\begin{theorem}[{Bounds on pancake flipping}]\\label{entry:thm-thm}"));
    assert!(e.text.contains("\\begin{proof}\\label{entry:thm-prf}"), "{}", e.text);
    assert!(!e.text.contains('∎') && !e.text.contains("blacksquare"), "proof env adds the QED mark");
    assert!(e.text.contains("\\begin{remark*}[{Who proved it}]"));
    assert!(e.text.contains("\\begin{equation}\\label{thm-thm:bound}"));
    assert!(e.text.contains("\\eqref{thm-thm:bound}"));
    assert!(e.text.contains("\\hyperref[entry:thm-thm]{the theorem}"));
    assert!(e.text.contains("\\hyperref[thm-thm:bound]{its bound}"));
    assert!(e.text.contains("\\newtheorem{definition}"));
    assert!(e.text.contains("\\newtheorem*{remark*}{Remark}"));
    assert!(e.text.contains("\\section{A note}\\label{entry:thm-note}"));
    assert!(e.text.contains("\\subsection{Its section}"));
}

#[test]
fn heading_shift() {
    let f = theorems();
    let e = tex(&f, &ExportOpts { heading_shift: 1, fragment: true, ..opts() });
    assert!(e.text.contains("\\subsection{A note}"), "{}", e.text);
}

#[test]
fn escaping_specials() {
    let tricky = "10% of $5 & #1_a {b} ~c^d \\e <f> |g| \"h\" -- '' ``";
    let page = Content::Block(vec![para(tricky)]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let e = print_latex(&page, &EntryId::new("e"), &ctx, &ExportOpts { fragment: true, ..opts() }, Env::default());
    let body = e.text.lines().last().unwrap();
    assert_eq!(helia_export::escape::latex_unescape(body), tricky);
    assert!(body.contains("-{}-") && body.contains("'{}'") && body.contains("`{}`"), "{body}");
}

fn check_compiles(e: &helia_export::Exported, bib: Option<(&str, &str)>) {
    if pdflatex().is_none() {
        eprintln!("pdflatex not found (set HELIA_TEX_BIN); skipping compilation");
        return;
    }
    if let Err(log) = compile_latex(&e.text, &e.files, bib) {
        panic!(
            "LaTeX failed:\n{}\n---- source ----\n{}",
            log.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"),
            e.text
        );
    }
}

#[test]
fn every_element_compiles() {
    let f = every_element();
    // Real PDFs for the SVG conversions: use a tiny valid PDF (tiny.pdf).
    let tiny = std::fs::read(helia_testing::fixture_dir("minimal").join("assets/tiny.pdf")).unwrap();
    let conv = move |_: &[u8]| Some(tiny.clone());
    let lookup = asset_lookup(&f);
    let e = print_latex(&f.page, &f.id, &f.ctx, &opts(), Env { asset_bytes: Some(&lookup), svg_to_pdf: Some(&conv) });
    check_compiles(&e, Some(("references.bib", KNUTH)));
}

#[test]
fn theorems_compile() {
    let f = theorems();
    let e = tex(&f, &opts());
    check_compiles(&e, None);
    let e = tex(&f, &ExportOpts { code: CodeStyle::Listings, ..opts() });
    check_compiles(&e, None);
}

#[test]
fn three_levels_compiles_with_footnotes() {
    let f = three_levels();
    let e = tex(&f, &opts());
    assert!(e.text.contains("\\section{Child A}\\label{entry:lvl-a}"));
    assert!(e.text.contains("\\subsubsection{Great-grandchild C}"));
    assert!(e.text.contains("\\footnote{Footnote from child A.}"));
    check_compiles(&e, None);
}

#[test]
fn code_in_footnote_and_table_cells() {
    let page = Content::Block(vec![
        p(vec![
            t("See"),
            Inline::Footnote(Content::Block(vec![para("code:"), Block::Raw { lang: None, text: "a  b\n{x}".into() }])),
        ]),
        Block::Table {
            columns: 2,
            header: None,
            rows: vec![vec![Content::Block(vec![para("one"), para("two")]), Content::text("50% & more")]],
        },
    ]);
    let ctx = helia_testing::StubRenderCtx::new(Target::Pdf);
    let e = print_latex(&page, &EntryId::new("e"), &ctx, &opts(), Env::default());
    assert!(
        e.text.contains("\\footnote{code:\\par {\\ttfamily\\small a~~b\\newline \\{x\\}}}")
            || e.text.contains("\\ttfamily"),
        "{}",
        e.text
    );
    assert!(e.text.contains("one\\par two & 50\\% \\& more \\\\"), "{}", e.text);
    check_compiles(&e, None);
}

#[test]
fn deterministic() {
    let f = every_element();
    assert_eq!(tex(&f, &opts()), tex(&f, &opts()));
}
