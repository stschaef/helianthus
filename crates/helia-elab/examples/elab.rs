//! Elaborate a file or snippet with an empty StubHost; print timing and
//! diagnostics (debugging / profiling aid).
fn main() {
    let arg = std::env::args().nth(1).expect("usage: elab FILE|-e SRC [steps]");
    let src =
        if arg == "-e" { std::env::args().nth(2).unwrap_or_default() } else { std::fs::read_to_string(&arg).unwrap() };
    let steps: u64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(20_000);
    let host = helia_testing::StubHost::new();
    let opts = helia_elab::ElabOptions { step_limit: steps, ..Default::default() };
    let t = std::time::Instant::now();
    let m = helia_elab::elaborate_with(&host, &helia_core::EntryId::new("x"), &src, helia_core::Pass::Facts, &opts);
    println!("{:?}", t.elapsed());
    for d in m.diagnostics.iter().take(5) {
        println!("{}: {}", d.code, d.message);
    }
}
