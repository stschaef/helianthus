//! Which files sync: everything under the root except what the project's
//! `.gitignore` ignores, version-control and build directories, editor
//! droppings, and the sync state itself.

use camino::{Utf8Path, Utf8PathBuf};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

const BUILTIN: &[&str] =
    &[".git/", ".jj/", ".helia/", "output/", ".store/", "*~", "\\#*#", ".#*", ".DS_Store", "*.helia-sync-tmp"];

/// Largest file synced as text; larger files sync as blobs.
pub const MAX_TEXT: usize = 4 << 20;

const BLOB_EXTENSIONS: &[&str] = &[
    "pdf", "png", "jpg", "jpeg", "gif", "webp", "heic", "svgz", "zip", "gz", "age", "woff", "woff2", "ttf", "otf",
    "mp4", "mov", "mp3", "wav", "ico", "wasm",
];

pub struct Filter {
    root: Utf8PathBuf,
    ignore: Gitignore,
}

impl Filter {
    pub fn new(root: &Utf8Path) -> Filter {
        let mut b = GitignoreBuilder::new(root.as_std_path());
        let _ = b.add(root.join(".gitignore").as_std_path());
        for l in BUILTIN {
            let _ = b.add_line(None, l);
        }
        let ignore = b.build().unwrap_or_else(|_| Gitignore::empty());
        Filter { root: root.to_owned(), ignore }
    }

    /// Whether the relative path `rel` (a file, or a directory with `dir`)
    /// is synced.
    pub fn includes(&self, rel: &str, dir: bool) -> bool {
        if rel.is_empty() {
            return true;
        }
        let abs = self.root.join(rel);
        !self.ignore.matched_path_or_any_parents(abs.as_std_path(), dir).is_ignore()
    }
}

/// Whether `bytes` at `path` sync as text.
pub fn is_text(path: &str, bytes: &[u8]) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    if BLOB_EXTENSIONS.contains(&ext.as_str()) || bytes.len() > MAX_TEXT || bytes.contains(&0) {
        return false;
    }
    std::str::from_utf8(bytes).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_and_gitignore() {
        let d = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(d.path()).unwrap();
        std::fs::write(root.join(".gitignore"), "secret/\n*.log\n").unwrap();
        let f = Filter::new(root);
        assert!(f.includes("entries/x.hel", false));
        assert!(!f.includes(".git/config", false));
        assert!(!f.includes("output/index.html", false));
        assert!(!f.includes("entries/#x.hel#", false));
        assert!(!f.includes("secret/a", false));
        assert!(!f.includes("a.log", false));
        assert!(f.includes(".gitignore", false));
    }

    #[test]
    fn text_or_blob() {
        assert!(is_text("a.hel", b"hello"));
        assert!(!is_text("a.pdf", b"hello"));
        assert!(!is_text("a.bin", &[0, 1]));
        assert!(!is_text("a.txt", &[0xff, 0xfe]));
    }
}
