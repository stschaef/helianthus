//! Programs, rule sets and query execution.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, RwLock};

use rustc_hash::{FxHashMap, FxHashSet};

use helia_core::{ColumnType, Date, Diagnostic, EntryId, Hash, Rows, Shape, Symbol, Term};

use crate::ast::*;
use crate::error::{parse_error, shape_error};
use crate::eval::{Db, check_rule, evaluate, run_rule};
use crate::ops;
use crate::parser::parse_program;
use crate::store::{FactStore, Relation};
use crate::stratify::stratify;

/// Name of the synthetic relation holding a query's answers.
pub(crate) const QUERY_REL: &str = "$query";

/// A parsed and safety-checked Datalog program: zero or more rules and facts,
/// and at most one query.
#[derive(Clone, Debug)]
pub struct Program {
    pub(crate) rules: Vec<Rule>,
    pub(crate) query: Option<Query>,
    /// The query as a rule deriving [`QUERY_REL`] (answer columns followed by
    /// hidden `order by` columns).
    pub(crate) query_rule: Option<Rule>,
    source: Arc<str>,
}

/// Parse a program. Checks syntax and safety (range restriction), but not
/// stratification, which depends on the rule sets the program runs with.
///
/// Errors: `E-DATALOG-PARSE` (with the byte range in the span, the message
/// and a note) and `E-DATALOG-UNSAFE`.
pub fn parse(src: &str) -> Result<Program, Diagnostic> {
    let parsed = parse_program(src)?;
    for r in &parsed.rules {
        check_rule(r)?;
    }
    let query_rule = parsed.query.as_ref().map(query_as_rule);
    if let Some(r) = &query_rule {
        check_rule(r)?;
    }
    Ok(Program { rules: parsed.rules, query: parsed.query, query_rule, source: Arc::from(src) })
}

fn query_as_rule(q: &Query) -> Rule {
    let mut args: Vec<HeadArg> = q.columns.iter().map(|(_, a)| a.clone()).collect();
    for (v, _) in &q.order {
        if !q.columns.iter().any(|(c, _)| *c == q.vars[*v]) {
            args.push(HeadArg::Var(*v));
        }
    }
    Rule { head: Symbol::new(QUERY_REL), args, body: q.body.clone(), vars: q.vars.clone(), range: q.range.clone() }
}

impl Program {
    /// Relations read directly by the bodies of this program's rules and
    /// query (not following rule definitions).
    pub fn reads(&self) -> BTreeSet<Symbol> {
        self.rules
            .iter()
            .chain(self.query_rule.as_ref())
            .flat_map(|r| r.body_atoms().map(|(a, _)| a.rel.clone()))
            .collect()
    }

    /// Does the program itself mention `today`?
    pub fn uses_today(&self) -> bool {
        self.rules.iter().chain(self.query_rule.as_ref()).any(Rule::uses_today)
    }

    /// Relations defined (as rule or fact heads) by this program.
    pub fn rules_defined(&self) -> BTreeSet<Symbol> {
        self.rules.iter().map(|r| r.head.clone()).collect()
    }

    /// Does the program contain a query?
    pub fn has_query(&self) -> bool {
        self.query.is_some()
    }

    /// Result column names of the query (without `?`), if any.
    pub fn columns(&self) -> Vec<Symbol> {
        self.query.iter().flat_map(|q| q.columns.iter().map(|(c, _)| Symbol::new(c))).collect()
    }

    /// The program source.
    pub fn source(&self) -> &str {
        &self.source
    }
}

/// Holds the rule sets (the base prelude and rule sets exported by entries)
/// that every query runs with.
///
/// The engine also caches derived relations of registered rule sets (such as
/// `related`) across runs, keyed on the hashes of their inputs, so many
/// per-entry queries over the same derived relation evaluate it once.
#[derive(Default)]
pub struct Engine {
    rule_sets: BTreeMap<Hash, Arc<Program>>,
    /// Dependency analysis of the registered rule sets, rebuilt when they
    /// change, so per-query planning only walks the query's own rules.
    index: Arc<RuleIndex>,
    /// Query analyses by program source (reset when the rule sets change).
    analyses: RwLock<FxHashMap<Arc<str>, Arc<Analysis>>>,
    /// Read-mostly: parallel queries look up cached relations under a
    /// shared lock.
    cache: RwLock<FxHashMap<Hash, Arc<Relation>>>,
}

/// Dependencies of the relations defined by an engine's registered rule sets.
#[derive(Default)]
struct RuleIndex {
    /// Relations read by the bodies of each head's rules.
    reads: FxHashMap<Symbol, Vec<Symbol>>,
    /// Relations transitively read by each head (including itself).
    closure: FxHashMap<Symbol, BTreeSet<Symbol>>,
    /// Rule sets defining each head.
    sets: FxHashMap<Symbol, Vec<Hash>>,
    /// Heads with a rule that uses `today`.
    today: FxHashSet<Symbol>,
    /// Per head: the input-independent part of its derived-cache key (name,
    /// defining rule sets), whether its closure uses `today`, and the
    /// closure in order.
    derived: FxHashMap<Symbol, (blake3::Hasher, bool, Vec<Symbol>)>,
}

/// Input-independent analysis of a query program under an engine's rule
/// sets: its memo key is this plus the current digests of `reads`.
struct Analysis {
    prefix: blake3::Hasher,
    reads: Vec<Symbol>,
    uses_today: bool,
}

/// Feed the current contents digest of each relation to `h`.
fn digest_relations(h: &mut blake3::Hasher, store: &FactStore, rels: &[Symbol]) {
    for rel in rels {
        let (acc, n) = store.relation_digest(rel);
        h.update(&(rel.as_str().len() as u64).to_le_bytes());
        h.update(rel.as_str().as_bytes());
        h.update(&acc);
        h.update(&n.to_le_bytes());
    }
}

impl RuleIndex {
    fn new(rule_sets: &BTreeMap<Hash, Arc<Program>>) -> Self {
        let mut ix = RuleIndex::default();
        for (h, set) in rule_sets {
            for r in &set.rules {
                let reads = ix.reads.entry(r.head.clone()).or_default();
                for (a, _) in r.body_atoms() {
                    if !reads.contains(&a.rel) {
                        reads.push(a.rel.clone());
                    }
                }
                let sets = ix.sets.entry(r.head.clone()).or_default();
                if sets.last() != Some(h) {
                    sets.push(*h);
                }
                if r.uses_today() {
                    ix.today.insert(r.head.clone());
                }
            }
        }
        let closure: FxHashMap<Symbol, BTreeSet<Symbol>> =
            ix.reads.keys().map(|head| (head.clone(), ix.reachable([head.clone()], &[]))).collect();
        ix.closure = closure;
        let derived = ix
            .closure
            .iter()
            .map(|(head, c)| {
                let mut h = blake3::Hasher::new();
                h.update(b"fx-datalog-derived-v2");
                h.update(&(head.as_str().len() as u64).to_le_bytes());
                h.update(head.as_str().as_bytes());
                for s in ix.sets_defining(rule_sets, c) {
                    h.update(s.as_bytes());
                }
                let today = c.iter().any(|r| ix.today.contains(r));
                (head.clone(), (h, today, c.iter().cloned().collect()))
            })
            .collect();
        ix.derived = derived;
        ix
    }

    /// Relations transitively read by `roots` through the indexed rules and
    /// `local` (including the roots): [`reachable`] over both, without
    /// re-indexing the registered rules.
    fn reachable(&self, roots: impl IntoIterator<Item = Symbol>, local: &[&Rule]) -> BTreeSet<Symbol> {
        let local_heads: Vec<&Symbol> = local.iter().map(|r| &r.head).collect();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<Symbol> = roots.into_iter().collect();
        while let Some(rel) = stack.pop() {
            if seen.contains(&rel) {
                continue;
            }
            // A closure avoiding the local heads is complete.
            if let Some(c) = self.closure.get(&rel)
                && !c.iter().any(|r| local_heads.contains(&r))
            {
                seen.extend(c.iter().cloned());
                continue;
            }
            for next in self.reads.get(&rel).into_iter().flatten() {
                if !seen.contains(next) {
                    stack.push(next.clone());
                }
            }
            for r in local.iter().filter(|r| r.head == rel) {
                for (a, _) in r.body_atoms() {
                    if !seen.contains(&a.rel) {
                        stack.push(a.rel.clone());
                    }
                }
            }
            seen.insert(rel);
        }
        seen
    }

    /// Hashes of the rule sets defining any of `rels`, in registration-map
    /// order.
    fn sets_defining<'a>(&self, rule_sets: &'a BTreeMap<Hash, Arc<Program>>, rels: &BTreeSet<Symbol>) -> Vec<&'a Hash> {
        let hit: FxHashSet<&Hash> = rels.iter().filter_map(|r| self.sets.get(r)).flatten().collect();
        rule_sets.keys().filter(|h| hit.contains(h)).collect()
    }
}

/// Maximum number of cached derived relations before the cache is reset.
const CACHE_CAPACITY: usize = 256;

impl Clone for Engine {
    /// Clones the rule sets; the clone starts with an empty cache.
    fn clone(&self) -> Self {
        Engine {
            rule_sets: self.rule_sets.clone(),
            index: self.index.clone(),
            analyses: RwLock::default(),
            cache: RwLock::default(),
        }
    }
}

impl Engine {
    /// An engine with no rule sets.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a rule set under `hash` (normally the hash of its source).
    /// Rules of all registered sets are in scope for every query; several
    /// sets may contribute rules to the same relation (their union).
    /// Re-defining an existing hash is a no-op.
    ///
    /// Errors: parse and safety errors, `E-DATALOG-PARSE` if the program
    /// contains a query, and `E-DATALOG-UNSTRATIFIABLE` if the rules
    /// together with the already registered sets cannot be stratified (the
    /// set is then not registered).
    pub fn define_rules(&mut self, hash: Hash, program: &str) -> Result<(), Diagnostic> {
        if self.rule_sets.contains_key(&hash) {
            return Ok(());
        }
        let p = parse(program)?;
        if let Some(q) = &p.query {
            return Err(parse_error(q.range.clone(), "a rule set may not contain a query"));
        }
        let all: Vec<&Rule> = self.rule_sets.values().flat_map(|s| s.rules.iter()).chain(p.rules.iter()).collect();
        stratify(&all)?;
        self.rule_sets.insert(hash, Arc::new(p));
        self.index = Arc::new(RuleIndex::new(&self.rule_sets));
        self.analyses.get_mut().expect("analyses lock").clear();
        Ok(())
    }

    /// Unregister a rule set. Returns `true` if it was registered.
    pub fn remove_rules(&mut self, hash: &Hash) -> bool {
        let removed = self.rule_sets.remove(hash).is_some();
        if removed {
            self.index = Arc::new(RuleIndex::new(&self.rule_sets));
            self.analyses.get_mut().expect("analyses lock").clear();
        }
        removed
    }

    /// Hashes of the registered rule sets.
    pub fn rule_sets(&self) -> impl Iterator<Item = &Hash> {
        self.rule_sets.keys()
    }

    /// Relations defined by registered rule sets.
    pub fn derived_relations(&self) -> BTreeSet<Symbol> {
        self.index.reads.keys().cloned().collect()
    }

    pub(crate) fn rules_for<'a>(&'a self, p: &'a Program) -> Vec<&'a Rule> {
        self.rule_sets
            .values()
            .flat_map(|s| s.rules.iter())
            .chain(p.rules.iter())
            .chain(p.query_rule.as_ref())
            .collect()
    }

    fn require_query(p: &Program) -> Result<(), Diagnostic> {
        if p.query.is_none() {
            let n = p.source.len();
            return Err(parse_error(n..n, "the program has no query (expected `?X, .. -: body`)"));
        }
        Ok(())
    }

    /// Relations the program's query reads, transitively through the rules
    /// of registered sets and of the program itself (both stored and derived
    /// relations).
    pub fn reads(&self, program: &str) -> Result<BTreeSet<Symbol>, Diagnostic> {
        let p = parse(program)?;
        Self::require_query(&p)?;
        Ok(self.reads_parsed(&p))
    }

    fn reads_parsed(&self, p: &Program) -> BTreeSet<Symbol> {
        let mut set = self.index.reachable([Symbol::new(QUERY_REL)], &local_rules(p));
        set.remove(QUERY_REL);
        set
    }

    /// Does the query depend on `today`, directly or through a rule?
    pub fn uses_today(&self, program: &str) -> Result<bool, Diagnostic> {
        let p = parse(program)?;
        Self::require_query(&p)?;
        Ok(self.uses_today_parsed(&p))
    }

    fn uses_today_parsed(&self, p: &Program) -> bool {
        self.uses_today_reading(p, &self.reads_parsed(p))
    }

    /// [`Engine::uses_today_parsed`] given the program's reads.
    fn uses_today_reading(&self, p: &Program, reads: &BTreeSet<Symbol>) -> bool {
        reads.iter().any(|r| self.index.today.contains(r))
            || local_rules(p)
                .iter()
                .any(|r| (r.head.as_str() == QUERY_REL || reads.contains(&r.head)) && r.uses_today())
    }

    /// Memo key of a query: the hash of the program text, of every relation
    /// it reads (transitively through rules), of the rule sets defining the
    /// derived relations among them, and of `today` iff the query depends on
    /// it. Two runs with equal keys return equal rows.
    pub fn memo_key(&self, store: &FactStore, program: &str, today: Date) -> Result<Hash, Diagnostic> {
        let p = parse(program)?;
        Self::require_query(&p)?;
        Ok(self.memo_key_parsed(store, &p, today))
    }

    /// [`Engine::memo_key`] for an already parsed program.
    pub fn memo_key_parsed(&self, store: &FactStore, p: &Program, today: Date) -> Hash {
        let a = self.analysis(p);
        let mut h = a.prefix.clone();
        digest_relations(&mut h, store, &a.reads);
        if a.uses_today {
            h.update(b"today");
            h.update(today.to_string().as_bytes());
        }
        Hash(h.finalize())
    }

    /// The memo-key analysis of `p` (computed once per program source and
    /// set of rule sets).
    fn analysis(&self, p: &Program) -> Arc<Analysis> {
        if let Some(a) = self.analyses.read().expect("analyses lock").get(&p.source) {
            return a.clone();
        }
        let reads = self.reads_parsed(p);
        let mut prefix = blake3::Hasher::new();
        prefix.update(b"fx-datalog-memo-v2");
        prefix.update(&(p.source.len() as u64).to_le_bytes());
        prefix.update(p.source.as_bytes());
        for h in self.index.sets_defining(&self.rule_sets, &reads) {
            prefix.update(h.as_bytes());
        }
        prefix.update(b"reads");
        let uses_today = self.uses_today_reading(p, &reads);
        let a = Arc::new(Analysis { prefix, reads: reads.into_iter().collect(), uses_today });
        self.analyses.write().expect("analyses lock").insert(p.source.clone(), a.clone());
        a
    }

    /// Run the program's query against `store`.
    ///
    /// Rows are deterministic: sorted by the `order by` keys (stable), with
    /// ties and the no-`order by` case in ascending row order; duplicates
    /// removed; then truncated to `limit`. `shape` (optional) checks and
    /// coerces column types (`E-QUERY-SHAPE`).
    pub fn run(
        &self,
        store: &FactStore,
        program: &str,
        shape: Option<&Shape>,
        today: Date,
    ) -> Result<Rows, Diagnostic> {
        let p = parse(program)?;
        self.run_parsed(store, &p, shape, today)
    }

    /// [`Engine::run`] for an already parsed program.
    pub fn run_parsed(
        &self,
        store: &FactStore,
        p: &Program,
        shape: Option<&Shape>,
        today: Date,
    ) -> Result<Rows, Diagnostic> {
        Self::require_query(p)?;
        let q = p.query.as_ref().expect("checked");
        let query_rule = p.query_rule.as_ref().expect("a query has a query rule");
        let local_heads: BTreeSet<&Symbol> = p.rules.iter().map(|r| &r.head).collect();
        let plan = self.plan(store, vec![Symbol::new(QUERY_REL)], &local_rules(p), &local_heads, today);
        // Evaluate the derived relations the query needs (none, when it reads
        // only stored or cached ones), then its own rule directly: nothing
        // reads `$query`, so its answers need no relation.
        let derives =
            |r: &Symbol| r.as_str() != QUERY_REL && (self.index.reads.contains_key(r) || local_heads.contains(r));
        let mut db = if !plan.needed.iter().any(derives) {
            Db { store, derived: FxHashMap::default(), preloaded: plan.preloaded }
        } else {
            let relevant: Vec<&Rule> = self
                .rules_for(p)
                .into_iter()
                .filter(|r| r.head.as_str() != QUERY_REL && plan.needed.contains(&r.head))
                .collect();
            evaluate(store, &relevant, today, plan.preloaded)?
        };
        let answers = run_rule(query_rule, &db, today)?;
        self.store_cache(&mut db.derived, plan.to_cache);
        let rows = finish_rows(q, answers);
        let rows = Rows { columns: q.columns.iter().map(|(c, _)| Symbol::new(c)).collect(), rows };
        match shape {
            Some(s) => apply_shape(rows, s),
            None => Ok(rows),
        }
    }

    /// Evaluate the given derived relations of the registered rule sets
    /// against `store` and put them in the derived-relation cache, so that
    /// later queries reading them (for instance many per-entry `backlink`
    /// queries run in parallel) find them there instead of each evaluating
    /// them. Relations that are not defined by a registered rule set are
    /// ignored; relations already cached for the current inputs are not
    /// recomputed. Returns the number of relations evaluated and cached.
    pub fn warm<'s>(
        &self,
        store: &FactStore,
        relations: impl IntoIterator<Item = &'s Symbol>,
        today: Date,
    ) -> Result<usize, Diagnostic> {
        let rules: Vec<&Rule> = self.rule_sets.values().flat_map(|s| s.rules.iter()).collect();
        let heads: BTreeSet<&Symbol> = rules.iter().map(|r| &r.head).collect();
        let roots: Vec<Symbol> = relations.into_iter().filter(|r| heads.contains(r)).cloned().collect();
        let plan = self.plan(store, roots, &[], &BTreeSet::new(), today);
        if plan.to_cache.is_empty() {
            return Ok(0);
        }
        let relevant: Vec<&Rule> = rules.iter().copied().filter(|r| plan.needed.contains(&r.head)).collect();
        let mut db = evaluate(store, &relevant, today, plan.preloaded)?;
        let n = plan.to_cache.len();
        self.store_cache(&mut db.derived, plan.to_cache);
        Ok(n)
    }

    /// Walk the dependencies of `roots` through the registered rules and
    /// `local` (the program's own rules and query). Derived relations defined
    /// only by registered rule sets (and not depending on rules in
    /// `local_heads`) are taken from the cache when their inputs are
    /// unchanged, and otherwise scheduled for caching after evaluation.
    fn plan(
        &self,
        store: &FactStore,
        roots: Vec<Symbol>,
        local: &[&Rule],
        local_heads: &BTreeSet<&Symbol>,
        today: Date,
    ) -> Plan {
        let ix = &*self.index;
        let mut plan = Plan::default();
        let mut stack = roots;
        while let Some(rel) = stack.pop() {
            if plan.needed.contains(&rel) || plan.preloaded.contains_key(&rel) {
                continue;
            }
            // A closure over the registered rules that avoids `local_heads`
            // is also its closure over all rules (local rules only extend
            // relations in `local_heads`).
            if let Some(closure) = ix.closure.get(&rel)
                && !local_heads.contains(&rel)
                && closure.iter().all(|r| !local_heads.contains(r))
            {
                let key = self.derived_key(store, &rel, today);
                let hit = self.cache.read().expect("cache lock").get(&key).cloned();
                if let Some(hit) = hit {
                    plan.preloaded.insert(rel, hit);
                    continue;
                }
                plan.to_cache.push((rel.clone(), key));
            }
            stack.extend(ix.reads.get(&rel).into_iter().flatten().cloned());
            for r in local.iter().filter(|r| r.head == rel) {
                stack.extend(r.body_atoms().map(|(a, _)| a.rel.clone()));
            }
            plan.needed.insert(rel);
        }
        plan
    }

    /// Move the relations scheduled by [`Engine::plan`] into the cache.
    fn store_cache(&self, derived: &mut FxHashMap<Symbol, Relation>, to_cache: Vec<(Symbol, Hash)>) {
        if to_cache.is_empty() {
            return;
        }
        let mut cache = self.cache.write().expect("cache lock");
        if cache.len() + to_cache.len() > CACHE_CAPACITY {
            cache.clear();
        }
        for (rel, key) in to_cache {
            if let Some(r) = derived.remove(&rel) {
                cache.insert(key, Arc::new(r));
            }
        }
    }

    /// Cache key of a derived relation defined by registered rule sets: its
    /// name, the hashes of every relation in its dependency closure, the
    /// rule sets defining relations of the closure, and `today` if any of
    /// those rules uses it.
    fn derived_key(&self, store: &FactStore, rel: &Symbol, today: Date) -> Hash {
        let (prefix, uses_today, closure) = &self.index.derived[rel];
        let mut h = prefix.clone();
        digest_relations(&mut h, store, closure);
        if *uses_today {
            h.update(today.to_string().as_bytes());
        }
        Hash(h.finalize())
    }

    /// Drop all cached derived relations.
    pub fn clear_cache(&self) {
        self.cache.write().expect("cache lock").clear();
    }
}

/// The program's own rules and its query rule.
fn local_rules(p: &Program) -> Vec<&Rule> {
    p.rules.iter().chain(p.query_rule.as_ref()).collect()
}

/// Order, project, deduplicate and limit the raw answers.
pub(crate) fn finish_rows(q: &Query, mut answers: Vec<crate::store::Row>) -> Vec<Vec<Term>> {
    let ncols = q.columns.len();
    let row_cmp = |a: &[Term], b: &[Term]| {
        a.iter().zip(b).map(|(x, y)| ops::sort_cmp(x, y)).find(|o| o.is_ne()).unwrap_or(a.len().cmp(&b.len()))
    };
    answers.sort_by(|a, b| row_cmp(&a[..ncols], &b[..ncols]).then_with(|| row_cmp(a, b)));
    if !q.order.is_empty() {
        // Position of each order key in the answer tuple.
        let mut hidden = ncols;
        let keys: Vec<(usize, Dir)> = q
            .order
            .iter()
            .map(|(v, d)| {
                let name = &q.vars[*v];
                match q.columns.iter().position(|(c, _)| c == name) {
                    Some(i) => (i, *d),
                    None => {
                        let i = hidden;
                        hidden += 1;
                        (i, *d)
                    }
                }
            })
            .collect();
        answers.sort_by(|a, b| {
            for (i, d) in &keys {
                let o = ops::sort_cmp(&a[*i], &b[*i]);
                let o = if *d == Dir::Desc { o.reverse() } else { o };
                if o.is_ne() {
                    return o;
                }
            }
            std::cmp::Ordering::Equal
        });
    }
    let mut out: Vec<Vec<Term>> = Vec::new();
    let mut seen: FxHashSet<&[Term]> = FxHashSet::default();
    for a in &answers {
        let row = &a[..ncols];
        if seen.insert(row) {
            out.push(row.to_vec());
            if q.limit.is_some_and(|l| out.len() >= l) {
                break;
            }
        }
    }
    if q.limit == Some(0) {
        out.clear();
    }
    out
}

/// Check (and coerce) result columns against a declared shape.
pub fn apply_shape(mut rows: Rows, shape: &Shape) -> Result<Rows, Diagnostic> {
    let mut cols = Vec::new();
    for (name, ty) in &shape.0 {
        let Some(i) = rows.columns.iter().position(|c| c == name) else {
            return Err(shape_error(format!(
                "shape declares column `{name}`, but the query only returns {}",
                rows.columns.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ")
            )));
        };
        cols.push((i, *ty, name.clone()));
    }
    for row in &mut rows.rows {
        for (i, ty, name) in &cols {
            let t = &mut row[*i];
            let ok = match ty {
                ColumnType::Any => true,
                ColumnType::EntryRef => match t {
                    Term::Entry(_) => true,
                    Term::Str(s) => {
                        *t = Term::Entry(EntryId::new(&**s));
                        true
                    }
                    _ => false,
                },
                ColumnType::String => matches!(t, Term::Str(_) | Term::Entry(_) | Term::Label(_)),
                ColumnType::Number => matches!(t, Term::Int(_) | Term::Float(_)),
                ColumnType::Date => matches!(t, Term::Date(_) | Term::DateTime(_)),
                ColumnType::Content => matches!(t, Term::Content(_) | Term::Str(_)),
            };
            if !ok {
                return Err(shape_error(format!("column `{name}` declared as {ty:?} but a row holds {t}")));
            }
        }
    }
    Ok(rows)
}

/// Result of [`Engine::plan`].
#[derive(Default)]
struct Plan {
    /// Relations to evaluate.
    needed: BTreeSet<Symbol>,
    /// Derived relations taken from the cache.
    preloaded: FxHashMap<Symbol, Arc<Relation>>,
    /// Derived relations to cache after evaluation, with their keys.
    to_cache: Vec<(Symbol, Hash)>,
}
