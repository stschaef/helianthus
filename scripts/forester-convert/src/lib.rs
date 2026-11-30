//! Forester (`.tree`) to Helianthus (`.hel`) converter.
//!
//! SPDX-License-Identifier: GPL-3.0-or-later. Derived in part from Forester
//! (<https://git.sr.ht/~jonsterling/ocaml-forester>, (C) Jon Sterling and
//! contributors); see README.md.
//!
//! The pipeline for one tree:
//!
//! 1. [`syntax::parse`]: a port of Forester's lexer and grammar.
//! 2. [`eval::Evaluator`]: Forester's expansion and evaluation, restricted to
//!    what the converter needs. User macros (`\def`) from imported macro
//!    trees are expanded completely, math is evaluated in TeX mode and
//!    serialized to TeX, frontmatter is collected, `\subtree`s are nested
//!    documents.
//! 3. [`emit::Emitter`]: prints typst-subset `.hel` source. Math goes through
//!    [`math::tex_to_typst`]; formulas outside the translatable subset become
//!    `#katex("...")` calls, the entry is tagged `migrate-math`, and the site
//!    is recorded in the [`Report`].
//!
//! [`convert_forest`] runs this over a whole Forester forest, writes
//! `helia.toml`,
//! `entries/**.hel`, copies assets, writes `migration-report.md`, and checks
//! that every emitted file parses with `typst-syntax`.

pub mod emit;
pub mod eval;
pub mod ir;
pub mod math;
pub mod parity;
pub mod syntax;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

use camino::{Utf8Path, Utf8PathBuf};
use helia_core::{Diagnostic, EntryId, Span, codes};

/// Diagnostic code for a formula kept as LaTeX (the `katex` / `tex` fallback).
/// Not a helia diagnostic code: only the converter reports it.
pub const W_MIGRATE_MATH: &str = "W-MIGRATE-MATH";

pub use emit::FlaggedSite;
pub use math::{MacroTable, Unsupported, tex_to_typst};

/// Options for [`convert_forest`].
#[derive(Clone, Debug, Default)]
pub struct ConvertOpts {
    /// ID prefix written to `helia.toml` (detected from existing IDs if
    /// `None`).
    pub id_prefix: Option<String>,
    /// Trees whose top-level `\def`s are exported as typst functions.
    /// Auto-detected (every tree some other tree imports) if empty.
    pub macro_trees: Vec<String>,
    /// Directory names (relative to a trees root) whose trees are public.
    /// Defaults to `["public"]`.
    pub public_dirs: Vec<String>,
    /// Extra LaTeX macros expanded before math translation.
    pub tex_macros: Vec<(String, usize, String)>,
    /// Skip copying assets.
    pub skip_assets: bool,
}

/// A warning attached to a tree.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct TreeWarning {
    pub tree: String,
    pub line: Option<u32>,
    pub message: String,
}

/// A typst parse error in an emitted file (must be empty).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct EmitParseError {
    pub entry: String,
    pub message: String,
}

/// The outcome of a conversion.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Report {
    /// Trees converted.
    pub converted: usize,
    /// Entries written (trees plus split subtrees).
    pub entries_written: usize,
    pub subtrees_split: usize,
    pub math_translated: usize,
    pub flagged_math: Vec<FlaggedSite>,
    pub warnings: Vec<TreeWarning>,
    /// Trees Forester's grammar rejects; converted to a stub entry.
    pub tree_errors: Vec<TreeWarning>,
    /// typst parse errors in emitted files (the acceptance criterion is zero).
    pub parse_errors: Vec<EmitParseError>,
    pub macros_exported: usize,
    pub macros_skipped: Vec<String>,
    pub assets_copied: usize,
    pub id_prefix: String,
    pub macro_trees: Vec<String>,
}

impl Report {
    /// Diagnostics for the report: `W-MIGRATE-MATH` for every flagged math
    /// site (spanned on the fallback call in the emitted entry) and
    /// `E-SYNTAX` for trees Forester's grammar rejects and for emitted files
    /// that do not parse.
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        for f in &self.flagged_math {
            let mut d = Diagnostic::warning(
                W_MIGRATE_MATH,
                format!("math not translated to typst ({}); using the katex extern", f.reason),
            )
            .with_note(format!("{}.tree line {}: {}", f.tree, f.line, f.tex));
            if let Some((a, b)) = f.range {
                d = d.with_span(Span { entry: EntryId::new(&f.entry), range: a..b });
            }
            out.push(d);
        }
        for e in &self.tree_errors {
            out.push(Diagnostic::error(codes::E_SYNTAX, format!("{}: {}", e.tree, e.message)));
        }
        for e in &self.parse_errors {
            out.push(Diagnostic::error(codes::E_SYNTAX, format!("emitted {}.hel: {}", e.entry, e.message)));
        }
        out
    }

    /// Math sites seen (translated plus flagged).
    pub fn math_total(&self) -> usize {
        self.math_translated + self.flagged_math.len()
    }

    /// The report as Markdown (`migration-report.md`).
    pub fn to_markdown(&self) -> String {
        let mut s = String::new();
        let _ = writeln!(s, "# Forester migration report\n");
        let _ = writeln!(s, "| | |\n|---|---|");
        let _ = writeln!(s, "| Trees converted | {} |", self.converted);
        let _ = writeln!(s, "| Entries written | {} |", self.entries_written);
        let _ = writeln!(s, "| Subtrees split into entries | {} |", self.subtrees_split);
        let total = self.math_total();
        let pct = if total == 0 { 100.0 } else { 100.0 * self.math_translated as f64 / total as f64 };
        let _ = writeln!(s, "| Math sites translated to typst | {} of {} ({pct:.1}%) |", self.math_translated, total);
        let _ =
            writeln!(s, "| Math sites flagged (`katex` fallback, tag `migrate-math`) | {} |", self.flagged_math.len());
        let _ = writeln!(s, "| Macros exported as typst functions | {} |", self.macros_exported);
        let _ = writeln!(s, "| Macros not converted | {} |", self.macros_skipped.len());
        let _ = writeln!(s, "| Trees rejected by Forester's grammar | {} |", self.tree_errors.len());
        let _ = writeln!(s, "| typst parse errors in emitted files | {} |", self.parse_errors.len());
        let _ = writeln!(s, "| Assets copied | {} |", self.assets_copied);
        let _ = writeln!(s, "| ID prefix | `{}` |", self.id_prefix);
        let _ = writeln!(s, "| Macro trees | {} |", self.macro_trees.join(", "));
        if !self.parse_errors.is_empty() {
            let _ = writeln!(s, "\n## typst parse errors\n");
            for e in &self.parse_errors {
                let _ = writeln!(s, "- `{}`: {}", e.entry, e.message);
            }
        }
        if !self.tree_errors.is_empty() {
            let _ = writeln!(s, "\n## Trees Forester rejects\n");
            for e in &self.tree_errors {
                let _ = writeln!(s, "- `{}` line {}: {}", e.tree, e.line.unwrap_or(0), e.message);
            }
        }
        let _ = writeln!(s, "\n## Flagged math sites\n");
        if self.flagged_math.is_empty() {
            let _ = writeln!(s, "None.");
        } else {
            let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
            for f in &self.flagged_math {
                *reasons.entry(f.reason.as_str()).or_default() += 1;
            }
            let _ = writeln!(s, "By reason:\n");
            for (r, n) in &reasons {
                let _ = writeln!(s, "- {r}: {n}");
            }
            let _ = writeln!(s, "\n| Entry | Line | Reason | TeX |\n|---|---|---|---|");
            for f in &self.flagged_math {
                let tex: String = f.tex.chars().take(160).collect::<String>().replace('|', "\\|").replace('\n', " ");
                let _ = writeln!(s, "| `{}` | {} | {} | `{}` |", f.tree, f.line, f.reason, tex);
            }
        }
        if !self.macros_skipped.is_empty() {
            let _ = writeln!(s, "\n## Macros not converted to typst functions\n");
            let _ = writeln!(
                s,
                "Their uses are still converted, because the converter expands Forester macros at each use site.\n"
            );
            for m in &self.macros_skipped {
                let _ = writeln!(s, "- {m}");
            }
        }
        if !self.warnings.is_empty() {
            let _ = writeln!(s, "\n## Warnings\n");
            for w in &self.warnings {
                match w.line {
                    Some(l) => {
                        let _ = writeln!(s, "- `{}` line {l}: {}", w.tree, w.message);
                    }
                    None => {
                        let _ = writeln!(s, "- `{}`: {}", w.tree, w.message);
                    }
                }
            }
        }
        s
    }
}

/// Context for converting trees: the sources of importable trees, the LaTeX
/// macro table, known IDs.
pub struct ConvertCtx {
    evaluator: RefCell<eval::Evaluator>,
    pub macros: MacroTable,
    pub known_ids: HashSet<String>,
    /// Trees whose top-level `\def`s become typst functions.
    pub macro_trees: HashSet<String>,
    /// Trees that are public (visibility `public`).
    pub public: HashSet<String>,
    /// Source path (for header comments) per tree ID.
    pub paths: HashMap<String, String>,
}

impl ConvertCtx {
    /// A context whose `\import`s resolve against `sources` (ID to `.tree`
    /// source).
    pub fn new(sources: HashMap<String, String>) -> Self {
        let known_ids = sources.keys().cloned().collect();
        ConvertCtx {
            evaluator: RefCell::new(eval::Evaluator::new(Rc::new(sources))),
            macros: MacroTable::new(),
            known_ids,
            macro_trees: HashSet::new(),
            public: HashSet::new(),
            paths: HashMap::new(),
        }
    }
}

/// Everything produced for one tree.
pub struct TreeOutput {
    /// The root entry first, then split subtrees.
    pub entries: Vec<(EntryId, String)>,
    pub stats: emit::EmitStats,
    pub warnings: Vec<eval::EvalWarning>,
}

/// Convert one tree into one or more entries (`\subtree`s are split).
pub fn convert_tree(id: &str, src: &str, ctx: &ConvertCtx) -> Result<Vec<(EntryId, String)>, Diagnostic> {
    convert_tree_full(id, src, ctx).map(|o| o.entries)
}

/// [`convert_tree`] with statistics and warnings.
pub fn convert_tree_full(id: &str, src: &str, ctx: &ConvertCtx) -> Result<TreeOutput, Diagnostic> {
    let nodes = syntax::parse(src).map_err(|e| {
        Diagnostic::error(codes::E_SYNTAX, format!("{id}.tree: {e}")).with_note("Forester syntax error")
    })?;
    let mut ev = ctx.evaluator.borrow_mut();
    let evaluated = ev.eval_tree(id, &nodes);
    let is_macro_tree = ctx.macro_trees.contains(id);
    let mut macro_defs = Vec::new();
    let warnings = evaluated.warnings;
    if is_macro_tree {
        for d in &evaluated.defs {
            // Warnings from macro bodies evaluated out of context are noise.
            let (mut body, _) = ev.eval_symbolic(id, &d.closure, false);
            // A body of bare TeX (no `#{..}`) is a math fragment meant for use
            // inside math: translate it as math.
            let texy = (body.iter().any(|c| matches!(c, ir::C::Unresolved(_)))
                || ir::plain_text(&body).trim_start().starts_with(['^', '_']))
                && body.iter().all(|c| {
                    matches!(
                        c,
                        ir::C::Text(_) | ir::C::Unresolved(_) | ir::C::TexCs(_) | ir::C::Param(_) | ir::C::Math { .. }
                    )
                });
            if texy {
                let (b, _) = ev.eval_symbolic(id, &d.closure, true);
                body = vec![ir::C::Math { display: false, body: b, line: 0 }];
            }
            macro_defs.push(emit::MacroDef { name: d.path.join("/"), params: d.closure.params.clone(), body });
        }
    }
    drop(ev);
    let opts = emit::EmitOpts {
        macros: &ctx.macros,
        known_ids: &ctx.known_ids,
        public: ctx.public.contains(id),
        source_path: ctx.paths.get(id).cloned(),
    };
    let mut em = emit::Emitter::new(&opts, id);
    em.emit_root(&evaluated.doc, &macro_defs);
    let entries = em.entries.into_iter().map(|(i, s)| (EntryId::new(i), s)).collect();
    Ok(TreeOutput { entries, stats: em.stats, warnings })
}

/// Syntax errors of a typst source (empty when it parses).
pub fn typst_parse_errors(src: &str) -> Vec<String> {
    let root = typst_syntax::parse(src);
    let (errors, _) = root.errors_and_warnings();
    errors.into_iter().map(|e| e.message.to_string()).collect()
}

/// A tree found in a Forester forest.
#[derive(Clone, Debug)]
pub struct TreeFile {
    pub id: String,
    /// Path relative to the forest root, e.g. `trees/public/foo.tree`.
    pub path: Utf8PathBuf,
    /// Directory relative to its trees root, e.g. `public`.
    pub dir: Utf8PathBuf,
}

fn io_err(what: &str, p: &Utf8Path, e: std::io::Error) -> Diagnostic {
    Diagnostic::error(codes::E_IO, format!("{what} {p}: {e}"))
}

/// The `[forest]` section of a Forester `forest.toml`.
#[derive(Clone, Debug, Default)]
pub struct ForesterConfig {
    pub trees: Vec<String>,
    pub assets: Vec<String>,
    pub url: Option<String>,
    pub home: Option<String>,
}

/// Read `forest.toml` of a Forester forest (defaults when missing).
pub fn read_forester_config(src: &Utf8Path) -> ForesterConfig {
    let mut cfg = ForesterConfig { trees: vec!["trees".into()], assets: vec!["assets".into()], ..Default::default() };
    let Ok(text) = std::fs::read_to_string(src.join("forest.toml")) else { return cfg };
    let Ok(v) = text.parse::<toml::Table>() else { return cfg };
    if let Some(f) = v.get("forest").and_then(|f| f.as_table()) {
        let strs = |k: &str| -> Option<Vec<String>> {
            f.get(k)?.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
        };
        if let Some(t) = strs("trees") {
            cfg.trees = t;
        }
        if let Some(a) = strs("assets") {
            cfg.assets = a;
        }
        cfg.url = f.get("url").and_then(|u| u.as_str()).map(String::from);
        cfg.home = f.get("home").and_then(|u| u.as_str()).map(String::from);
    }
    cfg
}

fn valid_tree_id(stem: &str) -> bool {
    !stem.is_empty() && !stem.starts_with(['#', '.']) && !stem.contains(['#', ' ', '/'])
}

/// Find every `.tree` file under the configured trees roots.
pub fn scan_trees(src: &Utf8Path, cfg: &ForesterConfig) -> Result<(Vec<TreeFile>, Vec<TreeWarning>), Diagnostic> {
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    let mut seen: HashMap<String, Utf8PathBuf> = HashMap::new();
    for root in &cfg.trees {
        let root_path = src.join(root);
        if !root_path.is_dir() {
            continue;
        }
        let mut stack = vec![root_path.clone()];
        let mut files = Vec::new();
        while let Some(dir) = stack.pop() {
            let rd = std::fs::read_dir(&dir).map_err(|e| io_err("reading", &dir, e))?;
            for ent in rd {
                let ent = ent.map_err(|e| io_err("reading", &dir, e))?;
                let Ok(p) = Utf8PathBuf::from_path_buf(ent.path()) else { continue };
                let name = p.file_name().unwrap_or_default();
                if name.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension() == Some("tree") {
                    files.push(p);
                }
            }
        }
        files.sort();
        for p in files {
            let stem = p.file_stem().unwrap_or_default().to_string();
            let rel = p.strip_prefix(src).unwrap_or(&p).to_path_buf();
            if !valid_tree_id(&stem) {
                warnings.push(TreeWarning {
                    tree: rel.to_string(),
                    line: None,
                    message: "skipped: not a tree ID".into(),
                });
                continue;
            }
            if let Some(prev) = seen.get(&stem) {
                warnings.push(TreeWarning {
                    tree: stem.clone(),
                    line: None,
                    message: format!("duplicate ID: {rel} ignored (already {prev})"),
                });
                continue;
            }
            seen.insert(stem.clone(), rel.clone());
            let dir =
                p.parent().and_then(|d| d.strip_prefix(&root_path).ok()).map(|d| d.to_path_buf()).unwrap_or_default();
            out.push(TreeFile { id: stem, path: rel, dir });
        }
    }
    Ok((out, warnings))
}

/// The most common `prefix` among IDs of the form `prefix-XXXX`.
pub fn detect_id_prefix<'a>(ids: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for id in ids {
        if let Some((p, rest)) = id.split_once('-')
            && !p.is_empty()
            && p.chars().all(|c| c.is_ascii_lowercase())
            && rest.len() == 4
            && rest.chars().all(|c| c.is_ascii_digit() || c.is_ascii_uppercase())
        {
            *counts.entry(p.to_string()).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(p, _)| p)
}

/// Tree IDs referenced by `\import`/`\export` in a source (cheap scan).
fn imports_of(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for kw in ["\\import{", "\\export{"] {
        let mut rest = src;
        while let Some(i) = rest.find(kw) {
            rest = &rest[i + kw.len()..];
            if let Some(j) = rest.find('}') {
                out.push(rest[..j].trim().to_string());
            }
        }
    }
    out
}

fn copy_dir(from: &Utf8Path, to: &Utf8Path) -> Result<usize, Diagnostic> {
    let mut n = 0;
    std::fs::create_dir_all(to).map_err(|e| io_err("creating", to, e))?;
    let rd = std::fs::read_dir(from).map_err(|e| io_err("reading", from, e))?;
    for ent in rd {
        let ent = ent.map_err(|e| io_err("reading", from, e))?;
        let Ok(p) = Utf8PathBuf::from_path_buf(ent.path()) else { continue };
        let name = p.file_name().unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        let target = to.join(name);
        if p.is_dir() {
            n += copy_dir(&p, &target)?;
        } else {
            std::fs::copy(&p, &target).map_err(|e| io_err("copying", &p, e))?;
            n += 1;
        }
    }
    Ok(n)
}

fn helia_toml(id_prefix: &str, cfg: &ForesterConfig, flagged: bool) -> String {
    let mut s = String::new();
    s.push_str("# Generated by `forester-convert`.\n\n[project]\n");
    s.push_str("entries = [\"entries\"]\nassets = [\"assets\"]\n");
    if let Some(u) = &cfg.url {
        let _ = writeln!(s, "base-url = {}", emit::str_lit(u));
    }
    let _ = writeln!(s, "id-prefix = {}", emit::str_lit(id_prefix));
    s.push_str("# Trees under public/ are marked `visibility: \"public\"`; trees tagged\n");
    s.push_str("# private or draft keep that visibility; everything else defaults to private.\n");
    s.push_str("default-visibility = \"private\"\n\n");
    s.push_str("[profiles.public]\nvisibilities = [\"public\"]\noutput = \"output/public\"\n");
    s.push_str("# Converted entries use helia.html for Forester's raw HTML (images, tables).\n");
    s.push_str("allow-html = true\n\n");
    s.push_str("[profiles.private]\nvisibilities = [\"public\", \"draft\", \"private\"]\noutput = \"output/private\"\nallow-html = true\n\n");
    s.push_str("[build]\ndefault-profile = \"private\"\n");
    if flagged {
        s.push_str("\n# Some math uses the katex extern (entries tagged migrate-math); its output\n");
        s.push_str("# needs KaTeX's stylesheet, e.g. theme/katex.min.css, listed here.\n[theme]\ncss = []\n");
    }
    s
}

/// Convert a Forester forest at `src` into a Helianthus project at `dst`.
///
/// Writes `dst/helia.toml`, `dst/entries/**/<id>.hel`, `dst/assets/**`, and
/// `dst/migration-report.md`. `dst/entries` and `dst/assets` are replaced;
/// other files under `dst` are left alone.
pub fn convert_forest(src: &Utf8Path, dst: &Utf8Path, opts: &ConvertOpts) -> Result<Report, Diagnostic> {
    let cfg = read_forester_config(src);
    let (trees, scan_warnings) = scan_trees(src, &cfg)?;
    let mut report = Report { warnings: scan_warnings, ..Report::default() };
    let mut sources = HashMap::new();
    for t in &trees {
        let p = src.join(&t.path);
        let text = std::fs::read_to_string(&p).map_err(|e| io_err("reading", &p, e))?;
        sources.insert(t.id.clone(), text);
    }
    let macro_trees: HashSet<String> = if opts.macro_trees.is_empty() {
        sources.values().flat_map(|s| imports_of(s)).filter(|i| sources.contains_key(i)).collect()
    } else {
        opts.macro_trees.iter().cloned().collect()
    };
    let public_dirs: Vec<String> =
        if opts.public_dirs.is_empty() { vec!["public".into()] } else { opts.public_dirs.clone() };
    let id_prefix = opts
        .id_prefix
        .clone()
        .or_else(|| detect_id_prefix(trees.iter().map(|t| t.id.as_str())))
        .unwrap_or_else(|| "helia".into());
    report.id_prefix = id_prefix.clone();
    let mut mt: Vec<String> = macro_trees.iter().cloned().collect();
    mt.sort();
    report.macro_trees = mt;

    let mut ctx = ConvertCtx::new(sources.clone());
    ctx.macro_trees = macro_trees;
    for (name, n, body) in &opts.tex_macros {
        ctx.macros.define(name, *n, body);
    }
    for t in &trees {
        ctx.paths.insert(t.id.clone(), t.path.to_string());
        if t.dir.components().any(|c| public_dirs.iter().any(|d| d == c.as_str())) {
            ctx.public.insert(t.id.clone());
        }
    }

    let entries_dir = dst.join("entries");
    if entries_dir.exists() {
        std::fs::remove_dir_all(&entries_dir).map_err(|e| io_err("removing", &entries_dir, e))?;
    }
    std::fs::create_dir_all(&entries_dir).map_err(|e| io_err("creating", &entries_dir, e))?;

    let mut written: HashSet<String> = HashSet::new();
    for t in &trees {
        let src_text = &sources[&t.id];
        let out_dir = entries_dir.join(&t.dir);
        std::fs::create_dir_all(&out_dir).map_err(|e| io_err("creating", &out_dir, e))?;
        let entries = match convert_tree_full(&t.id, src_text, &ctx) {
            Ok(o) => {
                report.subtrees_split += o.stats.subtrees_split;
                report.math_translated += o.stats.math_translated;
                report.flagged_math.extend(o.stats.flagged);
                report.macros_exported += o.stats.macros_exported;
                report.macros_skipped.extend(o.stats.macros_skipped);
                for w in o.stats.warnings {
                    report.warnings.push(TreeWarning { tree: t.id.clone(), line: None, message: w });
                }
                for w in o.warnings {
                    report.warnings.push(TreeWarning { tree: w.tree, line: Some(w.line), message: w.message });
                }
                o.entries
            }
            Err(d) => {
                let line =
                    d.message.split("line ").nth(1).and_then(|s| s.split(':').next()).and_then(|s| s.parse().ok());
                report.tree_errors.push(TreeWarning { tree: t.id.clone(), line, message: d.message.clone() });
                vec![(EntryId::new(&t.id), error_stub(&t.id, &t.path, src_text, &d.message))]
            }
        };
        report.converted += 1;
        for (id, text) in entries {
            if !written.insert(id.to_string()) {
                report.warnings.push(TreeWarning {
                    tree: t.id.clone(),
                    line: None,
                    message: format!("entry `{id}` produced twice (duplicate subtree address); later copy dropped"),
                });
                continue;
            }
            for e in typst_parse_errors(&text) {
                report.parse_errors.push(EmitParseError { entry: id.to_string(), message: e });
            }
            let p = out_dir.join(format!("{id}.hel"));
            std::fs::write(&p, text).map_err(|e| io_err("writing", &p, e))?;
            report.entries_written += 1;
        }
    }

    if !opts.skip_assets {
        let assets_dir = dst.join("assets");
        if assets_dir.exists() {
            std::fs::remove_dir_all(&assets_dir).map_err(|e| io_err("removing", &assets_dir, e))?;
        }
        for a in &cfg.assets {
            let from = src.join(a);
            if from.is_dir() {
                report.assets_copied += copy_dir(&from, &assets_dir)?;
            }
        }
    }

    let toml_path = dst.join("helia.toml");
    std::fs::write(&toml_path, helia_toml(&id_prefix, &cfg, !report.flagged_math.is_empty()))
        .map_err(|e| io_err("writing", &toml_path, e))?;
    let md = dst.join("migration-report.md");
    std::fs::write(&md, report.to_markdown()).map_err(|e| io_err("writing", &md, e))?;
    Ok(report)
}

/// An entry for a tree Forester's grammar rejects: the original source in a
/// raw block, tagged `migrate-error`.
fn error_stub(id: &str, path: &Utf8Path, src: &str, msg: &str) -> String {
    format!(
        "// Converted from Forester: {path}\n// The converter could not parse this tree: {}\n#helia.meta(title: [{}], tags: (\"migrate-error\",))\n\n{}\n",
        msg.replace('\n', " "),
        emit::escape_markup(id),
        emit::raw_block("", src)
    )
}
