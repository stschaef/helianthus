//! [`Backend`] over a running `helia daemon` (its Unix socket, JSON-RPC).
//!
//! The daemon owns the project; unsaved buffers are pushed with
//! `entry.source.set` / `entry.source.clear`. Full diagnostics come from
//! `check.run` (both passes over the current overlays), the quick ones from
//! `entry.diagnostics`. Files changed on disk need no forwarding: the
//! daemon watches them itself and notifies subscribers, which the server
//! polls through [`Backend::poll_changed`].

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::Severity;
use helia_daemon::{Client, ClientError, SocketState};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::backend::{BResult, Backend, Diag, EntryDetail, EntryRow, KindRow, LinkInfo};

pub struct DaemonBackend {
    client: Client,
    root: Utf8PathBuf,
    socket: Utf8PathBuf,
    /// The connection failed; the server reopens the backend.
    lost: bool,
}

#[derive(Deserialize)]
struct DiagItem {
    entry: Option<String>,
    code: String,
    severity: String,
    message: String,
    #[serde(default)]
    notes: Vec<String>,
    #[serde(default)]
    range: Option<[usize; 2]>,
}

#[derive(Deserialize)]
struct ListItem {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    mtime: Option<u64>,
}

fn err(e: ClientError) -> String {
    e.to_string()
}

impl DaemonBackend {
    /// Connect to the daemon of the project at `root` (at `socket`, or its
    /// default socket `<root>/.helia/daemon.sock`), if one is live.
    pub fn connect(root: &Utf8Path, socket: Option<&Utf8Path>) -> Option<DaemonBackend> {
        let socket = socket.map(Utf8Path::to_owned).unwrap_or_else(|| helia_daemon::default_socket(root));
        if helia_daemon::probe(&socket) != SocketState::Live {
            return None;
        }
        let mut client = Client::connect(&socket).ok()?;
        client.set_timeout(Some(Duration::from_secs(120)));
        // Rebuild notifications (files changed outside the editor).
        client.subscribe().ok()?;
        Some(DaemonBackend { client, root: root.to_owned(), socket, lost: false })
    }

    /// The socket this backend talks to.
    pub fn socket(&self) -> &Utf8Path {
        &self.socket
    }

    /// Note a failed connection, so the server stops using this backend.
    fn check<T>(&mut self, r: Result<T, ClientError>) -> Result<T, ClientError> {
        if let Err(ClientError::Io(_)) = &r {
            self.lost = true;
        }
        r
    }

    fn call<T: serde::de::DeserializeOwned>(&mut self, method: &str, params: Value) -> BResult<T> {
        let r = self.client.call(method, params);
        let v = self.check(r).map_err(err)?;
        serde_json::from_value(v).map_err(|e| format!("{method}: unexpected response: {e}"))
    }

    fn diags(items: Vec<DiagItem>) -> Vec<Diag> {
        items
            .into_iter()
            .map(|d| Diag {
                span: d.range.and_then(|[a, b]| d.entry.clone().map(|e| (e, a..b))),
                entry: d.entry,
                code: d.code,
                severity: match d.severity.as_str() {
                    "error" => Severity::Error,
                    "warning" => Severity::Warning,
                    _ => Severity::Info,
                },
                message: d.message,
                notes: d.notes,
            })
            .collect()
    }

    fn config(&self) -> BResult<helia_core::Config> {
        let text = std::fs::read_to_string(helia_core::naming::config_path(&self.root)).unwrap_or_default();
        helia_core::Config::parse(&text, &self.root).map_err(|d| d.message)
    }

    /// Source file of a base library entry: a project-local override, else
    /// the shipped base library.
    fn base_path(&self, id: &str) -> Option<Utf8PathBuf> {
        let name = id.strip_prefix("@base/")?;
        let local = self.root.join("base").join("entries").join(format!("{name}.hel"));
        if local.is_file() {
            return Some(local);
        }
        let cfg = self.config().ok()?;
        let p = helia_build::locate::shipped_base_dir(&cfg).join("entries").join(format!("{name}.hel"));
        p.is_file().then_some(p)
    }
}

impl Backend for DaemonBackend {
    fn name(&self) -> &'static str {
        "daemon"
    }

    fn structure(&mut self, method: &str, params: Value) -> BResult<Value> {
        self.call(method, params)
    }

    fn root(&self) -> &Utf8Path {
        &self.root
    }

    fn entries(&mut self) -> BResult<Vec<EntryRow>> {
        let items: Vec<ListItem> = self.call("entries.list", json!({ "filter": { "include_base": true } }))?;
        Ok(items
            .into_iter()
            .map(|i| EntryRow {
                path: match &i.path {
                    Some(p) => Some(self.root.join(p)),
                    None => self.base_path(&i.id),
                },
                id: i.id,
                title: i.title,
                kind: i.kind,
                tags: i.tags,
                mtime: i.mtime,
            })
            .collect())
    }

    fn entry(&mut self, id: &str) -> BResult<Option<EntryDetail>> {
        let r = self.client.call("entry.get", json!({ "id": id }));
        match self.check(r) {
            Ok(v) => serde_json::from_value(v).map(Some).map_err(|e| e.to_string()),
            Err(ClientError::Rpc(_)) => Ok(None),
            Err(e) => Err(err(e)),
        }
    }

    fn diagnostics(&mut self) -> BResult<Vec<Diag>> {
        #[derive(Deserialize)]
        struct Check {
            diagnostics: Vec<DiagItem>,
        }
        let c: Check = self.call("check.run", json!({ "strict": false }))?;
        Ok(Self::diags(c.diagnostics))
    }

    fn quick_diagnostics(&mut self) -> Option<BResult<Vec<Diag>>> {
        Some(self.call::<Vec<DiagItem>>("entry.diagnostics", json!({})).map(Self::diags))
    }

    fn link_resolve(&mut self, text: &str, from: Option<&str>) -> BResult<LinkInfo> {
        self.call("link.resolve", json!({ "text": text, "from": from }))
    }

    fn kinds(&mut self) -> BResult<Vec<KindRow>> {
        self.call("kinds.list", json!({}))
    }

    fn query_json(&mut self, program: &str) -> BResult<serde_json::Value> {
        self.call("query.run", json!({ "program": program }))
    }

    fn set_source(&mut self, id: &str, text: &str) -> BResult<()> {
        let r = self.client.call("entry.source.set", json!({ "id": id, "text": text }));
        self.check(r).map(|_| ()).map_err(err)
    }

    fn clear_source(&mut self, id: &str) -> BResult<()> {
        let r = self.client.call("entry.source.clear", json!({ "id": id }));
        self.check(r).map(|_| ()).map_err(err)
    }

    fn files_changed(&mut self, _paths: &[Utf8PathBuf]) -> BResult<()> {
        // The daemon watches the project itself.
        Ok(())
    }

    fn entry_roots(&mut self) -> BResult<Vec<Utf8PathBuf>> {
        Ok(self.config()?.entry_roots())
    }

    fn entry_path(&mut self, id: &str) -> BResult<Option<Utf8PathBuf>> {
        if let Some(p) = self.base_path(id) {
            return Ok(Some(p));
        }
        Ok(self.entries()?.into_iter().find(|e| e.id == id).and_then(|e| e.path))
    }

    fn poll_changed(&mut self) -> bool {
        let mut any = false;
        // `rebuilt`/`ready` follow file changes; `diagnostics` notifications
        // also follow our own overlay edits and are ignored.
        loop {
            match self.client.next_notification(Some(Duration::ZERO)) {
                Ok(Some(n)) => any |= n.method != helia_daemon::protocol::notifications::DIAGNOSTICS,
                Ok(None) => break,
                Err(e) => {
                    self.lost |= matches!(e, ClientError::Io(_));
                    break;
                }
            }
        }
        any
    }

    fn lost(&self) -> bool {
        self.lost
    }
}
