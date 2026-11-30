// @base/playground: edit helia entries in the browser and see them rendered by
// the real compiler front end (helia-elab + helia-datalog + helia-render, compiled
// to WebAssembly), with guided lessons.
//
// Props: {
//   wasm: string              URL of helia.wasm (the entry passes helia.asset("@base/helia.wasm").url)
//   lessons?: boolean         show the lessons (default true unless `entries` is given)
//   lesson?: string | number  lesson to open (id or 1-based index)
//   entries?: {id: source}    a few entries to start from (no lessons)
//   focus?: string            tab to open
//   height?: string           editor/preview height (CSS), default "30em"
//   today?: string            build date, default the browser's date
//   load?: "auto" | "visible" | "click"
//                             when to download helia.wasm: at mount, when the widget
//                             scrolls into view, or when the reader presses a button.
//                             Default "click" on phones and data-saver connections,
//                             else "visible".
// }

import { BASE_CSS, fill, debounce, esc, h, store, style } from "../common/dom";
import { MATH_CSS, typstMathToHtml } from "../common/typstmath";
import { Helia, HeliaOutput, loadHelia } from "../heliawasm";
import { EDITOR_CSS, Editor } from "./editor";
import { Entries, LESSONS, Lesson, runChecks } from "./lessons";

interface Props {
  wasm?: string;
  lessons?: boolean;
  lesson?: string | number;
  entries?: Entries;
  focus?: string;
  height?: string;
  today?: string;
  load?: "auto" | "visible" | "click";
}

/** Phones, and connections that ask to save data: the module is several MB. */
function preferClick(): boolean {
  try {
    const c = (navigator as unknown as { connection?: { saveData?: boolean } }).connection;
    if (c && c.saveData) return true;
    return typeof matchMedia === "function" && matchMedia("(max-width: 700px), (pointer: coarse) and (max-width: 1024px)").matches;
  } catch {
    return false;
  }
}

/** Run `f` once `el` is near the viewport (at once without IntersectionObserver). */
function whenVisible(el: Element, f: () => void) {
  if (typeof IntersectionObserver === "undefined") return f();
  const io = new IntersectionObserver(
    (es) => {
      if (es.some((e) => e.isIntersecting)) {
        io.disconnect();
        f();
      }
    },
    { rootMargin: "200px" },
  );
  io.observe(el);
}

function fmtBytes(n: number): string {
  return n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : Math.max(1, Math.round(n / 1e3)) + " kB";
}

const ID_RE = /^[A-Za-z0-9][A-Za-z0-9._-]*$/;

let heliaPromise: Promise<Helia> | null = null;
function getHelia(url: string): Promise<Helia> {
  if (!heliaPromise) heliaPromise = loadHelia(new URL(url, document.baseURI));
  return heliaPromise;
}

export default function mount(el: HTMLElement, props: Props, slot?: DocumentFragment) {
  style("fxd-base", BASE_CSS, el);
  style("fxpg-css", PG_CSS + EDITOR_CSS + MATH_CSS, el);
  const pg = new Playground(el, props ?? {}, slot);
  return () => pg.destroy();
}

type View = "page" | "facts" | "html" | "problems";

class Playground {
  private helia: Helia | null = null;
  private entries: Entries = {};
  private active = "";
  private lesson: Lesson | null = null;
  private lessonIdx = 0;
  private out: HeliaOutput | null = null;
  private prevFacts = new Set<string>();
  private view: View = "page";
  private factScope: "entry" | "all" = "entry";
  private editor: Editor;
  private tabs: HTMLElement;
  private preview: HTMLElement;
  private status: HTMLElement;
  private lessonBox: HTMLElement;
  private checksBox: HTMLElement;
  private problemsBtn!: HTMLButtonElement;
  private viewBtns: Record<View, HTMLButtonElement> = {} as never;
  private schedule = debounce(() => this.compile(), 220);
  private today: string;
  private useLessons: boolean;
  private storageKey = "";

  constructor(
    private el: HTMLElement,
    private props: Props,
    slot?: DocumentFragment,
  ) {
    void slot;
    this.today = props.today ?? new Date().toISOString().slice(0, 10);
    this.useLessons = props.lessons ?? !props.entries;
    this.editor = new Editor({
      value: "",
      label: "helia source of the selected entry",
      highlight: (s) => (this.helia ? this.helia.highlight(s) : esc(s)),
      onChange: (v) => {
        this.entries[this.active] = v;
        this.save();
        this.schedule();
      },
      onRun: () => {
        this.schedule.cancel();
        this.compile();
      },
    });
    this.tabs = h("div", { class: "fxpg-tabs", role: "tablist", "aria-label": "Entries" });
    this.preview = h("div", { class: "fxpg-out", tabindex: "0", "aria-label": "Preview" });
    this.status = h("span", { class: "fxpg-status", "aria-live": "polite" }, "loading the compiler…");
    this.lessonBox = h("div", { class: "fxpg-lesson" });
    this.checksBox = h("ul", { class: "fxpg-checks", "aria-live": "polite" });

    const viewBar = h("div", { class: "fxd-bar fxpg-viewbar", role: "toolbar", "aria-label": "Output" });
    for (const [v, label] of [
      ["page", "Page"],
      ["facts", "Facts"],
      ["html", "HTML"],
      ["problems", "Problems"],
    ] as [View, string][]) {
      const b = h("button", { type: "button", "aria-pressed": String(v === this.view), on: { click: () => this.setView(v) } }, label);
      this.viewBtns[v] = b;
      viewBar.append(b);
    }
    this.problemsBtn = this.viewBtns.problems;
    viewBar.append(
      h("span", { class: "fxd-spacer" }),
      this.status,
      h("button", { type: "button", title: "Copy a link that opens these entries", on: { click: () => this.share() } }, "Share"),
    );

    const height = props.height ?? "30em";
    const main = h(
      "div",
      { class: "fxpg-main", style: `--fxpg-h: ${height}` },
      h("div", { class: "fxpg-pane fxpg-src" }, h("div", { class: "fxd-bar fxpg-tabbar" }, this.tabs), this.editor.root),
      h("div", { class: "fxpg-pane fxpg-view" }, viewBar, this.preview),
    );
    const help = h(
      "div",
      { class: "fxpg-help fxd-help" },
      h("span", { class: "fxd-kbd" }, "Ctrl"),
      "+",
      h("span", { class: "fxd-kbd" }, "Enter"),
      " compile now · ",
      h("span", { class: "fxd-kbd" }, "Tab"),
      " indent (",
      h("span", { class: "fxd-kbd" }, "Esc"),
      " then ",
      h("span", { class: "fxd-kbd" }, "Tab"),
      " leaves the editor) · ",
      h("span", { class: "fxd-kbd" }, "Ctrl"),
      "+",
      h("span", { class: "fxd-kbd" }, "/"),
      " comment · hover a squiggle to read it",
    );
    el.classList.add("fxd", "fxpg");
    el.replaceChildren(...(this.useLessons ? [this.lessonBox] : []), h("div", { class: "fxd-panel fxpg-shell" }, main), help);

    this.preview.addEventListener("click", (e) => this.previewClick(e));

    // Initial content.
    const shared = this.fromHash();
    if (shared) {
      this.useLessons = false;
      this.lessonBox.remove();
      this.entries = shared;
      this.storageKey = "";
    } else if (this.useLessons) {
      const want = props.lesson;
      let idx = 0;
      if (typeof want === "number") idx = Math.max(0, Math.min(LESSONS.length - 1, want - 1));
      else if (typeof want === "string") idx = Math.max(0, LESSONS.findIndex((l) => l.id === want));
      else {
        const saved = Number(store.get("fxpg:lesson"));
        if (saved >= 0 && saved < LESSONS.length) idx = saved;
      }
      this.openLesson(idx, false);
    } else {
      this.storageKey = "fxpg:free:" + location.pathname + ":" + JSON.stringify(Object.keys(props.entries ?? {}));
      const saved = this.load();
      this.entries = saved ?? { ...(props.entries ?? { hello: "#helia.meta(title: [Hello])\n\nHello, *Helianthus*!\n" }) };
      this.active = props.focus && props.focus in this.entries ? props.focus : Object.keys(this.entries)[0];
    }
    if (!this.active) this.active = Object.keys(this.entries)[0];
    this.renderTabs();
    this.editor.value = this.entries[this.active] ?? "";

    if (!props.wasm) {
      this.status.textContent = "";
      this.preview.innerHTML = `<div class="fxd-errbox">The playground needs the <code>wasm</code> prop (the URL of helia.wasm).</div>`;
      return;
    }
    const wasm = props.wasm;
    let started = false;
    const start = () => {
      if (started) return;
      started = true;
      this.status.textContent = "loading the compiler…";
      this.preview.replaceChildren();
      getHelia(wasm)
        .then((helia) => {
          this.helia = helia;
          this.editor.measure();
          this.editor.value = this.entries[this.active] ?? "";
          this.compile();
        })
        .catch((e) => {
          this.status.textContent = "";
          this.preview.innerHTML = `<div class="fxd-errbox">Could not load the compiler: ${esc(String(e && (e as Error).message ? (e as Error).message : e))}</div>`;
        });
    };
    const load = props.load ?? (preferClick() ? "click" : "visible");
    if (heliaPromise || load === "auto") start();
    else if (load === "visible") whenVisible(el, start);
    else this.offerLoad(wasm, start);
  }

  /** A "load the compiler" button in the preview pane, with the download size when the server says. */
  private offerLoad(wasm: string, start: () => void) {
    this.status.textContent = "";
    const size = h("span", null, "");
    const btn = h("button", { type: "button", class: "fxpg-loadbtn", on: { click: () => start() } }, "Load the compiler");
    this.preview.replaceChildren(
      h("div", { class: "fxpg-load" }, btn, h("p", { class: "fxd-help" }, "Runs the helia compiler in your browser (WebAssembly", size, ")."), ),
    );
    try {
      fetch(new URL(wasm, document.baseURI).href, { method: "HEAD" })
        .then((r) => {
          const n = Number(r.headers.get("content-length"));
          if (r.ok && n > 0) size.textContent = ", " + fmtBytes(n);
        })
        .catch(() => {});
    } catch {
      /* no fetch */
    }
  }

  destroy() {
    this.schedule.cancel();
  }

  // ------------------------------------------------------------ lessons

  private openLesson(idx: number, confirmReplace = true) {
    this.lessonIdx = idx;
    this.lesson = LESSONS[idx];
    store.set("fxpg:lesson", String(idx));
    this.storageKey = "fxpg:lesson:" + this.lesson.id;
    const saved = this.load();
    void confirmReplace;
    this.entries = saved ?? { ...this.lesson.entries };
    this.active = this.lesson.focus in this.entries ? this.lesson.focus : Object.keys(this.entries)[0];
    this.prevFacts = new Set();
    this.renderLesson();
    this.renderTabs();
    this.editor.value = this.entries[this.active] ?? "";
    if (this.helia) this.compile();
  }

  private renderLesson() {
    const l = this.lesson!;
    const select = h(
      "select",
      {
        "aria-label": "Lesson",
        on: { change: (e: Event) => this.openLesson(Number((e.target as HTMLSelectElement).value)) },
      },
      LESSONS.map((x, i) => h("option", { value: String(i), selected: i === this.lessonIdx }, `${i + 1}. ${x.title}`)),
    );
    const replace = (entries: Entries, what: string) => {
      if (JSON.stringify(entries) === JSON.stringify(this.entries)) return;
      if (typeof confirm === "function" && !confirm(`Replace your code with the ${what}?`)) return;
      this.entries = { ...entries };
      if (!(this.active in this.entries)) this.active = l.focus;
      this.save();
      this.renderTabs();
      this.editor.value = this.entries[this.active];
      this.compile();
    };
    fill(this.lessonBox, 
      h(
        "div",
        { class: "fxd-bar fxpg-lessonbar" },
        h("span", { class: "fxd-label" }, `Lesson ${this.lessonIdx + 1} of ${LESSONS.length}`),
        select,
        h("span", { class: "fxd-spacer" }),
        h("button", { type: "button", disabled: this.lessonIdx === 0, on: { click: () => this.openLesson(this.lessonIdx - 1) } }, "← Previous"),
        h(
          "button",
          { type: "button", class: "fxpg-next", disabled: this.lessonIdx === LESSONS.length - 1, on: { click: () => this.openLesson(this.lessonIdx + 1) } },
          "Next →",
        ),
      ),
      h(
        "div",
        { class: "fxpg-lessonbody" },
        h("div", { class: "fxpg-intro" }, h("h3", { class: "fxpg-lessontitle" }, l.title), h("div", { html: l.intro })),
        h(
          "div",
          { class: "fxpg-goals" },
          h("div", { class: "fxd-label" }, "Goals"),
          this.checksBox,
          h(
            "div",
            { class: "fxpg-lessonbtns" },
            h("button", { type: "button", on: { click: () => replace(l.entries, "starter code") } }, "Start over"),
            h("button", { type: "button", on: { click: () => replace(l.solution, "solution") } }, "Show a solution"),
          ),
        ),
      ),
    );
    this.lessonBox.className = "fxd-panel fxpg-lesson";
  }

  private renderChecks() {
    if (!this.lesson || !this.out) return;
    const res = runChecks(this.lesson, this.out, this.entries);
    const all = res.every((r) => r.ok);
    fill(this.checksBox, 
      ...res.map((r) =>
        h(
          "li",
          { class: r.ok ? "fxpg-ok" : "fxpg-todo" },
          h("span", { class: "fxpg-mark", "aria-hidden": "true" }, r.ok ? "✓" : "○"),
          h("span", { class: "fxpg-visually-hidden" }, r.ok ? "done: " : "to do: "),
          r.label,
        ),
      ),
      ...(all ? [h("li", { class: "fxpg-alldone" }, this.lessonIdx < LESSONS.length - 1 ? "All goals met. On to the next lesson!" : "All goals met: you have finished the lessons.")] : []),
    );
    this.lessonBox.querySelector(".fxpg-next")?.classList.toggle("fxd-primary", all);
  }

  // --------------------------------------------------------------- tabs

  private renderTabs() {
    const ids = Object.keys(this.entries);
    fill(this.tabs, 
      ...ids.map((id) => {
        const errs = this.out?.diagnostics.filter((d) => d.entry === id && d.severity === "error").length ?? 0;
        const b = h(
          "button",
          {
            type: "button",
            role: "tab",
            class: "fxpg-tab",
            "aria-selected": String(id === this.active),
            title: errs ? `${errs} error${errs > 1 ? "s" : ""}` : id,
            on: { click: () => this.select(id) },
          },
          id,
          errs ? h("span", { class: "fxpg-tab-err", "aria-label": `${errs} errors` }, String(errs)) : null,
        );
        return b;
      }),
      h("button", { type: "button", class: "fxpg-tab fxpg-add", title: "New entry", "aria-label": "New entry", on: { click: () => this.addEntry() } }, "+"),
      ...(ids.length > 1
        ? [
            h(
              "button",
              { type: "button", class: "fxpg-tab fxpg-del", title: `Delete ${this.active}`, "aria-label": `Delete entry ${this.active}`, on: { click: () => this.deleteEntry() } },
              "×",
            ),
          ]
        : []),
    );
  }

  private select(id: string) {
    if (!(id in this.entries)) return;
    this.active = id;
    this.renderTabs();
    this.editor.value = this.entries[id];
    this.showOutput();
  }

  private addEntry() {
    const suggestion = ["euclid", "notes", "toast", "draft", "extra"].find((x) => !(x in this.entries)) ?? "entry-" + (Object.keys(this.entries).length + 1);
    const id = typeof prompt === "function" ? prompt("ID of the new entry (letters, digits, - . _):", suggestion) : suggestion;
    if (!id) return;
    if (!ID_RE.test(id) || id in this.entries) {
      this.status.textContent = id in this.entries ? `${id} already exists` : `not a valid ID: ${id}`;
      return;
    }
    this.entries[id] = `#helia.meta(title: [${id[0].toUpperCase() + id.slice(1)}])\n\n`;
    this.save();
    this.select(id);
    this.editor.focus();
    this.compile();
  }

  private deleteEntry() {
    const id = this.active;
    if (typeof confirm === "function" && !confirm(`Delete the entry ${id}?`)) return;
    delete this.entries[id];
    this.active = Object.keys(this.entries)[0];
    this.save();
    this.select(this.active);
    this.compile();
  }

  // ------------------------------------------------------------- compile

  compile() {
    if (!this.helia) return;
    const out = this.helia.compile({
      entries: this.entries,
      today: this.today,
      config: { "allow-html": false },
    });
    this.out = out;
    const errs = out.diagnostics.filter((d) => d.severity === "error").length;
    const warns = out.diagnostics.filter((d) => d.severity === "warning").length;
    this.status.textContent =
      (out.error ? `error: ${out.error}` : `${errs ? errs + " error" + (errs > 1 ? "s" : "") : "no errors"}${warns ? `, ${warns} warning${warns > 1 ? "s" : ""}` : ""}`) +
      ` · ${Math.round(this.helia.lastMs)} ms`;
    this.status.classList.toggle("fxd-err", errs > 0);
    this.problemsBtn.textContent = `Problems${out.diagnostics.length ? ` (${out.diagnostics.length})` : ""}`;
    this.renderTabs();
    this.showOutput();
    this.renderChecks();
    this.prevFacts = new Set(out.facts.map((f) => f.text));
  }

  private setView(v: View) {
    this.view = v;
    for (const [k, b] of Object.entries(this.viewBtns)) b.setAttribute("aria-pressed", String(k === v));
    this.showOutput();
  }

  private showOutput() {
    const out = this.out;
    if (!out) return;
    this.editor.setDiagnostics(
      out.diagnostics
        .filter((d) => d.entry === this.active && d.from !== null)
        .map((d) => ({ from: d.from!, to: d.to!, severity: d.severity, message: d.message, code: d.code, line: d.line ?? 1 })),
    );
    const scroll = this.preview.scrollTop;
    if (this.view === "page") this.showPage(out);
    else if (this.view === "facts") this.showFacts(out);
    else if (this.view === "html") {
      fill(this.preview, h("pre", { class: "fxpg-htmlsrc" }, out.pages[this.active] ?? ""));
    } else this.showProblems(out);
    this.preview.scrollTop = scroll;
  }

  private showPage(out: HeliaOutput) {
    const html = out.pages[this.active];
    const box = h("div", { class: "fxpg-page" });
    box.innerHTML = html ?? "";
    // Math: the playground has no typst; render the source approximately.
    box.querySelectorAll<HTMLElement>(".helia-math.helia-pending").forEach((m) => {
      const code = m.querySelector("code");
      const src = code?.textContent ?? "";
      m.classList.remove("helia-pending");
      m.classList.add("fxm", m.classList.contains("helia-math-display") ? "fxm-display" : "fxm-inline");
      m.setAttribute("role", "math");
      m.setAttribute("aria-label", src);
      m.title = src;
      m.innerHTML = typstMathToHtml(src);
    });
    box.querySelectorAll("a[href]").forEach((a) => {
      const href = a.getAttribute("href") ?? "";
      if (/^(https?:|mailto:)/.test(href)) {
        a.setAttribute("target", "_blank");
        a.setAttribute("rel", "noopener noreferrer");
      }
    });
    fill(this.preview, box);
    const w = (globalThis as { heliaWidgets?: { mountAll(r: Element): void } }).heliaWidgets;
    if (w) {
      try {
        w.mountAll(box);
      } catch {
        /* widgets are optional here */
      }
    }
  }

  private previewClick(e: MouseEvent) {
    const a = (e.target as Element).closest?.("a[href]");
    if (!a || !this.preview.contains(a)) return;
    const href = a.getAttribute("href") ?? "";
    if (/^(https?:|mailto:)/.test(href)) return;
    e.preventDefault();
    const [path, hash] = href.split("#");
    const id = a.getAttribute("data-entry") ?? path.replace(/\.html$/, "");
    if (id && id in this.entries && id !== this.active) this.select(id);
    if (hash) {
      const target = this.preview.querySelector(`[id="${CSS.escape(hash)}"]`);
      target?.scrollIntoView({ block: "start", behavior: "smooth" });
    }
  }

  private showFacts(out: HeliaOutput) {
    const facts = out.facts.filter((f) => this.factScope === "all" || f.args[0] === this.active || (f.relation === "import" && f.args[0] === this.active));
    const byRel = new Map<string, typeof facts>();
    for (const f of facts) {
      if (!byRel.has(f.relation)) byRel.set(f.relation, []);
      byRel.get(f.relation)!.push(f);
    }
    const scope = h(
      "div",
      { class: "fxd-bar fxpg-factbar" },
      h("span", { class: "fxd-help" }, `${facts.length} facts`),
      h("span", { class: "fxd-spacer" }),
      h("button", { type: "button", "aria-pressed": String(this.factScope === "entry"), on: { click: () => ((this.factScope = "entry"), this.showOutput()) } }, `of ${this.active}`),
      h("button", { type: "button", "aria-pressed": String(this.factScope === "all"), on: { click: () => ((this.factScope = "all"), this.showOutput()) } }, "of every entry"),
    );
    const rows: HTMLElement[] = [];
    for (const [rel, fs] of byRel) {
      rows.push(
        h(
          "details",
          { class: "fxpg-rel", open: true },
          h("summary", null, h("code", null, rel), h("span", { class: "fxd-help" }, ` ${fs.length}`)),
          h(
            "ul",
            null,
            fs.map((f) =>
              h(
                "li",
                { class: this.prevFacts.size && !this.prevFacts.has(f.text) ? "fxpg-newfact" : "" },
                h("code", null, f.text),
              ),
            ),
          ),
        ),
      );
    }
    fill(this.preview, 
      scope,
      h(
        "p",
        { class: "fxd-help fxpg-factnote" },
        "Facts are what the compiler knows about each entry. Queries (",
        h("code", null, "helia.query"),
        ") and backlinks read them. New facts are highlighted.",
      ),
      ...rows,
    );
  }

  private showProblems(out: HeliaOutput) {
    if (!out.diagnostics.length) {
      fill(this.preview, h("div", { class: "fxd-okbox" }, "No problems."));
      return;
    }
    fill(this.preview, 
      h(
        "ul",
        { class: "fxpg-problems" },
        out.diagnostics.map((d) =>
          h(
            "li",
            { class: `fxpg-prob-${d.severity}` },
            h(
              "button",
              {
                type: "button",
                class: "fxpg-problink",
                on: {
                  click: () => {
                    if (d.entry && d.entry in this.entries) {
                      this.select(d.entry);
                      if (d.from !== null) this.editor.reveal(d.from);
                    }
                  },
                },
              },
              `${d.entry ?? ""}${d.line ? `:${d.line}:${(d.col ?? 0) + 1}` : ""}`,
            ),
            " ",
            h("code", { class: "fxpg-code-tag" }, d.code),
            " ",
            d.message,
            ...d.notes.map((n) => h("div", { class: "fxd-help" }, n)),
          ),
        ),
      ),
    );
  }

  // --------------------------------------------------------- persistence

  private save() {
    if (this.storageKey) store.set(this.storageKey, JSON.stringify(this.entries));
  }

  private load(): Entries | null {
    if (!this.storageKey) return null;
    try {
      const v = JSON.parse(store.get(this.storageKey) ?? "null");
      if (v && typeof v === "object" && Object.keys(v).length && Object.values(v).every((x) => typeof x === "string")) return v;
    } catch {
      /* ignore */
    }
    return null;
  }

  private share() {
    const b64 = btoa(unescape(encodeURIComponent(JSON.stringify(this.entries)))).replace(/\+/g, "-").replace(/\//g, "_");
    const url = location.href.split("#")[0] + "#fxpg=" + b64;
    const done = () => (this.status.textContent = "link copied");
    try {
      navigator.clipboard.writeText(url).then(done, () => (location.hash = "fxpg=" + b64));
    } catch {
      location.hash = "fxpg=" + b64;
    }
  }

  private fromHash(): Entries | null {
    const m = location.hash.match(/fxpg=([A-Za-z0-9_\-+/=%]+)/);
    if (!m) return null;
    try {
      const json = decodeURIComponent(escape(atob(decodeURIComponent(m[1]).replace(/-/g, "+").replace(/_/g, "/"))));
      const v = JSON.parse(json);
      if (v && typeof v === "object" && Object.values(v).every((x) => typeof x === "string")) return v;
    } catch {
      /* ignore */
    }
    return null;
  }
}

const PG_CSS = `
.fxpg-shell { overflow: hidden; }
.fxpg-load { display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 0.4em; min-height: 10em; padding: 1em; text-align: center; }
.fxd .fxpg-loadbtn { font-size: 1em; padding: 0.55em 1.2em; min-height: 44px; }
.fxpg-main { display: grid; grid-template-columns: minmax(0, 1fr) minmax(0, 1fr); height: var(--fxpg-h, 30em); }
.fxpg-pane { display: flex; flex-direction: column; min-height: 0; min-width: 0; }
.fxpg-src { border-right: 1px solid var(--fxd-border); }
@media (max-width: 52em) {
  .fxpg-main { grid-template-columns: minmax(0, 1fr); height: auto; }
  .fxpg-src { border-right: 0; border-bottom: 1px solid var(--fxd-border); height: var(--fxpg-h, 30em); }
  .fxpg-view { height: var(--fxpg-h, 30em); }
}
.fxpg-tabbar { padding: 0.3em 0.4em 0; border-bottom: 1px solid var(--fxd-border); gap: 0; }
.fxpg-tabs { display: flex; flex-wrap: wrap; gap: 0.15em; align-items: flex-end; }
.fxd .fxpg-tab { border-radius: var(--fxd-radius) var(--fxd-radius) 0 0; border-bottom: 0; font-family: var(--fxd-mono);
  font-size: 0.82em; padding: 0.3em 0.8em; background: transparent; margin-bottom: -1px; }
.fxd .fxpg-tab[aria-selected="true"] { background: var(--fxd-code); border-color: var(--fxd-border); font-weight: 700; }
.fxd .fxpg-tab[aria-selected="false"] { border-color: transparent; color: var(--fxd-muted); }
.fxd .fxpg-add, .fxd .fxpg-del { border-color: transparent; color: var(--fxd-muted); }
.fxpg-tab-err { display: inline-block; margin-left: 0.4em; min-width: 1.4em; padding: 0 0.3em; border-radius: 999px;
  background: var(--fxd-err); color: var(--fxd-bg); font-size: 0.8em; text-align: center; font-family: inherit; }
.fxpg-viewbar { gap: 0.25em; }
.fxpg-status { font-size: 0.8em; color: var(--fxd-muted); font-variant-numeric: tabular-nums; }
.fxpg-out { flex: 1; overflow: auto; padding: 0.4em 1em 1em; min-height: 0; }
.fxpg-out:focus-visible { outline: 2px solid var(--fxd-accent); outline-offset: -2px; }
.fxpg-page .helia-page { display: block; }
.fxpg-page .helia-rail { position: static; max-height: none; margin-top: 1.5em; border-top: 1px solid var(--fxd-border);
  padding-top: 0.8em; font-size: 0.9em; }
.fxpg-page h1:first-child, .fxpg-page .helia-header h2 { margin-top: 0.3em; }
.fxpg-htmlsrc { font: 12px/1.5 var(--fxd-mono); white-space: pre-wrap; word-break: break-word; margin: 0; }
.fxpg-rel { margin: 0.3em 0; }
.fxpg-rel summary { cursor: pointer; }
.fxpg-rel ul { margin: 0.2em 0 0.6em; padding-left: 1.2em; }
.fxpg-rel li { font-size: 0.85em; list-style: none; padding: 0.05em 0.3em; border-radius: 4px; }
.fxpg-newfact { background: var(--fxd-mark); color: #1d1d1d; animation: fxpg-flash 1.5s ease-out; }
@keyframes fxpg-flash { from { background: var(--fxd-accent); color: var(--fxd-bg); } }
.fxpg-factbar { padding-left: 0; padding-right: 0; }
.fxpg-factnote { margin: 0.4em 0; }
.fxpg-problems { list-style: none; padding: 0; margin: 0.4em 0; }
.fxpg-problems li { padding: 0.4em 0.5em; border-left: 3px solid var(--fxd-border); margin-bottom: 0.4em; font-size: 0.9em; }
.fxpg-prob-error { border-color: var(--fxd-err) !important; background: var(--fxd-errbg); }
.fxpg-prob-warning { border-color: #e0a100 !important; }
.fxd .fxpg-problink { font-family: var(--fxd-mono); font-size: 0.85em; padding: 0 0.5em; }
.fxpg-code-tag { font-weight: 700; }
.fxpg-lesson { margin-bottom: 0.8em; }
.fxpg-lessonbody { display: grid; grid-template-columns: minmax(0, 3fr) minmax(14em, 2fr); gap: 1.2em; padding: 0.4em 1em 0.9em; }
@media (max-width: 52em) { .fxpg-lessonbody { grid-template-columns: minmax(0, 1fr); } }
.fxpg-lessontitle { margin: 0.3em 0 0.2em; font-size: 1.15em; }
.fxpg-intro p { margin: 0.45em 0; }
.fxpg-goals { padding-top: 0.6em; }
.fxpg-checks { list-style: none; padding: 0; margin: 0.4em 0 0.8em; }
.fxpg-checks li { padding: 0.2em 0; display: flex; gap: 0.5em; align-items: baseline; }
.fxpg-mark { display: inline-flex; width: 1.3em; height: 1.3em; flex: none; align-items: center; justify-content: center;
  border-radius: 999px; border: 1.5px solid var(--fxd-border); font-size: 0.8em; font-weight: 700; transition: all 0.25s; }
.fxpg-ok .fxpg-mark { background: var(--fxd-ok); border-color: var(--fxd-ok); color: #fff; }
.fxpg-ok { color: var(--fxd-ok); }
.fxpg-alldone { font-weight: 700; color: var(--fxd-ok); padding-top: 0.4em !important; }
.fxpg-lessonbtns { display: flex; gap: 0.4em; flex-wrap: wrap; }
.fxpg-help { margin-top: 0.4em; }
.fxpg-visually-hidden { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0); white-space: nowrap; }
`;
