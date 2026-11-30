//! Performance of the daemon: `entries.list` on `fixtures/synthetic-700`
//! answers in under 5 ms over the socket (asserted in release builds:
//! `cargo test --release -p helia-daemon --test perf -- --nocapture`).

use crate::common;

use std::time::{Duration, Instant};

use common::*;
use helia_daemon::DaemonOptions;
use serde_json::json;

#[test]
fn entries_list_on_700_entries() {
    let t = start("synthetic-700/project", DaemonOptions { watch: false, ..Default::default() });
    let mut c = t.client();
    let n = c.entries_list(None, None).unwrap().len();
    assert!(n >= 700, "{n} entries");
    // Warm up, then take the median of many round trips.
    for _ in 0..5 {
        c.call("entries.list", json!({})).unwrap();
    }
    let mut times: Vec<Duration> = (0..51)
        .map(|_| {
            let t0 = Instant::now();
            c.call("entries.list", json!({})).unwrap();
            t0.elapsed()
        })
        .collect();
    times.sort();
    let median = times[times.len() / 2];
    let filtered = {
        let t0 = Instant::now();
        c.call("entries.list", json!({ "filter": { "text": "parsing" }, "sort": "title" })).unwrap();
        t0.elapsed()
    };
    eprintln!(
        "entries.list over the socket, {n} entries: median {:.2} ms (min {:.2}, max {:.2}); filtered+sorted {:.2} ms",
        median.as_secs_f64() * 1e3,
        times[0].as_secs_f64() * 1e3,
        times[times.len() - 1].as_secs_f64() * 1e3,
        filtered.as_secs_f64() * 1e3
    );
    if !cfg!(debug_assertions) {
        assert!(median < Duration::from_millis(5), "entries.list median {median:?} (threshold 5 ms)");
    }
}
