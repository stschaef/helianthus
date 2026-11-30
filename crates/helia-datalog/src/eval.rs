//! Semi-naive bottom-up evaluation.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use helia_core::{Date, Diagnostic, Symbol, Term};
use ordered_float::OrderedFloat;
use rustc_hash::FxHashMap;

use crate::ast::*;
use crate::ops::{self, Key};
use crate::plan::{ArgOp, Estimate, IndexChoice, KeySrc, Plan, Step, plan};
use crate::store::{FactStore, Relation, Row};
use crate::stratify::stratify;

static EMPTY: LazyLock<Relation> = LazyLock::new(Relation::default);

/// Relations visible during evaluation: derived relations shadow (and
/// already include) stored ones.
pub(crate) struct Db<'a> {
    pub store: &'a FactStore,
    pub derived: FxHashMap<Symbol, Relation>,
    /// Derived relations materialised by an earlier run (engine cache).
    pub preloaded: FxHashMap<Symbol, Arc<Relation>>,
}

impl Db<'_> {
    pub(crate) fn get(&self, rel: &Symbol) -> &Relation {
        self.derived
            .get(rel)
            .or_else(|| self.preloaded.get(rel).map(|r| &**r))
            .or_else(|| self.store.relation(rel))
            .unwrap_or(&EMPTY)
    }
}

/// Head variables that must be bound, with blame ranges.
pub(crate) fn head_vars(rule: &Rule) -> Vec<(VarId, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    for a in &rule.args {
        match a {
            HeadArg::Var(v) => out.push((*v, rule.range.clone())),
            HeadArg::Agg(g) => {
                out.push((g.var, rule.range.clone()));
                if let Some(k) = g.key {
                    out.push((k, rule.range.clone()));
                }
            }
            HeadArg::Const(_) => {}
        }
    }
    out
}

/// Check safety of a rule (plans its body once).
pub(crate) fn check_rule(rule: &Rule) -> Result<(), Diagnostic> {
    plan(&rule.body, &rule.vars, None, &head_vars(rule), None).map(|_| ())
}

struct Compiled<'r> {
    rule: &'r Rule,
    full: Plan,
    /// Semi-naive variants: (body literal scanned from the delta, plan).
    deltas: Vec<(usize, Plan)>,
}

/// Bindings made while matching one row, undone after the recursion.
#[derive(Default)]
struct Undo {
    bound: Vec<VarId>,
    upgraded: Vec<(VarId, Term)>,
}

/// Match `row` against the argument operations. With `undo`, binds fresh
/// variables and upgrades bound ones to a more specific string-like variant
/// (see [`ops::prefer`]); without, only checks (anti-joins).
fn match_row(ops: &[ArgOp], row: &Row, env: &mut [Option<Term>], mut undo: Option<&mut Undo>) -> bool {
    if row.len() != ops.len() {
        return false;
    }
    for (op, t) in ops.iter().zip(row.iter()) {
        match op {
            ArgOp::Skip => {}
            ArgOp::CheckConst(k) => {
                if Key::of(t) != *k {
                    return false;
                }
            }
            ArgOp::CheckVar(v) => match &env[*v] {
                Some(b) if ops::unify_eq(b, t) => {
                    if let Some(u) = undo.as_deref_mut()
                        && ops::prefer(t, b)
                    {
                        let old = env[*v].replace(t.clone()).expect("bound");
                        u.upgraded.push((*v, old));
                    }
                }
                _ => return false,
            },
            ArgOp::Bind(v) => {
                env[*v] = Some(t.clone());
                if let Some(u) = undo.as_deref_mut() {
                    u.bound.push(*v);
                }
            }
        }
    }
    true
}

fn lookup_key(src: &KeySrc, env: &[Option<Term>]) -> Key {
    match src {
        KeySrc::Const(k) => k.clone(),
        KeySrc::Var(v) => Key::of(env[*v].as_ref().expect("index variable bound")),
    }
}

struct Exec<'a, 'b> {
    body: &'a [Literal],
    steps: &'a [Step],
    db: &'a Db<'b>,
    delta: Option<&'a Relation>,
    today: Date,
}

impl Exec<'_, '_> {
    fn run(&self, i: usize, env: &mut Vec<Option<Term>>, emit: &mut dyn FnMut(&[Option<Term>])) {
        let Some(step) = self.steps.get(i) else {
            emit(env);
            return;
        };
        match step {
            Step::Scan { lit, delta, ops, index } => {
                let LitKind::Atom(a) = &self.body[*lit].kind else { unreachable!() };
                let rel = if *delta { self.delta.expect("delta relation") } else { self.db.get(&a.rel) };
                let mut undo = Undo::default();
                let mut visit = |row: &Row, env: &mut Vec<Option<Term>>| {
                    undo.bound.clear();
                    undo.upgraded.clear();
                    if match_row(ops, row, env, Some(&mut undo)) {
                        self.run(i + 1, env, emit);
                    }
                    for v in &undo.bound {
                        env[*v] = None;
                    }
                    for (v, old) in undo.upgraded.drain(..).rev() {
                        env[v] = Some(old);
                    }
                };
                match index {
                    Some((col, src)) => {
                        let ix = rel.index(*col);
                        if let Some(pos) = ix.get(&lookup_key(src, env)) {
                            for &p in pos {
                                visit(rel.row(p), env);
                            }
                        }
                    }
                    None => {
                        for row in rel.rows() {
                            visit(row, env);
                        }
                    }
                }
            }
            Step::Absent { lit, ops, index } => {
                let LitKind::Atom(a) = &self.body[*lit].kind else { unreachable!() };
                let rel = self.db.get(&a.rel);
                let found = match index {
                    Some((col, src)) => {
                        let ix = rel.index(*col);
                        ix.get(&lookup_key(src, env))
                            .is_some_and(|pos| pos.iter().any(|&p| match_row(ops, rel.row(p), env, None)))
                    }
                    None => rel.rows().any(|row| match_row(ops, row, env, None)),
                };
                if !found {
                    self.run(i + 1, env, emit);
                }
            }
            Step::Filter { lit } => {
                if literal_holds(&self.body[*lit], env, self.today) {
                    self.run(i + 1, env, emit);
                }
            }
            Step::Assign { var, expr } => {
                if let Some(t) = ops::eval(expr, env, self.today) {
                    env[*var] = Some(t);
                    self.run(i + 1, env, emit);
                    env[*var] = None;
                }
            }
        }
    }
}

/// Evaluate a comparison or string predicate (respecting negation) under a
/// complete binding of its variables.
pub(crate) fn literal_holds(lit: &Literal, env: &[Option<Term>], today: Date) -> bool {
    let v = match &lit.kind {
        LitKind::Cmp(op, l, r) => match (ops::eval(l, env, today), ops::eval(r, env, today)) {
            (Some(a), Some(b)) => ops::cmp_holds(*op, &a, &b),
            _ => false,
        },
        LitKind::Str(p, l, r) => match (ops::eval(l, env, today), ops::eval(r, env, today)) {
            (Some(a), Some(b)) => ops::str_pred_holds(p, &a, &b),
            _ => false,
        },
        LitKind::Atom(_) => unreachable!("atoms are scanned"),
    };
    v != lit.negated
}

/// Build the head tuple of a non-aggregate rule.
pub(crate) fn head_row(rule: &Rule, env: &[Option<Term>]) -> Row {
    rule.args
        .iter()
        .map(|a| match a {
            HeadArg::Var(v) => env[*v].clone().expect("head variable bound"),
            HeadArg::Const(t) => t.clone(),
            HeadArg::Agg(_) => unreachable!("aggregate rules use `aggregate`"),
        })
        .collect()
}

fn text_join(vals: &[&Term]) -> Term {
    let parts: Vec<String> =
        vals.iter().map(|t| ops::text_of(t).map(|s| s.into_owned()).unwrap_or_else(|| t.to_string())).collect();
    Term::str(parts.join(", "))
}

/// Compute an aggregate rule's tuples from the satisfying environments of
/// its body. Every aggregate ranges over the *distinct* values of its
/// variable (and key) within a group; groups are the distinct values of the
/// non-aggregate head arguments.
pub(crate) fn aggregate(rule: &Rule, envs: &[Vec<Option<Term>>]) -> Vec<Row> {
    type AggSets = Vec<BTreeSet<(Term, Term)>>;
    let aggs: Vec<&Agg> = rule
        .args
        .iter()
        .filter_map(|a| match a {
            HeadArg::Agg(g) => Some(g),
            _ => None,
        })
        .collect();
    let mut groups: BTreeMap<Vec<Term>, AggSets> = BTreeMap::new();
    for env in envs {
        let key: Vec<Term> = rule
            .args
            .iter()
            .filter_map(|a| match a {
                HeadArg::Var(v) => Some(env[*v].clone().expect("bound")),
                _ => None,
            })
            .collect();
        let sets = groups.entry(key).or_insert_with(|| vec![BTreeSet::new(); aggs.len()]);
        for (s, g) in sets.iter_mut().zip(&aggs) {
            let val = env[g.var].clone().expect("bound");
            let k = g.key.map(|k| env[k].clone().expect("bound")).unwrap_or(Term::Bool(false));
            s.insert((k, val));
        }
    }
    let has_group_vars = rule.args.iter().any(|a| matches!(a, HeadArg::Var(_)));
    if groups.is_empty() && !has_group_vars {
        // Aggregates over an empty body: count/sum/collect have a value.
        if aggs.iter().all(|g| matches!(g.kind, AggKind::Count | AggKind::Sum | AggKind::Collect)) {
            groups.insert(Vec::new(), vec![BTreeSet::new(); aggs.len()]);
        }
    }
    let mut out = Vec::new();
    'groups: for (key, sets) in groups {
        let mut key_it = key.into_iter();
        let mut agg_it = aggs.iter().zip(sets);
        let mut row = Row::new();
        for a in &rule.args {
            match a {
                HeadArg::Var(_) => row.push(key_it.next().expect("group key")),
                HeadArg::Const(t) => row.push(t.clone()),
                HeadArg::Agg(_) => {
                    let (g, set) = agg_it.next().expect("aggregate");
                    let vals = || set.iter().map(|(_, v)| v);
                    let t = match g.kind {
                        AggKind::Count => Some(Term::Int(set.len() as i64)),
                        AggKind::Sum => {
                            let mut int: Option<i64> = Some(0);
                            let mut float = 0.0f64;
                            let mut is_float = false;
                            for v in vals() {
                                match v {
                                    Term::Int(i) => {
                                        int = int.and_then(|s| s.checked_add(*i));
                                        float += *i as f64;
                                    }
                                    Term::Float(f) => {
                                        is_float = true;
                                        float += f.0;
                                    }
                                    _ => {}
                                }
                            }
                            Some(match (is_float, int) {
                                (false, Some(i)) => Term::Int(i),
                                _ => Term::Float(OrderedFloat(float)),
                            })
                        }
                        AggKind::Min => vals().min_by(|a, b| ops::sort_cmp(a, b)).cloned(),
                        AggKind::Max => vals().max_by(|a, b| ops::sort_cmp(a, b)).cloned(),
                        AggKind::First => set
                            .iter()
                            .min_by(|a, b| ops::sort_cmp(&a.0, &b.0).then_with(|| ops::sort_cmp(&a.1, &b.1)))
                            .map(|(_, v)| v.clone()),
                        AggKind::Last => set
                            .iter()
                            .max_by(|a, b| ops::sort_cmp(&a.0, &b.0).then_with(|| ops::sort_cmp(&a.1, &b.1)))
                            .map(|(_, v)| v.clone()),
                        AggKind::Collect => {
                            let mut vs: Vec<&Term> = vals().collect();
                            vs.sort_by(|a, b| ops::sort_cmp(a, b));
                            Some(text_join(&vs))
                        }
                    };
                    match t {
                        Some(t) => row.push(t),
                        None => continue 'groups,
                    }
                }
            }
        }
        out.push(row);
    }
    out
}

fn compile<'r>(
    rule: &'r Rule,
    stratum_rels: &BTreeSet<Symbol>,
    recursive: bool,
    db: &Db<'_>,
) -> Result<Compiled<'r>, Diagnostic> {
    let must = head_vars(rule);
    // Rows visited by a scan, from the relations as evaluated so far.
    let estimate = |a: &Atom, index: &IndexChoice| {
        let rel = db.get(&a.rel);
        match index {
            Some((col, KeySrc::Const(k))) => rel.index(*col).get(k).map_or(0, Vec::len),
            Some((col, KeySrc::Var(_))) => rel.len() / rel.index(*col).len().max(1),
            None => rel.len(),
        }
    };
    let estimate: Estimate<'_> = &estimate;
    let full = plan(&rule.body, &rule.vars, None, &must, Some(estimate))?;
    let mut deltas = Vec::new();
    if recursive {
        for (i, lit) in rule.body.iter().enumerate() {
            if let LitKind::Atom(a) = &lit.kind
                && !lit.negated
                && stratum_rels.contains(&a.rel)
            {
                deltas.push((i, plan(&rule.body, &rule.vars, Some(i), &must, Some(estimate))?));
            }
        }
    }
    Ok(Compiled { rule, full, deltas })
}

fn run_plan(c: &Compiled<'_>, p: &Plan, db: &Db<'_>, delta: Option<&Relation>, today: Date) -> Vec<Row> {
    let exec = Exec { body: &c.rule.body, steps: &p.steps, db, delta, today };
    let mut env = vec![None; c.rule.vars.len()];
    if c.rule.has_agg() {
        let mut envs = Vec::new();
        exec.run(0, &mut env, &mut |e| envs.push(e.to_vec()));
        aggregate(c.rule, &envs)
    } else {
        let mut rows = Vec::new();
        exec.run(0, &mut env, &mut |e| rows.push(head_row(c.rule, e)));
        rows
    }
}

/// Rows derived by one non-recursive `rule` over `db` (duplicates possible;
/// no relation is materialised). Used for a query's own rule, which nothing
/// else reads.
pub(crate) fn run_rule(rule: &Rule, db: &Db<'_>, today: Date) -> Result<Vec<Row>, Diagnostic> {
    let c = compile(rule, &BTreeSet::new(), false, db)?;
    Ok(run_plan(&c, &c.full, db, None, today))
}

/// Evaluate `rules` bottom-up over `store`, returning every derived relation.
pub(crate) fn evaluate<'a>(
    store: &'a FactStore,
    rules: &[&Rule],
    today: Date,
    preloaded: FxHashMap<Symbol, Arc<Relation>>,
) -> Result<Db<'a>, Diagnostic> {
    let strata = stratify(rules)?;
    let mut db = Db { store, derived: FxHashMap::default(), preloaded };
    for stratum in &strata {
        let compiled: Vec<Compiled<'_>> = rules
            .iter()
            .filter(|r| stratum.rels.contains(&r.head))
            .map(|r| compile(r, &stratum.rels, stratum.recursive, &db))
            .collect::<Result<_, _>>()?;
        for rel in &stratum.rels {
            let init = store.relation(rel).cloned().unwrap_or_default();
            db.derived.insert(rel.clone(), init);
        }
        // Round 0: every rule over the full relations.
        let mut delta: FxHashMap<Symbol, Relation> = FxHashMap::default();
        for c in &compiled {
            let rows = run_plan(c, &c.full, &db, None, today);
            let target = &db.derived[&c.rule.head];
            let d = delta.entry(c.rule.head.clone()).or_default();
            for row in rows {
                if !target.contains(&row) {
                    d.insert(row);
                }
            }
        }
        merge(&mut db, &delta);
        if !stratum.recursive {
            continue;
        }
        while delta.values().any(|d| !d.is_empty()) {
            let mut next: FxHashMap<Symbol, Relation> = FxHashMap::default();
            for c in &compiled {
                for (lit, p) in &c.deltas {
                    let LitKind::Atom(a) = &c.rule.body[*lit].kind else { unreachable!() };
                    let Some(d) = delta.get(&a.rel).filter(|d| !d.is_empty()) else { continue };
                    let rows = run_plan(c, p, &db, Some(d), today);
                    let target = &db.derived[&c.rule.head];
                    let n = next.entry(c.rule.head.clone()).or_default();
                    for row in rows {
                        if !target.contains(&row) {
                            n.insert(row);
                        }
                    }
                }
            }
            merge(&mut db, &next);
            delta = next;
        }
    }
    Ok(db)
}

fn merge(db: &mut Db<'_>, delta: &FxHashMap<Symbol, Relation>) {
    for (rel, d) in delta {
        let target = db.derived.get_mut(rel).expect("stratum relation initialised");
        for row in d.rows() {
            target.insert(row.clone());
        }
    }
}
