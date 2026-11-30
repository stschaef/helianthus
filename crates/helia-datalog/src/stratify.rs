//! Dependency analysis: reachable rules and stratification.

use std::collections::{BTreeMap, BTreeSet};

use helia_core::{Diagnostic, Symbol};

use crate::ast::Rule;
use crate::error::unstratifiable_error;

/// Relations transitively read by `roots` through `rules` (including the
/// roots themselves).
pub(crate) fn reachable(roots: impl IntoIterator<Item = Symbol>, rules: &[&Rule]) -> BTreeSet<Symbol> {
    let mut by_head: BTreeMap<&Symbol, Vec<&Rule>> = BTreeMap::new();
    for r in rules {
        by_head.entry(&r.head).or_default().push(r);
    }
    let mut seen = BTreeSet::new();
    let mut stack: Vec<Symbol> = roots.into_iter().collect();
    while let Some(rel) = stack.pop() {
        if !seen.insert(rel.clone()) {
            continue;
        }
        if let Some(rs) = by_head.get(&rel) {
            for r in rs {
                for (a, _) in r.body_atoms() {
                    if !seen.contains(&a.rel) {
                        stack.push(a.rel.clone());
                    }
                }
            }
        }
    }
    seen
}

/// A stratum: a strongly connected set of derived relations evaluated
/// together, and whether it is recursive.
pub(crate) struct Stratum {
    pub rels: BTreeSet<Symbol>,
    pub recursive: bool,
}

/// Split the derived relations of `rules` into strata in evaluation order
/// (dependencies first). Rejects negation or aggregation inside a cycle.
pub(crate) fn stratify(rules: &[&Rule]) -> Result<Vec<Stratum>, Diagnostic> {
    // Graph over derived relations: head -> body relation (derived only).
    let heads: BTreeSet<&Symbol> = rules.iter().map(|r| &r.head).collect();
    let nodes: Vec<&Symbol> = heads.iter().copied().collect();
    let index: BTreeMap<&Symbol, usize> = nodes.iter().enumerate().map(|(i, s)| (*s, i)).collect();
    let mut edges: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); nodes.len()];
    let mut self_loop = vec![false; nodes.len()];
    for r in rules {
        let h = index[&r.head];
        for (a, _) in r.body_atoms() {
            if let Some(&b) = index.get(&a.rel) {
                edges[h].insert(b);
                if b == h {
                    self_loop[h] = true;
                }
            }
        }
    }

    // Tarjan's SCC (iterative), emitting SCCs dependencies-first.
    let n = nodes.len();
    let mut idx = vec![usize::MAX; n];
    let mut low = vec![0; n];
    let mut on_stack = vec![false; n];
    let mut stack = Vec::new();
    let mut counter = 0;
    let mut comp_of = vec![usize::MAX; n];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for root in 0..n {
        if idx[root] != usize::MAX {
            continue;
        }
        let mut call: Vec<(usize, Vec<usize>, usize)> = vec![(root, edges[root].iter().copied().collect(), 0)];
        idx[root] = counter;
        low[root] = counter;
        counter += 1;
        stack.push(root);
        on_stack[root] = true;
        while let Some(frame) = call.last_mut() {
            let v = frame.0;
            if frame.2 < frame.1.len() {
                let w = frame.1[frame.2];
                frame.2 += 1;
                if idx[w] == usize::MAX {
                    idx[w] = counter;
                    low[w] = counter;
                    counter += 1;
                    stack.push(w);
                    on_stack[w] = true;
                    call.push((w, edges[w].iter().copied().collect(), 0));
                } else if on_stack[w] {
                    low[v] = low[v].min(idx[w]);
                }
            } else {
                call.pop();
                if let Some(parent) = call.last() {
                    let p = parent.0;
                    low[p] = low[p].min(low[v]);
                }
                if low[v] == idx[v] {
                    let mut comp = Vec::new();
                    loop {
                        let w = stack.pop().expect("tarjan stack");
                        on_stack[w] = false;
                        comp_of[w] = comps.len();
                        comp.push(w);
                        if w == v {
                            break;
                        }
                    }
                    comps.push(comp);
                }
            }
        }
    }

    // Reject negative edges (negation or aggregation) inside a component.
    for r in rules {
        let h = index[&r.head];
        for lit in &r.body {
            let crate::ast::LitKind::Atom(a) = &lit.kind else { continue };
            let Some(&b) = index.get(&a.rel) else { continue };
            if comp_of[b] != comp_of[h] {
                continue;
            }
            if lit.negated {
                return Err(unstratifiable_error(
                    lit.range.clone(),
                    format!(
                        "`{}` depends on `not {}` within a recursive cycle ({})",
                        r.head,
                        a.rel,
                        cycle_names(&comps[comp_of[h]], &nodes)
                    ),
                ));
            }
            if r.has_agg() {
                return Err(unstratifiable_error(
                    r.range.clone(),
                    format!(
                        "aggregate in `{}` ranges over `{}`, which depends on `{}` ({})",
                        r.head,
                        a.rel,
                        r.head,
                        cycle_names(&comps[comp_of[h]], &nodes)
                    ),
                ));
            }
        }
    }

    Ok(comps
        .into_iter()
        .map(|c| {
            let recursive = c.len() > 1 || self_loop[c[0]];
            Stratum { rels: c.into_iter().map(|i| nodes[i].clone()).collect(), recursive }
        })
        .collect())
}

fn cycle_names(comp: &[usize], nodes: &[&Symbol]) -> String {
    let mut names: Vec<&str> = comp.iter().map(|&i| nodes[i].as_str()).collect();
    names.sort();
    format!("cycle through {}", names.join(", "))
}
