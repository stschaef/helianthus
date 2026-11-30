// LL(1) analysis: grammar parsing, nullable / FIRST / FOLLOW with the
// fixpoint iterations recorded, the parse table with conflicts, and a
// table-driven parser that records every step (with panic-mode recovery).
//
// Grammar syntax, one rule per line (or several alternatives with `|`):
//
//   E  -> T E'
//   E' -> + T E' | ε
//   F  -> ( E ) | id
//
// `->`, `→` or `::=` separate the head from the body. `ε`, `eps` or an empty
// alternative is the empty string. Symbols are separated by spaces; a quoted
// symbol ('+' or "+") is always a terminal. A symbol is a nonterminal when it
// is the head of some rule; every other symbol is a terminal. The first
// head is the start symbol. `#` starts a comment.

export const EPS = "ε";
export const END = "$";

export interface Production {
  index: number;
  head: string;
  body: string[]; // empty = ε
  line: number;
}

export interface Grammar {
  start: string;
  nonterminals: string[]; // in order of first appearance as a head
  terminals: string[]; // in order of first appearance
  productions: Production[];
}

export class GrammarError extends Error {
  constructor(
    message: string,
    public line: number,
  ) {
    super(message);
  }
}

export function parseGrammar(src: string): Grammar {
  const rules: { head: string; alts: string[][]; line: number }[] = [];
  const lines = src.split("\n");
  let last: { head: string; alts: string[][]; line: number } | null = null;
  lines.forEach((raw, i) => {
    const line = raw.replace(/(^|\s)#.*$/, "").trim();
    if (!line) return;
    const m = line.match(/^(\S+)\s*(->|→|::=)\s*(.*)$/);
    let head: string;
    let body: string;
    if (m) {
      head = m[1];
      body = m[3];
      last = { head, alts: [], line: i + 1 };
      rules.push(last);
    } else if (line.startsWith("|") && last) {
      body = line.slice(1);
      head = last.head;
    } else {
      throw new GrammarError(`line ${i + 1}: expected 'A -> ...' or '| ...'`, i + 1);
    }
    const cur = last!;
    for (const alt of splitAlts(body)) {
      cur.alts.push(alt);
    }
    void head;
  });
  if (rules.length === 0) throw new GrammarError("the grammar has no rules", 1);
  const heads = new Set(rules.map((r) => r.head));
  const nonterminals: string[] = [];
  for (const r of rules) if (!nonterminals.includes(r.head)) nonterminals.push(r.head);
  const terminals: string[] = [];
  const productions: Production[] = [];
  for (const r of rules) {
    for (const alt of r.alts) {
      const body: string[] = [];
      for (const s of alt) {
        const quoted = /^(['"]).+\1$/.test(s);
        const sym = quoted ? s.slice(1, -1) : s;
        if (sym === END) throw new GrammarError(`line ${r.line}: '$' is reserved for the end of input`, r.line);
        if (!quoted && heads.has(sym)) body.push(sym);
        else {
          if (heads.has(sym)) throw new GrammarError(`line ${r.line}: '${sym}' is both a terminal and a nonterminal`, r.line);
          if (!terminals.includes(sym)) terminals.push(sym);
          body.push(sym);
        }
      }
      productions.push({ index: productions.length, head: r.head, body, line: r.line });
    }
  }
  return { start: rules[0].head, nonterminals, terminals, productions };
}

function splitAlts(body: string): string[][] {
  // Split on | outside quotes.
  const alts: string[][] = [[]];
  const re = /'[^']*'|"[^"]*"|\||[^\s|]+/g;
  let m: RegExpExecArray | null;
  while ((m = re.exec(body))) {
    const tok = m[0];
    if (tok === "|") alts.push([]);
    else if (tok === "ε" || tok === "eps" || tok === "epsilon") {
      /* empty */
    } else alts[alts.length - 1].push(tok);
  }
  return alts;
}

export const isNonterminal = (g: Grammar, s: string) => g.nonterminals.includes(s);

export const showProduction = (p: Production) => `${p.head} → ${p.body.length ? p.body.join(" ") : EPS}`;

// ------------------------------------------------------------ fixpoints

export interface Iteration<T> {
  /** Values after this round. */
  value: T;
  /** Keys that changed in this round. */
  changed: string[];
}

export interface Analysis {
  grammar: Grammar;
  nullable: Set<string>;
  first: Map<string, Set<string>>;
  follow: Map<string, Set<string>>;
  nullableIters: Iteration<Set<string>>[];
  firstIters: Iteration<Map<string, Set<string>>>[];
  followIters: Iteration<Map<string, Set<string>>>[];
  table: Map<string, Map<string, Production[]>>;
  conflicts: Conflict[];
  /** Nonterminals that derive no terminal string, unreachable ones, and
   *  left-recursive ones (a cause of conflicts). */
  unproductive: string[];
  unreachable: string[];
  leftRecursive: string[];
}

export interface Conflict {
  nonterminal: string;
  terminal: string;
  productions: Production[];
  kind: "FIRST/FIRST" | "FIRST/FOLLOW";
}

const cloneMap = (m: Map<string, Set<string>>) => new Map([...m].map(([k, v]) => [k, new Set(v)]));

/** FIRST of a sequence, given FIRST and nullable of nonterminals. */
export function firstOfSeq(
  g: Grammar,
  seq: string[],
  first: Map<string, Set<string>>,
  nullable: Set<string>,
): { set: Set<string>; nullable: boolean } {
  const out = new Set<string>();
  for (const s of seq) {
    if (!isNonterminal(g, s)) {
      out.add(s);
      return { set: out, nullable: false };
    }
    for (const t of first.get(s) ?? []) out.add(t);
    if (!nullable.has(s)) return { set: out, nullable: false };
  }
  return { set: out, nullable: true };
}

export function analyze(g: Grammar): Analysis {
  // Nullable: round-based (Jacobi) iteration, so each round is visible.
  const nullable = new Set<string>();
  const nullableIters: Iteration<Set<string>>[] = [];
  for (;;) {
    const changed: string[] = [];
    const prev = new Set(nullable);
    for (const p of g.productions) {
      if (!prev.has(p.head) && !nullable.has(p.head) && p.body.every((s) => prev.has(s))) {
        nullable.add(p.head);
        changed.push(p.head);
      }
    }
    nullableIters.push({ value: new Set(nullable), changed });
    if (changed.length === 0) break;
  }

  // FIRST.
  const first = new Map<string, Set<string>>(g.nonterminals.map((n) => [n, new Set<string>()]));
  const firstIters: Iteration<Map<string, Set<string>>>[] = [];
  for (;;) {
    const prev = cloneMap(first);
    const changed = new Set<string>();
    for (const p of g.productions) {
      const f = firstOfSeq(g, p.body, prev, nullable).set;
      const cur = first.get(p.head)!;
      for (const t of f)
        if (!cur.has(t)) {
          cur.add(t);
          changed.add(p.head);
        }
    }
    firstIters.push({ value: cloneMap(first), changed: [...changed] });
    if (changed.size === 0) break;
  }

  // FOLLOW.
  const follow = new Map<string, Set<string>>(g.nonterminals.map((n) => [n, new Set<string>()]));
  follow.get(g.start)!.add(END);
  const followIters: Iteration<Map<string, Set<string>>>[] = [{ value: cloneMap(follow), changed: [g.start] }];
  for (;;) {
    const prev = cloneMap(follow);
    const changed = new Set<string>();
    for (const p of g.productions) {
      p.body.forEach((s, i) => {
        if (!isNonterminal(g, s)) return;
        const rest = firstOfSeq(g, p.body.slice(i + 1), first, nullable);
        const cur = follow.get(s)!;
        const add = (t: string) => {
          if (!cur.has(t)) {
            cur.add(t);
            changed.add(s);
          }
        };
        rest.set.forEach(add);
        if (rest.nullable) prev.get(p.head)!.forEach(add);
      });
    }
    followIters.push({ value: cloneMap(follow), changed: [...changed] });
    if (changed.size === 0) break;
  }

  // Table.
  const table = new Map<string, Map<string, Production[]>>(g.nonterminals.map((n) => [n, new Map()]));
  const put = (a: string, t: string, p: Production) => {
    const row = table.get(a)!;
    const cell = row.get(t) ?? [];
    if (!cell.includes(p)) cell.push(p);
    row.set(t, cell);
  };
  for (const p of g.productions) {
    const f = firstOfSeq(g, p.body, first, nullable);
    f.set.forEach((t) => put(p.head, t, p));
    if (f.nullable) follow.get(p.head)!.forEach((t) => put(p.head, t, p));
  }
  const conflicts: Conflict[] = [];
  for (const [a, row] of table) {
    for (const [t, cell] of row) {
      if (cell.length > 1) {
        const viaFirst = cell.filter((p) => firstOfSeq(g, p.body, first, nullable).set.has(t));
        conflicts.push({
          nonterminal: a,
          terminal: t,
          productions: cell,
          kind: viaFirst.length > 1 ? "FIRST/FIRST" : "FIRST/FOLLOW",
        });
      }
    }
  }

  return {
    grammar: g,
    nullable,
    first,
    follow,
    nullableIters,
    firstIters,
    followIters,
    table,
    conflicts,
    unproductive: unproductive(g),
    unreachable: unreachable(g),
    leftRecursive: leftRecursive(g, nullable),
  };
}

function unproductive(g: Grammar): string[] {
  const prod = new Set<string>();
  let changed = true;
  while (changed) {
    changed = false;
    for (const p of g.productions) {
      if (!prod.has(p.head) && p.body.every((s) => !isNonterminal(g, s) || prod.has(s))) {
        prod.add(p.head);
        changed = true;
      }
    }
  }
  return g.nonterminals.filter((n) => !prod.has(n));
}

function unreachable(g: Grammar): string[] {
  const seen = new Set([g.start]);
  const todo = [g.start];
  while (todo.length) {
    const a = todo.pop()!;
    for (const p of g.productions)
      if (p.head === a)
        for (const s of p.body)
          if (isNonterminal(g, s) && !seen.has(s)) {
            seen.add(s);
            todo.push(s);
          }
  }
  return g.nonterminals.filter((n) => !seen.has(n));
}

function leftRecursive(g: Grammar, nullable: Set<string>): string[] {
  // A ⇒+ A α: edges A → B when B starts a body after nullable symbols.
  const edges = new Map<string, Set<string>>(g.nonterminals.map((n) => [n, new Set()]));
  for (const p of g.productions) {
    for (const s of p.body) {
      if (!isNonterminal(g, s)) break;
      edges.get(p.head)!.add(s);
      if (!nullable.has(s)) break;
    }
  }
  return g.nonterminals.filter((a) => {
    const seen = new Set<string>();
    const todo = [...edges.get(a)!];
    while (todo.length) {
      const b = todo.pop()!;
      if (b === a) return true;
      if (seen.has(b)) continue;
      seen.add(b);
      todo.push(...edges.get(b)!);
    }
    return false;
  });
}

// --------------------------------------------------------------- lexing

/** Split input into terminals: whitespace separates; otherwise the longest
 *  terminal matching at the position wins; identifiers and numbers become
 *  `id` / `num` (or `number` / `string` for JSON-style grammars) when the
 *  grammar has such a terminal and the word is not itself a terminal. */
export function tokenize(g: Grammar, input: string): { tokens: { sym: string; text: string }[]; error?: string } {
  const tokens: { sym: string; text: string }[] = [];
  const terms = [...g.terminals].sort((a, b) => b.length - a.length);
  const has = (t: string) => g.terminals.includes(t);
  let i = 0;
  while (i < input.length) {
    if (/\s/.test(input[i])) {
      i++;
      continue;
    }
    const rest = input.slice(i);
    const word = rest.match(/^[A-Za-z_][A-Za-z0-9_]*/)?.[0];
    const numm = rest.match(/^-?[0-9]+(\.[0-9]+)?/)?.[0];
    const str = rest.match(/^"([^"\\]|\\.)*"/)?.[0];
    if (str && has("string") && !terms.some((t) => rest.startsWith(t) && t.length >= str.length)) {
      tokens.push({ sym: "string", text: str });
      i += str.length;
      continue;
    }
    if (word) {
      if (has(word)) tokens.push({ sym: word, text: word });
      else if (has("id")) tokens.push({ sym: "id", text: word });
      else if (has("ident")) tokens.push({ sym: "ident", text: word });
      else {
        // maybe several single-letter terminals: fall through to maximal munch
        const t = terms.find((t) => rest.startsWith(t));
        if (!t) return { tokens, error: `'${word}' is not a terminal of the grammar` };
        tokens.push({ sym: t, text: t });
        i += t.length;
        continue;
      }
      i += word.length;
      continue;
    }
    if (numm && !has(numm) && (has("num") || has("number") || has("int"))) {
      tokens.push({ sym: has("num") ? "num" : has("number") ? "number" : "int", text: numm });
      i += numm.length;
      continue;
    }
    const t = terms.find((t) => rest.startsWith(t));
    if (!t) return { tokens, error: `unexpected '${input[i]}' at position ${i + 1}` };
    tokens.push({ sym: t, text: t });
    i += t.length;
  }
  return { tokens };
}

// --------------------------------------------------------------- parsing

export interface TreeNode {
  id: number;
  sym: string;
  children: TreeNode[];
  /** Matched token text for terminals. */
  text?: string;
  /** The production used, for nonterminals. */
  production?: Production;
  /** Created by error recovery (missing/skipped). */
  error?: boolean;
}

export type Action =
  | { kind: "expand"; nonterminal: string; production: Production; lookahead: string }
  | { kind: "match"; terminal: string; text: string }
  | { kind: "accept" }
  | { kind: "error"; message: string; expected: string[]; recovery: string }
  | { kind: "conflict"; nonterminal: string; lookahead: string; productions: Production[]; chosen: Production };

export interface ParseStep {
  /** Stack before the action, bottom first, with tree node ids. */
  stack: { sym: string; node: number }[];
  /** Index of the next input token. */
  pos: number;
  action: Action;
  /** Ids of tree nodes that exist after this step. */
  visible: number[];
}

export interface ParseResult {
  tokens: { sym: string; text: string }[];
  steps: ParseStep[];
  tree: TreeNode;
  ok: boolean;
  errors: string[];
}

export function parse(a: Analysis, input: string, maxSteps = 2000): ParseResult {
  const g = a.grammar;
  const lexed = tokenize(g, input);
  const tokens = [...lexed.tokens, { sym: END, text: END }];
  let nid = 0;
  const root: TreeNode = { id: nid++, sym: g.start, children: [] };
  const endNode: TreeNode = { id: nid++, sym: END, children: [] };
  const stack: { sym: string; node: TreeNode }[] = [
    { sym: END, node: endNode },
    { sym: g.start, node: root },
  ];
  const visible = new Set<number>([root.id]);
  const steps: ParseStep[] = [];
  const errors: string[] = [];
  let pos = 0;
  let ok = true;
  if (lexed.error) {
    errors.push(lexed.error);
    ok = false;
  }
  const snap = () => stack.map((e) => ({ sym: e.sym, node: e.node.id }));
  const record = (action: Action, before: { sym: string; node: number }[], p: number) =>
    steps.push({ stack: before, pos: p, action, visible: [...visible] });

  let sinceMatch = 0;
  const loopLimit = 30 + 4 * g.nonterminals.length;
  while (steps.length < maxSteps) {
    const top = stack[stack.length - 1];
    if (sinceMatch > loopLimit) {
      const msg =
        `the parser is looping: ${sinceMatch} expansions without consuming input ` +
        `(left recursion makes a predictive parser expand the same nonterminal forever)`;
      errors.push(msg);
      ok = false;
      record({ kind: "error", message: msg, expected: [], recovery: "give up" }, snap(), pos);
      break;
    }
    const la = tokens[pos];
    const before = snap();
    if (top.sym === END && la.sym === END) {
      record({ kind: "accept" }, before, pos);
      break;
    }
    if (top.sym === END) {
      // Input left over.
      const msg = `unexpected '${la.text}' after a complete ${g.start}; expected end of input`;
      errors.push(msg);
      ok = false;
      record({ kind: "error", message: msg, expected: [END], recovery: `skip '${la.text}'` }, before, pos);
      pos++;
      continue;
    }
    if (!isNonterminal(g, top.sym)) {
      if (top.sym === la.sym) {
        stack.pop();
        top.node.text = la.text;
        record({ kind: "match", terminal: top.sym, text: la.text }, before, pos);
        pos++;
        sinceMatch = 0;
      } else {
        const msg = `expected '${top.sym}' but found '${la.text}'`;
        errors.push(msg);
        ok = false;
        stack.pop();
        top.node.error = true;
        top.node.text = "missing";
        record({ kind: "error", message: msg, expected: [top.sym], recovery: `insert the missing '${top.sym}' (pop it)` }, before, pos);
      }
      continue;
    }
    const cell = a.table.get(top.sym)!.get(la.sym) ?? [];
    if (cell.length === 0) {
      const expected = [...a.table.get(top.sym)!.keys()];
      const follow = a.follow.get(top.sym)!;
      ok = false;
      const msg =
        `no rule for ${top.sym} on '${la.text}': expected ` + (expected.length ? expected.map((t) => `'${t}'`).join(", ") : "nothing");
      errors.push(msg);
      // Panic mode: skip input until a token in FOLLOW(A) (pop A) or one
      // that starts A (retry).
      if (la.sym !== END && !follow.has(la.sym)) {
        record({ kind: "error", message: msg, expected, recovery: `skip '${la.text}' (not in FOLLOW(${top.sym}))` }, before, pos);
        pos++;
      } else {
        stack.pop();
        top.node.error = true;
        record({ kind: "error", message: msg, expected, recovery: `pop ${top.sym} ('${la.text}' ∈ FOLLOW(${top.sym}))` }, before, pos);
      }
      continue;
    }
    const prod = cell[0];
    sinceMatch++;
    stack.pop();
    const kids: TreeNode[] = prod.body.map((s) => ({ id: nid++, sym: s, children: [] }));
    if (prod.body.length === 0) kids.push({ id: nid++, sym: EPS, children: [], text: EPS });
    top.node.children = kids;
    top.node.production = prod;
    kids.forEach((k) => visible.add(k.id));
    for (let i = prod.body.length - 1; i >= 0; i--) stack.push({ sym: prod.body[i], node: kids[i] });
    if (cell.length > 1) {
      record({ kind: "conflict", nonterminal: top.sym, lookahead: la.sym, productions: cell, chosen: prod }, before, pos);
    } else {
      record({ kind: "expand", nonterminal: top.sym, production: prod, lookahead: la.sym }, before, pos);
    }
  }
  if (steps.length >= maxSteps) {
    errors.push(`stopped after ${maxSteps} steps`);
    ok = false;
  }
  return { tokens, steps, tree: root, ok, errors };
}

/** Leaves of the parse tree (the yield), skipping ε. */
export function treeYield(t: TreeNode): string[] {
  if (t.children.length === 0) return t.sym === EPS ? [] : [t.sym];
  return t.children.flatMap(treeYield);
}

export const setStr = (s: Set<string>) => `{${[...s].sort().join(", ")}}`;

// ---------------------------------------------------------------- presets

export const PRESETS: { name: string; grammar: string; input: string; note: string }[] = [
  {
    name: "Arithmetic (LL(1))",
    grammar: `# Expressions, left recursion removed and left-factored
E  -> T E'
E' -> + T E' | ε
T  -> F T'
T' -> * F T' | ε
F  -> ( E ) | id`,
    input: "id + id * ( id + id )",
    note: "The classic textbook grammar: E → E + T | T becomes E → T E′ with E′ → + T E′ | ε.",
  },
  {
    name: "JSON subset",
    grammar: `Value    -> Object | Array | string | number | true | false | null
Object   -> { Members }
Members  -> Pair MoreMem | ε
MoreMem  -> , Pair MoreMem | ε
Pair     -> string : Value
Array    -> [ Elements ]
Elements -> Value MoreEl | ε
MoreEl   -> , Value MoreEl | ε`,
    input: `{ "a": [1, 2, true], "b": { "c": null } }`,
    note: "Lists are written with a 'more' nonterminal, so every choice is decided by one token.",
  },
  {
    name: "Left-recursive (not LL(1))",
    grammar: `# Left recursion: FIRST(E + T) and FIRST(T) overlap
E -> E + T | T
T -> T * F | F
F -> ( E ) | id`,
    input: "id + id",
    note: "Every cell for E and T on '(' and 'id' holds two productions: a FIRST/FIRST conflict.",
  },
  {
    name: "Dangling else (not LL(1))",
    grammar: `S  -> if c then S S' | other
S' -> else S | ε`,
    input: "if c then if c then other else other",
    note: "On 'else', S′ can either take the else or derive ε (else ∈ FOLLOW(S′)): a FIRST/FOLLOW conflict. The parser picks the first production, attaching the else to the nearest if.",
  },
];
