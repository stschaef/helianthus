// LL(1) parsing visualizer widget: edit a grammar, watch nullable / FIRST /
// FOLLOW reach their fixpoints, read the parse table (conflicts in red), and
// run the predictive parser step by step: stack, input tape, growing tree.
//
// Props: { preset?: number, grammar?: string, input?: string, tab?: "sets" | "table" | "parse" }

import { BASE_CSS, fill, esc, h, s, style } from "../common/dom";
import {
  Analysis,
  END,
  EPS,
  GrammarError,
  ParseResult,
  PRESETS,
  TreeNode,
  analyze,
  firstOfSeq,
  isNonterminal,
  parse,
  parseGrammar,
  setStr,
  showProduction,
} from "./grammar";

interface Props {
  preset?: number;
  grammar?: string;
  input?: string;
  tab?: Tab;
}

type Tab = "sets" | "table" | "parse";

export default function mount(el: HTMLElement, props: Props) {
  style("fxd-base", BASE_CSS, el);
  style("fxll-css", CSS, el);
  const w = new LL1Widget(el, props ?? {});
  return () => w.destroy();
}

class LL1Widget {
  private gram: HTMLTextAreaElement;
  private inp: HTMLInputElement;
  private msg: HTMLElement;
  private body: HTMLElement;
  private tab: Tab;
  private a: Analysis | null = null;
  private res: ParseResult | null = null;
  private setKind: "nullable" | "first" | "follow" = "first";
  private round = Infinity;
  private stepIdx = 0;
  private timer: ReturnType<typeof setInterval> | null = null;
  private tabBtns: Record<Tab, HTMLButtonElement> = {} as never;
  private note = "";

  constructor(
    private el: HTMLElement,
    props: Props,
  ) {
    const p = PRESETS[props.preset ?? 0] ?? PRESETS[0];
    this.tab = props.tab ?? "sets";
    this.gram = h("textarea", {
      class: "fxd-input fxll-gram",
      rows: 8,
      spellcheck: "false",
      "aria-label": "Grammar",
      on: { input: () => this.update() },
    });
    this.gram.value = props.grammar ?? p.grammar;
    this.note = props.grammar ? "" : p.note;
    this.inp = h("input", {
      class: "fxd-input",
      spellcheck: "false",
      "aria-label": "Input to parse",
      on: { input: () => this.reparse() },
    });
    this.inp.value = props.input ?? p.input;
    this.msg = h("div", { class: "fxll-msg", "aria-live": "polite" });
    const presetSel = h(
      "select",
      {
        "aria-label": "Example grammars",
        on: {
          change: (e: Event) => {
            const i = Number((e.target as HTMLSelectElement).value);
            if (i < 0) return;
            this.gram.value = PRESETS[i].grammar;
            this.inp.value = PRESETS[i].input;
            this.note = PRESETS[i].note;
            this.update();
          },
        },
      },
      h("option", { value: "-1" }, "Examples…"),
      PRESETS.map((x, i) => h("option", { value: String(i), selected: x === p && !props.grammar }, x.name)),
    );
    const tabs = h("div", { class: "fxd-bar fxll-tabs", role: "tablist" });
    for (const [t, label] of [
      ["sets", "1. Nullable, FIRST, FOLLOW"],
      ["table", "2. Parse table"],
      ["parse", "3. Parse"],
    ] as [Tab, string][]) {
      const b = h("button", { type: "button", role: "tab", "aria-selected": String(t === this.tab), on: { click: () => this.setTab(t) } }, label);
      this.tabBtns[t] = b;
      tabs.append(b);
    }
    this.body = h("div", { class: "fxll-body" });
    el.classList.add("fxd", "fxll");
    el.replaceChildren(
      h(
        "div",
        { class: "fxd-panel" },
        h(
          "div",
          { class: "fxd-bar" },
          h("span", { class: "fxd-label" }, "Grammar"),
          h("span", { class: "fxd-help" }, "A -> α | β · ε for empty · heads are nonterminals, everything else a terminal"),
          h("span", { class: "fxd-spacer" }),
          presetSel,
        ),
        h(
          "div",
          { class: "fxll-edit" },
          this.gram,
          h("label", { class: "fxll-inputlabel" }, h("span", { class: "fxd-label" }, "Input"), this.inp),
          this.msg,
        ),
        tabs,
        this.body,
      ),
    );
    this.update();
  }

  destroy() {
    this.stop();
  }

  private setTab(t: Tab) {
    this.tab = t;
    for (const [k, b] of Object.entries(this.tabBtns)) b.setAttribute("aria-selected", String(k === t));
    this.stop();
    this.render();
  }

  private update() {
    this.stop();
    try {
      this.a = analyze(parseGrammar(this.gram.value));
    } catch (e) {
      this.a = null;
      this.res = null;
      this.msg.innerHTML = `<div class="fxd-errbox">${esc(e instanceof GrammarError ? e.message : String(e))}</div>`;
      fill(this.body, );
      return;
    }
    this.round = Infinity;
    this.reparse(false);
    this.render();
  }

  private reparse(render = true) {
    if (!this.a) return;
    this.stop();
    this.res = parse(this.a, this.inp.value);
    this.stepIdx = 0;
    const a = this.a;
    const warn: string[] = [];
    if (a.conflicts.length)
      warn.push(`<b>Not LL(1):</b> ${a.conflicts.length} conflicting cell${a.conflicts.length > 1 ? "s" : ""} in the parse table.`);
    if (a.leftRecursive.length) warn.push(`Left-recursive: ${a.leftRecursive.map(esc).join(", ")}.`);
    if (a.unproductive.length) warn.push(`Derive no terminal string: ${a.unproductive.map(esc).join(", ")}.`);
    if (a.unreachable.length) warn.push(`Unreachable from ${esc(a.grammar.start)}: ${a.unreachable.map(esc).join(", ")}.`);
    const g = a.grammar;
    const info = `${g.nonterminals.length} nonterminals, ${g.terminals.length} terminals, ${g.productions.length} productions; start symbol <b>${esc(g.start)}</b>.`;
    this.msg.innerHTML =
      (warn.length ? `<div class="fxd-errbox">${warn.join(" ")}</div>` : `<div class="fxd-okbox">LL(1): every table cell has at most one production. ${info}</div>`) +
      (this.note ? `<div class="fxd-help fxll-note">${esc(this.note)}</div>` : "");
    if (render) this.render();
  }

  private render() {
    if (!this.a) return;
    if (this.tab === "sets") this.renderSets();
    else if (this.tab === "table") this.renderTable();
    else this.renderParse();
  }

  // --------------------------------------------------------------- sets

  private renderSets() {
    const a = this.a!;
    const g = a.grammar;
    const iters = this.setKind === "nullable" ? a.nullableIters : this.setKind === "first" ? a.firstIters : a.followIters;
    const n = iters.length;
    const r = Math.min(this.round, n);
    const kindBar = h(
      "div",
      { class: "fxll-kinds", role: "radiogroup" },
      (
        [
          ["nullable", "Nullable"],
          ["first", "FIRST"],
          ["follow", "FOLLOW"],
        ] as const
      ).map(([k, label]) =>
        h(
          "button",
          {
            type: "button",
            role: "radio",
            "aria-checked": String(k === this.setKind),
            "aria-pressed": String(k === this.setKind),
            on: { click: () => ((this.setKind = k), (this.round = Infinity), this.renderSets()) },
          },
          label,
        ),
      ),
    );
    const explain: Record<string, string> = {
      nullable: "A is nullable if some production A → X₁…Xₙ has every Xᵢ nullable (in particular A → ε). Start with nothing and repeat until no set changes.",
      first: "FIRST(A) is the set of terminals that can begin a string derived from A. For A → X₁X₂…, add FIRST(X₁), and FIRST(X₂) too if X₁ is nullable, and so on. Repeat until nothing changes.",
      follow: "FOLLOW(A) is the set of terminals that can come right after A. $ follows the start symbol. For B → αAβ, add FIRST(β) to FOLLOW(A), and FOLLOW(B) too if β is nullable.",
    };
    const controls = roundStepper(r, n, (k) => {
      this.round = k;
      this.renderSets();
    });
    const headRow = h("tr", null, h("th", { scope: "col" }, "Nonterminal"), ...Array.from({ length: r }, (_, i) => h("th", { scope: "col" }, i === 0 && this.setKind === "follow" ? "start" : `round ${i + (this.setKind === "follow" ? 0 : 1)}`)));
    const rows = g.nonterminals.map((nt) =>
      h(
        "tr",
        null,
        h("th", { scope: "row", class: "fxll-nt" }, nt),
        ...iters.slice(0, r).map((it, i) => {
          const changed = it.changed.includes(nt);
          const val =
            this.setKind === "nullable"
              ? (it.value as Set<string>).has(nt)
                ? "yes"
                : "·"
              : setStr((it.value as Map<string, Set<string>>).get(nt)!);
          return h("td", { class: "fxd-mono" + (changed ? " fxll-changed" : "") + (i === r - 1 ? " fxll-last" : "") }, val);
        }),
      ),
    );
    const done = r === n;
    fill(this.body, 
      h("div", { class: "fxd-bar fxll-setbar" }, kindBar),
      h("p", { class: "fxd-help" }, explain[this.setKind]),
      controls,
      h("div", { class: "fxll-scroll" }, h("table", { class: "fxll-iter" }, h("thead", null, headRow), h("tbody", null, rows))),
      h(
        "p",
        { class: done ? "fxd-okbox" : "fxd-help" },
        done
          ? `Fixpoint after ${n} round${n > 1 ? "s" : ""}: the last round changed nothing.`
          : `Highlighted cells grew in that round. ${n - r} more round${n - r > 1 ? "s" : ""} to the fixpoint.`,
      ),
      this.setKind === "first" && done ? productionFirsts(a) : null,
    );
  }

  // -------------------------------------------------------------- table

  private renderTable() {
    const a = this.a!;
    const g = a.grammar;
    const terms = [...g.terminals, END];
    const conflictCells = new Set(a.conflicts.map((c) => `${c.nonterminal}\u0000${c.terminal}`));
    const table = h(
      "table",
      { class: "fxll-table" },
      h("thead", null, h("tr", null, h("th", null, ""), terms.map((t) => h("th", { scope: "col", class: "fxd-mono" }, t)))),
      h(
        "tbody",
        null,
        g.nonterminals.map((nt) =>
          h(
            "tr",
            null,
            h("th", { scope: "row", class: "fxll-nt" }, nt),
            terms.map((t) => {
              const cell = a.table.get(nt)!.get(t) ?? [];
              const conflict = conflictCells.has(`${nt}\u0000${t}`);
              return h(
                "td",
                { class: "fxd-mono" + (conflict ? " fxll-conflict" : cell.length ? " fxll-filled" : ""), title: conflict ? "conflict: more than one production" : "" },
                cell.map((p) => h("div", null, p.body.length ? p.body.join(" ") : EPS)),
              );
            }),
          ),
        ),
      ),
    );
    const conflicts = a.conflicts.length
      ? h(
          "div",
          { class: "fxll-conflicts" },
          h("div", { class: "fxd-label" }, "Conflicts"),
          h(
            "ul",
            null,
            a.conflicts.map((c) =>
              h(
                "li",
                null,
                h("b", null, `M[${c.nonterminal}, ${c.terminal}]`),
                ` (${c.kind}): `,
                c.productions.map(showProduction).join("  and  "),
                h(
                  "div",
                  { class: "fxd-help" },
                  c.kind === "FIRST/FIRST"
                    ? `'${c.terminal}' can begin more than one alternative of ${c.nonterminal}, so one token of lookahead cannot choose.` +
                        (a.leftRecursive.includes(c.nonterminal) ? " The cause is left recursion: remove it (A → A α | β becomes A → β A′, A′ → α A′ | ε)." : " Left-factor the common prefix.")
                    : `One alternative derives ε and '${c.terminal}' ∈ FOLLOW(${c.nonterminal}), while another alternative starts with '${c.terminal}'.`,
                ),
              ),
            ),
          ),
        )
      : null;
    fill(this.body, 
      h(
        "p",
        { class: "fxd-help" },
        "M[A, a] holds the production to use when A is on top of the stack and a is the next input token: A → α goes in every column of FIRST(α), and, when α is nullable, in every column of FOLLOW(A). An empty cell is a syntax error.",
      ),
      h("div", { class: "fxll-scroll" }, table),
      conflicts,
    );
  }

  // -------------------------------------------------------------- parse

  private renderParse() {
    const r = this.res!;
    const n = r.steps.length;
    const i = Math.min(this.stepIdx, n - 1);
    const st = r.steps[i];
    const controls = h(
      "div",
      { class: "fxd-bar fxll-stepper" },
      btn("|◀", "First", i === 0, () => this.goStep(0)),
      btn("◀", "Back", i === 0, () => this.goStep(i - 1)),
      btn("▶", "Forward", i >= n - 1, () => this.goStep(i + 1)),
      btn("▶|", "Last", i >= n - 1, () => this.goStep(n - 1)),
      h("button", { type: "button", class: this.timer ? "" : "fxd-primary", disabled: !this.timer && i >= n - 1, on: { click: () => this.togglePlay() } }, this.timer ? "Pause" : "Play"),
      h("input", {
        type: "range",
        min: "0",
        max: String(n - 1),
        value: String(i),
        class: "fxll-range",
        "aria-label": "Step",
        on: { input: (e: Event) => (this.stop(), this.goStep(Number((e.target as HTMLInputElement).value))) },
      }),
      h("span", { class: "fxd-help" }, `step ${i + 1} of ${n}`),
    );
    // Stack (top first).
    const stack = h(
      "div",
      { class: "fxll-stack", "aria-label": "Stack, top first" },
      h("div", { class: "fxd-label" }, "Stack"),
      [...st.stack].reverse().map((e, k) =>
        h("div", { class: "fxll-cell" + (k === 0 ? " fxll-top" : "") + (isNonterminal(this.a!.grammar, e.sym) ? " fxll-ntcell" : "") }, e.sym),
      ),
    );
    const tape = h(
      "div",
      { class: "fxll-tape", "aria-label": "Input" },
      r.tokens.map((t, k) =>
        h("span", { class: "fxll-tok" + (k < st.pos ? " fxll-consumed" : k === st.pos ? " fxll-la" : ""), title: t.sym !== t.text ? t.sym : "" }, t.text),
      ),
    );
    const act = st.action;
    const actionText =
      act.kind === "expand"
        ? h("span", null, "Expand: M[", h("b", null, act.nonterminal), ", ", h("code", null, act.lookahead), "] = ", h("b", null, showProduction(act.production)), ". Pop ", act.nonterminal, ", push the body reversed.")
        : act.kind === "match"
          ? h("span", null, "Match: the top of the stack is the terminal ", h("code", null, act.terminal), ", equal to the next token: pop it and advance.")
          : act.kind === "accept"
            ? h("span", null, r.ok ? "Accept: the stack and the input are both at $." : "Done, with errors (see below).")
            : act.kind === "conflict"
              ? h("span", null, `Conflict: M[${act.nonterminal}, ${act.lookahead}] has ${act.productions.length} productions; the parser guesses the first, `, h("b", null, showProduction(act.chosen)), ".")
              : h("span", { class: "fxd-err" }, h("b", null, "Error: "), act.message, ". Recovery: ", act.recovery, ".");
    const tree = parseTreeSvg(r.tree, new Set(st.visible), st.stack.length ? st.stack[st.stack.length - 1].node : -1);
    const errors = r.errors.length && i === n - 1
      ? h("div", { class: "fxd-errbox fxll-errors" }, h("b", null, "The input is not in the language. "), r.errors.map((e) => h("div", null, "• " + e)))
      : null;
    fill(this.body, 
      controls,
      h("div", { class: `fxll-action fxll-act-${act.kind}`, "aria-live": "polite" }, actionText),
      tape,
      h("div", { class: "fxll-parsegrid" }, stack, h("div", { class: "fxll-treewrap" }, h("div", { class: "fxd-label" }, "Parse tree"), tree)),
      errors,
    );
  }

  private goStep(k: number) {
    this.stepIdx = Math.max(0, Math.min(k, (this.res?.steps.length ?? 1) - 1));
    this.renderParse();
  }

  private togglePlay() {
    if (this.timer) return this.stop();
    const n = this.res!.steps.length;
    const reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    this.timer = setInterval(() => {
      if (this.stepIdx >= n - 1) return this.stop();
      this.stepIdx++;
      this.renderParse();
      if (this.stepIdx >= n - 1) this.stop();
    }, reduced ? 1100 : 550);
    this.renderParse();
  }

  private stop() {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
      if (this.tab === "parse") this.renderParse();
    }
  }
}

function btn(label: string, aria: string, disabled: boolean, click: () => void) {
  return h("button", { type: "button", "aria-label": aria, title: aria, disabled, on: { click } }, label);
}

function roundStepper(r: number, n: number, go: (k: number) => void) {
  return h(
    "div",
    { class: "fxd-bar fxll-stepper" },
    btn("|◀", "First round", r <= 1, () => go(1)),
    btn("◀", "Previous round", r <= 1, () => go(r - 1)),
    btn("▶", "Next round", r >= n, () => go(r + 1)),
    btn("▶|", "All rounds", r >= n, () => go(n)),
    h("span", { class: "fxd-help" }, `showing ${r} of ${n} rounds`),
  );
}

function productionFirsts(a: Analysis): HTMLElement {
  const g = a.grammar;
  return h(
    "details",
    { class: "fxll-prodfirst" },
    h("summary", null, "FIRST of each production body"),
    h(
      "table",
      { class: "fxll-iter" },
      h("tbody", null, g.productions.map((p) => {
        const f = firstOfSeq(g, p.body, a.first, a.nullable);
        return h("tr", null, h("td", { class: "fxd-mono" }, showProduction(p)), h("td", { class: "fxd-mono" }, setStr(f.set) + (f.nullable ? "  (nullable)" : "")));
      })),
    ),
  );
}

// ------------------------------------------------------------ tree view

interface Pos {
  n: TreeNode;
  x: number;
  y: number;
  kids: Pos[];
}

function layout(root: TreeNode, visible: Set<number>): { root: Pos; width: number; depth: number } {
  let next = 0;
  let depth = 0;
  const go = (n: TreeNode, d: number): Pos => {
    depth = Math.max(depth, d);
    const ks = n.children.filter((c) => visible.has(c.id)).map((c) => go(c, d + 1));
    const w = Math.max(2.2, (n.text && n.text !== n.sym ? Math.max(n.sym.length, n.text.length) : n.sym.length) * 0.7 + 1.4);
    let x: number;
    if (!ks.length) {
      x = next + w / 2;
      next += w + 0.4;
    } else {
      x = (ks[0].x + ks[ks.length - 1].x) / 2;
      next = Math.max(next, x + w / 2 + 0.4);
    }
    return { n, x, y: d, kids: ks };
  };
  const r = go(root, 0);
  return { root: r, width: next, depth };
}

function parseTreeSvg(root: TreeNode, visible: Set<number>, topId: number): SVGElement {
  const { root: r, width, depth } = layout(root, visible);
  const U = 15;
  const VY = 50;
  const W = Math.max(160, width * U + 16);
  const H = (depth + 1) * VY + 16;
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, width: W, height: H, class: "fxll-tree", role: "img", "aria-label": "Parse tree" });
  const edges = s("g", { class: "fxll-edges" });
  const nodes = s("g");
  svg.append(edges, nodes);
  const walk = (p: Pos) => {
    const cx = 8 + p.x * U;
    const cy = 20 + p.y * VY;
    for (const k of p.kids) {
      edges.append(s("line", { x1: cx, y1: cy + 11, x2: 8 + k.x * U, y2: 20 + k.y * VY - 11 }));
      walk(k);
    }
    const leaf = !p.n.children.length;
    const cls =
      "fxll-tnode" +
      (p.n.id === topId ? " fxll-tnode-top" : "") +
      (p.n.error ? " fxll-tnode-err" : "") +
      (p.n.sym === EPS ? " fxll-tnode-eps" : leaf && p.n.text !== undefined ? " fxll-tnode-matched" : leaf ? " fxll-tnode-pending" : "");
    const g = s("g", { class: cls });
    const label = p.n.text !== undefined && p.n.text !== p.n.sym && p.n.sym !== EPS ? `${p.n.sym} "${p.n.text}"` : p.n.sym;
    const w = Math.max(24, label.length * 7.4 + 14);
    g.append(s("rect", { x: cx - w / 2, y: cy - 11, width: w, height: 22, rx: 6 }), s("text", { x: cx, y: cy + 4, "text-anchor": "middle" }, label));
    nodes.append(g);
  };
  walk(r);
  return svg;
}

const CSS = `
.fxll-edit { padding: 0.6em; display: grid; gap: 0.5em; }
.fxll-gram { resize: vertical; line-height: 1.5; }
.fxll-inputlabel { display: grid; grid-template-columns: auto 1fr; gap: 0.6em; align-items: center; }
.fxll-msg { font-size: 0.92em; }
.fxll-note { margin-top: 0.35em; }
.fxll-tabs { border-top: 1px solid var(--fxd-border); gap: 0.25em; }
.fxd .fxll-tabs button[aria-selected="true"] { background: var(--fxd-accent); color: var(--fxd-bg); border-color: var(--fxd-accent); }
.fxll-body { padding: 0.4em 0.8em 0.9em; min-height: 12em; }
.fxll-setbar, .fxll-stepper { border: 0; padding-left: 0; }
.fxll-kinds { display: flex; gap: 0.25em; }
.fxll-scroll { overflow-x: auto; }
.fxll-iter, .fxll-table { border-collapse: collapse; font-size: 0.88em; margin: 0.4em 0; }
.fxll-iter th, .fxll-iter td, .fxll-table th, .fxll-table td { border: 1px solid var(--fxd-border); padding: 0.3em 0.6em; text-align: left;
  vertical-align: top; white-space: nowrap; }
.fxll-iter thead th, .fxll-table thead th { background: var(--fxd-code); font-weight: 600; }
.fxll-nt { font-family: var(--fxd-mono); font-weight: 700; background: var(--fxd-code); }
.fxll-changed { background: color-mix(in srgb, #e0a100 25%, transparent); font-weight: 700; }
.fxll-last { box-shadow: inset 0 -2px 0 var(--fxd-accent); }
.fxll-filled { background: color-mix(in srgb, var(--fxd-accent) 7%, transparent); }
.fxll-conflict { background: var(--fxd-errbg); color: var(--fxd-err); font-weight: 700; outline: 2px solid var(--fxd-err); outline-offset: -2px; }
.fxll-conflict div + div { border-top: 1px dashed var(--fxd-err); }
.fxll-conflicts ul { margin: 0.3em 0; padding-left: 1.2em; }
.fxll-conflicts li { margin: 0.3em 0; }
.fxll-prodfirst summary { cursor: pointer; font-weight: 600; font-size: 0.9em; }
.fxll-range { flex: 1; min-width: 6em; accent-color: var(--fxd-accent); }
.fxll-action { padding: 0.5em 0.7em; border-radius: var(--fxd-radius); background: var(--fxd-code); margin: 0.2em 0 0.6em; min-height: 2.4em; }
.fxll-act-error { background: var(--fxd-errbg); }
.fxll-act-conflict { background: color-mix(in srgb, #e0a100 18%, transparent); }
.fxll-act-accept { background: var(--fxd-okbg); }
.fxll-tape { display: flex; flex-wrap: wrap; gap: 3px; margin-bottom: 0.7em; }
.fxll-tok { font-family: var(--fxd-mono); padding: 0.2em 0.55em; border: 1px solid var(--fxd-border); border-radius: 4px; transition: all 0.25s; }
.fxll-consumed { opacity: 0.4; text-decoration: line-through; }
.fxll-la { border-color: var(--fxd-accent); background: var(--fxd-hl); font-weight: 700; box-shadow: 0 2px 0 var(--fxd-accent); }
.fxll-parsegrid { display: grid; grid-template-columns: 8em minmax(0, 1fr); gap: 1em; align-items: start; }
.fxll-stack { display: flex; flex-direction: column; gap: 3px; }
.fxll-cell { font-family: var(--fxd-mono); text-align: center; padding: 0.25em; border: 1px solid var(--fxd-border); border-radius: 4px;
  background: var(--fxd-bg); animation: fxll-in 0.25s ease-out; }
.fxll-ntcell { background: var(--fxd-code); font-weight: 700; }
.fxll-top { border-color: var(--fxd-accent); box-shadow: 0 0 0 2px var(--fxd-hl); }
@keyframes fxll-in { from { transform: translateY(-6px); opacity: 0; } }
.fxll-treewrap { overflow-x: auto; border: 1px solid var(--fxd-border); border-radius: var(--fxd-radius); padding: 0.4em; min-height: 6em; }
.fxll-tree { display: block; font-family: var(--fxd-mono); font-size: 12px; }
.fxll-edges line { stroke: var(--fxd-border); stroke-width: 1.5; }
.fxll-tnode rect { fill: var(--fxd-code); stroke: var(--fxd-muted); stroke-width: 1.1; }
.fxll-tnode text { fill: var(--fxd-fg); }
.fxll-tnode-matched rect { fill: var(--fxd-okbg); stroke: var(--fxd-ok); }
.fxll-tnode-pending rect { fill: var(--fxd-bg); stroke-dasharray: 3 2; }
.fxll-tnode-eps text { fill: var(--fxd-muted); font-style: italic; }
.fxll-tnode-err rect { fill: var(--fxd-errbg); stroke: var(--fxd-err); }
.fxll-tnode-top rect { stroke: var(--fxd-accent); stroke-width: 2.5; }
.fxll-errors { margin-top: 0.7em; }
@media (max-width: 40em) { .fxll-parsegrid { grid-template-columns: 1fr; } .fxll-stack { flex-direction: row; flex-wrap: wrap; } }
`;
