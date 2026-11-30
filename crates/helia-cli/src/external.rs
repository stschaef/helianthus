//! `helia external refresh|status`, `helia build --fetch`, `helia ref add|import`.
//! Run through a live daemon when one answers (so its resident graph sees
//! the new snapshots and entries), else in-process.

use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use clap::Subcommand;
use helia_build::{BuildOptions, Project};
use helia_external::refs::{AddOpts, Added};
use helia_external::{RefreshItem, RefreshOpts};
use serde_json::{Value, json};

use crate::{Cli, fatal, open, print_diags, summary};

#[derive(Subcommand)]
pub enum ExternalCmd {
    /// Fetch the external pages builds asked for (older than their source's
    /// `refresh` policy, or all with --force) into the store.
    Refresh {
        /// Only this source (e.g. `nlab`).
        source: Option<String>,
        /// Only this page (as written in the entry, or its URL).
        page: Option<String>,
        /// Refetch even fresh snapshots.
        #[arg(long)]
        force: bool,
        /// Only pages that have no snapshot yet.
        #[arg(long)]
        missing: bool,
        #[arg(long)]
        json: bool,
    },
    /// List the external pages builds asked for, with snapshot dates.
    Status {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
pub enum RefCmd {
    /// Add references from arXiv IDs, DOIs, DBLP keys (`dblp:KEY`) or
    /// publisher/landing-page URLs, fetching open-access PDFs.
    Add {
        #[arg(required = true)]
        inputs: Vec<String>,
        /// Citation key (entry ID) for a single input.
        #[arg(long)]
        key: Option<String>,
        /// Do not download PDFs.
        #[arg(long)]
        no_pdf: bool,
        /// Write even when a reference with the same DOI or arXiv ID exists.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    /// Fetch references' bibliographies (every work each cites, merged from
    /// Crossref, OpenAlex, Semantic Scholar and OpenCitations) into `<id>.bib`
    /// beside each entry; citations among the project's references follow
    /// from them. Every reference with a DOI or arXiv ID and no bibliography
    /// yet, or the IDs given.
    Bibliography {
        ids: Vec<String>,
        /// Fetch again even when the entry already has one.
        #[arg(long)]
        refresh: bool,
        /// Report what would be written; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Fetch nothing: bring the bibliographies already written up to the
        /// current cleaning and merging rules.
        #[arg(long, conflicts_with = "refresh")]
        offline: bool,
        /// Replace bibliographies validated against the paper's own reference list too (their
        /// header says `% validated`); otherwise they are kept.
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
    /// Search arXiv, Crossref, OpenAlex, Semantic Scholar and DBLP (merged,
    /// ranked); each hit shows the `helia ref add` input.
    Search {
        query: String,
        /// Results (per source, and of the merged list).
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Only these sources (repeatable): arxiv, crossref, openalex,
        /// semanticscholar, dblp.
        #[arg(long = "source")]
        sources: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Turn every item of a BibTeX/BibLaTeX file into a reference entry.
    Import {
        file: Utf8PathBuf,
        /// Rename items whose key is taken (`key` -> `keya`) instead of failing.
        #[arg(long)]
        rename: bool,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        json: bool,
    },
}

fn print_refresh(items: &[RefreshItem], json: bool) -> ExitCode {
    if json {
        println!("{}", serde_json::to_string(items).unwrap_or_default());
    } else {
        for i in items {
            match &i.message {
                Some(m) => println!("{} {:?}: {} ({m})", i.source, i.page, i.status),
                None => println!("{} {:?}: {}", i.source, i.page, i.status),
            }
        }
        let changed = items.iter().filter(|i| i.changed()).count();
        let failed = items.iter().filter(|i| i.status == "failed").count();
        println!("{} pages: {changed} fetched or updated, {failed} failed", items.len());
    }
    if items.iter().any(|i| i.status == "failed") { ExitCode::from(1) } else { ExitCode::SUCCESS }
}

fn print_added(out: &[Added], json: bool) -> ExitCode {
    if json {
        println!("{}", serde_json::to_string(out).unwrap_or_default());
    } else {
        for a in out {
            match a.status.as_str() {
                "created" => println!("{}", created_line(a)),
                "exists" => println!("{}: {}", a.input, a.message.as_deref().unwrap_or("exists")),
                _ => eprintln!(
                    "error[{}]: {}: {}",
                    a.code.as_deref().unwrap_or("E-REF"),
                    a.input,
                    a.message.as_deref().unwrap_or("failed")
                ),
            }
        }
    }
    if out.iter().any(|a| a.status == "failed") { ExitCode::from(1) } else { ExitCode::SUCCESS }
}

/// One line for a new reference: where it went, what was linked and
/// filled in, and what is left to do.
fn created_line(a: &Added) -> String {
    let mut parts =
        vec![format!("{} -> {} ({})", a.input, a.id.as_deref().unwrap_or(""), a.source.as_deref().unwrap_or(""))];
    if !a.authors.is_empty() {
        let new = a.authors.iter().filter(|x| x.created).count();
        let linked = a.authors.len() - new;
        parts.push(match new {
            0 => format!("authors: {linked} linked"),
            _ => format!(
                "authors: {linked} linked, {new} new ({})",
                a.authors.iter().filter(|x| x.created).map(|x| x.id.as_str()).collect::<Vec<_>>().join(", ")
            ),
        });
    }
    if let Some(v) = &a.venue {
        parts.push(format!("venue: {v}{}", if a.venue_created { " (new)" } else { "" }));
    }
    if let Some(s) = &a.abstract_source {
        parts.push(format!("abstract: {s}"));
    }
    parts.push(match (&a.pdf, &a.pdf_note) {
        (Some(p), _) => format!("PDF: {p}"),
        _ => "no PDF".into(),
    });
    if let Some(b) = &a.bibliography {
        parts.push(format!("bibliography: {b}"));
    }
    if a.pldb.is_some() {
        parts.push("in pldb".into());
    }
    let mut line = parts.join("; ");
    if !a.mismatches.is_empty() {
        line.push_str(&format!(" — pldb disagrees: {}", a.mismatches.join("; ")));
    }
    if !a.todo.is_empty() {
        line.push_str(&format!(" — left: {}", a.todo.join("; ")));
    }
    line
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

/// `helia external ...`.
pub fn external(cli: &Cli, cmd: &ExternalCmd) -> ExitCode {
    match cmd {
        ExternalCmd::Refresh { source, page, force, missing, json } => {
            let opts =
                RefreshOpts { source: source.clone(), page: page.clone(), force: *force, missing_only: *missing };
            if let Some(mut c) = crate::remote::connect(cli) {
                let params = json!({ "source": source, "page": page, "force": force, "missing": missing });
                return match c.call("external.refresh", params) {
                    Ok(v) => print_refresh(&serde_json::from_value::<Vec<RefreshItem>>(v).unwrap_or_default(), *json),
                    Err(e) => rpc_failed(e),
                };
            }
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.external_refresh(&opts) {
                Ok(items) => print_refresh(&items, *json),
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    ExitCode::from(1)
                }
            }
        }
        ExternalCmd::Status { json } => {
            let f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let st = f.external_status();
            if *json {
                println!("{}", serde_json::to_string(&st).unwrap_or_default());
            } else {
                for s in &st {
                    println!(
                        "{} {:?}: {}{}",
                        s.source,
                        s.page,
                        s.fetched.as_deref().map(|d| format!("fetched {d}")).unwrap_or_else(|| "not fetched".into()),
                        if s.stale && s.fetched.is_some() { " (stale)" } else { "" }
                    );
                }
            }
            ExitCode::SUCCESS
        }
    }
}

/// `helia ref ...`.
pub fn reference(cli: &Cli, cmd: &RefCmd) -> ExitCode {
    let (out, json) = match cmd {
        RefCmd::Search { query, limit, sources, json } => {
            return crate::actions::ref_search(cli, query, *limit, sources, *json);
        }
        RefCmd::Bibliography { ids, refresh, dry_run, offline, force, json } => {
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            let out = if *offline {
                f.ref_bibliography_offline(ids, *force, *dry_run)
            } else {
                f.ref_bibliography(ids, *refresh, *force, *dry_run)
            };
            if *json {
                println!("{}", serde_json::to_string(&out).unwrap_or_default());
            } else {
                for r in &out {
                    match (&r.error, r.skipped) {
                        (Some(e), _) => println!("{}: {e}", r.id),
                        (None, true) if r.kept => {
                            println!("{}: validated against the paper; kept (--force replaces it)", r.id)
                        }
                        (None, true) => {}
                        (None, false) => {
                            let by: Vec<String> = r.counts.iter().map(|(s, n)| format!("{s} {n}")).collect();
                            // well short of, or well over, what the publisher reports
                            let off = r.expected.filter(|e| r.items * 10 < *e * 9 || r.items * 10 > *e * 12);
                            println!(
                                "{}: {} works ({}){}",
                                r.id,
                                r.items,
                                by.join(", "),
                                match (r.expected, off) {
                                    (Some(e), Some(_)) if r.items < e => format!("; the publisher reports {e}: SHORT"),
                                    (Some(e), Some(_)) => format!("; the publisher reports {e}: OVER"),
                                    (Some(e), None) => format!("; the publisher reports {e}"),
                                    _ => String::new(),
                                }
                            );
                            for (s, e) in &r.failed {
                                println!("  {s} failed: {e}");
                            }
                            if r.kept {
                                println!("  kept the existing bibliography");
                            }
                        }
                    }
                }
                let done = out.iter().filter(|r| r.error.is_none() && !r.skipped).count();
                let skipped = out.iter().filter(|r| r.skipped).count();
                let failed = out.iter().filter(|r| r.error.is_some()).count();
                eprintln!(
                    "{done} fetched, {skipped} already had one, {failed} failed{}",
                    if *dry_run { " (dry run)" } else { "" }
                );
            }
            return if out.iter().any(|r| r.error.is_some()) { ExitCode::from(1) } else { ExitCode::SUCCESS };
        }
        RefCmd::Add { inputs, key, no_pdf, force, json } => {
            if key.is_some() && inputs.len() > 1 {
                return fatal("--key needs exactly one input");
            }
            let opts = AddOpts { key: key.clone(), no_pdf: *no_pdf, force: *force, rename: false };
            if let Some(mut c) = crate::remote::connect(cli) {
                let params = json!({ "inputs": inputs, "key": key, "no_pdf": no_pdf, "force": force });
                return match c.call("ref.add", params) {
                    Ok(v) => print_added(&from_added(v), *json),
                    Err(e) => rpc_failed(e),
                };
            }
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            (f.ref_add(inputs, &opts), *json)
        }
        RefCmd::Import { file, rename, force, json } => {
            let opts = AddOpts { rename: *rename, force: *force, ..Default::default() };
            let file = if file.is_relative() { crate::cwd().join(file) } else { file.clone() };
            if let Some(mut c) = crate::remote::connect(cli) {
                let params = json!({ "file": file, "rename": rename, "force": force });
                return match c.call("ref.import", params) {
                    Ok(v) => print_added(&from_added(v), *json),
                    Err(e) => rpc_failed(e),
                };
            }
            let mut f = match open(cli.root.as_deref()) {
                Ok(f) => f,
                Err(c) => return c,
            };
            match f.ref_import(Utf8Path::new(&file), &opts) {
                Ok(out) => (out, *json),
                Err(d) => {
                    eprintln!("{}", d.render_human(None));
                    return ExitCode::from(1);
                }
            }
        }
    };
    print_added(&out, json)
}

fn from_added(v: Value) -> Vec<Added> {
    serde_json::from_value(v).unwrap_or_default()
}

/// `helia build --fetch`: build; fetch pages that had no snapshot (needs
/// `[externs] allow-network`); build again.
pub fn build_fetch(f: &mut Project, profile: Option<&str>, pdf: bool, json: bool) -> ExitCode {
    match f.build_fetching(profile, &BuildOptions { pdf, ..Default::default() }) {
        Ok((r, items)) => {
            if json {
                let mut v = serde_json::to_value(&r).unwrap_or_default();
                v["diagnostics"] = r.diagnostics.iter().map(|d| f.diagnostic_json(d)).collect();
                v["fetched"] = serde_json::to_value(&items).unwrap_or_default();
                println!("{v}");
            } else {
                for i in &items {
                    eprintln!("fetched {} {:?}: {}", i.source, i.page, i.status);
                }
                print_diags(f, &r.diagnostics, false);
                println!("{}", summary(&r));
            }
            if r.errors > 0 { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        Err(d) => {
            eprintln!("{}", d.render_human(None));
            ExitCode::from(2)
        }
    }
}
