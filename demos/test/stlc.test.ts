import { test } from "node:test";
import assert from "node:assert/strict";

import {
  Bool,
  Nat,
  ParseError,
  alphaEq,
  app,
  arrow,
  freeVars,
  lam,
  num,
  parseTerm,
  parseType,
  show,
  showType,
  v,
} from "../src/stlc/syntax";
import { typecheck } from "../src/stlc/typecheck";
import { evaluate, step, subst } from "../src/stlc/evaluate";

const ty = (src: string) => showType(typecheck(parseTerm(src)).type!);

test("parse types: arrows associate to the right", () => {
  assert.equal(showType(parseType("Nat -> Nat -> Bool")), "Nat → Nat → Bool");
  assert.equal(showType(parseType("(Nat -> Nat) -> Bool")), "(Nat → Nat) → Bool");
  assert.deepEqual(parseType("Nat→Bool"), arrow(Nat, Bool));
});

test("parse terms: application is left associative, lambdas extend right", () => {
  assert.equal(show(parseTerm("f x y")), "f x y");
  assert.equal(show(parseTerm("f (x y)")), "f (x y)");
  assert.equal(show(parseTerm("\\x:Nat. f x")), "λx:Nat. f x");
  assert.equal(show(parseTerm("(\\x:Nat. x) 3")), "(λx:Nat. x) 3");
  assert.equal(show(parseTerm("f \\x:Nat. x")), "f (λx:Nat. x)".replace("(λx:Nat. x)", "λx:Nat. x"));
  assert.equal(show(parseTerm("(\\x:Nat. \\f:Nat->Nat. f x) 3 succ")), "(λx:Nat. λf:Nat → Nat. f x) 3 succ");
  assert.equal(show(parseTerm("if iszero 0 then 1 else 2")), "if iszero 0 then 1 else 2");
  assert.equal(show(parseTerm("let x = 1 in succ x")), "let x = 1 in succ x");
});

test("printer round-trips", () => {
  for (const src of [
    "(λx:Nat. λf:Nat → Nat. f x) 3 succ",
    "λf:(Nat → Nat) → Nat. f (λx:Nat. x)",
    "(λx:Bool. x) ((λy:Bool. y) true)",
    "(if true then succ else pred) 3",
    "f (λx:Nat. x) y",
  ]) {
    const t = parseTerm(src);
    assert.ok(alphaEq(parseTerm(show(t)), t), src);
    assert.equal(show(parseTerm(show(t))), show(t));
  }
});

test("parse errors are localized", () => {
  assert.throws(() => parseTerm("\\x. x"), (e: ParseError) => e instanceof ParseError && e.span.from === 2);
  assert.throws(() => parseTerm("(f x"), (e: ParseError) => /close the parenthesis/.test(e.message));
  assert.throws(() => parseTerm("f x)"), (e: ParseError) => /unbalanced/.test(e.message));
  assert.throws(() => parseTerm("\\if:Nat. x"), (e: ParseError) => /keyword/.test(e.message));
});

test("typing rules", () => {
  assert.equal(ty("3"), "Nat");
  assert.equal(ty("true"), "Bool");
  assert.equal(ty("succ"), "Nat → Nat");
  assert.equal(ty("iszero"), "Nat → Bool");
  assert.equal(ty("\\x:Nat. x"), "Nat → Nat");
  assert.equal(ty("\\f:Nat->Nat. \\x:Nat. f (f x)"), "(Nat → Nat) → Nat → Nat");
  assert.equal(ty("(\\x:Nat. \\f:Nat->Nat. f x) 3 succ"), "Nat");
  assert.equal(ty("if iszero 0 then \\x:Nat. x else succ"), "Nat → Nat");
  assert.equal(ty("let d = \\x:Nat. succ (succ x) in d (d 1)"), "Nat");
  // shadowing: the innermost binding wins
  assert.equal(ty("\\x:Bool. \\x:Nat. x"), "Bool → Nat → Nat");
});

test("derivation tree shape and rule names", () => {
  const r = typecheck(parseTerm("(\\x:Nat. succ x) 2"));
  const d = r.derivation;
  assert.equal(d.rule, "T-App");
  assert.deepEqual(
    d.premises.map((p) => p.rule),
    ["T-Abs", "T-Nat"],
  );
  const body = d.premises[0].premises[0];
  assert.equal(body.rule, "T-App");
  assert.deepEqual(body.ctx.map(([x, t]) => `${x}:${showType(t)}`), ["x:Nat"]);
  assert.equal(body.premises[1].rule, "T-Var");
  assert.equal(body.premises[1].side, "x:Nat ∈ Γ");
  // The trace opens and closes every judgement once, parents around children.
  assert.equal(r.trace.length, 2 * 6);
  assert.equal(r.trace[0].kind, "goal");
  assert.equal(r.trace[0].node, d);
  assert.equal(r.trace[r.trace.length - 1].node, d);
});

test("type errors are localized and explained", () => {
  const src = "(\\x:Nat. x) true";
  const r = typecheck(parseTerm(src));
  assert.equal(r.type, undefined);
  assert.equal(r.errors.length, 1);
  const e = r.errors[0];
  assert.match(e.message, /argument has type Bool, expected Nat/);
  assert.equal(src.slice(e.span!.from, e.span!.to), "true");
  assert.match(e.explanation, /T-App/);

  const r2 = typecheck(parseTerm("3 4"));
  assert.match(r2.errors[0].message, /cannot be applied/);

  const r3 = typecheck(parseTerm("\\x:Nat. y"));
  assert.match(r3.errors[0].message, /unbound variable 'y'/);
  assert.equal(r3.derivation.premises[0].error!.message, r3.errors[0].message);

  const r4 = typecheck(parseTerm("if 0 then 1 else true"));
  assert.equal(r4.errors.length, 2);
  assert.match(r4.errors[0].message, /condition has type Nat/);
  assert.match(r4.errors[1].message, /branches have different types/);
});

test("capture-avoiding substitution", () => {
  // [x ↦ y](λy:Nat. x) = λy':Nat. y
  const renamed: [string, string][] = [];
  const r = subst("x", v("y"), lam("y", Nat, v("x")), renamed);
  assert.equal(show(r), "λy':Nat. y");
  assert.deepEqual(renamed, [["y", "y'"]]);
  // no renaming when the binder does not occur free in the replacement
  assert.equal(show(subst("x", v("z"), lam("y", Nat, v("x")))), "λy:Nat. z");
  // shadowed: [x ↦ s](λx. x) = λx. x
  assert.equal(show(subst("x", num(1), lam("x", Nat, v("x")))), "λx:Nat. x");
  // fresh names avoid both the replacement's and the body's free variables
  const r2 = subst("x", app(v("y"), v("y'")), lam("y", Nat, app(v("x"), v("y"))));
  assert.equal(show(r2), "λy'':Nat. y y' y''");
  assert.ok(!freeVars(r2).has("y''"));
});

const trace = (src: string, s: "cbv" | "cbn" | "normal") => {
  const r = evaluate(parseTerm(src), s);
  return { terms: r.steps.map((x) => show(x.after)), rules: r.steps.map((x) => x.rule), final: show(r.final) };
};

test("call-by-value reduction sequence", () => {
  const r = trace("(\\x:Nat. \\f:Nat->Nat. f x) 3 succ", "cbv");
  assert.deepEqual(r.terms, ["(λf:Nat → Nat. f 3) succ", "succ 3", "4"]);
  assert.deepEqual(r.rules, ["E-AppAbs", "E-AppAbs", "E-Succ"]);
  const r2 = trace("(\\x:Nat. x) ((\\y:Nat. succ y) 1)", "cbv");
  assert.deepEqual(r2.terms, ["(λx:Nat. x) (succ 1)", "(λx:Nat. x) 2", "2"]);
  const s = step(parseTerm("(\\x:Nat. x) ((\\y:Nat. succ y) 1)"), "cbv")!;
  assert.deepEqual(s.rules, ["E-App2", "E-AppAbs"]);
});

test("call-by-name reduction sequence", () => {
  const r = trace("(\\x:Nat. x) ((\\y:Nat. succ y) 1)", "cbn");
  assert.deepEqual(r.terms, ["(λy:Nat. succ y) 1", "succ 1", "2"]);
  // an unused argument is never evaluated
  const r2 = trace("(\\x:Nat. 0) ((\\y:Nat. succ y) 1)", "cbn");
  assert.deepEqual(r2.terms, ["0"]);
  assert.equal(trace("(\\x:Nat. 0) ((\\y:Nat. succ y) 1)", "cbv").terms.length, 3);
});

test("conditionals, let and constants", () => {
  assert.equal(trace("if iszero (pred 1) then 10 else 20", "cbv").final, "10");
  assert.deepEqual(trace("if iszero (pred 1) then 10 else 20", "cbv").rules, [
    "E-Pred",
    "E-IsZeroZero",
    "E-IfTrue",
  ]);
  assert.equal(trace("let d = \\x:Nat. succ (succ x) in d (d 1)", "cbv").final, "5");
  assert.equal(trace("let d = \\x:Nat. succ (succ x) in d (d 1)", "cbn").final, "5");
  assert.equal(trace("pred 0", "cbv").rules[0], "E-PredZero");
});

test("normal order reduces under binders and renames to avoid capture", () => {
  const r = evaluate(parseTerm("\\y:Nat. (\\x:Nat. \\y:Nat. x) y"), "normal");
  assert.equal(r.steps.length, 1);
  assert.equal(show(r.final), "λy:Nat. λy':Nat. y");
  assert.deepEqual(r.steps[0].rules, ["E-Abs", "E-AppAbs"]);
  assert.deepEqual(r.steps[0].subst!.renamed, [["y", "y'"]]);
  // cbv stops at the λ
  assert.equal(evaluate(parseTerm("\\y:Nat. (\\x:Nat. x) y"), "cbv").steps.length, 0);
});

test("well-typed terms evaluate to values of their type", () => {
  for (const src of [
    "(\\f:Nat->Nat. \\x:Nat. f (f x)) succ 0",
    "(\\b:Bool. if b then 1 else 0) (iszero 0)",
    "let twice = \\f:Nat->Nat. \\x:Nat. f (f x) in twice (twice succ) 0",
  ]) {
    for (const s of ["cbv", "cbn", "normal"] as const) {
      const t = parseTerm(src);
      const before = showType(typecheck(t).type!);
      const r = evaluate(t, s);
      assert.equal(r.truncated, false);
      assert.equal(showType(typecheck(r.final).type!), before, `${src} under ${s}`);
    }
  }
  assert.equal(show(evaluate(parseTerm("let twice = \\f:Nat->Nat. \\x:Nat. f (f x) in twice (twice succ) 0"), "cbv").final), "4");
});

test("redex and contractum ids point into the terms", () => {
  const t = parseTerm("succ ((\\x:Nat. x) 1)");
  const s = step(t, "cbv")!;
  const inner = (t as any).arg;
  assert.equal(s.redexId, inner.id);
  assert.equal((s.after as any).arg.id, s.resultId);
  // untouched nodes keep their identity
  assert.equal((s.after as any).fn.id, (t as any).fn.id);
});
