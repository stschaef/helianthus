//! The wire protocol: error codes, the method table, and the typed shapes of
//! results and notifications (shared by the server, which serializes them,
//! and the [`crate::Client`], which deserializes them).
//!
//! Every shape here is also described by a JSON schema under
//! `crates/helia-daemon/schema/` (one file per method, plus
//! `notifications.json`); the contract tests validate real responses
//! against those files.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// JSON-RPC 2.0 and helia-specific error codes.
pub mod codes {
    /// Invalid JSON.
    pub const PARSE_ERROR: i64 = -32700;
    /// Not a JSON-RPC 2.0 request object (or an empty batch).
    pub const INVALID_REQUEST: i64 = -32600;
    /// Unknown method.
    pub const METHOD_NOT_FOUND: i64 = -32601;
    /// Missing or ill-typed parameter.
    pub const INVALID_PARAMS: i64 = -32602;
    /// The daemon failed (a bug); `data.message` has details.
    pub const INTERNAL_ERROR: i64 = -32603;
    /// The compiler reported an error (unknown kind, bad query, I/O, ...).
    /// `data` has `code` (a helia diagnostic code such as `E-DATALOG-PARSE`),
    /// `diagnostics` (diagnostic items) and `rendered` (human text).
    pub const HELIA_ERROR: i64 = -32000;
    /// A mutating method was called over HTTP without `helia serve --allow-edit`,
    /// or the method is not available on this transport.
    pub const FORBIDDEN: i64 = -32001;
    /// No entry with the given ID. `data.id` is the ID.
    pub const NOT_FOUND: i64 = -32002;
}

/// A JSON-RPC error object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        RpcError { code, message: message.into(), data: None }
    }

    pub fn with_data(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }

    pub fn invalid_params(message: impl Into<String>) -> Self {
        RpcError::new(codes::INVALID_PARAMS, message)
    }

    pub fn not_found(id: &str) -> Self {
        RpcError::new(codes::NOT_FOUND, format!("no entry `{id}`")).with_data(serde_json::json!({ "id": id }))
    }

    /// The human rendering in `data.rendered`, else the message.
    pub fn rendered(&self) -> String {
        self.data
            .as_ref()
            .and_then(|d| d.get("rendered"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| self.message.clone())
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for RpcError {}

/// A server-to-client notification (`watch.subscribe`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub method: String,
    pub params: Value,
}

impl Notification {
    /// The JSON-RPC notification object.
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "jsonrpc": "2.0", "method": self.method, "params": self.params })
    }
}

/// A method of the API.
#[derive(Clone, Copy, Debug)]
pub struct MethodSpec {
    pub name: &'static str,
    /// Parameter names, in positional order (for by-position calls).
    pub params: &'static [&'static str],
    /// Refused over HTTP unless `helia serve --allow-edit`.
    pub mutating: bool,
    /// Part of the documented daemon API (otherwise a helia extension).
    pub spec: bool,
    pub summary: &'static str,
}

const fn m(
    name: &'static str,
    params: &'static [&'static str],
    mutating: bool,
    spec: bool,
    summary: &'static str,
) -> MethodSpec {
    MethodSpec { name, params, mutating, spec, summary }
}

/// Every method, in documentation order.
pub const METHODS: &[MethodSpec] = &[
    m("entries.list", &["filter", "sort", "fields"], false, true, "IDs with title, kind, path, mtime, visibility"),
    m("entry.get", &["id"], false, true, "Source text and parsed metadata"),
    m("entry.facts", &["id"], false, true, "Facts emitted by the entry"),
    m("entry.backlinks", &["id"], false, true, "IDs of entries linking to (or citing) the entry"),
    m("entry.render", &["id", "profile"], false, true, "Body HTML for preview"),
    m("entry.pdf", &["id", "depth", "profile"], false, true, "Path of the exported PDF in the store"),
    m("entry.export", &["id", "format", "opts"], false, false, "Markdown or LaTeX of the entry (helia export)"),
    m("entry.create", &["kind", "skeleton", "fields", "title"], true, true, "Allocate an ID, write the skeleton"),
    m("entry.set", &["id", "field", "value", "expr"], true, true, "Rewrite one metadata field in place"),
    m("entry.diagnostics", &["id"], false, true, "Current diagnostics"),
    m(
        "meta.edit",
        &["text", "field", "value", "expr", "add_tag", "remove_tag", "id"],
        false,
        false,
        "Byte-range edits that set a field or add or remove a tag in a text's helia.meta call (writes nothing)",
    ),
    m(
        "config.get",
        &[],
        false,
        false,
        "The project's root, entry and asset directories, author and references settings",
    ),
    m("edits.apply", &["edits", "force", "dry_run"], true, false, "Apply widget edits (helia apply; the edit outbox)"),
    m("entry.source.set", &["id", "text"], true, false, "Unsaved-buffer overlay (re-elaborates, writes nothing)"),
    m("entry.source.clear", &["id"], true, false, "Drop the overlay, back to the file on disk"),
    m("link.resolve", &["text", "from"], false, true, "Resolve a link target as the compiler would"),
    m("kinds.list", &[], false, true, "Kinds with fields and skeletons"),
    m("query.run", &["program", "shape", "profile", "format"], false, true, "Run a Datalog query"),
    m(
        "search.run",
        &["query", "limit", "profile"],
        false,
        false,
        "Full-text search with the site search index and ranking",
    ),
    m("clock.in", &["id", "at"], true, false, "Start the clock on an entry (helia clock in)"),
    m("clock.out", &["at"], true, false, "Stop the running clock, record the interval (helia clock out)"),
    m("clock.status", &[], false, false, "The running clock, if any (helia clock status)"),
    m("clock.cancel", &[], true, false, "Discard the running clock (helia clock cancel)"),
    m(
        "clock.report",
        &["range", "from", "to", "by"],
        false,
        false,
        "Clocked minutes per entry, tag or day (helia clock report)",
    ),
    m("capture.refresh", &["source"], true, true, "Refresh remote capture branches"),
    m(
        "external.refresh",
        &["source", "page", "force", "missing"],
        true,
        false,
        "Fetch external-source pages into the store",
    ),
    m("external.status", &[], false, false, "External pages builds asked for, with snapshot dates"),
    m("ref.add", &["inputs", "key", "no_pdf", "force"], true, false, "Add references from arXiv IDs, DOIs or URLs"),
    m(
        "ref.fetch_pdf",
        &["id", "force", "from", "email"],
        true,
        false,
        "Fetch a reference entry's open-access PDF (or take a local file) and set its pdf field",
    ),
    m(
        "ref.search",
        &["query", "limit", "sources"],
        false,
        false,
        "Search arXiv, Crossref, OpenAlex, Semantic Scholar and DBLP (merged, ranked)",
    ),
    m("action.list", &[], false, false, "Actions declared in the project and the base library"),
    m(
        "action.run",
        &["name", "params", "dry_run", "force"],
        false,
        false,
        "Run (or preview) an action; writes need --allow-edit over HTTP",
    ),
    m("ref.import", &["file", "rename", "force"], true, false, "Import a BibTeX file as reference entries"),
    m("watch.subscribe", &[], false, true, "Receive rebuilt / diagnostics / ready notifications"),
    m("watch.unsubscribe", &[], false, false, "Stop receiving notifications"),
    m("build.status", &[], false, true, "Graph statistics, timing of the last build, daemon counters"),
    m("build.run", &["profile", "pdf"], true, false, "Build a profile now (what `helia build` sends)"),
    m("check.run", &["strict"], false, false, "Check every entry (what `helia check` sends)"),
    m("gc", &[], true, false, "Remove unreferenced store objects (what `helia gc` sends)"),
    m(
        "chunk.eval",
        &["id", "anchor", "line", "profile"],
        false,
        false,
        "The result of an evaluated literate chunk, by anchor or source line",
    ),
    m(
        "tangle.run",
        &["out", "files", "line_directives", "dry_run"],
        true,
        false,
        "Tangle literate chunks into files (what `helia tangle` does)",
    ),
    m(
        "render.fragments",
        &["id", "kinds", "text", "color", "scale", "run"],
        false,
        false,
        "Previewable fragments (math, typst and extern islands) with byte ranges and editor SVGs",
    ),
    m(
        "render.math",
        &["src", "block", "color", "scale", "size", "background"],
        false,
        false,
        "One typst formula as an editor SVG",
    ),
    m("render.close", &["buffer"], false, false, "Forget a render.fragments buffer session"),
    m(
        "entry.extract",
        &["id", "heading", "kind", "new_id", "inherit_tags", "rewrite_external", "dry_run"],
        true,
        false,
        "Cut a section into a new entry, leaving a transclusion",
    ),
    m(
        "entry.inline",
        &["id", "transclusion", "delete_child", "dry_run"],
        true,
        false,
        "Replace a transclusion with the child's body",
    ),
    m(
        "entry.refile",
        &["id", "heading", "to", "after", "rewrite_external", "dry_run"],
        true,
        false,
        "Move a section into another entry",
    ),
    m(
        "todos.archive",
        &["older_than", "mode", "dir", "dry_run"],
        true,
        false,
        "Move done todos into the archive directory and/or tag them",
    ),
    m("encryption.status", &[], false, false, "Encrypted entries, whether the identity works, warnings"),
    m(
        "encryption.encrypt",
        &["ids", "marked"],
        true,
        false,
        "Encrypt entries to <id>.hel.age (verified round trip; plaintext removed)",
    ),
    m(
        "encryption.decrypt",
        &["id", "write"],
        true,
        false,
        "Decrypted text of an encrypted entry (write: back to plaintext on disk)",
    ),
    m("encryption.save", &["path", "text"], true, false, "Encrypt editor text into a .hel.age file"),
    m("encryption.rekey", &[], true, false, "Re-encrypt every encrypted entry to the current recipients"),
];

/// Look up a method.
pub fn method(name: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|m| m.name == name)
}

/// Notification method names.
pub mod notifications {
    /// The initial build finished. Params: [`super::BuildEvent`].
    pub const READY: &str = "ready";
    /// A build after changes finished. Params: [`super::BuildEvent`].
    pub const REBUILT: &str = "rebuilt";
    /// The diagnostics of one entry (or of no entry) changed. Params:
    /// [`super::DiagnosticsEvent`].
    pub const DIAGNOSTICS: &str = "diagnostics";
    /// The watcher failed. Params: `{message}`.
    pub const ERROR: &str = "error";
    /// SVGs of `render.fragments` fragments rendered after the response
    /// (`stream: true`). Params: `{buffer, version, items: [{hash, svg, width,
    /// height, baseline, error, pending}], done}`.
    pub const RENDER_PROGRESS: &str = crate::fragments::PROGRESS;
}

// ------------------------------------------------------------------ results

/// An item of `entries.list`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntryItem {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub visibility: String,
    /// Source path relative to the project root.
    pub path: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub date: Option<String>,
    /// Seconds since the Unix epoch.
    pub mtime: Option<u64>,
    /// The metadata fields asked for (`fields`), by name.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
}

/// Result of `entry.get`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EntryDetails {
    pub id: String,
    pub kind: String,
    pub path: Option<String>,
    pub visibility: String,
    /// Every metadata field (values as JSON; content as plain text).
    pub meta: serde_json::Map<String, Value>,
    /// The in-memory source (the overlay when one is set).
    pub source: Option<String>,
    /// An `entry.source.set` overlay is active.
    #[serde(default)]
    pub overlay: bool,
}

/// An item of `entry.facts`: the relation and its arguments, entry
/// references as `{"id", "title"}` objects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FactItem {
    pub relation: String,
    pub args: Vec<Value>,
}

/// Result of `entry.render`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rendered {
    pub html: String,
}

/// Result of `entry.pdf`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PdfItem {
    /// Absolute path of the PDF in the store.
    pub path: String,
    pub hash: String,
    pub size: u64,
    pub cached: bool,
    pub diagnostics: Vec<DiagnosticItem>,
}

/// Result of `entry.create`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Created {
    pub id: String,
    /// Absolute path of the new file.
    pub path: String,
    /// Byte offset in the file where the skeleton's `$CURSOR` was.
    pub cursor: Option<usize>,
}

/// Result of `entry.set`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetResult {
    /// Absolute path of the edited file.
    pub path: String,
    /// Whether the file's bytes changed.
    pub changed: bool,
}

/// A diagnostic as editors see it. Lines and columns are 1-based;
/// columns count UTF-8 bytes; `range` is the byte range in the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticItem {
    pub entry: Option<String>,
    pub path: Option<String>,
    pub code: String,
    /// `error`, `warning` or `info`.
    pub severity: String,
    pub message: String,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<[usize; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_column: Option<usize>,
    /// Human rendering (`error[E-..]: message` and location).
    #[serde(default)]
    pub rendered: String,
}

/// Result of `link.resolve`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LinkTarget {
    pub id: String,
    pub label: Option<String>,
    pub exists: bool,
    pub label_exists: bool,
    pub title: Option<String>,
    pub kind: Option<String>,
    pub path: Option<String>,
    pub href: Option<String>,
}

/// An item of `kinds.list`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KindItem {
    pub name: String,
    pub extends: Option<String>,
    /// The entry declaring the kind.
    pub defined_in: Option<String>,
    pub fields: Vec<FieldItem>,
    pub relations: Vec<RelationItem>,
    /// Skeleton name -> text (with `$TITLE`, `$CURSOR`, ... placeholders).
    pub skeletons: BTreeMap<String, String>,
    pub pdf_export: bool,
}

/// A field of a kind.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FieldItem {
    pub name: String,
    /// `string`, `content`, `date`, `datetime`, `number`, `boolean`, `enum`,
    /// `entry-ref`, `asset-ref`, `list of T`, `any`.
    #[serde(rename = "type")]
    pub ty: String,
    /// Allowed values of an enum field.
    pub values: Vec<String>,
    pub optional: bool,
    pub default: Option<Value>,
}

/// A relation a kind declares.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelationItem {
    pub name: String,
    pub columns: Vec<String>,
}

/// An item of `capture.refresh`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RefreshItem {
    pub source: String,
    pub branch: String,
    pub old: Option<String>,
    pub new: String,
}

/// Result of `watch.subscribe`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscribed {
    pub subscribed: bool,
    /// The initial build already finished (no `ready` will follow).
    pub ready: bool,
}

/// Result of `entry.source.set` / `entry.source.clear`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceResult {
    pub id: String,
    pub overlay: bool,
    /// The entry's diagnostics after re-elaboration.
    pub diagnostics: Vec<DiagnosticItem>,
}

/// Result of `gc`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GcItem {
    pub kept: usize,
    pub removed: usize,
    pub removed_keys: usize,
    pub freed_bytes: u64,
}

/// Result of `check.run`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckItem {
    pub entries: usize,
    pub errors: usize,
    pub warnings: usize,
    pub failed: bool,
    pub diagnostics: Vec<DiagnosticItem>,
}

/// Result of `build.run`: the build report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildItem {
    pub profile: String,
    /// Absolute output directory.
    pub output: String,
    pub entries: usize,
    pub pages: usize,
    pub written: usize,
    pub unchanged: usize,
    pub removed: usize,
    pub externs_run: usize,
    pub rebuilt: Vec<String>,
    pub errors: usize,
    pub warnings: usize,
    pub diagnostics: Vec<DiagnosticItem>,
    /// Milliseconds per phase (`total_ms`, `pass1_ms`, ...).
    pub timings: serde_json::Map<String, Value>,
}

/// Daemon counters in `build.status` (under `daemon`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DaemonStats {
    pub version: String,
    pub pid: u32,
    pub socket: Option<String>,
    pub profile: Option<String>,
    pub watching: bool,
    pub ready: bool,
    pub uptime_ms: u64,
    /// Requests handled (every method call, over every transport).
    pub requests: u64,
    /// Builds run by the watcher (initial build included).
    pub builds_watch: u64,
    /// Builds run for requests (`build.run` and the rebuild after a mutation).
    pub builds_rpc: u64,
    pub subscribers: usize,
    /// Entries with an `entry.source.set` overlay.
    pub overlays: Vec<String>,
}

// ------------------------------------------------------------ notifications

/// Params of `ready` and `rebuilt`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuildEvent {
    pub profile: String,
    /// Entries whose pages were rewritten.
    pub ids: Vec<String>,
    /// Changed paths that triggered the build, relative to the project root.
    pub changed: Vec<String>,
    pub pages: usize,
    pub written: usize,
    pub errors: usize,
    pub warnings: usize,
    pub ms: f64,
    /// `watch` (a file changed on disk) or `request` (a mutation or
    /// `build.run`).
    pub cause: String,
}

/// Params of `diagnostics`: the complete current diagnostics of one entry
/// (`id`), or of no entry (`id: null`: configuration, rules, bibliography).
/// An empty `items` clears earlier ones.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DiagnosticsEvent {
    pub id: Option<String>,
    pub path: Option<String>,
    pub items: Vec<DiagnosticItem>,
}
