//! `helia tangle`, `helia detangle` and `helia build --tangle` (in-process; see
//! `helia_build::Project::tangle`).

use std::process::ExitCode;

use camino::Utf8PathBuf;
use helia_build::{Project, TangleReport, TangleRequest};

pub struct TangleArgs {
    pub out: Option<Utf8PathBuf>,
    pub files: Vec<String>,
    pub line_directives: Option<bool>,
    pub dry_run: bool,
    pub json: bool,
}

fn report_json(f: &Project, r: &TangleReport) -> serde_json::Value {
    let mut v = serde_json::to_value(r).unwrap_or_default();
    v["diagnostics"] = r.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
    v
}

/// Print a tangle report; returns whether it had errors.
pub fn print_tangle(f: &Project, r: &TangleReport, json: bool) -> bool {
    if json {
        println!("{}", report_json(f, r));
    } else {
        for d in &r.diagnostics {
            eprintln!("{}", f.render_diagnostic(d));
        }
        for file in &r.files {
            println!(
                "  {:<9} {} ({}, {} lines, {} chunk{})",
                file.status,
                file.path,
                if file.lang.is_empty() { "text" } else { &file.lang },
                file.lines,
                file.pieces.len(),
                if file.pieces.len() == 1 { "" } else { "s" }
            );
        }
        println!(
            "tangled {} files ({} written, {} unchanged) -> {}; {} errors",
            r.files.len(),
            r.written,
            r.unchanged,
            r.out,
            r.errors
        );
    }
    r.errors > 0
}

pub fn tangle(f: &mut Project, a: TangleArgs) -> ExitCode {
    let r =
        f.tangle(&TangleRequest { out: a.out, files: a.files, line_directives: a.line_directives, dry_run: a.dry_run });
    if print_tangle(f, &r, a.json) { ExitCode::from(1) } else { ExitCode::SUCCESS }
}

pub fn detangle(f: &mut Project, file: Utf8PathBuf, dry_run: bool, json: bool) -> ExitCode {
    let file = if file.is_relative() {
        std::env::current_dir()
            .ok()
            .and_then(|d| Utf8PathBuf::from_path_buf(d).ok())
            .map(|d| d.join(&file))
            .unwrap_or(file)
    } else {
        file
    };
    let r = f.detangle(&file, dry_run);
    if json {
        let mut v = serde_json::to_value(&r).unwrap_or_default();
        v["diagnostics"] = r.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
        println!("{v}");
    } else {
        for d in &r.diagnostics {
            eprintln!("{}", f.render_diagnostic(d));
        }
        for e in &r.entries {
            println!(
                "  {} {} ({})",
                if dry_run { "would update" } else { "updated" },
                e.path.as_deref().unwrap_or(e.entry.as_str()),
                e.chunks.join(", ")
            );
        }
        println!(
            "detangled {}: {} regions, {} entries changed; {} errors",
            r.file,
            r.regions,
            r.entries.len(),
            r.errors
        );
    }
    if r.errors > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
}
