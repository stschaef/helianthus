//! What the language server needs from the compiler, as a small trait with
//! an in-process implementation (an [`helia_build::Project`] owned by the
//! server) and a daemon implementation (`daemon.rs`, behind the `daemon`
//! feature) over the daemon's JSON-RPC socket.
//!
//! Result types deserialize from the daemon's JSON shapes (which are the
//! `serde` forms of the `helia-build` types), so both backends share them.

use std::ops::Range;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{ListFilter, Project, SortKey};
use helia_core::{EntryId, Severity};
use serde::Deserialize;

/// A backend failure (I/O, daemon unreachable, compiler refusal).
pub type BResult<T> = Result<T, String>;

/// One entry of [`Backend::entries`].
#[derive(Clone, Debug, Deserialize)]
pub struct EntryRow {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub kind: String,
    /// Absolute path of the source file, when there is one.
    #[serde(default)]
    pub path: Option<Utf8PathBuf>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// Seconds since the Unix epoch of the source file's modification time.
    #[serde(default)]
    pub mtime: Option<u64>,
}

/// Result of [`Backend::entry`] (`entry.get`).
#[derive(Clone, Debug, Deserialize)]
pub struct EntryDetail {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub meta: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub source: Option<String>,
}

/// A diagnostic of some entry.
#[derive(Clone, Debug)]
pub struct Diag {
    pub entry: Option<String>,
    pub code: String,
    pub severity: Severity,
    pub message: String,
    pub notes: Vec<String>,
    /// `(entry whose source the range is in, byte range)`.
    pub span: Option<(String, Range<usize>)>,
}

/// Result of [`Backend::link_resolve`] (`link.resolve`).
#[derive(Clone, Debug, Deserialize)]
pub struct LinkInfo {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub exists: bool,
    #[serde(default)]
    pub label_exists: bool,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

/// A kind (`kinds.list`).
#[derive(Clone, Debug, Deserialize)]
pub struct KindRow {
    pub name: String,
    #[serde(default)]
    pub extends: Option<String>,
    #[serde(default)]
    pub defined_in: Option<String>,
    #[serde(default)]
    pub fields: Vec<FieldRow>,
}

/// A kind field.
#[derive(Clone, Debug, Deserialize)]
pub struct FieldRow {
    pub name: String,
    #[serde(default, alias = "type")]
    pub ty: String,
    #[serde(default)]
    pub values: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub default: Option<serde_json::Value>,
}

/// The compiler operations the language server uses.
pub trait Backend {
    /// `"in-process"` or `"daemon"`.
    fn name(&self) -> &'static str;
    /// The project root.
    fn root(&self) -> &Utf8Path;
    /// Every entry, base library entries included.
    fn entries(&mut self) -> BResult<Vec<EntryRow>>;
    /// Metadata and source of one entry; `Ok(None)` if it does not exist.
    fn entry(&mut self, id: &str) -> BResult<Option<EntryDetail>>;
    /// Current diagnostics of the whole project (both passes).
    fn diagnostics(&mut self) -> BResult<Vec<Diag>>;
    /// Diagnostics that are cheap right after an edit (the first pass
    /// only), when the backend has such a variant; the server publishes
    /// these at once and the full set when the editor is idle.
    fn quick_diagnostics(&mut self) -> Option<BResult<Vec<Diag>>> {
        None
    }
    /// Whether the project changed behind the server's back (files edited
    /// outside the editor) since the last call.
    fn poll_changed(&mut self) -> bool {
        false
    }
    /// The backend can no longer serve (a daemon connection closed); the
    /// server drops it and opens a new one.
    fn lost(&self) -> bool {
        false
    }
    /// Resolve a link target (`id` or `id:label`) as the compiler would.
    fn link_resolve(&mut self, text: &str, from: Option<&str>) -> BResult<LinkInfo>;
    /// Every kind, with fields.
    fn kinds(&mut self) -> BResult<Vec<KindRow>>;
    /// Replace an entry's source with an unsaved buffer.
    fn set_source(&mut self, id: &str, text: &str) -> BResult<()>;
    /// Drop an unsaved buffer: the entry reverts to its file on disk.
    fn clear_source(&mut self, id: &str) -> BResult<()>;
    /// Files changed on disk (created, saved, deleted).
    fn files_changed(&mut self, paths: &[Utf8PathBuf]) -> BResult<()>;
    /// Directories new entries are written to (`[project] entries`).
    fn entry_roots(&mut self) -> BResult<Vec<Utf8PathBuf>>;

    /// Rows of a Datalog query as `query.run` returns them (an array of
    /// objects, column name to term). Backends without queries return `[]`.
    fn query_json(&mut self, program: &str) -> BResult<serde_json::Value> {
        let _ = program;
        Ok(serde_json::Value::Array(vec![]))
    }

    /// A structure edit (`entry.extract`, `entry.inline`, `entry.refile`;
    /// helia-build `structure`): the report as JSON.
    fn structure(&mut self, method: &str, params: serde_json::Value) -> BResult<serde_json::Value> {
        let _ = (method, params);
        Err("this backend does not support structure edits".into())
    }

    /// The entry whose source file is `path`.
    fn entry_for_path(&mut self, path: &Utf8Path) -> BResult<Option<String>> {
        Ok(self.entries()?.into_iter().find(|e| e.path.as_deref() == Some(path)).map(|e| e.id))
    }

    /// Absolute path of an entry's source file.
    fn entry_path(&mut self, id: &str) -> BResult<Option<Utf8PathBuf>> {
        Ok(self.entries()?.into_iter().find(|e| e.id == id).and_then(|e| e.path))
    }

    /// Create the entry `id` (a note titled `title`) in the first entry
    /// root. Entry IDs are file stems, so the file is `<root>/<id>.hel`.
    fn create_entry(&mut self, id: &str, title: &str) -> BResult<Utf8PathBuf> {
        if !valid_new_id(id) {
            return Err(format!("`{id}` is not a valid entry ID"));
        }
        if self.entries()?.iter().any(|e| e.id == id) {
            return Err(format!("entry `{id}` already exists"));
        }
        let dir = self.entry_roots()?.into_iter().next().ok_or("the project has no entry roots")?;
        std::fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
        let path = dir.join(format!("{id}.hel"));
        if path.exists() {
            return Err(format!("{path} already exists"));
        }
        let text = format!("#helia.meta(title: [{}])\n\n", helia_build::edit::markup_escape(title));
        std::fs::write(&path, text).map_err(|e| format!("{path}: {e}"))?;
        self.files_changed(std::slice::from_ref(&path))?;
        Ok(path)
    }
}

/// IDs a new file may be created for: non-empty file stems of plain
/// characters, not in the reserved `@base` namespace.
pub fn valid_new_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && id.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A backend owning the project in-process: used when no daemon is running,
/// and in tests.
pub struct InProcessBackend {
    project: Project,
    root: Utf8PathBuf,
}

impl InProcessBackend {
    pub fn open(root: &Utf8Path) -> BResult<Self> {
        let project = Project::open(root).map_err(|e| e.to_string())?;
        let root = project.root().to_owned();
        Ok(InProcessBackend { project, root })
    }

    pub fn from_project(project: Project) -> Self {
        let root = project.root().to_owned();
        InProcessBackend { project, root }
    }

    pub fn project(&mut self) -> &mut Project {
        &mut self.project
    }
}

impl Backend for InProcessBackend {
    fn name(&self) -> &'static str {
        "in-process"
    }

    fn structure(&mut self, method: &str, params: serde_json::Value) -> BResult<serde_json::Value> {
        match helia_build::structure::run_json(&mut self.project, method, &params) {
            Ok(r) => serde_json::to_value(r).map_err(|e| e.to_string()),
            Err(helia_build::structure::JsonError::Params(m)) => Err(m),
            Err(helia_build::structure::JsonError::Op(d)) => Err(d.message),
        }
    }

    fn root(&self) -> &Utf8Path {
        &self.root
    }

    fn entries(&mut self) -> BResult<Vec<EntryRow>> {
        let filter = ListFilter { include_base: true, ..Default::default() };
        let list = self.project.entries_list(&filter, SortKey::Id);
        Ok(list
            .into_iter()
            .map(|s| EntryRow {
                path: self.project.entry_file(&s.id),
                id: s.id.to_string(),
                title: s.title,
                kind: s.kind,
                tags: s.tags,
                mtime: s.mtime,
            })
            .collect())
    }

    fn entry(&mut self, id: &str) -> BResult<Option<EntryDetail>> {
        match self.project.entry_get(&EntryId::new(id)) {
            Ok(v) => serde_json::from_value(v).map(Some).map_err(|e| e.to_string()),
            Err(_) => Ok(None),
        }
    }

    fn diagnostics(&mut self) -> BResult<Vec<Diag>> {
        // `check` runs both passes and rendering (no command externs, nothing
        // written); link and label checks are second-pass diagnostics.
        Ok(self.project.check(false).diagnostics.into_iter().map(to_diag).collect())
    }

    fn quick_diagnostics(&mut self) -> Option<BResult<Vec<Diag>>> {
        // Without a build, `Project::diagnostics` holds the first pass only.
        Some(Ok(self.project.diagnostics(None).into_iter().map(to_diag).collect()))
    }

    fn link_resolve(&mut self, text: &str, from: Option<&str>) -> BResult<LinkInfo> {
        let from = from.map(EntryId::new);
        let v = self.project.link_resolve(text, from.as_ref());
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    fn kinds(&mut self) -> BResult<Vec<KindRow>> {
        let v = serde_json::to_value(self.project.kinds()).map_err(|e| e.to_string())?;
        serde_json::from_value(v).map_err(|e| e.to_string())
    }

    fn query_json(&mut self, program: &str) -> BResult<serde_json::Value> {
        let rows = self.project.query(program).map_err(|d| d.message)?;
        Ok(self.project.rows_json(&rows))
    }

    fn set_source(&mut self, id: &str, text: &str) -> BResult<()> {
        if self.project.set_source(&EntryId::new(id), text) { Ok(()) } else { Err(format!("no entry `{id}`")) }
    }

    fn clear_source(&mut self, id: &str) -> BResult<()> {
        if let Some(p) = self.project.entry_file(&EntryId::new(id)) {
            self.project.apply_changes(&[p]);
        }
        Ok(())
    }

    fn files_changed(&mut self, paths: &[Utf8PathBuf]) -> BResult<()> {
        self.project.apply_changes(paths);
        Ok(())
    }

    fn entry_roots(&mut self) -> BResult<Vec<Utf8PathBuf>> {
        Ok(self.project.config().entry_roots())
    }

    fn entry_for_path(&mut self, path: &Utf8Path) -> BResult<Option<String>> {
        let ids = self.project.ids();
        Ok(ids.into_iter().find(|id| self.project.entry_file(id).as_deref() == Some(path)).map(|i| i.to_string()))
    }

    fn entry_path(&mut self, id: &str) -> BResult<Option<Utf8PathBuf>> {
        Ok(self.project.entry_file(&EntryId::new(id)))
    }
}

fn to_diag(d: helia_build::EntryDiagnostic) -> Diag {
    Diag {
        entry: d.entry.map(|e| e.to_string()),
        code: d.diagnostic.code.to_string(),
        severity: d.diagnostic.severity,
        message: d.diagnostic.message,
        notes: d.diagnostic.notes,
        span: d.diagnostic.span.map(|s| (s.entry.to_string(), s.range)),
    }
}
