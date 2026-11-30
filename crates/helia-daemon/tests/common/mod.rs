//! Shared helpers: a daemon on a temp copy of a fixture, listening on its
//! default socket.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use helia_build::{Project, ProjectOptions};
use helia_daemon::{Client, Daemon, DaemonOptions, Listener};
use serde_json::Value;

pub struct TestDaemon {
    pub root: Utf8PathBuf,
    pub socket: Utf8PathBuf,
    pub daemon: Daemon,
    pub listener: Option<Listener>,
    _dir: tempfile::TempDir,
}

pub fn project_options() -> ProjectOptions {
    let fake = helia_testing::fake_extern_path();
    ProjectOptions { extra_bin_dirs: vec![fake.parent().unwrap().to_owned()], ..Default::default() }
}

/// Start a daemon on a temp copy of `fixture` and wait for its initial
/// build.
pub fn start(fixture: &str, opts: DaemonOptions) -> TestDaemon {
    helia_testing::pin_time();
    let (dir, root) = helia_testing::temp_fixture(fixture);
    let f = Project::open_with(&root, project_options()).expect("open project");
    let daemon = Daemon::start(f, opts).expect("start daemon");
    let socket = helia_daemon::default_socket(&root);
    let listener = daemon.listen(&socket).expect("listen");
    let build = daemon.options().build;
    let t = TestDaemon { root, socket, daemon, listener: Some(listener), _dir: dir };
    if build {
        t.wait_ready();
    }
    t
}

impl TestDaemon {
    pub fn wait_ready(&self) {
        let t0 = Instant::now();
        while !self.daemon.is_ready() {
            assert!(t0.elapsed() < Duration::from_secs(120), "daemon never became ready");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub fn client(&self) -> Client {
        Client::connect(&self.socket).expect("connect")
    }

    /// Send one newline-framed message and read one line back.
    pub fn raw(&self, text: &str) -> Value {
        let mut s = UnixStream::connect(&self.socket).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(120))).unwrap();
        s.write_all(text.as_bytes()).unwrap();
        s.write_all(b"\n").unwrap();
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line).unwrap();
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad response {line:?}: {e}"))
    }

    pub fn file(&self, rel: &str) -> Utf8PathBuf {
        self.root.join(rel)
    }
}
