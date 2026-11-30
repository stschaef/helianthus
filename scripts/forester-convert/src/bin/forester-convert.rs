//! `forester-convert SRC DST`: convert the Forester forest SRC into a
//! Helianthus project at DST (GPL-3.0-or-later; see README.md).
//!
//! Options:
//! - `--from forester`: accepted for compatibility with the old
//!   `helia convert --from forester` interface (the only source format).
//! - `--id-prefix P`: ID prefix for `helia.toml` (default: detected).
//! - `--macro-tree ID` (repeatable): trees whose `\def`s become typst
//!   functions (default: every imported tree).
//! - `--no-assets`: do not copy assets.
//! - `--parity DIR`: compare link/transclude/tag facts of the result with a
//!   Forester build output directory (`<id>/index.xml`, `forest.json`), or
//!   with the Forester sources when DIR is `sources`.

use std::process::ExitCode;

use camino::Utf8PathBuf;
use forester_convert::{ConvertOpts, convert_forest, parity};

fn usage() -> ExitCode {
    eprintln!(
        "usage: forester-convert [--from forester] SRC DST [--id-prefix P] [--macro-tree ID]... [--no-assets] [--parity DIR|sources]"
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let mut from = None;
    let mut pos = Vec::new();
    let mut opts = ConvertOpts::default();
    let mut parity_dir: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--from" => from = args.next(),
            "--id-prefix" => opts.id_prefix = args.next(),
            "--macro-tree" => opts.macro_trees.extend(args.next()),
            "--no-assets" => opts.skip_assets = true,
            "--parity" => parity_dir = args.next(),
            "-h" | "--help" => return usage(),
            _ if a.starts_with("--") => {
                eprintln!("unknown option {a}");
                return usage();
            }
            _ => pos.push(a),
        }
    }
    if from.as_deref().is_some_and(|f| f != "forester") {
        eprintln!("unsupported source format {from:?} (only `forester`)");
        return usage();
    }
    if pos.len() != 2 {
        return usage();
    }
    let src = Utf8PathBuf::from(&pos[0]);
    let dst = Utf8PathBuf::from(&pos[1]);
    if !src.is_dir() {
        eprintln!("{src}: not a directory (expected a Forester forest)");
        return ExitCode::FAILURE;
    }
    let report = match convert_forest(&src, &dst, &opts) {
        Ok(r) => r,
        Err(d) => {
            eprintln!("{}", d.render_human(None));
            return ExitCode::FAILURE;
        }
    };
    // Migration warnings (W-MIGRATE-MATH, ...), located in the emitted entries.
    for d in report.diagnostics() {
        eprintln!("{}", render_located(&d, &dst));
    }
    let total = report.math_total();
    println!(
        "converted {} trees into {} entries ({} subtrees split); math: {} translated, {} flagged of {}; {} typst parse errors; {} Forester parse errors",
        report.converted,
        report.entries_written,
        report.subtrees_split,
        report.math_translated,
        report.flagged_math.len(),
        total,
        report.parse_errors.len(),
        report.tree_errors.len()
    );
    println!("report: {}", dst.join("migration-report.md"));
    if let Some(dir) = parity_dir {
        let (converted, _roots) = match parity::facts_from_helia_project(&dst.join("entries")) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("parity: {e}");
                return ExitCode::FAILURE;
            }
        };
        let (forester, ids) = if dir == "sources" {
            let cfg = forester_convert::read_forester_config(&src);
            let (trees, _) = forester_convert::scan_trees(&src, &cfg).unwrap_or_default();
            let sources = trees
                .iter()
                .filter_map(|t| std::fs::read_to_string(src.join(&t.path)).ok().map(|s| (t.id.clone(), s)))
                .collect();
            let ids = trees.iter().map(|t| t.id.clone()).collect();
            (parity::facts_from_trees(&sources), ids)
        } else {
            match parity::facts_from_forester_output(&Utf8PathBuf::from(&dir)) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("parity: {e}");
                    return ExitCode::FAILURE;
                }
            }
        };
        let diff = parity::compare(&converted.restrict(&ids), &forester.restrict(&ids));
        println!(
            "parity: converted {} facts, forester {} facts; only converted: {} links {} transcludes {} tags; only forester: {} links {} transcludes {} tags",
            converted.restrict(&ids).len(),
            forester.restrict(&ids).len(),
            diff.only_converted.links.len(),
            diff.only_converted.transcludes.len(),
            diff.only_converted.tags.len(),
            diff.only_forester.links.len(),
            diff.only_forester.transcludes.len(),
            diff.only_forester.tags.len()
        );
        for (what, set) in [
            ("only-converted link", &diff.only_converted.links),
            ("only-converted transclude", &diff.only_converted.transcludes),
            ("only-converted tag", &diff.only_converted.tags),
            ("only-forester link", &diff.only_forester.links),
            ("only-forester transclude", &diff.only_forester.transcludes),
            ("only-forester tag", &diff.only_forester.tags),
        ] {
            for (a, b) in set {
                println!("  {what}: {a} -> {b}");
            }
        }
    }
    if report.parse_errors.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// A diagnostic in `helia check`'s human format, its span located in the
/// emitted entry file under `dst/entries/` (found by file stem).
fn render_located(d: &helia_core::Diagnostic, dst: &camino::Utf8Path) -> String {
    fn find(dir: &camino::Utf8Path, stem: &str) -> Option<Utf8PathBuf> {
        for e in std::fs::read_dir(dir).ok()?.flatten() {
            let p = Utf8PathBuf::from_path_buf(e.path()).ok()?;
            if p.is_dir() {
                if let Some(f) = find(&p, stem) {
                    return Some(f);
                }
            } else if p.extension().is_some_and(helia_core::naming::is_entry_ext) && p.file_stem() == Some(stem) {
                return Some(p);
            }
        }
        None
    }
    let Some(span) = &d.span else { return d.render_human(None) };
    let entry = span.entry.to_string();
    let Some(file) = find(&dst.join("entries"), &entry) else { return d.render_human(None) };
    let Ok(src) = std::fs::read_to_string(&file) else { return d.render_human(None) };
    let (l, c) = span.line_col(&src);
    let rel = file.strip_prefix(dst).unwrap_or(&file);
    let mut plain = d.clone();
    plain.span = None;
    let mut s = plain.render_human(None);
    let head = s.find('\n').unwrap_or(s.len());
    s.insert_str(head, &format!("\n  --> {rel}:{}:{} ({entry})", l + 1, c + 1));
    s
}
