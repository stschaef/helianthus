//! Ranking for completion. The server filters and orders candidates itself
//! and sends the best few, marked incomplete, so the editor asks again as
//! the prefix grows: a project of thousands of entries never crosses the
//! wire whole, and the order is the server's, not the editor's.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use camino::Utf8Path;
use lsp_types as lt;
use typst_syntax::SyntaxNode;

use crate::backend::EntryRow;
use crate::links::LinkTypeRow;
use crate::syntax::{self, CCtx, Via};
use crate::text::LineIndex;

/// How many candidates a completion sends.
pub const LIMIT: usize = 50;

/// What the position wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    /// A link or transclusion target: notes first, then references and
    /// the rest; no base library entries.
    Entry,
    /// A citation: references only.
    Reference,
    /// An import or include: macro modules and base library entries first.
    Module,
}

/// The entries of the project, with what ranking needs precomputed.
pub struct Catalog {
    pub rows: Vec<EntryRow>,
    lower_id: Vec<String>,
    lower_title: Vec<String>,
    /// Every tag with the number of entries carrying it, most used first.
    pub tags: Vec<(String, usize)>,
}

impl Catalog {
    pub fn new(rows: Vec<EntryRow>) -> Catalog {
        let lower_id = rows.iter().map(|r| r.id.to_lowercase()).collect();
        let lower_title = rows.iter().map(|r| r.title.to_lowercase()).collect();
        let mut counts: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for r in &rows {
            for t in &r.tags {
                *counts.entry(t.as_str()).or_default() += 1;
            }
        }
        let mut tags: Vec<(String, usize)> = counts.into_iter().map(|(t, n)| (t.to_string(), n)).collect();
        tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Catalog { rows, lower_id, lower_title, tags }
    }
}

/// Where the completion happens.
pub struct Here<'a> {
    pub want: Want,
    /// The text typed so far.
    pub query: &'a str,
    /// The directory of the entry being edited.
    pub dir: Option<&'a Utf8Path>,
    /// The entry being edited, left out of the candidates.
    pub id: Option<&'a str>,
    /// Entries this one already links to.
    pub linked: &'a HashSet<String>,
}

/// What completion needs from the project, as of its last change: the
/// entries and the registered link types.
#[derive(Clone)]
pub struct Snapshot {
    pub catalog: Arc<Catalog>,
    pub link_types: Arc<Vec<LinkTypeRow>>,
}

/// The snapshot shared by the server, which builds it, and the router,
/// which answers completions from it while the server is busy compiling.
#[derive(Default)]
pub struct Shared {
    snapshot: RwLock<Option<Snapshot>>,
}

impl Shared {
    pub fn get(&self) -> Option<Snapshot> {
        self.snapshot.read().ok()?.clone()
    }
    pub fn set(&self, s: Option<Snapshot>) {
        if let Ok(mut w) = self.snapshot.write() {
            *w = s;
        }
    }
}

/// An open document as completion sees it.
pub struct View<'a> {
    pub text: &'a str,
    pub tree: &'a SyntaxNode,
    pub index: &'a LineIndex,
    pub path: Option<&'a Utf8Path>,
    pub id: Option<&'a str>,
}

impl View<'_> {
    fn edit(&self, r: Range<usize>, new_text: String) -> Option<lt::CompletionTextEdit> {
        Some(lt::CompletionTextEdit::Edit(lt::TextEdit { range: self.index.range(self.text, r), new_text }))
    }
}

/// Completions at `off` (in context `ctx`) answerable from the snapshot
/// alone: entry IDs after `@` and in entry functions and imports, local
/// labels, link schemes and tags. `None` for what needs the compiler (a
/// kind's fields and values, another entry's labels).
pub fn answer(view: &View, off: usize, ctx: &CCtx, snap: &Snapshot) -> Option<lt::CompletionList> {
    let mut items: Vec<lt::CompletionItem> = Vec::new();
    match ctx {
        CCtx::Ref { prefix, start } if !prefix.contains(':') => {
            for (l, _) in syntax::labels(view.tree).into_iter().filter(|(l, _)| l.starts_with(prefix.as_str())) {
                items.push(lt::CompletionItem {
                    label: l.clone(),
                    kind: Some(lt::CompletionItemKind::REFERENCE),
                    detail: Some("label in this entry".into()),
                    sort_text: Some(format!("0{l}")),
                    text_edit: view.edit(*start..off, l),
                    ..Default::default()
                });
            }
            items.extend(entry_items(view, &snap.catalog, Want::Entry, prefix, *start..off));
        }
        CCtx::EntryStr { via, range, prefix } => {
            if matches!(via, Via::Url | Via::Link) {
                // Schemes that fit what is typed (`do` for `doi:`), after the entries.
                for t in snap.link_types.iter().filter(|t| *via == Via::Url || t.scheme.starts_with(prefix.as_str())) {
                    let (detail, docs) = crate::links::detail(t);
                    items.push(lt::CompletionItem {
                        label: format!("{}:", t.scheme),
                        kind: Some(lt::CompletionItemKind::MODULE),
                        detail: Some(detail),
                        documentation: (!docs.is_empty()).then_some(lt::Documentation::MarkupContent(
                            lt::MarkupContent { kind: lt::MarkupKind::Markdown, value: docs },
                        )),
                        sort_text: Some(format!("2{}", t.scheme)),
                        text_edit: view.edit(range.clone(), format!("{}:", t.scheme)),
                        ..Default::default()
                    });
                }
                if *via == Via::Url {
                    return Some(lt::CompletionList { is_incomplete: false, items });
                }
            }
            let want = match via {
                Via::Cite => Want::Reference,
                Via::Import | Via::Include => Want::Module,
                _ => Want::Entry,
            };
            items.extend(entry_items(view, &snap.catalog, want, prefix, range.clone()));
        }
        // Every tag in use, those of the neighbouring entries and the most
        // used first, less those already here.
        CCtx::MetaValue { field, range, quoted } if field == "tags" => {
            let typed = view.text.get(range.start..off).unwrap_or("");
            let cat = &snap.catalog;
            let taken = syntax::meta_list_values(view.tree, "tags");
            let dir = view.path.and_then(Utf8Path::parent);
            let mut near: HashMap<&str, usize> = HashMap::new();
            for r in cat.rows.iter().filter(|r| dir.is_some() && r.path.as_deref().and_then(Utf8Path::parent) == dir) {
                for t in &r.tags {
                    *near.entry(t.as_str()).or_default() += 1;
                }
            }
            let ranked = rank_values(&cat.tags, typed, &taken, |t| near.get(t).copied().unwrap_or(0));
            for (n, (t, uses)) in ranked.into_iter().enumerate() {
                items.push(lt::CompletionItem {
                    label: t.clone(),
                    kind: Some(lt::CompletionItemKind::ENUM_MEMBER),
                    detail: Some(format!("{uses} {}", if *uses == 1 { "entry" } else { "entries" })),
                    sort_text: Some(format!("{n:04}")),
                    filter_text: Some(format!("{typed}{t}")),
                    text_edit: view.edit(range.clone(), if *quoted { t.clone() } else { format!("\"{t}\"") }),
                    ..Default::default()
                });
            }
        }
        _ => return None,
    }
    // Ranked and cut: the editor must ask again as the prefix grows.
    Some(lt::CompletionList { is_incomplete: true, items })
}

/// The best entries for `query` at a position wanting `want`, ranked,
/// each replacing `range` with its ID.
fn entry_items(view: &View, cat: &Catalog, want: Want, query: &str, range: Range<usize>) -> Vec<lt::CompletionItem> {
    let linked: HashSet<String> = syntax::link_refs(view.tree)
        .into_iter()
        .map(|l| l.target.split(':').next().unwrap_or_default().to_string())
        .collect();
    let here = Here { want, query, dir: view.path.and_then(Utf8Path::parent), id: view.id, linked: &linked };
    rank_entries(cat, &here)
        .into_iter()
        .enumerate()
        .map(|(n, i)| {
            let r = &cat.rows[i];
            lt::CompletionItem {
                label: r.id.clone(),
                kind: Some(lt::CompletionItemKind::FILE),
                detail: Some(if r.title.is_empty() { r.kind.clone() } else { format!("{} ({})", r.title, r.kind) }),
                sort_text: Some(format!("1{n:04}")),
                // The server has matched already: let the typed text pass any
                // client-side filter.
                filter_text: Some(format!("{query}{}", r.id)),
                text_edit: view.edit(range.clone(), r.id.clone()),
                ..Default::default()
            }
        })
        .collect()
}

/// The best candidates for `here`, best first, as indices into `cat.rows`.
pub fn rank_entries(cat: &Catalog, here: &Here) -> Vec<usize> {
    let q = here.query.to_lowercase();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut scored: Vec<(i32, usize)> = Vec::new();
    for (i, r) in cat.rows.iter().enumerate() {
        let base = r.id.starts_with("@base/");
        match here.want {
            Want::Reference if r.kind != "reference" => continue,
            Want::Entry | Want::Reference if base => continue,
            _ => {}
        }
        if here.id == Some(r.id.as_str()) {
            continue;
        }
        let Some(m) = (if q.is_empty() { Some(0) } else { match_score(&q, &cat.lower_id[i], &cat.lower_title[i]) })
        else {
            continue;
        };
        let mut s = m + kind_weight(here.want, r, base);
        if let (Some(dir), Some(p)) = (here.dir, r.path.as_deref())
            && p.parent() == Some(dir)
        {
            s += 40;
        }
        if here.linked.contains(&r.id) {
            s += 30;
        }
        if let Some(m) = r.mtime {
            let age = now.saturating_sub(m);
            s += if age < 2 * 86_400 {
                30
            } else if age < 14 * 86_400 {
                15
            } else {
                0
            };
        }
        // Between equals, the shorter ID.
        s -= (r.id.len() / 8) as i32;
        scored.push((s, i));
    }
    let n = scored.len().min(LIMIT);
    if n < scored.len() {
        scored.select_nth_unstable_by(n, |a, b| b.0.cmp(&a.0));
        scored.truncate(n);
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| cat.rows[a.1].id.cmp(&cat.rows[b.1].id)));
    scored.into_iter().map(|(_, i)| i).collect()
}

/// The best of `values` (value and use count) for `query`, best first,
/// leaving out `taken`; `near` counts a value's uses close by (in the
/// entries beside this one), which count for more.
pub fn rank_values<'a>(
    values: &'a [(String, usize)],
    query: &str,
    taken: &[String],
    near: impl Fn(&str) -> usize,
) -> Vec<&'a (String, usize)> {
    let q = query.to_lowercase();
    let mut scored: Vec<(i32, &(String, usize))> = values
        .iter()
        .filter(|(v, _)| !taken.contains(v))
        .filter_map(|e| {
            let m = if q.is_empty() { 0 } else { match_score(&q, &e.0.to_lowercase(), "")? };
            Some((m + (e.1.min(200) as i32) / 4 + 15 * near(&e.0).min(10) as i32, e))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));
    scored.into_iter().take(LIMIT).map(|(_, e)| e).collect()
}

/// Keep the items of a short fixed list (fields, enum values) that fit
/// `query`, best first, otherwise in their given order.
pub fn filter_fixed<T>(items: Vec<T>, query: &str, name: impl Fn(&T) -> &str) -> Vec<T> {
    let q = query.to_lowercase();
    let mut scored: Vec<(i32, usize, T)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let m = if q.is_empty() { 0 } else { match_score(&q, &name(&t).to_lowercase(), "")? };
            Some((m, i, t))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, t)| t).collect()
}

fn kind_weight(want: Want, r: &EntryRow, base: bool) -> i32 {
    match want {
        Want::Reference => 0,
        Want::Module => {
            let macros = r.id.ends_with("macros") || r.path.as_deref().is_some_and(|p| p.as_str().contains("/macros/"));
            if macros || base { 60 } else { 0 }
        }
        Want::Entry => match r.kind.as_str() {
            "reference" => 25,
            "person" => 15,
            "institution" | "venue" | "tag" | "widget" | "index" | "extern-preamble" => 0,
            _ => 60,
        },
    }
}

/// How well `q` (lowercase, non-empty) matches an entry by its lowercase
/// ID and title; `None` when it does not match.
fn match_score(q: &str, id: &str, title: &str) -> Option<i32> {
    if id == q {
        return Some(1000);
    }
    if id.starts_with(q) {
        return Some(900);
    }
    if !title.is_empty() && title.starts_with(q) {
        return Some(850);
    }
    fn words(s: &str) -> Vec<&str> {
        s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect()
    }
    let id_words = words(id);
    let title_words = words(title);
    if id_words.iter().chain(&title_words).any(|w| w.starts_with(q)) {
        return Some(700);
    }
    // Prefixes of consecutive words: `binse` for binary-search-tree,
    // `dlc` for dependent-lambek-calculus.
    if word_prefixes(q, &id_words) || word_prefixes(q, &title_words) {
        return Some(650);
    }
    if id.contains(q) || title.contains(q) {
        return Some(500);
    }
    subsequence(q, id).map(|gaps| 300 - gaps.min(200) as i32)
}

/// Whether `q` splits into non-empty prefixes of words of `words`, in
/// order, starting at some word and skipping none after it.
fn word_prefixes(q: &str, words: &[&str]) -> bool {
    fn go(q: &str, words: &[&str]) -> bool {
        if q.is_empty() {
            return true;
        }
        let Some((w, rest)) = words.split_first() else { return false };
        let common = q.chars().zip(w.chars()).take_while(|(a, b)| a == b).count();
        (1..=common).rev().any(|k| {
            let cut = q.char_indices().nth(k).map_or(q.len(), |(i, _)| i);
            go(&q[cut..], rest)
        })
    }
    q.chars().count() >= 2 && (0..words.len()).any(|i| go(q, &words[i..]))
}

/// The characters of `q` in order in `s`: the number of skipped
/// characters between the first and last match, or `None`.
fn subsequence(q: &str, s: &str) -> Option<usize> {
    let mut it = s.chars();
    let mut gaps = 0;
    let mut started = false;
    for c in q.chars() {
        loop {
            let d = it.next()?;
            if d == c {
                started = true;
                break;
            }
            if started {
                gaps += 1;
            }
        }
    }
    Some(gaps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, title: &str, kind: &str) -> EntryRow {
        EntryRow { id: id.into(), title: title.into(), kind: kind.into(), path: None, tags: vec![], mtime: None }
    }

    fn top(cat: &Catalog, want: Want, q: &str) -> Vec<String> {
        let linked = HashSet::new();
        let here = Here { want, query: q, dir: None, id: None, linked: &linked };
        rank_entries(cat, &here).into_iter().map(|i| cat.rows[i].id.clone()).collect()
    }

    #[test]
    fn matching() {
        assert_eq!(match_score("red", "red-black-tree", "red black tree"), Some(900));
        assert_eq!(match_score("bla", "red-black-tree", "red black tree"), Some(700));
        assert_eq!(match_score("binse", "binary-search-tree", "binary search tree"), Some(650));
        assert_eq!(match_score("dlc", "x", "dependent lambek calculus"), Some(650));
        assert_eq!(match_score("bject", "subobject", ""), Some(500));
        assert!(match_score("sbjct", "subobject", "").is_some());
        assert_eq!(match_score("zzz", "subobject", "subobject"), None);
    }

    #[test]
    fn ranking() {
        let cat = Catalog::new(vec![
            row("tree-rotation", "Rotation of trees", "definition"),
            row("red-black-tree", "Red-Black Tree", "definition"),
            row("redfern-1999", "Balanced trees", "reference"),
            row("@base/note", "Note", "kind"),
        ]);
        assert_eq!(top(&cat, Want::Entry, "red"), ["red-black-tree", "redfern-1999"]);
        assert_eq!(top(&cat, Want::Reference, "red"), ["redfern-1999"]);
        assert_eq!(top(&cat, Want::Entry, "rota"), ["tree-rotation"]);
        assert!(top(&cat, Want::Module, "note").contains(&"@base/note".to_string()));
        assert!(!top(&cat, Want::Entry, "").contains(&"@base/note".to_string()));
    }

    #[test]
    fn values() {
        let vals = vec![("parsing".to_string(), 40), ("category-theory".to_string(), 90), ("paper".to_string(), 3)];
        let got: Vec<&str> = rank_values(&vals, "pa", &[], |_| 0).iter().map(|e| e.0.as_str()).collect();
        assert_eq!(got, ["parsing", "paper"]);
        let got: Vec<&str> =
            rank_values(&vals, "", &["category-theory".into()], |_| 0).iter().map(|e| e.0.as_str()).collect();
        assert_eq!(got, ["parsing", "paper"]);
        // Used beside this entry beats used often.
        let got: Vec<&str> =
            rank_values(&vals, "pa", &[], |t| usize::from(t == "paper") * 3).iter().map(|e| e.0.as_str()).collect();
        assert_eq!(got, ["paper", "parsing"]);
        assert_eq!(filter_fixed(vec!["status", "due", "priority"], "pr", |s| s), ["priority"]);
        assert_eq!(filter_fixed(vec!["status", "due"], "", |s| s), ["status", "due"]);
    }
}
