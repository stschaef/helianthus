//! Finding the project root and the base library.

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::Config;

/// Walk up from `start` to the first directory containing `helia.toml`.
pub fn discover_root(start: &Utf8Path) -> Option<Utf8PathBuf> {
    let mut cur = Some(start.to_owned());
    while let Some(dir) = cur {
        if helia_core::naming::has_config(&dir) {
            return Some(dir);
        }
        cur = dir.parent().map(Utf8Path::to_owned);
    }
    None
}

/// The shipped base library directory, in order of precedence:
///
/// 1. `[project] base` in `helia.toml` (relative to the project root);
/// 2. the `HELIA_BASE_DIR` environment variable;
/// 3. a `base/` directory next to the executable, `../share/helia/base`, or the
///    workspace `base/` when running from a cargo target directory;
/// 4. the workspace `base/` this crate was compiled from.
///
/// A project-local `<root>/base/` overrides this directory file by file (see
/// [`BaseDirs`]).
pub fn shipped_base_dir(config: &Config) -> Utf8PathBuf {
    if let Some(b) = &config.project.base {
        return config.root.join(b);
    }
    if let Some(e) = helia_core::naming::env_var("HELIA_BASE_DIR")
        && !e.is_empty()
    {
        return Utf8PathBuf::from(e);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Ok(exe) = Utf8PathBuf::from_path_buf(exe)
        && let Some(dir) = exe.parent()
    {
        let mut candidates = vec![dir.join("base"), dir.join("../share/helia/base")];
        // target/<dir>/<profile>/helia or target/<profile>/helia inside the workspace.
        let mut up = Some(dir);
        for _ in 0..4 {
            if let Some(u) = up {
                candidates.push(u.join("base"));
                up = u.parent();
            }
        }
        for c in candidates {
            if c.join("entries").join("note.hel").is_file() {
                return normalize(&c);
            }
        }
    }
    normalize(&Utf8Path::new(env!("CARGO_MANIFEST_DIR")).join("../../base"))
}

/// Lexically normalize `a/b/../c` to `a/c` (no filesystem access).
pub fn normalize(p: &Utf8Path) -> Utf8PathBuf {
    let mut out = Utf8PathBuf::new();
    for c in p.components() {
        match c {
            camino::Utf8Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            camino::Utf8Component::CurDir => {}
            other => out.push(other.as_str()),
        }
    }
    out
}

/// The base library as seen by one project: the shipped directory, overridden
/// file by file by `<root>/base/`.
#[derive(Clone, Debug)]
pub struct BaseDirs {
    pub shipped: Utf8PathBuf,
    pub local: Utf8PathBuf,
}

impl BaseDirs {
    pub fn new(config: &Config) -> Self {
        BaseDirs { shipped: shipped_base_dir(config), local: config.root.join("base") }
    }

    /// The effective path of a base file (`rules.dl`, `theme/theme.css`, ...).
    pub fn file(&self, rel: &str) -> Option<Utf8PathBuf> {
        let l = self.local.join(rel);
        if l.is_file() {
            return Some(l);
        }
        let s = self.shipped.join(rel);
        s.is_file().then_some(s)
    }

    /// Directories whose `.hel` files are base entries, shipped first (local
    /// files with the same name win).
    pub fn entry_dirs(&self) -> [Utf8PathBuf; 2] {
        [self.shipped.join("entries"), self.local.join("entries")]
    }

    /// `bin/` directories searched for extern commands.
    pub fn bin_dirs(&self) -> Vec<Utf8PathBuf> {
        vec![self.local.join("bin"), self.shipped.join("bin")]
    }

    /// Is `p` inside one of the base directories?
    pub fn contains(&self, p: &Utf8Path) -> bool {
        p.starts_with(&self.shipped) || p.starts_with(&self.local)
    }
}
