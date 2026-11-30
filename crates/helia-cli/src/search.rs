//! `helia search QUERY [--json] [--limit N] [--profile NAME]`: full-text
//! search with the site search index and ranking (crates/helia-search), through
//! a running daemon's `search.run` when there is one, else in-process.

use std::io::IsTerminal;
use std::process::ExitCode;

use serde_json::{Value, json};

use crate::{Cli, open};

pub(crate) fn run(cli: &Cli, query: &str, json_out: bool, limit: usize, profile: Option<&str>) -> ExitCode {
    // A daemon that does not know `search.run` (older binary) falls back to in-process.
    let remote = crate::remote::connect(cli)
        .and_then(|mut c| c.call("search.run", json!({ "query": query, "limit": limit, "profile": profile })).ok());
    let hits: Value = match remote {
        Some(v) => v,
        None => {
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            serde_json::to_value(f.search(query, limit, profile)).unwrap_or_default()
        }
    };
    if json_out {
        println!("{hits}");
        return ExitCode::SUCCESS;
    }
    let tty = std::io::stdout().is_terminal();
    let hits = hits.as_array().cloned().unwrap_or_default();
    if hits.is_empty() {
        println!("no results");
    }
    for h in &hits {
        let s = |k: &str| h[k].as_str().unwrap_or_default().to_string();
        let mut line = format!("{}  {}", s("id"), s("title"));
        if s("kind") != "note" {
            line.push_str(&format!("  [{}]", s("kind")));
        }
        for t in h["tags"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            line.push_str(&format!(" #{t}"));
        }
        if let Some(d) = h["date"].as_str() {
            line.push_str(&format!("  {d}"));
        }
        println!("{line}");
        if let Some(t) = h["heading"]["text"].as_str() {
            println!("    › {t}");
        }
        let snippet = s("snippet");
        if !snippet.is_empty() {
            println!("    {}", highlight(&snippet, &h["highlights"], tty));
        }
        println!("    {}", s("href"));
    }
    ExitCode::SUCCESS
}

/// The snippet with highlighted ranges in bold (on a terminal).
fn highlight(snippet: &str, ranges: &Value, tty: bool) -> String {
    if !tty {
        return snippet.to_string();
    }
    let chars: Vec<char> = snippet.chars().collect();
    let mut out = String::new();
    let mut pos = 0usize;
    for r in ranges.as_array().into_iter().flatten() {
        let (Some(a), Some(b)) = (r[0].as_u64(), r[1].as_u64()) else { continue };
        let (a, b) = (a as usize, (b as usize).min(chars.len()));
        if a < pos || a > b {
            continue;
        }
        out.extend(&chars[pos..a]);
        out.push_str("\x1b[1m");
        out.extend(&chars[a..b]);
        out.push_str("\x1b[0m");
        pos = b;
    }
    out.extend(&chars[pos..]);
    out
}
