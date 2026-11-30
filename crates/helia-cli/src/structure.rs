//! Structure edits: `helia extract`, `helia inline`, `helia refile`, `helia archive`
//! (crates/helia-build/src/structure). Through a running daemon's
//! `entry.extract` / `entry.inline` / `entry.refile` / `todos.archive`
//! when there is one (so it rebuilds and editors see the change), else
//! in-process. `--dry-run` prints the plan and its unified diff; otherwise
//! the edit is applied atomically across files.

use std::process::ExitCode;

use clap::Args;
use helia_build::structure::StructureReport;
use helia_daemon::ClientError;
use serde_json::{Value, json};

use crate::{Cli, open};

#[derive(Args)]
pub(crate) struct Common {
    /// Print the plan and its diff; write nothing.
    #[arg(long)]
    dry_run: bool,
    /// Print the report as JSON.
    #[arg(long)]
    json: bool,
}

/// `helia extract ID --heading <label|line> [--kind K] [--id NEW]`
#[derive(Args)]
pub(crate) struct ExtractArgs {
    id: String,
    /// The section: a label, a line (any line of the section), `byte:N` or
    /// `title:Text`.
    #[arg(long)]
    heading: String,
    /// Kind of the new entry (default note).
    #[arg(long)]
    kind: Option<String>,
    /// ID of the new entry (default: allocated like `helia new`).
    #[arg(long = "id")]
    new_id: Option<String>,
    /// Copy the source's tags.
    #[arg(long)]
    inherit_tags: bool,
    /// Also rewrite references from other entries to moved labels.
    #[arg(long)]
    rewrite_links: bool,
    #[command(flatten)]
    common: Common,
}

/// `helia inline ID --transclusion <line|child-id> [--delete-child]`
#[derive(Args)]
pub(crate) struct InlineArgs {
    id: String,
    /// The transclusion: its line, `byte:N`, or the child's ID.
    #[arg(long)]
    transclusion: String,
    /// Delete the child entry when nothing else references it.
    #[arg(long)]
    delete_child: bool,
    #[command(flatten)]
    common: Common,
}

/// `helia refile SRC --heading H --to DST [--after H]`
#[derive(Args)]
pub(crate) struct RefileArgs {
    src: String,
    #[arg(long)]
    heading: String,
    /// Destination entry.
    #[arg(long)]
    to: String,
    /// Insert as the last subsection of this heading of the destination
    /// (default: at the end, as a level-1 section).
    #[arg(long)]
    after: Option<String>,
    /// Also rewrite references from other entries to moved labels.
    #[arg(long)]
    rewrite_links: bool,
    #[command(flatten)]
    common: Common,
}

/// `helia archive [--older-than 30d] [--mode move|tag|both] [--dir archive] [--dry-run]`
#[derive(Args)]
pub(crate) struct ArchiveArgs {
    /// Only todos done at least this long ago (`30d`, `2w`, `3m`, days).
    #[arg(long)]
    older_than: Option<String>,
    /// move (into the archive directory), tag (`archived`), or both.
    #[arg(long, default_value = "move")]
    mode: String,
    /// Archive directory under the entry root.
    #[arg(long)]
    dir: Option<String>,
    #[command(flatten)]
    common: Common,
}

pub(crate) enum StructureCmd<'a> {
    Extract(&'a ExtractArgs),
    Inline(&'a InlineArgs),
    Refile(&'a RefileArgs),
    Archive(&'a ArchiveArgs),
}

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("helia: {msg}");
    ExitCode::from(1)
}

pub(crate) fn run(cli: &Cli, cmd: StructureCmd) -> ExitCode {
    let (method, params, common) = match cmd {
        StructureCmd::Extract(a) => (
            "entry.extract",
            json!({ "id": a.id, "heading": a.heading, "kind": a.kind, "new_id": a.new_id,
                    "inherit_tags": a.inherit_tags, "rewrite_external": a.rewrite_links, "dry_run": a.common.dry_run }),
            &a.common,
        ),
        StructureCmd::Inline(a) => (
            "entry.inline",
            json!({ "id": a.id, "transclusion": a.transclusion, "delete_child": a.delete_child, "dry_run": a.common.dry_run }),
            &a.common,
        ),
        StructureCmd::Refile(a) => (
            "entry.refile",
            json!({ "id": a.src, "heading": a.heading, "to": a.to, "after": a.after,
                    "rewrite_external": a.rewrite_links, "dry_run": a.common.dry_run }),
            &a.common,
        ),
        StructureCmd::Archive(a) => (
            "todos.archive",
            json!({ "older_than": a.older_than, "mode": a.mode, "dir": a.dir, "dry_run": a.common.dry_run }),
            &a.common,
        ),
    };
    let res: Result<Value, String> = match crate::remote::connect(cli).map(|mut c| c.call(method, params.clone())) {
        Some(Ok(v)) => Ok(v),
        Some(Err(ClientError::Rpc(e))) if e.code != helia_daemon::protocol::codes::METHOD_NOT_FOUND => {
            Err(e.rendered())
        }
        Some(Err(ClientError::Rpc(_))) | None => {
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match helia_build::structure::run_json(&mut f, method, &params) {
                Ok(r) => Ok(serde_json::to_value(r).unwrap_or_default()),
                Err(helia_build::structure::JsonError::Params(m)) => Err(m),
                Err(helia_build::structure::JsonError::Op(d)) => {
                    let mut m = format!("error[{}]: {}", d.code, d.message);
                    for n in &d.notes {
                        m.push_str(&format!("\n  note: {n}"));
                    }
                    Err(m)
                }
            }
        }
        Some(Err(e)) => Err(e.to_string()),
    };
    let v = match res {
        Ok(v) => v,
        Err(e) => return fail(e),
    };
    if common.json {
        println!("{v}");
        return ExitCode::SUCCESS;
    }
    let rep: StructureReport = match serde_json::from_value(v.clone()) {
        Ok(r) => r,
        Err(e) => return fail(format!("unexpected answer: {e}: {v}")),
    };
    if rep.dry_run && !rep.diff.is_empty() {
        print!("{}", rep.diff);
        println!();
    }
    print!("{}", rep.render());
    ExitCode::SUCCESS
}
