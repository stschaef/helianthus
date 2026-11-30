//! The tool's names on disk and in the environment, with the transition
//! shims for projects and setups made before the rename from `fx` to
//! Helianthus (`helia`), and before Helianthus dropped Forester's
//! vocabulary.
//!
//! - Entry files are `<id>.hel` (encrypted: `<id>.hel.age`); `<id>.fx` and
//!   `<id>.fx.age` are still accepted (`helia migrate-ext` renames them).
//! - Environment variables are `HELIA_*`; [`env_var`] falls back to the old
//!   `FX_*` name when the new one is unset.
//! - The local state directory is `<root>/.helia/`; [`state_dir`] renames an
//!   existing `<root>/.fx/` on first use.
//! - The configuration file is `<root>/helia.toml`; a project with only the
//!   pre-rename `<root>/forest.toml` still works ([`config_path`]).
//! - The language namespace is `helia.*`; `forest.*` is a deprecated alias
//!   ([`is_namespace`], [`namespace_member`]).

use camino::{Utf8Path, Utf8PathBuf};
use std::ffi::OsString;

/// Extension of entry files (without the dot).
pub const ENTRY_EXT: &str = "hel";
/// Extension of entry files before the rename (still accepted).
pub const LEGACY_ENTRY_EXT: &str = "fx";
/// Suffix of encrypted entry files.
pub const ENCRYPTED_SUFFIX: &str = ".hel.age";
/// Suffix of encrypted entry files before the rename (still accepted).
pub const LEGACY_ENCRYPTED_SUFFIX: &str = ".fx.age";
/// Name of the local, untracked state directory under a project root.
pub const STATE_DIR: &str = ".helia";
/// Name of the state directory before the rename (migrated on first use).
pub const LEGACY_STATE_DIR: &str = ".fx";
/// Prefix of environment variables.
pub const ENV_PREFIX: &str = "HELIA_";
/// Prefix of environment variables before the rename (read as a fallback).
pub const LEGACY_ENV_PREFIX: &str = "FX_";

/// Name of the configuration file at the project root.
pub const CONFIG_FILE: &str = "helia.toml";
/// Name of the configuration file before the rename (still read).
pub const LEGACY_CONFIG_FILE: &str = "forest.toml";
/// The language namespace (`helia.meta`, `helia.link`, ...).
pub const NAMESPACE: &str = "helia";
/// The namespace before the rename, kept as a deprecated alias.
pub const LEGACY_NAMESPACE: &str = "forest";

/// Does `dir` contain a configuration file (`helia.toml`, or the legacy
/// `forest.toml`)? This is what makes a directory a project root.
pub fn has_config(dir: &Utf8Path) -> bool {
    dir.join(CONFIG_FILE).is_file() || dir.join(LEGACY_CONFIG_FILE).is_file()
}

/// The configuration file of the project at `root`: `helia.toml`, else an
/// existing legacy `forest.toml`, else `helia.toml` (which may not exist).
pub fn config_path(root: &Utf8Path) -> Utf8PathBuf {
    let new = root.join(CONFIG_FILE);
    let old = root.join(LEGACY_CONFIG_FILE);
    if !new.is_file() && old.is_file() { old } else { new }
}

/// Is `root` configured only through the legacy `forest.toml`?
pub fn uses_legacy_config(root: &Utf8Path) -> bool {
    !root.join(CONFIG_FILE).is_file() && root.join(LEGACY_CONFIG_FILE).is_file()
}

/// Is `name` the language namespace (`helia`, or the deprecated `forest`)?
pub fn is_namespace(name: &str) -> bool {
    name == NAMESPACE || name == LEGACY_NAMESPACE
}

/// The member of a namespaced name: `"helia.meta"` and `"forest.meta"` both
/// give `Some("meta")`; other names give `None`.
pub fn namespace_member(name: &str) -> Option<&str> {
    name.strip_prefix("helia.").or_else(|| name.strip_prefix("forest."))
}

/// Is `callee` (source text such as `helia.meta`) the namespace member
/// `member`, under either namespace name?
pub fn is_namespace_call(callee: &str, member: &str) -> bool {
    namespace_member(callee.trim()) == Some(member)
}

/// Is `ext` an entry file extension (`hel`, or the legacy `fx`)?
pub fn is_entry_ext(ext: &str) -> bool {
    ext == ENTRY_EXT || ext == LEGACY_ENTRY_EXT
}

/// Is `p` a plaintext entry file (`*.hel` or legacy `*.fx`)?
pub fn is_entry_path(p: &Utf8Path) -> bool {
    p.extension().is_some_and(is_entry_ext)
}

/// Is `p` a plaintext entry file with the legacy `.fx` extension?
pub fn is_legacy_entry_path(p: &Utf8Path) -> bool {
    p.extension() == Some(LEGACY_ENTRY_EXT) || p.as_str().ends_with(LEGACY_ENCRYPTED_SUFFIX)
}

/// `<id>` of an entry file name (`<id>.hel` or `<id>.fx`), if it is one.
pub fn entry_stem(file_name: &str) -> Option<&str> {
    file_name.strip_suffix(".hel").or_else(|| file_name.strip_suffix(".fx")).filter(|s| !s.is_empty())
}

/// The file name of a new entry: `<id>.hel`.
pub fn entry_file_name(id: &str) -> String {
    format!("{id}.{ENTRY_EXT}")
}

/// `(HELIA_<name>, FX_<name>)`; `name` may carry the `HELIA_` prefix.
pub fn env_names(name: &str) -> (String, String) {
    let bare = name.strip_prefix(ENV_PREFIX).unwrap_or(name);
    (format!("{ENV_PREFIX}{bare}"), format!("{LEGACY_ENV_PREFIX}{bare}"))
}

/// The environment variable `HELIA_<name>`, else (during the transition)
/// `FX_<name>`. `name` may be given with or without the `HELIA_` prefix:
/// `env_var("HELIA_TODAY")` and `env_var("TODAY")` are the same. Tests
/// should set the `HELIA_` names.
pub fn env_var(name: &str) -> Option<String> {
    let (new, old) = env_names(name);
    std::env::var(new).ok().or_else(|| std::env::var(old).ok())
}

/// [`env_var`] for values that need not be UTF-8.
pub fn env_var_os(name: &str) -> Option<OsString> {
    let (new, old) = env_names(name);
    std::env::var_os(new).or_else(|| std::env::var_os(old))
}

/// Is the flag `HELIA_<name>` (or `FX_<name>`) set to something other than
/// empty or `0`?
pub fn env_flag(name: &str) -> bool {
    env_var_os(name).is_some_and(|v| !v.is_empty() && v != "0")
}

/// `<root>/.helia`, without touching the file system.
pub fn state_dir_path(root: &Utf8Path) -> Utf8PathBuf {
    root.join(STATE_DIR)
}

/// `<root>/.helia`, first renaming a pre-rename `<root>/.fx` directory when
/// it exists and `.helia` does not. The directory itself is not created.
pub fn state_dir(root: &Utf8Path) -> Utf8PathBuf {
    let new = root.join(STATE_DIR);
    let old = root.join(LEGACY_STATE_DIR);
    if !new.exists() && old.is_dir() {
        // Best effort: on failure (e.g. a read-only project) keep using the
        // new path; the old state is then simply not carried over.
        let _ = std::fs::rename(&old, &new);
    }
    new
}

/// `<root>/.helia/<rel>` (see [`state_dir`]).
pub fn state_file(root: &Utf8Path, rel: &str) -> Utf8PathBuf {
    state_dir(root).join(rel)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_alias() {
        assert!(is_namespace("helia") && is_namespace("forest") && !is_namespace("calc"));
        assert_eq!(namespace_member("helia.meta"), Some("meta"));
        assert_eq!(namespace_member("forest.link-type"), Some("link-type"));
        assert_eq!(namespace_member("calc.abs"), None);
        assert!(is_namespace_call(" forest.meta", "meta"));
        assert!(!is_namespace_call("helia.metadata", "meta"));
    }

    #[test]
    fn config_discovery() {
        let dir = std::env::temp_dir().join(format!("helia-naming-config-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.clone()).unwrap();
        assert!(!has_config(&root));
        assert_eq!(config_path(&root), root.join("helia.toml"));
        std::fs::write(root.join("forest.toml"), "").unwrap();
        assert!(has_config(&root) && uses_legacy_config(&root));
        assert_eq!(config_path(&root), root.join("forest.toml"));
        std::fs::write(root.join("helia.toml"), "").unwrap();
        assert!(!uses_legacy_config(&root));
        assert_eq!(config_path(&root), root.join("helia.toml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extensions() {
        assert!(is_entry_path(Utf8Path::new("a/b-0001.hel")));
        assert!(is_entry_path(Utf8Path::new("a/b-0001.fx")));
        assert!(!is_entry_path(Utf8Path::new("a/b-0001.typ")));
        assert!(is_legacy_entry_path(Utf8Path::new("a/b-0001.fx")));
        assert!(is_legacy_entry_path(Utf8Path::new("a/b-0001.fx.age")));
        assert!(!is_legacy_entry_path(Utf8Path::new("a/b-0001.hel")));
        assert_eq!(entry_stem("x-1.hel"), Some("x-1"));
        assert_eq!(entry_stem("x-1.fx"), Some("x-1"));
        assert_eq!(entry_stem(".hel"), None);
        assert_eq!(entry_file_name("x-1"), "x-1.hel");
    }

    #[test]
    fn env_names_accept_either_form() {
        let want = ("HELIA_TODAY".to_string(), "FX_TODAY".to_string());
        assert_eq!(env_names("TODAY"), want);
        assert_eq!(env_names("HELIA_TODAY"), want);
    }

    #[test]
    fn state_dir_migrates() {
        let tmp = std::env::temp_dir().join(format!("helia-naming-{}", std::process::id()));
        let root = Utf8PathBuf::from_path_buf(tmp).unwrap();
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".fx")).unwrap();
        std::fs::write(root.join(".fx/clock.json"), "{}").unwrap();
        let d = state_dir(&root);
        assert_eq!(d, root.join(".helia"));
        assert!(root.join(".helia/clock.json").is_file());
        assert!(!root.join(".fx").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
