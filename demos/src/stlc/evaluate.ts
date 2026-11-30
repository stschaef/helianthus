// Small-step operational semantics with three strategies:
//   cbv    call-by-value: arguments are reduced to values before β
//   cbn    call-by-name: arguments are substituted unevaluated
//   normal normal order (full β): leftmost-outermost, also under λ; the
//          only strategy that can meet an open term, and so the one where
//          capture-avoiding substitution visibly renames binders.

import { Term, freeVars, freshId } from "./syntax";

export type Strategy = "cbv" | "cbn" | "normal";

export interface Subst {
  variable: string;
  replacement: Term;
  /** Binders renamed to avoid capture: [old, new]. */
  renamed: [string, string][];
}

export interface Step {
  /** Rule names from the outside in: congruence rules, then the redex rule. */
  rules: string[];
  /** The rule that contracted the redex (last of `rules`). */
  rule: string;
  before: Term;
  after: Term;
  /** Node id of the redex in `before`. */
  redexId: number;
  /** Node id of the contractum in `after`. */
  resultId: number;
  subst?: Subst;
}

export function isValue(t: Term): boolean {
  return t.tag === "abs" || t.tag === "num" || t.tag === "bool" || t.tag === "const";
}

// ----------------------------------------------------------- substitution

function freshName(base: string, avoid: Set<string>): string {
  let n = base + "'";
  while (avoid.has(n)) n += "'";
  return n;
}

/** Copy a term with fresh node ids. */
export function copy(t: Term): Term {
  switch (t.tag) {
    case "var":
    case "num":
    case "bool":
    case "const":
      return { ...t, id: freshId(), span: undefined } as Term;
    case "abs":
      return { ...t, id: freshId(), span: undefined, body: copy(t.body) };
    case "app":
      return { ...t, id: freshId(), span: undefined, fn: copy(t.fn), arg: copy(t.arg) };
    case "if":
      return { ...t, id: freshId(), span: undefined, cond: copy(t.cond), then: copy(t.then), else: copy(t.else) };
    case "let":
      return { ...t, id: freshId(), span: undefined, bound: copy(t.bound), body: copy(t.body) };
  }
}

/** Capture-avoiding substitution [x ↦ s]t. Renamed binders are recorded. */
export function subst(x: string, s: Term, t: Term, renamed: [string, string][] = []): Term {
  const fvS = freeVars(s);
  const go = (t: Term): Term => {
    switch (t.tag) {
      case "var":
        return t.name === x ? copy(s) : { ...t, id: freshId(), span: undefined };
      case "num":
      case "bool":
      case "const":
        return { ...t, id: freshId(), span: undefined } as Term;
      case "app":
        return { tag: "app", id: freshId(), fn: go(t.fn), arg: go(t.arg) };
      case "if":
        return { tag: "if", id: freshId(), cond: go(t.cond), then: go(t.then), else: go(t.else) };
      case "abs": {
        if (t.param === x) return copy(t); // x is shadowed: stop
        if (fvS.has(t.param) && freeVars(t.body).has(x)) {
          // Rename the binder: it would capture a free variable of s.
          const avoid = new Set([...fvS, ...freeVars(t.body), x]);
          const y = freshName(t.param, avoid);
          renamed.push([t.param, y]);
          const body = subst(t.param, { tag: "var", id: freshId(), name: y }, t.body);
          return { tag: "abs", id: freshId(), param: y, type: t.type, body: go(body) };
        }
        return { tag: "abs", id: freshId(), param: t.param, type: t.type, body: go(t.body) };
      }
      case "let": {
        const bound = go(t.bound);
        if (t.name === x) return { tag: "let", id: freshId(), name: t.name, bound, body: copy(t.body) };
        if (fvS.has(t.name) && freeVars(t.body).has(x)) {
          const avoid = new Set([...fvS, ...freeVars(t.body), x]);
          const y = freshName(t.name, avoid);
          renamed.push([t.name, y]);
          const body = subst(t.name, { tag: "var", id: freshId(), name: y }, t.body);
          return { tag: "let", id: freshId(), name: y, bound, body: go(body) };
        }
        return { tag: "let", id: freshId(), name: t.name, bound, body: go(t.body) };
      }
    }
  };
  return go(t);
}

// ------------------------------------------------------------------ steps

interface Contracted {
  rule: string;
  result: Term;
  subst?: Subst;
}

/** Contract `t` if it is a redex under `strategy`. */
function contract(t: Term, strategy: Strategy): Contracted | null {
  if (t.tag === "app") {
    const f = t.fn;
    if (f.tag === "abs" && (strategy !== "cbv" || isValue(t.arg))) {
      const renamed: [string, string][] = [];
      const result = subst(f.param, t.arg, f.body, renamed);
      return { rule: "E-AppAbs", result, subst: { variable: f.param, replacement: t.arg, renamed } };
    }
    if (f.tag === "const" && t.arg.tag === "num") {
      const n = t.arg.value;
      if (f.name === "succ") return { rule: "E-Succ", result: { tag: "num", id: freshId(), value: n + 1 } };
      if (f.name === "pred")
        return { rule: n === 0 ? "E-PredZero" : "E-Pred", result: { tag: "num", id: freshId(), value: Math.max(0, n - 1) } };
      return { rule: n === 0 ? "E-IsZeroZero" : "E-IsZeroSucc", result: { tag: "bool", id: freshId(), value: n === 0 } };
    }
  }
  if (t.tag === "if" && t.cond.tag === "bool") {
    return t.cond.value
      ? { rule: "E-IfTrue", result: copy(t.then) }
      : { rule: "E-IfFalse", result: copy(t.else) };
  }
  if (t.tag === "let" && (strategy !== "cbv" || isValue(t.bound))) {
    const renamed: [string, string][] = [];
    const result = subst(t.name, t.bound, t.body, renamed);
    return {
      rule: strategy === "cbv" ? "E-LetV" : "E-Let",
      result,
      subst: { variable: t.name, replacement: t.bound, renamed },
    };
  }
  return null;
}

interface Found {
  rules: string[];
  after: Term;
  redexId: number;
  resultId: number;
  contracted: Contracted;
}

function find(t: Term, strategy: Strategy): Found | null {
  const c = contract(t, strategy);
  if (c) return { rules: [c.rule], after: c.result, redexId: t.id, resultId: c.result.id, contracted: c };
  const wrap = (rule: string, inner: Found | null, rebuild: (x: Term) => Term): Found | null =>
    inner ? { ...inner, rules: [rule, ...inner.rules], after: rebuild(inner.after) } : null;
  switch (t.tag) {
    case "app": {
      // E-App1: reduce the function position first.
      if (strategy === "normal" || !isValue(t.fn)) {
        const r = wrap("E-App1", find(t.fn, strategy), (x) => ({ ...t, fn: x }));
        if (r) return r;
        if (strategy !== "normal") return null;
      }
      // E-App2: the argument, when the function is a value (always under
      // cbv; under cbn only for the strict constants).
      if (strategy === "cbv" || strategy === "normal" || t.fn.tag === "const") {
        return wrap("E-App2", find(t.arg, strategy), (x) => ({ ...t, arg: x }));
      }
      return null;
    }
    case "if": {
      const r = wrap("E-If", find(t.cond, strategy), (x) => ({ ...t, cond: x }));
      if (r || strategy !== "normal") return r;
      return (
        wrap("E-IfThen", find(t.then, strategy), (x) => ({ ...t, then: x })) ??
        wrap("E-IfElse", find(t.else, strategy), (x) => ({ ...t, else: x }))
      );
    }
    case "let":
      return wrap("E-Let1", find(t.bound, strategy), (x) => ({ ...t, bound: x }));
    case "abs":
      if (strategy !== "normal") return null;
      return wrap("E-Abs", find(t.body, strategy), (x) => ({ ...t, body: x }));
    default:
      return null;
  }
}

/** One step, or null when `t` is a normal form (or stuck). */
export function step(t: Term, strategy: Strategy): Step | null {
  const f = find(t, strategy);
  if (!f) return null;
  return {
    rules: f.rules,
    rule: f.contracted.rule,
    before: t,
    after: f.after,
    redexId: f.redexId,
    resultId: f.resultId,
    subst: f.contracted.subst,
  };
}

/** The reduction sequence from `t` (at most `limit` steps). */
export function evaluate(t: Term, strategy: Strategy, limit = 500): { steps: Step[]; final: Term; truncated: boolean } {
  const steps: Step[] = [];
  let cur = t;
  while (steps.length < limit) {
    const s = step(cur, strategy);
    if (!s) return { steps, final: cur, truncated: false };
    steps.push(s);
    cur = s.after;
  }
  return { steps, final: cur, truncated: true };
}

/** Find a node by id. */
export function findNode(t: Term, id: number): Term | undefined {
  if (t.id === id) return t;
  switch (t.tag) {
    case "abs":
      return findNode(t.body, id);
    case "app":
      return findNode(t.fn, id) ?? findNode(t.arg, id);
    case "if":
      return findNode(t.cond, id) ?? findNode(t.then, id) ?? findNode(t.else, id);
    case "let":
      return findNode(t.bound, id) ?? findNode(t.body, id);
    default:
      return undefined;
  }
}
