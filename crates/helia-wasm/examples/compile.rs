//! Native run of the playground compiler: JSON `Input` on stdin, JSON
//! `Output` on stdout. `cargo run -p helia-wasm --example compile < input.json`
use std::io::Read;

fn main() {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).expect("stdin");
    println!("{}", helia_wasm::compile_json(&s));
}
