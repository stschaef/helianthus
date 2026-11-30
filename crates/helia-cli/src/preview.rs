//! `helia render-fragments FILE`: the previewable fragments of a file (inline
//! and display math, typst and extern islands) with byte ranges and editor
//! SVGs, computed in-process with the same engine as the daemon's
//! `render.fragments` (`helia_daemon::fragments`). Editors use it when no
//! daemon runs.

use std::io::Read;
use std::process::ExitCode;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::EntryId;
use serde_json::{Map, Value, json};

#[derive(clap::Args)]
pub struct RenderFragmentsArgs {
    /// The entry file (its stem is the entry ID when it belongs to the project).
    file: Utf8PathBuf,
    /// Print the result as JSON (`{fragments: [{start, end, kind, hash, svg, ...}]}`).
    #[arg(long)]
    json: bool,
    /// Read the text from stdin (an unsaved buffer) instead of FILE.
    #[arg(long)]
    stdin: bool,
    /// Color substituted for `currentColor` (#rrggbb or a name).
    #[arg(long)]
    color: Option<String>,
    /// Background painted behind each fragment.
    #[arg(long)]
    background: Option<String>,
    /// Scale factor.
    #[arg(long)]
    scale: Option<f64>,
    /// Pixels per em (default 16).
    #[arg(long)]
    size: Option<f64>,
    /// Kinds, comma separated: math, display, typst, extern (default: all).
    #[arg(long)]
    kinds: Option<String>,
    /// Run command externs without a cached result (slow).
    #[arg(long)]
    run: bool,
}

fn cwd() -> Utf8PathBuf {
    std::env::current_dir().ok().and_then(|p| Utf8PathBuf::from_path_buf(p).ok()).unwrap_or_else(|| ".".into())
}

pub fn run(root: Option<&Utf8Path>, a: RenderFragmentsArgs) -> ExitCode {
    let fail = |msg: String| {
        eprintln!("helia: {msg}");
        ExitCode::from(2)
    };
    let file = if a.file.is_relative() { cwd().join(&a.file) } else { a.file.clone() };
    let text = if a.stdin {
        let mut s = String::new();
        if let Err(e) = std::io::stdin().read_to_string(&mut s) {
            return fail(format!("reading stdin: {e}"));
        }
        s
    } else {
        match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => return fail(format!("cannot read {file}: {e}")),
        }
    };
    let root = match root {
        Some(r) => {
            let r = if r.is_relative() { cwd().join(r) } else { r.to_owned() };
            helia_build::locate::normalize(&r)
        }
        None => {
            let start = file.parent().map(Utf8Path::to_owned).unwrap_or_else(cwd);
            match helia_build::locate::discover_root(&start) {
                Some(r) => r,
                None => return fail(format!("no helia.toml above {file} (use --root)")),
            }
        }
    };
    let project = match helia_build::Project::open(&root) {
        Ok(f) => f,
        Err(e) => return fail(e.to_string()),
    };
    // The file's entry, if it is one of the project's (islands need it).
    let id = file.file_stem().map(EntryId::new).filter(|id| {
        project
            .entry_file(id)
            .is_some_and(|p| helia_build::locate::normalize(&p) == helia_build::locate::normalize(&file))
    });
    let mut m = Map::new();
    let opt = |v: &Option<String>| v.clone().map(Value::String).unwrap_or(Value::Null);
    m.insert("color".into(), opt(&a.color));
    m.insert("background".into(), opt(&a.background));
    m.insert("scale".into(), a.scale.map(|s| json!(s)).unwrap_or(Value::Null));
    m.insert("size".into(), a.size.map(|s| json!(s)).unwrap_or(Value::Null));
    m.insert("run".into(), json!(a.run));
    if let Some(k) = &a.kinds {
        m.insert("kinds".into(), json!(k.split(',').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>()));
    }
    let req = match helia_daemon::fragments::FragmentsRequest::from_params(&m) {
        Ok(r) => r,
        Err(e) => return fail(e.message),
    };
    let res = match helia_daemon::fragments::fragments_once(project, id, text.clone(), req) {
        Ok(v) => v,
        Err(e) => return fail(e.rendered()),
    };
    let frags = res["fragments"].as_array().cloned().unwrap_or_default();
    if a.json {
        println!("{}", json!({ "fragments": frags, "total": res["total"], "stats": res["stats"] }));
    } else {
        for f in &frags {
            let (s, e) = (f["start"].as_u64().unwrap_or(0) as usize, f["end"].as_u64().unwrap_or(0) as usize);
            let src = text.get(s..e).unwrap_or("").replace('\n', " ");
            let status = if let Some(err) = f["error"].as_str() {
                format!("error: {}", err.lines().next().unwrap_or(""))
            } else if f["pending"] == true {
                "pending (not cached)".to_string()
            } else {
                format!("{}x{} px", f["width"], f["height"])
            };
            println!("{s}..{e}\t{}\t{}\t{status}", f["kind"].as_str().unwrap_or("?"), truncate(&src, 50));
        }
        println!("{} fragments", frags.len());
    }
    // Failed fragments are data (shown as error overlays), not a failure.
    ExitCode::SUCCESS
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n).collect::<String>()) }
}
