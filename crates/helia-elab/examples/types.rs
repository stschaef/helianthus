//! Print inferred top-level types and type diagnostics for a file or snippet.
fn main() {
    let arg = std::env::args().nth(1).expect("usage: types FILE|-e SRC");
    let src =
        if arg == "-e" { std::env::args().nth(2).unwrap_or_default() } else { std::fs::read_to_string(&arg).unwrap() };
    let host = helia_testing::StubHost::new();
    let (types, diags) = helia_elab::infer(&host, &helia_core::EntryId::new("x"), &src);
    for (k, t) in types {
        println!("{k}: {t}");
    }
    for d in diags {
        let s = d.span.as_ref().map(|s| &src[s.range.clone()]).unwrap_or("");
        println!("{} {:?} `{}`: {}", d.code, d.span.as_ref().map(|s| s.range.clone()), s, d.message);
    }
}
