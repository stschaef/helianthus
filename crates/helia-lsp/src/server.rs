//! The LSP server: message loop, document store and feature handlers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Severity, codes};
use lsp_server::{Connection, ErrorCode, Message, Notification, Request, RequestId, Response, ResponseError};
use lsp_types as lt;
use lsp_types::Url;
use serde_json::{Value, json};
use typst_syntax::SyntaxNode;

use crate::Options;
use crate::backend::{Backend, Diag, FieldRow, InProcessBackend, valid_new_id};
use crate::complete::{self, Shared, Snapshot, View, Want};
use crate::syntax::{self, CCtx, Hit, Via};
use crate::text::{LineIndex, apply_change};

mod structure;

/// The command behind the "Create entry" code action.
pub const CMD_CREATE_ENTRY: &str = "helia.createEntry";

type Res = Result<Value, ResponseError>;

/// Idle time before the full (second pass) diagnostics run.
const IDLE_MS: u64 = 150;

/// How often an idle server asks the backend whether the project changed.
const POLL_MS: u64 = 500;

/// How long after an edit the server waits for the next message before
/// publishing diagnostics: a completion or hover follows an edit at once,
/// and should not queue behind them.
const SETTLE_MS: u64 = 25;

fn fail(message: impl Into<String>) -> ResponseError {
    ResponseError { code: ErrorCode::RequestFailed as i32, message: message.into(), data: None }
}

fn invalid(e: impl std::fmt::Display) -> ResponseError {
    ResponseError { code: ErrorCode::InvalidParams as i32, message: e.to_string(), data: None }
}

struct Doc {
    text: String,
    version: i32,
    index: LineIndex,
    tree: SyntaxNode,
    path: Option<Utf8PathBuf>,
    id: Option<String>,
    /// Text at the last full diagnostics run, and the diagnostics only
    /// that run produced (second pass), for the quick publishes.
    slow: Option<(String, Vec<Diag>)>,
}

impl Doc {
    fn new(text: String, version: i32, path: Option<Utf8PathBuf>) -> Self {
        let index = LineIndex::new(&text);
        let tree = syntax::parse(&text);
        Doc { text, version, index, tree, path, id: None, slow: None }
    }
    fn refresh(&mut self) {
        self.index = LineIndex::new(&self.text);
        self.tree = syntax::parse(&self.text);
    }
    fn offset(&self, p: lt::Position) -> usize {
        self.index.offset(&self.text, p)
    }
    fn range(&self, r: std::ops::Range<usize>) -> lt::Range {
        self.index.range(&self.text, r)
    }
}

/// Where a reference points.
enum Resolved {
    /// A label of the current document.
    LocalLabel(std::ops::Range<usize>),
    /// An entry, optionally a label in it.
    Entry { id: String, label: Option<String> },
}

pub(crate) struct Server<'a> {
    conn: &'a Connection,
    /// Messages from the client, by way of the router (which answers most
    /// completions itself).
    inbox: Receiver<Message>,
    shared: Arc<Shared>,
    opts: Options,
    backend: Option<Box<dyn Backend>>,
    backend_tried: bool,
    /// When a lost backend was last reopened.
    reopened: Option<Instant>,
    docs: HashMap<Url, Doc>,
    /// Diagnostics need republishing once the queue is drained.
    dirty: bool,
    /// What completion needs from the project.
    snapshot: Option<Snapshot>,
    /// The project changed since `snapshot` was built. It is rebuilt when
    /// the editor is idle, and serves meanwhile: a daemon reports a change
    /// after every keystroke, and completion must not wait for a rebuild.
    snapshot_stale: bool,
    /// Documents edited since the backend last saw their text. Passing an
    /// edit on recompiles the entry, so it waits until something needs it:
    /// completion does not, and so never queues behind it.
    unsent: HashSet<Url>,
    /// Full diagnostics are due once the editor is idle.
    need_full: bool,
    show_document: bool,
    /// The client applies workspace edits with create/delete file operations.
    workspace_edit_ops: bool,
    next_request: i32,
}

pub(crate) fn capabilities() -> lt::ServerCapabilities {
    lt::ServerCapabilities {
        position_encoding: Some(lt::PositionEncodingKind::UTF16),
        text_document_sync: Some(lt::TextDocumentSyncCapability::Options(lt::TextDocumentSyncOptions {
            open_close: Some(true),
            change: Some(lt::TextDocumentSyncKind::INCREMENTAL),
            save: Some(lt::TextDocumentSyncSaveOptions::Supported(true)),
            ..Default::default()
        })),
        hover_provider: Some(lt::HoverProviderCapability::Simple(true)),
        definition_provider: Some(lt::OneOf::Left(true)),
        completion_provider: Some(lt::CompletionOptions {
            trigger_characters: Some(["@", "\"", "(", ",", ":"].iter().map(|s| s.to_string()).collect()),
            ..Default::default()
        }),
        document_symbol_provider: Some(lt::OneOf::Left(true)),
        document_formatting_provider: Some(lt::OneOf::Left(true)),
        document_range_formatting_provider: Some(lt::OneOf::Left(true)),
        code_action_provider: Some(lt::CodeActionProviderCapability::Options(lt::CodeActionOptions {
            code_action_kinds: Some(vec![
                lt::CodeActionKind::QUICKFIX,
                lt::CodeActionKind::REFACTOR_REWRITE,
                lt::CodeActionKind::REFACTOR,
                lt::CodeActionKind::REFACTOR_EXTRACT,
                lt::CodeActionKind::REFACTOR_INLINE,
            ]),
            ..Default::default()
        })),
        execute_command_provider: Some(lt::ExecuteCommandOptions {
            commands: std::iter::once(CMD_CREATE_ENTRY)
                .chain(structure::COMMANDS.iter().copied())
                .map(str::to_string)
                .collect(),
            ..Default::default()
        }),
        rename_provider: Some(lt::OneOf::Right(lt::RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })),
        ..Default::default()
    }
}

fn url_path(u: &Url) -> Option<Utf8PathBuf> {
    u.to_file_path().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok())
}

fn path_url(p: &Utf8Path) -> Option<Url> {
    Url::from_file_path(p).ok()
}

impl<'a> Server<'a> {
    pub(crate) fn new(
        conn: &'a Connection,
        inbox: Receiver<Message>,
        shared: Arc<Shared>,
        opts: Options,
        init: &lt::InitializeParams,
    ) -> Self {
        let show_document =
            init.capabilities.window.as_ref().and_then(|w| w.show_document.as_ref()).is_some_and(|s| s.support);
        let workspace_edit_ops =
            init.capabilities.workspace.as_ref().and_then(|w| w.workspace_edit.as_ref()).is_some_and(|e| {
                e.document_changes == Some(true)
                    && e.resource_operations.as_ref().is_some_and(|r| {
                        r.contains(&lt::ResourceOperationKind::Create) && r.contains(&lt::ResourceOperationKind::Delete)
                    })
            });
        let mut s = Server {
            conn,
            inbox,
            shared,
            opts,
            backend: None,
            backend_tried: false,
            reopened: None,
            docs: HashMap::new(),
            dirty: false,
            snapshot: None,
            snapshot_stale: false,
            unsent: HashSet::new(),
            need_full: false,
            show_document,
            workspace_edit_ops,
            next_request: 0,
        };
        #[allow(deprecated)]
        let hint = s
            .opts
            .root
            .clone()
            .or_else(|| init.workspace_folders.as_ref().and_then(|f| f.first()).and_then(|f| url_path(&f.uri)))
            .or_else(|| init.root_uri.as_ref().and_then(url_path));
        if let Some(h) = hint {
            s.ensure_backend(&h);
        }
        let dynamic = init
            .capabilities
            .workspace
            .as_ref()
            .and_then(|w| w.did_change_watched_files.as_ref())
            .and_then(|d| d.dynamic_registration)
            .unwrap_or(false);
        if dynamic {
            let opts = lt::DidChangeWatchedFilesRegistrationOptions {
                watchers: vec![
                    lt::FileSystemWatcher { glob_pattern: lt::GlobPattern::String("**/*.hel".into()), kind: None },
                    // Encrypted entries (helia-crypt).
                    lt::FileSystemWatcher { glob_pattern: lt::GlobPattern::String("**/*.hel.age".into()), kind: None },
                    // Entries not yet renamed by `helia migrate-ext`.
                    lt::FileSystemWatcher { glob_pattern: lt::GlobPattern::String("**/*.fx".into()), kind: None },
                    lt::FileSystemWatcher { glob_pattern: lt::GlobPattern::String("**/*.fx.age".into()), kind: None },
                ],
            };
            let reg = lt::Registration {
                id: "helia-watch".into(),
                method: "workspace/didChangeWatchedFiles".into(),
                register_options: serde_json::to_value(opts).ok(),
            };
            s.request("client/registerCapability", lt::RegistrationParams { registrations: vec![reg] });
        }
        s
    }

    // ------------------------------------------------------------ plumbing

    fn send(&self, m: Message) {
        let _ = self.conn.sender.send(m);
    }

    fn notify(&self, method: &str, params: impl serde::Serialize) {
        self.send(Notification::new(method.to_string(), params).into());
    }

    fn request(&mut self, method: &str, params: impl serde::Serialize) {
        self.next_request += 1;
        let id = RequestId::from(format!("helia-{}", self.next_request));
        self.send(Request::new(id, method.to_string(), params).into());
    }

    fn log(&self, typ: lt::MessageType, message: String) {
        self.notify("window/logMessage", lt::LogMessageParams { typ, message });
    }

    /// Open a backend for the project containing `hint` (once).
    fn ensure_backend(&mut self, hint: &Utf8Path) {
        if self.backend.is_some() || self.backend_tried {
            return;
        }
        let start = if hint.is_file() { hint.parent().unwrap_or(hint).to_owned() } else { hint.to_owned() };
        let Some(root) = helia_build::locate::discover_root(&start) else { return };
        self.backend_tried = true;
        match crate::open_backend(&root, &self.opts) {
            Ok(b) => {
                self.log(lt::MessageType::INFO, format!("helia-lsp: project {root} ({} backend)", b.name()));
                self.backend = Some(b);
            }
            Err(e) => self.log(lt::MessageType::ERROR, format!("helia-lsp: cannot open project {root}: {e}")),
        }
    }

    /// Reopen a backend that lost its daemon connection (the daemon exited
    /// or dropped it): a live daemon again, else in-process. The open
    /// buffers are pushed to the new backend.
    fn reopen_lost_backend(&mut self) {
        if self.reopened.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let Some(root) = self.backend.as_ref().filter(|b| b.lost()).map(|b| b.root().to_owned()) else { return };
        self.log(lt::MessageType::WARNING, "helia-lsp: the daemon connection closed; reopening the project".into());
        self.reopened = Some(Instant::now());
        self.backend = None;
        self.backend_tried = false;
        self.ensure_backend(&root);
        let urls: Vec<Url> = self.docs.keys().cloned().collect();
        for u in &urls {
            self.attach(u);
        }
        self.unsent.clear();
        self.dirty = true;
        self.mark_snapshot_stale();
    }

    pub(crate) fn main_loop(&mut self) -> Result<(), Box<dyn Error + Send + Sync>> {
        loop {
            self.reopen_lost_backend();
            let mut next = None;
            if self.dirty && self.inbox.is_empty() {
                match self.inbox.recv_timeout(Duration::from_millis(SETTLE_MS)) {
                    Ok(m) => next = Some(m),
                    Err(RecvTimeoutError::Timeout) => {
                        self.dirty = false;
                        if self.publish_quick() {
                            self.need_full = true;
                        } else {
                            self.publish_full();
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            }
            let msg = if let Some(m) = next {
                m
            } else if self.need_full && !self.dirty {
                // Full diagnostics once the editor has been idle a moment.
                match self.inbox.recv_timeout(Duration::from_millis(IDLE_MS)) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => {
                        self.need_full = false;
                        self.publish_full();
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            } else {
                match self.inbox.recv_timeout(Duration::from_millis(POLL_MS)) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => {
                        if self.backend.as_mut().is_some_and(|b| b.poll_changed()) {
                            self.dirty = true;
                            self.mark_snapshot_stale();
                        }
                        // Ready before the next completion asks.
                        if (self.snapshot.is_none() || self.snapshot_stale) && self.backend.is_some() {
                            self.snapshot_stale = false;
                            self.snapshot = None;
                            self.snapshot();
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                }
            };
            match msg {
                Message::Request(req) => {
                    if req.method == "shutdown" {
                        self.send(Response::new_ok(req.id, ()).into());
                        // The router passes `exit` on and stops.
                        let _ = self.inbox.recv_timeout(Duration::from_secs(30));
                        return Ok(());
                    }
                    let id = req.id.clone();
                    let resp = match self.handle_request(req) {
                        Ok(v) => Response { id, result: Some(v), error: None },
                        Err(e) => Response { id, result: None, error: Some(e) },
                    };
                    self.send(resp.into());
                }
                Message::Notification(n) => {
                    if n.method == "exit" {
                        return Ok(());
                    }
                    self.handle_notification(n);
                }
                Message::Response(_) => {}
            }
        }
    }

    fn handle_request(&mut self, req: Request) -> Res {
        fn p<T: serde::de::DeserializeOwned>(v: Value) -> Result<T, ResponseError> {
            serde_json::from_value(v).map_err(invalid)
        }
        if req.method != "textDocument/completion" {
            self.send_edits();
        }
        match req.method.as_str() {
            "textDocument/hover" => self.hover(p(req.params)?),
            "textDocument/definition" => self.definition(p(req.params)?),
            "textDocument/completion" => self.completion(p(req.params)?),
            "textDocument/documentSymbol" => self.document_symbols(p(req.params)?),
            "textDocument/formatting" => {
                let q: lt::DocumentFormattingParams = p(req.params)?;
                self.formatting(&q.text_document.uri, None)
            }
            "textDocument/rangeFormatting" => {
                let q: lt::DocumentRangeFormattingParams = p(req.params)?;
                self.formatting(&q.text_document.uri, Some(q.range))
            }
            "textDocument/codeAction" => self.code_actions(p(req.params)?),
            "workspace/executeCommand" => self.execute_command(p(req.params)?),
            "textDocument/prepareRename" => {
                let q: lt::TextDocumentPositionParams = p(req.params)?;
                Err(self.refuse_rename(&q))
            }
            "textDocument/rename" => {
                let q: lt::RenameParams = p(req.params)?;
                Err(self.refuse_rename(&q.text_document_position))
            }
            m => Err(ResponseError {
                code: ErrorCode::MethodNotFound as i32,
                message: format!("helia-lsp: unsupported method {m}"),
                data: None,
            }),
        }
    }

    fn handle_notification(&mut self, n: Notification) {
        fn p<T: serde::de::DeserializeOwned>(v: Value) -> Option<T> {
            serde_json::from_value(v).ok()
        }
        match n.method.as_str() {
            "textDocument/didOpen" => {
                if let Some(q) = p::<lt::DidOpenTextDocumentParams>(n.params) {
                    self.did_open(q);
                }
            }
            "textDocument/didChange" => {
                if let Some(q) = p::<lt::DidChangeTextDocumentParams>(n.params) {
                    self.did_change(q);
                }
            }
            "textDocument/didSave" => {
                if let Some(q) = p::<lt::DidSaveTextDocumentParams>(n.params) {
                    self.did_save(q);
                }
            }
            "textDocument/didClose" => {
                if let Some(q) = p::<lt::DidCloseTextDocumentParams>(n.params) {
                    self.did_close(q);
                }
            }
            "workspace/didChangeWatchedFiles" => {
                if let Some(q) = p::<lt::DidChangeWatchedFilesParams>(n.params) {
                    self.did_change_watched(q);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ documents

    /// Find (or make known) the entry of a document and push its buffer.
    fn attach(&mut self, url: &Url) {
        let Some(doc) = self.docs.get(url) else { return };
        let Some(path) = doc.path.clone() else { return };
        self.ensure_backend(&path);
        let Some(b) = self.backend.as_mut() else { return };
        let mut id = b.entry_for_path(&path).ok().flatten();
        if id.is_none()
            && (helia_core::naming::is_entry_path(&path)
                || path.as_str().ends_with(".hel.age")
                || path.as_str().ends_with(".fx.age"))
            && path.exists()
        {
            let _ = b.files_changed(std::slice::from_ref(&path));
            id = b.entry_for_path(&path).ok().flatten();
        }
        if let Some(doc) = self.docs.get_mut(url) {
            if let Some(id) = &id {
                let _ = b.set_source(id, &doc.text);
            }
            doc.id = id;
        }
    }

    fn did_open(&mut self, q: lt::DidOpenTextDocumentParams) {
        let url = q.text_document.uri;
        let doc = Doc::new(q.text_document.text, q.text_document.version, url_path(&url));
        self.docs.insert(url.clone(), doc);
        self.attach(&url);
        self.dirty = true;
    }

    fn did_change(&mut self, q: lt::DidChangeTextDocumentParams) {
        let url = q.text_document.uri;
        let Some(doc) = self.docs.get_mut(&url) else { return };
        for c in q.content_changes {
            apply_change(&mut doc.text, c.range, &c.text);
        }
        doc.version = q.text_document.version;
        doc.refresh();
        self.unsent.insert(url);
        self.dirty = true;
    }

    fn did_save(&mut self, q: lt::DidSaveTextDocumentParams) {
        let url = q.text_document.uri;
        let Some(doc) = self.docs.get_mut(&url) else { return };
        if let Some(t) = q.text {
            doc.text = t;
            doc.refresh();
        }
        let (Some(path), id) = (doc.path.clone(), doc.id.clone()) else { return };
        self.unsent.remove(&url);
        if let Some(b) = self.backend.as_mut() {
            let _ = b.files_changed(std::slice::from_ref(&path));
        }
        if id.is_none() {
            self.attach(&url);
        } else if let (Some(b), Some(id), Some(doc)) = (self.backend.as_mut(), id, self.docs.get(&url)) {
            let _ = b.set_source(&id, &doc.text);
        }
        self.dirty = true;
        self.mark_snapshot_stale();
    }

    fn did_close(&mut self, q: lt::DidCloseTextDocumentParams) {
        let url = q.text_document.uri;
        self.unsent.remove(&url);
        if let Some(doc) = self.docs.remove(&url) {
            if let (Some(id), Some(b)) = (&doc.id, self.backend.as_mut()) {
                let _ = b.clear_source(id);
            }
            self.notify(
                "textDocument/publishDiagnostics",
                lt::PublishDiagnosticsParams { uri: url, diagnostics: vec![], version: None },
            );
        }
        self.dirty = true;
    }

    fn did_change_watched(&mut self, q: lt::DidChangeWatchedFilesParams) {
        let paths: Vec<Utf8PathBuf> = q.changes.iter().filter_map(|c| url_path(&c.uri)).collect();
        if paths.is_empty() {
            return;
        }
        if let Some(p) = paths.first() {
            self.ensure_backend(&p.clone());
        }
        let Some(b) = self.backend.as_mut() else { return };
        let _ = b.files_changed(&paths);
        // Open buffers stay authoritative over the disk.
        for doc in self.docs.values() {
            if let (Some(id), Some(p)) = (&doc.id, &doc.path)
                && paths.contains(p)
            {
                let _ = b.set_source(id, &doc.text);
            }
        }
        let unattached: Vec<Url> = self.docs.iter().filter(|(_, d)| d.id.is_none()).map(|(u, _)| u.clone()).collect();
        for u in unattached {
            self.attach(&u);
        }
        self.dirty = true;
        self.mark_snapshot_stale();
    }

    // ------------------------------------------------------------ diagnostics

    /// Publish the cheap diagnostics right after an edit: the backend's
    /// first-pass diagnostics, the link and label checks of the open
    /// buffers (done here, syntactically, against the backend's entries),
    /// and the second-pass diagnostics of the last full run moved along
    /// with the edit. Returns `false` when the backend has no cheap variant.
    /// Pass the edits held back in `unsent` on to the backend.
    fn send_edits(&mut self) {
        for url in std::mem::take(&mut self.unsent) {
            if let (Some(doc), Some(b)) = (self.docs.get(&url), self.backend.as_mut())
                && let Some(id) = &doc.id
            {
                let _ = b.set_source(id, &doc.text);
            }
        }
    }

    fn publish_quick(&mut self) -> bool {
        self.send_edits();
        let Some(b) = self.backend.as_mut() else { return false };
        let quick = match b.quick_diagnostics() {
            None => return false,
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                self.log(lt::MessageType::ERROR, format!("helia-lsp: diagnostics: {e}"));
                return true;
            }
        };
        let by_entry = group(&quick);
        let urls: Vec<Url> = self.docs.keys().cloned().collect();
        for url in urls {
            let Some(doc) = self.docs.get(&url) else { continue };
            let Some(id) = doc.id.clone() else { continue };
            // Link checks are redone below on the buffer (a daemon may report stale ones).
            let mut list: Vec<Diag> = by_entry
                .get(id.as_str())
                .map(|v| v.iter().filter(|d| !is_link_code(&d.code)).map(|d| (*d).clone()).collect())
                .unwrap_or_default();
            if let Some((old, slow)) = &doc.slow {
                list.extend(shift_diags(slow, &id, old, &doc.text).into_iter().filter(|d| !is_link_code(&d.code)));
            }
            let refs = syntax::link_refs(&doc.tree);
            let labels: Vec<String> = syntax::labels(&doc.tree).into_iter().map(|(n, _)| n).collect();
            list.extend(self.link_diags(&id, refs, &labels));
            let doc = &self.docs[&url];
            let mut seen = Vec::new();
            let diagnostics: Vec<lt::Diagnostic> = list
                .iter()
                .filter(|d| {
                    let k = (d.code.clone(), d.message.clone(), d.span.clone());
                    let fresh = !seen.contains(&k);
                    seen.push(k);
                    fresh
                })
                .map(|d| to_lsp_diag(doc, &id, d))
                .collect();
            self.notify(
                "textDocument/publishDiagnostics",
                lt::PublishDiagnosticsParams { uri: url.clone(), diagnostics, version: Some(doc.version) },
            );
        }
        true
    }

    /// Link and label diagnostics of literal references, worded as the
    /// compiler words them.
    fn link_diags(&mut self, id: &str, refs: Vec<syntax::LinkRef>, labels: &[String]) -> Vec<Diag> {
        let types = self.link_types();
        let refs: Vec<syntax::LinkRef> = refs
            .into_iter()
            .filter(|r| r.via != Via::Link || crate::links::typed(&types, &r.target).is_none())
            .collect();
        let Some(b) = self.backend.as_mut() else { return vec![] };
        let mut out = Vec::new();
        let diag = |code: &str, message: String, r: std::ops::Range<usize>| Diag {
            entry: Some(id.to_string()),
            code: code.to_string(),
            severity: Severity::Error,
            message,
            notes: vec![],
            span: Some((id.to_string(), r)),
        };
        for r in refs {
            let (target, label) = match (r.via, r.target.split_once(':')) {
                (Via::At, None) if labels.contains(&r.target) => continue,
                (Via::At | Via::Link, Some((i, l))) => {
                    if i.is_empty() || l.is_empty() {
                        continue;
                    }
                    (i.to_string(), Some(l.to_string()))
                }
                _ => (r.target.clone(), None),
            };
            if target == id {
                if let Some(l) = label
                    && !labels.contains(&l)
                {
                    out.push(diag(codes::E_UNRESOLVED_LABEL, format!("no label <{l}> in this entry"), r.range));
                }
                continue;
            }
            let text = match &label {
                Some(l) => format!("{target}:{l}"),
                None => target.clone(),
            };
            let Ok(info) = b.link_resolve(&text, Some(id)) else { continue };
            if !info.exists {
                out.push(diag(codes::E_DANGLING_LINK, format!("link to unknown entry `{target}`"), r.range));
            } else if let Some(l) = label
                && !info.label_exists
            {
                out.push(diag(codes::E_UNRESOLVED_LABEL, format!("entry `{target}` has no label <{l}>"), r.range));
            }
        }
        out
    }

    /// Publish the full diagnostics (both passes) and remember which of
    /// them only the full run produces.
    fn publish_full(&mut self) {
        self.send_edits();
        let Some(b) = self.backend.as_mut() else { return };
        let all = match b.diagnostics() {
            Ok(d) => d,
            Err(e) => {
                self.log(lt::MessageType::ERROR, format!("helia-lsp: diagnostics: {e}"));
                return;
            }
        };
        let quick = b.quick_diagnostics().and_then(Result::ok).unwrap_or_default();
        let by_entry = group(&all);
        let quick_by_entry = group(&quick);
        for (url, doc) in self.docs.iter_mut() {
            let Some(id) = &doc.id else { continue };
            let full: Vec<&Diag> = by_entry.get(id.as_str()).cloned().unwrap_or_default();
            let q: Vec<&Diag> = quick_by_entry.get(id.as_str()).cloned().unwrap_or_default();
            let slow: Vec<Diag> = full
                .iter()
                .filter(|d| !q.iter().any(|x| x.code == d.code && x.message == d.message && x.span == d.span))
                .map(|d| (*d).clone())
                .collect();
            doc.slow = Some((doc.text.clone(), slow));
            let diagnostics: Vec<lt::Diagnostic> = full.iter().map(|d| to_lsp_diag(doc, id, d)).collect();
            let _ = self.conn.sender.send(
                Notification::new(
                    "textDocument/publishDiagnostics".into(),
                    lt::PublishDiagnosticsParams { uri: url.clone(), diagnostics, version: Some(doc.version) },
                )
                .into(),
            );
        }
    }

    // ------------------------------------------------------------ helpers

    fn doc(&self, url: &Url) -> Result<&Doc, ResponseError> {
        self.docs.get(url).ok_or_else(|| fail(format!("document {url} is not open")))
    }

    /// Current source of an entry: an open buffer, else the backend's.
    fn entry_text(&mut self, id: &str) -> Option<String> {
        if let Some(d) = self.docs.values().find(|d| d.id.as_deref() == Some(id)) {
            return Some(d.text.clone());
        }
        self.backend.as_mut()?.entry(id).ok().flatten().and_then(|e| e.source)
    }

    fn resolve(&self, doc: &Doc, target: &str, via: Via) -> Resolved {
        if matches!(via, Via::Import | Via::Include | Via::Cite) {
            return Resolved::Entry { id: target.to_string(), label: None };
        }
        if via == Via::At
            && !target.contains(':')
            && let Some((_, r)) = syntax::labels(&doc.tree).into_iter().find(|(n, _)| n == target)
        {
            return Resolved::LocalLabel(r);
        }
        match target.split_once(':') {
            Some((i, l)) => {
                let id = if i.is_empty() { doc.id.clone().unwrap_or_default() } else { i.to_string() };
                Resolved::Entry { id, label: Some(l.to_string()) }
            }
            None => Resolved::Entry { id: target.to_string(), label: None },
        }
    }

    /// Fields of the kind applied to a document, inherited fields included
    /// (a child kind's field overrides its parent's).
    fn kind_fields(&mut self, url: &Url) -> Vec<FieldRow> {
        let Some(doc) = self.docs.get(url) else { return vec![] };
        let shown = syntax::shown_names(&doc.tree);
        let id = doc.id.clone();
        let Some(b) = self.backend.as_mut() else { return vec![] };
        let Ok(kinds) = b.kinds() else { return vec![] };
        let mut kind = id.and_then(|id| b.entry(&id).ok().flatten()).map(|e| e.kind).unwrap_or_default();
        if (kind.is_empty() || kind == "note")
            && let Some(s) = shown.iter().find(|s| kinds.iter().any(|k| &k.name == *s))
        {
            kind = s.clone();
        }
        if kind.is_empty() {
            kind = "note".into();
        }
        let mut chain = Vec::new();
        let mut cur = Some(kind);
        while let Some(k) = cur.take() {
            if chain.iter().any(|c: &&crate::backend::KindRow| c.name == k) {
                break;
            }
            if let Some(row) = kinds.iter().find(|r| r.name == k) {
                chain.push(row);
                cur = row.extends.clone();
            }
        }
        let mut out: Vec<FieldRow> = Vec::new();
        for row in chain {
            for f in &row.fields {
                if !out.iter().any(|o| o.name == f.name) {
                    out.push(f.clone());
                }
            }
        }
        out
    }

    // ------------------------------------------------------------ hover

    fn hover(&mut self, q: lt::HoverParams) -> Res {
        let url = q.text_document_position_params.text_document.uri;
        let doc = self.doc(&url)?;
        let off = doc.offset(q.text_document_position_params.position);
        let Some(hit) = syntax::hit_at(&doc.tree, off) else { return Ok(Value::Null) };
        let (md, range) = match hit {
            Hit::Entry { target, range, via } => {
                let r = doc.range(range);
                if let Some(md) = self.typed_hover(&url, &target, via) {
                    return Ok(json!(lt::Hover {
                        contents: lt::HoverContents::Markup(lt::MarkupContent {
                            kind: lt::MarkupKind::Markdown,
                            value: md
                        }),
                        range: Some(r),
                    }));
                }
                if via == Via::Url {
                    return Ok(Value::Null);
                }
                let doc = self.doc(&url)?;
                let md = match self.resolve(doc, &target, via) {
                    Resolved::LocalLabel(_) => format!("label `<{target}>` in this entry"),
                    Resolved::Entry { id, label } => self.entry_hover(&id, label.as_deref(), doc.id.clone()),
                };
                (md, r)
            }
            Hit::MetaField { field, name_range, .. } => {
                let r = doc.range(name_range);
                let fields = self.kind_fields(&url);
                match fields.iter().find(|f| f.name == field) {
                    Some(f) => (field_doc(f), r),
                    None => (format!("`{field}`: not a field of this entry's kind (stored as ad hoc `meta` fact)"), r),
                }
            }
            Hit::Ident { name, range } => {
                let r = doc.range(range);
                match self.ident_def(&url, &name) {
                    Some((def, from)) => {
                        let mut md = format!("```typst\nlet {}\n```", def.signature);
                        if let Some(d) = &def.doc {
                            md.push_str("\n\n");
                            md.push_str(d);
                        }
                        if let Some(from) = from {
                            md.push_str(&format!("\n\nfrom `{from}`"));
                        }
                        (md, r)
                    }
                    None => return Ok(Value::Null),
                }
            }
            Hit::LabelDef { .. } => return Ok(Value::Null),
        };
        Ok(json!(lt::Hover {
            contents: lt::HoverContents::Markup(lt::MarkupContent { kind: lt::MarkupKind::Markdown, value: md }),
            range: Some(range),
        }))
    }

    fn entry_hover(&mut self, id: &str, label: Option<&str>, from: Option<String>) -> String {
        let Some(b) = self.backend.as_mut() else { return format!("`{id}`") };
        let text = match label {
            Some(l) => format!("{id}:{l}"),
            None => id.to_string(),
        };
        let Ok(info) = b.link_resolve(&text, from.as_deref()) else { return format!("`{id}`") };
        if !info.exists {
            return format!("**No entry `{id}`**\n\nUse the code action *Create entry {id}* to create it.");
        }
        let detail = b.entry(id).ok().flatten();
        let title = info.title.clone().filter(|t| !t.is_empty()).unwrap_or_else(|| "(untitled)".into());
        let kind = info.kind.clone().unwrap_or_else(|| "note".into());
        let mut md = format!("**{title}**\n\n`{id}` · {kind}");
        if let Some(d) = &detail
            && !d.visibility.is_empty()
        {
            md.push_str(&format!(" · {}", d.visibility));
        }
        if let Some(l) = label {
            if info.label_exists {
                md.push_str(&format!("\n\nlabel `<{l}>`"));
            } else {
                md.push_str(&format!("\n\n**no label `<{l}>` in `{id}`**"));
            }
        }
        if let Some(d) = &detail {
            let rows: Vec<String> = d
                .meta
                .iter()
                .filter(|(k, _)| !matches!(k.as_str(), "title" | "visibility"))
                .map(|(k, v)| format!("- `{k}`: {}", summarize(v)))
                .collect();
            if !rows.is_empty() {
                md.push_str("\n\n");
                md.push_str(&rows.join("\n"));
            }
        }
        if let Some(p) = detail.as_ref().and_then(|d| d.path.clone()).or(info.path.clone()) {
            md.push_str(&format!("\n\n`{p}`"));
        }
        md
    }

    /// The `let` defining `name` for a document: a local top-level one, or
    /// one imported from another entry (with that entry's ID).
    fn ident_def(&mut self, url: &Url, name: &str) -> Option<(syntax::LetDef, Option<String>)> {
        let (local, imports) = {
            let doc = self.docs.get(url)?;
            (syntax::top_lets(&doc.tree), syntax::imports(&doc.tree))
        };
        if let Some(d) = local.into_iter().find(|d| d.name == name) {
            return Some((d, None));
        }
        let mut candidates: Vec<(String, String)> = imports
            .iter()
            .flat_map(|i| i.items.iter().filter(|it| it.0 == name).map(|it| (i.target.clone(), it.1.clone())))
            .collect();
        candidates.extend(imports.iter().filter(|i| i.star).map(|i| (i.target.clone(), name.to_string())));
        candidates.into_iter().find_map(|(target, orig)| self.exported_def(&target, &orig, 0))
    }

    /// The `let` that entry `target` exports as `name`: its own, or one it
    /// passes on with `#export` (followed a few levels deep).
    fn exported_def(&mut self, target: &str, name: &str, depth: usize) -> Option<(syntax::LetDef, Option<String>)> {
        let src = self.entry_text(target)?;
        let tree = syntax::parse(&src);
        if let Some(d) = syntax::top_lets(&tree).into_iter().find(|d| d.name == name) {
            return Some((d, Some(target.to_string())));
        }
        if depth >= 8 {
            return None;
        }
        let via: Vec<(String, String)> = syntax::imports(&tree)
            .into_iter()
            .filter(|i| i.export)
            .filter_map(|i| {
                if i.star {
                    Some((i.target, name.to_string()))
                } else {
                    i.items.into_iter().find(|it| it.0 == name).map(|it| (i.target, it.1))
                }
            })
            .collect();
        via.into_iter().find_map(|(t, orig)| self.exported_def(&t, &orig, depth + 1))
    }

    // ------------------------------------------------------------ definition

    fn location(
        &mut self,
        id: &str,
        range: impl FnOnce(&str) -> Option<std::ops::Range<usize>>,
    ) -> Option<lt::Location> {
        let path = self.backend.as_mut()?.entry_path(id).ok().flatten()?;
        let uri = path_url(&path)?;
        let text = self.entry_text(id).unwrap_or_default();
        let r = range(&text).unwrap_or(0..0);
        let idx = LineIndex::new(&text);
        Some(lt::Location { uri, range: idx.range(&text, r) })
    }

    fn definition(&mut self, q: lt::GotoDefinitionParams) -> Res {
        let url = q.text_document_position_params.text_document.uri;
        let doc = self.doc(&url)?;
        let off = doc.offset(q.text_document_position_params.position);
        if let Some(Hit::Entry { target, via, .. }) = syntax::hit_at(&doc.tree, off)
            && matches!(via, Via::Url | Via::Link)
        {
            if let Some(loc) = self.typed_def(&target) {
                return Ok(loc.map(|l| json!(l)).unwrap_or(Value::Null));
            }
            if via == Via::Url {
                return Ok(Value::Null);
            }
        }
        let doc = self.doc(&url)?;
        let loc = match syntax::hit_at(&doc.tree, off) {
            Some(Hit::Entry { target, via, .. }) => match self.resolve(doc, &target, via) {
                Resolved::LocalLabel(r) => Some(lt::Location { uri: url.clone(), range: doc.range(r) }),
                Resolved::Entry { id, label } => self.location(&id, |text| {
                    let l = label?;
                    syntax::labels(&syntax::parse(text)).into_iter().find(|(n, _)| *n == l).map(|(_, r)| r)
                }),
            },
            Some(Hit::Ident { name, .. }) => match self.ident_def(&url, &name) {
                Some((d, None)) => {
                    let doc = self.doc(&url)?;
                    Some(lt::Location { uri: url.clone(), range: doc.range(d.range) })
                }
                Some((d, Some(from))) => self.location(&from, |_| Some(d.range.clone())),
                None => None,
            },
            _ => None,
        };
        Ok(loc.map(|l| json!(l)).unwrap_or(Value::Null))
    }

    // ------------------------------------------------------------ completion

    fn completion(&mut self, q: lt::CompletionParams) -> Res {
        let url = q.text_document_position.text_document.uri;
        let doc = self.doc(&url)?;
        let off = doc.offset(q.text_document_position.position);
        let Some(ctx) = syntax::completion_ctx(&doc.text, &doc.tree, off) else { return Ok(Value::Null) };
        // Fields come from the entry's kind as the backend has it.
        if matches!(ctx, CCtx::MetaName { .. } | CCtx::MetaValue { .. }) {
            self.send_edits();
        }
        let snap = self.snapshot();
        let doc = self.doc(&url)?;
        let view = View {
            text: &doc.text,
            tree: &doc.tree,
            index: &doc.index,
            path: doc.path.as_deref(),
            id: doc.id.as_deref(),
        };
        if let Some(list) = complete::answer(&view, off, &ctx, &snap) {
            return Ok(json!(lt::CompletionResponse::List(list)));
        }
        let edit = |doc: &Doc, r: std::ops::Range<usize>, text: String| {
            Some(lt::CompletionTextEdit::Edit(lt::TextEdit { range: doc.range(r), new_text: text }))
        };
        let mut items: Vec<lt::CompletionItem> = Vec::new();
        // Entry lists are ranked and cut here, so the editor must ask again
        // as the prefix grows.
        let mut incomplete = false;
        match ctx {
            // `@id:`: the labels of that entry.
            CCtx::Ref { prefix, start } => {
                if let Some((idp, _)) = prefix.split_once(':') {
                    let id = if idp.is_empty() { doc.id.clone().unwrap_or_default() } else { idp.to_string() };
                    let text = self.entry_text(&id).unwrap_or_default();
                    let doc = self.doc(&url)?;
                    for (l, _) in syntax::labels(&syntax::parse(&text)) {
                        let full = format!("{idp}:{l}");
                        items.push(lt::CompletionItem {
                            label: full.clone(),
                            kind: Some(lt::CompletionItemKind::REFERENCE),
                            detail: Some(format!("label in {id}")),
                            text_edit: edit(doc, start..off, full),
                            ..Default::default()
                        });
                    }
                }
            }
            // Answered above.
            CCtx::EntryStr { .. } => {}
            CCtx::MetaName { start, present, prefix } => {
                let fields: Vec<FieldRow> =
                    self.kind_fields(&url).into_iter().filter(|f| !present.contains(&f.name)).collect();
                let fields = complete::filter_fixed(fields, &prefix, |f| &f.name);
                let doc = self.doc(&url)?;
                for (n, f) in fields.iter().enumerate() {
                    items.push(lt::CompletionItem {
                        label: f.name.clone(),
                        kind: Some(lt::CompletionItemKind::FIELD),
                        detail: Some(field_detail(f)),
                        sort_text: Some(format!("{n:04}")),
                        documentation: Some(lt::Documentation::MarkupContent(lt::MarkupContent {
                            kind: lt::MarkupKind::Markdown,
                            value: field_doc(f),
                        })),
                        text_edit: edit(doc, start..off, format!("{}: ", f.name)),
                        ..Default::default()
                    });
                }
            }
            CCtx::MetaValue { field, range, quoted } => {
                let fields = self.kind_fields(&url);
                let Some(f) = fields.into_iter().find(|f| f.name == field) else { return Ok(Value::Null) };
                let typed = {
                    let doc = self.doc(&url)?;
                    doc.text.get(range.start..off).unwrap_or("").to_string()
                };
                let values: Vec<(String, Option<String>)> = if !f.values.is_empty() {
                    complete::filter_fixed(f.values.iter().map(|v| (v.clone(), None)).collect(), &typed, |v| &v.0)
                } else if f.ty == "boolean" {
                    complete::filter_fixed(vec![("true".into(), None), ("false".into(), None)], &typed, |v| &v.0)
                } else if f.ty == "entry-ref" {
                    incomplete = true;
                    let cat = self.snapshot().catalog;
                    let doc = self.doc(&url)?;
                    let linked = HashSet::new();
                    let here = complete::Here {
                        want: Want::Entry,
                        query: &typed,
                        dir: doc.path.as_deref().and_then(Utf8Path::parent),
                        id: doc.id.as_deref(),
                        linked: &linked,
                    };
                    complete::rank_entries(&cat, &here)
                        .into_iter()
                        .map(|i| (cat.rows[i].id.clone(), Some(cat.rows[i].title.clone())))
                        .collect()
                } else {
                    vec![]
                };
                let doc = self.doc(&url)?;
                let is_str = f.ty != "boolean";
                for (n, (v, detail)) in values.into_iter().enumerate() {
                    let text = if quoted || !is_str { v.clone() } else { format!("\"{v}\"") };
                    items.push(lt::CompletionItem {
                        label: v.clone(),
                        kind: Some(lt::CompletionItemKind::ENUM_MEMBER),
                        detail: detail.or_else(|| Some(format!("{field} ({})", f.ty))),
                        sort_text: Some(format!("{n:04}")),
                        filter_text: incomplete.then(|| typed.clone() + &v),
                        text_edit: edit(doc, range.clone(), text),
                        ..Default::default()
                    });
                }
            }
        }
        Ok(json!(lt::CompletionResponse::List(lt::CompletionList { is_incomplete: incomplete, items })))
    }

    /// What completion needs from the project, shared with the router;
    /// built when there is none (see `snapshot_stale`).
    fn snapshot(&mut self) -> Snapshot {
        if let Some(s) = &self.snapshot {
            return s.clone();
        }
        let s = Snapshot {
            catalog: Arc::new(complete::Catalog::new(self.entry_rows(true))),
            link_types: Arc::new(self.link_types()),
        };
        self.snapshot = Some(s.clone());
        self.shared.set(Some(s.clone()));
        s
    }

    fn mark_snapshot_stale(&mut self) {
        self.snapshot_stale = true;
    }

    /// Registered link types (`[links] types`).
    fn link_types(&mut self) -> Vec<crate::links::LinkTypeRow> {
        match self.backend.as_mut() {
            Some(b) => crate::links::link_types(b.as_mut()),
            None => vec![],
        }
    }

    /// Hover text when `target` (of `link(..)` / `helia.link(..)`) is a
    /// registered typed link.
    fn typed_hover(&mut self, url: &Url, target: &str, via: Via) -> Option<String> {
        if !matches!(via, Via::Url | Via::Link) {
            return None;
        }
        let types = self.link_types();
        let (t, rest) = crate::links::typed(&types, target)?;
        let from = self.docs.get(url).and_then(|d| d.id.clone());
        let b = self.backend.as_mut()?;
        let resolved = from.and_then(|f| crate::links::resolved(b.as_mut(), &f, &t.scheme, rest.trim()));
        Some(crate::links::hover(t, rest.trim(), resolved.as_deref()))
    }

    /// Definition of a typed link: the `name: "scheme"` of its declaration.
    fn typed_def(&mut self, target: &str) -> Option<Option<lt::Location>> {
        let types = self.link_types();
        let (t, _) = crate::links::typed(&types, target)?;
        let needle = format!("name: \"{}\"", t.scheme);
        Some(self.location(&t.entry, |text| text.find(&needle).map(|i| i..i + needle.len())))
    }

    fn entry_rows(&mut self, include_base: bool) -> Vec<crate::backend::EntryRow> {
        let Some(b) = self.backend.as_mut() else { return vec![] };
        let mut rows = b.entries().unwrap_or_default();
        if !include_base {
            rows.retain(|r| !r.id.starts_with("@base/"));
        }
        rows
    }

    // ------------------------------------------------------------ symbols

    /// `helia fmt` of an open document (crates/helia-fmt), as edits; with a
    /// range, only there, refilling the paragraphs it meets.
    fn formatting(&mut self, uri: &Url, range: Option<lt::Range>) -> Res {
        let doc = self.doc(uri)?;
        let range = range.map(|r| doc.offset(r.start)..doc.offset(r.end));
        let out = helia_fmt::edits(&doc.text, &helia_fmt::Options { range, ..Default::default() });
        let edits: Vec<lt::TextEdit> =
            out.edits.into_iter().map(|e| lt::TextEdit { range: doc.range(e.range), new_text: e.text }).collect();
        Ok(json!(edits))
    }

    fn document_symbols(&mut self, q: lt::DocumentSymbolParams) -> Res {
        let doc = self.doc(&q.text_document.uri)?;
        #[allow(deprecated)]
        fn conv(doc: &Doc, s: syntax::Sym) -> lt::DocumentSymbol {
            let (kind, detail) = match s.kind {
                syntax::SymKind::Heading(l) => (lt::SymbolKind::NAMESPACE, format!("h{l}")),
                syntax::SymKind::Label => (lt::SymbolKind::KEY, "label".to_string()),
                syntax::SymKind::Function => (lt::SymbolKind::FUNCTION, "let".to_string()),
                syntax::SymKind::Variable => (lt::SymbolKind::VARIABLE, "let".to_string()),
            };
            let children: Vec<lt::DocumentSymbol> = s.children.into_iter().map(|c| conv(doc, c)).collect();
            lt::DocumentSymbol {
                name: if s.name.is_empty() { "(empty)".into() } else { s.name },
                detail: Some(detail),
                kind,
                tags: None,
                deprecated: None,
                range: doc.range(s.range),
                selection_range: doc.range(s.selection),
                children: (!children.is_empty()).then_some(children),
            }
        }
        let syms: Vec<lt::DocumentSymbol> = syntax::symbols(&doc.tree).into_iter().map(|s| conv(doc, s)).collect();
        Ok(json!(lt::DocumentSymbolResponse::Nested(syms)))
    }

    // ------------------------------------------------------------ code actions

    fn code_actions(&mut self, q: lt::CodeActionParams) -> Res {
        let url = q.text_document.uri;
        let doc = self.doc(&url)?;
        let mut offsets = vec![doc.offset(q.range.start)];
        for d in &q.context.diagnostics {
            offsets.push(doc.offset(d.range.start));
        }
        let mut actions: Vec<lt::CodeActionOrCommand> = Vec::new();
        let mut seen = Vec::new();
        let types = self.link_types();
        for off in offsets {
            let doc = self.doc(&url)?;
            let Some(hit) = syntax::hit_at(&doc.tree, off) else { continue };
            if seen.contains(&hit) {
                continue;
            }
            seen.push(hit.clone());
            match hit {
                Hit::Entry { target, via, range } if !matches!(via, Via::Cite | Via::Url) => {
                    if crate::links::typed(&types, &target).is_some() {
                        continue;
                    }
                    let Resolved::Entry { id, .. } = self.resolve(doc, &target, via) else { continue };
                    if !valid_new_id(&id) {
                        continue;
                    }
                    let lsp_range = doc.range(range);
                    let exists =
                        self.backend.as_mut().and_then(|b| b.link_resolve(&id, None).ok()).is_some_and(|i| i.exists);
                    if exists || self.backend.is_none() {
                        continue;
                    }
                    let diags: Vec<lt::Diagnostic> = q
                        .context
                        .diagnostics
                        .iter()
                        .filter(|d| {
                            d.code == Some(lt::NumberOrString::String(helia_core::codes::E_DANGLING_LINK.into()))
                                && d.range.start <= lsp_range.end
                                && lsp_range.start <= d.range.end
                        })
                        .cloned()
                        .collect();
                    let title = format!("Create entry {id}");
                    actions.push(lt::CodeActionOrCommand::CodeAction(lt::CodeAction {
                        title: title.clone(),
                        kind: Some(lt::CodeActionKind::QUICKFIX),
                        diagnostics: (!diags.is_empty()).then_some(diags),
                        is_preferred: Some(true),
                        command: Some(lt::Command {
                            title,
                            command: CMD_CREATE_ENTRY.into(),
                            arguments: Some(vec![json!(id), json!("")]),
                        }),
                        ..Default::default()
                    }));
                }
                Hit::MetaField { field, value: Some((vtext, vrange)), .. } => {
                    let fields = self.kind_fields(&url);
                    let Some(f) = fields.iter().find(|f| f.name == field && !f.values.is_empty()) else { continue };
                    let cur = vtext.starts_with('"').then(|| syntax::str_contents(&vtext));
                    let next = match cur.as_ref().and_then(|c| f.values.iter().position(|v| v == c)) {
                        Some(i) => f.values[(i + 1) % f.values.len()].clone(),
                        None => f.values[0].clone(),
                    };
                    if cur.as_deref() == Some(next.as_str()) {
                        continue;
                    }
                    let doc = self.doc(&url)?;
                    let edit = lt::TextEdit { range: doc.range(vrange), new_text: format!("\"{next}\"") };
                    let mut changes = HashMap::new();
                    changes.insert(url.clone(), vec![edit]);
                    actions.push(lt::CodeActionOrCommand::CodeAction(lt::CodeAction {
                        title: format!("Cycle {field} to {next}"),
                        kind: Some(lt::CodeActionKind::REFACTOR_REWRITE),
                        edit: Some(lt::WorkspaceEdit { changes: Some(changes), ..Default::default() }),
                        ..Default::default()
                    }));
                }
                _ => {}
            }
        }
        let first = q.range.start;
        if let Ok(d) = self.doc(&url) {
            let off = d.offset(first);
            self.structure_actions(&url, off, &mut actions);
        }
        Ok(json!(actions))
    }

    fn execute_command(&mut self, q: lt::ExecuteCommandParams) -> Res {
        if structure::COMMANDS.contains(&q.command.as_str()) {
            return self.structure_command(q);
        }
        if q.command != CMD_CREATE_ENTRY {
            return Err(invalid(format!("unknown command {}", q.command)));
        }
        let id = q.arguments.first().and_then(Value::as_str).ok_or_else(|| invalid("missing entry ID"))?.to_string();
        let title = q.arguments.get(1).and_then(Value::as_str).unwrap_or("").to_string();
        let b = self.backend.as_mut().ok_or_else(|| fail("no project is open"))?;
        let path = b.create_entry(&id, &title).map_err(fail)?;
        let uri = path_url(&path).ok_or_else(|| fail(format!("bad path {path}")))?;
        // Unattached documents (e.g. the new file already open) may now be entries.
        let unattached: Vec<Url> = self.docs.iter().filter(|(_, d)| d.id.is_none()).map(|(u, _)| u.clone()).collect();
        for u in unattached {
            self.attach(&u);
        }
        self.dirty = true;
        self.mark_snapshot_stale();
        if self.show_document {
            self.request(
                "window/showDocument",
                lt::ShowDocumentParams { uri: uri.clone(), external: None, take_focus: Some(true), selection: None },
            );
        }
        Ok(json!(uri))
    }

    fn refuse_rename(&mut self, q: &lt::TextDocumentPositionParams) -> ResponseError {
        let hit = self.docs.get(&q.text_document.uri).and_then(|d| {
            let off = d.offset(q.position);
            syntax::hit_at(&d.tree, off).map(|h| (h, d))
        });
        match hit {
            Some((Hit::Entry { target, via, .. }, doc)) => match self.resolve(doc, &target, via) {
                Resolved::Entry { id, .. } => fail(format!(
                    "Entry IDs are immutable: `{id}` is the name of the file `{id}.hel` and every link to it, \
                     so helia never renames it. Create a new entry instead and change the links that should move."
                )),
                Resolved::LocalLabel(_) => fail("helia-lsp does not rename labels."),
            },
            _ => fail(
                "helia-lsp does not rename: entry IDs are immutable, and other names are not renamed across entries.",
            ),
        }
    }
}

fn to_lsp_diag(doc: &Doc, id: &str, d: &Diag) -> lt::Diagnostic {
    let range = match &d.span {
        Some((e, r)) if e == id => doc.range(r.clone()),
        _ => lt::Range::default(),
    };
    let mut message = d.message.clone();
    for n in &d.notes {
        message.push_str("\nnote: ");
        message.push_str(n);
    }
    lt::Diagnostic {
        range,
        severity: Some(match d.severity {
            Severity::Error => lt::DiagnosticSeverity::ERROR,
            Severity::Warning => lt::DiagnosticSeverity::WARNING,
            Severity::Info => lt::DiagnosticSeverity::INFORMATION,
        }),
        code: Some(lt::NumberOrString::String(d.code.clone())),
        source: Some("helia".into()),
        message,
        ..Default::default()
    }
}

fn field_detail(f: &FieldRow) -> String {
    let mut s = f.ty.clone();
    if !f.values.is_empty() {
        s = f.values.iter().map(|v| format!("\"{v}\"")).collect::<Vec<_>>().join(" | ");
    }
    if f.optional {
        s.push_str(" (optional)");
    }
    s
}

fn field_doc(f: &FieldRow) -> String {
    let mut md = format!("`{}`: {}", f.name, f.ty);
    if !f.values.is_empty() {
        md.push_str(&format!(
            "\n\nvalues: {}",
            f.values.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", ")
        ));
    }
    if f.optional {
        md.push_str("\n\noptional");
    }
    if let Some(d) = &f.default {
        md.push_str(&format!("\n\ndefault: `{d}`"));
    }
    md
}

fn summarize(v: &Value) -> String {
    let s = match v {
        Value::String(s) => s.clone(),
        Value::Array(a) if a.iter().all(|x| x.is_string()) => {
            a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        }
        Value::Array(a) => format!("{} items", a.len()),
        other => other.to_string(),
    };
    let s = s.replace('\n', " ");
    if s.chars().count() > 80 { format!("{}…", s.chars().take(79).collect::<String>()) } else { s }
}

/// Open the in-process backend (used when no daemon is available).
pub(crate) fn in_process(root: &Utf8Path) -> Result<Box<dyn Backend>, String> {
    Ok(Box::new(InProcessBackend::open(root)?))
}

fn group(ds: &[Diag]) -> BTreeMap<&str, Vec<&Diag>> {
    let mut m: BTreeMap<&str, Vec<&Diag>> = BTreeMap::new();
    for d in ds {
        if let Some(e) = &d.entry {
            m.entry(e.as_str()).or_default().push(d);
        }
    }
    m
}

fn is_link_code(c: &str) -> bool {
    c == codes::E_DANGLING_LINK || c == codes::E_UNRESOLVED_LABEL
}

/// Move diagnostics computed on `old` to `new`: spans before the edited
/// region stay, spans after it shift, spans overlapping it are dropped.
fn shift_diags(ds: &[Diag], id: &str, old: &str, new: &str) -> Vec<Diag> {
    let (o, n) = (old.as_bytes(), new.as_bytes());
    let max = o.len().min(n.len());
    let mut p = o.iter().zip(n).take_while(|(a, b)| a == b).count();
    let mut s = o.iter().rev().zip(n.iter().rev()).take(max - p).take_while(|(a, b)| a == b).count();
    while !old.is_char_boundary(p) || !new.is_char_boundary(p) {
        p -= 1;
    }
    while !old.is_char_boundary(o.len() - s) || !new.is_char_boundary(n.len() - s) {
        s -= 1;
    }
    let old_end = o.len() - s;
    let delta = n.len() as isize - o.len() as isize;
    ds.iter()
        .filter_map(|d| {
            let mut d = d.clone();
            if let Some((e, r)) = &mut d.span
                && e == id
            {
                if r.end <= p {
                    // before the edit
                } else if r.start >= old_end {
                    r.start = (r.start as isize + delta) as usize;
                    r.end = (r.end as isize + delta) as usize;
                } else {
                    return None;
                }
            }
            Some(d)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(r: std::ops::Range<usize>) -> Diag {
        Diag {
            entry: Some("e".into()),
            code: "E-X".into(),
            severity: Severity::Error,
            message: "m".into(),
            notes: vec![],
            span: Some(("e".into(), r)),
        }
    }

    #[test]
    fn diagnostics_follow_edits() {
        let old = "aaa bbb ccc";
        let new = "aaa XXXXX bbb ccc";
        let out = shift_diags(&[d(0..3), d(4..7), d(8..11)], "e", old, new);
        let spans: Vec<_> = out.iter().map(|d| d.span.clone().unwrap().1).collect();
        assert_eq!(spans, [0..3, 10..13, 14..17]);
        // Overlapping the edit: dropped.
        let new = "aaa bXb ccc";
        let out = shift_diags(&[d(0..3), d(4..7), d(8..11)], "e", old, new);
        let spans: Vec<_> = out.iter().map(|d| d.span.clone().unwrap().1).collect();
        assert_eq!(spans, [0..3, 8..11]);
        // Multi-byte text keeps char boundaries.
        let out = shift_diags(&[d(0..1)], "e", "é", "è");
        assert!(out.is_empty());
    }
}
