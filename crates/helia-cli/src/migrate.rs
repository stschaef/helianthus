//! `helia migrate-ext`: rename entries still named with the pre-rename
//! extension (`<id>.fx`, `<id>.fx.age`) to `<id>.hel` / `<id>.hel.age`, with
//! `git mv` for files tracked by git. Also renames a pre-rename
//! `forest.toml` to `helia.toml` (its `[forest]` table becomes `[project]`)
//! and carries a `.fx/` state directory over to `.helia/`.

use std::process::{Command, ExitCode, Stdio};

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::naming;

use crate::{fatal, find_root};

/// `(from, to)` for every legacy entry file under the project's entry roots
/// and its local base library (`<root>/base/entries`), sorted.
pub fn plan(root: &Utf8Path) -> Result<Vec<(Utf8PathBuf, Utf8PathBuf)>, String> {
    let text = std::fs::read_to_string(naming::config_path(root)).unwrap_or_default();
    let cfg = helia_core::Config::parse(&text, root).map_err(|d| format!("helia.toml: {}", d.message))?;
    let mut dirs = cfg.entry_roots();
    dirs.push(root.join("base").join("entries"));
    let mut out = Vec::new();
    for d in dirs {
        walk(&d, &mut out);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

fn walk(dir: &Utf8Path, out: &mut Vec<(Utf8PathBuf, Utf8PathBuf)>) {
    let Ok(rd) = dir.read_dir_utf8() else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().starts_with('.') {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(p, out),
            Ok(_) => {
                let name = e.file_name();
                let new = if let Some(stem) = name.strip_suffix(naming::LEGACY_ENCRYPTED_SUFFIX) {
                    format!("{stem}{}", naming::ENCRYPTED_SUFFIX)
                } else if let Some(stem) = name.strip_suffix(".fx") {
                    naming::entry_file_name(stem)
                } else {
                    continue;
                };
                if !new.starts_with('.') {
                    out.push((p.to_owned(), dir.join(new)));
                }
            }
            Err(_) => {}
        }
    }
}

fn git_tracked(root: &Utf8Path, p: &Utf8Path) -> bool {
    Command::new("git")
        .current_dir(root)
        .args(["ls-files", "--error-unmatch", "--"])
        .arg(p.as_str())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Move `from` to `to` (`git mv` when `from` is tracked). Returns how it was
/// moved, or `None` on failure.
fn move_file(root: &Utf8Path, from: &Utf8Path, to: &Utf8Path) -> Option<&'static str> {
    if git_tracked(root, from) {
        let ok = Command::new("git")
            .current_dir(root)
            .args(["mv", "--", from.as_str(), to.as_str()])
            .stdout(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some("git mv")
    } else {
        std::fs::rename(from, to).is_ok().then_some("mv")
    }
}

/// Rename `forest.toml` to `helia.toml` when it is the only configuration
/// file, and rename its `[forest]` table to `[project]`. Returns `false` on
/// failure.
fn migrate_config(root: &Utf8Path, dry_run: bool) -> bool {
    if !naming::uses_legacy_config(root) {
        return true;
    }
    let (from, to) = (root.join(naming::LEGACY_CONFIG_FILE), root.join(naming::CONFIG_FILE));
    let (old, new) = (naming::LEGACY_CONFIG_FILE, naming::CONFIG_FILE);
    if dry_run {
        let how = if git_tracked(root, &from) { "git mv" } else { "mv" };
        println!("would {how} {old} -> {new}");
        return true;
    }
    let Some(how) = move_file(root, &from, &to) else {
        eprintln!("failed to rename {old}");
        return false;
    };
    println!("{how} {old} -> {new}");
    if let Ok(text) = std::fs::read_to_string(&to) {
        let renamed = rename_forest_table(&text);
        if renamed != text && std::fs::write(&to, renamed).is_ok() {
            println!("renamed the [forest] table of {new} to [project]");
        }
    }
    true
}

/// `text` with a `[forest]` table header renamed to `[project]`.
pub fn rename_forest_table(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        if line.trim_end() == "[forest]" {
            out.push_str(&line.replacen("[forest]", "[project]", 1));
        } else {
            out.push_str(line);
        }
    }
    out
}

fn rel<'a>(root: &Utf8Path, p: &'a Utf8Path) -> &'a Utf8Path {
    p.strip_prefix(root).unwrap_or(p)
}

/// Run `helia migrate-ext [--dry-run]`.
pub fn run(root: Option<&Utf8Path>, dry_run: bool) -> ExitCode {
    let root = match find_root(root) {
        Ok(r) => r,
        Err(e) => return fatal(e),
    };
    let moves = match plan(&root) {
        Ok(m) => m,
        Err(e) => return fatal(e),
    };
    if !dry_run && root.join(naming::LEGACY_STATE_DIR).is_dir() && !root.join(naming::STATE_DIR).exists() {
        naming::state_dir(&root);
        println!("renamed {} -> {}", naming::LEGACY_STATE_DIR, naming::STATE_DIR);
    }
    let (mut renamed, mut skipped, mut failed) = (0usize, 0usize, 0usize);
    if !migrate_config(&root, dry_run) {
        failed += 1;
    }
    for (from, to) in &moves {
        let (rf, rt) = (rel(&root, from), rel(&root, to));
        if to.exists() {
            eprintln!("skipped {rf}: {rt} already exists");
            skipped += 1;
            continue;
        }
        if dry_run {
            let how = if git_tracked(&root, from) { "git mv" } else { "mv" };
            println!("would {how} {rf} -> {rt}");
            renamed += 1;
            continue;
        }
        if let Some(how) = move_file(&root, from, to) {
            println!("{how} {rf} -> {rt}");
            renamed += 1;
        } else {
            eprintln!("failed to rename {rf}");
            failed += 1;
        }
    }
    let verb = if dry_run { "would rename" } else { "renamed" };
    println!(
        "{verb} {renamed} entr{} to .hel{}",
        if renamed == 1 { "y" } else { "ies" },
        if skipped > 0 { format!(" ({skipped} skipped)") } else { String::new() }
    );
    if failed > 0 || skipped > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
