//! Indexed relations and the fact store.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use helia_core::{Fact, Hash, RelationHash, StableHash, Symbol, Term};
use indexmap::IndexSet;
use rustc_hash::{FxBuildHasher, FxHashMap};
use smallvec::SmallVec;

use crate::ops::Key;

/// A tuple of a relation.
pub(crate) type Row = SmallVec<[Term; 4]>;

type ColIndex = FxHashMap<Key, Vec<u32>>;

/// A set of rows with lazily built per-column indexes.
///
/// Indexes are built on first lookup of a column (behind a lock, so shared
/// references can build them) and maintained on append.
#[derive(Default)]
pub(crate) struct Relation {
    rows: IndexSet<Row, FxBuildHasher>,
    indexes: RwLock<FxHashMap<usize, Arc<ColIndex>>>,
}

impl Clone for Relation {
    fn clone(&self) -> Self {
        Relation { rows: self.rows.clone(), indexes: RwLock::new(self.indexes.read().expect("lock").clone()) }
    }
}

impl Relation {
    pub(crate) fn len(&self) -> usize {
        self.rows.len()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
    pub(crate) fn contains(&self, row: &Row) -> bool {
        self.rows.contains(row)
    }
    pub(crate) fn rows(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter()
    }
    pub(crate) fn row(&self, i: u32) -> &Row {
        &self.rows[i as usize]
    }

    /// Insert; returns true when new. Maintains existing indexes.
    pub(crate) fn insert(&mut self, row: Row) -> bool {
        let (i, new) = self.rows.insert_full(row);
        if new {
            let row = &self.rows[i];
            let idx = self.indexes.get_mut().expect("lock");
            for (col, index) in idx.iter_mut() {
                if let Some(t) = row.get(*col) {
                    Arc::make_mut(index).entry(Key::of(t)).or_default().push(i as u32);
                }
            }
        }
        new
    }

    /// Remove; returns true when present. Drops indexes (positions shift).
    pub(crate) fn remove(&mut self, row: &Row) -> bool {
        let removed = self.rows.swap_remove(row);
        if removed {
            self.indexes.get_mut().expect("lock").clear();
        }
        removed
    }

    /// Positions of rows whose column `col` unifies with `key`.
    pub(crate) fn index(&self, col: usize) -> Arc<ColIndex> {
        if let Some(ix) = self.indexes.read().expect("lock").get(&col) {
            return ix.clone();
        }
        let mut ix: ColIndex = FxHashMap::default();
        for (i, row) in self.rows.iter().enumerate() {
            if let Some(t) = row.get(col) {
                ix.entry(Key::of(t)).or_default().push(i as u32);
            }
        }
        let ix = Arc::new(ix);
        self.indexes.write().expect("lock").insert(col, ix.clone());
        ix
    }
}

#[derive(Clone)]
struct StoredRelation {
    rel: Relation,
    /// XOR of the per-fact hashes: order-independent and incrementally
    /// maintainable on both insert and remove.
    acc: [u8; 32],
}

fn fact_hash(rel: &Symbol, args: &Row) -> [u8; 32] {
    let body = (rel.as_str(), args.as_slice()).stable_hash();
    *body.as_bytes()
}

fn xor(acc: &mut [u8; 32], h: &[u8; 32]) {
    for (a, b) in acc.iter_mut().zip(h) {
        *a ^= b;
    }
}

/// The fact database: one indexed set of tuples per relation.
///
/// Each relation carries a [`RelationHash`] that depends only on its set of
/// facts (not on insertion order) and is maintained incrementally, so memo
/// keys of queries can be computed without rescanning.
#[derive(Default, Clone)]
pub struct FactStore {
    rels: BTreeMap<Symbol, StoredRelation>,
}

impl FactStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert a fact. Returns `true` if it was not already present.
    pub fn insert(&mut self, f: Fact) -> bool {
        let h = fact_hash(&f.relation, &f.args);
        let entry =
            self.rels.entry(f.relation).or_insert_with(|| StoredRelation { rel: Relation::default(), acc: [0; 32] });
        let new = entry.rel.insert(f.args);
        if new {
            xor(&mut entry.acc, &h);
        }
        new
    }

    /// Remove a fact. Returns `true` if it was present.
    pub fn remove(&mut self, f: &Fact) -> bool {
        let Some(entry) = self.rels.get_mut(&f.relation) else { return false };
        let removed = entry.rel.remove(&f.args);
        if removed {
            xor(&mut entry.acc, &fact_hash(&f.relation, &f.args));
            if entry.rel.is_empty() {
                self.rels.remove(&f.relation);
            }
        }
        removed
    }

    /// Replace the facts contributed by one entry: removes `old \ new` and
    /// inserts `new \ old`, so relations whose facts did not change keep
    /// their hash (and their indexes).
    pub fn replace_entry_facts(&mut self, old: &[Fact], new: &[Fact]) {
        let new_set: std::collections::HashSet<&Fact> = new.iter().collect();
        let old_set: std::collections::HashSet<&Fact> = old.iter().collect();
        for f in old {
            if !new_set.contains(f) {
                self.remove(f);
            }
        }
        for f in new {
            if !old_set.contains(f) {
                self.insert(f.clone());
            }
        }
    }

    /// Order-independent digest of a relation's facts and their count
    /// (what [`FactStore::relation_hash`] hashes).
    pub fn relation_digest(&self, rel: &Symbol) -> ([u8; 32], u64) {
        match self.rels.get(rel) {
            Some(r) => (r.acc, r.rel.len() as u64),
            None => ([0; 32], 0),
        }
    }

    /// Order-independent hash of the current contents of `rel`. An empty or
    /// unknown relation has a fixed hash that depends only on its name.
    pub fn relation_hash(&self, rel: &Symbol) -> RelationHash {
        let (acc, n) = match self.rels.get(rel) {
            Some(r) => (r.acc, r.rel.len() as u64),
            None => ([0; 32], 0),
        };
        RelationHash(Hash::of_parts([b"fx-datalog-rel-v1".as_slice(), rel.as_str().as_bytes(), &acc, &n.to_le_bytes()]))
    }

    /// Names of all non-empty relations, sorted.
    pub fn relations(&self) -> impl Iterator<Item = &Symbol> {
        self.rels.keys()
    }

    /// Facts of `rel`, in unspecified (but deterministic for a given
    /// sequence of mutations) order.
    pub fn facts<'a>(&'a self, rel: &'a Symbol) -> impl Iterator<Item = Fact> + 'a {
        self.rels
            .get(rel)
            .into_iter()
            .flat_map(move |r| r.rel.rows().map(move |row| Fact { relation: rel.clone(), args: row.clone() }))
    }

    /// Does the store contain `f`?
    pub fn contains(&self, f: &Fact) -> bool {
        self.rels.get(&f.relation).is_some_and(|r| r.rel.contains(&f.args))
    }

    /// Number of facts in `rel`.
    pub fn len_of(&self, rel: &Symbol) -> usize {
        self.rels.get(rel).map_or(0, |r| r.rel.len())
    }

    /// Total number of facts.
    pub fn len(&self) -> usize {
        self.rels.values().map(|r| r.rel.len()).sum()
    }

    /// True when the store holds no facts.
    pub fn is_empty(&self) -> bool {
        self.rels.is_empty()
    }

    pub(crate) fn relation(&self, rel: &Symbol) -> Option<&Relation> {
        self.rels.get(rel).map(|r| &r.rel)
    }
}

impl Extend<Fact> for FactStore {
    fn extend<T: IntoIterator<Item = Fact>>(&mut self, iter: T) {
        for f in iter {
            self.insert(f);
        }
    }
}

impl FromIterator<Fact> for FactStore {
    fn from_iter<T: IntoIterator<Item = Fact>>(iter: T) -> Self {
        let mut s = FactStore::new();
        s.extend(iter);
        s
    }
}

impl std::fmt::Debug for FactStore {
    /// Facts in the text format, sorted (deterministic).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut lines: Vec<String> = Vec::new();
        for (rel, r) in &self.rels {
            for row in r.rel.rows() {
                lines.push(crate::textfmt::format_fact(&Fact { relation: rel.clone(), args: row.clone() }));
            }
        }
        lines.sort();
        f.debug_list().entries(lines).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use helia_core::EntryId;

    fn tag(e: &str, t: &str) -> Fact {
        Fact::new("tag", [Term::Entry(EntryId::new(e)), Term::str(t)])
    }

    #[test]
    fn hash_is_order_independent_and_incremental() {
        let mut a = FactStore::new();
        let mut b = FactStore::new();
        let empty = a.relation_hash(&"tag".into());
        a.insert(tag("x", "1"));
        a.insert(tag("y", "2"));
        b.insert(tag("y", "2"));
        b.insert(tag("x", "1"));
        assert_eq!(a.relation_hash(&"tag".into()), b.relation_hash(&"tag".into()));
        assert!(!a.insert(tag("x", "1")));
        a.remove(&tag("x", "1"));
        a.remove(&tag("y", "2"));
        assert_eq!(a.relation_hash(&"tag".into()), empty);
        assert_eq!(a.relations().count(), 0);
    }

    #[test]
    fn replace_entry_facts_diffs() {
        let mut s = FactStore::new();
        s.insert(tag("x", "1"));
        s.insert(Fact::new("title", [Term::Entry(EntryId::new("x")), Term::str("T")]));
        let title_hash = s.relation_hash(&"title".into());
        let tag_hash = s.relation_hash(&"tag".into());
        s.replace_entry_facts(
            &[tag("x", "1"), Fact::new("title", [Term::Entry(EntryId::new("x")), Term::str("T")])],
            &[tag("x", "2"), Fact::new("title", [Term::Entry(EntryId::new("x")), Term::str("T")])],
        );
        assert_eq!(s.relation_hash(&"title".into()), title_hash);
        assert_ne!(s.relation_hash(&"tag".into()), tag_hash);
        assert!(s.contains(&tag("x", "2")));
        assert!(!s.contains(&tag("x", "1")));
    }

    #[test]
    fn index_survives_insert_and_rebuilds_after_remove() {
        let mut r = Relation::default();
        r.insert(Row::from_vec(vec![Term::str("a"), Term::Int(1)]));
        assert_eq!(r.index(0).get(&Key::Text("a".into())).map(Vec::len), Some(1));
        r.insert(Row::from_vec(vec![Term::str("a"), Term::Int(2)]));
        assert_eq!(r.index(0).get(&Key::Text("a".into())).map(Vec::len), Some(2));
        r.remove(&Row::from_vec(vec![Term::str("a"), Term::Int(1)]));
        let ix = r.index(0);
        let pos = ix.get(&Key::Text("a".into())).unwrap();
        assert_eq!(r.row(pos[0])[1], Term::Int(2));
    }
}
