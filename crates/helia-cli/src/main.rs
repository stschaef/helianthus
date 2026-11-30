//! `helia`: the command-line interface of the Helianthus compiler.
//!
//! `build`, `check`, `new`, `query`, `set`, `get`, `pdf`, `gc` and `capture
//! refresh` talk to a running daemon (`helia daemon`, or `helia serve`) when its
//! socket (`<root>/.helia/daemon.sock`, or `$HELIA_DAEMON_SOCKET`) accepts
//! connections, and otherwise run the compiler in-process through
//! `helia_build::Project`; `--no-daemon` (or `HELIA_NO_DAEMON=1`) forces
//! in-process, and `HELIA_VERBOSE=1` reports which is used. Exit codes:
//! 0 success, 1 diagnostics with errors (or warnings under `check
//! --strict`), 2 usage or fatal errors.

mod actions;
mod clock;
mod crypt;
mod data;
mod export;
mod external;
mod fmt;
mod literate;
mod migrate;
mod preview;
mod remote;
mod search;
mod serve;
mod structure;
mod sync;

use std::io::Write;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};
use clap::{Parser, Subcommand};
use helia_build::watch::{WatchEvent, WatchOptions};
use helia_build::{BuildOptions, BuildReport, EntryDiagnostic, FieldValue, Project};
use helia_core::EntryId;

#[derive(Parser)]
#[command(name = "helia", version, about = "A typst-flavored compiler for linked notes", propagate_version = true)]
struct Cli {
    /// Project root (default: the nearest ancestor directory with helia.toml).
    #[arg(long, global = true)]
    root: Option<Utf8PathBuf>,
    /// Never use a running daemon; run the compiler in-process.
    #[arg(long, global = true)]
    no_daemon: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build the project into the profile's output directory.
    Build {
        #[arg(long)]
        profile: Option<String>,
        /// Keep rebuilding on changes.
        #[arg(long)]
        watch: bool,
        /// Also export PDFs of entries whose kind sets `pdf.export`.
        #[arg(long)]
        pdf: bool,
        /// Print the build report as JSON.
        #[arg(long)]
        json: bool,
        /// Also tangle literate chunks (as `helia tangle`).
        #[arg(long)]
        tangle: bool,
        /// Fetch external pages that have no snapshot, then build again
        /// (needs `[externs] allow-network = true`).
        #[arg(long)]
        fetch: bool,
    },
    /// Build, watch, and serve the output on loopback with live reload.
    Serve {
        #[arg(long)]
        profile: Option<String>,
        /// Port (default: `[serve] port`, 1313; 0 picks a free port).
        #[arg(long)]
        port: Option<u16>,
        /// Watch and rebuild without serving.
        #[arg(long)]
        no_server: bool,
        /// Print watch events as JSON lines on stdout.
        #[arg(long)]
        print_json: bool,
        /// Allow mutating methods (entry.create, entry.set, ...) on the
        /// JSON-RPC endpoint `/api`.
        #[arg(long)]
        allow_edit: bool,
    },
    /// Report diagnostics without writing output.
    Check {
        /// Report unknown metadata fields; warnings fail the check.
        #[arg(long)]
        strict: bool,
        #[arg(long)]
        json: bool,
    },
    /// Create an entry from a kind's skeleton.
    New {
        #[arg(long)]
        kind: String,
        #[arg(long)]
        skeleton: Option<String>,
        #[arg(long)]
        title: Option<String>,
        /// Set a metadata field (repeatable).
        #[arg(long = "field", value_name = "K=V")]
        fields: Vec<String>,
        /// Print the new file's path instead of its ID.
        #[arg(long)]
        print_path: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run a Datalog program against the project's facts.
    Query {
        program: String,
        #[arg(long)]
        json: bool,
    },
    /// Rewrite one metadata field of an entry in place.
    Set {
        id: String,
        field: String,
        value: String,
        /// Insert VALUE verbatim as a typst expression.
        #[arg(long)]
        expr: bool,
    },
    /// Print an entry's metadata, or one field.
    Get { id: String, field: Option<String> },
    /// Capture maintenance.
    Capture {
        #[command(subcommand)]
        cmd: CaptureCmd,
    },
    /// Export an entry (or --all) as Markdown or LaTeX, or the references as
    /// BibTeX / hayagriva YAML (`--to bib`, `--to hayagriva`).
    Export(export::ExportArgs),
    /// Export one entry as PDF.
    Pdf {
        id: String,
        #[arg(long)]
        out: Option<Utf8PathBuf>,
        #[arg(long)]
        depth: Option<u32>,
        #[arg(long)]
        profile: Option<String>,
    },
    /// Remove store objects nothing references.
    Gc,
    /// Typst package management.
    Typst {
        #[command(subcommand)]
        cmd: TypstCmd,
    },
    /// Run the daemon: JSON-RPC 2.0 on a Unix socket, watching and
    /// rebuilding the project (stop with SIGTERM or SIGINT).
    Daemon {
        /// Socket path (default: `<root>/.helia/daemon.sock`).
        #[arg(long)]
        socket: Option<Utf8PathBuf>,
        /// Profile to build (default: the project's default profile).
        #[arg(long)]
        profile: Option<String>,
        /// Do not watch files.
        #[arg(long)]
        no_watch: bool,
        /// Do not build at start or after edits.
        #[arg(long)]
        no_build: bool,
        /// Print events as JSON lines on stdout.
        #[arg(long)]
        print_json: bool,
    },
    /// Previewable fragments of a file (math, typst and extern islands) with
    /// byte ranges and editor SVGs (editors use this without a daemon).
    RenderFragments(preview::RenderFragmentsArgs),
    /// Write the files assembled from literate chunks (`@base/literate`).
    Tangle {
        /// Output directory (default: `[literate] out`, else `<root>/tangle`).
        #[arg(long)]
        out: Option<Utf8PathBuf>,
        /// Only these tangled files (paths as given in `file:`).
        files: Vec<String>,
        /// Emit `helia:begin`/`helia:end` line directives (needed by `helia detangle`).
        #[arg(long, conflicts_with = "no_line_directives")]
        line_directives: bool,
        /// Emit no line directives.
        #[arg(long)]
        no_line_directives: bool,
        /// Report what would be written without writing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Map edits of a tangled file (with line directives) back to the
    /// entries its chunks come from.
    Detangle {
        file: Utf8PathBuf,
        /// Report the changes without rewriting entries.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Format `.hel` sources: `#helia.meta` one argument per line, long
    /// calls split, too-wide paragraphs refilled (docs/manual/fmt.md).
    Fmt(fmt::FmtArgs),
    /// Run the language server (LSP over stdio).
    Lsp,
    /// External sources: fetch and inspect snapshots.
    External {
        #[command(subcommand)]
        cmd: external::ExternalCmd,
    },
    /// Reference import (arXiv, DOI, publisher pages, BibTeX).
    Ref {
        #[command(subcommand)]
        cmd: external::RefCmd,
    },
    /// Actions: named callbacks declared in entries (`helia.action`).
    Action {
        #[command(subcommand)]
        cmd: actions::ActionCmd,
    },
    /// Apply widget edits: an `helia-edits.json` downloaded from the edit
    /// outbox (or `-` for stdin). All-or-nothing; conflicts with what the
    /// page was built from are refused unless --force.
    Apply {
        file: Utf8PathBuf,
        /// Apply over conflicts (fields changed since the page was built,
        /// creates whose title exists).
        #[arg(long)]
        force: bool,
        /// Validate and report, write nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Full-text search with the site search index and ranking (words,
    /// the last one also as a prefix; filters tag:V, kind:V, author:V).
    Search {
        query: String,
        #[arg(long)]
        json: bool,
        /// Maximum number of results.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Search what this profile publishes (default: the default profile).
        #[arg(long)]
        profile: Option<String>,
    },
    /// Clock in and out of entries; time reports (docs/manual/tasks.md).
    Clock {
        #[command(subcommand)]
        cmd: clock::ClockCmd,
    },
    /// The calendar feed of todos and dated entries (RFC 5545).
    Calendar {
        #[command(subcommand)]
        cmd: CalendarCmd,
    },
    /// Multi-device sync: the hub server, a device's replica, devices (docs/manual/sync.md).
    Sync {
        #[command(subcommand)]
        cmd: sync::SyncCmd,
    },
    /// History of a synced tree, kept by the sync server.
    History {
        #[command(subcommand)]
        cmd: sync::HistoryCmd,
    },
    /// Deploy a site from the sync server (a target of its `[deploy]` table).
    Deploy {
        target: String,
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        config: Option<Utf8PathBuf>,
    },
    /// Cut a section into a new entry, leaving a transclusion.
    Extract(structure::ExtractArgs),
    /// Replace a transclusion with the child's body.
    Inline(structure::InlineArgs),
    /// Move a section into another entry.
    Refile(structure::RefileArgs),
    /// Archive done todos (move into the archive directory and/or tag them).
    Archive(structure::ArchiveArgs),
    /// Encrypt entries at rest (`<id>.hel.age`; docs/manual/storage.md).
    Encrypt(crypt::EncryptArgs),
    /// Decrypt an encrypted entry (to stdout, or back to plaintext on disk).
    Decrypt(crypt::DecryptArgs),
    /// Encryption status, rekey, pre-commit check, keygen.
    Encryption {
        #[command(subcommand)]
        cmd: crypt::EncryptionCmd,
    },
    /// Git hooks (`helia hook install pre-commit`).
    Hook {
        #[command(subcommand)]
        cmd: crypt::HookCmd,
    },
    /// Rename entries still named `<id>.fx` (`.fx.age`) to `<id>.hel`
    /// (`.hel.age`) and a `forest.toml` to `helia.toml`, with `git mv` for
    /// tracked files.
    MigrateExt {
        /// Only print what would be renamed.
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum CalendarCmd {
    /// Print calendar.ics (or write it to --out).
    Export {
        #[arg(long)]
        profile: Option<String>,
        /// Datalog program selecting entries exported as events on their
        /// `date` (default: `[calendar] query`).
        #[arg(long)]
        query: Option<String>,
        /// Include done and cancelled todos.
        #[arg(long)]
        include_done: bool,
        #[arg(long)]
        out: Option<Utf8PathBuf>,
    },
}

#[derive(Subcommand)]
enum CaptureCmd {
    /// Fetch remote sources and re-resolve branches.
    Refresh { source: Option<String> },
}

#[derive(Subcommand)]
enum TypstCmd {
    /// Fetch a package (`@preview/name:version`), or every package the
    /// project's sources mention.
    Fetch { package: Option<String> },
}

fn fatal(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("helia: {msg}");
    ExitCode::from(2)
}

fn cwd() -> Utf8PathBuf {
    std::env::current_dir().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or_else(|| ".".into())
}

fn find_root(explicit: Option<&Utf8Path>) -> Result<Utf8PathBuf, String> {
    match explicit {
        Some(r) => {
            let r = if r.is_relative() { cwd().join(r) } else { r.to_owned() };
            if helia_core::naming::has_config(&r) {
                Ok(helia_build::locate::normalize(&r))
            } else {
                Err(format!("no helia.toml in {r}"))
            }
        }
        None => helia_build::locate::discover_root(&cwd())
            .ok_or_else(|| "no helia.toml found in this directory or any parent (use --root)".to_string()),
    }
}

fn open(root: Option<&Utf8Path>) -> Result<Project, ExitCode> {
    let root = find_root(root).map_err(fatal)?;
    Project::open(&root).map_err(fatal)
}

fn print_diags(f: &Project, diags: &[EntryDiagnostic], to_stdout: bool) {
    let mut out: Box<dyn Write> = if to_stdout { Box::new(std::io::stdout()) } else { Box::new(std::io::stderr()) };
    for d in diags {
        let _ = writeln!(out, "{}", f.render_diagnostic(d));
    }
}

fn summary(r: &BuildReport) -> String {
    format!(
        "built {} pages ({} written, {} unchanged, {} removed{}) in {:.0} ms -> {}; {} errors, {} warnings",
        r.pages,
        r.written,
        r.unchanged,
        r.removed,
        if r.externs_run > 0 { format!(", {} externs run", r.externs_run) } else { String::new() },
        r.timings.total_ms,
        r.output,
        r.errors,
        r.warnings
    )
}

fn event_json(ev: &WatchEvent) -> serde_json::Value {
    match ev {
        WatchEvent::Ready { report } => serde_json::json!({
            "event": "ready", "pages": report.pages, "written": report.written,
            "errors": report.errors, "warnings": report.warnings, "ms": report.timings.total_ms,
            "timings": report.timings,
        }),
        WatchEvent::Rebuilt { ids, changed, report } => serde_json::json!({
            "event": "rebuilt", "ids": ids, "changed": changed, "written": report.written,
            "errors": report.errors, "warnings": report.warnings, "ms": report.timings.total_ms,
            "timings": report.timings,
        }),
        WatchEvent::Diagnostics { diagnostics } => serde_json::json!({
            "event": "diagnostics", "count": diagnostics.len(),
            "errors": diagnostics.iter().filter(|d| d.is_error()).count(),
        }),
        WatchEvent::Error { message } => serde_json::json!({ "event": "error", "message": message }),
    }
}

/// Print a watch event (human summary, or a JSON line).
fn print_event(project: &Mutex<Project>, ev: &WatchEvent, print_json: bool) {
    if print_json {
        println!("{}", event_json(ev));
    } else {
        match ev {
            WatchEvent::Ready { report } | WatchEvent::Rebuilt { report, .. } => {
                let f = project.lock().unwrap_or_else(|e| e.into_inner());
                print_diags(&f, &report.diagnostics, false);
                println!("{}", summary(report));
            }
            WatchEvent::Error { message } => eprintln!("helia: {message}"),
            WatchEvent::Diagnostics { .. } => {}
        }
    }
    let _ = std::io::stdout().flush();
}

/// Watch and rebuild; `on_rebuild` is called after every build.
fn watch_loop(project: Project, profile: Option<String>, print_json: bool, on_rebuild: impl Fn()) -> ExitCode {
    let project = Arc::new(Mutex::new(project));
    let opts = WatchOptions { profile, ..Default::default() };
    let (_w, rx) = match helia_build::watch::watch(project.clone(), opts) {
        Ok(x) => x,
        Err(e) => return fatal(format!("cannot watch: {e}")),
    };
    for ev in rx {
        print_event(&project, &ev, print_json);
        if matches!(ev, WatchEvent::Ready { .. } | WatchEvent::Rebuilt { .. }) {
            on_rebuild();
        }
    }
    ExitCode::SUCCESS
}

/// `helia serve` (with a server): a daemon answering `/api` (and the project's
/// socket, when no other daemon holds it), printing events, live reload;
/// runs until SIGTERM/SIGINT.
fn serve_with_daemon(
    f: Project,
    profile: Option<String>,
    port: Option<u16>,
    print_json: bool,
    allow_edit: bool,
) -> ExitCode {
    let port = port.unwrap_or(f.config().serve.port);
    let dir = f.output_dir(profile.as_deref());
    let root = f.root().to_owned();
    let daemon = helia_daemon::Daemon::new(f, helia_daemon::DaemonOptions { profile, ..Default::default() });
    let server = match serve::Server::start(port, dir, Some((daemon.clone(), allow_edit))) {
        Ok(s) => s,
        Err(e) => return fatal(format!("cannot listen on 127.0.0.1:{port}: {e}")),
    };
    // Editors reach the same daemon over the socket, unless another daemon
    // already serves this project.
    let sock = remote::socket_for(&root);
    let listener = match helia_daemon::probe(&sock) {
        helia_daemon::SocketState::Live => None,
        _ => daemon.listen(&sock).ok(),
    };
    if print_json {
        println!(
            "{}",
            serde_json::json!({ "event": "serving", "url": server.url(), "api": format!("{}api", server.url()),
                                "allow_edit": allow_edit, "socket": listener.as_ref().map(|l| l.path().to_string()) })
        );
    } else {
        println!("serving {}", server.url());
    }
    let _ = std::io::stdout().flush();
    let project = daemon.project();
    let s2 = server.clone();
    daemon.on_event(Box::new(move |ev| {
        print_event(&project, ev, print_json);
        if matches!(ev, WatchEvent::Ready { .. } | WatchEvent::Rebuilt { .. }) {
            s2.notify_reload();
        }
    }));
    if let Err(e) = daemon.begin() {
        return fatal(e);
    }
    helia_daemon::signals::wait_termination_signal();
    drop(listener);
    daemon.stop_watching();
    ExitCode::SUCCESS
}

/// `helia daemon`: serve the project's JSON-RPC API on a Unix socket until
/// SIGTERM/SIGINT/SIGHUP, then remove the socket.
fn run_daemon(
    root: Option<&Utf8Path>,
    socket: Option<Utf8PathBuf>,
    profile: Option<String>,
    no_watch: bool,
    no_build: bool,
    print_json: bool,
) -> ExitCode {
    let f = match open(root) {
        Ok(f) => f,
        Err(c) => return c,
    };
    let sock = match socket {
        Some(s) if s.is_relative() => cwd().join(s),
        Some(s) => s,
        None => remote::socket_for(f.root()),
    };
    if helia_daemon::probe(&sock) == helia_daemon::SocketState::Live {
        return fatal(format!("a daemon is already running at {sock}"));
    }
    let opts = helia_daemon::DaemonOptions { profile, watch: !no_watch, build: !no_build, ..Default::default() };
    let daemon = helia_daemon::Daemon::new(f, opts);
    if print_json {
        let project = daemon.project();
        daemon.on_event(Box::new(move |ev| print_event(&project, ev, true)));
    }
    let listener = match daemon.listen(&sock) {
        Ok(l) => l,
        Err(e) => return fatal(format!("cannot listen on {sock}: {e}")),
    };
    if print_json {
        println!("{}", serde_json::json!({ "event": "listening", "socket": sock, "pid": std::process::id() }));
    } else {
        println!("helia daemon listening on {sock} (pid {})", std::process::id());
    }
    let _ = std::io::stdout().flush();
    if let Err(e) = daemon.begin() {
        return fatal(e);
    }
    let sig = helia_daemon::signals::wait_termination_signal();
    listener.close();
    daemon.stop_watching();
    if print_json {
        println!("{}", serde_json::json!({ "event": "stopped", "signal": sig }));
    } else {
        println!("helia daemon stopped (signal {sig})");
    }
    let _ = std::io::stdout().flush();
    ExitCode::SUCCESS
}

fn parse_field(s: &str) -> Result<(String, String), String> {
    s.split_once('=')
        .map(|(k, v)| (k.trim().to_string(), v.to_string()))
        .ok_or_else(|| format!("expected K=V, got {s:?}"))
}

/// B-21: reject an unknown `--profile` (or `[build] default-profile`) before
/// anything is built, so a typo never falls back to the built-in profile
/// that writes private entries into `output/`.
fn check_profile_arg(cli: &Cli) -> Option<ExitCode> {
    let profile = match &cli.cmd {
        Cmd::Build { profile, .. }
        | Cmd::Serve { profile, .. }
        | Cmd::Pdf { profile, .. }
        | Cmd::Daemon { profile, .. }
        | Cmd::Search { profile, .. }
        | Cmd::Calendar { cmd: CalendarCmd::Export { profile, .. } } => profile.as_deref(),
        _ => return None,
    };
    let root = find_root(cli.root.as_deref()).ok()?;
    let config = helia_core::Config::load(&root).ok()?;
    let d = config.check_profile(profile).err()?;
    Some(fatal(format!("error[{}]: {}", d.code, d.message)))
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // `helia convert` was removed; the Forester converter is a separate
            // program (GPL-3.0-or-later) in the repository's scripts/.
            if e.kind() == clap::error::ErrorKind::InvalidSubcommand && std::env::args().any(|a| a == "convert") {
                let _ = e.print();
                eprintln!(
                    "\nhint: helia does not convert Forester forests; use the separate `forester-convert` \
                     program (scripts/forester-convert in the helianthus repository, GPL-3.0-or-later): \
                     `forester-convert SRC DST`"
                );
                return ExitCode::from(2);
            }
            e.exit()
        }
    };
    if matches!(cli.cmd, Cmd::Daemon { .. } | Cmd::Serve { no_server: false, .. }) {
        // Before any thread exists, so every thread inherits the mask and
        // SIGTERM/SIGINT reach `wait_termination_signal` (clean shutdown).
        let _ = helia_daemon::signals::block_termination_signals();
    }
    if let Some(code) = check_profile_arg(&cli) {
        return code;
    }
    if let Some(code) = remote::run(&cli) {
        return code;
    }
    match &cli.cmd {
        Cmd::External { cmd } => return external::external(&cli, cmd),
        Cmd::Ref { cmd } => return external::reference(&cli, cmd),
        Cmd::Action { cmd } => return actions::action(&cli, cmd),
        Cmd::Clock { cmd } => return clock::run(&cli, cmd),
        Cmd::Sync { cmd } => return sync::sync(cmd),
        Cmd::History { cmd } => return sync::history(cmd),
        Cmd::Deploy { target, dry_run, config } => return sync::deploy(target, *dry_run, config),
        Cmd::Extract(a) => return structure::run(&cli, structure::StructureCmd::Extract(a)),
        Cmd::Inline(a) => return structure::run(&cli, structure::StructureCmd::Inline(a)),
        Cmd::Refile(a) => return structure::run(&cli, structure::StructureCmd::Refile(a)),
        Cmd::Archive(a) => return structure::run(&cli, structure::StructureCmd::Archive(a)),
        Cmd::Encrypt(a) => return crypt::encrypt(&cli, a),
        Cmd::Decrypt(a) => return crypt::decrypt(&cli, a),
        Cmd::Encryption { cmd } => return crypt::encryption(&cli, cmd),
        Cmd::Hook { cmd } => return crypt::hook(&cli, cmd),
        Cmd::MigrateExt { dry_run } => return migrate::run(cli.root.as_deref(), *dry_run),
        Cmd::Fmt(a) => return fmt::run(&cli, a),
        Cmd::Search { query, json, limit, profile } => {
            return search::run(&cli, query, *json, *limit, profile.as_deref());
        }
        _ => {}
    }
    let root = cli.root.as_deref();
    match cli.cmd {
        Cmd::Build { profile, watch, pdf, json, tangle, fetch } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            if fetch && !watch {
                return external::build_fetch(&mut f, profile.as_deref(), pdf, json);
            }
            if watch {
                return watch_loop(f, profile, json, || {});
            }
            let r = f.build_with(profile.as_deref(), &BuildOptions { pdf, ..Default::default() });
            let t = tangle.then(|| f.tangle(&helia_build::TangleRequest::default()));
            if json {
                let mut v = serde_json::to_value(&r).unwrap_or_default();
                v["diagnostics"] = r.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
                if let Some(t) = &t {
                    let mut tv = serde_json::to_value(t).unwrap_or_default();
                    tv["diagnostics"] = t.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
                    v["tangle"] = tv;
                }
                println!("{v}");
            } else {
                print_diags(&f, &r.diagnostics, false);
                println!("{}", summary(&r));
                if let Some(t) = &t {
                    literate::print_tangle(&f, t, false);
                }
            }
            if r.errors > 0 || t.is_some_and(|t| t.errors > 0) { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        Cmd::Tangle { out, files, line_directives, no_line_directives, dry_run, json } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let ld = if line_directives {
                Some(true)
            } else if no_line_directives {
                Some(false)
            } else {
                None
            };
            literate::tangle(&mut f, literate::TangleArgs { out, files, line_directives: ld, dry_run, json })
        }
        Cmd::Detangle { file, dry_run, json } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            literate::detangle(&mut f, file, dry_run, json)
        }
        Cmd::Serve { profile, port, no_server, print_json, allow_edit } => {
            let f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            if no_server {
                return watch_loop(f, profile, print_json, || {});
            }
            serve_with_daemon(f, profile, port, print_json, allow_edit)
        }
        Cmd::Check { strict, json } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let r = f.check(strict);
            if json {
                let v: Vec<_> = r.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
                println!("{}", serde_json::Value::Array(v));
            } else {
                print_diags(&f, &r.diagnostics, true);
                println!("checked {} entries: {} errors, {} warnings", r.entries, r.errors, r.warnings);
            }
            if r.failed { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        Cmd::New { kind, skeleton, title, fields, print_path, json } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let mut kv = Vec::new();
            for s in &fields {
                match parse_field(s) {
                    Ok(p) => kv.push(p),
                    Err(e) => return fatal(e),
                }
            }
            match f.new_entry(&kind, skeleton.as_deref(), &kv, title.as_deref()) {
                Ok(n) => {
                    if json {
                        println!("{}", serde_json::to_value(&n).unwrap_or_default());
                    } else if print_path {
                        println!("{}", n.path);
                    } else {
                        println!("{}", n.id);
                    }
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Query { program, json } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.query(&program) {
                Ok(rows) => {
                    if json {
                        println!("{}", f.rows_json(&rows));
                    } else {
                        print!("{}", helia_datalog::textfmt::format_rows(&rows));
                    }
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(Some(&program)));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Set { id, field, value, expr } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let v = if expr { FieldValue::Expr(value) } else { FieldValue::Auto(value) };
            match f.set(&EntryId::new(&id), &field, v) {
                Ok(p) => {
                    println!("{p}");
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Get { id, field } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.get(&EntryId::new(&id), field.as_deref()) {
                Ok(serde_json::Value::String(s)) if field.is_some() => {
                    println!("{s}");
                    ExitCode::SUCCESS
                }
                Ok(v) => {
                    println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Capture { cmd: CaptureCmd::Refresh { source } } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.capture_refresh(source.as_deref()) {
                Ok(changes) => {
                    for c in &changes {
                        println!("{} {}: {} -> {}", c.source.0, c.branch, c.old.as_deref().unwrap_or("(new)"), c.new);
                    }
                    println!("{} branch resolutions changed", changes.len());
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Export(a) => export::run(root, a),
        Cmd::Pdf { id, out, depth, profile } => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.pdf(&EntryId::new(&id), depth, profile.as_deref()) {
                Ok(r) => {
                    let out = out.unwrap_or_else(|| cwd().join(format!("{}.pdf", id.replace('/', "_"))));
                    if let Err(e) = std::fs::write(&out, &r.bytes) {
                        return fatal(format!("{out}: {e}"));
                    }
                    for d in &r.diagnostics {
                        eprintln!("{}", d.render_human(f.source(&EntryId::new(&id)).as_deref()));
                    }
                    println!("{out}");
                    ExitCode::SUCCESS
                }
                Err(ds) => {
                    for d in &ds {
                        eprintln!("{}", d.render_human(f.source(&EntryId::new(&id)).as_deref()));
                    }
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Gc => {
            let mut f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.gc() {
                Ok(r) => {
                    println!(
                        "removed {} objects ({} bytes) and {} keys; kept {} objects",
                        r.removed, r.freed_bytes, r.removed_keys, r.kept
                    );
                    ExitCode::SUCCESS
                }
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        Cmd::Typst { cmd: TypstCmd::Fetch { package } } => {
            let f = match open(root) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let cache = f.config().store_dir().join("typst-packages");
            let pkgs: Vec<String> = match package {
                Some(p) => vec![p],
                None => {
                    let mut v: Vec<String> = f
                        .ids()
                        .iter()
                        // Base entries mention packages only in their documentation comments.
                        .filter(|id| !id.is_base())
                        .filter_map(|id| f.source(id))
                        .flat_map(|s| package_specs(&s))
                        .collect();
                    v.sort();
                    v.dedup();
                    v
                }
            };
            if pkgs.is_empty() {
                println!("no typst packages referenced");
                return ExitCode::SUCCESS;
            }
            let mut failed = false;
            for p in pkgs {
                match helia_extern::fetch_package(&p, &cache) {
                    Ok(dir) => println!("{p} -> {dir}"),
                    Err(d) => {
                        eprintln!("{}", d.render_human(None));
                        failed = true;
                    }
                }
            }
            if failed { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        Cmd::Daemon { socket, profile, no_watch, no_build, print_json } => {
            run_daemon(root, socket, profile, no_watch, no_build, print_json)
        }
        Cmd::RenderFragments(a) => preview::run(root, a),
        Cmd::Apply { file, force, dry_run, json } => data::apply(root, cli.no_daemon, &file, force, dry_run, json),
        Cmd::Calendar { cmd: CalendarCmd::Export { profile, query, include_done, out } } => {
            data::calendar_export(root, profile.as_deref(), query, include_done, out)
        }
        Cmd::External { .. }
        | Cmd::Ref { .. }
        | Cmd::Search { .. }
        | Cmd::Clock { .. }
        | Cmd::Sync { .. }
        | Cmd::History { .. }
        | Cmd::Deploy { .. }
        | Cmd::Action { .. }
        | Cmd::Extract(_)
        | Cmd::Inline(_)
        | Cmd::Refile(_)
        | Cmd::Archive(_)
        | Cmd::Encrypt(_)
        | Cmd::Decrypt(_)
        | Cmd::Encryption { .. }
        | Cmd::Hook { .. }
        | Cmd::MigrateExt { .. }
        | Cmd::Fmt(_) => unreachable!("dispatched above"),
        Cmd::Lsp => {
            let opts =
                helia_lsp::Options { root: root.map(Utf8Path::to_owned), socket: None, in_process: cli.no_daemon };
            match helia_lsp::run_stdio(opts) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => fatal(format!("helia lsp: {e}")),
            }
        }
    }
}

/// `@namespace/name:version` package specs mentioned in a source.
fn package_specs(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(i) = rest.find("\"@") {
        let tail = &rest[i + 1..];
        let end = tail.find('"').unwrap_or(tail.len());
        let spec = &tail[..end];
        if !spec.starts_with("@base/") && spec.contains(':') && spec.matches('/').count() == 1 {
            out.push(spec.to_string());
        }
        rest = &tail[end.min(tail.len())..];
    }
    out
}
