// A small typst-math to HTML renderer: the playground's fallback for `$..$`
// (the real build renders math with typst to SVG; typst is too heavy to ship
// to the browser). It covers the common subset: symbols by name, sub- and
// superscripts, fractions, roots, quoted text, grouping, and `op(..)`-like
// function calls. Anything else shows as its source, upright.

import { esc } from "./dom";

const SYMBOLS: Record<string, string> = {
  alpha: "α", beta: "β", gamma: "γ", delta: "δ", epsilon: "ε", zeta: "ζ", eta: "η", theta: "θ", iota: "ι",
  kappa: "κ", lambda: "λ", mu: "μ", nu: "ν", xi: "ξ", omicron: "ο", pi: "π", rho: "ρ", sigma: "σ", tau: "τ",
  upsilon: "υ", phi: "φ", chi: "χ", psi: "ψ", omega: "ω",
  Alpha: "Α", Beta: "Β", Gamma: "Γ", Delta: "Δ", Theta: "Θ", Lambda: "Λ", Xi: "Ξ", Pi: "Π", Sigma: "Σ",
  Phi: "Φ", Psi: "Ψ", Omega: "Ω",
  sum: "∑", product: "∏", integral: "∫", infinity: "∞", oo: "∞", partial: "∂", nabla: "∇",
  in: "∈", "in.not": "∉", subset: "⊂", "subset.eq": "⊆", supset: "⊃", union: "∪", sect: "∩",
  emptyset: "∅", forall: "∀", exists: "∃", not: "¬", and: "∧", or: "∨", times: "×", div: "÷",
  dot: "⋅", "dot.c": "⋅", "dots": "…", "dots.c": "⋯", "dots.h": "…", "dots.v": "⋮", cdot: "⋅",
  approx: "≈", equiv: "≡", prop: "∝", tilde: "∼", plus: "+", minus: "−", "plus.minus": "±",
  arrow: "→", "arrow.r": "→", "arrow.l": "←", "arrow.double": "⇒", "arrow.r.double": "⇒", implies: "⟹",
  iff: "⟺", "arrow.l.r": "↔", mapsto: "↦", "arrow.t": "↑", "arrow.b": "↓", compose: "∘", star: "⋆",
  top: "⊤", bot: "⊥", tack: "⊢", "tack.r": "⊢", models: "⊨", ell: "ℓ", aleph: "ℵ", degree: "°",
  NN: "ℕ", ZZ: "ℤ", QQ: "ℚ", RR: "ℝ", CC: "ℂ", PP: "ℙ",
  space: " ", quad: " ", wide: "  ", thin: " ",
  lt: "<", gt: ">", eq: "=", colon: ":", angle: "∠", circle: "○", square: "□", diamond: "◇",
  "angle.l": "⟨", "angle.r": "⟩", floor: "⌊", ceil: "⌈",
};

const OPERATORS: [string, string][] = [
  ["<==>", "⟺"], ["==>", "⟹"], ["|->", "↦"], ["<=>", "⇔"], ["->", "→"], ["<-", "←"], ["=>", "⇒"],
  ["<=", "≤"], [">=", "≥"], ["!=", "≠"], [":=", "≔"], ["...", "…"], ["||", "‖"], ["*", "∗"], ["-", "−"],
];

/** Symbols typst spaces as relations or binary operators. */
const SPACED = new Set([
  "in", "in.not", "subset", "subset.eq", "supset", "union", "sect", "and", "or", "times", "div", "dot", "dot.c", "cdot",
  "approx", "equiv", "prop", "plus", "minus", "plus.minus", "arrow", "arrow.r", "arrow.l", "arrow.double", "arrow.r.double",
  "implies", "iff", "arrow.l.r", "mapsto", "compose", "tack", "tack.r", "models", "eq", "lt", "gt", "colon",
]);

const FUNCS = new Set(["sin", "cos", "tan", "log", "ln", "exp", "lim", "max", "min", "sup", "inf", "det", "dim", "gcd", "mod", "arg", "deg", "ker", "hom"]);

type Node =
  | { t: "text"; v: string; upright?: boolean }
  | { t: "seq"; items: Node[] }
  | { t: "frac"; num: Node; den: Node }
  | { t: "script"; base: Node; sub?: Node; sup?: Node }
  | { t: "root"; body: Node }
  | { t: "group"; body: Node; open: string; close: string };

class P {
  i = 0;
  constructor(private s: string) {}
  peek() {
    return this.s[this.i];
  }
  eof() {
    return this.i >= this.s.length;
  }
  ws() {
    while (!this.eof() && /\s/.test(this.peek())) this.i++;
  }

  // seq := (frac-level)*
  seq(stop: string[]): Node {
    const items: Node[] = [];
    for (;;) {
      if (this.eof()) break;
      if (/\s/.test(this.peek())) {
        const start = this.i;
        this.ws();
        if (this.eof() || stop.includes(this.peek())) break;
        items.push({ t: "text", v: this.i - start > 0 ? " " : "" });
        continue;
      }
      if (stop.includes(this.peek())) break;
      let n = this.scripted();
      // a/b binds its neighbours (atoms with scripts)
      this.ws();
      if (this.peek() === "/" ) {
        this.i++;
        this.ws();
        const den = this.scripted();
        n = { t: "frac", num: strip(n), den: strip(den) };
      }
      items.push(n);
    }
    return { t: "seq", items };
  }

  scripted(): Node {
    const base = this.atom();
    let sub: Node | undefined;
    let sup: Node | undefined;
    for (;;) {
      if (this.peek() === "_" && !sub) {
        this.i++;
        sub = strip(this.atom());
      } else if (this.peek() === "^" && !sup) {
        this.i++;
        sup = strip(this.atom());
      } else break;
    }
    return sub || sup ? { t: "script", base, sub, sup } : base;
  }

  atom(): Node {
    const c = this.peek();
    if (c === undefined) return { t: "text", v: "" };
    if (c === "(" || c === "[" || c === "{") {
      const close = c === "(" ? ")" : c === "[" ? "]" : "}";
      this.i++;
      const body = this.seq([close]);
      if (this.peek() === close) this.i++;
      return { t: "group", body, open: c, close };
    }
    if (c === '"') {
      let j = this.i + 1;
      let v = "";
      while (j < this.s.length && this.s[j] !== '"') {
        if (this.s[j] === "\\" && j + 1 < this.s.length) j++;
        v += this.s[j++];
      }
      this.i = j + 1;
      return { t: "text", v, upright: true };
    }
    if (c === "\\") {
      this.i += 2;
      return { t: "text", v: this.s[this.i - 1] ?? "", upright: true };
    }
    for (const [op, sym] of OPERATORS) {
      if (this.s.startsWith(op, this.i)) {
        this.i += op.length;
        return { t: "text", v: ` ${sym} `.replace(/^ ([∗−]) $/, "$1"), upright: true };
      }
    }
    if (/[A-Za-z]/.test(c)) {
      let j = this.i;
      while (j < this.s.length && /[A-Za-z.]/.test(this.s[j])) j++;
      let word = this.s.slice(this.i, j);
      while (word.endsWith(".")) word = word.slice(0, -1);
      this.i += word.length;
      if (word.length === 1) return { t: "text", v: word };
      if (word in SYMBOLS) return { t: "text", v: SPACED.has(word) ? ` ${SYMBOLS[word]} ` : SYMBOLS[word], upright: true };
      if (word === "sqrt" && this.peek() === "(") {
        this.i++;
        const body = this.seq([")"]);
        if (this.peek() === ")") this.i++;
        return { t: "root", body };
      }
      if ((word === "frac") && this.peek() === "(") {
        this.i++;
        const a = this.seq([",", ")"]);
        if (this.peek() === ",") this.i++;
        const b = this.seq([")"]);
        if (this.peek() === ")") this.i++;
        return { t: "frac", num: a, den: b };
      }
      if (word === "op" || word === "upright" || word === "bold" || word === "cal" || word === "bb" || word === "italic") {
        if (this.peek() === "(") {
          this.i++;
          const body = this.seq([")"]);
          if (this.peek() === ")") this.i++;
          return { t: "group", body, open: "", close: "" };
        }
      }
      if (FUNCS.has(word)) return { t: "text", v: word, upright: true };
      // several letters: typst treats them as a variable/function name
      if (this.peek() === "(") return { t: "text", v: word, upright: true };
      return { t: "text", v: word, upright: true };
    }
    if (/[0-9]/.test(c)) {
      let j = this.i;
      while (j < this.s.length && /[0-9.]/.test(this.s[j])) j++;
      const v = this.s.slice(this.i, j);
      this.i = j;
      return { t: "text", v, upright: true };
    }
    this.i++;
    if ("=<>+".includes(c)) return { t: "text", v: ` ${c} `, upright: true };
    if (c === ",") return { t: "text", v: ", ", upright: true };
    if (c === "&") return { t: "text", v: " ", upright: true };
    return { t: "text", v: c, upright: true };
  }
}

/** Remove one level of parentheses (typst drops them around scripts and fraction parts). */
function strip(n: Node): Node {
  return n.t === "group" && n.open === "(" ? n.body : n;
}

function render(n: Node): string {
  switch (n.t) {
    case "text":
      return n.upright || n.v.length !== 1 || !/[A-Za-z]/.test(n.v) ? esc(n.v) : `<i>${esc(n.v)}</i>`;
    case "seq":
      return n.items.map(render).join("");
    case "group":
      return esc(n.open) + render(n.body) + esc(n.close);
    case "frac":
      return `<span class="fxm-frac"><span class="fxm-num">${render(n.num)}</span><span class="fxm-den">${render(n.den)}</span></span>`;
    case "root":
      return `<span class="fxm-root">√<span class="fxm-radicand">${render(n.body)}</span></span>`;
    case "script": {
      const big = n.base.t === "text" && ["∑", "∏", "∫"].includes(n.base.v);
      if (big && (n.sub || n.sup))
        return `<span class="fxm-limits"><span class="fxm-sup">${n.sup ? render(n.sup) : ""}</span><span class="fxm-big">${render(n.base)}</span><span class="fxm-sub">${n.sub ? render(n.sub) : ""}</span></span>`;
      return (
        render(n.base) + (n.sub ? `<sub>${render(n.sub)}</sub>` : "") + (n.sup ? `<sup>${render(n.sup)}</sup>` : "")
      );
    }
  }
}

/** Render typst math source to HTML. Never throws. */
export function typstMathToHtml(src: string): string {
  try {
    const p = new P(src.trim());
    return render(p.seq([])).replace(/ {2,}/g, " ").trim();
  } catch {
    return esc(src);
  }
}

export const MATH_CSS = `
.fxm { font-family: "STIX Two Math", "Cambria Math", "Latin Modern Math", "Times New Roman", serif; font-size: 1.08em; }
.fxm-display { display: block; text-align: center; margin: 0.8em 0; font-size: 1.15em; }
.fxm i { font-style: italic; }
.fxm-frac { display: inline-flex; flex-direction: column; vertical-align: middle; text-align: center; font-size: 0.9em; margin: 0 0.1em; }
.fxm-num { border-bottom: 1px solid currentColor; padding: 0 0.15em; }
.fxm-den { padding: 0 0.15em; }
.fxm-root .fxm-radicand { border-top: 1px solid currentColor; padding: 0 0.1em; }
.fxm-limits { display: inline-flex; flex-direction: column; vertical-align: middle; text-align: center; line-height: 1; }
.fxm-limits .fxm-big { font-size: 1.5em; }
.fxm-limits .fxm-sub, .fxm-limits .fxm-sup { font-size: 0.7em; }
`;
