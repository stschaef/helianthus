//! Public data types of the helia-build API (reports, events, listings).

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use helia_core::{Diagnostic, EntryId, Severity};
use serde::Serialize;

/// One derived computation that executed, in the order it executed (within
/// one thread; across threads the order is arbitrary except where noted).
/// Tests assert exact sets of these (incrementality tests).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(tag = "event", content = "key", rename_all = "kebab-case")]
pub enum Event {
    /// A source file was (re)read and hashed.
    Parse(EntryId),
    /// First-pass elaboration re-executed.
    Elab1(EntryId),
    /// The entry's facts were re-applied to the fact database.
    Facts(EntryId),
    /// A query program executed (memo miss).
    Query(String),
    /// Second-pass elaboration re-executed.
    Elab2(EntryId),
    /// A page body was re-rendered to HTML.
    Render(EntryId),
    /// An output file was written (path relative to the output directory).
    Write(String),
    /// An output file was removed.
    Remove(String),
    /// An extern subprocess was scheduled (hex request key).
    ExternStart(String),
    /// An extern finished (hex request key).
    ExternDone(String),
    /// Site search: a document re-extracted (`doc:<id>`), a shard
    /// re-serialized (`shard:<key>`), the manifest (`manifest`), or a full
    /// index rebuild (`index`).
    Search(String),
}

impl Event {
    /// The entry an event concerns, if any.
    pub fn entry(&self) -> Option<&EntryId> {
        match self {
            Event::Parse(e) | Event::Elab1(e) | Event::Facts(e) | Event::Elab2(e) | Event::Render(e) => Some(e),
            _ => None,
        }
    }
}

/// A diagnostic with the entry it belongs to (for diagnostics without a
/// span, such as extern failures and duplicate IDs).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EntryDiagnostic {
    pub entry: Option<EntryId>,
    /// Source path relative to the project root, when known.
    pub path: Option<String>,
    pub diagnostic: Diagnostic,
}

impl EntryDiagnostic {
    pub fn is_error(&self) -> bool {
        self.diagnostic.severity == Severity::Error
    }
}

/// Wall-clock milliseconds per build phase.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Timings {
    pub scan_ms: f64,
    pub pass1_ms: f64,
    pub facts_ms: f64,
    pub pass2_ms: f64,
    pub render_ms: f64,
    pub effects_ms: f64,
    pub write_ms: f64,
    /// Site search: documents, index update and file list (part of `write_ms`).
    pub search_ms: f64,
    pub total_ms: f64,
}

/// Result of [`crate::Project::build`].
#[derive(Clone, Debug, Default, Serialize)]
pub struct BuildReport {
    pub profile: String,
    pub output: Utf8PathBuf,
    /// Project entries (excluding base-library and bibliography entries).
    pub entries: usize,
    /// Pages written under this profile.
    pub pages: usize,
    /// Output files written this build (changed bytes).
    pub written: usize,
    /// Output files whose bytes were unchanged.
    pub unchanged: usize,
    /// Output files removed (entries deleted or hidden).
    pub removed: usize,
    /// Externs run in the effects stage.
    pub externs_run: usize,
    /// IDs whose page was rewritten.
    pub rebuilt: Vec<EntryId>,
    pub diagnostics: Vec<EntryDiagnostic>,
    pub errors: usize,
    pub warnings: usize,
    pub timings: Timings,
}

/// Result of [`crate::Project::check`].
#[derive(Clone, Debug, Default, Serialize)]
pub struct CheckReport {
    pub entries: usize,
    pub diagnostics: Vec<EntryDiagnostic>,
    pub errors: usize,
    pub warnings: usize,
    /// `errors > 0`, or `warnings > 0` under `--strict`.
    pub failed: bool,
}

/// One row of [`crate::Project::entries_list`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EntrySummary {
    pub id: EntryId,
    pub title: String,
    pub kind: String,
    pub visibility: String,
    pub path: Option<String>,
    pub tags: Vec<String>,
    pub date: Option<String>,
    /// Seconds since the Unix epoch of the source file's modification time.
    pub mtime: Option<u64>,
    /// The metadata fields asked for (`entries.list`'s `fields`), by name;
    /// a field the entry does not have is absent.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub fields: BTreeMap<String, serde_json::Value>,
}

/// Filter for [`crate::Project::entries_list`]. Empty fields match anything.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ListFilter {
    pub kind: Option<String>,
    pub tag: Option<String>,
    pub visibility: Option<String>,
    /// Case-insensitive substring of the ID or title.
    pub text: Option<String>,
    /// Include base-library entries.
    pub include_base: bool,
}

/// Sort order for [`crate::Project::entries_list`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortKey {
    #[default]
    Id,
    Title,
    Date,
    Mtime,
}

/// A kind, for [`crate::Project::kinds`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KindInfo {
    pub name: String,
    pub extends: Option<String>,
    pub defined_in: Option<EntryId>,
    pub fields: Vec<FieldInfo>,
    pub relations: Vec<(String, Vec<String>)>,
    /// Skeleton name -> text.
    pub skeletons: BTreeMap<String, String>,
    pub pdf_export: bool,
}

/// A kind field, for [`KindInfo`].
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FieldInfo {
    pub name: String,
    /// `string`, `content`, `date`, `datetime`, `number`, `boolean`,
    /// `enum`, `entry-ref`, `asset-ref`, `list`, `any`.
    pub ty: String,
    /// Allowed values of an enum field.
    pub values: Vec<String>,
    pub optional: bool,
    pub default: Option<serde_json::Value>,
}

/// Result of [`crate::Project::new_entry`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NewEntry {
    pub id: EntryId,
    pub path: Utf8PathBuf,
    /// Byte offset of `$CURSOR` in the written file.
    pub cursor: Option<usize>,
}

/// Result of [`crate::Project::status`].
#[derive(Clone, Debug, Default, Serialize)]
pub struct GraphStatus {
    pub root: Utf8PathBuf,
    pub revision: u64,
    pub entries: usize,
    pub base_entries: usize,
    pub bibliography_entries: usize,
    pub facts: usize,
    pub relations: usize,
    pub cached_queries: usize,
    pub events_total: u64,
    pub last_build: Option<Timings>,
    pub last_profile: Option<String>,
}

/// Result of [`crate::Project::gc`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct GcReport {
    pub kept: usize,
    pub removed: usize,
    pub removed_keys: usize,
    pub freed_bytes: u64,
}

/// A field change for [`crate::Project::set`]: how to print the new value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldValue {
    /// Printed according to the field's declared type (strings quoted,
    /// content in brackets, numbers and booleans verbatim, lists split on
    /// commas).
    Auto(String),
    /// A typst expression, inserted verbatim.
    Expr(String),
}
