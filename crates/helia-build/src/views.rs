//! Per-profile views of the fact database.
//!
//! Queries evaluated while building a page under a profile see only the
//! facts of entries visible under that profile, plus the base library and
//! the bibliography (profile isolation: a public page's query must not list private
//! entries). A fact naming any entry the profile does not include (`link(a, b)`
//! from a public `a` to a private `b`) is left out too, so no query can reach
//! a private entry's ID through a public one. Each view is its own [`FactStore`], maintained incrementally
//! from the per-entry fact sets the global store is built from, so its
//! relation hashes (and therefore query memo keys and the engine's
//! derived-relation cache) behave exactly like the global store's.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use helia_core::{EntryId, Fact, Hash};
use helia_datalog::FactStore;

use crate::ctx::ProfileCtx;
use crate::project::Project;

/// One profile's view: the facts of the entries it includes, reference
/// counted like the global store (two entries may emit the same fact).
#[derive(Default)]
pub(crate) struct FactView {
    /// Hash of the included entries the filtered facts were computed for.
    included: Option<Hash>,
    store: Arc<FactStore>,
    applied: HashMap<EntryId, (Hash, Arc<Vec<Fact>>)>,
    refs: HashMap<Fact, u32>,
}

impl FactView {
    fn diff(&mut self, old: &[Fact], new: &[Fact]) {
        let old_set: HashSet<&Fact> = old.iter().collect();
        let new_set: HashSet<&Fact> = new.iter().collect();
        let mut removed = Vec::new();
        for f in old_set.difference(&new_set) {
            if let Some(n) = self.refs.get_mut(*f) {
                *n -= 1;
                if *n == 0 {
                    self.refs.remove(*f);
                    removed.push(*f);
                }
            }
        }
        let mut added = Vec::new();
        for f in new_set.difference(&old_set) {
            let n = self.refs.entry((*f).clone()).or_insert(0);
            *n += 1;
            if *n == 1 {
                added.push(*f);
            }
        }
        if removed.is_empty() && added.is_empty() {
            return;
        }
        let store = Arc::make_mut(&mut self.store);
        for f in removed {
            store.remove(f);
        }
        for f in added {
            store.insert(f.clone());
        }
    }
}

impl Project {
    /// The fact store queries see under `prof`: the facts of entries
    /// visible under the profile, of base-library entries and of
    /// bibliography entries. `None` when that is every entry, in which case
    /// the global store is used directly.
    pub(crate) fn fact_view(&self, prof: &ProfileCtx) -> Option<Arc<FactStore>> {
        let include =
            |id: &EntryId| prof.is_visible(id) || self.slots.get(id).is_none_or(|s| s.is_base() || s.is_bib());
        if self.applied.keys().all(include) {
            return None;
        }
        // Which facts survive depends on every entry they name, not only on
        // the entry emitting them: a change of the included set starts over.
        let mut included: Vec<&EntryId> = prof.visible.iter().collect();
        included.sort();
        let included = Some(crate::deps::h(&included));
        let mut views = self.views.lock();
        let v = views.entry(prof.view_key.clone()).or_default();
        if v.included != included {
            *v = FactView { included, ..FactView::default() };
        }
        let keep = |f: &Fact| names_only(f, &|e| !self.slots.contains_key(e) || include(e));
        let stale: Vec<EntryId> =
            v.applied.keys().filter(|id| !self.applied.contains_key(*id) || !include(id)).cloned().collect();
        for id in stale {
            if let Some((_, old)) = v.applied.remove(&id) {
                v.diff(&old, &[]);
            }
        }
        for (id, (hh, facts)) in &self.applied {
            if !include(id) {
                continue;
            }
            match v.applied.get(id) {
                Some((old_h, _)) if old_h == hh => {}
                other => {
                    let old = other.map(|(_, f)| f.clone()).unwrap_or_default();
                    let facts: Arc<Vec<Fact>> = if facts.iter().all(keep) {
                        facts.clone()
                    } else {
                        Arc::new(facts.iter().filter(|f| keep(f)).cloned().collect())
                    };
                    v.diff(&old, &facts);
                    v.applied.insert(id.clone(), (*hh, facts));
                }
            }
        }
        Some(v.store.clone())
    }
}

/// Whether every entry `f` names after its first argument (the entry
/// stating it) is `allowed`. Metadata naming an entry by a plain string
/// (`phd-advisor: "someone"`, an `entry-ref` field) names it too; tag values
/// do not (a tag may share its name with an unrelated entry).
pub(crate) fn names_only(f: &Fact, allowed: &dyn Fn(&EntryId) -> bool) -> bool {
    f.args.iter().skip(1).all(|t| match t {
        helia_core::Term::Entry(e) => allowed(e),
        helia_core::Term::Str(s) if f.relation.as_str() != "tag" => allowed(&EntryId::new(s)),
        _ => true,
    })
}
