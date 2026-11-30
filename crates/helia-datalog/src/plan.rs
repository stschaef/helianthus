//! Safety checking and join ordering of rule bodies.

use helia_core::Diagnostic;

use crate::ast::*;
use crate::error::unsafe_error;
use crate::ops::Key;

/// What to do with one argument of a scanned atom.
#[derive(Clone, Debug)]
pub(crate) enum ArgOp {
    CheckConst(Key),
    CheckVar(VarId),
    Bind(VarId),
    Skip,
}

/// Where the index lookup key of a scan comes from.
#[derive(Clone, Debug)]
pub(crate) enum KeySrc {
    Const(Key),
    Var(VarId),
}

#[derive(Clone, Debug)]
pub(crate) enum Step {
    /// Scan a positive atom (the delta relation when `delta`).
    Scan { lit: usize, delta: bool, ops: Vec<ArgOp>, index: Option<(usize, KeySrc)> },
    /// Negated atom: succeeds when no row matches.
    Absent { lit: usize, ops: Vec<ArgOp>, index: Option<(usize, KeySrc)> },
    /// Comparison or string predicate with all variables bound.
    Filter { lit: usize },
    /// `?V = expr` binding a fresh variable.
    Assign { var: VarId, expr: Expr },
}

/// A planned rule body.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub steps: Vec<Step>,
}

/// Column and key source of an index lookup, if any argument is known.
pub(crate) type IndexChoice = Option<(usize, KeySrc)>;

/// Estimated number of rows a scan of the atom with the given index choice
/// visits (used to order atoms that bind equally many arguments).
pub(crate) type Estimate<'a> = &'a dyn Fn(&Atom, &IndexChoice) -> usize;

fn atom_ops(a: &Atom, bound: &mut [bool], allow_bind: bool) -> Option<(Vec<ArgOp>, IndexChoice)> {
    let mut ops = Vec::with_capacity(a.args.len());
    let mut index = None;
    let pre = bound.to_vec();
    for (col, arg) in a.args.iter().enumerate() {
        let op = match arg {
            Arg::Const(t) => {
                if index.is_none() {
                    index = Some((col, KeySrc::Const(Key::of(t))));
                }
                ArgOp::CheckConst(Key::of(t))
            }
            Arg::Var(v) if bound[*v] => {
                if index.is_none() && pre[*v] {
                    index = Some((col, KeySrc::Var(*v)));
                }
                ArgOp::CheckVar(*v)
            }
            Arg::Var(v) => {
                if !allow_bind {
                    return None;
                }
                bound[*v] = true;
                ArgOp::Bind(*v)
            }
            Arg::Wild => ArgOp::Skip,
        };
        ops.push(op);
    }
    Some((ops, index))
}

fn all_bound(vars: &[VarId], bound: &[bool]) -> bool {
    vars.iter().all(|v| bound[*v])
}

/// Plan `body` with `nvars` variables. When `first` is set, that positive
/// atom is scanned first (used for the delta atom in semi-naive rounds) and
/// read from the delta relation. `must_bind` lists variables that must be
/// bound at the end (head variables), with the range to blame. `estimate`
/// breaks ties between equally bound atoms (fewest visited rows first);
/// without it the earlier atom wins.
pub(crate) fn plan(
    body: &[Literal],
    vars: &[String],
    first: Option<usize>,
    must_bind: &[(VarId, std::ops::Range<usize>)],
    estimate: Option<Estimate<'_>>,
) -> Result<Plan, Diagnostic> {
    let mut bound = vec![false; vars.len()];
    let mut done = vec![false; body.len()];
    let mut steps = Vec::new();
    let mut forced = first;
    loop {
        // 1. Filters and anti-joins whose variables are all bound.
        let mut progressed = true;
        while progressed {
            progressed = false;
            for (i, lit) in body.iter().enumerate() {
                if done[i] {
                    continue;
                }
                match &lit.kind {
                    LitKind::Atom(a) if lit.negated => {
                        if all_bound(&lit.vars(), &bound) {
                            let (ops, index) = atom_ops(a, &mut bound, false).expect("all bound");
                            steps.push(Step::Absent { lit: i, ops, index });
                            done[i] = true;
                            progressed = true;
                        }
                    }
                    LitKind::Atom(_) => {}
                    LitKind::Cmp(op, l, r) => {
                        if all_bound(&lit.vars(), &bound) {
                            steps.push(Step::Filter { lit: i });
                            done[i] = true;
                            progressed = true;
                        } else if *op == CmpOp::Eq && !lit.negated {
                            // Assignment: one side a fresh variable, the other computable.
                            // A variable that a pending positive atom will bind is
                            // left to the atom (the literal then filters).
                            let atom_will_bind = |v: VarId| {
                                body.iter().enumerate().any(|(j, l)| {
                                    !done[j]
                                        && !l.negated
                                        && matches!(&l.kind, LitKind::Atom(a)
                                            if a.args.iter().any(|x| matches!(x, Arg::Var(w) if *w == v)))
                                })
                            };
                            let assign = |x: &Expr, y: &Expr, bound: &[bool]| -> Option<(VarId, Expr)> {
                                let Expr::Var(v) = x else { return None };
                                if bound[*v] || atom_will_bind(*v) {
                                    return None;
                                }
                                let mut vs = Vec::new();
                                y.vars(&mut vs);
                                all_bound(&vs, bound).then(|| (*v, y.clone()))
                            };
                            if let Some((v, e)) = assign(l, r, &bound).or_else(|| assign(r, l, &bound)) {
                                bound[v] = true;
                                steps.push(Step::Assign { var: v, expr: e });
                                done[i] = true;
                                progressed = true;
                            }
                        }
                    }
                    LitKind::Str(..) => {
                        if all_bound(&lit.vars(), &bound) {
                            steps.push(Step::Filter { lit: i });
                            done[i] = true;
                            progressed = true;
                        }
                    }
                }
            }
        }
        // 2. Pick the next positive atom.
        let pick = match forced.take() {
            Some(i) => Some(i),
            None => {
                let mut best: Option<(usize, usize, usize)> = None;
                for (i, lit) in body.iter().enumerate() {
                    if done[i] || lit.negated {
                        continue;
                    }
                    let LitKind::Atom(a) = &lit.kind else { continue };
                    let score = a
                        .args
                        .iter()
                        .filter(|arg| match arg {
                            Arg::Const(_) => true,
                            Arg::Var(v) => bound[*v],
                            Arg::Wild => false,
                        })
                        .count();
                    if best.is_some_and(|(_, s, _)| score < s) {
                        continue;
                    }
                    let rows = match estimate {
                        Some(est) => {
                            let (_, index) = atom_ops(a, &mut bound.clone(), true).expect("binding allowed");
                            est(a, &index)
                        }
                        None => 0,
                    };
                    if best.is_none_or(|(_, s, r)| score > s || rows < r) {
                        best = Some((i, score, rows));
                    }
                }
                best.map(|(i, _, _)| i)
            }
        };
        match pick {
            Some(i) => {
                let LitKind::Atom(a) = &body[i].kind else { unreachable!("picked atoms only") };
                let (ops, index) = atom_ops(a, &mut bound, true).expect("binding allowed");
                steps.push(Step::Scan { lit: i, delta: first == Some(i), ops, index });
                done[i] = true;
            }
            None => break,
        }
    }
    if let Some(i) = done.iter().position(|d| !d) {
        let lit = &body[i];
        let v = lit.vars().into_iter().find(|v| !bound[*v]).expect("unscheduled literal has an unbound variable");
        let what = match (&lit.kind, lit.negated) {
            (LitKind::Atom(_), true) => "a negated atom",
            (LitKind::Atom(_), false) => "an atom",
            (LitKind::Cmp(..), _) => "a comparison",
            (LitKind::Str(..), _) => "a string predicate",
        };
        return Err(unsafe_error(
            lit.range.clone(),
            format!("variable `?{}` in {what} is not bound by any positive atom", vars[v]),
        ));
    }
    for (v, range) in must_bind {
        if !bound[*v] {
            return Err(unsafe_error(
                range.clone(),
                format!("variable `?{}` in the head is not bound by the body", vars[*v]),
            ));
        }
    }
    Ok(Plan { steps })
}
