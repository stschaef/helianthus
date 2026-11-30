// Type checking with derivation trees.
//
// Rules (Γ ⊢ t : T):
//   T-Var    x:T ∈ Γ                                   ⟹  Γ ⊢ x : T
//   T-Abs    Γ, x:T₁ ⊢ t : T₂                          ⟹  Γ ⊢ λx:T₁. t : T₁ → T₂
//   T-App    Γ ⊢ t₁ : T₁ → T₂    Γ ⊢ t₂ : T₁           ⟹  Γ ⊢ t₁ t₂ : T₂
//   T-Nat                                              ⟹  Γ ⊢ n : Nat
//   T-True / T-False                                   ⟹  Γ ⊢ true : Bool
//   T-Succ, T-Pred                                     ⟹  Γ ⊢ succ : Nat → Nat
//   T-IsZero                                           ⟹  Γ ⊢ iszero : Nat → Bool
//   T-If     Γ ⊢ t₁ : Bool   Γ ⊢ t₂ : T   Γ ⊢ t₃ : T  ⟹  Γ ⊢ if t₁ then t₂ else t₃ : T
//   T-Let    Γ ⊢ t₁ : T₁     Γ, x:T₁ ⊢ t₂ : T₂         ⟹  Γ ⊢ let x = t₁ in t₂ : T₂

import { Bool, Nat, Span, Term, Type, arrow, show as showTerm, showType, typeEq } from "./syntax";

export type Ctx = [string, Type][];

export interface TypeErrorInfo {
  /** Node the error is reported on. */
  nodeId: number;
  span?: Span;
  message: string;
  /** A longer, beginner-friendly explanation. */
  explanation: string;
}

export interface Derivation {
  id: number;
  rule: string;
  ctx: Ctx;
  term: Term;
  /** Type when the judgement holds; undefined when it failed. */
  type?: Type;
  premises: Derivation[];
  /** Side condition shown next to the rule (for T-Var: x:T ∈ Γ). */
  side?: string;
  error?: TypeErrorInfo;
}

export interface CheckResult {
  derivation: Derivation;
  type?: Type;
  errors: TypeErrorInfo[];
  /** Order in which judgements were opened ("goal") and closed ("done"),
   *  for step-by-step construction of the derivation. */
  trace: { kind: "goal" | "done"; node: Derivation }[];
}

export const ctxLookup = (ctx: Ctx, x: string): Type | undefined => {
  for (let i = ctx.length - 1; i >= 0; i--) if (ctx[i][0] === x) return ctx[i][1];
  return undefined;
};

export function showCtx(ctx: Ctx): string {
  if (ctx.length === 0) return "∅";
  // Shadowed bindings are shown as they are (the rightmost wins).
  return ctx.map(([x, t]) => `${x}:${showType(t)}`).join(", ");
}

let dId = 1;

export function typecheck(t: Term, ctx: Ctx = []): CheckResult {
  const errors: TypeErrorInfo[] = [];
  const trace: CheckResult["trace"] = [];

  const go = (t: Term, ctx: Ctx): Derivation => {
    const d: Derivation = { id: dId++, rule: "", ctx, term: t, premises: [] };
    trace.push({ kind: "goal", node: d });
    const fail = (message: string, explanation: string, at: Term = t) => {
      const e = { nodeId: at.id, span: at.span, message, explanation };
      if (!d.error) d.error = e;
      errors.push(e);
    };
    switch (t.tag) {
      case "var": {
        d.rule = "T-Var";
        const ty = ctxLookup(ctx, t.name);
        if (ty) {
          d.type = ty;
          d.side = `${t.name}:${showType(ty)} ∈ Γ`;
        } else {
          d.side = `${t.name} ∉ Γ`;
          fail(
            `unbound variable '${t.name}'`,
            `The variable '${t.name}' is not in the typing context Γ = {${showCtx(ctx)}}. ` +
              `Variables must be introduced by a λ or a let before they are used.`,
          );
        }
        break;
      }
      case "num":
        d.rule = "T-Nat";
        d.type = Nat;
        break;
      case "bool":
        d.rule = t.value ? "T-True" : "T-False";
        d.type = Bool;
        break;
      case "const":
        d.rule = t.name === "succ" ? "T-Succ" : t.name === "pred" ? "T-Pred" : "T-IsZero";
        d.type = t.name === "iszero" ? arrow(Nat, Bool) : arrow(Nat, Nat);
        break;
      case "abs": {
        d.rule = "T-Abs";
        const body = go(t.body, [...ctx, [t.param, t.type]]);
        d.premises.push(body);
        if (body.type) d.type = arrow(t.type, body.type);
        break;
      }
      case "app": {
        d.rule = "T-App";
        const f = go(t.fn, ctx);
        const a = go(t.arg, ctx);
        d.premises.push(f, a);
        if (f.type && a.type) {
          if (f.type.tag !== "arrow") {
            fail(
              `'${short(t.fn)}' has type ${showType(f.type)} and cannot be applied`,
              `Only functions can be applied to arguments. T-App needs the left-hand side to have a function type ` +
                `T₁ → T₂, but '${short(t.fn)}' has type ${showType(f.type)}.`,
              t.fn,
            );
          } else if (!typeEq(f.type.from, a.type)) {
            fail(
              `argument has type ${showType(a.type)}, expected ${showType(f.type.from)}`,
              `The function '${short(t.fn)}' has type ${showType(f.type)}, so T-App requires its argument to have ` +
                `type ${showType(f.type.from)}; but '${short(t.arg)}' has type ${showType(a.type)}.`,
              t.arg,
            );
          } else {
            d.type = f.type.to;
          }
        }
        break;
      }
      case "if": {
        d.rule = "T-If";
        const c = go(t.cond, ctx);
        const a = go(t.then, ctx);
        const b = go(t.else, ctx);
        d.premises.push(c, a, b);
        let ok = !!(c.type && a.type && b.type);
        if (c.type && c.type.tag !== "bool") {
          ok = false;
          fail(
            `condition has type ${showType(c.type)}, expected Bool`,
            `T-If requires the condition to be a boolean. Use iszero to turn a number into a boolean.`,
            t.cond,
          );
        }
        if (a.type && b.type && !typeEq(a.type, b.type)) {
          ok = false;
          fail(
            `branches have different types: ${showType(a.type)} and ${showType(b.type)}`,
            `Both branches of an if must have the same type T, since the whole expression has type T whichever ` +
              `branch is taken.`,
            t.else,
          );
        }
        if (ok) d.type = a.type;
        break;
      }
      case "let": {
        d.rule = "T-Let";
        const b = go(t.bound, ctx);
        d.premises.push(b);
        if (b.type) {
          const body = go(t.body, [...ctx, [t.name, b.type]]);
          d.premises.push(body);
          if (body.type) d.type = body.type;
        }
        break;
      }
    }
    trace.push({ kind: "done", node: d });
    return d;
  };

  const derivation = go(t, ctx);
  return { derivation, type: derivation.type, errors, trace };
}

function short(t: Term): string {
  const s = showTerm(t);
  return s.length > 40 ? s.slice(0, 37) + "…" : s;
}

/** Count the nodes of a derivation. */
export function derivationSize(d: Derivation): number {
  return 1 + d.premises.reduce((n, p) => n + derivationSize(p), 0);
}
