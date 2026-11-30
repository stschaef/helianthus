// A small code editor: a textarea over a highlighted <pre>, a line-number
// gutter, and a squiggle layer for diagnostics (hover or put the caret on
// one to read it). No wrapping, so coordinates map to (line, column) with
// the monospace metrics.
//
// Keys: Tab / Shift+Tab indent or outdent (Esc, then Tab, leaves the
// editor), Enter keeps the indentation, Ctrl+/ toggles `//` comments,
// Ctrl+Enter or Ctrl+S compiles at once.

import { esc, h } from "../common/dom";

export interface EditorDiag {
  from: number; // UTF-16 offsets
  to: number;
  severity: "error" | "warning" | "info";
  message: string;
  code: string;
  line: number;
}

export interface EditorOpts {
  value: string;
  highlight: (src: string) => string;
  onChange: (v: string) => void;
  onRun: () => void;
  label: string;
}

export class Editor {
  root: HTMLElement;
  ta: HTMLTextAreaElement;
  private hl: HTMLElement;
  private sq: HTMLElement;
  private gutter: HTMLElement;
  private layers: HTMLElement;
  private tip: HTMLElement;
  private status: HTMLElement;
  private diags: EditorDiag[] = [];
  private escaped = false;
  private lineH = 20;
  private charW = 8;

  constructor(private opts: EditorOpts) {
    this.ta = h("textarea", {
      class: "fxpg-ta",
      spellcheck: "false",
      autocapitalize: "off",
      autocomplete: "off",
      wrap: "off",
      "aria-label": opts.label,
      "aria-describedby": "",
    });
    this.ta.value = opts.value;
    this.hl = h("pre", { class: "fxpg-hl", "aria-hidden": "true" });
    this.sq = h("pre", { class: "fxpg-sq", "aria-hidden": "true" });
    this.gutter = h("div", { class: "fxpg-gutter", "aria-hidden": "true" });
    this.layers = h("div", { class: "fxpg-layers" }, this.hl, this.sq, this.ta);
    this.tip = h("div", { class: "fxpg-tip", role: "tooltip", hidden: true });
    this.status = h("div", { class: "fxpg-caret", "aria-live": "polite" });
    this.root = h(
      "div",
      { class: "fxpg-editor" },
      h("div", { class: "fxpg-code" }, h("div", { class: "fxpg-gutter-wrap" }, this.gutter), this.layers, this.tip),
      this.status,
    );
    this.ta.addEventListener("input", () => {
      this.refresh();
      this.opts.onChange(this.ta.value);
    });
    this.ta.addEventListener("scroll", () => this.sync());
    this.ta.addEventListener("keydown", (e) => this.key(e));
    this.ta.addEventListener("keyup", () => this.caretInfo());
    this.ta.addEventListener("click", () => this.caretInfo());
    this.ta.addEventListener("mousemove", (e) => this.hover(e));
    this.ta.addEventListener("mouseleave", () => (this.tip.hidden = true));
    this.refresh();
  }

  get value() {
    return this.ta.value;
  }

  set value(v: string) {
    this.ta.value = v;
    this.ta.scrollTop = 0;
    this.ta.scrollLeft = 0;
    this.refresh();
  }

  /** Re-measure the font (call once mounted). */
  measure() {
    const probe = h("span", { class: "fxpg-probe" }, "x".repeat(100));
    this.layers.appendChild(probe);
    const r = probe.getBoundingClientRect();
    if (r.width > 0) this.charW = r.width / 100;
    if (r.height > 0) this.lineH = r.height;
    probe.remove();
  }

  focus() {
    this.ta.focus();
  }

  setDiagnostics(d: EditorDiag[]) {
    this.diags = d;
    this.paintSquiggles();
    this.paintGutter();
    this.caretInfo();
  }

  /** Move the caret to a UTF-16 offset and scroll it into view. */
  reveal(offset: number) {
    this.ta.focus();
    this.ta.setSelectionRange(offset, offset);
    const line = this.ta.value.slice(0, offset).split("\n").length - 1;
    const top = line * this.lineH;
    if (top < this.ta.scrollTop || top > this.ta.scrollTop + this.ta.clientHeight - 2 * this.lineH)
      this.ta.scrollTop = Math.max(0, top - this.ta.clientHeight / 3);
    this.caretInfo();
  }

  private refresh() {
    const v = this.ta.value;
    let html: string;
    try {
      html = this.opts.highlight(v);
    } catch {
      html = esc(v);
    }
    this.hl.innerHTML = html + "\n\n";
    this.paintSquiggles();
    this.paintGutter();
    this.sync();
  }

  private paintSquiggles() {
    const v = this.ta.value;
    const ranges = this.diags
      .map((d) => {
        let from = Math.max(0, Math.min(d.from, v.length));
        let to = Math.max(from, Math.min(d.to, v.length));
        if (to === from) {
          // Empty span: underline the next character (or the previous one at a line end).
          if (from < v.length && v[from] !== "\n") to = from + 1;
          else if (from > 0) from -= 1;
        }
        return { from, to, d };
      })
      .sort((a, b) => a.from - b.from);
    let out = "";
    let pos = 0;
    for (const r of ranges) {
      if (r.from < pos) continue; // overlapping: keep the first
      out += esc(v.slice(pos, r.from));
      out += `<span class="fxpg-sq-${r.d.severity}">${esc(v.slice(r.from, r.to))}</span>`;
      pos = r.to;
    }
    out += esc(v.slice(pos));
    this.sq.innerHTML = out + "\n\n";
  }

  private paintGutter() {
    const n = this.ta.value.split("\n").length;
    const bad = new Map<number, EditorDiag>();
    for (const d of this.diags) if (!bad.has(d.line) || d.severity === "error") bad.set(d.line, d);
    const lines: string[] = [];
    for (let i = 1; i <= n; i++) {
      const d = bad.get(i);
      lines.push(d ? `<div class="fxpg-ln fxpg-ln-${d.severity}" title="${esc(d.message)}">${i}</div>` : `<div class="fxpg-ln">${i}</div>`);
    }
    this.gutter.innerHTML = lines.join("") + '<div class="fxpg-ln">&nbsp;</div>';
  }

  private sync() {
    const t = `translate(${-this.ta.scrollLeft}px, ${-this.ta.scrollTop}px)`;
    this.hl.style.transform = t;
    this.sq.style.transform = t;
    this.gutter.style.transform = `translateY(${-this.ta.scrollTop}px)`;
  }

  private offsetAt(e: MouseEvent): number | null {
    const r = this.ta.getBoundingClientRect();
    const cs = getComputedStyle(this.ta);
    const x = e.clientX - r.left - parseFloat(cs.paddingLeft) + this.ta.scrollLeft;
    const y = e.clientY - r.top - parseFloat(cs.paddingTop) + this.ta.scrollTop;
    if (x < 0 || y < 0) return null;
    const line = Math.floor(y / this.lineH);
    const col = Math.floor(x / this.charW);
    const lines = this.ta.value.split("\n");
    if (line >= lines.length || col > lines[line].length) return null;
    let off = 0;
    for (let i = 0; i < line; i++) off += lines[i].length + 1;
    return off + col;
  }

  private diagAt(off: number): EditorDiag | undefined {
    return this.diags.find((d) => off >= d.from && off <= Math.max(d.to, d.from + 1) - (d.to > d.from ? 1 : 0));
  }

  private hover(e: MouseEvent) {
    const off = this.offsetAt(e);
    const d = off === null ? undefined : this.diagAt(off);
    if (!d) {
      this.tip.hidden = true;
      return;
    }
    this.tip.innerHTML = `<span class="fxpg-tip-code">${esc(d.code)}</span> ${esc(d.message)}`;
    this.tip.className = `fxpg-tip fxpg-tip-${d.severity}`;
    const host = this.root.getBoundingClientRect();
    this.tip.style.left = `${Math.min(e.clientX - host.left + 12, host.width - 260)}px`;
    this.tip.style.top = `${e.clientY - host.top + 18}px`;
    this.tip.hidden = false;
  }

  private caretInfo() {
    const off = this.ta.selectionStart;
    const before = this.ta.value.slice(0, off);
    const line = before.split("\n").length;
    const col = off - before.lastIndexOf("\n");
    const d = this.diagAt(off);
    this.status.innerHTML =
      `<span class="fxpg-pos">Ln ${line}, Col ${col}</span>` +
      (d ? ` <span class="fxpg-caret-${d.severity}">${esc(d.code)}: ${esc(d.message)}</span>` : "");
  }

  private insert(text: string, selStart = this.ta.selectionStart, selEnd = this.ta.selectionEnd) {
    this.ta.setSelectionRange(selStart, selEnd);
    // execCommand keeps the browser's undo history; fall back to setRangeText.
    const ok = typeof document.execCommand === "function" && document.execCommand("insertText", false, text);
    if (!ok) {
      this.ta.setRangeText(text, selStart, selEnd, "end");
      this.ta.dispatchEvent(new Event("input"));
    }
  }

  private key(e: KeyboardEvent) {
    const ta = this.ta;
    const mod = e.ctrlKey || e.metaKey;
    if (e.key === "Escape") {
      this.escaped = true;
      return;
    }
    if (e.key === "Tab" && !this.escaped && !mod) {
      e.preventDefault();
      const v = ta.value;
      const s = ta.selectionStart;
      const en = ta.selectionEnd;
      const ls = v.lastIndexOf("\n", s - 1) + 1;
      if (s === en && !e.shiftKey) {
        this.insert("  ");
        return;
      }
      const le = v.indexOf("\n", en - (en > s && v[en - 1] === "\n" ? 1 : 0));
      const end = le < 0 ? v.length : le;
      const block = v.slice(ls, end);
      const next = e.shiftKey ? block.replace(/^ {1,2}/gm, "") : block.replace(/^/gm, "  ");
      this.insert(next, ls, end);
      ta.setSelectionRange(ls, ls + next.length);
      return;
    }
    this.escaped = false;
    if (e.key === "Enter" && mod) {
      e.preventDefault();
      this.opts.onRun();
      return;
    }
    if ((e.key === "s" || e.key === "S") && mod) {
      e.preventDefault();
      this.opts.onRun();
      return;
    }
    if (e.key === "Enter" && !e.shiftKey && !e.altKey) {
      const v = ta.value;
      const s = ta.selectionStart;
      const ls = v.lastIndexOf("\n", s - 1) + 1;
      const indent = v.slice(ls, s).match(/^[ \t]*/)![0];
      const opener = /[\[({]\s*$/.test(v.slice(ls, s));
      if (indent || opener) {
        e.preventDefault();
        this.insert("\n" + indent + (opener ? "  " : ""));
      }
      return;
    }
    if (e.key === "/" && mod) {
      e.preventDefault();
      const v = ta.value;
      const s = ta.selectionStart;
      const en = ta.selectionEnd;
      const ls = v.lastIndexOf("\n", s - 1) + 1;
      const le = v.indexOf("\n", en);
      const end = le < 0 ? v.length : le;
      const block = v.slice(ls, end);
      const lines = block.split("\n");
      const all = lines.every((l) => /^\s*\/\//.test(l) || !l.trim());
      const next = lines.map((l) => (all ? l.replace(/^(\s*)\/\/ ?/, "$1") : l.trim() ? "// " + l : l)).join("\n");
      this.insert(next, ls, end);
      ta.setSelectionRange(ls, ls + next.length);
    }
  }
}

export const EDITOR_CSS = `
.fxpg-editor { display: flex; flex-direction: column; min-height: 0; flex: 1; }
.fxpg-code { position: relative; display: flex; flex: 1; min-height: 16em; overflow: hidden;
  background: var(--fxd-code); border-radius: 0 0 0 var(--fxd-radius); }
.fxpg-gutter-wrap { flex: none; width: 3.2em; overflow: hidden; border-right: 1px solid var(--fxd-border);
  background: color-mix(in srgb, var(--fxd-code) 70%, var(--fxd-bg)); }
.fxpg-gutter { padding: 10px 0; }
.fxpg-ln { font: 13px/20px var(--fxd-mono); text-align: right; padding-right: 0.6em; color: var(--fxd-muted); opacity: 0.8;
  font-variant-numeric: tabular-nums; }
.fxpg-ln-error { color: var(--fxd-err); opacity: 1; font-weight: 700; box-shadow: inset 3px 0 0 var(--fxd-err); }
.fxpg-ln-warning { color: #b26a00; opacity: 1; box-shadow: inset 3px 0 0 #e0a100; }
.fxpg-layers { position: relative; flex: 1; min-width: 0; overflow: hidden; }
.fxpg-hl, .fxpg-sq, .fxpg-ta, .fxpg-probe { font: 13px/20px var(--fxd-mono); tab-size: 2; letter-spacing: 0;
  font-variant-ligatures: none; white-space: pre; }
.fxpg-hl, .fxpg-sq { position: absolute; inset: 0 auto auto 0; margin: 0; padding: 10px 12px; pointer-events: none;
  background: none; border: 0; min-width: 100%; }
.fxpg-sq { color: transparent; }
.fxpg-sq-error { text-decoration: underline wavy var(--fxd-err); text-decoration-skip-ink: none;
  text-underline-offset: 3px; background: color-mix(in srgb, var(--fxd-err) 10%, transparent); }
.fxpg-sq-warning { text-decoration: underline wavy #e0a100; text-decoration-skip-ink: none; text-underline-offset: 3px; }
.fxpg-sq-info { text-decoration: underline dotted var(--fxd-muted); }
.fxpg-ta { position: absolute; inset: 0; width: 100%; height: 100%; margin: 0; padding: 10px 12px; border: 0;
  resize: none; background: transparent; color: transparent; caret-color: var(--fxd-fg); overflow: auto; outline: none; }
.fxpg-ta::selection { background: color-mix(in srgb, var(--fxd-accent) 30%, transparent); color: transparent; }
.fxpg-ta:focus-visible { outline: none; box-shadow: inset 0 0 0 2px var(--fxd-accent); }
.fxpg-probe { position: absolute; visibility: hidden; }
.fxpg-hl .hl-source { color: var(--fxd-fg); }
.fxpg-tip { position: absolute; z-index: 5; max-width: 28em; padding: 0.4em 0.6em; border-radius: var(--fxd-radius);
  background: var(--fxd-fg); color: var(--fxd-bg); font-size: 0.85em; box-shadow: 0 4px 16px rgb(0 0 0 / 0.2); pointer-events: none; }
.fxpg-tip-code { font-family: var(--fxd-mono); font-weight: 700; }
.fxpg-caret { font-size: 0.8em; padding: 0.25em 0.6em; border-top: 1px solid var(--fxd-border); color: var(--fxd-muted);
  min-height: 1.9em; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.fxpg-caret-error { color: var(--fxd-err); font-weight: 600; }
.fxpg-caret-warning { color: #b26a00; }
.fxpg-pos { font-variant-numeric: tabular-nums; }
`;
