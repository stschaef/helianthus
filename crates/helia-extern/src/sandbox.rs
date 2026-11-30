//! Sandboxing for command externs.
//!
//! v1 is *path discipline*: the extern runs in a fresh scratch directory
//! holding only its declared inputs, with a cleared environment, and argv may
//! not mention absolute paths (or `..` escapes, or `~`) outside the scratch
//! directory and the declared `read_paths`. Path discipline does not stop a
//! program from opening arbitrary files on its own.
//!
//! When `bwrap` (bubblewrap) is available the runner can additionally run
//! the extern in a mount namespace that contains only system software
//! directories (read-only), the command's directory, the declared
//! `read_paths` (read-only) and the scratch directory (read-write), with the
//! network unshared unless allowed. See [`SandboxMode`].

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, codes};

/// How command externs are confined.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SandboxMode {
    /// Path discipline only (the v1 default).
    #[default]
    PathDiscipline,
    /// Use bubblewrap when it is installed and works, else path discipline.
    Auto,
    /// Require bubblewrap; running an extern without it is `E-SANDBOX`.
    Strict,
}

impl SandboxMode {
    /// Read `HELIA_SANDBOX_STRICT`: `1`/`true`/`strict` → [`SandboxMode::Strict`],
    /// `auto` → [`SandboxMode::Auto`], `0`/`false` →
    /// [`SandboxMode::PathDiscipline`]; unset or unknown → `default`.
    pub fn from_env(default: SandboxMode) -> SandboxMode {
        match helia_core::naming::env_var("HELIA_SANDBOX_STRICT").map(|s| s.to_ascii_lowercase()).as_deref() {
            Some("1" | "true" | "strict" | "yes") => SandboxMode::Strict,
            Some("auto") => SandboxMode::Auto,
            Some("0" | "false" | "no") => SandboxMode::PathDiscipline,
            _ => default,
        }
    }
}

/// Path of a working `bwrap`, probed once per process.
pub fn bwrap_path() -> Option<&'static Path> {
    static P: OnceLock<Option<PathBuf>> = OnceLock::new();
    P.get_or_init(|| {
        let p = which("bwrap", std::env::var_os("PATH").as_deref())?;
        // User namespaces may be disabled; probe with a trivial sandbox.
        let ok = Command::new(&p)
            .args(["--ro-bind", "/", "/", "--unshare-all", "--die-with-parent", "true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        ok.then_some(p)
    })
    .as_deref()
}

/// Find an executable named `name` in a PATH-like list.
pub fn which(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    for dir in std::env::split_paths(path?) {
        let p = dir.join(name);
        if is_executable(&p) {
            return Some(p);
        }
    }
    None
}

pub(crate) fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

/// Check argv (excluding `argv[0]`) against path discipline.
pub fn check_args(args: &[String], scratch: &Utf8Path, read_paths: &[Utf8PathBuf]) -> Result<(), Diagnostic> {
    for a in args {
        for piece in a.split(['=', ':', ',']) {
            let piece = piece.trim();
            let bad = if piece.starts_with('~') {
                true
            } else if piece.starts_with('/') {
                let p = normalize(Utf8Path::new(piece));
                !(p.starts_with(scratch) || read_paths.iter().any(|r| p.starts_with(normalize(r))))
            } else {
                Utf8Path::new(piece).components().any(|c| matches!(c, camino::Utf8Component::ParentDir))
            };
            if bad {
                return Err(Diagnostic::error(
                    codes::E_SANDBOX,
                    format!(
                        "extern argument {a:?} refers to a path outside its scratch directory and declared read paths"
                    ),
                )
                .with_note("declare the path in the extern's `read-paths`, or pass the file as a declared input"));
            }
        }
    }
    Ok(())
}

/// Lexically normalize `a/b/../c` → `a/c` (no filesystem access).
pub fn normalize(p: &Utf8Path) -> Utf8PathBuf {
    let mut out = Utf8PathBuf::new();
    for c in p.components() {
        match c {
            camino::Utf8Component::ParentDir => {
                out.pop();
            }
            camino::Utf8Component::CurDir => {}
            c => out.push(c.as_str()),
        }
    }
    out
}

/// System software directories bound read-only inside bubblewrap.
const SYSTEM_DIRS: &[&str] =
    &["/nix/store", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/run/current-system/sw", "/etc/alternatives"];

/// Build the bubblewrap argv prefix (everything before the command).
pub fn bwrap_args(
    bwrap: &Path,
    scratch: &Utf8Path,
    read_paths: &[Utf8PathBuf],
    extra_ro: &[PathBuf],
    network: bool,
) -> Vec<std::ffi::OsString> {
    let mut v: Vec<std::ffi::OsString> = vec![bwrap.into()];
    let mut push = |a: &str| v.push(a.into());
    push("--unshare-all");
    if network {
        push("--share-net");
    }
    push("--die-with-parent");
    push("--new-session");
    push("--proc");
    push("/proc");
    push("--dev");
    push("/dev");
    push("--tmpfs");
    push("/tmp");
    for d in SYSTEM_DIRS {
        push("--ro-bind-try");
        push(d);
        push(d);
    }
    if network {
        for f in ["/etc/resolv.conf", "/etc/ssl", "/etc/hosts", "/etc/nsswitch.conf"] {
            push("--ro-bind-try");
            push(f);
            push(f);
        }
    }
    for p in extra_ro {
        v.push("--ro-bind-try".into());
        v.push(p.into());
        v.push(p.into());
    }
    for p in read_paths {
        v.push("--ro-bind-try".into());
        v.push(p.as_str().into());
        v.push(p.as_str().into());
    }
    v.push("--bind".into());
    v.push(scratch.as_str().into());
    v.push(scratch.as_str().into());
    v.push("--chdir".into());
    v.push(scratch.as_str().into());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discipline() {
        let s = Utf8Path::new("/store/tmp/x");
        let rp = vec![Utf8PathBuf::from("/data/ok")];
        assert!(check_args(&["-o".into(), "/store/tmp/x/out.svg".into(), "rel.txt".into()], s, &rp).is_ok());
        assert!(check_args(&["--in=/data/ok/a.txt".into()], s, &rp).is_ok());
        for bad in ["/etc/passwd", "read:/etc/passwd", "--f=/data/okay", "../x", "~/secret", "/store/tmp/x/../y"] {
            let e = check_args(&[bad.into()], s, &rp).unwrap_err();
            assert_eq!(e.code, codes::E_SANDBOX, "{bad}");
        }
    }
}
