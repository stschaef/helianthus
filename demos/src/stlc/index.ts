// STLC visualizer widget: type a term, see its syntax tree, build its typing
// derivation step by step, and watch it reduce.
//
// Props: { term?: string, strategy?: "cbv" | "cbn" | "normal", tab?: "tree" | "types" | "eval", compact?: boolean }

import { BASE_CSS, fill, esc, h, s, style } from "../common/dom";
import { Step, Strategy, evaluate } from "./evaluate";
import { ParseError, Span, Term, children, nodeLabel, parseTerm, print, showType } from "./syntax";
import { Derivation, showCtx, typecheck } from "./typecheck";

interface Props {
  term?: string;
  strategy?: Strategy;
  tab?: "tree" | "types" | "eval";
  compact?: boolean;
}

export const PRESETS: { name: string; term: string; note: string }[] = [
  { name: "A function argument", term: "(\\x:Nat. \\f:Nat->Nat. f x) 3 succ", note: "succ is a constant of type Nat → Nat, passed as an argument." },
  { name: "twice", term: "let twice = \\f:Nat->Nat. \\x:Nat. f (f x) in twice (twice succ) 0", note: "A higher-order function: twice (twice succ) adds four." },
  { name: "Value vs. name", term: "(\\x:Nat. 0) ((\\y:Nat. succ y) 1)", note: "Call-by-name never evaluates the unused argument; call-by-value does. Compare the step counts." },
  { name: "Variable capture", term: "\\y:Nat. (\\x:Nat. \\y:Nat. x) y", note: "Under normal order the inner β-step substitutes y under a binder named y: the binder is renamed." },
  { name: "Conditionals", term: "(if iszero (pred 1) then succ else pred) 41", note: "iszero turns a number into a boolean; both branches have type Nat → Nat." },
  { name: "Type error: argument", term: "(\\x:Nat. x) true", note: "T-App needs the argument's type to match the parameter's." },
  { name: "Type error: not a function", term: "\\f:Nat->Bool. f 3 4", note: "f 3 is a Bool, which cannot be applied." },
  { name: "Type error: if", term: "if 0 then 1 else true", note: "The condition must be Bool and both branches must agree." },
  { name: "Unbound variable", term: "\\x:Nat. succ y", note: "y is not in the context." },
];

const RULES: { name: string; premises: string[]; conclusion: string; side?: string }[] = [
  { name: "T-Var", premises: [], side: "x:T ∈ Γ", conclusion: "Γ ⊢ x : T" },
  { name: "T-Abs", premises: ["Γ, x:T₁ ⊢ t : T₂"], conclusion: "Γ ⊢ λx:T₁. t : T₁ → T₂" },
  { name: "T-App", premises: ["Γ ⊢ t₁ : T₁ → T₂", "Γ ⊢ t₂ : T₁"], conclusion: "Γ ⊢ t₁ t₂ : T₂" },
  { name: "T-Nat", premises: [], conclusion: "Γ ⊢ n : Nat" },
  { name: "T-True", premises: [], conclusion: "Γ ⊢ true : Bool" },
  { name: "T-Succ", premises: [], conclusion: "Γ ⊢ succ : Nat → Nat" },
  { name: "T-IsZero", premises: [], conclusion: "Γ ⊢ iszero : Nat → Bool" },
  { name: "T-If", premises: ["Γ ⊢ t₁ : Bool", "Γ ⊢ t₂ : T", "Γ ⊢ t₃ : T"], conclusion: "Γ ⊢ if t₁ then t₂ else t₃ : T" },
  { name: "T-Let", premises: ["Γ ⊢ t₁ : T₁", "Γ, x:T₁ ⊢ t₂ : T₂"], conclusion: "Γ ⊢ let x = t₁ in t₂ : T₂" },
];

const EVAL_RULES: Record<string, string> = {
  "E-AppAbs": "(λx:T. t) v ⟶ [x ↦ v] t  (β; under call-by-name the argument need not be a value)",
  "E-App1": "t₁ ⟶ t₁′  ⟹  t₁ t₂ ⟶ t₁′ t₂",
  "E-App2": "t₂ ⟶ t₂′  ⟹  v t₂ ⟶ v t₂′",
  "E-Succ": "succ n ⟶ n+1",
  "E-Pred": "pred (n+1) ⟶ n",
  "E-PredZero": "pred 0 ⟶ 0",
  "E-IsZeroZero": "iszero 0 ⟶ true",
  "E-IsZeroSucc": "iszero (n+1) ⟶ false",
  "E-IfTrue": "if true then t₂ else t₃ ⟶ t₂",
  "E-IfFalse": "if false then t₂ else t₃ ⟶ t₃",
  "E-If": "t₁ ⟶ t₁′  ⟹  if t₁ then t₂ else t₃ ⟶ if t₁′ then t₂ else t₃",
  "E-LetV": "let x = v in t ⟶ [x ↦ v] t",
  "E-Let": "let x = t₁ in t₂ ⟶ [x ↦ t₁] t₂",
  "E-Let1": "t₁ ⟶ t₁′  ⟹  let x = t₁ in t₂ ⟶ let x = t₁′ in t₂",
  "E-Abs": "t ⟶ t′  ⟹  λx:T. t ⟶ λx:T. t′  (normal order only)",
  "E-IfThen": "reduce inside the then-branch (normal order only)",
  "E-IfElse": "reduce inside the else-branch (normal order only)",
};

export default function mount(el: HTMLElement, props: Props) {
  style("fxd-base", BASE_CSS, el);
  style("fxst-css", CSS, el);
  const w = new StlcWidget(el, props ?? {});
  return () => w.destroy();
}

type Tab = "tree" | "types" | "eval";

class StlcWidget {
  private input: HTMLTextAreaElement;
  private msg: HTMLElement;
  private termView: HTMLElement;
  private body: HTMLElement;
  private tab: Tab;
  private strategy: Strategy;
  private term: Term | null = null;
  private src = "";
  private check: ReturnType<typeof typecheck> | null = null;
  private traceIdx = 0;
  private evalSteps: Step[] = [];
  private evalIdx = 0;
  private timer: ReturnType<typeof setInterval> | null = null;
  private tabBtns: Record<Tab, HTMLButtonElement> = {} as never;
  private hover: Span | null = null;

  constructor(
    private el: HTMLElement,
    private props: Props,
  ) {
    this.tab = props.tab ?? "types";
    this.strategy = props.strategy ?? "cbv";
    const presetSel = h(
      "select",
      { "aria-label": "Example terms", on: { change: (e: Event) => this.loadPreset(Number((e.target as HTMLSelectElement).value)) } },
      h("option", { value: "-1" }, "Examples…"),
      PRESETS.map((p, i) => h("option", { value: String(i) }, p.name)),
    );
    this.input = h("textarea", {
      class: "fxd-input fxst-input",
      rows: 2,
      spellcheck: "false",
      "aria-label": "Lambda term (write λ as a backslash)",
      on: {
        input: () => this.update(),
        keydown: (e: KeyboardEvent) => {
          if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            this.update();
          }
        },
      },
    });
    this.input.value = props.term ?? PRESETS[0].term;
    this.msg = h("div", { class: "fxst-msg", "aria-live": "polite" });
    this.termView = h("div", { class: "fxst-term fxd-mono", "aria-label": "The term" });
    const tabs = h("div", { class: "fxd-bar fxst-tabs", role: "tablist" });
    for (const [t, label] of [
      ["tree", "Syntax tree"],
      ["types", "Typing derivation"],
      ["eval", "Evaluation"],
    ] as [Tab, string][]) {
      const b = h("button", { type: "button", role: "tab", "aria-selected": String(t === this.tab), on: { click: () => this.setTab(t) } }, label);
      this.tabBtns[t] = b;
      tabs.append(b);
    }
    this.body = h("div", { class: "fxst-body" });
    el.classList.add("fxd", "fxst");
    el.replaceChildren(
      h(
        "div",
        { class: "fxd-panel" },
        h(
          "div",
          { class: "fxd-bar fxst-top" },
          h("span", { class: "fxd-label" }, "Term"),
          h("span", { class: "fxd-help" }, "λ is \\ · types: Nat, Bool, T -> T · constants: succ, pred, iszero · if/then/else · let x = t in t"),
          h("span", { class: "fxd-spacer" }),
          presetSel,
        ),
        h("div", { class: "fxst-inputrow" }, this.input, this.msg),
        tabs,
        this.body,
      ),
    );
    this.update();
  }

  destroy() {
    this.stop();
  }

  private loadPreset(i: number) {
    if (i < 0) return;
    const p = PRESETS[i];
    this.input.value = p.term;
    if (p.name.startsWith("Variable capture")) this.strategy = "normal";
    this.update(p.note);
  }

  private setTab(t: Tab) {
    this.tab = t;
    for (const [k, b] of Object.entries(this.tabBtns)) b.setAttribute("aria-selected", String(k === t));
    this.stop();
    this.render();
  }

  private update(note?: string) {
    this.stop();
    this.src = this.input.value;
    this.term = null;
    this.check = null;
    try {
      this.term = parseTerm(this.src);
    } catch (e) {
      if (e instanceof ParseError) {
        const sp = e.span;
        this.msg.innerHTML =
          `<div class="fxd-errbox"><b>Syntax error:</b> ${esc(e.message)}<pre class="fxst-caret">${esc(this.src.split("\n").join(" "))}\n${" ".repeat(sp.from)}${"^".repeat(Math.max(1, sp.to - sp.from))}</pre></div>`;
      } else this.msg.textContent = String(e);
      fill(this.body, );
      return;
    }
    this.check = typecheck(this.term);
    this.traceIdx = this.check.trace.length;
    const ev = evaluate(this.term, this.strategy, 300);
    this.evalSteps = ev.steps;
    this.evalIdx = 0;
    if (this.check.type) {
      this.msg.innerHTML = `<div class="fxd-okbox">Well typed: <b class="fxd-mono">${esc(showType(this.check.type))}</b>${note ? ` <span class="fxd-help">· ${esc(note)}</span>` : ""}</div>`;
    } else {
      const errs = this.check.errors;
      this.msg.innerHTML = `<div class="fxd-errbox"><b>${errs.length} type error${errs.length > 1 ? "s" : ""}</b> ${errs
        .map((e) => `<div>• ${esc(e.message)}</div>`)
        .join("")}${note ? `<div class="fxd-help">${esc(note)}</div>` : ""}</div>`;
    }
    this.render();
  }

  private render() {
    if (!this.term || !this.check) return;
    if (this.tab === "tree") this.renderTree();
    else if (this.tab === "types") this.renderTypes();
    else this.renderEval();
  }

  // --------------------------------------------------------------- term

  /** The source with spans highlighted. */
  private sourceHtml(marks: { span?: Span; cls: string }[]): string {
    const text = this.src;
    const ms = marks.filter((m) => m.span).map((m) => ({ ...m.span!, cls: m.cls }));
    return markup(text, ms);
  }

  // --------------------------------------------------------------- tree

  private renderTree() {
    const t = this.term!;
    const src = h("div", { class: "fxst-term fxd-mono" });
    const paint = () => (src.innerHTML = this.sourceHtml(this.hover ? [{ span: this.hover, cls: "fxst-hover" }] : []));
    paint();
    const svg = treeSvg(t, (sp) => {
      this.hover = sp;
      paint();
    });
    fill(this.body, 
      h("p", { class: "fxd-help" }, "The parser turns the text into a tree: application nodes have the function on the left and the argument on the right. Hover a node to see its text."),
      src,
      h("div", { class: "fxst-treewrap" }, svg),
    );
  }

  // -------------------------------------------------------------- types

  private renderTypes() {
    const c = this.check!;
    const n = c.trace.length;
    const shown = new Set<Derivation>();
    const done = new Set<Derivation>();
    for (let i = 0; i < this.traceIdx; i++) {
      const ev = c.trace[i];
      (ev.kind === "goal" ? shown : done).add(ev.node);
    }
    const current = this.traceIdx > 0 ? c.trace[this.traceIdx - 1] : null;
    const controls = stepper({
      index: this.traceIdx,
      max: n,
      label: (i) =>
        i === 0
          ? "Start from the goal ⊢ t : ?"
          : `${c.trace[i - 1].kind === "goal" ? "Open" : "Close"} ${c.trace[i - 1].node.rule}: ${Math.ceil(i / 2)} of ${n / 2}`,
      go: (i) => {
        this.traceIdx = i;
        this.renderTypes();
      },
      play: () => this.play(() => this.traceIdx < n, () => {
        this.traceIdx++;
        this.renderTypes();
      }),
      playing: !!this.timer,
      stop: () => this.stop(),
    });
    const errMarks = c.errors.map((e) => ({ span: e.span, cls: "fxst-errspan" }));
    const termBox = h("div", { class: "fxst-term fxd-mono", html: this.sourceHtml(errMarks) });
    const tree = this.traceIdx === 0 ? goalOnly(c.derivation) : derivationHtml(c.derivation, shown, done, current?.node ?? null, (sp) => {
      termBox.innerHTML = this.sourceHtml([...errMarks, ...(sp ? [{ span: sp, cls: "fxst-hover" }] : [])]);
    });
    const explain = c.errors.length
      ? h(
          "div",
          { class: "fxst-explain" },
          c.errors.map((e) =>
            h("div", { class: "fxd-errbox" }, h("b", null, e.message), h("div", null, e.explanation)),
          ),
        )
      : null;
    fill(this.body, 
      h(
        "p",
        { class: "fxd-help" },
        "A derivation proves Γ ⊢ t : T by rules. Read it bottom-up: the goal is at the bottom, each rule's premises sit above its line. Step through to watch the checker open goals (T unknown) and close them.",
      ),
      termBox,
      controls,
      h("div", { class: "fxst-derivwrap", tabindex: "0", "aria-label": "Typing derivation" }, tree),
      explain,
      rulesRef(),
    );
  }

  // --------------------------------------------------------------- eval

  private renderEval() {
    const strat = h(
      "div",
      { class: "fxst-strat", role: "radiogroup", "aria-label": "Evaluation strategy" },
      (
        [
          ["cbv", "Call-by-value"],
          ["cbn", "Call-by-name"],
          ["normal", "Normal order"],
        ] as [Strategy, string][]
      ).map(([st, label]) =>
        h(
          "button",
          {
            type: "button",
            role: "radio",
            "aria-checked": String(st === this.strategy),
            "aria-pressed": String(st === this.strategy),
            on: {
              click: () => {
                this.strategy = st;
                this.stop();
                const ev = evaluate(this.term!, st, 300);
                this.evalSteps = ev.steps;
                this.evalIdx = 0;
                this.renderEval();
              },
            },
          },
          label,
        ),
      ),
    );
    const steps = this.evalSteps;
    const i = this.evalIdx;
    const cur = i === 0 ? this.term! : steps[i - 1].after;
    const next = steps[i];
    const warn = this.check!.type
      ? null
      : h("div", { class: "fxd-errbox" }, "This term is not well typed, so evaluation may get stuck (a term that is not a value but cannot step).");
    const controls = stepper({
      index: i,
      max: steps.length,
      label: (k) => (k === 0 ? `${steps.length} step${steps.length === 1 ? "" : "s"} to a normal form` : `step ${k} of ${steps.length}: ${steps[k - 1].rule}`),
      go: (k) => {
        this.evalIdx = k;
        this.renderEval();
      },
      play: () => this.play(() => this.evalIdx < steps.length, () => {
        this.evalIdx++;
        this.renderEval();
      }),
      playing: !!this.timer,
      stop: () => this.stop(),
    });
    // Current term: the next redex highlighted; the previous contractum marked.
    const p = print(cur);
    const marks: (Span & { cls: string })[] = [];
    if (next) {
      const r = p.ranges.get(next.redexId);
      if (r) marks.push({ ...r, cls: "fxst-redex" });
    }
    if (i > 0) {
      const r = p.ranges.get(steps[i - 1].resultId);
      if (r) marks.push({ ...r, cls: "fxst-contractum" });
    }
    const curBox = h("div", { class: "fxst-term fxst-current fxd-mono", html: markup(p.text, marks), "aria-live": "polite" });
    let info: HTMLElement;
    if (next) {
      const sub = next.subst;
      info = h(
        "div",
        { class: "fxst-stepinfo" },
        h("div", null, h("span", { class: "fxd-label" }, "Next step "), next.rules.map((r, k) => h("span", { class: "fxst-rule" + (k === next.rules.length - 1 ? " fxst-rule-main" : ""), title: EVAL_RULES[r] ?? r }, r)).reduce<(HTMLElement | string)[]>((acc, x, k) => (k ? [...acc, " ▸ ", x] : [x]), [])),
        h("div", { class: "fxd-help" }, EVAL_RULES[next.rule] ?? ""),
        sub
          ? h(
              "div",
              { class: "fxst-subst fxd-mono" },
              `[${sub.variable} ↦ ${print(sub.replacement).text}]`,
              sub.renamed.length
                ? h("div", { class: "fxst-capture" }, sub.renamed.map(([a, b]) => `renamed the binder ${a} to ${b}: the replacement mentions a free ${a}, which the binder would capture`).join("; "))
                : null,
            )
          : null,
      );
    } else {
      const isVal = ["abs", "num", "bool", "const"].includes(cur.tag);
      info = h(
        "div",
        { class: isVal || this.strategy === "normal" ? "fxd-okbox" : "fxd-errbox" },
        isVal ? `A value: evaluation is finished${this.check!.type ? `, with type ${showType(this.check!.type)}` : ""}.` : this.strategy === "normal" ? "A normal form: no redex left anywhere." : "Stuck: not a value, and no rule applies.",
      );
    }
    const history = h(
      "ol",
      { class: "fxst-history fxd-mono", start: 0 },
      [this.term!, ...steps.slice(0, i).map((st) => st.after)].map((t, k) =>
        h(
          "li",
          { class: k === i ? "fxst-hist-cur" : "", on: { click: () => ((this.evalIdx = k), this.renderEval()) } },
          k ? h("span", { class: "fxst-hist-rule" }, steps[k - 1].rule) : h("span", { class: "fxst-hist-rule" }, "start"),
          print(t).text,
        ),
      ),
    );
    fill(this.body, 
      h("div", { class: "fxd-bar fxst-evalbar" }, h("span", { class: "fxd-label" }, "Strategy"), strat),
      warn,
      controls,
      curBox,
      info,
      h("details", { class: "fxst-histwrap", open: true }, h("summary", null, "Reduction sequence"), history),
    );
  }

  // ----------------------------------------------------------- animation

  private play(more: () => boolean, advance: () => void) {
    if (this.timer) return this.stop();
    if (!more()) return;
    const reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    this.timer = setInterval(() => {
      if (!more()) return this.stop();
      advance();
      if (!more()) this.stop();
    }, reduced ? 1200 : 700);
    this.render();
  }

  private stop() {
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
      this.render();
    }
  }
}

// ------------------------------------------------------------- helpers

/** Wrap properly nested ranges of `text` in spans. */
export function markup(text: string, marks: (Span & { cls: string })[]): string {
  const ms = [...marks].filter((m) => m.to >= m.from).sort((a, b) => a.from - b.from || b.to - a.to);
  let out = "";
  const stack: number[] = [];
  let pos = 0;
  const closeUntil = (p: number) => {
    while (stack.length && stack[stack.length - 1] <= p) {
      const end = stack.pop()!;
      out += esc(text.slice(pos, end)) + "</span>";
      pos = end;
    }
  };
  for (const m of ms) {
    closeUntil(m.from);
    if (stack.length && m.to > stack[stack.length - 1]) continue; // improper nesting: skip
    out += esc(text.slice(pos, m.from)) + `<span class="${m.cls}">`;
    pos = m.from;
    stack.push(m.to);
  }
  closeUntil(Infinity);
  out += esc(text.slice(pos));
  return out;
}

function stepper(o: {
  index: number;
  max: number;
  label: (i: number) => string;
  go: (i: number) => void;
  play: () => void;
  playing: boolean;
  stop: () => void;
}) {
  const b = (label: string, aria: string, i: number, disabled: boolean) =>
    h("button", { type: "button", "aria-label": aria, title: aria, disabled, on: { click: () => (o.stop(), o.go(i)) } }, label);
  return h(
    "div",
    { class: "fxd-bar fxst-stepper" },
    b("|◀", "First", 0, o.index === 0),
    b("◀", "Back", Math.max(0, o.index - 1), o.index === 0),
    b("▶", "Forward", Math.min(o.max, o.index + 1), o.index >= o.max),
    b("▶|", "Last", o.max, o.index >= o.max),
    h(
      "button",
      { type: "button", class: o.playing ? "" : "fxd-primary", disabled: !o.playing && o.index >= o.max, on: { click: () => o.play() } },
      o.playing ? "Pause" : "Play",
    ),
    h("input", {
      type: "range",
      min: "0",
      max: String(o.max),
      value: String(o.index),
      "aria-label": "Position",
      class: "fxst-range",
      on: { input: (e: Event) => (o.stop(), o.go(Number((e.target as HTMLInputElement).value))) },
    }),
    h("span", { class: "fxst-steplabel" }, o.label(o.index)),
  );
}

function judgement(d: Derivation, known: boolean): HTMLElement {
  const ctx = showCtx(d.ctx);
  return h(
    "span",
    { class: "fxst-judg" },
    h("span", { class: "fxst-ctx" }, d.ctx.length ? ctx : "∅"),
    " ⊢ ",
    h("span", { class: "fxst-t" }, print(d.term).text),
    " : ",
    known && d.type
      ? h("span", { class: "fxst-ty" }, showType(d.type))
      : known && d.error
        ? h("span", { class: "fxst-ty fxst-ty-err" }, "✗")
        : h("span", { class: "fxst-ty fxst-ty-unknown" }, "?"),
  );
}

function goalOnly(d: Derivation): HTMLElement {
  return h("div", { class: "fxst-node fxst-open" }, h("div", { class: "fxst-concl" }, judgement(d, false)));
}

function derivationHtml(
  d: Derivation,
  shown: Set<Derivation>,
  done: Set<Derivation>,
  current: Derivation | null,
  onHover: (sp: Span | null) => void,
): HTMLElement {
  const isDone = done.has(d);
  const prem = d.premises.filter((p) => shown.has(p));
  const node = h(
    "div",
    {
      class:
        "fxst-node" +
        (isDone ? " fxst-closed" : " fxst-open") +
        (d === current ? " fxst-current" : "") +
        (isDone && d.error ? " fxst-failed" : ""),
    },
    h(
      "div",
      { class: "fxst-prems" },
      prem.map((p) => derivationHtml(p, shown, done, current, onHover)),
      isDone && d.side ? h("div", { class: "fxst-side" }, d.side) : null,
    ),
    h("div", { class: "fxst-line" }, h("span", { class: "fxst-rulename" }, d.rule)),
    h(
      "div",
      {
        class: "fxst-concl",
        on: { mouseenter: () => onHover(d.term.span ?? null), mouseleave: () => onHover(null) },
        title: isDone && d.error ? d.error.message : "",
      },
      judgement(d, isDone),
    ),
  );
  return node;
}

function rulesRef(): HTMLElement {
  return h(
    "details",
    { class: "fxst-rules" },
    h("summary", null, "Typing rules"),
    h(
      "div",
      { class: "fxst-rulegrid" },
      RULES.map((r) =>
        h(
          "div",
          { class: "fxst-node fxst-closed fxst-ruleref" },
          h("div", { class: "fxst-prems" }, r.premises.map((p) => h("span", { class: "fxst-judg" }, p)), r.side ? h("span", { class: "fxst-side" }, r.side) : null),
          h("div", { class: "fxst-line" }, h("span", { class: "fxst-rulename" }, r.name)),
          h("div", { class: "fxst-concl" }, h("span", { class: "fxst-judg" }, r.conclusion)),
        ),
      ),
    ),
  );
}

// -------------------------------------------------------- tree as SVG

interface Laid {
  t: Term;
  x: number;
  y: number;
  w: number;
  kids: Laid[];
}

/** Simple tidy layout: leaves left to right, parents centred over children. */
export function layoutTree(t: Term): { root: Laid; width: number; depth: number } {
  let next = 0;
  let depth = 0;
  const go = (t: Term, d: number): Laid => {
    depth = Math.max(depth, d);
    const label = nodeLabel(t);
    const w = Math.max(1, label.length * 0.62 + 1.2);
    const ks = children(t).map((c) => go(c, d + 1));
    let x: number;
    if (ks.length === 0) {
      x = next + w / 2;
      next += w + 0.6;
    } else {
      x = (ks[0].x + ks[ks.length - 1].x) / 2;
      // make room when the label is wider than its children span
      const left = x - w / 2;
      if (left < 0) {
        shift(ks, -left);
        x -= left;
      }
      next = Math.max(next, x + w / 2 + 0.6);
    }
    return { t, x, y: d, w, kids: ks };
  };
  const shift = (ls: Laid[], dx: number) =>
    ls.forEach((l) => {
      l.x += dx;
      shift(l.kids, dx);
    });
  const root = go(t, 0);
  return { root, width: next, depth };
}

function treeSvg(t: Term, onHover: (sp: Span | null) => void): SVGElement {
  const { root, width, depth } = layoutTree(t);
  const U = 16; // px per unit
  const VY = 58;
  const W = Math.max(200, width * U + 20);
  const H = (depth + 1) * VY + 20;
  const svg = s("svg", { viewBox: `0 0 ${W} ${H}`, width: W, height: H, class: "fxst-tree", role: "img", "aria-label": "Syntax tree" });
  const edges = s("g", { class: "fxst-edges" });
  const nodes = s("g");
  svg.append(edges, nodes);
  const walk = (l: Laid) => {
    const cx = 10 + l.x * U;
    const cy = 22 + l.y * VY;
    for (const k of l.kids) {
      edges.append(s("line", { x1: cx, y1: cy + 12, x2: 10 + k.x * U, y2: 22 + k.y * VY - 12 }));
      walk(k);
    }
    const g = s("g", { class: `fxst-tnode fxst-t-${l.t.tag}`, tabindex: "0" });
    const w = l.w * U;
    g.append(
      s("rect", { x: cx - w / 2, y: cy - 12, width: w, height: 24, rx: 12 }),
      s("text", { x: cx, y: cy + 4.5, "text-anchor": "middle" }, nodeLabel(l.t)),
    );
    g.addEventListener("mouseenter", () => onHover(l.t.span ?? null));
    g.addEventListener("focus", () => onHover(l.t.span ?? null));
    g.addEventListener("mouseleave", () => onHover(null));
    nodes.append(g);
  };
  walk(root);
  return svg;
}

const CSS = `
.fxst-top { gap: 0.6em; }
.fxst-inputrow { padding: 0.6em 0.6em 0.2em; }
.fxst-input { resize: vertical; min-height: 2.6em; font-size: 1.02em; }
.fxst-msg { margin: 0.5em 0 0.3em; font-size: 0.92em; }
.fxst-caret { margin: 0.4em 0 0; font: 0.9em/1.4 var(--fxd-mono); white-space: pre; overflow-x: auto; }
.fxst-tabs { border-top: 1px solid var(--fxd-border); gap: 0.25em; }
.fxd .fxst-tabs button[aria-selected="true"] { background: var(--fxd-accent); color: var(--fxd-bg); border-color: var(--fxd-accent); }
.fxst-body { padding: 0.4em 0.8em 0.9em; min-height: 12em; }
.fxst-term { padding: 0.5em 0.7em; background: var(--fxd-code); border-radius: var(--fxd-radius); white-space: pre-wrap;
  word-break: break-word; line-height: 1.7; margin: 0.4em 0; }
.fxst-hover { background: var(--fxd-hl); outline: 1px solid var(--fxd-accent); border-radius: 3px; }
.fxst-errspan { text-decoration: underline wavy var(--fxd-err); text-underline-offset: 4px; text-decoration-skip-ink: none;
  background: var(--fxd-errbg); border-radius: 3px; }
.fxst-redex { background: color-mix(in srgb, #e0a100 30%, transparent); outline: 1.5px solid #e0a100; border-radius: 4px;
  transition: background 0.3s; }
.fxst-contractum { background: color-mix(in srgb, #2e7d32 22%, transparent); border-radius: 4px; animation: fxst-pop 0.6s ease-out; }
.fxst-redex .fxst-contractum, .fxst-contractum .fxst-redex { outline-color: #2e7d32; }
@keyframes fxst-pop { from { background: color-mix(in srgb, #2e7d32 60%, transparent); } }
.fxst-stepper { border: 0; padding: 0.3em 0; gap: 0.3em; }
.fxst-range { flex: 1; min-width: 6em; accent-color: var(--fxd-accent); }
.fxst-steplabel { font-size: 0.85em; color: var(--fxd-muted); min-width: 14em; }
.fxst-derivwrap { overflow-x: auto; padding: 1em 0.4em 0.6em; border: 1px solid var(--fxd-border); border-radius: var(--fxd-radius);
  display: flex; }
.fxst-derivwrap > .fxst-node { margin: 0 auto; }
.fxst-node { display: inline-flex; flex-direction: column; align-items: center; margin: 0 4.4em 0 0.4em; vertical-align: bottom;
  transition: opacity 0.3s; }
.fxst-prems { display: flex; align-items: flex-end; justify-content: center; gap: 0.3em; }
.fxst-line { align-self: stretch; border-top: 1.5px solid var(--fxd-fg); position: relative; margin: 0.15em 0; min-width: 3em; }
.fxst-rulename { position: absolute; left: 100%; top: -0.75em; font-size: 0.72em; font-variant: small-caps; padding-left: 0.35em;
  white-space: nowrap; color: var(--fxd-muted); font-weight: 600; }
.fxst-concl { white-space: nowrap; font-family: var(--fxd-mono); font-size: 0.86em; padding: 0.1em 0.35em; border-radius: 4px; cursor: default; }
.fxst-open > .fxst-line { border-top-style: dashed; opacity: 0.5; }
.fxst-open > .fxst-concl { background: color-mix(in srgb, var(--fxd-accent) 8%, transparent); }
.fxst-current > .fxst-concl { outline: 2px solid var(--fxd-accent); background: var(--fxd-hl); }
.fxst-failed > .fxst-concl { background: var(--fxd-errbg); color: var(--fxd-err); outline: 1.5px solid var(--fxd-err); }
.fxst-failed > .fxst-line { border-color: var(--fxd-err); }
.fxst-side { font-size: 0.8em; font-family: var(--fxd-mono); color: var(--fxd-muted); padding: 0 0.3em; white-space: nowrap; }
.fxst-ctx { color: var(--fxd-muted); }
.fxst-ty { color: var(--fxd-accent); font-weight: 700; }
.fxst-ty-unknown { color: var(--fxd-muted); }
.fxst-ty-err { color: var(--fxd-err); }
.fxst-explain { margin-top: 0.6em; display: grid; gap: 0.4em; }
.fxst-explain .fxd-errbox div { margin-top: 0.2em; font-size: 0.92em; }
.fxst-rules { margin-top: 0.8em; }
.fxst-rules summary { cursor: pointer; font-weight: 600; font-size: 0.9em; }
.fxst-rulegrid { display: flex; flex-wrap: wrap; gap: 1.4em 2.6em; padding: 0.8em 0.4em; }
.fxst-ruleref .fxst-judg { font-family: var(--fxd-mono); font-size: 0.86em; margin: 0 0.5em; }
.fxst-treewrap { overflow-x: auto; border: 1px solid var(--fxd-border); border-radius: var(--fxd-radius); padding: 0.4em; }
.fxst-tree { display: block; margin: 0 auto; font-family: var(--fxd-mono); font-size: 12.5px; }
.fxst-edges line { stroke: var(--fxd-border); stroke-width: 1.5; }
.fxst-tnode rect { fill: var(--fxd-bg); stroke: var(--fxd-accent); stroke-width: 1.3; }
.fxst-tnode text { fill: var(--fxd-fg); }
.fxst-t-app rect { fill: var(--fxd-code); stroke: var(--fxd-muted); }
.fxst-t-abs rect { fill: var(--fxd-hl); }
.fxst-tnode:hover rect, .fxst-tnode:focus rect { stroke-width: 2.5; }
.fxst-tnode:focus { outline: none; }
.fxst-evalbar { border: 0; padding-left: 0; }
.fxst-strat { display: flex; gap: 0.25em; flex-wrap: wrap; }
.fxst-current { font-size: 1.08em; }
.fxst-stepinfo { padding: 0.3em 0; display: grid; gap: 0.3em; }
.fxst-rule { font-family: var(--fxd-mono); font-size: 0.85em; padding: 0.05em 0.45em; border-radius: 999px; border: 1px solid var(--fxd-border); }
.fxst-rule-main { background: color-mix(in srgb, #e0a100 25%, transparent); border-color: #e0a100; font-weight: 700; }
.fxst-subst { padding: 0.3em 0.6em; border-left: 3px solid var(--fxd-accent); background: var(--fxd-code); border-radius: 0 var(--fxd-radius) var(--fxd-radius) 0; }
.fxst-capture { color: #b26a00; font-family: inherit; font-size: 0.9em; margin-top: 0.2em; }
.fxst-histwrap { margin-top: 0.6em; }
.fxst-histwrap summary { cursor: pointer; font-weight: 600; font-size: 0.9em; }
.fxst-history { margin: 0.4em 0; padding-left: 2.4em; font-size: 0.88em; }
.fxst-history li { padding: 0.15em 0.3em; cursor: pointer; border-radius: 4px; }
.fxst-history li:hover { background: var(--fxd-code); }
.fxst-hist-cur { background: var(--fxd-hl); }
.fxst-hist-rule { display: inline-block; min-width: 7.5em; color: var(--fxd-muted); font-size: 0.85em; }
`;
