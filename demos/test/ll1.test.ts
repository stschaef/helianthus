import { test } from "node:test";
import assert from "node:assert/strict";

import { PRESETS, analyze, parse, parseGrammar, setStr, showProduction, tokenize, treeYield } from "../src/ll1/grammar";

const arith = PRESETS[0].grammar;

test("grammar parsing: heads are nonterminals, the rest terminals", () => {
  const g = parseGrammar(arith);
  assert.equal(g.start, "E");
  assert.deepEqual(g.nonterminals, ["E", "E'", "T", "T'", "F"]);
  assert.deepEqual(g.terminals, ["+", "*", "(", ")", "id"]);
  assert.equal(g.productions.length, 8);
  assert.equal(showProduction(g.productions[2]), "E' → ε");
  // quoted terminals, continuation lines, `::=`, comments
  const g2 = parseGrammar("S ::= '|' x # comment\n  | ε\n");
  assert.deepEqual(g2.terminals, ["|", "x"]);
  assert.deepEqual(
    g2.productions.map((p) => p.body),
    [["|", "x"], []],
  );
  assert.throws(() => parseGrammar("nonsense"), /expected/);
});

test("nullable, FIRST and FOLLOW of the expression grammar (dragon book 4.28)", () => {
  const a = analyze(parseGrammar(arith));
  assert.equal(setStr(a.nullable), "{E', T'}");
  assert.equal(setStr(a.first.get("E")!), "{(, id}");
  assert.equal(setStr(a.first.get("T")!), "{(, id}");
  assert.equal(setStr(a.first.get("F")!), "{(, id}");
  assert.equal(setStr(a.first.get("E'")!), "{+}");
  assert.equal(setStr(a.first.get("T'")!), "{*}");
  assert.equal(setStr(a.follow.get("E")!), "{$, )}");
  assert.equal(setStr(a.follow.get("E'")!), "{$, )}");
  assert.equal(setStr(a.follow.get("T")!), "{$, ), +}");
  assert.equal(setStr(a.follow.get("T'")!), "{$, ), +}");
  assert.equal(setStr(a.follow.get("F")!), "{$, ), *, +}");
  assert.equal(a.conflicts.length, 0);
  assert.deepEqual(a.leftRecursive, []);
});

test("fixpoint iterations are recorded, the last round changes nothing", () => {
  const a = analyze(parseGrammar(arith));
  for (const iters of [a.nullableIters, a.firstIters, a.followIters]) {
    assert.ok(iters.length >= 2);
    assert.deepEqual(iters[iters.length - 1].changed, []);
  }
  // FIRST(F) is known after round 1; FIRST(E) needs F → T → E, one level per round.
  assert.equal(setStr(a.firstIters[0].value.get("F")!), "{(, id}");
  assert.equal(setStr(a.firstIters[0].value.get("E")!), "{}");
  assert.equal(setStr(a.firstIters[2].value.get("E")!), "{(, id}");
  assert.equal(a.firstIters.length, 4);
});

test("LL(1) table of the expression grammar", () => {
  const a = analyze(parseGrammar(arith));
  const cell = (n: string, t: string) => (a.table.get(n)!.get(t) ?? []).map(showProduction);
  assert.deepEqual(cell("E", "id"), ["E → T E'"]);
  assert.deepEqual(cell("E", "("), ["E → T E'"]);
  assert.deepEqual(cell("E", "+"), []);
  assert.deepEqual(cell("E'", "+"), ["E' → + T E'"]);
  assert.deepEqual(cell("E'", ")"), ["E' → ε"]);
  assert.deepEqual(cell("E'", "$"), ["E' → ε"]);
  assert.deepEqual(cell("T'", "+"), ["T' → ε"]);
  assert.deepEqual(cell("T'", "*"), ["T' → * F T'"]);
  assert.deepEqual(cell("F", "("), ["F → ( E )"]);
  assert.deepEqual(cell("F", "id"), ["F → id"]);
});

test("parse steps for id + id * id", () => {
  const a = analyze(parseGrammar(arith));
  const r = parse(a, "id + id * id");
  assert.equal(r.ok, true);
  assert.deepEqual(r.errors, []);
  const acts = r.steps.map((s) =>
    s.action.kind === "expand" ? showProduction(s.action.production) : s.action.kind === "match" ? `match ${s.action.terminal}` : s.action.kind,
  );
  assert.deepEqual(acts, [
    "E → T E'",
    "T → F T'",
    "F → id",
    "match id",
    "T' → ε",
    "E' → + T E'",
    "match +",
    "T → F T'",
    "F → id",
    "match id",
    "T' → * F T'",
    "match *",
    "F → id",
    "match id",
    "T' → ε",
    "E' → ε",
    "accept",
  ]);
  // stack before the first step: $ E
  assert.deepEqual(
    r.steps[0].stack.map((e) => e.sym),
    ["$", "E"],
  );
  // stack after expanding E: $ E' T (top last)
  assert.deepEqual(
    r.steps[1].stack.map((e) => e.sym),
    ["$", "E'", "T"],
  );
  assert.deepEqual(treeYield(r.tree), ["id", "+", "id", "*", "id"]);
  // the tree grows: later steps see more nodes
  assert.ok(r.steps[r.steps.length - 1].visible.length > r.steps[0].visible.length);
});

test("syntax errors: message, expected tokens, panic-mode recovery", () => {
  const a = analyze(parseGrammar(arith));
  const r = parse(a, "id + * id");
  assert.equal(r.ok, false);
  assert.match(r.errors[0], /no rule for T on '\*': expected '\(', 'id'/);
  const err = r.steps.find((s) => s.action.kind === "error")!;
  assert.equal(err.action.kind, "error");
  if (err.action.kind === "error") assert.match(err.action.recovery, /skip '\*'/);
  // it recovers and reaches the end
  assert.equal(r.steps[r.steps.length - 1].action.kind, "accept");

  const r2 = parse(a, "( id");
  assert.equal(r2.ok, false);
  assert.match(r2.errors.join("\n"), /expected '\)' but found '\$'/);

  const r3 = parse(a, "id id");
  assert.match(r3.errors[0], /no rule for T' on 'id'/);
});

test("tokenizer maps identifiers and numbers onto id / num / string", () => {
  const g = parseGrammar(arith);
  assert.deepEqual(
    tokenize(g, "x+(y1*z)").tokens.map((t) => t.sym),
    ["id", "+", "(", "id", "*", "id", ")"],
  );
  const j = parseGrammar(PRESETS[1].grammar);
  assert.deepEqual(
    tokenize(j, `{"a": [1, true]}`).tokens.map((t) => t.sym),
    ["{", "string", ":", "[", "number", ",", "true", "]", "}"],
  );
  assert.match(tokenize(g, "x ? y").error!, /unexpected '\?'/);
});

test("JSON subset parses", () => {
  const a = analyze(parseGrammar(PRESETS[1].grammar));
  assert.equal(a.conflicts.length, 0);
  const r = parse(a, PRESETS[1].input);
  assert.equal(r.ok, true, r.errors.join("; "));
  assert.equal(setStr(a.first.get("Value")!), '{[, false, null, number, string, true, {}');
  assert.equal(setStr(a.follow.get("Value")!), "{$, ,, ], }}");
});

test("left recursion gives FIRST/FIRST conflicts", () => {
  const a = analyze(parseGrammar(PRESETS[2].grammar));
  assert.deepEqual(a.leftRecursive, ["E", "T"]);
  const kinds = new Set(a.conflicts.map((c) => `${c.nonterminal},${c.terminal},${c.kind}`));
  assert.ok(kinds.has("E,id,FIRST/FIRST"));
  assert.ok(kinds.has("E,(,FIRST/FIRST"));
  assert.ok(kinds.has("T,id,FIRST/FIRST"));
});

test("dangling else gives a FIRST/FOLLOW conflict resolved to the nearest if", () => {
  const a = analyze(parseGrammar(PRESETS[3].grammar));
  assert.equal(a.conflicts.length, 1);
  const c = a.conflicts[0];
  assert.equal(c.nonterminal, "S'");
  assert.equal(c.terminal, "else");
  assert.equal(c.kind, "FIRST/FOLLOW");
  const r = parse(a, PRESETS[3].input);
  assert.equal(r.ok, true);
  assert.ok(r.steps.some((s) => s.action.kind === "conflict"));
});

test("presets are well-formed", () => {
  for (const p of PRESETS) {
    const a = analyze(parseGrammar(p.grammar));
    assert.deepEqual(a.unproductive, [], p.name);
    assert.deepEqual(a.unreachable, [], p.name);
    const r = parse(a, p.input);
    const last = r.steps[r.steps.length - 1].action;
    if (p.name.startsWith("Left-recursive")) {
      assert.equal(last.kind, "error");
      assert.match(r.errors.join(" "), /looping/);
      assert.ok(r.steps.length < 200);
    } else assert.equal(last.kind, "accept", p.name);
  }
});
