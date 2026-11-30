//! Performance of `render.fragments` on a generated 500-formula buffer,
//! over the socket (printed; thresholds asserted in release builds only):
//!
//! ```sh
//! cargo test --release -p helia-daemon --test fragments_perf -- --nocapture
//! ```

use crate::common;

use std::time::Instant;

use common::*;
use helia_daemon::DaemonOptions;
use serde_json::{Value, json};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn text(n: usize, salt: &str) -> String {
    let mut s = String::from("#helia.meta(title: [Many formulas])\n\n");
    for i in 0..n {
        s.push_str(&format!("Line {i}: $x_{i}^2 + y_{i} = z_({i}{salt})$ and some prose around it.\n"));
    }
    s
}

#[test]
fn fragments_perf_500() {
    let t = start("minimal", DaemonOptions { watch: false, ..Default::default() });
    let mut c = t.client();
    let release = !cfg!(debug_assertions);
    let n = 500;
    let src = text(n, "");
    let first_screen = src.match_indices('\n').nth(40).unwrap().0;

    // Cold, stream mode: time to the first answer (the visible window typeset).
    let t0 = Instant::now();
    let v = c
        .render_fragments(
            json!({ "id": { "text": src }, "buffer": "p1", "stream": true, "priority": [0, first_screen] }),
        )
        .unwrap();
    let first = ms(t0);
    assert_eq!(v["total"], n);
    let mut done = false;
    while !done {
        let note = c.next_notification(Some(std::time::Duration::from_secs(300))).unwrap().expect("progress");
        done = note.params["done"] == true;
    }
    let stream_all = ms(t0);
    println!("render.fragments: {n} formulas, {} threads", rayon_threads());
    println!("  cold stream: first answer {first:.1} ms (priority window rendered), all streamed {stream_all:.1} ms");

    // Cold, synchronous, with formulas that are new to the typst world and store.
    let src2 = text(n, "+1");
    let t0 = Instant::now();
    let v = c.render_fragments(json!({ "id": { "text": src2 }, "buffer": "p2" })).unwrap();
    let cold = ms(t0);
    println!("  cold sync: {cold:.1} ms total ({:.2} ms per fragment), server {}", cold / n as f64, v["stats"]);

    // Warm: same text again (fragment cache hits, SVGs sent).
    let t0 = Instant::now();
    let v = c.render_fragments(json!({ "id": { "text": src2 }, "buffer": "p2" })).unwrap();
    let warm = ms(t0);
    println!("  warm full list with SVGs: {warm:.1} ms, server {}", v["stats"]);
    let have: Vec<Value> = v["fragments"].as_array().unwrap().iter().map(|f| f["hash"].clone()).collect();
    let t0 = Instant::now();
    let v = c.render_fragments(json!({ "id": { "text": src2 }, "buffer": "p2", "have": have })).unwrap();
    let warm_have = ms(t0);
    println!("  warm full list, client has every SVG: {warm_have:.1} ms, server {}", v["stats"]);

    // Incremental: one edit inside one formula per request.
    let mut cur = src2.clone();
    let mut version = v["version"].as_i64().unwrap();
    let mut times = vec![];
    let mut last = Value::Null;
    for k in 0..40 {
        let needle = format!("z_({}+1)$", k * 10);
        let at = cur.find(&needle).unwrap() + needle.len() - 2;
        let t0 = Instant::now();
        let v = c
            .render_fragments(json!({
                "buffer": "p2", "edits": [{ "start": at, "end": at, "text": "7" }],
                "base": version, "version": version + 1, "list": version,
            }))
            .unwrap();
        times.push(ms(t0));
        assert_eq!(v["splice"][1], 1, "{v}");
        assert_eq!(v["stats"]["rendered"], 1);
        last = v["stats"].clone();
        cur.insert(at, '7');
        version += 1;
    }
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let max = times.iter().cloned().fold(0.0, f64::max);
    println!("  edit inside one formula (typeset 1): mean {mean:.2} ms, max {max:.2} ms; last server {last}");

    // Incremental: edits outside formulas (nothing typeset, empty splice).
    let mut times = vec![];
    for _ in 0..40 {
        let t0 = Instant::now();
        let v = c
            .render_fragments(json!({
                "buffer": "p2", "edits": [{ "start": 0, "end": 0, "text": "x" }],
                "base": version, "version": version + 1, "list": version,
            }))
            .unwrap();
        times.push(ms(t0));
        assert!(v["fragments"].as_array().unwrap().is_empty());
        last = v["stats"].clone();
        version += 1;
    }
    let mean_out = times.iter().sum::<f64>() / times.len() as f64;
    println!("  edit outside formulas (typeset 0): mean {mean_out:.2} ms; last server {last}");

    // Undo-like: a formula seen before (fragment cache hit).
    let t0 = Instant::now();
    let m = c.render_math("x_0^2 + y_0 = z_(0)", false, None).unwrap();
    println!("  render.math cache hit: {:.2} ms", ms(t0));
    assert!(m["svg"].is_string());

    if release {
        assert!(mean < 50.0, "edit inside a formula: {mean} ms");
        assert!(mean_out < 20.0, "edit outside formulas: {mean_out} ms");
        assert!(warm_have < cold, "warm must beat cold");
    }
}

fn rayon_threads() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1)
}
