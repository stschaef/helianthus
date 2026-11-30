//! Encryption at rest: entries stored as `<id>.hel.age` (see `helia-crypt`).
//!
//! - **Scanning** decrypts in memory with the project's keyring
//!   (`$HELIA_AGE_IDENTITY`, `[encryption] identity`, `$HELIA_AGE_PASSPHRASE`).
//!   Plaintext is never written to disk except by [`Project::decrypt_entry`]
//!   with `write` (the user's explicit `helia decrypt`).
//! - Without an identity an encrypted entry is *locked*: its slot exists
//!   (so links to it are not dangling) but it has an empty source, no facts,
//!   and is never written by any profile; one info diagnostic
//!   (`I-ENCRYPTED-SKIPPED`) counts them. A configured identity that cannot
//!   decrypt an entry is an error (`E-DECRYPT`) naming the entry.
//! - An encrypted entry is **always private**, whatever its metadata says
//!   ([`adjust_p1`]): its `visibility` fact and info are forced to
//!   `private`, so public profiles never see its facts or pages. Entries that
//!   are not encrypted cannot import from (or read the source of) encrypted
//!   entries (`E-ENCRYPTED-IMPORT`).
//! - **Store hygiene**: extern results, `asset` extern outputs and PDFs
//!   produced from an encrypted entry are moved to the store's gitignored
//!   `private/` overlay after every build ([`Project::crypt_quarantine`]);
//!   reads fall back to the overlay so nothing is recomputed locally.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, EntryId, ExternRequest, ExternResult, Fact, Hash, Term, codes};
use helia_crypt::{CryptError, EncryptionConfig, Keyring};
use parking_lot::Mutex;
use serde::Serialize;

use crate::deps::h;
use crate::project::{FileKind, FileRec, P1, Project, Slot};
use crate::types::{EntryDiagnostic, Event};

/// Diagnostic codes.
pub const I_ENCRYPTED_SKIPPED: &str = "I-ENCRYPTED-SKIPPED";
pub const E_DECRYPT: &str = "E-DECRYPT";
pub const E_ENCRYPTED_IMPORT: &str = "E-ENCRYPTED-IMPORT";
pub const E_ENCRYPT: &str = "E-ENCRYPT";

/// Store namespace of extern results (helia-extern `STORE_NS`).
const EXTERN_NS: &str = "extern";

/// Keyring, configuration and locked files of a project.
pub(crate) struct CryptState {
    inner: Mutex<Inner>,
    locked: Mutex<BTreeMap<Utf8PathBuf, CryptError>>,
}

struct Inner {
    cfg: EncryptionConfig,
    cfg_error: Option<String>,
    keyring: Keyring,
    fingerprint: Hash,
}

fn load(root: &Utf8Path) -> Inner {
    let (cfg, cfg_error) = match EncryptionConfig::load(root) {
        Ok(c) => (c, None),
        Err(e) => (EncryptionConfig::default(), Some(e)),
    };
    let keyring = Keyring::load(root, &cfg);
    let id_bytes = cfg.identity_path(root).and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    let pw = helia_core::naming::env_var(helia_crypt::PASSPHRASE_ENV).unwrap_or_default();
    let fingerprint = Hash::of_parts([
        format!("{:?}{:?}", cfg, cfg.identity_path(root)).as_bytes(),
        &id_bytes,
        Hash::of(pw.as_bytes()).as_bytes().as_slice(),
    ]);
    Inner { cfg, cfg_error, keyring, fingerprint }
}

impl CryptState {
    pub fn new(root: &Utf8Path) -> CryptState {
        CryptState { inner: Mutex::new(load(root)), locked: Mutex::default() }
    }

    /// Reload configuration and identities; `true` if anything changed.
    pub fn reload(&self, root: &Utf8Path) -> bool {
        let new = load(root);
        let mut inner = self.inner.lock();
        let changed = new.fingerprint != inner.fingerprint;
        *inner = new;
        changed
    }

    pub fn keyring(&self) -> Keyring {
        self.inner.lock().keyring.clone()
    }

    pub fn config(&self) -> EncryptionConfig {
        self.inner.lock().cfg.clone()
    }

    pub fn is_locked_path(&self, p: &Utf8Path) -> bool {
        self.locked.lock().contains_key(p)
    }

    pub fn is_locked_slot(&self, s: &Slot) -> bool {
        s.path().is_some_and(|p| helia_crypt::is_encrypted_path(p) && self.is_locked_path(p))
    }
}

/// Source hash of an entry file: encrypted entries are salted, so moving
/// between `<id>.hel` and `<id>.hel.age` (same text) re-elaborates.
pub(crate) fn source_hash(path: &Utf8Path, text: &str) -> Hash {
    if helia_crypt::is_encrypted_path(path) {
        Hash::of_parts([b"fx.age\0".as_slice(), text.as_bytes()])
    } else {
        Hash::of(text.as_bytes())
    }
}

/// Force encrypted entries private; empty locked ones.
pub(crate) fn adjust_p1(f: &Project, slot: &Slot, p1: &mut P1) {
    let Some(path) = slot.path() else { return };
    if !helia_crypt::is_encrypted_path(path) {
        return;
    }
    let private = "private".to_string();
    if f.crypt.is_locked_path(path) {
        p1.facts = Arc::new(vec![]);
        p1.diags.clear();
        p1.title = None;
        p1.title_hash = h(&p1.title);
        p1.info.title = None;
    } else {
        let mut facts: Vec<Fact> = p1.facts.iter().filter(|x| x.relation.as_str() != "visibility").cloned().collect();
        facts.push(Fact::new("visibility", [Term::Entry(slot.id.clone()), Term::str("private")]));
        facts.sort();
        p1.facts = Arc::new(facts);
    }
    p1.facts_hash = h(&*p1.facts);
    p1.visibility = private.clone();
    p1.info.visibility = Some(private);
    p1.info_hash = h(&p1.info);
}

/// One encrypted entry in [`EncryptionStatus`].
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct EncryptedEntry {
    pub id: EntryId,
    /// Relative to the project root.
    pub path: String,
    pub decryptable: bool,
    /// Plain-text title (only when decryptable).
    pub title: Option<String>,
    pub error: Option<String>,
}

/// `helia encryption status`.
#[derive(Clone, Debug, Serialize)]
pub struct EncryptionStatus {
    pub recipients: Vec<String>,
    /// Identity file in effect.
    pub identity: Option<String>,
    /// Whether an identity (file or passphrase) loaded.
    pub identity_ok: bool,
    pub identity_error: Option<String>,
    pub passphrase: bool,
    pub entries: Vec<EncryptedEntry>,
    /// Plaintext `.hel` entries marked `encrypt: true`.
    pub marked_plaintext: Vec<EntryId>,
    pub warnings: Vec<String>,
}

/// One file changed by encrypt / decrypt / rekey.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CryptChange {
    pub id: EntryId,
    pub from: String,
    pub to: String,
}

/// `helia encryption check --staged` (the pre-commit hook).
#[derive(Clone, Debug, Default, Serialize)]
pub struct StagedCheck {
    /// Reasons to refuse the commit (empty: OK).
    pub violations: Vec<String>,
    pub warnings: Vec<String>,
    /// Store objects moved to the private overlay by this check.
    pub quarantined: usize,
}

fn io_diag(code: &'static str, p: &Utf8Path, e: impl std::fmt::Display) -> Diagnostic {
    Diagnostic::error(code, format!("{p}: {e}"))
}

fn crypt_diag(p: &Utf8Path, e: &CryptError) -> Diagnostic {
    Diagnostic::error(E_DECRYPT, format!("cannot decrypt {}: {e}", p.file_name().unwrap_or(p.as_str())))
}

impl Project {
    // ------------------------------------------------------------ scanning

    pub(crate) fn classify_encrypted(&self, p: &Utf8Path) -> Option<(EntryId, FileKind)> {
        let stem = helia_crypt::encrypted_stem(p)?;
        // Base library entries are never encrypted.
        for r in self.config.entry_roots() {
            if p.starts_with(&r) {
                return Some((EntryId::new(stem), FileKind::Project));
            }
        }
        None
    }

    pub(crate) fn read_encrypted(&self, p: &Utf8Path) -> Option<FileRec> {
        let (id, kind) = self.classify_encrypted(p)?;
        let bytes = std::fs::read(p).ok()?;
        let mtime = std::fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        self.log(Event::Parse(id.clone()));
        match self.crypt.keyring().decrypt_text(&bytes) {
            Ok(text) => {
                self.crypt.locked.lock().remove(p);
                let hash = source_hash(p, &text);
                Some(FileRec { id, kind, text: Arc::from(text), hash, mtime })
            }
            Err(e) => {
                self.crypt.locked.lock().insert(p.to_owned(), e);
                let hash = Hash::of_parts([b"fx.age-locked\0".as_slice(), &bytes]);
                Some(FileRec { id, kind, text: Arc::from(""), hash, mtime })
            }
        }
    }

    /// Diagnostics for locked encrypted files among `slots`.
    pub(crate) fn crypt_scan_diags(&self, slots: &BTreeMap<EntryId, Slot>) -> Vec<EntryDiagnostic> {
        let mut locked = self.crypt.locked.lock();
        if locked.is_empty() {
            return vec![];
        }
        // Forget files that are gone.
        let live: std::collections::HashSet<&Utf8Path> = slots.values().filter_map(|s| s.path()).collect();
        locked.retain(|p, _| live.contains(p.as_path()));
        let mut out = vec![];
        let mut skipped = vec![];
        for (p, e) in locked.iter() {
            let s = slots.values().find(|s| s.path() == Some(p.as_path()));
            match e {
                CryptError::NoIdentity => skipped.push(s.map(|s| s.id.to_string()).unwrap_or_default()),
                // Not attached to the entry: a locked entry is in no profile, and
                // builds only report diagnostics of published entries.
                e => out.push(EntryDiagnostic {
                    entry: None,
                    path: s.and_then(|s| s.rel_path().map(str::to_string)),
                    diagnostic: crypt_diag(p, e),
                }),
            }
        }
        if !skipped.is_empty() {
            let mut d = Diagnostic::warning(
                I_ENCRYPTED_SKIPPED,
                format!(
                    "{} encrypted entr{} skipped (no age identity; set {} to build them)",
                    skipped.len(),
                    if skipped.len() == 1 { "y" } else { "ies" },
                    helia_crypt::IDENTITY_ENV
                ),
            );
            d.severity = helia_core::Severity::Info;
            out.push(EntryDiagnostic { entry: None, path: None, diagnostic: d });
        }
        out
    }

    /// Is `id` stored encrypted (`<id>.hel.age`)?
    pub fn is_encrypted(&self, id: &EntryId) -> bool {
        self.slots.get(id).and_then(|s| s.path()).is_some_and(helia_crypt::is_encrypted_path)
    }

    /// `me` may not import from (or read) `target` when `target` is
    /// encrypted and `me` is not.
    pub(crate) fn crypt_import_block(&self, me: &EntryId, target: &EntryId) -> Option<Diagnostic> {
        (self.is_encrypted(target) && !self.is_encrypted(me)).then(|| {
            Diagnostic::error(
                E_ENCRYPTED_IMPORT,
                format!("`{me}` uses the encrypted entry `{target}`; only encrypted entries may import from encrypted entries"),
            )
        })
    }

    /// Reload `[encryption]` and identities (e.g. after setting
    /// `HELIA_AGE_IDENTITY`), rescanning encrypted entries when they changed.
    pub fn encryption_reload(&mut self) -> bool {
        if !self.crypt.reload(&self.root.clone()) {
            return false;
        }
        let paths: Vec<Utf8PathBuf> =
            self.files.keys().filter(|p| helia_crypt::is_encrypted_path(p)).cloned().collect();
        for p in &paths {
            if let Some(r) = self.read_file(p) {
                self.files.insert(p.clone(), r);
            }
        }
        self.rebuild_slots();
        true
    }

    // ------------------------------------------------------------ reading / writing entry files

    /// Current text of an entry file on disk (decrypted when encrypted).
    pub(crate) fn read_entry_text(&self, path: &Utf8Path) -> Result<String, Diagnostic> {
        if helia_crypt::is_encrypted_path(path) {
            let bytes = std::fs::read(path).map_err(|e| io_diag(codes::E_IO, path, e))?;
            self.crypt.keyring().decrypt_text(&bytes).map_err(|e| crypt_diag(path, &e))
        } else {
            std::fs::read_to_string(path).map_err(|e| io_diag(codes::E_IO, path, e))
        }
    }

    /// Write an entry file, encrypting (to the configured recipients) when
    /// the path is `*.hel.age`. The ciphertext is verified to decrypt back to
    /// `text` when an identity is available.
    pub(crate) fn write_entry_text(&self, path: &Utf8Path, text: &str) -> Result<(), Diagnostic> {
        if helia_crypt::is_encrypted_path(path) {
            let ct = self.encrypt_checked(path, text, false)?;
            helia_store::atomic_write(path, &ct).map_err(|e| io_diag(codes::E_IO, path, e))
        } else {
            helia_store::atomic_write(path, text.as_bytes()).map_err(|e| io_diag(codes::E_IO, path, e))
        }
    }

    fn encrypt_checked(&self, path: &Utf8Path, text: &str, require_verify: bool) -> Result<Vec<u8>, Diagnostic> {
        let cfg = self.crypt.config();
        let ct = helia_crypt::encrypt(text.as_bytes(), &cfg)
            .map_err(|e| Diagnostic::error(E_ENCRYPT, format!("cannot encrypt {path}: {e}")))?;
        let kr = self.crypt.keyring();
        if kr.is_available() || require_verify {
            match kr.decrypt_text(&ct) {
                Ok(t) if t == text => {}
                Ok(_) => return Err(Diagnostic::error(E_ENCRYPT, format!("{path}: round trip mismatch"))),
                Err(e) => {
                    return Err(Diagnostic::error(
                        E_ENCRYPT,
                        format!("refusing to write {path}: the result could not be decrypted with your identity ({e})"),
                    )
                    .with_note("add your identity's public key to `[encryption] recipients`"));
                }
            }
        }
        Ok(ct)
    }

    // ------------------------------------------------------------ commands

    fn plain_project_file(&self, id: &EntryId) -> Result<Utf8PathBuf, Diagnostic> {
        if !self.is_project_entry(id) {
            return Err(Diagnostic::error(codes::E_IMPORT, format!("no project entry `{id}`")));
        }
        Ok(self.entry_file(id).expect("project entries have files"))
    }

    fn rel(&self, p: &Utf8Path) -> String {
        p.strip_prefix(&self.root).map(|r| r.to_string()).unwrap_or_else(|_| p.to_string())
    }

    /// `helia encrypt`: encrypt `<id>.hel` to `<id>.hel.age` for each of `ids`
    /// (plus, with `marked`, every plaintext entry marked `encrypt: true`),
    /// verify the round trip with your identity, then delete the plaintext.
    /// Already encrypted entries are skipped.
    pub fn encrypt_entries(&mut self, ids: &[EntryId], marked: bool) -> Result<Vec<CryptChange>, Diagnostic> {
        let mut targets: BTreeSet<EntryId> = ids.iter().cloned().collect();
        if marked {
            targets.extend(self.marked_plaintext());
        }
        if !self.crypt.keyring().is_available() {
            return Err(Diagnostic::error(E_ENCRYPT, "refusing to encrypt: no age identity to verify the round trip")
                .with_note(format!("set {} to your identity file", helia_crypt::IDENTITY_ENV)));
        }
        // Entries created since the last scan (e.g. before a watcher saw them).
        let unknown: Vec<String> =
            targets.iter().filter(|id| !self.slots.contains_key(*id)).map(|id| format!("{id}.hel")).collect();
        if !unknown.is_empty() {
            let mut found = vec![];
            for r in self.config.entry_roots() {
                find_files(&r, &unknown, &mut found);
            }
            self.apply_changes(&found);
        }
        let mut out = vec![];
        let mut touched = vec![];
        for id in &targets {
            let plain = self.plain_project_file(id)?;
            if helia_crypt::is_encrypted_path(&plain) {
                continue;
            }
            let enc = helia_crypt::encrypted_path_for(&plain);
            if enc.exists() {
                return Err(Diagnostic::error(E_ENCRYPT, format!("{} already exists", self.rel(&enc))));
            }
            let text = std::fs::read_to_string(&plain).map_err(|e| io_diag(codes::E_IO, &plain, e))?;
            let ct = self.encrypt_checked(&enc, &text, true)?;
            helia_store::atomic_write(&enc, &ct).map_err(|e| io_diag(codes::E_IO, &enc, e))?;
            // Verify what is on disk before removing the plaintext.
            let back = self.read_entry_text(&enc);
            if back.as_deref() != Ok(text.as_str()) {
                let _ = std::fs::remove_file(&enc);
                return Err(Diagnostic::error(E_ENCRYPT, format!("{}: verification failed", self.rel(&enc))));
            }
            std::fs::remove_file(&plain).map_err(|e| io_diag(codes::E_IO, &plain, e))?;
            out.push(CryptChange { id: id.clone(), from: self.rel(&plain), to: self.rel(&enc) });
            touched.push(plain);
            touched.push(enc);
        }
        self.apply_changes(&touched);
        Ok(out)
    }

    /// `helia decrypt`: the decrypted text of an encrypted entry. With `write`,
    /// also replace `<id>.hel.age` by the plaintext `<id>.hel`.
    pub fn decrypt_entry(&mut self, id: &EntryId, write: bool) -> Result<String, Diagnostic> {
        let enc = self.plain_project_file(id)?;
        if !helia_crypt::is_encrypted_path(&enc) {
            return Err(Diagnostic::error(E_DECRYPT, format!("`{id}` is not encrypted ({})", self.rel(&enc))));
        }
        let text = self.read_entry_text(&enc)?;
        if write {
            let plain = helia_crypt::plain_path_for(&enc);
            if plain.exists() {
                return Err(Diagnostic::error(E_DECRYPT, format!("{} already exists", self.rel(&plain))));
            }
            helia_store::atomic_write(&plain, text.as_bytes()).map_err(|e| io_diag(codes::E_IO, &plain, e))?;
            std::fs::remove_file(&enc).map_err(|e| io_diag(codes::E_IO, &enc, e))?;
            self.apply_changes(&[plain, enc]);
        }
        Ok(text)
    }

    /// Decrypt an encrypted entry file by path (editors: `helia decrypt
    /// --stdout FILE`). The file need not be scanned yet.
    pub fn decrypt_file(&self, path: &Utf8Path) -> Result<String, Diagnostic> {
        if !helia_crypt::is_encrypted_path(path) {
            return Err(Diagnostic::error(E_DECRYPT, format!("{path} is not an encrypted entry (*.hel.age)")));
        }
        self.read_entry_text(path)
    }

    /// Save editor text to an encrypted entry file (`helia encrypt --stdin
    /// FILE`, daemon `encryption.save`): encrypt, verify, write atomically,
    /// update the project. Refuses when the plaintext `<id>.hel` exists.
    pub fn save_encrypted(&mut self, path: &Utf8Path, text: &str) -> Result<Utf8PathBuf, Diagnostic> {
        let path = if path.is_relative() { self.root.join(path) } else { path.to_owned() };
        // The path as given, else with its directory resolved (`/var/..` is
        // `/private/var/..` on macOS) for a resolved root; the file itself
        // may not exist yet.
        let resolved = match (path.parent().and_then(|d| d.canonicalize_utf8().ok()), path.file_name()) {
            (Some(dir), Some(name)) => Some(dir.join(name)),
            _ => None,
        };
        let path = match resolved {
            Some(r) if self.classify_encrypted(&path).is_none() => r,
            _ => path,
        };
        if !helia_crypt::is_encrypted_path(&path) {
            return Err(Diagnostic::error(E_ENCRYPT, format!("{path} is not an encrypted entry path (*.hel.age)")));
        }
        if self.classify_encrypted(&path).is_none() {
            return Err(Diagnostic::error(E_ENCRYPT, format!("{path} is not inside an entry root")));
        }
        let plain = helia_crypt::plain_path_for(&path);
        if plain.exists() {
            return Err(Diagnostic::error(
                E_ENCRYPT,
                format!("plaintext {} exists; remove it or run `helia encrypt`", self.rel(&plain)),
            ));
        }
        self.write_entry_text(&path, text)?;
        self.apply_changes(std::slice::from_ref(&path));
        Ok(path)
    }

    /// `helia encryption rekey`: re-encrypt every encrypted entry to the
    /// current recipients. Fails (changing nothing) if any cannot be
    /// decrypted.
    pub fn encryption_rekey(&mut self) -> Result<Vec<CryptChange>, Diagnostic> {
        let paths: Vec<(EntryId, Utf8PathBuf)> = self
            .slots
            .values()
            .filter_map(|s| {
                s.path().filter(|p| helia_crypt::is_encrypted_path(p)).map(|p| (s.id.clone(), p.to_owned()))
            })
            .collect();
        let mut plans = vec![];
        for (id, p) in &paths {
            let text = self.read_entry_text(p)?;
            plans.push((id.clone(), p.clone(), self.encrypt_checked(p, &text, true)?));
        }
        let mut out = vec![];
        for (id, p, ct) in plans {
            helia_store::atomic_write(&p, &ct).map_err(|e| io_diag(codes::E_IO, &p, e))?;
            let r = self.rel(&p);
            out.push(CryptChange { id, from: r.clone(), to: r });
        }
        let touched: Vec<Utf8PathBuf> = paths.into_iter().map(|(_, p)| p).collect();
        self.apply_changes(&touched);
        Ok(out)
    }

    /// Plaintext project entries whose source carries `encrypt: true`.
    pub fn marked_plaintext(&self) -> Vec<EntryId> {
        self.slots
            .values()
            .filter(|s| s.path().is_some_and(|p| !helia_crypt::is_encrypted_path(p)) && s.rel_path().is_some())
            .filter(|s| helia_crypt::is_marked(&s.source))
            .map(|s| s.id.clone())
            .collect()
    }

    /// `helia encryption status`.
    pub fn encryption_status(&mut self) -> EncryptionStatus {
        self.analyze();
        let (cfg, cfg_error, kr) = {
            let i = self.crypt.inner.lock();
            (i.cfg.clone(), i.cfg_error.clone(), i.keyring.clone())
        };
        let locked = self.crypt.locked.lock().clone();
        let mut entries = vec![];
        for s in self.slots.values() {
            let Some(p) = s.path().filter(|p| helia_crypt::is_encrypted_path(p)) else { continue };
            let err = locked.get(p);
            let title = if err.is_none() {
                s.p1().and_then(|p1| p1.title.clone()).map(|t| helia_core::Content::Inline(t).plain_text())
            } else {
                None
            };
            entries.push(EncryptedEntry {
                id: s.id.clone(),
                path: self.rel(p),
                decryptable: err.is_none(),
                title,
                error: err.map(|e| e.to_string()),
            });
        }
        let marked_plaintext = self.marked_plaintext();
        let mut warnings = vec![];
        if let Some(e) = cfg_error {
            warnings.push(e);
        }
        for id in &marked_plaintext {
            warnings.push(format!(
                "`{id}` is marked `encrypt: true` but stored as plaintext ({}); run `helia encrypt --marked`",
                self.entry_file(id).map(|p| self.rel(&p)).unwrap_or_default()
            ));
        }
        for s in self.slots.values() {
            if let Some(p) = s.path().filter(|p| helia_crypt::is_encrypted_path(p)) {
                let plain = helia_crypt::plain_path_for(p);
                if plain.exists() {
                    warnings.push(format!("plaintext copy {} of an encrypted entry exists", self.rel(&plain)));
                }
            }
        }
        let id_path = cfg.identity_path(&self.root);
        if let Some(p) = &id_path
            && p.starts_with(&self.root)
            && helia_crypt::git_ignored(&self.root, p) != Some(true)
        {
            warnings.push(format!(
                "the identity file {} is inside the project and not gitignored: never commit it",
                self.rel(p)
            ));
        }
        if cfg.recipients.is_empty() && !kr.passphrase {
            warnings.push("no `[encryption] recipients`: `helia encrypt` cannot encrypt".into());
        }
        if let Some(p) = &id_path
            && let Ok(text) = std::fs::read_to_string(p)
        {
            let mine = helia_crypt::public_keys(&text);
            if !mine.is_empty() && !cfg.recipients.is_empty() && !mine.iter().any(|k| cfg.recipients.contains(k)) {
                warnings.push("your identity's public key is not among `[encryption] recipients`".into());
            }
        }
        if !entries.is_empty() {
            for (name, prof) in &self.config.profiles {
                if prof.visibilities.iter().any(|v| v == "private") {
                    let out = self.root.join(&prof.output);
                    if helia_crypt::git_ignored(&self.root, &out) == Some(false) {
                        warnings.push(format!(
                            "output directory {} of profile `{name}` (which includes private entries) is not gitignored",
                            self.rel(&out)
                        ));
                    }
                }
            }
        }
        EncryptionStatus {
            recipients: cfg.recipients.clone(),
            identity: id_path.map(|p| p.to_string()),
            identity_ok: kr.is_available(),
            identity_error: if kr.is_available() { None } else { kr.error.as_ref().map(|e| e.to_string()) },
            passphrase: kr.passphrase,
            entries,
            marked_plaintext,
            warnings,
        }
    }

    // ------------------------------------------------------------ store hygiene

    /// Extern requests made by an encrypted entry (first-pass data externs,
    /// second-pass data externs, and islands of its page and transcluded
    /// content), from the memos.
    fn encrypted_requests(&self) -> Vec<Arc<ExternRequest>> {
        let mut out: Vec<Arc<ExternRequest>> = vec![];
        for s in self.slots.values() {
            if !s.path().is_some_and(helia_crypt::is_encrypted_path) || self.crypt.is_locked_slot(s) {
                continue;
            }
            let mut deps = vec![];
            if let Some(p1) = s.p1() {
                deps.extend(p1.deps.iter().map(|(d, _)| d.clone()));
            }
            if let Some(p2) = s.p2() {
                deps.extend(p2.deps.iter().map(|(d, _)| d.clone()));
                let mut isl = vec![];
                crate::islands::content_islands(&p2.page, &mut isl);
                crate::islands::content_islands(&p2.transcluded, &mut isl);
                out.extend(isl.into_iter().map(Arc::new));
            }
            for d in deps {
                if let crate::deps::Dep::DataExtern(r) = d {
                    out.push(r.0.clone());
                }
            }
        }
        out
    }

    /// Move store objects derived from encrypted entries (extern results
    /// and `asset` extern outputs) to the store's gitignored `private/`
    /// overlay. Run after every build; returns the number of keys moved.
    pub fn crypt_quarantine(&self) -> usize {
        let reqs = self.encrypted_requests();
        let mut n = 0;
        let mut seen = BTreeSet::new();
        for r in reqs {
            let key = self.runner.store_key(&r);
            if !seen.insert(key) {
                continue;
            }
            let committed = self.store.committed_paths(EXTERN_NS, &key);
            let was_committed = committed.first().is_some_and(|p| p.exists());
            if let Ok(Some(obj)) = self.store.quarantine_keyed(EXTERN_NS, &key) {
                if was_committed {
                    n += 1;
                }
                if let Some(bytes) = self.store.get(&obj)
                    && let Ok(ExternResult::Asset(a)) = serde_json::from_slice::<ExternResult>(&bytes)
                {
                    let _ = self.store.quarantine_object(&a.hash);
                }
            }
        }
        n
    }

    /// Committed store paths that would hold data derived from encrypted
    /// entries (for the pre-commit check).
    fn encrypted_store_paths(&self) -> BTreeSet<Utf8PathBuf> {
        let mut out = BTreeSet::new();
        for r in self.encrypted_requests() {
            let key = self.runner.store_key(&r);
            out.extend(self.store.committed_paths(EXTERN_NS, &key));
            if let Some(bytes) = self.store.get_keyed(EXTERN_NS, &key)
                && let Ok(ExternResult::Asset(a)) = serde_json::from_slice::<ExternResult>(&bytes)
            {
                out.insert(self.store.committed_object_path(&a.hash));
            }
        }
        out
    }

    /// `helia encryption check --staged`: refuse a commit that stages the
    /// plaintext of an entry marked `encrypt: true`, an age identity, the
    /// store's private overlay, or store objects derived from encrypted
    /// entries (which are also moved out of the committed store).
    pub fn encryption_check_staged(&mut self) -> StagedCheck {
        let mut ck = StagedCheck::default();
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(self.root.as_str())
            .args(["diff", "--cached", "--name-only", "-z", "--diff-filter=ACMR"])
            .output();
        let staged: Vec<String> = match out {
            Ok(o) if o.status.success() => {
                String::from_utf8_lossy(&o.stdout).split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
            }
            _ => {
                ck.warnings.push("not a git repository (nothing to check)".into());
                return ck;
            }
        };
        // Paths from `git diff` are relative to the repository top level.
        let top = std::process::Command::new("git")
            .arg("-C")
            .arg(self.root.as_str())
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| Utf8PathBuf::from(s.trim()))
            .unwrap_or_else(|| self.root.clone());
        let top = std::fs::canonicalize(&top).ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or(top);
        let root = std::fs::canonicalize(&self.root)
            .ok()
            .and_then(|p| Utf8PathBuf::from_path_buf(p).ok())
            .unwrap_or_else(|| self.root.clone());
        let id_path = self.crypt.config().identity_path(&self.root);
        let store_private = self.store.private_dir();
        // Derived store objects: elaborate encrypted entries (needs the key).
        let enc_ids: Vec<EntryId> =
            self.slots.values().filter(|s| self.is_encrypted(&s.id)).map(|s| s.id.clone()).collect();
        let mut derived = BTreeSet::new();
        if !enc_ids.is_empty() {
            if self.crypt.keyring().is_available() {
                for id in &enc_ids {
                    let _ = self.entry_islands(id);
                }
                derived = self.encrypted_store_paths();
                ck.quarantined = self.crypt_quarantine();
            } else {
                ck.warnings
                    .push("no age identity: store objects derived from encrypted entries cannot be checked".into());
            }
        }
        let canon = |p: &Utf8Path| -> Utf8PathBuf {
            let rel = p.strip_prefix(&self.root).map(|r| r.to_owned()).unwrap_or_else(|_| p.to_owned());
            root.join(rel)
        };
        let derived: BTreeSet<Utf8PathBuf> = derived.iter().map(|p| canon(p)).collect();
        let store_private = canon(&store_private);
        let store_root = canon(self.store.root());
        let id_path = id_path.map(|p| canon(&p));
        for rel in staged {
            let abs = top.join(&rel);
            let show = || {
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(top.as_str())
                    .args(["show", &format!(":{rel}")])
                    .output()
                    .ok()
                    .map(|o| o.stdout)
                    .unwrap_or_default()
            };
            if id_path.as_ref() == Some(&abs) {
                ck.violations.push(format!("{rel}: the age identity file is staged"));
                continue;
            }
            if abs.starts_with(&store_private) {
                ck.violations.push(format!("{rel}: the store's private overlay must not be committed"));
                continue;
            }
            // A build cache outside the private overlay (it may hold private
            // content): moved back into the overlay.
            if let Ok(inner) = abs.strip_prefix(&store_root)
                && inner.starts_with("cache")
            {
                ck.violations.push(format!("{rel}: build caches belong in the store's private overlay"));
                let to = store_private.join(inner);
                if let Some(d) = to.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                if std::fs::rename(&abs, &to).is_ok() {
                    ck.quarantined += 1;
                }
                continue;
            }
            if derived.contains(&abs) {
                ck.violations.push(format!(
                    "{rel}: store object derived from an encrypted entry (moved to the private overlay; unstage it with `git rm --cached {rel}`)"
                ));
                continue;
            }
            if rel.ends_with(".hel") || rel.ends_with(".fx") {
                let content = String::from_utf8_lossy(&show()).to_string();
                if helia_crypt::is_marked(&content) {
                    ck.violations.push(format!(
                        "{rel}: plaintext of an entry marked `encrypt: true` (run `helia encrypt --marked`, then stage the .hel.age)"
                    ));
                    continue;
                }
            }
            if !rel.ends_with(".age") && abs.starts_with(&root) {
                let content = show();
                if content.windows(15).any(|w| w == b"AGE-SECRET-KEY-") {
                    ck.violations.push(format!("{rel}: contains an age secret key"));
                }
            }
        }
        ck
    }

    /// `helia hook install pre-commit`: write `.git/hooks/pre-commit` (refusing
    /// to overwrite a foreign hook unless `force`).
    pub fn install_pre_commit_hook(&self, force: bool) -> Result<Utf8PathBuf, Diagnostic> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(self.root.as_str())
            .args(["rev-parse", "--git-path", "hooks"])
            .output()
            .map_err(|e| Diagnostic::error(codes::E_IO, format!("git: {e}")))?;
        if !out.status.success() {
            return Err(Diagnostic::error(codes::E_IO, "not a git repository"));
        }
        let hooks = Utf8PathBuf::from(String::from_utf8_lossy(&out.stdout).trim().to_string());
        let hooks = if hooks.is_relative() { self.root.join(hooks) } else { hooks };
        std::fs::create_dir_all(&hooks).map_err(|e| io_diag(codes::E_IO, &hooks, e))?;
        let path = hooks.join("pre-commit");
        if let Ok(old) = std::fs::read_to_string(&path)
            && !old.contains(helia_crypt::HOOK_MARKER)
            && !old.contains(helia_crypt::LEGACY_HOOK_MARKER)
            && !force
        {
            return Err(Diagnostic::error(codes::E_IO, format!("{path} exists and is not helia's hook (use --force)")));
        }
        std::fs::write(&path, helia_crypt::PRE_COMMIT_HOOK).map_err(|e| io_diag(codes::E_IO, &path, e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
        }
        Ok(path)
    }
}

/// Files under `dir` named one of `names`.
fn find_files(dir: &Utf8Path, names: &[String], out: &mut Vec<Utf8PathBuf>) {
    let Ok(rd) = dir.read_dir_utf8() else { return };
    for e in rd.flatten() {
        if e.file_name().starts_with('.') {
            continue;
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            find_files(e.path(), names, out);
        } else if names.iter().any(|n| n == e.file_name()) {
            out.push(e.path().to_owned());
        }
    }
}
