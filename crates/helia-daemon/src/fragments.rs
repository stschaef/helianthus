//! Inline fragment previews for editors (`render.fragments`,
//! `render.math`, `helia render-fragments`): the helia counterpart of org-mode's
//! LaTeX fragment preview.
//!
//! Pipeline, built for per-keystroke use:
//!
//! 1. **Locate** fragments from the typst-syntax tree only. Each editor
//!    buffer has a [`Session`] holding a [`typst_syntax::Source`]; edits
//!    (`edits: [{start, end, text}]`, byte ranges) go through
//!    `Source::edit`, which reparses only the changed subtree, and full
//!    texts through `Source::replace` (prefix/suffix diff, then the same
//!    incremental reparse). Equations (`$..$`, `$ .. $`) come straight from
//!    the tree; nothing is elaborated for them.
//! 2. **Islands** (extern calls: typst fragments, LaTeX/TikZ, ...) need
//!    evaluation: their requests come from the entry's second-pass content
//!    (`Project::entry_islands`, memoized by the build graph), computed on
//!    full requests and reused across incremental ones. Each request is
//!    located at the smallest markup-level call expression (`#f(..)`, from
//!    the `#`) whose text contains one of its string arguments.
//! 3. **Render** through a content-addressed fragment cache: every
//!    fragment has a hash `blake3(kind, source or extern key, color,
//!    background, scale, size)`; a bounded LRU maps it to the finished
//!    editor SVG. Misses are typeset in parallel (rayon) through the
//!    extern runner, whose store keeps typst results across sessions (and
//!    is shared with builds: a formula already built needs no typst at
//!    all). Command externs are only read from the store unless `run`.
//! 4. **Answer** incrementally: after `edits` the response is a splice
//!    (`[index, delete_count]` + the new fragments) against the list the
//!    client last applied, fragments the client already has (`have`:
//!    hashes) carry no SVG, and in `stream` mode only fragments in the
//!    `priority` byte range are typeset before answering; the rest arrive
//!    as `render.fragments.progress` notifications, dropped when a newer
//!    request for the buffer supersedes them.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use helia_build::Project;
use helia_core::{EntryId, ExternRequest, ExternResult, Hash, RunSpec, Value as HeliaValue};
use rayon::prelude::*;
use serde::Serialize;
use serde_json::{Map, Value, json};
use typst_syntax::ast::AstNode;
use typst_syntax::{Source, SyntaxKind, SyntaxNode, ast};

use crate::protocol::{RpcError, codes};

/// Notification carrying SVGs rendered after the response (stream mode).
pub const PROGRESS: &str = "render.fragments.progress";

/// Entries kept in the fragment cache before the least recently used are
/// evicted.
pub const CACHE_CAPACITY: usize = 8192;
/// Buffer sessions kept (least recently used evicted).
pub const MAX_SESSIONS: usize = 64;
/// Fragments per progress notification.
const STREAM_BATCH: usize = 24;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ------------------------------------------------------------------ kinds

/// What a fragment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FragKind {
    /// Inline math `$x$`.
    Math,
    /// Display math `$ x $`.
    Display,
    /// An in-process typst fragment island.
    Typst,
    /// A command extern island (LaTeX, TikZ, Graphviz, ...).
    Extern,
}

impl FragKind {
    pub fn name(self) -> &'static str {
        match self {
            FragKind::Math => "math",
            FragKind::Display => "display",
            FragKind::Typst => "typst",
            FragKind::Extern => "extern",
        }
    }

    fn parse(s: &str) -> Option<Vec<FragKind>> {
        Some(match s {
            "math" => vec![FragKind::Math],
            "display" => vec![FragKind::Display],
            "typst" => vec![FragKind::Typst],
            "extern" => vec![FragKind::Extern],
            "equations" => vec![FragKind::Math, FragKind::Display],
            "islands" => vec![FragKind::Typst, FragKind::Extern],
            "all" => vec![FragKind::Math, FragKind::Display, FragKind::Typst, FragKind::Extern],
            _ => return None,
        })
    }
}

// ------------------------------------------------------------------ options

/// How SVGs are prepared for the editor.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderOpts {
    /// Substituted for `currentColor` (`#rrggbb` or a color name).
    pub color: Option<String>,
    /// Painted behind the fragment (none: transparent).
    pub background: Option<String>,
    /// Multiplier applied on top of `size`.
    pub scale: f64,
    /// Pixels per em (the editor's font size); typst renders at 10pt = 1em.
    pub size: f64,
}

impl Default for RenderOpts {
    fn default() -> Self {
        RenderOpts { color: None, background: None, scale: 1.0, size: 16.0 }
    }
}

impl RenderOpts {
    fn key(&self) -> String {
        format!(
            "{}|{}|{:.4}|{:.3}",
            self.color.as_deref().unwrap_or(""),
            self.background.as_deref().unwrap_or(""),
            self.scale,
            self.size
        )
    }

    fn px_per_em(&self) -> f64 {
        self.size * self.scale
    }

    /// Parse `color`, `background`, `scale`, `size` from request params.
    pub fn from_params(m: &Map<String, Value>) -> Result<RenderOpts, RpcError> {
        let mut o = RenderOpts {
            color: color_param(m, "color")?,
            background: color_param(m, "background")?,
            ..RenderOpts::default()
        };
        if let Some(s) = num_param(m, "scale")? {
            if !(s > 0.0 && s <= 20.0) {
                return Err(RpcError::invalid_params("`scale` must be in (0, 20]"));
            }
            o.scale = s;
        }
        if let Some(s) = num_param(m, "size")? {
            if !(1.0..=512.0).contains(&s) {
                return Err(RpcError::invalid_params("`size` must be in [1, 512] (pixels per em)"));
            }
            o.size = s;
        }
        Ok(o)
    }
}

fn present<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    match m.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::Object(o)) if o.is_empty() => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(v),
    }
}

/// Is `s` safe to put in an SVG attribute as a color?
pub fn valid_color(s: &str) -> bool {
    let hex = |h: &str| matches!(h.len(), 3 | 4 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit());
    match s.strip_prefix('#') {
        Some(h) => hex(h),
        None => !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_alphabetic()),
    }
}

fn color_param(m: &Map<String, Value>, k: &str) -> Result<Option<String>, RpcError> {
    match present(m, k) {
        None => Ok(None),
        Some(Value::String(s)) if valid_color(s) => Ok(Some(s.clone())),
        Some(_) => Err(RpcError::invalid_params(format!("`{k}` must be a color: #rgb, #rrggbb or a name"))),
    }
}

fn num_param(m: &Map<String, Value>, k: &str) -> Result<Option<f64>, RpcError> {
    match present(m, k) {
        None => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| RpcError::invalid_params(format!("`{k}` must be a number"))),
    }
}

fn bool_param(m: &Map<String, Value>, k: &str) -> Result<bool, RpcError> {
    match present(m, k) {
        None => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(RpcError::invalid_params(format!("`{k}` must be a boolean"))),
    }
}

fn int_param(m: &Map<String, Value>, k: &str) -> Result<Option<i64>, RpcError> {
    match present(m, k) {
        None => Ok(None),
        Some(v) => v.as_i64().map(Some).ok_or_else(|| RpcError::invalid_params(format!("`{k}` must be an integer"))),
    }
}

fn range_param(m: &Map<String, Value>, k: &str) -> Result<Option<Range<usize>>, RpcError> {
    let bad = || RpcError::invalid_params(format!("`{k}` must be [start, end] (byte offsets)"));
    match present(m, k) {
        None => Ok(None),
        Some(Value::Array(a)) if a.len() == 2 => {
            let s = a[0].as_u64().ok_or_else(bad)? as usize;
            let e = a[1].as_u64().ok_or_else(bad)? as usize;
            if s > e { Err(bad()) } else { Ok(Some(s..e)) }
        }
        Some(_) => Err(bad()),
    }
}

// ------------------------------------------------------------------ requests

/// One text edit: replace the bytes `start..end` (of the text as left by
/// the previous edit) with `text`.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// Decoded `render.fragments` parameters.
#[derive(Clone, Debug, Default)]
pub struct FragmentsRequest {
    /// Entry (for islands, and for the text when neither `text` nor `edits`).
    pub id: Option<EntryId>,
    /// Session key (default: the id; else an anonymous session).
    pub buffer: Option<String>,
    /// The full buffer text.
    pub text: Option<String>,
    /// Incremental edits against the session's text at version `base`.
    pub edits: Option<Vec<Edit>>,
    /// The version the edits apply to (must be the session's version).
    pub base: Option<i64>,
    /// The version of this text (default: the session's version + 1).
    pub version: Option<i64>,
    /// The version of the fragment list the client shows (splices are
    /// relative to it; on mismatch the full list is sent).
    pub list: Option<i64>,
    /// Kinds to return (default: all).
    pub kinds: Option<Vec<FragKind>>,
    pub opts: RenderOpts,
    /// Run command externs that have no cached result (slow).
    pub run: bool,
    /// Hashes the client already has: their SVGs are not sent.
    pub have: HashSet<String>,
    /// Only fragments intersecting this byte range (no splice; the session's
    /// list is left alone).
    pub range: Option<Range<usize>>,
    /// Typeset fragments in this byte range first (stream mode: only these
    /// before answering).
    pub priority: Option<Range<usize>>,
    /// Defer fragments outside `priority` to progress notifications.
    pub stream: bool,
    /// Push the session text into the project as the entry's overlay first
    /// (so islands reflect the unsaved buffer).
    pub sync: bool,
}

impl FragmentsRequest {
    /// Decode request params (named). `id` may also be `{text}` (unsaved
    /// text without an entry).
    pub fn from_params(m: &Map<String, Value>) -> Result<FragmentsRequest, RpcError> {
        let mut r = FragmentsRequest::default();
        match present(m, "id") {
            None => {}
            Some(Value::String(s)) => r.id = Some(EntryId::new(s)),
            Some(Value::Object(o)) => match o.get("text") {
                Some(Value::String(t)) => r.text = Some(t.clone()),
                _ => return Err(RpcError::invalid_params("`id` must be an entry ID or {text}")),
            },
            Some(_) => return Err(RpcError::invalid_params("`id` must be an entry ID or {text}")),
        }
        match m.get("text") {
            None | Some(Value::Null) => {}
            Some(Value::String(t)) => r.text = Some(t.clone()),
            Some(Value::Object(o)) if o.is_empty() => {}
            Some(_) => return Err(RpcError::invalid_params("`text` must be a string")),
        }
        r.buffer = match present(m, "buffer") {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err(RpcError::invalid_params("`buffer` must be a string")),
        };
        if let Some(v) = present(m, "edits") {
            let Value::Array(a) = v else { return Err(RpcError::invalid_params("`edits` must be an array")) };
            let mut edits = Vec::with_capacity(a.len());
            for e in a {
                let bad = || RpcError::invalid_params("each edit must be {start, end, text}");
                let o = e.as_object().ok_or_else(bad)?;
                let start = o.get("start").and_then(Value::as_u64).ok_or_else(bad)? as usize;
                let end = o.get("end").and_then(Value::as_u64).ok_or_else(bad)? as usize;
                let text = match o.get("text") {
                    Some(Value::String(s)) => s.clone(),
                    None | Some(Value::Null) => String::new(),
                    Some(Value::Object(x)) if x.is_empty() => String::new(),
                    _ => return Err(bad()),
                };
                if start > end {
                    return Err(bad());
                }
                edits.push(Edit { start, end, text });
            }
            r.edits = Some(edits);
        }
        if r.text.is_some() && r.edits.is_some() {
            return Err(RpcError::invalid_params("give either `text` or `edits`, not both"));
        }
        r.base = int_param(m, "base")?;
        r.version = int_param(m, "version")?;
        r.list = int_param(m, "list")?;
        r.kinds = match present(m, "kinds") {
            None => None,
            Some(v) => {
                let names: Vec<&str> = match v {
                    Value::String(s) => vec![s.as_str()],
                    Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
                    _ => return Err(RpcError::invalid_params("`kinds` must be an array of kind names")),
                };
                let mut ks = Vec::new();
                for n in names {
                    ks.extend(FragKind::parse(n).ok_or_else(|| {
                        RpcError::invalid_params(format!(
                            "unknown fragment kind `{n}` (math, display, typst, extern, equations, islands, all)"
                        ))
                    })?);
                }
                Some(ks)
            }
        };
        r.opts = RenderOpts::from_params(m)?;
        r.run = bool_param(m, "run")?;
        r.stream = bool_param(m, "stream")?;
        r.sync = bool_param(m, "sync")?;
        if let Some(Value::Array(a)) = present(m, "have") {
            r.have = a.iter().filter_map(Value::as_str).map(str::to_string).collect();
        } else if present(m, "have").is_some() {
            return Err(RpcError::invalid_params("`have` must be an array of hashes"));
        }
        r.range = range_param(m, "range")?;
        r.priority = range_param(m, "priority")?;
        Ok(r)
    }

    fn wants(&self, k: FragKind) -> bool {
        self.kinds.as_ref().is_none_or(|ks| ks.contains(&k))
    }

    fn wants_islands(&self) -> bool {
        self.wants(FragKind::Typst) || self.wants(FragKind::Extern)
    }
}

// ------------------------------------------------------------------ scanning

/// An equation found in the syntax tree.
#[derive(Clone, Debug, PartialEq)]
pub struct EquationLoc {
    /// Byte range including the `$` delimiters.
    pub range: Range<usize>,
    /// The math source (between the delimiters, verbatim).
    pub src: Arc<str>,
    pub block: bool,
}

/// What the syntax tree says about previewable places.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scan {
    pub equations: Vec<EquationLoc>,
    /// Markup-level embedded code expressions (`#f(..)`, from the `#`).
    pub calls: Vec<Range<usize>>,
    /// String and raw literals (where island arguments are looked for).
    pub literals: Vec<Range<usize>>,
}

/// Collect equations and markup-level call expressions.
pub fn scan(root: &SyntaxNode) -> Scan {
    let mut s = Scan::default();
    walk(root, 0, &mut s);
    s
}

fn walk(node: &SyntaxNode, off: usize, out: &mut Scan) {
    let markup = node.kind() == SyntaxKind::Markup;
    let mut o = off;
    let mut hash_at: Option<usize> = None;
    for child in node.children() {
        let len = child.len();
        let kind = child.kind();
        if matches!(kind, SyntaxKind::Str | SyntaxKind::Raw) {
            out.literals.push(o..o + len);
        }
        if kind == SyntaxKind::Equation {
            if let Some(eq) = ast::Equation::from_untyped(child) {
                let dollars = child.children().filter(|c| c.kind() == SyntaxKind::Dollar).count();
                let closed = dollars == 2 && child.children().last().map(|c| c.kind()) == Some(SyntaxKind::Dollar);
                if closed {
                    let src: Arc<str> = Arc::from(eq.body().to_untyped().full_text().as_str());
                    out.equations.push(EquationLoc { range: o..o + len, src, block: eq.block() });
                }
            }
        } else if markup && kind == SyntaxKind::Hash {
            hash_at = Some(o);
            o += len;
            continue;
        } else {
            if let Some(h) = hash_at
                && matches!(
                    kind,
                    SyntaxKind::FuncCall
                        | SyntaxKind::CodeBlock
                        | SyntaxKind::ContentBlock
                        | SyntaxKind::Conditional
                        | SyntaxKind::ForLoop
                        | SyntaxKind::FieldAccess
                        | SyntaxKind::Ident
                )
            {
                out.calls.push(h..o + len);
            }
            if len > 0 && child.children().len() > 0 {
                walk(child, o, out);
            }
        }
        hash_at = None;
        o += len;
    }
}

/// Assign each island request to a call expression: the smallest unused
/// markup-level call containing, inside a string or raw literal, one of
/// the request's string arguments (the full string, or else its first
/// non-blank line). Returns `(range, index into islands)` in source order.
pub fn locate_islands(text: &str, scan: &Scan, islands: &[ExternRequest]) -> Vec<(Range<usize>, usize)> {
    let calls = &scan.calls;
    let in_literal = |p: usize, n: usize| scan.literals.iter().any(|l| l.start <= p && p + n <= l.end);
    let mut used: HashSet<usize> = HashSet::new();
    let mut out = Vec::new();
    for (ii, req) in islands.iter().enumerate() {
        let mut best: Option<usize> = None;
        let consider = |pos: usize, n: usize, used: &HashSet<usize>, best: &mut Option<usize>| {
            for (ci, c) in calls.iter().enumerate() {
                if used.contains(&ci) || c.start > pos || pos + n > c.end {
                    continue;
                }
                if best.is_none_or(|b| calls[b].len() > c.len()) {
                    *best = Some(ci);
                }
            }
        };
        for (_, v) in &req.args {
            let HeliaValue::Str(s) = v else { continue };
            let full = s.trim_end_matches('\n');
            // The full string, else (raw blocks are dedented) its first line.
            let mut needles: Vec<&str> = vec![];
            if !full.trim().is_empty() {
                needles.push(full);
            }
            needles.extend(full.lines().map(str::trim).find(|l| l.len() >= 3 && *l != full));
            for needle in needles {
                for (pos, _) in text.match_indices(needle).filter(|(p, _)| in_literal(*p, needle.len())) {
                    consider(pos, needle.len(), &used, &mut best);
                }
            }
        }
        if let Some(ci) = best {
            used.insert(ci);
            out.push((calls[ci].clone(), ii));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

// ------------------------------------------------------------------ rendering

/// A located fragment, before rendering.
#[derive(Clone, Debug)]
pub struct Located {
    pub range: Range<usize>,
    pub kind: FragKind,
    pub hash: Hash,
    pub what: What,
}

/// What to render.
#[derive(Clone, Debug)]
pub enum What {
    Math { src: Arc<str>, block: bool },
    Island(Arc<ExternRequest>),
}

impl Located {
    fn name(&self) -> Option<&str> {
        match &self.what {
            What::Island(r) => Some(r.spec.name.as_str()),
            What::Math { .. } => None,
        }
    }
}

/// Hash of a math fragment under `opts`.
pub fn math_hash(src: &str, block: bool, opts: &RenderOpts) -> Hash {
    let k = opts.key();
    Hash::of_parts([b"fx-preview-math-1".as_slice(), &[block as u8], src.as_bytes(), b"\0", k.as_bytes()])
}

fn island_hash(req: &ExternRequest, opts: &RenderOpts) -> Hash {
    let k = opts.key();
    Hash::of_parts([b"fx-preview-island-1".as_slice(), req.key.as_bytes().as_slice(), k.as_bytes()])
}

/// A rendered fragment, ready for the editor.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rendered {
    /// The SVG (width/height in pixels, colors substituted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub svg: Option<Arc<str>>,
    /// Pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    /// Pixels from the bottom of the image up to the text baseline (inline
    /// math; absent for blocks, which editors center).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A command extern without a cached result (and `run` not given).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

/// One item of `render.fragments`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FragmentItem {
    /// Byte range in the source (including `$` / from the call's `#`).
    pub start: usize,
    pub end: usize,
    pub kind: FragKind,
    /// Content hash (stable across positions; the client-side cache key).
    pub hash: String,
    /// Extern name, for islands.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub rendered: Rendered,
    /// The client has this hash (`have`): no SVG sent.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
    /// Rendered later, in a `render.fragments.progress` notification.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
}

/// Rewrite an SVG for an editor: root `width`/`height` in pixels, the
/// baseline extracted from typst's `vertical-align`, `currentColor`
/// replaced, an optional background. Returns `(svg, width, height,
/// baseline)` in pixels.
pub fn editor_svg(raw: &str, opts: &RenderOpts) -> (String, Option<f64>, Option<f64>, Option<f64>) {
    let mut s = match &opts.color {
        Some(c) => raw.replace("currentColor", c),
        None => raw.to_string(),
    };
    let Some(start) = s.find("<svg") else { return (s, None, None, None) };
    let Some(end_rel) = s[start..].find('>') else { return (s, None, None, None) };
    let end = start + end_rel;
    let head = s[start + 4..end].to_string();
    let self_closing = head.trim_end().ends_with('/');
    let attrs = parse_attrs(head.trim_end().trim_end_matches('/'));
    let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.as_str());
    let px = opts.px_per_em();
    let to_px = |v: &str| -> Option<f64> {
        let v = v.trim();
        let (num, unit) = v.split_at(v.find(|c: char| c.is_ascii_alphabetic() || c == '%').unwrap_or(v.len()));
        let n: f64 = num.trim().parse().ok()?;
        Some(match unit {
            "em" => n * px,
            // Command externs (LaTeX) render at 10pt, like typst: 10pt = 1em.
            "pt" => n / 10.0 * px,
            "px" | "" => n * opts.scale,
            "ex" => n * 0.5 * px,
            _ => return None,
        })
    };
    let viewbox = get("viewBox").map(|vb| {
        vb.split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse::<f64>().ok())
            .collect::<Vec<_>>()
    });
    let mut w = get("width").and_then(to_px);
    let mut h = get("height").and_then(to_px);
    if let Some(vb) = &viewbox
        && vb.len() == 4
    {
        if w.is_none() {
            w = Some(vb[2] * opts.scale);
        }
        if h.is_none() {
            h = Some(vb[3] * opts.scale);
        }
    }
    let baseline = get("style").and_then(|st| {
        let v = st.split(';').find_map(|d| d.trim().strip_prefix("vertical-align:"))?.trim();
        let depth = v.strip_prefix('-').unwrap_or(v);
        to_px(depth).map(|d| if v.starts_with('-') { d } else { -d })
    });
    let round = |x: f64| (x * 100.0).round() / 100.0;
    let mut new_head = String::from("<svg");
    for (k, v) in &attrs {
        if matches!(k.as_str(), "width" | "height" | "style") {
            continue;
        }
        new_head.push_str(&format!(" {k}=\"{v}\""));
    }
    if let Some(w) = w {
        new_head.push_str(&format!(" width=\"{}\"", round(w)));
    }
    if let Some(h) = h {
        new_head.push_str(&format!(" height=\"{}\"", round(h)));
    }
    if self_closing {
        new_head.push('/');
    }
    new_head.push('>');
    if let (Some(bg), false) = (&opts.background, self_closing) {
        let (x, y) = match &viewbox {
            Some(vb) if vb.len() == 4 => (vb[0], vb[1]),
            _ => (0.0, 0.0),
        };
        new_head.push_str(&format!("<rect x=\"{x}\" y=\"{y}\" width=\"100%\" height=\"100%\" fill=\"{bg}\"/>"));
    }
    s.replace_range(start..end + 1, &new_head);
    (s, w.map(round), h.map(round), baseline.map(round))
}

fn parse_attrs(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s.trim();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(q) = after.chars().next().filter(|q| *q == '"' || *q == '\'') else { break };
        let Some(close) = after[1..].find(q) else { break };
        out.push((key, after[1..1 + close].to_string()));
        rest = after[close + 2..].trim_start();
    }
    out
}

fn failure_text(d: &helia_core::Diagnostic) -> String {
    let mut s = d.message.clone();
    for n in &d.notes {
        s.push('\n');
        s.push_str(n);
    }
    s
}

fn finish(r: Result<ExternResult, String>, opts: &RenderOpts) -> Rendered {
    match r {
        Ok(ExternResult::Svg(svg)) => {
            let (svg, width, height, baseline) = editor_svg(&svg, opts);
            Rendered { svg: Some(svg.into()), width, height, baseline, error: None, pending: false }
        }
        Ok(other) => {
            let what = match other {
                ExternResult::Html(_) => "html",
                ExternResult::Text(_) => "text",
                ExternResult::Json(_) => "json",
                ExternResult::Png(_) => "png",
                ExternResult::Asset(_) => "asset",
                ExternResult::Svg(_) => "svg",
            };
            Rendered { error: Some(format!("not previewable: the extern returned {what}")), ..Default::default() }
        }
        Err(msg) => Rendered { error: Some(msg), ..Default::default() },
    }
}

/// Typeset one fragment (no fragment cache; the runner's store still
/// applies).
pub fn render_located(runner: &helia_extern::ExternRunner, what: &What, opts: &RenderOpts, run: bool) -> Rendered {
    match what {
        What::Math { src, block } => {
            let req = ExternRequest::typst_math(src, *block);
            finish(runner.run(&req).map_err(|d| failure_text(&d)), opts)
        }
        What::Island(req) => match &req.spec.run {
            RunSpec::InProcess(_) => finish(runner.run(req).map_err(|d| failure_text(&d)), opts),
            RunSpec::Command { .. } if run => finish(runner.run(req).map_err(|d| failure_text(&d)), opts),
            RunSpec::Command { .. } => match runner.cached(req) {
                Some(r) => finish(Ok(r), opts),
                None => Rendered { pending: true, ..Default::default() },
            },
        },
    }
}

// ------------------------------------------------------------------ cache

/// Counters of the fragment engine.
#[derive(Debug, Default)]
pub struct EngineStats {
    pub requests: AtomicU64,
    pub hits: AtomicU64,
    pub misses: AtomicU64,
    pub typeset_us: AtomicU64,
}

/// Bounded LRU of rendered fragments by hash.
pub struct FragmentCache {
    map: Mutex<HashMap<Hash, (Arc<Rendered>, u64)>>,
    tick: AtomicU64,
    cap: usize,
}

impl FragmentCache {
    pub fn new(cap: usize) -> Self {
        FragmentCache { map: Mutex::new(HashMap::new()), tick: AtomicU64::new(0), cap: cap.max(16) }
    }

    pub fn get(&self, h: &Hash) -> Option<Arc<Rendered>> {
        let t = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut m = lock(&self.map);
        let e = m.get_mut(h)?;
        e.1 = t;
        Some(e.0.clone())
    }

    pub fn insert(&self, h: Hash, r: Arc<Rendered>) {
        let t = self.tick.fetch_add(1, Ordering::Relaxed);
        let mut m = lock(&self.map);
        m.insert(h, (r, t));
        if m.len() > self.cap {
            // Drop the oldest quarter.
            let mut ticks: Vec<u64> = m.values().map(|(_, t)| *t).collect();
            ticks.sort_unstable();
            let cut = ticks[ticks.len() / 4];
            m.retain(|_, (_, t)| *t > cut);
        }
    }

    pub fn len(&self) -> usize {
        lock(&self.map).len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn clear(&self) {
        lock(&self.map).clear();
    }
}

// ------------------------------------------------------------------ sessions

/// The state of one editor buffer.
pub struct Session {
    source: Source,
    /// Version of `source` (the client's buffer version).
    version: i64,
    /// Version of `frags` (the list last sent in full or as a splice).
    list_version: i64,
    frags: Vec<Located>,
    /// Island requests of the entry and the opts key they were hashed with.
    islands: Option<Arc<Vec<ExternRequest>>>,
    last_used: Instant,
    /// Bumped by every full request: background renders of older ones stop.
    generation: Arc<AtomicU64>,
}

/// Notification sink for stream mode: `(method, params)`; returns `false`
/// when the connection is gone.
pub type Notify = Arc<dyn Fn(&str, Value) -> bool + Send + Sync>;

/// Sets an entry's in-memory source.
pub type SyncFn<'a> = &'a dyn Fn(&mut Project, &EntryId, &str);

/// Hooks into the host (the daemon or the CLI).
#[derive(Default)]
pub struct Hooks<'a> {
    /// Set the entry's in-memory source (`sync: true`).
    pub sync: Option<SyncFn<'a>>,
    /// Stream-mode notifications.
    pub notify: Option<Notify>,
}

/// The fragment engine: sessions plus the fragment cache.
pub struct Engine {
    pub cache: Arc<FragmentCache>,
    sessions: Mutex<HashMap<String, Session>>,
    pub stats: Arc<EngineStats>,
    /// The project's extern runner, so that a request does not wait for a
    /// build holding the project lock (refreshed whenever the lock is free).
    runner: Mutex<Option<helia_extern::ExternRunner>>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new(CACHE_CAPACITY)
    }
}

/// Map `r` through an edit; `None` if the edit touches its inside.
fn map_range(r: &Range<usize>, e: &Edit) -> Option<Range<usize>> {
    let delta = e.text.len() as i64 - (e.end - e.start) as i64;
    if e.end <= r.start {
        Some((r.start as i64 + delta) as usize..(r.end as i64 + delta) as usize)
    } else if e.start >= r.end {
        Some(r.clone())
    } else {
        None
    }
}

impl Engine {
    pub fn new(cap: usize) -> Self {
        Engine {
            cache: Arc::new(FragmentCache::new(cap)),
            sessions: Mutex::new(HashMap::new()),
            stats: Arc::default(),
            runner: Mutex::new(None),
        }
    }

    /// The extern runner: fresh from the project when its lock is free, else
    /// the last one seen (a build may hold the lock for seconds).
    pub fn runner(&self, project: &Mutex<Project>) -> helia_extern::ExternRunner {
        let fresh = match project.try_lock() {
            Ok(f) => Some(f.runner().clone()),
            Err(std::sync::TryLockError::Poisoned(p)) => Some(p.into_inner().runner().clone()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        };
        let mut cached = lock(&self.runner);
        match fresh {
            Some(r) => {
                *cached = Some(r.clone());
                r
            }
            None => match cached.clone() {
                Some(r) => r,
                None => {
                    drop(cached);
                    let r = lock(project).runner().clone();
                    *lock(&self.runner) = Some(r.clone());
                    r
                }
            },
        }
    }

    /// Number of live buffer sessions.
    pub fn session_count(&self) -> usize {
        lock(&self.sessions).len()
    }

    /// Forget a buffer session.
    pub fn close(&self, key: &str) -> bool {
        lock(&self.sessions).remove(key).is_some()
    }

    /// `render.math`: one formula.
    pub fn render_math(&self, runner: &helia_extern::ExternRunner, src: &str, block: bool, opts: &RenderOpts) -> Value {
        let hash = math_hash(src, block, opts);
        let r = match self.cache.get(&hash) {
            Some(r) => {
                self.stats.hits.fetch_add(1, Ordering::Relaxed);
                r
            }
            None => {
                self.stats.misses.fetch_add(1, Ordering::Relaxed);
                let t = Instant::now();
                let r = Arc::new(render_located(runner, &What::Math { src: src.into(), block }, opts, false));
                self.stats.typeset_us.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
                self.cache.insert(hash, r.clone());
                r
            }
        };
        let mut v = serde_json::to_value(&*r).unwrap_or_default();
        v["kind"] = json!(if block { "display" } else { "math" });
        v["hash"] = json!(hash.to_hex()[..32]);
        v
    }

    /// `render.fragments`.
    pub fn render_fragments(
        &self,
        project: &Mutex<Project>,
        req: FragmentsRequest,
        hooks: Hooks<'_>,
    ) -> Result<Value, RpcError> {
        let t0 = Instant::now();
        self.stats.requests.fetch_add(1, Ordering::Relaxed);
        let key = req.buffer.clone().or_else(|| req.id.as_ref().map(|i| i.to_string())).unwrap_or_default();
        let opts = req.opts.clone();

        // 1. The text: edits, full text, or the entry's current source.
        let disk_text: Option<Arc<str>> = if req.text.is_none() && req.edits.is_none() {
            let id = req
                .id
                .as_ref()
                .ok_or_else(|| RpcError::invalid_params("`render.fragments` needs `id`, `text` or `edits`"))?;
            let f = lock(project);
            Some(f.source(id).ok_or_else(|| RpcError::not_found(id.as_str()))?)
        } else {
            None
        };
        let mut sessions = lock(&self.sessions);
        let incremental = req.edits.is_some();
        if req.edits.is_some() {
            let ok = sessions.get(&key).is_some_and(|s| req.base.is_none_or(|b| b == s.version));
            if !ok {
                let version = sessions.get(&key).map(|s| s.version);
                return Ok(json!({ "buffer": key, "version": version, "resync": true, "fragments": [] }));
            }
        }
        if !sessions.contains_key(&key)
            && sessions.len() >= MAX_SESSIONS
            && let Some(old) = sessions.iter().min_by_key(|(_, s)| s.last_used).map(|(k, _)| k.clone())
        {
            sessions.remove(&old);
        }
        let sess = sessions.entry(key.clone()).or_insert_with(|| Session {
            source: Source::detached(String::new()),
            version: 0,
            list_version: -1,
            frags: vec![],
            islands: None,
            last_used: Instant::now(),
            generation: Arc::new(AtomicU64::new(0)),
        });
        sess.last_used = Instant::now();
        // A full request re-lists (and re-defers) everything: streams of
        // earlier requests stop. Incremental and range requests leave them
        // running, since their deferred fragments are listed nowhere else.
        let generation = if req.edits.is_none() && req.range.is_none() {
            sess.generation.fetch_add(1, Ordering::SeqCst) + 1
        } else {
            sess.generation.load(Ordering::SeqCst)
        };
        let mut applied: Vec<Edit> = vec![];
        if let Some(edits) = &req.edits {
            let mut bad = false;
            for e in edits {
                let t = sess.source.text();
                if e.end > t.len() || !t.is_char_boundary(e.start) || !t.is_char_boundary(e.end) {
                    bad = true;
                    break;
                }
                sess.source.edit(e.start..e.end, &e.text);
                applied.push(e.clone());
            }
            if bad {
                // The client's text is not ours (or became unknown midway
                // through the batch): start over with a full text.
                sessions.remove(&key);
                return Ok(json!({ "buffer": key, "version": null, "resync": true, "fragments": [] }));
            }
        } else {
            let new = req.text.as_deref().or(disk_text.as_deref()).unwrap_or("");
            if sess.source.text() != new {
                sess.source.replace(new);
            }
        }
        sess.version = req.version.unwrap_or(sess.version + 1);
        let version = sess.version;

        // 2. Equations from the syntax tree.
        let sc = scan(sess.source.root());
        let text_len = sess.source.text().len();
        let mut located: Vec<Located> = Vec::new();
        for eq in &sc.equations {
            let kind = if eq.block { FragKind::Display } else { FragKind::Math };
            if !req.wants(kind) {
                continue;
            }
            located.push(Located {
                range: eq.range.clone(),
                kind,
                hash: math_hash(&eq.src, eq.block, &opts),
                what: What::Math { src: eq.src.clone(), block: eq.block },
            });
        }

        let parse_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let t_islands = Instant::now();
        // 3. Islands (elaboration, memoized; recomputed on full requests).
        if req.wants_islands()
            && let Some(id) = &req.id
        {
            if !incremental || sess.islands.is_none() {
                let mut f = lock(project);
                if req.sync
                    && let Some(sync) = hooks.sync
                    && f.source(id).is_some_and(|s| *s != *sess.source.text())
                {
                    sync(&mut f, id, sess.source.text());
                }
                sess.islands = f.entry_islands(id).ok().map(Arc::new);
            }
            if let Some(islands) = sess.islands.clone() {
                for (range, i) in locate_islands(sess.source.text(), &sc, &islands) {
                    let r = &islands[i];
                    let kind = match &r.spec.run {
                        RunSpec::InProcess(n) if n.as_str() == "typst-math" => continue,
                        RunSpec::InProcess(_) => FragKind::Typst,
                        RunSpec::Command { .. } => FragKind::Extern,
                    };
                    if !req.wants(kind) {
                        continue;
                    }
                    // A call containing an equation replaces it.
                    located.retain(|l| !(l.range.start >= range.start && l.range.end <= range.end));
                    located.push(Located {
                        range,
                        kind,
                        hash: island_hash(r, &opts),
                        what: What::Island(Arc::new(r.clone())),
                    });
                }
            }
        }
        let islands_ms = t_islands.elapsed().as_secs_f64() * 1000.0;
        located.sort_by_key(|l| (l.range.start, l.range.end));

        // 4. What to send: a range, a splice, or the full list.
        let mut splice: Option<(usize, usize)> = None;
        let send: Vec<Located> = if let Some(r) = &req.range {
            located.iter().filter(|l| l.range.start <= r.end && l.range.end >= r.start).cloned().collect()
        } else {
            let can_splice = incremental && req.list.is_some_and(|l| l == sess.list_version);
            let out = if can_splice {
                let mapped: Vec<Option<Range<usize>>> = sess
                    .frags
                    .iter()
                    .map(|l| applied.iter().try_fold(l.range.clone(), |r, e| map_range(&r, e)))
                    .collect();
                let same = |o: usize, n: usize| {
                    mapped[o].as_ref() == Some(&located[n].range) && sess.frags[o].hash == located[n].hash
                };
                let (ol, nl) = (sess.frags.len(), located.len());
                let mut p = 0;
                while p < ol && p < nl && same(p, p) {
                    p += 1;
                }
                let mut s = 0;
                while s < ol - p && s < nl - p && same(ol - 1 - s, nl - 1 - s) {
                    s += 1;
                }
                splice = Some((p, ol - p - s));
                located[p..nl - s].to_vec()
            } else {
                located.clone()
            };
            sess.frags = located.clone();
            sess.list_version = version;
            out
        };
        let total = located.len();
        let session_gen = sess.generation.clone();
        drop(sessions);

        // 5. Render: cache hits, then misses (priority first; the rest
        //    deferred in stream mode).
        let runner = self.runner(project);
        let mut items: Vec<FragmentItem> = Vec::with_capacity(send.len());
        let mut misses: Vec<(usize, Located)> = vec![];
        let (mut hits, mut cached) = (0usize, 0usize);
        for (i, l) in send.iter().enumerate() {
            let hex = l.hash.to_hex()[..32].to_string();
            let mut item = FragmentItem {
                start: l.range.start,
                end: l.range.end,
                kind: l.kind,
                hash: hex.clone(),
                name: l.name().map(str::to_string),
                rendered: Rendered::default(),
                cached: false,
                deferred: false,
            };
            if req.have.contains(&hex) {
                item.cached = true;
                cached += 1;
            } else if let Some(r) = self.cache.get(&l.hash) {
                item.rendered = (*r).clone();
                hits += 1;
            } else {
                misses.push((i, l.clone()));
            }
            items.push(item);
        }
        self.stats.hits.fetch_add((hits + cached) as u64, Ordering::Relaxed);
        self.stats.misses.fetch_add(misses.len() as u64, Ordering::Relaxed);
        let in_priority =
            |l: &Located| req.priority.as_ref().is_some_and(|p| l.range.start <= p.end && l.range.end >= p.start);
        let stream = req.stream && hooks.notify.is_some();
        let (now, later): (Vec<_>, Vec<_>) = misses.into_iter().partition(|(_, l)| !stream || in_priority(l));
        let t_render = Instant::now();
        let rendered = self.render_many(&runner, now.iter().map(|(_, l)| l), &opts, req.run);
        for ((i, _), r) in now.iter().zip(rendered) {
            items[*i].rendered = (*r).clone();
        }
        let render_ms = t_render.elapsed().as_secs_f64() * 1000.0;
        let deferred = later.len();
        for (i, _) in &later {
            items[*i].deferred = true;
        }
        if !later.is_empty()
            && let Some(notify) = hooks.notify.clone()
        {
            let cache = self.cache.clone();
            let stats = self.stats.clone();
            let run = req.run;
            let buffer = key.clone();
            let mut todo: Vec<Located> = later.into_iter().map(|(_, l)| l).collect();
            let mut seen = HashSet::new();
            todo.retain(|l| seen.insert(l.hash));
            std::thread::Builder::new()
                .name("helia-preview".into())
                .spawn(move || {
                    for chunk in todo.chunks(STREAM_BATCH) {
                        if session_gen.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        let rs = render_many_with(&cache, &stats, &runner, chunk.iter(), &opts, run);
                        let items: Vec<Value> = chunk
                            .iter()
                            .zip(rs)
                            .map(|(l, r)| {
                                let mut v = serde_json::to_value(&*r).unwrap_or_default();
                                v["hash"] = json!(l.hash.to_hex()[..32]);
                                v
                            })
                            .collect();
                        let params = json!({ "buffer": buffer, "version": version, "items": items, "done": false });
                        if !notify(PROGRESS, params) {
                            return;
                        }
                    }
                    let _ =
                        notify(PROGRESS, json!({ "buffer": buffer, "version": version, "items": [], "done": true }));
                })
                .map_err(|e| RpcError::new(codes::INTERNAL_ERROR, e.to_string()))?;
        }
        let mut out = json!({
            "buffer": key,
            "version": version,
            "total": total,
            "length": text_len,
            "fragments": items,
            "stats": {
                "hits": hits, "cached": cached, "rendered": now.len(), "deferred": deferred,
                "parse_ms": (parse_ms * 1000.0).round() / 1000.0,
                "islands_ms": (islands_ms * 1000.0).round() / 1000.0,
                "render_ms": (render_ms * 1000.0).round() / 1000.0,
                "ms": ((t0.elapsed().as_secs_f64() * 1000.0) * 1000.0).round() / 1000.0,
            },
        });
        if let Some((p, d)) = splice {
            out["splice"] = json!([p, d]);
        }
        if req.range.is_some() {
            out["range"] = json!([req.range.as_ref().map(|r| r.start), req.range.as_ref().map(|r| r.end)]);
        }
        Ok(out)
    }

    fn render_many<'a>(
        &self,
        runner: &helia_extern::ExternRunner,
        ls: impl Iterator<Item = &'a Located>,
        opts: &RenderOpts,
        run: bool,
    ) -> Vec<Arc<Rendered>> {
        render_many_with(&self.cache, &self.stats, runner, ls, opts, run)
    }
}

/// Typeset fragments in parallel (deduplicated by hash), filling the cache.
fn render_many_with<'a>(
    cache: &FragmentCache,
    stats: &EngineStats,
    runner: &helia_extern::ExternRunner,
    ls: impl Iterator<Item = &'a Located>,
    opts: &RenderOpts,
    run: bool,
) -> Vec<Arc<Rendered>> {
    let ls: Vec<&Located> = ls.collect();
    if ls.is_empty() {
        return vec![];
    }
    let mut uniq: Vec<&Located> = vec![];
    let mut seen = HashSet::new();
    for l in &ls {
        if seen.insert(l.hash) {
            uniq.push(l);
        }
    }
    let t = Instant::now();
    let done: HashMap<Hash, Arc<Rendered>> = uniq
        .par_iter()
        .map(|l| {
            let r = match cache.get(&l.hash) {
                Some(r) => r,
                None => {
                    let r = Arc::new(render_located(runner, &l.what, opts, run));
                    // Pending externs may be cached later: do not memoize.
                    if !r.pending {
                        cache.insert(l.hash, r.clone());
                    }
                    r
                }
            };
            (l.hash, r)
        })
        .collect();
    stats.typeset_us.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    ls.iter().map(|l| done[&l.hash].clone()).collect()
}

/// One-shot fragments of a file (the CLI): no session reuse, no streaming.
pub fn fragments_once(
    project: Project,
    id: Option<EntryId>,
    text: String,
    mut req: FragmentsRequest,
) -> Result<Value, RpcError> {
    req.id = id;
    req.text = Some(text);
    req.stream = false;
    let engine = Engine::new(CACHE_CAPACITY);
    let m = Mutex::new(project);
    engine.render_fragments(&m, req, Hooks::default())
}
