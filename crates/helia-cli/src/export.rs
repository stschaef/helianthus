//! `helia export`: Markdown and LaTeX export (crate `helia-export`).

use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use clap::Args;
use helia_core::EntryId;
use helia_export::project::{ExportOverrides, parse_bib, parse_citations, parse_code, parse_flavor, parse_math};
use helia_export::{ExportRequest, Format};

#[derive(Args)]
pub struct ExportArgs {
    /// Output format: `md` (Markdown), `latex`, or the project's references
    /// as `bib` (BibTeX) or `hayagriva` (hayagriva YAML, for typst).
    #[arg(long = "to", default_value = "md")]
    to: String,
    /// Entry to export (omit with --all).
    id: Option<String>,
    /// Every entry the profile writes, into a directory with working
    /// cross-links.
    #[arg(long)]
    all: bool,
    /// Transclusion depth (default unlimited).
    #[arg(long)]
    depth: Option<u32>,
    #[arg(long)]
    profile: Option<String>,
    /// Output file (one entry) or directory (--all).
    #[arg(long)]
    out: Option<Utf8PathBuf>,
    /// Markdown math: `typst` (verbatim) or `tex` (KaTeX/MathJax/pandoc).
    #[arg(long)]
    math: Option<String>,
    /// Markdown dialect: `gfm` or `pandoc`.
    #[arg(long)]
    flavor: Option<String>,
    /// Markdown citations: `pandoc` (`[@key]`) or `text`.
    #[arg(long)]
    citations: Option<String>,
    /// Markdown: no YAML front matter.
    #[arg(long)]
    no_front_matter: bool,
    /// LaTeX: body only, for pasting into a paper.
    #[arg(long)]
    fragment: bool,
    /// LaTeX code blocks: `verbatim`, `listings` or `minted`.
    #[arg(long)]
    code: Option<String>,
    /// LaTeX bibliography: `natbib`, `biblatex` or `bibtex`.
    #[arg(long)]
    bib: Option<String>,
    /// Add N to every heading level.
    #[arg(long)]
    shift_headings: Option<u8>,
    /// `bib` / `hayagriva`: the references a Datalog query selects (first
    /// column), e.g. `?X -: tag ?X "thesis"`; default every reference.
    #[arg(long)]
    query: Option<String>,
    /// Print the document to stdout instead of writing files.
    #[arg(long)]
    stdout: bool,
}

fn bad(what: &str, v: &str) -> ExitCode {
    eprintln!("helia: unknown {what} {v:?}");
    ExitCode::from(2)
}

pub fn run(root: Option<&Utf8Path>, a: ExportArgs) -> ExitCode {
    if matches!(a.to.as_str(), "bib" | "bibtex" | "hayagriva" | "yaml" | "yml") {
        return run_references(root, &a);
    }
    let Some(format) = Format::parse(&a.to) else { return bad("format", &a.to) };
    macro_rules! opt {
        ($v:expr, $f:expr, $what:literal) => {
            match $v.as_deref() {
                None => None,
                Some(s) => match $f(s) {
                    Some(x) => Some(x),
                    None => return bad($what, s),
                },
            }
        };
    }
    let overrides = ExportOverrides {
        max_depth: a.depth,
        math: opt!(a.math, parse_math, "math mode"),
        flavor: opt!(a.flavor, parse_flavor, "flavor"),
        citations: opt!(a.citations, parse_citations, "citation style"),
        front_matter: a.no_front_matter.then_some(false),
        fragment: a.fragment.then_some(true),
        code: opt!(a.code, parse_code, "code style"),
        bib: opt!(a.bib, parse_bib, "bibliography style"),
        heading_shift: a.shift_headings,
    };
    if a.id.is_none() && !a.all {
        eprintln!("helia: export needs an entry ID or --all");
        return ExitCode::from(2);
    }
    let mut f = match crate::open(root) {
        Ok(f) => f,
        Err(c) => return c,
    };
    let req = ExportRequest {
        ids: a.id.iter().map(EntryId::new).collect(),
        all: a.all,
        format,
        profile: a.profile.clone(),
        overrides,
        out: a.out.clone(),
    };
    let res = match helia_export::export(&mut f, &req) {
        Ok(r) => r,
        Err(ds) => {
            for d in &ds {
                eprintln!("{}", d.render_human(None));
            }
            return ExitCode::from(1);
        }
    };
    for (id, d) in &res.diagnostics {
        eprintln!("{}", d.render_human(f.source(id).as_deref()));
    }
    if a.stdout {
        for d in &res.docs {
            print!("{}", d.text);
        }
        if !res.files.is_empty() || res.bib.is_some() {
            eprintln!("helia: --stdout: {} supporting file(s) not written", res.files.len() + res.bib.iter().count());
        }
    } else {
        let dir = match (&a.out, a.all) {
            (Some(p), true) => abs(p),
            (Some(p), false) => abs(p).parent().map(Utf8Path::to_owned).unwrap_or_else(crate::cwd),
            (None, true) => crate::cwd().join("export"),
            (None, false) => crate::cwd(),
        };
        match helia_export::write_result(&res, &dir) {
            Ok(paths) => {
                for p in res.docs.iter().map(|d| dir.join(&d.path)) {
                    println!("{p}");
                }
                let extra = paths.len() - res.docs.len();
                if extra > 0 {
                    eprintln!("helia: wrote {extra} supporting file(s) under {dir}");
                }
            }
            Err(e) => return crate::fatal(format!("{dir}: {e}")),
        }
    }
    if res.has_errors() { ExitCode::from(1) } else { ExitCode::SUCCESS }
}

fn abs(p: &Utf8Path) -> Utf8PathBuf {
    if p.is_relative() { crate::cwd().join(p) } else { p.to_owned() }
}

/// `helia export --to bib|hayagriva [--query Q]`: the references (hand-written
/// `reference` entries, `helia ref add` / `ref import` ones and the
/// bibliography's items) as one `.bib` or hayagriva `.yml` file, sorted by
/// key; the same items reference pages show.
fn run_references(root: Option<&Utf8Path>, a: &ExportArgs) -> ExitCode {
    let yaml = a.to != "bib" && a.to != "bibtex";
    if a.id.is_some() || a.all {
        eprintln!("helia: --to {} exports references; use --query to select them", a.to);
        return ExitCode::from(2);
    }
    let mut f = match crate::open(root) {
        Ok(f) => f,
        Err(c) => return c,
    };
    let items = match f.references_cite_data(a.profile.as_deref(), a.query.as_deref()) {
        Ok(v) => v,
        Err(d) => {
            eprintln!("{}", d.render_human(None));
            return ExitCode::from(1);
        }
    };
    let text = if yaml { helia_extern::cite::hayagriva_file(&items) } else { helia_extern::cite::bib_file(&items) };
    if a.stdout {
        print!("{text}");
        return ExitCode::SUCCESS;
    }
    let path = match &a.out {
        Some(p) => abs(p),
        None => crate::cwd().join(if yaml { "references.yml" } else { "references.bib" }),
    };
    if let Err(e) = std::fs::write(&path, &text) {
        return crate::fatal(format!("{path}: {e}"));
    }
    println!("{path}");
    eprintln!("helia: {} reference(s)", items.len());
    ExitCode::SUCCESS
}
