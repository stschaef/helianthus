//! T6: a warm world renders the corpus at least 5x faster than a cold one.
//! Separate test binary so no other test warms the world first.

use helia_extern::{TypstOpts, TypstWorld};

#[test]
fn second_pass_is_5x_faster() {
    let text = std::fs::read_to_string(helia_testing::fixture_dir("externs").join("math-corpus.txt")).unwrap();
    let corpus: Vec<(String, bool)> = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix("block:") {
            Some(b) => (b.to_string(), true),
            None => (l.to_string(), false),
        })
        .collect();
    // Cold: what a non-persistent implementation pays, a fresh world
    // (fonts, library) plus first-time evaluation and layout.
    let t = std::time::Instant::now();
    let w = TypstWorld::new(TypstOpts::default());
    let startup = t.elapsed();
    let pass = || {
        let t = std::time::Instant::now();
        for (src, block) in &corpus {
            w.render_math(src, *block).unwrap();
        }
        t.elapsed()
    };
    let cold = startup + pass();
    let warm = pass();
    eprintln!("cold {cold:?}, warm {warm:?}, ratio {:.1}", cold.as_secs_f64() / warm.as_secs_f64());
    assert!(cold >= warm * 5, "cold {cold:?} vs warm {warm:?}");
}
