//! Backend-independent document preparation shared by the Markdown and
//! LaTeX printers: expansion, footnotes, the label index, environments,
//! entry-link resolution and supporting files.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use helia_core::expand::{ExpandOpts, collect_footnotes, expand, transcluded_ids};
use helia_core::{AssetRecord, Attrs, Block, Content, Diagnostic, EntryId, Hash, Inline, RenderCtx};

use crate::{Env, ExportOpts, codes};

/// What a label is attached to.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LabelTarget {
    Heading(Vec<Inline>),
    Figure,
    Table,
    Equation,
    Other,
}

/// An expanded, footnote-collected document.
pub(crate) struct Doc {
    pub root: EntryId,
    pub blocks: Vec<Block>,
    pub footnotes: BTreeMap<u32, Content>,
    /// Entries whose content is part of the document.
    pub present: BTreeSet<EntryId>,
    pub labels: HashMap<(EntryId, String), LabelTarget>,
    /// The root's kind, from its header group (`kind` attribute).
    pub root_kind: Option<String>,
    pub diags: Vec<Diagnostic>,
}

impl Doc {
    pub fn new(page: &Content, id: &EntryId, ctx: &dyn RenderCtx, opts: &ExportOpts) -> Doc {
        let (mut expanded, diags) = expand(page, id, ctx, &ExpandOpts { max_depth: opts.max_depth });
        let defs = collect_footnotes(&mut expanded);
        let mut footnotes = BTreeMap::new();
        for d in defs {
            if let Block::FootnoteDef { number, body } = d {
                footnotes.insert(number, body);
            }
        }
        let mut present = transcluded_ids(&expanded);
        present.insert(id.clone());
        let blocks = expanded.into_blocks();
        let mut labels = HashMap::new();
        index_labels(&blocks, id, &mut labels);
        let root_kind = blocks.iter().find_map(|b| match b {
            Block::Group { role, attrs, .. } if role.as_str() == "header" => attr(attrs, "kind"),
            _ => None,
        });
        Doc { root: id.clone(), blocks, footnotes, present, labels, root_kind, diags }
    }
}

fn index_labels(blocks: &[Block], scope: &EntryId, out: &mut HashMap<(EntryId, String), LabelTarget>) {
    for b in blocks {
        index_block(b, scope, out);
    }
}

fn index_block(b: &Block, scope: &EntryId, out: &mut HashMap<(EntryId, String), LabelTarget>) {
    match b {
        Block::Labelled { label, body } => {
            let t = match &**body {
                Block::Heading { body, .. } => LabelTarget::Heading(body.clone()),
                Block::Figure { kind: Some(k), .. } if k.as_str() == "table" => LabelTarget::Table,
                Block::Figure { .. } | Block::Image { .. } => LabelTarget::Figure,
                Block::Math { .. } => LabelTarget::Equation,
                _ => LabelTarget::Other,
            };
            out.insert((scope.clone(), label.as_str().to_string()), t);
            index_block(body, scope, out);
        }
        Block::Transcluded { id, body, .. } => index_labels(&body.clone().into_blocks(), id, out),
        other => {
            let mut b = other.clone();
            for c in helia_core::content::block_children(&mut b) {
                index_labels(&c.clone().into_blocks(), scope, out);
            }
        }
    }
}

pub(crate) fn attr(attrs: &Attrs, k: &str) -> Option<String> {
    attrs.iter().find(|(a, _)| a.as_str() == k).map(|(_, v)| v.clone()).filter(|v| !v.is_empty())
}

pub(crate) fn plain(v: &[Inline]) -> String {
    let mut s = String::new();
    helia_core::content::inlines_text(v, &mut s);
    s
}

// ---------------------------------------------------------------- environments

/// A theorem-like environment (`env` group, or the root of such a kind).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EnvInfo {
    /// LaTeX environment name (`theorem`, `proof`, `remark*`).
    pub name: String,
    /// Display label (`Theorem`).
    pub label: String,
    pub numbered: bool,
}

impl EnvInfo {
    pub fn is_proof(&self) -> bool {
        self.name == "proof"
    }
    /// amsthm style: `plain` for statements, `definition` for the rest.
    pub fn style(&self) -> &'static str {
        let base = self.name.trim_end_matches('*');
        if matches!(
            base,
            "theorem"
                | "lemma"
                | "proposition"
                | "corollary"
                | "conjecture"
                | "claim"
                | "fact"
                | "axiom"
                | "observation"
        ) {
            "plain"
        } else if matches!(base, "remark" | "note" | "notation") {
            "remark"
        } else {
            "definition"
        }
    }
}

/// Kinds printed as environments when they are the exported entry itself.
pub(crate) const THEOREM_KINDS: &[&str] = &[
    "definition",
    "theorem",
    "lemma",
    "proposition",
    "corollary",
    "conjecture",
    "example",
    "remark",
    "proof",
    "exercise",
    "claim",
    "fact",
    "notation",
    "axiom",
    "construction",
    "observation",
    "question",
];

pub(crate) fn env_info(label: &str, kind: Option<&str>, numbered: bool) -> EnvInfo {
    let label = if label.is_empty() { capitalize(kind.unwrap_or("note")) } else { label.to_string() };
    let base: String = label.to_lowercase().chars().filter(|c| c.is_ascii_alphabetic()).collect();
    let base = if base.is_empty() { "env".to_string() } else { base };
    if base == "proof" || kind == Some("proof") {
        return EnvInfo { name: "proof".into(), label, numbered: false };
    }
    let name = if numbered { base } else { format!("{base}*") };
    EnvInfo { name, label, numbered }
}

pub(crate) fn env_of_group(attrs: &Attrs) -> EnvInfo {
    let kind = attr(attrs, "kind");
    let label = attr(attrs, "label").unwrap_or_default();
    let numbered = attr(attrs, "numbered").is_none_or(|v| v != "false");
    env_info(&label, kind.as_deref(), numbered)
}

/// A transcluded body that is a single `env` group: its environment and
/// inner content.
pub(crate) fn transcluded_env(body: &Content) -> Option<(EnvInfo, Content)> {
    let blocks = body.clone().into_blocks();
    match blocks.as_slice() {
        [Block::Group { role, attrs, body }] if role.as_str() == "env" => Some((env_of_group(attrs), body.clone())),
        _ => None,
    }
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect::<String>().replace('-', " "),
        None => String::new(),
    }
}

// ---------------------------------------------------------------- links

/// Where an entry link points.
pub(crate) enum LinkTarget {
    /// Inside this document: the entry (label `None`) or one of its labels.
    Internal(EntryId, Option<String>),
    /// Another file of the exported set: relative path (with `#anchor`).
    Relative(String),
    Url(String),
    None,
}

pub(crate) fn abs_url(ctx: &dyn RenderCtx, opts: &ExportOpts, id: &EntryId) -> Option<String> {
    let rel = ctx.entry_url(id)?;
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return Some(rel);
    }
    let base = opts.base_url.as_deref()?;
    Some(format!("{}/{}", base.trim_end_matches('/'), rel.trim_start_matches('/')))
}

pub(crate) fn resolve_link(
    doc: &Doc,
    ctx: &dyn RenderCtx,
    opts: &ExportOpts,
    ext: &str,
    id: &EntryId,
    label: Option<&str>,
    anchor: impl Fn(&EntryId, Option<&str>) -> String,
) -> LinkTarget {
    if doc.present.contains(id) {
        return LinkTarget::Internal(id.clone(), label.map(str::to_string));
    }
    if opts.set.as_ref().is_some_and(|s| s.contains(id)) {
        let mut p = format!("{}.{ext}", file_stem(id));
        if label.is_some() {
            p.push('#');
            p.push_str(&anchor(id, label));
        }
        return LinkTarget::Relative(p);
    }
    match abs_url(ctx, opts, id) {
        Some(u) => LinkTarget::Url(match label {
            Some(l) => format!("{u}#{l}"),
            None => u,
        }),
        None => LinkTarget::None,
    }
}

/// File name (without extension) of an entry in a multi-file export.
pub fn file_stem(id: &EntryId) -> String {
    id.as_str().replace('/', "_")
}

/// An identifier safe in HTML ids, pandoc attributes and LaTeX labels.
pub(crate) fn sanitize_id(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':') { c } else { '-' }).collect()
}

// ---------------------------------------------------------------- files

/// Supporting files written next to the output.
pub(crate) struct Files<'a> {
    pub dir: String,
    pub env: Env<'a>,
    pub map: BTreeMap<String, Vec<u8>>,
    by_hash: HashMap<(Hash, String), String>,
}

impl<'a> Files<'a> {
    pub fn new(dir: &str, env: Env<'a>) -> Self {
        Files { dir: dir.trim_end_matches('/').to_string(), env, map: BTreeMap::new(), by_hash: HashMap::new() }
    }

    /// Store `bytes` under a name derived from `hint` (a file name);
    /// returns the relative path. Equal bytes share one file.
    pub fn add(&mut self, hint: &str, bytes: Vec<u8>) -> String {
        let hash = Hash::of(&bytes);
        let (stem, ext) = match hint.rsplit_once('.') {
            Some((s, e)) => (s, e.to_ascii_lowercase()),
            None => (hint, "bin".to_string()),
        };
        if let Some(p) = self.by_hash.get(&(hash, ext.clone())) {
            return p.clone();
        }
        let stem: String = stem
            .rsplit('/')
            .next()
            .unwrap_or(stem)
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c } else { '-' })
            .collect();
        let stem = if stem.is_empty() { "file".to_string() } else { stem };
        let mut name = format!("{stem}.{ext}");
        let prefix = if self.dir.is_empty() { String::new() } else { format!("{}/", self.dir) };
        if self.map.contains_key(&format!("{prefix}{name}")) {
            name = format!("{stem}-{}.{ext}", &hash.to_hex()[..8]);
        }
        let path = format!("{prefix}{name}");
        self.map.insert(path.clone(), bytes);
        self.by_hash.insert((hash, ext), path.clone());
        path
    }

    /// A store asset's file, if its bytes are available.
    pub fn asset(&mut self, a: &AssetRecord) -> Option<String> {
        let bytes = self.env.asset_bytes.and_then(|f| f(&a.hash))?;
        Some(self.add(&a.name, bytes))
    }
}

pub(crate) fn is_image(mime: &str, ext: &str) -> bool {
    matches!(mime, "image/svg+xml" | "image/png" | "image/jpeg" | "image/gif" | "image/webp")
        || matches!(ext.to_ascii_lowercase().as_str(), "svg" | "png" | "jpg" | "jpeg" | "gif" | "webp")
}

pub(crate) fn warn(diags: &mut Vec<Diagnostic>, msg: String) {
    let d = Diagnostic::warning(codes::W_EXPORT_FALLBACK, msg);
    if !diags.contains(&d) {
        diags.push(d);
    }
}

pub(crate) fn warn_math(diags: &mut Vec<Diagnostic>, src: &str, why: &str) {
    let d = Diagnostic::warning(codes::W_EXPORT_MATH, format!("math kept as typst ({why}): {}", src.trim()));
    if !diags.contains(&d) {
        diags.push(d);
    }
}

/// Source of an in-process typst island (`typst-math`, `typst`).
pub(crate) fn island_src(req: &helia_core::ExternRequest) -> Option<(String, String)> {
    if let helia_core::RunSpec::InProcess(kind) = &req.spec.run {
        let src = req.arg("src").and_then(|v| match v {
            helia_core::Value::Str(s) => Some(s.to_string()),
            helia_core::Value::Content(c) => Some(c.plain_text()),
            _ => None,
        })?;
        return Some((kind.to_string(), src));
    }
    None
}

/// Longest run of `c` in `s`.
pub(crate) fn longest_run(s: &str, c: char) -> usize {
    let mut best = 0;
    let mut cur = 0;
    for ch in s.chars() {
        if ch == c {
            cur += 1;
            best = best.max(cur);
        } else {
            cur = 0;
        }
    }
    best
}
