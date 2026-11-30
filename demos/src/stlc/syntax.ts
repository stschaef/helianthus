// Simply typed lambda calculus: types, terms, parser, printer.
//
// Concrete syntax:
//   types  T ::= Nat | Bool | T -> T | (T)           (-> is right associative)
//   terms  t ::= x | \x:T. t | λx:T. t | t t | (t)   (application is left associative)
//              | 0 | 1 | 2 | ... | true | false
//              | succ | pred | iszero                (constants of function type)
//              | if t then t else t | let x = t in t
// A lambda, `if` and `let` extend as far right as possible.

export type Type = { tag: "nat" } | { tag: "bool" } | { tag: "arrow"; from: Type; to: Type };

export const Nat: Type = { tag: "nat" };
export const Bool: Type = { tag: "bool" };
export const arrow = (from: Type, to: Type): Type => ({ tag: "arrow", from, to });

export type Const = "succ" | "pred" | "iszero";

export interface Span {
  from: number;
  to: number;
}

let nextId = 1;
/** Fresh node identity (used to track redexes and derivation nodes). */
export const freshId = () => nextId++;

export type Term =
  | { tag: "var"; id: number; name: string; span?: Span }
  | { tag: "abs"; id: number; param: string; type: Type; body: Term; span?: Span }
  | { tag: "app"; id: number; fn: Term; arg: Term; span?: Span }
  | { tag: "num"; id: number; value: number; span?: Span }
  | { tag: "bool"; id: number; value: boolean; span?: Span }
  | { tag: "const"; id: number; name: Const; span?: Span }
  | { tag: "if"; id: number; cond: Term; then: Term; else: Term; span?: Span }
  | { tag: "let"; id: number; name: string; bound: Term; body: Term; span?: Span };

// Smart constructors (fresh ids, no spans) for tests and substitution.
export const v = (name: string): Term => ({ tag: "var", id: freshId(), name });
export const lam = (param: string, type: Type, body: Term): Term => ({ tag: "abs", id: freshId(), param, type, body });
export const app = (fn: Term, ...args: Term[]): Term =>
  args.reduce((f, a) => ({ tag: "app", id: freshId(), fn: f, arg: a }) as Term, fn);
export const num = (value: number): Term => ({ tag: "num", id: freshId(), value });
export const bool = (value: boolean): Term => ({ tag: "bool", id: freshId(), value });
export const cst = (name: Const): Term => ({ tag: "const", id: freshId(), name });
export const ite = (cond: Term, then: Term, els: Term): Term => ({ tag: "if", id: freshId(), cond, then, else: els });
export const letIn = (name: string, bound: Term, body: Term): Term => ({ tag: "let", id: freshId(), name, bound, body });

// ------------------------------------------------------------------ types

export function typeEq(a: Type, b: Type): boolean {
  if (a.tag !== b.tag) return false;
  if (a.tag === "arrow" && b.tag === "arrow") return typeEq(a.from, b.from) && typeEq(a.to, b.to);
  return true;
}

export function showType(t: Type, ascii = false): string {
  switch (t.tag) {
    case "nat":
      return "Nat";
    case "bool":
      return "Bool";
    case "arrow": {
      const l = t.from.tag === "arrow" ? `(${showType(t.from, ascii)})` : showType(t.from, ascii);
      return `${l} ${ascii ? "->" : "→"} ${showType(t.to, ascii)}`;
    }
  }
}

// ----------------------------------------------------------------- lexer

export type TokKind = "ident" | "num" | "sym" | "kw" | "eof";
export interface Token {
  kind: TokKind;
  text: string;
  from: number;
  to: number;
}

const KEYWORDS = new Set(["if", "then", "else", "let", "in", "true", "false", "succ", "pred", "iszero", "Nat", "Bool"]);

export class ParseError extends Error {
  constructor(
    message: string,
    public span: Span,
  ) {
    super(message);
  }
}

export function lex(src: string): Token[] {
  const toks: Token[] = [];
  let i = 0;
  while (i < src.length) {
    const c = src[i];
    if (/\s/.test(c)) {
      i++;
      continue;
    }
    if (c === "-" && src[i + 1] === "-") {
      // line comment
      while (i < src.length && src[i] !== "\n") i++;
      continue;
    }
    const start = i;
    if (/[A-Za-z_]/.test(c)) {
      while (i < src.length && /[A-Za-z0-9_']/.test(src[i])) i++;
      const text = src.slice(start, i);
      toks.push({ kind: KEYWORDS.has(text) ? "kw" : "ident", text, from: start, to: i });
      continue;
    }
    if (/[0-9]/.test(c)) {
      while (i < src.length && /[0-9]/.test(src[i])) i++;
      toks.push({ kind: "num", text: src.slice(start, i), from: start, to: i });
      continue;
    }
    if (c === "-" && src[i + 1] === ">") {
      toks.push({ kind: "sym", text: "->", from: i, to: i + 2 });
      i += 2;
      continue;
    }
    if (c === "→") {
      toks.push({ kind: "sym", text: "->", from: i, to: i + 1 });
      i++;
      continue;
    }
    if (c === "λ" || c === "\\") {
      toks.push({ kind: "sym", text: "\\", from: i, to: i + 1 });
      i++;
      continue;
    }
    if ("().:=".includes(c)) {
      toks.push({ kind: "sym", text: c, from: i, to: i + 1 });
      i++;
      continue;
    }
    throw new ParseError(`unexpected character '${c}'`, { from: i, to: i + 1 });
  }
  toks.push({ kind: "eof", text: "end of input", from: src.length, to: src.length });
  return toks;
}

// ---------------------------------------------------------------- parser

export function parseTerm(src: string): Term {
  const p = new Parser(lex(src));
  const t = p.term();
  p.expectEof();
  return t;
}

export function parseType(src: string): Type {
  const p = new Parser(lex(src));
  const t = p.type();
  p.expectEof();
  return t;
}

class Parser {
  i = 0;
  constructor(private toks: Token[]) {}

  peek(): Token {
    return this.toks[this.i];
  }
  next(): Token {
    return this.toks[this.i++];
  }
  isSym(s: string): boolean {
    const t = this.peek();
    return t.kind === "sym" && t.text === s;
  }
  isKw(s: string): boolean {
    const t = this.peek();
    return t.kind === "kw" && t.text === s;
  }
  expectSym(s: string, what: string): Token {
    const t = this.peek();
    if (t.kind === "sym" && t.text === s) return this.next();
    throw new ParseError(`expected '${s}' ${what}, found ${describe(t)}`, t);
  }
  expectKw(s: string, what: string): Token {
    const t = this.peek();
    if (t.kind === "kw" && t.text === s) return this.next();
    throw new ParseError(`expected '${s}' ${what}, found ${describe(t)}`, t);
  }
  expectIdent(what: string): Token {
    const t = this.peek();
    if (t.kind === "ident") return this.next();
    if (t.kind === "kw") throw new ParseError(`'${t.text}' is a keyword and cannot be used as ${what}`, t);
    throw new ParseError(`expected ${what}, found ${describe(t)}`, t);
  }
  expectEof() {
    const t = this.peek();
    if (t.kind !== "eof") {
      const hint = t.kind === "sym" && t.text === ")" ? " (unbalanced parenthesis)" : "";
      throw new ParseError(`unexpected ${describe(t)}${hint}`, t);
    }
  }

  // T ::= A (-> T)?
  type(): Type {
    const a = this.atomType();
    if (this.isSym("->")) {
      this.next();
      return arrow(a, this.type());
    }
    return a;
  }
  atomType(): Type {
    const t = this.peek();
    if (t.kind === "kw" && t.text === "Nat") {
      this.next();
      return Nat;
    }
    if (t.kind === "kw" && t.text === "Bool") {
      this.next();
      return Bool;
    }
    if (this.isSym("(")) {
      this.next();
      const ty = this.type();
      this.expectSym(")", "to close the type");
      return ty;
    }
    throw new ParseError(`expected a type (Nat, Bool, T -> T), found ${describe(t)}`, t);
  }

  // term ::= \x:T. term | if .. | let .. | app
  term(): Term {
    const t = this.peek();
    if (this.isSym("\\")) {
      this.next();
      const x = this.expectIdent("a parameter name");
      this.expectSym(":", `after the parameter '${x.text}' (write \\${x.text}:Nat. ...)`);
      const ty = this.type();
      this.expectSym(".", "after the parameter's type");
      const body = this.term();
      return { tag: "abs", id: freshId(), param: x.text, type: ty, body, span: { from: t.from, to: body.span!.to } };
    }
    if (this.isKw("if")) {
      this.next();
      const c = this.term();
      this.expectKw("then", "after the condition of 'if'");
      const a = this.term();
      this.expectKw("else", "after the 'then' branch");
      const b = this.term();
      return { tag: "if", id: freshId(), cond: c, then: a, else: b, span: { from: t.from, to: b.span!.to } };
    }
    if (this.isKw("let")) {
      this.next();
      const x = this.expectIdent("a variable name");
      this.expectSym("=", `after 'let ${x.text}'`);
      const bound = this.term();
      this.expectKw("in", "after the bound term of 'let'");
      const body = this.term();
      return { tag: "let", id: freshId(), name: x.text, bound, body, span: { from: t.from, to: body.span!.to } };
    }
    return this.application();
  }

  startsAtom(): boolean {
    const t = this.peek();
    if (t.kind === "ident" || t.kind === "num") return true;
    if (t.kind === "kw") return ["true", "false", "succ", "pred", "iszero"].includes(t.text);
    // A lambda, if or let may end an application: `f \x:Nat. x`.
    if (t.kind === "sym") return t.text === "(" || t.text === "\\";
    return false;
  }

  application(): Term {
    let f = this.atom();
    while (this.startsAtom() || this.isKw("if") || this.isKw("let")) {
      const a = this.isSym("\\") || this.isKw("if") || this.isKw("let") ? this.term() : this.atom();
      f = { tag: "app", id: freshId(), fn: f, arg: a, span: { from: f.span!.from, to: a.span!.to } };
    }
    return f;
  }

  atom(): Term {
    const t = this.peek();
    const span = { from: t.from, to: t.to };
    if (t.kind === "ident") {
      this.next();
      return { tag: "var", id: freshId(), name: t.text, span };
    }
    if (t.kind === "num") {
      this.next();
      return { tag: "num", id: freshId(), value: Number(t.text), span };
    }
    if (t.kind === "kw") {
      if (t.text === "true" || t.text === "false") {
        this.next();
        return { tag: "bool", id: freshId(), value: t.text === "true", span };
      }
      if (t.text === "succ" || t.text === "pred" || t.text === "iszero") {
        this.next();
        return { tag: "const", id: freshId(), name: t.text, span };
      }
    }
    if (this.isSym("(")) {
      this.next();
      const inner = this.term();
      const close = this.expectSym(")", "to close the parenthesis");
      // Keep the inner node, widen its span to include the parentheses.
      return { ...inner, span: { from: t.from, to: close.to } } as Term;
    }
    if (this.isSym("\\") || this.isKw("if") || this.isKw("let")) return this.term();
    throw new ParseError(`expected a term, found ${describe(t)}`, t);
  }
}

function describe(t: Token): string {
  if (t.kind === "eof") return "end of input";
  if (t.kind === "sym") return `'${t.text === "\\" ? "λ" : t.text}'`;
  if (t.kind === "kw") return `keyword '${t.text}'`;
  return `'${t.text}'`;
}

// --------------------------------------------------------------- printer

/** A printed term with the source range of every node id. */
export interface Printed {
  text: string;
  ranges: Map<number, Span>;
}

/** Print with minimal parentheses; records where each node landed. */
export function print(t: Term, opts: { ascii?: boolean } = {}): Printed {
  let text = "";
  const ranges = new Map<number, Span>();
  const lamSym = opts.ascii ? "\\" : "λ";
  const emit = (s: string) => {
    text += s;
  };
  // pos: where the term sits; last: nothing follows it (inside the
  // nearest parentheses), so a binder there needs no parentheses.
  const go = (t: Term, pos: "top" | "fn" | "arg", last: boolean) => {
    const binder = t.tag === "abs" || t.tag === "if" || t.tag === "let";
    const needParens = (t.tag === "app" && pos === "arg") || (binder && (pos === "fn" || (pos === "arg" && !last)));
    const innerLast = needParens ? true : last;
    if (needParens) emit("(");
    const from = text.length;
    switch (t.tag) {
      case "var":
        emit(t.name);
        break;
      case "num":
        emit(String(t.value));
        break;
      case "bool":
        emit(String(t.value));
        break;
      case "const":
        emit(t.name);
        break;
      case "abs":
        emit(`${lamSym}${t.param}:${showType(t.type, opts.ascii)}. `);
        go(t.body, "top", true);
        break;
      case "app":
        go(t.fn, "fn", false);
        emit(" ");
        go(t.arg, "arg", innerLast);
        break;
      case "if":
        emit("if ");
        go(t.cond, "top", true);
        emit(" then ");
        go(t.then, "top", true);
        emit(" else ");
        go(t.else, "top", true);
        break;
      case "let":
        emit(`let ${t.name} = `);
        go(t.bound, "top", true);
        emit(" in ");
        go(t.body, "top", true);
        break;
    }
    ranges.set(t.id, { from, to: text.length });
    if (needParens) emit(")");
  };
  go(t, "top", true);
  return { text, ranges };
}

export const show = (t: Term, ascii = false) => print(t, { ascii }).text;

/** Free variables. */
export function freeVars(t: Term, out = new Set<string>(), bound = new Set<string>()): Set<string> {
  switch (t.tag) {
    case "var":
      if (!bound.has(t.name)) out.add(t.name);
      break;
    case "abs": {
      const b = new Set(bound);
      b.add(t.param);
      freeVars(t.body, out, b);
      break;
    }
    case "app":
      freeVars(t.fn, out, bound);
      freeVars(t.arg, out, bound);
      break;
    case "if":
      freeVars(t.cond, out, bound);
      freeVars(t.then, out, bound);
      freeVars(t.else, out, bound);
      break;
    case "let": {
      freeVars(t.bound, out, bound);
      const b = new Set(bound);
      b.add(t.name);
      freeVars(t.body, out, b);
      break;
    }
  }
  return out;
}

/** Structural equality up to node ids and spans (not alpha-equivalence). */
export function termEq(a: Term, b: Term): boolean {
  return show(a, true) === show(b, true);
}

/** Alpha-equivalence. */
export function alphaEq(a: Term, b: Term, env: [string, string][] = []): boolean {
  if (a.tag !== b.tag) return false;
  switch (a.tag) {
    case "var": {
      const bb = b as typeof a;
      for (let i = env.length - 1; i >= 0; i--) {
        const [x, y] = env[i];
        if (x === a.name || y === bb.name) return x === a.name && y === bb.name;
      }
      return a.name === bb.name;
    }
    case "abs": {
      const bb = b as typeof a;
      return typeEq(a.type, bb.type) && alphaEq(a.body, bb.body, [...env, [a.param, bb.param]]);
    }
    case "app": {
      const bb = b as typeof a;
      return alphaEq(a.fn, bb.fn, env) && alphaEq(a.arg, bb.arg, env);
    }
    case "num":
    case "bool":
      return a.value === (b as typeof a).value;
    case "const":
      return a.name === (b as typeof a).name;
    case "if": {
      const bb = b as typeof a;
      return alphaEq(a.cond, bb.cond, env) && alphaEq(a.then, bb.then, env) && alphaEq(a.else, bb.else, env);
    }
    case "let": {
      const bb = b as typeof a;
      return alphaEq(a.bound, bb.bound, env) && alphaEq(a.body, bb.body, [...env, [a.name, bb.name]]);
    }
  }
}

/** Children of a node (for tree views). */
export function children(t: Term): Term[] {
  switch (t.tag) {
    case "abs":
      return [t.body];
    case "app":
      return [t.fn, t.arg];
    case "if":
      return [t.cond, t.then, t.else];
    case "let":
      return [t.bound, t.body];
    default:
      return [];
  }
}

/** Short label of a node for the AST view. */
export function nodeLabel(t: Term): string {
  switch (t.tag) {
    case "var":
      return t.name;
    case "num":
      return String(t.value);
    case "bool":
      return String(t.value);
    case "const":
      return t.name;
    case "abs":
      return `λ${t.param}:${showType(t.type)}`;
    case "app":
      return "app";
    case "if":
      return "if";
    case "let":
      return `let ${t.name}`;
  }
}
