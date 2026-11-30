//! Math macros: an entry's functions and values expanded inside `$..$`.

use crate::common::*;
use helia_core::*;
use helia_testing::StubHost;

/// The math sources of a module's body, in order.
fn maths(m: &Module) -> Vec<String> {
    fn inl(xs: &[Inline], out: &mut Vec<String>) {
        for x in xs {
            if let Inline::Math { src } = x {
                out.push(src.to_string());
            }
        }
    }
    fn content(c: &Content, out: &mut Vec<String>) {
        match c {
            Content::Inline(xs) => inl(xs, out),
            Content::Block(bs) => {
                for b in bs {
                    match b {
                        Block::Math { src } => out.push(src.to_string()),
                        Block::Paragraph(xs) => inl(xs, out),
                        _ => {}
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    content(&m.body, &mut out);
    out
}

fn expand(src: &str) -> Vec<String> {
    let m = elab1(&StubHost::new(), src);
    assert!(errors(&m).is_empty(), "{:?}", errors(&m));
    maths(&m)
}

#[test]
fn calls_and_values_expand() {
    let src = "#let cat(c) = $cal(#c)$\n#let hom(c, x, y) = $cal(#c) (#x, #y)$\n#let nat = $bb(N)$\n#let N = $bb(N)$\n\n\
               $cat(C)$ and $hom(C, x, y)$ and $n in nat$ and $N #N$\n";
    // A single letter is text in typst math, not a name: `#N` reaches the binding.
    assert_eq!(expand(src), ["cal(C)", "cal(C) (x, y)", "n in bb(N)", "N bb(N)"]);
}

#[test]
fn macros_nest_in_arguments_and_bodies() {
    let src = "#let cat(c) = $cal(#c)$\n#let hom(c, x, y) = $cat(#c) (#x, #y)$\n#let seq(f, g) = $#f ⋆ #g$\n\n\
               $hom(D, seq(f, g), x)$\n";
    assert_eq!(expand(src), ["cal(D) (f ⋆ g, x)"]);
}

#[test]
fn script_operands_are_parenthesized() {
    let src = "#let seq(f, g) = $#f ⋆ #g$\n#let idat(x) = $sans(\"id\")_#x$\n\n\
               $idat(x)$ $idat(seq(f, g))$ $seq(a, b)/2$\n";
    assert_eq!(expand(src), ["sans(\"id\")_x", "sans(\"id\")_(f ⋆ g)", "(a ⋆ b)/2"]);
}

#[test]
fn single_unit_bases_are_not_parenthesized() {
    let src = "#let lto = $class(\"binary\", scripts(⊸))$\n#let seq(f, g) = $#f ⋆ #g$\n\n\
               $A lto_cal(V) B$ $seq(a, b)_x$ $A #lto^n$\n";
    assert_eq!(
        expand(src),
        ["A class(\"binary\", scripts(⊸))_cal(V) B", "(a ⋆ b)_x", "A class(\"binary\", scripts(⊸))^n"]
    );
}

#[test]
fn typst_names_and_unbound_code_stay_verbatim() {
    let src = "#let x = 3\n\n$sum_(i=1)^n arrow.r cal(C) #h(1em) #x$\n";
    assert_eq!(expand(src), ["sum_(i=1)^n arrow.r cal(C) #h(1em) 3"]);
}

#[test]
fn embedded_arguments_keep_their_values() {
    let src = "#let rep(n, x) = $#(x * n)$\n\n$rep(#3, #\"ab\")$\n";
    assert_eq!(expand(src), ["\"ababab\""]);
}

#[test]
fn block_math_expands() {
    let src = "#let cat(c) = $cal(#c)$\n\n$ cat(C) -> cat(D) $\n";
    assert_eq!(expand(src), ["cal(C) -> cal(D)"]);
}

#[test]
fn non_math_results_are_errors() {
    let src = "#let d = (a: 1)\n#let fd() = d\n\n$fd()$\n";
    let m = elab1(&StubHost::new(), src);
    assert!(errors(&m).iter().any(|e| e.contains("math macro")), "{:?}", errors(&m));
}
