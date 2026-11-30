fn dump(n: &typst_syntax::SyntaxNode, d: usize) {
    println!(
        "{}{:?} {:?}",
        "  ".repeat(d),
        n.kind(),
        if n.children().len() == 0 { n.leaf_text().to_string() } else { String::new() }
    );
    for c in n.children() {
        dump(c, d + 1);
    }
}
fn main() {
    for a in std::env::args().skip(1) {
        println!("== {a}");
        dump(&typst_syntax::parse_math(&a), 0);
    }
}
