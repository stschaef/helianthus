//! Content-addressed store.
//!
//! Layout under the store root (default `<project>/.store`):
//!
//! ```text
//! objects/ab/cdef...        content-addressed blobs, named by BLAKE3 hex
//! keys/<ns>/ab/cdef...      keyed entries: a small file holding the hex hash
//!                           of the object stored for that key (extern
//!                           results, pdf exports, capture resolutions)
//! mirrors/                  remote repository mirrors (not committed)
//! lfs.txt                   objects above the LFS threshold (one hex per line)
//! ```
//!
//! Objects are immutable and written atomically (temp file + rename), so
//! concurrent writers are safe. `gc` removes objects not in a referenced set,
//! and keyed entries whose object was removed.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::Hash;

/// Default size above which objects are recorded in `lfs.txt` (git LFS
/// recommended): 1 MiB.
pub const DEFAULT_LFS_THRESHOLD: u64 = 1 << 20;

/// A content-addressed store rooted at a directory.
#[derive(Clone, Debug)]
pub struct Store {
    root: Utf8PathBuf,
    lfs_threshold: u64,
}

/// Statistics from [`Store::gc`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GcStats {
    pub kept: usize,
    pub removed: usize,
    pub removed_keys: usize,
    pub freed_bytes: u64,
}

impl Store {
    /// Open (creating directories as needed) a store at `root`.
    pub fn open(root: impl Into<Utf8PathBuf>) -> io::Result<Store> {
        let root = root.into();
        fs::create_dir_all(root.join("objects"))?;
        fs::create_dir_all(root.join("keys"))?;
        let gi = root.join(".gitignore");
        if !gi.exists() {
            fs::write(&gi, "mirrors/\ntmp/\n")?;
        }
        Ok(Store { root, lfs_threshold: DEFAULT_LFS_THRESHOLD })
    }

    pub fn with_lfs_threshold(mut self, bytes: u64) -> Self {
        self.lfs_threshold = bytes;
        self
    }

    pub fn root(&self) -> &Utf8Path {
        &self.root
    }

    /// Directory for remote repository mirrors (excluded from git and gc).
    pub fn mirrors_dir(&self) -> Utf8PathBuf {
        self.root.join("mirrors")
    }

    /// A scratch directory under the store (excluded from git and gc).
    pub fn tmp_dir(&self) -> io::Result<Utf8PathBuf> {
        let d = self.root.join("tmp");
        fs::create_dir_all(&d)?;
        Ok(d)
    }

    /// Path where the object with this hash lives (whether or not present):
    /// the committed `objects/` path, unless the object exists only in the
    /// private overlay (see [`Store::private_dir`]).
    pub fn path_for(&self, hash: &Hash) -> Utf8PathBuf {
        let main = self.main_path(hash);
        if !main.exists() {
            let p = self.private_path(hash);
            if p.exists() {
                return p;
            }
        }
        main
    }

    fn main_path(&self, hash: &Hash) -> Utf8PathBuf {
        let hex = hash.to_hex();
        self.root.join("objects").join(&hex[..2]).join(&hex[2..])
    }

    fn private_path(&self, hash: &Hash) -> Utf8PathBuf {
        let hex = hash.to_hex();
        self.private_dir().join("objects").join(&hex[..2]).join(&hex[2..])
    }

    /// The private overlay `<store>/private/` (gitignored): objects and keys
    /// derived from encrypted entries are moved here by
    /// [`Store::quarantine_keyed`] / [`Store::quarantine_object`] so they
    /// never reach the committed store. Reads fall back to it.
    pub fn private_dir(&self) -> Utf8PathBuf {
        self.root.join("private")
    }

    /// `<store>/private/cache/` (gitignored), for caches of build results
    /// that may hold private content (highlighted code, output paths): never
    /// committed, safe to delete.
    pub fn cache_dir(&self) -> Utf8PathBuf {
        let _ = self.ignore_private();
        self.private_dir().join("cache")
    }

    /// Ensure the store's `.gitignore` lists `private/`.
    fn ignore_private(&self) -> io::Result<()> {
        let gi = self.root.join(".gitignore");
        let text = fs::read_to_string(&gi).unwrap_or_default();
        if !text.lines().any(|l| l.trim() == "private/") {
            let mut t = text;
            if !t.is_empty() && !t.ends_with('\n') {
                t.push('\n');
            }
            t.push_str("private/\n");
            atomic_write(&gi, t.as_bytes())?;
        }
        Ok(())
    }

    /// Move an object from the committed `objects/` to the private overlay.
    /// Returns whether anything moved.
    pub fn quarantine_object(&self, hash: &Hash) -> io::Result<bool> {
        let main = self.main_path(hash);
        if !main.exists() {
            return Ok(false);
        }
        self.ignore_private()?;
        let dst = self.private_path(hash);
        fs::create_dir_all(dst.parent().expect("object paths have parents"))?;
        if dst.exists() {
            fs::remove_file(&main)?;
        } else {
            fs::rename(&main, &dst)?;
        }
        Ok(true)
    }

    /// Move a keyed entry of `ns` and its object to the private overlay.
    /// Returns the object hash when the key existed (in either place).
    pub fn quarantine_keyed(&self, ns: &str, key: &Hash) -> io::Result<Option<Hash>> {
        let kp = self.key_path(ns, key);
        let pk = self.private_key_path(ns, key);
        let src = if kp.exists() { kp.clone() } else { pk.clone() };
        let Some(h) = fs::read_to_string(&src).ok().and_then(|s| Hash::from_hex(s.trim())) else { return Ok(None) };
        if kp.exists() {
            self.ignore_private()?;
            fs::create_dir_all(pk.parent().expect("key paths have parents"))?;
            fs::rename(&kp, &pk)?;
        }
        self.quarantine_object(&h)?;
        Ok(Some(h))
    }

    /// Committed (non-private) paths of a keyed entry and of its object, for
    /// checks such as a pre-commit hook.
    pub fn committed_paths(&self, ns: &str, key: &Hash) -> Vec<Utf8PathBuf> {
        let mut v = vec![self.key_path(ns, key)];
        let kp = if v[0].exists() { v[0].clone() } else { self.private_key_path(ns, key) };
        if let Some(h) = fs::read_to_string(kp).ok().and_then(|s| Hash::from_hex(s.trim())) {
            v.push(self.main_path(&h));
        }
        v
    }

    /// Committed path of an object (whether or not present).
    pub fn committed_object_path(&self, hash: &Hash) -> Utf8PathBuf {
        self.main_path(hash)
    }

    fn private_key_path(&self, ns: &str, key: &Hash) -> Utf8PathBuf {
        let hex = key.to_hex();
        self.private_dir().join("keys").join(ns).join(&hex[..2]).join(&hex[2..])
    }

    pub fn contains(&self, hash: &Hash) -> bool {
        self.path_for(hash).exists()
    }

    /// Store bytes; returns their hash. Idempotent.
    pub fn put(&self, bytes: &[u8]) -> io::Result<Hash> {
        let hash = Hash::of(bytes);
        let path = self.path_for(&hash);
        if !path.exists() {
            atomic_write(&path, bytes)?;
            if bytes.len() as u64 > self.lfs_threshold {
                self.record_lfs(&hash)?;
            }
        }
        Ok(hash)
    }

    /// Store a file's contents; returns the hash.
    pub fn put_file(&self, path: &Utf8Path) -> io::Result<Hash> {
        self.put(&fs::read(path)?)
    }

    pub fn get(&self, hash: &Hash) -> Option<Vec<u8>> {
        fs::read(self.path_for(hash)).ok()
    }

    pub fn get_string(&self, hash: &Hash) -> Option<String> {
        self.get(hash).and_then(|b| String::from_utf8(b).ok())
    }

    fn key_path(&self, ns: &str, key: &Hash) -> Utf8PathBuf {
        let hex = key.to_hex();
        self.root.join("keys").join(ns).join(&hex[..2]).join(&hex[2..])
    }

    /// Associate `key` in namespace `ns` (e.g. `"extern"`, `"pdf"`,
    /// `"capture"`) with `bytes`, stored as an object. Returns the object
    /// hash.
    pub fn put_keyed(&self, ns: &str, key: &Hash, bytes: &[u8]) -> io::Result<Hash> {
        let h = self.put(bytes)?;
        atomic_write(&self.key_path(ns, key), h.to_hex().as_bytes())?;
        Ok(h)
    }

    /// Object hash stored under `key` in `ns`, if present and the object
    /// exists.
    pub fn lookup_keyed(&self, ns: &str, key: &Hash) -> Option<Hash> {
        let s = fs::read_to_string(self.key_path(ns, key))
            .or_else(|_| fs::read_to_string(self.private_key_path(ns, key)))
            .ok()?;
        let h = Hash::from_hex(s.trim())?;
        self.contains(&h).then_some(h)
    }

    /// Bytes stored under `key` in `ns`.
    pub fn get_keyed(&self, ns: &str, key: &Hash) -> Option<Vec<u8>> {
        self.lookup_keyed(ns, key).and_then(|h| self.get(&h))
    }

    /// Remove a key (not the object).
    pub fn remove_keyed(&self, ns: &str, key: &Hash) -> io::Result<()> {
        let _ = fs::remove_file(self.private_key_path(ns, key));
        match fs::remove_file(self.key_path(ns, key)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Every object hash in the store.
    pub fn objects(&self) -> io::Result<Vec<Hash>> {
        let mut out = Vec::new();
        let dir = self.root.join("objects");
        for d in fs::read_dir(&dir)? {
            let d = d?;
            if !d.file_type()?.is_dir() {
                continue;
            }
            let prefix = d.file_name().to_string_lossy().to_string();
            for f in fs::read_dir(d.path())? {
                let f = f?;
                let name = f.file_name().to_string_lossy().to_string();
                if let Some(h) = Hash::from_hex(&format!("{prefix}{name}")) {
                    out.push(h);
                }
            }
        }
        out.sort();
        Ok(out)
    }

    /// Objects recorded as above the LFS threshold.
    pub fn lfs_objects(&self) -> BTreeSet<Hash> {
        fs::read_to_string(self.root.join("lfs.txt")).unwrap_or_default().lines().filter_map(Hash::from_hex).collect()
    }

    fn record_lfs(&self, h: &Hash) -> io::Result<()> {
        let mut f = fs::OpenOptions::new().create(true).append(true).open(self.root.join("lfs.txt"))?;
        writeln!(f, "{}", h.to_hex())
    }

    /// Remove every object not in `referenced`, plus keyed entries (in any
    /// namespace) pointing at removed objects. Keyed entries whose *object*
    /// is referenced are kept. `mirrors/` and `tmp/` are never touched.
    pub fn gc(&self, referenced: &BTreeSet<Hash>) -> io::Result<GcStats> {
        let mut st = GcStats::default();
        for h in self.objects()? {
            if referenced.contains(&h) {
                st.kept += 1;
            } else {
                let p = self.path_for(&h);
                st.freed_bytes += fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                fs::remove_file(&p)?;
                st.removed += 1;
            }
        }
        // Drop dangling keys.
        let keys = self.root.join("keys");
        for ns in fs::read_dir(&keys)? {
            let ns = ns?;
            if !ns.file_type()?.is_dir() {
                continue;
            }
            for d in fs::read_dir(ns.path())? {
                let d = d?;
                if !d.file_type()?.is_dir() {
                    continue;
                }
                for f in fs::read_dir(d.path())? {
                    let f = f?;
                    let target = fs::read_to_string(f.path()).ok().and_then(|s| Hash::from_hex(s.trim()));
                    if target.is_none_or(|t| !self.contains(&t)) {
                        fs::remove_file(f.path())?;
                        st.removed_keys += 1;
                    }
                }
            }
        }
        // Rewrite lfs.txt without removed objects.
        let lfs: Vec<_> = self.lfs_objects().into_iter().filter(|h| self.contains(h)).map(|h| h.to_hex()).collect();
        if self.root.join("lfs.txt").exists() {
            atomic_write(
                &self.root.join("lfs.txt"),
                (lfs.join("\n") + if lfs.is_empty() { "" } else { "\n" }).as_bytes(),
            )?;
        }
        Ok(st)
    }

    /// Object hashes reachable through keyed entries of `ns` (useful as gc
    /// roots for caches that should survive).
    pub fn keyed_objects(&self, ns: &str) -> BTreeSet<Hash> {
        let mut out = BTreeSet::new();
        let Ok(rd) = fs::read_dir(self.root.join("keys").join(ns)) else { return out };
        for d in rd.flatten() {
            let Ok(inner) = fs::read_dir(d.path()) else { continue };
            for f in inner.flatten() {
                if let Some(h) = fs::read_to_string(f.path()).ok().and_then(|s| Hash::from_hex(s.trim())) {
                    out.insert(h);
                }
            }
        }
        out
    }
}

/// Write a file atomically: temp file in the same directory, then rename.
pub fn atomic_write(path: &Utf8Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().expect("store paths have parents");
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".tmp-{}-{:?}-{}",
        std::process::id(),
        std::thread::current().id(),
        path.file_name().unwrap_or("x")
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
    }
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, Store) {
        let t = tempfile::tempdir().unwrap();
        let s = Store::open(Utf8PathBuf::from_path_buf(t.path().join("store")).unwrap()).unwrap();
        (t, s)
    }

    #[test]
    fn roundtrip_and_idempotent() {
        let (_t, s) = store();
        let a = s.put(b"hello").unwrap();
        let b = s.put(b"hello").unwrap();
        assert_eq!(a, b);
        assert_eq!(a, Hash::of(b"hello"));
        assert_eq!(s.get(&a).unwrap(), b"hello");
        assert_eq!(s.objects().unwrap(), vec![a]);
        assert!(s.path_for(&a).starts_with(s.root().join("objects")));
    }

    #[test]
    fn keyed() {
        let (_t, s) = store();
        let k = Hash::of(b"request");
        assert!(s.get_keyed("extern", &k).is_none());
        s.put_keyed("extern", &k, b"<svg/>").unwrap();
        assert_eq!(s.get_keyed("extern", &k).unwrap(), b"<svg/>");
        assert!(s.get_keyed("pdf", &k).is_none());
    }

    #[test]
    fn gc_keeps_referenced_only() {
        let (_t, s) = store();
        let a = s.put(b"a").unwrap();
        let b = s.put(b"b").unwrap();
        let k = Hash::of(b"k");
        s.put_keyed("extern", &k, b"b").unwrap();
        std::fs::create_dir_all(s.mirrors_dir().join("repo")).unwrap();
        let st = s.gc(&BTreeSet::from([a])).unwrap();
        assert_eq!(st.removed, 1);
        assert_eq!(st.removed_keys, 1);
        assert!(s.contains(&a) && !s.contains(&b));
        assert!(s.mirrors_dir().join("repo").exists());
    }

    #[test]
    fn lfs_threshold() {
        let (_t, s) = store();
        let s = s.with_lfs_threshold(4);
        let small = s.put(b"abc").unwrap();
        let big = s.put(b"abcdefgh").unwrap();
        let lfs = s.lfs_objects();
        assert!(lfs.contains(&big) && !lfs.contains(&small));
        s.gc(&BTreeSet::from([small])).unwrap();
        assert!(s.lfs_objects().is_empty());
    }
}

#[cfg(test)]
mod private_tests {
    use super::*;

    #[test]
    fn quarantine_moves_key_and_object_and_reads_fall_back() {
        let t = tempfile::tempdir().unwrap();
        let s = Store::open(Utf8PathBuf::from_path_buf(t.path().join("store")).unwrap()).unwrap();
        let k = Hash::of(b"secret request");
        let h = s.put_keyed("extern", &k, b"CANARY result").unwrap();
        let committed = s.committed_paths("extern", &k);
        assert!(committed.iter().all(|p| p.exists()));
        assert_eq!(s.quarantine_keyed("extern", &k).unwrap(), Some(h));
        assert!(committed.iter().all(|p| !p.exists()), "nothing left in the committed store");
        assert_eq!(s.get_keyed("extern", &k).unwrap(), b"CANARY result");
        assert!(s.contains(&h));
        assert!(s.path_for(&h).starts_with(s.private_dir()));
        assert!(fs::read_to_string(s.root().join(".gitignore")).unwrap().lines().any(|l| l == "private/"));
        // Idempotent; objects() lists committed objects only.
        assert_eq!(s.quarantine_keyed("extern", &k).unwrap(), Some(h));
        assert!(s.objects().unwrap().is_empty());
        // A put of the same bytes does not resurrect the committed copy.
        s.put(b"CANARY result").unwrap();
        assert!(!s.committed_object_path(&h).exists());
    }
}
