//! All-or-nothing multi-file writes. Every new content is first written to
//! a temporary file next to its target; only when all of them exist are
//! the originals moved aside (backups) and the temporaries renamed into
//! place. Any failure rolls back: temporaries are removed, targets created
//! by the transaction are deleted and backups are renamed back.

use std::cell::Cell;
use std::fs;
use std::io::{self, Write};

use camino::{Utf8Path, Utf8PathBuf};

/// One file operation.
#[derive(Clone, Debug)]
pub enum Op {
    /// Replace (or create) a file.
    Write(Utf8PathBuf, String),
    /// Create a file that must not exist.
    Create(Utf8PathBuf, String),
    /// Delete a file.
    Delete(Utf8PathBuf),
    /// Move a file (the destination must not exist).
    Move(Utf8PathBuf, Utf8PathBuf),
}

thread_local! {
    static FAIL_AT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Test hook: make the `n`-th filesystem step (0-based, counted over the
/// prepare and commit phases) of the next transactions on this thread fail
/// with an I/O error. `None` clears it.
#[doc(hidden)]
pub fn inject_failure(n: Option<usize>) {
    FAIL_AT.with(|f| f.set(n));
}

struct Steps(usize);

impl Steps {
    fn step(&mut self) -> io::Result<()> {
        let n = self.0;
        self.0 += 1;
        if FAIL_AT.with(|f| f.get()) == Some(n) {
            return Err(io::Error::other(format!("injected failure at step {n}")));
        }
        Ok(())
    }
}

fn sibling(p: &Utf8Path, tag: &str) -> Utf8PathBuf {
    let dir = p.parent().unwrap_or(Utf8Path::new("."));
    dir.join(format!(".helia-{tag}-{}-{}", std::process::id(), p.file_name().unwrap_or("x")))
}

/// Apply `ops` atomically (all or nothing). On error nothing observable
/// changed (barring a failure of the rollback itself).
pub fn apply(ops: &[Op]) -> io::Result<()> {
    let mut steps = Steps(0);
    // (target, temp) to rename into place.
    let mut staged: Vec<(Utf8PathBuf, Utf8PathBuf)> = Vec::new();
    // Paths to move aside before committing.
    let mut remove: Vec<Utf8PathBuf> = Vec::new();
    let mut created_dirs: Vec<Utf8PathBuf> = Vec::new();
    let cleanup = |staged: &[(Utf8PathBuf, Utf8PathBuf)], dirs: &[Utf8PathBuf]| {
        for (_, t) in staged {
            let _ = fs::remove_file(t);
        }
        for d in dirs.iter().rev() {
            let _ = fs::remove_dir(d);
        }
    };
    // Phase 1: validate and stage.
    let prep = (|| -> io::Result<()> {
        for op in ops {
            let (target, text) = match op {
                Op::Write(p, t) => (p.clone(), t.clone()),
                Op::Create(p, t) => {
                    if p.exists() {
                        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{p} already exists")));
                    }
                    (p.clone(), t.clone())
                }
                Op::Delete(p) => {
                    if !p.exists() {
                        return Err(io::Error::new(io::ErrorKind::NotFound, format!("{p} does not exist")));
                    }
                    remove.push(p.clone());
                    continue;
                }
                Op::Move(from, to) => {
                    if to.exists() {
                        return Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{to} already exists")));
                    }
                    let t = fs::read_to_string(from).map_err(|e| io::Error::new(e.kind(), format!("{from}: {e}")))?;
                    remove.push(from.clone());
                    (to.clone(), t)
                }
            };
            if let Some(dir) = target.parent()
                && !dir.exists()
            {
                let mut missing = Vec::new();
                let mut d = dir.to_owned();
                while !d.exists() {
                    missing.push(d.clone());
                    match d.parent() {
                        Some(p) => d = p.to_owned(),
                        None => break,
                    }
                }
                steps.step()?;
                fs::create_dir_all(dir).map_err(|e| io::Error::new(e.kind(), format!("{dir}: {e}")))?;
                created_dirs.extend(missing.into_iter().rev());
            }
            let tmp = sibling(&target, "tmp");
            steps.step()?;
            let mut f = fs::File::create(&tmp).map_err(|e| io::Error::new(e.kind(), format!("{tmp}: {e}")))?;
            staged.push((target.clone(), tmp.clone()));
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        Ok(())
    })();
    if let Err(e) = prep {
        cleanup(&staged, &created_dirs);
        return Err(e);
    }
    // Phase 2: back up what is replaced or removed, then commit.
    let mut backups: Vec<(Utf8PathBuf, Utf8PathBuf)> = Vec::new();
    let mut committed: Vec<Utf8PathBuf> = Vec::new();
    let commit = (|| -> io::Result<()> {
        let mut aside: Vec<Utf8PathBuf> = remove.clone();
        for (target, _) in &staged {
            if target.exists() && !aside.contains(target) {
                aside.push(target.clone());
            }
        }
        for p in aside {
            let b = sibling(&p, "bak");
            steps.step()?;
            fs::rename(&p, &b).map_err(|e| io::Error::new(e.kind(), format!("{p}: {e}")))?;
            backups.push((p, b));
        }
        for (target, tmp) in &staged {
            steps.step()?;
            fs::rename(tmp, target).map_err(|e| io::Error::new(e.kind(), format!("{target}: {e}")))?;
            committed.push(target.clone());
        }
        Ok(())
    })();
    match commit {
        Ok(()) => {
            for (_, b) in &backups {
                let _ = fs::remove_file(b);
            }
            Ok(())
        }
        Err(e) => {
            for t in &committed {
                let _ = fs::remove_file(t);
            }
            for (p, b) in backups.iter().rev() {
                let _ = fs::rename(b, p);
            }
            cleanup(&staged, &created_dirs);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(dir: &Utf8Path) -> Vec<(String, String)> {
        let mut v = Vec::new();
        for e in walk(dir) {
            v.push((e.strip_prefix(dir).unwrap().to_string(), fs::read_to_string(&e).unwrap_or_default()));
        }
        v.sort();
        v
    }

    fn walk(dir: &Utf8Path) -> Vec<Utf8PathBuf> {
        let mut out = Vec::new();
        for e in dir.read_dir_utf8().unwrap() {
            let p = e.unwrap().path().to_owned();
            if p.is_dir() {
                out.push(p.clone());
                out.extend(walk(&p));
            } else {
                out.push(p);
            }
        }
        out
    }

    #[test]
    fn all_or_nothing_at_every_step() {
        let td = tempfile::tempdir().unwrap();
        let d = Utf8Path::from_path(td.path()).unwrap();
        fs::write(d.join("a.hel"), "A").unwrap();
        fs::write(d.join("b.hel"), "B").unwrap();
        fs::write(d.join("c.helia"), "C").unwrap();
        let ops = vec![
            Op::Write(d.join("a.hel"), "A2".into()),
            Op::Create(d.join("sub/n.hel"), "N".into()),
            Op::Delete(d.join("b.hel")),
            Op::Move(d.join("c.helia"), d.join("arch/c.helia")),
        ];
        let before = snapshot(d);
        let mut n = 0;
        loop {
            inject_failure(Some(n));
            let r = apply(&ops);
            inject_failure(None);
            if r.is_ok() {
                break;
            }
            assert_eq!(snapshot(d), before, "failure at step {n} left changes");
            n += 1;
        }
        assert!(n >= 6, "only {n} steps");
        assert_eq!(fs::read_to_string(d.join("a.hel")).unwrap(), "A2");
        assert_eq!(fs::read_to_string(d.join("sub/n.hel")).unwrap(), "N");
        assert_eq!(fs::read_to_string(d.join("arch/c.helia")).unwrap(), "C");
        assert!(!d.join("b.hel").exists() && !d.join("c.helia").exists());
        let names: Vec<String> = walk(d).iter().map(|p| p.file_name().unwrap().to_string()).collect();
        assert!(names.iter().all(|n| !n.starts_with(".helia-")), "{names:?}");
    }

    #[test]
    fn create_over_existing_fails_cleanly() {
        let td = tempfile::tempdir().unwrap();
        let d = Utf8Path::from_path(td.path()).unwrap();
        fs::write(d.join("a.hel"), "A").unwrap();
        fs::write(d.join("n.hel"), "old").unwrap();
        let before = snapshot(d);
        let r = apply(&[Op::Write(d.join("a.hel"), "A2".into()), Op::Create(d.join("n.hel"), "N".into())]);
        assert!(r.is_err());
        assert_eq!(snapshot(d), before);
    }
}
