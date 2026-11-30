//! Generated tag pages (`[tags] pages = true`).
//!
//! Every tag some entry carries gets a page `<prefix><tag>` unless an entry
//! of that ID exists (a hand-written tag page always wins). The page is a
//! virtual entry with generated source: the project's tag kind applied to
//! `title` and `name`, so the kind decides what the page lists. Its
//! visibility is that of one of the entries carrying the tag, the lowest in
//! the order of the levels: a tag only private entries carry never reaches
//! a public build, not even its name, and a profile writes a tag's page only
//! if it writes an entry carrying the tag.
//!
//! Like wrapped external pages (`crate::external`), the set is known only
//! after a first pass (the tags are facts), so `analyze` syncs it and reruns
//! the first pass when it changed; `rebuild_slots` keeps the slots.

use std::collections::BTreeMap;
use std::sync::Arc;

use helia_core::{EntryId, Hash, Term};
use parking_lot::Mutex;

use crate::project::{Origin, Project, Slot};

/// The generated source of the page of `tag`.
fn source(kind_module: &str, kind: &str, tag: &str, visibility: &str) -> String {
    let q = |s: &str| serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into());
    format!(
        "// Generated: the page of the tag {tag:?} (`[tags] pages`); write an entry of this ID to replace it.\n\
         #import {module}: {kind}\n\
         #show: {kind}\n\
         #helia.meta(title: {title}, name: {name}, visibility: {vis})\n",
        module = q(kind_module),
        title = q(tag),
        name = q(tag),
        vis = q(visibility),
    )
}

/// Whether a tag page takes the level `a` over `b`: `a` is strictly below
/// `b`, or the two are unrelated and `a` comes first (so the choice does not
/// depend on the order the entries are visited in). An unknown level (no
/// profile writes it) never wins.
fn lower(config: &helia_core::config::Config, a: &str, b: &str) -> bool {
    let levels = config.visibility_levels();
    let rank = |l: &str| levels.iter().position(|x| x == l);
    match (rank(a), rank(b)) {
        (Some(ra), Some(rb)) => a != b && !config.visibility_le(b, a) && (config.visibility_le(a, b) || ra < rb),
        (Some(_), None) => true,
        _ => false,
    }
}

impl Project {
    /// After a first pass: the tag pages the project's tags call for. Returns
    /// whether the set changed (the caller runs the first pass again).
    pub(crate) fn sync_tag_pages(&mut self) -> bool {
        let cfg = &self.config.tags;
        let mut next: BTreeMap<EntryId, (Arc<str>, Hash)> = BTreeMap::new();
        if cfg.pages {
            // tag -> the lowest level among the entries carrying it
            let mut tags: BTreeMap<String, String> = BTreeMap::new();
            for s in self.slots.values() {
                if s.is_base() || s.origin == Origin::TagPage {
                    continue;
                }
                let Some(p) = s.p1() else { continue };
                for f in p.facts.iter() {
                    if f.relation.as_str() == "tag"
                        && let Some(Term::Str(t)) = f.args.get(1)
                        && !t.is_empty()
                    {
                        let v = tags.entry(t.to_string()).or_insert_with(|| p.visibility.clone());
                        if lower(&self.config, &p.visibility, v) {
                            *v = p.visibility.clone();
                        }
                    }
                }
            }
            for (tag, visibility) in tags {
                let id = EntryId::new(format!("{}{tag}", cfg.prefix).as_str());
                // a hand-written page wins
                if self.slots.get(&id).is_some_and(|s| s.origin != Origin::TagPage) {
                    continue;
                }
                let src = source(&cfg.kind_module, &cfg.kind, &tag, &visibility);
                let hash = Hash::of(src.as_bytes());
                next.insert(id, (Arc::from(src), hash));
            }
        }
        if next == self.tag_pages {
            return false;
        }
        self.tag_pages = next;
        self.rebuild_slots();
        true
    }

    /// The generated tag pages as slots (called by `rebuild_slots`, after the
    /// project's own entries: an ID they take is skipped).
    pub(crate) fn add_tag_page_slots(&self, slots: &mut BTreeMap<EntryId, Slot>, old: &mut BTreeMap<EntryId, Slot>) {
        for (id, (src, hash)) in &self.tag_pages {
            if slots.contains_key(id) {
                continue;
            }
            let slot = match old.remove(id) {
                Some(s) if s.origin == Origin::TagPage && s.source_hash == *hash => s,
                prev => {
                    let (p1, p2, render) =
                        prev.map(|s| (s.p1.into_inner(), s.p2.into_inner(), s.render.into_inner())).unwrap_or_default();
                    Slot {
                        id: id.clone(),
                        origin: Origin::TagPage,
                        prescan: crate::prescan::prescan(src),
                        source: src.clone(),
                        source_hash: *hash,
                        bibliography: None,
                        mtime: None,
                        p1: Mutex::new(p1),
                        p2: Mutex::new(p2),
                        render: Mutex::new(render),
                    }
                }
            };
            slots.insert(id.clone(), slot);
        }
    }

    /// IDs of the generated tag pages.
    pub fn tag_pages(&self) -> Vec<EntryId> {
        self.tag_pages.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::source;

    #[test]
    fn source_quotes_the_tag() {
        let s = source("tag-kind", "tag", "c\"++", "public");
        assert!(s.contains("#import \"tag-kind\": tag"));
        assert!(s.contains("title: \"c\\\"++\", name: \"c\\\"++\", visibility: \"public\""), "{s}");
    }
}
