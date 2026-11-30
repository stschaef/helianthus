//! Helpers for the helia conformance suite.
//!
//! The suite is black-box: tests write small, purpose-built projects into
//! temporary directories ([`TestProject`]) and drive them through the `helia`
//! binary ([`TempProject::helia`]), the in-process [`helia_build::Project`] API
//! ([`TempProject::open`]) or a spawned `helia daemon` ([`TempProject::daemon`]).
//! Every test is labelled with the ID of the statement it covers (`S3.4-02`,
//! ...).
//!
//! Environment of every `helia` run: `HELIA_TODAY=2026-09-24`,
//! `HELIA_NOW=2026-09-24T12:00:00`, `HELIA_NO_DAEMON=1` (unless a test starts a
//! daemon itself), `HELIA_BASE_DIR=<workspace>/base`, and `PATH` with the
//! `fake-extern` test binary first.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub use camino::{Utf8Path, Utf8PathBuf};
pub use serde_json::{Value, json};

/// The pinned build date of every test.
pub const TODAY: &str = "2026-09-24";
/// The pinned "now" of every test.
pub const NOW: &str = "2026-09-24T12:00:00";

// ------------------------------------------------------------------ paths

/// The workspace root (the directory holding the workspace `Cargo.toml`).
pub fn workspace_root() -> Utf8PathBuf {
    let here = Utf8Path::new(env!("CARGO_MANIFEST_DIR"));
    // Not canonicalized: the crate may be symlinked into another checkout.
    here.parent().and_then(|p| p.parent()).expect("crates/helia-conformance").to_owned()
}

fn normalize(p: &Utf8Path) -> Utf8PathBuf {
    std::fs::canonicalize(p).ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or_else(|| p.to_owned())
}

/// The shipped base library (`<workspace>/base`).
pub fn base_dir() -> Utf8PathBuf {
    workspace_root().join("base")
}

/// The cargo target directory this test binary was built into
/// (`<target>/<profile>/deps/<test>-<hash>`).
pub fn target_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("current_exe");
    let deps = exe.parent().expect("deps dir");
    let profile = deps.parent().expect("profile dir");
    profile.parent().expect("target dir").to_path_buf()
}

fn profile_name() -> &'static str {
    if cfg!(debug_assertions) { "debug" } else { "release" }
}

/// Path of the `helia` binary, built on first use with `cargo build -p helia-cli`
/// into this test's target directory and profile (a no-op when current).
/// Set `HELIA_CONFORMANCE_BIN` to use another binary.
pub fn helia_bin() -> Utf8PathBuf {
    static BIN: OnceLock<Utf8PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Ok(b) = std::env::var("HELIA_CONFORMANCE_BIN") {
            return Utf8PathBuf::from(b);
        }
        let target = target_dir();
        let bin = target.join(profile_name()).join("helia");
        if std::env::var_os("HELIA_CONFORMANCE_NO_BUILD").is_none() {
            let mut c = Command::new(env!("CARGO"));
            c.args(["build", "-q", "-p", "helia-cli", "-p", "helia-testing", "--bins", "--target-dir"])
                .arg(&target)
                .current_dir(workspace_root());
            if profile_name() == "release" {
                c.arg("--release");
            }
            let st = c.status().expect("run cargo build -p helia-cli");
            assert!(st.success(), "cargo build -p helia-cli failed");
        }
        assert!(bin.exists(), "helia binary not found at {}", bin.display());
        Utf8PathBuf::from_path_buf(bin).expect("utf-8 path")
    })
    .clone()
}

/// Directory of the `fake-extern` test binary (built alongside `helia`).
pub fn fake_extern_dir() -> Utf8PathBuf {
    let _ = helia_bin();
    let d = Utf8PathBuf::from_path_buf(target_dir().join(profile_name())).expect("utf-8");
    if d.join("fake-extern").exists() { d } else { helia_testing::fake_extern_path().parent().unwrap().to_owned() }
}

/// `PATH` with the fake-extern directory first.
pub fn path_env() -> String {
    format!("{}:{}", fake_extern_dir(), std::env::var("PATH").unwrap_or_default())
}

/// Pin the process environment for in-process `Project` use (idempotent).
pub fn pin_env() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        // SAFETY: set once, before tests spawn projects; values are constant.
        unsafe {
            std::env::set_var("HELIA_TODAY", TODAY);
            std::env::set_var("HELIA_NOW", NOW);
            std::env::set_var("HELIA_NO_DAEMON", "1");
            std::env::set_var("HELIA_BASE_DIR", base_dir().as_str());
        }
    });
}

// ------------------------------------------------------------------ builder

/// Default `helia.toml` of a [`TestProject`]: prefix `t`, everything public.
pub const DEFAULT_CONFIG: &str = "[project]\nid-prefix = \"t\"\ndefault-visibility = \"public\"\n";

/// A project description written into a temp dir by [`TestProject::build`].
#[derive(Clone, Debug)]
pub struct TestProject {
    config: Option<String>,
    files: Vec<(String, Vec<u8>)>,
}

impl Default for TestProject {
    fn default() -> Self {
        Self::new()
    }
}

impl TestProject {
    /// An empty project with [`DEFAULT_CONFIG`].
    pub fn new() -> Self {
        TestProject { config: Some(DEFAULT_CONFIG.to_string()), files: vec![] }
    }

    /// Replace `helia.toml`.
    pub fn config(mut self, toml: &str) -> Self {
        self.config = Some(toml.to_string());
        self
    }

    /// Write no `helia.toml` at all.
    pub fn no_config(mut self) -> Self {
        self.config = None;
        self
    }

    /// An entry `entries/<id>.hel`.
    pub fn entry(self, id: &str, src: &str) -> Self {
        self.file(&format!("entries/{id}.hel"), src)
    }

    /// Any file, relative to the project root.
    pub fn file(mut self, rel: &str, contents: impl AsRef<[u8]>) -> Self {
        self.files.push((rel.to_string(), contents.as_ref().to_vec()));
        self
    }

    /// Write the project into a fresh temp dir.
    pub fn build(self) -> TempProject {
        pin_env();
        let dir = tempfile::Builder::new().prefix("fxc-").tempdir().expect("tempdir");
        let root = normalize(Utf8Path::from_path(dir.path()).expect("utf-8 temp path"));
        std::fs::create_dir_all(root.join("entries")).unwrap();
        if let Some(c) = &self.config {
            std::fs::write(root.join("helia.toml"), c).unwrap();
        }
        for (rel, bytes) in &self.files {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, bytes).unwrap();
        }
        TempProject { _dir: dir, root }
    }
}

/// A project on disk (deleted on drop).
pub struct TempProject {
    _dir: tempfile::TempDir,
    pub root: Utf8PathBuf,
}

/// Result of one `helia` invocation.
#[derive(Debug)]
pub struct Run {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Run {
    fn from(o: Output) -> Run {
        Run {
            code: o.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
        }
    }

    /// Assert the exit code, printing both streams on failure.
    #[track_caller]
    pub fn code(&self, expected: i32) -> &Self {
        assert_eq!(self.code, expected, "exit code\n--- stdout:\n{}\n--- stderr:\n{}", self.stdout, self.stderr);
        self
    }

    /// Assert exit code 0.
    #[track_caller]
    pub fn ok(&self) -> &Self {
        self.code(0)
    }

    /// stdout parsed as JSON.
    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim())
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}):\n{}\n--- stderr:\n{}", self.stdout, self.stderr))
    }
}

impl TempProject {
    /// A `Command` running `helia` in the project root with the pinned environment.
    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = Command::new(helia_bin());
        c.args(args)
            .current_dir(&self.root)
            .env("PATH", path_env())
            .env("HELIA_TODAY", TODAY)
            .env("HELIA_NOW", NOW)
            .env("HELIA_NO_DAEMON", "1")
            .env("HELIA_BASE_DIR", base_dir())
            .env_remove("HELIA_DAEMON_SOCKET")
            .env_remove("HELIA_VERBOSE")
            .stdin(Stdio::null());
        c
    }

    /// Run `helia ARGS` to completion.
    pub fn helia(&self, args: &[&str]) -> Run {
        Run::from(self.cmd(args).output().expect("run helia"))
    }

    /// Run `helia ARGS` with extra environment variables.
    pub fn helia_env(&self, args: &[&str], env: &[(&str, &str)]) -> Run {
        let mut c = self.cmd(args);
        for (k, v) in env {
            c.env(k, v);
        }
        Run::from(c.output().expect("run helia"))
    }

    /// `helia check --json [extra]`: exit code plus parsed diagnostics.
    pub fn check_with(&self, extra: &[&str]) -> (Run, Diags) {
        let mut args = vec!["check", "--json"];
        args.extend_from_slice(extra);
        let r = self.helia(&args);
        let v = r.json();
        let diags = Diags::from_json(&v);
        (r, diags)
    }

    /// `helia check --json` diagnostics.
    pub fn check(&self) -> Diags {
        self.check_with(&[]).1
    }

    /// `helia check --json --strict` diagnostics.
    pub fn check_strict(&self) -> Diags {
        self.check_with(&["--strict"]).1
    }

    /// `helia build [args]`, asserting it ran (any exit code); returns the run.
    pub fn build(&self, args: &[&str]) -> Run {
        let mut a = vec!["build"];
        a.extend_from_slice(args);
        self.helia(&a)
    }

    /// `helia build --json [args]`: the build report (diagnostics in editor JSON).
    pub fn build_json(&self, args: &[&str]) -> (Run, Value) {
        let mut a = vec!["build", "--json"];
        a.extend_from_slice(args);
        let r = self.helia(&a);
        let v = r.json();
        (r, v)
    }

    /// Open the project in-process (fake-extern on the extern search path).
    pub fn open(&self) -> helia_build::Project {
        pin_env();
        let opts = helia_build::ProjectOptions { extra_bin_dirs: vec![fake_extern_dir()], ..Default::default() };
        helia_build::Project::open_with(&self.root, opts).expect("open project")
    }

    /// Absolute path of a file in the project.
    pub fn path(&self, rel: &str) -> Utf8PathBuf {
        self.root.join(rel)
    }

    /// Read a file (panics when missing).
    #[track_caller]
    pub fn read(&self, rel: &str) -> String {
        std::fs::read_to_string(self.root.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    /// Read raw bytes.
    #[track_caller]
    pub fn read_bytes(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.root.join(rel)).unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    /// Read and parse a JSON file.
    #[track_caller]
    pub fn read_json(&self, rel: &str) -> Value {
        serde_json::from_str(&self.read(rel)).unwrap_or_else(|e| panic!("{rel} is not JSON: {e}"))
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.root.join(rel).exists()
    }

    /// Write (or overwrite) a file.
    pub fn write(&self, rel: &str, contents: impl AsRef<[u8]>) {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, contents).unwrap();
    }

    pub fn remove(&self, rel: &str) {
        std::fs::remove_file(self.root.join(rel)).unwrap();
    }

    /// Files under a directory, relative to it, sorted (recursive).
    pub fn list(&self, rel: &str) -> Vec<String> {
        let mut out = vec![];
        let base = self.root.join(rel);
        fn walk(dir: &Utf8Path, base: &Utf8Path, out: &mut Vec<String>) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = Utf8PathBuf::from_path_buf(e.path()).unwrap();
                    if p.is_dir() {
                        walk(&p, base, out);
                    } else {
                        out.push(p.strip_prefix(base).unwrap().to_string());
                    }
                }
            }
        }
        walk(&base, &base, &mut out);
        out.sort();
        out
    }

    /// Facts of an entry from its sidecar `<out>/<id>.json`.
    #[track_caller]
    pub fn sidecar_facts(&self, out: &str, id: &str) -> Facts {
        let v = self.read_json(&format!("{out}/{id}.json"));
        Facts::from_json(&v["facts"])
    }

    /// Start `helia daemon` on a socket in the project and connect to it.
    /// stdout/stderr of the daemon are discarded.
    pub fn daemon(&self, extra: &[&str]) -> DaemonProc {
        let sock = self.root.join(".helia/d.sock");
        std::fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let mut args = vec!["daemon", "--socket", sock.as_str()];
        args.extend_from_slice(extra);
        let mut cmd = self.cmd(&args);
        cmd.env_remove("HELIA_NO_DAEMON").stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = cmd.spawn().expect("spawn helia daemon");
        let client = wait_for(Duration::from_secs(60), || helia_daemon::Client::connect(&sock).ok());
        let Some(mut client) = client else {
            let _ = child.kill();
            let _ = child.wait();
            panic!("helia daemon did not start");
        };
        client.set_timeout(Some(Duration::from_secs(60)));
        DaemonProc { child, client, socket: sock }
    }

    /// Start `helia serve --port 0 ARGS` and wait for its URL.
    pub fn serve(&self, extra: &[&str]) -> ServeProc {
        let mut args = vec!["serve", "--port", "0", "--print-json"];
        args.extend_from_slice(extra);
        let mut cmd = self.cmd(&args);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn helia serve");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let t0 = Instant::now();
        let mut url = None;
        let mut lines = vec![];
        while url.is_none() {
            let left = Duration::from_secs(60).saturating_sub(t0.elapsed());
            let line = rx.recv_timeout(left).unwrap_or_else(|_| panic!("helia serve printed no URL: {lines:?}"));
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v["event"] == "serving"
            {
                url = v["url"].as_str().map(str::to_string);
            }
            lines.push(line);
        }
        ServeProc { child, url: url.unwrap(), events: rx }
    }
}

/// A running `helia daemon` with a connected client; killed on drop.
pub struct DaemonProc {
    pub child: Child,
    pub client: helia_daemon::Client,
    pub socket: Utf8PathBuf,
}

impl DaemonProc {
    /// Untyped JSON-RPC call.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, helia_daemon::ClientError> {
        self.client.call(method, params)
    }

    /// Send SIGTERM and wait for exit (returns the exit code).
    pub fn terminate(mut self) -> Option<i32> {
        let _ = Command::new("kill").arg("-TERM").arg(self.child.id().to_string()).status();
        let t0 = Instant::now();
        loop {
            if let Ok(Some(st)) = self.child.try_wait() {
                return st.code();
            }
            if t0.elapsed() > Duration::from_secs(20) {
                let _ = self.child.kill();
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for DaemonProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A running `helia serve`; killed on drop.
pub struct ServeProc {
    pub child: Child,
    /// `http://127.0.0.1:PORT/`
    pub url: String,
    /// Remaining stdout lines (JSON events).
    pub events: std::sync::mpsc::Receiver<String>,
}

impl ServeProc {
    /// `host:port` of the server.
    pub fn addr(&self) -> String {
        self.url.trim_start_matches("http://").trim_end_matches('/').to_string()
    }

    /// Wait for a JSON event line with `"event": name`.
    pub fn wait_event(&self, name: &str, timeout: Duration) -> Option<Value> {
        let t0 = Instant::now();
        while t0.elapsed() < timeout {
            let left = timeout.saturating_sub(t0.elapsed());
            match self.events.recv_timeout(left) {
                Ok(line) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&line)
                        && v["event"] == name
                    {
                        return Some(v);
                    }
                }
                Err(_) => return None,
            }
        }
        None
    }
}

impl Drop for ServeProc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ------------------------------------------------------------------ http

/// A minimal HTTP/1.1 response.
#[derive(Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    #[track_caller]
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("body is not JSON ({e}): {}", self.body))
    }
}

/// Send one HTTP request (`Connection: close`) to `addr` (`host:port`).
pub fn http(addr: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> HttpResponse {
    let mut s = std::net::TcpStream::connect(addr).expect("connect");
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let mut req = format!("{method} {path} HTTP/1.1\r\n");
    if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
        req.push_str(&format!("Host: {addr}\r\n"));
    }
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!("Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()));
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let raw = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let mut lines = head.lines();
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers: Vec<(String, String)> =
        lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect();
    let chunked = headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.contains("chunked"));
    let body = if chunked { dechunk(body) } else { body.to_string() };
    HttpResponse { status, headers, body }
}

fn dechunk(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((len, rest)) = s.split_once("\r\n") {
        let n = usize::from_str_radix(len.trim(), 16).unwrap_or(0);
        if n == 0 || rest.len() < n {
            break;
        }
        out.push_str(&rest[..n]);
        s = rest[n..].trim_start_matches("\r\n");
    }
    out
}

/// POST a JSON-RPC request to `/api`.
pub fn rpc_http(addr: &str, method: &str, params: Value) -> HttpResponse {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).to_string();
    http(addr, "POST", "/api", &[("Content-Type", "application/json")], &body)
}

// ------------------------------------------------------------------ diagnostics

/// One diagnostic in editor JSON (`helia check --json`).
#[derive(Clone, Debug, PartialEq)]
pub struct Diag {
    pub entry: Option<String>,
    pub path: Option<String>,
    pub code: String,
    pub severity: String,
    pub message: String,
    pub line: Option<u64>,
    pub column: Option<u64>,
    pub end_line: Option<u64>,
    pub end_column: Option<u64>,
    pub range: Option<(u64, u64)>,
    pub raw: Value,
}

impl Diag {
    pub fn from_json(v: &Value) -> Diag {
        let s = |k: &str| v[k].as_str().map(str::to_string);
        let n = |k: &str| v[k].as_u64();
        Diag {
            entry: s("entry"),
            path: s("path"),
            code: s("code").unwrap_or_default(),
            severity: s("severity").unwrap_or_default(),
            message: s("message").unwrap_or_default(),
            line: n("line"),
            column: n("column"),
            end_line: n("end_line"),
            end_column: n("end_column"),
            range: v["range"].as_array().and_then(|a| Some((a.first()?.as_u64()?, a.get(1)?.as_u64()?))),
            raw: v.clone(),
        }
    }

    /// The source text the diagnostic's byte range covers, given the source.
    pub fn text<'a>(&self, src: &'a str) -> Option<&'a str> {
        let (a, b) = self.range?;
        src.get(a as usize..b as usize)
    }
}

/// A list of diagnostics with lookup helpers.
#[derive(Clone, Debug, Default)]
pub struct Diags(pub Vec<Diag>);

impl Diags {
    pub fn from_json(v: &Value) -> Diags {
        Diags(v.as_array().map(|a| a.iter().map(Diag::from_json).collect()).unwrap_or_default())
    }

    pub fn codes(&self) -> Vec<&str> {
        self.0.iter().map(|d| d.code.as_str()).collect()
    }

    pub fn has(&self, code: &str) -> bool {
        self.0.iter().any(|d| d.code == code)
    }

    pub fn errors(&self) -> Vec<&Diag> {
        self.0.iter().filter(|d| d.severity == "error").collect()
    }

    pub fn with_code(&self, code: &str) -> Vec<&Diag> {
        self.0.iter().filter(|d| d.code == code).collect()
    }

    /// The first diagnostic with `code`, asserting its severity.
    #[track_caller]
    pub fn expect(&self, code: &str, severity: &str) -> &Diag {
        let d = self.0.iter().find(|d| d.code == code).unwrap_or_else(|| panic!("no {code} in {:#?}", self.0));
        assert_eq!(d.severity, severity, "severity of {code}: {d:#?}");
        d
    }

    /// Like [`Diags::expect`], also asserting the entry and that the span
    /// covers `needle` in that entry's source `src` (T0: code + severity +
    /// span).
    #[track_caller]
    pub fn expect_at(&self, code: &str, severity: &str, entry: &str, src: &str, needle: &str) -> &Diag {
        let cands: Vec<&Diag> = self.0.iter().filter(|d| d.code == code).collect();
        assert!(!cands.is_empty(), "no {code} in {:#?}", self.0);
        let pos = src.find(needle).unwrap_or_else(|| panic!("needle {needle:?} not in source")) as u64;
        let end = pos + needle.len() as u64;
        let d = cands
            .iter()
            .find(|d| {
                d.entry.as_deref() == Some(entry) && d.range.is_some_and(|(a, b)| a <= pos && end <= b.max(a + 1))
            })
            .or_else(|| {
                cands
                    .iter()
                    .find(|d| d.entry.as_deref() == Some(entry) && d.range.is_some_and(|(a, b)| a < end && pos < b))
            })
            .unwrap_or_else(|| panic!("no {code} on {entry} spanning {needle:?} (bytes {pos}..{end}): {cands:#?}"));
        assert_eq!(d.severity, severity, "severity of {code}: {d:#?}");
        let (l, c) = line_col(src, pos as usize);
        let dl = d.line.expect("line") as usize;
        assert!(dl <= l, "line of {code} is {dl}, needle at {l}:{c}");
        d
    }

    /// Assert no error-severity diagnostics.
    #[track_caller]
    pub fn assert_no_errors(&self) {
        let e = self.errors();
        assert!(e.is_empty(), "unexpected errors: {e:#?}");
    }

    /// Assert no diagnostics at all.
    #[track_caller]
    pub fn assert_clean(&self) {
        assert!(self.0.is_empty(), "unexpected diagnostics: {:#?}", self.0);
    }
}

/// 1-based line and column of a byte offset.
pub fn line_col(src: &str, pos: usize) -> (usize, usize) {
    let before = &src[..pos.min(src.len())];
    let line = before.matches('\n').count() + 1;
    let col = pos - before.rfind('\n').map(|i| i + 1).unwrap_or(0) + 1;
    (line, col)
}

// ------------------------------------------------------------------ facts

/// Facts from a sidecar or `facts.json`: `(relation, args)` with args as JSON.
#[derive(Clone, Debug, Default)]
pub struct Facts(pub Vec<(String, Vec<Value>)>);

/// A term rendered as plain text (entry refs and labels by their text).
pub fn term_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        Value::Object(m) if m.contains_key("t") && m.contains_key("v") => {
            // Sidecar term encoding `{"t": "entry"|"str"|"content"|.., "v": ..}`.
            if m["t"] == "content" { leaf_text(&m["v"]) } else { term_text(&m["v"]) }
        }
        Value::Object(m) => {
            for k in ["id", "entry", "label", "str", "text", "date", "value", "content"] {
                if let Some(x) = m.get(k) {
                    return term_text(x);
                }
            }
            if m.len() == 1 {
                return term_text(m.values().next().unwrap());
            }
            v.to_string()
        }
        Value::Array(a) => a.iter().map(term_text).collect::<Vec<_>>().join(","),
    }
}

/// Concatenated string leaves of a JSON tree (plain text of serialized
/// content).
pub fn leaf_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(leaf_text).collect(),
        Value::Object(m) => m.values().map(leaf_text).collect(),
        _ => String::new(),
    }
}

impl Facts {
    pub fn from_json(v: &Value) -> Facts {
        let mut out = vec![];
        if let Some(a) = v.as_array() {
            for f in a {
                let rel = f["relation"].as_str().unwrap_or_default().to_string();
                let args = f["args"].as_array().cloned().unwrap_or_default();
                out.push((rel, args));
            }
        }
        Facts(out)
    }

    /// All facts of `rel` with args as text.
    pub fn rel(&self, rel: &str) -> Vec<Vec<String>> {
        self.0.iter().filter(|(r, _)| r == rel).map(|(_, a)| a.iter().map(term_text).collect()).collect()
    }

    /// Whether a fact `rel(args..)` exists (args compared as text; a `*`
    /// matches anything; fewer args than the fact has match a prefix).
    pub fn has(&self, rel: &str, args: &[&str]) -> bool {
        self.rel(rel).iter().any(|a| args.len() <= a.len() && args.iter().zip(a).all(|(x, y)| *x == "*" || x == y))
    }
}

/// Facts of one entry through the in-process API, as [`Facts`] (terms in
/// editor JSON via [`helia_build::term_json`]).
pub fn entry_facts(f: &mut helia_build::Project, id: &str) -> Facts {
    let facts = f.entry_facts(&helia_core::EntryId::new(id)).unwrap_or_default();
    Facts(
        facts
            .iter()
            .map(|fact| {
                (fact.relation.to_string(), fact.args.iter().map(|t| helia_build::term_json(Some(f), t)).collect())
            })
            .collect(),
    )
}

/// Event keys (`elab1:t-0001`, `render:t-0002`, `write:t-0001.html`, ...)
/// drained from a project, sorted and deduplicated.
pub fn events(f: &helia_build::Project) -> Vec<String> {
    use helia_build::Event::*;
    let mut v: Vec<String> = f
        .take_events()
        .into_iter()
        .map(|e| match e {
            Parse(id) => format!("parse:{id}"),
            Elab1(id) => format!("elab1:{id}"),
            Facts(id) => format!("facts:{id}"),
            Query(q) => format!("query:{q}"),
            Elab2(id) => format!("elab2:{id}"),
            Render(id) => format!("render:{id}"),
            Write(p) => format!("write:{p}"),
            Remove(p) => format!("remove:{p}"),
            ExternStart(k) => format!("extern-start:{k}"),
            ExternDone(k) => format!("extern-done:{k}"),
            Search(k) => format!("search:{k}"),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Event keys of one kind (`"elab2"`, `"render"`, ...) for non-base entries
/// (IDs not starting with `@`).
pub fn events_of(evs: &[String], kind: &str) -> Vec<String> {
    let p = format!("{kind}:");
    evs.iter().filter_map(|e| e.strip_prefix(&p)).filter(|x| !x.starts_with('@')).map(str::to_string).collect()
}

// ------------------------------------------------------------------ html

/// Visible text of an HTML fragment (tags stripped, entities for `&<>"'`
/// decoded, whitespace collapsed).
pub fn html_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    let mut in_skip = false;
    let lower = html.to_ascii_lowercase();
    let mut i = 0;
    let b = html.as_bytes();
    while i < b.len() {
        if !in_tag && (lower[i..].starts_with("<script") || lower[i..].starts_with("<style")) {
            in_skip = true;
        }
        if in_skip && (lower[i..].starts_with("</script>") || lower[i..].starts_with("</style>")) {
            in_skip = false;
            i += lower[i..].find('>').unwrap_or(0) + 1;
            continue;
        }
        let c = b[i];
        if c == b'<' {
            in_tag = true;
            out.push(' ');
        } else if c == b'>' && in_tag {
            in_tag = false;
        } else if !in_tag && !in_skip {
            let ch_len = utf8_len(c);
            out.push_str(&html[i..i + ch_len]);
            i += ch_len;
            continue;
        }
        i += 1;
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&nbsp;", " ");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn utf8_len(b: u8) -> usize {
    match b {
        0..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        _ => 4,
    }
}

/// Count non-overlapping occurrences.
pub fn count(hay: &str, needle: &str) -> usize {
    hay.matches(needle).count()
}

// ------------------------------------------------------------------ docs harness

/// A fenced code block found in a Markdown document.
#[derive(Clone, Debug)]
pub struct CodeBlock {
    /// Document path relative to the workspace.
    pub file: String,
    /// 1-based line of the opening fence.
    pub line: usize,
    /// Info string (`typst`, `sh`, `toml`, ... or empty).
    pub info: String,
    pub text: String,
}

impl CodeBlock {
    /// The language of the info string (first word).
    pub fn lang(&self) -> &str {
        self.info.split_whitespace().next().unwrap_or("")
    }

    /// Whether the block (or its info string) carries the `helia:skip` marker:
    /// an info-string word `helia:skip`, or a first line containing `helia:skip`.
    pub fn skipped(&self) -> bool {
        self.info.split_whitespace().any(|w| w == "helia:skip")
            || self.text.lines().next().is_some_and(|l| l.contains("helia:skip"))
    }

    /// `file:line` for messages.
    pub fn loc(&self) -> String {
        format!("{}:{}", self.file, self.line)
    }
}

/// Extract fenced code blocks (``` or longer fences; `~~~` too).
pub fn code_blocks(file: &str, md: &str) -> Vec<CodeBlock> {
    let mut out = vec![];
    let mut lines = md.lines().enumerate();
    while let Some((i, line)) = lines.next() {
        let t = line.trim_start();
        let fence_char = if t.starts_with("```") {
            '`'
        } else if t.starts_with("~~~") {
            '~'
        } else {
            continue;
        };
        let n = t.chars().take_while(|&c| c == fence_char).count();
        let info = t[n..].trim().to_string();
        let indent = line.len() - t.len();
        let mut text = String::new();
        for (_, l) in lines.by_ref() {
            let lt = l.trim_start();
            if lt.starts_with(&fence_char.to_string().repeat(n)) && lt.trim_start_matches(fence_char).trim().is_empty()
            {
                break;
            }
            let l = if l.len() >= indent && l[..indent].trim().is_empty() { &l[indent..] } else { l };
            text.push_str(l);
            text.push('\n');
        }
        out.push(CodeBlock { file: file.to_string(), line: i + 1, info, text });
    }
    out
}

/// Every Markdown document the docs harness checks: `docs/manual/*.md`,
/// `crates/*/README.md`, `base/README.md`, `clients/emacs/README.md`.
pub fn doc_files() -> Vec<Utf8PathBuf> {
    let root = workspace_root();
    let mut v = vec![];
    for dir in ["docs/manual"] {
        if let Ok(rd) = std::fs::read_dir(root.join(dir)) {
            for e in rd.flatten() {
                let p = Utf8PathBuf::from_path_buf(e.path()).unwrap();
                if p.extension() == Some("md") {
                    v.push(p);
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(root.join("crates")) {
        for e in rd.flatten() {
            let p = Utf8PathBuf::from_path_buf(e.path()).unwrap().join("README.md");
            if p.exists() {
                v.push(p);
            }
        }
    }
    for f in ["base/README.md", "clients/emacs/README.md"] {
        if root.join(f).exists() {
            v.push(root.join(f));
        }
    }
    v.sort();
    v
}

/// Wait until `f` returns `Some`, polling every 50 ms, up to `timeout`.
pub fn wait_for<T>(timeout: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let t0 = Instant::now();
    loop {
        if let Some(x) = f() {
            return Some(x);
        }
        if t0.elapsed() > timeout {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether `name` is a widget declared by a base-library entry
/// (`widget: "NAME"` in `base/entries/*.hel`). Base entries are part of
/// every project, so relations like `widget-source` include them.
pub fn is_base_widget(name: &str) -> bool {
    let needle = format!("widget: \"{name}\"");
    std::fs::read_dir(workspace_root().join("base/entries"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| std::fs::read_to_string(e.path()).is_ok_and(|s| s.contains(&needle)))
}
