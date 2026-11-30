use super::*;

fn fmt(s: &str) -> String {
    let out = format(s, &Options::default());
    assert_eq!(format(&out, &Options::default()), out, "not idempotent:\n{out}");
    assert_eq!(edits(s, &Options::default()).rejected, 0, "edits rejected for:\n{s}");
    out
}

fn fmt_lines(s: &str, a: usize, b: usize) -> String {
    format(s, &Options { range: Some(line_range(s, a, b)), ..Default::default() })
}

fn max_width(s: &str) -> usize {
    s.lines().map(cols).max().unwrap_or(0)
}

const META: &str = "#helia.meta(
  title: [Nominal Sets],
  visibility: \"public\",
  tags: (\"category-theory\", \"nominal-set\"),
  nlab: \"nominal set\",
  date: \"2026-10-01\",
)
";

#[test]
fn meta_kept() {
    assert_eq!(fmt(META), META);
}

#[test]
fn meta_one_line() {
    let s = "#helia.meta(title: [Nominal Sets], visibility: \"public\", tags: (\"category-theory\", \"nominal-set\"), nlab: \"nominal set\", date: \"2026-10-01\")\n";
    assert_eq!(fmt(s), META);
}

#[test]
fn meta_mangled() {
    let s = "#import \"@base/definition\": definition\n#show: definition\n#helia.meta( title: [Equalizer], date: \"2026-09-29\", tags: (\"category-theory\", \"limit\"),\n  nlab: \"equalizer\",\n)\n\nText.\n";
    let want = "#import \"@base/definition\": definition\n#show: definition\n#helia.meta(\n  title: [Equalizer],\n  date: \"2026-09-29\",\n  tags: (\"category-theory\", \"limit\"),\n  nlab: \"equalizer\",\n)\n\nText.\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn meta_values_verbatim() {
    let s = "#helia.meta( title: [A  *b*], tags: (\"a\",\n      \"b\"), date:\"x\")\n";
    let want = "#helia.meta(\n  title: [A  *b*],\n  tags: (\"a\",\n      \"b\"),\n  date: \"x\",\n)\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn meta_long_title_fills() {
    let s = "#helia.meta(\n  title: [A very long title about the intrinsic verification of parsers and other things],\n  date: \"x\",\n)\n";
    let want = "#helia.meta(\n  title: [A very long title about the intrinsic verification of parsers and\n    other things],\n  date: \"x\",\n)\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn meta_title_fill_counts_the_bracket() {
    let s = "#helia.meta(\n  title: [A Higher-Order Logic for Concurrent Termination-Preserving Refinement],\n  year: 2017,\n)\n";
    let want = "#helia.meta(\n  title: [A Higher-Order Logic for Concurrent Termination-Preserving\n    Refinement],\n  year: 2017,\n)\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn fitting_paragraph_kept() {
    let s = "A short line\nand another\nthat all fit.\n";
    assert_eq!(fmt(s), s);
}

#[test]
fn overlong_paragraph_filled() {
    let s = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore\net dolore.\n\nNext paragraph.\n";
    let want = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor\nincididunt ut labore et dolore.\n\nNext paragraph.\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn math_moves_to_next_line() {
    let s =
        "Fix an endofunctor and a coalgebra and an algebra; a hylomorphism is $h : X -> B$ such that it commutes.\n";
    let want =
        "Fix an endofunctor and a coalgebra and an algebra; a hylomorphism is\n$h : X -> B$ such that it commutes.\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn overlong_formula_broken() {
    let f = "$F(alpha) compose G(beta) compose H(gamma) = K(delta) compose L(epsilon) compose M(zeta) compose N(eta)$";
    let s = format!("The equation {f} holds and then some more prose follows here.\n");
    let out = fmt(&s);
    let want = "The equation\n$F(alpha) compose G(beta) compose H(gamma)\n  = K(delta) compose L(epsilon) compose M(zeta) compose N(eta)$\nholds and then some more prose follows here.\n";
    assert_eq!(out, want);
    assert!(max_width(&out) <= 80);
}

#[test]
fn formula_never_broken_inside_parens() {
    let s = "Text $f(a + b + c + d + e + f + g + h + i + j + k + l + m + n + o + p + q + r + s + t + u)$ end.\n";
    let out = fmt(s);
    assert_eq!(
        out,
        "Text\n$f(a + b + c + d + e + f + g + h + i + j + k + l + m + n + o + p + q + r + s + t + u)$\nend.\n"
    );
}

#[test]
fn display_math_not_joined() {
    let s = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n$ X(t) = { x in X } $\nut labore.\n";
    let want = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor\nincididunt\n$ X(t) = { x in X } $\nut labore.\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn display_math_line_broken() {
    let s = "$ F(alpha) compose G(beta) compose H(gamma) = K(delta) compose L(epsilon) compose M(zeta) $\n";
    let want = "$ F(alpha) compose G(beta) compose H(gamma)\n  = K(delta) compose L(epsilon) compose M(zeta) $\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn list_items_hang() {
    let s = "- Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore\n- short\n+ Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n/ Term: Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n";
    let want = "- Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor\n  incididunt ut labore\n- short\n+ Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor\n  incididunt\n/ Term: Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod\n  tempor incididunt\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn nested_list_hang() {
    let s = "- outer\n  - Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n";
    let want =
        "- outer\n  - Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod\n    tempor incididunt\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn raw_untouched() {
    let s = "```agda\nfoo : (A : Set) -> (B : A -> Set) -> (f : (a : A) -> B a) -> (g : (a : A) -> B a) -> Set\n```\n\n#cd(```\n#diagram($ X edge(h, \"-->\") edge(\"d\", gamma, \"->\") & B \\ F X edge(\"r\", F h, \"->\") & F B $)\n```)\n\nInline `a raw span that is long enough to push the line well over the eighty column limit` ok.\n";
    let out = fmt(s);
    assert!(out.starts_with(&s[..s.find("Inline").unwrap()]));
    assert!(
        out.contains("\n`a raw span that is long enough to push the line well over the eighty column limit`\nok.\n")
    );
}

#[test]
fn code_heading_comment_untouched() {
    let s = "= A heading that is very long, much longer than eighty columns, and must stay on one line\n#let f(x) = x + x + x + x + x + x + x + x + x + x + x + x + x + x + x + x + x + x + x + x\n#import \"a-very-long-module-name-that-goes-on-and-on\": alpha, beta, gamma, delta, epsilon\n// a comment that is very long, much longer than eighty columns, and must stay as it is\n";
    assert_eq!(fmt(s), s);
}

#[test]
fn no_break_before_markers() {
    let s = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor a - b c d e f.\n";
    let out = fmt(s);
    assert!(!out.lines().any(|l| l.starts_with("- ")), "{out}");
    assert!(out.contains("a - b") || out.contains("a -\n") || out.contains("\na - b"));
}

#[test]
fn content_blocks_fill() {
    let s = "#definition[\n  Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n]\n\nSee #helia.link(\"example-target\")[the example target], which is equivalent to nominal sets as shown.\n";
    let want = "#definition[\n  Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor\n  incididunt\n]\n\nSee #helia.link(\"example-target\")[the example target], which is equivalent to\nnominal sets as shown.\n";
    assert_eq!(fmt(s), want);
}

#[test]
fn long_call_split() {
    let s = "#figure(image(\"assets/a-long-file-name-for-the-figure.png\", width: 80%), caption: [A caption])\n";
    let want =
        "#figure(\n  image(\"assets/a-long-file-name-for-the-figure.png\", width: 80%),\n  caption: [A caption],\n)\n";
    assert_eq!(fmt(s), want);
    let short = "#figure(image(\"a.png\"), caption: [A])\n";
    assert_eq!(fmt(short), short);
}

#[test]
fn range_refills_fitting_paragraph() {
    let s = "One two\nthree four.\n\nFive six\nseven.\n";
    assert_eq!(fmt_lines(s, 2, 2), "One two three four.\n\nFive six\nseven.\n");
    let long =
        "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n\nOne\ntwo.\n";
    assert_eq!(
        fmt_lines(long, 3, 3),
        "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt\n\nOne two.\n"
    );
}

#[test]
fn syntax_errors_skipped() {
    let s = "#helia.meta( title: [x\n";
    assert!(edits(s, &Options::default()).skipped);
    assert_eq!(format(s, &Options::default()), s);
}

#[test]
fn line_range_bytes() {
    let s = "ab\ncd\nef";
    assert_eq!(&s[line_range(s, 2, 2)], "cd");
    assert_eq!(&s[line_range(s, 1, 3)], s);
    assert_eq!(&s[line_range(s, 3, 9)], "ef");
}

#[test]
fn display_math_gets_its_own_lines() {
    let s = "For $lblarrow(f, X, Y)$ in a locally cartesian closed category, $ SigAdj(f) (A times pb(f) S) iso SigAdj(f) A times S $ $ PiAdj(f) (pb(f) S => A) iso S => PiAdj(f) A $\n";
    let want = "For $lblarrow(f, X, Y)$ in a locally cartesian closed category,\n$ SigAdj(f) (A times pb(f) S) iso SigAdj(f) A times S $\n$ PiAdj(f) (pb(f) S => A) iso S => PiAdj(f) A $\n";
    assert_eq!(fmt(s), want);
    assert_eq!(fmt(want), want);
    let prose_after = "Lorem ipsum dolor sit amet, consectetur adipiscing elit, $ a = b $ sed do eiusmod tempor.\n";
    assert_eq!(
        fmt(prose_after),
        "Lorem ipsum dolor sit amet, consectetur adipiscing elit,\n$ a = b $\nsed do eiusmod tempor.\n"
    );
}

#[test]
fn display_math_breaks_before_relations() {
    let s = "$ SigAdj(f) (A times pb(f) S times pb(f) T times pb(f) U) iso SigAdj(f) A times S times T times U $\n";
    let out = fmt(s);
    assert_eq!(
        out,
        "$ SigAdj(f) (A times pb(f) S times pb(f) T times pb(f) U)\n  iso SigAdj(f) A times S times T times U $\n"
    );
    assert!(!out.contains("SigAdj(f)\n"), "{out}");
    assert_eq!(fmt(&out), out);
}

#[test]
fn meta_content_value_joined() {
    let s = "#helia.meta( title: [Subobject\n  Classifier], date: \"2025-02-06\",\n)\n";
    let want = "#helia.meta(\n  title: [Subobject Classifier],\n  date: \"2025-02-06\",\n)\n";
    assert_eq!(fmt(s), want);
    let block = "#helia.meta(\n  abstract: [\n    One\n    two.\n  ],\n)\n";
    assert_eq!(fmt(block), block);
}
