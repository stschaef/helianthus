// helia slide runtime: presents decks written with @base/slides.
//
// Widget contract (crates/helia-widgets/README.md): default export
// `mount(element, props, slot)`. The slot holds reveal.js markup rendered by
// helia: `.reveal > .slides > section` (a section with nested sections is a
// vertical stack), `.fragment` elements, `aside.notes`. This runtime needs
// nothing else: keyboard and touch navigation, fragments, overview,
// speaker view (a second window), URL hash per slide (`#/h/v/f`, as
// reveal.js), fullscreen, progress, slide numbers, print-to-PDF CSS. With
// `engine: "reveal"` it loads reveal.js from cdnjs at view time instead.
//
// Fragments get the class `visible` (and `current-fragment`) like reveal.js,
// and `fragmentshown` / `fragmenthidden` / `slidechanged` events are
// dispatched on the `.reveal` element, so scenes bound to fragments (see
// base/assets/scene/scene.ts) follow either engine.

/* eslint-disable @typescript-eslint/no-explicit-any */

export interface DeckProps {
  mode?: "page" | "inline";
  engine?: "helia" | "reveal";
  theme?: string;
  transition?: string;
  aspect?: number;
  controls?: boolean;
  progress?: boolean;
  "slide-number"?: boolean;
  /** Vim keys (default on): h / l step back / forward, j / k move a slide, gg / G first / last. */
  vim?: boolean;
}

export interface Position {
  h: number;
  v: number;
  f: number;
}

const REVEAL_VERSION = "5.1.0";
const CDN = "https://cdnjs.cloudflare.com/ajax/libs/reveal.js/" + REVEAL_VERSION + "/";

const CSS = `
.helia-deck{position:relative;background:var(--helia-deck-bg,var(--helia-bg,#fff));color:var(--helia-deck-fg,var(--helia-fg,#1a1a1a));font-family:var(--helia-font-body,system-ui,sans-serif);overflow:hidden;outline:none}
.helia-deck.helia-deck-page{position:fixed;inset:0;z-index:50}
.helia-deck.helia-deck-inline{width:100%;border:1px solid var(--helia-border,#ddd);border-radius:var(--helia-radius,5px);margin:1em 0}
.helia-deck{touch-action:pan-y pinch-zoom;-webkit-tap-highlight-color:transparent}
.helia-deck.helia-deck-full{position:fixed;inset:0;z-index:2147483000;width:auto;margin:0;border:none;border-radius:0;aspect-ratio:auto!important;overscroll-behavior:contain}
.helia-deck.helia-deck-narrow section.helia-slide{padding:32px 36px;overflow-y:auto;-webkit-overflow-scrolling:touch}
.helia-deck section.helia-slide.helia-slide-tall{justify-content:flex-start}
.helia-deck.helia-deck-narrow .helia-columns{grid-template-columns:1fr!important}
.helia-deck .reveal{position:absolute;inset:0}
.helia-deck .slides{position:absolute;left:50%;top:50%;transform-origin:50% 50%}
.helia-deck section.helia-slide{position:absolute;inset:0;box-sizing:border-box;padding:48px 64px;display:flex;flex-direction:column;justify-content:center;font-size:32px;line-height:1.35;visibility:hidden;opacity:0;transition:transform .45s ease,opacity .45s ease,visibility 0s linear .45s;overflow:hidden}
.helia-deck section.helia-slide.stack{padding:0;display:block}
.helia-deck section.helia-slide.present{visibility:visible;opacity:1;transform:none;transition:transform .45s ease,opacity .45s ease,visibility 0s}
.helia-deck.helia-tr-slide section.helia-slide.past{transform:translateX(-12%)}
.helia-deck.helia-tr-slide section.helia-slide.future{transform:translateX(12%)}
.helia-deck.helia-tr-slide section.stack>section.helia-slide.past{transform:translateY(-12%)}
.helia-deck.helia-tr-slide section.stack>section.helia-slide.future{transform:translateY(12%)}
.helia-deck.helia-tr-zoom section.helia-slide.past,.helia-deck.helia-tr-zoom section.helia-slide.future{transform:scale(.8)}
.helia-deck.helia-tr-none section.helia-slide{transition:none}
.helia-deck section.helia-slide h2{font-size:1.5em;margin:0 0 .5em;line-height:1.15}
.helia-deck section.helia-slide h3{font-size:1.2em;margin:.4em 0}
.helia-deck section.title-slide{text-align:center;align-items:center}
.helia-deck section.title-slide h2{font-size:2em}
.helia-deck .helia-subtitle{font-size:1.1em;color:var(--helia-muted,#5c5c5c);margin-bottom:1em}
.helia-deck .helia-authors,.helia-deck .helia-date{font-size:.8em;color:var(--helia-muted,#5c5c5c)}
.helia-deck aside.notes{display:none}
.helia-deck .fragment{opacity:0;visibility:hidden;transition:all .3s ease}
.helia-deck .fragment.visible{opacity:1;visibility:inherit}
.helia-deck .fragment.fade-up{transform:translateY(20%)}
.helia-deck .fragment.fade-down{transform:translateY(-20%)}
.helia-deck .fragment.fade-left{transform:translateX(20%)}
.helia-deck .fragment.fade-right{transform:translateX(-20%)}
.helia-deck .fragment.grow{opacity:1;visibility:inherit}
.helia-deck .fragment.grow.visible{transform:scale(1.2)}
.helia-deck .fragment.shrink{opacity:1;visibility:inherit}
.helia-deck .fragment.shrink.visible{transform:scale(.8)}
.helia-deck .fragment.fade-out{opacity:1;visibility:inherit}
.helia-deck .fragment.fade-out.visible{opacity:0;visibility:hidden}
.helia-deck .fragment.semi-fade-out{opacity:1;visibility:inherit}
.helia-deck .fragment.semi-fade-out.visible{opacity:.5}
.helia-deck .fragment.strike{opacity:1;visibility:inherit}
.helia-deck .fragment.strike.visible{text-decoration:line-through}
.helia-deck .fragment.highlight-red,.helia-deck .fragment.highlight-blue,.helia-deck .fragment.highlight-green{opacity:1;visibility:inherit}
.helia-deck .fragment.highlight-red.visible{color:#d1453b}
.helia-deck .fragment.highlight-blue.visible{color:#2f6fdb}
.helia-deck .fragment.highlight-green.visible{color:#3a9a4b}
.helia-deck .fragment.visible[class*=fade-]:not(.fade-out){transform:none}
.helia-deck .helia-scene-step{display:none}
.helia-deck .helia-columns{display:grid;grid-template-columns:repeat(var(--helia-cols,2),1fr);gap:1.2em;align-items:start}
.helia-deck details.helia-code>summary{display:none}
.helia-deck .helia-scene-player{margin:.2em auto}
.helia-deck .helia-scene-player .helia-scene-svg{max-height:60vh}
.helia-deck-progress{position:absolute;left:0;bottom:0;height:4px;background:var(--helia-accent,#1f5f8b);transition:width .3s ease;z-index:3}
.helia-deck-number{position:absolute;right:12px;bottom:10px;font-size:13px;color:var(--helia-muted,#5c5c5c);z-index:3}
.helia-deck-nav{position:absolute;right:10px;bottom:28px;display:flex;gap:4px;z-index:3}
.helia-deck-nav button{font:inherit;font-size:14px;width:30px;height:30px;border:1px solid var(--helia-border,#ccc);border-radius:50%;background:var(--helia-bg,#fff);color:var(--helia-fg,#1a1a1a);cursor:pointer;opacity:.75}
.helia-deck-nav button:hover,.helia-deck-nav button:focus-visible{opacity:1}
.helia-deck-nav button:disabled{opacity:.25;cursor:default}
@media (pointer:coarse){.helia-deck-nav{bottom:24px;gap:8px}.helia-deck-nav button{width:44px;height:44px;font-size:20px}}
.helia-deck.helia-overview section.helia-slide{visibility:visible;opacity:1;cursor:pointer;border:2px solid var(--helia-border,#ddd);transition:none}
.helia-deck.helia-overview section.helia-slide.present{border-color:var(--helia-accent,#1f5f8b)}
.helia-deck.helia-overview .fragment{opacity:1;visibility:inherit}
.helia-deck.helia-blackout .reveal{visibility:hidden}
.helia-deck.helia-theme-dark{--helia-deck-bg:#16181c;--helia-deck-fg:#e3e3e3}
.helia-deck.helia-theme-light{--helia-deck-bg:#fff;--helia-deck-fg:#1a1a1a}
@media print{
  @page{size:landscape;margin:0}
  .helia-deck,.helia-deck.helia-deck-page{position:static!important;overflow:visible;height:auto!important;border:none}
  .helia-deck .reveal,.helia-deck .slides{position:static!important;transform:none!important;width:auto!important;height:auto!important}
  .helia-deck section.helia-slide{position:relative!important;visibility:visible!important;opacity:1!important;transform:none!important;page-break-after:always;break-after:page;height:100vh;width:100vw}
  .helia-deck section.helia-slide.stack{height:auto;width:auto;page-break-after:auto;break-after:auto}
  .helia-deck .fragment{opacity:1!important;visibility:visible!important;transform:none!important}
  .helia-deck-progress,.helia-deck-number,.helia-deck-nav{display:none!important}
}
.helia-deck.helia-print{position:static;overflow:visible;height:auto!important}
.helia-deck.helia-print .reveal,.helia-deck.helia-print .slides{position:static;transform:none!important;width:auto!important;height:auto!important}
.helia-deck.helia-print section.helia-slide{position:relative;visibility:visible;opacity:1;transform:none;border-bottom:1px dashed var(--helia-border,#ccc)}
.helia-deck.helia-print .fragment{opacity:1;visibility:visible}
.helia-deck-help{position:absolute;inset:10% 20%;z-index:5;background:var(--helia-bg,#fff);border:1px solid var(--helia-border,#ccc);border-radius:8px;padding:1em 1.5em;font-size:15px;overflow:auto}
`;

// Into the document head, and into the shadow root holding `el` when there
// is one (an embedding page): document styles do not cross a shadow boundary.
// Custom properties declared on :root still inherit into the shadow tree.
function injectCss(doc: any, el?: any) {
  if (doc.head && !doc.getElementById("helia-slides-css")) {
    const s = doc.createElement("style");
    s.id = "helia-slides-css";
    s.textContent = CSS;
    doc.head.appendChild(s);
  }
  const root = el && typeof el.getRootNode === "function" ? el.getRootNode() : null;
  if (root && root !== doc && root.host && root.querySelector && !root.querySelector('style[data-helia-style="helia-slides-css"]')) {
    const s = doc.createElement("style");
    s.setAttribute("data-helia-style", "helia-slides-css");
    s.textContent = CSS;
    root.appendChild(s);
  }
}

function directSections(el: any): any[] {
  return Array.from(el.children || []).filter((c: any) => c.tagName && c.tagName.toLowerCase() === "section");
}

/**
 * Only `.slides > section` (a slide or a vertical stack) and the sections of
 * a stack are slides. helia renders other content as `<section>` too (a
 * transclusion is `section.helia-transclusion`); inside a slide such a
 * section would read, for this runtime and for reveal.js, as a vertical
 * sub-slide, and its fragments would be skipped. Turn those into `<div>`s,
 * keeping their attributes and children. A top-level section is a stack
 * when helia marked it (`stack`) or when its element children are all
 * sections (plain reveal.js markup).
 */
export function flattenInnerSections(slidesEl: any) {
  const doc = slidesEl.ownerDocument;
  const isStack = (s: any) => {
    if (s.classList.contains("stack")) return true;
    const kids = Array.from(s.children || []) as any[];
    return kids.length > 0 && kids.every((c: any) => c.tagName && c.tagName.toLowerCase() === "section");
  };
  const flatten = (root: any) => {
    for (const inner of Array.from(root.querySelectorAll("section")) as any[]) {
      const div = doc.createElement("div");
      for (const name of inner.getAttributeNames()) div.setAttribute(name, inner.getAttribute(name));
      while (inner.firstChild) div.appendChild(inner.firstChild);
      inner.parentNode.replaceChild(div, inner);
    }
  };
  for (const top of directSections(slidesEl)) {
    if (isStack(top)) for (const sub of directSections(top)) flatten(sub);
    else flatten(top);
  }
}

/** Fragments of a slide, in document order, excluding nested slides. */
export function fragmentsOf(section: any): any[] {
  const all: any[] = Array.from(section.querySelectorAll ? section.querySelectorAll(".fragment") : []);
  return all.filter((f: any) => {
    let p = f.parentElement;
    while (p && p !== section) {
      if (p.tagName && p.tagName.toLowerCase() === "section") return false;
      p = p.parentElement;
    }
    return true;
  });
}

/** Parse a reveal.js-style hash `#/h/v/f` (1-based h/v numbers are also accepted as `#3`). */
export function parseHash(hash: string): Position | null {
  const m = /^#\/(\d+)(?:\/(\d+))?(?:\/(\d+))?/.exec(hash || "");
  if (!m) return null;
  return { h: Number(m[1]), v: Number(m[2] || 0), f: m[3] !== undefined ? Number(m[3]) : -1 };
}

export function formatHash(p: Position): string {
  let s = "#/" + p.h;
  if (p.v > 0 || p.f >= 0) s += "/" + p.v;
  if (p.f >= 0) s += "/" + p.f;
  return s;
}

/**
 * Deck navigation state, independent of presentation (tested under node).
 * `stacks[h]` lists the slides of horizontal position h (one unless
 * vertical); fragment index `f` is the number of fragments shown minus one
 * (-1: none).
 */
export class Deck {
  root: any;
  stacks: any[][];
  pos: Position = { h: 0, v: 0, f: -1 };
  listeners: ((ev: string, detail: any) => void)[] = [];

  constructor(slidesEl: any) {
    this.root = slidesEl;
    this.stacks = directSections(slidesEl).map((s) => {
      const inner = directSections(s);
      return inner.length ? inner : [s];
    });
  }

  get slide(): any {
    return (this.stacks[this.pos.h] || [])[this.pos.v];
  }
  get fragments(): any[] {
    return this.slide ? fragmentsOf(this.slide) : [];
  }
  get total(): number {
    return this.stacks.reduce((n, s) => n + s.length, 0);
  }
  /** Linear index of the current slide. */
  get index(): number {
    let n = 0;
    for (let h = 0; h < this.pos.h; h++) n += this.stacks[h].length;
    return n + this.pos.v;
  }

  emit(ev: string, detail: any) {
    for (const l of this.listeners) l(ev, detail);
  }

  /** Go to a position; fragments of the target slide shown up to `f`. */
  go(h: number, v = 0, f = -1) {
    h = Math.max(0, Math.min(this.stacks.length - 1, h));
    v = Math.max(0, Math.min((this.stacks[h] || [null]).length - 1, v));
    const changed = h !== this.pos.h || v !== this.pos.v;
    const prevSlide = this.slide;
    this.pos = { h, v, f: -1 };
    const frags = this.fragments;
    f = Math.max(-1, Math.min(frags.length - 1, f));
    this.applyClasses();
    this.setFragments(f, true);
    if (changed || !prevSlide) this.emit("slidechanged", { previousSlide: prevSlide, currentSlide: this.slide, indexh: h, indexv: v });
  }

  setFragments(f: number, silent = false) {
    const frags = this.fragments;
    frags.forEach((el: any, i: number) => {
      const was = el.classList.contains("visible");
      const now = i <= f;
      if (now) el.classList.add("visible");
      else el.classList.remove("visible");
      if (i === f) el.classList.add("current-fragment");
      else el.classList.remove("current-fragment");
      if (!silent && was !== now) this.emit(now ? "fragmentshown" : "fragmenthidden", { fragment: el });
    });
    this.pos.f = f;
  }

  applyClasses() {
    this.stacks.forEach((stack, h) => {
      const outer = stack[0].parentElement !== this.root ? stack[0].parentElement : null;
      if (outer) {
        outer.classList.remove("past", "present", "future");
        outer.classList.add(h < this.pos.h ? "past" : h > this.pos.h ? "future" : "present");
      }
      stack.forEach((s: any, v: number) => {
        s.classList.remove("past", "present", "future");
        let c = "future";
        if (h < this.pos.h || (h === this.pos.h && v < this.pos.v)) c = "past";
        else if (h === this.pos.h && v === this.pos.v) c = "present";
        s.classList.add(c);
        s.setAttribute("aria-hidden", c === "present" ? "false" : "true");
        // Slides other than the current one show all fragments when past.
        if (c === "past") for (const fr of fragmentsOf(s)) fr.classList.add("visible");
        if (c === "future") for (const fr of fragmentsOf(s)) fr.classList.remove("visible", "current-fragment");
      });
    });
  }

  /** Next step: a fragment, else the next vertical slide, else the next horizontal one. */
  next() {
    if (this.pos.f < this.fragments.length - 1) {
      this.setFragments(this.pos.f + 1);
      this.emit("fragment", this.pos);
      return true;
    }
    if (this.pos.v < this.stacks[this.pos.h].length - 1) {
      this.go(this.pos.h, this.pos.v + 1, -1);
      return true;
    }
    if (this.pos.h < this.stacks.length - 1) {
      this.go(this.pos.h + 1, 0, -1);
      return true;
    }
    return false;
  }

  prev() {
    if (this.pos.f >= 0) {
      this.setFragments(this.pos.f - 1);
      this.emit("fragment", this.pos);
      return true;
    }
    if (this.pos.v > 0) {
      const v = this.pos.v - 1;
      this.go(this.pos.h, v, fragmentsOf(this.stacks[this.pos.h][v]).length - 1);
      return true;
    }
    if (this.pos.h > 0) {
      const h = this.pos.h - 1;
      const v = this.stacks[h].length - 1;
      this.go(h, v, fragmentsOf(this.stacks[h][v]).length - 1);
      return true;
    }
    return false;
  }

  right() {
    if (this.pos.f < this.fragments.length - 1) return this.next();
    if (this.pos.h < this.stacks.length - 1) {
      this.go(this.pos.h + 1, 0, -1);
      return true;
    }
    return false;
  }
  left() {
    if (this.pos.f >= 0) return this.prev();
    if (this.pos.h > 0) {
      const h = this.pos.h - 1;
      this.go(h, 0, fragmentsOf(this.stacks[h][0]).length - 1);
      return true;
    }
    return false;
  }
  down() {
    if (this.pos.v < this.stacks[this.pos.h].length - 1) {
      this.go(this.pos.h, this.pos.v + 1, -1);
      return true;
    }
    return false;
  }
  up() {
    if (this.pos.v > 0) {
      this.go(this.pos.h, this.pos.v - 1, -1);
      return true;
    }
    return false;
  }

  notes(slide?: any): string {
    const s = slide || this.slide;
    if (!s) return "";
    const n = directNotes(s);
    return n ? n.innerHTML : "";
  }
}

function directNotes(s: any): any {
  for (const c of Array.from(s.children || []) as any[]) if (c.tagName && c.tagName.toLowerCase() === "aside" && c.classList.contains("notes")) return c;
  return null;
}

// ------------------------------------------------------------------ presentation

/** Containers narrower than this (CSS px) get the narrow canvas. */
const NARROW_WIDTH = 640;
const NARROW_CANVAS = 720;

function isFullscreen(doc: any, el: any): boolean {
  const f = doc.fullscreenElement || doc.webkitFullscreenElement || null;
  return !!f && (f === el || (f.contains && f.contains(el)));
}

function logicalSize(aspect: number): [number, number] {
  const h = 720;
  return [Math.round(h * (aspect > 0 ? aspect : 16 / 9)), h];
}

export function mountDeck(el: any, props: DeckProps, slot: any) {
  const doc = el.ownerDocument;
  const win = doc.defaultView || (typeof window !== "undefined" ? window : null);
  injectCss(doc, el);
  if (slot) el.appendChild(slot);
  const reveal = el.querySelector(".reveal");
  const slidesEl = reveal ? reveal.querySelector(".slides") : null;
  if (!reveal || !slidesEl) throw new Error("no .reveal > .slides markup in the deck");
  flattenInnerSections(slidesEl);
  const mode = props.mode || "page";
  if ((props.engine || "helia") === "reveal") return mountReveal(el, props, reveal);
  el.classList.add("helia-deck", mode === "page" ? "helia-deck-page" : "helia-deck-inline", "helia-tr-" + (props.transition || "slide"));
  // A theme name becomes the class `helia-theme-NAME` for the site's stylesheet
  // (`dark` and `light` are built in); `?theme=NAME` on the page overrides it.
  let themeName = props.theme && props.theme !== "helia" ? props.theme : "";
  if (mode === "page") {
    try {
      const q = new URLSearchParams(win.location.search || "").get("theme");
      if (q && /^[a-z0-9-]+$/i.test(q)) themeName = q;
    } catch {}
  }
  if (themeName) el.classList.add("helia-theme-" + themeName);
  el.setAttribute("tabindex", "0");
  el.setAttribute("role", "region");
  el.setAttribute("aria-roledescription", "slide deck");
  // The logical canvas: 1280x720 (for 16:9), scaled to the container. On a
  // narrow container (a phone) that scale makes 32px text about 9px, so a
  // narrow deck uses a 720px-wide canvas instead: portrait (720x900) inline,
  // or the container's own shape when the deck fills the screen.
  const base = logicalSize(props.aspect || 16 / 9);
  let W = base[0];
  let H = base[1];
  const fills = () => mode === "page" || el.classList.contains("helia-deck-full") || isFullscreen(doc, el);
  const resize = () => {
    const cw = el.clientWidth || 0;
    const narrow = cw > 0 && cw < NARROW_WIDTH;
    let w = base[0];
    let h = base[1];
    if (narrow) {
      w = NARROW_CANVAS;
      const ch = el.clientHeight || 0;
      h = fills() && ch > 0 ? Math.round(Math.min(Math.max((w * ch) / cw, w * 0.5625), w * 2)) : Math.round(w * 1.25);
    }
    el.classList.toggle("helia-deck-narrow", narrow);
    if (w !== W || h !== H || !slidesEl.style.width) {
      W = w;
      H = h;
      slidesEl.style.width = W + "px";
      slidesEl.style.height = H + "px";
    }
    if (mode === "inline") el.style.aspectRatio = fills() ? "" : W + " / " + H;
  };
  resize();
  // Every section is a slide for styling.
  for (const s of Array.from(slidesEl.querySelectorAll("section")) as any[]) s.classList.add("helia-slide");
  for (const c of Array.from(el.querySelectorAll(".helia-columns")) as any[]) c.style.setProperty("--helia-cols", c.getAttribute("data-count") || "2");
  const deck = new Deck(slidesEl);
  const printMode = !!(win && win.location && /[?&]print-pdf\b/.test(win.location.search || ""));
  if (printMode) {
    el.classList.add("helia-print");
    return { deck };
  }
  // Scale the logical canvas to the container.
  const layout = () => {
    resize();
    if (el.classList.contains("helia-overview")) return;
    const w = el.clientWidth || W;
    const h = el.clientHeight || H;
    const s = Math.min(w / W, h / H);
    slidesEl.style.transform = "translate(-50%, -50%) scale(" + s + ")";
    // A slide taller than the canvas scrolls from its top instead of being
    // centered with its first lines cut off.
    for (const sec of Array.from(slidesEl.querySelectorAll("section.helia-slide")) as any[]) {
      if (sec.classList.contains("stack")) continue;
      sec.classList.toggle("helia-slide-tall", sec.scrollHeight > sec.clientHeight + 2);
    }
  };
  layout();
  if (win && win.addEventListener) win.addEventListener("resize", layout);
  if (typeof ResizeObserver !== "undefined") {
    // Deferred to a task: layout() may change the element's aspect
    // ratio, and resizing inside the callback trips "ResizeObserver loop".
    let pending = false;
    new ResizeObserver(() => {
      if (pending) return;
      pending = true;
      const run = () => {
        pending = false;
        layout();
      };
      setTimeout(run, 0);
    }).observe(el);
  }
  if (doc.addEventListener) {
    doc.addEventListener("fullscreenchange", layout);
    doc.addEventListener("webkitfullscreenchange", layout);
  }
  // Chrome: progress, slide number, nav buttons.
  const progress = doc.createElement("div");
  progress.className = "helia-deck-progress";
  const number = doc.createElement("div");
  number.className = "helia-deck-number";
  number.setAttribute("aria-live", "polite");
  const nav = doc.createElement("div");
  nav.className = "helia-deck-nav";
  const mk = (label: string, title: string, f: () => void) => {
    const b = doc.createElement("button");
    b.type = "button";
    b.textContent = label;
    b.title = title;
    b.setAttribute("aria-label", title);
    b.addEventListener("click", (e: any) => {
      e.stopPropagation();
      f();
      el.focus && el.focus();
    });
    nav.appendChild(b);
    return b;
  };
  const bPrev = mk("‹", "Previous", () => deck.prev());
  const bNext = mk("›", "Next", () => deck.next());
  if (mode === "inline") mk("⛶", "Fullscreen", () => fullscreen());
  if (props.progress !== false) el.appendChild(progress);
  if (props["slide-number"] !== false) el.appendChild(number);
  if (props.controls !== false) el.appendChild(nav);
  let speaker: any = null;
  const sync = () => {
    progress.style.width = (deck.total > 1 ? (100 * deck.index) / (deck.total - 1) : 100) + "%";
    number.textContent = deck.index + 1 + " / " + deck.total;
    bPrev.disabled = deck.pos.h === 0 && deck.pos.v === 0 && deck.pos.f < 0;
    bNext.disabled = deck.pos.h === deck.stacks.length - 1 && deck.pos.v === deck.stacks[deck.pos.h].length - 1 && deck.pos.f >= deck.fragments.length - 1;
    if (mode === "page" && win && win.history && win.history.replaceState) {
      try {
        win.history.replaceState(null, "", formatHash(deck.pos));
      } catch (e) {
        /* sandboxed */
      }
    }
    if (speaker) updateSpeaker(speaker, deck);
  };
  deck.listeners.push((ev, detail) => {
    const e = new (win && win.CustomEvent ? win.CustomEvent : CustomEventShim)(ev, { detail });
    Object.assign(e, detail || {});
    reveal.dispatchEvent && reveal.dispatchEvent(e);
    sync();
  });
  // Initial position from the URL hash (page mode).
  const start = mode === "page" && win && win.location ? parseHash(win.location.hash) : null;
  deck.go(start ? start.h : 0, start ? start.v : 0, start ? start.f : -1);
  sync();
  // Vim keys (unless `vim: false`): h / l step back / forward, j / k move a whole
  // slide (down / up a stack first), gg / G go to the first / last slide.
  let pendingG = 0;
  const vimKey = (key: string): boolean => {
    const last = deck.stacks.length - 1;
    switch (key) {
      case "l":
        deck.next();
        return true;
      case "h":
        deck.prev();
        return true;
      case "j":
        if (!deck.down() && deck.pos.h < last) deck.go(deck.pos.h + 1, 0, -1);
        return true;
      case "k":
        if (!deck.up() && deck.pos.h > 0) deck.go(deck.pos.h - 1, 0, -1);
        return true;
      case "G":
        deck.go(last, 0, -1);
        return true;
      case "g":
        if (Date.now() - pendingG < 800) {
          pendingG = 0;
          deck.go(0, 0, -1);
        } else pendingG = Date.now();
        return true;
      default:
        return false;
    }
  };
  // Keyboard.
  const onKey = (e: any) => {
    if (e.target && /^(INPUT|SELECT|TEXTAREA)$/.test(e.target.tagName)) return;
    if (e.target && e.target.closest && e.target.closest(".helia-scene-player") && /^Arrow/.test(e.key)) return;
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    if (props.vim !== false && vimKey(e.key)) {
      e.preventDefault();
      return;
    }
    let handled = true;
    switch (e.key) {
      case "ArrowRight":
      case "l":
        deck.right();
        break;
      case "ArrowLeft":
      case "h":
        deck.left();
        break;
      case "ArrowDown":
      case "j":
        deck.down();
        break;
      case "ArrowUp":
      case "k":
        deck.up();
        break;
      case " ":
      case "PageDown":
      case "n":
      case "Enter":
        if (el.classList.contains("helia-overview")) toggleOverview(false);
        else if (e.shiftKey) deck.prev();
        else deck.next();
        break;
      case "PageUp":
      case "p":
      case "Backspace":
        deck.prev();
        break;
      case "Home":
        deck.go(0, 0, -1);
        break;
      case "End":
        deck.go(deck.stacks.length - 1, 0, -1);
        break;
      case "o":
      case "Escape":
        if (e.key === "Escape" && !el.classList.contains("helia-overview")) {
          if (el.classList.contains("helia-deck-full")) fullscreen();
          else handled = false;
          break;
        }
        toggleOverview();
        break;
      case "f":
        fullscreen();
        break;
      case "s":
        speaker = openSpeaker(win, deck, speaker);
        break;
      case "b":
      case ".":
        el.classList.toggle("helia-blackout");
        break;
      case "?":
        toggleHelp();
        break;
      default:
        handled = false;
    }
    if (handled) e.preventDefault();
  };
  (mode === "page" ? doc : el).addEventListener("keydown", onKey);
  // Touch: swipe left / right for the next / previous step (fragments
  // included), up / down for vertical slides when the deck fills the screen.
  // An inline deck leaves vertical swipes to page scrolling. Swipes that
  // start on interactive content (scene handles, sliders, inputs, a slide
  // that scrolls) are left alone.
  let touch: [number, number] | null = null;
  const interactive = (t: any) =>
    !!(t && t.closest && t.closest("input,select,textarea,button,a,.helia-scene-handle,.helia-scene-controls,.helia-deck-nav"));
  el.addEventListener("touchstart", (e: any) => {
    touch = e.touches && e.touches.length === 1 && !interactive(e.target) ? [e.touches[0].clientX, e.touches[0].clientY] : null;
  }, { passive: true });
  el.addEventListener("touchcancel", () => (touch = null), { passive: true });
  el.addEventListener("touchend", (e: any) => {
    if (!touch || !e.changedTouches || !e.changedTouches.length) return;
    const dx = e.changedTouches[0].clientX - touch[0];
    const dy = e.changedTouches[0].clientY - touch[1];
    touch = null;
    if (Math.max(Math.abs(dx), Math.abs(dy)) < 40) return;
    if (Math.abs(dx) > 1.2 * Math.abs(dy)) {
      if (el.classList.contains("helia-overview")) return;
      if (dx < 0) deck.next();
      else deck.prev();
    } else if (fills() && Math.abs(dy) > 1.2 * Math.abs(dx)) {
      const sec = deck.slide;
      if (sec && sec.classList && sec.classList.contains("helia-slide-tall")) return;
      if (dy < 0) deck.down();
      else deck.up();
    }
  }, { passive: true });
  // Overview: all slides in a grid; click one to go there.
  const toggleOverview = (on?: boolean) => {
    const want = on === undefined ? !el.classList.contains("helia-overview") : on;
    el.classList.toggle("helia-overview", want);
    const sections: any[] = [];
    deck.stacks.forEach((st, h) => st.forEach((s: any, v: number) => sections.push([s, h, v])));
    const cols = Math.ceil(Math.sqrt(deck.stacks.length));
    for (const [s, h, v] of sections) {
      if (want) {
        const x = (h % cols) * 1.1 * W;
        const y = (Math.floor(h / cols) + v * 0.35) * 1.1 * H;
        s.style.transform = "translate(" + x + "px," + y + "px)";
        s.onclick = () => {
          toggleOverview(false);
          deck.go(h, v, -1);
        };
      } else {
        s.style.transform = "";
        s.onclick = null;
      }
    }
    if (want) {
      const rows = Math.ceil(deck.stacks.length / cols) + 1;
      const s = Math.min((el.clientWidth || W) / (cols * 1.1 * W), (el.clientHeight || H) / (rows * 1.1 * H));
      slidesEl.style.transform = "translate(-50%, -50%) scale(" + s + ") translate(" + (-(cols - 1) * 0.55 * W) + "px," + (-(rows - 1) * 0.55 * H) + "px)";
    } else layout();
  };
  // The Fullscreen API, else (iPhone Safari has none for elements) a fixed
  // overlay covering the viewport.
  const fullscreen = () => {
    const d: any = doc;
    if (el.classList.contains("helia-deck-full")) {
      el.classList.remove("helia-deck-full");
      layout();
      return;
    }
    if (isFullscreen(doc, el)) {
      const exit = d.exitFullscreen || d.webkitExitFullscreen;
      if (exit) exit.call(d);
      return;
    }
    const req = el.requestFullscreen || el.webkitRequestFullscreen;
    const fallback = () => {
      el.classList.add("helia-deck-full");
      layout();
    };
    if (!req) return fallback();
    try {
      const r = req.call(el);
      if (r && typeof r.catch === "function") r.catch(fallback);
    } catch (e) {
      fallback();
    }
  };
  let help: any = null;
  const toggleHelp = () => {
    if (help) {
      help.remove();
      help = null;
      return;
    }
    help = doc.createElement("div");
    help.className = "helia-deck-help";
    help.setAttribute("role", "dialog");
    help.innerHTML =
      "<strong>Keys</strong><br>→ / space / n: next · ← / p: previous · ↑ ↓: vertical slides<br>" +
      "Home / End: first / last · o: overview · f: fullscreen · s: speaker view · b: blackout · ?: this help" +
      (props.vim !== false ? "<br>h / l: step · j / k: slide · gg / G: first / last" : "");
    help.addEventListener("click", toggleHelp);
    el.appendChild(help);
  };
  if (mode === "page" && el.focus) el.focus();
  return { deck, toggleOverview };
}

class CustomEventShim {
  type: string;
  detail: any;
  constructor(type: string, init: any) {
    this.type = type;
    this.detail = init && init.detail;
  }
}

// ------------------------------------------------------------------ speaker view

function openSpeaker(win: any, deck: Deck, existing: any) {
  if (existing && !existing.closed) {
    existing.focus();
    return existing;
  }
  if (!win || !win.open) return null;
  const w = win.open("", "helia-speaker", "width=1000,height=640");
  if (!w) return null;
  const d = w.document;
  d.title = "Speaker view";
  const style = d.createElement("style");
  style.textContent =
    "body{font-family:system-ui,sans-serif;margin:0;display:grid;grid-template-columns:3fr 2fr;grid-template-rows:auto 1fr;height:100vh}" +
    "#cur,#nxt{position:relative;overflow:hidden;border:1px solid #ccc;margin:8px;background:#fff}" +
    "#nxt{opacity:.8}#notes{grid-column:1/3;padding:12px 18px;font-size:20px;overflow:auto;border-top:1px solid #ddd}" +
    "#bar{position:absolute;right:16px;top:8px;font-size:18px;font-variant-numeric:tabular-nums}";
  d.head.appendChild(style);
  d.body.innerHTML = '<div id="cur"></div><div id="nxt"></div><div id="notes"></div><div id="bar"></div>';
  (w as any).heliaStart = Date.now();
  updateSpeaker(w, deck);
  return w;
}

function updateSpeaker(w: any, deck: Deck) {
  if (!w || w.closed) return;
  const d = w.document;
  const cur = d.getElementById("cur");
  const nxt = d.getElementById("nxt");
  const notes = d.getElementById("notes");
  const bar = d.getElementById("bar");
  const clone = (s: any, box: any) => {
    box.innerHTML = "";
    if (!s) return;
    const c = s.cloneNode(true);
    c.style.cssText = "position:static;visibility:visible;opacity:1;transform:none;font-size:14px;padding:8px";
    for (const f of Array.from(c.querySelectorAll(".fragment")) as any[]) f.style.opacity = f.classList.contains("visible") ? "1" : ".25";
    for (const a of Array.from(c.querySelectorAll("aside.notes")) as any[]) a.remove();
    box.appendChild(d.importNode ? d.importNode(c, true) : c);
  };
  clone(deck.slide, cur);
  // The next slide (after the current one's fragments).
  let next: any = null;
  const st = deck.stacks[deck.pos.h];
  if (deck.pos.v < st.length - 1) next = st[deck.pos.v + 1];
  else if (deck.pos.h < deck.stacks.length - 1) next = deck.stacks[deck.pos.h + 1][0];
  clone(next, nxt);
  notes.innerHTML = deck.notes() || "<em>No notes.</em>";
  const secs = Math.floor((Date.now() - (w.heliaStart || Date.now())) / 1000);
  bar.textContent = deck.index + 1 + "/" + deck.total + " · " + Math.floor(secs / 60) + ":" + String(secs % 60).padStart(2, "0");
}

// ------------------------------------------------------------------ reveal.js engine

function loadScript(doc: any, src: string): Promise<void> {
  return new Promise((ok, fail) => {
    const s = doc.createElement("script");
    s.src = src;
    s.onload = () => ok();
    s.onerror = () => fail(new Error("cannot load " + src));
    doc.head.appendChild(s);
  });
}

function loadCss(doc: any, href: string) {
  const l = doc.createElement("link");
  l.rel = "stylesheet";
  l.href = href;
  doc.head.appendChild(l);
}

async function mountReveal(el: any, props: DeckProps, reveal: any) {
  const doc = el.ownerDocument;
  const win = doc.defaultView;
  loadCss(doc, CDN + "reveal.min.css");
  loadCss(doc, CDN + "theme/" + (props.theme === "dark" ? "black" : "white") + ".min.css");
  await loadScript(doc, CDN + "reveal.min.js");
  await loadScript(doc, CDN + "plugin/notes/notes.min.js").catch(() => undefined);
  const inline = props.mode === "inline";
  el.style.position = inline ? "relative" : "fixed";
  if (inline) {
    el.style.width = "100%";
    el.style.aspectRatio = String(props.aspect || 16 / 9);
  } else {
    el.style.inset = "0";
    el.style.zIndex = "50";
  }
  const R = win.Reveal;
  const deck = new R(reveal, {
    embedded: inline,
    hash: !inline,
    keyboardCondition: inline ? "focused" : null,
    transition: props.transition || "slide",
    controls: props.controls !== false,
    progress: props.progress !== false,
    slideNumber: props["slide-number"] !== false,
    width: logicalSize(props.aspect || 16 / 9)[0],
    height: 720,
    plugins: win.RevealNotes ? [win.RevealNotes] : [],
  });
  await deck.initialize();
  return { deck };
}

/** Widget entry point. */
export default function mount(el: any, props: DeckProps, slot: any) {
  const r: any = mountDeck(el, props || {}, slot);
  el.heliaDeck = r && r.deck;
}
