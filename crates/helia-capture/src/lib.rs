//! Code captures for the Helianthus compiler (docs/manual/captures.md).
//!
//! A capture takes (part of) a file from a plain directory, a local git
//! repository, a local jujutsu repository, or a remote git repository, and
//! snapshots the full file into the content store so builds are hermetic.
//!
//! | Source | Unpinned (`rev: none`) | Pinned (`rev: ..`) |
//! |---|---|---|
//! | path | file on disk; fingerprint = content hash | E-CAPTURE |
//! | git | working tree, as a path | commit via `git`; resolution cached forever |
//! | jj | working copy, as a path | change ID resolved to a commit on every build |
//! | remote | E-CAPTURE (must name a branch or commit) | commit from the mirror; branch from `helia capture refresh` |
//!
//! [`Capturer::resolve`] never touches the network. Remote mirrors are only
//! created and updated by [`Capturer::refresh`].
//!
//! Store layout used by this crate (all in [`helia_store::Store`]):
//!
//! - objects: full-file snapshots (the record's `hash`).
//! - keyed namespace `capture`:
//!   - `(source, path, rev)` → JSON [`RevRecord`] (`commit`, `hash`): the last
//!     resolution of a request. Git revisions are immutable, so for git this is
//!     a permanent cache; for jj and unpinned sources it is the hermetic
//!     fallback used when the repository is absent.
//!   - `(source, path, commit)` → the snapshot bytes at that commit.
//! - keyed namespace `capture-branch`: `(url, branch)` → JSON
//!   [`BranchRecord`], written only by `refresh`.
//! - keyed namespace `capture-remote`: `url` → the URL, so a bare
//!   `helia capture refresh` knows which remotes the project uses.

mod select;
mod vcs;

use std::io;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use helia_core::config::CapturesSection;
use helia_core::{CaptureRecord, CaptureRequest, CaptureSource, Diagnostic, Hash, Selector, codes};
use helia_store::Store;
use serde::{Deserialize, Serialize};

pub use select::{infer_lang, select};
use vcs::GitAt;

/// Keyed-store namespace for resolutions and per-commit snapshots.
pub const NS_CAPTURE: &str = "capture";
/// Keyed-store namespace for remote branch resolutions (written by refresh).
pub const NS_BRANCH: &str = "capture-branch";
/// Keyed-store namespace listing the remote sources seen by `resolve`.
pub const NS_REMOTE: &str = "capture-remote";

pub(crate) fn err(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(codes::E_CAPTURE, msg)
}

fn io_err(what: &str, e: io::Error) -> Diagnostic {
    err(format!("{what}: {e}"))
}

/// What kind of source a capture reads from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A plain directory.
    Path,
    /// Inside a git working tree (`.git` directory or file).
    Git,
    /// Inside a jujutsu workspace (`.jj` directory; checked before `.git`, so
    /// colocated repositories are jujutsu).
    Jj,
    /// A URL (`https://`, `http://`, `git@`, `ssh://`, `file://`).
    Remote,
}

/// Classify a capture source. Local sources are `~`-expanded and resolved
/// relative to `project_root`; then the directory and its ancestors are
/// searched for `.jj` (jujutsu) or `.git` (git).
pub fn detect(source: &CaptureSource, project_root: &Utf8Path) -> SourceKind {
    if source.is_remote() {
        return SourceKind::Remote;
    }
    locate(&expand_source(&source.0, project_root)).0
}

/// Expand `~` / `~/..` (from `$HOME`) and resolve relative sources against
/// the project root. Existing directories are canonicalized.
pub fn expand_source(source: &str, project_root: &Utf8Path) -> Utf8PathBuf {
    let home = || std::env::var("HOME").map(Utf8PathBuf::from).unwrap_or_else(|_| Utf8PathBuf::from("/"));
    let p = if source == "~" {
        home()
    } else if let Some(rest) = source.strip_prefix("~/") {
        home().join(rest)
    } else {
        let p = Utf8PathBuf::from(source);
        if p.is_absolute() { p } else { project_root.join(p) }
    };
    std::fs::canonicalize(&p).ok().and_then(|c| Utf8PathBuf::try_from(c).ok()).unwrap_or(p)
}

/// Walk up from `dir`: returns the kind and the repository root, if any.
fn locate(dir: &Utf8Path) -> (SourceKind, Option<Utf8PathBuf>) {
    for anc in dir.ancestors() {
        if anc.join(".jj").is_dir() {
            return (SourceKind::Jj, Some(anc.to_owned()));
        }
        if anc.join(".git").exists() {
            return (SourceKind::Git, Some(anc.to_owned()));
        }
    }
    (SourceKind::Path, None)
}

/// Lexically normalize a relative path; `None` if it is absolute or escapes
/// its base with `..`.
fn normalize_rel(p: &Utf8Path) -> Option<Utf8PathBuf> {
    let mut out: Vec<&str> = Vec::new();
    for c in p.components() {
        match c {
            Utf8Component::Normal(s) => out.push(s),
            Utf8Component::CurDir => {}
            Utf8Component::ParentDir => {
                out.pop()?;
            }
            Utf8Component::RootDir | Utf8Component::Prefix(_) => return None,
        }
    }
    Some(out.join("/").into())
}

/// A branch (or tag) resolution recorded by `helia capture refresh` for a remote
/// source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchRecord {
    pub source: String,
    pub branch: String,
    pub commit: String,
}

/// The last resolution of a `(source, path, rev)` request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevRecord {
    pub commit: Option<String>,
    /// Hex BLAKE3 of the full file snapshot.
    pub hash: String,
}

/// One branch resolution changed by [`Capturer::refresh`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshChange {
    pub source: CaptureSource,
    /// Branch or tag name.
    pub branch: String,
    /// Previously recorded commit (`None` if newly recorded).
    pub old: Option<String>,
    pub new: String,
}

/// The resolution of a request before selection.
struct Core {
    commit: Option<String>,
    hash: Hash,
    stale: Option<bool>,
    /// Full file text, when it was just read (otherwise loaded from the store).
    content: Option<String>,
    /// Path used in forge URLs (repository-relative for repositories).
    url_path: Utf8PathBuf,
    /// Absolute path of the local file, for `file://` URLs.
    local_file: Option<Utf8PathBuf>,
    remote: bool,
}

/// Resolves captures against the local disk, repositories, mirrors and the
/// content store. Cheap to clone; `Send + Sync`.
#[derive(Clone, Debug)]
pub struct Capturer {
    store: Store,
    project_root: Utf8PathBuf,
    cfg: CapturesSection,
}

impl Capturer {
    pub fn new(store: Store, project_root: Utf8PathBuf, cfg: CapturesSection) -> Self {
        Self { store, project_root, cfg }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Resolve a capture during a build. Never touches the network: remote
    /// sources resolve from the local mirror and the branch resolutions
    /// recorded by [`refresh`](Self::refresh), or from earlier snapshots.
    ///
    /// Record fields: `commit` is `None` for unpinned sources (the text comes
    /// from the working copy, which need not equal any commit); `stale` is
    /// `Some(_)` when the local working copy is present (always `Some(false)`
    /// for unpinned sources, which are re-snapshotted on each resolution;
    /// `Some(true)` for a pinned source whose working-copy file differs from
    /// the pinned snapshot, or an unpinned file that was deleted) and `None`
    /// when the repository is absent or the source is remote.
    pub fn resolve(&self, req: &CaptureRequest) -> Result<CaptureRecord, Diagnostic> {
        let core = self.core(req, true)?;
        let full = match core.content {
            Some(ref t) => t.clone(),
            None => self.store.get_string(&core.hash).ok_or_else(|| {
                err(format!(
                    "snapshot {} of capture `{}` / `{}` is missing from the store",
                    core.hash.to_hex(),
                    req.source.0,
                    req.path
                ))
            })?,
        };
        let (text, start_line) = select::select(&full, &req.selector)?;
        let n = text.lines().count().max(1) as u32;
        let end_line = start_line + n - 1;
        let url = self.url(req, &core, start_line, end_line);
        let lang = req.lang.clone().or_else(|| infer_lang(req.path.as_str()));
        Ok(CaptureRecord {
            source: req.source.clone(),
            path: req.path.clone(),
            rev: req.rev.clone(),
            commit: core.commit,
            text: text.into(),
            hash: core.hash,
            stale: core.stale,
            url,
            lang,
            start_line,
        })
    }

    /// Fingerprint for the build graph: covers the request, the resolved
    /// commit, the snapshot hash and the staleness bit. For unpinned sources
    /// this reads and hashes the file (nothing is written); for pinned git
    /// sources it is a store lookup plus hashing the working-copy file; for
    /// jj it runs one `jj log`.
    pub fn fingerprint(&self, req: &CaptureRequest) -> Result<Hash, Diagnostic> {
        let core = self.core(req, false)?;
        let req_json = serde_json::to_vec(req).unwrap_or_default();
        let stale = match core.stale {
            None => "none",
            Some(true) => "stale",
            Some(false) => "fresh",
        };
        Ok(Hash::of_parts([
            b"fx-capture/fingerprint/v1".as_slice(),
            &req_json,
            core.commit.as_deref().unwrap_or("").as_bytes(),
            core.hash.as_bytes(),
            stale.as_bytes(),
        ]))
    }

    /// Paths the daemon should watch for this request: the local file for
    /// every local source (unpinned: its content; pinned: its staleness),
    /// plus `.jj/repo/op_heads` for pinned jj sources (a rewrite of the change
    /// moves its commit). Remote sources: none.
    pub fn watch_paths(&self, req: &CaptureRequest) -> Vec<Utf8PathBuf> {
        if req.source.is_remote() {
            return vec![];
        }
        let dir = expand_source(&req.source.0, &self.project_root);
        let (kind, root) = locate(&dir);
        let mut out = vec![dir.join(&req.path)];
        if let (SourceKind::Jj, Some(root), Some(_)) = (kind, root, &req.rev) {
            out.push(root.join(".jj").join("repo").join("op_heads"));
        }
        out
    }

    /// `helia capture refresh [SOURCE]`: clone or fetch remote mirrors and record
    /// the commit of every branch and tag. With `None`, refreshes every remote
    /// seen by `resolve` or a previous refresh. Local sources need no refresh
    /// (they resolve at build time), so a local `source` returns no changes.
    /// Returns the recorded resolutions that changed, sorted.
    pub fn refresh(&self, source: Option<&CaptureSource>) -> Result<Vec<RefreshChange>, Diagnostic> {
        let sources: Vec<String> = match source {
            Some(s) if s.is_remote() => vec![s.0.clone()],
            Some(_) => return Ok(vec![]),
            None => self.known_remotes(),
        };
        let mut changes = Vec::new();
        for url in sources {
            self.register_remote(&url)?;
            let mirror = self.mirror_path(&url);
            vcs::sync_mirror(&url, &mirror)
                .map_err(|e| err(format!("could not refresh the mirror of `{url}`: {e}")))?;
            let refs = vcs::mirror_refs(&mirror).map_err(|e| err(format!("could not list refs of `{url}`: {e}")))?;
            for (branch, commit) in refs {
                let old = self.branch_record(&url, &branch).map(|b| b.commit);
                if old.as_deref() == Some(commit.as_str()) {
                    continue;
                }
                let rec = BranchRecord { source: url.clone(), branch: branch.clone(), commit: commit.clone() };
                let bytes = serde_json::to_vec(&rec).expect("serializable");
                self.store
                    .put_keyed(NS_BRANCH, &branch_key(&url, &branch), &bytes)
                    .map_err(|e| io_err("could not record branch resolution", e))?;
                changes.push(RefreshChange { source: CaptureSource(url.clone()), branch, old, new: commit });
            }
        }
        changes.sort_by(|a, b| (&a.source, &a.branch).cmp(&(&b.source, &b.branch)));
        Ok(changes)
    }

    /// Apply a selector to text. See the free function [`select()`] for the semantics.
    /// The returned start line is 1-based and relative to `text`.
    pub fn select(text: &str, sel: &Selector) -> Result<(String, u32), Diagnostic> {
        select::select(text, sel)
    }

    /// The bare mirror directory for a remote URL.
    pub fn mirror_path(&self, url: &str) -> Utf8PathBuf {
        let mut name: String =
            url.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
        name.truncate(80);
        let h = Hash::of(url.as_bytes()).to_hex();
        self.store.mirrors_dir().join(format!("{}-{}", name.trim_matches('_'), &h[..12]))
    }

    /// Remote sources known to the store (seen by `resolve` or `refresh`).
    pub fn known_remotes(&self) -> Vec<String> {
        let mut v: Vec<String> =
            self.store.keyed_objects(NS_REMOTE).iter().filter_map(|h| self.store.get_string(h)).collect();
        v.sort();
        v.dedup();
        v
    }

    // ------------------------------------------------------------ internals

    fn core(&self, req: &CaptureRequest, write: bool) -> Result<Core, Diagnostic> {
        if req.path.is_absolute() {
            return Err(err(format!("capture path `{}` must be relative to the source", req.path)));
        }
        if let Some(rev) = &req.rev
            && (rev.is_empty() || rev.starts_with('-') || rev.contains(char::is_whitespace))
        {
            return Err(err(format!("invalid capture revision `{rev}`")));
        }
        if req.source.is_remote() {
            return self.core_remote(req, write);
        }
        let dir = expand_source(&req.source.0, &self.project_root);
        let local_file = dir.join(&req.path);
        if !dir.is_dir() {
            // Repository or directory absent: hermetic fallback.
            let rec = self.rev_record(req).ok_or_else(|| {
                err(format!(
                    "capture source `{}` not found (looked in {dir}) and no snapshot of `{}` is recorded in the store",
                    req.source.0, req.path
                ))
            })?;
            return self.core_from_record(rec, req.path.clone(), Some(local_file), None);
        }
        let (kind, root) = locate(&dir);
        match (&req.rev, kind, root) {
            (None, _, _) => self.core_unpinned(req, local_file, write),
            (Some(rev), SourceKind::Path, _) | (Some(rev), SourceKind::Remote, _) => Err(err(format!(
                "capture source `{}` is not a git or jujutsu repository, so `rev: \"{rev}\"` cannot be resolved",
                req.source.0
            ))),
            (Some(rev), kind, Some(root)) => {
                let rel = dir
                    .strip_prefix(&root)
                    .ok()
                    .and_then(|d| normalize_rel(&d.join(&req.path)))
                    .ok_or_else(|| err(format!("capture path `{}` escapes the repository at {root}", req.path)))?;
                if kind == SourceKind::Git {
                    self.core_git(req, rev, &root, rel, local_file)
                } else {
                    self.core_jj(req, rev, &root, rel, local_file)
                }
            }
            (Some(_), _, None) => unreachable!("repositories have roots"),
        }
    }

    fn core_from_record(
        &self,
        rec: RevRecord,
        url_path: Utf8PathBuf,
        local_file: Option<Utf8PathBuf>,
        stale: Option<bool>,
    ) -> Result<Core, Diagnostic> {
        let hash = Hash::from_hex(&rec.hash).ok_or_else(|| err("corrupt capture record in the store"))?;
        Ok(Core { commit: rec.commit, hash, stale, content: None, url_path, local_file, remote: false })
    }

    fn core_unpinned(&self, req: &CaptureRequest, file: Utf8PathBuf, write: bool) -> Result<Core, Diagnostic> {
        match std::fs::read(&file) {
            Ok(bytes) => {
                let text = utf8(bytes, &file)?;
                let hash = if write {
                    let h = self.store.put(text.as_bytes()).map_err(|e| io_err("could not snapshot capture", e))?;
                    self.write_rev_record(req, None, &h)?;
                    h
                } else {
                    Hash::of(text.as_bytes())
                };
                Ok(Core {
                    commit: None,
                    hash,
                    stale: Some(false),
                    content: Some(text),
                    url_path: req.path.clone(),
                    local_file: Some(file),
                    remote: false,
                })
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => match self.rev_record(req) {
                // The file was deleted but we have its last snapshot: the
                // working copy differs from it, so the capture is stale.
                Some(rec) => self.core_from_record(rec, req.path.clone(), Some(file), Some(true)),
                None => Err(err(format!("captured file `{}` not found at {file}", req.path))),
            },
            Err(e) => Err(io_err(&format!("could not read {file}"), e)),
        }
    }

    fn core_git(
        &self,
        req: &CaptureRequest,
        rev: &str,
        root: &Utf8Path,
        rel: Utf8PathBuf,
        local_file: Utf8PathBuf,
    ) -> Result<Core, Diagnostic> {
        // Git revisions are immutable: a recorded resolution is final.
        let (commit, hash, content) = match self.rev_record(req) {
            Some(rec) if rec.commit.is_some() => {
                let h = Hash::from_hex(&rec.hash).ok_or_else(|| err("corrupt capture record in the store"))?;
                (rec.commit.unwrap_or_default(), h, None)
            }
            _ => {
                let at = GitAt::WorkTree(root);
                let commit = vcs::git_resolve(at, rev)
                    .map_err(|e| err(format!("cannot resolve revision `{rev}` in git repository {root}: {e}")))?;
                let (h, text) = self.snapshot_commit(req, &commit, || vcs::git_blob(at, &commit, &rel), &rel)?;
                self.write_rev_record(req, Some(&commit), &h)?;
                (commit, h, text)
            }
        };
        let stale = Some(differs(&local_file, &hash));
        Ok(Core {
            commit: Some(commit),
            hash,
            stale,
            content,
            url_path: rel,
            local_file: Some(local_file),
            remote: false,
        })
    }

    fn core_jj(
        &self,
        req: &CaptureRequest,
        rev: &str,
        root: &Utf8Path,
        rel: Utf8PathBuf,
        local_file: Utf8PathBuf,
    ) -> Result<Core, Diagnostic> {
        let commit = vcs::jj_resolve(root, rev)
            .map_err(|e| err(format!("cannot resolve revision `{rev}` in jujutsu repository {root}: {e}")))?;
        let (hash, content) = self.snapshot_commit(req, &commit, || vcs::jj_blob(root, &commit, &rel), &rel)?;
        self.write_rev_record(req, Some(&commit), &hash)?;
        let stale = Some(differs(&local_file, &hash));
        Ok(Core {
            commit: Some(commit),
            hash,
            stale,
            content,
            url_path: rel,
            local_file: Some(local_file),
            remote: false,
        })
    }

    fn core_remote(&self, req: &CaptureRequest, write: bool) -> Result<Core, Diagnostic> {
        let url = &req.source.0;
        let Some(rev) = &req.rev else {
            return Err(err(format!("remote capture source `{url}` must name a branch or commit with `rev:`")));
        };
        let rel = normalize_rel(&req.path)
            .ok_or_else(|| err(format!("capture path `{}` escapes the repository", req.path)))?;
        if write {
            self.register_remote(url)?;
        }
        let mirror = self.mirror_path(url);
        let has_mirror = mirror.is_dir();
        let refresh_hint = "run `helia capture refresh` to fetch it";
        let commit = if let Some(b) = self.branch_record(url, rev) {
            b.commit
        } else if is_hex(rev) {
            if rev.len() == 40 {
                rev.to_ascii_lowercase()
            } else if has_mirror {
                vcs::git_resolve(GitAt::GitDir(&mirror), rev)
                    .map_err(|e| err(format!("commit `{rev}` not found in the mirror of `{url}`: {e}")))?
            } else if let Some(rec) = self.rev_record(req) {
                let mut core = self.core_from_record(rec, rel, None, None)?;
                core.remote = true;
                return Ok(core);
            } else {
                return Err(err(format!("remote capture source `{url}` has no local mirror; {refresh_hint}")));
            }
        } else if has_mirror {
            return Err(err(format!(
                "branch `{rev}` of remote capture source `{url}` has not been resolved; run `helia capture refresh`"
            ))
            .with_note("remote branches are resolved only by `helia capture refresh`, never during a build"));
        } else {
            return Err(err(format!("remote capture source `{url}` has no local mirror; {refresh_hint}")));
        };
        let (hash, content) = match self.store.lookup_keyed(NS_CAPTURE, &commit_key(req, &commit)) {
            Some(h) => (h, None),
            None if has_mirror => {
                self.snapshot_commit(req, &commit, || vcs::git_blob(GitAt::GitDir(&mirror), &commit, &rel), &rel)?
            }
            None => return Err(err(format!("remote capture source `{url}` has no local mirror; {refresh_hint}"))),
        };
        self.write_rev_record(req, Some(&commit), &hash)?;
        Ok(Core { commit: Some(commit), hash, stale: None, content, url_path: rel, local_file: None, remote: true })
    }

    /// Snapshot `rel` at `commit`, reusing an earlier snapshot of the same
    /// `(source, path, commit)`.
    fn snapshot_commit(
        &self,
        req: &CaptureRequest,
        commit: &str,
        read: impl FnOnce() -> Result<Vec<u8>, String>,
        rel: &Utf8Path,
    ) -> Result<(Hash, Option<String>), Diagnostic> {
        let key = commit_key(req, commit);
        if let Some(h) = self.store.lookup_keyed(NS_CAPTURE, &key) {
            return Ok((h, None));
        }
        let bytes = read().map_err(|e| err(format!("cannot read `{rel}` at commit {commit}: {e}")))?;
        let text = utf8(bytes, rel)?;
        let h = self
            .store
            .put_keyed(NS_CAPTURE, &key, text.as_bytes())
            .map_err(|e| io_err("could not snapshot capture", e))?;
        Ok((h, Some(text)))
    }

    fn rev_record(&self, req: &CaptureRequest) -> Option<RevRecord> {
        let rec: RevRecord = serde_json::from_slice(&self.store.get_keyed(NS_CAPTURE, &rev_key(req))?).ok()?;
        let h = Hash::from_hex(&rec.hash)?;
        self.store.contains(&h).then_some(rec)
    }

    fn write_rev_record(&self, req: &CaptureRequest, commit: Option<&str>, hash: &Hash) -> Result<(), Diagnostic> {
        let rec = RevRecord { commit: commit.map(str::to_owned), hash: hash.to_hex() };
        if self.rev_record(req).as_ref() == Some(&rec) {
            return Ok(());
        }
        let bytes = serde_json::to_vec(&rec).expect("serializable");
        self.store.put_keyed(NS_CAPTURE, &rev_key(req), &bytes).map_err(|e| io_err("could not record capture", e))?;
        Ok(())
    }

    fn branch_record(&self, url: &str, branch: &str) -> Option<BranchRecord> {
        serde_json::from_slice(&self.store.get_keyed(NS_BRANCH, &branch_key(url, branch))?).ok()
    }

    fn register_remote(&self, url: &str) -> Result<(), Diagnostic> {
        let key = Hash::of_parts([b"fx-capture/remote/v1".as_slice(), url.as_bytes()]);
        if self.store.lookup_keyed(NS_REMOTE, &key).is_none() {
            self.store.put_keyed(NS_REMOTE, &key, url.as_bytes()).map_err(|e| io_err("could not record remote", e))?;
        }
        Ok(())
    }

    fn url(&self, req: &CaptureRequest, core: &Core, start: u32, end: u32) -> Option<String> {
        let commit = core.commit.as_deref().or(req.rev.as_deref()).unwrap_or("HEAD");
        if let Some(tpl) = self.cfg.forge_url.get(&req.source.0) {
            return Some(
                tpl.replace("{commit}", commit)
                    .replace("{path}", core.url_path.as_str())
                    .replace("{start}", &start.to_string())
                    .replace("{end}", &end.to_string()),
            );
        }
        if core.remote {
            return forge_guess(&req.source.0, commit, core.url_path.as_str(), start, end);
        }
        core.local_file.as_ref().map(|f| format!("file://{f}"))
    }
}

fn utf8(bytes: Vec<u8>, what: &Utf8Path) -> Result<String, Diagnostic> {
    String::from_utf8(bytes).map_err(|_| err(format!("captured file `{what}` is not UTF-8 text")))
}

/// Does the working-copy file differ from the snapshot? A missing file differs.
fn differs(file: &Utf8Path, hash: &Hash) -> bool {
    std::fs::read(file).map(|b| Hash::of(&b) != *hash).unwrap_or(true)
}

fn is_hex(s: &str) -> bool {
    (7..=40).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn rev_key(req: &CaptureRequest) -> Hash {
    Hash::of_parts([
        b"fx-capture/rev/v1".as_slice(),
        req.source.0.as_bytes(),
        req.path.as_str().as_bytes(),
        req.rev.as_deref().unwrap_or("").as_bytes(),
    ])
}

fn commit_key(req: &CaptureRequest, commit: &str) -> Hash {
    Hash::of_parts([
        b"fx-capture/commit/v1".as_slice(),
        req.source.0.as_bytes(),
        req.path.as_str().as_bytes(),
        commit.as_bytes(),
    ])
}

fn branch_key(url: &str, branch: &str) -> Hash {
    Hash::of_parts([b"fx-capture/branch/v1".as_slice(), url.as_bytes(), branch.as_bytes()])
}

/// Best-effort GitHub / GitLab blob URL for a remote.
fn forge_guess(url: &str, commit: &str, path: &str, start: u32, end: u32) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .or_else(|| url.strip_prefix("ssh://"))
        .map(|r| r.split_once('@').filter(|(u, _)| !u.contains('/')).map(|(_, h)| h).unwrap_or(r).to_string())
        .or_else(|| url.strip_prefix("git@").map(|r| r.replacen(':', "/", 1)))?;
    let (host, repo) = rest.split_once('/')?;
    let host = host.split(':').next().unwrap_or(host);
    let repo = repo.trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    match host {
        "github.com" => Some(format!("https://github.com/{repo}/blob/{commit}/{path}#L{start}-L{end}")),
        "gitlab.com" => Some(format!("https://gitlab.com/{repo}/-/blob/{commit}/{path}#L{start}-{end}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_guesses() {
        let g = |u| forge_guess(u, "abc", "src/A.agda", 1, 3);
        let gh = Some("https://github.com/u/r/blob/abc/src/A.agda#L1-L3".to_string());
        assert_eq!(g("https://github.com/u/r.git"), gh);
        assert_eq!(g("https://github.com/u/r"), gh);
        assert_eq!(g("git@github.com:u/r.git"), gh);
        assert_eq!(g("ssh://git@github.com/u/r.git"), gh);
        assert_eq!(
            g("https://gitlab.com/g/s/r.git").as_deref(),
            Some("https://gitlab.com/g/s/r/-/blob/abc/src/A.agda#L1-3")
        );
        assert_eq!(g("https://example.org/r.git"), None);
        assert_eq!(g("file:///tmp/r.git"), None);
    }

    #[test]
    fn normalization() {
        assert_eq!(normalize_rel("a/./b/../c".into()).unwrap(), Utf8PathBuf::from("a/c"));
        assert_eq!(normalize_rel("".into()).unwrap(), Utf8PathBuf::from(""));
        assert!(normalize_rel("../x".into()).is_none());
        assert!(normalize_rel("/x".into()).is_none());
    }

    #[test]
    fn hex_detection() {
        assert!(is_hex("deadbeef"));
        assert!(!is_hex("main"));
        assert!(!is_hex("abc"));
        assert!(!is_hex(&"a".repeat(41)));
    }

    #[test]
    fn tilde_and_relative_expansion() {
        let root = Utf8Path::new("/nonexistent-project");
        assert_eq!(expand_source("src", root), Utf8PathBuf::from("/nonexistent-project/src"));
        assert_eq!(expand_source("/abs/nope", root), Utf8PathBuf::from("/abs/nope"));
        if let Ok(home) = std::env::var("HOME") {
            let e = expand_source("~/definitely-missing-helia-dir", root);
            assert_eq!(e, Utf8PathBuf::from(home).join("definitely-missing-helia-dir"));
        }
    }

    #[test]
    fn remote_detection() {
        let root = Utf8Path::new("/");
        for s in ["https://x/y", "http://x/y", "git@github.com:a/b", "ssh://h/r", "file:///tmp/r"] {
            assert_eq!(detect(&CaptureSource(s.into()), root), SourceKind::Remote);
        }
    }

    #[test]
    fn capturer_is_send_sync() {
        fn check<T: Send + Sync>() {}
        check::<Capturer>();
    }
}
