//! Read TeX formulas (one per line) on stdin; print `tex \t typst` (or
//! `tex \t !katex reason`).
use std::io::BufRead;
fn main() {
    let m = helia_texmath::MacroTable::new();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.trim().is_empty() {
            continue;
        }
        match helia_texmath::tex_to_typst(&line, &m) {
            Ok(s) => println!("{line}\t{s}"),
            Err(e) => println!("{line}\t!katex {e}"),
        }
    }
}
