//! `helia serve` and `helia build --watch`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::*;

struct Proc {
    child: Child,
    lines: mpsc::Receiver<String>,
}

impl Proc {
    fn spawn(root: &Utf8Path, args: &[&str]) -> Proc {
        let mut child = cmd(root, args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().expect("spawn helia");
        let out = child.stdout.take().unwrap();
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        Proc { child, lines }
    }

    /// Next line matching `pred` within the timeout.
    fn wait_for(&self, pred: impl Fn(&str) -> bool) -> String {
        loop {
            match self.lines.recv_timeout(Duration::from_secs(60)) {
                Ok(l) if pred(&l) => return l,
                Ok(_) => {}
                Err(e) => panic!("no matching line: {e}"),
            }
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn http_get(port: u16, path: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    let status = buf.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let body = buf.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (status, body)
}

#[test]
fn serve_static_with_live_reload() {
    let (_t, root) = minimal();
    let p = Proc::spawn(&root, &["serve", "--port", "0"]);
    let url = p.wait_for(|l| l.starts_with("serving "));
    let port: u16 = url.trim_end_matches('/').rsplit(':').next().unwrap().parse().unwrap();
    p.wait_for(|l| l.starts_with("built "));
    let (st, body) = http_get(port, "/min-0001.html");
    assert_eq!(st, 200);
    assert!(body.contains("<html") && body.contains("/_helia/live"), "live reload injected");
    let (st, _) = http_get(port, "/min-0001");
    assert_eq!(st, 200, "extensionless URLs resolve");
    let (st, _) = http_get(port, "/helia/theme.css");
    assert_eq!(st, 200);
    let (st, _) = http_get(port, "/../helia.toml");
    assert_eq!(st, 404);
    let (st, body) = http_get(port, "/api");
    assert_eq!(st, 405, "the API wants POST");
    assert!(body.contains("jsonrpc"));
    // Live rebuild on edit.
    let e = root.join("entries/min-0005.hel");
    let s = std::fs::read_to_string(&e).unwrap();
    std::fs::write(&e, s + "\nA new sentence from the test.\n").unwrap();
    p.wait_for(|l| l.starts_with("built "));
    let (_, body) = http_get(port, "/min-0005.html");
    assert!(body.contains("A new sentence from the test."));
}

#[test]
fn serve_no_server_print_json() {
    let (_t, root) = minimal();
    let p = Proc::spawn(&root, &["serve", "--no-server", "--print-json"]);
    let ready: serde_json::Value = serde_json::from_str(&p.wait_for(|l| l.contains("\"ready\""))).unwrap();
    assert_eq!(ready["errors"], 0);
    assert!(root.join("output/private/min-0001.html").is_file());
    let e = root.join("entries/min-0004.hel");
    let s = std::fs::read_to_string(&e).unwrap();
    std::fs::write(&e, s + "\nEdited.\n").unwrap();
    let ev: serde_json::Value = serde_json::from_str(&p.wait_for(|l| l.contains("\"rebuilt\""))).unwrap();
    let ids: Vec<&str> = ev["ids"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
    assert!(ids.contains(&"min-0004"), "{ev}");
    for (id, s) in sources(&root) {
        if s.contains("transclude(\"min-0004\"") || s.contains("#include \"min-0004\"") {
            assert!(ids.contains(&id.as_str()), "{id} transcludes min-0004: {ev}");
        }
    }
    let diag: serde_json::Value = serde_json::from_str(&p.wait_for(|l| l.contains("\"diagnostics\""))).unwrap();
    assert_eq!(diag["errors"], 0);
}

#[test]
fn build_watch_rebuilds() {
    let (_t, root) = minimal();
    let p = Proc::spawn(&root, &["build", "--watch"]);
    p.wait_for(|l| l.starts_with("built "));
    let e = root.join("entries/min-0003.hel");
    let s = std::fs::read_to_string(&e).unwrap();
    std::fs::write(&e, s + "\nMore.\n").unwrap();
    let l = p.wait_for(|l| l.starts_with("built "));
    assert!(!l.contains("(0 written"), "{l}");
}
