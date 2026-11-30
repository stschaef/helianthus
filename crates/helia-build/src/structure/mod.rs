//! Structure edits: extract a section into a new entry,
//! inline a transclusion, refile a section into another entry, and archive
//! done todos. All edits are syntax-tree based ([`syntax`]): only the
//! affected ranges are rewritten, so formatting and comments elsewhere are
//! kept. Every operation computes a plan (new file contents, reference
//! rewrites, references it would break) and either returns it as a preview
//! (`dry_run`) or applies it atomically across files ([`txn`]).
//!
//! Label handling: a label defined in moved text moves with it. References
//! are rewritten so they keep resolving: `@lbl` in the source entry that
//! points into moved text becomes `@<dst>:lbl`, references in the moved
//! text to labels that stay become `@<src>:lbl`, and `@<dst>:lbl` in the
//! moved text becomes `@lbl`. References from other entries
//! (`link-label` facts) are reported as `broken`, or rewritten with
//! `rewrite_external`.
//!
//! Extracting leaves `#helia.transclude("<new>")` followed by the
//! heading's label (a label on a transclusion labels the transcluded
//! block, so `@lbl` keeps working) and the rest of the heading line;
//! `level: N` is added when the section's level differs from the natural
//! level at that point (one below the preceding heading). Inlining is the
//! inverse, so extract followed by inline gives back the original text.

pub mod archive;
pub mod syntax;
pub mod txn;

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use helia_core::{Diagnostic, EntryId, Term, codes};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::project::Project;
use syntax::Section;

pub use archive::{ArchiveMode, ArchiveRequest};

/// Diagnostic code of refused structure edits.
pub const E_STRUCTURE: &str = "E-STRUCTURE";

fn err(msg: impl Into<String>) -> Diagnostic {
    Diagnostic::error(E_STRUCTURE, msg.into())
}

// ------------------------------------------------------------ selectors

/// Which heading: by label, 1-based line (any line of the section: the
/// innermost section containing it), byte offset, or title text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HeadingSel {
    Label(String),
    Line(usize),
    Offset(usize),
    Title(String),
}

impl HeadingSel {
    /// `12` (line), `line:12`, `byte:340` / `offset:340`, `<lbl>` /
    /// `label:lbl`, `title:Some title`; anything else is a label, falling
    /// back to a title match.
    pub fn parse(s: &str) -> HeadingSel {
        let s = s.trim();
        if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
            return HeadingSel::Line(s.parse().unwrap_or(0));
        }
        for (p, f) in [("line:", 0), ("byte:", 1), ("offset:", 1)] {
            if let Some(n) = s.strip_prefix(p).and_then(|r| r.trim().parse().ok()) {
                return if f == 0 { HeadingSel::Line(n) } else { HeadingSel::Offset(n) };
            }
        }
        if let Some(t) = s.strip_prefix("title:") {
            return HeadingSel::Title(t.trim().to_string());
        }
        if let Some(l) = s.strip_prefix("label:") {
            return HeadingSel::Label(l.trim().to_string());
        }
        HeadingSel::Label(s.trim_start_matches('<').trim_end_matches('>').to_string())
    }

    /// From JSON: a string (as [`HeadingSel::parse`]), a number (line), or
    /// `{label|line|offset|title: ..}`.
    pub fn from_json(v: &Value) -> Result<HeadingSel, String> {
        match v {
            Value::String(s) => Ok(HeadingSel::parse(s)),
            Value::Number(n) => {
                n.as_u64().map(|n| HeadingSel::Line(n as usize)).ok_or_else(|| "bad heading line".into())
            }
            Value::Object(_) => serde_json::from_value(v.clone()).map_err(|e| format!("bad heading selector: {e}")),
            _ => Err("`heading` must be a string, a line number or {label|line|offset|title}".into()),
        }
    }
}

/// Resolve a heading selector to a section of `src`.
pub fn find_section(src: &str, sel: &HeadingSel) -> Result<Section, Diagnostic> {
    let secs = syntax::sections(src);
    let innermost = |off: usize| {
        secs.iter()
            .filter(|s| s.range.start <= off && off < s.range.end.max(s.range.start + 1))
            .max_by_key(|s| s.range.start)
            .cloned()
    };
    let found = match sel {
        HeadingSel::Label(l) => secs
            .iter()
            .find(|s| s.heading.label.as_deref() == Some(l.as_str()))
            .or_else(|| secs.iter().find(|s| src[s.heading.title.clone()].trim() == l))
            .cloned(),
        HeadingSel::Title(t) => secs.iter().find(|s| src[s.heading.title.clone()].trim() == t.trim()).cloned(),
        HeadingSel::Line(n) => syntax::offset_of_line(src, *n).and_then(innermost),
        HeadingSel::Offset(o) => innermost((*o).min(src.len().saturating_sub(1))),
    };
    found.ok_or_else(|| {
        let names: Vec<String> = secs
            .iter()
            .map(|s| match &s.heading.label {
                Some(l) => format!("<{l}> (line {})", syntax::line_of(src, s.range.start)),
                None => {
                    format!("{:?} (line {})", src[s.heading.title.clone()].trim(), syntax::line_of(src, s.range.start))
                }
            })
            .collect();
        err(format!("no heading matches {sel:?}")).with_note(if names.is_empty() {
            "the entry has no top-level headings".to_string()
        } else {
            format!("headings: {}", names.join(", "))
        })
    })
}

/// Which transclusion: by 1-based line, byte offset, or child ID (the
/// first transclusion of it).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TranscludeSel {
    Line(usize),
    Offset(usize),
    Child(String),
}

impl TranscludeSel {
    pub fn parse(s: &str) -> TranscludeSel {
        let s = s.trim();
        if !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()) {
            return TranscludeSel::Line(s.parse().unwrap_or(0));
        }
        if let Some(n) = s.strip_prefix("line:").and_then(|r| r.parse().ok()) {
            return TranscludeSel::Line(n);
        }
        if let Some(n) = s.strip_prefix("byte:").or(s.strip_prefix("offset:")).and_then(|r| r.parse().ok()) {
            return TranscludeSel::Offset(n);
        }
        TranscludeSel::Child(s.to_string())
    }

    pub fn from_json(v: &Value) -> Result<TranscludeSel, String> {
        match v {
            Value::String(s) => Ok(TranscludeSel::parse(s)),
            Value::Number(n) => n.as_u64().map(|n| TranscludeSel::Line(n as usize)).ok_or_else(|| "bad line".into()),
            Value::Object(_) => {
                serde_json::from_value(v.clone()).map_err(|e| format!("bad transclusion selector: {e}"))
            }
            _ => Err("`transclusion` must be a string, a line number or {line|offset|child}".into()),
        }
    }
}

pub fn find_transclusion(src: &str, sel: &TranscludeSel) -> Result<syntax::Transclusion, Diagnostic> {
    let ts = syntax::transclusions(src);
    let found = match sel {
        TranscludeSel::Child(c) => ts.iter().find(|t| &t.id == c),
        TranscludeSel::Line(n) => syntax::offset_of_line(src, *n).and_then(|o| ts.iter().find(|t| t.line_start == o)),
        TranscludeSel::Offset(o) => ts.iter().find(|t| t.line_start <= *o && *o < t.line_end.max(t.line_start + 1)),
    };
    found.cloned().ok_or_else(|| {
        let list: Vec<String> =
            ts.iter().map(|t| format!("{} (line {})", t.id, syntax::line_of(src, t.line_start))).collect();
        err(format!("no transclusion matches {sel:?}")).with_note(if list.is_empty() {
            "the entry transcludes nothing".to_string()
        } else {
            format!("transclusions: {}", list.join(", "))
        })
    })
}

// ------------------------------------------------------------ reports

/// One file of a plan.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub id: Option<String>,
    /// `create`, `modify`, `delete` or `move`.
    pub action: String,
    /// Destination of a move.
    pub to: Option<String>,
    pub before: Option<String>,
    pub after: Option<String>,
    /// Unified diff (paths relative to the project root).
    pub diff: String,
}

/// A rewritten reference.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefChange {
    pub entry: String,
    pub path: String,
    pub line: usize,
    pub from: String,
    pub to: String,
}

/// A reference from another entry that the edit breaks (not rewritten).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct BrokenRef {
    pub entry: String,
    pub path: String,
    pub line: usize,
    pub target: String,
    /// What it would have to become.
    pub suggested: String,
}

/// A todo selected by [`Project::archive_todos`].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArchivedTodo {
    pub id: String,
    pub title: String,
    pub status: String,
    /// The date the age was computed from (last completion, `date`, or
    /// file modification), `YYYY-MM-DD`.
    pub date: Option<String>,
    pub from: String,
    pub to: Option<String>,
    pub tagged: bool,
}

/// Result of a structure edit (the same shape for every operation).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StructureReport {
    /// `extract`, `inline`, `refile` or `archive`.
    pub op: String,
    pub dry_run: bool,
    /// Whether files were written.
    pub applied: bool,
    /// The entry created by `extract`.
    pub new_id: Option<String>,
    /// The child entry `inline` deleted.
    pub deleted: Option<String>,
    pub files: Vec<FileChange>,
    /// Concatenated unified diffs.
    pub diff: String,
    pub rewritten: Vec<RefChange>,
    pub broken: Vec<BrokenRef>,
    pub warnings: Vec<String>,
    pub todos: Vec<ArchivedTodo>,
    /// Absolute paths written, created, moved or deleted.
    pub paths: Vec<String>,
}

impl StructureReport {
    /// Human summary (the CLI's output).
    pub fn render(&self) -> String {
        let mut s = String::new();
        let verb = if self.dry_run { "would" } else { "did" };
        for f in &self.files {
            match f.action.as_str() {
                "move" => s.push_str(&format!("{verb} move {} -> {}\n", f.path, f.to.as_deref().unwrap_or("?"))),
                a => s.push_str(&format!("{verb} {a} {}\n", f.path)),
            }
        }
        for r in &self.rewritten {
            s.push_str(&format!("rewrote {}:{}: @{} -> @{}\n", r.path, r.line, r.from, r.to));
        }
        for b in &self.broken {
            s.push_str(&format!("breaks {}:{}: @{} (would be @{})\n", b.path, b.line, b.target, b.suggested));
        }
        for w in &self.warnings {
            s.push_str(&format!("warning: {w}\n"));
        }
        for t in &self.todos {
            s.push_str(&format!(
                "{} {} [{}] {}{}\n",
                if self.dry_run { "would archive" } else { "archived" },
                t.id,
                t.status,
                t.title,
                t.date.as_ref().map(|d| format!(" ({d})")).unwrap_or_default()
            ));
        }
        if let Some(id) = &self.new_id {
            s.push_str(&format!("new entry {id}\n"));
        }
        if let Some(id) = &self.deleted {
            s.push_str(&format!("deleted entry {id}\n"));
        }
        if self.files.is_empty() && self.todos.is_empty() {
            s.push_str("nothing to do\n");
        }
        s
    }
}

// ------------------------------------------------------------ plans

#[derive(Clone, Debug)]
pub(crate) enum Change {
    Modify { path: Utf8PathBuf, id: EntryId, before: String, after: String },
    Create { path: Utf8PathBuf, id: EntryId, after: String },
    Delete { path: Utf8PathBuf, id: EntryId, before: String },
    Move { from: Utf8PathBuf, to: Utf8PathBuf, id: EntryId, before: String, after: String },
}

#[derive(Default)]
pub(crate) struct Plan {
    pub changes: Vec<Change>,
    pub rewritten: Vec<RefChange>,
    pub broken: Vec<BrokenRef>,
    pub warnings: Vec<String>,
}

fn unified(
    root: &camino::Utf8Path,
    a: &str,
    b: &str,
    from: &Utf8PathBuf,
    to: &Utf8PathBuf,
    new: bool,
    gone: bool,
) -> String {
    let rel = |p: &Utf8PathBuf| p.strip_prefix(root).map(|r| r.to_string()).unwrap_or_else(|_| p.to_string());
    let old_name = if new { "/dev/null".to_string() } else { format!("a/{}", rel(from)) };
    let new_name = if gone { "/dev/null".to_string() } else { format!("b/{}", rel(to)) };
    let d = similar::TextDiff::from_lines(a, b);
    let mut out = format!("--- {old_name}\n+++ {new_name}\n");
    let body = d.unified_diff().context_radius(3).to_string();
    // Drop similar's own header lines (it prints none without `header`).
    out.push_str(&body);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

impl Project {
    /// The text an edit starts from: the in-memory source (an editor
    /// overlay, if any) for previews, the file on disk when applying.
    fn structure_text(&mut self, id: &EntryId, dry_run: bool) -> Result<(Utf8PathBuf, String), Diagnostic> {
        if !self.is_project_entry(id) {
            return Err(err(format!("no project entry `{id}`")));
        }
        let path = self.entry_file(id).ok_or_else(|| err(format!("entry `{id}` has no file")))?;
        let text = if dry_run { self.source(id).map(|s| s.to_string()) } else { std::fs::read_to_string(&path).ok() };
        let text = text.ok_or_else(|| Diagnostic::error(codes::E_IO, format!("{path}: cannot read")))?;
        Ok((path, text))
    }

    /// Finish a plan: diffs, then (unless `dry_run`) the atomic write and
    /// the project update.
    pub(crate) fn finish_plan(&mut self, op: &str, plan: Plan, dry_run: bool) -> Result<StructureReport, Diagnostic> {
        let root = self.root().to_owned();
        let mut rep = StructureReport {
            op: op.into(),
            dry_run,
            rewritten: plan.rewritten,
            broken: plan.broken,
            warnings: plan.warnings,
            ..Default::default()
        };
        let mut ops = Vec::new();
        let mut touched: Vec<Utf8PathBuf> = Vec::new();
        for c in &plan.changes {
            let fc = match c {
                Change::Modify { path, id, before, after } => {
                    ops.push(txn::Op::Write(path.clone(), after.clone()));
                    touched.push(path.clone());
                    FileChange {
                        path: path.to_string(),
                        id: Some(id.to_string()),
                        action: "modify".into(),
                        to: None,
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                        diff: unified(&root, before, after, path, path, false, false),
                    }
                }
                Change::Create { path, id, after } => {
                    ops.push(txn::Op::Create(path.clone(), after.clone()));
                    touched.push(path.clone());
                    FileChange {
                        path: path.to_string(),
                        id: Some(id.to_string()),
                        action: "create".into(),
                        to: None,
                        before: None,
                        after: Some(after.clone()),
                        diff: unified(&root, "", after, path, path, true, false),
                    }
                }
                Change::Delete { path, id, before } => {
                    ops.push(txn::Op::Delete(path.clone()));
                    touched.push(path.clone());
                    FileChange {
                        path: path.to_string(),
                        id: Some(id.to_string()),
                        action: "delete".into(),
                        to: None,
                        before: Some(before.clone()),
                        after: None,
                        diff: unified(&root, before, "", path, path, false, true),
                    }
                }
                Change::Move { from, to, id, before, after } => {
                    if before == after {
                        ops.push(txn::Op::Move(from.clone(), to.clone()));
                    } else {
                        ops.push(txn::Op::Delete(from.clone()));
                        ops.push(txn::Op::Create(to.clone(), after.clone()));
                    }
                    touched.push(from.clone());
                    touched.push(to.clone());
                    FileChange {
                        path: from.to_string(),
                        id: Some(id.to_string()),
                        action: "move".into(),
                        to: Some(to.to_string()),
                        before: Some(before.clone()),
                        after: Some(after.clone()),
                        diff: unified(&root, before, after, from, to, false, false),
                    }
                }
            };
            rep.diff.push_str(&fc.diff);
            rep.files.push(fc);
        }
        rep.paths = touched.iter().map(|p| p.to_string()).collect();
        if dry_run || ops.is_empty() {
            return Ok(rep);
        }
        txn::apply(&ops).map_err(|e| {
            Diagnostic::error(codes::E_IO, format!("structure edit not applied: {e}"))
                .with_note("no file was changed (all-or-nothing)")
        })?;
        rep.applied = true;
        self.apply_changes(&touched);
        Ok(rep)
    }

    /// Entries (other than `skip`) whose facts link to `target:label` for a
    /// label in `labels`.
    fn label_linkers(&mut self, target: &EntryId, labels: &BTreeSet<String>, skip: &[&EntryId]) -> Vec<EntryId> {
        self.analyze();
        let mut out = Vec::new();
        for (id, slot) in self.slots.iter() {
            if skip.contains(&id) || !matches!(slot.origin, crate::project::Origin::Project { .. }) {
                continue;
            }
            let Some(p1) = slot.p1() else { continue };
            let hit = p1.facts.iter().any(|f| {
                f.relation.as_str() == "link-label"
                    && f.args.get(1).and_then(Term::as_text) == Some(target.as_str())
                    && f.args.get(2).and_then(Term::as_text).is_some_and(|l| labels.contains(l))
            });
            if hit {
                out.push(id.clone());
            }
        }
        out
    }

    /// Entries (other than `skip`) that link to, transclude, cite or import
    /// `target`.
    fn referrers(&mut self, target: &EntryId, skip: &[&EntryId]) -> Vec<EntryId> {
        self.analyze();
        let mut out = Vec::new();
        for (id, slot) in self.slots.iter() {
            if skip.contains(&id) || id == target {
                continue;
            }
            let Some(p1) = slot.p1() else { continue };
            let hit = p1.facts.iter().any(|f| {
                matches!(f.relation.as_str(), "link" | "link-label" | "transclude" | "cites" | "import")
                    && f.args.first().and_then(Term::as_text) == Some(id.as_str())
                    && f.args.get(1).and_then(Term::as_text) == Some(target.as_str())
            });
            if hit {
                out.push(id.clone());
            }
        }
        out
    }

    /// References `@from:lbl` (lbl in `labels`) in other entries: rewrite
    /// them to `@to:lbl` (`rewrite`) or report them as broken.
    #[allow(clippy::too_many_arguments)]
    fn external_label_refs(
        &mut self,
        plan: &mut Plan,
        from: &EntryId,
        to: &str,
        labels: &BTreeSet<String>,
        skip: &[&EntryId],
        rewrite: bool,
        dry_run: bool,
    ) -> Result<(), Diagnostic> {
        if labels.is_empty() {
            return Ok(());
        }
        for e in self.label_linkers(from, labels, skip) {
            let Ok((path, text)) = self.structure_text(&e, dry_run) else { continue };
            let pre = format!("{from}:");
            let map = |t: &str| t.strip_prefix(&pre).filter(|l| labels.contains(*l)).map(|l| format!("{to}:{l}"));
            let (new, log) = syntax::rewrite_refs(&text, map);
            if log.is_empty() {
                continue;
            }
            for (old, newt, off) in &log {
                let line = syntax::line_of(&text, *off);
                if rewrite {
                    plan.rewritten.push(RefChange {
                        entry: e.to_string(),
                        path: path.to_string(),
                        line,
                        from: old.clone(),
                        to: newt.clone(),
                    });
                } else {
                    plan.broken.push(BrokenRef {
                        entry: e.to_string(),
                        path: path.to_string(),
                        line,
                        target: old.clone(),
                        suggested: newt.clone(),
                    });
                }
            }
            if rewrite {
                plan.changes.push(Change::Modify { path, id: e, before: text, after: new });
            }
        }
        Ok(())
    }

    fn log_rewrites(plan: &mut Plan, id: &EntryId, path: &Utf8PathBuf, text: &str, log: &[(String, String, usize)]) {
        for (a, b, off) in log {
            plan.rewritten.push(RefChange {
                entry: id.to_string(),
                path: path.to_string(),
                line: syntax::line_of(text, *off),
                from: a.clone(),
                to: b.clone(),
            });
        }
    }

    // -------------------------------------------------------- extract

    /// Cut a section into a new entry, leaving a transclusion.
    pub fn extract_section(&mut self, req: &ExtractRequest) -> Result<StructureReport, Diagnostic> {
        let (path, src) = self.structure_text(&req.id, req.dry_run)?;
        let sec = find_section(&src, &req.heading)?;
        // New ID and path (like `helia new`).
        let new_id = match &req.new_id {
            Some(n) => {
                let n = n.trim();
                if n.is_empty() || n.starts_with('@') || n.contains(['/', '\\', ':', ' ']) {
                    return Err(err(format!("`{n}` is not a valid entry ID")));
                }
                if self.slots.contains_key(&EntryId::new(n)) {
                    return Err(err(format!("entry `{n}` already exists")));
                }
                n.to_string()
            }
            None => crate::edit::next_id(&self.config.project.id_prefix, self.slots.keys().map(|k| k.as_str())),
        };
        let dir = self
            .config
            .entry_roots()
            .into_iter()
            .next()
            .ok_or_else(|| Diagnostic::error(codes::E_CONFIG, "no entry roots configured"))?;
        let new_path = dir.join(format!("{new_id}.hel"));
        // Header: kind, inherited metadata.
        let mut kind_lines = String::new();
        if let Some(k) = req.kind.as_deref().filter(|k| *k != "note") {
            let kinds = self.kinds();
            let Some(info) = kinds.iter().find(|x| x.name == k) else {
                return Err(Diagnostic::error(codes::E_UNKNOWN_KIND, format!("unknown kind `{k}`")));
            };
            if let Some(d) = &info.defined_in {
                kind_lines = format!("#import {}: {k}\n#show: {k}\n", crate::edit::str_lit(d.as_str()));
            }
        }
        let mut extra = Vec::new();
        if req.inherit_tags
            && let Some(t) = syntax::meta_field(&src, "tags")
        {
            extra.push(("tags".to_string(), t));
        }
        if let Some(v) = syntax::meta_field(&src, "visibility") {
            extra.push(("visibility".to_string(), v));
        }
        let x = extract_text(&src, req.id.as_str(), &sec, &new_id, &kind_lines, &extra);
        let mut plan = Plan { warnings: x.warnings.clone(), ..Default::default() };
        Self::log_rewrites(&mut plan, &req.id, &path, &x.source, &x.src_log);
        Self::log_rewrites(&mut plan, &EntryId::new(&new_id), &new_path, &x.child, &x.child_log);
        plan.changes.push(Change::Modify {
            path: path.clone(),
            id: req.id.clone(),
            before: src.clone(),
            after: x.source,
        });
        plan.changes.push(Change::Create { path: new_path, id: EntryId::new(&new_id), after: x.child });
        let rid = req.id.clone();
        self.external_label_refs(
            &mut plan,
            &rid,
            &new_id,
            &x.moved_labels,
            &[&rid],
            req.rewrite_external,
            req.dry_run,
        )?;
        let mut rep = self.finish_plan("extract", plan, req.dry_run)?;
        rep.new_id = Some(new_id);
        Ok(rep)
    }

    // -------------------------------------------------------- inline

    /// Replace a transclusion with the child's body (the inverse of
    /// [`Project::extract_section`]).
    pub fn inline_transclusion(&mut self, req: &InlineRequest) -> Result<StructureReport, Diagnostic> {
        let (path, src) = self.structure_text(&req.id, req.dry_run)?;
        let t = find_transclusion(&src, &req.transclusion)?;
        if !t.standalone {
            return Err(err(format!(
                "the transclusion of `{}` on line {} is not alone on its line in the entry's markup",
                t.id,
                syntax::line_of(&src, t.line_start)
            )));
        }
        let child_id = EntryId::new(&t.id);
        if child_id == req.id {
            return Err(err("an entry cannot inline itself"));
        }
        let (child_path, child) = self.structure_text(&child_id, req.dry_run)?;
        let x = inline_text(&src, req.id.as_str(), &t, &child, child_id.as_str())?;
        let mut plan = Plan { warnings: x.warnings.clone(), ..Default::default() };
        Self::log_rewrites(&mut plan, &req.id, &path, &x.parent, &x.log);
        plan.changes.push(Change::Modify {
            path: path.clone(),
            id: req.id.clone(),
            before: src.clone(),
            after: x.parent.clone(),
        });
        let mut deleted = None;
        if req.delete_child {
            let others = self.referrers(&child_id, &[&req.id]);
            // References that remain in the new parent text.
            let pre = format!("{child_id}:");
            let left = syntax::refs(&x.parent)
                .into_iter()
                .any(|r| r.target == child_id.as_str() || r.target.starts_with(&pre))
                || syntax::transclusions(&x.parent).iter().any(|u| u.id == child_id.as_str());
            if !others.is_empty() {
                let names: Vec<String> = others.iter().map(|e| e.to_string()).collect();
                plan.warnings.push(format!("kept `{child_id}`: still referenced by {}", names.join(", ")));
            } else if left {
                plan.warnings.push(format!("kept `{child_id}`: `{}` still references it", req.id));
            } else {
                plan.changes.push(Change::Delete { path: child_path, id: child_id.clone(), before: child });
                deleted = Some(child_id.to_string());
            }
        }
        let mut rep = self.finish_plan("inline", plan, req.dry_run)?;
        rep.deleted = deleted;
        Ok(rep)
    }

    // -------------------------------------------------------- refile

    /// Move a section into another entry (at its end, or as the last
    /// subsection of a heading).
    pub fn refile_section(&mut self, req: &RefileRequest) -> Result<StructureReport, Diagnostic> {
        if req.src == req.dst {
            return Err(err("source and destination are the same entry"));
        }
        let (spath, src) = self.structure_text(&req.src, req.dry_run)?;
        let (dpath, dst) = self.structure_text(&req.dst, req.dry_run)?;
        let sec = find_section(&src, &req.heading)?;
        let after = match &req.after {
            Some(a) => Some(find_section(&dst, a)?),
            None => None,
        };
        let x = refile_text(&src, req.src.as_str(), &sec, &dst, req.dst.as_str(), after.as_ref())?;
        let mut plan = Plan { warnings: x.warnings.clone(), ..Default::default() };
        Self::log_rewrites(&mut plan, &req.src, &spath, &x.src, &x.src_log);
        Self::log_rewrites(&mut plan, &req.dst, &dpath, &x.dst, &x.dst_log);
        plan.changes.push(Change::Modify { path: spath, id: req.src.clone(), before: src, after: x.src });
        plan.changes.push(Change::Modify { path: dpath, id: req.dst.clone(), before: dst, after: x.dst });
        let (s, d) = (req.src.clone(), req.dst.clone());
        self.external_label_refs(
            &mut plan,
            &s,
            d.as_str(),
            &x.moved_labels,
            &[&s, &d],
            req.rewrite_external,
            req.dry_run,
        )?;
        self.finish_plan("refile", plan, req.dry_run)
    }
}

/// Parameters of [`Project::extract_section`].
#[derive(Clone, Debug)]
pub struct ExtractRequest {
    pub id: EntryId,
    pub heading: HeadingSel,
    /// Kind of the new entry (default `note`).
    pub kind: Option<String>,
    /// ID of the new entry (default: allocated like `helia new`).
    pub new_id: Option<String>,
    /// Copy the source's `tags:` (its `visibility:` is always copied).
    pub inherit_tags: bool,
    /// Rewrite references from other entries to moved labels.
    pub rewrite_external: bool,
    pub dry_run: bool,
}

/// Parameters of [`Project::inline_transclusion`].
#[derive(Clone, Debug)]
pub struct InlineRequest {
    pub id: EntryId,
    pub transclusion: TranscludeSel,
    /// Delete the child when nothing else references it.
    pub delete_child: bool,
    pub dry_run: bool,
}

/// Parameters of [`Project::refile_section`].
#[derive(Clone, Debug)]
pub struct RefileRequest {
    pub src: EntryId,
    pub heading: HeadingSel,
    pub dst: EntryId,
    /// Insert as the last subsection of this heading of `dst` (default: at
    /// the end, as a level-1 section).
    pub after: Option<HeadingSel>,
    pub rewrite_external: bool,
    pub dry_run: bool,
}

// ------------------------------------------------------------ text cores

/// Result of [`extract_text`].
#[derive(Clone, Debug)]
pub struct ExtractText {
    /// The source entry with the section replaced by a transclusion.
    pub source: String,
    /// The new entry.
    pub child: String,
    /// Labels that moved (the heading's label stays, on the transclusion).
    pub moved_labels: BTreeSet<String>,
    pub src_log: Vec<(String, String, usize)>,
    pub child_log: Vec<(String, String, usize)>,
    pub warnings: Vec<String>,
}

/// Extract `sec` of `src` (entry `src_id`) into entry `new_id`. `kind_lines`
/// go after the imports; `extra` are `helia.meta` fields (name, expr).
pub fn extract_text(
    src: &str,
    src_id: &str,
    sec: &Section,
    new_id: &str,
    kind_lines: &str,
    extra: &[(String, String)],
) -> ExtractText {
    let h = &sec.heading;
    let level = h.level;
    let title = src[h.title.clone()].to_string();
    let body_from = h.line_end.min(sec.body_end);
    let body = &src[body_from..sec.body_end];
    let moved: BTreeSet<String> = syntax::labels(body).into_iter().map(|(l, _)| l).collect();
    let span = h.line_start..sec.body_end;
    let mut remaining: BTreeSet<String> = syntax::labels(src)
        .into_iter()
        .filter(|(_, r)| !(r.start >= body_from && r.end <= span.end))
        .map(|(l, _)| l)
        .collect();
    if let Some(l) = &h.label {
        remaining.insert(l.clone());
    }
    let mut warnings = Vec::new();
    // The moved body: references, then heading levels.
    let new_pre = format!("{new_id}:");
    let (body2, child_log) = syntax::rewrite_refs(body, |t| {
        if moved.contains(t) {
            None
        } else if remaining.contains(t) {
            Some(format!("{src_id}:{t}"))
        } else {
            t.strip_prefix(&new_pre).map(str::to_string)
        }
    });
    let body2 = syntax::shift_headings(&body2, -(level as i64));
    // Local definitions the body uses but that stay behind.
    let used = syntax::used_idents(body);
    let defined_in_body: BTreeSet<String> = syntax::top_lets(body).into_iter().map(|(n, _)| n).collect();
    for (name, r) in syntax::top_lets(src) {
        if (r.start >= span.start && r.end <= span.end) || defined_in_body.contains(&name) {
            continue;
        }
        if used.contains(&name) {
            warnings
                .push(format!("the moved text uses `{name}`, defined in `{src_id}` (not moved; import or copy it)"));
        }
    }
    // The new entry.
    let mut child = String::new();
    for n in syntax::needed_imports(src, body) {
        child.push_str(&n.line());
    }
    child.push_str(kind_lines);
    child.push_str(&format!("#helia.meta(title: [{title}]"));
    for (k, v) in extra {
        child.push_str(&format!(", {k}: {v}"));
    }
    child.push_str(")\n\n");
    child.push_str(&body2);
    // The transclusion line.
    let natural = syntax::NATURAL_LEVEL;
    let mut line = format!("#helia.transclude({}", crate::edit::str_lit(new_id));
    if level != natural {
        line.push_str(&format!(", level: {level}"));
    }
    line.push(')');
    let rest_end = if h.has_newline { h.line_end - 1 } else { h.line_end };
    line.push_str(&src[h.title.end.max(h.node.start).min(rest_end)..rest_end]);
    if h.has_newline {
        line.push('\n');
    }
    let mut out = String::with_capacity(src.len());
    out.push_str(&src[..h.line_start]);
    out.push_str(&line);
    out.push_str(&src[sec.body_end..]);
    let (source, src_log) = syntax::rewrite_refs(&out, |t| moved.contains(t).then(|| format!("{new_id}:{t}")));
    ExtractText { source, child, moved_labels: moved, src_log, child_log, warnings }
}

/// Result of [`inline_text`].
#[derive(Clone, Debug)]
pub struct InlineText {
    pub parent: String,
    pub log: Vec<(String, String, usize)>,
    pub warnings: Vec<String>,
}

/// Inline the transclusion `t` of `parent` with the body of `child`.
pub fn inline_text(
    parent: &str,
    parent_id: &str,
    t: &syntax::Transclusion,
    child: &str,
    child_id: &str,
) -> Result<InlineText, Diagnostic> {
    let level = t.level.unwrap_or(syntax::NATURAL_LEVEL);
    let body = &child[syntax::body_start(child)..];
    let title = syntax::meta_field(child, "title")
        .and_then(|e| syntax::title_markup(&e))
        .unwrap_or_else(|| child_id.to_string());
    let child_labels: BTreeSet<String> = syntax::labels(body).into_iter().map(|(l, _)| l).collect();
    let parent_labels: BTreeSet<String> = syntax::labels(parent)
        .into_iter()
        .filter(|(_, r)| !(r.start >= t.line_start && r.end <= t.line_end))
        .map(|(l, _)| l)
        .collect();
    let mut clash: Vec<&String> = child_labels.intersection(&parent_labels).collect();
    if let Some(l) = &t.label
        && child_labels.contains(l)
    {
        clash.push(l);
    }
    if !clash.is_empty() {
        let names: Vec<String> = clash.iter().map(|l| format!("<{l}>")).collect();
        return Err(err(format!("labels defined in both `{parent_id}` and `{child_id}`: {}", names.join(", "))));
    }
    let mut warnings = Vec::new();
    if !t.other_args.is_empty() {
        warnings.push(format!("dropped transclusion options: {}", t.other_args.join(", ")));
    }
    let pre = format!("{parent_id}:");
    let (body2, _) = syntax::rewrite_refs(body, |r| r.strip_prefix(&pre).map(str::to_string));
    let body2 = syntax::shift_headings(&body2, level as i64);
    let mut heading = format!("{} {}{}", "=".repeat(level), title, &parent[t.rest.clone()]);
    if t.has_newline || !body2.is_empty() {
        heading.push('\n');
    }
    let mut out = String::with_capacity(parent.len() + body2.len());
    out.push_str(&parent[..t.line_start]);
    out.push_str(&heading);
    out.push_str(&body2);
    if !t.has_newline && !body2.is_empty() && !body2.ends_with('\n') && t.line_end < parent.len() {
        out.push('\n');
    }
    out.push_str(&parent[t.line_end..]);
    let cpre = format!("{child_id}:");
    let (out, log) =
        syntax::rewrite_refs(&out, |r| r.strip_prefix(&cpre).filter(|l| child_labels.contains(*l)).map(str::to_string));
    let (out, added) = syntax::merge_imports(&out, &syntax::needed_imports(child, body));
    if !added.is_empty() {
        warnings.push(format!("imported {}", added.join(", ")));
    }
    Ok(InlineText { parent: out, log, warnings })
}

/// Result of [`refile_text`].
#[derive(Clone, Debug)]
pub struct RefileText {
    pub src: String,
    pub dst: String,
    pub moved_labels: BTreeSet<String>,
    pub src_log: Vec<(String, String, usize)>,
    pub dst_log: Vec<(String, String, usize)>,
    pub warnings: Vec<String>,
}

/// Move `sec` of `src` into `dst` (at the end, or into `after`).
pub fn refile_text(
    src: &str,
    src_id: &str,
    sec: &Section,
    dst: &str,
    dst_id: &str,
    after: Option<&Section>,
) -> Result<RefileText, Diagnostic> {
    let moved_text = &src[sec.range.start..sec.body_end];
    let moved: BTreeSet<String> = syntax::labels(moved_text).into_iter().map(|(l, _)| l).collect();
    let remaining: BTreeSet<String> = syntax::labels(src)
        .into_iter()
        .filter(|(_, r)| !(r.start >= sec.range.start && r.end <= sec.body_end))
        .map(|(l, _)| l)
        .collect();
    let dst_labels: BTreeSet<String> = syntax::labels(dst).into_iter().map(|(l, _)| l).collect();
    let clash: Vec<String> = moved.intersection(&dst_labels).map(|l| format!("<{l}>")).collect();
    if !clash.is_empty() {
        return Err(err(format!("labels already defined in `{dst_id}`: {}", clash.join(", "))));
    }
    let target = after.map(|a| a.heading.level + 1).unwrap_or(1);
    let delta = target as i64 - sec.heading.level as i64;
    let dpre = format!("{dst_id}:");
    let (m2, _) = syntax::rewrite_refs(moved_text, |t| {
        if moved.contains(t) {
            None
        } else if remaining.contains(t) {
            Some(format!("{src_id}:{t}"))
        } else {
            t.strip_prefix(&dpre).map(str::to_string)
        }
    });
    let mut m2 = syntax::shift_headings(&m2, delta);
    if !m2.ends_with('\n') {
        m2.push('\n');
    }
    // Source without the section (and its trailing blank lines).
    let mut s2 = String::with_capacity(src.len());
    s2.push_str(&src[..sec.range.start]);
    s2.push_str(&src[sec.range.end..]);
    let (s2, src_log) = syntax::rewrite_refs(&s2, |t| moved.contains(t).then(|| format!("{dst_id}:{t}")));
    // Destination.
    let at = after.map(|a| a.body_end).unwrap_or(dst.len());
    let mut d2 = String::with_capacity(dst.len() + m2.len() + 2);
    d2.push_str(&dst[..at]);
    if !d2.is_empty() {
        if !d2.ends_with('\n') {
            d2.push('\n');
        }
        if !d2.ends_with("\n\n") {
            d2.push('\n');
        }
    }
    d2.push_str(&m2);
    if at < dst.len() && !dst[at..].starts_with('\n') {
        d2.push('\n');
    }
    d2.push_str(&dst[at..]);
    let spre = format!("{src_id}:");
    let (d2, dst_log) =
        syntax::rewrite_refs(&d2, |t| t.strip_prefix(&spre).filter(|l| moved.contains(*l)).map(str::to_string));
    let (d2, added) = syntax::merge_imports(&d2, &syntax::needed_imports(src, moved_text));
    let mut warnings = Vec::new();
    if !added.is_empty() {
        warnings.push(format!("imported {} into `{dst_id}`", added.join(", ")));
    }
    Ok(RefileText { src: s2, dst: d2, moved_labels: moved, src_log, dst_log, warnings })
}

// ------------------------------------------------------------ JSON

/// A structure edit request that failed.
#[derive(Debug)]
pub enum JsonError {
    /// Bad parameters.
    Params(String),
    /// The edit was refused or failed.
    Op(Diagnostic),
}

fn jstr(p: &Value, k: &str) -> Option<String> {
    match p.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    }
}

fn jbool(p: &Value, k: &str) -> Result<bool, JsonError> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Object(o)) if o.is_empty() => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(JsonError::Params(format!("`{k}` must be a boolean"))),
    }
}

fn jreq(p: &Value, k: &str) -> Result<String, JsonError> {
    jstr(p, k).ok_or_else(|| JsonError::Params(format!("missing parameter `{k}`")))
}

fn present(p: &Value, k: &str) -> Option<Value> {
    match p.get(k) {
        None | Some(Value::Null) => None,
        Some(Value::Object(o)) if o.is_empty() => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(v.clone()),
    }
}

/// Parse a duration like `30d`, `2w`, `30` (days).
pub fn parse_days(s: &str) -> Option<u32> {
    let s = s.trim();
    let (n, unit) = match s.find(|c: char| !c.is_ascii_digit()) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, "d"),
    };
    let n: u32 = n.parse().ok()?;
    match unit {
        "d" | "day" | "days" => Some(n),
        "w" | "week" | "weeks" => Some(n * 7),
        "m" | "month" | "months" => Some(n * 30),
        "y" | "year" | "years" => Some(n * 365),
        _ => None,
    }
}

/// The methods [`run_json`] serves.
pub const METHODS: &[&str] = &["entry.extract", "entry.inline", "entry.refile", "todos.archive"];

/// Run a structure edit from JSON parameters (the daemon methods
/// `entry.extract`, `entry.inline`, `entry.refile`, `todos.archive`; the
/// LSP uses the same entry point).
pub fn run_json(f: &mut Project, method: &str, p: &Value) -> Result<StructureReport, JsonError> {
    let dry_run = jbool(p, "dry_run")?;
    let op = JsonError::Op;
    match method {
        "entry.extract" => {
            let heading = HeadingSel::from_json(
                &present(p, "heading").ok_or_else(|| JsonError::Params("missing parameter `heading`".into()))?,
            )
            .map_err(JsonError::Params)?;
            f.extract_section(&ExtractRequest {
                id: EntryId::new(jreq(p, "id")?),
                heading,
                kind: jstr(p, "kind"),
                new_id: jstr(p, "new_id"),
                inherit_tags: jbool(p, "inherit_tags")?,
                rewrite_external: jbool(p, "rewrite_external")?,
                dry_run,
            })
            .map_err(op)
        }
        "entry.inline" => {
            let sel = TranscludeSel::from_json(
                &present(p, "transclusion")
                    .ok_or_else(|| JsonError::Params("missing parameter `transclusion`".into()))?,
            )
            .map_err(JsonError::Params)?;
            f.inline_transclusion(&InlineRequest {
                id: EntryId::new(jreq(p, "id")?),
                transclusion: sel,
                delete_child: jbool(p, "delete_child")?,
                dry_run,
            })
            .map_err(op)
        }
        "entry.refile" => {
            let heading = HeadingSel::from_json(
                &present(p, "heading").ok_or_else(|| JsonError::Params("missing parameter `heading`".into()))?,
            )
            .map_err(JsonError::Params)?;
            let after = match present(p, "after") {
                Some(v) => Some(HeadingSel::from_json(&v).map_err(JsonError::Params)?),
                None => None,
            };
            f.refile_section(&RefileRequest {
                src: EntryId::new(jreq(p, "id")?),
                heading,
                dst: EntryId::new(jreq(p, "to")?),
                after,
                rewrite_external: jbool(p, "rewrite_external")?,
                dry_run,
            })
            .map_err(op)
        }
        "todos.archive" => {
            let older_than_days = match present(p, "older_than") {
                None => None,
                Some(Value::Number(n)) => {
                    Some(n.as_u64().ok_or_else(|| JsonError::Params("bad `older_than`".into()))? as u32)
                }
                Some(Value::String(s)) => Some(
                    parse_days(&s)
                        .ok_or_else(|| JsonError::Params(format!("bad `older_than` {s:?} (e.g. 30d, 2w)")))?,
                ),
                Some(_) => return Err(JsonError::Params("`older_than` must be a number of days or \"30d\"".into())),
            };
            let mode = match jstr(p, "mode").as_deref() {
                None | Some("move") => ArchiveMode::Move,
                Some("tag") => ArchiveMode::Tag,
                Some("both") => ArchiveMode::Both,
                Some(m) => return Err(JsonError::Params(format!("unknown mode {m:?} (move, tag or both)"))),
            };
            f.archive_todos(&ArchiveRequest { older_than_days, dir: jstr(p, "dir"), mode, dry_run }).map_err(op)
        }
        m => Err(JsonError::Params(format!("not a structure method: {m}"))),
    }
}

#[cfg(test)]
mod tests;
