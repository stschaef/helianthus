//! Commands answered by a running daemon (`helia daemon` or `helia serve`)
//! instead of an in-process compiler. Output and exit codes match the
//! in-process paths in `main.rs`.

use std::io::Write;
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use helia_daemon::protocol::{BuildItem, DiagnosticItem};
use helia_daemon::{Client, ClientError};
use serde_json::{Value, json};

use crate::{CaptureCmd, Cli, Cmd, cwd, fatal, find_root, parse_field};

fn verbose() -> bool {
    helia_core::naming::env_flag("HELIA_VERBOSE")
}

/// The daemon socket of a project: `$HELIA_DAEMON_SOCKET`, else
/// `<root>/.helia/daemon.sock`.
pub fn socket_for(root: &Utf8Path) -> Utf8PathBuf {
    match helia_core::naming::env_var("HELIA_DAEMON_SOCKET") {
        Some(s) if !s.is_empty() => Utf8PathBuf::from(s),
        _ => helia_daemon::default_socket(root),
    }
}

/// A connection to the project's running daemon, unless disabled.
pub(crate) fn connect(cli: &Cli) -> Option<Client> {
    if cli.no_daemon || helia_core::naming::env_flag("HELIA_NO_DAEMON") {
        return None;
    }
    let root = find_root(cli.root.as_deref()).ok()?;
    let sock = socket_for(&root);
    match Client::connect(&sock) {
        Ok(c) => {
            if verbose() {
                eprintln!("helia: using the daemon at {sock}");
            }
            Some(c)
        }
        Err(_) => {
            if verbose() {
                eprintln!("helia: no daemon at {sock}; running in-process");
            }
            None
        }
    }
}

/// Diagnostic items without the `rendered` text (the JSON of the
/// in-process path).
fn plain(items: &[DiagnosticItem]) -> Vec<Value> {
    items
        .iter()
        .map(|d| {
            let mut v = serde_json::to_value(d).unwrap_or_default();
            if let Value::Object(o) = &mut v {
                o.remove("rendered");
            }
            v
        })
        .collect()
}

fn failed(e: ClientError) -> ExitCode {
    match e {
        ClientError::Rpc(e) => {
            eprintln!("{}", e.rendered());
            ExitCode::from(1)
        }
        other => fatal(other),
    }
}

fn summary(r: &BuildItem) -> String {
    let ms = r.timings.get("total_ms").and_then(Value::as_f64).unwrap_or(0.0);
    format!(
        "built {} pages ({} written, {} unchanged, {} removed{}) in {:.0} ms -> {}; {} errors, {} warnings",
        r.pages,
        r.written,
        r.unchanged,
        r.removed,
        if r.externs_run > 0 { format!(", {} externs run", r.externs_run) } else { String::new() },
        ms,
        r.output,
        r.errors,
        r.warnings
    )
}

/// Run the command through a daemon if one is running and the command is
/// one it answers. `None`: run in-process.
pub fn run(cli: &Cli) -> Option<ExitCode> {
    let eligible = match &cli.cmd {
        Cmd::Build { watch, tangle, fetch, .. } => !watch && !tangle && !fetch,
        Cmd::Check { .. }
        | Cmd::New { .. }
        | Cmd::Query { .. }
        | Cmd::Set { .. }
        | Cmd::Get { .. }
        | Cmd::Pdf { .. }
        | Cmd::Gc
        | Cmd::Capture { .. } => true,
        _ => false,
    };
    if !eligible {
        return None;
    }
    let mut c = connect(cli)?;
    Some(match &cli.cmd {
        Cmd::Build { profile, pdf, json, .. } => match c.build_run(profile.as_deref(), *pdf) {
            Ok(r) => {
                if *json {
                    let mut v = serde_json::to_value(&r).unwrap_or_default();
                    v["diagnostics"] = Value::Array(plain(&r.diagnostics));
                    println!("{v}");
                } else {
                    for d in &r.diagnostics {
                        eprintln!("{}", d.rendered);
                    }
                    println!("{}", summary(&r));
                }
                if r.errors > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
            }
            Err(e) => failed(e),
        },
        Cmd::Check { strict, json } => match c.check_run(*strict) {
            Ok(r) => {
                if *json {
                    println!("{}", Value::Array(plain(&r.diagnostics)));
                } else {
                    for d in &r.diagnostics {
                        println!("{}", d.rendered);
                    }
                    println!("checked {} entries: {} errors, {} warnings", r.entries, r.errors, r.warnings);
                }
                if r.failed { ExitCode::from(1) } else { ExitCode::SUCCESS }
            }
            Err(e) => failed(e),
        },
        Cmd::New { kind, skeleton, title, fields, print_path, json } => {
            let mut kv = Vec::new();
            for s in fields {
                match parse_field(s) {
                    Ok(p) => kv.push(p),
                    Err(e) => return Some(fatal(e)),
                }
            }
            let kv: Vec<(&str, &str)> = kv.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            match c.entry_create(kind, skeleton.as_deref(), &kv, title.as_deref()) {
                Ok(n) => {
                    if *json {
                        println!("{}", json!({ "id": n.id, "path": n.path, "cursor": n.cursor }));
                    } else if *print_path {
                        println!("{}", n.path);
                    } else {
                        println!("{}", n.id);
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => failed(e),
            }
        }
        Cmd::Query { program, json } => {
            let format = if *json { "json" } else { "text" };
            match c.call("query.run", json!({ "program": program, "format": format })) {
                Ok(Value::String(s)) => {
                    print!("{s}");
                    ExitCode::SUCCESS
                }
                Ok(v) => {
                    println!("{v}");
                    ExitCode::SUCCESS
                }
                Err(e) => failed(e),
            }
        }
        Cmd::Set { id, field, value, expr } => {
            let r = if *expr { c.entry_set_expr(id, field, value) } else { c.entry_set(id, field, value) };
            match r {
                Ok(r) => {
                    println!("{}", r.path);
                    ExitCode::SUCCESS
                }
                Err(e) => failed(e),
            }
        }
        Cmd::Get { id, field } => match c.entry_get(id) {
            Ok(e) => {
                let v = match field {
                    Some(f) => e.meta.get(f).cloned().unwrap_or(Value::Null),
                    None => json!({ "id": e.id, "kind": e.kind, "path": e.path, "visibility": e.visibility, "meta": e.meta }),
                };
                match v {
                    Value::String(s) if field.is_some() => println!("{s}"),
                    v => println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default()),
                }
                ExitCode::SUCCESS
            }
            Err(e) => failed(e),
        },
        Cmd::Pdf { id, out, depth, profile } => match c.entry_pdf(id, *depth, profile.as_deref()) {
            Ok(r) => {
                let out = out.clone().unwrap_or_else(|| cwd().join(format!("{}.pdf", id.replace('/', "_"))));
                if let Err(e) = std::fs::copy(&r.path, &out) {
                    return Some(fatal(format!("{out}: {e}")));
                }
                for d in &r.diagnostics {
                    eprintln!("{}", d.rendered);
                }
                println!("{out}");
                ExitCode::SUCCESS
            }
            Err(e) => failed(e),
        },
        Cmd::Gc => match c.gc() {
            Ok(r) => {
                println!(
                    "removed {} objects ({} bytes) and {} keys; kept {} objects",
                    r.removed, r.freed_bytes, r.removed_keys, r.kept
                );
                ExitCode::SUCCESS
            }
            Err(e) => failed(e),
        },
        Cmd::Capture { cmd: CaptureCmd::Refresh { source } } => match c.capture_refresh(source.as_deref()) {
            Ok(changes) => {
                for ch in &changes {
                    println!("{} {}: {} -> {}", ch.source, ch.branch, ch.old.as_deref().unwrap_or("(new)"), ch.new);
                }
                println!("{} branch resolutions changed", changes.len());
                ExitCode::SUCCESS
            }
            Err(e) => failed(e),
        },
        _ => unreachable!("checked above"),
    })
    .inspect(|_| {
        let _ = std::io::stdout().flush();
    })
}
