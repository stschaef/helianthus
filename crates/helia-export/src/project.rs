//! Export through `helia-build`: elaboration under a profile, metadata,
//! bibliography, SVG→PDF through the embedded typst, output layout.
//!
//! One entry (`helia export --to md ID`): `<stem>.md` (or `.tex`), supporting
//! files under `<stem>_files/`, citations in `<stem>.bib`. All entries of a
//! profile (`--all`): a directory with `<ID>.md` per entry (links between
//! them relative), shared `assets/`, and one `references.bib`.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use helia_build::Project;
use helia_core::{Content, DateTime, Diagnostic, EntryId, Hash, RenderCtx};
use serde_json::Value as J;

use crate::bib::{self, BibSource};
use crate::common::file_stem;
use crate::{BibStyle, CiteStyle, CodeStyle, DocMeta, Env, ExportOpts, Flavor, Format, MathMode};

/// What to export.
#[derive(Clone, Debug, Default)]
pub struct ExportRequest {
    /// Entries to export (ignored with `all`).
    pub ids: Vec<EntryId>,
    /// Every entry the profile writes.
    pub all: bool,
    pub format: Format,
    pub profile: Option<String>,
    /// Options; `set`, `meta`, `asset_dir`, `bib_name` and `base_url` are
    /// filled in here. `None` fields of [`ExportOverrides`] fall back to
    /// the project's `[export]` configuration.
    pub overrides: ExportOverrides,
    /// Output file (one entry) or directory (several); decides file names.
    pub out: Option<Utf8PathBuf>,
}

/// Options given on the command line or by a daemon client; unset ones
/// come from `[export]` in `helia.toml`, then the defaults.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportOverrides {
    pub max_depth: Option<u32>,
    pub math: Option<MathMode>,
    pub flavor: Option<Flavor>,
    pub citations: Option<CiteStyle>,
    pub front_matter: Option<bool>,
    pub fragment: Option<bool>,
    pub code: Option<CodeStyle>,
    pub bib: Option<BibStyle>,
    pub heading_shift: Option<u8>,
}

/// One printed document.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportedDoc {
    pub id: EntryId,
    /// File name relative to the output root.
    pub path: String,
    pub text: String,
}

/// The whole export, not yet written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExportResult {
    pub format: Format,
    pub docs: Vec<ExportedDoc>,
    /// Supporting files relative to the output root.
    pub files: BTreeMap<String, Vec<u8>>,
    /// `(file name, text)` of the generated bibliography.
    pub bib: Option<(String, String)>,
    pub diagnostics: Vec<(EntryId, Diagnostic)>,
}

impl ExportResult {
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|(_, d)| d.is_error())
    }
}

pub fn parse_math(s: &str) -> Option<MathMode> {
    match s {
        "typst" => Some(MathMode::Typst),
        "tex" | "latex" | "katex" => Some(MathMode::Tex),
        _ => None,
    }
}
pub fn parse_flavor(s: &str) -> Option<Flavor> {
    match s {
        "gfm" | "commonmark" => Some(Flavor::Gfm),
        "pandoc" => Some(Flavor::Pandoc),
        _ => None,
    }
}
pub fn parse_citations(s: &str) -> Option<CiteStyle> {
    match s {
        "pandoc" => Some(CiteStyle::Pandoc),
        "text" => Some(CiteStyle::Text),
        _ => None,
    }
}
pub fn parse_code(s: &str) -> Option<CodeStyle> {
    match s {
        "verbatim" => Some(CodeStyle::Verbatim),
        "listings" => Some(CodeStyle::Listings),
        "minted" => Some(CodeStyle::Minted),
        _ => None,
    }
}
pub fn parse_bib(s: &str) -> Option<BibStyle> {
    match s {
        "natbib" => Some(BibStyle::Natbib),
        "biblatex" => Some(BibStyle::Biblatex),
        "bibtex" => Some(BibStyle::Bibtex),
        _ => None,
    }
}

/// Options from overrides, then `[export]`, then defaults.
fn resolve_opts(f: &Project, req: &ExportRequest) -> ExportOpts {
    let cfg = &f.config().export;
    let o = &req.overrides;
    let flavor = o.flavor.or_else(|| cfg.markdown.flavor.as_deref().and_then(parse_flavor)).unwrap_or_default();
    let citations = o
        .citations
        .or_else(|| cfg.markdown.citations.as_deref().and_then(parse_citations))
        .unwrap_or(if flavor == Flavor::Pandoc { CiteStyle::Pandoc } else { CiteStyle::Text });
    let preamble = cfg.latex.preamble.as_ref().and_then(|p| std::fs::read_to_string(f.root().join(p)).ok());
    ExportOpts {
        max_depth: o.max_depth,
        base_url: f.config().project.base_url.clone(),
        math: o.math.or_else(|| cfg.markdown.math.as_deref().and_then(parse_math)).unwrap_or_default(),
        flavor,
        citations,
        front_matter: o.front_matter.or(cfg.markdown.front_matter).unwrap_or(true),
        fragment: o.fragment.unwrap_or(false),
        code: o.code.or_else(|| cfg.latex.code.as_deref().and_then(parse_code)).unwrap_or_default(),
        bib: o.bib.or_else(|| cfg.latex.bibliography.as_deref().and_then(parse_bib)).unwrap_or_default(),
        documentclass: cfg.latex.documentclass.clone().unwrap_or_else(|| "article".into()),
        preamble,
        heading_shift: o.heading_shift.unwrap_or(0),
        ..ExportOpts::default()
    }
}

fn meta_of(f: &mut Project, id: &EntryId) -> DocMeta {
    let Ok(v) = f.get(id, None) else { return DocMeta::default() };
    let m = v.get("meta").and_then(J::as_object).cloned().unwrap_or_default();
    let s = |k: &str| m.get(k).and_then(|x| x.as_str()).map(str::to_string).filter(|x| !x.is_empty());
    let list = |k: &str| -> Vec<String> {
        match m.get(k) {
            Some(J::Array(a)) => a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
            Some(J::String(x)) if !x.is_empty() => vec![x.clone()],
            _ => vec![],
        }
    };
    DocMeta {
        title: s("title"),
        authors: list("author"),
        date: s("date"),
        tags: list("tags"),
        kind: v.get("kind").and_then(J::as_str).map(str::to_string),
    }
}

/// Run an export (nothing is written; see [`write_result`]).
pub fn export(f: &mut Project, req: &ExportRequest) -> Result<ExportResult, Vec<Diagnostic>> {
    let ids: Vec<EntryId> = if req.all { f.profile_entries(req.profile.as_deref()) } else { req.ids.clone() };
    if ids.is_empty() {
        return Err(vec![Diagnostic::error(helia_core::codes::E_IMPORT, "nothing to export")]);
    }
    let multi = req.all || ids.len() > 1;
    let base = resolve_opts(f, req);
    let ext = req.format.ext();
    // File stem of the single output, from `--out` when given.
    let single_stem = req
        .out
        .as_ref()
        .filter(|_| !multi)
        .and_then(|p| p.file_stem().map(str::to_string))
        .unwrap_or_else(|| file_stem(&ids[0]));
    let set: Option<BTreeSet<EntryId>> = multi.then(|| ids.iter().cloned().collect());
    let metas: BTreeMap<EntryId, DocMeta> = ids.iter().map(|id| (id.clone(), meta_of(f, id))).collect();
    let format = req.format;
    let profile = req.profile.clone();
    let results = f.with_export_pages(&ids, profile.as_deref(), |project, id, page, ctx| {
        let mut opts = base.clone();
        opts.set = set.clone();
        opts.meta = metas.get(id).cloned().unwrap_or_default();
        if multi {
            opts.asset_dir = "assets".into();
            opts.bib_name = "references".into();
        } else {
            opts.asset_dir = format!("{single_stem}_files");
            opts.bib_name = single_stem.clone();
        }
        print_with_project(project, format, page, id, ctx, &opts)
    })?;
    let mut out = ExportResult { format, ..Default::default() };
    let mut cited: Vec<EntryId> = Vec::new();
    for (id, exported, elab_diags) in results {
        for d in elab_diags {
            out.diagnostics.push((id.clone(), d));
        }
        for d in exported.diagnostics {
            out.diagnostics.push((id.clone(), d));
        }
        for k in exported.cited {
            if !cited.contains(&k) {
                cited.push(k);
            }
        }
        for (p, b) in exported.files {
            out.files.entry(p).or_insert(b);
        }
        let path = if multi { format!("{}.{ext}", file_stem(&id)) } else { format!("{single_stem}.{ext}") };
        out.docs.push(ExportedDoc { id, path, text: exported.text });
    }
    if !cited.is_empty() {
        let sources: Vec<BibSource> = f
            .bibliography_files()
            .iter()
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .map(|t| bib::parse_bibtex(&t))
            .collect();
        let text = bib::build(&cited, &sources, |k| {
            f.get(k, None).ok().and_then(|v| v.get("meta").and_then(J::as_object).cloned())
        });
        let name = if multi { "references.bib".to_string() } else { format!("{single_stem}.bib") };
        out.bib = Some((name, text));
    }
    Ok(out)
}

/// Print with the project's store (asset bytes) and typst world (SVG→PDF).
fn print_with_project(
    f: &Project,
    format: Format,
    page: &Content,
    id: &EntryId,
    ctx: &dyn RenderCtx,
    opts: &ExportOpts,
) -> crate::Exported {
    let store = f.store();
    let asset_bytes = |h: &Hash| store.get(h);
    let world = f.runner().typst();
    let svg_to_pdf = |svg: &[u8]| -> Option<Vec<u8>> {
        let path = format!("helia-export/{}.svg", Hash::of(svg).to_hex());
        if !world.has_file(&path) {
            world.add_file(&path, svg.to_vec());
        }
        let src = format!("#set page(width: auto, height: auto, margin: 0pt)\n#image(\"{path}\")\n");
        let now: DateTime = "2000-01-01T00:00:00".parse().ok()?;
        world.compile_pdf(&src, now).ok()
    };
    let env = Env { asset_bytes: Some(&asset_bytes), svg_to_pdf: Some(&svg_to_pdf) };
    crate::print(format, page, id, ctx, opts, env)
}

/// Write an export under `dir` (documents, supporting files, `.bib`);
/// returns the written paths in order.
pub fn write_result(res: &ExportResult, dir: &Utf8Path) -> std::io::Result<Vec<Utf8PathBuf>> {
    let mut written = Vec::new();
    std::fs::create_dir_all(dir)?;
    for d in &res.docs {
        let p = dir.join(&d.path);
        write_if_changed(&p, d.text.as_bytes())?;
        written.push(p);
    }
    for (rel, bytes) in &res.files {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_if_changed(&p, bytes)?;
        written.push(p);
    }
    if let Some((name, text)) = &res.bib {
        let p = dir.join(name);
        write_if_changed(&p, text.as_bytes())?;
        written.push(p);
    }
    Ok(written)
}

fn write_if_changed(p: &Utf8Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(p).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    std::fs::write(p, bytes)
}
