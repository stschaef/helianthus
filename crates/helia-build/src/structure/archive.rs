//! Archiving done todos: `todo` entries (and entries of kinds extending
//! `todo`) whose status is `done` or `cancelled`, optionally older than N
//! days, are moved into an archive directory under their entry root (IDs
//! are file stems, so directories are organizational only and every link
//! keeps working) and/or tagged `archived`.
//!
//! The age is counted from the last completion (`done-on` facts from the
//! `log:`), else the entry's `date`, else the file's modification time.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use helia_core::{Date, Diagnostic, EntryId, Term};
use serde::{Deserialize, Serialize};

use super::{ArchivedTodo, Change, Plan, StructureReport};
use crate::project::Project;
use crate::types::{ListFilter, SortKey};

/// What archiving does to a todo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveMode {
    /// Move into the archive directory.
    #[default]
    Move,
    /// Add the tag `archived`.
    Tag,
    /// Both.
    Both,
}

/// Parameters of [`Project::archive_todos`].
#[derive(Clone, Debug, Default)]
pub struct ArchiveRequest {
    /// Only todos whose age is at least this many days.
    pub older_than_days: Option<u32>,
    /// Archive directory, relative to the entry root (default `archive`).
    pub dir: Option<String>,
    pub mode: ArchiveMode,
    pub dry_run: bool,
}

/// Add `"archived"` to a `tags:` list expression, or `None` if it is not a
/// list literal.
pub fn add_tag(src: &str, tag: &str) -> Option<String> {
    let lit = crate::edit::str_lit(tag);
    match crate::edit::meta_field_range(src, "tags") {
        None => crate::edit::set_meta_field(src, "tags", &format!("({lit},)")).ok(),
        Some(r) => {
            let e = src[r.clone()].trim_end();
            if !(e.starts_with('(') && e.ends_with(')')) {
                return None;
            }
            let inner = e[1..e.len() - 1].trim_end();
            let new = if inner.trim().is_empty() {
                format!("({lit},)")
            } else if inner.ends_with(',') {
                format!("{} {lit})", &e[..1 + inner.len()])
            } else {
                format!("{}, {lit})", &e[..1 + inner.len()])
            };
            let mut out = String::with_capacity(src.len() + lit.len() + 2);
            out.push_str(&src[..r.start]);
            out.push_str(&new);
            out.push_str(&src[r.start + e.len()..]);
            Some(out)
        }
    }
}

fn is_todo_kind(f: &mut Project, kind: &str) -> bool {
    let kinds = f.kinds();
    let mut k = Some(kind.to_string());
    let mut seen = BTreeSet::new();
    while let Some(name) = k {
        if name == "todo" {
            return true;
        }
        if !seen.insert(name.clone()) {
            break;
        }
        k = kinds.iter().find(|x| x.name == name).and_then(|x| x.extends.clone());
    }
    false
}

impl Project {
    /// Archive done/cancelled todos (see the module documentation).
    pub fn archive_todos(&mut self, req: &ArchiveRequest) -> Result<StructureReport, Diagnostic> {
        let dir_name = req.dir.clone().unwrap_or_else(|| "archive".into());
        if dir_name.is_empty() || dir_name.contains("..") || dir_name.starts_with('/') {
            return Err(super::err(format!("bad archive directory {dir_name:?}")));
        }
        let today = self.today;
        let roots = self.config.entry_roots();
        let list = self.entries_list(&ListFilter::default(), SortKey::Id);
        let mut plan = Plan::default();
        let mut todos = Vec::new();
        for e in list {
            if !is_todo_kind(self, &e.kind) {
                continue;
            }
            let Some(facts) = self.entry_facts(&e.id) else { continue };
            let mut status = None;
            let mut done_on: Option<Date> = None;
            for f in &facts {
                match f.relation.as_str() {
                    "todo" => status = f.args.get(1).and_then(Term::as_text).map(str::to_string).or(status),
                    "meta" if f.args.get(1).and_then(Term::as_text) == Some("status") && status.is_none() => {
                        status = f.args.get(2).and_then(Term::as_text).map(str::to_string)
                    }
                    _ => {}
                }
            }
            // Completions (`done-on` is derived by helia-build, not an elab fact).
            let q = format!("?D -: done-on {} ?D", crate::edit::str_lit(e.id.as_str()));
            if let Ok(rows) = self.query(&q) {
                for r in rows.rows {
                    if let Some(Term::Date(d)) = r.first() {
                        done_on = Some(done_on.map_or(*d, |x: Date| x.max(*d)));
                    }
                }
            }
            let Some(status) = status.filter(|s| s == "done" || s == "cancelled") else { continue };
            let date = done_on
                .or_else(|| e.date.as_deref().and_then(|d| d.get(..10)).and_then(|d| d.parse().ok()))
                .or_else(|| e.mtime.map(|s| Date::from_days((s / 86400) as i64)));
            if let Some(n) = req.older_than_days {
                match date {
                    Some(d) if today.to_days() - d.to_days() >= n as i64 => {}
                    _ => continue,
                }
            }
            let Some(path) = self.entry_file(&e.id) else { continue };
            let root = roots.iter().filter(|r| path.starts_with(r)).max_by_key(|r| r.as_str().len()).cloned();
            let Some(root) = root else { continue };
            let archive_dir = root.join(&dir_name);
            let in_archive = path.starts_with(&archive_dir);
            let tagged = e.tags.iter().any(|t| t == "archived");
            let want_move = matches!(req.mode, ArchiveMode::Move | ArchiveMode::Both) && !in_archive;
            let want_tag = matches!(req.mode, ArchiveMode::Tag | ArchiveMode::Both) && !tagged;
            if !want_move && !want_tag {
                continue;
            }
            let (_, text) = self.structure_text(&e.id, req.dry_run)?;
            let mut after = text.clone();
            let mut did_tag = false;
            if want_tag {
                match add_tag(&text, "archived") {
                    Some(t) => {
                        after = t;
                        did_tag = true;
                    }
                    None => plan.warnings.push(format!("`{}`: `tags:` is not a list literal; not tagged", e.id)),
                }
            }
            let to: Option<Utf8PathBuf> = want_move.then(|| archive_dir.join(path.file_name().unwrap_or("x.hel")));
            let id = EntryId::new(e.id.as_str());
            match &to {
                Some(to) => plan.changes.push(Change::Move {
                    from: path.clone(),
                    to: to.clone(),
                    id: id.clone(),
                    before: text.clone(),
                    after: after.clone(),
                }),
                None if after != text => plan.changes.push(Change::Modify {
                    path: path.clone(),
                    id: id.clone(),
                    before: text.clone(),
                    after,
                }),
                None => continue,
            }
            todos.push(ArchivedTodo {
                id: e.id.to_string(),
                title: e.title.clone(),
                status,
                date: date.map(|d| d.to_string()),
                from: path.to_string(),
                to: to.map(|t| t.to_string()),
                tagged: did_tag,
            });
        }
        let mut rep = self.finish_plan("archive", plan, req.dry_run)?;
        rep.todos = todos;
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::add_tag;

    #[test]
    fn tags() {
        assert_eq!(
            add_tag("#helia.meta(title: [A], tags: (\"x\",))\n", "archived").unwrap(),
            "#helia.meta(title: [A], tags: (\"x\", \"archived\"))\n"
        );
        assert_eq!(
            add_tag("#helia.meta(title: [A], tags: (\"x\", \"y\"))\n", "archived").unwrap(),
            "#helia.meta(title: [A], tags: (\"x\", \"y\", \"archived\"))\n"
        );
        assert_eq!(
            add_tag("#helia.meta(title: [A], tags: ())\n", "archived").unwrap(),
            "#helia.meta(title: [A], tags: (\"archived\",))\n"
        );
        assert_eq!(
            add_tag("#helia.meta(title: [A])\n", "archived").unwrap(),
            "#helia.meta(title: [A], tags: (\"archived\",))\n"
        );
        assert!(add_tag("#helia.meta(title: [A], tags: t)\n", "archived").is_none());
    }
}
