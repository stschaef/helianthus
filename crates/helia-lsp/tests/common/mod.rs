//! An lsp-test-style harness: runs the server in-process on a memory
//! connection and drives it like an editor would.

#![allow(dead_code)]

use std::collections::VecDeque;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use lsp_server::{Connection, Message, Notification, Request, RequestId, ResponseError};
use lsp_types::Url;
use serde_json::{Value, json};

pub struct Client {
    conn: Connection,
    thread: Option<JoinHandle<()>>,
    next_id: i32,
    queue: VecDeque<Notification>,
    pub root: Utf8PathBuf,
}

pub fn url(p: &Utf8Path) -> Url {
    Url::from_file_path(p).unwrap()
}

impl Client {
    /// Start a server (in-process backend) for the project at `root`, and
    /// complete the initialize handshake.
    pub fn start(root: &Utf8Path) -> Client {
        Client::start_with(root, helia_lsp::Options { root: None, socket: None, in_process: true })
    }

    /// [`Client::start`] with explicit server options.
    pub fn start_with(root: &Utf8Path, opts: helia_lsp::Options) -> Client {
        let (server, conn) = Connection::memory();
        let thread = std::thread::spawn(move || {
            helia_lsp::run(server, opts).expect("server failed");
        });
        let mut c = Client { conn, thread: Some(thread), next_id: 0, queue: VecDeque::new(), root: root.to_owned() };
        let init = json!({
            "processId": null,
            "rootUri": url(root),
            "workspaceFolders": [{ "uri": url(root), "name": "project" }],
            "capabilities": {
                "textDocument": { "completion": { "completionItem": { "snippetSupport": false } } },
                "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": true } }
            }
        });
        let r = c.request("initialize", init).expect("initialize");
        assert!(r["capabilities"]["hoverProvider"].as_bool().unwrap_or(false));
        c.notify("initialized", json!({}));
        c
    }

    pub fn notify(&mut self, method: &str, params: Value) {
        self.conn.sender.send(Notification::new(method.to_string(), params).into()).unwrap();
    }

    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, ResponseError> {
        self.next_id += 1;
        let id = RequestId::from(self.next_id);
        self.conn.sender.send(Request::new(id.clone(), method.to_string(), params).into()).unwrap();
        loop {
            match self.conn.receiver.recv_timeout(Duration::from_secs(120)).expect("server response") {
                Message::Response(r) if r.id == id => {
                    return match r.error {
                        Some(e) => Err(e),
                        None => Ok(r.result.unwrap_or(Value::Null)),
                    };
                }
                Message::Response(_) => {}
                Message::Notification(n) => self.queue.push_back(n),
                Message::Request(req) => {
                    // Answer server-to-client requests (registrations, showDocument).
                    let resp = lsp_server::Response::new_ok(req.id, Value::Null);
                    self.conn.sender.send(resp.into()).unwrap();
                }
            }
        }
    }

    /// Wait for a notification matching `pred` (queued ones first).
    pub fn wait_for(&mut self, timeout: Duration, pred: impl Fn(&Notification) -> bool) -> Option<Notification> {
        if let Some(i) = self.queue.iter().position(&pred) {
            return self.queue.remove(i);
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            match self.conn.receiver.recv_timeout(left).ok()? {
                Message::Notification(n) if pred(&n) => return Some(n),
                Message::Notification(n) => self.queue.push_back(n),
                Message::Request(req) => {
                    let resp = lsp_server::Response::new_ok(req.id, Value::Null);
                    self.conn.sender.send(resp.into()).unwrap();
                }
                Message::Response(_) => {}
            }
        }
    }

    /// The diagnostics published for `uri` at `version` (or any version).
    pub fn diagnostics(&mut self, uri: &Url, version: Option<i32>) -> Vec<Value> {
        let u = uri.to_string();
        let n = self
            .wait_for(Duration::from_secs(120), |n| {
                n.method == "textDocument/publishDiagnostics"
                    && n.params["uri"] == u.as_str()
                    && version.is_none_or(|v| n.params["version"] == v)
            })
            .unwrap_or_else(|| panic!("no diagnostics for {u} version {version:?}"));
        n.params["diagnostics"].as_array().cloned().unwrap_or_default()
    }

    pub fn drain(&mut self) {
        self.queue.clear();
        while let Ok(m) = self.conn.receiver.try_recv() {
            if let Message::Request(req) = m {
                let resp = lsp_server::Response::new_ok(req.id, Value::Null);
                self.conn.sender.send(resp.into()).unwrap();
            }
        }
    }

    pub fn open(&mut self, path: &Utf8Path, text: &str) -> Url {
        let u = url(path);
        self.notify(
            "textDocument/didOpen",
            json!({ "textDocument": { "uri": u, "languageId": "helia", "version": 1, "text": text } }),
        );
        u
    }

    pub fn change_full(&mut self, uri: &Url, version: i32, text: &str) {
        self.notify(
            "textDocument/didChange",
            json!({ "textDocument": { "uri": uri, "version": version }, "contentChanges": [{ "text": text }] }),
        );
    }

    pub fn shutdown(mut self) {
        self.request("shutdown", Value::Null).expect("shutdown");
        self.notify("exit", Value::Null);
        if let Some(t) = self.thread.take() {
            t.join().expect("server thread");
        }
    }
}

/// LSP position (UTF-16) of the `n`th occurrence of `needle` in `text`,
/// plus `delta` characters.
pub fn pos_of(text: &str, needle: &str, delta: usize) -> Value {
    let off = text.find(needle).unwrap_or_else(|| panic!("{needle:?} not in text")) + delta;
    pos_at(text, off)
}

pub fn pos_at(text: &str, off: usize) -> Value {
    let before = &text[..off];
    let line = before.matches('\n').count();
    let col: usize = before[before.rfind('\n').map(|i| i + 1).unwrap_or(0)..].chars().map(char::len_utf16).sum();
    json!({ "line": line, "character": col })
}

/// The `title: [..]` of an entry file (plain text).
pub fn title_in(src: &str) -> String {
    let i = src.find("title: [").expect("title") + "title: [".len();
    let j = src[i..].find(']').expect("]") + i;
    src[i..j].to_string()
}

/// `(id, title)` of every entry file of a project directory.
pub fn entries_of(dir: &Utf8Path) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let p = Utf8PathBuf::from_path_buf(e.path()).ok()?;
            (p.extension() == Some("hel")).then(|| {
                let src = std::fs::read_to_string(&p).unwrap();
                (p.file_stem().unwrap().to_string(), title_in(&src))
            })
        })
        .collect();
    v.sort();
    v
}
