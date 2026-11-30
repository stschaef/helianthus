//! A replica: the workspace document bridged to a directory of plain files.
//!
//! For every synced file the replica keeps a *base*: the content the file
//! and the document last agreed on, with the document's frontiers at that
//! moment. A change on disk is merged as an edit from the base, so it
//! composes with remote edits made since (a three-way merge done by the
//! CRDT, not a diff against whatever the document says now). A remote
//! change is written to disk only after any unsynced disk edit of the same
//! file has been merged first, so neither side is ever overwritten.
//!
//! Nothing is deleted outright: a file removed remotely goes to
//! `.helia/sync/trash/`, and a local file that differs from the remote one
//! when a replica first joins goes to `.helia/sync/conflicts/`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use camino::{Utf8Path, Utf8PathBuf};
use std::io::{Read, Write};

use loro::{ExportMode, Frontiers, LoroDoc, UpdateOptions, VersionVector};
use serde::{Deserialize, Serialize};

use crate::doc::{Entry, Workspace, key_for, key_of_text_name};
use crate::filter::{Filter, is_text};

pub fn hash(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn random_peer() -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("system randomness");
    // Loro reserves u64::MAX.
    u64::from_le_bytes(b) & (u64::MAX >> 1)
}

/// A relative path that can be written safely under the root.
pub fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains('\0')
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

#[derive(Clone, Debug)]
struct Base {
    key: String,
    hash: String,
    frontiers: Frontiers,
    /// The base content of a text file, when known (not persisted).
    text: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct BaseRecord {
    k: String,
    h: String,
    f: String,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    /// Whether this replica has the document: the server from its first
    /// scan, a client from its first import of the server's state.
    joined: bool,
    bases: BTreeMap<String, BaseRecord>,
}

/// What a call changed, for the caller to report.
#[derive(Default, Debug)]
pub struct Changes {
    pub written: Vec<String>,
    pub removed: Vec<String>,
    pub conflicts: Vec<String>,
    /// Blob hashes the replica needs and does not have.
    pub wanted: Vec<String>,
}

pub struct Replica {
    pub root: Utf8PathBuf,
    pub ws: Workspace,
    pub device: String,
    bases: BTreeMap<String, Base>,
    filter: Filter,
    joined: bool,
    pending_blobs: HashMap<String, Vec<u8>>,
    new_blobs: Vec<String>,
    dirty: bool,
    /// Record blobs added locally for [`Replica::take_new_blobs`] (a
    /// client pushes them; the server answers `want`s instead).
    pub track_new_blobs: bool,
    /// The operation log (see [`Replica::open`]) and what it holds.
    log: Option<std::fs::File>,
    logged_vv: VersionVector,
    /// Keys whose text changed since the last materialize (from the
    /// document's events), so only those files are looked at.
    changed: Arc<Mutex<BTreeSet<String>>>,
    full_check: bool,
    _events: loro::Subscription,
    /// Recent bases per path, for [`Replica::edit_from`].
    history: HashMap<String, std::collections::VecDeque<(String, Frontiers)>>,
    /// Inside a whole-tree scan: operations reach the log once, at the end,
    /// not once per file (an fsync per file is minutes on a spinning disk).
    /// Safe, because nothing is sent before the scan returns.
    defer_log: bool,
    /// The last editor edit applied per path (base hash, text hash): the
    /// same edit sent twice is applied once.
    last_edit: HashMap<String, (String, String)>,
}

const LOG_UPDATES: u8 = 1;
const LOG_BASE: u8 = 2;
const LOG_UNBASE: u8 = 3;
const LOG_JOINED: u8 = 4;

#[derive(Serialize, Deserialize)]
struct BaseLog {
    p: String,
    #[serde(flatten)]
    r: BaseRecord,
}

/// Records of `ops.log`: a u32 length (little-endian), a tag, the payload.
/// A torn last record (a crash mid-write) is ignored.
fn read_log(bytes: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut i = 0;
    while i + 5 <= bytes.len() {
        let n = u32::from_le_bytes(bytes[i..i + 4].try_into().expect("4 bytes")) as usize;
        let tag = bytes[i + 4];
        if i + 5 + n > bytes.len() {
            break;
        }
        out.push((tag, &bytes[i + 5..i + 5 + n]));
        i += 5 + n;
    }
    out
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn write_atomic(path: &Utf8Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = Utf8PathBuf::from(format!("{path}.helia-sync-tmp"));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

impl Replica {
    pub fn state_dir(root: &Utf8Path) -> Utf8PathBuf {
        root.join(".helia/sync")
    }

    /// Open the replica of `root`, loading saved state: the last snapshot
    /// (`doc.loro`, `state.json`) and the operation log written since
    /// (`ops.log`). Every operation reaches the log, synced to disk, before
    /// any file is written for it or it is sent anywhere, so a crash never
    /// loses an operation another device has, which would otherwise come
    /// back twice.
    pub fn open(root: &Utf8Path, device: &str) -> io::Result<Replica> {
        let dir = Self::state_dir(root);
        let doc = LoroDoc::new();
        if let Ok(bytes) = std::fs::read(dir.join("doc.loro")) {
            doc.import(&bytes).map_err(|e| io::Error::other(format!("{dir}/doc.loro: {e}")))?;
        }
        doc.set_peer_id(random_peer()).map_err(io::Error::other)?;
        let mut state: State = std::fs::read(dir.join("state.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut log_bytes = Vec::new();
        if let Ok(mut f) = std::fs::File::open(dir.join("ops.log")) {
            f.read_to_end(&mut log_bytes)?;
        }
        for (tag, payload) in read_log(&log_bytes) {
            match tag {
                LOG_UPDATES => {
                    let _ = doc.import(payload);
                }
                LOG_BASE => {
                    if let Ok(b) = serde_json::from_slice::<BaseLog>(payload) {
                        state.bases.insert(b.p, b.r);
                    }
                }
                LOG_UNBASE => {
                    state.bases.remove(String::from_utf8_lossy(payload).as_ref());
                }
                LOG_JOINED => state.joined = true,
                _ => {}
            }
        }
        doc.commit();
        let mut bases = BTreeMap::new();
        for (p, r) in state.bases {
            let Ok(f) = B64.decode(&r.f) else { continue };
            let Ok(frontiers) = Frontiers::decode(&f) else { continue };
            bases.insert(p, Base { key: r.k, hash: r.h, frontiers, text: None });
        }
        std::fs::create_dir_all(&dir)?;
        let log = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("ops.log"))?;
        let logged_vv = doc.oplog_vv();
        let changed = Arc::new(Mutex::new(BTreeSet::new()));
        let sink = changed.clone();
        let events = doc.subscribe_root(Arc::new(move |e| {
            let mut set = sink.lock().unwrap_or_else(|e| e.into_inner());
            for ev in e.events {
                if let loro::ContainerID::Root { name, .. } = ev.target
                    && let Some(k) = key_of_text_name(name.as_str())
                {
                    set.insert(k);
                }
            }
        }));
        Ok(Replica {
            root: root.to_owned(),
            ws: Workspace::from_doc(doc),
            device: device.to_string(),
            bases,
            filter: Filter::new(root),
            joined: state.joined,
            pending_blobs: HashMap::new(),
            new_blobs: Vec::new(),
            dirty: false,
            track_new_blobs: true,
            log: Some(log),
            logged_vv,
            changed,
            full_check: true,
            _events: events,
            history: HashMap::new(),
            last_edit: HashMap::new(),
            defer_log: false,
        })
    }

    fn append(&mut self, tag: u8, payload: &[u8]) -> io::Result<()> {
        if let Some(f) = &mut self.log {
            let mut rec = Vec::with_capacity(payload.len() + 5);
            rec.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            rec.push(tag);
            rec.extend_from_slice(payload);
            f.write_all(&rec)?;
        }
        Ok(())
    }

    /// Append the operations the log lacks and sync it to disk.
    fn log_doc(&mut self) -> io::Result<()> {
        if self.defer_log {
            return Ok(());
        }
        self.ws.doc.commit();
        let vv = self.ws.doc.oplog_vv();
        if self.logged_vv.includes_vv(&vv) {
            return Ok(());
        }
        let u = self.ws.doc.export(ExportMode::updates(&self.logged_vv)).map_err(io::Error::other)?;
        self.append(LOG_UPDATES, &u)?;
        if let Some(f) = &self.log {
            f.sync_data()?;
        }
        self.logged_vv = vv;
        Ok(())
    }

    fn put_base(&mut self, path: &str, b: Base) {
        let ring = self.history.entry(path.to_string()).or_default();
        ring.push_back((b.hash.clone(), b.frontiers.clone()));
        if ring.len() > 64 {
            ring.pop_front();
        }
        let rec = BaseLog {
            p: path.to_string(),
            r: BaseRecord { k: b.key.clone(), h: b.hash.clone(), f: B64.encode(b.frontiers.encode()) },
        };
        if let Ok(j) = serde_json::to_vec(&rec) {
            let _ = self.append(LOG_BASE, &j);
        }
        self.bases.insert(path.to_string(), b);
        self.dirty = true;
    }

    fn remove_base(&mut self, path: &str) -> Option<Base> {
        let b = self.bases.remove(path)?;
        let _ = self.append(LOG_UNBASE, path.as_bytes());
        self.dirty = true;
        Some(b)
    }

    pub fn joined(&self) -> bool {
        self.joined
    }

    /// Mark the replica as holding the document (see [`State::joined`]).
    pub fn set_joined(&mut self) {
        if !self.joined {
            self.joined = true;
            let _ = self.append(LOG_JOINED, b"");
            self.dirty = true;
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn tracked(&self) -> usize {
        self.bases.len()
    }

    /// Write the document and the bases to `.helia/sync/`.
    pub fn save(&mut self) -> io::Result<()> {
        self.ws.doc.commit();
        let dir = Self::state_dir(&self.root);
        std::fs::create_dir_all(&dir)?;
        let snap = self.ws.doc.export(ExportMode::Snapshot).map_err(io::Error::other)?;
        write_atomic(&dir.join("doc.loro"), &snap)?;
        let state = State {
            joined: self.joined,
            bases: self
                .bases
                .iter()
                .map(|(p, b)| {
                    (p.clone(), BaseRecord { k: b.key.clone(), h: b.hash.clone(), f: B64.encode(b.frontiers.encode()) })
                })
                .collect(),
        };
        write_atomic(&dir.join("state.json"), &serde_json::to_vec(&state).map_err(io::Error::other)?)?;
        // Both are on disk: the log starts over.
        if let Some(f) = &self.log {
            f.sync_all()?;
            f.set_len(0)?;
        }
        self.logged_vv = self.ws.doc.oplog_vv();
        self.dirty = false;
        Ok(())
    }

    fn commit(&mut self) {
        self.ws.name_peer(&self.device);
        self.ws.doc.commit();
        self.dirty = true;
    }

    fn set_base(&mut self, path: &str, key: &str, hash: String, text: Option<String>) {
        let frontiers = self.ws.doc.oplog_frontiers();
        self.put_base(path, Base { key: key.to_string(), hash, frontiers, text });
    }

    fn text_at(&self, key: &str, frontiers: &Frontiers) -> Option<String> {
        let fork = self.ws.doc.fork_at(frontiers).ok()?;
        Some(Workspace::from_doc(fork).text_of(key))
    }

    /// The key the file at `rel` syncs under.
    fn key_of(&self, rel: &str) -> String {
        if let Some(b) = self.bases.get(rel) {
            return b.key.clone();
        }
        let k = key_for(rel);
        // Two files with one helia ID (an error helia reports anyway): the
        // second syncs by path rather than fighting over one entry.
        if let Some(e) = self.ws.entry(&k)
            && e.path() != rel
            && self.bases.get(e.path()).is_some_and(|b| b.key == k)
            && self.root.join(e.path()).exists()
        {
            return format!("p:{rel}");
        }
        k
    }

    /// The old path of a file this replica just moved to `rel`: the
    /// document has `key` at another path, which this replica synced and
    /// which is gone from disk.
    fn moved_from(&self, rel: &str, key: &str) -> Option<String> {
        let old = self.ws.entry(key)?.path().to_string();
        (old != rel && self.bases.get(&old).is_some_and(|b| b.key == key) && !self.root.join(&old).exists())
            .then_some(old)
    }

    fn conflict_copy(&self, rel: &str, bytes: &[u8], ch: &mut Changes) -> io::Result<()> {
        let dest = Self::state_dir(&self.root).join(format!("conflicts/{}/{rel}", now()));
        write_atomic(&dest, bytes)?;
        ch.conflicts.push(rel.to_string());
        Ok(())
    }

    /// Bring the document up to date with the file at `rel` (relative to the
    /// root): a creation, an edit or a deletion.
    pub fn sync_path(&mut self, rel: &str, ch: &mut Changes) -> io::Result<()> {
        if !self.joined || !safe_path(rel) || !self.filter.includes(rel, false) {
            return Ok(());
        }
        let abs = self.root.join(rel);
        if abs.is_dir() {
            return self.scan_dir(rel, ch);
        }
        let bytes = match std::fs::read(&abs) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.local_delete(rel);
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let h = hash(&bytes);
        if self.bases.get(rel).is_some_and(|b| b.hash == h) {
            return Ok(());
        }
        let key = self.key_of(rel);
        self.ws.doc.commit();
        if is_text(rel, &bytes) {
            let new = String::from_utf8(bytes).expect("checked by is_text");
            let text = self.ws.text(&key);
            match self.bases.get(rel).cloned() {
                Some(_) if text.to_string() == new => {
                    // The document already says this (a base not yet saved
                    // when the replica stopped): nothing to merge.
                }
                Some(base) => self.merge_from(&key, &base, &new)?,
                None if self.moved_from(rel, &key).is_some() => {
                    // A local move seen before the old path's deletion: an
                    // edit from the old path's base, not a conflict.
                    let old = self.moved_from(rel, &key).expect("checked");
                    let base = self.remove_base(&old).expect("checked");
                    self.merge_from(&key, &base, &new)?;
                }
                None => {
                    let remote = self.ws.entry(&key).filter(|e| matches!(e, Entry::Text { .. }));
                    let current = text.to_string();
                    if remote.is_some() && current != new {
                        // Both sides have this file and no common base (a
                        // replica joining, or the same file created on two
                        // devices): the document wins, the local copy is kept.
                        self.conflict_copy(rel, new.as_bytes(), ch)?;
                        write_atomic(&abs, current.as_bytes())?;
                        ch.written.push(rel.to_string());
                    } else if current != new {
                        let _ = text.update(&new, UpdateOptions::default());
                    }
                }
            }
            self.ws.set_entry(&key, &Entry::Text { path: rel.to_string() });
            self.commit();
            self.log_doc()?;
            let merged = text.to_string();
            if merged != new {
                write_atomic(&abs, merged.as_bytes())?;
                if !ch.written.iter().any(|w| w == rel) {
                    ch.written.push(rel.to_string());
                }
            }
            let mh = hash(merged.as_bytes());
            self.set_base(rel, &key, mh, Some(merged));
        } else {
            let size = bytes.len() as u64;
            self.ws.set_entry(&key, &Entry::Blob { path: rel.to_string(), hash: h.clone(), size });
            self.commit();
            self.log_doc()?;
            if self.track_new_blobs {
                self.new_blobs.push(h.clone());
            }
            self.set_base(rel, &key, h, None);
        }
        Ok(())
    }

    /// Apply `new` to the text of `key` as an edit made from `base`.
    fn merge_from(&mut self, key: &str, base: &Base, new: &str) -> io::Result<()> {
        let text = self.ws.text(key);
        let base_text = base.text.clone().or_else(|| self.text_at(key, &base.frontiers));
        let current = text.to_string();
        if current == new {
            return Ok(());
        }
        if base.frontiers == self.ws.doc.oplog_frontiers() || base_text.as_deref() == Some(&current) {
            let _ = text.update(new, UpdateOptions::default());
        } else {
            // Remote edits since the base: edit a fork at the base and merge
            // it in.
            let fork = self.ws.doc.fork_at(&base.frontiers).map_err(io::Error::other)?;
            fork.set_peer_id(random_peer()).map_err(io::Error::other)?;
            let _ = Workspace::from_doc(fork.clone()).text(key).update(new, UpdateOptions::default());
            fork.commit();
            let u = fork.export(ExportMode::updates(&self.ws.doc.oplog_vv())).map_err(io::Error::other)?;
            self.ws.doc.import(&u).map_err(io::Error::other)?;
        }
        Ok(())
    }

    /// An editor's buffer: `text`, edited from `base` (the content it last
    /// had from the replica). Merged with whatever happened since, written
    /// to disk, and returned for the editor to show. This is how Emacs edits
    /// a synced file without ever overwriting a remote change.
    pub fn edit_from(&mut self, rel: &str, base: &str, text: &str) -> io::Result<String> {
        if !self.joined || !safe_path(rel) || !self.filter.includes(rel, false) {
            return Err(io::Error::other(format!("{rel} is not synced")));
        }
        let mut ch = Changes::default();
        // A change on disk not yet seen by the watcher goes in first.
        self.sync_path(rel, &mut ch)?;
        let key = self.key_of(rel);
        let bh = hash(base.as_bytes());
        let th = hash(text.as_bytes());
        if self.last_edit.get(rel) == Some(&(bh.clone(), th.clone())) {
            return Ok(self.ws.text_of(&key));
        }
        let known = self
            .bases
            .get(rel)
            .filter(|b| b.hash == bh)
            .map(|b| b.frontiers.clone())
            .or_else(|| self.history.get(rel)?.iter().rev().find(|(h, _)| *h == bh).map(|(_, f)| f.clone()));
        let from = match known {
            Some(frontiers) => Base { key: key.clone(), hash: bh.clone(), frontiers, text: Some(base.to_string()) },
            None => {
                // A base this replica never had (an editor that kept a
                // buffer across a restart): merge from the current state and
                // keep the editor's text as a conflict copy.
                self.conflict_copy(rel, text.as_bytes(), &mut ch)?;
                let current = self.ws.text_of(&key);
                Base {
                    key: key.clone(),
                    hash: hash(current.as_bytes()),
                    frontiers: self.ws.doc.oplog_frontiers(),
                    text: Some(current),
                }
            }
        };
        self.ws.doc.commit();
        self.merge_from(&key, &from, text)?;
        self.ws.set_entry(&key, &Entry::Text { path: rel.to_string() });
        self.commit();
        self.log_doc()?;
        let merged = self.ws.text_of(&key);
        let abs = self.root.join(rel);
        if std::fs::read(&abs).ok().as_deref() != Some(merged.as_bytes()) {
            write_atomic(&abs, merged.as_bytes())?;
        }
        let mh = hash(merged.as_bytes());
        self.set_base(rel, &key, mh, Some(merged.clone()));
        self.last_edit.insert(rel.to_string(), (bh, th));
        Ok(merged)
    }

    fn local_delete(&mut self, rel: &str) {
        let gone: Vec<String> =
            self.bases.keys().filter(|p| p.as_str() == rel || p.starts_with(&format!("{rel}/"))).cloned().collect();
        for p in gone {
            if self.root.join(&p).exists() {
                continue;
            }
            let b = self.remove_base(&p).expect("listed");
            if self.ws.entry(&b.key).is_some_and(|e| e.path() == p) {
                self.ws.remove_entry(&b.key);
            }
            self.commit();
        }
        let _ = self.log_doc();
    }

    fn scan_dir(&mut self, rel: &str, ch: &mut Changes) -> io::Result<()> {
        let start = if rel.is_empty() { self.root.clone() } else { self.root.join(rel) };
        let root = self.root.clone();
        let mut files = Vec::new();
        let walk = ignore::WalkBuilder::new(start.as_std_path())
            .hidden(false)
            .git_ignore(false)
            .git_exclude(false)
            .git_global(false)
            .ignore(false)
            .parents(false)
            .build();
        for e in walk.flatten() {
            let Ok(p) = Utf8PathBuf::from_path_buf(e.path().to_path_buf()) else { continue };
            let Ok(r) = p.strip_prefix(&root) else { continue };
            let dir = e.file_type().is_some_and(|t| t.is_dir());
            if !dir && self.filter.includes(r.as_str(), false) {
                files.push(r.to_string());
            }
        }
        for f in files {
            self.sync_path(&f, ch)?;
        }
        Ok(())
    }

    /// Scan the whole tree: every change made while nothing was watching.
    pub fn scan(&mut self) -> io::Result<Changes> {
        let mut ch = Changes::default();
        if !self.joined {
            return Ok(ch);
        }
        self.defer_log = true;
        let scanned = self.scan_dir("", &mut ch);
        self.defer_log = false;
        self.log_doc()?;
        scanned?;
        let missing: Vec<String> = self.bases.keys().filter(|p| !self.root.join(p).exists()).cloned().collect();
        for p in missing {
            self.local_delete(&p);
        }
        Ok(ch)
    }

    /// Start the document from the files under the root (the server, once).
    pub fn init_from_disk(&mut self) -> io::Result<Changes> {
        self.set_joined();
        self.scan()
    }

    /// Bytes of the blob `h`, if this replica has them.
    pub fn blob(&self, h: &str) -> Option<Vec<u8>> {
        if let Some(b) = self.pending_blobs.get(h) {
            return Some(b.clone());
        }
        let p = self.bases.iter().find(|(_, b)| b.hash == h).map(|(p, _)| p.clone())?;
        let bytes = std::fs::read(self.root.join(p)).ok()?;
        (hash(&bytes) == h).then_some(bytes)
    }

    /// Accept blob bytes from a peer (checked against their hash).
    pub fn receive_blob(&mut self, h: &str, bytes: Vec<u8>) -> bool {
        if hash(&bytes) != h {
            return false;
        }
        self.pending_blobs.insert(h.to_string(), bytes);
        true
    }

    /// Hashes of blobs added locally since the last call.
    pub fn take_new_blobs(&mut self) -> Vec<String> {
        std::mem::take(&mut self.new_blobs)
    }

    fn to_trash(&self, rel: &str) -> io::Result<()> {
        let dest = Self::state_dir(&self.root).join(format!("trash/{}/{rel}", now()));
        if let Some(d) = dest.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::rename(self.root.join(rel), dest)
    }

    /// Bring the files up to date with the document, after an import.
    pub fn materialize(&mut self) -> io::Result<Changes> {
        let mut ch = Changes::default();
        self.ws.doc.commit();
        let entries: HashMap<String, Entry> = self.ws.entries().into_iter().collect();
        // Removed or moved away on another device.
        let stale: Vec<(String, Base)> = self
            .bases
            .iter()
            .filter(|(p, b)| entries.get(&b.key).is_none_or(|e| e.path() != p.as_str()))
            .map(|(p, b)| (p.clone(), b.clone()))
            .collect();
        for (p, b) in stale {
            match std::fs::read(self.root.join(&p)) {
                Err(_) => {
                    self.remove_base(&p);
                }
                Ok(bytes) if hash(&bytes) == b.hash => {
                    self.to_trash(&p)?;
                    self.remove_base(&p);
                    ch.removed.push(p);
                }
                Ok(_) => {
                    // Edited here while removed there: the edit wins, and the
                    // file comes back everywhere.
                    self.remove_base(&p);
                    let k = key_for(&p);
                    let moved = entries.get(&k).is_some_and(|e| e.path() != p);
                    if moved {
                        self.put_base(&p, Base { key: format!("p:{p}"), ..b });
                    }
                    self.sync_path(&p, &mut ch)?;
                }
            }
        }
        let changed = std::mem::take(&mut *self.changed.lock().unwrap_or_else(|e| e.into_inner()));
        let full = std::mem::replace(&mut self.full_check, false);
        let mut entries: Vec<(String, Entry)> = entries.into_iter().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (key, e) in entries {
            let path = e.path().to_string();
            if !safe_path(&path) || !self.filter.includes(&path, false) {
                continue;
            }
            // Only what this import touched: a new or moved entry, a
            // changed blob, or a text with events.
            let settled = self.bases.get(&path).is_some_and(|b| {
                b.key == key
                    && match &e {
                        Entry::Blob { hash, .. } => &b.hash == hash,
                        Entry::Text { .. } => !changed.contains(&key),
                    }
            });
            if settled && !full {
                continue;
            }
            let abs = self.root.join(&path);
            let disk = std::fs::read(&abs).ok();
            let base = self.bases.get(&path).cloned();
            if let (Some(d), Some(b)) = (&disk, &base)
                && hash(d) != b.hash
            {
                // An unsynced local edit: merge it first.
                self.sync_path(&path, &mut ch)?;
                continue;
            }
            match e {
                Entry::Text { .. } => {
                    let t = self.ws.text_of(&key);
                    let th = hash(t.as_bytes());
                    if base.as_ref().is_some_and(|b| b.hash == th && b.key == key) {
                        continue;
                    }
                    if let Some(d) = &disk
                        && base.is_none()
                        && hash(d) != th
                    {
                        self.conflict_copy(&path, d, &mut ch)?;
                    }
                    if disk.as_deref().is_none_or(|d| hash(d) != th) {
                        write_atomic(&abs, t.as_bytes())?;
                        ch.written.push(path.clone());
                    }
                    self.set_base(&path, &key, th, Some(t));
                }
                Entry::Blob { hash: h, .. } => {
                    if base.as_ref().is_some_and(|b| b.hash == h && b.key == key) {
                        continue;
                    }
                    if disk.as_deref().is_some_and(|d| hash(d) == h) {
                        self.set_base(&path, &key, h, None);
                        continue;
                    }
                    let Some(bytes) = self.pending_blobs.remove(&h).or_else(|| self.blob(&h)) else {
                        ch.wanted.push(h);
                        continue;
                    };
                    if let Some(d) = &disk
                        && base.is_none()
                    {
                        self.conflict_copy(&path, d, &mut ch)?;
                    }
                    write_atomic(&abs, &bytes)?;
                    ch.written.push(path.clone());
                    self.set_base(&path, &key, h, None);
                }
            }
        }
        Ok(ch)
    }

    /// Import updates from a peer and write what they change.
    pub fn import(&mut self, bytes: &[u8]) -> io::Result<Changes> {
        self.ws.doc.commit();
        self.ws.doc.import(bytes).map_err(io::Error::other)?;
        self.log_doc()?;
        self.dirty = true;
        if !self.joined {
            self.set_joined();
            let mut ch = self.materialize()?;
            // Local files the document does not know become new entries.
            let more = self.scan()?;
            ch.written.extend(more.written);
            ch.conflicts.extend(more.conflicts);
            return Ok(ch);
        }
        self.materialize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> (tempfile::TempDir, Utf8PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = Utf8PathBuf::from_path_buf(d.path().to_path_buf()).unwrap();
        (d, p)
    }

    fn put(root: &Utf8Path, rel: &str, s: &str) {
        write_atomic(&root.join(rel), s.as_bytes()).unwrap();
    }

    fn get(root: &Utf8Path, rel: &str) -> Option<String> {
        std::fs::read_to_string(root.join(rel)).ok()
    }

    /// Send everything `from` has that `to` lacks.
    fn pass(from: &mut Replica, to: &mut Replica) -> Changes {
        from.ws.doc.commit();
        let u = from.ws.doc.export(ExportMode::updates(&to.ws.doc.oplog_vv())).unwrap();
        for h in from.take_new_blobs() {
            if let Some(b) = from.blob(&h) {
                to.receive_blob(&h, b);
            }
        }
        to.import(&u).unwrap()
    }

    fn pair() -> (tempfile::TempDir, Replica, tempfile::TempDir, Replica) {
        let (da, a) = dir();
        let (db, b) = dir();
        put(&a, "entries/x.hel", "one\ntwo\nthree\n");
        put(&a, "helia.toml", "[project]\n");
        let mut ra = Replica::open(&a, "server").unwrap();
        ra.init_from_disk().unwrap();
        let mut rb = Replica::open(&b, "laptop").unwrap();
        pass(&mut ra, &mut rb);
        (da, ra, db, rb)
    }

    #[test]
    fn join_copies_the_tree() {
        let (_da, _ra, _db, rb) = pair();
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some("one\ntwo\nthree\n"));
        assert_eq!(get(&rb.root, "helia.toml").as_deref(), Some("[project]\n"));
    }

    #[test]
    fn concurrent_edits_merge() {
        let (_da, mut ra, _db, mut rb) = pair();
        put(&ra.root.clone(), "entries/x.hel", "ONE\ntwo\nthree\n");
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        put(&rb.root.clone(), "entries/x.hel", "one\ntwo\nTHREE\n");
        rb.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        pass(&mut ra, &mut rb);
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some("ONE\ntwo\nTHREE\n"));
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some("ONE\ntwo\nTHREE\n"));
    }

    #[test]
    fn disk_edit_racing_a_remote_write_is_kept() {
        let (_da, mut ra, _db, mut rb) = pair();
        put(&ra.root.clone(), "entries/x.hel", "one\ntwo\nthree\nfour\n");
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        // b edits the file but its watcher has not seen it yet when a's
        // update arrives.
        put(&rb.root.clone(), "entries/x.hel", "zero\none\ntwo\nthree\n");
        pass(&mut ra, &mut rb);
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some("zero\none\ntwo\nthree\nfour\n"));
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some("zero\none\ntwo\nthree\nfour\n"));
    }

    #[test]
    fn move_and_edit_both_survive() {
        let (_da, mut ra, _db, mut rb) = pair();
        let a = ra.root.clone();
        std::fs::create_dir_all(a.join("entries/parsing")).unwrap();
        std::fs::rename(a.join("entries/x.hel"), a.join("entries/parsing/x.hel")).unwrap();
        ra.sync_path("entries/parsing/x.hel", &mut Changes::default()).unwrap();
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        put(&rb.root.clone(), "entries/x.hel", "one\nTWO\nthree\n");
        rb.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        pass(&mut ra, &mut rb);
        pass(&mut rb, &mut ra);
        for r in [&ra, &rb] {
            assert_eq!(get(&r.root, "entries/x.hel"), None, "{}", r.device);
            assert_eq!(get(&r.root, "entries/parsing/x.hel").as_deref(), Some("one\nTWO\nthree\n"), "{}", r.device);
        }
    }

    #[test]
    fn remote_delete_goes_to_trash_and_local_edit_resurrects() {
        let (_da, mut ra, _db, mut rb) = pair();
        std::fs::remove_file(ra.root.join("helia.toml")).unwrap();
        ra.sync_path("helia.toml", &mut Changes::default()).unwrap();
        let ch = pass(&mut ra, &mut rb);
        assert_eq!(ch.removed, vec!["helia.toml".to_string()]);
        assert_eq!(get(&rb.root, "helia.toml"), None);
        assert!(Replica::state_dir(&rb.root).join("trash").exists());

        std::fs::remove_file(ra.root.join("entries/x.hel")).unwrap();
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        put(&rb.root.clone(), "entries/x.hel", "kept\n");
        pass(&mut ra, &mut rb);
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some("kept\n"));
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some("kept\n"));
    }

    #[test]
    fn joining_with_different_local_files_keeps_a_conflict_copy() {
        let (_da, mut ra, _db, b) = dir_pair_with_local();
        let mut rb = Replica::open(&b, "laptop").unwrap();
        let ch = pass(&mut ra, &mut rb);
        assert_eq!(get(&b, "entries/x.hel").as_deref(), Some("server\n"));
        assert_eq!(ch.conflicts, vec!["entries/x.hel".to_string()]);
        assert_eq!(get(&b, "only-local.txt").as_deref(), Some("mine\n"));
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "only-local.txt").as_deref(), Some("mine\n"));
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some("server\n"));
    }

    fn dir_pair_with_local() -> (tempfile::TempDir, Replica, tempfile::TempDir, Utf8PathBuf) {
        let (da, a) = dir();
        let (db, b) = dir();
        put(&a, "entries/x.hel", "server\n");
        put(&b, "entries/x.hel", "stale\n");
        put(&b, "only-local.txt", "mine\n");
        let mut ra = Replica::open(&a, "server").unwrap();
        ra.init_from_disk().unwrap();
        (da, ra, db, b)
    }

    #[test]
    fn blobs_sync_by_hash() {
        let (_da, mut ra, _db, mut rb) = pair();
        std::fs::write(ra.root.join("photo.png"), [0u8, 1, 2, 3]).unwrap();
        ra.sync_path("photo.png", &mut Changes::default()).unwrap();
        pass(&mut ra, &mut rb);
        assert_eq!(std::fs::read(rb.root.join("photo.png")).unwrap(), vec![0u8, 1, 2, 3]);
    }

    #[test]
    fn state_survives_restart() {
        let (_da, mut ra, _db, mut rb) = pair();
        rb.save().unwrap();
        let b = rb.root.clone();
        drop(rb);
        put(&b, "entries/x.hel", "one\ntwo\nthree\nedited offline\n");
        let mut rb = Replica::open(&b, "laptop").unwrap();
        assert!(rb.joined());
        rb.scan().unwrap();
        put(&ra.root.clone(), "entries/x.hel", "first\none\ntwo\nthree\n");
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        pass(&mut rb, &mut ra);
        pass(&mut ra, &mut rb);
        let want = "first\none\ntwo\nthree\nedited offline\n";
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some(want));
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some(want));
    }

    #[test]
    fn a_crash_before_saving_loses_nothing_and_duplicates_nothing() {
        let (_da, mut ra, _db, mut rb) = pair();
        ra.save().unwrap();
        // b edits; a imports and writes the file, then dies without saving.
        put(&rb.root.clone(), "entries/x.hel", "one\ntwo\nthree\nfour\n");
        rb.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some("one\ntwo\nthree\nfour\n"));
        let a = ra.root.clone();
        drop(ra);
        let mut ra = Replica::open(&a, "server").unwrap();
        ra.scan().unwrap();
        // b sends again what a might have lost.
        pass(&mut rb, &mut ra);
        pass(&mut ra, &mut rb);
        let want = "one\ntwo\nthree\nfour\n";
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some(want));
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some(want));
        assert_eq!(ra.ws.text_of("e:x"), want);
    }

    #[test]
    fn an_editor_buffer_merges_from_its_base() {
        let (_da, mut ra, _db, mut rb) = pair();
        let base = get(&rb.root, "entries/x.hel").unwrap();
        // A remote edit lands on b's disk while b's editor has unsaved typing.
        put(&ra.root.clone(), "entries/x.hel", "one\ntwo\nthree\nremote\n");
        ra.sync_path("entries/x.hel", &mut Changes::default()).unwrap();
        pass(&mut ra, &mut rb);
        let merged = rb.edit_from("entries/x.hel", &base, "typed\none\ntwo\nthree\n").unwrap();
        assert_eq!(merged, "typed\none\ntwo\nthree\nremote\n");
        // The same edit again (an editor retrying) changes nothing.
        let again = rb.edit_from("entries/x.hel", &base, "typed\none\ntwo\nthree\n").unwrap();
        assert_eq!(again, merged);
        assert_eq!(get(&rb.root, "entries/x.hel").as_deref(), Some(merged.as_str()));
        pass(&mut rb, &mut ra);
        assert_eq!(get(&ra.root, "entries/x.hel").as_deref(), Some(merged.as_str()));
    }

    #[test]
    fn move_and_edit_seen_before_the_deletion_is_not_a_conflict() {
        let (_da, mut ra, _db, mut rb) = pair();
        let a = ra.root.clone();
        std::fs::create_dir_all(a.join("entries/parsing")).unwrap();
        put(&a, "entries/parsing/x.hel", "one\ntwo\nthree\nedited\n");
        std::fs::remove_file(a.join("entries/x.hel")).unwrap();
        let mut ch = Changes::default();
        ra.sync_path("entries/parsing/x.hel", &mut ch).unwrap();
        ra.sync_path("entries/x.hel", &mut ch).unwrap();
        assert!(ch.conflicts.is_empty(), "{:?}", ch.conflicts);
        assert_eq!(get(&a, "entries/parsing/x.hel").as_deref(), Some("one\ntwo\nthree\nedited\n"));
        pass(&mut ra, &mut rb);
        assert_eq!(get(&rb.root, "entries/x.hel"), None);
        assert_eq!(get(&rb.root, "entries/parsing/x.hel").as_deref(), Some("one\ntwo\nthree\nedited\n"));
    }

    #[test]
    fn unsafe_paths_are_never_written() {
        assert!(!safe_path("../x"));
        assert!(!safe_path("/etc/passwd"));
        assert!(!safe_path("a//b"));
        assert!(safe_path("entries/a.hel"));
    }
}
