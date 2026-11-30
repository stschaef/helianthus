//! `helia search`: in-process and through a running daemon (same results),
//! JSON shape (validated against the daemon's `search.run` schema) and the
//! human format.

use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::*;

fn hits(o: &std::process::Output) -> Vec<Value> {
    code(o, 0);
    serde_json::from_str::<Value>(&stdout(o)).unwrap().as_array().unwrap().clone()
}

#[test]
fn search_in_process_and_through_the_daemon() {
    let (_t, root) = minimal();
    // In-process (no build needed).
    let a = hits(&helia(&root, &["--no-daemon", "search", "pancake", "--json"]));
    assert!(!a.is_empty());
    assert!(
        a.iter()
            .all(|h| h["href"].as_str().unwrap().ends_with(".html") || h["href"].as_str().unwrap().contains(".html#"))
    );
    helia_daemon::schema::validate_result("search.run", &Value::Array(a.clone())).unwrap();
    let ids: Vec<&str> = a.iter().map(|h| h["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"min-0002"), "{ids:?}");
    let f = hits(&helia(&root, &["--no-daemon", "search", "tag:math", "--json", "--limit", "1"]));
    assert_eq!(f.len(), 1);
    assert!(f[0]["tags"].as_array().unwrap().iter().any(|t| t == "math"));
    let none = helia(&root, &["--no-daemon", "search", "zzzqqqxxx"]);
    code(&none, 0);
    assert_eq!(stdout(&none).trim(), "no results");
    let human = helia(&root, &["--no-daemon", "search", "pancake"]);
    code(&human, 0);
    let first = stdout(&human).lines().next().unwrap().to_string();
    assert!(first.starts_with(ids[0]), "{first}");

    // Through a daemon: same results.
    let mut child =
        cmd(&root, &["daemon", "--print-json"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    let t0 = Instant::now();
    loop {
        let l = rx.recv_timeout(Duration::from_secs(120)).expect("daemon ready");
        if l.contains("\"event\":\"ready\"") {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(120));
    }
    let o = cmd(&root, &["search", "pancake", "--json"]).env("HELIA_VERBOSE", "1").output().unwrap();
    assert!(stderr(&o).contains("using the daemon"), "{}", stderr(&o));
    let b = hits(&o);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(a, b);
}
