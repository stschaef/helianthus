//! Print `eval_repr` for each argument (debugging aid).
fn main() {
    for a in std::env::args().skip(1) {
        match helia_elab::eval_repr(&a) {
            Ok(s) => println!("{a}  =>  {s}"),
            Err(d) => println!("{a}  =>  ERROR {}: {}", d.code, d.message),
        }
    }
}
