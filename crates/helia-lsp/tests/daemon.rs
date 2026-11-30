//! The daemon backend: with a live `helia daemon` on the project's default
//! socket, the server is its client (unsaved buffers are overlays, full
//! diagnostics come from `check.run`).
#![cfg(feature = "daemon")]

use crate::common;

use std::time::Duration;

use common::*;
use helia_daemon::{Daemon, DaemonOptions};
use serde_json::json;

#[test]
fn server_uses_a_live_daemon() {
    helia_testing::pin_time();
    let (_tmp, root) = helia_testing::temp_fixture("minimal");
    let opts = DaemonOptions { build: false, watch: true, ..Default::default() };
    let daemon = Daemon::open(&root, opts).expect("daemon");
    let socket = helia_daemon::default_socket(&root);
    let listener = daemon.listen(&socket).expect("listen");

    let mut c = Client::start_with(&root, helia_lsp::Options::default());
    let log = c.wait_for(Duration::from_secs(30), |n| n.method == "window/logMessage").expect("backend log message");
    assert!(log.params["message"].as_str().unwrap().contains("daemon backend"), "{}", log.params);

    // Diagnostics of an unsaved buffer (an overlay in the daemon).
    let path = root.join("entries/min-0001.hel");
    let text = std::fs::read_to_string(&path).unwrap();
    let u = c.open(&path, &text);
    c.diagnostics(&u, Some(1));
    let bad = format!("{text}\nSee @not-an-entry.\n");
    c.change_full(&u, 2, &bad);
    let quick = c.diagnostics(&u, Some(2));
    assert!(quick.iter().any(|d| d["code"] == "E-DANGLING-LINK"), "{quick:?}");
    let full = c.diagnostics(&u, Some(2));
    let dl = full.iter().find(|d| d["code"] == "E-DANGLING-LINK").unwrap_or_else(|| panic!("{full:?}"));
    assert_eq!(dl["range"]["start"], pos_of(&bad, "@not-an-entry", 0));
    // The file on disk is untouched.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);

    // Hover and completion through the daemon.
    let t2 = title_in(&std::fs::read_to_string(root.join("entries/min-0002.hel")).unwrap());
    let r = c
        .request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": u }, "position": pos_of(&bad, "@min-0002", 2) }),
        )
        .unwrap();
    assert!(r["contents"]["value"].as_str().unwrap().contains(&t2), "{r}");
    let edit = format!("{text}\n@min-000");
    c.change_full(&u, 3, &edit);
    let r = c
        .request(
            "textDocument/completion",
            json!({ "textDocument": { "uri": u }, "position": pos_at(&edit, edit.len()) }),
        )
        .unwrap();
    let got: Vec<&str> = r["items"].as_array().unwrap().iter().map(|i| i["label"].as_str().unwrap()).collect();
    assert!(got.contains(&"min-0002"), "{got:?}");

    // Go to a base library entry.
    let src3 = std::fs::read_to_string(root.join("entries/min-0003.hel")).unwrap();
    let u3 = c.open(&root.join("entries/min-0003.hel"), &src3);
    let r = c
        .request(
            "textDocument/definition",
            json!({ "textDocument": { "uri": u3 }, "position": pos_of(&src3, "@base/note", 3) }),
        )
        .unwrap();
    assert!(r["uri"].as_str().unwrap().ends_with("/entries/note.hel"), "{r}");

    // Closing drops the overlay.
    c.notify("textDocument/didClose", json!({ "textDocument": { "uri": u } }));
    c.shutdown();
    let mut dc = helia_daemon::Client::connect(&socket).unwrap();
    let e: serde_json::Value = dc.call("entry.get", json!({ "id": "min-0001" })).unwrap();
    assert_eq!(e["overlay"], false);
    drop(listener);
}

/// Forwards a socket to the daemon's, and drops its connections on demand.
struct Proxy {
    path: camino::Utf8PathBuf,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    streams: std::sync::Arc<std::sync::Mutex<Vec<std::os::unix::net::UnixStream>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Proxy {
    fn start(path: &camino::Utf8Path, target: &camino::Utf8Path) -> Proxy {
        use std::os::unix::net::{UnixListener, UnixStream};
        let listener = UnixListener::bind(path).expect("proxy socket");
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let streams = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (stop2, streams2, target) = (stop.clone(), streams.clone(), target.to_owned());
        let thread = std::thread::spawn(move || {
            for s in listener.incoming() {
                if stop2.load(std::sync::atomic::Ordering::SeqCst) {
                    break;
                }
                let (Ok(a), Ok(b)) = (s, UnixStream::connect(&target)) else { continue };
                streams2.lock().unwrap().extend([a.try_clone().unwrap(), b.try_clone().unwrap()]);
                for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(std::net::Shutdown::Both);
                    });
                }
            }
        });
        Proxy { path: path.to_owned(), stop, streams, thread: Some(thread) }
    }

    /// Close every forwarded connection; new ones are still accepted.
    fn cut(&self) {
        for s in self.streams.lock().unwrap().drain(..) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }

    /// Stop accepting, remove the socket and close every connection.
    fn stop(mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let _ = std::os::unix::net::UnixStream::connect(&self.path);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
        self.cut();
    }
}

fn logged(c: &mut Client, text: &str) -> bool {
    c.wait_for(Duration::from_secs(30), |n| {
        n.method == "window/logMessage" && n.params["message"].as_str().is_some_and(|m| m.contains(text))
    })
    .is_some()
}

#[test]
fn server_reopens_the_project_when_the_daemon_connection_closes() {
    helia_testing::pin_time();
    let (_tmp, root) = helia_testing::temp_fixture("minimal");
    let opts = DaemonOptions { build: false, watch: true, ..Default::default() };
    let daemon = Daemon::open(&root, opts).expect("daemon");
    let inner = root.join(".helia/inner.sock");
    let _listener = daemon.listen(&inner).expect("listen");
    let proxy = Proxy::start(&helia_daemon::default_socket(&root), &inner);

    let mut c = Client::start_with(&root, helia_lsp::Options::default());
    assert!(logged(&mut c, "daemon backend"));
    let path = root.join("entries/min-0001.hel");
    let text = std::fs::read_to_string(&path).unwrap();
    let u = c.open(&path, &text);
    c.diagnostics(&u, Some(1));

    // The connection closes while the daemon still listens: reconnect, and
    // the open buffer is an overlay again.
    proxy.cut();
    assert!(logged(&mut c, "daemon connection closed"));
    assert!(logged(&mut c, "daemon backend"));
    let bad = format!("{text}\nSee @not-an-entry.\n");
    c.change_full(&u, 2, &bad);
    let d = c.diagnostics(&u, Some(2));
    assert!(d.iter().any(|d| d["code"] == "E-DANGLING-LINK"), "{d:?}");

    // No daemon answers any more: compile in-process.
    proxy.stop();
    assert!(logged(&mut c, "daemon connection closed"));
    assert!(logged(&mut c, "in-process backend"));
    let t2 = title_in(&std::fs::read_to_string(root.join("entries/min-0002.hel")).unwrap());
    let r = c
        .request(
            "textDocument/hover",
            json!({ "textDocument": { "uri": u }, "position": pos_of(&bad, "@min-0002", 2) }),
        )
        .unwrap();
    assert!(r["contents"]["value"].as_str().unwrap().contains(&t2), "{r}");
    c.shutdown();
}
