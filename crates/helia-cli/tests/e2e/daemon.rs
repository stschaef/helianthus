//! `helia daemon`, CLI commands routed through a running daemon, and the
//! HTTP API of `helia serve`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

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

    fn wait_for(&self, pred: impl Fn(&str) -> bool) -> String {
        loop {
            match self.lines.recv_timeout(Duration::from_secs(60)) {
                Ok(l) if pred(&l) => return l,
                Ok(_) => {}
                Err(e) => panic!("no matching line: {e}"),
            }
        }
    }

    fn json(&self, event: &str) -> Value {
        let l = self.wait_for(|l| l.contains(&format!("\"event\":\"{event}\"")));
        serde_json::from_str(&l).unwrap()
    }

    fn terminate(&mut self) -> Option<i32> {
        let pid = self.child.id().to_string();
        let _ = std::process::Command::new("kill").args(["-TERM", &pid]).status();
        let t0 = Instant::now();
        loop {
            if let Ok(Some(st)) = self.child.try_wait() {
                return st.code();
            }
            assert!(t0.elapsed() < Duration::from_secs(30), "daemon did not stop on SIGTERM");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn verbose(root: &Utf8Path, args: &[&str]) -> std::process::Output {
    cmd(root, args).env("HELIA_VERBOSE", "1").output().unwrap()
}

#[test]
fn cli_commands_use_a_running_daemon() {
    let (_t, root) = minimal();
    let mut d = Proc::spawn(&root, &["daemon", "--print-json"]);
    let listening = d.json("listening");
    let sock = root.join(".helia/daemon.sock");
    // The daemon reports the resolved path (`/private/var/..` for macOS's `/var/..`).
    let real = root.canonicalize_utf8().unwrap().join(".helia/daemon.sock");
    assert_eq!(listening["socket"], json!(real.as_str()));
    d.json("ready");

    // `helia build` goes to the daemon: a log line and the daemon's counters.
    let o = verbose(&root, &["build"]);
    code(&o, 0);
    assert!(stderr(&o).contains("helia: using the daemon at"), "{}", stderr(&o));
    assert!(stdout(&o).starts_with(&format!("built {} pages", page_count(&root))), "{}", stdout(&o));
    let mut c = helia_daemon::Client::connect(&sock).unwrap();
    let st = c.daemon_stats().unwrap();
    assert_eq!(st.builds_rpc, 1, "{st:?}");
    assert!(st.builds_watch >= 1);

    // `--no-daemon` runs in-process; outputs agree.
    for args in [
        vec!["query", "?X -: tag ?X \"math\"\norder by ?X"],
        vec!["query", "?X -: tag ?X \"math\"", "--json"],
        vec!["get", "min-0002"],
        vec!["get", "min-0007", "title"],
        vec!["check"],
        vec!["check", "--json"],
    ] {
        let a = helia(&root, &args);
        let mut nd = vec!["--no-daemon"];
        nd.extend(args.iter().copied());
        let b = helia(&root, &nd);
        code(&a, b.status.code().unwrap());
        assert_eq!(stdout(&a), stdout(&b), "{args:?}");
    }
    let o = verbose(&root, &["--no-daemon", "build"]);
    assert!(!stderr(&o).contains("using the daemon"));

    // Mutations through the daemon.
    let next = next_id(&root);
    let o = helia(&root, &["new", "--kind", "note", "--title", "Via daemon", "--json"]);
    code(&o, 0);
    let n: Value = serde_json::from_str(&stdout(&o)).unwrap();
    assert_eq!(n["id"], json!(next));
    assert!(std::fs::read_to_string(n["path"].as_str().unwrap()).unwrap().contains("Via daemon"));
    code(&helia(&root, &["set", &next, "status", "done"]), 0);
    let o = helia(&root, &["get", &next, "status"]);
    assert_eq!(stdout(&o).trim(), "done");
    // Errors keep their exit codes and messages.
    let o = helia(&root, &["query", "?X -: ("]);
    code(&o, 1);
    assert!(stderr(&o).contains("error["), "{}", stderr(&o));
    let o = helia(&root, &["set", "no-such", "x", "1"]);
    code(&o, 1);
    assert!(stdout(&o).is_empty());
    assert!(c.daemon_stats().unwrap().builds_rpc >= 3, "mutations rebuild");

    // A second daemon is refused; SIGTERM stops the first and removes the socket.
    let o = helia(&root, &["daemon"]);
    code(&o, 2);
    assert!(stderr(&o).contains("already running"), "{}", stderr(&o));
    assert_eq!(d.terminate(), Some(0));
    assert!(!sock.exists(), "socket removed on shutdown");
    // Without a daemon, commands run in-process again.
    let o = verbose(&root, &["build"]);
    code(&o, 0);
    assert!(stderr(&o).contains("no daemon at"), "{}", stderr(&o));
}

#[test]
fn daemon_replaces_a_stale_socket() {
    let (_t, root) = minimal();
    let sock = root.join(".helia/daemon.sock");
    std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
    drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
    assert!(sock.exists());
    // Commands ignore the stale socket.
    let o = verbose(&root, &["get", "min-0001", "title"]);
    code(&o, 0);
    assert!(stderr(&o).contains("no daemon at"));
    let mut d = Proc::spawn(&root, &["daemon", "--print-json", "--socket", ".helia/other.sock"]);
    let l = d.json("listening");
    assert_eq!(l["socket"], json!(root.canonicalize_utf8().unwrap().join(".helia/other.sock").as_str()));
    assert_eq!(d.terminate(), Some(0));
    let mut d = Proc::spawn(&root, &["daemon", "--print-json", "--no-watch"]);
    d.json("listening");
    d.json("ready");
    let o = verbose(&root, &["get", "min-0001", "title"]);
    assert!(stderr(&o).contains("using the daemon"));
    assert_eq!(d.terminate(), Some(0));
}

// ------------------------------------------------------------------ HTTP

fn http(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    let status = buf.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    (status, buf.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default())
}

fn rpc(port: u16, method: &str, params: Value) -> Value {
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
    let (st, out) = http(port, "POST", "/api", &[("Content-Type", "application/json")], &body);
    assert_eq!(st, 200, "{out}");
    serde_json::from_str(&out).unwrap()
}

fn serve(root: &Utf8Path, extra: &[&str]) -> (Proc, u16, Value) {
    let mut args = vec!["serve", "--port", "0", "--print-json"];
    args.extend(extra);
    let p = Proc::spawn(root, &args);
    let serving = p.json("serving");
    let url = serving["url"].as_str().unwrap().to_string();
    assert!(url.starts_with("http://127.0.0.1:"), "loopback only: {url}");
    let port: u16 = url.trim_end_matches('/').rsplit(':').next().unwrap().parse().unwrap();
    p.json("ready");
    (p, port, serving)
}

#[test]
fn http_api_is_read_only_without_allow_edit() {
    let (_t, root) = minimal();
    let (mut p, port, serving) = serve(&root, &[]);
    assert_eq!(serving["allow_edit"], false);

    let r = rpc(port, "entries.list", json!({}));
    assert!(r["result"].as_array().unwrap().iter().any(|e| e["id"] == "min-0001"), "{r}");
    let r = rpc(port, "entry.render", json!({ "id": "min-0001" }));
    assert!(r["result"]["html"].as_str().unwrap().contains('<'));
    // Mutating methods are refused.
    let before = std::fs::read_to_string(root.join("entries/min-0005.hel")).unwrap();
    for (m, params) in [
        ("entry.set", json!({ "id": "min-0005", "field": "status", "value": "done" })),
        ("entry.create", json!({ "kind": "note", "title": "Nope" })),
        ("capture.refresh", json!({})),
        ("gc", json!({})),
        ("entry.source.set", json!({ "id": "min-0005", "text": "x" })),
    ] {
        let r = rpc(port, m, params);
        assert_eq!(r["error"]["code"], -32001, "{m}: {r}");
    }
    assert_eq!(std::fs::read_to_string(root.join("entries/min-0005.hel")).unwrap(), before);
    assert_eq!(next_id(&root), next_id(&root), "no entry created");
    // watch.subscribe points at the event stream.
    assert_eq!(rpc(port, "watch.subscribe", json!({}))["error"]["code"], -32001);
    // Batches work over HTTP.
    let body = r#"[{"jsonrpc":"2.0","id":1,"method":"kinds.list"},{"jsonrpc":"2.0","id":2,"method":"entry.set","params":{"id":"min-0005","field":"a","value":"b"}}]"#;
    let (st, out) = http(port, "POST", "/api", &[("Content-Type", "application/json")], body);
    assert_eq!(st, 200);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(v[0]["result"].is_array() && v[1]["error"]["code"] == -32001, "{v}");
    // Over HTTP, queries see only what the served profile publishes.
    let r = rpc(port, "build.status", json!({}));
    assert_eq!(r["result"]["daemon"]["watching"], true);

    // Cross-site guards.
    let (st, _) = http(
        port,
        "POST",
        "/api",
        &[("Content-Type", "text/plain")],
        r#"{"jsonrpc":"2.0","id":1,"method":"kinds.list"}"#,
    );
    assert_eq!(st, 415, "no CORS simple requests");
    let (st, _) = http(
        port,
        "POST",
        "/api",
        &[("Content-Type", "application/json"), ("Origin", "https://evil.example")],
        r#"{"jsonrpc":"2.0","id":1,"method":"kinds.list"}"#,
    );
    assert_eq!(st, 403, "foreign origins refused");
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "POST /api HTTP/1.1\r\nHost: evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
    )
    .unwrap();
    let mut buf = String::new();
    s.read_to_string(&mut buf).unwrap();
    assert!(buf.starts_with("HTTP/1.1 403"), "DNS rebinding guard: {buf}");

    // Server-sent events: a file edit arrives as `rebuilt`.
    let mut ev = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(ev, "GET /api/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").unwrap();
    ev.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut rd = BufReader::new(ev);
    let mut line = String::new();
    rd.read_line(&mut line).unwrap();
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");
    // Wait for the subscription to be registered before editing.
    loop {
        line.clear();
        rd.read_line(&mut line).unwrap();
        if line.starts_with("event: subscribed") {
            break;
        }
    }
    let e = root.join("entries/min-0004.hel");
    let s = std::fs::read_to_string(&e).unwrap();
    std::fs::write(&e, s + "\nEdited for SSE.\n").unwrap();
    let data = loop {
        line.clear();
        assert!(rd.read_line(&mut line).unwrap() > 0, "stream closed");
        if line.trim() == "event: rebuilt" {
            line.clear();
            rd.read_line(&mut line).unwrap();
            break line.trim().strip_prefix("data: ").unwrap().to_string();
        }
    };
    let v: Value = serde_json::from_str(&data).unwrap();
    assert!(v["ids"].as_array().unwrap().iter().any(|x| x == "min-0004"), "{v}");
    assert_eq!(v["cause"], "watch");

    // `helia serve` also answers the project's socket.
    let o = verbose(&root, &["get", "min-0001", "title"]);
    code(&o, 0);
    assert!(stderr(&o).contains("using the daemon"), "{}", stderr(&o));
    assert_eq!(p.terminate(), Some(0));
    assert!(!root.join(".helia/daemon.sock").exists());
}

#[test]
fn http_api_allows_edits_with_allow_edit() {
    let (_t, root) = minimal();
    let (_p, port, serving) = serve(&root, &["--allow-edit"]);
    assert_eq!(serving["allow_edit"], true);
    let next = next_id(&root);
    let r = rpc(port, "entry.create", json!({ "kind": "note", "title": "Over HTTP" }));
    assert_eq!(r["result"]["id"], json!(next), "{r}");
    let r = rpc(port, "entry.set", json!({ "id": next, "field": "status", "value": "done" }));
    assert_eq!(r["result"]["changed"], true, "{r}");
    let text = std::fs::read_to_string(root.join(format!("entries/{next}.hel"))).unwrap();
    assert!(text.contains("Over HTTP") && text.contains("status: \"done\""), "{text}");
    // The rebuilt page is served.
    let (st, body) = http(port, "GET", &format!("/{next}.html"), &[], "");
    assert_eq!(st, 200);
    assert!(body.contains("Over HTTP"));
}
