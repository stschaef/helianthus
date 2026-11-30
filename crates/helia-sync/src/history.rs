//! History, written only by the server: git commits of the synced tree at
//! quiet points, and the methods behind `helia history`.

use std::collections::BTreeSet;
use std::io;
use std::process::Command;

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::replica::safe_path;

fn git(root: &Utf8Path, args: &[&str]) -> io::Result<(bool, String)> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output()?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    Ok((out.status.success(), s))
}

fn git_ok(root: &Utf8Path, args: &[&str]) -> io::Result<String> {
    let (ok, s) = git(root, args)?;
    if ok { Ok(s) } else { Err(io::Error::other(format!("git {}: {}", args.join(" "), s.trim()))) }
}

/// A revision name safe to pass to git.
pub fn valid_rev(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.len() < 200
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "._/^~-@{}".contains(c))
}

/// Commit everything changed, naming the devices. `None` when nothing changed.
pub fn commit(root: &Utf8Path, devices: &BTreeSet<String>, message: Option<&str>) -> io::Result<Option<String>> {
    git_ok(root, &["add", "-A"])?;
    let files = git_ok(root, &["diff", "--cached", "--name-only"])?;
    let n = files.lines().filter(|l| !l.is_empty()).count();
    if n == 0 {
        return Ok(None);
    }
    let who =
        if devices.is_empty() { "server".to_string() } else { devices.iter().cloned().collect::<Vec<_>>().join(", ") };
    let msg = match message {
        Some(m) => m.to_string(),
        None => format!("sync: {who} ({n} file{})", if n == 1 { "" } else { "s" }),
    };
    git_ok(root, &["commit", "-q", "-m", &msg])?;
    Ok(Some(git_ok(root, &["rev-parse", "--short", "HEAD"])?.trim().to_string()))
}

pub fn push(root: &Utf8Path) -> io::Result<String> {
    git_ok(root, &["push", "-q"])
}

pub fn log(root: &Utf8Path, path: Option<&str>, limit: usize) -> io::Result<Value> {
    let n = format!("-n{}", limit.clamp(1, 500));
    let mut args = vec!["log", n.as_str(), "--date=iso-strict", "--format=%h%x09%ad%x09%s"];
    if let Some(p) = path {
        if !safe_path(p) {
            return Err(io::Error::other(format!("not a path in the tree: {p}")));
        }
        args.extend(["--follow", "--", p]);
    }
    let out = git_ok(root, &args)?;
    let rows: Vec<Value> = out
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            Some(json!({"rev": it.next()?, "date": it.next()?, "subject": it.next()?}))
        })
        .collect();
    Ok(Value::Array(rows))
}

pub fn diff(root: &Utf8Path, rev: Option<&str>, path: Option<&str>) -> io::Result<String> {
    let mut args: Vec<&str> = match rev {
        Some(r) if valid_rev(r) => vec!["show", "--stat", "--patch", r],
        Some(r) => return Err(io::Error::other(format!("not a revision: {r}"))),
        // What changed since the last history commit.
        None => vec!["diff", "HEAD"],
    };
    if let Some(p) = path {
        if !safe_path(p) {
            return Err(io::Error::other(format!("not a path in the tree: {p}")));
        }
        args.extend(["--", p]);
    }
    git_ok(root, &args)
}

pub fn label(root: &Utf8Path, name: &str, message: Option<&str>) -> io::Result<String> {
    if !valid_rev(name) || name.contains("..") {
        return Err(io::Error::other(format!("not a label name: {name}")));
    }
    commit(root, &BTreeSet::new(), Some(&format!("label: {name}")))?;
    git_ok(root, &["tag", "-a", name, "-m", message.unwrap_or(name)])?;
    Ok(git_ok(root, &["rev-parse", "--short", "HEAD"])?.trim().to_string())
}

/// Write the file `path` (or the whole tree) as it was at `rev`. The
/// watcher syncs the result as an ordinary edit.
pub fn restore(root: &Utf8Path, rev: &str, path: Option<&str>) -> io::Result<String> {
    if !valid_rev(rev) {
        return Err(io::Error::other(format!("not a revision: {rev}")));
    }
    match path {
        Some(p) => {
            if !safe_path(p) {
                return Err(io::Error::other(format!("not a path in the tree: {p}")));
            }
            let out = Command::new("git").arg("-C").arg(root).args(["show", &format!("{rev}:{p}")]).output()?;
            if !out.status.success() {
                return Err(io::Error::other(String::from_utf8_lossy(&out.stderr).trim().to_string()));
            }
            let dest = root.join(p);
            if let Some(d) = dest.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&dest, out.stdout)?;
            Ok(format!("restored {p} from {rev}"))
        }
        None => {
            git_ok(root, &["checkout", rev, "--", "."])?;
            git_ok(root, &["reset", "-q"])?;
            Ok(format!("restored the tree from {rev}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_are_checked() {
        assert!(valid_rev("HEAD~3"));
        assert!(valid_rev("a1b2c3"));
        assert!(!valid_rev("--upload-pack=x"));
        assert!(!valid_rev("a b"));
    }

    #[test]
    fn commit_label_restore() {
        let d = tempfile::tempdir().unwrap();
        let root = Utf8Path::from_path(d.path()).unwrap();
        let g = |a: &[&str]| git_ok(root, a).unwrap();
        g(&["init", "-q"]);
        g(&["config", "user.email", "t@example.org"]);
        g(&["config", "user.name", "t"]);
        std::fs::write(root.join("a.hel"), "one\n").unwrap();
        let devs: BTreeSet<String> = ["laptop".to_string()].into();
        assert!(commit(root, &devs, None).unwrap().is_some());
        assert!(commit(root, &devs, None).unwrap().is_none());
        let first = g(&["rev-parse", "HEAD"]).trim().to_string();
        std::fs::write(root.join("a.hel"), "two\n").unwrap();
        label(root, "before-rework", None).unwrap();
        assert!(log(root, None, 10).unwrap().as_array().unwrap().len() >= 2);
        restore(root, &first, Some("a.hel")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.hel")).unwrap(), "one\n");
        assert!(restore(root, "HEAD", Some("../x")).is_err());
    }
}
