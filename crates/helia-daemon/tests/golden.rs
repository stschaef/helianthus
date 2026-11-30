//! Golden transcript: replay an editor session over one socket
//! connection (create, set, query, subscribe, edit a file on disk, receive
//! the `rebuilt` event) and compare the normalized exchange with
//! `tests/golden/editor-session.jsonl`. Paths are replaced by `$ROOT` and
//! timings/mtimes by 0. Regenerate with `HELIA_BLESS=1`.

use crate::common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use common::*;
use helia_daemon::DaemonOptions;
use serde_json::{Value, json};

fn normalize(v: &mut Value, root: &str) {
    match v {
        Value::String(s) => {
            if s.contains(root) {
                *s = s.replace(root, "$ROOT");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| normalize(x, root)),
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                if (k == "ms" || k.ends_with("_ms") || k == "mtime") && x.is_number() {
                    *x = json!(0);
                } else {
                    normalize(x, root);
                }
            }
        }
        _ => {}
    }
}

struct Session {
    w: UnixStream,
    r: BufReader<UnixStream>,
    root: String,
    log: Vec<String>,
    next: u64,
}

impl Session {
    fn send(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        let req = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let mut shown = req.clone();
        normalize(&mut shown, &self.root);
        self.log.push(format!("> {shown}"));
        writeln!(self.w, "{req}").unwrap();
        loop {
            // Notifications interleave with responses at timing-dependent
            // points (a late watcher event under load): they are not part of
            // the transcript unless awaited and logged explicitly.
            let v = self.read();
            if v.get("id") == Some(&json!(id)) {
                self.push(&v);
                return v;
            }
        }
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.r.read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    fn push(&mut self, v: &Value) {
        let mut shown = v.clone();
        normalize(&mut shown, &self.root);
        self.log.push(format!("< {shown}"));
    }
}

#[test]
fn editor_session_transcript() {
    let t = start("minimal", DaemonOptions::default());
    let s = UnixStream::connect(&t.socket).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut ses =
        Session { w: s.try_clone().unwrap(), r: BufReader::new(s), root: t.root.to_string(), log: vec![], next: 1 };

    let created = ses.send("entry.create", json!({ "kind": "note", "title": "Golden session" }));
    let id = created["result"]["id"].as_str().expect("created").to_string();
    let path = created["result"]["path"].as_str().unwrap().to_string();
    ses.send("entry.set", json!({ "id": id, "field": "tags", "value": "golden, session" }));
    ses.send("query.run", json!({ "program": "?X, ?T -: tag ?X \"golden\", title ?X ?T" }));
    ses.send("entry.get", json!({ "id": id }));
    ses.send("watch.subscribe", json!({}));

    // Edit the file on disk as an editor saving a buffer would.
    let src = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{src}\nWritten from the golden test.\n")).unwrap();
    let t0 = Instant::now();
    loop {
        assert!(t0.elapsed() < Duration::from_secs(60), "no rebuilt event:\n{}", ses.log.join("\n"));
        let v = ses.read();
        // Other rebuilds (none expected) are skipped rather than logged.
        if v["method"] == "rebuilt" && v["params"]["ids"].as_array().is_some_and(|a| a.iter().any(|x| x == &json!(id)))
        {
            ses.push(&v);
            break;
        }
    }
    ses.send("entry.diagnostics", json!({ "id": id }));

    let got = ses.log.join("\n") + "\n";
    let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/editor-session.jsonl");
    if std::env::var_os("HELIA_BLESS").is_some() || !golden.exists() {
        std::fs::write(&golden, &got).unwrap();
        eprintln!("wrote {}", golden.display());
        return;
    }
    let want = std::fs::read_to_string(&golden).unwrap();
    if got != want {
        let diff: Vec<String> = want
            .lines()
            .zip(got.lines())
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, (a, b))| format!("line {}:\n  want {a}\n  got  {b}", i + 1))
            .collect();
        panic!(
            "transcript differs from {} (HELIA_BLESS=1 to update):\n{}\n(want {} lines, got {})",
            golden.display(),
            diff.join("\n"),
            want.lines().count(),
            got.lines().count()
        );
    }
}
