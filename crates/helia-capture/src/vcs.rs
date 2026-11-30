//! Subprocess wrappers for `git` and `jj`.
//!
//! Every command used while *resolving* a capture goes through [`offline_git`]
//! or [`jj`], which never contact a remote: `git` runs with
//! `GIT_ALLOW_PROTOCOL` set to a protocol that does not exist (so no
//! transport, not even `file://`, can be used), lazy fetching disabled, and
//! prompts off. Only [`network_git`], used by `helia capture refresh`, may talk
//! to remotes.

use std::process::{Command, Stdio};

use camino::{Utf8Path, Utf8PathBuf};

/// A protocol name no transport implements; `GIT_ALLOW_PROTOCOL` set to it
/// forbids every transport.
const NO_PROTOCOL: &str = "helia-capture-offline";

/// Where a git command operates.
#[derive(Clone, Copy, Debug)]
pub(crate) enum GitAt<'a> {
    /// A working tree (`git -C <dir>`).
    WorkTree(&'a Utf8Path),
    /// A git directory, e.g. a bare mirror or jj's backing repo (`--git-dir`).
    GitDir(&'a Utf8Path),
}

fn base_git(at: GitAt<'_>) -> Command {
    let mut c = Command::new("git");
    match at {
        GitAt::WorkTree(d) => c.arg("-C").arg(d.as_str()),
        GitAt::GitDir(d) => c.arg("--git-dir").arg(d.as_str()),
    };
    c.args(["-c", "core.quotepath=off"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    c
}

/// A git command that cannot use the network.
pub(crate) fn offline_git(at: GitAt<'_>) -> Command {
    let mut c = base_git(at);
    c.env("GIT_ALLOW_PROTOCOL", NO_PROTOCOL).env("GIT_NO_LAZY_FETCH", "1").args(["-c", "protocol.allow=never"]);
    c
}

/// A git command that may fetch (refresh only).
pub(crate) fn network_git(at: GitAt<'_>) -> Command {
    base_git(at)
}

/// A jj command on the repository at `root` that neither snapshots nor
/// updates the working copy.
pub(crate) fn jj(root: &Utf8Path) -> Command {
    let mut c = Command::new("jj");
    c.arg("-R")
        .arg(root.as_str())
        .args(["--ignore-working-copy", "--no-pager", "--color=never"])
        .env("LC_ALL", "C")
        .stdin(Stdio::null());
    c
}

/// Run a command, returning stdout or a readable error.
pub(crate) fn run(mut c: Command) -> Result<Vec<u8>, String> {
    let prog = c.get_program().to_string_lossy().into_owned();
    let out = c.output().map_err(|e| format!("could not run `{prog}`: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let first = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        Err(format!("`{prog}` failed ({}): {first}", out.status))
    }
}

fn run_line(c: Command) -> Result<String, String> {
    let out = run(c)?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Resolve `rev` to a full commit id.
pub(crate) fn git_resolve(at: GitAt<'_>, rev: &str) -> Result<String, String> {
    let mut c = offline_git(at);
    c.args(["rev-parse", "--verify", "--quiet", "--end-of-options"]).arg(format!("{rev}^{{commit}}"));
    run_line(c).and_then(|s| if s.is_empty() { Err("no such revision".into()) } else { Ok(s) })
}

/// Contents of `rel` (repository-relative, `/`-separated) at `commit`.
pub(crate) fn git_blob(at: GitAt<'_>, commit: &str, rel: &Utf8Path) -> Result<Vec<u8>, String> {
    let mut c = offline_git(at);
    c.args(["cat-file", "blob"]).arg(format!("{commit}:{rel}"));
    run(c)
}

/// Resolve a jj revision (typically a change ID) to exactly one commit id.
pub(crate) fn jj_resolve(root: &Utf8Path, rev: &str) -> Result<String, String> {
    let mut c = jj(root);
    c.args(["log", "--no-graph", "-T", "commit_id ++ \"\\n\"", "-r"]).arg(rev);
    let out = run_line(c)?;
    let ids: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    match ids.as_slice() {
        [one] => Ok(one.to_string()),
        [] => Err(format!("revision `{rev}` resolves to no commit")),
        many => Err(format!("revision `{rev}` resolves to {} commits (divergent change?)", many.len())),
    }
}

/// The git directory backing a jj repository, if it uses the git backend.
pub(crate) fn jj_git_dir(root: &Utf8Path) -> Option<Utf8PathBuf> {
    let jj_dir = root.join(".jj");
    let mut repo = jj_dir.join("repo");
    if repo.is_file() {
        // Secondary workspace: `.jj/repo` holds the path of the main repo dir.
        let target = std::fs::read_to_string(&repo).ok()?;
        let target = Utf8PathBuf::from(target.trim());
        repo = if target.is_absolute() { target } else { jj_dir.join(target) };
    }
    let store = repo.join("store");
    if let Ok(t) = std::fs::read_to_string(store.join("git_target")) {
        let t = Utf8PathBuf::from(t.trim());
        let gd = if t.is_absolute() { t } else { store.join(t) };
        if gd.exists() {
            return Some(gd);
        }
    }
    let colocated = root.join(".git");
    colocated.is_dir().then_some(colocated)
}

/// Contents of `rel` at `commit` in a jj repository.
pub(crate) fn jj_blob(root: &Utf8Path, commit: &str, rel: &Utf8Path) -> Result<Vec<u8>, String> {
    if let Some(gd) = jj_git_dir(root) {
        return git_blob(GitAt::GitDir(&gd), commit, rel);
    }
    // Non-git backend: ask jj. `root-file:` is an exact workspace-relative path.
    let quoted = rel.as_str().replace('\\', "\\\\").replace('"', "\\\"");
    let mut c = jj(root);
    c.args(["file", "show", "-r", commit]).arg(format!("root-file:\"{quoted}\""));
    run(c)
}

/// Clone (first time) or fetch (afterwards) a bare mirror of `url`.
pub(crate) fn sync_mirror(url: &str, mirror: &Utf8Path) -> Result<(), String> {
    if mirror.exists() {
        let mut c = network_git(GitAt::GitDir(mirror));
        c.args(["fetch", "--prune", "--quiet", "origin"]);
        return run(c).map(drop);
    }
    let parent = mirror.parent().ok_or("mirror path has no parent")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("could not create {parent}: {e}"))?;
    let tmp = parent.join(format!(".tmp-{}-{}", mirror.file_name().unwrap_or("mirror"), std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let mut c = Command::new("git");
    c.args(["clone", "--mirror", "--quiet", "--end-of-options", url])
        .arg(tmp.as_str())
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    if let Err(e) = run(c) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(e);
    }
    match std::fs::rename(&tmp, mirror) {
        Ok(()) => Ok(()),
        // Lost a race with a concurrent refresh: theirs is as good as ours.
        Err(_) if mirror.exists() => {
            let _ = std::fs::remove_dir_all(&tmp);
            Ok(())
        }
        Err(e) => Err(format!("could not move mirror into place: {e}")),
    }
}

/// Branches and tags of a mirror as `(name, commit)`; a branch shadows a tag
/// of the same name. Annotated tags are peeled to their commit.
pub(crate) fn mirror_refs(mirror: &Utf8Path) -> Result<Vec<(String, String)>, String> {
    let mut c = offline_git(GitAt::GitDir(mirror));
    c.args(["for-each-ref", "--format=%(refname)%09%(objectname)%09%(*objectname)", "refs/tags", "refs/heads"]);
    let out = String::from_utf8_lossy(&run(c)?).into_owned();
    let mut map = std::collections::BTreeMap::new();
    let mut heads = Vec::new();
    for line in out.lines() {
        let mut parts = line.split('\t');
        let (Some(name), Some(obj)) = (parts.next(), parts.next()) else { continue };
        let peeled = parts.next().filter(|s| !s.is_empty()).unwrap_or(obj);
        if let Some(t) = name.strip_prefix("refs/tags/") {
            map.insert(t.to_string(), peeled.to_string());
        } else if let Some(h) = name.strip_prefix("refs/heads/") {
            heads.push((h.to_string(), obj.to_string()));
        }
    }
    for (h, c) in heads {
        map.insert(h, c);
    }
    Ok(map.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T16: the command builder used by `resolve` cannot use any transport,
    /// not even `file://`, while the refresh builder can.
    #[test]
    fn offline_git_cannot_fetch() {
        let tmp = tempfile::tempdir().unwrap();
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).unwrap();
        let (src, dst) = (base.join("src"), base.join("dst"));
        for d in [&src, &dst] {
            let mut c = Command::new("git");
            c.args(["init", "-q", "--bare"]).arg(d.as_str());
            run(c).unwrap();
        }
        // `ls-remote` works on an empty repository and needs a transport.
        let url = format!("file://{src}");
        let mut c = offline_git(GitAt::GitDir(&dst));
        c.arg("ls-remote").arg(&url);
        let e = run(c).unwrap_err();
        assert!(e.contains("not allowed") || e.contains("transport"), "{e}");
        let mut c = network_git(GitAt::GitDir(&dst));
        c.arg("ls-remote").arg(&url);
        run(c).unwrap();
    }
}
