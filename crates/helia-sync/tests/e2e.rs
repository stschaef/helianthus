//! A server and two devices over real sockets and real file watchers.

use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use helia_sync::config::{ClientConfig, Devices, ServerConfig};
use serde_json::json;

fn dir() -> (tempfile::TempDir, Utf8PathBuf) {
    let d = tempfile::tempdir().unwrap();
    let p = Utf8PathBuf::from_path_buf(std::fs::canonicalize(d.path()).unwrap()).unwrap();
    (d, p)
}

fn read(root: &Utf8Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(root.join(rel)).ok()
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for: {what}");
}

fn git(root: &Utf8Path, args: &[&str]) {
    let ok = std::process::Command::new("git").arg("-C").arg(root).args(args).output().unwrap().status.success();
    assert!(ok, "git {args:?}");
}

#[test]
fn two_devices_through_a_server() {
    let (_ds, server) = dir();
    let (_dc, conf) = dir();
    let (_da, a) = dir();
    let (_db, b) = dir();
    std::fs::create_dir_all(server.join("entries")).unwrap();
    std::fs::write(server.join("entries/x.hel"), "one\ntwo\nthree\n").unwrap();
    git(&server, &["init", "-q"]);
    git(&server, &["config", "user.email", "t@example.org"]);
    git(&server, &["config", "user.name", "t"]);
    git(&server, &["add", "-A"]);
    git(&server, &["commit", "-q", "-m", "start"]);

    let mut devices = Devices::default();
    let ta = devices.add("laptop", "today");
    let tb = devices.add("desktop", "today");
    devices.save(&conf.join("devices.toml")).unwrap();
    std::fs::write(conf.join("a-token"), &ta).unwrap();
    std::fs::write(conf.join("b-token"), &tb).unwrap();
    std::fs::write(conf.join("bad-token"), "0000").unwrap();

    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sc: ServerConfig = toml::from_str(&format!(
        "root = \"{server}\"\nlisten = \"127.0.0.1:{port}\"\ndevices = \"{conf}/devices.toml\"\nquiet-secs = 1\n"
    ))
    .unwrap();
    std::thread::spawn(move || helia_sync::server::serve(sc).unwrap());
    let url = format!("ws://127.0.0.1:{port}/sync");
    let client = |root: &Utf8Path, device: &str, token: &str| ClientConfig {
        server: url.clone(),
        device: device.into(),
        token_file: format!("{conf}/{token}"),
        root: root.to_string(),
    };
    let (ca, cb) = (client(&a, "laptop", "a-token"), client(&b, "desktop", "b-token"));
    until("the server listens", || std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    {
        let ca = ca.clone();
        std::thread::spawn(move || helia_sync::client::run(&ca));
    }
    {
        let cb = cb.clone();
        std::thread::spawn(move || helia_sync::client::run(&cb));
    }
    until("both devices join", || {
        read(&a, "entries/x.hel").as_deref() == Some("one\ntwo\nthree\n")
            && read(&b, "entries/x.hel").as_deref() == Some("one\ntwo\nthree\n")
    });
    // Let the watchers start before editing.
    std::thread::sleep(Duration::from_millis(500));

    std::fs::write(a.join("entries/x.hel"), "ONE\ntwo\nthree\n").unwrap();
    std::fs::write(b.join("entries/x.hel"), "one\ntwo\nTHREE\n").unwrap();
    let merged = "ONE\ntwo\nTHREE\n";
    until("concurrent edits merge everywhere", || {
        [&a, &b, &server].iter().all(|r| read(r, "entries/x.hel").as_deref() == Some(merged))
    });

    std::fs::create_dir_all(b.join("assets")).unwrap();
    std::fs::write(b.join("assets/photo.png"), [137u8, 80, 78, 71, 0, 1, 2]).unwrap();
    until("a photo reaches the other device", || {
        std::fs::read(a.join("assets/photo.png")).ok() == Some(vec![137u8, 80, 78, 71, 0, 1, 2])
            && server.join("assets/photo.png").exists()
    });

    std::fs::write(a.join("new.hel"), "fresh\n").unwrap();
    until("a new file appears", || read(&b, "new.hel").as_deref() == Some("fresh\n"));
    std::fs::remove_file(a.join("new.hel")).unwrap();
    until("a deletion syncs", || !b.join("new.hel").exists() && !server.join("new.hel").exists());

    let log = helia_sync::client::call(&ca, "history.log", json!({}), Duration::from_secs(10)).unwrap();
    assert!(!log.as_array().unwrap().is_empty());
    until("history commits at a quiet point", || {
        let log = helia_sync::client::call(&ca, "history.log", json!({}), Duration::from_secs(10)).unwrap();
        log.as_array().unwrap().iter().any(|r| r["subject"].as_str().unwrap_or("").starts_with("sync:"))
    });

    let bad = client(&a, "intruder", "bad-token");
    assert!(helia_sync::client::call(&bad, "history.log", json!({}), Duration::from_secs(10)).is_err());
}
