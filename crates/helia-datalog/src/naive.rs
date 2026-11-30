//! Reference evaluator: naive fixpoint iteration with unindexed nested-loop
//! joins in textual order. Slow and simple; exists so tests can check the
//! semi-naive evaluator against it. Not part of the stable API.

use helia_core::{Date, Diagnostic, Rows, Symbol, Term};
use rustc_hash::FxHashMap;

use crate::ast::*;
use crate::engine::{Engine, QUERY_REL};
use crate::eval::{Db, aggregate, head_row, literal_holds};
use crate::ops;
use crate::store::{FactStore, Relation};
use crate::stratify::{reachable, stratify};

type Env = Vec<Option<Term>>;

fn unify_args(args: &[Arg], row: &[Term], env: &mut Env) -> bool {
    if args.len() != row.len() {
        return false;
    }
    for (a, t) in args.iter().zip(row) {
        match a {
            Arg::Wild => {}
            Arg::Const(c) => {
                if !ops::unify_eq(c, t) {
                    return false;
                }
            }
            Arg::Var(v) => match &env[*v] {
                Some(b) => {
                    if !ops::unify_eq(b, t) {
                        return false;
                    }
                    if ops::prefer(t, b) {
                        env[*v] = Some(t.clone());
                    }
                }
                None => env[*v] = Some(t.clone()),
            },
        }
    }
    true
}

fn solve(rule: &Rule, db: &Db<'_>, today: Date) -> Vec<Env> {
    let mut envs: Vec<Env> = vec![vec![None; rule.vars.len()]];
    for lit in &rule.body {
        if lit.negated {
            continue;
        }
        let LitKind::Atom(a) = &lit.kind else { continue };
        let rel = db.get(&a.rel);
        let mut next = Vec::new();
        for env in &envs {
            for row in rel.rows() {
                let mut e = env.clone();
                if unify_args(&a.args, row, &mut e) {
                    next.push(e);
                }
            }
        }
        envs = next;
    }
    // Assignments, to a fixpoint (all environments share the same bound set).
    let mut used = vec![false; rule.body.len()];
    loop {
        let Some(first) = envs.first() else { return envs };
        let mut found = None;
        for (i, lit) in rule.body.iter().enumerate() {
            if used[i] || lit.negated {
                continue;
            }
            let LitKind::Cmp(CmpOp::Eq, l, r) = &lit.kind else { continue };
            let pick = |x: &Expr, y: &Expr| {
                let Expr::Var(v) = x else { return None };
                if first[*v].is_some() {
                    return None;
                }
                let mut vs = Vec::new();
                y.vars(&mut vs);
                vs.iter().all(|w| first[*w].is_some()).then(|| (i, *v, y.clone()))
            };
            if let Some(f) = pick(l, r).or_else(|| pick(r, l)) {
                found = Some(f);
                break;
            }
        }
        let Some((i, v, e)) = found else { break };
        used[i] = true;
        envs = envs
            .into_iter()
            .filter_map(|mut env| {
                let t = ops::eval(&e, &env, today)?;
                env[v] = Some(t);
                Some(env)
            })
            .collect();
    }
    envs.retain(|env| {
        rule.body.iter().enumerate().all(|(i, lit)| {
            if used[i] {
                return true;
            }
            match &lit.kind {
                LitKind::Atom(a) if lit.negated => {
                    !db.get(&a.rel).rows().any(|row| unify_args(&a.args, row, &mut env.clone()))
                }
                LitKind::Atom(_) => true,
                _ => literal_holds(lit, env, today),
            }
        })
    });
    envs
}

/// Run `program` naively with the engine's rule sets.
pub fn run(engine: &Engine, store: &FactStore, program: &str, today: Date) -> Result<Rows, Diagnostic> {
    let p = crate::parse(program)?;
    if !p.has_query() {
        return engine.run_parsed(store, &p, None, today);
    }
    let rules = engine.rules_for(&p);
    let needed = reachable([Symbol::new(QUERY_REL)], &rules);
    let relevant: Vec<&Rule> = rules.into_iter().filter(|r| needed.contains(&r.head)).collect();
    let strata = stratify(&relevant)?;
    let mut db = Db { store, derived: FxHashMap::default(), preloaded: FxHashMap::default() };
    for s in &strata {
        for rel in &s.rels {
            db.derived.insert(rel.clone(), store.relation(rel).cloned().unwrap_or_default());
        }
        loop {
            let mut produced: Vec<(Symbol, crate::store::Row)> = Vec::new();
            for r in relevant.iter().filter(|r| s.rels.contains(&r.head)) {
                let envs = solve(r, &db, today);
                let rows =
                    if r.has_agg() { aggregate(r, &envs) } else { envs.iter().map(|e| head_row(r, e)).collect() };
                produced.extend(rows.into_iter().map(|row| (r.head.clone(), row)));
            }
            let mut changed = false;
            for (rel, row) in produced {
                let target: &mut Relation = db.derived.get_mut(&rel).expect("initialised");
                changed |= target.insert(row);
            }
            if !changed {
                break;
            }
        }
    }
    let q = p.query.as_ref().expect("run_parsed checked the query");
    let answers = db.derived.get(QUERY_REL).map(|r| r.rows().cloned().collect()).unwrap_or_default();
    let rows = crate::engine::finish_rows(q, answers);
    Ok(Rows { columns: q.columns.iter().map(|(c, _)| Symbol::new(c)).collect(), rows })
}
