//! `helia apply` (widget edits from the outbox, `helia-edits.json`) and `helia
//! calendar export` (the `calendar.ics` feed). See docs/manual/widgets.md,
//! "Persistent data".

use std::io::Read;
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::{ApplyOptions, ApplyReport, CalendarOptions, Project};
use serde_json::{Value, json};

use crate::{cwd, fatal, find_root};

fn use_daemon(no_daemon: bool) -> bool {
    !(no_daemon || helia_core::naming::env_flag("HELIA_NO_DAEMON"))
}

fn read_input(file: &Utf8Path) -> Result<String, String> {
    if file.as_str() == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).map_err(|e| format!("stdin: {e}"))?;
        return Ok(s);
    }
    let p = if file.is_relative() { cwd().join(file) } else { file.to_owned() };
    std::fs::read_to_string(&p).map_err(|e| format!("{p}: {e}"))
}

fn print_report(r: &ApplyReport, as_json: bool) -> ExitCode {
    if as_json {
        println!("{}", serde_json::to_value(r).unwrap_or_default());
    } else if r.ok {
        println!("{}", r.render());
    } else {
        eprintln!("{}", r.render());
    }
    if r.ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

/// `helia apply FILE [--force] [--dry-run] [--json]`: through a running daemon
/// (method `edits.apply`) when there is one, else in-process.
pub fn apply(
    root: Option<&Utf8Path>,
    no_daemon: bool,
    file: &Utf8Path,
    force: bool,
    dry_run: bool,
    as_json: bool,
) -> ExitCode {
    let text = match read_input(file) {
        Ok(t) => t,
        Err(e) => return fatal(e),
    };
    let doc: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return fatal(format!("{file}: not JSON: {e}")),
    };
    let edits = match helia_build::edits::parse_edits_document(&doc) {
        Ok(e) => e,
        Err(d) => return fatal(format!("{file}: {}", d.message)),
    };
    let root = match find_root(root) {
        Ok(r) => r,
        Err(e) => return fatal(e),
    };
    if use_daemon(no_daemon)
        && let Ok(mut c) = helia_daemon::Client::connect(crate::remote::socket_for(&root))
    {
        match c.call("edits.apply", json!({ "edits": edits, "force": force, "dry_run": dry_run })) {
            Ok(v) => match serde_json::from_value::<ApplyReport>(v.clone()) {
                Ok(r) => return print_report(&r, as_json),
                Err(e) => return fatal(format!("unexpected daemon answer: {e}: {v}")),
            },
            Err(helia_daemon::ClientError::Rpc(e)) => {
                eprintln!("{}", e.rendered());
                return ExitCode::from(1);
            }
            Err(e) => return fatal(e),
        }
    }
    let mut f = match Project::open(&root) {
        Ok(f) => f,
        Err(e) => return fatal(e),
    };
    let r = f.apply_edits(&edits, ApplyOptions { force, dry_run });
    print_report(&r, as_json)
}

/// `helia calendar export [--profile P] [--query Q] [--include-done] [--out PATH]`.
pub fn calendar_export(
    root: Option<&Utf8Path>,
    profile: Option<&str>,
    query: Option<String>,
    include_done: bool,
    out: Option<Utf8PathBuf>,
) -> ExitCode {
    let root = match find_root(root) {
        Ok(r) => r,
        Err(e) => return fatal(e),
    };
    let mut f = match Project::open(&root) {
        Ok(f) => f,
        Err(e) => return fatal(e),
    };
    let cfg = f.data_config();
    let opts = CalendarOptions {
        query: query.or_else(|| cfg.calendar.query.clone()),
        include_done: include_done || cfg.calendar.include_done,
        name: cfg.calendar.name.clone(),
    };
    match f.calendar(profile, &opts) {
        Ok(text) => match out {
            Some(p) => {
                let p = if p.is_relative() { cwd().join(p) } else { p };
                if let Err(e) = std::fs::write(&p, text.as_bytes()) {
                    return fatal(format!("{p}: {e}"));
                }
                println!("{p}");
                ExitCode::SUCCESS
            }
            None => {
                print!("{text}");
                ExitCode::SUCCESS
            }
        },
        Err(d) => {
            eprintln!("{}", d.render_human(opts.query.as_deref()));
            ExitCode::from(1)
        }
    }
}
