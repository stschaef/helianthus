//! Encryption at rest for helia entries.
//!
//! An encrypted entry is a file `<id>.hel.age` in an entry root: the entry's
//! source text encrypted with [age](https://age-encryption.org) (binary
//! format) to the recipients listed in `helia.toml`:
//!
//! ```toml
//! [encryption]
//! recipients = ["age1..."]        # X25519 public keys (who can read)
//! identity = "~/.config/helia/age.key"  # optional; HELIA_AGE_IDENTITY wins
//! ```
//!
//! Identities (secret keys) are read from the file named by
//! `$HELIA_AGE_IDENTITY`, else `[encryption] identity` (`~` expanded, relative
//! paths against the project root). The file is an age identity file
//! (`AGE-SECRET-KEY-1...` lines, comments allowed). A passphrase (scrypt)
//! mode is available through `$HELIA_AGE_PASSPHRASE`: it decrypts
//! passphrase-encrypted files and, when `recipients` is empty, encrypts
//! with the passphrase.
//!
//! This crate is pure: no project state. `helia-build` decrypts in memory while
//! scanning, `helia-cli` / `helia-daemon` expose `encrypt`, `decrypt`, `status`,
//! `rekey`, and the git pre-commit hook.

use std::io::{Read, Write};
use std::str::FromStr;
use std::sync::Arc;

use camino::{Utf8Path, Utf8PathBuf};

/// File name suffix of an encrypted entry.
pub const SUFFIX: &str = ".hel.age";
/// Environment variable naming the identity file.
pub const IDENTITY_ENV: &str = "HELIA_AGE_IDENTITY";
/// Environment variable holding a passphrase (scrypt mode).
pub const PASSPHRASE_ENV: &str = "HELIA_AGE_PASSPHRASE";

/// `HELIA_<name>`, else the pre-rename `FX_<name>` (`name` given with the
/// `HELIA_` prefix). Same rule as `helia_core::naming::env_var`.
fn env_var(name: &str) -> Option<String> {
    std::env::var(name).ok().or_else(|| std::env::var(format!("FX_{}", name.strip_prefix("HELIA_")?)).ok())
}

/// The meta field marking an entry that must be stored encrypted.
pub const MARK_FIELD: &str = "encrypt";

/// File name suffix of an encrypted entry before the rename to Helianthus
/// (still read; `helia migrate-ext` renames such files).
pub const LEGACY_SUFFIX: &str = ".fx.age";

/// Is `p` an encrypted entry file (`*.hel.age`, or legacy `*.fx.age`)?
pub fn is_encrypted_path(p: &Utf8Path) -> bool {
    encrypted_stem(p).is_some()
}

/// The entry ID (file stem) of an encrypted entry file.
pub fn encrypted_stem(p: &Utf8Path) -> Option<&str> {
    let n = p.file_name()?;
    n.strip_suffix(SUFFIX).or_else(|| n.strip_suffix(LEGACY_SUFFIX)).filter(|s| !s.is_empty())
}

/// `<dir>/<id>.hel` → `<dir>/<id>.hel.age`, and back.
pub fn encrypted_path_for(plain: &Utf8Path) -> Utf8PathBuf {
    Utf8PathBuf::from(format!("{plain}.age"))
}

/// `<dir>/<id>.hel.age` → `<dir>/<id>.hel`.
pub fn plain_path_for(enc: &Utf8Path) -> Utf8PathBuf {
    Utf8PathBuf::from(enc.as_str().strip_suffix(".age").unwrap_or(enc.as_str()))
}

/// `[encryption]` of helia.toml.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct EncryptionConfig {
    /// age recipients (`age1...`), encrypted to on `helia encrypt` / `rekey`.
    pub recipients: Vec<String>,
    /// Identity file (never commit it).
    pub identity: Option<String>,
}

#[derive(serde::Deserialize, Default)]
struct TomlFile {
    #[serde(default)]
    encryption: EncryptionConfig,
}

impl EncryptionConfig {
    /// Parse the `[encryption]` table out of helia.toml text (other tables
    /// are ignored).
    pub fn from_toml(text: &str) -> Result<Self, String> {
        toml::from_str::<TomlFile>(text).map(|t| t.encryption).map_err(|e| format!("[encryption]: {e}"))
    }

    /// Read `<root>/helia.toml`, else the legacy `<root>/forest.toml`
    /// (missing file or table: defaults).
    pub fn load(root: &Utf8Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(root.join("helia.toml"))
            .or_else(|_| std::fs::read_to_string(root.join("forest.toml")))
            .unwrap_or_default();
        Self::from_toml(&text)
    }

    /// The identity file in effect: `$HELIA_AGE_IDENTITY`, else `identity`.
    pub fn identity_path(&self, root: &Utf8Path) -> Option<Utf8PathBuf> {
        let raw = env_var(IDENTITY_ENV).filter(|s| !s.is_empty()).or_else(|| self.identity.clone())?;
        Some(expand(&raw, root))
    }
}

fn expand(raw: &str, root: &Utf8Path) -> Utf8PathBuf {
    let p = if let Some(rest) = raw.strip_prefix("~/") {
        match std::env::var("HOME") {
            Ok(h) => Utf8PathBuf::from(h).join(rest),
            Err(_) => Utf8PathBuf::from(raw),
        }
    } else {
        Utf8PathBuf::from(raw)
    };
    if p.is_relative() { root.join(p) } else { p }
}

/// Errors, with messages meant for users.
#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum CryptError {
    #[error(
        "no age identity available: set {IDENTITY_ENV} to an identity file, or `[encryption] identity` in helia.toml"
    )]
    NoIdentity,
    #[error("cannot read the age identity file {path}: {msg}")]
    BadIdentity { path: Utf8PathBuf, msg: String },
    #[error(
        "none of the identities in {source_desc} can decrypt this file (wrong key, or it was encrypted to other recipients)"
    )]
    NoMatchingIdentity { source_desc: String },
    #[error("not a valid age file: {0}")]
    Corrupt(String),
    #[error("decrypted text is not UTF-8")]
    NotUtf8,
    #[error(
        "no recipients: add `[encryption] recipients = [\"age1...\"]` to helia.toml (or set {PASSPHRASE_ENV} for passphrase mode)"
    )]
    NoRecipients,
    #[error("invalid recipient {0:?} (expected an age X25519 public key `age1...`)")]
    BadRecipient(String),
    #[error("encryption failed: {0}")]
    Encrypt(String),
}

type Ident = Box<dyn age::Identity + Send + Sync>;

/// The identities available to this process.
#[derive(Clone)]
pub struct Keyring {
    identities: Arc<Vec<Ident>>,
    /// The identity file they came from (if any).
    pub path: Option<Utf8PathBuf>,
    /// Whether a passphrase (scrypt) identity is available.
    pub passphrase: bool,
    /// Why no identity could be loaded (when `identities` is empty).
    pub error: Option<CryptError>,
}

impl std::fmt::Debug for Keyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyring")
            .field("identities", &self.identities.len())
            .field("path", &self.path)
            .field("passphrase", &self.passphrase)
            .field("error", &self.error)
            .finish()
    }
}

impl Keyring {
    /// No identities.
    pub fn empty() -> Keyring {
        Keyring { identities: Arc::new(vec![]), path: None, passphrase: false, error: Some(CryptError::NoIdentity) }
    }

    /// Load the identities for a project (`$HELIA_AGE_IDENTITY`, `[encryption]
    /// identity`, `$HELIA_AGE_PASSPHRASE`). Never fails: a problem is recorded
    /// in `error`.
    pub fn load(root: &Utf8Path, cfg: &EncryptionConfig) -> Keyring {
        let mut ids: Vec<Ident> = vec![];
        let mut error = None;
        let path = cfg.identity_path(root);
        if let Some(p) = &path {
            match Self::read_identity_file(p) {
                Ok(v) => ids.extend(v),
                Err(e) => error = Some(e),
            }
        }
        let passphrase = match env_var(PASSPHRASE_ENV) {
            Some(pw) if !pw.is_empty() => {
                ids.push(Box::new(age::scrypt::Identity::new(age::secrecy::SecretString::from(pw))));
                true
            }
            _ => false,
        };
        if ids.is_empty() && error.is_none() {
            error = Some(CryptError::NoIdentity);
        }
        Keyring { identities: Arc::new(ids), path, passphrase, error }
    }

    /// Identities from an identity file's text.
    pub fn from_identity_text(text: &str) -> Result<Keyring, CryptError> {
        let ids = parse_identities(text).map_err(|msg| CryptError::BadIdentity { path: "<text>".into(), msg })?;
        Ok(Keyring { identities: Arc::new(ids), path: None, passphrase: false, error: None })
    }

    fn read_identity_file(p: &Utf8Path) -> Result<Vec<Ident>, CryptError> {
        let bad = |msg: String| CryptError::BadIdentity { path: p.to_owned(), msg };
        let text = std::fs::read_to_string(p).map_err(|e| bad(e.to_string()))?;
        let ids = parse_identities(&text).map_err(bad)?;
        if ids.is_empty() {
            return Err(bad("no identities in the file".into()));
        }
        Ok(ids)
    }

    /// Whether any identity is available.
    pub fn is_available(&self) -> bool {
        !self.identities.is_empty()
    }

    fn describe(&self) -> String {
        match (&self.path, self.passphrase) {
            (Some(p), true) => format!("{p} and {PASSPHRASE_ENV}"),
            (Some(p), false) => p.to_string(),
            (None, true) => PASSPHRASE_ENV.to_string(),
            (None, false) => "the keyring".to_string(),
        }
    }

    /// Decrypt an age file to bytes.
    pub fn decrypt(&self, bytes: &[u8]) -> Result<Vec<u8>, CryptError> {
        if self.identities.is_empty() {
            return Err(self.error.clone().unwrap_or(CryptError::NoIdentity));
        }
        let dec = age::Decryptor::new(bytes).map_err(|e| CryptError::Corrupt(e.to_string()))?;
        let mut r = match dec.decrypt(self.identities.iter().map(|b| b.as_ref() as &dyn age::Identity)) {
            Ok(r) => r,
            Err(age::DecryptError::NoMatchingKeys) | Err(age::DecryptError::DecryptionFailed) => {
                return Err(CryptError::NoMatchingIdentity { source_desc: self.describe() });
            }
            Err(e) => return Err(CryptError::Corrupt(e.to_string())),
        };
        let mut out = vec![];
        r.read_to_end(&mut out).map_err(|e| CryptError::Corrupt(e.to_string()))?;
        Ok(out)
    }

    /// Decrypt an age file to text.
    pub fn decrypt_text(&self, bytes: &[u8]) -> Result<String, CryptError> {
        String::from_utf8(self.decrypt(bytes)?).map_err(|_| CryptError::NotUtf8)
    }
}

fn parse_identities(text: &str) -> Result<Vec<Ident>, String> {
    let mut ids: Vec<Ident> = vec![];
    for (n, line) in text.lines().enumerate() {
        let l = line.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if l.starts_with("AGE-SECRET-KEY-") {
            let id = age::x25519::Identity::from_str(l).map_err(|e| format!("line {}: {e}", n + 1))?;
            ids.push(Box::new(id));
        } else if l.starts_with("AGE-PLUGIN-") {
            return Err(format!("line {}: age plugins are not supported by helia", n + 1));
        } else {
            return Err(format!("line {}: not an age identity (expected AGE-SECRET-KEY-1...)", n + 1));
        }
    }
    Ok(ids)
}

/// Encrypt `plain` to the configured recipients (or to `$HELIA_AGE_PASSPHRASE`
/// when there are none).
pub fn encrypt(plain: &[u8], cfg: &EncryptionConfig) -> Result<Vec<u8>, CryptError> {
    let enc = if cfg.recipients.is_empty() {
        match env_var(PASSPHRASE_ENV) {
            Some(pw) if !pw.is_empty() => age::Encryptor::with_user_passphrase(age::secrecy::SecretString::from(pw)),
            _ => return Err(CryptError::NoRecipients),
        }
    } else {
        let mut rs: Vec<age::x25519::Recipient> = vec![];
        for r in &cfg.recipients {
            rs.push(age::x25519::Recipient::from_str(r.trim()).map_err(|_| CryptError::BadRecipient(r.clone()))?);
        }
        age::Encryptor::with_recipients(rs.iter().map(|r| r as &dyn age::Recipient))
            .map_err(|e| CryptError::Encrypt(e.to_string()))?
    };
    let mut out = vec![];
    let mut w = enc.wrap_output(&mut out).map_err(|e| CryptError::Encrypt(e.to_string()))?;
    w.write_all(plain).map_err(|e| CryptError::Encrypt(e.to_string()))?;
    w.finish().map_err(|e| CryptError::Encrypt(e.to_string()))?;
    Ok(out)
}

/// A new X25519 identity: `(identity file text, public recipient)`.
pub fn generate_identity() -> (String, String) {
    use age::secrecy::ExposeSecret;
    let id = age::x25519::Identity::generate();
    let public = id.to_public().to_string();
    let text =
        format!("# created by helia encryption keygen\n# public key: {public}\n{}\n", id.to_string().expose_secret());
    (text, public)
}

/// Public recipients of the X25519 identities in an identity file's text.
pub fn public_keys(identity_text: &str) -> Vec<String> {
    identity_text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("AGE-SECRET-KEY-"))
        .filter_map(|l| age::x25519::Identity::from_str(l).ok())
        .map(|i| i.to_public().to_string())
        .collect()
}

/// Does this entry source carry the `encrypt: true` mark in a
/// `helia.meta(..)` call (or `forest.meta(..)`, the deprecated spelling)?
/// A syntactic scan (no evaluation): used by `helia encrypt --marked`,
/// `helia encryption status` and the pre-commit hook.
pub fn is_marked(source: &str) -> bool {
    ["helia.meta(", "forest.meta("].iter().any(|call| is_marked_in(source, call))
}

fn is_marked_in(source: &str, call: &str) -> bool {
    let mut rest = source;
    while let Some(i) = rest.find(call) {
        let args = &rest[i + call.len()..];
        let mut depth = 1usize;
        let mut end = args.len();
        for (j, c) in args.char_indices() {
            match c {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = j;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &args[..end];
        let mut s = body;
        while let Some(k) = s.find(MARK_FIELD) {
            let before_ok =
                k == 0 || !s[..k].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_');
            let after = s[k + MARK_FIELD.len()..].trim_start();
            if before_ok && let Some(v) = after.strip_prefix(':') {
                let v = v.trim_start();
                if v.starts_with("true") && !v[4..].starts_with(|c: char| c.is_alphanumeric() || c == '-' || c == '_') {
                    return true;
                }
            }
            s = &s[k + MARK_FIELD.len()..];
        }
        rest = &args[end..];
    }
    false
}

/// `git check-ignore`: `Some(true)` ignored, `Some(false)` not ignored,
/// `None` not a git repository (or git unavailable).
pub fn git_ignored(root: &Utf8Path, path: &Utf8Path) -> Option<bool> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(root.as_str())
        .args(["check-ignore", "-q", "--no-index", "--"])
        .arg(path.as_str())
        .output()
        .ok()?;
    match out.status.code() {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    }
}

/// The pre-commit hook installed by `helia hook install pre-commit`.
pub const PRE_COMMIT_HOOK: &str = r#"#!/bin/sh
# helia pre-commit hook (installed by `helia hook install pre-commit`).
# Refuses to commit plaintext of entries marked `encrypt: true`, identity
# files, and store objects derived from encrypted entries.
HELIA="${HELIA:-helia}"
exec "$HELIA" encryption check --staged --no-daemon
"#;

/// Marker line identifying the hook as helia's (so reinstalling is safe).
pub const HOOK_MARKER: &str = "helia pre-commit hook";
/// The marker of hooks installed before the rename (`fx pre-commit hook`).
pub const LEGACY_HOOK_MARKER: &str = "fx pre-commit hook";

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_for(public: &str) -> EncryptionConfig {
        EncryptionConfig { recipients: vec![public.to_string()], identity: None }
    }

    #[test]
    fn round_trip_and_wrong_key() {
        let (text, public) = generate_identity();
        let enc = encrypt("secret CANARY".as_bytes(), &cfg_for(&public)).unwrap();
        assert!(enc.starts_with(b"age-encryption.org/v1"));
        assert!(!enc.windows(6).any(|w| w == b"CANARY"));
        let kr = Keyring::from_identity_text(&text).unwrap();
        assert_eq!(kr.decrypt_text(&enc).unwrap(), "secret CANARY");
        let (other, _) = generate_identity();
        let kr2 = Keyring::from_identity_text(&other).unwrap();
        assert!(matches!(kr2.decrypt(&enc), Err(CryptError::NoMatchingIdentity { .. })));
        assert!(matches!(Keyring::empty().decrypt(&enc), Err(CryptError::NoIdentity)));
        assert!(matches!(kr.decrypt(b"not age"), Err(CryptError::Corrupt(_))));
        assert_eq!(public_keys(&text), vec![public]);
    }

    #[test]
    fn config_and_paths() {
        let c = EncryptionConfig::from_toml(
            "[project]\nentries=[\"trees\"]\n[encryption]\nrecipients = [\"age1x\"]\nidentity = \"k.txt\"\n",
        )
        .unwrap();
        assert_eq!(c.recipients, vec!["age1x"]);
        assert_eq!(EncryptionConfig::from_toml("").unwrap(), EncryptionConfig::default());
        let p = Utf8Path::new("/f/trees/a-0001.hel.age");
        assert!(is_encrypted_path(p));
        assert!(!is_encrypted_path(Utf8Path::new("/f/.hel.age")));
        assert_eq!(encrypted_stem(p), Some("a-0001"));
        assert_eq!(plain_path_for(p), Utf8Path::new("/f/trees/a-0001.hel"));
        assert_eq!(encrypted_path_for(Utf8Path::new("/f/a.hel")), Utf8Path::new("/f/a.hel.age"));
        let legacy = Utf8Path::new("/f/trees/a-0001.fx.age");
        assert!(is_encrypted_path(legacy));
        assert_eq!(encrypted_stem(legacy), Some("a-0001"));
        assert_eq!(plain_path_for(legacy), Utf8Path::new("/f/trees/a-0001.fx"));
        assert!(matches!(
            encrypt(b"x", &EncryptionConfig { recipients: vec!["nope".into()], identity: None }),
            Err(CryptError::BadRecipient(_))
        ));
    }

    #[test]
    fn marks() {
        assert!(is_marked("#helia.meta(title: [A], encrypt: true)\n"));
        assert!(is_marked("#helia.meta(\n  title: [A (b)],\n  encrypt:true,\n)"));
        assert!(!is_marked("#helia.meta(title: [A], encrypt: false)\nencrypt: true"));
        assert!(!is_marked("#helia.meta(no-encrypt: true, encrypted: true)"));
        assert!(!is_marked("#helia.meta(encrypt: truex)"));
        assert!(is_marked("#forest.meta(title: [A], encrypt: true)\n"));
    }
}
