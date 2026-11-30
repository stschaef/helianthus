//! `helia action list|run` (actions, docs/manual/actions.md) and `helia ref
//! search` (the reference search aggregator). Through a running daemon
//! (`action.list`, `action.run`, `ref.search`) when there is one, else
//! in-process.

use std::process::ExitCode;

use clap::Subcommand;
use helia_build::actions::{ActionInfo, ActionReport, Gate, Refused, RunOptions};
use helia_external::search::{Hit, SearchResult};
use serde_json::{Map, Value, json};

use crate::{Cli, fatal, open};

#[derive(Subcommand, Debug)]
pub enum ActionCmd {
    /// List the actions declared in the project and the base library.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Run an action: evaluate it to edits, then apply them (or preview
    /// them with --dry-run).
    Run {
        name: String,
        /// A parameter `KEY=VALUE` (repeatable; lists as `a, b`).
        #[arg(long = "param", short = 'p', value_name = "KEY=VALUE")]
        params: Vec<String>,
        /// Show the edits and check them; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Apply over conflicts.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
}

fn rpc_failed(e: helia_daemon::ClientError) -> ExitCode {
    match e {
        helia_daemon::ClientError::Rpc(e) => {
            eprintln!("{}", e.rendered());
            ExitCode::from(1)
        }
        other => fatal(other),
    }
}

fn print_list(list: &[ActionInfo], as_json: bool) -> ExitCode {
    if as_json {
        println!("{}", serde_json::to_string(list).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    if list.is_empty() {
        println!("no actions");
    }
    for a in list {
        let params: Vec<String> = a
            .params
            .iter()
            .map(|p| {
                let mut s = format!("{}: {}", p.name, p.ty);
                if !p.default.is_null() {
                    s.push_str(&format!(" = {}", p.default));
                } else if p.optional {
                    s.push('?');
                }
                s
            })
            .collect();
        println!("{} ({}) [{}]  {}", a.name, params.join(", "), a.permission, a.entry);
        if let Some(d) = &a.description {
            println!("    {d}");
        }
    }
    ExitCode::SUCCESS
}

fn print_report(r: &ActionReport, as_json: bool) -> ExitCode {
    if as_json {
        println!("{}", serde_json::to_value(r).unwrap_or_default());
    } else if r.report.ok {
        println!("{}", r.render());
    } else {
        eprintln!("{}", r.render());
    }
    if r.report.ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

/// `KEY=VALUE` pairs to a params object (values stay strings; the action's
/// declared types parse them). A repeated key makes a list.
pub fn parse_params(items: &[String]) -> Result<Map<String, Value>, String> {
    let mut m = Map::new();
    for it in items {
        let (k, v) = it.split_once('=').ok_or_else(|| format!("--param {it:?}: expected KEY=VALUE"))?;
        let k = k.trim();
        if k.is_empty() {
            return Err(format!("--param {it:?}: empty key"));
        }
        let v = Value::String(v.to_string());
        match m.get_mut(k) {
            Some(Value::Array(a)) => a.push(v),
            Some(prev) => {
                let p = prev.take();
                *prev = Value::Array(vec![p, v]);
            }
            None => {
                m.insert(k.to_string(), v);
            }
        }
    }
    Ok(m)
}

/// `helia action ...`.
pub fn action(cli: &Cli, cmd: &ActionCmd) -> ExitCode {
    match cmd {
        ActionCmd::List { json } => {
            if let Some(mut c) = crate::remote::connect(cli) {
                return match c.call("action.list", json!({})) {
                    Ok(v) => print_list(&serde_json::from_value::<Vec<ActionInfo>>(v).unwrap_or_default(), *json),
                    Err(e) => rpc_failed(e),
                };
            }
            match open(cli.root.as_deref()) {
                Ok(mut f) => print_list(&f.actions(), *json),
                Err(c) => c,
            }
        }
        ActionCmd::Run { name, params, dry_run, force, json } => {
            let params = match parse_params(params) {
                Ok(p) => p,
                Err(e) => return fatal(e),
            };
            if let Some(mut c) = crate::remote::connect(cli) {
                let p = json!({ "name": name, "params": params, "dry_run": dry_run, "force": force });
                return match c.call("action.run", p) {
                    Ok(v) => match serde_json::from_value::<ActionReport>(v.clone()) {
                        Ok(r) => print_report(&r, *json),
                        Err(e) => fatal(format!("unexpected daemon answer: {e}: {v}")),
                    },
                    Err(e) => rpc_failed(e),
                };
            }
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let gate = Gate::local(&f);
            let opts = RunOptions { dry_run: *dry_run, force: *force, endpoints: None };
            match f.run_action(name, &params, gate, &opts) {
                Err(Refused(m)) => fatal(m),
                Ok(Err(d)) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
                Ok(Ok(r)) => print_report(&r, *json),
            }
        }
    }
}

fn print_hits(r: &SearchResult, as_json: bool) -> ExitCode {
    if as_json {
        println!("{}", serde_json::to_string(r).unwrap_or_default());
    } else {
        for (i, h) in r.hits.iter().enumerate() {
            print_hit(i + 1, h);
        }
        if r.hits.is_empty() {
            println!("no results");
        }
        for s in r.sources.iter().filter(|s| s.status != "ok") {
            eprintln!("warning: {}: {}", s.name, s.error.as_deref().unwrap_or("failed"));
        }
    }
    if !r.sources.is_empty() && r.sources.iter().all(|s| s.status != "ok") {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn print_hit(n: usize, h: &Hit) {
    let mut authors = h.authors.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
    if h.authors.len() > 3 {
        authors.push_str(" et al.");
    }
    let year = h.year.map(|y| format!(" ({y})")).unwrap_or_default();
    println!("{n:>2}. {}{year}", h.title);
    let mut meta = vec![];
    if !authors.is_empty() {
        meta.push(authors);
    }
    if let Some(v) = &h.venue {
        meta.push(v.clone());
    }
    if let Some(c) = h.citations {
        meta.push(format!("{c} citations"));
    }
    if h.pdf.is_some() {
        meta.push("open PDF".into());
    }
    meta.push(h.sources.join("+"));
    println!("    {}", meta.join(" · "));
    println!("    helia ref add {}", h.input);
}

/// `helia ref search QUERY [--json] [--limit N] [--source S]...`.
pub fn ref_search(cli: &Cli, query: &str, limit: usize, sources: &[String], as_json: bool) -> ExitCode {
    for s in sources {
        if !helia_external::search::SOURCES.contains(&s.as_str()) {
            return fatal(format!("unknown source `{s}` (sources: {})", helia_external::search::SOURCES.join(", ")));
        }
    }
    let srcs = (!sources.is_empty()).then(|| sources.to_vec());
    if let Some(mut c) = crate::remote::connect(cli) {
        return match c.call("ref.search", json!({ "query": query, "limit": limit, "sources": srcs })) {
            Ok(v) => match serde_json::from_value::<SearchResult>(v.clone()) {
                Ok(r) => print_hits(&r, as_json),
                Err(e) => fatal(format!("unexpected daemon answer: {e}: {v}")),
            },
            Err(e) => rpc_failed(e),
        };
    }
    let f = match open(cli.root.as_deref()) {
        Ok(f) => f,
        Err(c) => return c,
    };
    let r = f.ref_search_context().run(query, limit, srcs);
    print_hits(&r, as_json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params() {
        let m = parse_params(&["a=1".into(), "b=x=y".into(), "t=p".into(), "t=q".into()]).unwrap();
        assert_eq!(m["a"], "1");
        assert_eq!(m["b"], "x=y");
        assert_eq!(m["t"], json!(["p", "q"]));
        assert!(parse_params(&["nope".into()]).is_err());
        assert!(parse_params(&["=x".into()]).is_err());
    }
}
