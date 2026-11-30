//! Test support for the base library (`base/`, `fixtures/kinds`,
//! `fixtures/base`).
//!
//! The tests live in `tests/`:
//!
//! - `parse.rs`: every `.hel` file of the base library and of the kind/base
//!   fixtures parses with `typst-syntax` without errors; every skeleton (a
//!   raw block containing `#helia.meta(`) parses too; structural lints
//!   (each base kind `K` is exported from `@base/K` as `K`, no `helia.html`
//!   in base layouts, no constructs the evaluator rejects).
//! - `externs.rs`: every extern helper script in `base/bin` runs in fake
//!   mode (`HELIA_FAKE_TOOLS=1`) deterministically; with `--features
//!   real-tools`, against the real toolchain.
//! - `rules.rs` (`--features datalog`): `base/rules.dl` and the query
//!   programs built by base layouts parse, and the derived relations have the
//!   documented semantics on a small fact database.
//! - `integration.rs` (`--features integration`, ignored until helia-elab
//!   lands): every base kind fixture elaborates and renders.

use std::path::{Path, PathBuf};

use typst_syntax::{SyntaxNode, ast};

/// The workspace root (two levels above this crate).
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("workspace root").to_path_buf()
}

/// `base/entries`.
pub fn base_entries() -> PathBuf {
    repo_root().join("base/entries")
}

/// `base/bin`.
pub fn base_bin() -> PathBuf {
    repo_root().join("base/bin")
}

/// All `.hel` files under `dir`, recursively, sorted.
pub fn helia_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "hel") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Syntax errors of `src` parsed as a typst markup file, as
/// `line:col: message` strings.
pub fn syntax_errors(src: &str) -> Vec<String> {
    fn walk(n: &SyntaxNode, offset: usize, src: &str, out: &mut Vec<String>) {
        if n.kind() == typst_syntax::SyntaxKind::Error {
            let line = src[..offset].matches('\n').count() + 1;
            let col = offset - src[..offset].rfind('\n').map(|i| i + 1).unwrap_or(0) + 1;
            let msg =
                n.errors_and_warnings().0.into_iter().map(|e| e.message.to_string()).collect::<Vec<_>>().join("; ");
            out.push(format!("{line}:{col}: {msg}"));
            return;
        }
        let mut o = offset;
        for c in n.children() {
            walk(c, o, src, out);
            o += c.len();
        }
    }
    let root = typst_syntax::parse(src);
    let mut out = Vec::new();
    if root.diagnosis().errors {
        walk(&root, 0, src, &mut out);
        if out.is_empty() {
            out.push("?: syntax error".into());
        }
    }
    out
}

/// Text of every raw block in `src` (lines joined with `\n`, dedented as
/// typst does).
pub fn raw_blocks(src: &str) -> Vec<String> {
    fn walk(n: &SyntaxNode, out: &mut Vec<String>) {
        if let Some(raw) = n.cast::<ast::Raw>() {
            let text: Vec<&str> = raw.lines().map(|l| l.get().as_str()).collect();
            out.push(text.join("\n"));
            return;
        }
        for c in n.children() {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(&typst_syntax::parse(src), &mut out);
    out
}

/// Skeletons: raw blocks that contain a `#helia.meta(` call.
pub fn skeletons(src: &str) -> Vec<String> {
    raw_blocks(src).into_iter().filter(|r| r.contains("#helia.meta(")).collect()
}

/// Identifiers used in code position anywhere in `src` (for lints).
pub fn identifiers(src: &str) -> Vec<String> {
    fn walk(n: &SyntaxNode, out: &mut Vec<String>) {
        if let Some(id) = n.cast::<ast::Ident>() {
            out.push(id.get().to_string());
        }
        for c in n.children() {
            walk(c, out);
        }
    }
    let mut out = Vec::new();
    walk(&typst_syntax::parse(src), &mut out);
    out
}
