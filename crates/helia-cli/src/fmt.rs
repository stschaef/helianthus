//! `helia fmt [PATHS] [--check] [--stdin] [--lines A:B | --range A:B]`: the
//! source formatter (crates/helia-fmt) over files, directories (their `.hel`
//! files, recursively), or stdin. Without paths: the project's entry
//! directories. Exit codes: 0 done (or nothing to change under `--check`),
//! 1 `--check` found files to change, 2 usage or I/O errors.

use std::io::{Read, Write};
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;

use crate::{Cli, cwd, fatal, find_root};

#[derive(Args)]
pub(crate) struct FmtArgs {
    /// Files or directories (default: the project's entry directories).
    paths: Vec<Utf8PathBuf>,
    /// Write nothing; list the files that would change and exit 1 if any.
    #[arg(long)]
    check: bool,
    /// Format stdin to stdout.
    #[arg(long)]
    stdin: bool,
    /// Only format lines A to B (1-based, inclusive): paragraphs meeting
    /// them are refilled even if they fit (one file, or --stdin).
    #[arg(long, value_name = "A:B", conflicts_with = "range")]
    lines: Option<String>,
    /// Only format bytes A to B (as --lines).
    #[arg(long, value_name = "A:B")]
    range: Option<String>,
    /// Line width.
    #[arg(long, default_value_t = helia_fmt::WIDTH)]
    width: usize,
}

fn pair(s: &str) -> Result<(usize, usize), String> {
    let (a, b) = s.split_once(':').unwrap_or((s, s));
    let n = |x: &str| x.trim().parse::<usize>().map_err(|_| format!("expected A:B, got {s:?}"));
    Ok((n(a)?, n(b)?))
}

fn options(a: &FmtArgs, src: &str) -> Result<helia_fmt::Options, String> {
    let range = match (&a.lines, &a.range) {
        (Some(l), _) => {
            let (x, y) = pair(l)?;
            Some(helia_fmt::line_range(src, x, y))
        }
        (None, Some(r)) => {
            let (x, y) = pair(r)?;
            Some(x.min(src.len())..y.min(src.len()))
        }
        _ => None,
    };
    Ok(helia_fmt::Options { width: a.width, range })
}

fn collect(p: &Utf8Path, out: &mut Vec<Utf8PathBuf>) -> std::io::Result<()> {
    if !p.is_dir() {
        out.push(p.to_owned());
        return Ok(());
    }
    let mut es: Vec<_> = p.read_dir_utf8()?.collect::<Result<_, _>>()?;
    es.sort_by(|a, b| a.file_name().cmp(b.file_name()));
    for e in es {
        let path = e.path();
        if e.file_name().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            collect(path, out)?;
        } else if path.extension() == Some("hel") {
            out.push(path.to_owned());
        }
    }
    Ok(())
}

pub(crate) fn run(cli: &Cli, a: &FmtArgs) -> ExitCode {
    if a.stdin {
        let mut src = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut src) {
            return fatal(format!("cannot read stdin: {e}"));
        }
        let opts = match options(a, &src) {
            Ok(o) => o,
            Err(e) => return fatal(e),
        };
        let out = helia_fmt::edits(&src, &opts);
        if out.skipped {
            eprintln!("helia: <stdin>: syntax errors, not formatted");
        }
        let text = helia_fmt::apply(&src, &out.edits);
        if a.check {
            return if text == src { ExitCode::SUCCESS } else { ExitCode::from(1) };
        }
        let _ = std::io::stdout().write_all(text.as_bytes());
        return ExitCode::SUCCESS;
    }
    let roots: Vec<Utf8PathBuf> = if a.paths.is_empty() {
        let root = match find_root(cli.root.as_deref()) {
            Ok(r) => r,
            Err(e) => return fatal(e),
        };
        match helia_core::Config::load(&root) {
            Ok(c) => c.project.entries.iter().map(|e| root.join(e)).collect(),
            Err(d) => return fatal(d.message),
        }
    } else {
        a.paths.iter().map(|p| if p.is_relative() { cwd().join(p) } else { p.clone() }).collect()
    };
    let mut files = Vec::new();
    for r in &roots {
        if let Err(e) = collect(r, &mut files) {
            return fatal(format!("{r}: {e}"));
        }
    }
    if (a.lines.is_some() || a.range.is_some()) && files.len() != 1 {
        return fatal("--lines and --range need exactly one file (or --stdin)");
    }
    let (mut changed, mut skipped, mut dropped) = (0usize, 0usize, 0usize);
    for f in &files {
        let src = match std::fs::read_to_string(f) {
            Ok(s) => s,
            Err(e) => return fatal(format!("{f}: {e}")),
        };
        let opts = match options(a, &src) {
            Ok(o) => o,
            Err(e) => return fatal(e),
        };
        let out = helia_fmt::edits(&src, &opts);
        dropped += out.rejected;
        if out.skipped {
            skipped += 1;
            eprintln!("helia: {f}: syntax errors, not formatted");
        }
        if out.edits.is_empty() {
            continue;
        }
        changed += 1;
        println!("{f}");
        if !a.check {
            let text = helia_fmt::apply(&src, &out.edits);
            if let Err(e) = std::fs::write(f, text) {
                return fatal(format!("{f}: {e}"));
            }
        }
    }
    let verb = if a.check { "would change" } else { "changed" };
    eprintln!("helia fmt: {} files, {changed} {verb}, {skipped} with syntax errors", files.len());
    if dropped > 0 {
        eprintln!("helia fmt: {dropped} edits dropped (they would change the parse)");
    }
    if a.check && changed > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
