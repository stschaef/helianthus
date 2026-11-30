//! `helia clock in ID [--at TIME]`, `helia clock out [--at TIME]`, `helia clock
//! status`, `helia clock cancel`, `helia clock report [--range R | --from D --to
//! D] [--by entry|tag|day]` (docs/manual/tasks.md, "Clocking"). Through a
//! running daemon's `clock.*` methods when there is one (so it rebuilds
//! and editors see the change), else in-process; both share the running
//! clock in `<root>/.helia/clock.json`.

use std::process::ExitCode;

use clap::Subcommand;
use helia_build::clock::{ClockReport, ClockStatus, fmt_hm};
use helia_core::EntryId;
use helia_daemon::ClientError;
use serde_json::{Value, json};

use crate::{Cli, open};

#[derive(Subcommand)]
pub(crate) enum ClockCmd {
    /// Start the clock on an entry (closing a clock running elsewhere).
    In {
        id: String,
        /// Start time instead of now: `HH:MM` today or `YYYY-MM-DDTHH:MM[±HH:MM]`.
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Stop the running clock and record the interval on its entry.
    Out {
        /// End time instead of now (for a clock left running).
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Show the running clock (stale when left running too long).
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Discard the running clock without recording it.
    Cancel {
        #[arg(long)]
        json: bool,
    },
    /// Clocked time per entry, tag or day.
    Report {
        /// today, yesterday, week, last-week, month, last-month, year, all
        /// (default: week unless --from/--to are given).
        #[arg(long)]
        range: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        /// entry, tag or day.
        #[arg(long, default_value = "entry")]
        by: String,
        #[arg(long)]
        json: bool,
    },
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("helia clock: {msg}");
    ExitCode::from(1)
}

/// The daemon's answer, `None` when there is no daemon (or it predates the
/// method), `Some(Err)` for a real error.
fn remote(cli: &Cli, method: &str, params: Value) -> Option<Result<Value, String>> {
    let mut c = crate::remote::connect(cli)?;
    match c.call(method, params) {
        Ok(v) => Some(Ok(v)),
        Err(ClientError::Rpc(e)) if e.code == helia_daemon::protocol::codes::METHOD_NOT_FOUND => None,
        Err(e) => Some(Err(e.to_string())),
    }
}

fn print_status(s: &ClockStatus) {
    if !s.running {
        println!("no clock running");
        return;
    }
    let id = s.id.as_deref().unwrap_or("?");
    let title = s.title.as_deref().map(|t| format!(" {t}")).unwrap_or_default();
    let mins = s.minutes.map(fmt_hm).unwrap_or_else(|| "?".into());
    println!("clocked in: {id}{title} since {} ({mins})", s.start.as_deref().unwrap_or("?"));
    if s.stale {
        println!("stale: {}", s.reason.as_deref().unwrap_or("?"));
        println!("resolve with `helia clock out --at TIME` or `helia clock cancel`");
    }
}

pub(crate) fn run(cli: &Cli, cmd: &ClockCmd) -> ExitCode {
    let root = cli.root.as_deref();
    match cmd {
        ClockCmd::In { id, at, json } => {
            let res = match remote(cli, "clock.in", json!({ "id": id, "at": at })) {
                Some(r) => r,
                None => {
                    let mut f = match open(root) {
                        Ok(f) => f,
                        Err(c) => return c,
                    };
                    let at = match at.as_deref().map(|a| f.parse_at(a)).transpose() {
                        Ok(a) => a,
                        Err(e) => return fail(e),
                    };
                    f.clock_in(&EntryId::new(id), at).map(|r| serde_json::to_value(r).unwrap()).map_err(|d| d.message)
                }
            };
            match res {
                Err(e) => fail(e),
                Ok(v) if *json => {
                    println!("{v}");
                    ExitCode::SUCCESS
                }
                Ok(v) => {
                    if let Some(c) = v.get("closed").filter(|c| !c.is_null()) {
                        println!(
                            "clocked out: {} ({})",
                            c["id"].as_str().unwrap_or(""),
                            fmt_hm(c["minutes"].as_i64().unwrap_or(0))
                        );
                    }
                    if v["already"].as_bool() == Some(true) {
                        println!("already clocked in: {id} since {}", v["start"].as_str().unwrap_or(""));
                    } else {
                        println!("clocked in: {id} at {}", v["start"].as_str().unwrap_or(""));
                    }
                    ExitCode::SUCCESS
                }
            }
        }
        ClockCmd::Out { at, json } => {
            let res = match remote(cli, "clock.out", json!({ "at": at })) {
                Some(r) => r,
                None => {
                    let mut f = match open(root) {
                        Ok(f) => f,
                        Err(c) => return c,
                    };
                    let at = match at.as_deref().map(|a| f.parse_at(a)).transpose() {
                        Ok(a) => a,
                        Err(e) => return fail(e),
                    };
                    f.clock_out(at).map(|r| serde_json::to_value(r).unwrap()).map_err(|d| d.message)
                }
            };
            match res {
                Err(e) => fail(e),
                Ok(v) if *json => {
                    println!("{v}");
                    ExitCode::SUCCESS
                }
                Ok(v) => {
                    println!(
                        "clocked out: {} {} – {} ({})",
                        v["id"].as_str().unwrap_or(""),
                        v["start"].as_str().unwrap_or(""),
                        v["end"].as_str().unwrap_or(""),
                        fmt_hm(v["minutes"].as_i64().unwrap_or(0))
                    );
                    ExitCode::SUCCESS
                }
            }
        }
        ClockCmd::Status { json } => {
            let v = match remote(cli, "clock.status", json!({})) {
                Some(Ok(v)) => v,
                Some(Err(e)) => return fail(e),
                None => match open(root) {
                    Ok(mut f) => serde_json::to_value(f.clock_status()).unwrap(),
                    Err(c) => return c,
                },
            };
            if *json {
                println!("{v}");
            } else {
                match serde_json::from_value::<ClockStatus>(v) {
                    Ok(s) => print_status(&s),
                    Err(e) => return fail(e),
                }
            }
            ExitCode::SUCCESS
        }
        ClockCmd::Cancel { json } => {
            let v = match remote(cli, "clock.cancel", json!({})) {
                Some(Ok(v)) => v,
                Some(Err(e)) => return fail(e),
                None => match open(root) {
                    Ok(mut f) => match f.clock_cancel() {
                        Ok(old) => json!({ "cancelled": old }),
                        Err(d) => return fail(d.message),
                    },
                    Err(c) => return c,
                },
            };
            if *json {
                println!("{v}");
            } else if let Some(id) = v["cancelled"]["id"].as_str() {
                println!("cancelled the clock on {id} (since {})", v["cancelled"]["start"].as_str().unwrap_or("?"));
            } else {
                println!("no clock running");
            }
            ExitCode::SUCCESS
        }
        ClockCmd::Report { range, from, to, by, json } => {
            let params = json!({ "range": range, "from": from, "to": to, "by": by });
            let v = match remote(cli, "clock.report", params) {
                Some(Ok(v)) => v,
                Some(Err(e)) => return fail(e),
                None => match open(root) {
                    Ok(mut f) => match f.clock_report_named(range.as_deref(), from.as_deref(), to.as_deref(), by) {
                        Ok(r) => serde_json::to_value(r).unwrap(),
                        Err(e) => return fail(e),
                    },
                    Err(c) => return c,
                },
            };
            if *json {
                println!("{v}");
            } else {
                match serde_json::from_value::<ClockReport>(v) {
                    Ok(r) => print!("{}", r.render()),
                    Err(e) => return fail(e),
                }
            }
            ExitCode::SUCCESS
        }
    }
}
