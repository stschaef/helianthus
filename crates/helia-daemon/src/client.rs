//! A small synchronous client for the daemon's Unix socket (used by
//! `helia build` & co. when a daemon is running, and by `helia-lsp`).
//!
//! A background thread reads the socket and routes responses and
//! notifications to two channels, so requests and `watch.subscribe`
//! notifications can share one connection.
//!
//! ```no_run
//! use helia_daemon::Client;
//! let mut c = Client::connect_root(camino::Utf8Path::new("/path/to/project"))?;
//! for e in c.entries_list(None, None)? {
//!     println!("{} {}", e.id, e.title);
//! }
//! c.subscribe()?;
//! while let Some(n) = c.next_notification(Some(std::time::Duration::from_secs(5)))? {
//!     if let Some(ev) = n.build_event() { println!("rebuilt {:?}", ev.ids); }
//! }
//! # Ok::<(), helia_daemon::ClientError>(())
//! ```

use std::io::{self, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{ListFilter, SortKey};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::framing::{Framing, read_message, write_message};
use crate::protocol::*;

/// A client error.
#[derive(Debug)]
pub enum ClientError {
    /// The socket failed or closed.
    Io(io::Error),
    /// The daemon answered with a JSON-RPC error.
    Rpc(RpcError),
    /// No response within the timeout.
    Timeout,
    /// The daemon's answer did not have the expected shape.
    Protocol(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClientError::Io(e) => write!(f, "daemon connection: {e}"),
            ClientError::Rpc(e) => write!(f, "{e}"),
            ClientError::Timeout => write!(f, "the daemon did not answer in time"),
            ClientError::Protocol(m) => write!(f, "unexpected daemon response: {m}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        ClientError::Io(e)
    }
}

impl From<RpcError> for ClientError {
    fn from(e: RpcError) -> Self {
        ClientError::Rpc(e)
    }
}

impl Notification {
    /// Params of `ready` / `rebuilt`.
    pub fn build_event(&self) -> Option<BuildEvent> {
        (self.method == notifications::READY || self.method == notifications::REBUILT)
            .then(|| serde_json::from_value(self.params.clone()).ok())
            .flatten()
    }

    /// Params of `diagnostics`.
    pub fn diagnostics_event(&self) -> Option<DiagnosticsEvent> {
        (self.method == notifications::DIAGNOSTICS).then(|| serde_json::from_value(self.params.clone()).ok()).flatten()
    }
}

/// A connection to the daemon.
pub struct Client {
    socket: Utf8PathBuf,
    writer: UnixStream,
    framing: Framing,
    next_id: u64,
    timeout: Option<Duration>,
    responses: Receiver<Value>,
    notes: Option<Receiver<Notification>>,
}

impl Client {
    /// Connect to a daemon socket.
    pub fn connect(socket: impl AsRef<Utf8Path>) -> io::Result<Client> {
        let socket = socket.as_ref().to_owned();
        let stream = UnixStream::connect(&socket)?;
        let reader = stream.try_clone()?;
        let (rtx, responses) = mpsc::channel();
        let (ntx, notes) = mpsc::channel();
        std::thread::Builder::new().name("helia-daemon-client".into()).spawn(move || {
            let mut r = BufReader::new(reader);
            while let Ok(Some((_, body))) = read_message(&mut r) {
                let Ok(v) = serde_json::from_slice::<Value>(&body) else { continue };
                let is_note = v.get("method").is_some() && v.get("id").is_none();
                if is_note {
                    let n = Notification {
                        method: v["method"].as_str().unwrap_or_default().to_string(),
                        params: v.get("params").cloned().unwrap_or(Value::Null),
                    };
                    let _ = ntx.send(n);
                } else if rtx.send(v).is_err() {
                    break;
                }
            }
        })?;
        Ok(Client {
            socket,
            writer: stream,
            framing: Framing::Newline,
            next_id: 1,
            timeout: Some(Duration::from_secs(300)),
            responses,
            notes: Some(notes),
        })
    }

    /// Connect to the daemon of the project at `root` (its default socket).
    pub fn connect_root(root: &Utf8Path) -> io::Result<Client> {
        Client::connect(crate::socket::default_socket(root))
    }

    /// Use another framing for requests (the daemon answers in kind).
    pub fn with_framing(mut self, framing: Framing) -> Client {
        self.framing = framing;
        self
    }

    /// Response timeout (`None`: wait forever; default 300 s).
    pub fn set_timeout(&mut self, timeout: Option<Duration>) {
        self.timeout = timeout;
    }

    /// The socket this client is connected to.
    pub fn socket(&self) -> &Utf8Path {
        &self.socket
    }

    fn send(&mut self, v: &Value) -> Result<(), ClientError> {
        let body = serde_json::to_vec(v).map_err(|e| ClientError::Protocol(e.to_string()))?;
        write_message(&mut self.writer, self.framing, &body)?;
        Ok(())
    }

    fn recv(&mut self) -> Result<Value, ClientError> {
        let r = match self.timeout {
            Some(t) => self.responses.recv_timeout(t),
            None => self.responses.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match r {
            Ok(v) => Ok(v),
            Err(RecvTimeoutError::Timeout) => Err(ClientError::Timeout),
            Err(RecvTimeoutError::Disconnected) => {
                Err(ClientError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "the daemon closed the connection")))
            }
        }
    }

    /// Call a method and return its raw result.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        loop {
            let v = self.recv()?;
            if v.get("id").and_then(Value::as_u64) != Some(id) {
                continue; // a stale answer to an abandoned request
            }
            return response_result(v);
        }
    }

    /// Call a method and deserialize its result.
    pub fn call_as<T: DeserializeOwned>(&mut self, method: &str, params: Value) -> Result<T, ClientError> {
        let v = self.call(method, params)?;
        serde_json::from_value(v).map_err(|e| ClientError::Protocol(format!("{method}: {e}")))
    }

    /// Send a notification (no response).
    pub fn notify(&mut self, method: &str, params: Value) -> Result<(), ClientError> {
        self.send(&json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    /// Send a batch; results in call order.
    pub fn batch(&mut self, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, RpcError>>, ClientError> {
        let first = self.next_id;
        let reqs: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (m, p))| json!({ "jsonrpc": "2.0", "id": first + i as u64, "method": m, "params": p }))
            .collect();
        self.next_id += calls.len() as u64;
        self.send(&Value::Array(reqs))?;
        let v = loop {
            let v = self.recv()?;
            if v.is_array() {
                break v;
            }
        };
        let mut out: Vec<Option<Result<Value, RpcError>>> = vec![None; calls.len()];
        for r in v.as_array().into_iter().flatten() {
            if let Some(i) = r.get("id").and_then(Value::as_u64).and_then(|id| id.checked_sub(first))
                && let Some(slot) = out.get_mut(i as usize)
            {
                *slot = Some(match response_result(r.clone()) {
                    Ok(v) => Ok(v),
                    Err(ClientError::Rpc(e)) => Err(e),
                    Err(e) => Err(RpcError::new(codes::INTERNAL_ERROR, e.to_string())),
                });
            }
        }
        out.into_iter().map(|o| o.ok_or_else(|| ClientError::Protocol("a batch response is missing".into()))).collect()
    }

    /// The next notification (after [`Client::subscribe`]), waiting up to
    /// `timeout` (`None`: forever). `Ok(None)` on timeout.
    pub fn next_notification(&mut self, timeout: Option<Duration>) -> Result<Option<Notification>, ClientError> {
        let Some(rx) = &self.notes else {
            return Err(ClientError::Protocol("the notification receiver was taken".into()));
        };
        let r = match timeout {
            Some(t) => rx.recv_timeout(t),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match r {
            Ok(n) => Ok(Some(n)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => {
                Err(ClientError::Io(io::Error::new(io::ErrorKind::UnexpectedEof, "the daemon closed the connection")))
            }
        }
    }

    /// Take the notification channel (to read notifications on another
    /// thread while this one makes requests).
    pub fn take_notifications(&mut self) -> Option<Receiver<Notification>> {
        self.notes.take()
    }

    // --------------------------------------------------------- typed calls

    /// `entries.list(filter?, sort?)`.
    pub fn entries_list(
        &mut self,
        filter: Option<&ListFilter>,
        sort: Option<SortKey>,
    ) -> Result<Vec<EntryItem>, ClientError> {
        self.call_as("entries.list", json!({ "filter": filter, "sort": sort }))
    }

    /// `entry.get(id)`.
    pub fn entry_get(&mut self, id: &str) -> Result<EntryDetails, ClientError> {
        self.call_as("entry.get", json!({ "id": id }))
    }

    /// `entry.facts(id)`.
    pub fn entry_facts(&mut self, id: &str) -> Result<Vec<FactItem>, ClientError> {
        self.call_as("entry.facts", json!({ "id": id }))
    }

    /// `entry.backlinks(id)`.
    pub fn entry_backlinks(&mut self, id: &str) -> Result<Vec<String>, ClientError> {
        self.call_as("entry.backlinks", json!({ "id": id }))
    }

    /// `entry.render(id, profile?)`: body HTML.
    pub fn entry_render(&mut self, id: &str, profile: Option<&str>) -> Result<String, ClientError> {
        Ok(self.call_as::<Rendered>("entry.render", json!({ "id": id, "profile": profile }))?.html)
    }

    /// `entry.pdf(id, depth?, profile?)`.
    pub fn entry_pdf(&mut self, id: &str, depth: Option<u32>, profile: Option<&str>) -> Result<PdfItem, ClientError> {
        self.call_as("entry.pdf", json!({ "id": id, "depth": depth, "profile": profile }))
    }

    /// `entry.create(kind, skeleton?, fields, title?)`.
    pub fn entry_create(
        &mut self,
        kind: &str,
        skeleton: Option<&str>,
        fields: &[(&str, &str)],
        title: Option<&str>,
    ) -> Result<Created, ClientError> {
        let fields: Map<String, Value> = fields.iter().map(|(k, v)| (k.to_string(), json!(v))).collect();
        self.call_as("entry.create", json!({ "kind": kind, "skeleton": skeleton, "fields": fields, "title": title }))
    }

    /// `entry.set(id, field, value)` (value printed by the field's type).
    pub fn entry_set(&mut self, id: &str, field: &str, value: &str) -> Result<SetResult, ClientError> {
        self.call_as("entry.set", json!({ "id": id, "field": field, "value": value }))
    }

    /// `entry.set(id, field, value, expr: true)` (value is a typst expression).
    pub fn entry_set_expr(&mut self, id: &str, field: &str, expr: &str) -> Result<SetResult, ClientError> {
        self.call_as("entry.set", json!({ "id": id, "field": field, "value": expr, "expr": true }))
    }

    /// `entry.diagnostics(id?)`.
    pub fn entry_diagnostics(&mut self, id: Option<&str>) -> Result<Vec<DiagnosticItem>, ClientError> {
        self.call_as("entry.diagnostics", json!({ "id": id }))
    }

    /// `entry.source.set(id, text)`: overlay an unsaved buffer; returns the
    /// entry's diagnostics after re-elaboration.
    pub fn source_set(&mut self, id: &str, text: &str) -> Result<SourceResult, ClientError> {
        self.call_as("entry.source.set", json!({ "id": id, "text": text }))
    }

    /// `entry.source.clear(id)`: back to the file on disk.
    pub fn source_clear(&mut self, id: &str) -> Result<SourceResult, ClientError> {
        self.call_as("entry.source.clear", json!({ "id": id }))
    }

    /// `link.resolve(text, from?)`.
    pub fn link_resolve(&mut self, text: &str, from: Option<&str>) -> Result<LinkTarget, ClientError> {
        self.call_as("link.resolve", json!({ "text": text, "from": from }))
    }

    /// `kinds.list()`.
    pub fn kinds_list(&mut self) -> Result<Vec<KindItem>, ClientError> {
        self.call_as("kinds.list", json!({}))
    }

    /// `query.run(program)`: rows keyed by column; entry references are
    /// `{"id", "title"}` objects.
    pub fn query_run(&mut self, program: &str) -> Result<Vec<Map<String, Value>>, ClientError> {
        self.call_as("query.run", json!({ "program": program }))
    }

    /// `query.run(program, shape?, profile?)` with a shape
    /// (`{"column": "entry-ref" | "string" | ...}`) and a profile.
    pub fn query_run_with(
        &mut self,
        program: &str,
        shape: Option<&Value>,
        profile: Option<&str>,
    ) -> Result<Vec<Map<String, Value>>, ClientError> {
        self.call_as("query.run", json!({ "program": program, "shape": shape, "profile": profile }))
    }

    /// `capture.refresh(source?)`.
    pub fn capture_refresh(&mut self, source: Option<&str>) -> Result<Vec<RefreshItem>, ClientError> {
        self.call_as("capture.refresh", json!({ "source": source }))
    }

    /// `watch.subscribe()`: notifications then arrive through
    /// [`Client::next_notification`].
    pub fn subscribe(&mut self) -> Result<Subscribed, ClientError> {
        self.call_as("watch.subscribe", json!({}))
    }

    /// `build.status()` (raw).
    pub fn build_status(&mut self) -> Result<Value, ClientError> {
        self.call("build.status", json!({}))
    }

    /// The daemon counters of `build.status()`.
    pub fn daemon_stats(&mut self) -> Result<DaemonStats, ClientError> {
        let v = self.build_status()?;
        serde_json::from_value(v["daemon"].clone()).map_err(|e| ClientError::Protocol(e.to_string()))
    }

    /// `build.run(profile?, pdf?)`.
    pub fn build_run(&mut self, profile: Option<&str>, pdf: bool) -> Result<BuildItem, ClientError> {
        self.call_as("build.run", json!({ "profile": profile, "pdf": pdf }))
    }

    /// `check.run(strict?)`.
    pub fn check_run(&mut self, strict: bool) -> Result<CheckItem, ClientError> {
        self.call_as("check.run", json!({ "strict": strict }))
    }

    /// `gc()`.
    pub fn gc(&mut self) -> Result<GcItem, ClientError> {
        self.call_as("gc", json!({}))
    }

    /// `render.fragments` (editor previews): `params` as documented in the
    /// README (`id` or `text`, `edits`, `color`, `scale`, `stream`, ...).
    /// Stream-mode SVGs arrive through [`Client::next_notification`].
    pub fn render_fragments(&mut self, params: Value) -> Result<Value, ClientError> {
        self.call("render.fragments", params)
    }

    /// `render.math`: one formula as an editor SVG.
    pub fn render_math(&mut self, src: &str, block: bool, color: Option<&str>) -> Result<Value, ClientError> {
        self.call("render.math", json!({ "src": src, "block": block, "color": color }))
    }
}

fn response_result(v: Value) -> Result<Value, ClientError> {
    if let Some(e) = v.get("error") {
        let e: RpcError = serde_json::from_value(e.clone()).map_err(|e| ClientError::Protocol(e.to_string()))?;
        return Err(ClientError::Rpc(e));
    }
    match v {
        Value::Object(mut o) => {
            o.remove("result").ok_or_else(|| ClientError::Protocol("response without result or error".into()))
        }
        _ => Err(ClientError::Protocol("response is not an object".into())),
    }
}
