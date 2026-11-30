//! The daemon: one resident [`Project`], a file watcher, request dispatch
//! and notification fan-out. Transports (the Unix socket in
//! [`crate::socket`], HTTP in [`crate::http`]) feed JSON text to
//! [`Daemon::handle_text`].

use std::collections::{BTreeMap, BTreeSet};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::watch::{WatchEvent, WatchOptions, Watcher};
use helia_build::{BuildReport, EntryDiagnostic, Project};
use serde_json::{Value, json};

use crate::protocol::{
    BuildEvent, DiagnosticItem, DiagnosticsEvent, Notification, RpcError, codes, method, notifications,
};

/// Options of a [`Daemon`].
#[derive(Clone, Debug)]
pub struct DaemonOptions {
    /// Profile the daemon builds (`None`: the project's default profile).
    pub profile: Option<String>,
    /// Watch files and rebuild on change.
    pub watch: bool,
    /// Build once at start (emitting `ready`) and after every mutating
    /// request (emitting `rebuilt`), so the output stays current.
    pub build: bool,
    /// Quiet period of the watcher.
    pub debounce: Duration,
}

impl Default for DaemonOptions {
    fn default() -> Self {
        DaemonOptions { profile: None, watch: true, build: true, debounce: Duration::from_millis(50) }
    }
}

/// Which transport a request arrived on; decides what it may do.
#[derive(Clone)]
pub struct CallCtx {
    /// Mutating methods are allowed (socket: always; HTTP: `--allow-edit`).
    pub allow_mutation: bool,
    /// The request came over HTTP (`watch.subscribe` must use SSE there).
    pub http: bool,
    /// The connection's notification sink, for `watch.subscribe`.
    pub(crate) conn: Option<Arc<dyn ConnSink>>,
}

impl CallCtx {
    /// A trusted in-process caller (everything allowed, no subscriptions).
    pub fn in_process() -> Self {
        CallCtx { allow_mutation: true, http: false, conn: None }
    }

    /// An HTTP caller.
    pub fn http(allow_edit: bool) -> Self {
        CallCtx { allow_mutation: allow_edit, http: true, conn: None }
    }
}

/// A connection that can receive notifications.
pub(crate) trait ConnSink: Send + Sync {
    /// Deliver a notification; `false` if the connection is gone.
    fn send(&self, n: &Notification) -> bool;
    /// Stable identity of the connection (for unsubscribing).
    fn conn_id(&self) -> u64;
}

/// Callback receiving every notification; returns `false` to unsubscribe.
pub type Sink = Box<dyn Fn(&Notification) -> bool + Send + Sync>;

/// Callback receiving every raw watch event (for in-process users such as
/// `helia serve`'s console output and live reload).
pub type Hook = Box<dyn Fn(&WatchEvent) + Send + Sync>;

pub(crate) enum Subscriber {
    Conn(Arc<dyn ConnSink>),
    Fn(u64, Sink),
}

pub(crate) struct Shared {
    pub project: Arc<Mutex<Project>>,
    pub root: Utf8PathBuf,
    pub opts: DaemonOptions,
    pub started: Instant,
    pub ready: AtomicBool,
    pub requests: AtomicU64,
    pub builds_watch: AtomicU64,
    pub builds_rpc: AtomicU64,
    pub next_id: AtomicU64,
    pub subscribers: Mutex<Vec<Subscriber>>,
    pub hooks: Mutex<Vec<Hook>>,
    /// Last published diagnostics per entry (`None`: global).
    pub published: Mutex<BTreeMap<Option<String>, Vec<Value>>>,
    /// Serializes notification fan-out (lock order: `dispatch`, then `project`).
    pub dispatch: Mutex<()>,
    pub watcher: Mutex<Option<Watcher>>,
    pub socket: Mutex<Option<Utf8PathBuf>>,
    pub overlays: Mutex<BTreeSet<String>>,
    /// `render.fragments` sessions and the fragment cache.
    pub fragments: crate::fragments::Engine,
}

/// The daemon. Cheap to clone (a handle).
#[derive(Clone)]
pub struct Daemon {
    pub(crate) shared: Arc<Shared>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Daemon {
    /// Open the project at `root` and start the daemon.
    pub fn open(root: impl AsRef<Utf8Path>, opts: DaemonOptions) -> Result<Daemon, String> {
        let f = Project::open(root.as_ref()).map_err(|e| e.to_string())?;
        Daemon::start(f, opts)
    }

    /// Start a daemon around an opened project: [`Daemon::new`] then
    /// [`Daemon::begin`].
    pub fn start(project: Project, opts: DaemonOptions) -> Result<Daemon, String> {
        let d = Daemon::new(project, opts);
        d.begin()?;
        Ok(d)
    }

    /// A daemon around an opened project, not yet watching or built
    /// (register hooks and subscribers, then call [`Daemon::begin`]).
    pub fn new(project: Project, opts: DaemonOptions) -> Daemon {
        let root = project.root().to_owned();
        let shared = Arc::new(Shared {
            project: Arc::new(Mutex::new(project)),
            root,
            opts: opts.clone(),
            started: Instant::now(),
            ready: AtomicBool::new(false),
            requests: AtomicU64::new(0),
            builds_watch: AtomicU64::new(0),
            builds_rpc: AtomicU64::new(0),
            next_id: AtomicU64::new(1),
            subscribers: Mutex::new(vec![]),
            hooks: Mutex::new(vec![]),
            published: Mutex::new(BTreeMap::new()),
            dispatch: Mutex::new(()),
            watcher: Mutex::new(None),
            socket: Mutex::new(None),
            overlays: Mutex::new(BTreeSet::new()),
            fragments: crate::fragments::Engine::default(),
        });
        Daemon { shared }
    }

    /// Start the watcher (which runs the initial build in the background)
    /// or, without watching but with `opts.build`, run the initial build
    /// before returning.
    pub fn begin(&self) -> Result<(), String> {
        let d = self;
        let opts = &self.shared.opts;
        if lock(&d.shared.watcher).is_some() {
            return Ok(());
        }
        if opts.watch {
            let wo = WatchOptions { debounce: opts.debounce, profile: opts.profile.clone(), initial_build: opts.build };
            let (w, rx) =
                helia_build::watch::watch(d.shared.project.clone(), wo).map_err(|e| format!("cannot watch: {e}"))?;
            *lock(&d.shared.watcher) = Some(w);
            let weak = Arc::downgrade(&d.shared);
            std::thread::Builder::new()
                .name("helia-daemon-events".into())
                .spawn(move || pump(weak, rx))
                .map_err(|e| e.to_string())?;
        } else if opts.build {
            let report = lock(&d.shared.project).build(opts.profile.as_deref());
            d.shared.builds_watch.fetch_add(1, Ordering::Relaxed);
            let diags = report.diagnostics.clone();
            d.publish(vec![WatchEvent::Ready { report }, WatchEvent::Diagnostics { diagnostics: diags }]);
        }
        Ok(())
    }

    /// The resident project (lock it for in-process access).
    pub fn project(&self) -> Arc<Mutex<Project>> {
        self.shared.project.clone()
    }

    /// The project root.
    pub fn root(&self) -> &Utf8Path {
        &self.shared.root
    }

    /// Options the daemon runs with.
    pub fn options(&self) -> &DaemonOptions {
        &self.shared.opts
    }

    /// Has the initial build finished?
    pub fn is_ready(&self) -> bool {
        self.shared.ready.load(Ordering::SeqCst)
    }

    /// Register a callback for every notification (returns `false` to stop).
    pub fn subscribe(&self, sink: Sink) -> u64 {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared.subscribers).push(Subscriber::Fn(id, sink));
        id
    }

    /// Remove a callback registered with [`Daemon::subscribe`].
    pub fn unsubscribe(&self, id: u64) {
        lock(&self.shared.subscribers).retain(|s| !matches!(s, Subscriber::Fn(i, _) if *i == id));
    }

    /// Register a callback for raw watch events.
    pub fn on_event(&self, hook: Hook) {
        lock(&self.shared.hooks).push(hook);
    }

    /// Stop the watcher (requests are still served).
    pub fn stop_watching(&self) {
        if let Some(w) = lock(&self.shared.watcher).take() {
            w.stop();
        }
    }

    /// Handle one JSON-RPC message (a request, a notification or a batch)
    /// given as text. Returns the response text, or `None` when nothing
    /// is to be answered (notifications only).
    pub fn handle_text(&self, text: &[u8], ctx: &CallCtx) -> Option<Vec<u8>> {
        let v: Value = match serde_json::from_slice(text) {
            Ok(v) => v,
            Err(e) => {
                let err = RpcError::new(codes::PARSE_ERROR, format!("parse error: {e}"));
                return Some(serde_json::to_vec(&error_response(Value::Null, err)).unwrap_or_default());
            }
        };
        self.handle_value(v, ctx).map(|r| serde_json::to_vec(&r).unwrap_or_default())
    }

    /// [`Daemon::handle_text`] for parsed JSON.
    pub fn handle_value(&self, v: Value, ctx: &CallCtx) -> Option<Value> {
        match v {
            Value::Array(items) if items.is_empty() => {
                Some(error_response(Value::Null, RpcError::new(codes::INVALID_REQUEST, "empty batch")))
            }
            Value::Array(items) => {
                let out: Vec<Value> = items.into_iter().filter_map(|r| self.handle_one(r, ctx)).collect();
                if out.is_empty() { None } else { Some(Value::Array(out)) }
            }
            other => self.handle_one(other, ctx),
        }
    }

    /// Call a method directly (in-process), bypassing JSON-RPC framing.
    pub fn call(&self, method_name: &str, params: Value) -> Result<Value, RpcError> {
        self.dispatch(method_name, params, &CallCtx::in_process())
    }

    fn handle_one(&self, req: Value, ctx: &CallCtx) -> Option<Value> {
        let Value::Object(obj) = req else {
            return Some(error_response(
                Value::Null,
                RpcError::new(codes::INVALID_REQUEST, "expected a request object"),
            ));
        };
        let id = obj.get("id").cloned();
        let bad = |msg: &str| {
            Some(error_response(id.clone().unwrap_or(Value::Null), RpcError::new(codes::INVALID_REQUEST, msg)))
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return bad("`jsonrpc` must be \"2.0\"");
        }
        if let Some(i) = &id
            && !(i.is_string() || i.is_number() || i.is_null())
        {
            return bad("`id` must be a string, a number or null");
        }
        let Some(name) = obj.get("method").and_then(Value::as_str) else {
            return bad("`method` must be a string");
        };
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        let result = self.dispatch(name, params, ctx);
        let id = id?; // a notification: no response
        Some(match result {
            Ok(v) => json!({ "jsonrpc": "2.0", "result": v, "id": id }),
            Err(e) => error_response(id, e),
        })
    }

    fn dispatch(&self, name: &str, params: Value, ctx: &CallCtx) -> Result<Value, RpcError> {
        self.shared.requests.fetch_add(1, Ordering::Relaxed);
        let Some(spec) = method(name) else {
            return Err(RpcError::new(codes::METHOD_NOT_FOUND, format!("unknown method `{name}`")));
        };
        if spec.mutating && !ctx.allow_mutation {
            return Err(RpcError::new(
                codes::FORBIDDEN,
                format!("`{name}` modifies the project and is refused over HTTP without `helia serve --allow-edit`"),
            ));
        }
        let params = crate::methods::Params::new(spec, params)?;
        match std::panic::catch_unwind(AssertUnwindSafe(|| crate::methods::call(self, spec.name, &params, ctx))) {
            Ok(r) => r,
            Err(p) => {
                let msg = p
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".into());
                Err(RpcError::new(codes::INTERNAL_ERROR, format!("internal error in `{name}`"))
                    .with_data(json!({ "message": msg })))
            }
        }
    }

    // ------------------------------------------------------------ events

    pub(crate) fn add_conn(&self, c: Arc<dyn ConnSink>) {
        let mut subs = lock(&self.shared.subscribers);
        let cid = c.conn_id();
        if !subs.iter().any(|s| matches!(s, Subscriber::Conn(x) if x.conn_id() == cid)) {
            subs.push(Subscriber::Conn(c));
        }
    }

    pub(crate) fn remove_conn(&self, cid: u64) {
        lock(&self.shared.subscribers).retain(|s| !matches!(s, Subscriber::Conn(x) if x.conn_id() == cid));
    }

    pub(crate) fn subscriber_count(&self) -> usize {
        lock(&self.shared.subscribers).len()
    }

    /// Publish watch events (from the watcher or from a request): run the
    /// hooks, turn the events into notifications, fan them out.
    pub(crate) fn publish(&self, events: Vec<WatchEvent>) {
        let _g = lock(&self.shared.dispatch);
        let mut notes = Vec::new();
        for ev in &events {
            match ev {
                WatchEvent::Ready { report } => {
                    self.shared.ready.store(true, Ordering::SeqCst);
                    notes.push(Notification {
                        method: notifications::READY.into(),
                        params: build_event(&self.shared.root, report, &[], "watch"),
                    });
                }
                WatchEvent::Rebuilt { changed, report, .. } => {
                    notes.push(Notification {
                        method: notifications::REBUILT.into(),
                        params: build_event(&self.shared.root, report, changed, "watch"),
                    });
                }
                WatchEvent::Diagnostics { diagnostics } => {
                    let grouped = {
                        let f = lock(&self.shared.project);
                        group_diagnostics(&f, diagnostics)
                    };
                    notes.extend(self.diff_diagnostics(grouped, true));
                }
                WatchEvent::Error { message } => notes
                    .push(Notification { method: notifications::ERROR.into(), params: json!({ "message": message }) }),
            }
        }
        self.fan_out(&events, &notes);
    }

    /// Publish notifications built by a request handler (already holding
    /// no project lock).
    pub(crate) fn publish_notes(&self, events: &[WatchEvent], notes: Vec<Notification>) {
        let _g = lock(&self.shared.dispatch);
        if events.iter().any(|e| matches!(e, WatchEvent::Ready { .. })) {
            self.shared.ready.store(true, Ordering::SeqCst);
        }
        self.fan_out(events, &notes);
    }

    fn fan_out(&self, events: &[WatchEvent], notes: &[Notification]) {
        {
            let hooks = lock(&self.shared.hooks);
            for ev in events {
                for h in hooks.iter() {
                    h(ev);
                }
            }
        }
        if notes.is_empty() {
            return;
        }
        let mut subs = lock(&self.shared.subscribers);
        subs.retain(|s| {
            notes.iter().all(|n| match s {
                Subscriber::Conn(c) => c.send(n),
                Subscriber::Fn(_, f) => f(n),
            })
        });
    }

    /// Diagnostics notifications for the entries whose diagnostics differ
    /// from the last published ones. With `full`, `grouped` is the complete
    /// current state (entries missing from it are cleared).
    pub(crate) fn diff_diagnostics(&self, grouped: Grouped, full: bool) -> Vec<Notification> {
        let mut published = lock(&self.shared.published);
        let mut out = Vec::new();
        if full {
            let gone: Vec<Option<String>> = published.keys().filter(|k| !grouped.contains_key(*k)).cloned().collect();
            for k in gone {
                let path = None;
                published.remove(&k);
                out.push(diag_note(k, path, vec![]));
            }
        }
        for (k, (path, items)) in grouped {
            if published.get(&k) == Some(&items) {
                continue;
            }
            if items.is_empty() {
                if published.remove(&k).is_some() {
                    out.push(diag_note(k, path, items));
                }
                continue;
            }
            published.insert(k.clone(), items.clone());
            out.push(diag_note(k, path, items));
        }
        out
    }

    /// Build under the daemon's profile after a mutation and return the
    /// events to publish (call with the project locked; publish after
    /// unlocking).
    pub(crate) fn rebuild_locked(
        &self,
        f: &mut Project,
        changed: Vec<Utf8PathBuf>,
    ) -> Option<(Vec<WatchEvent>, Vec<Notification>)> {
        if !self.shared.opts.build {
            return None;
        }
        let report = f.build(self.shared.opts.profile.as_deref());
        self.shared.builds_rpc.fetch_add(1, Ordering::Relaxed);
        Some(self.report_events_locked(f, report, changed))
    }

    /// Events and notifications for a finished request-driven build.
    pub(crate) fn report_events_locked(
        &self,
        f: &Project,
        report: BuildReport,
        changed: Vec<Utf8PathBuf>,
    ) -> (Vec<WatchEvent>, Vec<Notification>) {
        let mut notes = vec![Notification {
            method: notifications::REBUILT.into(),
            params: build_event(&self.shared.root, &report, &changed, "request"),
        }];
        let grouped = group_diagnostics(f, &report.diagnostics);
        notes.extend(self.diff_diagnostics(grouped, true));
        let diagnostics = report.diagnostics.clone();
        let ids = report.rebuilt.clone();
        (vec![WatchEvent::Rebuilt { ids, changed, report }, WatchEvent::Diagnostics { diagnostics }], notes)
    }
}

/// Diagnostics grouped by entry: key -> (path, items).
pub(crate) type Grouped = BTreeMap<Option<String>, (Option<String>, Vec<Value>)>;

pub(crate) fn group_diagnostics(f: &Project, diags: &[EntryDiagnostic]) -> Grouped {
    let mut g: Grouped = BTreeMap::new();
    for d in diags {
        let key = d.entry.as_ref().map(|e| e.to_string());
        let e = g.entry(key).or_insert_with(|| (d.path.clone(), vec![]));
        e.1.push(diag_json(f, d));
    }
    g
}

fn diag_note(id: Option<String>, path: Option<String>, items: Vec<Value>) -> Notification {
    let items: Vec<DiagnosticItem> = items.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect();
    let ev = DiagnosticsEvent { id, path, items };
    Notification { method: notifications::DIAGNOSTICS.into(), params: serde_json::to_value(ev).unwrap_or_default() }
}

/// Editor JSON of a diagnostic (a [`DiagnosticItem`]).
pub(crate) fn diag_json(f: &Project, d: &EntryDiagnostic) -> Value {
    let mut v = f.diagnostic_json(d);
    v["rendered"] = json!(f.render_diagnostic(d));
    if v.get("severity").is_none() {
        v["severity"] = json!("error");
    }
    v
}

fn rel(root: &Utf8Path, p: &Utf8Path) -> String {
    p.strip_prefix(root).map(|r| r.to_string()).unwrap_or_else(|_| p.to_string())
}

fn build_event(root: &Utf8Path, r: &BuildReport, changed: &[Utf8PathBuf], cause: &str) -> Value {
    let ev = BuildEvent {
        profile: r.profile.clone(),
        ids: r.rebuilt.iter().map(|i| i.to_string()).collect(),
        changed: changed.iter().map(|p| rel(root, p)).collect(),
        pages: r.pages,
        written: r.written,
        errors: r.errors,
        warnings: r.warnings,
        ms: r.timings.total_ms,
        cause: cause.into(),
    };
    serde_json::to_value(ev).unwrap_or_default()
}

pub(crate) fn error_response(id: Value, e: RpcError) -> Value {
    json!({ "jsonrpc": "2.0", "error": e, "id": id })
}

/// Forward watcher events until the watcher stops or the daemon is dropped.
fn pump(shared: Weak<Shared>, rx: Receiver<WatchEvent>) {
    for ev in rx {
        let Some(s) = shared.upgrade() else { return };
        let d = Daemon { shared: s };
        match &ev {
            WatchEvent::Ready { .. } => {
                d.shared.builds_watch.fetch_add(1, Ordering::Relaxed);
            }
            WatchEvent::Rebuilt { changed, .. } => {
                d.shared.builds_watch.fetch_add(1, Ordering::Relaxed);
                // A file changed on disk replaces an editor overlay of it.
                let f = lock(&d.shared.project);
                let mut ov = lock(&d.shared.overlays);
                ov.retain(|id| f.entry_file(&helia_core::EntryId::new(id)).is_none_or(|p| !changed.contains(&p)));
            }
            _ => {}
        }
        d.publish(vec![ev]);
    }
}
